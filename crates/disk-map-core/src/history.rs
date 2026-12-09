use crate::model::ScanSnapshot;
use crate::policy::{classify_path_purpose, PathPurpose};
use lz4_flex::frame::{FrameDecoder, FrameEncoder};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const HISTORY_MAGIC: &[u8; 4] = b"DMHS";
const HISTORY_SCHEMA_VERSION: u32 = 1;
const HISTORY_FLAG_LZ4: u32 = 1;
const HISTORY_HEADER_LEN: usize = 16;

const HISTORY_DIR_MIN_BYTES: u64 = 1_048_576; // 1 MiB
const SMALL_ROOT_THRESHOLD_BYTES: u64 = 5 * 1024 * 1024; // 5 MiB
const MAX_UNPINNED_BASELINES: usize = 5;
const MAX_PINNED_BASELINES: usize = 10;
const MAX_TOP_GROWN: usize = 40;
const MAX_TOP_SHRUNK: usize = 20;
const MAX_MOVED_DIRS: usize = 50;
const MAX_GROWTH_NODES: usize = 500;
const PASSTHROUGH_RATIO: f64 = 0.85;

static HISTORY_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryBaselineMeta {
    pub id: String,
    pub root_path: String,
    pub captured_at_unix: i64,
    pub total_bytes: u64,
    pub dir_count: usize,
    pub pinned: bool,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryDirRecord {
    pub path: String,
    pub ino: u64,
    pub allocated_bytes: u64,
    pub file_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryBaseline {
    pub meta: HistoryBaselineMeta,
    pub dirs: Vec<HistoryDirRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffEntry {
    pub key: String,
    pub node_id: Option<u32>,
    pub name: String,
    pub path: String,
    pub relative_path: String,
    pub current_bytes: u64,
    pub baseline_bytes: u64,
    pub delta_bytes: i64,
    pub purpose: PathPurpose,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MovedDirEntry {
    pub ino: u64,
    pub from_path: String,
    pub to_path: String,
    pub allocated_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotDiff {
    pub baseline: HistoryBaselineMeta,
    pub current_total_bytes: u64,
    pub baseline_total_bytes: u64,
    pub net_delta_bytes: i64,
    pub top_grown: Vec<DiffEntry>,
    pub top_shrunk: Vec<DiffEntry>,
    pub moved_dirs: Vec<MovedDirEntry>,
    pub growth_by_node_id: Vec<(u32, i64)>,
}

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

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn canonical_root_string(root_path: &Path) -> String {
    let canonical = fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
    canonical.to_string_lossy().into_owned()
}

fn history_dir_for_root(cache_dir: &Path, root_path: &Path) -> PathBuf {
    let canonical = canonical_root_string(root_path);
    let digest = fnv1a_64(canonical.as_bytes());
    cache_dir.join("history").join(format!("{:016x}", digest))
}

fn is_valid_baseline_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn next_baseline_id(captured_at_unix: i64, pinned: bool) -> String {
    let seq = HISTORY_SEQ.fetch_add(1, Ordering::Relaxed);
    let prefix = if pinned { "pin" } else { "auto" };
    format!(
        "{}-{}-{}-{}",
        prefix,
        captured_at_unix.max(0),
        std::process::id(),
        seq
    )
}

fn collect_baseline_dirs(snapshot: &ScanSnapshot) -> Vec<HistoryDirRecord> {
    let Some(root_node) = snapshot.nodes.first() else {
        return Vec::new();
    };
    if !root_node.alive {
        return Vec::new();
    }

    let min_bytes = if root_node.total_allocated_bytes < SMALL_ROOT_THRESHOLD_BYTES {
        1
    } else {
        HISTORY_DIR_MIN_BYTES
    };

    let mut dirs = Vec::new();
    let root_path = snapshot.root_path.trim_end_matches('/');
    let root_str = if root_path.is_empty() {
        "/".to_string()
    } else {
        root_path.to_string()
    };

    // Always include root node 0.
    dirs.push(HistoryDirRecord {
        path: root_str.clone(),
        ino: root_node.ino,
        allocated_bytes: root_node.total_allocated_bytes,
        file_count: root_node.total_file_count,
    });

    struct Frame {
        id: u32,
        next_child: usize,
        saved_len: usize,
    }

    let mut path_buf = root_str;
    let mut stack = vec![Frame {
        id: 0,
        next_child: 0,
        saved_len: 0,
    }];

    while let Some(frame) = stack.last_mut() {
        let Some(node) = snapshot.nodes.get(frame.id as usize) else {
            stack.pop();
            continue;
        };
        if frame.next_child >= node.children.len() {
            let saved = frame.saved_len;
            let is_root = frame.id == 0;
            stack.pop();
            if !is_root {
                path_buf.truncate(saved);
            }
            continue;
        }

        let cid = node.children[frame.next_child];
        frame.next_child += 1;

        let Some(child) = snapshot.nodes.get(cid as usize) else {
            continue;
        };
        if !child.alive || child.total_allocated_bytes < min_bytes {
            continue;
        }

        let saved_len = path_buf.len();
        if path_buf != "/" {
            path_buf.push('/');
        }
        path_buf.push_str(&child.name);

        dirs.push(HistoryDirRecord {
            path: path_buf.clone(),
            ino: child.ino,
            allocated_bytes: child.total_allocated_bytes,
            file_count: child.total_file_count,
        });

        if !child.children.is_empty() {
            stack.push(Frame {
                id: cid,
                next_child: 0,
                saved_len,
            });
        } else {
            path_buf.truncate(saved_len);
        }
    }

    dirs
}

fn build_baseline(
    snapshot: &ScanSnapshot,
    pinned: bool,
    label: Option<String>,
    captured_at_unix: i64,
) -> HistoryBaseline {
    let dirs = collect_baseline_dirs(snapshot);
    let total_bytes = snapshot
        .nodes
        .first()
        .filter(|n| n.alive)
        .map(|n| n.total_allocated_bytes)
        .unwrap_or(0);
    let clean_label = label
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let meta = HistoryBaselineMeta {
        id: next_baseline_id(captured_at_unix, pinned),
        root_path: snapshot.root_path.clone(),
        captured_at_unix,
        total_bytes,
        dir_count: dirs.len(),
        pinned,
        label: clean_label,
    };
    HistoryBaseline { meta, dirs }
}

fn save_baseline(cache_dir: &Path, baseline: &HistoryBaseline) -> Result<PathBuf, String> {
    if !is_valid_baseline_id(&baseline.meta.id) {
        return Err(format!("无效的历史基线 ID: {}", baseline.meta.id));
    }
    let dir = history_dir_for_root(cache_dir, Path::new(&baseline.meta.root_path));
    fs::create_dir_all(&dir)
        .map_err(|e| format!("无法创建历史基线目录 {}: {}", dir.display(), e))?;

    let target = dir.join(format!("{}.hsnap", baseline.meta.id));
    let seq = HISTORY_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        "{}.{}.{}.tmp",
        baseline.meta.id,
        std::process::id(),
        seq
    ));

    let write_res: Result<(), String> = (|| {
        let file = File::create(&tmp)
            .map_err(|e| format!("创建历史基线临时文件失败 {}: {}", tmp.display(), e))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);

        let mut header = [0u8; HISTORY_HEADER_LEN];
        header[0..4].copy_from_slice(HISTORY_MAGIC);
        header[4..8].copy_from_slice(&HISTORY_SCHEMA_VERSION.to_le_bytes());
        header[8..12].copy_from_slice(&HISTORY_FLAG_LZ4.to_le_bytes());
        header[12..16].copy_from_slice(&0u32.to_le_bytes());
        writer
            .write_all(&header)
            .map_err(|e| format!("写入历史基线头失败: {}", e))?;

        let mut encoder = FrameEncoder::new(writer);
        bincode::serialize_into(&mut encoder, baseline)
            .map_err(|e| format!("序列化历史基线失败: {}", e))?;
        let mut writer = encoder
            .finish()
            .map_err(|e| format!("完成历史基线压缩失败: {}", e))?;
        writer
            .flush()
            .map_err(|e| format!("刷新历史基线缓冲区失败: {}", e))?;
        let file = writer
            .into_inner()
            .map_err(|e| format!("提交历史基线缓冲区失败: {}", e.error()))?;
        file.sync_data()
            .map_err(|e| format!("同步历史基线到磁盘失败: {}", e))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("提交历史基线失败: {}", e));
    }

    Ok(target)
}

fn read_baseline_file(path: &Path) -> Option<HistoryBaseline> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);

    let mut header = [0u8; HISTORY_HEADER_LEN];
    reader.read_exact(&mut header).ok()?;
    if &header[0..4] != HISTORY_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(header[4..8].try_into().ok()?);
    if version != HISTORY_SCHEMA_VERSION {
        return None;
    }
    let flags = u32::from_le_bytes(header[8..12].try_into().ok()?);
    if flags != HISTORY_FLAG_LZ4 {
        return None;
    }

    let decoder = FrameDecoder::new(reader);
    bincode::deserialize_from(decoder).ok()
}

