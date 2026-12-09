use disk_map_core::{
    apply_path_removed, build_live_view_payload, canonical_data_path, default_cache_dir,
    expand_node_subtree, load_snapshot, measure_volume_with_ledger, move_to_trash,
    open_full_disk_access_settings, probe_physical_ledger, refresh_subtree, render_offline_html,
    reveal_in_finder, run_full_scan_with_live, run_incremental_scan_with_live, save_snapshot,
    AccessError, DeepCulprit, LiveScanPreview, PhysicalLedger, ScanOptions, ScanProgress,
    ScanSnapshot, SearchResult, TrashPreflight, ViewPayload, MAX_FULL_AGE_SECS,
};
use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State};

const LEDGER_CACHE_TTL: Duration = Duration::from_secs(30);

type LedgerCacheSlot = Arc<Mutex<Option<(String, Option<PhysicalLedger>, Instant)>>>;

struct AppState {
    snapshot: Arc<RwLock<Option<ScanSnapshot>>>,
    write_gate: Arc<tauri::async_runtime::Mutex<()>>,
    scan_generation: Arc<AtomicU64>,
    cache_dir: PathBuf,
    active_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    ledger_cache: LedgerCacheSlot,
}

#[derive(Serialize)]
struct ScanStartedEvent {
    scan_id: u64,
}

#[derive(Serialize)]
struct TaggedEvent<T: Serialize> {
    scan_id: u64,
    payload: T,
}

fn lock_mutex<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock_read<T>(rw: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    rw.read().unwrap_or_else(|e| e.into_inner())
}

fn lock_write<T>(rw: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    rw.write().unwrap_or_else(|e| e.into_inner())
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn normalize_scope_path(path: &Path) -> PathBuf {
    if path == Path::new("/System/Volumes/Data") {
        return PathBuf::from("/");
    }
    canonical_data_path(path)
}

fn normalize_existing_target(path: &Path) -> Result<PathBuf, String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("无法访问目标路径 {}: {}", path.display(), e))?;
    let resolved = if meta.file_type().is_symlink() {
        let parent = path
            .parent()
            .ok_or_else(|| format!("无效的目标路径: {}", path.display()))?;
        let file_name = path
            .file_name()
            .ok_or_else(|| format!("无效的目标路径: {}", path.display()))?;
        std::fs::canonicalize(parent)
            .map_err(|e| format!("无法解析父目录 {}: {}", parent.display(), e))?
            .join(file_name)
    } else {
        std::fs::canonicalize(path)
            .map_err(|e| format!("无法解析目标路径 {}: {}", path.display(), e))?
    };
    Ok(normalize_scope_path(&resolved))
}

fn is_strictly_within_root(target: &Path, root: &Path) -> Result<bool, String> {
    let norm_target = normalize_existing_target(target)?;
    let norm_root = std::fs::canonicalize(root)
        .map(|p| normalize_scope_path(&p))
        .unwrap_or_else(|_| normalize_scope_path(root));
    Ok(norm_target != norm_root && norm_target.starts_with(&norm_root))
}

fn validate_export_html_path(output_path: &str) -> Result<PathBuf, String> {
    if output_path.is_empty() || output_path.contains('\0') {
        return Err("无效的导出路径".to_string());
    }
    let path = PathBuf::from(output_path);
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("导出路径不允许包含上级目录跳转 (..)".to_string());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if !matches!(ext.as_deref(), Some("html") | Some("htm")) {
        return Err("导出文件必须使用 .html 或 .htm 扩展名".to_string());
    }
    Ok(path)
}

struct ActiveCancelGuard {
    slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    flag: Arc<AtomicBool>,
}

impl ActiveCancelGuard {
    fn install(slot: Arc<Mutex<Option<Arc<AtomicBool>>>>, generation: &AtomicU64) -> (Self, u64) {
        let flag = Arc::new(AtomicBool::new(false));
        let scan_id = {
            let mut guard = lock_mutex(&slot);
            if let Some(prev) = guard.as_ref() {
                prev.store(true, Ordering::Release);
            }
            *guard = Some(Arc::clone(&flag));
            generation.fetch_add(1, Ordering::AcqRel) + 1
        };
        (Self { slot, flag }, scan_id)
    }

    fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }
}

impl Drop for ActiveCancelGuard {
    fn drop(&mut self) {
        let mut guard = lock_mutex(&self.slot);
        if guard
            .as_ref()
            .map(|existing| Arc::ptr_eq(existing, &self.flag))
            .unwrap_or(false)
        {
            *guard = None;
        }
    }
}

fn get_or_probe_ledger(
    root_path: &str,
    ledger_cache: &LedgerCacheSlot,
    force_refresh_ledger: bool,
) -> Option<PhysicalLedger> {
    if !force_refresh_ledger {
        let guard = lock_mutex(ledger_cache);
        if let Some((cached_root, cached_ledger, ts)) = guard.as_ref() {
            if cached_root == root_path && ts.elapsed() < LEDGER_CACHE_TTL {
                return cached_ledger.clone();
            }
        }
    }

    let fresh = probe_physical_ledger(Path::new(root_path));
    let mut guard = lock_mutex(ledger_cache);
    *guard = Some((root_path.to_string(), fresh.clone(), Instant::now()));
    fresh
}

fn make_live_emitter(
    app: AppHandle,
    root_path: PathBuf,
    ledger: Option<PhysicalLedger>,
    include_cloud: bool,
    summarize_small: bool,
    scan_id: u64,
    scan_generation: Arc<AtomicU64>,
) -> impl Fn(LiveScanPreview) + Send + Sync {
    move |preview: LiveScanPreview| {
        if scan_generation.load(Ordering::Acquire) != scan_id {
            return;
        }
        let vol = measure_volume_with_ledger(
            &root_path,
            preview.total_allocated_bytes,
            true,
            ledger.as_ref(),
        );
        let live_view = build_live_view_payload(
            &preview,
            vol,
            ledger.clone(),
            include_cloud,
            summarize_small,
        );
        let _ = app.emit(
            "disk-map://live-view",
            &TaggedEvent {
                scan_id,
                payload: &live_view,
            },
        );
    }
}

fn make_progress_emitter(
    app: AppHandle,
    scan_id: u64,
    scan_generation: Arc<AtomicU64>,
) -> impl Fn(ScanProgress) + Send + Sync {
    move |p: ScanProgress| {
        if scan_generation.load(Ordering::Acquire) != scan_id {
            return;
        }
        let _ = app.emit(
            "disk-map://scan-progress",
            &TaggedEvent {
                scan_id,
                payload: &p,
            },
        );
    }
}

fn build_view_with_known_ledger(
    snap: &ScanSnapshot,
    node_id: u32,
    max_depth: usize,
    ledger: Option<PhysicalLedger>,
) -> ViewPayload {
    let root = &snap.nodes[0];
    let has_gaps = !snap.errors.is_empty() || !snap.excluded_paths.is_empty();
    let vol = measure_volume_with_ledger(
        Path::new(&snap.root_path),
        root.total_allocated_bytes,
        has_gaps,
        ledger.as_ref(),
    );
    snap.build_view_with_ledger(node_id, max_depth, vol, ledger)
}

fn build_view_from_snapshot(
    snap: &ScanSnapshot,
    node_id: u32,
    max_depth: usize,
    ledger_cache: &LedgerCacheSlot,
    force_refresh_ledger: bool,
) -> ViewPayload {
    let ledger = get_or_probe_ledger(&snap.root_path, ledger_cache, force_refresh_ledger);
    build_view_with_known_ledger(snap, node_id, max_depth, ledger)
}

#[tauri::command]
fn default_root() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
}

