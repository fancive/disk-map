use crate::fsevents::{self, DirtyPath, IncrementalDelta};
use crate::macos_scan::{
    fast_sum_subtree, scan_full_with_live, scan_single_dir, unix_now, LiveScanPreview, ScanOptions,
    ShardedInodeSet,
};
use crate::model::{AccessError, DirNode, ExcludedEntry, ScanMode, ScanProgress, ScanSnapshot};
use crate::policy::{
    build_exclusions, canonical_data_path, exclusion_reason, is_known_small_file_component,
    should_aggregate_dir,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

pub const MAX_FULL_AGE_SECS: i64 = 7 * 86_400;

#[inline]
fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false)
}

/// Normalize FSEvents paths across macOS `/System/Volumes/Data` firmlinks so they align with
/// `root_path` before ancestor invalidation, containment checks, and snapshot node lookups.
pub(crate) fn align_path_to_root(event_path: &str, root_path: &str) -> String {
    let root_is_data_vol =
        root_path == "/System/Volumes/Data" || root_path.starts_with("/System/Volumes/Data/");
    if root_is_data_vol {
        if event_path == "/"
            || event_path == "/System"
            || event_path == "/System/Volumes"
            || event_path == "/System/Volumes/Data"
            || event_path.starts_with("/System/Volumes/Data/")
        {
            return event_path.to_string();
        }
        if event_path.starts_with('/') {
            let mapped = format!("/System/Volumes/Data{}", event_path);
            if is_within_root(&mapped, root_path) || is_within_root(root_path, &mapped) {
                return mapped;
            }
        }
        event_path.to_string()
    } else {
        if event_path == "/System/Volumes/Data" {
            return "/".to_string();
        }
        canonical_data_path(Path::new(event_path))
            .to_string_lossy()
            .into_owned()
    }
}

/// Returns true if `path` or any of its ancestors is in the normalized `exclusions` map.
pub(crate) fn is_under_exclusions(
    path: &Path,
    exclusions: &FxHashMap<PathBuf, &'static str>,
) -> bool {
    if exclusions.is_empty() {
        return false;
    }
    let normalized = canonical_data_path(path);
    let mut cur: Option<&Path> = Some(normalized.as_path());
    while let Some(p) = cur {
        if exclusions.contains_key(p) {
            return true;
        }
        cur = p.parent();
    }
    false
}

/// Filter aligned dirty paths to those within `root_path` and outside `exclusions`,
/// sorted shallowest-to-deepest.
pub(crate) fn filter_dirty_paths(
    aligned_dirty: Vec<DirtyPath>,
    root_path: &str,
    exclusions: &FxHashMap<PathBuf, &'static str>,
) -> Vec<DirtyPath> {
    let mut dirty: Vec<DirtyPath> = aligned_dirty
        .into_iter()
        .filter(|d| {
            is_within_root(&d.path, root_path)
                && !is_under_exclusions(Path::new(&d.path), exclusions)
        })
        .collect();
    dirty.sort_by_key(|d| d.path.matches('/').count());
    dirty
}

fn build_scan_exclusions(include_cloud: bool, root: &Path) -> FxHashMap<PathBuf, &'static str> {
    let mut exclusions = build_exclusions(include_cloud, root);
    let norm_root = canonical_data_path(root);
    exclusions.retain(|k, _| !norm_root.starts_with(k));
    exclusions
}

fn io_error_reason(err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        "permission_denied".to_string()
    } else {
        format!("errno_{}", err.raw_os_error().unwrap_or(0))
    }
}

/// Perform a full scan and capture the FSEvents baseline ID right before scanning.
pub fn run_full_scan<F>(
    root_path: &Path,
    options: &ScanOptions,
    progress_cb: F,
) -> Result<ScanSnapshot, String>
where
    F: Fn(ScanProgress) + Send + Sync,
{
    run_full_scan_with_live(root_path, options, progress_cb, |_| {})
}

/// Perform a full scan with live top-level previews and capture the FSEvents baseline ID right before scanning.
pub fn run_full_scan_with_live<F, L>(
    root_path: &Path,
    options: &ScanOptions,
    progress_cb: F,
    live_cb: L,
) -> Result<ScanSnapshot, String>
where
    F: Fn(ScanProgress) + Send + Sync,
    L: Fn(LiveScanPreview) + Send + Sync,
{
    let baseline_event_id = fsevents::current_event_id();
    scan_full_with_live(root_path, options, baseline_event_id, progress_cb, live_cb)
}

