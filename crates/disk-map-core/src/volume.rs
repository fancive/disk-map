use crate::model::{
    ApfsContainerLedger, ApfsLocalSnapshot, ApfsVolumeEntry, MountedVolume, PhysicalLedger,
    VolumeSummary,
};
use std::ffi::CString;
use std::io::Cursor;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Query volume capacity and compute a clean breakdown aligned with macOS APFS semantics.
pub fn measure_volume(root_path: &Path, scanned_bytes: u64, has_gaps: bool) -> VolumeSummary {
    measure_volume_and_ledger(root_path, scanned_bytes, has_gaps).0
}

/// Query both the physical APFS ledger (on macOS) and the reconciled `VolumeSummary`.
pub fn measure_volume_and_ledger(
    root_path: &Path,
    scanned_bytes: u64,
    has_gaps: bool,
) -> (VolumeSummary, Option<PhysicalLedger>) {
    let canonical = std::fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    let ledger = probe_physical_ledger(&canonical);
    let summary = measure_volume_with_ledger(&canonical, scanned_bytes, has_gaps, ledger.as_ref());
    (summary, ledger)
}

/// Compute `VolumeSummary` using an already-probed `PhysicalLedger` (e.g. from a short-lived cache)
/// without spawning `diskutil`. Falls back cleanly to `statfs` when no matching ledger is available.
pub fn measure_volume_with_ledger(
    root_path: &Path,
    scanned_bytes: u64,
    _has_gaps: bool,
    ledger: Option<&PhysicalLedger>,
) -> VolumeSummary {
    let canonical = std::fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    let (total_bytes, free_bytes, avail_bytes, mount_str, _) = statfs_volume(&canonical);
    let purgeable_bytes = estimate_purgeable_bytes(&canonical);

    if let Some(ledger) = ledger {
        if ledger.same_data_volume {
            let main_container = ledger
                .data_volume_device
                .as_deref()
                .and_then(|dev| {
                    ledger
                        .containers
                        .iter()
                        .find(|c| c.volumes.iter().any(|v| v.device == dev))
                })
                .or_else(|| ledger.containers.iter().max_by_key(|c| c.capacity_bytes));

            if let Some(main) = main_container {
                let total_used = main.capacity_bytes.saturating_sub(main.free_bytes);
                let data_used = ledger
                    .data_volume_used_bytes
                    .unwrap_or(total_used)
                    .min(total_used);
                let clamped_scanned = scanned_bytes.min(data_used);
                let unlocated_bytes = data_used.saturating_sub(clamped_scanned);
                let system_and_other_bytes = total_used.saturating_sub(data_used);
                let system_reserved_bytes = ledger
                    .physical_bytes
                    .saturating_sub(main.capacity_bytes)
                    .max(ledger.layout_remainder_bytes);

                return VolumeSummary {
                    volume_mount: mount_str,
                    total_bytes: ledger.physical_bytes,
                    scanned_bytes: clamped_scanned,
                    unlocated_bytes,
                    system_and_other_bytes,
                    system_reserved_bytes,
                    available_bytes: main.free_bytes,
                    purgeable_bytes,
                    scanned_overcount_bytes: scanned_bytes.saturating_sub(data_used),
                };
            }
        }
    }

    let used_bytes = total_bytes.saturating_sub(free_bytes);
    let system_reserved_bytes = free_bytes.saturating_sub(avail_bytes);
    let clamped_scanned = scanned_bytes.min(used_bytes);
    let remaining_used = used_bytes.saturating_sub(clamped_scanned);

    // Without an APFS container ledger (e.g. exFAT external drive or non-macOS), do not
    // fabricate an unlocated vs. system split; report remaining used bytes honestly.
    let (unlocated_bytes, system_and_other_bytes) = (0, remaining_used);

    VolumeSummary {
        volume_mount: mount_str,
        total_bytes,
        scanned_bytes: clamped_scanned,
        unlocated_bytes,
        system_and_other_bytes,
        system_reserved_bytes,
        available_bytes: avail_bytes,
        purgeable_bytes,
        scanned_overcount_bytes: scanned_bytes.saturating_sub(used_bytes),
    }
}

