use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use disk_map_core::{
    collect_cleanup_insights, compute_snapshot_diff, default_cache_dir, export_disk_audit_compat,
    inspect_trash_target, list_history_baselines, load_history_baseline, load_snapshot,
    maybe_record_history_baseline, measure_volume_and_ledger, pin_history_baseline,
    refresh_subtree, render_offline_html, run_full_scan, run_incremental_scan, save_snapshot,
    CleanupInsights, DeepCulprit, HistoryBaselineMeta, PathPurpose, ScanMode, ScanOptions,
    ScanProgress, ScanSnapshot, SearchResult, SnapshotDiff, TrashPreflight, TreeItemKind,
};
use std::collections::HashSet;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const AUTO_HISTORY_INTERVAL_SECS: i64 = 6 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum LangArg {
    Auto,
    En,
    #[value(name = "zh-CN", alias = "zh", alias = "zh-cn")]
    ZhCn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Locale {
    En,
    ZhCn,
}

impl Locale {
    fn resolve(arg: LangArg) -> Self {
        match arg {
            LangArg::En => Locale::En,
            LangArg::ZhCn => Locale::ZhCn,
            LangArg::Auto => {
                let raw = std::env::var("LC_ALL")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
                    .or_else(|| std::env::var("LANG").ok().filter(|v| !v.trim().is_empty()))
                    .unwrap_or_default();
                if raw.to_ascii_lowercase().starts_with("zh") {
                    Locale::ZhCn
                } else {
                    Locale::En
                }
            }
        }
    }

    fn is_zh(self) -> bool {
        matches!(self, Locale::ZhCn)
    }

    fn as_str(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhCn => "zh-CN",
        }
    }
}

#[derive(Parser)]
#[command(
    name = "disk-map",
    version,
    about = "Fast macOS full + FSEvents incremental disk space scanner (shared with Disk Map app & /disk-cleanup-scanner)"
)]
struct Cli {
    /// Output language (auto checks LC_ALL/LANG; defaults to English unless zh*)
    #[arg(long, global = true, value_enum, default_value_t = LangArg::Auto)]
    lang: LangArg,
    /// Override snapshot & history cache directory
    #[arg(long, global = true)]
    cache_dir: Option<PathBuf>,
    /// Suppress progress indicators and informational notices on stderr
    #[arg(short = 'q', long, global = true)]
    quiet: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormat {
    Text,
    Json,
    AuditJson,
}

#[derive(Clone, Copy, ValueEnum)]
enum SimpleFormat {
    Text,
    Json,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum PurposeFilter {
    All,
    Cache,
    Build,
    Model,
    App,
}

impl PurposeFilter {
    fn as_str(self) -> &'static str {
        match self {
            PurposeFilter::All => "all",
            PurposeFilter::Cache => "cache",
            PurposeFilter::Build => "build",
            PurposeFilter::Model => "model",
            PurposeFilter::App => "app",
        }
    }

    fn matches(self, purpose: PathPurpose) -> bool {
        match self {
            PurposeFilter::All => true,
            PurposeFilter::Cache => purpose == PathPurpose::RebuildableCache,
            PurposeFilter::Build => purpose == PathPurpose::BuildOutput,
            PurposeFilter::Model => purpose == PathPurpose::ModelWeights,
            PurposeFilter::App => purpose == PathPurpose::AppData,
        }
    }
}

#[derive(Subcommand)]
enum Commands {
    /// Scan a directory (auto-uses FSEvents incremental refresh when a cached snapshot exists)
    Scan {
        /// Target root directory (defaults to current directory)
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
        /// Override worker thread count for full/incremental scanning
        #[arg(long)]
        threads: Option<usize>,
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
        /// Write rendered output to a file (keeps stdout empty unless --stdout is also passed)
        #[arg(long, short = 'o')]
        output: Option<PathBuf>,
        /// Also print rendered output to stdout when --output is used
        #[arg(long)]
        stdout: bool,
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
        /// Output format
        #[arg(long, value_enum, default_value_t = SimpleFormat::Text)]
        format: SimpleFormat,
    },
    /// Search cached (or freshly scanned) files and directories by multi-token substring
    Search {
        /// Case-insensitive path tokens, type:file or type:dir, and allocated size filters.
        /// Quote the query in your shell, e.g. 'type:file >=500M <2GB archive'.
        query: String,
        /// Target root directory (defaults to current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Include entries with at least this many allocated bytes
        #[arg(long)]
        min_bytes: Option<u64>,
        /// Include entries with at most this many allocated bytes
        #[arg(long)]
        max_bytes: Option<u64>,
        /// Maximum number of matches to return (capped at 200)
        #[arg(long, default_value_t = 30)]
        limit: usize,
        /// Output format
        #[arg(long, value_enum, default_value_t = SimpleFormat::Text)]
        format: SimpleFormat,
    },
    /// List top storage hotspots and reclaimable cleanup candidates by path purpose
    Hotspots {
        /// Target root directory (defaults to current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Maximum number of hotspots/candidates to display
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Filter by path purpose
        #[arg(long, value_enum, default_value_t = PurposeFilter::All)]
        purpose: PurposeFilter,
        /// Output format
        #[arg(long, value_enum, default_value_t = SimpleFormat::Text)]
        format: SimpleFormat,
    },
    /// Run deletion safety preflight checks (hardlinks, sparse files, active open handles)
    Preflight {
        /// Target file or directory to inspect before deleting
        target: PathBuf,
        /// Output format
        #[arg(long, value_enum, default_value_t = SimpleFormat::Text)]
        format: SimpleFormat,
    },
    /// Compare current disk usage against a saved history baseline or pin a new baseline
    Diff {
        /// Target root directory (defaults to current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Specific history baseline ID to compare against (defaults to newest baseline)
        #[arg(long)]
        baseline: Option<String>,
        /// Record and pin a new baseline with the given label instead of diffing
        #[arg(long)]
        pin: Option<String>,
        /// Output format
        #[arg(long, value_enum, default_value_t = SimpleFormat::Text)]
        format: SimpleFormat,
    },
    /// Export a self-contained offline interactive HTML snapshot
    ExportHtml {
        /// Target root directory (defaults to current directory)
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Destination HTML file path
        #[arg(long, short = 'o')]
        output: PathBuf,
        /// Maximum treemap nesting depth to embed
        #[arg(long, default_value_t = 6)]
        max_depth: usize,
    },
    /// Inspect or clean cached snapshots and history baselines
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
}

#[derive(Subcommand)]
enum CacheAction {
    /// List cached snapshots and history baseline disk usage
    List {
        /// Output format
        #[arg(long, value_enum, default_value_t = SimpleFormat::Text)]
        format: SimpleFormat,
    },
    /// Clean stale temporary files and old (or all) cached snapshots
    Clean {
        /// Delete snapshot files older than this many days
        #[arg(long)]
        older_than_days: Option<u64>,
        /// Delete all snapshots, temp files, and history baselines
        #[arg(long)]
        all: bool,
    },
}

struct ProgressState {
    last_draw: Option<Instant>,
    drew_any: bool,
}

struct TerminalProgress {
    enabled: bool,
    is_zh: bool,
    state: Mutex<ProgressState>,
}

impl TerminalProgress {
    fn new(quiet: bool, locale: Locale) -> Self {
        Self {
            enabled: !quiet && io::stderr().is_terminal(),
            is_zh: locale.is_zh(),
            state: Mutex::new(ProgressState {
                last_draw: None,
                drew_any: false,
            }),
        }
    }