/// Incrementally update an existing snapshot using macOS FSEvents.
/// Falls back cleanly to a full scan if FSEvents history wrapped, root changed, or root was invalidated.
pub fn run_incremental_scan<F>(
    snapshot: &mut ScanSnapshot,
    options: &ScanOptions,
    progress_cb: F,
) -> Result<(), String>
where
    F: Fn(ScanProgress) + Send + Sync,
{
    run_incremental_scan_with_live(snapshot, options, progress_cb, |_| {})
}

/// Incrementally update an existing snapshot using macOS FSEvents, streaming live previews if it
/// falls back to a full scan.
pub fn run_incremental_scan_with_live<F, L>(
    snapshot: &mut ScanSnapshot,
    options: &ScanOptions,
    progress_cb: F,
    live_cb: L,
) -> Result<(), String>
where
    F: Fn(ScanProgress) + Send + Sync,
    L: Fn(LiveScanPreview) + Send + Sync,
{
    let started = Instant::now();
    let root = PathBuf::from(&snapshot.root_path);
    if !root.is_dir() {
        return Err(format!("根目录已不存在: {}", root.display()));
    }

    let stale = unix_now().saturating_sub(snapshot.full_verified_at_unix) > MAX_FULL_AGE_SECS;
    if snapshot.include_cloud != options.include_cloud
        || snapshot.summarize_small != options.summarize_small
        || stale
        || snapshot.cancelled
    {
        let fresh = run_full_scan_with_live(&root, options, progress_cb, live_cb)?;
        *snapshot = fresh;
        return Ok(());
    }

    let delta = fsevents::collect_dirty_paths(&root, snapshot.fsevent_id, 4000);
    apply_incremental_delta_with_live(snapshot, delta, options, started, progress_cb, live_cb)
}

