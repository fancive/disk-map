pub mod actions;
pub mod compat;
pub mod export;
pub mod fsevents;
pub mod history;
pub mod incremental;
pub mod insights;
pub mod macos_scan;
pub mod model;
pub mod policy;
pub mod snapshot;
pub mod volume;

pub use actions::{
    inspect_trash_target, is_path_within_root, measure_trash_bytes, move_to_trash,
    open_full_disk_access_settings, open_in_terminal, open_trash_in_finder, quick_look,
    reveal_in_finder, ActiveHandle, TrashPreflight,
};
pub use compat::export_disk_audit_compat;
pub use export::render_offline_html;
pub use history::{
    compute_snapshot_diff, list_history_baselines, load_history_baseline,
    maybe_record_history_baseline, pin_history_baseline, DiffEntry, HistoryBaseline,
    HistoryBaselineMeta, HistoryDirRecord, MovedDirEntry, SnapshotDiff,
};
pub use incremental::{
    apply_path_removed, expand_node_subtree, refresh_subtree, run_full_scan,
    run_full_scan_with_live, run_incremental_scan, run_incremental_scan_with_live,
    MAX_FULL_AGE_SECS,
};
pub use insights::{collect_cleanup_insights, CleanupInsights, InsightGroup, InsightItem};
pub use macos_scan::{
    build_live_view_payload, fast_sum_subtree, scan_full, scan_full_with_live, FastSubtreeSummary,
    LiveScanPreview, LiveTopEntry, ScanOptions, ShardedInodeSet,
};
pub use model::{
    classify_file_category_bytes, AccessError, ApfsContainerLedger, ApfsLocalSnapshot,
    ApfsVolumeEntry, BreadcrumbItem, CategoryBucket, DeepCulprit, DirNode, DiskRowItem,
    ExcludedEntry, FileCategory, FileCategoryStat, FileEntry, MountedVolume, PhysicalLedger,
    ScanMode, ScanProgress, ScanSnapshot, SearchResult, SummaryKind, TreeItemKind, TreemapNodeView,
    ViewPayload, VolumeSummary,
};
pub use policy::{
    canonical_data_path, classify_path_purpose, default_cloud_exclusions,
    is_known_small_file_component, should_aggregate_dir, PathPurpose, DENSE_SMALL_MIN_FILES,
    DENSE_SMALL_RATIO, SMALL_FILE_BYTES,
};
pub use snapshot::{default_cache_dir, load_snapshot, save_snapshot, snapshot_file_for_root};
pub use volume::{
    estimate_purgeable_bytes, list_mounted_volumes, measure_volume, measure_volume_and_ledger,
    measure_volume_with_ledger, probe_physical_ledger,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    use tempfile::TempDir;

    fn write_bytes(path: &std::path::Path, size: usize) {
        let mut f = File::create(path).unwrap();
        let buf = vec![0xABu8; size];
        f.write_all(&buf).unwrap();
        f.sync_all().unwrap();
    }

    #[test]
    fn full_scan_matches_allocated_sizes_and_dedups_hardlinks_and_skips_symlinks() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        let dir_a = root.join("alpha");
        let dir_b = root.join("beta");
        let nested = dir_a.join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let f1 = dir_a.join("f1.bin");
        let f2 = nested.join("f2.bin");
        let f3 = dir_b.join("f3.bin");
        write_bytes(&f1, 64 * 1024);
        write_bytes(&f2, 128 * 1024);
        write_bytes(&f3, 32 * 1024);

        // Hardlink to f2 inside dir_b: must only be counted once!
        let hl = dir_b.join("f2_hardlink.bin");
        fs::hard_link(&f2, &hl).unwrap();

        // Symlink to dir_a inside dir_b: must NOT be followed!
        symlink(&dir_a, dir_b.join("loop_link")).unwrap();

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let expected_f1 = fs::symlink_metadata(&f1).unwrap().blocks() * 512;
        let expected_f2 = fs::symlink_metadata(&f2).unwrap().blocks() * 512;
        let expected_f3 = fs::symlink_metadata(&f3).unwrap().blocks() * 512;
        let expected_total = expected_f1 + expected_f2 + expected_f3;

        assert_eq!(snap.nodes[0].total_allocated_bytes, expected_total);
        assert_eq!(snap.skipped_symlinks, 1);
        assert_eq!(snap.hardlink_dedup_count, 1);
        assert!(snap.errors.is_empty());

        // Snapshot round-trip persistence check.
        let cache = TempDir::new().unwrap();
        save_snapshot(cache.path(), &snap).unwrap();
        let loaded = load_snapshot(cache.path(), root).expect("snapshot should reload");
        assert_eq!(
            loaded.nodes[0].total_allocated_bytes,
            snap.nodes[0].total_allocated_bytes
        );
        assert_eq!(loaded.nodes.len(), snap.nodes.len());
    }

    #[test]
    fn handles_unreadable_directory_gracefully() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let ok_dir = root.join("readable");
        let locked = root.join("locked");
        fs::create_dir_all(&ok_dir).unwrap();
        fs::create_dir_all(&locked).unwrap();
        write_bytes(&ok_dir.join("data.bin"), 16 * 1024);
        write_bytes(&locked.join("secret.bin"), 16 * 1024);

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        // Restore perms so TempDir cleanup succeeds.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(!snap.errors.is_empty());
        assert!(!snap.nodes[0].complete);
        assert!(snap.nodes[0].total_allocated_bytes >= 16 * 1024);
    }

    #[test]
    fn incremental_and_subtree_refresh_detect_added_and_deleted_files() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let sub = root.join("work");
        fs::create_dir_all(&sub).unwrap();
        let f1 = sub.join("a.bin");
        write_bytes(&f1, 32 * 1024);

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let initial_bytes = snap.nodes[0].total_allocated_bytes;
        assert!(initial_bytes >= 32 * 1024);

        // Add a brand new file and a new nested folder with a file.
        let added_dir = sub.join("new_sub");
        fs::create_dir_all(&added_dir).unwrap();
        let f2 = added_dir.join("big.bin");
        write_bytes(&f2, 256 * 1024);
        let f2_alloc = fs::symlink_metadata(&f2).unwrap().blocks() * 512;

        // Small sleep so macOS FSEvents daemon flushes the event into history.
        std::thread::sleep(std::time::Duration::from_millis(250));
        run_incremental_scan(&mut snap, &ScanOptions::default(), |_| {}).unwrap();
        assert_eq!(
            snap.nodes[0].total_allocated_bytes,
            initial_bytes + f2_alloc
        );

        // Delete the added folder and test targeted subtree refresh.
        fs::remove_dir_all(&added_dir).unwrap();
        refresh_subtree(&mut snap, &sub).unwrap();
        assert_eq!(snap.nodes[0].total_allocated_bytes, initial_bytes);
    }

    #[test]
    fn view_payload_builds_treemap_and_compat_audit() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("big_dir/inner")).unwrap();
        fs::create_dir_all(root.join("small_dir")).unwrap();
        write_bytes(&root.join("big_dir/inner/asset.bin"), 200 * 1024);
        write_bytes(&root.join("small_dir/note.bin"), 16 * 1024);

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);
        let view = snap.build_view(0, 3, vol);
        assert_eq!(view.current_node_id, 0);
        assert!(!view.tree.children.is_empty());
        assert_eq!(view.tree.children[0].name, "big_dir / inner");
        assert_eq!(
            view.tree.children[0].folded_segments,
            vec!["big_dir", "inner"]
        );

        let compat = export_disk_audit_compat(&snap, 6, 0, 0);
        assert_eq!(compat.kind, "disk-cleanup-audit");
        assert!(!compat.root_children.is_empty());
    }

    fn max_tree_depth(node: &TreemapNodeView) -> usize {
        if node.children.is_empty() {
            0
        } else {
            1 + node.children.iter().map(max_tree_depth).max().unwrap_or(0)
        }
    }

    #[test]
    fn single_dominant_chain_folds_with_exact_byte_conservation() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let chain_tail = root.join("a/b/c/d");
        fs::create_dir_all(&chain_tail).unwrap();
        fs::create_dir_all(root.join("other")).unwrap();

        // Dominant tail gets 512 KB total, small skipped file along chain gets 16 KB (~3%).
        write_bytes(&chain_tail.join("x.bin"), 256 * 1024);
        write_bytes(&chain_tail.join("y.bin"), 256 * 1024);
        write_bytes(&root.join("a/tiny.bin"), 16 * 1024);
        write_bytes(&root.join("other/z.bin"), 128 * 1024);

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let snap_root = std::path::Path::new(&snap.root_path);
        let a_id = snap
            .find_node_by_path(&snap_root.join("a").to_string_lossy())
            .unwrap();
        let d_id = snap
            .find_node_by_path(&snap_root.join("a/b/c/d").to_string_lossy())
            .unwrap();

        let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);
        let view = snap.build_view(0, 0, vol);

        // Root itself never folds.
        assert!(view.tree.folded_segments.is_empty());

        let folded = &view.tree.children[0];
        assert_eq!(folded.name, "a / b / c / d");
        assert_eq!(folded.folded_segments, vec!["a", "b", "c", "d"]);
        assert_eq!(folded.node_id, Some(d_id));
        assert_eq!(folded.path, snap.node_path(d_id));
        assert_eq!(
            folded.allocated_bytes,
            snap.nodes[a_id as usize].total_allocated_bytes
        );

        // Exact byte conservation: children of the folded node (including summary for skipped bytes)
        // must sum to head_node.total_allocated_bytes.
        let children_sum: u64 = folded.children.iter().map(|c| c.allocated_bytes).sum();
        assert_eq!(children_sum, folded.allocated_bytes);
        assert!(folded
            .children
            .iter()
            .any(|c| matches!(c.kind, TreeItemKind::Summary)));
    }

    #[test]
    fn auto_depth_expands_beyond_three_levels_on_deep_nested_tree() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        // Balanced 50/50 split at each level so no directory folds (>= 92%) and auto-depth expands > 3 levels.
        fs::create_dir_all(root.join("l1_a/l2_a/l3_a/l4_a/l5_a")).unwrap();
        fs::create_dir_all(root.join("l1_a/l2_a/l3_a/l4_a/l5_b")).unwrap();
        fs::create_dir_all(root.join("l1_a/l2_a/l3_a/l4_b")).unwrap();
        fs::create_dir_all(root.join("l1_a/l2_a/l3_b")).unwrap();
        fs::create_dir_all(root.join("l1_a/l2_b")).unwrap();
        fs::create_dir_all(root.join("l1_b")).unwrap();

        write_bytes(&root.join("l1_a/l2_a/l3_a/l4_a/l5_a/leaf1.bin"), 16 * 1024);
        write_bytes(&root.join("l1_a/l2_a/l3_a/l4_a/l5_b/leaf2.bin"), 16 * 1024);
        write_bytes(&root.join("l1_a/l2_a/l3_a/l4_b/pad4.bin"), 32 * 1024);
        write_bytes(&root.join("l1_a/l2_a/l3_b/pad3.bin"), 64 * 1024);
        write_bytes(&root.join("l1_a/l2_b/pad2.bin"), 128 * 1024);
        write_bytes(&root.join("l1_b/pad1.bin"), 256 * 1024);

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);

        let auto_view = snap.build_view(0, 0, vol.clone());
        let auto_depth = max_tree_depth(&auto_view.tree);
        assert!(
            auto_depth > 3,
            "expected auto depth mode to expand beyond 3 levels, got {}",
            auto_depth
        );

        let clamped_view = snap.build_view(0, 2, vol);
        assert_eq!(max_tree_depth(&clamped_view.tree), 2);
    }

    #[test]
    fn collect_deep_culprits_skips_passthrough_ancestors_and_deduplicates_overlap() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        fs::create_dir_all(root.join("Library/Developer/Xcode/DerivedData/AppA")).unwrap();
        fs::create_dir_all(root.join("Library/Developer/Xcode/DerivedData/AppB")).unwrap();
        fs::create_dir_all(root.join("Library/Caches/Homebrew")).unwrap();
        fs::create_dir_all(root.join("Downloads")).unwrap();

        write_bytes(
            &root.join("Library/Developer/Xcode/DerivedData/AppA/build.bin"),
            200 * 1024,
        );
        write_bytes(
            &root.join("Library/Developer/Xcode/DerivedData/AppB/build.bin"),
            180 * 1024,
        );
        write_bytes(&root.join("Library/Caches/Homebrew/pkg.tar"), 150 * 1024);
        write_bytes(&root.join("Downloads/installer.dmg"), 250 * 1024);

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let snap_root = std::path::Path::new(&snap.root_path);
        let library_id = snap
            .find_node_by_path(&snap_root.join("Library").to_string_lossy())
            .unwrap();
        let downloads_id = snap
            .find_node_by_path(&snap_root.join("Downloads").to_string_lossy())
            .unwrap();

        let culprits = snap.collect_deep_culprits(0, 6);
        let names: Vec<&str> = culprits.iter().map(|c| c.name.as_str()).collect();

        // Pass-through ancestors skipped; descendants of DerivedData deduplicated.
        assert!(!names.contains(&"Developer"));
        assert!(!names.contains(&"Xcode"));
        assert!(!names.contains(&"Caches"));
        assert!(!names.contains(&"AppA"));
        assert!(!names.contains(&"AppB"));

        assert_eq!(names, vec!["DerivedData", "installer.dmg", "Homebrew"]);
        assert_eq!(
            culprits[0].relative_path,
            "Library/Developer/Xcode/DerivedData"
        );
        assert!(matches!(culprits[0].kind, TreeItemKind::Directory));

        assert_eq!(culprits[1].relative_path, "Downloads/installer.dmg");
        assert!(matches!(culprits[1].kind, TreeItemKind::File));
        assert_eq!(culprits[1].node_id, None);
        assert_eq!(culprits[1].parent_node_id, downloads_id);

        assert_eq!(culprits[2].relative_path, "Library/Caches/Homebrew");

        // Relative paths strip against the queried root_id.
        let lib_culprits = snap.collect_deep_culprits(library_id, 6);
        assert_eq!(lib_culprits[0].name, "DerivedData");
        assert_eq!(lib_culprits[0].relative_path, "Developer/Xcode/DerivedData");
    }

    #[test]
    fn search_nodes_matches_dirs_and_files_multi_token_sorted_and_skips_dead() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        fs::create_dir_all(root.join("Library/Caches/Xcode")).unwrap();
        fs::create_dir_all(root.join("Projects/xcode-demo")).unwrap();
        fs::create_dir_all(root.join("Obsolete/XcodeDead")).unwrap();

        write_bytes(&root.join("Library/Caches/Xcode/index.bin"), 256 * 1024);
        write_bytes(&root.join("Projects/xcode-demo/archive.bin"), 64 * 1024);
        write_bytes(&root.join("Obsolete/XcodeDead/ghost.bin"), 512 * 1024);

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let snap_root = std::path::PathBuf::from(&snap.root_path);
        let cache_xcode_id = snap
            .find_node_by_path(&snap_root.join("Library/Caches/Xcode").to_string_lossy())
            .unwrap();
        let caches_id = snap
            .find_node_by_path(&snap_root.join("Library/Caches").to_string_lossy())
            .unwrap();
        let dead_id = snap
            .find_node_by_path(&snap_root.join("Obsolete/XcodeDead").to_string_lossy())
            .unwrap();

        // Mark one matching subtree dead; neither the dir nor its file should appear in search.
        snap.mark_subtree_dead(dead_id);

        // Empty/whitespace query returns empty.
        assert!(snap.search_nodes("   ", 50).is_empty());

        // Single token case-insensitive search matches both dirs and files, sorted by allocated_bytes desc.
        let hits = snap.search_nodes("xcode", 50);
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|h| !h.path.contains("XcodeDead")));
        assert!(hits
            .windows(2)
            .all(|w| w[0].allocated_bytes >= w[1].allocated_bytes));
        assert!(hits.iter().any(
            |h| matches!(h.kind, TreeItemKind::Directory) && h.node_id == Some(cache_xcode_id)
        ));
        assert!(hits.iter().any(|h| {
            matches!(h.kind, TreeItemKind::File)
                && h.node_id.is_none()
                && h.parent_node_id == cache_xcode_id
                && h.key == format!("file:{}:index.bin", cache_xcode_id)
        }));

        // A larger ancestor must not hide descendants in the requested range.
        let smallest = hits.last().unwrap().allocated_bytes;
        assert!(hits[0].allocated_bytes > smallest);
        for query in ["xcode", "/", "archive"] {
            let reference = snap.search_nodes(query, 200);
            for (min, max) in [
                (None, Some(smallest)),
                (Some(smallest), Some(smallest)),
                (Some(smallest + 1), None),
            ] {
                for limit in [0, 1, 20] {
                    let expected: Vec<_> = reference
                        .iter()
                        .filter(|hit| {
                            (min.unwrap_or(0)..=max.unwrap_or(u64::MAX))
                                .contains(&hit.allocated_bytes)
                        })
                        .take(limit)
                        .map(|hit| hit.key.clone())
                        .collect();
                    let actual: Vec<_> = snap
                        .search_nodes_by_size(
                            if query == "/" { "" } else { query },
                            limit,
                            min,
                            max,
                        )
                        .into_iter()
                        .map(|hit| hit.key)
                        .collect();
                    assert_eq!(actual, expected);
                }
            }
        }
        assert!(snap
            .search_nodes_by_size("", 1, Some(10), Some(1))
            .is_empty());

        // Multi-token path substring matching narrows to Library/Caches/Xcode and its file.
        let multi = snap.search_nodes("caches index", 50);
        assert_eq!(multi.len(), 1);
        assert!(matches!(multi[0].kind, TreeItemKind::File));
        assert_eq!(multi[0].name, "index.bin");
        assert_eq!(multi[0].node_id, None);
        assert_eq!(multi[0].parent_node_id, cache_xcode_id);
        assert_eq!(multi[0].key, format!("file:{}:index.bin", cache_xcode_id));

        // Verify directory metadata fields on a directory hit.
        let dir_hits = snap.search_nodes("library xcode", 50);
        let dir_hit = dir_hits
            .iter()
            .find(|h| matches!(h.kind, TreeItemKind::Directory))
            .expect("expected directory hit");
        assert_eq!(dir_hit.node_id, Some(cache_xcode_id));
        assert_eq!(dir_hit.parent_node_id, caches_id);
        assert_eq!(dir_hit.key, format!("dir:{}", cache_xcode_id));
        assert!(dir_hit.complete);
    }

    #[test]
    fn scan_full_with_preset_cancel_exits_cleanly_and_marks_cancelled() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;

        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("a/b/c")).unwrap();
        write_bytes(&root.join("a/b/c/data.bin"), 64 * 1024);

        let opts = ScanOptions {
            threads: 4,
            cancel: Some(Arc::new(AtomicBool::new(true))),
            ..ScanOptions::default()
        };
        let snap = macos_scan::scan_full(root, &opts, 0, |_| {}).unwrap();
        assert!(snap.cancelled);
        assert!(!snap.nodes[0].complete);

        let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);
        let view = snap.build_view(0, 3, vol);
        assert!(view.cancelled);
        assert!(!view.current_complete);
    }

    #[test]
    fn small_file_dirs_aggregate_and_expand_on_demand() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        fs::create_dir_all(root.join(".git/objects/pack")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();

        write_bytes(&root.join(".git/objects/pack/pack.bin"), 128 * 1024);
        write_bytes(&root.join("node_modules/pkg/index.js"), 128 * 1024);
        write_bytes(&root.join("src/app.bin"), 128 * 1024);

        let full_opts = ScanOptions {
            summarize_small: false,
            ..ScanOptions::default()
        };
        let snap_full = run_full_scan(root, &full_opts, |_| {}).unwrap();

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let snap_root = std::path::PathBuf::from(&snap.root_path);
        let git_id = snap
            .find_node_by_path(&snap_root.join(".git").to_string_lossy())
            .unwrap();
        let nm_id = snap
            .find_node_by_path(&snap_root.join("node_modules").to_string_lossy())
            .unwrap();
        let src_id = snap
            .find_node_by_path(&snap_root.join("src").to_string_lossy())
            .unwrap();

        assert!(snap.nodes[git_id as usize].aggregated);
        assert!(snap.nodes[git_id as usize].fast_summarized);
        assert!(snap.nodes[git_id as usize].children.is_empty());
        assert!(snap.nodes[nm_id as usize].aggregated);
        assert!(snap.nodes[nm_id as usize].fast_summarized);
        assert!(snap.nodes[nm_id as usize].children.is_empty());
        assert!(!snap.nodes[src_id as usize].aggregated);
        assert!(!snap.nodes[src_id as usize].fast_summarized);
        assert!(!snap.nodes[0].aggregated);
        assert!(!snap.nodes[0].fast_summarized);

        // Byte-for-byte parity with summarize_small: false across bytes, file count, and dir count.
        assert_eq!(
            snap.nodes[0].total_allocated_bytes,
            snap_full.nodes[0].total_allocated_bytes
        );
        assert_eq!(
            snap.nodes[0].total_file_count,
            snap_full.nodes[0].total_file_count
        );
        assert_eq!(
            snap.nodes[0].total_dir_count,
            snap_full.nodes[0].total_dir_count
        );

        let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);
        let view = snap.build_view(0, 0, vol.clone());

        let git_tile = view
            .tree
            .children
            .iter()
            .find(|c| c.node_id == Some(git_id))
            .expect(".git tile should exist");
        assert!(git_tile.aggregated);
        assert!(git_tile.children.is_empty());

        let nm_tile = view
            .tree
            .children
            .iter()
            .find(|c| c.node_id == Some(nm_id))
            .expect("node_modules tile should exist");
        assert!(nm_tile.aggregated);
        assert!(nm_tile.children.is_empty());

        // On-demand expand clears fast_summarized & aggregated, populates real child DirNodes,
        // and preserves exact allocated_bytes, file count, and dir count.
        assert!(expand_node_subtree(&mut snap, git_id).unwrap());
        assert!(!snap.nodes[git_id as usize].aggregated);
        assert!(!snap.nodes[git_id as usize].fast_summarized);
        assert!(!snap.nodes[git_id as usize].children.is_empty());
        assert!(snap
            .find_node_by_path(&snap_root.join(".git/objects/pack").to_string_lossy())
            .is_some());
        assert_eq!(
            snap.nodes[0].total_allocated_bytes,
            snap_full.nodes[0].total_allocated_bytes
        );
        assert_eq!(
            snap.nodes[0].total_file_count,
            snap_full.nodes[0].total_file_count
        );
        assert_eq!(
            snap.nodes[0].total_dir_count,
            snap_full.nodes[0].total_dir_count
        );

        let expanded_view = snap.build_view(0, 0, vol.clone());
        let git_expanded = expanded_view
            .tree
            .children
            .iter()
            .find(|c| {
                c.node_id == Some(git_id)
                    || c.folded_segments.first().map(|s| s.as_str()) == Some(".git")
            })
            .expect(".git expanded tile should exist");
        assert!(!git_expanded.aggregated);
        assert!(!git_expanded.children.is_empty());

        // Expanding node_modules also populates its real children when drilling in.
        assert!(expand_node_subtree(&mut snap, nm_id).unwrap());
        assert!(!snap.nodes[nm_id as usize].fast_summarized);
        let drilled_nm = snap.build_view(nm_id, 0, vol);
        assert!(!drilled_nm.tree.children.is_empty());
        assert!(snap
            .find_node_by_path(&snap_root.join("node_modules/pkg").to_string_lossy())
            .is_some());
    }

    #[test]
    fn seven_day_staleness_triggers_full_rescan() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("work")).unwrap();
        write_bytes(&root.join("work/data.bin"), 32 * 1024);

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        assert!(snap.full_verified_at_unix > 1);

        // Simulate a snapshot older than 7 days.
        snap.full_verified_at_unix = 1;
        snap.last_mode = ScanMode::Incremental;

        run_incremental_scan(&mut snap, &ScanOptions::default(), |_| {}).unwrap();
        assert_eq!(snap.last_mode, ScanMode::Full);
        assert!(snap.full_verified_at_unix > 1);

        // Option mismatch should also force a full rescan.
        snap.last_mode = ScanMode::Incremental;
        let opts_cloud = ScanOptions {
            include_cloud: true,
            ..ScanOptions::default()
        };
        run_incremental_scan(&mut snap, &opts_cloud, |_| {}).unwrap();
        assert_eq!(snap.last_mode, ScanMode::Full);
        assert!(snap.include_cloud);
    }

    #[test]
    fn measure_volume_and_ledger_returns_valid_summary_and_macos_ledger() {
        let tmp = TempDir::new().unwrap();
        let (summary, ledger) = measure_volume_and_ledger(tmp.path(), 64 * 1024, false);
        assert!(summary.total_bytes > 0);
        assert!(summary.scanned_bytes <= summary.total_bytes);

        #[cfg(target_os = "macos")]
        {
            let ledger = ledger.expect("macOS should probe APFS physical ledger");
            assert_eq!(ledger.physical_device, "disk0");
            assert!(ledger.physical_bytes > 0);
            assert!(!ledger.containers.is_empty());
            if ledger.same_data_volume {
                let sum = summary.scanned_bytes
                    + summary.unlocated_bytes
                    + summary.system_and_other_bytes
                    + summary.system_reserved_bytes
                    + summary.available_bytes;
                assert_eq!(sum, summary.total_bytes);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = ledger;
        }
    }

    #[test]
    fn classify_path_purpose_detects_cache_build_app_and_models() {
        use std::path::Path;

        // ModelWeights (including priority over RebuildableCache for ~/.cache/huggingface)
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/Downloads/qwen2.5-7b.gguf")),
            PathPurpose::ModelWeights
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/models/llama.safetensors")),
            PathPurpose::ModelWeights
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/.cache/huggingface/hub/models--foo")),
            PathPurpose::ModelWeights
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/ollama/blobs")),
            PathPurpose::ModelWeights
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/train/checkpoints/step-1000")),
            PathPurpose::ModelWeights
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/ai/weights/model.bin")),
            PathPurpose::ModelWeights
        );

        // RebuildableCache
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/Library/Caches/Homebrew")),
            PathPurpose::RebuildableCache
        );
        assert_eq!(
            classify_path_purpose(Path::new(
                "/Users/alice/Library/Developer/Xcode/DerivedData"
            )),
            PathPurpose::RebuildableCache
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/.cargo/registry/cache")),
            PathPurpose::RebuildableCache
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/.bun/install/cache")),
            PathPurpose::RebuildableCache
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/project/__pycache__")),
            PathPurpose::RebuildableCache
        );

        // BuildOutput
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/dev/disk-map/target/release")),
            PathPurpose::BuildOutput
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/web/node_modules")),
            PathPurpose::BuildOutput
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/web/.next/static")),
            PathPurpose::BuildOutput
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/ios/Pods/Alamofire")),
            PathPurpose::BuildOutput
        );

        // AppData
        assert_eq!(
            classify_path_purpose(Path::new(
                "/Users/alice/Library/Containers/com.apple.Safari"
            )),
            PathPurpose::AppData
        );
        assert_eq!(
            classify_path_purpose(Path::new(
                "/Users/alice/Library/Group Containers/group.com.example"
            )),
            PathPurpose::AppData
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/Library/Application Support/Slack")),
            PathPurpose::AppData
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/Library/Mail/V10")),
            PathPurpose::AppData
        );
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/Library/Messages/Attachments")),
            PathPurpose::AppData
        );

        // General
        assert_eq!(
            classify_path_purpose(Path::new("/Users/alice/Pictures/vacation.jpg")),
            PathPurpose::General
        );
    }

    #[test]
    fn inspect_trash_target_detects_hardlinks_and_open_handle() {
        let tmp = TempDir::new().unwrap();
        let target_dir = tmp.path().join("target_cache");
        fs::create_dir_all(&target_dir).unwrap();

        let f1 = target_dir.join("active.bin");
        let f2 = target_dir.join("active_hardlink.bin");
        write_bytes(&f1, 64 * 1024);
        fs::hard_link(&f1, &f2).unwrap();

        // Keep a real open File handle inside the inspected directory.
        let _open_handle = File::open(&f1).unwrap();

        let preflight = inspect_trash_target(&target_dir).unwrap();
        assert!(preflight.is_dir);
        assert_eq!(preflight.name, "target_cache");
        assert_eq!(preflight.file_count, 2);
        assert!(preflight.allocated_bytes > 0);
        assert!(preflight.logical_bytes >= 64 * 1024);
        assert!(
            preflight.hardlinked_files >= 1,
            "expected hardlinked_files >= 1, got {}",
            preflight.hardlinked_files
        );

        if preflight.lsof_checked {
            let current_pid = std::process::id().to_string();
            assert!(
                preflight
                    .active_handles
                    .iter()
                    .any(|h| h.pid == current_pid),
                "expected active_handles to include current PID {}, got {:?}",
                current_pid,
                preflight.active_handles
            );
        }

        drop(_open_handle);
    }

    #[test]
    fn render_offline_html_escapes_script_tags_and_embeds_view() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let sub_dir = root.join("sample_dir");
        fs::create_dir_all(&sub_dir).unwrap();
        write_bytes(&sub_dir.join("payload.bin"), 64 * 1024);

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);
        let mut view = snap.build_view(0, 3, vol);

        // Inject a malicious directory name containing `</script><img src=x>` into both
        // the tree node and header fields to verify script JSON escaping and HTML escaping.
        let malicious_name = "</script><img src=x>";
        view.current_name = malicious_name.to_string();
        if let Some(first) = view.tree.children.first_mut() {
            first.name = malicious_name.to_string();
            first.path = format!("{}/{}", view.root_path, malicious_name);
        }

        let html_zh = render_offline_html(&view, "zh-CN");
        assert!(html_zh.starts_with("<!DOCTYPE html>"));
        assert!(html_zh.contains("</html>"));
        assert!(html_zh.contains("lang=\"zh-CN\""));
        assert!(html_zh.contains("离线只读快照"));
        assert!(
            !html_zh.contains("</script><img"),
            "raw </script><img tag must never appear in exported HTML"
        );
        assert!(
            html_zh.contains("\\u003c/script\\u003e\\u003cimg src=x\\u003e"),
            "expected escaped directory name in embedded JSON"
        );
        assert!(
            html_zh.contains("&lt;/script&gt;&lt;img src=x&gt;"),
            "expected HTML-escaped title/header text"
        );

        let html_en = render_offline_html(&view, "en");
        assert!(html_en.contains("lang=\"en\""));
        assert!(html_en.contains("Offline snapshot (read-only)"));
        assert!(!html_en.contains("</script><img"));
    }

    #[test]
    fn best_first_budget_expands_all_large_siblings_without_starvation() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        // First giant sibling (`library`) has many nested subdirs that would starve a depth-first budget.
        for i in 0..12 {
            for j in 0..8 {
                let d = root.join(format!("library/sub_{:02}/leaf_{:02}", i, j));
                fs::create_dir_all(&d).unwrap();
                write_bytes(&d.join("chunk.bin"), 16 * 1024);
            }
        }
        // Second giant sibling (`dev`) has two large repos.
        fs::create_dir_all(root.join("dev/repo_a")).unwrap();
        fs::create_dir_all(root.join("dev/repo_b")).unwrap();
        write_bytes(&root.join("dev/repo_a/bundle.bin"), 512 * 1024);
        write_bytes(&root.join("dev/repo_b/bundle.bin"), 512 * 1024);

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);
        let view = snap.build_view(0, 0, vol);

        let lib_tile = view
            .tree
            .children
            .iter()
            .find(|c| c.name == "library")
            .expect("library should appear");
        let dev_tile = view
            .tree
            .children
            .iter()
            .find(|c| c.name == "dev")
            .expect("dev should appear");
        assert!(!lib_tile.children.is_empty(), "library should expand");
        assert!(
            !dev_tile.children.is_empty(),
            "dev must not be starved of node budget by library"
        );
    }

    #[test]
    fn live_scan_preview_emits_and_matches_known_components() {
        for comp in [
            "pnpm",
            ".pnpm",
            ".venv",
            "venv",
            "target",
            "vendor",
            "Pods",
            "DerivedData",
            ".next",
            ".nuxt",
            ".turbo",
            ".git",
            "node_modules",
        ] {
            assert!(
                is_known_small_file_component(comp),
                "expected '{}' to be recognized as a known small-file component",
                comp
            );
        }
        assert!(!is_known_small_file_component("src"));
        assert!(!is_known_small_file_component("Downloads"));

        let preview = LiveScanPreview {
            root_path: "/Users/alice".to_string(),
            root_name: "alice".to_string(),
            root_self_bytes: 256 * 1024,
            total_allocated_bytes: 1_756 * 1024,
            total_dirs: 42,
            total_files: 350,
            error_count: 1,
            elapsed_ms: 520,
            children: vec![
                LiveTopEntry {
                    node_id: 1,
                    name: "Projects".to_string(),
                    path: "/Users/alice/Projects".to_string(),
                    allocated_bytes: 400 * 1024,
                    file_count: 100,
                    dir_count: 10,
                    aggregated: false,
                },
                LiveTopEntry {
                    node_id: 2,
                    name: "Library".to_string(),
                    path: "/Users/alice/Library".to_string(),
                    allocated_bytes: 1_000 * 1024,
                    file_count: 200,
                    dir_count: 25,
                    aggregated: false,
                },
                LiveTopEntry {
                    node_id: 3,
                    name: "node_modules".to_string(),
                    path: "/Users/alice/node_modules".to_string(),
                    allocated_bytes: 100 * 1024,
                    file_count: 45,
                    dir_count: 6,
                    aggregated: true,
                },
            ],
            root_top_files: vec![FileEntry {
                name: "archive.tar".to_string(),
                allocated_bytes: 200 * 1024,
                logical_bytes: 200 * 1024,
                mtime_secs: 1_700_000_000,
            }],
        };

        let vol = VolumeSummary {
            volume_mount: "/".to_string(),
            total_bytes: 500_000_000_000,
            scanned_bytes: preview.total_allocated_bytes,
            unlocated_bytes: 100_000_000_000,
            system_and_other_bytes: 50_000_000_000,
            system_reserved_bytes: 10_000_000_000,
            available_bytes: 339_000_000_000,
            purgeable_bytes: 0,
            scanned_overcount_bytes: 0,
        };

        let view = build_live_view_payload(&preview, vol, None, false, true);
        assert_eq!(view.current_node_id, 0);
        assert_eq!(view.root_path, "/Users/alice");
        assert_eq!(view.current_allocated_bytes, 1_756 * 1024);
        assert_eq!(view.tree.allocated_bytes, 1_756 * 1024);
        assert!(!view.current_complete);
        assert!(!view.tree.complete);
        assert_eq!(view.last_mode, ScanMode::Full);
        assert_eq!(view.last_duration_ms, 520);
        assert_eq!(view.error_count, 1);
        assert_eq!(view.total_dirs, 42);
        assert_eq!(view.total_files, 350);
        assert!(!view.tree.children.is_empty());

        // Non-summary children must be sorted descending by allocated_bytes.
        let non_summary: Vec<&TreemapNodeView> = view
            .tree
            .children
            .iter()
            .filter(|c| !matches!(c.kind, TreeItemKind::Summary))
            .collect();
        assert_eq!(non_summary.len(), 4);
        assert_eq!(non_summary[0].name, "Library");
        assert_eq!(non_summary[1].name, "Projects");
        assert_eq!(non_summary[2].name, "archive.tar");
        assert_eq!(non_summary[3].name, "node_modules");
        assert!(non_summary[3].aggregated);
        assert!(non_summary
            .windows(2)
            .all(|w| w[0].allocated_bytes >= w[1].allocated_bytes));

        // Loose root bytes (256 KB - 200 KB = 56 KB) should be rolled up into a Summary node,
        // conserving the exact total_allocated_bytes across all children.
        let summary = view
            .tree
            .children
            .iter()
            .find(|c| matches!(c.kind, TreeItemKind::Summary))
            .expect("loose root files should be rolled up into summary tile");
        assert_eq!(summary.allocated_bytes, 56 * 1024);
        let children_sum: u64 = view.tree.children.iter().map(|c| c.allocated_bytes).sum();
        assert_eq!(children_sum, view.current_allocated_bytes);
    }

    #[test]
    fn refresh_subtree_does_not_advance_global_fsevent_id() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let dir_a = root.join("alpha");
        let dir_b = root.join("beta");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        write_bytes(&dir_a.join("a1.bin"), 32 * 1024);
        write_bytes(&dir_b.join("b1.bin"), 32 * 1024);

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let pinned_cursor = 42u64;
        snap.fsevent_id = pinned_cursor;

        // Modify dir_a and refresh only dir_a; global fsevent_id MUST NOT advance.
        let extra = dir_a.join("a2.bin");
        write_bytes(&extra, 64 * 1024);
        let extra_alloc = fs::symlink_metadata(&extra).unwrap().blocks() * 512;
        let before_total = snap.nodes[0].total_allocated_bytes;

        refresh_subtree(&mut snap, &dir_a).unwrap();
        assert_eq!(snap.fsevent_id, pinned_cursor);
        assert_eq!(snap.last_mode, ScanMode::SubtreeRefresh);
        assert_eq!(
            snap.nodes[0].total_allocated_bytes,
            before_total + extra_alloc
        );

        // Replace dir_b with a symlink pointing to dir_a -> must detach dir_b cleanly without following symlink.
        let b_alloc = fs::symlink_metadata(dir_b.join("b1.bin")).unwrap().blocks() * 512;
        fs::remove_dir_all(&dir_b).unwrap();
        symlink(&dir_a, &dir_b).unwrap();

        let snap_root = std::path::PathBuf::from(&snap.root_path);
        let b_id = snap
            .find_node_by_path(&snap_root.join("beta").to_string_lossy())
            .unwrap();
        refresh_subtree(&mut snap, &dir_b).unwrap();
        assert_eq!(snap.fsevent_id, pinned_cursor);
        assert!(!snap.nodes[b_id as usize].alive);
        assert_eq!(
            snap.nodes[0].total_allocated_bytes,
            before_total + extra_alloc - b_alloc
        );
    }

    #[test]
    fn incremental_preserves_permission_errors_and_handles_ancestor_recursive() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        use std::time::Instant;

        // Verify firmlink path alignment in both directions.
        assert_eq!(
            incremental::align_path_to_root("/System/Volumes/Data/Users/alice/foo", "/Users/alice"),
            "/Users/alice/foo"
        );
        assert_eq!(
            incremental::align_path_to_root("/System/Volumes/Data", "/Users/alice"),
            "/"
        );
        assert_eq!(
            incremental::align_path_to_root("/Users/alice/foo", "/System/Volumes/Data/Users/alice"),
            "/System/Volumes/Data/Users/alice/foo"
        );
        assert_eq!(
            incremental::align_path_to_root("/Users", "/System/Volumes/Data/Users/alice"),
            "/System/Volumes/Data/Users"
        );
        assert_eq!(
            incremental::align_path_to_root("/System", "/System/Volumes/Data/Users/alice"),
            "/System"
        );
        assert_eq!(
            incremental::align_path_to_root("/System/Volumes", "/System/Volumes/Data/Users/alice"),
            "/System/Volumes"
        );

        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let readable = root.join("readable");
        let locked = root.join("locked");
        let locked_inner = locked.join("inner");
        let other = root.join("other");
        fs::create_dir_all(&readable).unwrap();
        fs::create_dir_all(&locked_inner).unwrap();
        fs::create_dir_all(&other).unwrap();
        write_bytes(&readable.join("r.bin"), 16 * 1024);
        write_bytes(&locked_inner.join("s.bin"), 16 * 1024);
        write_bytes(&other.join("o.bin"), 16 * 1024);

        // Lock `locked` so scanning records an EACCES error.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        struct RestorePerms(std::path::PathBuf);
        impl Drop for RestorePerms {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }
        let _guard = RestorePerms(locked.clone());

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let snap_root = std::path::PathBuf::from(&snap.root_path);
        let locked_path = snap_root.join("locked").to_string_lossy().into_owned();
        let readable_path = snap_root.join("readable").to_string_lossy().into_owned();
        let locked_id = snap.find_node_by_path(&locked_path).unwrap();
        assert!(
            snap.errors.iter().any(|e| e.path == locked_path),
            "initial scan should record EACCES for locked dir"
        );

        // Also inject an error on `locked/inner` where `symlink_metadata` itself returns EACCES.
        let locked_inner_path = snap_root
            .join("locked/inner")
            .to_string_lossy()
            .into_owned();
        snap.errors.push(AccessError {
            path: locked_inner_path.clone(),
            reason: "permission_denied".to_string(),
            detail: "EACCES".to_string(),
        });

        // Incremental update touching only `readable` MUST preserve both EACCES errors and keep `locked` alive.
        let delta = fsevents::IncrementalDelta {
            latest_event_id: snap.fsevent_id + 10,
            needs_full_rescan: false,
            reason: None,
            dirty_paths: vec![fsevents::DirtyPath {
                path: readable_path.clone(),
                recursive: false,
            }],
        };
        incremental::apply_incremental_delta_with_live(
            &mut snap,
            delta,
            &ScanOptions::default(),
            Instant::now(),
            |_| {},
            |_| {},
        )
        .unwrap();
        assert!(snap.nodes[locked_id as usize].alive);
        assert!(
            snap.errors.iter().any(|e| e.path == locked_path),
            "incremental update must preserve locked dir error"
        );
        assert!(
            snap.errors.iter().any(|e| e.path == locked_inner_path),
            "incremental update must preserve EACCES error when symlink_metadata returns PermissionDenied"
        );

        // Cancellation mid-incremental MUST NOT advance fsevent_id and must mark snapshot.cancelled.
        let cursor_before_cancel = snap.fsevent_id;
        let cancel_opts = ScanOptions {
            cancel: Some(Arc::new(AtomicBool::new(true))),
            ..ScanOptions::default()
        };
        let cancel_delta = fsevents::IncrementalDelta {
            latest_event_id: cursor_before_cancel + 500,
            needs_full_rescan: false,
            reason: None,
            dirty_paths: vec![fsevents::DirtyPath {
                path: readable_path,
                recursive: false,
            }],
        };
        incremental::apply_incremental_delta_with_live(
            &mut snap,
            cancel_delta,
            &cancel_opts,
            Instant::now(),
            |_| {},
            |_| {},
        )
        .unwrap();
        assert!(snap.cancelled);
        assert_eq!(snap.fsevent_id, cursor_before_cancel);

        // Clear cancelled flag and test ancestor recursive invalidation (dirty recursive on `/`).
        snap.cancelled = false;
        let extra = other.join("after_drop.bin");
        write_bytes(&extra, 64 * 1024);
        let extra_alloc = fs::symlink_metadata(&extra).unwrap().blocks() * 512;
        let before_rescan = snap.nodes[0].total_allocated_bytes;

        let root_drop_delta = fsevents::IncrementalDelta {
            latest_event_id: snap.fsevent_id + 1000,
            needs_full_rescan: false,
            reason: None,
            dirty_paths: vec![fsevents::DirtyPath {
                path: "/".to_string(),
                recursive: true,
            }],
        };
        incremental::apply_incremental_delta_with_live(
            &mut snap,
            root_drop_delta,
            &ScanOptions::default(),
            Instant::now(),
            |_| {},
            |_| {},
        )
        .unwrap();
        assert_eq!(snap.last_mode, ScanMode::Full);
        assert_eq!(
            snap.nodes[0].total_allocated_bytes,
            before_rescan + extra_alloc
        );
    }

    #[test]
    fn incremental_skips_excluded_dirty_paths_without_rescanning_parent() {
        use rustc_hash::FxHashMap;
        use std::path::{Path, PathBuf};

        let mut exclusions: FxHashMap<PathBuf, &'static str> = FxHashMap::default();
        exclusions.insert(
            PathBuf::from("/Users/alice/Library/Caches/disk-map"),
            "self_cache",
        );
        exclusions.insert(PathBuf::from("/Users/alice/Desktop"), "cloud_sync");

        // Direct and nested paths under exclusions (including Data-volume firmlink prefix) must match.
        assert!(incremental::is_under_exclusions(
            Path::new("/Users/alice/Library/Caches/disk-map"),
            &exclusions
        ));
        assert!(incremental::is_under_exclusions(
            Path::new("/Users/alice/Library/Caches/disk-map/snap-abc.bin.tmp"),
            &exclusions
        ));
        assert!(incremental::is_under_exclusions(
            Path::new("/System/Volumes/Data/Users/alice/Desktop/project/file.txt"),
            &exclusions
        ));

        // Sibling paths or unrelated names must NOT be excluded.
        assert!(!incremental::is_under_exclusions(
            Path::new("/Users/alice/Library/Caches/Homebrew"),
            &exclusions
        ));
        assert!(!incremental::is_under_exclusions(
            Path::new("/Users/alice/Desktop2/file.txt"),
            &exclusions
        ));

        // `filter_dirty_paths` strips excluded dirty paths BEFORE the main loop so they never
        // fall back to `find_nearest_existing_ancestor` and rescan `~/Library/Caches` or `~`.
        let aligned = vec![
            fsevents::DirtyPath {
                path: "/Users/alice/Library/Caches/disk-map/snap-0001.bin".to_string(),
                recursive: false,
            },
            fsevents::DirtyPath {
                path: "/Users/alice/Desktop/notes/todo.md".to_string(),
                recursive: false,
            },
            fsevents::DirtyPath {
                path: "/Users/alice/Downloads/archive".to_string(),
                recursive: false,
            },
            fsevents::DirtyPath {
                path: "/Users/bob/Downloads".to_string(),
                recursive: false,
            },
        ];
        let filtered = incremental::filter_dirty_paths(aligned, "/Users/alice", &exclusions);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].path, "/Users/alice/Downloads/archive");
    }

    #[test]
    fn validate_trash_target_blocks_data_volume_firmlinks_and_home_library() {
        use std::path::Path;

        let fake_home = "/Users/alice";
        let blocked_paths = [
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
            // Firmlink bypasses
            "/System/Volumes/Data/Users",
            "/System/Volumes/Data/Applications",
            "/System/Volumes/Data/Library",
            "/System/Volumes/Data/private",
            "/System/Volumes/Data/private/etc",
            "/System/Volumes/Data/private/var",
            "/System/Volumes/Data/usr",
            // Protected home paths (direct and via Data volume firmlink)
            "/Users/alice",
            "/Users/alice/Library",
            "/Users/alice/.Trash",
            "/Users/alice/.ssh",
            "/Users/alice/.gnupg",
            "/System/Volumes/Data/Users/alice",
            "/System/Volumes/Data/Users/alice/Library",
            "/System/Volumes/Data/Users/alice/.Trash",
            "/System/Volumes/Data/Users/alice/.ssh",
            "/System/Volumes/Data/Users/alice/.gnupg",
        ];
        for p in blocked_paths {
            assert!(
                actions::is_protected_system_or_home_path(Path::new(p), Some(fake_home)),
                "expected '{}' to be blocked by trash guard",
                p
            );
        }

        // Subpaths under ~/Library or /Applications remain allowed.
        let allowed_paths = [
            "/Users/alice/Library/Caches/Homebrew",
            "/System/Volumes/Data/Users/alice/Library/Caches/Homebrew",
            "/Users/alice/Downloads/installer.dmg",
            "/Users/alice/.ssh/old_known_hosts.bak",
        ];
        for p in allowed_paths {
            assert!(
                !actions::is_protected_system_or_home_path(Path::new(p), Some(fake_home)),
                "expected subpath '{}' to be allowed by trash guard",
                p
            );
        }

        // Real filesystem checks via validate_trash_target.
        assert!(actions::validate_trash_target(Path::new("/")).is_err());
        assert!(actions::validate_trash_target(Path::new("/etc")).is_err());
        assert!(actions::validate_trash_target(Path::new("/var")).is_err());
        if Path::new("/System/Volumes/Data/Users").exists() {
            assert!(
                actions::validate_trash_target(Path::new("/System/Volumes/Data/Users")).is_err()
            );
        }
        if let Ok(home) = std::env::var("HOME") {
            let home_lib = std::path::PathBuf::from(&home).join("Library");
            if home_lib.exists() {
                assert!(actions::validate_trash_target(&home_lib).is_err());
            }
        }

        let tmp = TempDir::new().unwrap();
        let deletable = tmp.path().join("safe_file.bin");
        write_bytes(&deletable, 4096);
        assert!(actions::validate_trash_target(&deletable).is_ok());

        // Verify `is_path_within_root` with normal paths, firmlinks, and traversal attempts.
        assert!(is_path_within_root(
            Path::new("/Users/alice/Downloads/a.dmg"),
            Path::new("/Users/alice")
        ));
        assert!(is_path_within_root(
            Path::new("/System/Volumes/Data/Users/alice/Downloads/a.dmg"),
            Path::new("/Users/alice")
        ));
        assert!(is_path_within_root(
            Path::new("/Users/alice/Downloads/a.dmg"),
            Path::new("/System/Volumes/Data/Users/alice")
        ));
        assert!(is_path_within_root(
            Path::new("/Users/alice/Downloads/a.dmg"),
            Path::new("/System/Volumes/Data")
        ));
        assert!(!is_path_within_root(
            Path::new("/Users/alice2/Downloads/a.dmg"),
            Path::new("/Users/alice")
        ));
        assert!(!is_path_within_root(
            Path::new("/Users/alice/../bob/secret.txt"),
            Path::new("/Users/alice")
        ));
    }

    #[test]
    fn save_snapshot_atomic_unique_tmp_and_roundtrip() {
        use std::collections::hash_map::DefaultHasher;
        use std::ffi::CString;
        use std::hash::{Hash, Hasher};
        use std::os::unix::ffi::OsStrExt;

        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("dir")).unwrap();
        write_bytes(&root.join("dir/data.bin"), 32 * 1024);

        let snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let cache = TempDir::new().unwrap();

        // Deterministic FNV-1a path stability.
        let p1 = snapshot_file_for_root(cache.path(), root);
        let p2 = snapshot_file_for_root(cache.path(), root);
        assert_eq!(p1, p2);

        // Create one stale (> 1h old) .tmp file and one fresh .tmp file in cache_dir.
        let stale_tmp = cache.path().join("snap-orphaned-old.tmp");
        let fresh_tmp = cache.path().join("snap-recent.tmp");
        write_bytes(&stale_tmp, 64);
        write_bytes(&fresh_tmp, 64);

        // Backdate stale_tmp mtime by 2 hours using libc::utimes.
        let two_hours_ago = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as libc::time_t)
            - 7200;
        let tv = [
            libc::timeval {
                tv_sec: two_hours_ago,
                tv_usec: 0,
            },
            libc::timeval {
                tv_sec: two_hours_ago,
                tv_usec: 0,
            },
        ];
        let c_stale = CString::new(stale_tmp.as_os_str().as_bytes()).unwrap();
        unsafe {
            assert_eq!(libc::utimes(c_stale.as_ptr(), tv.as_ptr()), 0);
        }

        // Save snapshot -> atomic write, cleans up stale .tmp, leaves fresh .tmp intact, no own .tmp left.
        let saved = save_snapshot(cache.path(), &snap).unwrap();
        assert_eq!(saved, p1);
        assert!(
            !stale_tmp.exists(),
            "stale .tmp older than 1h should be cleaned up"
        );
        assert!(fresh_tmp.exists(), "fresh .tmp should not be removed");
        let leftover_own_tmps: Vec<_> = fs::read_dir(cache.path())
            .unwrap()
            .flatten()
            .filter(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.ends_with(".tmp") && name != "snap-recent.tmp"
            })
            .collect();
        assert!(
            leftover_own_tmps.is_empty(),
            "no leftover save_snapshot tmp files should remain: {:?}",
            leftover_own_tmps
        );

        let loaded = load_snapshot(cache.path(), root).expect("FNV-1a snapshot should reload");
        assert_eq!(
            loaded.nodes[0].total_allocated_bytes,
            snap.nodes[0].total_allocated_bytes
        );

        // Legacy DefaultHasher fallback when new FNV-1a file does not exist yet.
        let canonical = fs::canonicalize(root).unwrap();
        let mut legacy_hasher = DefaultHasher::new();
        canonical.to_string_lossy().hash(&mut legacy_hasher);
        let legacy_path = cache
            .path()
            .join(format!("snap-{:016x}.bin", legacy_hasher.finish()));
        fs::rename(&saved, &legacy_path).unwrap();
        assert!(!saved.exists());
        let loaded_legacy =
            load_snapshot(cache.path(), root).expect("legacy DefaultHasher fallback should load");
        assert_eq!(
            loaded_legacy.nodes[0].total_allocated_bytes,
            snap.nodes[0].total_allocated_bytes
        );
    }

    #[test]
    fn pruned_queries_match_naive_reference_on_synthetic_tree() {
        use std::collections::HashMap;

        fn mk_node(
            id: u32,
            parent: Option<u32>,
            name: &str,
            self_bytes: u64,
            top_files: Vec<(&str, u64)>,
        ) -> DirNode {
            let direct_file_count = top_files.len() as u32;
            DirNode {
                id,
                parent,
                name: name.to_string(),
                dev: 1,
                ino: id as u64 + 100,
                self_allocated_bytes: self_bytes,
                total_allocated_bytes: self_bytes,
                direct_file_count,
                total_file_count: direct_file_count as u64,
                total_dir_count: 0,
                self_dir_count: 0,
                mtime_secs: 1_700_000_000,
                complete: true,
                alive: true,
                aggregated: false,
                fast_summarized: false,
                children: Vec::new(),
                top_files: top_files
                    .into_iter()
                    .map(|(n, b)| FileEntry {
                        name: n.to_string(),
                        allocated_bytes: b,
                        logical_bytes: b,
                        mtime_secs: 1_700_000_000,
                    })
                    .collect(),
            }
        }

        // Build a synthetic tree covering:
        // - passthrough chain with exact 100% byte tie (depth 1 -> 2 -> 3)
        // - equal-byte tie between a Dir and its own direct File (1000 bytes)
        // - equal-byte ties across sibling Dirs and Files (500 bytes, 250 bytes, 0 bytes)
        // - deep mixed branch (depth 4)
        // - dead subtree (to verify mark_subtree_dead releases memory and is skipped by all queries)
        let mut nodes = vec![
            mk_node(0, None, "test", 100, vec![("root.log", 100)]),
            // 1: Passthrough chain A -> A1 -> A2 (all 1000 bytes, A2 has two equal files 500 + 500)
            mk_node(1, Some(0), "Alpha", 0, vec![]),
            mk_node(2, Some(1), "PassthroughMid", 0, vec![]),
            mk_node(
                3,
                Some(2),
                "LeafSplit",
                1000,
                vec![("part_b.bin", 500), ("part_a.bin", 500)],
            ),
            // 4: Exact dir == file tie at depth 2: Beta(1000) -> TieDir(1000, direct file tie.bin=1000)
            mk_node(4, Some(0), "Beta", 0, vec![]),
            mk_node(5, Some(4), "TieDir", 1000, vec![("tie.bin", 1000)]),
            // 6: Gamma has multiple siblings with equal bytes (250) and a big direct file (900)
            mk_node(6, Some(0), "Gamma", 900, vec![("gamma_huge.dmg", 900)]),
            mk_node(7, Some(6), "sub_z", 250, vec![("file_z.bin", 250)]),
            mk_node(8, Some(6), "sub_a", 250, vec![("file_a.bin", 250)]),
            mk_node(9, Some(6), "empty_dir", 0, vec![("zero.txt", 0)]),
            // 10: Delta deep branch with 86% dominant child vs non-dominant grandchildren
            mk_node(10, Some(0), "Delta", 10, vec![("tiny.txt", 10)]),
            mk_node(11, Some(10), "DomParent", 50, vec![("pad.bin", 50)]),
            mk_node(12, Some(11), "DomChild", 0, vec![]),
            mk_node(13, Some(12), "Leaf1", 400, vec![("c1.bin", 400)]),
            mk_node(14, Some(12), "Leaf2", 350, vec![("c2.bin", 350)]),
            // 15: Dead subtree with huge files that must be ignored
            mk_node(15, Some(0), "DeadBranch", 5000, vec![("ghost.bin", 5000)]),
            mk_node(16, Some(15), "DeadChild", 4000, vec![("ghost2.bin", 4000)]),
        ];

        nodes[0].children = vec![1, 4, 6, 10, 15];
        nodes[1].children = vec![2];
        nodes[2].children = vec![3];
        nodes[4].children = vec![5];
        nodes[6].children = vec![7, 8, 9];
        nodes[10].children = vec![11];
        nodes[11].children = vec![12];
        nodes[12].children = vec![13, 14];
        nodes[15].children = vec![16];

        let mut snap = ScanSnapshot {
            schema_version: model::SNAPSHOT_SCHEMA_VERSION,
            root_path: "/Users/test".to_string(),
            root_dev: 1,
            fsevent_id: 1,
            scanned_at_unix: 1_700_000_000,
            full_verified_at_unix: 1_700_000_000,
            include_cloud: false,
            summarize_small: false,
            excluded_paths: Vec::new(),
            last_mode: ScanMode::Full,
            last_duration_ms: 1,
            last_dirty_dirs: 0,
            nodes,
            errors: Vec::new(),
            skipped_other_volumes: 0,
            skipped_symlinks: 0,
            hardlink_dedup_count: 0,
            dataless_file_count: 0,
            file_categories: Vec::new(),
            hardlink_owners: Vec::new(),
            cancelled: false,
        };

        // Mark dead branch dead and verify heap memory release.
        snap.mark_subtree_dead(15);
        assert!(!snap.nodes[15].alive && !snap.nodes[16].alive);
        assert!(snap.nodes[15].name.is_empty() && snap.nodes[15].name.capacity() == 0);
        assert!(snap.nodes[15].top_files.is_empty() && snap.nodes[15].top_files.capacity() == 0);
        assert!(snap.nodes[16].name.is_empty() && snap.nodes[16].name.capacity() == 0);
        assert!(snap.nodes[16].top_files.is_empty() && snap.nodes[16].top_files.capacity() == 0);
        snap.recompute_all_totals();

        // --- 1. Reference vs pruned `collect_largest_files` ---
        let naive_largest =
            |snap: &ScanSnapshot, root_id: u32, limit: usize| -> Vec<(u64, String)> {
                let mut stack = vec![root_id];
                let mut all: Vec<(u64, String)> = Vec::new();
                while let Some(id) = stack.pop() {
                    let n = &snap.nodes[id as usize];
                    if !n.alive {
                        continue;
                    }
                    let p = snap.node_path(id);
                    for f in &n.top_files {
                        if f.allocated_bytes > 0 {
                            all.push((f.allocated_bytes, format!("{}/{}", p, f.name)));
                        }
                    }
                    stack.extend(&n.children);
                }
                all.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
                all.truncate(limit);
                all
            };

        for root_id in [0u32, 6, 10] {
            for limit in [0usize, 1, 2, 3, 5, 10, 50] {
                let got = snap.collect_largest_files(root_id, limit);
                let expected = naive_largest(&snap, root_id, limit);
                assert_eq!(got.len(), expected.len());
                // Exact byte multiset at top-K (in descending order).
                let got_bytes: Vec<u64> = got.iter().map(|r| r.allocated_bytes).collect();
                let exp_bytes: Vec<u64> = expected.iter().map(|r| r.0).collect();
                assert_eq!(
                    got_bytes, exp_bytes,
                    "collect_largest_files mismatch for root={} limit={}",
                    root_id, limit
                );
                assert!(got.iter().all(|r| !r.path.contains("DeadBranch")));
            }
        }

        // --- 2. Reference vs pruned `collect_deep_culprits` ---
        let is_same_or_anc = |anc: &str, cand: &str| -> bool {
            anc == cand
                || (anc == "/" && cand.starts_with('/'))
                || cand
                    .strip_prefix(anc)
                    .map(|r| r.starts_with('/'))
                    .unwrap_or(false)
        };
        let naive_culprits =
            |snap: &ScanSnapshot, root_id: u32, limit: usize| -> Vec<(String, u64, u8)> {
                if limit == 0 || !snap.nodes[root_id as usize].alive {
                    return Vec::new();
                }
                let mut cands: Vec<(u64, u8, u32, usize, String, String)> = Vec::new();
                let mut stack = vec![(root_id, 0usize)];
                while let Some((id, depth)) = stack.pop() {
                    let n = &snap.nodes[id as usize];
                    if !n.alive || n.total_allocated_bytes == 0 {
                        continue;
                    }
                    if depth >= 2 {
                        let dom = n.children.iter().any(|&cid| {
                            snap.nodes
                                .get(cid as usize)
                                .filter(|c| c.alive)
                                .map(|c| {
                                    (c.total_allocated_bytes as f64)
                                        / (n.total_allocated_bytes as f64)
                                        >= 0.85
                                })
                                .unwrap_or(false)
                        });
                        if !dom {
                            cands.push((
                                n.total_allocated_bytes,
                                0,
                                id,
                                0,
                                format!("dir:{}", id),
                                snap.node_path(id),
                            ));
                        }
                    }
                    if depth >= 1 {
                        let p = snap.node_path(id);
                        for (idx, f) in n.top_files.iter().enumerate() {
                            if f.allocated_bytes > 0 {
                                cands.push((
                                    f.allocated_bytes,
                                    1,
                                    id,
                                    idx,
                                    format!("file:{}:{}", id, f.name),
                                    format!("{}/{}", p, f.name),
                                ));
                            }
                        }
                    }
                    for &cid in &n.children {
                        if snap.nodes[cid as usize].alive
                            && snap.nodes[cid as usize].total_allocated_bytes > 0
                        {
                            stack.push((cid, depth + 1));
                        }
                    }
                }
                cands.sort_unstable_by(|a, b| {
                    b.0.cmp(&a.0)
                        .then_with(|| a.1.cmp(&b.1))
                        .then_with(|| a.2.cmp(&b.2))
                        .then_with(|| a.3.cmp(&b.3))
                });
                let mut selected: Vec<(String, u64, u8, String)> = Vec::new();
                for (bytes, rank, _, _, key, path) in cands {
                    if selected.len() >= limit {
                        break;
                    }
                    if selected
                        .iter()
                        .any(|s| is_same_or_anc(&s.3, &path) || is_same_or_anc(&path, &s.3))
                    {
                        continue;
                    }
                    selected.push((key, bytes, rank, path));
                }
                selected.into_iter().map(|(k, b, r, _)| (k, b, r)).collect()
            };

        for root_id in [0u32, 1, 6, 10] {
            for limit in [0usize, 1, 2, 3, 6, 20] {
                let got: Vec<(String, u64, u8)> = snap
                    .collect_deep_culprits(root_id, limit)
                    .into_iter()
                    .map(|c| {
                        let rank = match c.kind {
                            TreeItemKind::Directory => 0,
                            _ => 1,
                        };
                        (c.key, c.allocated_bytes, rank)
                    })
                    .collect();
                let exp = naive_culprits(&snap, root_id, limit);
                assert_eq!(
                    got, exp,
                    "collect_deep_culprits mismatch for root={} limit={}",
                    root_id, limit
                );
            }
        }
        // Explicitly verify Dir wins equal-byte tie over its own direct File (`TieDir` beats `tie.bin`).
        let root_culprits = snap.collect_deep_culprits(0, 6);
        assert!(root_culprits.iter().any(|c| c.key == "dir:5"));
        assert!(!root_culprits.iter().any(|c| c.key == "file:5:tie.bin"));

        // --- 3. Reference vs pruned `search_nodes` ---
        let naive_search =
            |snap: &ScanSnapshot, query: &str, limit: usize| -> Vec<(String, String, u64)> {
                let trimmed = query.trim();
                if trimmed.is_empty() {
                    return Vec::new();
                }
                let tokens: Vec<String> = trimmed
                    .split_whitespace()
                    .map(|t| t.to_lowercase())
                    .collect();
                let max_results = limit.clamp(1, 200);
                let mut out: Vec<(String, String, u64)> = Vec::new();
                let mut path_map: HashMap<u32, String> = HashMap::new();
                for (idx, node) in snap.nodes.iter().enumerate() {
                    if !node.alive {
                        continue;
                    }
                    let id = idx as u32;
                    let dir_path = path_map
                        .entry(id)
                        .or_insert_with(|| snap.node_path(id))
                        .clone();
                    let dir_lower = dir_path.to_lowercase();
                    if tokens.iter().all(|t| dir_lower.contains(t.as_str())) {
                        out.push((
                            format!("dir:{}", id),
                            dir_path.clone(),
                            node.total_allocated_bytes,
                        ));
                    }
                    for f in &node.top_files {
                        let fpath = if dir_path == "/" {
                            format!("/{}", f.name)
                        } else {
                            format!("{}/{}", dir_path, f.name)
                        };
                        let flower = fpath.to_lowercase();
                        if tokens.iter().all(|t| flower.contains(t.as_str())) {
                            out.push((format!("file:{}:{}", id, f.name), fpath, f.allocated_bytes));
                        }
                    }
                }
                out.sort_unstable_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
                out.truncate(max_results);
                out
            };

        for root_path_override in ["/Users/test", "/"] {
            snap.root_path = root_path_override.to_string();
            for query in [
                "bin",
                "gamma sub",
                "alpha part",
                "tie",
                "zero",
                "leaf",
                "dead",
                "a",
                "   ",
            ] {
                for limit in [1usize, 2, 3, 5, 50] {
                    let got: Vec<(String, String, u64)> = snap
                        .search_nodes(query, limit)
                        .into_iter()
                        .map(|r| (r.key, r.path, r.allocated_bytes))
                        .collect();
                    let exp = naive_search(&snap, query, limit);
                    assert_eq!(
                        got, exp,
                        "search_nodes mismatch for root='{}' query='{}' limit={}",
                        root_path_override, query, limit
                    );
                }
            }
        }
    }

    #[test]
    fn bulk_entry_reader_rejects_truncated_and_oob_buffers() {
        use crate::macos_scan::bulk_parser::{
            parse_bulk_entries, AttrReference, AttributeSet, ATTR_CMN_DEVID, ATTR_CMN_ERROR,
            ATTR_CMN_FILEID, ATTR_CMN_FLAGS, ATTR_CMN_MODTIME, ATTR_CMN_NAME, ATTR_CMN_OBJTYPE,
            ATTR_CMN_RETURNED_ATTRS, ATTR_FILE_ALLOCSIZE, ATTR_FILE_DATALENGTH,
            ATTR_FILE_LINKCOUNT, SF_DATALESS, VREG,
        };

        fn push_struct<T: Copy>(out: &mut Vec<u8>, val: &T) {
            let bytes = unsafe {
                std::slice::from_raw_parts((val as *const T) as *const u8, std::mem::size_of::<T>())
            };
            out.extend_from_slice(bytes);
        }

        // 1. Empty and sub-header buffers must produce zero entries without panicking.
        let mut hit_count = 0usize;
        parse_bulk_entries(&[], 10, 42, |_| hit_count += 1);
        parse_bulk_entries(&[1, 2], 10, 42, |_| hit_count += 1);
        assert_eq!(hit_count, 0);

        // 2. Entry length 0, < 4, or > buf.len() must stop cleanly.
        for bad_len in [0u32, 3u32, 9999u32] {
            let mut b = Vec::new();
            b.extend_from_slice(&bad_len.to_le_bytes());
            b.extend_from_slice(&[0u8; 32]);
            parse_bulk_entries(&b, 4, 42, |_| hit_count += 1);
        }
        assert_eq!(hit_count, 0);

        // 3. Truncated AttributeSet and truncated mid-entry fields must be rejected.
        let mut trunc = Vec::new();
        trunc.extend_from_slice(&12u32.to_le_bytes());
        trunc.extend_from_slice(&[0u8; 8]);
        parse_bulk_entries(&trunc, 1, 42, |_| hit_count += 1);
        assert_eq!(hit_count, 0);

        // 4. Malicious AttrReference offsets (negative before entry_start, past entry_end,
        //    length > entry_len, i32::MIN / u32::MAX overflow) must all be rejected cleanly.
        let bad_refs = [
            AttrReference {
                data_offset: -100,
                length: 4,
            },
            AttrReference {
                data_offset: i32::MIN,
                length: 4,
            },
            AttrReference {
                data_offset: 8,
                length: u32::MAX,
            },
            AttrReference {
                data_offset: 1000,
                length: 4,
            },
            AttrReference {
                data_offset: 8,
                length: 64,
            },
        ];
        for bad_ref in bad_refs {
            let mut b = Vec::new();
            let entry_len = (4
                + std::mem::size_of::<AttributeSet>()
                + std::mem::size_of::<AttrReference>()
                + 8) as u32;
            b.extend_from_slice(&entry_len.to_le_bytes());
            let attr = AttributeSet {
                commonattr: ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_NAME,
                ..AttributeSet::default()
            };
            push_struct(&mut b, &attr);
            push_struct(&mut b, &bad_ref);
            b.extend_from_slice(b"abc\0\0\0\0\0");
            parse_bulk_entries(&b, 1, 42, |_| hit_count += 1);
        }
        assert_eq!(hit_count, 0);

        // 5. Valid entry with all attributes (including ATTR_CMN_FLAGS = SF_DATALESS in exact
        //    macOS SDK order between MODTIME and FILEID) followed by a truncated entry.
        let mut valid_entry = Vec::new();
        valid_entry.extend_from_slice(&0u32.to_le_bytes()); // placeholder entry_len
        let attr = AttributeSet {
            commonattr: ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_NAME
                | ATTR_CMN_DEVID
                | ATTR_CMN_OBJTYPE
                | ATTR_CMN_MODTIME
                | ATTR_CMN_FLAGS
                | ATTR_CMN_FILEID
                | ATTR_CMN_ERROR,
            volattr: 0,
            dirattr: 0,
            fileattr: ATTR_FILE_LINKCOUNT | ATTR_FILE_ALLOCSIZE | ATTR_FILE_DATALENGTH,
            forkattr: 0,
        };
        push_struct(&mut valid_entry, &attr);
        let name_ref_pos = valid_entry.len();
        push_struct(&mut valid_entry, &AttrReference::default()); // patched below
        let dev_i32: i32 = 42;
        push_struct(&mut valid_entry, &dev_i32);
        push_struct(&mut valid_entry, &VREG);
        let ts = libc::timespec {
            tv_sec: 1_700_000_123,
            tv_nsec: 0,
        };
        push_struct(&mut valid_entry, &ts);
        push_struct(&mut valid_entry, &SF_DATALESS);
        let file_id: u64 = 0x1122_3344_5566_7788;
        push_struct(&mut valid_entry, &file_id);
        let entry_err: u32 = 0;
        push_struct(&mut valid_entry, &entry_err);
        let link_count: u32 = 2;
        push_struct(&mut valid_entry, &link_count);
        let alloc_size: i64 = 16_384;
        push_struct(&mut valid_entry, &alloc_size);
        let data_len: i64 = 12_345;
        push_struct(&mut valid_entry, &data_len);

        let name_offset = (valid_entry.len() - name_ref_pos) as i32;
        let name_raw = b"cloud.mp4\0";
        valid_entry.extend_from_slice(name_raw);
        let total_len = valid_entry.len() as u32;
        valid_entry[0..4].copy_from_slice(&total_len.to_le_bytes());
        let patched_ref = AttrReference {
            data_offset: name_offset,
            length: name_raw.len() as u32,
        };
        let patched_bytes = unsafe {
            std::slice::from_raw_parts(
                (&patched_ref as *const AttrReference) as *const u8,
                std::mem::size_of::<AttrReference>(),
            )
        };
        valid_entry[name_ref_pos..name_ref_pos + patched_bytes.len()]
            .copy_from_slice(patched_bytes);

        // Append a truncated second entry whose claimed length exceeds buffer.
        valid_entry.extend_from_slice(&512u32.to_le_bytes());
        valid_entry.extend_from_slice(&[0xFFu8; 10]);

        let mut parsed = Vec::new();
        parse_bulk_entries(&valid_entry, 2, 42, |e| parsed.push(e));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name_bytes, b"cloud.mp4");
        assert_eq!(parsed[0].dev_id, 42);
        assert_eq!(parsed[0].obj_type, VREG);
        assert_eq!(parsed[0].mtime_secs, 1_700_000_123);
        assert_eq!(parsed[0].flags, SF_DATALESS);
        assert_eq!(parsed[0].file_id, file_id);
        assert_eq!(parsed[0].entry_err, 0);
        assert_eq!(parsed[0].link_count, 2);
        assert_eq!(parsed[0].alloc_size, 16_384);
        assert_eq!(parsed[0].data_len, 12_345);
    }

    #[test]
    fn snapshot_v4_lz4_header_fast_rejects_bad_magic_and_roundtrips() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("media")).unwrap();
        write_bytes(&root.join("media/clip.mp4"), 64 * 1024);

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        snap.dataless_file_count = 7;
        snap.hardlink_owners.push((999_001, 0));

        let cache = TempDir::new().unwrap();
        let saved = save_snapshot(cache.path(), &snap).unwrap();

        // Verify 16-byte header: MAGIC="DMAP", version=4 LE, flags=1 (LZ4) LE, reserved=0 LE.
        let raw = fs::read(&saved).unwrap();
        assert!(raw.len() > 16);
        assert_eq!(&raw[0..4], b"DMAP");
        assert_eq!(
            u32::from_le_bytes(raw[4..8].try_into().unwrap()),
            model::SNAPSHOT_SCHEMA_VERSION
        );
        assert_eq!(
            u32::from_le_bytes(raw[8..12].try_into().unwrap()),
            snapshot::SNAPSHOT_FLAG_LZ4
        );
        assert_eq!(u32::from_le_bytes(raw[12..16].try_into().unwrap()), 0);

        let loaded = load_snapshot(cache.path(), root).expect("v4 LZ4 snapshot should round-trip");
        assert_eq!(loaded.schema_version, 4);
        assert_eq!(loaded.dataless_file_count, 7);
        assert_eq!(loaded.file_categories, snap.file_categories);
        assert_eq!(loaded.hardlink_owners, snap.hardlink_owners);
        assert_eq!(
            loaded.nodes[0].total_allocated_bytes,
            snap.nodes[0].total_allocated_bytes
        );

        // Fast-reject wrong magic.
        let mut bad_magic = raw.clone();
        bad_magic[0..4].copy_from_slice(b"NOPE");
        fs::write(&saved, &bad_magic).unwrap();
        assert!(load_snapshot(cache.path(), root).is_none());

        // Fast-reject wrong schema version (e.g. v3).
        let mut bad_ver = raw.clone();
        bad_ver[4..8].copy_from_slice(&3u32.to_le_bytes());
        fs::write(&saved, &bad_ver).unwrap();
        assert!(load_snapshot(cache.path(), root).is_none());

        // Fast-reject unknown flags.
        let mut bad_flags = raw.clone();
        bad_flags[8..12].copy_from_slice(&99u32.to_le_bytes());
        fs::write(&saved, &bad_flags).unwrap();
        assert!(load_snapshot(cache.path(), root).is_none());

        // Fast-reject truncated file (< 16 bytes).
        fs::write(&saved, &raw[..8]).unwrap();
        assert!(load_snapshot(cache.path(), root).is_none());
    }

    #[test]
    fn arena_compaction_conserves_bytes_and_remaps_ids() {
        let mut nodes = Vec::new();
        nodes.push(DirNode {
            id: 0,
            parent: None,
            name: "root".to_string(),
            dev: 1,
            ino: 1,
            self_allocated_bytes: 1000,
            total_allocated_bytes: 0,
            direct_file_count: 1,
            total_file_count: 0,
            total_dir_count: 0,
            self_dir_count: 0,
            mtime_secs: 1_700_000_000,
            complete: true,
            alive: true,
            aggregated: false,
            fast_summarized: false,
            children: Vec::new(),
            top_files: Vec::new(),
        });

        // Add 1200 dead tombstones (indices 1..=1200) and 50 alive dirs (1201..=1250),
        // with nested grandchildren under the first alive dir.
        let mut root_children = Vec::new();
        for i in 1..=1200u32 {
            nodes.push(DirNode {
                id: i,
                parent: Some(0),
                name: String::new(),
                dev: 1,
                ino: i as u64 + 10,
                self_allocated_bytes: 9999,
                total_allocated_bytes: 9999,
                direct_file_count: 1,
                total_file_count: 1,
                total_dir_count: 0,
                self_dir_count: 0,
                mtime_secs: 0,
                complete: true,
                alive: false,
                aggregated: false,
                fast_summarized: false,
                children: Vec::new(),
                top_files: Vec::new(),
            });
        }
        let mut alive_old_ids = Vec::new();
        for k in 0..50u32 {
            let id = nodes.len() as u32;
            alive_old_ids.push(id);
            root_children.push(id);
            nodes.push(DirNode {
                id,
                parent: Some(0),
                name: format!("alive_{:02}", k),
                dev: 1,
                ino: id as u64 + 1000,
                self_allocated_bytes: (k as u64 + 1) * 4096,
                total_allocated_bytes: 0,
                direct_file_count: 2,
                total_file_count: 0,
                total_dir_count: 0,
                self_dir_count: 0,
                mtime_secs: 1_700_000_000,
                complete: true,
                alive: true,
                aggregated: false,
                fast_summarized: false,
                children: Vec::new(),
                top_files: Vec::new(),
            });
        }
        // Add a grandchild under alive_00.
        let first_alive_old = alive_old_ids[0];
        let grand_old = nodes.len() as u32;
        nodes.push(DirNode {
            id: grand_old,
            parent: Some(first_alive_old),
            name: "grandchild".to_string(),
            dev: 1,
            ino: 999_999,
            self_allocated_bytes: 65_536,
            total_allocated_bytes: 0,
            direct_file_count: 3,
            total_file_count: 0,
            total_dir_count: 0,
            self_dir_count: 0,
            mtime_secs: 1_700_000_000,
            complete: true,
            alive: true,
            aggregated: false,
            fast_summarized: false,
            children: Vec::new(),
            top_files: Vec::new(),
        });
        nodes[first_alive_old as usize].children.push(grand_old);
        nodes[0].children = root_children;

        let mut snap = ScanSnapshot {
            schema_version: model::SNAPSHOT_SCHEMA_VERSION,
            root_path: "/Users/test".to_string(),
            root_dev: 1,
            fsevent_id: 1,
            scanned_at_unix: 1_700_000_000,
            full_verified_at_unix: 1_700_000_000,
            include_cloud: false,
            summarize_small: true,
            excluded_paths: Vec::new(),
            last_mode: ScanMode::Full,
            last_duration_ms: 1,
            last_dirty_dirs: 0,
            nodes,
            errors: Vec::new(),
            skipped_other_volumes: 0,
            skipped_symlinks: 0,
            hardlink_dedup_count: 0,
            dataless_file_count: 0,
            file_categories: Vec::new(),
            hardlink_owners: vec![(101, 5), (202, grand_old), (303, first_alive_old)],
            cancelled: false,
        };
        snap.recompute_all_totals();

        let before_bytes = snap.nodes[0].total_allocated_bytes;
        let before_files = snap.nodes[0].total_file_count;
        let before_dirs = snap.nodes[0].total_dir_count;
        let before_grand_bytes = snap.nodes[grand_old as usize].total_allocated_bytes;

        assert!(snap.compact_if_needed());
        assert_eq!(snap.nodes.len(), 52); // root + 50 alive + 1 grandchild
        assert!(snap.nodes.iter().all(|n| n.alive));
        for (idx, n) in snap.nodes.iter().enumerate() {
            assert_eq!(n.id, idx as u32);
        }
        assert_eq!(snap.nodes[0].parent, None);
        assert_eq!(snap.nodes[0].total_allocated_bytes, before_bytes);
        assert_eq!(snap.nodes[0].total_file_count, before_files);
        assert_eq!(snap.nodes[0].total_dir_count, before_dirs);

        let new_first = snap
            .find_node_by_path("/Users/test/alive_00")
            .expect("alive_00 must still be findable");
        let new_grand = snap
            .find_node_by_path("/Users/test/alive_00/grandchild")
            .expect("grandchild must still be findable");
        assert_eq!(snap.nodes[new_grand as usize].parent, Some(new_first));
        assert_eq!(
            snap.nodes[new_grand as usize].total_allocated_bytes,
            before_grand_bytes
        );

        // Dead owner (5) dropped; surviving owners remapped to new IDs.
        assert_eq!(
            snap.hardlink_owners,
            vec![(202, new_grand), (303, new_first)]
        );
        // Second call is a no-op.
        assert!(!snap.compact_if_needed());
    }

    #[test]
    fn expand_and_refresh_preserve_cross_directory_hardlink_dedup() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();

        let store_dir = root.join("pnpm-store");
        let pkg_dir = root.join("project/node_modules/pkg/lib/deep");
        fs::create_dir_all(&store_dir).unwrap();
        fs::create_dir_all(&pkg_dir).unwrap();

        let shared = store_dir.join("shared.js");
        let linked = pkg_dir.join("shared.js");
        let own = pkg_dir.join("own.js");
        write_bytes(&shared, 128 * 1024);
        fs::hard_link(&shared, &linked).unwrap();
        write_bytes(&own, 64 * 1024);

        let expected_shared = fs::symlink_metadata(&shared).unwrap().blocks() * 512;
        let expected_own = fs::symlink_metadata(&own).unwrap().blocks() * 512;
        let expected_total = expected_shared + expected_own;

        let mut snap = run_full_scan(root, &ScanOptions::default(), |_| {}).unwrap();
        let snap_root = std::path::PathBuf::from(&snap.root_path);
        let nm_path = snap_root.join("project/node_modules");
        let store_snap_path = snap_root.join("pnpm-store");
        let nm_id = snap
            .find_node_by_path(&nm_path.to_string_lossy())
            .expect("node_modules node must exist");

        assert!(snap.nodes[nm_id as usize].fast_summarized);
        assert_eq!(snap.nodes[0].total_allocated_bytes, expected_total);
        assert_eq!(snap.hardlink_dedup_count, 1);
        assert_eq!(snap.hardlink_owners.len(), 1);

        // Expanding fast-summarized node_modules must NOT double-count the hardlink in pnpm-store.
        assert!(expand_node_subtree(&mut snap, nm_id).unwrap());
        assert!(!snap.nodes[nm_id as usize].fast_summarized);
        assert_eq!(snap.nodes[0].total_allocated_bytes, expected_total);

        // Refreshing node_modules must preserve exact total.
        refresh_subtree(&mut snap, &nm_path).unwrap();
        assert_eq!(snap.nodes[0].total_allocated_bytes, expected_total);

        // Refreshing the other sibling (pnpm-store) must neither double-count nor drop bytes.
        refresh_subtree(&mut snap, &store_snap_path).unwrap();
        assert_eq!(snap.nodes[0].total_allocated_bytes, expected_total);

        // Removing the non-hardlinked file drops total by exactly expected_own.
        fs::remove_file(&own).unwrap();
        apply_path_removed(
            &mut snap,
            &snap_root.join("project/node_modules/pkg/lib/deep/own.js"),
        );
        assert_eq!(snap.nodes[0].total_allocated_bytes, expected_shared);
    }

    #[test]
    fn file_category_buckets_sum_cleanly() {
        assert_eq!(
            classify_file_category_bytes(b"MOVIE.MP4"),
            FileCategory::Video
        );
        assert_eq!(
            classify_file_category_bytes(b"track.FLAC"),
            FileCategory::Audio
        );
        assert_eq!(
            classify_file_category_bytes(b"photo.heic"),
            FileCategory::Image
        );
        assert_eq!(
            classify_file_category_bytes(b"installer.DMG"),
            FileCategory::ArchiveInstaller
        );
        assert_eq!(
            classify_file_category_bytes(b"ubuntu.qcow2"),
            FileCategory::DiskImageVm
        );
        assert_eq!(
            classify_file_category_bytes(b"qwen.SafeTensors"),
            FileCategory::ModelWeights
        );
        assert_eq!(
            classify_file_category_bytes(b"main.RS"),
            FileCategory::CodeText
        );
        assert_eq!(
            classify_file_category_bytes(b"report.PDF"),
            FileCategory::Document
        );
        assert_eq!(
            classify_file_category_bytes(b"libfoo.dylib"),
            FileCategory::BinaryLib
        );
        assert_eq!(
            classify_file_category_bytes(b".gitignore"),
            FileCategory::Other
        );
        assert_eq!(classify_file_category_bytes(b"README"), FileCategory::Other);

        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::create_dir_all(root.join("node_modules/a/b/c")).unwrap();

        let v1 = root.join("media/clip.mp4");
        write_bytes(&v1, 128 * 1024);
        fs::hard_link(&v1, root.join("media/clip_hl.mp4")).unwrap();
        write_bytes(&root.join("media/song.mp3"), 64 * 1024);
        write_bytes(&root.join("media/weights.gguf"), 96 * 1024);
        write_bytes(&root.join("node_modules/a/b/c/index.ts"), 32 * 1024);
        write_bytes(&root.join("node_modules/a/b/c/data.custom"), 16 * 1024);

        for summarize_small in [true, false] {
            let opts = ScanOptions {
                summarize_small,
                ..ScanOptions::default()
            };
            let snap = run_full_scan(root, &opts, |_| {}).unwrap();
            let cat_bytes_sum: u64 = snap.file_categories.iter().map(|c| c.allocated_bytes).sum();
            let cat_files_sum: u64 = snap.file_categories.iter().map(|c| c.file_count).sum();
            assert_eq!(cat_bytes_sum, snap.nodes[0].total_allocated_bytes);
            assert_eq!(cat_files_sum, snap.nodes[0].total_file_count);
            assert!(snap
                .file_categories
                .iter()
                .any(|c| c.category == FileCategory::Video));
            assert!(snap
                .file_categories
                .iter()
                .any(|c| c.category == FileCategory::CodeText));
            assert!(snap
                .file_categories
                .iter()
                .any(|c| c.category == FileCategory::ModelWeights));

            let vol = measure_volume(root, snap.nodes[0].total_allocated_bytes, false);
            let view = snap.build_view(0, 3, vol);
            assert_eq!(view.file_categories, snap.file_categories);
            assert_eq!(view.total_direct_rows, view.direct_rows.len());
            assert_eq!(view.total_largest_files, view.largest_files.len());
        }
    }
}