#[tauri::command]
async fn open_root(
    path: String,
    max_depth: usize,
    force_full: bool,
    include_cloud: Option<bool>,
    summarize_small: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ViewPayload, String> {
    let ledger_cache = Arc::clone(&state.ledger_cache);
    let cache_dir = state.cache_dir.clone();
    let scan_generation = Arc::clone(&state.scan_generation);
    let (cancel_guard, scan_id) =
        ActiveCancelGuard::install(Arc::clone(&state.active_cancel), &scan_generation);
    let _ = app.emit("disk-map://scan-started", &ScanStartedEvent { scan_id });

    let gen_for_task = Arc::clone(&scan_generation);
    let (snap, view) = tauri::async_runtime::spawn_blocking(move || {
        let _cancel_guard = cancel_guard;
        let target = PathBuf::from(&path);
        let canonical = std::fs::canonicalize(&target).unwrap_or(target);
        let opts = ScanOptions {
            cancel: Some(_cancel_guard.flag()),
            include_cloud: include_cloud.unwrap_or(false),
            summarize_small: summarize_small.unwrap_or(true),
            ..ScanOptions::default()
        };

        let snap = if !force_full {
            if let Some(mut cached) = load_snapshot(&cache_dir, &canonical) {
                // Immediately emit the cached snapshot so UI renders in <50ms.
                let cached_view =
                    build_view_from_snapshot(&cached, 0, max_depth, &ledger_cache, false);
                if gen_for_task.load(Ordering::Acquire) == scan_id {
                    let _ = app.emit(
                        "disk-map://cached-view",
                        &TaggedEvent {
                            scan_id,
                            payload: &cached_view,
                        },
                    );
                }

                let live_ledger = get_or_probe_ledger(&cached.root_path, &ledger_cache, false);
                let live_cb = make_live_emitter(
                    app.clone(),
                    PathBuf::from(&cached.root_path),
                    live_ledger,
                    opts.include_cloud,
                    opts.summarize_small,
                    scan_id,
                    Arc::clone(&gen_for_task),
                );
                let prog_cb =
                    make_progress_emitter(app.clone(), scan_id, Arc::clone(&gen_for_task));
                run_incremental_scan_with_live(&mut cached, &opts, prog_cb, live_cb)?;
                cached
            } else {
                let root_str = canonical.display().to_string();
                let live_ledger = get_or_probe_ledger(&root_str, &ledger_cache, false);
                let live_cb = make_live_emitter(
                    app.clone(),
                    canonical.clone(),
                    live_ledger,
                    opts.include_cloud,
                    opts.summarize_small,
                    scan_id,
                    Arc::clone(&gen_for_task),
                );
                let prog_cb =
                    make_progress_emitter(app.clone(), scan_id, Arc::clone(&gen_for_task));
                run_full_scan_with_live(&canonical, &opts, prog_cb, live_cb)?
            }
        } else {
            let root_str = canonical.display().to_string();
            let live_ledger = get_or_probe_ledger(&root_str, &ledger_cache, false);
            let live_cb = make_live_emitter(
                app.clone(),
                canonical.clone(),
                live_ledger,
                opts.include_cloud,
                opts.summarize_small,
                scan_id,
                Arc::clone(&gen_for_task),
            );
            let prog_cb = make_progress_emitter(app.clone(), scan_id, Arc::clone(&gen_for_task));
            run_full_scan_with_live(&canonical, &opts, prog_cb, live_cb)?
        };

        let is_latest = gen_for_task.load(Ordering::Acquire) == scan_id;
        if is_latest && !snap.cancelled {
            let _ = save_snapshot(&cache_dir, &snap);
        }
        let view = build_view_from_snapshot(&snap, 0, max_depth, &ledger_cache, is_latest);
        Ok::<_, String>((snap, view))
    })
    .await
    .map_err(|e| format!("扫描线程异常: {}", e))??;

    let _write_lock = state.write_gate.lock().await;
    if state.scan_generation.load(Ordering::Acquire) == scan_id {
        *lock_write(&state.snapshot) = Some(snap);
    }
    Ok(view)
}

#[tauri::command]
async fn refresh_incremental(
    current_node_id: u32,
    max_depth: usize,
    include_cloud: Option<bool>,
    summarize_small: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ViewPayload, String> {
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);
    let cache_dir = state.cache_dir.clone();
    let scan_generation = Arc::clone(&state.scan_generation);
    let (cancel_guard, scan_id) =
        ActiveCancelGuard::install(Arc::clone(&state.active_cancel), &scan_generation);
    let _ = app.emit("disk-map://scan-started", &ScanStartedEvent { scan_id });

    // Check under a brief read lock whether a full scan fallback is required.
    let (root_path, current_path, effective_include_cloud, effective_summarize_small, needs_full) = {
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
        let inc_cloud = include_cloud.unwrap_or(snap.include_cloud);
        let sum_small = summarize_small.unwrap_or(snap.summarize_small);
        let stale = unix_now().saturating_sub(snap.full_verified_at_unix) > MAX_FULL_AGE_SECS;
        let full_needed = snap.include_cloud != inc_cloud
            || snap.summarize_small != sum_small
            || stale
            || snap.cancelled;
        (
            snap.root_path.clone(),
            snap.node_path(current_node_id),
            inc_cloud,
            sum_small,
            full_needed,
        )
    };

    if needs_full {
        let gen_for_task = Arc::clone(&scan_generation);
        let (snap, view) = tauri::async_runtime::spawn_blocking(move || {
            let _cancel_guard = cancel_guard;
            let opts = ScanOptions {
                cancel: Some(_cancel_guard.flag()),
                include_cloud: effective_include_cloud,
                summarize_small: effective_summarize_small,
                ..ScanOptions::default()
            };
            let live_ledger = get_or_probe_ledger(&root_path, &ledger_cache, false);
            let live_cb = make_live_emitter(
                app.clone(),
                PathBuf::from(&root_path),
                live_ledger,
                opts.include_cloud,
                opts.summarize_small,
                scan_id,
                Arc::clone(&gen_for_task),
            );
            let prog_cb = make_progress_emitter(app.clone(), scan_id, Arc::clone(&gen_for_task));
            let snap = run_full_scan_with_live(Path::new(&root_path), &opts, prog_cb, live_cb)?;
            let is_latest = gen_for_task.load(Ordering::Acquire) == scan_id;
            if is_latest && !snap.cancelled {
                let _ = save_snapshot(&cache_dir, &snap);
            }
            let next_id = snap.find_node_by_path(&current_path).unwrap_or(0);
            let view =
                build_view_from_snapshot(&snap, next_id, max_depth, &ledger_cache, is_latest);
            Ok::<_, String>((snap, view))
        })
        .await
        .map_err(|e| format!("增量刷新异常: {}", e))??;

        let _write_lock = state.write_gate.lock().await;
        if state.scan_generation.load(Ordering::Acquire) == scan_id {
            *lock_write(&state.snapshot) = Some(snap);
        }
        return Ok(view);
    }

    // Fast incremental path: serialize writers with write_gate and mutate in place (zero clone).
    let _write_lock = state.write_gate.lock().await;
    let gen_for_task = Arc::clone(&scan_generation);
    tauri::async_runtime::spawn_blocking(move || {
        let _cancel_guard = cancel_guard;
        let opts = ScanOptions {
            cancel: Some(_cancel_guard.flag()),
            include_cloud: effective_include_cloud,
            summarize_small: effective_summarize_small,
            ..ScanOptions::default()
        };
        let live_ledger = get_or_probe_ledger(&root_path, &ledger_cache, false);
        let live_cb = make_live_emitter(
            app.clone(),
            PathBuf::from(&root_path),
            live_ledger,
            opts.include_cloud,
            opts.summarize_small,
            scan_id,
            Arc::clone(&gen_for_task),
        );
        let prog_cb = make_progress_emitter(app.clone(), scan_id, Arc::clone(&gen_for_task));

        let (should_save, next_id, snap_root, refresh_ledger) = {
            let mut guard = lock_write(&snapshot_arc);
            let snap = guard
                .as_mut()
                .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
            if gen_for_task.load(Ordering::Acquire) != scan_id {
                let next_id = snap.find_node_by_path(&current_path).unwrap_or(0);
                return Ok::<_, String>(build_view_from_snapshot(
                    snap,
                    next_id,
                    max_depth,
                    &ledger_cache,
                    false,
                ));
            }
            let cur_path = snap.node_path(current_node_id);
            run_incremental_scan_with_live(snap, &opts, prog_cb, live_cb)?;
            let next_id = snap.find_node_by_path(&cur_path).unwrap_or(0);
            let is_latest = gen_for_task.load(Ordering::Acquire) == scan_id;
            (
                !snap.cancelled && is_latest,
                next_id,
                snap.root_path.clone(),
                is_latest,
            )
        };

        let fresh_ledger = get_or_probe_ledger(&snap_root, &ledger_cache, refresh_ledger);
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
        if should_save {
            let _ = save_snapshot(&cache_dir, snap);
        }
        Ok(build_view_with_known_ledger(
            snap,
            next_id,
            max_depth,
            fresh_ledger,
        ))
    })
    .await
    .map_err(|e| format!("增量刷新异常: {}", e))?
}

#[tauri::command]
async fn refresh_full(
    current_node_id: u32,
    max_depth: usize,
    include_cloud: Option<bool>,
    summarize_small: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ViewPayload, String> {
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);
    let cache_dir = state.cache_dir.clone();
    let scan_generation = Arc::clone(&state.scan_generation);
    let (cancel_guard, scan_id) =
        ActiveCancelGuard::install(Arc::clone(&state.active_cancel), &scan_generation);
    let _ = app.emit("disk-map://scan-started", &ScanStartedEvent { scan_id });

    let (root_path, current_path, prev_include_cloud, prev_summarize_small) = {
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
        (
            snap.root_path.clone(),
            snap.node_path(current_node_id),
            snap.include_cloud,
            snap.summarize_small,
        )
    };

    let gen_for_task = Arc::clone(&scan_generation);
    let (snap, view) = tauri::async_runtime::spawn_blocking(move || {
        let _cancel_guard = cancel_guard;
        let opts = ScanOptions {
            cancel: Some(_cancel_guard.flag()),
            include_cloud: include_cloud.unwrap_or(prev_include_cloud),
            summarize_small: summarize_small.unwrap_or(prev_summarize_small),
            ..ScanOptions::default()
        };
        let live_ledger = get_or_probe_ledger(&root_path, &ledger_cache, false);
        let live_cb = make_live_emitter(
            app.clone(),
            PathBuf::from(&root_path),
            live_ledger,
            opts.include_cloud,
            opts.summarize_small,
            scan_id,
            Arc::clone(&gen_for_task),
        );
        let prog_cb = make_progress_emitter(app.clone(), scan_id, Arc::clone(&gen_for_task));
        let snap = run_full_scan_with_live(Path::new(&root_path), &opts, prog_cb, live_cb)?;
        let is_latest = gen_for_task.load(Ordering::Acquire) == scan_id;
        if is_latest && !snap.cancelled {
            let _ = save_snapshot(&cache_dir, &snap);
        }

        let next_id = snap.find_node_by_path(&current_path).unwrap_or(0);
        let view = build_view_from_snapshot(&snap, next_id, max_depth, &ledger_cache, is_latest);
        Ok::<_, String>((snap, view))
    })
    .await
    .map_err(|e| format!("全量刷新异常: {}", e))??;

    let _write_lock = state.write_gate.lock().await;
    if state.scan_generation.load(Ordering::Acquire) == scan_id {
        *lock_write(&state.snapshot) = Some(snap);
    }
    Ok(view)
}

#[tauri::command]
async fn refresh_directory(
    path: String,
    current_node_id: u32,
    max_depth: usize,
    state: State<'_, AppState>,
) -> Result<ViewPayload, String> {
    let _write_lock = state.write_gate.lock().await;
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);
    let cache_dir = state.cache_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let (should_save, next_id, snap_root) = {
            let mut guard = lock_write(&snapshot_arc);
            let snap = guard
                .as_mut()
                .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
            let current_path = snap.node_path(current_node_id);
            refresh_subtree(snap, Path::new(&path))?;
            let next_id = snap.find_node_by_path(&current_path).unwrap_or(0);
            (!snap.cancelled, next_id, snap.root_path.clone())
        };

        let ledger = get_or_probe_ledger(&snap_root, &ledger_cache, true);
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
        if should_save {
            let _ = save_snapshot(&cache_dir, snap);
        }
        Ok(build_view_with_known_ledger(
            snap, next_id, max_depth, ledger,
        ))
    })
    .await
    .map_err(|e| format!("局部刷新异常: {}", e))?
}

