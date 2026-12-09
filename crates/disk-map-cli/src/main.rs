use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use disk_map_core::{
    default_cache_dir, export_disk_audit_compat, load_snapshot, measure_volume_and_ledger,
    refresh_subtree, run_full_scan, run_incremental_scan, save_snapshot, ScanMode, ScanOptions,
    ScanSnapshot,
};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "disk-map",
    about = "Fast macOS full + FSEvents incremental disk space scanner (shared with Disk Map app & /disk-cleanup-scanner)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormat {
    Text,
    Json,
    AuditJson,
}

#[derive(Subcommand)]
enum Commands {
    /// Scan a directory (auto-uses FSEvents incremental refresh when a cached snapshot exists)
    Scan {
        /// Target root directory (defaults to HOME)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Force a fresh full scan instead of incremental update
        #[arg(long)]
        full: bool,
        /// Include cloud-synced folders (Desktop, Documents, iCloud, CloudStorage)
        #[arg(long)]
        include_cloud: bool,
        /// Disable automatic summarization of small-file directories (.git, node_modules, etc.)
        #[arg(long)]
        no_summarize_small: bool,
        /// Do not read or write the local snapshot cache
        #[arg(long)]
        no_cache: bool,
        /// Number of top entries to show in text output
        #[arg(long, default_value_t = 20)]
        top: usize,
        /// Depth for treemap / audit export
        #[arg(long, default_value_t = 6)]
        max_depth: usize,
        /// Minimum directory threshold in MiB for audit-json export
        #[arg(long, default_value_t = 512)]
        dir_threshold_mib: u64,
        /// Minimum file threshold in MiB for audit-json export
        #[arg(long, default_value_t = 256)]
        file_threshold_mib: u64,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Optional file path to write JSON output
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Force-refresh a single subdirectory inside an existing cached root snapshot
    Refresh {
        /// Subdirectory to rescan
        target: PathBuf,
        /// Root directory whose cached snapshot should be updated
        #[arg(long)]
        root: PathBuf,
    },
    /// Inspect cached snapshot status for a root directory
    Status {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cache_dir = default_cache_dir();

    match cli.command {
        Commands::Scan {
            path,
            full,
            include_cloud,
            no_summarize_small,
            no_cache,
            top,
            max_depth,
            dir_threshold_mib,
            file_threshold_mib,
            format,
            output,
        } => {
            let root = fs::canonicalize(&path)
                .with_context(|| format!("无法解析路径: {}", path.display()))?;
            let opts = ScanOptions {
                include_cloud,
                summarize_small: !no_summarize_small,
                ..ScanOptions::default()
            };

            let snap = if !full && !no_cache {
                if let Some(mut cached) = load_snapshot(&cache_dir, &root) {
                    run_incremental_scan(&mut cached, &opts, |_| {}).map_err(anyhow::Error::msg)?;
                    cached
                } else {
                    run_full_scan(&root, &opts, |_| {}).map_err(anyhow::Error::msg)?
                }
            } else {
                run_full_scan(&root, &opts, |_| {}).map_err(anyhow::Error::msg)?
            };

            if !no_cache {
                let _ = save_snapshot(&cache_dir, &snap);
            }

            let rendered = match format {
                OutputFormat::Text => render_text(&snap, top),
                OutputFormat::Json => {
                    let (vol, ledger) = measure_volume_and_ledger(
                        &root,
                        snap.nodes[0].total_allocated_bytes,
                        !snap.errors.is_empty() || !snap.excluded_paths.is_empty(),
                    );
                    let view = snap.build_view_with_ledger(0, max_depth, vol, ledger);
                    serde_json::to_string_pretty(&view)?
                }
                OutputFormat::AuditJson => {
                    let compat = export_disk_audit_compat(
                        &snap,
                        max_depth,
                        dir_threshold_mib,
                        file_threshold_mib,
                    );
                    serde_json::to_string_pretty(&compat)?
                }
            };

            if let Some(out_path) = output {
                fs::write(&out_path, &rendered)
                    .with_context(|| format!("写入输出文件失败: {}", out_path.display()))?;
            }
            println!("{}", rendered);
        }
        Commands::Refresh { target, root } => {
            let root_canon = fs::canonicalize(&root)?;
            let mut snap = load_snapshot(&cache_dir, &root_canon).with_context(|| {
                format!("未找到 {} 的缓存快照，请先执行 scan", root_canon.display())
            })?;
            let nid = refresh_subtree(&mut snap, &target).map_err(anyhow::Error::msg)?;
            save_snapshot(&cache_dir, &snap).map_err(anyhow::Error::msg)?;
            let node = &snap.nodes[nid as usize];
            println!(
                "已局部刷新 {} ({})，耗时 {} ms",
                snap.node_path(nid),
                fmt_bytes(node.total_allocated_bytes),
                snap.last_duration_ms
            );
        }
        Commands::Status { path } => {
            let root = fs::canonicalize(&path)?;
            if let Some(snap) = load_snapshot(&cache_dir, &root) {
                println!(
                    "root: {}\nmode: {:?}\nduration_ms: {}\ndirty_dirs: {}\ntotal_size: {}\ndirs: {}\nfiles: {}\nerrors: {}\nfsevent_id: {}",
                    snap.root_path,
                    snap.last_mode,
                    snap.last_duration_ms,
                    snap.last_dirty_dirs,
                    fmt_bytes(snap.nodes[0].total_allocated_bytes),
                    snap.nodes[0].total_dir_count + 1,
                    snap.nodes[0].total_file_count,
                    snap.errors.len(),
                    snap.fsevent_id
                );
            } else {
                println!("未找到 {} 的本地快照缓存", Path::new(&root).display());
            }
        }
    }
    Ok(())
}

fn render_text(snap: &ScanSnapshot, top: usize) -> String {
    let mode_label = match snap.last_mode {
        ScanMode::Full => "全量扫描",
        ScanMode::Incremental => "增量刷新",
        ScanMode::SubtreeRefresh => "局部刷新",
    };
    let root = &snap.nodes[0];
    let mut lines = vec![format!(
        "[disk-map] {} | {} | 耗时 {} ms | 变动目录 {} | 总计 {} ({} 目录, {} 文件, {} 无法访问)",
        mode_label,
        snap.root_path,
        snap.last_duration_ms,
        snap.last_dirty_dirs,
        fmt_bytes(root.total_allocated_bytes),
        root.total_dir_count + 1,
        root.total_file_count,
        snap.errors.len()
    )];
    lines.push(String::new());
    lines.push(format!("Top {} 子目录:", top));
    for &cid in root.children.iter().take(top) {
        let c = &snap.nodes[cid as usize];
        if !c.alive {
            continue;
        }
        let flag = if c.complete { "" } else { " (部分)" };
        lines.push(format!(
            "  {:>10}  {}{}",
            fmt_bytes(c.total_allocated_bytes),
            c.name,
            flag
        ));
    }
    if !root.top_files.is_empty() {
        lines.push(String::new());
        lines.push("根目录大文件:".to_string());
        for f in root.top_files.iter().take(top.min(10)) {
            lines.push(format!(
                "  {:>10}  {}",
                fmt_bytes(f.allocated_bytes),
                f.name
            ));
        }
    }
    lines.join("\n")
}

fn fmt_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1000.0 && idx < UNITS.len() - 1 {
        val /= 1000.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{} B", bytes)
    } else {
        format!("{:.2} {}", val, UNITS[idx])
    }
}
