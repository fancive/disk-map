use std::path::Path;

#[derive(Debug, Clone)]
pub struct DirtyPath {
    pub path: String,
    /// True when FSEvents signaled `MustScanSubDirs` / dropped events for this path.
    pub recursive: bool,
}

#[derive(Debug, Clone)]
pub struct IncrementalDelta {
    pub latest_event_id: u64,
    pub needs_full_rescan: bool,
    pub reason: Option<String>,
    pub dirty_paths: Vec<DirtyPath>,
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Duration;

    type CFAllocatorRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFStringRef = *const c_void;
    type ConstFSEventStreamRef = *const c_void;
    type FSEventStreamRef = *mut c_void;
    type FSEventStreamEventId = u64;
    type FSEventStreamCreateFlags = u32;
    type FSEventStreamEventFlags = u32;
    type DispatchQueueT = *mut c_void;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_FSEVENT_STREAM_CREATE_FLAG_NO_DEFER: u32 = 0x2;
    const K_FSEVENT_STREAM_EVENT_FLAG_MUST_SCAN_SUB_DIRS: u32 = 0x1;
    const K_FSEVENT_STREAM_EVENT_FLAG_USER_DROPPED: u32 = 0x2;
    const K_FSEVENT_STREAM_EVENT_FLAG_KERNEL_DROPPED: u32 = 0x4;
    const K_FSEVENT_STREAM_EVENT_FLAG_EVENT_IDS_WRAPPED: u32 = 0x8;
    const K_FSEVENT_STREAM_EVENT_FLAG_HISTORY_DONE: u32 = 0x10;
    const K_FSEVENT_STREAM_EVENT_FLAG_ROOT_CHANGED: u32 = 0x20;
    const K_FSEVENT_STREAM_EVENT_FLAG_MOUNT: u32 = 0x40;
    const K_FSEVENT_STREAM_EVENT_FLAG_UNMOUNT: u32 = 0x80;

    #[repr(C)]
    struct FSEventStreamContext {
        version: isize,
        info: *mut c_void,
        retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
        release: Option<extern "C" fn(*const c_void)>,
        copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
    }

    type FSEventStreamCallback = extern "C" fn(
        stream_ref: ConstFSEventStreamRef,
        client_callback_info: *mut c_void,
        num_events: usize,
        event_paths: *mut c_void,
        event_flags: *const FSEventStreamEventFlags,
        event_ids: *const FSEventStreamEventId,
    );

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        fn FSEventsGetCurrentEventId() -> FSEventStreamEventId;
        fn FSEventStreamCreate(
            allocator: CFAllocatorRef,
            callback: FSEventStreamCallback,
            context: *mut FSEventStreamContext,
            paths_to_watch: CFArrayRef,
            since_when: FSEventStreamEventId,
            latency: f64,
            flags: FSEventStreamCreateFlags,
        ) -> FSEventStreamRef;
        fn FSEventStreamSetDispatchQueue(stream_ref: FSEventStreamRef, q: DispatchQueueT);
        fn FSEventStreamStart(stream_ref: FSEventStreamRef) -> bool;
        fn FSEventStreamStop(stream_ref: FSEventStreamRef);
        fn FSEventStreamInvalidate(stream_ref: FSEventStreamRef);
        fn FSEventStreamRelease(stream_ref: FSEventStreamRef);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        fn CFStringCreateWithCString(
            alloc: CFAllocatorRef,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFArrayCreate(
            allocator: CFAllocatorRef,
            values: *const *const c_void,
            num_values: isize,
            callbacks: *const c_void,
        ) -> CFArrayRef;
        fn CFRelease(cf: *const c_void);
    }

    extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> DispatchQueueT;
        fn dispatch_sync_f(
            queue: DispatchQueueT,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
        fn dispatch_release(object: *mut c_void);
    }

    extern "C" fn drain_noop(_ctx: *mut c_void) {}

    struct CollectorState {
        done: bool,
        needs_full: bool,
        reason: Option<String>,
        latest_id: u64,
        dirty: Vec<DirtyPath>,
    }

    struct CallbackEnv {
        state: Mutex<CollectorState>,
        cvar: Condvar,
    }