fn prune_baselines(cache_dir: &Path, root_path: &Path) {
    let dir = history_dir_for_root(cache_dir, root_path);
    let all = list_history_baselines(cache_dir, root_path);
    let mut unpinned_seen = 0usize;
    let mut pinned_seen = 0usize;

    for meta in all {
        if meta.pinned {
            pinned_seen += 1;
            if pinned_seen > MAX_PINNED_BASELINES && is_valid_baseline_id(&meta.id) {
                let _ = fs::remove_file(dir.join(format!("{}.hsnap", meta.id)));
            }
        } else {
            unpinned_seen += 1;
            if unpinned_seen > MAX_UNPINNED_BASELINES && is_valid_baseline_id(&meta.id) {
                let _ = fs::remove_file(dir.join(format!("{}.hsnap", meta.id)));
            }
        }
    }
}

/// Record an automatic unpinned history baseline if none exists yet or the newest unpinned
/// baseline is at least `min_interval_secs` old. Prunes oldest unpinned baselines beyond 5.
pub fn maybe_record_history_baseline(
    cache_dir: &Path,
    snapshot: &ScanSnapshot,
    min_interval_secs: i64,
) -> Result<Option<HistoryBaselineMeta>, String> {
    if snapshot.nodes.is_empty() || !snapshot.nodes[0].alive {
        return Ok(None);
    }
    let root_path = Path::new(&snapshot.root_path);
    let now = unix_now();
    let existing = list_history_baselines(cache_dir, root_path);
    if min_interval_secs > 0 {
        if let Some(latest_unpinned) = existing.iter().find(|m| !m.pinned) {
            if now.saturating_sub(latest_unpinned.captured_at_unix) < min_interval_secs {
                return Ok(None);
            }
        }
    }

    let baseline = build_baseline(snapshot, false, None, now);
    save_baseline(cache_dir, &baseline)?;
    prune_baselines(cache_dir, root_path);
    Ok(Some(baseline.meta))
}

