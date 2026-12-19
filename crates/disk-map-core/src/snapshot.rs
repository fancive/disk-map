use crate::model::{ScanSnapshot, SNAPSHOT_SCHEMA_VERSION};
use lz4_flex::frame::{FrameDecoder, FrameEncoder};
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

pub const SNAPSHOT_MAGIC: &[u8; 4] = b"DMAP";
pub const SNAPSHOT_FLAG_LZ4: u32 = 1;
const SNAPSHOT_HEADER_LEN: usize = 16;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
const STALE_TMP_AGE: Duration = Duration::from_secs(3600);

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

pub fn default_cache_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        #[cfg(target_os = "macos")]
        {
            return PathBuf::from(home)
                .join("Library")
                .join("Caches")
                .join("disk-map");
        }
        #[cfg(not(target_os = "macos"))]
        {
            return PathBuf::from(home).join(".cache").join("disk-map");
        }
    }
    std::env::temp_dir().join("disk-map")
}

fn snapshot_digest_for_root(root_path: &Path) -> u64 {
    let canonical = fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    fnv1a_64(canonical.to_string_lossy().as_bytes())
}

pub fn snapshot_file_for_root(cache_dir: &Path, root_path: &Path) -> PathBuf {
    let digest = snapshot_digest_for_root(root_path);
    cache_dir.join(format!("snap-{:016x}.bin", digest))
}

fn legacy_snapshot_file_for_root(cache_dir: &Path, root_path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    let mut hasher = DefaultHasher::new();
    canonical.to_string_lossy().hash(&mut hasher);
    let digest = hasher.finish();
    cache_dir.join(format!("snap-{:016x}.bin", digest))
}

// --cache-dir can point at a shared directory. Only consider names generated
// by our snapshot writer, never every *.tmp file in that directory.
fn is_snapshot_temp(name: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("snap-")
        .and_then(|s| s.strip_suffix(".tmp"))
    else {
        return false;
    };
    let mut parts = stem.split('.');
    let Some(digest) = parts.next() else {
        return false;
    };
    digest.len() == 16
        && digest.bytes().all(|b| b.is_ascii_hexdigit())
        && parts.next().is_some_and(|s| s.parse::<u32>().is_ok())
        && parts.next().is_some_and(|s| s.parse::<u64>().is_ok())
        && parts.next().is_none()
}

/// Write privately beside the destination and publish only a complete file.
/// A collision must never truncate or unlink a file we didn't create.
pub(crate) fn write_cache_atomically(
    target: &Path,
    write: impl FnOnce(File) -> Result<(), String>,
) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let (tmp, file) = loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = target.with_extension(format!("{}.{seq}.tmp", std::process::id()));
        match options.open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法创建缓存临时文件 {}: {}", tmp.display(), e)),
        }
    };
    let result = write(file).and_then(|()| {
        fs::rename(&tmp, target).map_err(|e| format!("提交缓存失败 {}: {}", target.display(), e))
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn cleanup_stale_tmp_files(cache_dir: &Path) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        if !entry.file_name().to_str().is_some_and(is_snapshot_temp) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if let Ok(age) = now.duration_since(modified) {
            if age >= STALE_TMP_AGE {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

pub fn save_snapshot(cache_dir: &Path, snapshot: &ScanSnapshot) -> Result<PathBuf, String> {
    fs::create_dir_all(cache_dir)
        .map_err(|e| format!("无法创建缓存目录 {}: {}", cache_dir.display(), e))?;
    let digest = snapshot_digest_for_root(Path::new(&snapshot.root_path));
    let target = cache_dir.join(format!("snap-{:016x}.bin", digest));
    write_cache_atomically(&target, |file| {
        let mut writer = BufWriter::with_capacity(256 * 1024, file);

        let mut header = [0u8; SNAPSHOT_HEADER_LEN];
        header[0..4].copy_from_slice(SNAPSHOT_MAGIC);
        header[4..8].copy_from_slice(&SNAPSHOT_SCHEMA_VERSION.to_le_bytes());
        header[8..12].copy_from_slice(&SNAPSHOT_FLAG_LZ4.to_le_bytes());
        header[12..16].copy_from_slice(&0u32.to_le_bytes());
        writer
            .write_all(&header)
            .map_err(|e| format!("写入快照头失败: {}", e))?;

        let mut encoder = FrameEncoder::new(writer);
        bincode::serialize_into(&mut encoder, snapshot)
            .map_err(|e| format!("序列化快照失败: {}", e))?;
        let mut writer = encoder
            .finish()
            .map_err(|e| format!("完成快照压缩失败: {}", e))?;
        writer
            .flush()
            .map_err(|e| format!("刷新快照缓冲区失败: {}", e))?;
        let file = writer
            .into_inner()
            .map_err(|e| format!("提交快照缓冲区失败: {}", e.error()))?;
        file.sync_data()
            .map_err(|e| format!("同步快照到磁盘失败: {}", e))?;
        Ok(())
    })?;

    cleanup_stale_tmp_files(cache_dir);
    Ok(target)
}

fn load_snapshot_from_file(path: &Path, canonical_root: &str) -> Option<ScanSnapshot> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);

    let mut header = [0u8; SNAPSHOT_HEADER_LEN];
    reader.read_exact(&mut header).ok()?;
    if &header[0..4] != SNAPSHOT_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(header[4..8].try_into().ok()?);
    if version != SNAPSHOT_SCHEMA_VERSION {
        return None;
    }
    let flags = u32::from_le_bytes(header[8..12].try_into().ok()?);
    if flags != SNAPSHOT_FLAG_LZ4 {
        return None;
    }

    let decoder = FrameDecoder::new(reader);
    let snap: ScanSnapshot = bincode::deserialize_from(decoder).ok()?;
    if snap.schema_version != SNAPSHOT_SCHEMA_VERSION {
        return None;
    }
    if snap.root_path != canonical_root {
        return None;
    }
    Some(snap)
}

pub fn load_snapshot(cache_dir: &Path, root_path: &Path) -> Option<ScanSnapshot> {
    let canonical = fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    let canonical_str = canonical.display().to_string();
    let target = snapshot_file_for_root(cache_dir, root_path);
    if target.exists() {
        return load_snapshot_from_file(&target, &canonical_str);
    }
    let legacy = legacy_snapshot_file_for_root(cache_dir, root_path);
    if legacy != target {
        return load_snapshot_from_file(&legacy, &canonical_str);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_write_preserves_previous_cache_and_cleans_temp() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("sample.bin");
        fs::write(&target, b"original").unwrap();
        let result = write_cache_atomically(&target, |mut file| {
            file.write_all(b"partial").unwrap();
            Err("interrupted".to_string())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"original");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