pub(crate) fn apply_incremental_delta_with_live<F, L>(
    snapshot: &mut ScanSnapshot,
    delta: IncrementalDelta,
    options: &ScanOptions,
    started: Instant,
    progress_cb: F,
    live_cb: L,
) -> Result<(), String>
where
    F: Fn(ScanProgress) + Send + Sync,
    L: Fn(LiveScanPreview) + Send + Sync,
{
    let root = PathBuf::from(&snapshot.root_path);
    let cancel = options.cancel.as_deref();

    if delta.needs_full_rescan {
        let fresh = run_full_scan_with_live(&root, options, progress_cb, live_cb)?;
        *snapshot = fresh;
        return Ok(());
    }

    if is_cancelled(cancel) {
        snapshot.cancelled = true;
        snapshot.nodes[0].complete = false;
        snapshot.scanned_at_unix = unix_now();
        snapshot.last_mode = ScanMode::Incremental;
        snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
        snapshot.last_dirty_dirs = 0;
        return Ok(());
    }

    if delta.dirty_paths.is_empty() {
        snapshot.fsevent_id = delta.latest_event_id.max(snapshot.fsevent_id);
        snapshot.scanned_at_unix = unix_now();
        snapshot.last_mode = ScanMode::Incremental;
        snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
        snapshot.last_dirty_dirs = 0;
        return Ok(());
    }

    // Align FSEvents paths across `/System/Volumes/Data` firmlinks before any checks or lookups.
    let aligned_dirty: Vec<DirtyPath> = delta
        .dirty_paths
        .into_iter()
        .map(|d| DirtyPath {
            path: align_path_to_root(&d.path, &snapshot.root_path),
            recursive: d.recursive,
        })
        .collect();

    // Check if root itself or any ancestor of root requires recursive rescan (e.g. FSEvents drop on `/`).
    if aligned_dirty
        .iter()
        .any(|d| d.recursive && is_within_root(&snapshot.root_path, &d.path))
    {
        let fresh = run_full_scan_with_live(&root, options, progress_cb, live_cb)?;
        *snapshot = fresh;
        return Ok(());
    }

    // Build exclusions once for this entire incremental pass.
    let exclusions = build_scan_exclusions(snapshot.include_cloud, &root);

    // Filter out paths outside root or under excluded directories before the loop so excluded
    // paths (e.g. Disk Map's own cache) never trigger parent fallback rescans.
    let dirty = filter_dirty_paths(aligned_dirty, &snapshot.root_path, &exclusions);

    let mut bulk_buf = vec![0u8; 256 * 1024];
    let hardlinks = ShardedInodeSet::new();
    let mut touched_nodes: Vec<u32> = Vec::new();
    let mut refreshed_fast: FxHashSet<u32> = FxHashSet::default();
    let mut processed_dirs = 0usize;
    let mut cancelled = false;

    for item in &dirty {
        if is_cancelled(cancel) {
            cancelled = true;
            break;
        }
        processed_dirs += 1;
        progress_cb(ScanProgress {
            mode: ScanMode::Incremental,
            scanned_dirs: processed_dirs as u64,
            scanned_files: 0,
            scanned_bytes: snapshot.nodes[0].total_allocated_bytes,
            errors: snapshot.errors.len() as u64,
            current_path: item.path.clone(),
        });

        let target_path = Path::new(&item.path);
        if let Some(node_id) = snapshot.find_node_by_path(&item.path) {
            match std::fs::symlink_metadata(target_path) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => {
                    // Replaced by a regular file or symlink -> treat as removed directory.
                    if node_id == 0 {
                        let fresh = run_full_scan_with_live(&root, options, progress_cb, live_cb)?;
                        *snapshot = fresh;
                        return Ok(());
                    }
                    snapshot
                        .errors
                        .retain(|e| !is_within_root(&e.path, &item.path));
                    if let Some(pid) = snapshot.nodes[node_id as usize].parent {
                        snapshot.mark_subtree_dead(node_id);
                        snapshot.nodes[pid as usize]
                            .children
                            .retain(|&c| c != node_id);
                        if !snapshot.nodes[pid as usize].fast_summarized {
                            refresh_node_shallow(
                                snapshot,
                                pid,
                                &mut bulk_buf,
                                &hardlinks,
                                &exclusions,
                                cancel,
                            );
                        }
                        touched_nodes.push(pid);
                    }
                    continue;
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    // Directory was removed: detach from parent and mark dead.
                    if node_id == 0 {
                        let fresh = run_full_scan_with_live(&root, options, progress_cb, live_cb)?;
                        *snapshot = fresh;
                        return Ok(());
                    }
                    snapshot
                        .errors
                        .retain(|e| !is_within_root(&e.path, &item.path));
                    if let Some(pid) = snapshot.nodes[node_id as usize].parent {
                        snapshot.mark_subtree_dead(node_id);
                        snapshot.nodes[pid as usize]
                            .children
                            .retain(|&c| c != node_id);
                        touched_nodes.push(pid);
                    }
                    continue;
                }
                Err(err) => {
                    // PermissionDenied or transient OS error: keep node and preserve error!
                    snapshot.nodes[node_id as usize].complete = false;
                    if !snapshot.errors.iter().any(|e| e.path == item.path) {
                        push_errors(
                            &mut snapshot.errors,
                            vec![AccessError {
                                path: item.path.clone(),
                                reason: io_error_reason(&err),
                                detail: err.to_string(),
                            }],
                        );
                    }
                    touched_nodes.push(node_id);
                    continue;
                }
            }

            if snapshot.nodes[node_id as usize].fast_summarized {
                if refreshed_fast.insert(node_id) {
                    refresh_fast_summarized_node(
                        snapshot,
                        node_id,
                        &mut bulk_buf,
                        &hardlinks,
                        cancel,
                    );
                    touched_nodes.push(node_id);
                }
            } else if item.recursive {
                let summarize_small = snapshot.summarize_small;
                refresh_node_recursive(
                    snapshot,
                    node_id,
                    &mut bulk_buf,
                    &hardlinks,
                    &exclusions,
                    summarize_small,
                    cancel,
                );
                touched_nodes.push(node_id);
            } else {
                refresh_node_shallow(
                    snapshot,
                    node_id,
                    &mut bulk_buf,
                    &hardlinks,
                    &exclusions,
                    cancel,
                );
                touched_nodes.push(node_id);
            }
        } else {
            // Path isn't in snapshot yet (maybe a newly created directory whose parent event was coalesced,
            // or a nested path inside a fast-summarized directory).
            // Find the nearest existing ancestor in snapshot and refresh it appropriately.
            if let Some(anc_id) = find_nearest_existing_ancestor(snapshot, target_path) {
                if snapshot.nodes[anc_id as usize].fast_summarized {
                    if refreshed_fast.insert(anc_id) {
                        refresh_fast_summarized_node(
                            snapshot,
                            anc_id,
                            &mut bulk_buf,
                            &hardlinks,
                            cancel,
                        );
                        touched_nodes.push(anc_id);
                    }
                } else {
                    refresh_node_shallow(
                        snapshot,
                        anc_id,
                        &mut bulk_buf,
                        &hardlinks,
                        &exclusions,
                        cancel,
                    );
                    touched_nodes.push(anc_id);
                }
            }
        }

        if is_cancelled(cancel) {
            cancelled = true;
            break;
        }
    }

    // Recompute affected branches upward; if many nodes touched, one full bottom-up pass is cleaner and fast.
    if touched_nodes.len() > 64 {
        snapshot.recompute_all_totals();
    } else {
        for nid in touched_nodes {
            snapshot.recompute_to_root(nid);
        }
    }

    // Prune stale errors only when the path is confirmed NotFound; preserve PermissionDenied/EPERM errors.
    snapshot
        .errors
        .retain(|e| match std::fs::symlink_metadata(&e.path) {
            Ok(_) => true,
            Err(err) => err.kind() != std::io::ErrorKind::NotFound,
        });

    if cancelled {
        snapshot.cancelled = true;
        snapshot.nodes[0].complete = false;
        snapshot.scanned_at_unix = unix_now();
        snapshot.last_mode = ScanMode::Incremental;
        snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
        snapshot.last_dirty_dirs = processed_dirs;
        return Ok(());
    }

    snapshot.fsevent_id = delta.latest_event_id.max(snapshot.fsevent_id);
    snapshot.scanned_at_unix = unix_now();
    snapshot.last_mode = ScanMode::Incremental;
    snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
    snapshot.last_dirty_dirs = dirty.len();
    Ok(())
}

