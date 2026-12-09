use crate::policy::{canonical_data_path, classify_path_purpose, PathPurpose};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PREFLIGHT_WALK_TIMEOUT: Duration = Duration::from_secs(6);
const PREFLIGHT_MAX_ENTRIES: usize = 150_000;
const PREFLIGHT_MAX_IDENTITIES: usize = 100_000;
const PREFLIGHT_LSOF_TIMEOUT: Duration = Duration::from_secs(6);
const PREFLIGHT_MAX_ACTIVE_HANDLES: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveHandle {
    pub pid: String,
    pub command: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrashPreflight {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub file_count: u64,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub hardlinked_files: u64,
    pub sparse_files: u64,
    pub purpose: PathPurpose,
    pub active_handles: Vec<ActiveHandle>,
    pub lsof_checked: bool,
    pub partial_inspection: bool,
}

fn normalize_path_str(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn is_protected_system_or_home_path(
    canonical: &Path,
    home_override: Option<&str>,
) -> bool {
    const PROTECTED_SYSTEM_ROOTS: &[&str] = &[
        "/",
        "/System",
        "/System/Volumes/Data",
        "/Users",
        "/Applications",
        "/Library",
        "/private",
        "/usr",
        "/bin",
        "/sbin",
        "/etc",
        "/private/etc",
        "/var",
        "/private/var",
        "/opt",
        "/Volumes",
    ];
    const PROTECTED_HOME_SUBDIRS: &[&str] = &["", "Library", ".Trash", ".ssh", ".gnupg"];

    let s = normalize_path_str(canonical);
    let norm = canonical_data_path(canonical);
    let norm_s = normalize_path_str(&norm);

    if PROTECTED_SYSTEM_ROOTS
        .iter()
        .any(|&root| s == root || norm_s == root)
    {
        return true;
    }

    let env_home = match home_override {
        Some(h) => h.to_string(),
        None => std::env::var("HOME").unwrap_or_default(),
    };
    if !env_home.is_empty() {
        let home_path = PathBuf::from(&env_home);
        let home_canon = std::fs::canonicalize(&home_path).unwrap_or_else(|_| home_path.clone());
        let mut home_bases = vec![home_path, home_canon];
        let norm_bases: Vec<PathBuf> = home_bases.iter().map(|b| canonical_data_path(b)).collect();
        home_bases.extend(norm_bases);

        for base in &home_bases {
            for &sub in PROTECTED_HOME_SUBDIRS {
                let protected = if sub.is_empty() {
                    base.clone()
                } else {
                    base.join(sub)
                };
                let protected_s = normalize_path_str(&protected);
                if s == protected_s || norm_s == protected_s {
                    return true;
                }
            }
        }
    }

    false
}

/// Validate that a trash target exists and is not a protected system root or sensitive home directory.
pub(crate) fn validate_trash_target(path: &Path) -> Result<PathBuf, String> {
    if std::fs::symlink_metadata(path).is_err() && !path.exists() {
        return Err(format!("目标不存在: {}", path.display()));
    }
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if is_protected_system_or_home_path(&canonical, None) {
        return Err(format!(
            "安全保护：禁止将系统目录或受保护主目录移到废纸篓 ({})",
            canonical.display()
        ));
    }
    Ok(canonical)
}

fn normalize_for_containment(path: &Path) -> PathBuf {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| {
        let mut out = PathBuf::new();
        for comp in path.components() {
            match comp {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::CurDir => {}
                other => out.push(other.as_os_str()),
            }
        }
        out
    });
    let norm = canonical_data_path(&canon);
    if norm == Path::new("/System/Volumes/Data") {
        PathBuf::from("/")
    } else {
        norm
    }
}

/// Check whether `target` is equal to or nested inside `root`, normalizing symlinks and
/// macOS `/System/Volumes/Data` firmlink prefixes.
pub fn is_path_within_root(target: &Path, root: &Path) -> bool {
    let norm_target = normalize_for_containment(target);
    let norm_root = normalize_for_containment(root);
    norm_target.starts_with(&norm_root)
}

/// Reveal an existing file or folder in macOS Finder.
pub fn reveal_in_finder(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("路径不存在: {}", path.display()));
    }
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("open")
            .arg("-R")
            .arg(path)
            .status()
            .map_err(|e| format!("无法打开访达: {}", e))?;
        if !status.success() {
            return Err("访达返回错误状态".to_string());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅 macOS 支持在访达中显示".to_string())
    }
}

