use crate::model::{ScanSnapshot, TreeItemKind};
use crate::policy::{classify_path_purpose, PathPurpose};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const MIB: u64 = 1024 * 1024;
const SMALL_ROOT_THRESHOLD_BYTES: u64 = 50 * MIB;
const CACHE_MIN_BYTES: u64 = 10 * MIB;
const BUILD_MIN_BYTES: u64 = 10 * MIB;
const MODEL_MIN_BYTES: u64 = 50 * MIB;
const INSTALLER_MIN_BYTES: u64 = 100 * MIB;
const MAX_ITEMS_PER_GROUP: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsightItem {
    pub key: String,
    pub node_id: Option<u32>,
    pub parent_node_id: u32,
    pub name: String,
    pub path: String,
    pub relative_path: String,
    pub kind: TreeItemKind,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub mtime_secs: i64,
    pub age_days: u64,
    pub purpose: PathPurpose,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsightGroup {
    pub id: String,
    pub risk: String,
    pub total_bytes: u64,
    pub item_count: usize,
    pub items: Vec<InsightItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupInsights {
    pub total_reclaimable_bytes: u64,
    pub trash_bytes: u64,
    pub groups: Vec<InsightGroup>,
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn compute_age_days(now_secs: i64, mtime_secs: i64) -> u64 {
    if mtime_secs > 0 && now_secs > mtime_secs {
        ((now_secs - mtime_secs) / 86_400) as u64
    } else {
        0
    }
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

fn join_child_path(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{}", name)
    } else {
        format!("{}/{}", parent, name)
    }
}

fn is_large_installer_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".dmg")
        || lower.ends_with(".pkg")
        || lower.ends_with(".iso")
        || lower.ends_with(".ipsw")
        || lower.ends_with(".xip")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".zip")
}