/// Force a fresh recursive scan of a single directory subtree inside an existing snapshot.
pub fn refresh_subtree(snapshot: &mut ScanSnapshot, target_path: &Path) -> Result<u32, String> {
    let started = Instant::now();
    let resolved = match std::fs::symlink_metadata(target_path) {
        Ok(m) if m.is_dir() => {
            std::fs::canonicalize(target_path).unwrap_or_else(|_| target_path.to_path_buf())
        }
        _ => {
            if let (Some(parent), Some(name)) = (target_path.parent(), target_path.file_name()) {
                if let Ok(canon_parent) = std::fs::canonicalize(parent) {
                    canon_parent.join(name)
                } else {
                    target_path.to_path_buf()
                }
            } else {
                target_path.to_path_buf()
            }
        }
    };
    let target_str = align_path_to_root(&resolved.display().to_string(), &snapshot.root_path);

    let node_id = snapshot
        .find_node_by_path(&target_str)
        .ok_or_else(|| format!("当前扫描结果中未找到目录: {}", target_str))?;

    match std::fs::symlink_metadata(&resolved) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            if node_id == 0 {
                return Err(format!("根目录已不再是目录: {}", target_str));
            }
            snapshot
                .errors
                .retain(|e| !is_within_root(&e.path, &target_str));
            if let Some(pid) = snapshot.nodes[node_id as usize].parent {
                snapshot.mark_subtree_dead(node_id);
                snapshot.nodes[pid as usize]
                    .children
                    .retain(|&c| c != node_id);
                snapshot.recompute_to_root(pid);
                snapshot.scanned_at_unix = unix_now();
                snapshot.last_mode = ScanMode::SubtreeRefresh;
                snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
                snapshot.last_dirty_dirs = 1;
                return Ok(pid);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if node_id == 0 {
                return Err(format!("根目录已不存在: {}", target_str));
            }
            snapshot
                .errors
                .retain(|e| !is_within_root(&e.path, &target_str));
            if let Some(pid) = snapshot.nodes[node_id as usize].parent {
                snapshot.mark_subtree_dead(node_id);
                snapshot.nodes[pid as usize]
                    .children
                    .retain(|&c| c != node_id);
                snapshot.recompute_to_root(pid);
                snapshot.scanned_at_unix = unix_now();
                snapshot.last_mode = ScanMode::SubtreeRefresh;
                snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
                snapshot.last_dirty_dirs = 1;
                return Ok(pid);
            }
        }
        Err(err) => {
            snapshot.nodes[node_id as usize].complete = false;
            if !snapshot.errors.iter().any(|e| e.path == target_str) {
                push_errors(
                    &mut snapshot.errors,
                    vec![AccessError {
                        path: target_str,
                        reason: io_error_reason(&err),
                        detail: err.to_string(),
                    }],
                );
            }
            snapshot.recompute_to_root(node_id);
            snapshot.scanned_at_unix = unix_now();
            snapshot.last_mode = ScanMode::SubtreeRefresh;
            snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
            snapshot.last_dirty_dirs = 1;
            return Ok(node_id);
        }
    }

    let exclusions = build_scan_exclusions(snapshot.include_cloud, Path::new(&snapshot.root_path));
    let mut bulk_buf = vec![0u8; 256 * 1024];
    let hardlinks = ShardedInodeSet::new();
    if snapshot.nodes[node_id as usize].fast_summarized {
        refresh_fast_summarized_node(snapshot, node_id, &mut bulk_buf, &hardlinks, None);
    } else {
        let summarize_small = snapshot.summarize_small;
        refresh_node_recursive(
            snapshot,
            node_id,
            &mut bulk_buf,
            &hardlinks,
            &exclusions,
            summarize_small,
            None,
        );
    }
    snapshot.recompute_to_root(node_id);
    snapshot.scanned_at_unix = unix_now();
    snapshot.last_mode = ScanMode::SubtreeRefresh;
    snapshot.last_duration_ms = started.elapsed().as_millis() as u64;
    snapshot.last_dirty_dirs = 1;
    Ok(node_id)
}