/// Move a file or directory to the macOS Trash (recoverable, never permanent rm -rf).
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    let canonical = validate_trash_target(path)?;
    trash::delete(&canonical).map_err(|e| format!("移到废纸篓失败: {}", e))
}

#[cfg(unix)]
fn parse_lsof_dev(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        u64::from_str_radix(trimmed, 16)
            .ok()
            .or_else(|| trimmed.parse::<u64>().ok())
    }
}

#[cfg(unix)]
fn parse_lsof_handles(output: &[u8], identities: &FxHashSet<(u64, u64)>) -> Vec<ActiveHandle> {
    let mut handles = Vec::new();
    let mut seen: FxHashSet<(String, String, String)> = FxHashSet::default();
    let mut cur_pid = String::new();
    let mut cur_cmd = String::new();

    for line in output.split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let mut dev: Option<u64> = None;
        let mut ino: Option<u64> = None;
        let mut name: Option<String> = None;

        for field in line.split(|&b| b == b'\0') {
            if field.is_empty() {
                continue;
            }
            let tag = field[0];
            let val = &field[1..];
            match tag {
                b'p' => {
                    cur_pid = String::from_utf8_lossy(val).into_owned();
                    cur_cmd.clear();
                }
                b'c' => {
                    cur_cmd = String::from_utf8_lossy(val).into_owned();
                }
                b'D' => {
                    let s = String::from_utf8_lossy(val);
                    dev = parse_lsof_dev(&s);
                }
                b'i' => {
                    let s = String::from_utf8_lossy(val);
                    ino = s.trim().parse::<u64>().ok();
                }
                b'n' => {
                    name = Some(String::from_utf8_lossy(val).into_owned());
                }
                _ => {}
            }
        }

        if let (Some(d), Some(i)) = (dev, ino) {
            if identities.contains(&(d, i)) && !cur_pid.is_empty() {
                let path = name.unwrap_or_default();
                let dedup_key = (cur_pid.clone(), cur_cmd.clone(), path.clone());
                if seen.insert(dedup_key) {
                    handles.push(ActiveHandle {
                        pid: cur_pid.clone(),
                        command: cur_cmd.clone(),
                        path,
                    });
                    if handles.len() >= PREFLIGHT_MAX_ACTIVE_HANDLES {
                        break;
                    }
                }
            }
        }
    }

    handles
}

#[cfg(unix)]
fn probe_lsof_handles(identities: &FxHashSet<(u64, u64)>) -> (Vec<ActiveHandle>, bool) {
    if identities.is_empty() {
        return (Vec::new(), true);
    }

    let Ok(mut child) = Command::new("lsof")
        .args(["-nP", "-F0pcftDin"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return (Vec::new(), false);
    };

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return (Vec::new(), false);
    };

    // Drain stdout concurrently on a background thread so a full OS pipe buffer never blocks lsof.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + PREFLIGHT_LSOF_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let Some(status) = status else {
        // Timed out or wait error; drop reader handle without blocking on it.
        drop(reader);
        return (Vec::new(), false);
    };

    let buf = reader.join().unwrap_or_default();
    let ok = status.success() || (status.code() == Some(1) && !buf.is_empty());
    if !ok {
        return (Vec::new(), false);
    }

    (parse_lsof_handles(&buf, identities), true)
}

#[cfg(not(unix))]
fn probe_lsof_handles(_identities: &FxHashSet<(u64, u64)>) -> (Vec<ActiveHandle>, bool) {
    (Vec::new(), false)
}