#[tauri::command]
async fn get_view(
    node_id: u32,
    max_depth: usize,
    state: State<'_, AppState>,
) -> Result<ViewPayload, String> {
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);

    let read_result = tauri::async_runtime::spawn_blocking(move || {
        let root_path = {
            let guard = lock_read(&snapshot_arc);
            let snap = guard
                .as_ref()
                .ok_or_else(|| "尚未扫描任何目录".to_string())?;
            if snap
                .nodes
                .get(node_id as usize)
                .map(|n| n.alive && n.fast_summarized)
                .unwrap_or(false)
            {
                return Ok::<_, String>(None);
            }
            snap.root_path.clone()
        };

        let ledger = get_or_probe_ledger(&root_path, &ledger_cache, false);
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "尚未扫描任何目录".to_string())?;
        if snap
            .nodes
            .get(node_id as usize)
            .map(|n| n.alive && n.fast_summarized)
            .unwrap_or(false)
        {
            return Ok(None);
        }
        Ok(Some(build_view_with_known_ledger(
            snap, node_id, max_depth, ledger,
        )))
    })
    .await
    .map_err(|e| format!("读取视图线程异常: {}", e))??;

    if let Some(view) = read_result {
        return Ok(view);
    }

    let _write_lock = state.write_gate.lock().await;
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);
    let cache_dir = state.cache_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let (should_save, root_path) = {
            let mut guard = lock_write(&snapshot_arc);
            let snap = guard
                .as_mut()
                .ok_or_else(|| "尚未扫描任何目录".to_string())?;
            let expanded = if snap
                .nodes
                .get(node_id as usize)
                .map(|n| n.alive && n.fast_summarized)
                .unwrap_or(false)
            {
                expand_node_subtree(snap, node_id)?
            } else {
                false
            };
            (expanded && !snap.cancelled, snap.root_path.clone())
        };

        let ledger = get_or_probe_ledger(&root_path, &ledger_cache, false);
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "尚未扫描任何目录".to_string())?;
        if should_save {
            let _ = save_snapshot(&cache_dir, snap);
        }
        Ok(build_view_with_known_ledger(
            snap, node_id, max_depth, ledger,
        ))
    })
    .await
    .map_err(|e| format!("展开目录线程异常: {}", e))?
}

