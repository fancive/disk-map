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
const TRASH_MEASURE_TIMEOUT: Duration = Duration::from_millis(200);
const TRASH_MEASURE_MAX_ENTRIES: usize = 5_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveHandle {
    pub pid: String,
    pub command: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrashPreflight {
    /// Keep filesystem identifiers lossless across JavaScript IPC.
    #[serde(default)]
    pub identity: String,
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
    // Remove trailing separators before lstat so "link/" cannot follow the link.
    let target: PathBuf = path.components().collect();
    let meta = std::fs::symlink_metadata(&target)
        .map_err(|e| format!("无法访问目标路径 {}: {}", path.display(), e))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "安全保护：不处理符号链接，请重新扫描 ({})",
            path.display()
        ));
    }
    let canonical = std::fs::canonicalize(&target)
        .map_err(|e| format!("无法解析目标路径 {}: {}", path.display(), e))?;
    if is_protected_system_or_home_path(&canonical, None) {
        return Err(format!(
            "安全保护：禁止将系统目录或受保护主目录移到废纸篓 ({})",
            canonical.display()
        ));
    }
    Ok(canonical)
}

/// Scanner paths start at a canonical root and never descend through symlinks.
/// Reject a changed root or redirected ancestor, even if it now points inside the scan.
fn validate_scanned_target(path: &Path, root: &Path) -> Result<PathBuf, String> {
    let canonical = validate_trash_target(path)?;
    if canonical != path || canonical == root || !canonical.starts_with(root) {
        return Err(format!(
            "安全保护：路径已改变、位于扫描范围外或是扫描根目录，请重新扫描 ({})",
            path.display()
        ));
    }
    Ok(canonical)
}

#[cfg(unix)]
fn filesystem_identity(meta: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{}:{}", meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn filesystem_identity(_: &std::fs::Metadata) -> String {
    String::new()
}

fn validate_reviewed_target(path: &Path, root: &Path, expected: &str) -> Result<PathBuf, String> {
    let canonical = validate_scanned_target(path, root)?;
    let current =
        std::fs::symlink_metadata(&canonical).map_err(|e| format!("无法读取目标信息: {}", e))?;
    if expected.is_empty()
        || current.file_type().is_symlink()
        || filesystem_identity(&current) != expected
    {
        return Err(format!("预检后目标已改变，请重新检查 ({})", path.display()));
    }
    Ok(canonical)
}

pub fn move_scanned_to_trash(path: &Path, root: &Path, identity: &str) -> Result<(), String> {
    let canonical = validate_reviewed_target(path, root, identity)?;
    trash::delete(&canonical).map_err(|e| format!("移到废纸篓失败: {}", e))
}

pub fn inspect_scanned_target(path: &Path, root: &Path) -> Result<TrashPreflight, String> {
    inspect_validated_target(validate_scanned_target(path, root)?)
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

/// Open a directory (or the parent directory of a file) in macOS Terminal.
pub fn open_in_terminal(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("路径不存在: {}", path.display()));
    }
    let target_dir = if path.is_dir() {
        path
    } else {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(path)
    };
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("open")
            .args(["-a", "Terminal"])
            .arg(target_dir)
            .status()
            .map_err(|e| format!("无法打开终端: {}", e))?;
        if !status.success() {
            return Err("终端返回错误状态".to_string());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = target_dir;
        Err("仅 macOS 支持在终端中打开".to_string())
    }
}

/// Launch macOS Quick Look (`qlmanage -p`) detached for an existing file or directory.
pub fn quick_look(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("路径不存在: {}", path.display()));
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("qlmanage")
            .arg("-p")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法启动快速查看: {}", e))?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅 macOS 支持快速查看".to_string())
    }
}

/// Open `$HOME/.Trash` in macOS Finder.
pub fn open_trash_in_finder() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").map_err(|_| "无法获取用户主目录".to_string())?;
        let trash_dir = PathBuf::from(home).join(".Trash");
        if !trash_dir.exists() {
            return Err(format!("废纸篓目录不存在: {}", trash_dir.display()));
        }
        let status = Command::new("open")
            .arg(&trash_dir)
            .status()
            .map_err(|e| format!("无法打开废纸篓: {}", e))?;
        if !status.success() {
            return Err("打开废纸篓返回错误状态".to_string());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅 macOS 支持打开废纸篓".to_string())
    }
}