/// Expand an aggregated or fast-summarized directory node on demand, populating its real child
/// `DirNode`s if it was fast-summarized.
pub fn expand_node_subtree(snapshot: &mut ScanSnapshot, node_id: u32) -> Result<bool, String> {
    let (alive, aggregated, fast_summarized) = match snapshot.nodes.get(node_id as usize) {
        Some(n) => (n.alive, n.aggregated, n.fast_summarized),
        None => return Ok(false),
    };
    if !alive || (!aggregated && !fast_summarized) {
        return Ok(false);
    }

    snapshot.nodes[node_id as usize].aggregated = false;
    if fast_summarized {
        snapshot.nodes[node_id as usize].fast_summarized = false;
        snapshot.nodes[node_id as usize].self_dir_count = 0;
        let exclusions =
            build_scan_exclusions(snapshot.include_cloud, Path::new(&snapshot.root_path));
        let mut bulk_buf = vec![0u8; 256 * 1024];
        let hardlinks = ShardedInodeSet::new();
        refresh_node_recursive(
            snapshot,
            node_id,
            &mut bulk_buf,
            &hardlinks,
            &exclusions,
            false,
            None,
        );
        snapshot.recompute_to_root(node_id);
    }
    Ok(true)
}

/// Remove a path from the snapshot immediately after moving it to Trash, without waiting for a full scan.
pub fn apply_path_removed(snapshot: &mut ScanSnapshot, removed_path: &Path) {
    let canonical = removed_path.to_string_lossy().to_string();
    if let Some(node_id) = snapshot.find_node_by_path(&canonical) {
        if node_id != 0 {
            if let Some(pid) = snapshot.nodes[node_id as usize].parent {
                snapshot
                    .errors
                    .retain(|e| !is_within_root(&e.path, &canonical));
                snapshot.mark_subtree_dead(node_id);
                snapshot.nodes[pid as usize]
                    .children
                    .retain(|&c| c != node_id);
                snapshot.recompute_to_root(pid);
                return;
            }
        }
    }
    // Maybe it was a file directly inside a directory -> refresh its parent directory.
    if let Some(parent) = removed_path.parent() {
        if let Some(pid) = snapshot.find_node_by_path(&parent.to_string_lossy()) {
            let exclusions =
                build_scan_exclusions(snapshot.include_cloud, Path::new(&snapshot.root_path));
            let mut bulk_buf = vec![0u8; 256 * 1024];
            let hardlinks = ShardedInodeSet::new();
            if snapshot.nodes[pid as usize].fast_summarized {
                refresh_fast_summarized_node(snapshot, pid, &mut bulk_buf, &hardlinks, None);
            } else {
                refresh_node_shallow(snapshot, pid, &mut bulk_buf, &hardlinks, &exclusions, None);
            }
            snapshot.recompute_to_root(pid);
        }
    }
}