/// Inspect a file or directory before moving it to Trash:
/// counts files, allocated/logical bytes, hardlinks, sparse files, purpose classification,
/// and active open file handles via `lsof`.
pub fn inspect_trash_target(path: &Path) -> Result<TrashPreflight, String> {
    let canonical = validate_trash_target(path)?;
    let root_meta =
        std::fs::symlink_metadata(&canonical).map_err(|e| format!("无法读取目标信息: {}", e))?;

    let is_dir = root_meta.is_dir();
    let name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| canonical.display().to_string());
    let purpose = classify_path_purpose(&canonical);

    let mut file_count: u64 = 0;
    let mut allocated_bytes: u64 = 0;
    let mut logical_bytes: u64 = 0;
    let mut hardlinked_files: u64 = 0;
    let mut sparse_files: u64 = 0;
    let mut partial_inspection = false;
    let mut identities: FxHashSet<(u64, u64)> = FxHashSet::default();

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        let root_dev = root_meta.dev();
        let mut seen_hardlinks: FxHashSet<(u64, u64)> = FxHashSet::default();
        identities.insert((root_meta.dev(), root_meta.ino()));

        if !is_dir {
            file_count = 1;
            let blocks = root_meta.blocks();
            let alloc = blocks.saturating_mul(512);
            let logical = root_meta.len();
            allocated_bytes = alloc;
            logical_bytes = logical;
            if root_meta.nlink() > 1 {
                hardlinked_files = 1;
            }
            if logical > alloc && blocks > 0 {
                sparse_files = 1;
            }
        } else {
            let started = Instant::now();
            let mut entries_seen: usize = 0;
            let mut stack: Vec<PathBuf> = vec![canonical.clone()];

            'walk: while let Some(dir) = stack.pop() {
                if entries_seen >= PREFLIGHT_MAX_ENTRIES
                    || started.elapsed() >= PREFLIGHT_WALK_TIMEOUT
                {
                    partial_inspection = true;
                    break;
                }

                let read_dir = match std::fs::read_dir(&dir) {
                    Ok(rd) => rd,
                    Err(_) => {
                        partial_inspection = true;
                        continue;
                    }
                };

                for entry_res in read_dir {
                    entries_seen += 1;
                    if entries_seen >= PREFLIGHT_MAX_ENTRIES
                        || (entries_seen & 255 == 0 && started.elapsed() >= PREFLIGHT_WALK_TIMEOUT)
                    {
                        partial_inspection = true;
                        break 'walk;
                    }

                    let Ok(entry) = entry_res else {
                        partial_inspection = true;
                        continue;
                    };
                    let child_path = entry.path();
                    let Ok(meta) = std::fs::symlink_metadata(&child_path) else {
                        partial_inspection = true;
                        continue;
                    };

                    if meta.dev() != root_dev {
                        continue;
                    }

                    let ft = meta.file_type();
                    if ft.is_symlink() {
                        continue;
                    }

                    let id_key = (meta.dev(), meta.ino());
                    if identities.len() < PREFLIGHT_MAX_IDENTITIES {
                        identities.insert(id_key);
                    }

                    if ft.is_dir() {
                        stack.push(child_path);
                    } else {
                        file_count += 1;
                        let blocks = meta.blocks();
                        let alloc = blocks.saturating_mul(512);
                        let logical = meta.len();

                        let is_hardlinked = meta.nlink() > 1;
                        let is_dup_hardlink = is_hardlinked && !seen_hardlinks.insert(id_key);
                        if is_hardlinked && !is_dup_hardlink {
                            hardlinked_files += 1;
                        }
                        if !is_dup_hardlink {
                            allocated_bytes = allocated_bytes.saturating_add(alloc);
                            logical_bytes = logical_bytes.saturating_add(logical);
                            if logical > alloc && blocks > 0 {
                                sparse_files += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(not(unix))]
    {
        if !is_dir {
            file_count = 1;
            logical_bytes = root_meta.len();
            allocated_bytes = root_meta.len();
        }
    }

    let (active_handles, lsof_checked) = probe_lsof_handles(&identities);

    Ok(TrashPreflight {
        path: canonical.display().to_string(),
        name,
        is_dir,
        file_count,
        allocated_bytes,
        logical_bytes,
        hardlinked_files,
        sparse_files,
        purpose,
        active_handles,
        lsof_checked,
        partial_inspection,
    })
}

/// Open macOS System Settings -> Privacy & Security -> Full Disk Access.
pub fn open_full_disk_access_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
            .status()
            .map_err(|e| format!("无法打开系统设置: {}", e))?;
        if !status.success() {
            return Err("无法打开完全磁盘访问权限设置".to_string());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅 macOS 支持此设置".to_string())
    }
}