/// Fast bounded estimate of allocated bytes currently in `$HOME/.Trash`.
/// Returns `0` if inaccessible/empty, capped to 200ms and 5000 entries so it never stalls UI.
pub fn measure_trash_bytes() -> u64 {
    let Ok(home) = std::env::var("HOME") else {
        return 0;
    };
    let trash_dir = PathBuf::from(home).join(".Trash");
    measure_dir_bytes_bounded(&trash_dir, TRASH_MEASURE_TIMEOUT, TRASH_MEASURE_MAX_ENTRIES)
}

fn measure_dir_bytes_bounded(root: &Path, timeout: Duration, max_entries: usize) -> u64 {
    #[cfg(target_os = "macos")]
    {
        macos_bulk::measure_dir_bytes_bounded(root, timeout, max_entries)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::MetadataExt;

        let Ok(root_meta) = std::fs::symlink_metadata(root) else {
            return 0;
        };
        if !root_meta.is_dir() {
            return 0;
        }
        let root_dev = root_meta.dev();
        let started = Instant::now();
        let mut entries_seen = 0usize;
        let mut total_bytes = 0u64;
        let mut seen_hardlinks: FxHashSet<(u64, u64)> = FxHashSet::default();
        let mut stack = vec![root.to_path_buf()];

        'walk: while let Some(dir) = stack.pop() {
            if entries_seen >= max_entries || started.elapsed() >= timeout {
                break;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry_res in rd {
                entries_seen += 1;
                if entries_seen >= max_entries
                    || (entries_seen & 63 == 0 && started.elapsed() >= timeout)
                {
                    break 'walk;
                }
                let Ok(entry) = entry_res else {
                    continue;
                };
                let child = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&child) else {
                    continue;
                };
                if meta.dev() != root_dev {
                    continue;
                }
                let ft = meta.file_type();
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    stack.push(child);
                } else {
                    let is_dup =
                        meta.nlink() > 1 && !seen_hardlinks.insert((meta.dev(), meta.ino()));
                    if !is_dup {
                        total_bytes = total_bytes.saturating_add(meta.blocks().saturating_mul(512));
                    }
                }
            }
        }
        total_bytes
    }
    #[cfg(not(unix))]
    {
        let _ = (root, timeout, max_entries);
        0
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
fn run_lsof_raw(target_file: Option<&Path>) -> Option<Vec<u8>> {
    let mut cmd = Command::new("lsof");
    cmd.args(["-nP", "-F0pcftDin"]);
    if let Some(path) = target_file {
        cmd.arg("--").arg(path);
        cmd.stderr(Stdio::piped());
    } else {
        cmd.stderr(Stdio::null());
    }
    cmd.stdout(Stdio::piped());

    let Ok(mut child) = cmd.spawn() else {
        return None;
    };

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let stderr = child.stderr.take();

    // Drain stdout (and optional stderr) concurrently so a full OS pipe buffer never blocks lsof.
    let stdout_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let stderr_reader = stderr.map(|mut se| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = se.read_to_end(&mut buf);
            buf
        })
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
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let Some(status) = status else {
        drop(stdout_reader);
        drop(stderr_reader);
        return None;
    };

    let buf = stdout_reader.join().unwrap_or_default();
    let err_buf = stderr_reader
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let ok = if target_file.is_some() {
        // For targeted `lsof -- <file>`, exit code 1 with empty stdout & stderr means
        // lsof succeeded and no process currently holds the file open.
        status.success() || (status.code() == Some(1) && (!buf.is_empty() || err_buf.is_empty()))
    } else {
        status.success() || (status.code() == Some(1) && !buf.is_empty())
    };
    if !ok {
        return None;
    }

    Some(buf)
}

#[cfg(unix)]
struct WalkStats {
    file_count: u64,
    allocated_bytes: u64,
    logical_bytes: u64,
    hardlinked_files: u64,
    sparse_files: u64,
    partial_inspection: bool,
    identities: FxHashSet<(u64, u64)>,
}