/// Estimate APFS/macOS purgeable space for the volume containing `path` by comparing
/// `kCFURLVolumeAvailableCapacityForImportantUsageKey` against `kCFURLVolumeAvailableCapacityKey`.
/// Returns `0` if unavailable or on non-macOS platforms.
pub fn estimate_purgeable_bytes(path: &Path) -> u64 {
    #[cfg(target_os = "macos")]
    {
        macos_purgeable::estimate_purgeable_bytes(path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        0
    }
}

/// Discover user-relevant mounted volumes dynamically.
/// On macOS, enumerates mounts via `getfsstat(MNT_NOWAIT)`, filters virtual/system mounts,
/// deduplicates `/System/Volumes/Data` vs `/`, and sorts Data volume first, then internal,
/// then external volumes by `total_bytes` descending.
pub fn list_mounted_volumes() -> Vec<MountedVolume> {
    #[cfg(target_os = "macos")]
    {
        macos_volumes::list_mounted_volumes()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let (total_bytes, _, available_bytes, mount_point, mnt_from) =
            statfs_volume(Path::new("/"));
        vec![MountedVolume {
            mount_point,
            name: "Root".to_string(),
            device: mnt_from,
            fs_type: String::new(),
            total_bytes,
            available_bytes,
            is_internal: true,
            is_data_volume: true,
        }]
    }
}

/// Probe macOS physical disk and APFS container/volume ledger dynamically for `root_path` via `diskutil`.
/// Returns `None` on non-macOS or if `diskutil` fails.
pub fn probe_physical_ledger(root_path: &Path) -> Option<PhysicalLedger> {
    #[cfg(target_os = "macos")]
    {
        macos_ledger::probe_physical_ledger(root_path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = root_path;
        None
    }
}

/// Extract the whole-disk identifier (e.g. `"disk4"`) from a BSD slice/volume/snapshot device
/// identifier (e.g. `"disk4s2"`, `"/dev/disk5s1"`, `"disk3s1s1"`, or `"disk0"`).
pub(crate) fn whole_disk_from_slice(dev: &str) -> Option<String> {
    let trimmed = dev.strip_prefix("/dev/").unwrap_or(dev).trim();
    let rest = trimmed.strip_prefix("disk")?;
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let mut rem = &rest[digits_len..];
    while !rem.is_empty() {
        let after_s = rem.strip_prefix('s')?;
        let seg_digits = after_s.bytes().take_while(|b| b.is_ascii_digit()).count();
        if seg_digits == 0 {
            return None;
        }
        rem = &after_s[seg_digits..];
    }
    Some(format!("disk{}", &rest[..digits_len]))
}

fn plist_u64(val: &plist::Value) -> Option<u64> {
    val.as_unsigned_integer()
        .or_else(|| val.as_signed_integer().and_then(|v| u64::try_from(v).ok()))
}

fn plist_date_string(val: &plist::Value) -> Option<String> {
    if let Some(d) = val.as_date() {
        return Some(d.to_xml_format());
    }
    if let Some(s) = val.as_string() {
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(n) = plist_u64(val) {
        return Some(n.to_string());
    }
    None
}

/// Parse the XML plist output of `diskutil apfs listSnapshots <dev> -plist`.
pub(crate) fn parse_apfs_snapshots_plist(xml: &[u8]) -> Vec<ApfsLocalSnapshot> {
    let Ok(val) = plist::Value::from_reader_xml(Cursor::new(xml)) else {
        return Vec::new();
    };
    let Some(dict) = val.as_dictionary() else {
        return Vec::new();
    };
    let Some(raw_snaps) = dict.get("Snapshots").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut out = Vec::with_capacity(raw_snaps.len());
    for entry in raw_snaps {
        let Some(d) = entry.as_dictionary() else {
            continue;
        };
        let Some(name) = d
            .get("SnapshotName")
            .and_then(|v| v.as_string())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let xid = d.get("SnapshotXID").and_then(plist_u64).unwrap_or(0);
        let date = d
            .get("CreationTimestamp")
            .and_then(plist_date_string)
            .or_else(|| d.get("Timestamp").and_then(plist_date_string))
            .unwrap_or_default();
        let purgeable = d
            .get("Purgeable")
            .and_then(|v| v.as_boolean())
            .unwrap_or(false);
        out.push(ApfsLocalSnapshot {
            name: name.to_string(),
            xid,
            date,
            purgeable,
        });
    }
    out
}

#[cfg(target_os = "macos")]
mod macos_purgeable {
    use std::ffi::c_void;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    type CFAllocatorRef = *const c_void;
    type CFURLRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type CFNumberRef = *const c_void;
    type CFErrorRef = *const c_void;
    type CFIndex = isize;
    type Boolean = u8;

    const K_CF_NUMBER_SINT64_TYPE: CFIndex = 4;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFAllocatorDefault: CFAllocatorRef;
        static kCFURLVolumeAvailableCapacityKey: CFStringRef;
        static kCFURLVolumeAvailableCapacityForImportantUsageKey: CFStringRef;

        fn CFURLCreateFromFileSystemRepresentation(
            allocator: CFAllocatorRef,
            buffer: *const u8,
            buf_len: CFIndex,
            is_directory: Boolean,
        ) -> CFURLRef;

        fn CFURLCopyResourcePropertyForKey(
            url: CFURLRef,
            key: CFStringRef,
            property_value_type_ref_ptr: *mut CFTypeRef,
            error: *mut CFErrorRef,
        ) -> Boolean;

        fn CFNumberGetValue(
            number: CFNumberRef,
            the_type: CFIndex,
            value_ptr: *mut c_void,
        ) -> Boolean;

        fn CFRelease(cf: CFTypeRef);
    }

    unsafe fn copy_capacity_u64(url: CFURLRef, key: CFStringRef) -> Option<u64> {
        let mut value_ref: CFTypeRef = std::ptr::null();
        let mut error_ref: CFErrorRef = std::ptr::null();
        let ok = CFURLCopyResourcePropertyForKey(url, key, &mut value_ref, &mut error_ref);
        if !error_ref.is_null() {
            CFRelease(error_ref);
        }
        if ok == 0 || value_ref.is_null() {
            if !value_ref.is_null() {
                CFRelease(value_ref);
            }
            return None;
        }
        let mut out_val: i64 = 0;
        let got = CFNumberGetValue(
            value_ref,
            K_CF_NUMBER_SINT64_TYPE,
            (&mut out_val as *mut i64).cast::<c_void>(),
        );
        CFRelease(value_ref);
        if got == 0 || out_val < 0 {
            None
        } else {
            Some(out_val as u64)
        }
    }

    pub fn estimate_purgeable_bytes(path: &Path) -> u64 {
        let bytes = path.as_os_str().as_bytes();
        if bytes.is_empty() {
            return 0;
        }
        let is_dir: Boolean = if path.is_dir() { 1 } else { 0 };
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(
                kCFAllocatorDefault,
                bytes.as_ptr(),
                bytes.len() as CFIndex,
                is_dir,
            );
            if url.is_null() {
                return 0;
            }
            let important =
                copy_capacity_u64(url, kCFURLVolumeAvailableCapacityForImportantUsageKey);
            let regular = copy_capacity_u64(url, kCFURLVolumeAvailableCapacityKey);
            CFRelease(url);

            match (important, regular) {
                (Some(imp), Some(reg)) => imp.saturating_sub(reg),
                _ => 0,
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_volumes {
    use super::*;
    use std::collections::HashSet;
    use std::ffi::CStr;

    const MNT_LOCAL: u32 = 0x0000_1000;
    const MNT_DONTBROWSE: u32 = 0x0010_0000;

    fn is_virtual_fs_type(fs_type: &str) -> bool {
        matches!(
            fs_type,
            "devfs" | "autofs" | "nullfs" | "lifs" | "mtmfs" | "synthfs" | "fdesc" | "volfs"
        )
    }

    fn is_hidden_system_mount(mount_point: &str) -> bool {
        if mount_point == "/dev" || mount_point.starts_with("/dev/") {
            return true;
        }
        if mount_point.starts_with("/Volumes/.timemachine") {
            return true;
        }
        if mount_point.starts_with("/Library/Developer/CoreSimulator/Volumes") {
            return true;
        }
        const SKIP_SYSTEM_VOLUMES: &[&str] = &[
            "VM",
            "Preboot",
            "Update",
            "xarts",
            "iSCPreboot",
            "Hardware",
            "Recovery",
            "FieldService",
            "FieldServiceDiagnostic",
            "FieldServiceRepair",
            "Basebin",
        ];
        if let Some(rest) = mount_point.strip_prefix("/System/Volumes/") {
            let first = rest.split('/').next().unwrap_or("");
            if SKIP_SYSTEM_VOLUMES.contains(&first) {
                return true;
            }
        }
        false
    }

    pub fn list_mounted_volumes() -> Vec<MountedVolume> {
        let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        if count <= 0 {
            return Vec::new();
        }
        let cap = (count as usize).saturating_add(8);
        let mut raw: Vec<libc::statfs> = vec![unsafe { std::mem::zeroed() }; cap];
        let buf_bytes = (cap * std::mem::size_of::<libc::statfs>()) as libc::c_int;
        let actual = unsafe { libc::getfsstat(raw.as_mut_ptr(), buf_bytes, libc::MNT_NOWAIT) };
        if actual <= 0 {
            return Vec::new();
        }
        raw.truncate((actual as usize).min(cap));

        let mut has_data_volume = false;
        let mut parsed: Vec<(MountedVolume, u32)> = Vec::new();
        let mut seen_mounts: HashSet<String> = HashSet::new();

        for st in &raw {
            let mount_point = unsafe {
                CStr::from_ptr(st.f_mntonname.as_ptr())
                    .to_string_lossy()
                    .into_owned()
            };
            if mount_point.is_empty() || !seen_mounts.insert(mount_point.clone()) {
                continue;
            }
            let fs_type = unsafe {
                CStr::from_ptr(st.f_fstypename.as_ptr())
                    .to_string_lossy()
                    .into_owned()
            };
            if is_virtual_fs_type(&fs_type) || is_hidden_system_mount(&mount_point) {
                continue;
            }

            let flags = st.f_flags;
            let is_data_mount = mount_point == "/System/Volumes/Data";
            let is_root_mount = mount_point == "/";
            // Skip synthetic / nobrowse mounts except `/System/Volumes/Data` itself.
            if (flags & MNT_DONTBROWSE) != 0 && !is_data_mount && !is_root_mount {
                continue;
            }

            let block = st.f_bsize as u64;
            let total_bytes = st.f_blocks.saturating_mul(block);
            let available_bytes = st.f_bavail.saturating_mul(block);
            if total_bytes == 0 {
                continue;
            }

            let device = unsafe {
                CStr::from_ptr(st.f_mntfromname.as_ptr())
                    .to_string_lossy()
                    .into_owned()
            };

            if is_data_mount {
                has_data_volume = true;
            }

            let (name, is_internal, is_data_volume) = if is_data_mount {
                ("Macintosh HD (Data)".to_string(), true, true)
            } else if is_root_mount {
                ("Macintosh HD".to_string(), true, false)
            } else if let Some(vol_name) = mount_point.strip_prefix("/Volumes/") {
                let display = if vol_name.is_empty() {
                    mount_point.clone()
                } else {
                    vol_name.to_string()
                };
                (display, false, false)
            } else {
                let display = Path::new(&mount_point)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| mount_point.clone());
                let local = (flags & MNT_LOCAL) != 0;
                (display, local, false)
            };

            parsed.push((
                MountedVolume {
                    mount_point,
                    name,
                    device,
                    fs_type,
                    total_bytes,
                    available_bytes,
                    is_internal,
                    is_data_volume,
                },
                flags,
            ));
        }

        let mut out: Vec<MountedVolume> = Vec::with_capacity(parsed.len());
        for (mut vol, _flags) in parsed {
            if has_data_volume && vol.mount_point == "/" {
                // Deduplicate sealed root snapshot when paired Data volume is present.
                continue;
            }
            if !has_data_volume && vol.mount_point == "/" {
                vol.is_data_volume = true;
            }
            out.push(vol);
        }

        out.sort_by(|a, b| {
            b.is_data_volume
                .cmp(&a.is_data_volume)
                .then_with(|| b.is_internal.cmp(&a.is_internal))
                .then_with(|| b.total_bytes.cmp(&a.total_bytes))
                .then_with(|| a.mount_point.cmp(&b.mount_point))
        });

        out
    }
}

#[cfg(target_os = "macos")]
mod macos_ledger {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const DISKUTIL_TIMEOUT: Duration = Duration::from_secs(5);

    fn run_diskutil(args: &[&str]) -> Option<Vec<u8>> {
        let mut child = Command::new("diskutil")
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        let mut stdout = child.stdout.take()?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        });

        let deadline = Instant::now() + DISKUTIL_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = reader.join();
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return None;
                }
            }
        };

        let bytes = reader.join().ok()?;
        if !status.success() {
            return None;
        }
        Some(bytes)
    }

    /// True if `target_dev` (e.g. `"disk3s5"` or sealed snapshot `"disk3s1s1"`) refers to `vol_dev` (`"disk3s1"`).
    fn matches_volume_dev(target_dev: &str, vol_dev: &str) -> bool {
        if target_dev == vol_dev {
            return true;
        }
        if let Some(rest) = target_dev.strip_prefix(vol_dev) {
            if let Some(after_s) = rest.strip_prefix('s') {
                return !after_s.is_empty() && after_s.bytes().all(|b| b.is_ascii_digit());
            }
        }
        false
    }

    fn container_matches_whole_disk(c_dict: &plist::Dictionary, whole_disk: &str) -> bool {
        let store_prefix = format!("{}s", whole_disk);
        c_dict
            .get("PhysicalStores")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter().any(|store| {
                    store
                        .as_dictionary()
                        .and_then(|d| d.get("DeviceIdentifier"))
                        .and_then(|v| v.as_string())
                        .map(|id| id == whole_disk || id.starts_with(&store_prefix))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    }

    fn resolve_whole_disk_from_container(c_dict: &plist::Dictionary) -> Option<String> {
        let stores = c_dict.get("PhysicalStores")?.as_array()?;
        for store in stores {
            if let Some(id) = store
                .as_dictionary()
                .and_then(|d| d.get("DeviceIdentifier"))
                .and_then(|v| v.as_string())
            {
                if let Some(whole) = whole_disk_from_slice(id) {
                    return Some(whole);
                }
            }
        }
        None
    }

    fn resolve_whole_disk_from_info_plist(xml: &[u8]) -> Option<String> {
        let val = plist::Value::from_reader_xml(Cursor::new(xml)).ok()?;
        let dict = val.as_dictionary()?;
        if let Some(stores) = dict.get("APFSPhysicalStores").and_then(|v| v.as_array()) {
            for store in stores {
                if let Some(id) = store
                    .as_dictionary()
                    .and_then(|d| d.get("APFSPhysicalStore"))
                    .and_then(|v| v.as_string())
                {
                    if let Some(whole) = whole_disk_from_slice(id) {
                        return Some(whole);
                    }
                }
            }
        }
        dict.get("ParentWholeDisk")
            .and_then(|v| v.as_string())
            .and_then(whole_disk_from_slice)
    }

    pub fn probe_physical_ledger(root_path: &Path) -> Option<PhysicalLedger> {
        let (_, _, _, _, target_mnt_from) = statfs_volume(root_path);
        let target_dev = target_mnt_from
            .strip_prefix("/dev/")
            .map(str::to_string)
            .filter(|s| !s.is_empty());

        // Phase 1: list all APFS containers and (in parallel) inspect `target_dev` if known.
        let (apfs_xml, target_info_xml) = std::thread::scope(|s| {
            let apfs_handle = s.spawn(|| run_diskutil(&["apfs", "list", "-plist"]));
            let info_handle = target_dev
                .as_deref()
                .map(|dev| s.spawn(move || run_diskutil(&["info", "-plist", dev])));
            (
                apfs_handle.join().ok().flatten(),
                info_handle.and_then(|h| h.join().ok().flatten()),
            )
        });
        let apfs_xml = apfs_xml?;

        let apfs_plist = plist::Value::from_reader_xml(Cursor::new(apfs_xml)).ok()?;
        let apfs_dict = apfs_plist.as_dictionary()?;
        let raw_containers = apfs_dict.get("Containers")?.as_array()?;

        // Match `target_dev` against APFS containers to resolve its physical whole disk dynamically.
        let target_container_ref = target_dev.as_deref().and_then(whole_disk_from_slice);
        let mut resolved_whole_disk: Option<String> = None;

        if let Some(ref tdev) = target_dev {
            for c_val in raw_containers {
                let Some(c_dict) = c_val.as_dictionary() else {
                    continue;
                };
                let vol_match = c_dict
                    .get("Volumes")
                    .and_then(|v| v.as_array())
                    .map(|vols| {
                        vols.iter().any(|v| {
                            v.as_dictionary()
                                .and_then(|d| d.get("DeviceIdentifier"))
                                .and_then(|s| s.as_string())
                                .map(|vdev| matches_volume_dev(tdev, vdev))
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(false);
                let container_match = target_container_ref.as_deref().is_some_and(|cref| {
                    c_dict.get("ContainerReference").and_then(|v| v.as_string()) == Some(cref)
                });
                if vol_match || container_match {
                    resolved_whole_disk = resolve_whole_disk_from_container(c_dict);
                    if resolved_whole_disk.is_some() {
                        break;
                    }
                }
            }
        }

        // Secondary fallback via `diskutil info -plist <target_dev>` if container wasn't directly matched
        // (e.g. physical store resolved via info plist), then fall back to `"disk0"` ONLY if unmatched.
        let whole_disk = resolved_whole_disk
            .or_else(|| {
                target_info_xml
                    .as_deref()
                    .and_then(resolve_whole_disk_from_info_plist)
                    .filter(|cand| {
                        raw_containers.iter().any(|c| {
                            c.as_dictionary()
                                .map(|d| container_matches_whole_disk(d, cand))
                                .unwrap_or(false)
                        })
                    })
            })
            .unwrap_or_else(|| "disk0".to_string());

        let data_mount_dev = {
            let (_, _, _, _, mnt_from) = statfs_volume(Path::new("/System/Volumes/Data"));
            mnt_from
                .strip_prefix("/dev/")
                .map(str::to_string)
                .filter(|s| !s.is_empty())
        };

        let root_is_internal_data = match (
            std::fs::metadata(root_path),
            std::fs::metadata("/System/Volumes/Data"),
        ) {
            (Ok(rm), Ok(dm)) => rm.dev() == dm.dev(),
            _ => false,
        };

        let mut containers: Vec<ApfsContainerLedger> = Vec::new();
        let mut sum_containers_capacity: u64 = 0;

        let mut data_by_mount: Option<(String, u64)> = None;
        let mut data_by_role: Option<(String, u64)> = None;
        let mut data_by_name: Option<(String, u64)> = None;
        let mut matched_target_vol: Option<(String, u64)> = None;

        for c_val in raw_containers {
            let Some(c_dict) = c_val.as_dictionary() else {
                continue;
            };
            if !container_matches_whole_disk(c_dict, &whole_disk) {
                continue;
            }

            let device = c_dict
                .get("ContainerReference")
                .and_then(|v| v.as_string())
                .unwrap_or_default()
                .to_string();
            let capacity_bytes = c_dict
                .get("CapacityCeiling")
                .and_then(plist_u64)
                .unwrap_or(0);
            let free_bytes = c_dict.get("CapacityFree").and_then(plist_u64).unwrap_or(0);

            let mut volumes: Vec<ApfsVolumeEntry> = Vec::new();
            let mut sum_volumes_used: u64 = 0;
            if let Some(raw_vols) = c_dict.get("Volumes").and_then(|v| v.as_array()) {
                for v_val in raw_vols {
                    let Some(v_dict) = v_val.as_dictionary() else {
                        continue;
                    };
                    let v_dev = v_dict
                        .get("DeviceIdentifier")
                        .and_then(|v| v.as_string())
                        .unwrap_or_default()
                        .to_string();
                    let v_name = v_dict
                        .get("Name")
                        .and_then(|v| v.as_string())
                        .unwrap_or_default()
                        .to_string();
                    let v_used = v_dict.get("CapacityInUse").and_then(plist_u64).unwrap_or(0);
                    let has_data_role = v_dict
                        .get("Roles")
                        .and_then(|v| v.as_array())
                        .map(|roles| roles.iter().any(|r| r.as_string() == Some("Data")))
                        .unwrap_or(false);

                    if data_mount_dev.as_deref() == Some(v_dev.as_str()) {
                        data_by_mount = Some((v_dev.clone(), v_used));
                    }
                    if has_data_role && data_by_role.is_none() {
                        data_by_role = Some((v_dev.clone(), v_used));
                    }
                    if v_name == "Data" && data_by_name.is_none() {
                        data_by_name = Some((v_dev.clone(), v_used));
                    }
                    if let Some(ref tdev) = target_dev {
                        if matches_volume_dev(tdev, &v_dev) && matched_target_vol.is_none() {
                            matched_target_vol = Some((v_dev.clone(), v_used));
                        }
                    }

                    sum_volumes_used = sum_volumes_used.saturating_add(v_used);
                    volumes.push(ApfsVolumeEntry {
                        device: v_dev,
                        name: v_name,
                        used_bytes: v_used,
                    });
                }
            }

            let metadata_remainder_bytes = capacity_bytes
                .saturating_sub(free_bytes)
                .saturating_sub(sum_volumes_used);
            sum_containers_capacity = sum_containers_capacity.saturating_add(capacity_bytes);

            containers.push(ApfsContainerLedger {
                device,
                capacity_bytes,
                free_bytes,
                metadata_remainder_bytes,
                volumes,
            });
        }

        if containers.is_empty() {
            return None;
        }

        // For the internal boot disk (contains `/System/Volumes/Data`), keep preferring the Data
        // role/mount volume. For external APFS disks, use the matched target volume so
        // `same_data_volume = true` and `unlocated_bytes` works accurately for external SSDs too.
        let is_internal_boot_disk = data_by_mount.is_some();
        let (data_vol, same_data_volume) = if is_internal_boot_disk {
            let chosen = data_by_mount
                .or(data_by_role)
                .or(data_by_name)
                .or(matched_target_vol);
            (chosen, root_is_internal_data)
        } else if let Some(matched) = matched_target_vol {
            (Some(matched), true)
        } else {
            (data_by_role.or(data_by_name), false)
        };

        let (data_volume_device, data_volume_used_bytes) = match data_vol {
            Some((dev, used)) => (Some(dev), Some(used)),
            None => (None, None),
        };

        // Phase 2 (concurrent): query physical whole disk size AND APFS local snapshots on the matched volume.
        let snapshot_target = data_volume_device.as_deref();
        let (disk_xml, snapshots_xml) = std::thread::scope(|s| {
            let disk_handle = s.spawn(|| run_diskutil(&["info", "-plist", &whole_disk]));
            let snap_handle = snapshot_target.map(|vol_dev| {
                s.spawn(move || run_diskutil(&["apfs", "listSnapshots", vol_dev, "-plist"]))
            });
            (
                disk_handle.join().ok().flatten(),
                snap_handle.and_then(|h| h.join().ok().flatten()),
            )
        });

        let disk_xml = disk_xml?;
        let disk_plist = plist::Value::from_reader_xml(Cursor::new(disk_xml)).ok()?;
        let disk_dict = disk_plist.as_dictionary()?;
        let physical_bytes = disk_dict
            .get("TotalSize")
            .and_then(plist_u64)
            .or_else(|| disk_dict.get("Size").and_then(plist_u64))
            .or_else(|| disk_dict.get("IOKitSize").and_then(plist_u64))?;
        if physical_bytes == 0 {
            return None;
        }

        let layout_remainder_bytes = physical_bytes.saturating_sub(sum_containers_capacity);
        let local_snapshots = snapshots_xml
            .as_deref()
            .map(parse_apfs_snapshots_plist)
            .unwrap_or_default();

        Some(PhysicalLedger {
            physical_device: whole_disk,
            physical_bytes,
            layout_remainder_bytes,
            data_volume_device,
            data_volume_used_bytes,
            same_data_volume,
            containers,
            local_snapshots,
        })
    }
}

fn statfs_volume(path: &Path) -> (u64, u64, u64, String, String) {
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return (0, 0, 0, "/".to_string(), String::new());
    };

    #[cfg(target_os = "macos")]
    unsafe {
        let mut st: libc::statfs = std::mem::zeroed();
        if libc::statfs(cpath.as_ptr(), &mut st) == 0 {
            let block = st.f_bsize as u64;
            let total = (st.f_blocks as u64).saturating_mul(block);
            let free = (st.f_bfree as u64).saturating_mul(block);
            let avail = (st.f_bavail as u64).saturating_mul(block);
            let mnt = std::ffi::CStr::from_ptr(st.f_mntonname.as_ptr())
                .to_string_lossy()
                .into_owned();
            let mnt_from = std::ffi::CStr::from_ptr(st.f_mntfromname.as_ptr())
                .to_string_lossy()
                .into_owned();
            return (total, free, avail, mnt, mnt_from);
        }
    }

    #[cfg(not(target_os = "macos"))]
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(cpath.as_ptr(), &mut st) == 0 {
            let block = st.f_frsize as u64;
            let total = (st.f_blocks as u64).saturating_mul(block);
            let free = (st.f_bfree as u64).saturating_mul(block);
            let avail = (st.f_bavail as u64).saturating_mul(block);
            return (total, free, avail, "/".to_string(), String::new());
        }
    }

    (0, 0, 0, "/".to_string(), String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_disk_from_slice_extracts_whole_disk_identifier() {
        assert_eq!(whole_disk_from_slice("disk4s2").as_deref(), Some("disk4"));
        assert_eq!(whole_disk_from_slice("disk0s2").as_deref(), Some("disk0"));
        assert_eq!(
            whole_disk_from_slice("/dev/disk5s1").as_deref(),
            Some("disk5")
        );
        assert_eq!(whole_disk_from_slice("disk3s1s1").as_deref(), Some("disk3"));
        assert_eq!(whole_disk_from_slice("disk12").as_deref(), Some("disk12"));
        assert_eq!(whole_disk_from_slice("disk"), None);
        assert_eq!(whole_disk_from_slice("disk0s"), None);
        assert_eq!(whole_disk_from_slice("disk0foo"), None);
        assert_eq!(whole_disk_from_slice("/dev/nvme0n1"), None);
    }

    #[test]
    fn parse_apfs_snapshots_plist_handles_entries_and_defaults() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Snapshots</key>
    <array>
        <dict>
            <key>SnapshotName</key>
            <string>com.apple.TimeMachine.2026-04-10-120000.local</string>
            <key>SnapshotXID</key>
            <integer>987654</integer>
            <key>CreationTimestamp</key>
            <date>2026-04-10T12:00:00Z</date>
            <key>Purgeable</key>
            <true/>
        </dict>
        <dict>
            <key>SnapshotName</key>
            <string>com.apple.os.update-abc</string>
            <key>SnapshotXID</key>
            <integer>123456</integer>
        </dict>
    </array>
</dict>
</plist>"#;

        let snaps = parse_apfs_snapshots_plist(xml);
        assert_eq!(snaps.len(), 2);
        assert_eq!(
            snaps[0].name,
            "com.apple.TimeMachine.2026-04-10-120000.local"
        );
        assert_eq!(snaps[0].xid, 987654);
        assert!(snaps[0].date.contains("2026-04-10"));
        assert!(snaps[0].purgeable);

        assert_eq!(snaps[1].name, "com.apple.os.update-abc");
        assert_eq!(snaps[1].xid, 123456);
        assert_eq!(snaps[1].date, "");
        assert!(!snaps[1].purgeable);
    }

    #[test]
    fn non_ledger_fallback_does_not_fabricate_unlocated_and_tracks_overcount() {
        let summary = measure_volume_with_ledger(Path::new("/"), u64::MAX / 2, true, None);
        assert_eq!(summary.unlocated_bytes, 0);
        assert!(summary.scanned_overcount_bytes > 0);
    }

    #[test]
    fn estimate_purgeable_bytes_runs_safely_on_root() {
        let purgeable = estimate_purgeable_bytes(Path::new("/"));
        let _ = purgeable;
    }

    #[test]
    fn list_mounted_volumes_returns_valid_volumes() {
        let vols = list_mounted_volumes();
        assert!(!vols.is_empty(), "expected at least one mounted volume");
        assert!(
            vols.iter().any(|v| v.total_bytes > 0),
            "expected at least one volume with total_bytes > 0"
        );
        #[cfg(target_os = "macos")]
        {
            assert!(vols[0].is_data_volume, "first volume should be Data volume");
            assert!(
                !vols
                    .iter()
                    .any(|v| v.mount_point.starts_with("/System/Volumes/VM")
                        || v.mount_point.starts_with("/System/Volumes/Preboot")
                        || v.mount_point == "/dev"),
                "virtual/system mounts should be filtered out: {:?}",
                vols
            );
            let has_data = vols.iter().any(|v| v.mount_point == "/System/Volumes/Data");
            if has_data {
                assert!(
                    !vols.iter().any(|v| v.mount_point == "/"),
                    "/ should be deduplicated when /System/Volumes/Data is present"
                );
            }
        }
    }

    #[test]
    fn probe_physical_ledger_and_measure_volume_reconcile_on_macos() {
        let dir = std::env::temp_dir();
        let (summary, ledger) = measure_volume_and_ledger(&dir, 64 * 1024, true);
        assert!(summary.total_bytes > 0);
        assert!(summary.scanned_bytes <= summary.total_bytes);

        #[cfg(target_os = "macos")]
        {
            let ledger = ledger.expect("macOS should probe APFS physical ledger");
            assert!(
                ledger.physical_device.starts_with("disk"),
                "expected dynamic disk identifier, got {}",
                ledger.physical_device
            );
            assert!(ledger.physical_bytes > 0);
            assert!(!ledger.containers.is_empty());
            if ledger.same_data_volume {
                let sum = summary.scanned_bytes
                    + summary.unlocated_bytes
                    + summary.system_and_other_bytes
                    + summary.system_reserved_bytes
                    + summary.available_bytes;
                assert_eq!(sum, summary.total_bytes);
                assert_eq!(summary.scanned_overcount_bytes, 0);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = ledger;
        }
    }
}
