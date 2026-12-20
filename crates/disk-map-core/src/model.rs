use crate::policy::{classify_path_purpose, PathPurpose};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap};
use std::path::Path;

pub const SNAPSHOT_SCHEMA_VERSION: u32 = 4;
pub const MAX_TOP_FILES_PER_DIR: usize = 12;

fn default_path_purpose() -> PathPurpose {
    PathPurpose::General
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCategory {
    Video,
    Audio,
    Image,
    ArchiveInstaller,
    DiskImageVm,
    ModelWeights,
    CodeText,
    Document,
    BinaryLib,
    Other,
}

impl FileCategory {
    pub const COUNT: usize = 10;

    pub const ALL: [FileCategory; Self::COUNT] = [
        FileCategory::Video,
        FileCategory::Audio,
        FileCategory::Image,
        FileCategory::ArchiveInstaller,
        FileCategory::DiskImageVm,
        FileCategory::ModelWeights,
        FileCategory::CodeText,
        FileCategory::Document,
        FileCategory::BinaryLib,
        FileCategory::Other,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            FileCategory::Video => 0,
            FileCategory::Audio => 1,
            FileCategory::Image => 2,
            FileCategory::ArchiveInstaller => 3,
            FileCategory::DiskImageVm => 4,
            FileCategory::ModelWeights => 5,
            FileCategory::CodeText => 6,
            FileCategory::Document => 7,
            FileCategory::BinaryLib => 8,
            FileCategory::Other => 9,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryBucket {
    pub allocated_bytes: u64,
    pub file_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCategoryStat {
    pub category: FileCategory,
    pub allocated_bytes: u64,
    pub file_count: u64,
}

/// Zero-allocation file category classification based on ASCII case-insensitive extension.
#[inline]
pub fn classify_file_category_bytes(name_bytes: &[u8]) -> FileCategory {
    let Some(dot) = name_bytes.iter().rposition(|&b| b == b'.') else {
        return FileCategory::Other;
    };
    if dot == 0 || dot + 1 >= name_bytes.len() {
        return FileCategory::Other;
    }
    let ext = &name_bytes[dot + 1..];
    if ext.len() > 16 {
        return FileCategory::Other;
    }
    let mut lower = [0u8; 16];
    for (dst, &src) in lower.iter_mut().zip(ext.iter()) {
        *dst = src.to_ascii_lowercase();
    }
    match &lower[..ext.len()] {
        b"mp4" | b"mov" | b"mkv" | b"avi" | b"webm" | b"m4v" => FileCategory::Video,
        b"mp3" | b"flac" | b"wav" | b"m4a" | b"aac" | b"ogg" => FileCategory::Audio,
        b"jpg" | b"jpeg" | b"png" | b"webp" | b"heic" | b"gif" | b"psd" | b"raw" | b"dng"
        | b"svg" | b"tiff" | b"tif" => FileCategory::Image,
        b"zip" | b"tar" | b"gz" | b"tgz" | b"bz2" | b"xz" | b"zst" | b"7z" | b"rar" | b"dmg"
        | b"pkg" | b"xip" | b"whl" => FileCategory::ArchiveInstaller,
        b"iso" | b"img" | b"qcow2" | b"vmdk" | b"vdi" | b"vhdx" | b"ova" | b"sparsebundle"
        | b"sparseimage" | b"ipsw" => FileCategory::DiskImageVm,
        b"gguf" | b"safetensors" | b"pt" | b"pth" | b"onnx" | b"mlx" | b"ckpt" | b"mlmodel"
        | b"mlpackage" => FileCategory::ModelWeights,
        b"rs" | b"ts" | b"tsx" | b"js" | b"jsx" | b"py" | b"go" | b"java" | b"c" | b"cc"
        | b"cpp" | b"h" | b"hpp" | b"swift" | b"m" | b"mm" | b"rb" | b"php" | b"sh" | b"zsh"
        | b"json" | b"yaml" | b"yml" | b"toml" | b"xml" | b"html" | b"css" | b"scss" | b"md"
        | b"txt" | b"sql" | b"lock" => FileCategory::CodeText,
        b"pdf" | b"doc" | b"docx" | b"xls" | b"xlsx" | b"ppt" | b"pptx" | b"pages" | b"numbers"
        | b"key" | b"epub" | b"csv" => FileCategory::Document,
        b"dylib" | b"so" | b"a" | b"o" | b"rlib" | b"rmeta" | b"framework" | b"app" | b"wasm"
        | b"exe" | b"dll" | b"class" | b"jar" | b"bin" => FileCategory::BinaryLib,
        _ => FileCategory::Other,
    }
}

pub fn category_buckets_to_stats(
    buckets: &[CategoryBucket; FileCategory::COUNT],
) -> Vec<FileCategoryStat> {
    let mut stats: Vec<FileCategoryStat> = FileCategory::ALL
        .iter()
        .copied()
        .filter_map(|cat| {
            let b = buckets[cat.index()];
            if b.allocated_bytes > 0 || b.file_count > 0 {
                Some(FileCategoryStat {
                    category: cat,
                    allocated_bytes: b.allocated_bytes,
                    file_count: b.file_count,
                })
            } else {
                None
            }
        })
        .collect();
    stats.sort_unstable_by(|a, b| {
        b.allocated_bytes
            .cmp(&a.allocated_bytes)
            .then_with(|| b.file_count.cmp(&a.file_count))
            .then_with(|| a.category.index().cmp(&b.category.index()))
    });
    stats
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryKind {
    Git,
    OtherItems,
    LooseFiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanMode {
    Full,
    Incremental,
    SubtreeRefresh,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub mtime_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirNode {
    pub id: u32,
    pub parent: Option<u32>,
    pub name: String,
    pub dev: u64,
    pub ino: u64,
    /// Allocated bytes of direct regular files + directory metadata.
    pub self_allocated_bytes: u64,
    /// Total allocated bytes including all descendant directories.
    pub total_allocated_bytes: u64,
    pub direct_file_count: u32,
    pub total_file_count: u64,
    pub total_dir_count: u64,
    pub mtime_secs: i64,
    pub complete: bool,
    pub alive: bool,
    #[serde(default)]
    pub aggregated: bool,
    #[serde(default)]
    pub fast_summarized: bool,
    #[serde(default)]
    pub self_dir_count: u64,
    /// Child directory node IDs sorted by `total_allocated_bytes` descending.
    pub children: Vec<u32>,
    /// Largest direct files in this directory.
    pub top_files: Vec<FileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessError {
    pub path: String,
    pub reason: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExcludedEntry {
    pub path: String,
    pub reason: String, // "cloud_sync" | "self_cache"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApfsVolumeEntry {
    pub device: String,
    pub name: String,
    pub used_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApfsContainerLedger {
    pub device: String,
    pub capacity_bytes: u64,
    pub free_bytes: u64,
    pub metadata_remainder_bytes: u64,
    pub volumes: Vec<ApfsVolumeEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApfsLocalSnapshot {
    pub name: String,
    pub xid: u64,
    pub date: String,
    pub purgeable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MountedVolume {
    pub mount_point: String,
    pub name: String,
    pub device: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub is_internal: bool,
    pub is_data_volume: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhysicalLedger {
    pub physical_device: String,
    pub physical_bytes: u64,
    pub layout_remainder_bytes: u64,
    pub data_volume_device: Option<String>,
    pub data_volume_used_bytes: Option<u64>,
    pub same_data_volume: bool,
    pub containers: Vec<ApfsContainerLedger>,
    #[serde(default)]
    pub local_snapshots: Vec<ApfsLocalSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeSummary {
    pub volume_mount: String,
    pub total_bytes: u64,
    pub scanned_bytes: u64,
    pub unlocated_bytes: u64,
    pub system_and_other_bytes: u64,
    pub system_reserved_bytes: u64,
    pub available_bytes: u64,
    pub purgeable_bytes: u64,
    #[serde(default)]
    pub scanned_overcount_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanProgress {
    pub mode: ScanMode,
    pub scanned_dirs: u64,
    pub scanned_files: u64,
    pub scanned_bytes: u64,
    pub errors: u64,
    pub current_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanSnapshot {
    pub schema_version: u32,
    pub root_path: String,
    pub root_dev: u64,
    pub fsevent_id: u64,
    pub scanned_at_unix: i64,
    #[serde(default)]
    pub full_verified_at_unix: i64,
    #[serde(default)]
    pub include_cloud: bool,
    #[serde(default)]
    pub summarize_small: bool,
    #[serde(default)]
    pub excluded_paths: Vec<ExcludedEntry>,
    pub last_mode: ScanMode,
    pub last_duration_ms: u64,
    pub last_dirty_dirs: usize,
    pub nodes: Vec<DirNode>,
    pub errors: Vec<AccessError>,
    pub skipped_other_volumes: u64,
    pub skipped_symlinks: u64,
    pub hardlink_dedup_count: u64,
    #[serde(default)]
    pub dataless_file_count: u64,
    #[serde(default)]
    pub file_categories: Vec<FileCategoryStat>,
    /// Tracks `nlink > 1` file inodes -> owning `dir_node_id` on `root_dev` so incremental
    /// refreshes and node expansions preserve cross-directory hardlink deduplication.
    #[serde(default)]
    pub hardlink_owners: Vec<(u64, u32)>,
    #[serde(default)]
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BreadcrumbItem {
    pub id: u32,
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeItemKind {
    Directory,
    File,
    Summary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TreemapNodeView {
    /// Stable ID (`dir:<id>`, `file:<parent>:<name>`, or `summary:<parent>`).
    pub key: String,
    pub node_id: Option<u32>,
    pub name: String,
    #[serde(default)]
    pub folded_segments: Vec<String>,
    pub path: String,
    pub kind: TreeItemKind,
    pub allocated_bytes: u64,
    pub file_count: u64,
    pub dir_count: u64,
    pub mtime_secs: i64,
    pub complete: bool,
    #[serde(default)]
    pub aggregated: bool,
    #[serde(default = "default_path_purpose")]
    pub purpose: PathPurpose,
    #[serde(default)]
    pub summary_kind: Option<SummaryKind>,
    pub children: Vec<TreemapNodeView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeepCulprit {
    pub key: String,
    pub node_id: Option<u32>,
    pub parent_node_id: u32,
    pub name: String,
    pub relative_path: String,
    pub path: String,
    pub kind: TreeItemKind,
    pub allocated_bytes: u64,
    pub share_pct: f64,
    pub file_count: u64,
    #[serde(default = "default_path_purpose")]
    pub purpose: PathPurpose,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskRowItem {
    pub key: String,
    pub node_id: Option<u32>,
    pub name: String,
    pub path: String,
    pub kind: TreeItemKind,
    pub allocated_bytes: u64,
    pub share_pct: f64,
    pub file_count: u64,
    pub dir_count: u64,
    pub mtime_secs: i64,
    pub complete: bool,
    #[serde(default)]
    pub aggregated: bool,
    #[serde(default = "default_path_purpose")]
    pub purpose: PathPurpose,
    #[serde(default)]
    pub summary_kind: Option<SummaryKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub key: String,
    pub node_id: Option<u32>,
    pub parent_node_id: u32,
    pub name: String,
    pub path: String,
    pub kind: TreeItemKind,
    pub allocated_bytes: u64,
    pub complete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ViewPayload {
    pub root_path: String,
    pub current_node_id: u32,
    pub current_path: String,
    pub current_name: String,
    pub current_allocated_bytes: u64,
    pub current_file_count: u64,
    pub current_dir_count: u64,
    pub current_mtime_secs: i64,
    pub current_complete: bool,
    pub breadcrumbs: Vec<BreadcrumbItem>,
    pub volume: VolumeSummary,
    pub tree: TreemapNodeView,
    pub direct_rows: Vec<DiskRowItem>,
    pub largest_files: Vec<DiskRowItem>,
    pub deep_culprits: Vec<DeepCulprit>,
    pub error_count: usize,
    pub last_mode: ScanMode,
    pub last_duration_ms: u64,
    pub last_dirty_dirs: usize,
    pub scanned_at_unix: i64,
    pub total_dirs: u64,
    pub total_files: u64,
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub include_cloud: bool,
    #[serde(default)]
    pub summarize_small: bool,
    #[serde(default)]
    pub excluded_paths: Vec<ExcludedEntry>,
    #[serde(default)]
    pub ledger: Option<PhysicalLedger>,
    #[serde(default)]
    pub dataless_file_count: u64,
    #[serde(default)]
    pub file_categories: Vec<FileCategoryStat>,
    #[serde(default)]
    pub total_direct_rows: usize,
    #[serde(default)]
    pub total_largest_files: usize,
}

impl ScanSnapshot {
    pub fn node_path(&self, id: u32) -> String {
        let mut parts: Vec<&str> = Vec::new();
        let mut cur = Some(id);
        while let Some(cid) = cur {
            let Some(node) = self.nodes.get(cid as usize) else {
                break;
            };
            if node.parent.is_none() {
                break;
            }
            parts.push(&node.name);
            cur = node.parent;
        }
        parts.reverse();
        let root = self.root_path.trim_end_matches('/');
        if parts.is_empty() {
            if root.is_empty() {
                "/".to_string()
            } else {
                root.to_string()
            }
        } else if root.is_empty() {
            format!("/{}", parts.join("/"))
        } else {
            format!("{}/{}", root, parts.join("/"))
        }
    }

    pub fn find_node_by_path(&self, target: &str) -> Option<u32> {
        let root = Path::new(&self.root_path);
        let path = Path::new(target);
        if path == root {
            return Some(0);
        }
        let rel = path.strip_prefix(root).ok()?;
        let mut cur = 0u32;
        for comp in rel.components() {
            let name = comp.as_os_str().to_str()?;
            let node = self.nodes.get(cur as usize)?;
            if !node.alive {
                return None;
            }
            let next = node.children.iter().copied().find(|&cid| {
                self.nodes
                    .get(cid as usize)
                    .map(|n| n.alive && n.name == name)
                    .unwrap_or(false)
            })?;
            cur = next;
        }
        Some(cur)
    }

    /// Recompute subtree aggregates across the entire arena bottom-up.
    pub fn recompute_all_totals(&mut self) {
        let len = self.nodes.len();
        if len == 0 {
            return;
        }
        // Build depth-ordered post-order traversal from root 0.
        let mut order: Vec<u32> = Vec::with_capacity(len);
        let mut stack: Vec<u32> = vec![0];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.nodes.get(id as usize) {
                if !node.alive {
                    continue;
                }
                order.push(id);
                for &cid in &node.children {
                    stack.push(cid);
                }
            }
        }

        for &id in order.iter().rev() {
            self.recompute_single_node(id);
        }
    }

    /// Recompute a node and bubble up to root.
    pub fn recompute_to_root(&mut self, start_id: u32) {
        let mut cur = Some(start_id);
        while let Some(id) = cur {
            self.recompute_single_node(id);
            cur = self.nodes.get(id as usize).and_then(|n| n.parent);
        }
    }

    fn recompute_single_node(&mut self, id: u32) {
        let Some(node) = self.nodes.get(id as usize) else {
            return;
        };
        if !node.alive {
            return;
        }
        let mut alive_children: Vec<(u32, u64)> = Vec::with_capacity(node.children.len());
        let mut total_bytes = node.self_allocated_bytes;
        let mut total_files = node.direct_file_count as u64;
        let mut total_dirs = node.self_dir_count;
        let mut complete = node.complete;

        for &cid in &node.children {
            if let Some(child) = self.nodes.get(cid as usize) {
                if !child.alive {
                    continue;
                }
                total_bytes = total_bytes.saturating_add(child.total_allocated_bytes);
                total_files = total_files.saturating_add(child.total_file_count);
                total_dirs = total_dirs
                    .saturating_add(1)
                    .saturating_add(child.total_dir_count);
                complete = complete && child.complete;
                alive_children.push((cid, child.total_allocated_bytes));
            }
        }
        alive_children.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        if let Some(node_mut) = self.nodes.get_mut(id as usize) {
            node_mut.total_allocated_bytes = total_bytes;
            node_mut.total_file_count = total_files;
            node_mut.total_dir_count = total_dirs;
            node_mut.complete = complete;
            node_mut.children = alive_children.into_iter().map(|(cid, _)| cid).collect();
        }
    }

    pub fn mark_subtree_dead(&mut self, id: u32) {
        let mut stack = vec![id];
        while let Some(cid) = stack.pop() {
            if let Some(node) = self.nodes.get_mut(cid as usize) {
                if !node.alive {
                    continue;
                }
                node.alive = false;
                node.name.clear();
                node.name.shrink_to_fit();
                node.top_files.clear();
                node.top_files.shrink_to_fit();
                let children = std::mem::take(&mut node.children);
                stack.extend(children);
            }
        }
    }

    pub fn expand_node(&mut self, node_id: u32) -> bool {
        if let Some(node) = self.nodes.get_mut(node_id as usize) {
            if node.alive && node.aggregated {
                node.aggregated = false;
                return true;
            }
        }
        false
    }

    /// Compact dead nodes out of the arena in O(N) once tombstones exceed both 1000 nodes
    /// and 20% of the arena (`dead * 5 >= len`), remapping `id`, `parent`, `children`,
    /// and `hardlink_owners`.
    pub fn compact_if_needed(&mut self) -> bool {
        if self.nodes.is_empty() || !self.nodes[0].alive {
            return false;
        }
        let dead = self.nodes.iter().filter(|n| !n.alive).count();
        if dead <= 1000 || dead.saturating_mul(5) < self.nodes.len() {
            return false;
        }

        let old_len = self.nodes.len();
        let mut old_to_new: Vec<u32> = vec![u32::MAX; old_len];
        let mut new_nodes: Vec<DirNode> = Vec::with_capacity(old_len - dead);

        for (old_idx, mut node) in std::mem::take(&mut self.nodes).into_iter().enumerate() {
            if node.alive {
                let new_id = new_nodes.len() as u32;
                old_to_new[old_idx] = new_id;
                node.id = new_id;
                new_nodes.push(node);
            }
        }

        for node in &mut new_nodes {
            node.parent = node
                .parent
                .and_then(|old_p| old_to_new.get(old_p as usize).copied())
                .filter(|&id| id != u32::MAX);
            node.children.retain_mut(|cid| {
                if let Some(&new_id) = old_to_new.get(*cid as usize) {
                    if new_id != u32::MAX {
                        *cid = new_id;
                        return true;
                    }
                }
                false
            });
        }

        self.hardlink_owners.retain_mut(|(_ino, owner_id)| {
            if let Some(&new_id) = old_to_new.get(*owner_id as usize) {
                if new_id != u32::MAX {
                    *owner_id = new_id;
                    return true;
                }
            }
            false
        });

        self.nodes = new_nodes;
        true
    }

    pub fn build_view(&self, node_id: u32, max_depth: usize, volume: VolumeSummary) -> ViewPayload {
        self.build_view_with_ledger(node_id, max_depth, volume, None)
    }

    pub fn build_view_with_ledger(
        &self,
        node_id: u32,
        max_depth: usize,
        volume: VolumeSummary,
        ledger: Option<PhysicalLedger>,
    ) -> ViewPayload {
        let effective_depth = if max_depth == 0 {
            6
        } else {
            max_depth.clamp(1, 6)
        };
        let safe_id = if self
            .nodes
            .get(node_id as usize)
            .map(|n| n.alive)
            .unwrap_or(false)
        {
            node_id
        } else {
            0
        };
        let current = &self.nodes[safe_id as usize];
        let current_path = self.node_path(safe_id);

        // Breadcrumbs from root down to safe_id
        let mut crumbs = Vec::new();
        let mut cur = Some(safe_id);
        while let Some(cid) = cur {
            let n = &self.nodes[cid as usize];
            crumbs.push(BreadcrumbItem {
                id: cid,
                name: n.name.clone(),
                path: self.node_path(cid),
            });
            cur = n.parent;
        }
        crumbs.reverse();

        let tree = self.build_treemap_best_first(safe_id, effective_depth, 600);
        let (direct_rows, total_direct_rows) = self.build_direct_rows(safe_id);
        let largest_files = self.collect_largest_files(safe_id, 60);
        let total_largest_files = if largest_files.len() < 60 {
            largest_files.len()
        } else {
            (current.total_file_count.min(usize::MAX as u64) as usize).max(largest_files.len())
        };
        let deep_culprits = self.collect_deep_culprits(safe_id, 6);

        let root_node = &self.nodes[0];

        ViewPayload {
            root_path: self.root_path.clone(),
            current_node_id: safe_id,
            current_path,
            current_name: current.name.clone(),
            current_allocated_bytes: current.total_allocated_bytes,
            current_file_count: current.total_file_count,
            current_dir_count: current.total_dir_count,
            current_mtime_secs: current.mtime_secs,
            current_complete: current.complete,
            breadcrumbs: crumbs,
            volume,
            tree,
            direct_rows,
            largest_files,
            deep_culprits,
            error_count: self.errors.len(),
            last_mode: self.last_mode,
            last_duration_ms: self.last_duration_ms,
            last_dirty_dirs: self.last_dirty_dirs,
            scanned_at_unix: self.scanned_at_unix,
            total_dirs: root_node.total_dir_count + 1,
            total_files: root_node.total_file_count,
            cancelled: self.cancelled,
            include_cloud: self.include_cloud,
            summarize_small: self.summarize_small,
            excluded_paths: self.excluded_paths.clone(),
            ledger,
            dataless_file_count: self.dataless_file_count,
            file_categories: self.file_categories.clone(),
            total_direct_rows,
            total_largest_files,
        }
    }

    fn resolve_folded_dir(
        &self,
        head_id: u32,
        depth: usize,
    ) -> (u32, Vec<String>, String, u64, u64, u64) {
        let head_node = &self.nodes[head_id as usize];
        let mut tail_id = head_id;
        let mut hops = 0usize;
        let mut folded_segments: Vec<String> = Vec::new();

        if depth >= 1 {
            let mut segs = vec![head_node.name.clone()];
            while hops < 5 {
                let cur_node = &self.nodes[tail_id as usize];
                if cur_node.total_allocated_bytes == 0 || cur_node.aggregated {
                    break;
                }
                let largest_child = cur_node
                    .children
                    .iter()
                    .copied()
                    .filter_map(|cid| {
                        self.nodes
                            .get(cid as usize)
                            .filter(|n| n.alive)
                            .map(|n| (cid, n.total_allocated_bytes))
                    })
                    .max_by_key(|&(_, bytes)| bytes);

                let Some((next_id, next_bytes)) = largest_child else {
                    break;
                };
                if (next_bytes as f64) / (cur_node.total_allocated_bytes as f64) >= 0.92 {
                    tail_id = next_id;
                    hops += 1;
                    segs.push(self.nodes[tail_id as usize].name.clone());
                    if self.nodes[tail_id as usize].aggregated {
                        break;
                    }
                } else {
                    break;
                }
            }
            if hops >= 1 {
                folded_segments = segs;
            }
        }

        let tail_node = &self.nodes[tail_id as usize];
        let display_name = if hops >= 1 {
            folded_segments.join(" / ")
        } else {
            head_node.name.clone()
        };
        let skipped_bytes = head_node
            .total_allocated_bytes
            .saturating_sub(tail_node.total_allocated_bytes);
        let skipped_files = head_node
            .total_file_count
            .saturating_sub(tail_node.total_file_count);
        let skipped_dirs = head_node
            .total_dir_count
            .saturating_sub(tail_node.total_dir_count)
            .saturating_sub(hops as u64);

        (
            tail_id,
            folded_segments,
            display_name,
            skipped_bytes,
            skipped_files,
            skipped_dirs,
        )
    }

    /// Build the treemap using a largest-bytes-first priority queue so giant siblings
    /// (e.g. `Library` and `dev`) all expand fairly instead of the first deep subtree
    /// starving later siblings of node budget.
    fn build_treemap_best_first(
        &self,
        root_id: u32,
        max_depth: usize,
        node_budget: usize,
    ) -> TreemapNodeView {
        #[derive(Clone, Eq, PartialEq)]
        struct ExpandTask {
            priority_bytes: u64,
            depth: usize,
            tree_idx: usize,
            head_id: u32,
            tail_id: u32,
            skipped_bytes: u64,
            skipped_files: u64,
            skipped_dirs: u64,
        }

        impl Ord for ExpandTask {
            fn cmp(&self, other: &Self) -> Ordering {
                self.priority_bytes
                    .cmp(&other.priority_bytes)
                    .then_with(|| other.depth.cmp(&self.depth))
                    .then_with(|| other.tree_idx.cmp(&self.tree_idx))
            }
        }

        impl PartialOrd for ExpandTask {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        let root_node = &self.nodes[root_id as usize];
        let root_view_path = self.node_path(root_id);
        let root_purpose = classify_path_purpose(Path::new(&root_view_path));
        let root_view = TreemapNodeView {
            key: format!("dir:{}", root_id),
            node_id: Some(root_id),
            name: root_node.name.clone(),
            folded_segments: Vec::new(),
            path: root_view_path,
            kind: TreeItemKind::Directory,
            allocated_bytes: root_node.total_allocated_bytes,
            file_count: root_node.total_file_count,
            dir_count: root_node.total_dir_count,
            mtime_secs: root_node.mtime_secs,
            complete: root_node.complete,
            aggregated: false,
            purpose: root_purpose,
            summary_kind: None,
            children: Vec::new(),
        };

        let mut arena: Vec<Option<TreemapNodeView>> = Vec::with_capacity(node_budget + 1);
        let mut child_indices: Vec<Vec<usize>> = Vec::with_capacity(node_budget + 1);
        arena.push(Some(root_view));
        child_indices.push(Vec::new());

        let mut heap: BinaryHeap<ExpandTask> = BinaryHeap::new();
        if max_depth > 0 && root_node.total_allocated_bytes > 0 {
            heap.push(ExpandTask {
                priority_bytes: root_node.total_allocated_bytes,
                depth: 0,
                tree_idx: 0,
                head_id: root_id,
                tail_id: root_id,
                skipped_bytes: 0,
                skipped_files: 0,
                skipped_dirs: 0,
            });
        }

        let mut remaining_budget = node_budget;

        #[derive(Clone, Copy)]
        enum Candidate {
            Dir(u32, u64),
            File(usize, u64),
        }

        while let Some(task) = heap.pop() {
            if remaining_budget == 0 || task.depth >= max_depth {
                break;
            }
            let head_node = &self.nodes[task.head_id as usize];
            let tail_node = &self.nodes[task.tail_id as usize];
            if head_node.total_allocated_bytes == 0 {
                continue;
            }

            let max_items = match task.depth {
                0 => 48,
                1 => 24,
                2 => 14,
                _ => 10,
            };
            let min_ratio = match task.depth {
                0 => 0.002,
                1 => 0.008,
                2 => 0.02,
                _ => 0.04,
            };
            let min_bytes = ((head_node.total_allocated_bytes as f64) * min_ratio) as u64;

            let mut candidates: Vec<Candidate> =
                Vec::with_capacity(tail_node.children.len() + tail_node.top_files.len());
            let mut top_files_sum = 0u64;
            for &cid in &tail_node.children {
                if let Some(c) = self.nodes.get(cid as usize) {
                    if c.alive && c.total_allocated_bytes > 0 {
                        candidates.push(Candidate::Dir(cid, c.total_allocated_bytes));
                    }
                }
            }
            for (idx, f) in tail_node.top_files.iter().enumerate() {
                if f.allocated_bytes > 0 {
                    top_files_sum = top_files_sum.saturating_add(f.allocated_bytes);
                    candidates.push(Candidate::File(idx, f.allocated_bytes));
                }
            }
            candidates.sort_unstable_by(|a, b| {
                let sa = match a {
                    Candidate::Dir(_, s) | Candidate::File(_, s) => *s,
                };
                let sb = match b {
                    Candidate::Dir(_, s) | Candidate::File(_, s) => *s,
                };
                sb.cmp(&sa)
            });

            let mut other_bytes = tail_node
                .self_allocated_bytes
                .saturating_sub(top_files_sum)
                .saturating_add(task.skipped_bytes);
            let mut other_files = (tail_node
                .direct_file_count
                .saturating_sub(tail_node.top_files.len() as u32)
                as u64)
                .saturating_add(task.skipped_files);
            let mut other_dirs = task.skipped_dirs;

            let parent_path = self.node_path(task.tail_id);
            let next_depth = task.depth + 1;
            let mut emitted_count = 0usize;

            for cand in candidates {
                let size = match cand {
                    Candidate::Dir(_, s) | Candidate::File(_, s) => s,
                };
                let keep = remaining_budget > 0
                    && emitted_count < max_items
                    && (size >= min_bytes || emitted_count < 4);
                if keep {
                    remaining_budget -= 1;
                    emitted_count += 1;

                    match cand {
                        Candidate::Dir(cid, _) => {
                            let (
                                child_tail_id,
                                folded_segments,
                                display_name,
                                skipped_bytes,
                                skipped_files,
                                skipped_dirs,
                            ) = self.resolve_folded_dir(cid, next_depth);
                            let child_head = &self.nodes[cid as usize];
                            let child_tail = &self.nodes[child_tail_id as usize];
                            let suppress_children = next_depth >= 1 && child_tail.aggregated;

                            let child_idx = arena.len();
                            let child_path = self.node_path(child_tail_id);
                            let child_purpose = classify_path_purpose(Path::new(&child_path));
                            arena.push(Some(TreemapNodeView {
                                key: format!("dir:{}", child_tail_id),
                                node_id: Some(child_tail_id),
                                name: display_name,
                                folded_segments,
                                path: child_path,
                                kind: TreeItemKind::Directory,
                                allocated_bytes: child_head.total_allocated_bytes,
                                file_count: child_tail.total_file_count,
                                dir_count: child_tail.total_dir_count,
                                mtime_secs: child_tail.mtime_secs,
                                complete: child_head.complete,
                                aggregated: suppress_children,
                                purpose: child_purpose,
                                summary_kind: None,
                                children: Vec::new(),
                            }));
                            child_indices.push(Vec::new());
                            child_indices[task.tree_idx].push(child_idx);

                            if !suppress_children && next_depth < max_depth {
                                heap.push(ExpandTask {
                                    priority_bytes: child_head.total_allocated_bytes,
                                    depth: next_depth,
                                    tree_idx: child_idx,
                                    head_id: cid,
                                    tail_id: child_tail_id,
                                    skipped_bytes,
                                    skipped_files,
                                    skipped_dirs,
                                });
                            }
                        }
                        Candidate::File(fidx, _) => {
                            let f = &tail_node.top_files[fidx];
                            let fpath = if parent_path == "/" {
                                format!("/{}", f.name)
                            } else {
                                format!("{}/{}", parent_path, f.name)
                            };
                            let child_idx = arena.len();
                            let fpurpose = classify_path_purpose(Path::new(&fpath));
                            arena.push(Some(TreemapNodeView {
                                key: format!("file:{}:{}", task.tail_id, f.name),
                                node_id: None,
                                name: f.name.clone(),
                                folded_segments: Vec::new(),
                                path: fpath,
                                kind: TreeItemKind::File,
                                allocated_bytes: f.allocated_bytes,
                                file_count: 1,
                                dir_count: 0,
                                mtime_secs: f.mtime_secs,
                                complete: true,
                                aggregated: false,
                                purpose: fpurpose,
                                summary_kind: None,
                                children: Vec::new(),
                            }));
                            child_indices.push(Vec::new());
                            child_indices[task.tree_idx].push(child_idx);
                        }
                    }
                } else {
                    match cand {
                        Candidate::Dir(cid, s) => {
                            let c = &self.nodes[cid as usize];
                            other_bytes = other_bytes.saturating_add(s);
                            other_files = other_files.saturating_add(c.total_file_count);
                            other_dirs = other_dirs.saturating_add(1 + c.total_dir_count);
                        }
                        Candidate::File(_, s) => {
                            other_bytes = other_bytes.saturating_add(s);
                            other_files = other_files.saturating_add(1);
                        }
                    }
                }
            }

            if other_bytes > 0
                && (other_bytes >= min_bytes || child_indices[task.tree_idx].is_empty())
            {
                remaining_budget = remaining_budget.saturating_sub(1);
                let (label, summary_kind) = if other_dirs > 0 {
                    if tail_node.name == ".git" {
                        (".git · 汇总".to_string(), SummaryKind::Git)
                    } else {
                        ("其余项目 · 汇总".to_string(), SummaryKind::OtherItems)
                    }
                } else {
                    ("零散文件 · 汇总".to_string(), SummaryKind::LooseFiles)
                };
                let summary_purpose = classify_path_purpose(Path::new(&parent_path));
                let child_idx = arena.len();
                arena.push(Some(TreemapNodeView {
                    key: format!("summary:{}", task.tail_id),
                    node_id: None,
                    name: label,
                    folded_segments: Vec::new(),
                    path: parent_path,
                    kind: TreeItemKind::Summary,
                    allocated_bytes: other_bytes,
                    file_count: other_files,
                    dir_count: other_dirs,
                    mtime_secs: tail_node.mtime_secs,
                    complete: head_node.complete,
                    aggregated: false,
                    purpose: summary_purpose,
                    summary_kind: Some(summary_kind),
                    children: Vec::new(),
                }));
                child_indices.push(Vec::new());
                child_indices[task.tree_idx].push(child_idx);
            }
        }

        // Assemble nested TreemapNodeView bottom-up (children always have higher indices than parents).
        for idx in (0..arena.len()).rev() {
            let children_list: Vec<TreemapNodeView> = child_indices[idx]
                .iter()
                .filter_map(|&cidx| arena[cidx].take())
                .collect();
            if let Some(ref mut node_view) = arena[idx] {
                node_view.children = children_list;
            }
        }

        arena[0].take().expect("root view must exist")
    }

    fn build_direct_rows(&self, id: u32) -> (Vec<DiskRowItem>, usize) {
        let node = &self.nodes[id as usize];
        let base_path = self.node_path(id);
        let denom = node.total_allocated_bytes.max(1) as f64;
        let mut rows = Vec::new();

        for &cid in &node.children {
            if let Some(c) = self.nodes.get(cid as usize) {
                if !c.alive {
                    continue;
                }
                let cpath = self.node_path(cid);
                let cpurpose = classify_path_purpose(Path::new(&cpath));
                rows.push(DiskRowItem {
                    key: format!("dir:{}", cid),
                    node_id: Some(cid),
                    name: c.name.clone(),
                    path: cpath,
                    kind: TreeItemKind::Directory,
                    allocated_bytes: c.total_allocated_bytes,
                    share_pct: (c.total_allocated_bytes as f64 / denom) * 100.0,
                    file_count: c.total_file_count,
                    dir_count: c.total_dir_count,
                    mtime_secs: c.mtime_secs,
                    complete: c.complete,
                    aggregated: c.aggregated,
                    purpose: cpurpose,
                    summary_kind: None,
                });
            }
        }
        for f in &node.top_files {
            let fpath = if base_path == "/" {
                format!("/{}", f.name)
            } else {
                format!("{}/{}", base_path, f.name)
            };
            let fpurpose = classify_path_purpose(Path::new(&fpath));
            rows.push(DiskRowItem {
                key: format!("file:{}:{}", id, f.name),
                node_id: None,
                name: f.name.clone(),
                path: fpath,
                kind: TreeItemKind::File,
                allocated_bytes: f.allocated_bytes,
                share_pct: (f.allocated_bytes as f64 / denom) * 100.0,
                file_count: 1,
                dir_count: 0,
                mtime_secs: f.mtime_secs,
                complete: true,
                aggregated: false,
                purpose: fpurpose,
                summary_kind: None,
            });
        }
        rows.sort_unstable_by_key(|a| Reverse(a.allocated_bytes));
        let total_direct_rows = rows.len();
        rows.truncate(200);
        (rows, total_direct_rows)
    }

    pub fn collect_largest_files(&self, root_id: u32, limit: usize) -> Vec<DiskRowItem> {
        if limit == 0 {
            return Vec::new();
        }
        let Some(root_node) = self.nodes.get(root_id as usize) else {
            return Vec::new();
        };
        if !root_node.alive || root_node.total_allocated_bytes == 0 {
            return Vec::new();
        }

        let denom = root_node.total_allocated_bytes.max(1) as f64;
        let mut stack = vec![root_id];
        let mut heap: BinaryHeap<Reverse<(u64, u32, usize)>> = BinaryHeap::with_capacity(limit + 1);
        let mut to_push: Vec<u32> = Vec::new();

        while let Some(id) = stack.pop() {
            let Some(node) = self.nodes.get(id as usize) else {
                continue;
            };
            if !node.alive {
                continue;
            }
            if heap.len() == limit {
                let min_bytes = heap.peek().map(|r| r.0 .0).unwrap_or(0);
                if node.total_allocated_bytes <= min_bytes {
                    continue;
                }
            }

            for (idx, f) in node.top_files.iter().enumerate() {
                if f.allocated_bytes == 0 {
                    continue;
                }
                if heap.len() < limit {
                    heap.push(Reverse((f.allocated_bytes, id, idx)));
                } else if let Some(&Reverse((min_bytes, _, _))) = heap.peek() {
                    if f.allocated_bytes > min_bytes {
                        heap.pop();
                        heap.push(Reverse((f.allocated_bytes, id, idx)));
                    }
                }
            }

            let heap_full = heap.len() == limit;
            let min_bytes = if heap_full {
                heap.peek().map(|r| r.0 .0).unwrap_or(0)
            } else {
                0
            };

            to_push.clear();
            for &cid in &node.children {
                let Some(child) = self.nodes.get(cid as usize) else {
                    continue;
                };
                if !child.alive {
                    continue;
                }
                if heap_full && child.total_allocated_bytes <= min_bytes {
                    break;
                }
                if child.total_allocated_bytes > 0 {
                    to_push.push(cid);
                }
            }
            for &cid in to_push.iter().rev() {
                stack.push(cid);
            }
        }

        let mut top: Vec<(u64, u32, usize)> = heap.into_iter().map(|Reverse(x)| x).collect();
        top.sort_unstable_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        let mut path_cache: HashMap<u32, String> = HashMap::new();
        top.into_iter()
            .map(|(_, pid, fidx)| {
                let ppath = path_cache
                    .entry(pid)
                    .or_insert_with(|| self.node_path(pid))
                    .clone();
                let f = &self.nodes[pid as usize].top_files[fidx];
                let full_path = if ppath == "/" {
                    format!("/{}", f.name)
                } else {
                    format!("{}/{}", ppath, f.name)
                };
                let purpose = classify_path_purpose(Path::new(&full_path));
                DiskRowItem {
                    key: format!("file:{}:{}", pid, f.name),
                    node_id: None,
                    name: f.name.clone(),
                    path: full_path,
                    kind: TreeItemKind::File,
                    allocated_bytes: f.allocated_bytes,
                    share_pct: (f.allocated_bytes as f64 / denom) * 100.0,
                    file_count: 1,
                    dir_count: 0,
                    mtime_secs: f.mtime_secs,
                    complete: true,
                    aggregated: false,
                    purpose,
                    summary_kind: None,
                }
            })
            .collect()
    }

    pub fn collect_deep_culprits(&self, root_id: u32, limit: usize) -> Vec<DeepCulprit> {
        if limit == 0 {
            return Vec::new();
        }
        let Some(root_node) = self.nodes.get(root_id as usize) else {
            return Vec::new();
        };
        if !root_node.alive || root_node.total_allocated_bytes == 0 {
            return Vec::new();
        }

        let denom = root_node.total_allocated_bytes.max(1) as f64;
        let root_path = self.node_path(root_id);

        #[derive(Clone, Copy, Eq, PartialEq)]
        enum CulpritQueueItem {
            ExpandDir {
                bytes: u64,
                id: u32,
                depth: usize,
            },
            EmitDir {
                bytes: u64,
                id: u32,
            },
            EmitFile {
                bytes: u64,
                parent_id: u32,
                file_idx: usize,
            },
        }

        impl CulpritQueueItem {
            #[inline]
            fn bytes(&self) -> u64 {
                match *self {
                    CulpritQueueItem::ExpandDir { bytes, .. }
                    | CulpritQueueItem::EmitDir { bytes, .. }
                    | CulpritQueueItem::EmitFile { bytes, .. } => bytes,
                }
            }

            /// At identical byte counts, `ExpandDir` must pop before `EmitDir` (so equal-byte
            /// descendants/files are pushed first), and `EmitDir` must pop before `EmitFile`
            /// (`kind_rank` 0 before 1).
            #[inline]
            fn stage_priority(&self) -> u8 {
                match *self {
                    CulpritQueueItem::ExpandDir { .. } => 2,
                    CulpritQueueItem::EmitDir { .. } => 1,
                    CulpritQueueItem::EmitFile { .. } => 0,
                }
            }

            #[inline]
            fn tie_key(&self) -> (u32, usize) {
                match *self {
                    CulpritQueueItem::ExpandDir { id, depth, .. } => (id, depth),
                    CulpritQueueItem::EmitDir { id, .. } => (id, 0),
                    CulpritQueueItem::EmitFile {
                        parent_id,
                        file_idx,
                        ..
                    } => (parent_id, file_idx),
                }
            }
        }

        impl Ord for CulpritQueueItem {
            fn cmp(&self, other: &Self) -> Ordering {
                self.bytes()
                    .cmp(&other.bytes())
                    .then_with(|| self.stage_priority().cmp(&other.stage_priority()))
                    .then_with(|| other.tie_key().cmp(&self.tie_key()))
            }
        }

        impl PartialOrd for CulpritQueueItem {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        let mut heap: BinaryHeap<CulpritQueueItem> = BinaryHeap::new();
        heap.push(CulpritQueueItem::ExpandDir {
            bytes: root_node.total_allocated_bytes,
            id: root_id,
            depth: 0,
        });

        let mut path_cache: HashMap<u32, String> = HashMap::new();
        let mut selected: Vec<DeepCulprit> = Vec::with_capacity(limit);
        let mut selected_dir_ids: FxHashSet<u32> = FxHashSet::default();

        while selected.len() < limit {
            let Some(item) = heap.pop() else {
                break;
            };
            match item {
                CulpritQueueItem::ExpandDir { id, depth, .. } => {
                    let Some(node) = self.nodes.get(id as usize) else {
                        continue;
                    };
                    if !node.alive || node.total_allocated_bytes == 0 {
                        continue;
                    }
                    if !selected_dir_ids.is_empty() {
                        let mut anc = Some(id);
                        let mut shadowed = false;
                        while let Some(a) = anc {
                            if selected_dir_ids.contains(&a) {
                                shadowed = true;
                                break;
                            }
                            if a == root_id {
                                break;
                            }
                            anc = self.nodes.get(a as usize).and_then(|n| n.parent);
                        }
                        if shadowed {
                            continue;
                        }
                    }

                    if depth >= 2 {
                        let has_dominant_child_dir = node.children.iter().any(|&cid| {
                            self.nodes
                                .get(cid as usize)
                                .filter(|c| c.alive)
                                .map(|c| {
                                    (c.total_allocated_bytes as f64)
                                        / (node.total_allocated_bytes as f64)
                                        >= 0.85
                                })
                                .unwrap_or(false)
                        });
                        if !has_dominant_child_dir {
                            heap.push(CulpritQueueItem::EmitDir {
                                bytes: node.total_allocated_bytes,
                                id,
                            });
                        }
                    }

                    if depth >= 1 {
                        for (idx, f) in node.top_files.iter().enumerate() {
                            if f.allocated_bytes > 0 {
                                heap.push(CulpritQueueItem::EmitFile {
                                    bytes: f.allocated_bytes,
                                    parent_id: id,
                                    file_idx: idx,
                                });
                            }
                        }
                    }

                    for &cid in &node.children {
                        if let Some(c) = self.nodes.get(cid as usize) {
                            if c.alive && c.total_allocated_bytes > 0 {
                                heap.push(CulpritQueueItem::ExpandDir {
                                    bytes: c.total_allocated_bytes,
                                    id: cid,
                                    depth: depth + 1,
                                });
                            }
                        }
                    }
                }
                CulpritQueueItem::EmitDir { id, bytes } => {
                    let full_path = path_cache
                        .entry(id)
                        .or_insert_with(|| self.node_path(id))
                        .clone();
                    if selected.iter().any(|s| paths_overlap(&s.path, &full_path)) {
                        continue;
                    }
                    let node = &self.nodes[id as usize];
                    let relative_path = strip_relative_path(&root_path, &full_path);
                    let purpose = classify_path_purpose(Path::new(&full_path));
                    selected_dir_ids.insert(id);
                    selected.push(DeepCulprit {
                        key: format!("dir:{}", id),
                        node_id: Some(id),
                        parent_node_id: node.parent.unwrap_or(root_id),
                        name: node.name.clone(),
                        relative_path,
                        path: full_path,
                        kind: TreeItemKind::Directory,
                        allocated_bytes: bytes,
                        share_pct: (bytes as f64 / denom) * 100.0,
                        file_count: node.total_file_count,
                        purpose,
                    });
                }
                CulpritQueueItem::EmitFile {
                    parent_id,
                    file_idx,
                    bytes,
                } => {
                    let parent_path = path_cache
                        .entry(parent_id)
                        .or_insert_with(|| self.node_path(parent_id))
                        .clone();
                    let f = &self.nodes[parent_id as usize].top_files[file_idx];
                    let full_path = if parent_path == "/" {
                        format!("/{}", f.name)
                    } else {
                        format!("{}/{}", parent_path, f.name)
                    };
                    if selected.iter().any(|s| paths_overlap(&s.path, &full_path)) {
                        continue;
                    }
                    let relative_path = strip_relative_path(&root_path, &full_path);
                    let purpose = classify_path_purpose(Path::new(&full_path));
                    selected.push(DeepCulprit {
                        key: format!("file:{}:{}", parent_id, f.name),
                        node_id: None,
                        parent_node_id: parent_id,
                        name: f.name.clone(),
                        relative_path,
                        path: full_path,
                        kind: TreeItemKind::File,
                        allocated_bytes: bytes,
                        share_pct: (bytes as f64 / denom) * 100.0,
                        file_count: 1,
                        purpose,
                    });
                }
            }
        }

        selected
    }

    pub fn search_nodes(&self, query: &str, limit: usize) -> Vec<SearchResult> {
        self.search_nodes_by_size(query, limit, None, None)
    }

    /// Intersect inclusive CLI bounds with any comparisons in the query.
    pub fn search_nodes_by_size(
        &self,
        query: &str,
        limit: usize,
        min_bytes: Option<u64>,
        max_bytes: Option<u64>,
    ) -> Vec<SearchResult> {
        if limit == 0 {
            return Vec::new();
        }
        let Some(filter) =
            crate::search::SearchQuery::parse_with_bounds(query, min_bytes, max_bytes)
        else {
            return Vec::new();
        };
        let tokens = &filter.tokens;
        let Some(root_node) = self.nodes.first() else {
            return Vec::new();
        };
        if !root_node.alive || root_node.total_allocated_bytes < filter.min_bytes {
            return Vec::new();
        }

        let max_results = limit.min(200);

        struct WorstFirstSearchResult(SearchResult);

        impl PartialEq for WorstFirstSearchResult {
            fn eq(&self, other: &Self) -> bool {
                self.0.allocated_bytes == other.0.allocated_bytes && self.0.path == other.0.path
            }
        }
        impl Eq for WorstFirstSearchResult {}

        impl Ord for WorstFirstSearchResult {
            fn cmp(&self, other: &Self) -> Ordering {
                // Worst item sits at the top of the max-heap:
                // smaller allocated_bytes is worse; on tie, lexicographically larger path is worse.
                other
                    .0
                    .allocated_bytes
                    .cmp(&self.0.allocated_bytes)
                    .then_with(|| self.0.path.cmp(&other.0.path))
            }
        }

        impl PartialOrd for WorstFirstSearchResult {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        #[inline]
        fn would_enter_heap(
            heap: &BinaryHeap<WorstFirstSearchResult>,
            max_results: usize,
            bytes: u64,
            path: &str,
        ) -> bool {
            if heap.len() < max_results {
                return true;
            }
            if let Some(worst) = heap.peek() {
                bytes > worst.0.allocated_bytes
                    || (bytes == worst.0.allocated_bytes && path < worst.0.path.as_str())
            } else {
                true
            }
        }

        #[inline]
        fn push_bounded(
            heap: &mut BinaryHeap<WorstFirstSearchResult>,
            max_results: usize,
            item: SearchResult,
        ) {
            if heap.len() < max_results {
                heap.push(WorstFirstSearchResult(item));
            } else if let Some(worst) = heap.peek() {
                if item.allocated_bytes > worst.0.allocated_bytes
                    || (item.allocated_bytes == worst.0.allocated_bytes && item.path < worst.0.path)
                {
                    heap.pop();
                    heap.push(WorstFirstSearchResult(item));
                }
            }
        }

        #[inline]
        fn push_lowercase(buf: &mut String, s: &str) {
            if s.is_ascii() {
                buf.reserve(s.len());
                for b in s.bytes() {
                    buf.push(b.to_ascii_lowercase() as char);
                }
            } else {
                buf.push_str(&s.to_lowercase());
            }
        }

        let visit_node = |id: u32,
                          node: &DirNode,
                          path_buf: &mut String,
                          lower_buf: &mut String,
                          heap: &mut BinaryHeap<WorstFirstSearchResult>| {
            if filter.directories
                && filter.matches_size(node.total_allocated_bytes)
                && would_enter_heap(heap, max_results, node.total_allocated_bytes, path_buf)
                && tokens.iter().all(|tok| lower_buf.contains(tok.as_str()))
            {
                push_bounded(
                    heap,
                    max_results,
                    SearchResult {
                        key: format!("dir:{}", id),
                        node_id: Some(id),
                        parent_node_id: node.parent.unwrap_or(0),
                        name: node.name.clone(),
                        path: path_buf.clone(),
                        kind: TreeItemKind::Directory,
                        allocated_bytes: node.total_allocated_bytes,
                        complete: node.complete,
                    },
                );
            }

            if !filter.files {
                return;
            }
            let base_path_len = path_buf.len();
            let base_lower_len = lower_buf.len();
            let is_root_slash = path_buf == "/";

            for f in &node.top_files {
                if !filter.matches_size(f.allocated_bytes) {
                    continue;
                }
                if heap.len() == max_results {
                    if let Some(worst) = heap.peek() {
                        if f.allocated_bytes < worst.0.allocated_bytes {
                            continue;
                        }
                    }
                }
                if !is_root_slash {
                    path_buf.push('/');
                    lower_buf.push('/');
                }
                path_buf.push_str(&f.name);
                if !tokens.is_empty() {
                    push_lowercase(lower_buf, &f.name);
                }

                if would_enter_heap(heap, max_results, f.allocated_bytes, path_buf)
                    && tokens.iter().all(|tok| lower_buf.contains(tok.as_str()))
                {
                    push_bounded(
                        heap,
                        max_results,
                        SearchResult {
                            key: format!("file:{}:{}", id, f.name),
                            node_id: None,
                            parent_node_id: id,
                            name: f.name.clone(),
                            path: path_buf.clone(),
                            kind: TreeItemKind::File,
                            allocated_bytes: f.allocated_bytes,
                            complete: true,
                        },
                    );
                }

                path_buf.truncate(base_path_len);
                lower_buf.truncate(base_lower_len);
            }
        };

        let root_trimmed = self.root_path.trim_end_matches('/');
        let mut path_buf = if root_trimmed.is_empty() {
            "/".to_string()
        } else {
            root_trimmed.to_string()
        };
        let mut lower_buf = path_buf.to_lowercase();
        let mut heap: BinaryHeap<WorstFirstSearchResult> =
            BinaryHeap::with_capacity(max_results + 1);

        struct SearchFrame {
            id: u32,
            next_child: usize,
            saved_path_len: usize,
            saved_lower_len: usize,
        }

        visit_node(0, root_node, &mut path_buf, &mut lower_buf, &mut heap);
        let mut stack: Vec<SearchFrame> = vec![SearchFrame {
            id: 0,
            next_child: 0,
            saved_path_len: 0,
            saved_lower_len: 0,
        }];

        while let Some(frame) = stack.last_mut() {
            let node = &self.nodes[frame.id as usize];
            if frame.next_child >= node.children.len() {
                let finished = stack.pop().unwrap();
                if !stack.is_empty() {
                    path_buf.truncate(finished.saved_path_len);
                    lower_buf.truncate(finished.saved_lower_len);
                }
                continue;
            }

            let cid = node.children[frame.next_child];
            frame.next_child += 1;

            let Some(child) = self.nodes.get(cid as usize) else {
                continue;
            };
            if !child.alive {
                continue;
            }
            // A lower bound can prune sorted siblings. An upper bound cannot:
            // an oversized directory may still contain smaller matches.
            if child.total_allocated_bytes < filter.min_bytes {
                frame.next_child = node.children.len();
                continue;
            }
            if heap.len() == max_results {
                if let Some(worst) = heap.peek() {
                    if child.total_allocated_bytes < worst.0.allocated_bytes {
                        // `node.children` is sorted descending by `total_allocated_bytes`.
                        frame.next_child = node.children.len();
                        continue;
                    }
                }
            }

            let saved_path_len = path_buf.len();
            let saved_lower_len = lower_buf.len();
            if path_buf != "/" {
                path_buf.push('/');
                lower_buf.push('/');
            }
            path_buf.push_str(&child.name);
            if !tokens.is_empty() {
                push_lowercase(&mut lower_buf, &child.name);
            }

            visit_node(cid, child, &mut path_buf, &mut lower_buf, &mut heap);

            if !child.children.is_empty() {
                stack.push(SearchFrame {
                    id: cid,
                    next_child: 0,
                    saved_path_len,
                    saved_lower_len,
                });
            } else {
                path_buf.truncate(saved_path_len);
                lower_buf.truncate(saved_lower_len);
            }
        }

        let mut results: Vec<SearchResult> = heap.into_iter().map(|w| w.0).collect();
        results.sort_unstable_by(|a, b| {
            b.allocated_bytes
                .cmp(&a.allocated_bytes)
                .then_with(|| a.path.cmp(&b.path))
        });
        results
    }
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