fn finalize_group(id: &str, risk: &str, mut items: Vec<InsightItem>) -> InsightGroup {
    let item_count = items.len();
    let total_bytes: u64 = items
        .iter()
        .fold(0u64, |acc, item| acc.saturating_add(item.allocated_bytes));
    items.sort_unstable_by(|a, b| {
        b.allocated_bytes
            .cmp(&a.allocated_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    items.truncate(MAX_ITEMS_PER_GROUP);
    InsightGroup {
        id: id.to_string(),
        risk: risk.to_string(),
        total_bytes,
        item_count,
        items,
    }
}

/// Walk all alive non-root directories and `top_files` in `snapshot` with zero disk I/O,
/// returning deduplicated cleanup insight groups and an honest `total_reclaimable_bytes`
/// estimate (counting only `rebuildable_cache` + `build_output`, never `model_weights` or
/// `app_data`).
pub fn collect_cleanup_insights(snapshot: &ScanSnapshot, trash_bytes: u64) -> CleanupInsights {
    let mut rebuildable_cache_items: Vec<InsightItem> = Vec::new();
    let mut build_output_items: Vec<InsightItem> = Vec::new();
    let mut model_weights_items: Vec<InsightItem> = Vec::new();
    let mut large_installer_items: Vec<InsightItem> = Vec::new();

    if let Some(root_node) = snapshot.nodes.first().filter(|n| n.alive) {
        let now_secs = unix_now().max(snapshot.scanned_at_unix);
        let small_root = root_node.total_allocated_bytes < SMALL_ROOT_THRESHOLD_BYTES;
        let cache_min = if small_root { 1 } else { CACHE_MIN_BYTES };
        let build_min = if small_root { 1 } else { BUILD_MIN_BYTES };
        let model_min = if small_root { 1 } else { MODEL_MIN_BYTES };

        let root_trimmed = snapshot.root_path.trim_end_matches('/');
        let root_str = if root_trimmed.is_empty() {
            "/".to_string()
        } else {
            root_trimmed.to_string()
        };

        // Check direct top_files on root node 0.
        for f in &root_node.top_files {
            if f.allocated_bytes == 0 {
                continue;
            }
            let file_path = join_child_path(&root_str, &f.name);
            let purpose = classify_path_purpose(Path::new(&file_path));
            let age_days = compute_age_days(now_secs, f.mtime_secs);
            if purpose == PathPurpose::ModelWeights && f.allocated_bytes >= model_min {
                model_weights_items.push(InsightItem {
                    key: format!("file:0:{}", f.name),
                    node_id: None,
                    parent_node_id: 0,
                    name: f.name.clone(),
                    relative_path: strip_relative_path(&snapshot.root_path, &file_path),
                    path: file_path.clone(),
                    kind: TreeItemKind::File,
                    allocated_bytes: f.allocated_bytes,
                    file_count: 1,
                    mtime_secs: f.mtime_secs,
                    age_days,
                    purpose,
                });
            }
            if f.allocated_bytes >= INSTALLER_MIN_BYTES && is_large_installer_name(&f.name) {
                large_installer_items.push(InsightItem {
                    key: format!("file:0:{}", f.name),
                    node_id: None,
                    parent_node_id: 0,
                    name: f.name.clone(),
                    relative_path: strip_relative_path(&snapshot.root_path, &file_path),
                    path: file_path,
                    kind: TreeItemKind::File,
                    allocated_bytes: f.allocated_bytes,
                    file_count: 1,
                    mtime_secs: f.mtime_secs,
                    age_days,
                    purpose,
                });
            }
        }

        struct Frame {
            id: u32,
            next_child: usize,
            saved_len: usize,
            in_cache: bool,
            in_build: bool,
            in_model: bool,
        }

        let mut path_buf = root_str;
        let mut stack = vec![Frame {
            id: 0,
            next_child: 0,
            saved_len: 0,
            in_cache: false,
            in_build: false,
            in_model: false,
        }];

        while let Some(frame) = stack.last_mut() {
            let Some(parent_node) = snapshot.nodes.get(frame.id as usize) else {
                stack.pop();
                continue;
            };
            if frame.next_child >= parent_node.children.len() {
                let saved = frame.saved_len;
                let is_root = frame.id == 0;
                stack.pop();
                if !is_root {
                    path_buf.truncate(saved);
                }
                continue;
            }

            let parent_id = frame.id;
            let parent_in_cache = frame.in_cache;
            let parent_in_build = frame.in_build;
            let parent_in_model = frame.in_model;
            let cid = parent_node.children[frame.next_child];
            frame.next_child += 1;

            let Some(child) = snapshot.nodes.get(cid as usize) else {
                continue;
            };
            if !child.alive || child.total_allocated_bytes == 0 {
                continue;
            }

            let saved_len = path_buf.len();
            if path_buf != "/" {
                path_buf.push('/');
            }
            path_buf.push_str(&child.name);

            let purpose = classify_path_purpose(Path::new(&path_buf));
            let mut next_in_cache = parent_in_cache;
            let mut next_in_build = parent_in_build;
            let mut next_in_model = parent_in_model;

            // Prefer outermost matching ancestor so nested caches/build outputs/models
            // are never double-counted. Also avoid double-counting build outputs nested
            // inside an already-selected cache root (or vice versa) in total_reclaimable_bytes.
            match purpose {
                PathPurpose::RebuildableCache => {
                    if !parent_in_cache
                        && !parent_in_build
                        && child.total_allocated_bytes >= cache_min
                    {
                        rebuildable_cache_items.push(InsightItem {
                            key: format!("dir:{}", cid),
                            node_id: Some(cid),
                            parent_node_id: child.parent.unwrap_or(parent_id),
                            name: child.name.clone(),
                            relative_path: strip_relative_path(&snapshot.root_path, &path_buf),
                            path: path_buf.clone(),
                            kind: TreeItemKind::Directory,
                            allocated_bytes: child.total_allocated_bytes,
                            file_count: child.total_file_count,
                            mtime_secs: child.mtime_secs,
                            age_days: compute_age_days(now_secs, child.mtime_secs),
                            purpose,
                        });
                        next_in_cache = true;
                    }
                }
                PathPurpose::BuildOutput => {
                    if !parent_in_build
                        && !parent_in_cache
                        && child.total_allocated_bytes >= build_min
                    {
                        build_output_items.push(InsightItem {
                            key: format!("dir:{}", cid),
                            node_id: Some(cid),
                            parent_node_id: child.parent.unwrap_or(parent_id),
                            name: child.name.clone(),
                            relative_path: strip_relative_path(&snapshot.root_path, &path_buf),
                            path: path_buf.clone(),
                            kind: TreeItemKind::Directory,
                            allocated_bytes: child.total_allocated_bytes,
                            file_count: child.total_file_count,
                            mtime_secs: child.mtime_secs,
                            age_days: compute_age_days(now_secs, child.mtime_secs),
                            purpose,
                        });
                        next_in_build = true;
                    }
                }
                PathPurpose::ModelWeights => {
                    if !parent_in_model && child.total_allocated_bytes >= model_min {
                        model_weights_items.push(InsightItem {
                            key: format!("dir:{}", cid),
                            node_id: Some(cid),
                            parent_node_id: child.parent.unwrap_or(parent_id),
                            name: child.name.clone(),
                            relative_path: strip_relative_path(&snapshot.root_path, &path_buf),
                            path: path_buf.clone(),
                            kind: TreeItemKind::Directory,
                            allocated_bytes: child.total_allocated_bytes,
                            file_count: child.total_file_count,
                            mtime_secs: child.mtime_secs,
                            age_days: compute_age_days(now_secs, child.mtime_secs),
                            purpose,
                        });
                        next_in_model = true;
                    }
                }
                PathPurpose::AppData | PathPurpose::General => {}
            }

            for f in &child.top_files {
                if f.allocated_bytes == 0 {
                    continue;
                }
                let file_path = join_child_path(&path_buf, &f.name);
                let file_purpose = classify_path_purpose(Path::new(&file_path));
                let age_days = compute_age_days(now_secs, f.mtime_secs);
                if !next_in_model
                    && file_purpose == PathPurpose::ModelWeights
                    && f.allocated_bytes >= model_min
                {
                    model_weights_items.push(InsightItem {
                        key: format!("file:{}:{}", cid, f.name),
                        node_id: None,
                        parent_node_id: cid,
                        name: f.name.clone(),
                        relative_path: strip_relative_path(&snapshot.root_path, &file_path),
                        path: file_path.clone(),
                        kind: TreeItemKind::File,
                        allocated_bytes: f.allocated_bytes,
                        file_count: 1,
                        mtime_secs: f.mtime_secs,
                        age_days,
                        purpose: file_purpose,
                    });
                }
                if f.allocated_bytes >= INSTALLER_MIN_BYTES && is_large_installer_name(&f.name) {
                    large_installer_items.push(InsightItem {
                        key: format!("file:{}:{}", cid, f.name),
                        node_id: None,
                        parent_node_id: cid,
                        name: f.name.clone(),
                        relative_path: strip_relative_path(&snapshot.root_path, &file_path),
                        path: file_path,
                        kind: TreeItemKind::File,
                        allocated_bytes: f.allocated_bytes,
                        file_count: 1,
                        mtime_secs: f.mtime_secs,
                        age_days,
                        purpose: file_purpose,
                    });
                }
            }

            if !child.children.is_empty() {
                stack.push(Frame {
                    id: cid,
                    next_child: 0,
                    saved_len,
                    in_cache: next_in_cache,
                    in_build: next_in_build,
                    in_model: next_in_model,
                });
            } else {
                path_buf.truncate(saved_len);
            }
        }
    }

    let rebuildable_cache = finalize_group("rebuildable_cache", "low", rebuildable_cache_items);
    let build_output = finalize_group("build_output", "low", build_output_items);
    let model_weights = finalize_group("model_weights", "caution", model_weights_items);
    let large_installers = finalize_group("large_installers", "medium", large_installer_items);

    let total_reclaimable_bytes = rebuildable_cache
        .total_bytes
        .saturating_add(build_output.total_bytes);

    CleanupInsights {
        total_reclaimable_bytes,
        trash_bytes,
        groups: vec![
            rebuildable_cache,
            build_output,
            model_weights,
            large_installers,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::incremental::run_full_scan;
    use crate::macos_scan::ScanOptions;
    use crate::model::{DirNode, FileEntry, ScanMode, SNAPSHOT_SCHEMA_VERSION};
    use std::fs::{self, File};
    use std::io::Write;
    use tempfile::TempDir;

    fn write_bytes(path: &Path, size: usize) {
        let mut f = File::create(path).unwrap();
        let buf = vec![0x3Cu8; size];
        f.write_all(&buf).unwrap();
        f.sync_all().unwrap();
    }

    #[test]
    fn cleanup_insights_groups_and_deduplicates_nested_caches() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        // Nested RebuildableCache directories (Library/Caches + Homebrew + Homebrew/downloads)
        fs::create_dir_all(root.join("Library/Caches/Homebrew/downloads")).unwrap();
        // Nested BuildOutput directories (project/target/release)
        fs::create_dir_all(root.join("project/target/release")).unwrap();
        // ModelWeights directory + file inside it (must NOT double-count or enter total_reclaimable_bytes)
        fs::create_dir_all(root.join("ai/models/qwen")).unwrap();
        // Standalone ModelWeights file under General folder
        fs::create_dir_all(root.join("Downloads")).unwrap();
        // AppData (must NOT enter total_reclaimable_bytes)
        fs::create_dir_all(root.join("Library/Application Support/Slack")).unwrap();

        write_bytes(
            &root.join("Library/Caches/Homebrew/downloads/pkg.tar"),
            128 * 1024,
        );
        write_bytes(&root.join("Library/Caches/other.bin"), 64 * 1024);
        write_bytes(&root.join("project/target/release/app.bin"), 256 * 1024);
        write_bytes(&root.join("ai/models/qwen/weights.gguf"), 512 * 1024);
        write_bytes(&root.join("Downloads/standalone.gguf"), 128 * 1024);
        write_bytes(
            &root.join("Library/Application Support/Slack/data.bin"),
            300 * 1024,
        );

        let opts = ScanOptions {
            summarize_small: false,
            ..ScanOptions::default()
        };
        let snap = run_full_scan(root, &opts, |_| {}).unwrap();
        let insights = collect_cleanup_insights(&snap, 42_000);

        assert_eq!(insights.trash_bytes, 42_000);
        assert_eq!(insights.groups.len(), 4);

        let cache_group = insights
            .groups
            .iter()
            .find(|g| g.id == "rebuildable_cache")
            .unwrap();
        let build_group = insights
            .groups
            .iter()
            .find(|g| g.id == "build_output")
            .unwrap();
        let model_group = insights
            .groups
            .iter()
            .find(|g| g.id == "model_weights")
            .unwrap();

        assert_eq!(cache_group.risk, "low");
        assert_eq!(build_group.risk, "low");
        assert_eq!(model_group.risk, "caution");

        // Only outermost `Library/Caches` is included — NOT Homebrew or Homebrew/downloads!
        assert_eq!(cache_group.item_count, 1);
        assert_eq!(cache_group.items[0].relative_path, "Library/Caches");

        // Only outermost `project/target` is included — NOT `project/target/release`!
        assert_eq!(build_group.item_count, 1);
        assert_eq!(build_group.items[0].relative_path, "project/target");

        // `ai/models` (dir, deduping qwen & weights.gguf) + `Downloads/standalone.gguf` (file).
        assert_eq!(model_group.item_count, 2);
        let model_paths: Vec<&str> = model_group
            .items
            .iter()
            .map(|i| i.relative_path.as_str())
            .collect();
        assert!(model_paths.contains(&"ai/models"));
        assert!(model_paths.contains(&"Downloads/standalone.gguf"));
        assert!(!model_paths.contains(&"ai/models/qwen"));

        // `total_reclaimable_bytes` equals cache + build ONLY, excluding model_weights & AppData!
        assert_eq!(
            insights.total_reclaimable_bytes,
            cache_group.total_bytes + build_group.total_bytes
        );
        assert!(insights.total_reclaimable_bytes < snap.nodes[0].total_allocated_bytes);

        // Verify large_installers (>= 100 MiB) using an in-memory snapshot.
        let installer_size = 150 * MIB;
        let synthetic = ScanSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            root_path: "/Users/alice".to_string(),
            root_dev: 1,
            fsevent_id: 0,
            scanned_at_unix: 1_700_000_000,
            full_verified_at_unix: 1_700_000_000,
            include_cloud: false,
            summarize_small: true,
            excluded_paths: Vec::new(),
            last_mode: ScanMode::Full,
            last_duration_ms: 10,
            last_dirty_dirs: 0,
            nodes: vec![
                DirNode {
                    id: 0,
                    parent: None,
                    name: "alice".to_string(),
                    dev: 1,
                    ino: 1,
                    self_allocated_bytes: 0,
                    total_allocated_bytes: installer_size + 50 * MIB,
                    direct_file_count: 0,
                    total_file_count: 2,
                    total_dir_count: 1,
                    mtime_secs: 1_700_000_000,
                    complete: true,
                    alive: true,
                    aggregated: false,
                    fast_summarized: false,
                    self_dir_count: 0,
                    children: vec![1],
                    top_files: Vec::new(),
                },
                DirNode {
                    id: 1,
                    parent: Some(0),
                    name: "Downloads".to_string(),
                    dev: 1,
                    ino: 2,
                    self_allocated_bytes: installer_size + 50 * MIB,
                    total_allocated_bytes: installer_size + 50 * MIB,
                    direct_file_count: 2,
                    total_file_count: 2,
                    total_dir_count: 0,
                    mtime_secs: 1_700_000_000,
                    complete: true,
                    alive: true,
                    aggregated: false,
                    fast_summarized: false,
                    self_dir_count: 0,
                    children: Vec::new(),
                    top_files: vec![
                        FileEntry {
                            name: "Xcode.xip".to_string(),
                            allocated_bytes: installer_size,
                            logical_bytes: installer_size,
                            mtime_secs: 1_699_000_000,
                        },
                        FileEntry {
                            name: "small.zip".to_string(),
                            allocated_bytes: 50 * MIB,
                            logical_bytes: 50 * MIB,
                            mtime_secs: 1_699_000_000,
                        },
                    ],
                },
            ],
            errors: Vec::new(),
            skipped_other_volumes: 0,
            skipped_symlinks: 0,
            hardlink_dedup_count: 0,
            dataless_file_count: 0,
            file_categories: Vec::new(),
            hardlink_owners: Vec::new(),
            cancelled: false,
        };
        let synth_insights = collect_cleanup_insights(&synthetic, 0);
        let installers = synth_insights
            .groups
            .iter()
            .find(|g| g.id == "large_installers")
            .unwrap();
        assert_eq!(installers.risk, "medium");
        assert_eq!(installers.item_count, 1);
        assert_eq!(installers.total_bytes, installer_size);
        assert_eq!(installers.items[0].name, "Xcode.xip");
        assert_eq!(synth_insights.total_reclaimable_bytes, 0);
    }
}