#[tauri::command]
async fn expand_directory(
    node_id: u32,
    max_depth: usize,
    current_node_id: Option<u32>,
    state: State<'_, AppState>,
) -> Result<ViewPayload, String> {
    let _write_lock = state.write_gate.lock().await;
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);
    let cache_dir = state.cache_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let (should_save, root_path) = {
            let mut guard = lock_write(&snapshot_arc);
            let snap = guard
                .as_mut()
                .ok_or_else(|| "尚未扫描任何目录".to_string())?;
            let expanded = expand_node_subtree(snap, node_id)?;
            (expanded && !snap.cancelled, snap.root_path.clone())
        };

        let ledger = get_or_probe_ledger(&root_path, &ledger_cache, false);
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "尚未扫描任何目录".to_string())?;
        if should_save {
            let _ = save_snapshot(&cache_dir, snap);
        }
        let view_id = current_node_id.unwrap_or(node_id);
        Ok(build_view_with_known_ledger(
            snap, view_id, max_depth, ledger,
        ))
    })
    .await
    .map_err(|e| format!("展开目录线程异常: {}", e))?
}

#[tauri::command]
async fn get_access_errors(state: State<'_, AppState>) -> Result<Vec<AccessError>, String> {
    let snapshot_arc = Arc::clone(&state.snapshot);
    tauri::async_runtime::spawn_blocking(move || {
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "尚未扫描任何目录".to_string())?;
        Ok(snap.errors.clone())
    })
    .await
    .map_err(|e| format!("读取权限错误线程异常: {}", e))?
}