    fn update(&self, p: ScanProgress) {
        if !self.enabled {
            return;
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let now = Instant::now();
        if let Some(prev) = state.last_draw {
            if now.duration_since(prev) < Duration::from_millis(80) {
                return;
            }
        }
        state.last_draw = Some(now);
        state.drew_any = true;

        let path_snip = truncate_tail(&p.current_path, 48);
        let line = if self.is_zh {
            format!(
                "[disk-map] 扫描中: {} 目录 | {} 文件 | {} | {}",
                p.scanned_dirs,
                p.scanned_files,
                fmt_bytes(p.scanned_bytes),
                path_snip
            )
        } else {
            format!(
                "[disk-map] Scanning: {} dirs | {} files | {} | {}",
                p.scanned_dirs,
                p.scanned_files,
                fmt_bytes(p.scanned_bytes),
                path_snip
            )
        };
        let mut stderr = io::stderr().lock();
        let _ = write!(stderr, "\r\x1b[2K{}", line);
        let _ = stderr.flush();
    }

    fn clear(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.drew_any {
            let mut stderr = io::stderr().lock();
            let _ = write!(stderr, "\r\x1b[2K");
            let _ = stderr.flush();
            state.drew_any = false;
        }
    }
}

impl Drop for TerminalProgress {
    fn drop(&mut self) {
        self.clear();
    }
}

fn truncate_tail(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars <= 3 {
        return s.to_string();
    }
    let skip = count - (max_chars - 3);
    let tail: String = s.chars().skip(skip).collect();
    format!("...{}", tail)
}

fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create parent directory: {}", parent.display())
            })?;
        }
    }
    Ok(())
}

fn resolve_root(path: &Path, locale: Locale) -> Result<PathBuf> {
    fs::canonicalize(path).with_context(|| {
        if locale.is_zh() {
            format!("无法解析路径: {}", path.display())
        } else {
            format!("Failed to resolve path: {}", path.display())
        }
    })
}

fn warn_save_error(err: &str, locale: Locale) {
    if locale.is_zh() {
        eprintln!("[disk-map] 警告：保存快照缓存失败: {}", err);
    } else {
        eprintln!("[disk-map] Warning: failed to save snapshot cache: {}", err);
    }
}

fn warn_history_error(err: &str, locale: Locale, quiet: bool) {
    if quiet {
        return;
    }
    if locale.is_zh() {
        eprintln!("[disk-map] 警告：记录历史基线失败: {}", err);
    } else {
        eprintln!(
            "[disk-map] Warning: failed to record history baseline: {}",
            err
        );
    }
}