#[cfg(target_os = "macos")]
mod macos_bulk {
    use super::*;
    use std::ffi::{CString, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMN_RETURNED_ATTRS: u32 = 0x8000_0000;
    const ATTR_CMN_NAME: u32 = 0x0000_0001;
    const ATTR_CMN_DEVID: u32 = 0x0000_0002;
    const ATTR_CMN_OBJTYPE: u32 = 0x0000_0008;
    const ATTR_CMN_FILEID: u32 = 0x0200_0000;
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;

    const ATTR_FILE_LINKCOUNT: u32 = 0x0000_0001;
    const ATTR_FILE_ALLOCSIZE: u32 = 0x0000_0004;
    const ATTR_FILE_DATALENGTH: u32 = 0x0000_0200;

    const FSOPT_NOFOLLOW: u64 = 0x1;
    const VDIR: u32 = 2;
    const VLNK: u32 = 5;
    const BULK_BUF_SIZE: usize = 64 * 1024;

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

    struct OwnedFd(libc::c_int);

    impl Drop for OwnedFd {
        fn drop(&mut self) {
            if self.0 >= 0 {
                unsafe {
                    libc::close(self.0);
                }
            }
        }
    }

    #[inline]
    fn strip_nul(slice: &[u8]) -> &[u8] {
        match slice.iter().position(|&b| b == 0) {
            Some(pos) => &slice[..pos],
            None => slice,
        }
    }

    #[inline]
    fn read_unaligned_checked<T: Copy>(buf: &[u8], cursor: &mut usize, end: usize) -> Option<T> {
        let size = std::mem::size_of::<T>();
        let next = cursor.checked_add(size)?;
        if next > end || next > buf.len() {
            return None;
        }
        // SAFETY: `[*cursor .. *cursor + size]` is verified within `buf` and `end`.
        let val = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(*cursor) as *const T) };
        *cursor = next;
        Some(val)
    }

    pub(super) fn walk_preflight_dir(
        canonical: &Path,
        root_dev: u64,
        root_identity: (u64, u64),
    ) -> WalkStats {
        let mut stats = WalkStats {
            file_count: 0,
            allocated_bytes: 0,
            logical_bytes: 0,
            hardlinked_files: 0,
            sparse_files: 0,
            partial_inspection: false,
            identities: FxHashSet::default(),
        };
        stats.identities.insert(root_identity);

        let started = Instant::now();
        let mut entries_seen: usize = 0;
        let mut seen_hardlinks: FxHashSet<(u64, u64)> = FxHashSet::default();
        let mut stack: Vec<PathBuf> = vec![canonical.to_path_buf()];
        let mut buf: Vec<u8> = vec![0u8; BULK_BUF_SIZE];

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
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE | ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };

        'walk: while let Some(dir) = stack.pop() {
            if entries_seen >= PREFLIGHT_MAX_ENTRIES || started.elapsed() >= PREFLIGHT_WALK_TIMEOUT
            {
                stats.partial_inspection = true;
                break;
            }

            let Ok(cpath) = CString::new(dir.as_os_str().as_bytes()) else {
                stats.partial_inspection = true;
                continue;
            };
            let raw_fd = unsafe {
                libc::open(
                    cpath.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                )
            };
            if raw_fd < 0 {
                stats.partial_inspection = true;
                continue;
            }
            let fd = OwnedFd(raw_fd);

            loop {
                let ret = unsafe {
                    getattrlistbulk(
                        fd.0,
                        &mut attr_list,
                        buf.as_mut_ptr() as *mut libc::c_void,
                        buf.len(),
                        FSOPT_NOFOLLOW,
                    )
                };
                if ret < 0 {
                    stats.partial_inspection = true;
                    break;
                }
                if ret == 0 {
                    break;
                }

                let count = ret as usize;
                let mut offset = 0usize;
                for _ in 0..count {
                    entries_seen += 1;
                    if entries_seen >= PREFLIGHT_MAX_ENTRIES
                        || (entries_seen & 255 == 0 && started.elapsed() >= PREFLIGHT_WALK_TIMEOUT)
                    {
                        stats.partial_inspection = true;
                        break 'walk;
                    }

                    let entry_start = offset;
                    let mut len_cursor = entry_start;
                    let Some(entry_len_u32) =
                        read_unaligned_checked::<u32>(&buf, &mut len_cursor, buf.len())
                    else {
                        break;
                    };
                    let entry_len = entry_len_u32 as usize;
                    let Some(entry_end) = entry_start.checked_add(entry_len) else {
                        break;
                    };
                    if entry_len < 4 || entry_end > buf.len() {
                        break;
                    }
                    offset = entry_end;

                    let mut cursor = len_cursor;
                    let Some(returned) =
                        read_unaligned_checked::<AttributeSet>(&buf, &mut cursor, entry_end)
                    else {
                        continue;
                    };

                    let mut name_slice: Option<&[u8]> = None;
                    let mut dev_id: u64 = root_dev;
                    let mut obj_type: u32 = 0;
                    let mut file_id: u64 = 0;
                    let mut entry_err: u32 = 0;

                    if returned.commonattr & ATTR_CMN_NAME != 0 {
                        let ref_pos = cursor;
                        let Some(aref) =
                            read_unaligned_checked::<AttrReference>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        if aref.data_offset >= 0 {
                            if let Some(name_start) = ref_pos.checked_add(aref.data_offset as usize)
                            {
                                if let Some(name_end) = name_start.checked_add(aref.length as usize)
                                {
                                    if name_start >= entry_start && name_end <= entry_end {
                                        name_slice = Some(strip_nul(&buf[name_start..name_end]));
                                    }
                                }
                            }
                        }
                    }
                    if returned.commonattr & ATTR_CMN_DEVID != 0 {
                        let Some(d) = read_unaligned_checked::<i32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        dev_id = d as u32 as u64;
                    }
                    if returned.commonattr & ATTR_CMN_OBJTYPE != 0 {
                        let Some(ot) = read_unaligned_checked::<u32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        obj_type = ot;
                    }
                    if returned.commonattr & ATTR_CMN_FILEID != 0 {
                        let Some(fid) = read_unaligned_checked::<u64>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        file_id = fid;
                    }
                    if returned.commonattr & ATTR_CMN_ERROR != 0 {
                        let Some(err) = read_unaligned_checked::<u32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        entry_err = err;
                    }

                    let mut link_count: u32 = 1;
                    let mut alloc_size: u64 = 0;
                    let mut data_len: u64 = 0;

                    if returned.fileattr & ATTR_FILE_LINKCOUNT != 0 {
                        let Some(lc) = read_unaligned_checked::<u32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        link_count = lc;
                    }
                    if returned.fileattr & ATTR_FILE_ALLOCSIZE != 0 {
                        let Some(v) = read_unaligned_checked::<i64>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        alloc_size = v.max(0) as u64;
                    }
                    if returned.fileattr & ATTR_FILE_DATALENGTH != 0 {
                        let Some(v) = read_unaligned_checked::<i64>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        data_len = v.max(0) as u64;
                    }

                    if entry_err != 0 {
                        stats.partial_inspection = true;
                        continue;
                    }
                    let Some(name_bytes) = name_slice else {
                        continue;
                    };
                    if name_bytes == b"." || name_bytes == b".." {
                        continue;
                    }
                    if dev_id != root_dev {
                        continue;
                    }
                    if obj_type == VLNK {
                        continue;
                    }

                    let id_key = (dev_id, file_id);
                    if file_id != 0 && stats.identities.len() < PREFLIGHT_MAX_IDENTITIES {
                        stats.identities.insert(id_key);
                    }

                    if obj_type == VDIR {
                        stack.push(dir.join(OsStr::from_bytes(name_bytes)));
                    } else {
                        stats.file_count += 1;
                        let is_hardlinked = link_count > 1;
                        let is_dup_hardlink =
                            is_hardlinked && file_id != 0 && !seen_hardlinks.insert(id_key);
                        if is_hardlinked && !is_dup_hardlink {
                            stats.hardlinked_files += 1;
                        }
                        if !is_dup_hardlink {
                            stats.allocated_bytes =
                                stats.allocated_bytes.saturating_add(alloc_size);
                            stats.logical_bytes = stats.logical_bytes.saturating_add(data_len);
                            if data_len > alloc_size && alloc_size > 0 {
                                stats.sparse_files += 1;
                            }
                        }
                    }
                }
            }
        }

        stats
    }

    pub(super) fn measure_dir_bytes_bounded(
        root: &Path,
        timeout: Duration,
        max_entries: usize,
    ) -> u64 {
        let Ok(root_meta) = std::fs::symlink_metadata(root) else {
            return 0;
        };
        if !root_meta.is_dir() {
            return 0;
        }
        let root_dev = root_meta.dev();
        let started = Instant::now();
        let mut entries_seen = 0usize;
        let mut total_bytes = 0u64;
        let mut seen_hardlinks: FxHashSet<(u64, u64)> = FxHashSet::default();
        let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
        let mut buf: Vec<u8> = vec![0u8; BULK_BUF_SIZE];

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

        'walk: while let Some(dir) = stack.pop() {
            if entries_seen >= max_entries || started.elapsed() >= timeout {
                break;
            }
            let Ok(cpath) = CString::new(dir.as_os_str().as_bytes()) else {
                continue;
            };
            let raw_fd = unsafe {
                libc::open(
                    cpath.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                )
            };
            if raw_fd < 0 {
                continue;
            }
            let fd = OwnedFd(raw_fd);

            loop {
                let ret = unsafe {
                    getattrlistbulk(
                        fd.0,
                        &mut attr_list,
                        buf.as_mut_ptr() as *mut libc::c_void,
                        buf.len(),
                        FSOPT_NOFOLLOW,
                    )
                };
                if ret <= 0 {
                    break;
                }

                let count = ret as usize;
                let mut offset = 0usize;
                for _ in 0..count {
                    entries_seen += 1;
                    if entries_seen >= max_entries
                        || (entries_seen & 63 == 0 && started.elapsed() >= timeout)
                    {
                        break 'walk;
                    }

                    let entry_start = offset;
                    let mut len_cursor = entry_start;
                    let Some(entry_len_u32) =
                        read_unaligned_checked::<u32>(&buf, &mut len_cursor, buf.len())
                    else {
                        break;
                    };
                    let entry_len = entry_len_u32 as usize;
                    let Some(entry_end) = entry_start.checked_add(entry_len) else {
                        break;
                    };
                    if entry_len < 4 || entry_end > buf.len() {
                        break;
                    }
                    offset = entry_end;

                    let mut cursor = len_cursor;
                    let Some(returned) =
                        read_unaligned_checked::<AttributeSet>(&buf, &mut cursor, entry_end)
                    else {
                        continue;
                    };

                    let mut name_slice: Option<&[u8]> = None;
                    let mut dev_id: u64 = root_dev;
                    let mut obj_type: u32 = 0;
                    let mut file_id: u64 = 0;
                    let mut entry_err: u32 = 0;

                    if returned.commonattr & ATTR_CMN_NAME != 0 {
                        let ref_pos = cursor;
                        let Some(aref) =
                            read_unaligned_checked::<AttrReference>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        if aref.data_offset >= 0 {
                            if let Some(name_start) = ref_pos.checked_add(aref.data_offset as usize)
                            {
                                if let Some(name_end) = name_start.checked_add(aref.length as usize)
                                {
                                    if name_start >= entry_start && name_end <= entry_end {
                                        name_slice = Some(strip_nul(&buf[name_start..name_end]));
                                    }
                                }
                            }
                        }
                    }
                    if returned.commonattr & ATTR_CMN_DEVID != 0 {
                        let Some(d) = read_unaligned_checked::<i32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        dev_id = d as u32 as u64;
                    }
                    if returned.commonattr & ATTR_CMN_OBJTYPE != 0 {
                        let Some(ot) = read_unaligned_checked::<u32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        obj_type = ot;
                    }
                    if returned.commonattr & ATTR_CMN_FILEID != 0 {
                        let Some(fid) = read_unaligned_checked::<u64>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        file_id = fid;
                    }
                    if returned.commonattr & ATTR_CMN_ERROR != 0 {
                        let Some(err) = read_unaligned_checked::<u32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        entry_err = err;
                    }

                    let mut link_count: u32 = 1;
                    let mut alloc_size: u64 = 0;
                    if returned.fileattr & ATTR_FILE_LINKCOUNT != 0 {
                        let Some(lc) = read_unaligned_checked::<u32>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        link_count = lc;
                    }
                    if returned.fileattr & ATTR_FILE_ALLOCSIZE != 0 {
                        let Some(v) = read_unaligned_checked::<i64>(&buf, &mut cursor, entry_end)
                        else {
                            continue;
                        };
                        alloc_size = v.max(0) as u64;
                    }

                    let Some(name_bytes) = name_slice else {
                        continue;
                    };
                    if name_bytes == b"." || name_bytes == b".." || entry_err != 0 {
                        continue;
                    }
                    if dev_id != root_dev || obj_type == VLNK {
                        continue;
                    }

                    if obj_type == VDIR {
                        stack.push(dir.join(OsStr::from_bytes(name_bytes)));
                    } else {
                        let is_dup = link_count > 1
                            && file_id != 0
                            && !seen_hardlinks.insert((dev_id, file_id));
                        if !is_dup {
                            total_bytes = total_bytes.saturating_add(alloc_size);
                        }
                    }
                }
            }
        }

        total_bytes
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn walk_preflight_dir_unix(
    canonical: &Path,
    root_dev: u64,
    root_identity: (u64, u64),
) -> WalkStats {
    use std::os::unix::fs::MetadataExt;

    let mut stats = WalkStats {
        file_count: 0,
        allocated_bytes: 0,
        logical_bytes: 0,
        hardlinked_files: 0,
        sparse_files: 0,
        partial_inspection: false,
        identities: FxHashSet::default(),
    };
    stats.identities.insert(root_identity);

    let started = Instant::now();
    let mut entries_seen: usize = 0;
    let mut seen_hardlinks: FxHashSet<(u64, u64)> = FxHashSet::default();
    let mut stack: Vec<PathBuf> = vec![canonical.to_path_buf()];

    'walk: while let Some(dir) = stack.pop() {
        if entries_seen >= PREFLIGHT_MAX_ENTRIES || started.elapsed() >= PREFLIGHT_WALK_TIMEOUT {
            stats.partial_inspection = true;
            break;
        }

        let read_dir = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(_) => {
                stats.partial_inspection = true;
                continue;
            }
        };

        for entry_res in read_dir {
            entries_seen += 1;
            if entries_seen >= PREFLIGHT_MAX_ENTRIES
                || (entries_seen & 255 == 0 && started.elapsed() >= PREFLIGHT_WALK_TIMEOUT)
            {
                stats.partial_inspection = true;
                break 'walk;
            }

            let Ok(entry) = entry_res else {
                stats.partial_inspection = true;
                continue;
            };
            let child_path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&child_path) else {
                stats.partial_inspection = true;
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
            if stats.identities.len() < PREFLIGHT_MAX_IDENTITIES {
                stats.identities.insert(id_key);
            }

            if ft.is_dir() {
                stack.push(child_path);
            } else {
                stats.file_count += 1;
                let blocks = meta.blocks();
                let alloc = blocks.saturating_mul(512);
                let logical = meta.len();

                let is_hardlinked = meta.nlink() > 1;
                let is_dup_hardlink = is_hardlinked && !seen_hardlinks.insert(id_key);
                if is_hardlinked && !is_dup_hardlink {
                    stats.hardlinked_files += 1;
                }
                if !is_dup_hardlink {
                    stats.allocated_bytes = stats.allocated_bytes.saturating_add(alloc);
                    stats.logical_bytes = stats.logical_bytes.saturating_add(logical);
                    if logical > alloc && blocks > 0 {
                        stats.sparse_files += 1;
                    }
                }
            }
        }
    }

    stats
}

