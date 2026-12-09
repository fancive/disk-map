use crate::model::ScanSnapshot;
use crate::volume::measure_volume;
use serde::Serialize;
use std::path::Path;

const MIB: u64 = 1024 * 1024;
const RANKING_LIMIT: usize = 1000;

#[derive(Debug, Serialize)]
pub struct AuditCompatPayload {
    pub schema_version: u32,
    pub kind: String,
    pub engine: String,
    pub scan_mode: String,
    pub duration_ms: u64,
    pub fsevent_id: u64,
    pub measured_at_unix: i64,
    pub status: String,
    pub filesystems: Vec<CompatFilesystem>,
    pub coverage: Vec<CompatCoverage>,
    pub root_children: Vec<CompatDirRow>,
    pub large_directories: Vec<CompatDirRow>,
    pub large_files: Vec<CompatFileRow>,
    pub counts: CompatCounts,
    pub errors: Vec<crate::model::AccessError>,
    pub mutation_performed: bool,
}

#[derive(Debug, Serialize)]
pub struct CompatFilesystem {
    pub path: String,
    pub device: u64,
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

#[derive(Debug, Serialize)]
pub struct CompatCoverage {
    pub path: String,
    pub allocated_bytes: u64,
    pub depth: usize,
    pub complete: bool,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct CompatDirRow {
    pub path: String,
    pub allocated_bytes: u64,
    pub depth: usize,
    pub complete: bool,
}

#[derive(Debug, Serialize)]
pub struct CompatFileRow {
    pub path: String,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct CompatCounts {
    pub directories: u64,
    pub regular_files: u64,
    pub coverage_errors: usize,
    pub hardlink_aliases: u64,
    pub skipped_other_volumes: u64,
    pub skipped_symlinks: u64,
}

/// Export snapshot in a schema compatible with `/disk-cleanup-scanner`'s `disk_audit.py` JSON.
pub fn export_disk_audit_compat(
    snapshot: &ScanSnapshot,
    max_depth: usize,
    dir_threshold_mib: u64,
    file_threshold_mib: u64,
) -> AuditCompatPayload {
    let root = &snapshot.nodes[0];
    let vol = measure_volume(
        Path::new(&snapshot.root_path),
        root.total_allocated_bytes,
        !snapshot.errors.is_empty(),
    );
    let dir_thresh = dir_threshold_mib.saturating_mul(MIB);
    let file_thresh = file_threshold_mib.saturating_mul(MIB);

    let mut root_children = Vec::new();
    for &cid in &root.children {
        if let Some(c) = snapshot.nodes.get(cid as usize) {
            if c.alive {
                root_children.push(CompatDirRow {
                    path: snapshot.node_path(cid),
                    allocated_bytes: c.total_allocated_bytes,
                    depth: 1,
                    complete: c.complete,
                });
            }
        }
    }

    let mut large_dirs = Vec::new();
    let mut large_files = Vec::new();

    let mut stack: Vec<(u32, usize)> = vec![(0, 0)];
    while let Some((id, depth)) = stack.pop() {
        let Some(node) = snapshot.nodes.get(id as usize) else {
            continue;
        };
        if !node.alive {
            continue;
        }
        let dir_path = snapshot.node_path(id);
        if depth > 1 && depth <= max_depth && node.total_allocated_bytes >= dir_thresh {
            large_dirs.push(CompatDirRow {
                path: dir_path.clone(),
                allocated_bytes: node.total_allocated_bytes,
                depth,
                complete: node.complete,
            });
        }
        for f in &node.top_files {
            if f.allocated_bytes >= file_thresh {
                let fpath = if dir_path == "/" {
                    format!("/{}", f.name)
                } else {
                    format!("{}/{}", dir_path, f.name)
                };
                large_files.push(CompatFileRow {
                    path: fpath,
                    allocated_bytes: f.allocated_bytes,
                    logical_bytes: f.logical_bytes,
                });
            }
        }
        for &cid in &node.children {
            stack.push((cid, depth + 1));
        }
    }

    large_dirs.sort_unstable_by_key(|a| std::cmp::Reverse(a.allocated_bytes));
    large_dirs.truncate(RANKING_LIMIT);
    large_files.sort_unstable_by_key(|a| std::cmp::Reverse(a.allocated_bytes));
    large_files.truncate(RANKING_LIMIT);

    let complete = snapshot.errors.is_empty() && root.complete;

    AuditCompatPayload {
        schema_version: 1,
        kind: "disk-cleanup-audit".to_string(),
        engine: "disk-map-core-rust".to_string(),
        scan_mode: format!("{:?}", snapshot.last_mode).to_lowercase(),
        duration_ms: snapshot.last_duration_ms,
        fsevent_id: snapshot.fsevent_id,
        measured_at_unix: snapshot.scanned_at_unix,
        status: if complete {
            "complete".to_string()
        } else {
            "partial".to_string()
        },
        filesystems: vec![CompatFilesystem {
            path: snapshot.root_path.clone(),
            device: snapshot.root_dev,
            total: vol.total_bytes,
            used: vol.total_bytes.saturating_sub(vol.available_bytes),
            free: vol.available_bytes,
        }],
        coverage: vec![CompatCoverage {
            path: snapshot.root_path.clone(),
            allocated_bytes: root.total_allocated_bytes,
            depth: 0,
            complete: root.complete,
            status: if root.complete {
                "complete".to_string()
            } else {
                "partial".to_string()
            },
        }],
        root_children,
        large_directories: large_dirs,
        large_files,
        counts: CompatCounts {
            directories: root.total_dir_count + 1,
            regular_files: root.total_file_count,
            coverage_errors: snapshot.errors.len(),
            hardlink_aliases: snapshot.hardlink_dedup_count,
            skipped_other_volumes: snapshot.skipped_other_volumes,
            skipped_symlinks: snapshot.skipped_symlinks,
        },
        errors: snapshot.errors.clone(),
        mutation_performed: false,
    }
}