fn load_or_scan_snapshot(
    cache_dir: &Path,
    root: &Path,
    opts: &ScanOptions,
    locale: Locale,
    quiet: bool,
    record_history: bool,
) -> Result<ScanSnapshot> {
    let snap = if let Some(mut cached) = load_snapshot(cache_dir, root) {
        run_incremental_scan(&mut cached, opts, |_| {}).map_err(anyhow::Error::msg)?;
        cached
    } else {
        let progress = TerminalProgress::new(quiet, locale);
        let res = run_full_scan(root, opts, |p| progress.update(p)).map_err(anyhow::Error::msg);
        progress.clear();
        res?
    };

    if let Err(err) = save_snapshot(cache_dir, &snap) {
        warn_save_error(&err, locale);
    }
    if record_history {
        if let Err(err) =
            maybe_record_history_baseline(cache_dir, &snap, AUTO_HISTORY_INTERVAL_SECS)
        {
            warn_history_error(&err, locale, quiet);
        }
    }
    Ok(snap)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let locale = Locale::resolve(cli.lang);
    let cache_dir = cli.cache_dir.unwrap_or_else(default_cache_dir);
    let quiet = cli.quiet;

    match cli.command {
        Commands::Scan {
            path,
            full,
            include_cloud,
            no_summarize_small,
            no_cache,
            threads,
            top,
            max_depth,
            dir_threshold_mib,
            file_threshold_mib,
            format,
            output,
            stdout,
        } => {
            let root = resolve_root(&path, locale)?;
            let mut opts = ScanOptions {
                include_cloud,
                summarize_small: !no_summarize_small,
                ..ScanOptions::default()
            };
            if let Some(t) = threads {
                opts.threads = t.max(1);
            }

            let snap = if !full && !no_cache {
                if let Some(mut cached) = load_snapshot(&cache_dir, &root) {
                    run_incremental_scan(&mut cached, &opts, |_| {}).map_err(anyhow::Error::msg)?;
                    cached
                } else {
                    let progress = TerminalProgress::new(quiet, locale);
                    let res = run_full_scan(&root, &opts, |p| progress.update(p))
                        .map_err(anyhow::Error::msg);
                    progress.clear();
                    res?
                }
            } else {
                let progress = TerminalProgress::new(quiet, locale);
                let res =
                    run_full_scan(&root, &opts, |p| progress.update(p)).map_err(anyhow::Error::msg);
                progress.clear();
                res?
            };

            if !no_cache {
                if let Err(err) = save_snapshot(&cache_dir, &snap) {
                    warn_save_error(&err, locale);
                }
                if let Err(err) =
                    maybe_record_history_baseline(&cache_dir, &snap, AUTO_HISTORY_INTERVAL_SECS)
                {
                    warn_history_error(&err, locale, quiet);
                }
            }

            let rendered = match format {
                OutputFormat::Text => render_text(&snap, top, locale),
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
                ensure_parent_dir(&out_path)?;
                fs::write(&out_path, &rendered).with_context(|| {
                    if locale.is_zh() {
                        format!("写入输出文件失败: {}", out_path.display())
                    } else {
                        format!("Failed to write output file: {}", out_path.display())
                    }
                })?;
                if !quiet {
                    if locale.is_zh() {
                        eprintln!(
                            "[disk-map] 已写入 {} ({})",
                            out_path.display(),
                            fmt_bytes(rendered.len() as u64)
                        );
                    } else {
                        eprintln!(
                            "[disk-map] Wrote {} ({})",
                            out_path.display(),
                            fmt_bytes(rendered.len() as u64)
                        );
                    }
                }
                if stdout {
                    println!("{}", rendered);
                }
            } else {
                println!("{}", rendered);
            }
        }
        Commands::Refresh { target, root } => {
            let root_canon = resolve_root(&root, locale)?;
            let mut snap = load_snapshot(&cache_dir, &root_canon).with_context(|| {
                if locale.is_zh() {
                    format!("未找到 {} 的缓存快照，请先执行 scan", root_canon.display())
                } else {
                    format!(
                        "No cached snapshot found for {}; run `disk-map scan` first",
                        root_canon.display()
                    )
                }
            })?;
            let nid = refresh_subtree(&mut snap, &target).map_err(anyhow::Error::msg)?;
            save_snapshot(&cache_dir, &snap).map_err(anyhow::Error::msg)?;
            let node = &snap.nodes[nid as usize];
            if locale.is_zh() {
                println!(
                    "已局部刷新 {} ({})，耗时 {} ms",
                    snap.node_path(nid),
                    fmt_bytes(node.total_allocated_bytes),
                    snap.last_duration_ms
                );
            } else {
                println!(
                    "Refreshed {} ({}) in {} ms",
                    snap.node_path(nid),
                    fmt_bytes(node.total_allocated_bytes),
                    snap.last_duration_ms
                );
            }
        }
        Commands::Status { path, format } => {
            let root = resolve_root(&path, locale)?;
            let snap_opt = load_snapshot(&cache_dir, &root);
            match format {
                SimpleFormat::Json => {
                    if let Some(snap) = snap_opt {
                        let out = serde_json::json!({
                            "cached": true,
                            "root_path": snap.root_path,
                            "mode": snap.last_mode,
                            "duration_ms": snap.last_duration_ms,
                            "dirty_dirs": snap.last_dirty_dirs,
                            "total_allocated_bytes": snap.nodes[0].total_allocated_bytes,
                            "dirs": snap.nodes[0].total_dir_count + 1,
                            "files": snap.nodes[0].total_file_count,
                            "errors": snap.errors.len(),
                            "fsevent_id": snap.fsevent_id,
                            "scanned_at_unix": snap.scanned_at_unix,
                        });
                        println!("{}", serde_json::to_string_pretty(&out)?);
                    } else {
                        let out = serde_json::json!({
                            "cached": false,
                            "root_path": root.display().to_string(),
                        });
                        println!("{}", serde_json::to_string_pretty(&out)?);
                    }
                }
                SimpleFormat::Text => {
                    if let Some(snap) = snap_opt {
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
                    } else if locale.is_zh() {
                        println!("未找到 {} 的本地快照缓存", Path::new(&root).display());
                    } else {
                        println!("No local snapshot cache found for {}", root.display());
                    }
                }
            }
        }
        Commands::Search {
            query,
            path,
            limit,
            min_bytes,
            max_bytes,
            format,
        } => {
            if matches!((min_bytes, max_bytes), (Some(min), Some(max)) if min > max) {
                if locale.is_zh() {
                    bail!("--min-bytes 不能大于 --max-bytes");
                }
                bail!("--min-bytes cannot exceed --max-bytes");
            }
            let root = resolve_root(&path, locale)?;
            let snap = load_or_scan_snapshot(
                &cache_dir,
                &root,
                &ScanOptions::default(),
                locale,
                quiet,
                true,
            )?;
            let results = snap.search_nodes_by_size(&query, limit, min_bytes, max_bytes);
            match format {
                SimpleFormat::Json => {
                    let out = serde_json::json!({
                        "root_path": snap.root_path,
                        "query": query,
                        "count": results.len(),
                        "results": results,
                    });
                    println!("{}", serde_json::to_string_pretty(&out)?);
                }
                SimpleFormat::Text => {
                    println!("{}", render_search_text(&snap, &query, &results, locale));
                }
            }
        }
        Commands::Hotspots {
            path,
            limit,
            purpose,
            format,
        } => {
            let root = resolve_root(&path, locale)?;
            let snap = load_or_scan_snapshot(
                &cache_dir,
                &root,
                &ScanOptions::default(),
                locale,
                quiet,
                true,
            )?;
            let insights = collect_cleanup_insights(&snap, 0);
            let items = build_hotspot_items(&snap, &insights, limit, purpose);

            match format {
                SimpleFormat::Json => {
                    let out = serde_json::json!({
                        "root_path": snap.root_path,
                        "purpose": purpose.as_str(),
                        "total_allocated_bytes": snap.nodes[0].total_allocated_bytes,
                        "total_reclaimable_bytes": insights.total_reclaimable_bytes,
                        "count": items.len(),
                        "items": items.iter().map(hotspot_item_json).collect::<Vec<_>>(),
                        "insights": insights,
                    });
                    println!("{}", serde_json::to_string_pretty(&out)?);
                }
                SimpleFormat::Text => {
                    println!(
                        "{}",
                        render_hotspots_text(&snap, &items, &insights, purpose, locale)
                    );
                }
            }
        }
        Commands::Preflight { target, format } => {
            let preflight = inspect_trash_target(&target).map_err(anyhow::Error::msg)?;
            match format {
                SimpleFormat::Json => {
                    println!("{}", serde_json::to_string_pretty(&preflight)?);
                }
                SimpleFormat::Text => {
                    println!("{}", render_preflight_text(&preflight, locale));
                }
            }
        }
        Commands::Diff {
            path,
            baseline,
            pin,
            format,
        } => {
            let root = resolve_root(&path, locale)?;
            // Do not auto-record a fresh baseline during diff so comparisons stay accurate
            // and first-time callers get a clear "no baseline" message.
            let snap = load_or_scan_snapshot(
                &cache_dir,
                &root,
                &ScanOptions::default(),
                locale,
                quiet,
                false,
            )?;

            if let Some(label) = pin {
                let meta = pin_history_baseline(&cache_dir, &snap, Some(label))
                    .map_err(anyhow::Error::msg)?;
                match format {
                    SimpleFormat::Json => {
                        println!("{}", serde_json::to_string_pretty(&meta)?);
                    }
                    SimpleFormat::Text => {
                        println!("{}", render_pinned_baseline_text(&meta, locale));
                    }
                }
            } else {
                let loaded_baseline = if let Some(ref id) = baseline {
                    match load_history_baseline(&cache_dir, &root, id) {
                        Some(b) => Some(b),
                        None => {
                            if locale.is_zh() {
                                bail!("未找到指定的历史基线: {}", id);
                            } else {
                                bail!("History baseline not found: {}", id);
                            }
                        }
                    }
                } else {
                    let metas = list_history_baselines(&cache_dir, &root);
                    metas
                        .first()
                        .and_then(|m| load_history_baseline(&cache_dir, &root, &m.id))
                };

                let Some(base) = loaded_baseline else {
                    let msg = if locale.is_zh() {
                        "未找到该目录的历史基线。请先运行 `disk-map scan` 或 `disk-map diff --pin <label>` 创建基线。"
                    } else {
                        "No history baseline exists for this path yet. Run `disk-map scan` or `disk-map diff --pin <label>` first."
                    };
                    match format {
                        SimpleFormat::Json => {
                            let out = serde_json::json!({
                                "root_path": snap.root_path,
                                "baseline": serde_json::Value::Null,
                                "message": msg,
                            });
                            println!("{}", serde_json::to_string_pretty(&out)?);
                        }
                        SimpleFormat::Text => {
                            println!("{}", msg);
                        }
                    }
                    return Ok(());
                };

                let diff = compute_snapshot_diff(&snap, &base);
                match format {
                    SimpleFormat::Json => {
                        println!("{}", serde_json::to_string_pretty(&diff)?);
                    }
                    SimpleFormat::Text => {
                        println!("{}", render_diff_text(&diff, locale));
                    }
                }
            }
        }
        Commands::ExportHtml {
            path,
            output,
            max_depth,
        } => {
            let root = resolve_root(&path, locale)?;
            let snap = load_or_scan_snapshot(
                &cache_dir,
                &root,
                &ScanOptions::default(),
                locale,
                quiet,
                true,
            )?;
            let (vol, ledger) = measure_volume_and_ledger(
                &root,
                snap.nodes[0].total_allocated_bytes,
                !snap.errors.is_empty() || !snap.excluded_paths.is_empty(),
            );
            let view = snap.build_view_with_ledger(0, max_depth, vol, ledger);
            let html = render_offline_html(&view, locale.as_str());
            ensure_parent_dir(&output)?;
            fs::write(&output, &html).with_context(|| {
                if locale.is_zh() {
                    format!("写入离线 HTML 失败: {}", output.display())
                } else {
                    format!("Failed to write offline HTML: {}", output.display())
                }
            })?;
            if !quiet {
                if locale.is_zh() {
                    eprintln!(
                        "[disk-map] 已导出离线 HTML 至 {} ({})",
                        output.display(),
                        fmt_bytes(html.len() as u64)
                    );
                } else {
                    eprintln!(
                        "[disk-map] Exported offline HTML to {} ({})",
                        output.display(),
                        fmt_bytes(html.len() as u64)
                    );
                }
            }
        }
        Commands::Cache { action } => match action {
            CacheAction::List { format } => {
                let inventory = inspect_cache_dir(&cache_dir);
                match format {
                    SimpleFormat::Json => {
                        let out = serde_json::json!({
                            "cache_dir": cache_dir.display().to_string(),
                            "snapshot_count": inventory.snapshots.len(),
                            "snapshot_bytes": inventory.snapshot_bytes,
                            "history_root_count": inventory.history_roots.len(),
                            "history_baseline_count": inventory.history_baseline_count,
                            "history_bytes": inventory.history_bytes,
                            "temp_file_count": inventory.temp_file_count,
                            "temp_bytes": inventory.temp_bytes,
                            "total_bytes": inventory.total_bytes,
                            "snapshots": inventory.snapshots.iter().map(|s| {
                                serde_json::json!({
                                    "name": s.name,
                                    "path": s.path.display().to_string(),
                                    "size_bytes": s.size_bytes,
                                    "modified_unix": s.modified_unix,
                                })
                            }).collect::<Vec<_>>(),
                            "history_roots": inventory.history_roots.iter().map(|h| {
                                serde_json::json!({
                                    "id": h.id,
                                    "baseline_count": h.baseline_count,
                                    "total_bytes": h.total_bytes,
                                })
                            }).collect::<Vec<_>>(),
                        });
                        println!("{}", serde_json::to_string_pretty(&out)?);
                    }
                    SimpleFormat::Text => {
                        println!("{}", render_cache_list_text(&cache_dir, &inventory, locale));
                    }
                }
            }
            CacheAction::Clean {
                older_than_days,
                all,
            } => {
                let report = clean_cache_dir(&cache_dir, older_than_days, all);
                println!("{}", render_cache_clean_text(&cache_dir, &report, locale));
            }
        },
    }

    Ok(())
}