#[tauri::command]
async fn get_node_culprits(
    node_id: u32,
    state: State<'_, AppState>,
) -> Result<Vec<DeepCulprit>, String> {
    let snapshot_arc = Arc::clone(&state.snapshot);
    tauri::async_runtime::spawn_blocking(move || {
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "尚未扫描任何目录".to_string())?;
        Ok(snap.collect_deep_culprits(node_id, 6))
    })
    .await
    .map_err(|e| format!("分析占用明细线程异常: {}", e))?
}

#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) -> bool {
    let guard = lock_mutex(&state.active_cancel);
    if let Some(ref flag) = *guard {
        flag.store(true, Ordering::Release);
        true
    } else {
        false
    }
}

#[tauri::command]
async fn search_nodes(
    query: String,
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<SearchResult>, String> {
    let snapshot_arc = Arc::clone(&state.snapshot);
    tauri::async_runtime::spawn_blocking(move || {
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "尚未扫描任何目录".to_string())?;
        Ok(snap.search_nodes(&query, limit.unwrap_or(50)))
    })
    .await
    .map_err(|e| format!("搜索线程异常: {}", e))?
}

#[tauri::command]
fn reveal_path(path: String) -> Result<(), String> {
    reveal_in_finder(Path::new(&path))
}

#[tauri::command]
async fn trash_path(
    path: String,
    current_node_id: u32,
    max_depth: usize,
    state: State<'_, AppState>,
) -> Result<ViewPayload, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("无效的删除路径".to_string());
    }

    let _write_lock = state.write_gate.lock().await;
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);
    let cache_dir = state.cache_dir.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let target = PathBuf::from(&path);
        let root_path = {
            let guard = lock_read(&snapshot_arc);
            let snap = guard
                .as_ref()
                .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
            PathBuf::from(&snap.root_path)
        };

        if !is_strictly_within_root(&target, &root_path)? {
            return Err(format!(
                "拒绝删除当前扫描根目录之外或根目录本身的路径: {}",
                target.display()
            ));
        }

        move_to_trash(&target)?;

        let (should_save, next_id, snap_root) = {
            let mut guard = lock_write(&snapshot_arc);
            let snap = guard
                .as_mut()
                .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
            let current_path = snap.node_path(current_node_id);
            apply_path_removed(snap, &target);
            let next_id = snap.find_node_by_path(&current_path).unwrap_or(0);
            (!snap.cancelled, next_id, snap.root_path.clone())
        };

        let ledger = get_or_probe_ledger(&snap_root, &ledger_cache, true);
        let guard = lock_read(&snapshot_arc);
        let snap = guard
            .as_ref()
            .ok_or_else(|| "当前没有已加载的扫描结果".to_string())?;
        if should_save {
            let _ = save_snapshot(&cache_dir, snap);
        }
        Ok(build_view_with_known_ledger(
            snap, next_id, max_depth, ledger,
        ))
    })
    .await
    .map_err(|e| format!("移到废纸篓失败: {}", e))?
}