/// Always record a pinned history baseline for `snapshot`. Keeps up to 10 pinned baselines.
pub fn pin_history_baseline(
    cache_dir: &Path,
    snapshot: &ScanSnapshot,
    label: Option<String>,
) -> Result<HistoryBaselineMeta, String> {
    if snapshot.nodes.is_empty() || !snapshot.nodes[0].alive {
        return Err("当前快照为空，无法固定历史基线".to_string());
    }
    let now = unix_now();
    let baseline = build_baseline(snapshot, true, label, now);
    save_baseline(cache_dir, &baseline)?;
    prune_baselines(cache_dir, Path::new(&snapshot.root_path));
    Ok(baseline.meta)
}

/// List all saved history baseline metadata for `root_path`, sorted newest-first.
pub fn list_history_baselines(cache_dir: &Path, root_path: &Path) -> Vec<HistoryBaselineMeta> {
    let dir = history_dir_for_root(cache_dir, root_path);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let expected_root = canonical_root_string(root_path);
    let mut metas = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("hsnap") {
            continue;
        }
        let Some(baseline) = read_baseline_file(&path) else {
            continue;
        };
        if !is_valid_baseline_id(&baseline.meta.id) {
            continue;
        }
        let baseline_canon = canonical_root_string(Path::new(&baseline.meta.root_path));
        if baseline_canon != expected_root && baseline.meta.root_path != root_path.to_string_lossy()
        {
            continue;
        }
        metas.push(baseline.meta);
    }

    metas.sort_unstable_by(|a, b| {
        b.captured_at_unix
            .cmp(&a.captured_at_unix)
            .then_with(|| b.id.cmp(&a.id))
    });
    metas
}

