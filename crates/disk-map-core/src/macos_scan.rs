use crate::model::{
    AccessError, BreadcrumbItem, DirNode, DiskRowItem, ExcludedEntry, FileEntry, PhysicalLedger,
    ScanMode, ScanProgress, ScanSnapshot, TreeItemKind, TreemapNodeView, ViewPayload,
    VolumeSummary, MAX_TOP_FILES_PER_DIR, SNAPSHOT_SCHEMA_VERSION,
};
use crate::policy::{
    build_exclusions, exclusion_reason, is_known_small_file_component, should_aggregate_dir,
    SMALL_FILE_BYTES,
};
use crossbeam_deque::{Injector, Steal, Worker};
use rustc_hash::FxHashSet;
use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 64-way sharded inode set for low-contention hardlink and visited-dir tracking
/// within a single volume (`dev_id == root_dev`).
pub struct ShardedInodeSet {
    shards: [Mutex<FxHashSet<u64>>; 64],
}

impl Default for ShardedInodeSet {
    fn default() -> Self {
        Self::new()
    }
}

impl ShardedInodeSet {
    pub fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| Mutex::new(FxHashSet::default())),
        }
    }

    pub fn insert(&self, ino: u64) -> bool {
        let idx = (((ino >> 6) ^ ino) as usize) & 63;
        self.shards[idx].lock().unwrap().insert(ino)
    }
}

#[derive(Debug, Clone, Default)]
pub struct FastSubtreeSummary {
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub dir_count: u64,
    pub hardlink_dedup_count: u64,
    pub skipped_symlinks: u64,
    pub skipped_other_volumes: u64,
    pub errors: Vec<AccessError>,
    pub complete: bool,
}

#[derive(Debug, Default)]
struct FastSingleDirScan {
    allocated_bytes: u64,
    file_count: u64,
    subdirs: Vec<PathBuf>,
    hardlink_dedup_count: u64,
    skipped_symlinks: u64,
    skipped_other_volumes: u64,
    errors: Vec<AccessError>,
    complete: bool,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub threads: usize,
    pub cancel: Option<Arc<AtomicBool>>,
    pub include_cloud: bool,
    pub summarize_small: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            threads: cores.clamp(4, 10),
            cancel: None,
            include_cloud: false,
            summarize_small: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RawSubdir {
    pub name: String,
    pub path: PathBuf,
    pub dev: u64,
    pub ino: u64,
    pub mtime_secs: i64,
}

#[derive(Debug, Clone)]
pub struct DirDirectScan {
    pub self_allocated_bytes: u64,
    pub direct_file_count: u32,
    pub small_file_count: u32,
    pub top_files: Vec<FileEntry>,
    pub subdirs: Vec<RawSubdir>,
    pub errors: Vec<AccessError>,
    pub skipped_other_volumes: u64,
    pub skipped_symlinks: u64,
    pub hardlink_dedup_count: u64,
    pub complete: bool,
}

#[cfg(target_os = "macos")]
mod macos_bulk {
    use super::*;

    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
    const ATTR_CMN_NAME: u32 = 0x0000_0001;
    const ATTR_CMN_DEVID: u32 = 0x0000_0002;
    const ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
    const ATTR_CMN_MODTIME: u32 = 0x0000_0400;
    const ATTR_CMN_FILEID: u32 = 0x0200_0000;
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;

    const ATTR_FILE_LINKCOUNT: u32 = 0x0000_0001;
    const ATTR_FILE_ALLOCSIZE: u32 = 0x0000_0004;
    const ATTR_FILE_DATALENGTH: u32 = 0x0000_0200;

    const FSOPT_NOFOLLOW: u64 = 0x1;
    const VREG: u32 = 1;
    const VDIR: u32 = 2;
    const VLNK: u32 = 5;
    const MAX_OPEN_FDS: usize = 64;

    #[repr(C)]
    struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AttributeSet {
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AttrReference {
        data_offset: i32,
        length: u32,
    }

    extern "C" {
        fn getattrlistbulk(
            dirfd: libc::c_int,
            attr_list: *mut AttrList,
            attr_buf: *mut libc::c_void,
            buf_size: libc::size_t,
            options: u64,
        ) -> libc::c_int;
    }

    #[inline]
    fn strip_nul(slice: &[u8]) -> &[u8] {
        match slice.iter().position(|&b| b == 0) {
            Some(pos) => &slice[..pos],
            None => slice,
        }
    }

    pub fn scan_dir_entries(
        dir_path: &Path,
        root_dev: u64,
        buf: &mut [u8],
        hardlinks: &ShardedInodeSet,
        visited_dirs: Option<&ShardedInodeSet>,
    ) -> DirDirectScan {
        let mut out = DirDirectScan {
            self_allocated_bytes: 0,
            direct_file_count: 0,
            small_file_count: 0,
            top_files: Vec::new(),
            subdirs: Vec::new(),
            errors: Vec::new(),
            skipped_other_volumes: 0,
            skipped_symlinks: 0,
            hardlink_dedup_count: 0,
            complete: true,
        };

        let Ok(cpath) = CString::new(dir_path.as_os_str().as_bytes()) else {
            out.complete = false;
            out.errors.push(AccessError {
                path: dir_path.display().to_string(),
                reason: "invalid_path".to_string(),
                detail: "Path contains interior NUL byte".to_string(),
            });
            return out;
        };

        let fd = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if fd < 0 {
            let err = std::io::Error::last_os_error();
            out.complete = false;
            out.errors.push(AccessError {
                path: dir_path.display().to_string(),
                reason: classify_errno(err.raw_os_error()),
                detail: err.to_string(),
            });
            return out;
        }

        let mut attr_list = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_NAME
                | ATTR_CMN_DEVID
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_MODTIME
                | ATTR_CMN_FILEID
                | ATTR_CMN_ERROR,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE | ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };

        let mut min_top_bytes: u64 = 0;

        loop {
            let ret = unsafe {
                getattrlistbulk(
                    fd,
                    &mut attr_list,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                    FSOPT_NOFOLLOW,
                )
            };
            if ret < 0 {
                let err = std::io::Error::last_os_error();
                out.complete = false;
                out.errors.push(AccessError {
                    path: dir_path.display().to_string(),
                    reason: classify_errno(err.raw_os_error()),
                    detail: err.to_string(),
                });
                break;
            }
            if ret == 0 {
                break;
            }

            let count = ret as usize;
            let mut offset = 0usize;
            for _ in 0..count {
                if offset + 4 > buf.len() {
                    break;
                }
                let entry_start = offset;
                let entry_len = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(entry_start) as *const u32)
                } as usize;
                if entry_len == 0 || entry_start + entry_len > buf.len() {
                    break;
                }
                offset += entry_len;

                let mut cursor = entry_start + 4;
                if cursor + std::mem::size_of::<AttributeSet>() > entry_start + entry_len {
                    continue;
                }
                let returned = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const AttributeSet)
                };
                cursor += std::mem::size_of::<AttributeSet>();

                let mut name_slice: Option<&[u8]> = None;
                let mut dev_id: u64 = root_dev;
                let mut obj_type: u32 = 0;
                let mut mtime_secs: i64 = 0;
                let mut file_id: u64 = 0;
                let mut entry_err: u32 = 0;