#[tauri::command]
async fn inspect_trash_target(path: String) -> Result<TrashPreflight, String> {
    tauri::async_runtime::spawn_blocking(move || {
        disk_map_core::inspect_trash_target(Path::new(&path))
    })
    .await
    .map_err(|e| format!("删除预检线程异常: {}", e))?
}

#[tauri::command]
async fn export_offline_html(
    current_node_id: u32,
    max_depth: usize,
    locale: String,
    output_path: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let validated_path = validate_export_html_path(&output_path)?;
    let snapshot_arc = Arc::clone(&state.snapshot);
    let ledger_cache = Arc::clone(&state.ledger_cache);

    tauri::async_runtime::spawn_blocking(move || {
        let root_path = {
            let guard = lock_read(&snapshot_arc);
            let snap = guard
                .as_ref()
                .ok_or_else(|| "尚未扫描任何目录".to_string())?;
            snap.root_path.clone()
        };
        let ledger = get_or_probe_ledger(&root_path, &ledger_cache, false);
        let view = {
            let guard = lock_read(&snapshot_arc);
            let snap = guard
                .as_ref()
                .ok_or_else(|| "尚未扫描任何目录".to_string())?;
            build_view_with_known_ledger(snap, current_node_id, max_depth, ledger)
        };
        let html = render_offline_html(&view, &locale);
        std::fs::write(&validated_path, html).map_err(|e| format!("写入 HTML 快照失败: {}", e))?;
        Ok(output_path)
    })
    .await
    .map_err(|e| format!("导出 HTML 线程异常: {}", e))?
}