fn refresh_fast_summarized_node(
    snapshot: &mut ScanSnapshot,
    node_id: u32,
    bulk_buf: &mut [u8],
    hardlinks: &ShardedInodeSet,
    cancel: Option<&AtomicBool>,
) {
    let old_children = std::mem::take(&mut snapshot.nodes[node_id as usize].children);
    for cid in old_children {
        snapshot.mark_subtree_dead(cid);
    }

    let dir_path = PathBuf::from(snapshot.node_path(node_id));
    let root_dev = snapshot.root_dev;
    let root_prefix = dir_path.display().to_string();
    snapshot
        .errors
        .retain(|e| !is_within_root(&e.path, &root_prefix));

    let visited = ShardedInodeSet::new();
    let node_ino = snapshot.nodes[node_id as usize].ino;
    if node_ino != 0 {
        visited.insert(node_ino);
    }

    let sum = fast_sum_subtree(
        &dir_path,
        root_dev,
        bulk_buf,
        hardlinks,
        Some(&visited),
        cancel,
    );
    push_errors(&mut snapshot.errors, sum.errors);

    let mtime = std::fs::symlink_metadata(&dir_path)
        .map(|m| m.mtime())
        .unwrap_or(snapshot.nodes[node_id as usize].mtime_secs);

    let node = &mut snapshot.nodes[node_id as usize];
    node.self_allocated_bytes = sum.allocated_bytes;
    node.total_allocated_bytes = sum.allocated_bytes;
    node.direct_file_count = sum.file_count.min(u32::MAX as u64) as u32;
    node.total_file_count = sum.file_count;
    node.self_dir_count = sum.dir_count;
    node.total_dir_count = sum.dir_count;
    node.top_files.clear();
    node.children.clear();
    node.complete = sum.complete && !is_cancelled(cancel);
    node.aggregated = true;
    node.fast_summarized = true;
    node.mtime_secs = mtime;
}

/// Refresh only `node_id`'s direct entries; preserve existing child subtrees with matching `(name, ino)`
/// and recursively scan any newly added or moved-in child directories.
fn refresh_node_shallow(
    snapshot: &mut ScanSnapshot,
    node_id: u32,
    bulk_buf: &mut [u8],
    hardlinks: &ShardedInodeSet,
    exclusions: &FxHashMap<PathBuf, &'static str>,
    cancel: Option<&AtomicBool>,
) {
    let dir_path = PathBuf::from(snapshot.node_path(node_id));
    let root_dev = snapshot.root_dev;
    let direct = scan_single_dir(&dir_path, root_dev, bulk_buf, hardlinks, None);

    // Map existing alive child dirs by name -> (child_id, ino).
    let mut existing: FxHashMap<String, (u32, u64)> = FxHashMap::default();
    for &cid in &snapshot.nodes[node_id as usize].children {
        if let Some(c) = snapshot.nodes.get(cid as usize) {
            if c.alive {
                existing.insert(c.name.clone(), (cid, c.ino));
            }
        }
    }

    let summarize_small = snapshot.summarize_small;
    let mut new_children: Vec<u32> = Vec::with_capacity(direct.subdirs.len());
    let mut to_scan_recursively: Vec<u32> = Vec::new();

    for sub in direct.subdirs {
        if let Some(reason) = exclusion_reason(&sub.path, exclusions) {
            record_excluded(&mut snapshot.excluded_paths, &sub.path, reason);
            if let Some((old_cid, _)) = existing.remove(&sub.name) {
                let old_path = snapshot.node_path(old_cid);
                snapshot
                    .errors
                    .retain(|e| !is_within_root(&e.path, &old_path));
                snapshot.mark_subtree_dead(old_cid);
            }
            continue;
        }
        if let Some((cid, old_ino)) = existing.remove(&sub.name) {
            if old_ino == sub.ino {
                if let Some(c) = snapshot.nodes.get_mut(cid as usize) {
                    c.mtime_secs = sub.mtime_secs;
                }
                new_children.push(cid);
                continue;
            } else {
                // Replaced by a different directory inode -> drop old subtree and scan new one.
                let old_path = snapshot.node_path(cid);
                snapshot
                    .errors
                    .retain(|e| !is_within_root(&e.path, &old_path));
                snapshot.mark_subtree_dead(cid);
            }
        }
        let is_fast = summarize_small && is_known_small_file_component(&sub.name);
        let cid = snapshot.nodes.len() as u32;
        snapshot.nodes.push(DirNode {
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
            complete: true,
            alive: true,
            aggregated: is_fast,
            fast_summarized: is_fast,
            children: Vec::new(),
            top_files: Vec::new(),
        });
        new_children.push(cid);
        to_scan_recursively.push(cid);
    }

    // Any remaining entries in `existing` were deleted or moved out.
    for (_, (old_cid, _)) in existing {
        let old_path = snapshot.node_path(old_cid);
        snapshot
            .errors
            .retain(|e| !is_within_root(&e.path, &old_path));
        snapshot.mark_subtree_dead(old_cid);
    }

    let mtime = std::fs::symlink_metadata(&dir_path)
        .map(|m| m.mtime())
        .unwrap_or(snapshot.nodes[node_id as usize].mtime_secs);

    // Clear old direct errors for this exact path before recording new ones.
    let dir_str = dir_path.display().to_string();
    snapshot.errors.retain(|e| e.path != dir_str);
    push_errors(&mut snapshot.errors, direct.errors);

    {
        let node = &mut snapshot.nodes[node_id as usize];
        node.self_allocated_bytes = direct.self_allocated_bytes;
        node.direct_file_count = direct.direct_file_count;
        node.self_dir_count = 0;
        node.top_files = direct.top_files;
        node.complete = direct.complete;
        node.fast_summarized = false;
        node.aggregated = node_id != 0
            && summarize_small
            && should_aggregate_dir(
                &node.name,
                direct.direct_file_count,
                direct.small_file_count,
            );
        node.mtime_secs = mtime;
        node.children = new_children;
    }

    for cid in to_scan_recursively {
        if is_cancelled(cancel) {
            snapshot.nodes[cid as usize].complete = false;
            snapshot.nodes[node_id as usize].complete = false;
            continue;
        }
        if snapshot.nodes[cid as usize].fast_summarized {
            refresh_fast_summarized_node(snapshot, cid, bulk_buf, hardlinks, cancel);
        } else {
            refresh_node_recursive(
                snapshot,
                cid,
                bulk_buf,
                hardlinks,
                exclusions,
                summarize_small,
                cancel,
            );
        }
    }
}