struct HotspotItem {
    key: String,
    name: String,
    path: String,
    relative_path: String,
    kind: TreeItemKind,
    allocated_bytes: u64,
    share_pct: f64,
    file_count: u64,
    purpose: PathPurpose,
}

fn hotspot_item_json(item: &HotspotItem) -> serde_json::Value {
    serde_json::json!({
        "key": item.key,
        "name": item.name,
        "path": item.path,
        "relative_path": item.relative_path,
        "kind": item.kind,
        "allocated_bytes": item.allocated_bytes,
        "share_pct": item.share_pct,
        "file_count": item.file_count,
        "purpose": item.purpose,
    })
}

fn build_hotspot_items(
    snap: &ScanSnapshot,
    insights: &CleanupInsights,
    limit: usize,
    purpose: PurposeFilter,
) -> Vec<HotspotItem> {
    let total_bytes = snap
        .nodes
        .first()
        .map(|n| n.total_allocated_bytes)
        .unwrap_or(0)
        .max(1) as f64;

    if purpose == PurposeFilter::All {
        return snap
            .collect_deep_culprits(0, limit)
            .into_iter()
            .map(|c: DeepCulprit| HotspotItem {
                key: c.key,
                name: c.name,
                path: c.path,
                relative_path: c.relative_path,
                kind: c.kind,
                allocated_bytes: c.allocated_bytes,
                share_pct: c.share_pct,
                file_count: c.file_count,
                purpose: c.purpose,
            })
            .collect();
    }

    let mut items: Vec<HotspotItem> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    // First pull deduplicated outermost candidates from CleanupInsights when applicable.
    let insight_group_id = match purpose {
        PurposeFilter::Cache => Some("rebuildable_cache"),
        PurposeFilter::Build => Some("build_output"),
        PurposeFilter::Model => Some("model_weights"),
        PurposeFilter::App | PurposeFilter::All => None,
    };

    if let Some(gid) = insight_group_id {
        if let Some(group) = insights.groups.iter().find(|g| g.id == gid) {
            for it in &group.items {
                if seen_paths.insert(it.path.clone()) {
                    items.push(HotspotItem {
                        key: it.key.clone(),
                        name: it.name.clone(),
                        path: it.path.clone(),
                        relative_path: it.relative_path.clone(),
                        kind: it.kind.clone(),
                        allocated_bytes: it.allocated_bytes,
                        share_pct: (it.allocated_bytes as f64 / total_bytes) * 100.0,
                        file_count: it.file_count,
                        purpose: it.purpose,
                    });
                }
            }
        }
    }

    // Supplement from deep culprits (essential for `--purpose app` and any items below insight thresholds).
    let culprits = snap.collect_deep_culprits(0, limit.max(200));
    for c in culprits {
        if !purpose.matches(c.purpose) {
            continue;
        }
        // Skip paths nested under an already-selected outermost insight root.
        let nested_in_seen = seen_paths.iter().any(|existing| {
            c.path == *existing
                || c.path
                    .strip_prefix(existing.as_str())
                    .map(|rest| rest.starts_with('/'))
                    .unwrap_or(false)
        });
        if nested_in_seen {
            continue;
        }
        seen_paths.insert(c.path.clone());
        items.push(HotspotItem {
            key: c.key,
            name: c.name,
            path: c.path,
            relative_path: c.relative_path,
            kind: c.kind,
            allocated_bytes: c.allocated_bytes,
            share_pct: c.share_pct,
            file_count: c.file_count,
            purpose: c.purpose,
        });
    }

    items.sort_unstable_by(|a, b| {
        b.allocated_bytes
            .cmp(&a.allocated_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    items.truncate(limit);
    items
}

struct CachedSnapshotInfo {
    name: String,
    path: PathBuf,
    size_bytes: u64,
    modified_unix: i64,
}

struct HistoryRootInfo {
    id: String,
    baseline_count: usize,
    total_bytes: u64,
}

struct CacheInventory {
    snapshots: Vec<CachedSnapshotInfo>,
    snapshot_bytes: u64,
    history_roots: Vec<HistoryRootInfo>,
    history_baseline_count: usize,
    history_bytes: u64,
    temp_file_count: usize,
    temp_bytes: u64,
    total_bytes: u64,
}

fn system_time_to_unix(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn inspect_cache_dir(cache_dir: &Path) -> CacheInventory {
    let mut snapshots = Vec::new();
    let mut snapshot_bytes = 0u64;
    let mut temp_file_count = 0usize;
    let mut temp_bytes = 0u64;

    if let Ok(entries) = fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let size = meta.len();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let name = entry.file_name().to_string_lossy().into_owned();
            if ext == "bin" && name.starts_with("snap-") {
                let modified_unix = meta.modified().map(system_time_to_unix).unwrap_or(0);
                snapshot_bytes = snapshot_bytes.saturating_add(size);
                snapshots.push(CachedSnapshotInfo {
                    name,
                    path,
                    size_bytes: size,
                    modified_unix,
                });
            } else if ext == "tmp" {
                temp_file_count += 1;
                temp_bytes = temp_bytes.saturating_add(size);
            }
        }
    }
    snapshots.sort_unstable_by(|a, b| {
        b.modified_unix
            .cmp(&a.modified_unix)
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut history_roots = Vec::new();
    let mut history_baseline_count = 0usize;
    let mut history_bytes = 0u64;

    let history_dir = cache_dir.join("history");
    if let Ok(root_dirs) = fs::read_dir(&history_dir) {
        for entry in root_dirs.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let id = entry.file_name().to_string_lossy().into_owned();
            let mut count = 0usize;
            let mut bytes = 0u64;
            if let Ok(files) = fs::read_dir(&path) {
                for f in files.flatten() {
                    let fpath = f.path();
                    let Ok(fmeta) = f.metadata() else {
                        continue;
                    };
                    if !fmeta.is_file() {
                        continue;
                    }
                    let fsize = fmeta.len();
                    let ext = fpath.extension().and_then(|e| e.to_str()).unwrap_or("");
                    if ext == "hsnap" {
                        count += 1;
                        bytes = bytes.saturating_add(fsize);
                    } else if ext == "tmp" {
                        temp_file_count += 1;
                        temp_bytes = temp_bytes.saturating_add(fsize);
                    }
                }
            }
            if count > 0 {
                history_baseline_count += count;
                history_bytes = history_bytes.saturating_add(bytes);
                history_roots.push(HistoryRootInfo {
                    id,
                    baseline_count: count,
                    total_bytes: bytes,
                });
            }
        }
    }
    history_roots.sort_unstable_by_key(|a| std::cmp::Reverse(a.total_bytes));

    let total_bytes = snapshot_bytes
        .saturating_add(history_bytes)
        .saturating_add(temp_bytes);

    CacheInventory {
        snapshots,
        snapshot_bytes,
        history_roots,
        history_baseline_count,
        history_bytes,
        temp_file_count,
        temp_bytes,
        total_bytes,
    }
}

struct CacheCleanReport {
    deleted_snapshots: usize,
    deleted_history: usize,
    deleted_temp: usize,
    freed_bytes: u64,
}

fn clean_cache_dir(cache_dir: &Path, older_than_days: Option<u64>, all: bool) -> CacheCleanReport {
    let mut report = CacheCleanReport {
        deleted_snapshots: 0,
        deleted_history: 0,
        deleted_temp: 0,
        freed_bytes: 0,
    };

    let now = SystemTime::now();
    let cutoff = older_than_days.map(|days| Duration::from_secs(days.saturating_mul(86_400)));

    if let Ok(entries) = fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let size = meta.len();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let name = entry.file_name().to_string_lossy().into_owned();

            if ext == "tmp" {
                if fs::remove_file(&path).is_ok() {
                    report.deleted_temp += 1;
                    report.freed_bytes = report.freed_bytes.saturating_add(size);
                }
            } else if ext == "bin" && name.starts_with("snap-") {
                let should_delete = if all {
                    true
                } else if let Some(max_age) = cutoff {
                    meta.modified()
                        .ok()
                        .and_then(|m| now.duration_since(m).ok())
                        .map(|age| age >= max_age)
                        .unwrap_or(false)
                } else {
                    false
                };
                if should_delete && fs::remove_file(&path).is_ok() {
                    report.deleted_snapshots += 1;
                    report.freed_bytes = report.freed_bytes.saturating_add(size);
                }
            }
        }
    }

    let history_dir = cache_dir.join("history");
    if let Ok(root_dirs) = fs::read_dir(&history_dir) {
        for entry in root_dirs.flatten() {
            let dir_path = entry.path();
            if !dir_path.is_dir() {
                continue;
            }
            if let Ok(files) = fs::read_dir(&dir_path) {
                for f in files.flatten() {
                    let fpath = f.path();
                    let Ok(fmeta) = f.metadata() else {
                        continue;
                    };
                    if !fmeta.is_file() {
                        continue;
                    }
                    let fsize = fmeta.len();
                    let ext = fpath.extension().and_then(|e| e.to_str()).unwrap_or("");
                    if ext == "tmp" {
                        if fs::remove_file(&fpath).is_ok() {
                            report.deleted_temp += 1;
                            report.freed_bytes = report.freed_bytes.saturating_add(fsize);
                        }
                    } else if ext == "hsnap" && all && fs::remove_file(&fpath).is_ok() {
                        report.deleted_history += 1;
                        report.freed_bytes = report.freed_bytes.saturating_add(fsize);
                    }
                }
            }
            if all {
                let _ = fs::remove_dir(&dir_path);
            }
        }
        if all {
            let _ = fs::remove_dir(&history_dir);
        }
    }

    report
}

fn purpose_label(purpose: PathPurpose, locale: Locale) -> &'static str {
    if locale.is_zh() {
        match purpose {
            PathPurpose::RebuildableCache => "可重建缓存",
            PathPurpose::BuildOutput => "构建产物",
            PathPurpose::AppData => "应用数据",
            PathPurpose::ModelWeights => "模型权重",
            PathPurpose::General => "常规数据",
        }
    } else {
        match purpose {
            PathPurpose::RebuildableCache => "cache",
            PathPurpose::BuildOutput => "build",
            PathPurpose::AppData => "app_data",
            PathPurpose::ModelWeights => "model_weights",
            PathPurpose::General => "general",
        }
    }
}