#[tauri::command]
fn open_fda_settings() -> Result<(), String> {
    open_full_disk_access_settings()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            snapshot: Arc::new(RwLock::new(None)),
            write_gate: Arc::new(tauri::async_runtime::Mutex::new(())),
            scan_generation: Arc::new(AtomicU64::new(0)),
            cache_dir: default_cache_dir(),
            active_cancel: Arc::new(Mutex::new(None)),
            ledger_cache: Arc::new(Mutex::new(None)),
        })
        .invoke_handler(tauri::generate_handler![
            default_root,
            open_root,
            refresh_incremental,
            refresh_full,
            refresh_directory,
            get_view,
            expand_directory,
            get_access_errors,
            get_node_culprits,
            cancel_scan,
            search_nodes,
            reveal_path,
            inspect_trash_target,
            trash_path,
            export_offline_html,
            open_fda_settings
        ])
        .run(tauri::generate_context!())
        .expect("error while running Disk Map");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "disk-map-app-test-{}-{}-{}",
            label,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn active_cancel_guard_cancels_previous_and_increments_scan_id() {
        let slot: Arc<Mutex<Option<Arc<AtomicBool>>>> = Arc::new(Mutex::new(None));
        let generation = AtomicU64::new(0);

        let (g1, id1) = ActiveCancelGuard::install(Arc::clone(&slot), &generation);
        let f1 = g1.flag();
        assert_eq!(id1, 1);
        assert!(!f1.load(Ordering::Acquire));

        let (g2, id2) = ActiveCancelGuard::install(Arc::clone(&slot), &generation);
        let f2 = g2.flag();
        assert_eq!(id2, 2);
        assert!(f1.load(Ordering::Acquire));
        assert!(!f2.load(Ordering::Acquire));

        // Dropping the superseded guard must not clear the newer guard's flag from slot.
        drop(g1);
        assert!(lock_mutex(&slot).is_some());

        drop(g2);
        assert!(lock_mutex(&slot).is_none());
    }

    #[test]
    fn root_scope_check_enforces_strict_containment() {
        let base = make_temp_dir("scope");
        let root = base.join("root");
        let sibling = base.join("root2");
        let child = root.join("sub/file.bin");
        let outside = sibling.join("other.bin");
        fs::create_dir_all(child.parent().unwrap()).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::write(&child, b"ok").unwrap();
        fs::write(&outside, b"nope").unwrap();

        assert!(is_strictly_within_root(&child, &root).unwrap());
        assert!(!is_strictly_within_root(&root, &root).unwrap());
        assert!(!is_strictly_within_root(&outside, &root).unwrap());
        assert!(!is_strictly_within_root(&root.join("../root2/other.bin"), &root).unwrap());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn validate_export_html_path_checks_extension_and_traversal() {
        assert!(validate_export_html_path("/tmp/report.html").is_ok());
        assert!(validate_export_html_path("/tmp/REPORT.HTM").is_ok());
        assert!(validate_export_html_path("/tmp/script.sh").is_err());
        assert!(validate_export_html_path("/tmp/../etc/report.html").is_err());
        assert!(validate_export_html_path("").is_err());
        assert!(validate_export_html_path("/tmp/bad\0.html").is_err());
    }
}