/// Inspect a file or directory before moving it to Trash:
/// counts files, allocated/logical bytes, hardlinks, sparse files, purpose classification,
/// and active open file handles via `lsof`.
pub fn inspect_trash_target(path: &Path) -> Result<TrashPreflight, String> {
    inspect_validated_target(validate_trash_target(path)?)
}

fn inspect_validated_target(canonical: PathBuf) -> Result<TrashPreflight, String> {
    let root_meta =
        std::fs::symlink_metadata(&canonical).map_err(|e| format!("无法读取目标信息: {}", e))?;

    let is_dir = root_meta.is_dir();
    let name = canonical
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| canonical.display().to_string());
    let purpose = classify_path_purpose(&canonical);

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        let root_dev = root_meta.dev();
        let root_identity = (root_dev, root_meta.ino());

        if !is_dir {
            let blocks = root_meta.blocks();
            let allocated_bytes = blocks.saturating_mul(512);
            let logical_bytes = root_meta.len();
            let hardlinked_files = if root_meta.nlink() > 1 { 1 } else { 0 };
            let sparse_files = if logical_bytes > allocated_bytes && blocks > 0 {
                1
            } else {
                0
            };

            let mut identities: FxHashSet<(u64, u64)> = FxHashSet::default();
            identities.insert(root_identity);

            // Fast targeted `lsof -- <canonical>` for single files (matches by (dev, ino) including hardlinks).
            let (active_handles, lsof_checked) = match run_lsof_raw(Some(&canonical)) {
                Some(buf) => (parse_lsof_handles(&buf, &identities), true),
                None => (Vec::new(), false),
            };

            return Ok(TrashPreflight {
                identity: filesystem_identity(&root_meta),
                path: canonical.display().to_string(),
                name,
                is_dir: false,
                file_count: 1,
                allocated_bytes,
                logical_bytes,
                hardlinked_files,
                sparse_files,
                purpose,
                active_handles,
                lsof_checked,
                partial_inspection: false,
            });
        }

        // For directories, run `lsof` concurrently with the fast directory walk to cut wall time.
        let (stats, lsof_raw) = std::thread::scope(|s| {
            let lsof_handle = s.spawn(|| run_lsof_raw(None));
            #[cfg(target_os = "macos")]
            let walk = macos_bulk::walk_preflight_dir(&canonical, root_dev, root_identity);
            #[cfg(not(target_os = "macos"))]
            let walk = walk_preflight_dir_unix(&canonical, root_dev, root_identity);
            let lsof_out = lsof_handle.join().ok().flatten();
            (walk, lsof_out)
        });

        let (active_handles, lsof_checked) = match lsof_raw {
            Some(buf) => (parse_lsof_handles(&buf, &stats.identities), true),
            None => (Vec::new(), false),
        };

        Ok(TrashPreflight {
            identity: filesystem_identity(&root_meta),
            path: canonical.display().to_string(),
            name,
            is_dir: true,
            file_count: stats.file_count,
            allocated_bytes: stats.allocated_bytes,
            logical_bytes: stats.logical_bytes,
            hardlinked_files: stats.hardlinked_files,
            sparse_files: stats.sparse_files,
            purpose,
            active_handles,
            lsof_checked,
            partial_inspection: stats.partial_inspection,
        })
    }

    #[cfg(not(unix))]
    {
        let (file_count, allocated_bytes, logical_bytes) = if !is_dir {
            (1, root_meta.len(), root_meta.len())
        } else {
            (0, 0, 0)
        };
        Ok(TrashPreflight {
            identity: filesystem_identity(&root_meta),
            path: canonical.display().to_string(),
            name,
            is_dir,
            file_count,
            allocated_bytes,
            logical_bytes,
            hardlinked_files: 0,
            sparse_files: 0,
            purpose,
            active_handles: Vec::new(),
            lsof_checked: false,
            partial_inspection: false,
        })
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use tempfile::TempDir;

    #[cfg(unix)]
    #[test]
    fn scanned_targets_must_still_match_the_scanned_path() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("root");
        let child = root.join("sub/file");
        std::fs::create_dir_all(child.parent().unwrap()).unwrap();
        std::fs::write(&child, b"ok").unwrap();
        let outside = base.join("root2");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("file"), b"outside").unwrap();

        assert_eq!(validate_scanned_target(&child, &root).unwrap(), child);
        for invalid in [
            &root,
            &outside,
            &root.join("../root2"),
            &root.join("missing"),
        ] {
            assert!(validate_scanned_target(invalid, &root).is_err());
        }
        for (name, destination) in [
            ("inside", root.join("sub")),
            ("outside", outside),
            ("broken", base.join("gone")),
        ] {
            let link = root.join(name);
            symlink(destination, &link).unwrap();
            assert!(validate_trash_target(&link).is_err());
            assert!(validate_trash_target(&link.join("")).is_err());
            assert!(inspect_scanned_target(&link, &root).is_err());
            assert!(validate_scanned_target(&link.join("file"), &root).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn preflight_identity_rejects_replacement_at_the_same_path() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let target = root.join("document");
        fs::write(&target, b"original").unwrap();
        let review = inspect_scanned_target(&target, &root).unwrap();
        assert!(validate_reviewed_target(&target, &root, &review.identity).is_ok());
        fs::rename(&target, root.join("previous")).unwrap();
        fs::write(&target, b"replacement").unwrap();
        assert!(validate_reviewed_target(&target, &root, &review.identity).is_err());
        assert!(validate_reviewed_target(&target, &root, "").is_err());
    }

    fn write_bytes(path: &Path, size: usize) {
        let mut f = File::create(path).unwrap();
        f.write_all(&vec![0x5Au8; size]).unwrap();
        f.sync_all().unwrap();
    }

    #[test]
    fn inspect_trash_target_fast_single_file_detects_open_handle_and_hardlink() {
        let tmp = TempDir::new().unwrap();
        let f1 = tmp.path().join("single.bin");
        let f2 = tmp.path().join("single_hl.bin");
        write_bytes(&f1, 32 * 1024);
        fs::hard_link(&f1, &f2).unwrap();

        // Open handle on f1, inspect hardlinked sibling f2 -> targeted lsof still matches by (dev, ino).
        let _open = File::open(&f1).unwrap();
        let pre = inspect_trash_target(&f2).unwrap();
        assert!(!pre.is_dir);
        assert_eq!(pre.file_count, 1);
        assert_eq!(pre.hardlinked_files, 1);
        assert!(pre.allocated_bytes > 0);
        assert_eq!(pre.logical_bytes, 32 * 1024);
        if pre.lsof_checked {
            let my_pid = std::process::id().to_string();
            assert!(
                pre.active_handles.iter().any(|h| h.pid == my_pid),
                "expected active_handles to include PID {}, got {:?}",
                my_pid,
                pre.active_handles
            );
        }
        drop(_open);

        // Once closed, targeted lsof should report lsof_checked = true and no handles from this PID.
        let closed_pre = inspect_trash_target(&f2).unwrap();
        assert!(closed_pre.lsof_checked);
        let my_pid = std::process::id().to_string();
        assert!(!closed_pre.active_handles.iter().any(|h| h.pid == my_pid));
    }

    #[test]
    fn inspect_trash_target_dir_walks_bulk_dedups_hardlinks_and_detects_handles() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("cache_dir");
        let nested = dir.join("sub");
        fs::create_dir_all(&nested).unwrap();

        let f1 = dir.join("a.bin");
        let f2 = nested.join("b.bin");
        let hl = nested.join("a_link.bin");
        write_bytes(&f1, 64 * 1024);
        write_bytes(&f2, 32 * 1024);
        fs::hard_link(&f1, &hl).unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(&f1, dir.join("sym.bin")).unwrap();

        let _open = File::open(&f2).unwrap();
        let pre = inspect_trash_target(&dir).unwrap();
        assert!(pre.is_dir);
        assert_eq!(pre.file_count, 3);
        assert_eq!(pre.hardlinked_files, 1);
        assert_eq!(pre.logical_bytes, 96 * 1024);
        assert!(pre.allocated_bytes > 0);
        assert!(!pre.partial_inspection);

        if pre.lsof_checked {
            let my_pid = std::process::id().to_string();
            assert!(
                pre.active_handles.iter().any(|h| h.pid == my_pid),
                "expected active_handles to include PID {}, got {:?}",
                my_pid,
                pre.active_handles
            );
        }
    }

    #[test]
    fn native_action_helpers_validate_nonexistent_paths_and_measure_trash() {
        let missing = Path::new("/nonexistent_disk_map_test_path_xyz");
        assert!(open_in_terminal(missing).is_err());
        assert!(quick_look(missing).is_err());

        // Bounded dir measurement works on a real directory.
        let tmp = TempDir::new().unwrap();
        write_bytes(&tmp.path().join("trash_item.bin"), 64 * 1024);
        let bytes = measure_dir_bytes_bounded(tmp.path(), Duration::from_secs(1), 100);
        assert!(bytes >= 64 * 1024);

        // `measure_trash_bytes` never panics even if ~/.Trash is TCC-restricted or empty.
        let _ = measure_trash_bytes();
    }
}