                if returned.commonattr & ATTR_CMN_NAME != 0 {
                    let ref_pos = cursor;
                    let aref = unsafe {
                        std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const AttrReference)
                    };
                    cursor += std::mem::size_of::<AttrReference>();
                    let name_start = (ref_pos as isize + aref.data_offset as isize) as usize;
                    let name_end = name_start.saturating_add(aref.length as usize);
                    if name_start >= entry_start && name_end <= entry_start + entry_len {
                        name_slice = Some(strip_nul(&buf[name_start..name_end]));
                    }
                }
                if returned.commonattr & ATTR_CMN_DEVID != 0 {
                    let d =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const i32) };
                    dev_id = d as u32 as u64;
                    cursor += 4;
                }
                if returned.commonattr & ATTR_CMN_OBJTYPE != 0 {
                    obj_type =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }
                if returned.commonattr & ATTR_CMN_MODTIME != 0 {
                    let ts = unsafe {
                        std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const libc::timespec)
                    };
                    mtime_secs = ts.tv_sec as i64;
                    cursor += std::mem::size_of::<libc::timespec>();
                }
                if returned.commonattr & ATTR_CMN_FILEID != 0 {
                    file_id =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u64) };
                    cursor += 8;
                }
                if returned.commonattr & ATTR_CMN_ERROR != 0 {
                    entry_err =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }

                let mut link_count: u32 = 1;
                let mut alloc_size: u64 = 0;
                let mut data_len: u64 = 0;

                if returned.fileattr & ATTR_FILE_LINKCOUNT != 0 {
                    link_count =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }
                if returned.fileattr & ATTR_FILE_ALLOCSIZE != 0 {
                    let v =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const i64) };
                    alloc_size = v.max(0) as u64;
                    cursor += 8;
                }
                if returned.fileattr & ATTR_FILE_DATALENGTH != 0 {
                    let v =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const i64) };
                    data_len = v.max(0) as u64;
                    let _ = cursor;
                }

                let Some(name_bytes) = name_slice else {
                    continue;
                };
                if name_bytes == b"." || name_bytes == b".." {
                    continue;
                }

                if entry_err != 0 {
                    out.complete = false;
                    let child_path = dir_path.join(OsStr::from_bytes(name_bytes));
                    let err = std::io::Error::from_raw_os_error(entry_err as i32);
                    out.errors.push(AccessError {
                        path: child_path.display().to_string(),
                        reason: classify_errno(Some(entry_err as i32)),
                        detail: err.to_string(),
                    });
                    continue;
                }

                if dev_id != root_dev {
                    out.skipped_other_volumes += 1;
                    continue;
                }

                match obj_type {
                    VREG => {
                        out.direct_file_count = out.direct_file_count.saturating_add(1);
                        if alloc_size <= SMALL_FILE_BYTES {
                            out.small_file_count = out.small_file_count.saturating_add(1);
                        }
                        if link_count > 1 && file_id != 0 && !hardlinks.insert(file_id) {
                            out.hardlink_dedup_count += 1;
                            continue;
                        }
                        out.self_allocated_bytes =
                            out.self_allocated_bytes.saturating_add(alloc_size);
                        if alloc_size > 0
                            && (out.top_files.len() < MAX_TOP_FILES_PER_DIR
                                || alloc_size > min_top_bytes)
                        {
                            let name = String::from_utf8_lossy(name_bytes).into_owned();
                            insert_top_file(
                                &mut out.top_files,
                                FileEntry {
                                    name,
                                    allocated_bytes: alloc_size,
                                    logical_bytes: data_len,
                                    mtime_secs,
                                },
                            );
                            if out.top_files.len() == MAX_TOP_FILES_PER_DIR {
                                min_top_bytes = out
                                    .top_files
                                    .iter()
                                    .map(|f| f.allocated_bytes)
                                    .min()
                                    .unwrap_or(0);
                            }
                        }
                    }
                    VDIR => {
                        if let Some(visited) = visited_dirs {
                            if file_id != 0 && !visited.insert(file_id) {
                                // Avoid firmlink / directory hardlink cycles.
                                continue;
                            }
                        }
                        let name = String::from_utf8_lossy(name_bytes).into_owned();
                        let child_path = dir_path.join(OsStr::from_bytes(name_bytes));
                        out.subdirs.push(RawSubdir {
                            name,
                            path: child_path,
                            dev: dev_id,
                            ino: file_id,
                            mtime_secs,
                        });
                    }
                    VLNK => {
                        out.skipped_symlinks += 1;
                    }
                    _ => {}
                }
            }
        }

        unsafe {
            libc::close(fd);
        }

        out.top_files
            .sort_unstable_by_key(|a| std::cmp::Reverse(a.allocated_bytes));
        out
    }

    pub fn fast_scan_single_dir(
        dir_path: &Path,
        root_dev: u64,
        buf: &mut [u8],
        hardlinks: &ShardedInodeSet,
        visited_dirs: Option<&ShardedInodeSet>,
    ) -> FastSingleDirScan {
        let mut out = FastSingleDirScan {
            complete: true,
            ..FastSingleDirScan::default()
        };

        let Ok(cpath) = CString::new(dir_path.as_os_str().as_bytes()) else {
            out.complete = false;
            out.errors.push(AccessError {
                path: dir_path.display().to_string(),
                reason: "invalid_path".to_string(),
                detail: "Path contains interior NUL byte".to_string(),
            });
            return out;
        };

        let fd = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if fd < 0 {
            let err = std::io::Error::last_os_error();
            out.complete = false;
            out.errors.push(AccessError {
                path: dir_path.display().to_string(),
                reason: classify_errno(err.raw_os_error()),
                detail: err.to_string(),
            });
            return out;
        }

        let mut attr_list = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_NAME
                | ATTR_CMN_DEVID
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_FILEID
                | ATTR_CMN_ERROR,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE,
            forkattr: 0,
        };

        loop {
            let ret = unsafe {
                getattrlistbulk(
                    fd,
                    &mut attr_list,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                    FSOPT_NOFOLLOW,
                )
            };
            if ret < 0 {
                let err = std::io::Error::last_os_error();
                out.complete = false;
                if out.errors.len() < 10_000 {
                    out.errors.push(AccessError {
                        path: dir_path.display().to_string(),
                        reason: classify_errno(err.raw_os_error()),
                        detail: err.to_string(),
                    });
                }
                break;
            }
            if ret == 0 {
                break;
            }

            let count = ret as usize;
            let mut offset = 0usize;
            for _ in 0..count {
                if offset + 4 > buf.len() {
                    break;
                }
                let entry_start = offset;
                let entry_len = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(entry_start) as *const u32)
                } as usize;
                if entry_len == 0 || entry_start + entry_len > buf.len() {
                    break;
                }
                offset += entry_len;

                let mut cursor = entry_start + 4;
                if cursor + std::mem::size_of::<AttributeSet>() > entry_start + entry_len {
                    continue;
                }
                let returned = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const AttributeSet)
                };
                cursor += std::mem::size_of::<AttributeSet>();

                let mut name_slice: Option<&[u8]> = None;
                let mut dev_id: u64 = root_dev;
                let mut obj_type: u32 = 0;
                let mut file_id: u64 = 0;
                let mut entry_err: u32 = 0;

                if returned.commonattr & ATTR_CMN_NAME != 0 {
                    let ref_pos = cursor;
                    let aref = unsafe {
                        std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const AttrReference)
                    };
                    cursor += std::mem::size_of::<AttrReference>();
                    let name_start = (ref_pos as isize + aref.data_offset as isize) as usize;
                    let name_end = name_start.saturating_add(aref.length as usize);
                    if name_start >= entry_start && name_end <= entry_start + entry_len {
                        name_slice = Some(strip_nul(&buf[name_start..name_end]));
                    }
                }
                if returned.commonattr & ATTR_CMN_DEVID != 0 {
                    let d =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const i32) };
                    dev_id = d as u32 as u64;
                    cursor += 4;
                }
                if returned.commonattr & ATTR_CMN_OBJTYPE != 0 {
                    obj_type =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }
                if returned.commonattr & ATTR_CMN_FILEID != 0 {
                    file_id =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u64) };
                    cursor += 8;
                }
                if returned.commonattr & ATTR_CMN_ERROR != 0 {
                    entry_err =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }

                let mut link_count: u32 = 1;
                let mut alloc_size: u64 = 0;

                if returned.fileattr & ATTR_FILE_LINKCOUNT != 0 {
                    link_count =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }
                if returned.fileattr & ATTR_FILE_ALLOCSIZE != 0 {
                    let v =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const i64) };
                    alloc_size = v.max(0) as u64;
                    let _ = cursor;
                }

                let Some(name_bytes) = name_slice else {
                    continue;
                };
                if name_bytes == b"." || name_bytes == b".." {
                    continue;
                }

                if entry_err != 0 {
                    out.complete = false;
                    if out.errors.len() < 10_000 {
                        let child_path = dir_path.join(OsStr::from_bytes(name_bytes));
                        let err = std::io::Error::from_raw_os_error(entry_err as i32);
                        out.errors.push(AccessError {
                            path: child_path.display().to_string(),
                            reason: classify_errno(Some(entry_err as i32)),
                            detail: err.to_string(),
                        });
                    }
                    continue;
                }

                if dev_id != root_dev {
                    out.skipped_other_volumes += 1;
                    continue;
                }

                match obj_type {
                    VREG => {
                        out.file_count = out.file_count.saturating_add(1);
                        if link_count > 1 && file_id != 0 && !hardlinks.insert(file_id) {
                            out.hardlink_dedup_count += 1;
                            continue;
                        }
                        out.allocated_bytes = out.allocated_bytes.saturating_add(alloc_size);
                    }
                    VDIR => {
                        if let Some(visited) = visited_dirs {
                            if file_id != 0 && !visited.insert(file_id) {
                                continue;
                            }
                        }
                        out.subdirs
                            .push(dir_path.join(OsStr::from_bytes(name_bytes)));
                    }
                    VLNK => {
                        out.skipped_symlinks += 1;
                    }
                    _ => {}
                }
            }
        }

        unsafe {
            libc::close(fd);
        }

        out
    }

    struct FastFrame {
        fd: Option<libc::c_int>,
        name: CString,
        pending_children: Vec<CString>,
    }

    fn build_stack_path(
        root: &Path,
        stack: &[FastFrame],
        cur_name: Option<&[u8]>,
        leaf: Option<&[u8]>,
    ) -> PathBuf {
        let mut p = root.to_path_buf();
        for frame in stack.iter().skip(1) {
            p.push(OsStr::from_bytes(frame.name.as_bytes()));
        }
        if let Some(cn) = cur_name {
            p.push(OsStr::from_bytes(cn));
        }
        if let Some(lf) = leaf {
            p.push(OsStr::from_bytes(lf));
        }
        p
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_fd_fast<F>(
        fd: libc::c_int,
        root_dev: u64,
        buf: &mut [u8],
        hardlinks: &ShardedInodeSet,
        visited_dirs: Option<&ShardedInodeSet>,
        cancel: Option<&AtomicBool>,
        out: &mut FastSubtreeSummary,
        pending_children: &mut Vec<CString>,
        make_path: F,
    ) where
        F: Fn(Option<&[u8]>) -> PathBuf,
    {
        let mut attr_list = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_NAME
                | ATTR_CMN_DEVID
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_FILEID
                | ATTR_CMN_ERROR,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE,
            forkattr: 0,
        };

        loop {
            if let Some(c) = cancel {
                if c.load(Ordering::Relaxed) {
                    out.complete = false;
                    break;
                }
            }

            let ret = unsafe {
                getattrlistbulk(
                    fd,
                    &mut attr_list,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                    FSOPT_NOFOLLOW,
                )
            };
            if ret < 0 {
                let err = std::io::Error::last_os_error();
                out.complete = false;
                if out.errors.len() < 10_000 {
                    out.errors.push(AccessError {
                        path: make_path(None).display().to_string(),
                        reason: classify_errno(err.raw_os_error()),
                        detail: err.to_string(),
                    });
                }
                break;
            }
            if ret == 0 {
                break;
            }

            let count = ret as usize;
            let mut offset = 0usize;
            for _ in 0..count {
                if offset + 4 > buf.len() {
                    break;
                }
                let entry_start = offset;
                let entry_len = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(entry_start) as *const u32)
                } as usize;
                if entry_len == 0 || entry_start + entry_len > buf.len() {
                    break;
                }
                offset += entry_len;

                let mut cursor = entry_start + 4;
                if cursor + std::mem::size_of::<AttributeSet>() > entry_start + entry_len {
                    continue;
                }
                let returned = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const AttributeSet)
                };
                cursor += std::mem::size_of::<AttributeSet>();

                let mut name_slice: Option<&[u8]> = None;
                let mut dev_id: u64 = root_dev;
                let mut obj_type: u32 = 0;
                let mut file_id: u64 = 0;
                let mut entry_err: u32 = 0;

                if returned.commonattr & ATTR_CMN_NAME != 0 {
                    let ref_pos = cursor;
                    let aref = unsafe {
                        std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const AttrReference)
                    };
                    cursor += std::mem::size_of::<AttrReference>();
                    let name_start = (ref_pos as isize + aref.data_offset as isize) as usize;
                    let name_end = name_start.saturating_add(aref.length as usize);
                    if name_start >= entry_start && name_end <= entry_start + entry_len {
                        name_slice = Some(strip_nul(&buf[name_start..name_end]));
                    }
                }
                if returned.commonattr & ATTR_CMN_DEVID != 0 {
                    let d =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const i32) };
                    dev_id = d as u32 as u64;
                    cursor += 4;
                }
                if returned.commonattr & ATTR_CMN_OBJTYPE != 0 {
                    obj_type =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }
                if returned.commonattr & ATTR_CMN_FILEID != 0 {
                    file_id =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u64) };
                    cursor += 8;
                }
                if returned.commonattr & ATTR_CMN_ERROR != 0 {
                    entry_err =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }

                let mut link_count: u32 = 1;
                let mut alloc_size: u64 = 0;

                if returned.fileattr & ATTR_FILE_LINKCOUNT != 0 {
                    link_count =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const u32) };
                    cursor += 4;
                }
                if returned.fileattr & ATTR_FILE_ALLOCSIZE != 0 {
                    let v =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(cursor) as *const i64) };
                    alloc_size = v.max(0) as u64;
                    let _ = cursor;
                }

                let Some(name_bytes) = name_slice else {
                    continue;
                };
                if name_bytes == b"." || name_bytes == b".." {
                    continue;
                }

                if entry_err != 0 {
                    out.complete = false;
                    if out.errors.len() < 10_000 {
                        let err = std::io::Error::from_raw_os_error(entry_err as i32);
                        out.errors.push(AccessError {
                            path: make_path(Some(name_bytes)).display().to_string(),
                            reason: classify_errno(Some(entry_err as i32)),
                            detail: err.to_string(),
                        });
                    }
                    continue;
                }

                if dev_id != root_dev {
                    out.skipped_other_volumes += 1;
                    continue;
                }

                match obj_type {
                    VREG => {
                        out.file_count = out.file_count.saturating_add(1);
                        if link_count > 1 && file_id != 0 && !hardlinks.insert(file_id) {
                            out.hardlink_dedup_count += 1;
                            continue;
                        }
                        out.allocated_bytes = out.allocated_bytes.saturating_add(alloc_size);
                    }
                    VDIR => {
                        if let Some(visited) = visited_dirs {
                            if file_id != 0 && !visited.insert(file_id) {
                                continue;
                            }
                        }
                        out.dir_count = out.dir_count.saturating_add(1);
                        if let Ok(cname) = CString::new(name_bytes) {
                            pending_children.push(cname);
                        }
                    }
                    VLNK => {
                        out.skipped_symlinks += 1;
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn fast_sum_subtree(
        dir_path: &Path,
        root_dev: u64,
        buf: &mut [u8],
        hardlinks: &ShardedInodeSet,
        visited_dirs: Option<&ShardedInodeSet>,
        cancel: Option<&AtomicBool>,
    ) -> FastSubtreeSummary {
        let mut out = FastSubtreeSummary {
            complete: true,
            ..FastSubtreeSummary::default()
        };

        if let Some(c) = cancel {
            if c.load(Ordering::Relaxed) {
                out.complete = false;
                return out;
            }
        }

        let Ok(cpath) = CString::new(dir_path.as_os_str().as_bytes()) else {
            out.complete = false;
            out.errors.push(AccessError {
                path: dir_path.display().to_string(),
                reason: "invalid_path".to_string(),
                detail: "Path contains interior NUL byte".to_string(),
            });
            return out;
        };

        let root_fd = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if root_fd < 0 {
            let err = std::io::Error::last_os_error();
            out.complete = false;
            out.errors.push(AccessError {
                path: dir_path.display().to_string(),
                reason: classify_errno(err.raw_os_error()),
                detail: err.to_string(),
            });
            return out;
        }

        let mut root_children: Vec<CString> = Vec::new();
        scan_fd_fast(
            root_fd,
            root_dev,
            buf,
            hardlinks,
            visited_dirs,
            cancel,
            &mut out,
            &mut root_children,
            |leaf| match leaf {
                Some(lf) => dir_path.join(OsStr::from_bytes(lf)),
                None => dir_path.to_path_buf(),
            },
        );

        if root_children.is_empty() {
            unsafe {
                libc::close(root_fd);
            }
            return out;
        }

        let mut stack: Vec<FastFrame> = Vec::with_capacity(16);
        stack.push(FastFrame {
            fd: Some(root_fd),
            name: CString::default(),
            pending_children: root_children,
        });
        let mut open_fds: usize = 1;

        const OPEN_FLAGS: libc::c_int =
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;

        while let Some(top) = stack.last_mut() {
            if let Some(c) = cancel {
                if c.load(Ordering::Relaxed) {
                    out.complete = false;
                    break;
                }
            }

            let Some(child_name) = top.pending_children.pop() else {
                let popped = stack.pop().unwrap();
                if let Some(fd) = popped.fd {
                    unsafe {
                        libc::close(fd);
                    }
                    open_fds = open_fds.saturating_sub(1);
                }
                continue;
            };

            let parent_has_more = !top.pending_children.is_empty();
            let parent_fd = top.fd;

            let mut child_fd = if let Some(pfd) = parent_fd {
                unsafe { libc::openat(pfd, child_name.as_ptr(), OPEN_FLAGS) }
            } else {
                let child_path =
                    build_stack_path(dir_path, &stack, Some(child_name.as_bytes()), None);
                match CString::new(child_path.as_os_str().as_bytes()) {
                    Ok(cp) => unsafe { libc::open(cp.as_ptr(), OPEN_FLAGS) },
                    Err(_) => {
                        out.complete = false;
                        continue;
                    }
                }
            };

            let mut open_err = if child_fd < 0 {
                Some(std::io::Error::last_os_error())
            } else {
                None
            };

            // If parent has no remaining children to open, close its fd immediately.
            if !parent_has_more {
                if let Some(top_mut) = stack.last_mut() {
                    if let Some(pfd) = top_mut.fd.take() {
                        unsafe {
                            libc::close(pfd);
                        }
                        open_fds = open_fds.saturating_sub(1);
                    }
                }
            }

            // If we ever hit EMFILE/ENFILE under concurrent workers, release stacked parent fds and retry via path open.
            if child_fd < 0 {
                let raw = open_err.as_ref().and_then(|e| e.raw_os_error());
                if raw == Some(libc::EMFILE) || raw == Some(libc::ENFILE) {
                    for frame in stack.iter_mut() {
                        if let Some(fd) = frame.fd.take() {
                            unsafe {
                                libc::close(fd);
                            }
                            open_fds = open_fds.saturating_sub(1);
                        }
                    }
                    let child_path =
                        build_stack_path(dir_path, &stack, Some(child_name.as_bytes()), None);
                    if let Ok(cp) = CString::new(child_path.as_os_str().as_bytes()) {
                        child_fd = unsafe { libc::open(cp.as_ptr(), OPEN_FLAGS) };
                        if child_fd < 0 {
                            open_err = Some(std::io::Error::last_os_error());
                        }
                    }
                }
                if child_fd < 0 {
                    let final_err = open_err.unwrap_or_else(std::io::Error::last_os_error);
                    out.complete = false;
                    if out.errors.len() < 10_000 {
                        let child_path =
                            build_stack_path(dir_path, &stack, Some(child_name.as_bytes()), None);
                        out.errors.push(AccessError {
                            path: child_path.display().to_string(),
                            reason: classify_errno(final_err.raw_os_error()),
                            detail: final_err.to_string(),
                        });
                    }
                    continue;
                }
            }

            let mut sub_children: Vec<CString> = Vec::new();
            scan_fd_fast(
                child_fd,
                root_dev,
                buf,
                hardlinks,
                visited_dirs,
                cancel,
                &mut out,
                &mut sub_children,
                |leaf| build_stack_path(dir_path, &stack, Some(child_name.as_bytes()), leaf),
            );

            if sub_children.is_empty() {
                unsafe {
                    libc::close(child_fd);
                }
            } else if stack.len() < MAX_OPEN_FDS && open_fds < MAX_OPEN_FDS {
                open_fds += 1;
                stack.push(FastFrame {
                    fd: Some(child_fd),
                    name: child_name,
                    pending_children: sub_children,
                });
            } else {
                unsafe {
                    libc::close(child_fd);
                }
                stack.push(FastFrame {
                    fd: None,
                    name: child_name,
                    pending_children: sub_children,
                });
            }
        }

        // Ensure no fds leak if loop exited early due to cancellation.
        for frame in stack {
            if let Some(fd) = frame.fd {
                unsafe {
                    libc::close(fd);
                }
            }
        }

        out
    }
}

#[cfg(not(target_os = "macos"))]
mod fallback_scan {
    use super::*;
    use std::fs;

    pub fn scan_dir_entries(
        dir_path: &Path,
        root_dev: u64,
        _buf: &mut [u8],
        hardlinks: &ShardedInodeSet,
        visited_dirs: Option<&ShardedInodeSet>,
    ) -> DirDirectScan {
        let mut out = DirDirectScan {
            self_allocated_bytes: 0,
            direct_file_count: 0,
            small_file_count: 0,
            top_files: Vec::new(),
            subdirs: Vec::new(),
            errors: Vec::new(),
            skipped_other_volumes: 0,
            skipped_symlinks: 0,
            hardlink_dedup_count: 0,
            complete: true,
        };
        let entries = match fs::read_dir(dir_path) {
            Ok(e) => e,
            Err(err) => {
                out.complete = false;
                out.errors.push(AccessError {
                    path: dir_path.display().to_string(),
                    reason: classify_errno(err.raw_os_error()),
                    detail: err.to_string(),
                });
                return out;
            }
        };
        for entry in entries.flatten() {
            let child_path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let meta = match fs::symlink_metadata(&child_path) {
                Ok(m) => m,
                Err(err) => {
                    out.complete = false;
                    out.errors.push(AccessError {
                        path: child_path.display().to_string(),
                        reason: classify_errno(err.raw_os_error()),
                        detail: err.to_string(),
                    });
                    continue;
                }
            };
            if meta.dev() != root_dev {
                out.skipped_other_volumes += 1;
                continue;
            }
            let ft = meta.file_type();
            if ft.is_symlink() {
                out.skipped_symlinks += 1;
                continue;
            }
            if ft.is_dir() {
                if let Some(visited) = visited_dirs {
                    if meta.ino() != 0 && !visited.insert(meta.ino()) {
                        continue;
                    }
                }
                out.subdirs.push(RawSubdir {
                    name,
                    path: child_path,
                    dev: meta.dev(),
                    ino: meta.ino(),
                    mtime_secs: meta.mtime(),
                });
            } else if ft.is_file() {
                let alloc = meta.blocks().saturating_mul(512);
                out.direct_file_count = out.direct_file_count.saturating_add(1);
                if alloc <= SMALL_FILE_BYTES {
                    out.small_file_count = out.small_file_count.saturating_add(1);
                }
                if meta.nlink() > 1 && meta.ino() != 0 {
                    if !hardlinks.insert(meta.ino()) {
                        out.hardlink_dedup_count += 1;
                        continue;
                    }
                }
                out.self_allocated_bytes = out.self_allocated_bytes.saturating_add(alloc);
                insert_top_file(
                    &mut out.top_files,
                    FileEntry {
                        name,
                        allocated_bytes: alloc,
                        logical_bytes: meta.len(),
                        mtime_secs: meta.mtime(),
                    },
                );
            }
        }
        out.top_files
            .sort_unstable_by_key(|a| std::cmp::Reverse(a.allocated_bytes));
        out
    }

    pub fn fast_scan_single_dir(
        dir_path: &Path,
        root_dev: u64,
        _buf: &mut [u8],
        hardlinks: &ShardedInodeSet,
        visited_dirs: Option<&ShardedInodeSet>,
    ) -> FastSingleDirScan {
        let mut out = FastSingleDirScan {
            complete: true,
            ..FastSingleDirScan::default()
        };
        let entries = match fs::read_dir(dir_path) {
            Ok(e) => e,
            Err(err) => {
                out.complete = false;
                out.errors.push(AccessError {
                    path: dir_path.display().to_string(),
                    reason: classify_errno(err.raw_os_error()),
                    detail: err.to_string(),
                });
                return out;
            }
        };
        for entry in entries.flatten() {
            let child_path = entry.path();
            let meta = match fs::symlink_metadata(&child_path) {
                Ok(m) => m,
                Err(err) => {
                    out.complete = false;
                    if out.errors.len() < 10_000 {
                        out.errors.push(AccessError {
                            path: child_path.display().to_string(),
                            reason: classify_errno(err.raw_os_error()),
                            detail: err.to_string(),
                        });
                    }
                    continue;
                }
            };
            if meta.dev() != root_dev {
                out.skipped_other_volumes += 1;
                continue;
            }
            let ft = meta.file_type();
            if ft.is_symlink() {
                out.skipped_symlinks += 1;
                continue;
            }
            if ft.is_dir() {
                if let Some(visited) = visited_dirs {
                    if meta.ino() != 0 && !visited.insert(meta.ino()) {
                        continue;
                    }
                }
                out.subdirs.push(child_path);
            } else if ft.is_file() {
                let alloc = meta.blocks().saturating_mul(512);
                out.file_count = out.file_count.saturating_add(1);
                if meta.nlink() > 1 && meta.ino() != 0 {
                    if !hardlinks.insert(meta.ino()) {
                        out.hardlink_dedup_count += 1;
                        continue;
                    }
                }
                out.allocated_bytes = out.allocated_bytes.saturating_add(alloc);
            }
        }
        out
    }

    pub fn fast_sum_subtree(
        dir_path: &Path,
        root_dev: u64,
        _buf: &mut [u8],
        hardlinks: &ShardedInodeSet,
        visited_dirs: Option<&ShardedInodeSet>,
        cancel: Option<&AtomicBool>,
    ) -> FastSubtreeSummary {
        let mut out = FastSubtreeSummary {
            complete: true,
            ..FastSubtreeSummary::default()
        };
        let mut stack = vec![dir_path.to_path_buf()];
        while let Some(cur) = stack.pop() {
            if let Some(c) = cancel {
                if c.load(Ordering::Relaxed) {
                    out.complete = false;
                    break;
                }
            }
            let entries = match fs::read_dir(&cur) {
                Ok(e) => e,
                Err(err) => {
                    out.complete = false;
                    if out.errors.len() < 10_000 {
                        out.errors.push(AccessError {
                            path: cur.display().to_string(),
                            reason: classify_errno(err.raw_os_error()),
                            detail: err.to_string(),
                        });
                    }
                    continue;
                }
            };
            for entry in entries.flatten() {
                let child_path = entry.path();
                let meta = match fs::symlink_metadata(&child_path) {
                    Ok(m) => m,
                    Err(err) => {
                        out.complete = false;
                        if out.errors.len() < 10_000 {
                            out.errors.push(AccessError {
                                path: child_path.display().to_string(),
                                reason: classify_errno(err.raw_os_error()),
                                detail: err.to_string(),
                            });
                        }
                        continue;
                    }
                };
                if meta.dev() != root_dev {
                    out.skipped_other_volumes += 1;
                    continue;
                }
                let ft = meta.file_type();
                if ft.is_symlink() {
                    out.skipped_symlinks += 1;
                    continue;
                }
                if ft.is_dir() {
                    if let Some(visited) = visited_dirs {
                        if meta.ino() != 0 && !visited.insert(meta.ino()) {
                            continue;
                        }
                    }
                    out.dir_count = out.dir_count.saturating_add(1);
                    stack.push(child_path);
                } else if ft.is_file() {
                    let alloc = meta.blocks().saturating_mul(512);
                    out.file_count = out.file_count.saturating_add(1);
                    if meta.nlink() > 1 && meta.ino() != 0 {
                        if !hardlinks.insert(meta.ino()) {
                            out.hardlink_dedup_count += 1;
                            continue;
                        }
                    }
                    out.allocated_bytes = out.allocated_bytes.saturating_add(alloc);
                }
            }
        }
        out
    }
}

pub fn scan_single_dir(
    dir_path: &Path,
    root_dev: u64,
    buf: &mut [u8],
    hardlinks: &ShardedInodeSet,
    visited_dirs: Option<&ShardedInodeSet>,
) -> DirDirectScan {
    #[cfg(target_os = "macos")]
    {
        macos_bulk::scan_dir_entries(dir_path, root_dev, buf, hardlinks, visited_dirs)
    }
    #[cfg(not(target_os = "macos"))]
    {
        fallback_scan::scan_dir_entries(dir_path, root_dev, buf, hardlinks, visited_dirs)
    }
}

pub fn fast_sum_subtree(
    dir_path: &Path,
    root_dev: u64,
    buf: &mut [u8],
    hardlinks: &ShardedInodeSet,
    visited_dirs: Option<&ShardedInodeSet>,
    cancel: Option<&AtomicBool>,
) -> FastSubtreeSummary {
    #[cfg(target_os = "macos")]
    {
        macos_bulk::fast_sum_subtree(dir_path, root_dev, buf, hardlinks, visited_dirs, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        fallback_scan::fast_sum_subtree(dir_path, root_dev, buf, hardlinks, visited_dirs, cancel)
    }
}

fn fast_scan_single_dir(
    dir_path: &Path,
    root_dev: u64,
    buf: &mut [u8],
    hardlinks: &ShardedInodeSet,
    visited_dirs: Option<&ShardedInodeSet>,
) -> FastSingleDirScan {
    #[cfg(target_os = "macos")]
    {
        macos_bulk::fast_scan_single_dir(dir_path, root_dev, buf, hardlinks, visited_dirs)
    }
    #[cfg(not(target_os = "macos"))]
    {
        fallback_scan::fast_scan_single_dir(dir_path, root_dev, buf, hardlinks, visited_dirs)
    }
}

fn insert_top_file(list: &mut Vec<FileEntry>, entry: FileEntry) {
    if entry.allocated_bytes == 0 {
        return;
    }
    if list.len() < MAX_TOP_FILES_PER_DIR {
        list.push(entry);
        return;
    }
    if let Some((min_idx, min_item)) = list
        .iter()
        .enumerate()
        .min_by_key(|(_, f)| f.allocated_bytes)
    {
        if entry.allocated_bytes > min_item.allocated_bytes {
            list[min_idx] = entry;
        }
    }
}

fn classify_errno(code: Option<i32>) -> String {
    match code {
        Some(libc::EACCES) | Some(libc::EPERM) => "permission_denied".to_string(),
        Some(libc::ENOENT) => "not_found".to_string(),
        Some(libc::ENOTDIR) => "not_a_directory".to_string(),
        Some(libc::ELOOP) => "symlink_loop".to_string(),
        _ => "io_error".to_string(),
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct LiveTopEntry {
    pub node_id: u32,
    pub name: String,
    pub path: String,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub dir_count: u64,
    pub aggregated: bool,
}

#[derive(Debug, Clone)]
pub struct LiveScanPreview {
    pub root_path: String,
    pub root_name: String,
    pub root_self_bytes: u64,
    pub total_allocated_bytes: u64,
    pub total_dirs: u64,
    pub total_files: u64,
    pub error_count: usize,
    pub elapsed_ms: u64,
    pub children: Vec<LiveTopEntry>,
    pub root_top_files: Vec<FileEntry>,
}

/// Convert a progressive `LiveScanPreview` into a valid depth-1 `ViewPayload` so the UI can
/// render a live Space Map during a full scan using the exact same `ViewPayload` schema.
pub fn build_live_view_payload(
    preview: &LiveScanPreview,
    volume: VolumeSummary,
    ledger: Option<PhysicalLedger>,
    include_cloud: bool,
    summarize_small: bool,
) -> ViewPayload {
    #[derive(Clone, Copy)]
    enum LiveCand {
        Dir(usize, u64),
        File(usize, u64),
    }

    let base_root = preview.root_path.trim_end_matches('/');
    let mut candidates: Vec<LiveCand> =
        Vec::with_capacity(preview.children.len() + preview.root_top_files.len());
    for (idx, child) in preview.children.iter().enumerate() {
        if child.allocated_bytes > 0 {
            candidates.push(LiveCand::Dir(idx, child.allocated_bytes));
        }
    }
    let mut top_files_sum = 0u64;
    for (idx, f) in preview.root_top_files.iter().enumerate() {
        if f.allocated_bytes > 0 {
            top_files_sum = top_files_sum.saturating_add(f.allocated_bytes);
            candidates.push(LiveCand::File(idx, f.allocated_bytes));
        }
    }
    candidates.sort_unstable_by(|a, b| {
        let sa = match a {
            LiveCand::Dir(_, s) | LiveCand::File(_, s) => *s,
        };
        let sb = match b {
            LiveCand::Dir(_, s) | LiveCand::File(_, s) => *s,
        };
        sb.cmp(&sa)
    });

    const MAX_LIVE_ITEMS: usize = 48;
    let min_bytes = ((preview.total_allocated_bytes as f64) * 0.002) as u64;
    let mut other_bytes = preview.root_self_bytes.saturating_sub(top_files_sum);
    let mut other_files = 0u64;
    let mut other_dirs = 0u64;
    let mut tree_children: Vec<TreemapNodeView> =
        Vec::with_capacity(candidates.len().min(MAX_LIVE_ITEMS) + 1);

    for cand in candidates {
        let size = match cand {
            LiveCand::Dir(_, s) | LiveCand::File(_, s) => s,
        };
        let keep =
            tree_children.len() < MAX_LIVE_ITEMS && (size >= min_bytes || tree_children.len() < 4);
        if keep {
            match cand {
                LiveCand::Dir(idx, _) => {
                    let c = &preview.children[idx];
                    tree_children.push(TreemapNodeView {
                        key: format!("dir:{}", c.node_id),
                        node_id: Some(c.node_id),
                        name: c.name.clone(),
                        folded_segments: Vec::new(),
                        path: c.path.clone(),
                        kind: TreeItemKind::Directory,
                        allocated_bytes: c.allocated_bytes,
                        file_count: c.file_count,
                        dir_count: c.dir_count,
                        mtime_secs: 0,
                        complete: false,
                        aggregated: c.aggregated,
                        children: Vec::new(),
                    });
                }
                LiveCand::File(idx, _) => {
                    let f = &preview.root_top_files[idx];
                    let fpath = if base_root.is_empty() {
                        format!("/{}", f.name)
                    } else {
                        format!("{}/{}", base_root, f.name)
                    };
                    tree_children.push(TreemapNodeView {
                        key: format!("file:0:{}", f.name),
                        node_id: None,
                        name: f.name.clone(),
                        folded_segments: Vec::new(),
                        path: fpath,
                        kind: TreeItemKind::File,
                        allocated_bytes: f.allocated_bytes,
                        file_count: 1,
                        dir_count: 0,
                        mtime_secs: f.mtime_secs,
                        complete: true,
                        aggregated: false,
                        children: Vec::new(),
                    });
                }
            }
        } else {
            match cand {
                LiveCand::Dir(idx, s) => {
                    let c = &preview.children[idx];
                    other_bytes = other_bytes.saturating_add(s);
                    other_files = other_files.saturating_add(c.file_count);
                    other_dirs = other_dirs.saturating_add(1).saturating_add(c.dir_count);
                }
                LiveCand::File(_, s) => {
                    other_bytes = other_bytes.saturating_add(s);
                    other_files = other_files.saturating_add(1);
                }
            }
        }
    }

    if other_bytes > 0 && (other_bytes >= min_bytes || tree_children.is_empty()) {
        let label = if other_dirs > 0 {
            "其余项目 · 汇总".to_string()
        } else {
            "零散文件 · 汇总".to_string()
        };
        tree_children.push(TreemapNodeView {
            key: "summary:0".to_string(),
            node_id: None,
            name: label,
            folded_segments: Vec::new(),
            path: preview.root_path.clone(),
            kind: TreeItemKind::Summary,
            allocated_bytes: other_bytes,
            file_count: other_files,
            dir_count: other_dirs,
            mtime_secs: 0,
            complete: false,
            aggregated: false,
            children: Vec::new(),
        });
    }

    let denom = preview.total_allocated_bytes.max(1) as f64;
    let mut direct_rows: Vec<DiskRowItem> =
        Vec::with_capacity(preview.children.len() + preview.root_top_files.len());
    for c in &preview.children {
        if c.allocated_bytes == 0 {
            continue;
        }
        direct_rows.push(DiskRowItem {
            key: format!("dir:{}", c.node_id),
            node_id: Some(c.node_id),
            name: c.name.clone(),
            path: c.path.clone(),
            kind: TreeItemKind::Directory,
            allocated_bytes: c.allocated_bytes,
            share_pct: (c.allocated_bytes as f64 / denom) * 100.0,
            file_count: c.file_count,
            dir_count: c.dir_count,
            mtime_secs: 0,
            complete: false,
            aggregated: c.aggregated,
        });
    }
    let mut largest_files: Vec<DiskRowItem> = Vec::with_capacity(preview.root_top_files.len());
    for f in &preview.root_top_files {
        if f.allocated_bytes == 0 {
            continue;
        }
        let fpath = if base_root.is_empty() {
            format!("/{}", f.name)
        } else {
            format!("{}/{}", base_root, f.name)
        };
        let row = DiskRowItem {
            key: format!("file:0:{}", f.name),
            node_id: None,
            name: f.name.clone(),
            path: fpath,
            kind: TreeItemKind::File,
            allocated_bytes: f.allocated_bytes,
            share_pct: (f.allocated_bytes as f64 / denom) * 100.0,
            file_count: 1,
            dir_count: 0,
            mtime_secs: f.mtime_secs,
            complete: true,
            aggregated: false,
        };
        direct_rows.push(row.clone());
        largest_files.push(row);
    }
    direct_rows.sort_unstable_by_key(|a| std::cmp::Reverse(a.allocated_bytes));
    direct_rows.truncate(200);
    largest_files.sort_unstable_by_key(|a| std::cmp::Reverse(a.allocated_bytes));

    let current_dir_count = preview.total_dirs.saturating_sub(1);
    let tree = TreemapNodeView {
        key: "dir:0".to_string(),
        node_id: Some(0),
        name: preview.root_name.clone(),
        folded_segments: Vec::new(),
        path: preview.root_path.clone(),
        kind: TreeItemKind::Directory,
        allocated_bytes: preview.total_allocated_bytes,
        file_count: preview.total_files,
        dir_count: current_dir_count,
        mtime_secs: 0,
        complete: false,
        aggregated: false,
        children: tree_children,
    };

    ViewPayload {
        root_path: preview.root_path.clone(),
        current_node_id: 0,
        current_path: preview.root_path.clone(),
        current_name: preview.root_name.clone(),
        current_allocated_bytes: preview.total_allocated_bytes,
        current_file_count: preview.total_files,
        current_dir_count,
        current_mtime_secs: 0,
        current_complete: false,
        breadcrumbs: vec![BreadcrumbItem {
            id: 0,
            name: preview.root_name.clone(),
            path: preview.root_path.clone(),
        }],
        volume,
        tree,
        direct_rows,
        largest_files,
        deep_culprits: Vec::new(),
        error_count: preview.error_count,
        last_mode: ScanMode::Full,
        last_duration_ms: preview.elapsed_ms,
        last_dirty_dirs: preview.total_dirs as usize,
        scanned_at_unix: unix_now(),
        total_dirs: preview.total_dirs,
        total_files: preview.total_files,
        cancelled: false,
        include_cloud,
        summarize_small,
        excluded_paths: Vec::new(),
        ledger,
    }
}

struct TopBranchSlot {
    node_id: u32,
    name: String,
    path: String,
    aggregated: bool,
    bytes: AtomicU64,
    files: AtomicU64,
    dirs: AtomicU64,
}

struct FastAggBucket {
    node_id: u32,
    top_slot_idx: Option<usize>,
    allocated_bytes: AtomicU64,
    file_count: AtomicU64,
    dir_count: AtomicU64,
    complete: AtomicBool,
}

enum Job {
    Normal {
        node_id: u32,
        path: PathBuf,
        top_slot_idx: Option<usize>,
    },
    FastDir {
        bucket: Arc<FastAggBucket>,
        path: PathBuf,
    },
}

#[allow(clippy::too_many_arguments)]
fn maybe_emit_live<L>(
    dirs_now: u64,
    files_now: u64,
    bytes_now: u64,
    error_count: &AtomicU64,
    started: Instant,
    root_path: &str,
    root_name: &str,
    root_self_bytes: &AtomicU64,
    root_top_files: &OnceLock<Vec<FileEntry>>,
    top_slots: &OnceLock<Vec<TopBranchSlot>>,
    last_live_emit: &Mutex<Instant>,
    live_cb: &L,
) where
    L: Fn(LiveScanPreview),
{
    if bytes_now == 0 {
        return;
    }
    let Some(slots) = top_slots.get() else {
        return;
    };
    let should_emit = match last_live_emit.try_lock() {
        Ok(mut last) if last.elapsed().as_millis() >= 500 => {
            *last = Instant::now();
            true
        }
        _ => false,
    };
    if !should_emit {
        return;
    }

    let mut children = Vec::with_capacity(slots.len());
    let mut children_bytes_sum = 0u64;
    for s in slots {
        let b = s.bytes.load(Ordering::Relaxed);
        children_bytes_sum = children_bytes_sum.saturating_add(b);
        children.push(LiveTopEntry {
            node_id: s.node_id,
            name: s.name.clone(),
            path: s.path.clone(),
            allocated_bytes: b,
            file_count: s.files.load(Ordering::Relaxed),
            dir_count: s.dirs.load(Ordering::Relaxed),
            aggregated: s.aggregated,
        });
    }
    let root_self = root_self_bytes.load(Ordering::Relaxed);
    let total_bytes = root_self.saturating_add(children_bytes_sum);
    if total_bytes == 0 {
        return;
    }
    let top_files = root_top_files.get().cloned().unwrap_or_default();
    live_cb(LiveScanPreview {
        root_path: root_path.to_string(),
        root_name: root_name.to_string(),
        root_self_bytes: root_self,
        total_allocated_bytes: total_bytes,
        total_dirs: dirs_now,
        total_files: files_now,
        error_count: error_count.load(Ordering::Relaxed) as usize,
        elapsed_ms: started.elapsed().as_millis() as u64,
        children,
        root_top_files: top_files,
    });
}

/// Full parallel scan of `root_path` using macOS `getattrlistbulk`.
pub fn scan_full<F>(
    root_path: &Path,
    options: &ScanOptions,
    fsevent_id: u64,
    progress_cb: F,
) -> Result<ScanSnapshot, String>
where
    F: Fn(ScanProgress) + Send + Sync,
{
    scan_full_with_live(root_path, options, fsevent_id, progress_cb, |_| {})
}

/// Full parallel scan of `root_path` using macOS `getattrlistbulk`, emitting throttled
/// lock-free top-level `LiveScanPreview` snapshots every ~500ms while scanning.
pub fn scan_full_with_live<F, L>(
    root_path: &Path,
    options: &ScanOptions,
    fsevent_id: u64,
    progress_cb: F,
    live_cb: L,
) -> Result<ScanSnapshot, String>
where
    F: Fn(ScanProgress) + Send + Sync,
    L: Fn(LiveScanPreview) + Send + Sync,
{
    let started = Instant::now();
    let canonical = std::fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    let root_meta = std::fs::symlink_metadata(&canonical)
        .map_err(|e| format!("无法访问根目录 {}: {}", canonical.display(), e))?;
    if !root_meta.is_dir() {
        return Err(format!("路径不是目录: {}", canonical.display()));
    }
    let root_dev = root_meta.dev();
    let root_ino = root_meta.ino();
    let root_path_str = canonical.display().to_string();
    let root_name = canonical
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| root_path_str.clone());
    let root_name_str = root_name.clone();

    let root_node = DirNode {
        id: 0,
        parent: None,
        name: root_name,
        dev: root_dev,
        ino: root_ino,
        self_allocated_bytes: 0,
        total_allocated_bytes: 0,
        direct_file_count: 0,
        total_file_count: 0,
        total_dir_count: 0,
        mtime_secs: root_meta.mtime(),
        complete: true,
        alive: true,
        aggregated: false,
        fast_summarized: false,
        self_dir_count: 0,
        children: Vec::new(),
        top_files: Vec::new(),
    };

    let nodes = Arc::new(Mutex::new(vec![root_node]));
    let fast_buckets = Arc::new(Mutex::new(Vec::<Arc<FastAggBucket>>::new()));
    let errors = Arc::new(Mutex::new(Vec::<AccessError>::new()));
    let exclusions = Arc::new(build_exclusions(options.include_cloud, &canonical));
    let excluded_paths = Arc::new(Mutex::new(Vec::<ExcludedEntry>::new()));
    let excluded_seen = Arc::new(Mutex::new(FxHashSet::<String>::default()));
    let summarize_small = options.summarize_small;
    let hardlinks = Arc::new(ShardedInodeSet::new());
    let visited_dirs = Arc::new({
        let s = ShardedInodeSet::new();
        if root_ino != 0 {
            s.insert(root_ino);
        }
        s
    });

    let scanned_dirs = Arc::new(AtomicU64::new(0));
    let scanned_files = Arc::new(AtomicU64::new(0));
    let scanned_bytes = Arc::new(AtomicU64::new(0));
    let error_count = Arc::new(AtomicU64::new(0));
    let skipped_other_volumes = Arc::new(AtomicU64::new(0));
    let skipped_symlinks = Arc::new(AtomicU64::new(0));
    let hardlink_dedup = Arc::new(AtomicU64::new(0));

    let top_slots: Arc<OnceLock<Vec<TopBranchSlot>>> = Arc::new(OnceLock::new());
    let root_self_bytes = Arc::new(AtomicU64::new(0));
    let root_top_files: Arc<OnceLock<Vec<FileEntry>>> = Arc::new(OnceLock::new());

    let injector = Arc::new(Injector::<Job>::new());
    injector.push(Job::Normal {
        node_id: 0,
        path: canonical.clone(),
        top_slot_idx: None,
    });
    let pending = Arc::new(AtomicUsize::new(1));

    let num_workers = options.threads.max(1);
    let mut workers: Vec<Worker<Job>> = (0..num_workers).map(|_| Worker::new_fifo()).collect();
    let stealers: Arc<Vec<_>> = Arc::new(workers.iter().map(|w| w.stealer()).collect());
    let last_emit = Arc::new(Mutex::new(Instant::now()));
    let last_live_emit = Arc::new(Mutex::new(Instant::now()));
    let progress_ref = &progress_cb;
    let live_ref = &live_cb;
    let root_path_ref = root_path_str.as_str();
    let root_name_ref = root_name_str.as_str();

    std::thread::scope(|scope| {
        for _ in 0..num_workers {
            let local = workers.pop().unwrap();
            let injector = Arc::clone(&injector);
            let stealers = Arc::clone(&stealers);
            let pending = Arc::clone(&pending);
            let nodes = Arc::clone(&nodes);
            let fast_buckets = Arc::clone(&fast_buckets);
            let errors = Arc::clone(&errors);
            let exclusions = Arc::clone(&exclusions);
            let excluded_paths = Arc::clone(&excluded_paths);
            let excluded_seen = Arc::clone(&excluded_seen);
            let hardlinks = Arc::clone(&hardlinks);
            let visited_dirs = Arc::clone(&visited_dirs);
            let scanned_dirs = Arc::clone(&scanned_dirs);
            let scanned_files = Arc::clone(&scanned_files);
            let scanned_bytes = Arc::clone(&scanned_bytes);
            let error_count = Arc::clone(&error_count);
            let skipped_other_volumes = Arc::clone(&skipped_other_volumes);
            let skipped_symlinks = Arc::clone(&skipped_symlinks);
            let hardlink_dedup = Arc::clone(&hardlink_dedup);
            let top_slots = Arc::clone(&top_slots);
            let root_self_bytes = Arc::clone(&root_self_bytes);
            let root_top_files = Arc::clone(&root_top_files);
            let last_emit = Arc::clone(&last_emit);
            let last_live_emit = Arc::clone(&last_live_emit);
            let cancel = options.cancel.clone();

            scope.spawn(move || {
                let mut bulk_buf = vec![0u8; 256 * 1024];
                loop {
                    if let Some(ref c) = cancel {
                        if c.load(Ordering::Relaxed) {
                            break;
                        }
                    }

                    let job = local.pop().or_else(|| {
                        loop {
                            match injector.steal_batch_and_pop(&local) {
                                Steal::Success(j) => return Some(j),
                                Steal::Retry => continue,
                                Steal::Empty => break,
                            }
                        }
                        for s in stealers.iter() {
                            loop {
                                match s.steal_batch_and_pop(&local) {
                                    Steal::Success(j) => return Some(j),
                                    Steal::Retry => continue,
                                    Steal::Empty => break,
                                }
                            }
                        }
                        None
                    });

                    let Some(job) = job else {
                        if pending.load(Ordering::Acquire) == 0 {
                            break;
                        }
                        if let Some(ref c) = cancel {
                            if c.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                        std::thread::yield_now();
                        continue;
                    };

                    match job {
                        Job::FastDir { bucket, path } => {
                            let res = fast_scan_single_dir(
                                &path,
                                root_dev,
                                &mut bulk_buf,
                                &hardlinks,
                                Some(&visited_dirs),
                            );

                            if res.allocated_bytes > 0 {
                                bucket
                                    .allocated_bytes
                                    .fetch_add(res.allocated_bytes, Ordering::Relaxed);
                            }
                            if res.file_count > 0 {
                                bucket
                                    .file_count
                                    .fetch_add(res.file_count, Ordering::Relaxed);
                            }
                            let sub_count = res.subdirs.len() as u64;
                            if sub_count > 0 {
                                bucket.dir_count.fetch_add(sub_count, Ordering::Relaxed);
                            }
                            if !res.complete {
                                bucket.complete.store(false, Ordering::Relaxed);
                            }

                            if let Some(slot_idx) = bucket.top_slot_idx {
                                if let Some(slots) = top_slots.get() {
                                    if let Some(slot) = slots.get(slot_idx) {
                                        if res.allocated_bytes > 0 {
                                            slot.bytes
                                                .fetch_add(res.allocated_bytes, Ordering::Relaxed);
                                        }
                                        if res.file_count > 0 {
                                            slot.files.fetch_add(res.file_count, Ordering::Relaxed);
                                        }
                                        if sub_count > 0 {
                                            slot.dirs.fetch_add(sub_count, Ordering::Relaxed);
                                        }
                                    }
                                }
                            }

                            let dirs_now = scanned_dirs.fetch_add(1, Ordering::Relaxed) + 1;
                            let files_now = scanned_files
                                .fetch_add(res.file_count, Ordering::Relaxed)
                                + res.file_count;
                            let bytes_now = scanned_bytes
                                .fetch_add(res.allocated_bytes, Ordering::Relaxed)
                                + res.allocated_bytes;
                            if res.skipped_other_volumes > 0 {
                                skipped_other_volumes
                                    .fetch_add(res.skipped_other_volumes, Ordering::Relaxed);
                            }
                            if res.skipped_symlinks > 0 {
                                skipped_symlinks.fetch_add(res.skipped_symlinks, Ordering::Relaxed);
                            }
                            if res.hardlink_dedup_count > 0 {
                                hardlink_dedup
                                    .fetch_add(res.hardlink_dedup_count, Ordering::Relaxed);
                            }
                            if !res.errors.is_empty() {
                                let added = res.errors.len() as u64;
                                error_count.fetch_add(added, Ordering::Relaxed);
                                let mut err_guard = errors.lock().unwrap();
                                if err_guard.len() < 10_000 {
                                    let remain = 10_000 - err_guard.len();
                                    err_guard.extend(res.errors.into_iter().take(remain));
                                }
                            }

                            if let Some(ref c) = cancel {
                                if c.load(Ordering::Relaxed) {
                                    if !res.subdirs.is_empty() {
                                        bucket.complete.store(false, Ordering::Relaxed);
                                    }
                                    pending.fetch_sub(1, Ordering::AcqRel);
                                    break;
                                }
                            }

                            if !res.subdirs.is_empty() {
                                pending.fetch_add(res.subdirs.len(), Ordering::Release);
                                for (idx, sub_path) in res.subdirs.into_iter().enumerate() {
                                    let nj = Job::FastDir {
                                        bucket: Arc::clone(&bucket),
                                        path: sub_path,
                                    };
                                    if idx % 2 == 1 {
                                        injector.push(nj);
                                    } else {
                                        local.push(nj);
                                    }
                                }
                            }

                            pending.fetch_sub(1, Ordering::AcqRel);

                            if dirs_now & 63 == 0 {
                                if let Ok(mut last) = last_emit.try_lock() {
                                    if last.elapsed().as_millis() >= 120 {
                                        *last = Instant::now();
                                        progress_ref(ScanProgress {
                                            mode: ScanMode::Full,
                                            scanned_dirs: dirs_now,
                                            scanned_files: files_now,
                                            scanned_bytes: bytes_now,
                                            errors: error_count.load(Ordering::Relaxed),
                                            current_path: path.display().to_string(),
                                        });
                                    }
                                }
                            }
                            if dirs_now & 31 == 0 || dirs_now <= 16 {
                                maybe_emit_live(
                                    dirs_now,
                                    files_now,
                                    bytes_now,
                                    &error_count,
                                    started,
                                    root_path_ref,
                                    root_name_ref,
                                    &root_self_bytes,
                                    &root_top_files,
                                    &top_slots,
                                    &last_live_emit,
                                    live_ref,
                                );
                            }
                        }
                        Job::Normal {
                            node_id,
                            path,
                            top_slot_idx,
                        } => {
                            let direct = scan_single_dir(
                                &path,
                                root_dev,
                                &mut bulk_buf,
                                &hardlinks,
                                Some(&visited_dirs),
                            );

                            let dirs_now = scanned_dirs.fetch_add(1, Ordering::Relaxed) + 1;
                            let files_now = scanned_files
                                .fetch_add(direct.direct_file_count as u64, Ordering::Relaxed)
                                + direct.direct_file_count as u64;
                            let bytes_now = scanned_bytes
                                .fetch_add(direct.self_allocated_bytes, Ordering::Relaxed)
                                + direct.self_allocated_bytes;
                            if direct.skipped_other_volumes > 0 {
                                skipped_other_volumes
                                    .fetch_add(direct.skipped_other_volumes, Ordering::Relaxed);
                            }
                            if direct.skipped_symlinks > 0 {
                                skipped_symlinks
                                    .fetch_add(direct.skipped_symlinks, Ordering::Relaxed);
                            }
                            if direct.hardlink_dedup_count > 0 {
                                hardlink_dedup
                                    .fetch_add(direct.hardlink_dedup_count, Ordering::Relaxed);
                            }

                            if !direct.errors.is_empty() {
                                let added = direct.errors.len() as u64;
                                error_count.fetch_add(added, Ordering::Relaxed);
                                let mut err_guard = errors.lock().unwrap();
                                if err_guard.len() < 10_000 {
                                    let remain = 10_000 - err_guard.len();
                                    err_guard.extend(direct.errors.into_iter().take(remain));
                                }
                            }

                            // Filter exclusions outside the global `nodes` lock.
                            let mut kept_subdirs: Vec<RawSubdir> =
                                Vec::with_capacity(direct.subdirs.len());
                            for sub in direct.subdirs {
                                if let Some(reason) = exclusion_reason(&sub.path, &exclusions) {
                                    let path_str = sub.path.display().to_string();
                                    let mut seen = excluded_seen.lock().unwrap();
                                    if seen.insert(path_str.clone()) {
                                        excluded_paths.lock().unwrap().push(ExcludedEntry {
                                            path: path_str,
                                            reason: reason.to_string(),
                                        });
                                    }
                                    continue;
                                }
                                kept_subdirs.push(sub);
                            }

                            if node_id == 0 {
                                root_self_bytes
                                    .store(direct.self_allocated_bytes, Ordering::Relaxed);
                                let _ = root_top_files.set(direct.top_files.clone());
                            } else if let Some(slot_idx) = top_slot_idx {
                                if let Some(slots) = top_slots.get() {
                                    if let Some(slot) = slots.get(slot_idx) {
                                        if direct.self_allocated_bytes > 0 {
                                            slot.bytes.fetch_add(
                                                direct.self_allocated_bytes,
                                                Ordering::Relaxed,
                                            );
                                        }
                                        if direct.direct_file_count > 0 {
                                            slot.files.fetch_add(
                                                direct.direct_file_count as u64,
                                                Ordering::Relaxed,
                                            );
                                        }
                                        if !kept_subdirs.is_empty() {
                                            slot.dirs.fetch_add(
                                                kept_subdirs.len() as u64,
                                                Ordering::Relaxed,
                                            );
                                        }
                                    }
                                }
                            }

                            let mut new_jobs: Vec<Job> = Vec::with_capacity(kept_subdirs.len());
                            let mut new_buckets: Vec<Arc<FastAggBucket>> = Vec::new();
                            let mut init_top_slots = if node_id == 0 {
                                Some(Vec::with_capacity(kept_subdirs.len()))
                            } else {
                                None
                            };
                            {
                                let mut arena = nodes.lock().unwrap();
                                let mut child_ids = Vec::with_capacity(kept_subdirs.len());
                                for sub in kept_subdirs {
                                    let is_fast =
                                        summarize_small && is_known_small_file_component(&sub.name);
                                    let cid = arena.len() as u32;
                                    let child_top_slot = if let Some(ref mut slots) = init_top_slots
                                    {
                                        let slot_idx = slots.len();
                                        slots.push(TopBranchSlot {
                                            node_id: cid,
                                            name: sub.name.clone(),
                                            path: sub.path.display().to_string(),
                                            aggregated: is_fast,
                                            bytes: AtomicU64::new(0),
                                            files: AtomicU64::new(0),
                                            dirs: AtomicU64::new(0),
                                        });
                                        Some(slot_idx)
                                    } else {
                                        top_slot_idx
                                    };
                                    arena.push(DirNode {
                                        id: cid,
                                        parent: Some(node_id),
                                        name: sub.name,
                                        dev: sub.dev,
                                        ino: sub.ino,
                                        self_allocated_bytes: 0,
                                        total_allocated_bytes: 0,
                                        direct_file_count: 0,
                                        total_file_count: 0,
                                        total_dir_count: 0,
                                        self_dir_count: 0,
                                        mtime_secs: sub.mtime_secs,
                                        complete: false,
                                        alive: true,
                                        aggregated: is_fast,
                                        fast_summarized: is_fast,
                                        children: Vec::new(),
                                        top_files: Vec::new(),
                                    });
                                    child_ids.push(cid);
                                    if is_fast {
                                        let bucket = Arc::new(FastAggBucket {
                                            node_id: cid,
                                            top_slot_idx: child_top_slot,
                                            allocated_bytes: AtomicU64::new(0),
                                            file_count: AtomicU64::new(0),
                                            dir_count: AtomicU64::new(0),
                                            complete: AtomicBool::new(true),
                                        });
                                        new_buckets.push(Arc::clone(&bucket));
                                        new_jobs.push(Job::FastDir {
                                            bucket,
                                            path: sub.path,
                                        });
                                    } else {
                                        new_jobs.push(Job::Normal {
                                            node_id: cid,
                                            path: sub.path,
                                            top_slot_idx: child_top_slot,
                                        });
                                    }
                                }
                                if let Some(cur) = arena.get_mut(node_id as usize) {
                                    cur.self_allocated_bytes = direct.self_allocated_bytes;
                                    cur.direct_file_count = direct.direct_file_count;
                                    cur.self_dir_count = 0;
                                    cur.top_files = direct.top_files;
                                    cur.complete = direct.complete;
                                    cur.fast_summarized = false;
                                    cur.aggregated = node_id != 0
                                        && summarize_small
                                        && should_aggregate_dir(
                                            &cur.name,
                                            direct.direct_file_count,
                                            direct.small_file_count,
                                        );
                                    cur.children = child_ids;
                                }
                            }
                            // Publish lock-free top-level slots BEFORE pushing child jobs.
                            if let Some(slots) = init_top_slots {
                                let _ = top_slots.set(slots);
                            }
                            if !new_buckets.is_empty() {
                                fast_buckets.lock().unwrap().extend(new_buckets);
                            }

                            if let Some(ref c) = cancel {
                                if c.load(Ordering::Relaxed) {
                                    pending.fetch_sub(1, Ordering::AcqRel);
                                    break;
                                }
                            }

                            if !new_jobs.is_empty() {
                                pending.fetch_add(new_jobs.len(), Ordering::Release);
                                for (idx, nj) in new_jobs.into_iter().enumerate() {
                                    // Push first few globally when queue is young so idle workers pick up fast.
                                    if idx % 2 == 1 {
                                        injector.push(nj);
                                    } else {
                                        local.push(nj);
                                    }
                                }
                            }

                            pending.fetch_sub(1, Ordering::AcqRel);

                            // Emit throttled progress roughly every 120ms.
                            if dirs_now & 63 == 0 {
                                if let Ok(mut last) = last_emit.try_lock() {
                                    if last.elapsed().as_millis() >= 120 {
                                        *last = Instant::now();
                                        progress_ref(ScanProgress {
                                            mode: ScanMode::Full,
                                            scanned_dirs: dirs_now,
                                            scanned_files: files_now,
                                            scanned_bytes: bytes_now,
                                            errors: error_count.load(Ordering::Relaxed),
                                            current_path: path.display().to_string(),
                                        });
                                    }
                                }
                            }
                            if dirs_now & 31 == 0 || dirs_now <= 16 {
                                maybe_emit_live(
                                    dirs_now,
                                    files_now,
                                    bytes_now,
                                    &error_count,
                                    started,
                                    root_path_ref,
                                    root_name_ref,
                                    &root_self_bytes,
                                    &root_top_files,
                                    &top_slots,
                                    &last_live_emit,
                                    live_ref,
                                );
                            }
                        }
                    }
                }
            });
        }
    });

    let was_cancelled = options
        .cancel
        .as_ref()
        .map(|c| c.load(Ordering::Relaxed))
        .unwrap_or(false);

    let mut nodes = Arc::try_unwrap(nodes)
        .map_err(|_| "internal lock error".to_string())?
        .into_inner()
        .unwrap();
    let fast_buckets = Arc::try_unwrap(fast_buckets)
        .map_err(|_| "internal lock error".to_string())?
        .into_inner()
        .unwrap();
    for bucket in fast_buckets {
        if let Some(cur) = nodes.get_mut(bucket.node_id as usize) {
            cur.self_allocated_bytes = bucket.allocated_bytes.load(Ordering::Relaxed);
            cur.direct_file_count = bucket
                .file_count
                .load(Ordering::Relaxed)
                .min(u32::MAX as u64) as u32;
            cur.self_dir_count = bucket.dir_count.load(Ordering::Relaxed);
            cur.complete = bucket.complete.load(Ordering::Relaxed) && !was_cancelled;
            cur.aggregated = true;
            cur.fast_summarized = true;
            cur.children = Vec::new();
        }
    }
    let errors = Arc::try_unwrap(errors)
        .map_err(|_| "internal lock error".to_string())?
        .into_inner()
        .unwrap();
    let mut excluded_paths = Arc::try_unwrap(excluded_paths)
        .map_err(|_| "internal lock error".to_string())?
        .into_inner()
        .unwrap();
    excluded_paths.sort_by(|a, b| a.path.cmp(&b.path));

    if was_cancelled {
        if let Some(root) = nodes.get_mut(0) {
            root.complete = false;
        }
    }

    let now = unix_now();
    let mut snapshot = ScanSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        root_path: canonical.display().to_string(),
        root_dev,
        fsevent_id,
        scanned_at_unix: now,
        full_verified_at_unix: now,
        include_cloud: options.include_cloud,
        summarize_small: options.summarize_small,
        excluded_paths,
        last_mode: ScanMode::Full,
        last_duration_ms: started.elapsed().as_millis() as u64,
        last_dirty_dirs: nodes.len(),
        nodes,
        errors,
        skipped_other_volumes: skipped_other_volumes.load(Ordering::Relaxed),
        skipped_symlinks: skipped_symlinks.load(Ordering::Relaxed),
        hardlink_dedup_count: hardlink_dedup.load(Ordering::Relaxed),
        cancelled: was_cancelled,
    };
    snapshot.recompute_all_totals();
    snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
    Ok(snapshot)
}