fn kind_tag(kind: &TreeItemKind) -> &'static str {
    match kind {
        TreeItemKind::Directory => "dir",
        TreeItemKind::File => "file",
        TreeItemKind::Summary => "sum",
    }
}

fn render_text(snap: &ScanSnapshot, top: usize, locale: Locale) -> String {
    let root = &snap.nodes[0];
    let mut lines = if locale.is_zh() {
        let mode_label = match snap.last_mode {
            ScanMode::Full => "全量扫描",
            ScanMode::Incremental => "增量刷新",
            ScanMode::SubtreeRefresh => "局部刷新",
        };
        vec![format!(
            "[disk-map] {} | {} | 耗时 {} ms | 变动目录 {} | 总计 {} ({} 目录, {} 文件, {} 无法访问)",
            mode_label,
            snap.root_path,
            snap.last_duration_ms,
            snap.last_dirty_dirs,
            fmt_bytes(root.total_allocated_bytes),
            root.total_dir_count + 1,
            root.total_file_count,
            snap.errors.len()
        )]
    } else {
        let mode_label = match snap.last_mode {
            ScanMode::Full => "Full scan",
            ScanMode::Incremental => "Incremental",
            ScanMode::SubtreeRefresh => "Subtree refresh",
        };
        vec![format!(
            "[disk-map] {} | {} | {} ms | {} dirty dirs | total {} ({} dirs, {} files, {} errors)",
            mode_label,
            snap.root_path,
            snap.last_duration_ms,
            snap.last_dirty_dirs,
            fmt_bytes(root.total_allocated_bytes),
            root.total_dir_count + 1,
            root.total_file_count,
            snap.errors.len()
        )]
    };

    lines.push(String::new());
    lines.push(if locale.is_zh() {
        format!("Top {} 子目录:", top)
    } else {
        format!("Top {} subdirectories:", top)
    });
    for &cid in root.children.iter().take(top) {
        let c = &snap.nodes[cid as usize];
        if !c.alive {
            continue;
        }
        let flag = if c.complete {
            ""
        } else if locale.is_zh() {
            " (部分)"
        } else {
            " (partial)"
        };
        lines.push(format!(
            "  {:>10}  {}{}",
            fmt_bytes(c.total_allocated_bytes),
            c.name,
            flag
        ));
    }
    if !root.top_files.is_empty() {
        lines.push(String::new());
        lines.push(if locale.is_zh() {
            "根目录大文件:".to_string()
        } else {
            "Largest root files:".to_string()
        });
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

fn render_search_text(
    snap: &ScanSnapshot,
    query: &str,
    results: &[SearchResult],
    locale: Locale,
) -> String {
    let mut lines = Vec::new();
    if locale.is_zh() {
        lines.push(format!(
            "[disk-map] 搜索 \"{}\" @ {} — 共 {} 条匹配",
            query,
            snap.root_path,
            results.len()
        ));
    } else {
        lines.push(format!(
            "[disk-map] Search \"{}\" @ {} — {} match(es)",
            query,
            snap.root_path,
            results.len()
        ));
    }
    if results.is_empty() {
        lines.push(if locale.is_zh() {
            "  (无匹配项)".to_string()
        } else {
            "  (no matches)".to_string()
        });
        return lines.join("\n");
    }
    for hit in results {
        lines.push(format!(
            "  {:>10}  [{:<4}]  {}",
            fmt_bytes(hit.allocated_bytes),
            kind_tag(&hit.kind),
            hit.path
        ));
    }
    lines.join("\n")
}

fn render_hotspots_text(
    snap: &ScanSnapshot,
    items: &[HotspotItem],
    insights: &CleanupInsights,
    purpose: PurposeFilter,
    locale: Locale,
) -> String {
    let mut lines = Vec::new();
    let total_bytes = snap.nodes[0].total_allocated_bytes;
    if locale.is_zh() {
        lines.push(format!(
            "[disk-map] 空间热点 (filter={}) | {} | 总计 {} | 估算可清理 {}",
            purpose.as_str(),
            snap.root_path,
            fmt_bytes(total_bytes),
            fmt_bytes(insights.total_reclaimable_bytes)
        ));
    } else {
        lines.push(format!(
            "[disk-map] Hotspots (filter={}) | {} | total {} | est. reclaimable {}",
            purpose.as_str(),
            snap.root_path,
            fmt_bytes(total_bytes),
            fmt_bytes(insights.total_reclaimable_bytes)
        ));
    }

    if items.is_empty() {
        lines.push(if locale.is_zh() {
            "  (未找到符合条件的热点项)".to_string()
        } else {
            "  (no matching hotspots found)".to_string()
        });
    } else {
        for item in items {
            let rel = if item.relative_path.is_empty() {
                item.path.as_str()
            } else {
                item.relative_path.as_str()
            };
            lines.push(format!(
                "  {:>10} ({:>5.1}%)  [{:<4}] [{}]  {}",
                fmt_bytes(item.allocated_bytes),
                item.share_pct,
                kind_tag(&item.kind),
                purpose_label(item.purpose, locale),
                rel
            ));
        }
    }

    if purpose == PurposeFilter::All {
        lines.push(String::new());
        lines.push(if locale.is_zh() {
            "清理洞察分组:".to_string()
        } else {
            "Cleanup insight groups:".to_string()
        });
        for g in &insights.groups {
            if g.item_count == 0 {
                continue;
            }
            lines.push(format!(
                "  {:<20} {:>10}  ({} items, risk={})",
                g.id,
                fmt_bytes(g.total_bytes),
                g.item_count,
                g.risk
            ));
        }
    }

    lines.join("\n")
}

fn render_preflight_text(p: &TrashPreflight, locale: Locale) -> String {
    let mut lines = Vec::new();
    let kind_str = if p.is_dir {
        if locale.is_zh() {
            "目录"
        } else {
            "directory"
        }
    } else if locale.is_zh() {
        "文件"
    } else {
        "file"
    };

    if locale.is_zh() {
        lines.push(format!("[disk-map] 删除前安全预检: {}", p.path));
        lines.push(format!(
            "  类型: {} | 用途分类: {}",
            kind_str,
            purpose_label(p.purpose, locale)
        ));
        lines.push(format!(
            "  文件数: {} | 占用空间: {} | 逻辑大小: {}",
            p.file_count,
            fmt_bytes(p.allocated_bytes),
            fmt_bytes(p.logical_bytes)
        ));
        if p.hardlinked_files > 0 {
            lines.push(format!(
                "  注意: 发现 {} 个硬链接文件，删除后其他链接仍占用磁盘空间",
                p.hardlinked_files
            ));
        }
        if p.sparse_files > 0 {
            lines.push(format!("  注意: 发现 {} 个稀疏文件", p.sparse_files));
        }
        if p.partial_inspection {
            lines.push("  注意: 目标条目过多或超时，预检结果为部分抽样".to_string());
        }
        if p.lsof_checked {
            if p.active_handles.is_empty() {
                lines.push("  活跃进程句柄: 无".to_string());
            } else {
                lines.push(format!(
                    "  警告: 发现 {} 个活跃进程正在占用该路径:",
                    p.active_handles.len()
                ));
                for h in &p.active_handles {
                    lines.push(format!("    PID {:<7} {:<16} {}", h.pid, h.command, h.path));
                }
            }
        } else {
            lines.push("  活跃进程句柄: 未检查 (lsof 不可用或超时)".to_string());
        }
    } else {
        lines.push(format!("[disk-map] Deletion preflight: {}", p.path));
        lines.push(format!(
            "  kind: {} | purpose: {}",
            kind_str,
            purpose_label(p.purpose, locale)
        ));
        lines.push(format!(
            "  files: {} | allocated: {} | logical: {}",
            p.file_count,
            fmt_bytes(p.allocated_bytes),
            fmt_bytes(p.logical_bytes)
        ));
        if p.hardlinked_files > 0 {
            lines.push(format!(
                "  warning: {} hardlinked file(s) detected; space stays allocated until all links are removed",
                p.hardlinked_files
            ));
        }
        if p.sparse_files > 0 {
            lines.push(format!(
                "  note: {} sparse file(s) detected",
                p.sparse_files
            ));
        }
        if p.partial_inspection {
            lines.push("  note: partial inspection (entry limit or timeout reached)".to_string());
        }
        if p.lsof_checked {
            if p.active_handles.is_empty() {
                lines.push("  active_handles: none".to_string());
            } else {
                lines.push(format!(
                    "  warning: {} active open handle(s) detected:",
                    p.active_handles.len()
                ));
                for h in &p.active_handles {
                    lines.push(format!("    PID {:<7} {:<16} {}", h.pid, h.command, h.path));
                }
            }
        } else {
            lines.push("  active_handles: not checked (lsof unavailable or timed out)".to_string());
        }
    }

    lines.join("\n")
}

fn render_pinned_baseline_text(meta: &HistoryBaselineMeta, locale: Locale) -> String {
    let label = meta.label.as_deref().unwrap_or("-");
    if locale.is_zh() {
        format!(
            "[disk-map] 已固定历史基线 {}\n  标签: {}\n  路径: {}\n  总计: {} ({} 个目录)",
            meta.id,
            label,
            meta.root_path,
            fmt_bytes(meta.total_bytes),
            meta.dir_count
        )
    } else {
        format!(
            "[disk-map] Pinned history baseline {}\n  label: {}\n  root: {}\n  total: {} ({} dirs)",
            meta.id,
            label,
            meta.root_path,
            fmt_bytes(meta.total_bytes),
            meta.dir_count
        )
    }
}

fn render_diff_text(diff: &SnapshotDiff, locale: Locale) -> String {
    let mut lines = Vec::new();
    let label = diff.baseline.label.as_deref().unwrap_or("-");
    if locale.is_zh() {
        lines.push(format!(
            "[disk-map] 空间变化对比 | 基线 {} (标签: {})",
            diff.baseline.id, label
        ));
        lines.push(format!(
            "  基线总计: {} -> 当前总计: {} | 净变化: {}",
            fmt_bytes(diff.baseline_total_bytes),
            fmt_bytes(diff.current_total_bytes),
            fmt_signed_bytes(diff.net_delta_bytes)
        ));
    } else {
        lines.push(format!(
            "[disk-map] Disk diff | baseline {} (label: {})",
            diff.baseline.id, label
        ));
        lines.push(format!(
            "  baseline: {} -> current: {} | net delta: {}",
            fmt_bytes(diff.baseline_total_bytes),
            fmt_bytes(diff.current_total_bytes),
            fmt_signed_bytes(diff.net_delta_bytes)
        ));
    }

    lines.push(String::new());
    lines.push(if locale.is_zh() {
        format!("增长最多 ({}):", diff.top_grown.len())
    } else {
        format!("Top Grown ({}):", diff.top_grown.len())
    });
    if diff.top_grown.is_empty() {
        lines.push(if locale.is_zh() {
            "  (无显著增长)".to_string()
        } else {
            "  (none)".to_string()
        });
    } else {
        for e in diff.top_grown.iter().take(20) {
            let rel = if e.relative_path.is_empty() {
                e.path.as_str()
            } else {
                e.relative_path.as_str()
            };
            lines.push(format!(
                "  {:>11}  [{}]  {}  ({} -> {})",
                fmt_signed_bytes(e.delta_bytes),
                purpose_label(e.purpose, locale),
                rel,
                fmt_bytes(e.baseline_bytes),
                fmt_bytes(e.current_bytes)
            ));
        }
    }

    lines.push(String::new());
    lines.push(if locale.is_zh() {
        format!("缩减最多 ({}):", diff.top_shrunk.len())
    } else {
        format!("Top Shrunk ({}):", diff.top_shrunk.len())
    });
    if diff.top_shrunk.is_empty() {
        lines.push(if locale.is_zh() {
            "  (无显著缩减)".to_string()
        } else {
            "  (none)".to_string()
        });
    } else {
        for e in diff.top_shrunk.iter().take(20) {
            let rel = if e.relative_path.is_empty() {
                e.path.as_str()
            } else {
                e.relative_path.as_str()
            };
            lines.push(format!(
                "  {:>11}  [{}]  {}  ({} -> {})",
                fmt_signed_bytes(e.delta_bytes),
                purpose_label(e.purpose, locale),
                rel,
                fmt_bytes(e.baseline_bytes),
                fmt_bytes(e.current_bytes)
            ));
        }
    }

    if !diff.moved_dirs.is_empty() {
        lines.push(String::new());
        lines.push(if locale.is_zh() {
            format!("已移动/重命名目录 (同 inode, {}):", diff.moved_dirs.len())
        } else {
            format!("Moved / Renamed (same inode, {}):", diff.moved_dirs.len())
        });
        for mv in diff.moved_dirs.iter().take(20) {
            lines.push(format!(
                "  {:>10}  {} -> {}",
                fmt_bytes(mv.allocated_bytes),
                mv.from_path,
                mv.to_path
            ));
        }
    }

    lines.join("\n")
}

fn render_cache_list_text(cache_dir: &Path, inv: &CacheInventory, locale: Locale) -> String {
    let mut lines = Vec::new();
    if locale.is_zh() {
        lines.push(format!("[disk-map] 缓存目录: {}", cache_dir.display()));
        lines.push(format!(
            "  总计占用: {} | 快照: {} 个 ({}) | 历史基线: {} 个 ({}) | 临时文件: {} 个 ({})",
            fmt_bytes(inv.total_bytes),
            inv.snapshots.len(),
            fmt_bytes(inv.snapshot_bytes),
            inv.history_baseline_count,
            fmt_bytes(inv.history_bytes),
            inv.temp_file_count,
            fmt_bytes(inv.temp_bytes)
        ));
    } else {
        lines.push(format!("[disk-map] Cache dir: {}", cache_dir.display()));
        lines.push(format!(
            "  total: {} | snapshots: {} ({}) | history baselines: {} ({}) | temp files: {} ({})",
            fmt_bytes(inv.total_bytes),
            inv.snapshots.len(),
            fmt_bytes(inv.snapshot_bytes),
            inv.history_baseline_count,
            fmt_bytes(inv.history_bytes),
            inv.temp_file_count,
            fmt_bytes(inv.temp_bytes)
        ));
    }

    if !inv.snapshots.is_empty() {
        lines.push(String::new());
        lines.push(if locale.is_zh() {
            "快照文件:".to_string()
        } else {
            "Snapshots:".to_string()
        });
        for s in &inv.snapshots {
            lines.push(format!("  {:>10}  {}", fmt_bytes(s.size_bytes), s.name));
        }
    }

    if !inv.history_roots.is_empty() {
        lines.push(String::new());
        lines.push(if locale.is_zh() {
            "历史基线目录:".to_string()
        } else {
            "History baseline buckets:".to_string()
        });
        for h in &inv.history_roots {
            lines.push(format!(
                "  {:>10}  {} ({} baselines)",
                fmt_bytes(h.total_bytes),
                h.id,
                h.baseline_count
            ));
        }
    }

    lines.join("\n")
}

fn render_cache_clean_text(cache_dir: &Path, report: &CacheCleanReport, locale: Locale) -> String {
    if locale.is_zh() {
        format!(
            "[disk-map] 已清理缓存目录 {}\n  删除快照: {} | 删除历史基线: {} | 删除临时文件: {} | 释放空间: {}",
            cache_dir.display(),
            report.deleted_snapshots,
            report.deleted_history,
            report.deleted_temp,
            fmt_bytes(report.freed_bytes)
        )
    } else {
        format!(
            "[disk-map] Cleaned cache dir {}\n  deleted snapshots: {} | deleted history: {} | deleted temp: {} | freed: {}",
            cache_dir.display(),
            report.deleted_snapshots,
            report.deleted_history,
            report.deleted_temp,
            fmt_bytes(report.freed_bytes)
        )
    }
}

fn fmt_signed_bytes(delta: i64) -> String {
    let abs = delta.unsigned_abs();
    if delta > 0 {
        format!("+{}", fmt_bytes(abs))
    } else if delta < 0 {
        format!("-{}", fmt_bytes(abs))
    } else {
        "0 B".to_string()
    }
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