/// Recursively rescan `node_id` and all its descendants cleanly.
fn refresh_node_recursive(
    snapshot: &mut ScanSnapshot,
    node_id: u32,
    bulk_buf: &mut [u8],
    hardlinks: &ShardedInodeSet,
    exclusions: &FxHashMap<PathBuf, &'static str>,
    summarize_small: bool,
    cancel: Option<&AtomicBool>,
) {
    // Mark all old children dead.
    let old_children = std::mem::take(&mut snapshot.nodes[node_id as usize].children);
    for cid in old_children {
        snapshot.mark_subtree_dead(cid);
    }

    // Remove old errors under this subtree prefix.
    let root_prefix = snapshot.node_path(node_id);
    snapshot
        .errors
        .retain(|e| !is_within_root(&e.path, &root_prefix));

    let root_dev = snapshot.root_dev;
    let visited = ShardedInodeSet::new();
    let root_ino = snapshot.nodes[node_id as usize].ino;
    if root_ino != 0 {
        visited.insert(root_ino);
    }

    let mut stack: Vec<(u32, PathBuf)> = vec![(node_id, PathBuf::from(&root_prefix))];
    let mut order: Vec<u32> = Vec::new();

    while let Some((cur_id, cur_path)) = stack.pop() {
        if is_cancelled(cancel) {
            snapshot.nodes[cur_id as usize].complete = false;
            order.push(cur_id);
            for (rem_id, _) in stack.drain(..) {
                snapshot.nodes[rem_id as usize].complete = false;
                order.push(rem_id);
            }
            break;
        }
        order.push(cur_id);
        let direct = scan_single_dir(&cur_path, root_dev, bulk_buf, hardlinks, Some(&visited));
        push_errors(&mut snapshot.errors, direct.errors);

        let mut child_ids = Vec::with_capacity(direct.subdirs.len());
        let mut hit_cancel = false;
        for sub in direct.subdirs {
            if is_cancelled(cancel) {
                hit_cancel = true;
                break;
            }
            if let Some(reason) = exclusion_reason(&sub.path, exclusions) {
                record_excluded(&mut snapshot.excluded_paths, &sub.path, reason);
                continue;
            }
            let is_fast = summarize_small && is_known_small_file_component(&sub.name);
            let cid = snapshot.nodes.len() as u32;
            snapshot.nodes.push(DirNode {
                id: cid,
                parent: Some(cur_id),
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
                complete: true,
                alive: true,
                aggregated: is_fast,
                fast_summarized: is_fast,
                children: Vec::new(),
                top_files: Vec::new(),
            });
            child_ids.push(cid);
            if is_fast {
                let sum = fast_sum_subtree(
                    &sub.path,
                    root_dev,
                    bulk_buf,
                    hardlinks,
                    Some(&visited),
                    cancel,
                );
                push_errors(&mut snapshot.errors, sum.errors);
                let child_node = &mut snapshot.nodes[cid as usize];
                child_node.self_allocated_bytes = sum.allocated_bytes;
                child_node.total_allocated_bytes = sum.allocated_bytes;
                child_node.direct_file_count = sum.file_count.min(u32::MAX as u64) as u32;
                child_node.total_file_count = sum.file_count;
                child_node.self_dir_count = sum.dir_count;
                child_node.total_dir_count = sum.dir_count;
                child_node.complete = sum.complete && !is_cancelled(cancel);
                child_node.aggregated = true;
                child_node.fast_summarized = true;
                if is_cancelled(cancel) {
                    hit_cancel = true;
                    break;
                }
            } else {
                stack.push((cid, sub.path));
            }
        }

        let mtime = std::fs::symlink_metadata(&cur_path)
            .map(|m| m.mtime())
            .unwrap_or(snapshot.nodes[cur_id as usize].mtime_secs);
        let cur = &mut snapshot.nodes[cur_id as usize];
        cur.self_allocated_bytes = direct.self_allocated_bytes;
        cur.direct_file_count = direct.direct_file_count;
        cur.self_dir_count = 0;
        cur.top_files = direct.top_files;
        cur.complete = direct.complete && !hit_cancel;
        cur.fast_summarized = false;
        cur.aggregated = cur_id != 0
            && summarize_small
            && should_aggregate_dir(&cur.name, direct.direct_file_count, direct.small_file_count);
        cur.mtime_secs = mtime;
        cur.children = child_ids;

        if hit_cancel {
            for (rem_id, _) in stack.drain(..) {
                snapshot.nodes[rem_id as usize].complete = false;
                order.push(rem_id);
            }
            break;
        }
    }

    // Recompute totals bottom-up across the refreshed subtree.
    for &id in order.iter().rev() {
        let node = &snapshot.nodes[id as usize];
        let mut total_bytes = node.self_allocated_bytes;
        let mut total_files = node.direct_file_count as u64;
        let mut total_dirs = node.self_dir_count;
        let mut complete = node.complete;
        let mut sorted: Vec<(u32, u64)> = Vec::with_capacity(node.children.len());
        for &cid in &node.children {
            let c = &snapshot.nodes[cid as usize];
            if !c.alive {
                continue;
            }
            total_bytes = total_bytes.saturating_add(c.total_allocated_bytes);
            total_files = total_files.saturating_add(c.total_file_count);
            total_dirs = total_dirs
                .saturating_add(1)
                .saturating_add(c.total_dir_count);
            complete = complete && c.complete;
            sorted.push((cid, c.total_allocated_bytes));
        }
        sorted.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let node_mut = &mut snapshot.nodes[id as usize];
        node_mut.total_allocated_bytes = total_bytes;
        node_mut.total_file_count = total_files;
        node_mut.total_dir_count = total_dirs;
        node_mut.complete = complete;
        node_mut.children = sorted.into_iter().map(|(cid, _)| cid).collect();
    }
}

fn find_nearest_existing_ancestor(snapshot: &ScanSnapshot, path: &Path) -> Option<u32> {
    let mut cur = path.parent();
    while let Some(p) = cur {
        let s = p.to_string_lossy();
        if let Some(id) = snapshot.find_node_by_path(&s) {
            return Some(id);
        }
        if s.as_ref() == snapshot.root_path {
            return Some(0);
        }
        cur = p.parent();
    }
    None
}

pub(crate) fn is_within_root(path: &str, root: &str) -> bool {
    if root == "/" {
        return path.starts_with('/');
    }
    path == root || (path.starts_with(root) && path.as_bytes().get(root.len()) == Some(&b'/'))
}

fn push_errors(target: &mut Vec<AccessError>, incoming: Vec<AccessError>) {
    for err in incoming {
        if target.len() >= 10_000 {
            break;
        }
        target.push(err);
    }
}

fn record_excluded(target: &mut Vec<ExcludedEntry>, path: &Path, reason: &str) {
    let path_str = path.display().to_string();
    if !target.iter().any(|e| e.path == path_str) {
        target.push(ExcludedEntry {
            path: path_str,
            reason: reason.to_string(),
        });
    }
}