    extern "C" fn on_events(
        _stream_ref: ConstFSEventStreamRef,
        info: *mut c_void,
        num_events: usize,
        event_paths: *mut c_void,
        event_flags: *const FSEventStreamEventFlags,
        event_ids: *const FSEventStreamEventId,
    ) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if info.is_null() {
                return;
            }
            if num_events > 0
                && (event_paths.is_null() || event_flags.is_null() || event_ids.is_null())
            {
                return;
            }
            let env = unsafe { &*(info as *const CallbackEnv) };
            let paths_ptr = event_paths as *const *const c_char;
            let mut st = env.state.lock().unwrap_or_else(|e| e.into_inner());

            for i in 0..num_events {
                let flags = unsafe { *event_flags.add(i) };
                let eid = unsafe { *event_ids.add(i) };
                if eid != 0 && eid > st.latest_id && eid != u64::MAX {
                    st.latest_id = eid;
                }

                if flags & K_FSEVENT_STREAM_EVENT_FLAG_HISTORY_DONE != 0 {
                    st.done = true;
                    continue;
                }
                if flags & K_FSEVENT_STREAM_EVENT_FLAG_EVENT_IDS_WRAPPED != 0 {
                    st.needs_full = true;
                    st.reason = Some("fsevent_ids_wrapped".to_string());
                    continue;
                }
                if flags & K_FSEVENT_STREAM_EVENT_FLAG_ROOT_CHANGED != 0 {
                    st.needs_full = true;
                    st.reason = Some("root_changed".to_string());
                    continue;
                }
                if flags & (K_FSEVENT_STREAM_EVENT_FLAG_MOUNT | K_FSEVENT_STREAM_EVENT_FLAG_UNMOUNT)
                    != 0
                {
                    st.needs_full = true;
                    st.reason = Some("volume_mount_changed".to_string());
                    continue;
                }

                let cstr_ptr = unsafe { *paths_ptr.add(i) };
                if cstr_ptr.is_null() {
                    continue;
                }
                let raw_path = unsafe { CStr::from_ptr(cstr_ptr) }
                    .to_string_lossy()
                    .trim_end_matches('/')
                    .to_string();
                let normalized = if raw_path.is_empty() {
                    "/".to_string()
                } else {
                    raw_path
                };
                let recursive = flags
                    & (K_FSEVENT_STREAM_EVENT_FLAG_MUST_SCAN_SUB_DIRS
                        | K_FSEVENT_STREAM_EVENT_FLAG_USER_DROPPED
                        | K_FSEVENT_STREAM_EVENT_FLAG_KERNEL_DROPPED)
                    != 0;
                st.dirty.push(DirtyPath {
                    path: normalized,
                    recursive,
                });
            }