/// Load a specific history baseline by validated `baseline_id`.
pub fn load_history_baseline(
    cache_dir: &Path,
    root_path: &Path,
    baseline_id: &str,
) -> Option<HistoryBaseline> {
    if !is_valid_baseline_id(baseline_id) {
        return None;
    }
    let path = history_dir_for_root(cache_dir, root_path).join(format!("{}.hsnap", baseline_id));
    let baseline = read_baseline_file(&path)?;
    if baseline.meta.id != baseline_id {
        return None;
    }
    Some(baseline)
}

fn is_same_or_ancestor(ancestor: &str, candidate: &str) -> bool {
    if ancestor == candidate {
        return true;
    }
    if ancestor == "/" {
        return candidate.starts_with('/');
    }
    candidate
        .strip_prefix(ancestor)
        .map(|rest| rest.starts_with('/'))
        .unwrap_or(false)
}

fn paths_overlap(a: &str, b: &str) -> bool {
    is_same_or_ancestor(a, b) || is_same_or_ancestor(b, a)
}

fn strip_relative_path(root_path: &str, full_path: &str) -> String {
    let base = root_path.trim_end_matches('/');
    if base.is_empty() {
        full_path.trim_start_matches('/').to_string()
    } else if let Some(rest) = full_path.strip_prefix(base) {
        if rest.is_empty() || rest.starts_with('/') {
            rest.trim_start_matches('/').to_string()
        } else {
            full_path.to_string()
        }
    } else {
        full_path.to_string()
    }
}

