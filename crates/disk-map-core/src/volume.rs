use crate::model::{ApfsContainerLedger, ApfsVolumeEntry, PhysicalLedger, VolumeSummary};
use std::ffi::CString;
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
    has_gaps: bool,
    ledger: Option<&PhysicalLedger>,
) -> VolumeSummary {
    let canonical = std::fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    let (total_bytes, free_bytes, avail_bytes, mount_str, _) = statfs_volume(&canonical);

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
                    purgeable_bytes: 0,
                };
            }
        }
    }

    let used_bytes = total_bytes.saturating_sub(free_bytes);
    let system_reserved_bytes = free_bytes.saturating_sub(avail_bytes);
    let clamped_scanned = scanned_bytes.min(used_bytes);
    let remaining_used = used_bytes.saturating_sub(clamped_scanned);

    // When scanning a subdirectory (e.g. ~/projects) or when permission errors / exclusions exist,
    // separate "system & other directories" from "unlocated" cleanly.
    let is_whole_volume = mount_str == canonical.display().to_string()
        || canonical.display().to_string() == "/System/Volumes/Data";

    let (unlocated_bytes, system_and_other_bytes) = if is_whole_volume {
        if has_gaps {
            let unlocated = remaining_used / 2;
            (unlocated, remaining_used.saturating_sub(unlocated))
        } else {
            (0, remaining_used)
        }
    } else {
        (0, remaining_used)
    };

    VolumeSummary {
        volume_mount: mount_str,
        total_bytes,
        scanned_bytes: clamped_scanned,
        unlocated_bytes,
        system_and_other_bytes,
        system_reserved_bytes,
        available_bytes: avail_bytes,
        purgeable_bytes: 0,
    }
}

/// Probe macOS `disk0` and APFS container/volume ledger via `diskutil`.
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

#[cfg(target_os = "macos")]
mod macos_ledger {
    use super::*;
    use std::io::{Cursor, Read};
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

    fn plist_u64(val: &plist::Value) -> Option<u64> {
        val.as_unsigned_integer()
            .or_else(|| val.as_signed_integer().and_then(|v| u64::try_from(v).ok()))
    }

    pub fn probe_physical_ledger(root_path: &Path) -> Option<PhysicalLedger> {
        let (disk0_xml, apfs_xml) = std::thread::scope(|s| {
            let disk0_handle = s.spawn(|| run_diskutil(&["info", "-plist", "disk0"]));
            let apfs_handle = s.spawn(|| run_diskutil(&["apfs", "list", "-plist"]));
            (
                disk0_handle.join().ok().flatten(),
                apfs_handle.join().ok().flatten(),
            )
        });
        let disk0_xml = disk0_xml?;
        let apfs_xml = apfs_xml?;

        let disk0_plist = plist::Value::from_reader_xml(Cursor::new(disk0_xml)).ok()?;
        let disk0_dict = disk0_plist.as_dictionary()?;
        let physical_bytes = disk0_dict
            .get("TotalSize")
            .and_then(plist_u64)
            .or_else(|| disk0_dict.get("Size").and_then(plist_u64))
            .or_else(|| disk0_dict.get("IOKitSize").and_then(plist_u64))?;
        if physical_bytes == 0 {
            return None;
        }

        let apfs_plist = plist::Value::from_reader_xml(Cursor::new(apfs_xml)).ok()?;
        let apfs_dict = apfs_plist.as_dictionary()?;
        let raw_containers = apfs_dict.get("Containers")?.as_array()?;

        let data_mount_dev = {
            let (_, _, _, _, mnt_from) = statfs_volume(Path::new("/System/Volumes/Data"));
            mnt_from
                .strip_prefix("/dev/")
                .map(str::to_string)
                .filter(|s| !s.is_empty())
        };

        let same_data_volume = match (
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

        for c_val in raw_containers {
            let Some(c_dict) = c_val.as_dictionary() else {
                continue;
            };
            let stores = c_dict
                .get("PhysicalStores")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter().any(|store| {
                        store
                            .as_dictionary()
                            .and_then(|d| d.get("DeviceIdentifier"))
                            .and_then(|v| v.as_string())
                            .map(|id| id.starts_with("disk0s"))
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
            if !stores {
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

        let layout_remainder_bytes = physical_bytes.saturating_sub(sum_containers_capacity);
        let data_vol = data_by_mount.or(data_by_role).or(data_by_name);
        let (data_volume_device, data_volume_used_bytes) = match data_vol {
            Some((dev, used)) => (Some(dev), Some(used)),
            None => (None, None),
        };

        Some(PhysicalLedger {
            physical_device: "disk0".to_string(),
            physical_bytes,
            layout_remainder_bytes,
            data_volume_device,
            data_volume_used_bytes,
            same_data_volume,
            containers,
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