            if st.done || st.needs_full {
                env.cvar.notify_all();
            }
        }));
    }

    pub fn current_event_id() -> u64 {
        unsafe { FSEventsGetCurrentEventId() }
    }

    pub fn collect_dirty_paths(
        root: &Path,
        since_event_id: u64,
        timeout_ms: u64,
    ) -> IncrementalDelta {
        let now_id = current_event_id();
        if since_event_id == 0 || since_event_id > now_id {
            return IncrementalDelta {
                latest_event_id: now_id,
                needs_full_rescan: true,
                reason: Some("invalid_or_wrapped_event_id".to_string()),
                dirty_paths: Vec::new(),
            };
        }
        if since_event_id == now_id {
            return IncrementalDelta {
                latest_event_id: now_id,
                needs_full_rescan: false,
                reason: None,
                dirty_paths: Vec::new(),
            };
        }

        let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let Ok(cpath) = CString::new(canonical.to_string_lossy().as_bytes()) else {
            return IncrementalDelta {
                latest_event_id: now_id,
                needs_full_rescan: true,
                reason: Some("invalid_root_cstring".to_string()),
                dirty_paths: Vec::new(),
            };
        };

        let env = Arc::new(CallbackEnv {
            state: Mutex::new(CollectorState {
                done: false,
                needs_full: false,
                reason: None,
                latest_id: now_id,
                dirty: Vec::new(),
            }),
            cvar: Condvar::new(),
        });
        let env_ptr = Arc::as_ptr(&env) as *mut c_void;

        unsafe {
            let cf_str = CFStringCreateWithCString(
                std::ptr::null(),
                cpath.as_ptr(),
                K_CF_STRING_ENCODING_UTF8,
            );
            if cf_str.is_null() {
                return IncrementalDelta {
                    latest_event_id: now_id,
                    needs_full_rescan: true,
                    reason: Some("cfstring_failed".to_string()),
                    dirty_paths: Vec::new(),
                };
            }
            let values = [cf_str];
            let cf_arr = CFArrayCreate(
                std::ptr::null(),
                values.as_ptr(),
                1,
                &kCFTypeArrayCallBacks as *const c_void,
            );
            CFRelease(cf_str);
            if cf_arr.is_null() {
                return IncrementalDelta {
                    latest_event_id: now_id,
                    needs_full_rescan: true,
                    reason: Some("cfarray_failed".to_string()),
                    dirty_paths: Vec::new(),
                };
            }

            let mut ctx = FSEventStreamContext {
                version: 0,
                info: env_ptr,
                retain: None,
                release: None,
                copy_description: None,
            };

            let stream = FSEventStreamCreate(
                std::ptr::null(),
                on_events,
                &mut ctx,
                cf_arr,
                since_event_id,
                0.0,
                K_FSEVENT_STREAM_CREATE_FLAG_NO_DEFER,
            );
            CFRelease(cf_arr);
            if stream.is_null() {
                return IncrementalDelta {
                    latest_event_id: now_id,
                    needs_full_rescan: true,
                    reason: Some("fsevent_stream_create_failed".to_string()),
                    dirty_paths: Vec::new(),
                };
            }

            let qlabel = CString::new("com.fancive.diskmap.fsevents").unwrap();
            let queue = dispatch_queue_create(qlabel.as_ptr(), std::ptr::null());
            FSEventStreamSetDispatchQueue(stream, queue);
            let started = FSEventStreamStart(stream);

            if started {
                let deadline = Duration::from_millis(timeout_ms.max(500));
                let st = env.state.lock().unwrap_or_else(|e| e.into_inner());
                let res = env
                    .cvar
                    .wait_timeout_while(st, deadline, |s| !s.done && !s.needs_full)
                    .unwrap_or_else(|e| e.into_inner());
                let mut st = res.0;
                if !st.done && !st.needs_full {
                    st.needs_full = true;
                    st.reason = Some("fsevents_history_timeout".to_string());
                }
            } else {
                let mut st = env.state.lock().unwrap_or_else(|e| e.into_inner());
                st.needs_full = true;
                st.reason = Some("fsevent_stream_start_failed".to_string());
            }

            FSEventStreamStop(stream);
            FSEventStreamInvalidate(stream);
            FSEventStreamRelease(stream);
            // Ensure any in-flight callback on the serial queue finishes before `env` drops.
            dispatch_sync_f(queue, std::ptr::null_mut(), drain_noop);
            dispatch_release(queue);
        }

        let st = env.state.lock().unwrap_or_else(|e| e.into_inner());
        let latest = st.latest_id.max(now_id).max(since_event_id);
        IncrementalDelta {
            latest_event_id: latest,
            needs_full_rescan: st.needs_full,
            reason: st.reason.clone(),
            dirty_paths: deduplicate_dirty_paths(&st.dirty),
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;

    pub fn current_event_id() -> u64 {
        0
    }

    pub fn collect_dirty_paths(
        _root: &Path,
        _since_event_id: u64,
        _timeout_ms: u64,
    ) -> IncrementalDelta {
        IncrementalDelta {
            latest_event_id: 0,
            needs_full_rescan: true,
            reason: Some("fsevents_unsupported_os".to_string()),
            dirty_paths: Vec::new(),
        }
    }
}

pub fn current_event_id() -> u64 {
    imp::current_event_id()
}

pub fn collect_dirty_paths(root: &Path, since_event_id: u64, timeout_ms: u64) -> IncrementalDelta {
    imp::collect_dirty_paths(root, since_event_id, timeout_ms)
}

/// Merge duplicate paths and collapse descendants under recursive dirty ancestors.
pub fn deduplicate_dirty_paths(raw: &[DirtyPath]) -> Vec<DirtyPath> {
    use std::collections::BTreeMap;
    let mut by_path: BTreeMap<String, bool> = BTreeMap::new();
    for item in raw {
        let entry = by_path.entry(item.path.clone()).or_insert(false);
        if item.recursive {
            *entry = true;
        }
    }

    let mut recursive_ancestors: Vec<String> = Vec::new();
    let mut result: Vec<DirtyPath> = Vec::new();
    for (path, recursive) in by_path {
        let covered = recursive_ancestors.iter().any(|anc| {
            if anc == "/" {
                true
            } else {
                path == *anc
                    || (path.starts_with(anc.as_str())
                        && path.as_bytes().get(anc.len()) == Some(&b'/'))
            }
        });
        if covered {
            continue;
        }
        if recursive {
            recursive_ancestors.push(path.clone());
        }
        result.push(DirtyPath { path, recursive });
    }
    result
}
