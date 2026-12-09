use crate::model::{ScanSnapshot, SNAPSHOT_SCHEMA_VERSION};
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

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

fn cleanup_stale_tmp_files(cache_dir: &Path) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_tmp = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e == "tmp")
            .unwrap_or(false);
        if !is_tmp {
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
                let _ = fs::remove_file(&path);
            }
        }
    }
}

pub fn save_snapshot(cache_dir: &Path, snapshot: &ScanSnapshot) -> Result<PathBuf, String> {
    fs::create_dir_all(cache_dir)
        .map_err(|e| format!("无法创建缓存目录 {}: {}", cache_dir.display(), e))?;
    let digest = snapshot_digest_for_root(Path::new(&snapshot.root_path));
    let target = cache_dir.join(format!("snap-{:016x}.bin", digest));
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = cache_dir.join(format!(
        "snap-{:016x}.{}.{}.tmp",
        digest,
        std::process::id(),
        seq
    ));

    let write_res: Result<(), String> = (|| {
        let file =
            File::create(&tmp).map_err(|e| format!("写入快照失败 {}: {}", tmp.display(), e))?;
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        bincode::serialize_into(&mut writer, snapshot)
            .map_err(|e| format!("序列化快照失败: {}", e))?;
        writer
            .flush()
            .map_err(|e| format!("刷新快照缓冲区失败: {}", e))?;
        let file = writer
            .into_inner()
            .map_err(|e| format!("提交快照缓冲区失败: {}", e.error()))?;
        file.sync_data()
            .map_err(|e| format!("同步快照到磁盘失败: {}", e))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("提交快照失败: {}", e));
    }

    cleanup_stale_tmp_files(cache_dir);
    Ok(target)
}

fn load_snapshot_from_file(path: &Path, canonical_root: &str) -> Option<ScanSnapshot> {
    let file = File::open(path).ok()?;
    let reader = BufReader::with_capacity(256 * 1024, file);
    let snap: ScanSnapshot = bincode::deserialize_from(reader).ok()?;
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