fn saturating_delta_i64(current: u64, baseline: u64) -> i64 {
    (current as i128 - baseline as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

fn normalize_dir_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn parent_path_str(path: &str) -> Option<&str> {
    if path == "/" || path.is_empty() {
        return None;
    }
    let idx = path.rfind('/')?;
    if idx == 0 {
        Some("/")
    } else {
        Some(&path[..idx])
    }
}

fn basename_str(path: &str) -> String {
    if path == "/" {
        return "/".to_string();
    }
    path.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

struct CurrentDirInfo {
    node_id: u32,
    name: String,
    ino: u64,
    bytes: u64,
}

fn collect_current_alive_dirs(snapshot: &ScanSnapshot) -> FxHashMap<String, CurrentDirInfo> {
    let mut map: FxHashMap<String, CurrentDirInfo> = FxHashMap::default();
    let Some(root_node) = snapshot.nodes.first() else {
        return map;
    };
    if !root_node.alive {
        return map;
    }

    let root_str = normalize_dir_path(&snapshot.root_path);
    map.insert(
        root_str.clone(),
        CurrentDirInfo {
            node_id: 0,
            name: root_node.name.clone(),
            ino: root_node.ino,
            bytes: root_node.total_allocated_bytes,
        },
    );

    struct Frame {
        id: u32,
        next_child: usize,
        saved_len: usize,
    }

    let mut path_buf = root_str;
    let mut stack = vec![Frame {
        id: 0,
        next_child: 0,
        saved_len: 0,
    }];

    while let Some(frame) = stack.last_mut() {
        let Some(node) = snapshot.nodes.get(frame.id as usize) else {
            stack.pop();
            continue;
        };
        if frame.next_child >= node.children.len() {
            let saved = frame.saved_len;
            let is_root = frame.id == 0;
            stack.pop();
            if !is_root {
                path_buf.truncate(saved);
            }
            continue;
        }

        let cid = node.children[frame.next_child];
        frame.next_child += 1;

        let Some(child) = snapshot.nodes.get(cid as usize) else {
            continue;
        };
        if !child.alive {
            continue;
        }

        let saved_len = path_buf.len();
        if path_buf != "/" {
            path_buf.push('/');
        }
        path_buf.push_str(&child.name);

        map.insert(
            path_buf.clone(),
            CurrentDirInfo {
                node_id: cid,
                name: child.name.clone(),
                ino: child.ino,
                bytes: child.total_allocated_bytes,
            },
        );

        if !child.children.is_empty() {
            stack.push(Frame {
                id: cid,
                next_child: 0,
                saved_len,
            });
        } else {
            path_buf.truncate(saved_len);
        }
    }

    map
}

/// Compare the live `snapshot` against a saved `baseline`, detecting same-inode directory
/// moves/renames, per-node growth/shrink deltas, and deduplicated leaf culprits.
pub fn compute_snapshot_diff(snapshot: &ScanSnapshot, baseline: &HistoryBaseline) -> SnapshotDiff {
    let root_norm = normalize_dir_path(&snapshot.root_path);
    let current_total_bytes = snapshot
        .nodes
        .first()
        .filter(|n| n.alive)
        .map(|n| n.total_allocated_bytes)
        .unwrap_or(0);
    let baseline_total_bytes = baseline.meta.total_bytes;
    let net_delta_bytes = saturating_delta_i64(current_total_bytes, baseline_total_bytes);

    let current_by_path = collect_current_alive_dirs(snapshot);
    let mut baseline_by_path: FxHashMap<String, (u64, u64)> = FxHashMap::default();
    for rec in &baseline.dirs {
        baseline_by_path.insert(
            normalize_dir_path(&rec.path),
            (rec.ino, rec.allocated_bytes),
        );
    }

    // 1. Inode-aware move/rename detection:
    //    Match non-root vanished baseline dirs (`ino != 0`) to newly appeared current dirs
    //    carrying the exact same `ino`.
    let mut new_current_by_ino: FxHashMap<u64, String> = FxHashMap::default();
    for (path, cur) in &current_by_path {
        if path == &root_norm || cur.ino == 0 || baseline_by_path.contains_key(path) {
            continue;
        }
        new_current_by_ino
            .entry(cur.ino)
            .or_insert_with(|| path.clone());
    }

    let mut raw_moves: Vec<MovedDirEntry> = Vec::new();
    let mut moved_from_paths: FxHashSet<String> = FxHashSet::default();
    let mut moved_to_paths: FxHashSet<String> = FxHashSet::default();

    for (from_path, &(ino, base_bytes)) in &baseline_by_path {
        if from_path == &root_norm || ino == 0 || current_by_path.contains_key(from_path) {
            continue;
        }
        if let Some(to_path) = new_current_by_ino.get(&ino) {
            let cur_bytes = current_by_path
                .get(to_path)
                .map(|c| c.bytes)
                .unwrap_or(base_bytes);
            moved_from_paths.insert(from_path.clone());
            moved_to_paths.insert(to_path.clone());
            raw_moves.push(MovedDirEntry {
                ino,
                from_path: from_path.clone(),
                to_path: to_path.clone(),
                allocated_bytes: cur_bytes,
            });
        }
    }

    // Keep outermost moved dirs (avoid listing both `a -> b` and `a/sub -> b/sub`).
    raw_moves.sort_unstable_by(|a, b| {
        a.from_path
            .len()
            .cmp(&b.from_path.len())
            .then_with(|| b.allocated_bytes.cmp(&a.allocated_bytes))
            .then_with(|| a.from_path.cmp(&b.from_path))
    });
    let mut moved_dirs: Vec<MovedDirEntry> = Vec::new();
    for mv in raw_moves {
        let nested_under_existing = moved_dirs.iter().any(|outer| {
            is_same_or_ancestor(&outer.from_path, &mv.from_path)
                && is_same_or_ancestor(&outer.to_path, &mv.to_path)
        });
        if !nested_under_existing {
            moved_dirs.push(mv);
        }
    }
    moved_dirs.sort_unstable_by(|a, b| {
        b.allocated_bytes
            .cmp(&a.allocated_bytes)
            .then_with(|| a.to_path.cmp(&b.to_path))
    });
    moved_dirs.truncate(MAX_MOVED_DIRS);

    // 2. Compute per-dir deltas for all non-root dirs (union of current alive + baseline).
    struct RawDelta {
        path: String,
        node_id: Option<u32>,
        name: String,
        current_bytes: u64,
        baseline_bytes: u64,
        delta_bytes: i64,
    }

    let mut delta_by_path: FxHashMap<String, i64> = FxHashMap::default();
    let mut children_by_parent: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut raw_entries: Vec<RawDelta> =
        Vec::with_capacity(current_by_path.len() + baseline_by_path.len());
    let mut growth_by_node_id: Vec<(u32, i64)> = Vec::new();

    for (path, cur) in &current_by_path {
        if path == &root_norm {
            continue;
        }
        let base_bytes = baseline_by_path.get(path).map(|&(_, b)| b).unwrap_or(0);
        let delta = saturating_delta_i64(cur.bytes, base_bytes);
        delta_by_path.insert(path.clone(), delta);
        if let Some(parent) = parent_path_str(path) {
            children_by_parent
                .entry(parent.to_string())
                .or_default()
                .push(path.clone());
        }
        if delta != 0 && !moved_to_paths.contains(path) {
            growth_by_node_id.push((cur.node_id, delta));
        }
        raw_entries.push(RawDelta {
            path: path.clone(),
            node_id: Some(cur.node_id),
            name: cur.name.clone(),
            current_bytes: cur.bytes,
            baseline_bytes: base_bytes,
            delta_bytes: delta,
        });
    }

    for (path, &(_ino, base_bytes)) in &baseline_by_path {
        if path == &root_norm || current_by_path.contains_key(path) {
            continue;
        }
        let delta = saturating_delta_i64(0, base_bytes);
        delta_by_path.insert(path.clone(), delta);
        if let Some(parent) = parent_path_str(path) {
            children_by_parent
                .entry(parent.to_string())
                .or_default()
                .push(path.clone());
        }
        raw_entries.push(RawDelta {
            path: path.clone(),
            node_id: None,
            name: basename_str(path),
            current_bytes: 0,
            baseline_bytes: base_bytes,
            delta_bytes: delta,
        });
    }

    growth_by_node_id.sort_unstable_by(|a, b| {
        b.1.unsigned_abs()
            .cmp(&a.1.unsigned_abs())
            .then_with(|| a.0.cmp(&b.0))
    });
    growth_by_node_id.truncate(MAX_GROWTH_NODES);

    // 3. Filter top_grown and top_shrunk: exclude move pairs, skip passthrough ancestors
    //    (single child >= 85% of delta), and deduplicate parent/child overlaps.
    let mut grown_candidates: Vec<&RawDelta> = raw_entries
        .iter()
        .filter(|e| e.delta_bytes > 0 && !moved_to_paths.contains(&e.path))
        .filter(|e| {
            let Some(children) = children_by_parent.get(&e.path) else {
                return true;
            };
            let denom = e.delta_bytes as f64;
            !children.iter().any(|child_path| {
                delta_by_path
                    .get(child_path)
                    .copied()
                    .map(|cd| cd > 0 && (cd as f64) / denom >= PASSTHROUGH_RATIO)
                    .unwrap_or(false)
            })
        })
        .collect();

    grown_candidates.sort_unstable_by(|a, b| {
        b.delta_bytes
            .cmp(&a.delta_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });

    let mut top_grown: Vec<DiffEntry> = Vec::with_capacity(MAX_TOP_GROWN);
    for cand in grown_candidates {
        if top_grown.len() >= MAX_TOP_GROWN {
            break;
        }
        if top_grown.iter().any(|s| paths_overlap(&s.path, &cand.path)) {
            continue;
        }
        let key = match cand.node_id {
            Some(id) => format!("dir:{}", id),
            None => format!("removed:{}", cand.path),
        };
        top_grown.push(DiffEntry {
            key,
            node_id: cand.node_id,
            name: cand.name.clone(),
            relative_path: strip_relative_path(&snapshot.root_path, &cand.path),
            purpose: classify_path_purpose(Path::new(&cand.path)),
            path: cand.path.clone(),
            current_bytes: cand.current_bytes,
            baseline_bytes: cand.baseline_bytes,
            delta_bytes: cand.delta_bytes,
        });
    }

    let mut shrunk_candidates: Vec<&RawDelta> = raw_entries
        .iter()
        .filter(|e| e.delta_bytes < 0 && !moved_from_paths.contains(&e.path))
        .filter(|e| {
            let Some(children) = children_by_parent.get(&e.path) else {
                return true;
            };
            let denom = e.delta_bytes.unsigned_abs() as f64;
            !children.iter().any(|child_path| {
                delta_by_path
                    .get(child_path)
                    .copied()
                    .map(|cd| cd < 0 && (cd.unsigned_abs() as f64) / denom >= PASSTHROUGH_RATIO)
                    .unwrap_or(false)
            })
        })
        .collect();

    shrunk_candidates.sort_unstable_by(|a, b| {
        a.delta_bytes
            .cmp(&b.delta_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });

    let mut top_shrunk: Vec<DiffEntry> = Vec::with_capacity(MAX_TOP_SHRUNK);
    for cand in shrunk_candidates {
        if top_shrunk.len() >= MAX_TOP_SHRUNK {
            break;
        }
        if top_shrunk
            .iter()
            .any(|s| paths_overlap(&s.path, &cand.path))
        {
            continue;
        }
        let key = match cand.node_id {
            Some(id) => format!("dir:{}", id),
            None => format!("removed:{}", cand.path),
        };
        top_shrunk.push(DiffEntry {
            key,
            node_id: cand.node_id,
            name: cand.name.clone(),
            relative_path: strip_relative_path(&snapshot.root_path, &cand.path),
            purpose: classify_path_purpose(Path::new(&cand.path)),
            path: cand.path.clone(),
            current_bytes: cand.current_bytes,
            baseline_bytes: cand.baseline_bytes,
            delta_bytes: cand.delta_bytes,
        });
    }

    SnapshotDiff {
        baseline: baseline.meta.clone(),
        current_total_bytes,
        baseline_total_bytes,
        net_delta_bytes,
        top_grown,
        top_shrunk,
        moved_dirs,
        growth_by_node_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::incremental::run_full_scan;
    use crate::macos_scan::ScanOptions;
    use std::fs::File;
    use std::io::Write;
    use tempfile::TempDir;

    fn write_bytes(path: &Path, size: usize) {
        let mut f = File::create(path).unwrap();
        let buf = vec![0x5Au8; size];
        f.write_all(&buf).unwrap();
        f.sync_all().unwrap();
    }

    #[test]
    fn history_baseline_roundtrip_diff_and_inode_move_detection() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let cache = TempDir::new().unwrap();

        // Build initial directory layout:
        // - Library/Developer/Xcode/DerivedData (will grow)
        // - old_exports (will shrink / be removed)
        // - movable_media/clips (will be renamed via `mv` keeping same inode!)
        fs::create_dir_all(root.join("Library/Developer/Xcode/DerivedData")).unwrap();
        fs::create_dir_all(root.join("old_exports")).unwrap();
        fs::create_dir_all(root.join("movable_media/clips")).unwrap();

        write_bytes(
            &root.join("Library/Developer/Xcode/DerivedData/base.bin"),
            32 * 1024,
        );
        write_bytes(&root.join("old_exports/archive.bin"), 256 * 1024);
        write_bytes(&root.join("movable_media/clips/video.bin"), 512 * 1024);

        let snap_before = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();

        // Record auto baseline, verify min_interval skipping, and pin a baseline.
        let auto_meta = maybe_record_history_baseline(cache.path(), &snap_before, 21_600)
            .unwrap()
            .expect("first auto baseline should be recorded");
        assert!(!auto_meta.pinned);
        assert!(
            maybe_record_history_baseline(cache.path(), &snap_before, 21_600)
                .unwrap()
                .is_none(),
            "second auto baseline within interval should be skipped"
        );

        let pinned_meta = pin_history_baseline(
            cache.path(),
            &snap_before,
            Some("before-cleanup".to_string()),
        )
        .unwrap();
        assert!(pinned_meta.pinned);
        assert_eq!(pinned_meta.label.as_deref(), Some("before-cleanup"));

        let listed = list_history_baselines(cache.path(), root);
        assert_eq!(listed.len(), 2);

        // Path traversal in baseline_id must be rejected.
        assert!(load_history_baseline(cache.path(), root, "../escape").is_none());
        assert!(load_history_baseline(cache.path(), root, "a/b").is_none());

        let loaded = load_history_baseline(cache.path(), root, &pinned_meta.id)
            .expect("pinned baseline should roundtrip from disk");
        assert_eq!(
            loaded.meta.total_bytes,
            snap_before.nodes[0].total_allocated_bytes
        );

        // Mutate filesystem:
        // 1. Grow DerivedData significantly.
        write_bytes(
            &root.join("Library/Developer/Xcode/DerivedData/new_build.bin"),
            384 * 1024,
        );
        // 2. Shrink old_exports by deleting its file and directory.
        fs::remove_dir_all(root.join("old_exports")).unwrap();
        // 3. Rename movable_media -> relocated_media (same inode!).
        fs::rename(root.join("movable_media"), root.join("relocated_media")).unwrap();

        let snap_after = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let diff = compute_snapshot_diff(&snap_after, &loaded);

        // Inode move detection: movable_media -> relocated_media detected once (outermost),
        // and NOT misreported in top_grown / top_shrunk.
        assert_eq!(diff.moved_dirs.len(), 1, "expected 1 outermost moved dir");
        assert!(diff.moved_dirs[0].from_path.ends_with("/movable_media"));
        assert!(diff.moved_dirs[0].to_path.ends_with("/relocated_media"));
        assert!(diff.moved_dirs[0].allocated_bytes >= 512 * 1024);
        assert!(
            !diff
                .top_grown
                .iter()
                .any(|e| e.relative_path.contains("relocated_media")),
            "moved dir must not be misreported in top_grown: {:?}",
            diff.top_grown
        );
        assert!(
            !diff
                .top_shrunk
                .iter()
                .any(|e| e.relative_path.contains("movable_media")),
            "moved dir must not be misreported in top_shrunk: {:?}",
            diff.top_shrunk
        );

        // Passthrough ancestors (Library, Developer, Xcode) skipped; leaf culprit DerivedData reported.
        let grown_rel: Vec<&str> = diff
            .top_grown
            .iter()
            .map(|e| e.relative_path.as_str())
            .collect();
        assert_eq!(grown_rel, vec!["Library/Developer/Xcode/DerivedData"]);
        assert!(diff.top_grown[0].delta_bytes >= 384 * 1024);
        assert_eq!(diff.top_grown[0].purpose, PathPurpose::RebuildableCache);

        // Deleted old_exports reported in top_shrunk.
        let shrunk_rel: Vec<&str> = diff
            .top_shrunk
            .iter()
            .map(|e| e.relative_path.as_str())
            .collect();
        assert_eq!(shrunk_rel, vec!["old_exports"]);
        assert!(diff.top_shrunk[0].delta_bytes <= -(256 * 1024));
        assert_eq!(diff.top_shrunk[0].node_id, None);

        // growth_by_node_id populated for alive grown directories.
        assert!(!diff.growth_by_node_id.is_empty());
    }
}
