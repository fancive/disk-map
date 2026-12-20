use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "disk-map-cli-e2e-{}-{}-{}-{}",
            prefix,
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        Self { path: dir }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn cli_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_disk-map"))
}

fn write_bytes(path: &Path, size: usize) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    let mut f = File::create(path).expect("create file");
    let buf = vec![0x5Au8; size];
    f.write_all(&buf).expect("write bytes");
    f.sync_all().expect("sync file");
}

fn assert_ok(out: &Output, context: &str) {
    assert!(
        out.status.success(),
        "{} failed (status={:?})\nstdout:\n{}\nstderr:\n{}",
        context,
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn version_flag_exits_zero_and_prints_binary_name() {
    let out = cli_cmd().arg("--version").output().expect("run --version");
    assert_ok(&out, "disk-map --version");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.starts_with("disk-map "),
        "expected stdout to start with 'disk-map ', got: {}",
        stdout
    );
}

#[test]
fn scan_json_output_file_keeps_stdout_empty_and_audit_json_is_compat() {
    let fixture = TestDir::new("scan-fixture");
    let cache = TestDir::new("scan-cache");
    let out_dir = TestDir::new("scan-out");

    write_bytes(&fixture.path().join("alpha/data.bin"), 128 * 1024);
    write_bytes(&fixture.path().join("beta/notes.txt"), 32 * 1024);

    // 1. `--output` without `--stdout` writes valid ViewPayload JSON and leaves stdout empty!
    let json_path = out_dir.path().join("view.json");
    let out = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "scan",
            fixture.path().to_str().unwrap(),
            "--threads",
            "2",
            "--format",
            "json",
            "--output",
            json_path.to_str().unwrap(),
        ])
        .output()
        .expect("run scan --format json --output");
    assert_ok(&out, "scan --format json --output");
    assert!(
        out.stdout.is_empty(),
        "stdout must be completely empty when --output is used without --stdout, got: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("Wrote"),
        "expected confirmation on stderr, got: {}",
        stderr
    );

    let json_raw = fs::read_to_string(&json_path).expect("read view.json");
    let parsed: Value = serde_json::from_str(&json_raw).expect("parse view.json");
    assert_eq!(parsed["current_node_id"].as_u64(), Some(0));
    assert!(parsed["current_allocated_bytes"].as_u64().unwrap_or(0) >= 160 * 1024);

    // 2. `--output` WITH `--stdout` and `--quiet` writes to both file and stdout, suppressing stderr.
    let json_path2 = out_dir.path().join("view2.json");
    let out_stdout = cli_cmd()
        .args([
            "--lang",
            "en",
            "--quiet",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "scan",
            fixture.path().to_str().unwrap(),
            "--format",
            "json",
            "--output",
            json_path2.to_str().unwrap(),
            "--stdout",
        ])
        .output()
        .expect("run scan --output --stdout --quiet");
    assert_ok(&out_stdout, "scan --output --stdout --quiet");
    assert!(
        out_stdout.stderr.is_empty(),
        "expected empty stderr with --quiet, got: {}",
        String::from_utf8_lossy(&out_stdout.stderr)
    );
    let stdout_val: Value =
        serde_json::from_slice(&out_stdout.stdout).expect("stdout must contain valid JSON");
    assert_eq!(stdout_val["current_node_id"].as_u64(), Some(0));
    assert!(json_path2.exists());

    // 3. `--format audit-json` preserves 100% backward compatibility.
    let audit_out = cli_cmd()
        .args([
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "scan",
            fixture.path().to_str().unwrap(),
            "--format",
            "audit-json",
            "--dir-threshold-mib",
            "0",
            "--file-threshold-mib",
            "0",
        ])
        .output()
        .expect("run scan --format audit-json");
    assert_ok(&audit_out, "scan --format audit-json");
    let audit_val: Value =
        serde_json::from_slice(&audit_out.stdout).expect("parse audit-json output");
    assert_eq!(audit_val["kind"].as_str(), Some("disk-cleanup-audit"));
    assert!(
        !audit_val["root_children"]
            .as_array()
            .map(|a| a.is_empty())
            .unwrap_or(true),
        "expected non-empty root_children in audit-json"
    );
}

#[test]
fn search_hotspots_and_preflight_work_end_to_end() {
    let fixture = TestDir::new("analysis-fixture");
    let cache = TestDir::new("analysis-cache");

    // Populate diverse PathPurpose directories.
    write_bytes(
        &fixture.path().join("Library/Caches/Homebrew/pkg.tar"),
        192 * 1024,
    );
    write_bytes(
        &fixture.path().join("project/target/release/app.bin"),
        256 * 1024,
    );
    write_bytes(&fixture.path().join("ai/models/qwen.gguf"), 320 * 1024);
    write_bytes(
        &fixture
            .path()
            .join("Library/Application Support/Slack/state.bin"),
        160 * 1024,
    );

    // Search JSON
    let search_out = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "search",
            "homebrew pkg",
            fixture.path().to_str().unwrap(),
            "--limit",
            "10",
            "--format",
            "json",
        ])
        .output()
        .expect("run search");
    assert_ok(&search_out, "disk-map search");
    let search_val: Value = serde_json::from_slice(&search_out.stdout).expect("parse search JSON");
    assert_eq!(search_val["count"].as_u64(), Some(1));
    assert_eq!(search_val["results"][0]["name"].as_str(), Some("pkg.tar"));

    let filtered = cli_cmd()
        .args([
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "search",
            "type:file >170KB <220K",
            fixture.path().to_str().unwrap(),
            "--limit",
            "1",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert_ok(&filtered, "disk-map search with filters");
    let result: Value = serde_json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(result["results"][0]["name"], "pkg.tar");

    let bytes = search_val["results"][0]["allocated_bytes"]
        .as_u64()
        .unwrap()
        .to_string();
    let bounded = |min: &str, max: &str| {
        cli_cmd()
            .args([
                "--cache-dir",
                cache.path().to_str().unwrap(),
                "search",
                "",
                fixture.path().to_str().unwrap(),
                "--limit",
                "1",
                "--min-bytes",
                min,
                "--max-bytes",
                max,
                "--format",
                "json",
            ])
            .output()
            .expect("run bounded search")
    };
    let exact = bounded(&bytes, &bytes);
    assert_ok(&exact, "size-only search");
    let parsed: Value = serde_json::from_slice(&exact.stdout).unwrap();
    assert_eq!(parsed["count"], 1);
    assert_eq!(
        parsed["results"][0]["allocated_bytes"]
            .as_u64()
            .unwrap()
            .to_string(),
        bytes
    );
    assert!(!bounded("2", "1").status.success());

    // Hotspots (all)
    let hs_all = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "hotspots",
            fixture.path().to_str().unwrap(),
            "--purpose",
            "all",
            "--format",
            "json",
        ])
        .output()
        .expect("run hotspots all");
    assert_ok(&hs_all, "disk-map hotspots --purpose all");
    let hs_all_val: Value = serde_json::from_slice(&hs_all.stdout).expect("parse hotspots all");
    assert!(hs_all_val["total_reclaimable_bytes"].as_u64().unwrap_or(0) > 0);
    assert!(hs_all_val["count"].as_u64().unwrap_or(0) >= 3);

    // Hotspots filtered by cache
    let hs_cache = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "hotspots",
            fixture.path().to_str().unwrap(),
            "--purpose",
            "cache",
            "--format",
            "json",
        ])
        .output()
        .expect("run hotspots cache");
    assert_ok(&hs_cache, "disk-map hotspots --purpose cache");
    let hs_cache_val: Value =
        serde_json::from_slice(&hs_cache.stdout).expect("parse hotspots cache");
    let cache_items = hs_cache_val["items"].as_array().expect("items array");
    assert!(!cache_items.is_empty());
    assert!(cache_items
        .iter()
        .all(|i| i["purpose"].as_str() == Some("rebuildable_cache")));

    // Hotspots filtered by model
    let hs_model = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "hotspots",
            fixture.path().to_str().unwrap(),
            "--purpose",
            "model",
            "--format",
            "json",
        ])
        .output()
        .expect("run hotspots model");
    assert_ok(&hs_model, "disk-map hotspots --purpose model");
    let hs_model_val: Value =
        serde_json::from_slice(&hs_model.stdout).expect("parse hotspots model");
    let model_items = hs_model_val["items"].as_array().expect("items array");
    assert!(!model_items.is_empty());
    assert!(model_items
        .iter()
        .all(|i| i["purpose"].as_str() == Some("model_weights")));

    // Hotspots filtered by app
    let hs_app = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "hotspots",
            fixture.path().to_str().unwrap(),
            "--purpose",
            "app",
            "--format",
            "json",
        ])
        .output()
        .expect("run hotspots app");
    assert_ok(&hs_app, "disk-map hotspots --purpose app");
    let hs_app_val: Value = serde_json::from_slice(&hs_app.stdout).expect("parse hotspots app");
    let app_items = hs_app_val["items"].as_array().expect("items array");
    assert!(!app_items.is_empty());
    assert!(app_items
        .iter()
        .all(|i| i["purpose"].as_str() == Some("app_data")));

    // Preflight with hardlink + active open handle
    let pf_dir = fixture.path().join("preflight_target");
    let f1 = pf_dir.join("active.bin");
    let f2 = pf_dir.join("active_hl.bin");
    write_bytes(&f1, 64 * 1024);
    fs::hard_link(&f1, &f2).expect("create hardlink");
    let _open_file = File::open(&f1).expect("open file handle");

    let pf_out = cli_cmd()
        .args([
            "--lang",
            "en",
            "preflight",
            pf_dir.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .expect("run preflight json");
    assert_ok(&pf_out, "disk-map preflight --format json");
    let pf_val: Value = serde_json::from_slice(&pf_out.stdout).expect("parse preflight JSON");
    assert_eq!(pf_val["is_dir"].as_bool(), Some(true));
    assert_eq!(pf_val["file_count"].as_u64(), Some(2));
    assert!(pf_val["hardlinked_files"].as_u64().unwrap_or(0) >= 1);

    // Also test text output mode
    let pf_text = cli_cmd()
        .args(["--lang", "en", "preflight", pf_dir.to_str().unwrap()])
        .output()
        .expect("run preflight text");
    assert_ok(&pf_text, "disk-map preflight text");
    let pf_stdout = String::from_utf8_lossy(&pf_text.stdout);
    assert!(pf_stdout.contains("Deletion preflight"));
    assert!(pf_stdout.contains("hardlinked"));

    drop(_open_file);
}

#[test]
fn diff_pin_and_compare_tracks_growth_shrink_and_moves() {
    let fixture = TestDir::new("diff-fixture");
    let cache = TestDir::new("diff-cache");

    let grow_dir = fixture.path().join("growing");
    let shrink_dir = fixture.path().join("shrinking");
    let move_src = fixture.path().join("old_loc");
    write_bytes(&grow_dir.join("base.bin"), 64 * 1024);
    write_bytes(&shrink_dir.join("drop.bin"), 192 * 1024);
    write_bytes(&move_src.join("payload.bin"), 128 * 1024);

    // Before any baseline exists, diff should print a friendly message and exit 0.
    let no_base = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "diff",
            fixture.path().to_str().unwrap(),
        ])
        .output()
        .expect("run diff without baseline");
    assert_ok(&no_base, "disk-map diff without baseline");
    assert!(
        String::from_utf8_lossy(&no_base.stdout).contains("No history baseline"),
        "expected friendly no-baseline message, got: {}",
        String::from_utf8_lossy(&no_base.stdout)
    );

    // Pin baseline
    let pin_out = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "diff",
            fixture.path().to_str().unwrap(),
            "--pin",
            "before-cleanup",
            "--format",
            "json",
        ])
        .output()
        .expect("run diff --pin");
    assert_ok(&pin_out, "disk-map diff --pin");
    let pin_val: Value = serde_json::from_slice(&pin_out.stdout).expect("parse pin meta JSON");
    assert_eq!(pin_val["pinned"].as_bool(), Some(true));
    assert_eq!(pin_val["label"].as_str(), Some("before-cleanup"));
    let baseline_id = pin_val["id"].as_str().expect("baseline id").to_string();

    // Mutate fixture: grow one dir, remove another, rename a third (preserving inode).
    write_bytes(&grow_dir.join("extra.bin"), 384 * 1024);
    fs::remove_dir_all(&shrink_dir).expect("remove shrinking dir");
    let move_dst = fixture.path().join("new_loc");
    fs::rename(&move_src, &move_dst).expect("rename dir");

    // Force a full refresh into cache so mutations are guaranteed visible regardless of FSEvents flush timing.
    let rescan = cli_cmd()
        .args([
            "--quiet",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "scan",
            fixture.path().to_str().unwrap(),
            "--full",
        ])
        .output()
        .expect("rescan fixture");
    assert_ok(&rescan, "rescan fixture");

    // Diff against pinned baseline
    let diff_out = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "diff",
            fixture.path().to_str().unwrap(),
            "--baseline",
            &baseline_id,
            "--format",
            "json",
        ])
        .output()
        .expect("run diff against baseline");
    assert_ok(&diff_out, "disk-map diff --baseline");
    let diff_val: Value = serde_json::from_slice(&diff_out.stdout).expect("parse diff JSON");
    assert!(diff_val["net_delta_bytes"].as_i64().unwrap_or(0) > 0);
    assert!(
        diff_val["top_grown"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"].as_str() == Some("growing")),
        "expected 'growing' in top_grown: {}",
        diff_val
    );
    assert!(
        diff_val["top_shrunk"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"].as_str() == Some("shrinking")),
        "expected 'shrinking' in top_shrunk: {}",
        diff_val
    );
    assert!(
        diff_val["moved_dirs"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |m| m["from_path"].as_str().unwrap_or("").ends_with("old_loc")
                    && m["to_path"].as_str().unwrap_or("").ends_with("new_loc")
            ),
        "expected old_loc -> new_loc in moved_dirs: {}",
        diff_val
    );

    // Also verify text rendering succeeds cleanly.
    let diff_text = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "diff",
            fixture.path().to_str().unwrap(),
            "--baseline",
            &baseline_id,
        ])
        .output()
        .expect("run diff text");
    assert_ok(&diff_text, "disk-map diff text");
    let text = String::from_utf8_lossy(&diff_text.stdout);
    assert!(text.contains("Top Grown"));
    assert!(text.contains("Top Shrunk"));
    assert!(text.contains("Moved"));
}

#[test]
fn export_html_and_cache_list_clean_work_end_to_end() {
    let fixture = TestDir::new("html-cache-fixture");
    let cache = TestDir::new("html-cache-dir");
    let out_dir = TestDir::new("html-out");

    // Create enough loose files so a LooseFiles summary tile is emitted in the treemap view.
    for i in 0..20 {
        write_bytes(
            &fixture.path().join(format!("loose_{:02}.bin", i)),
            16 * 1024,
        );
    }
    write_bytes(&fixture.path().join("major/bundle.bin"), 256 * 1024);

    // Export English HTML
    let html_en_path = out_dir.path().join("report-en.html");
    let export_en = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "export-html",
            fixture.path().to_str().unwrap(),
            "--output",
            html_en_path.to_str().unwrap(),
            "--max-depth",
            "4",
        ])
        .output()
        .expect("run export-html en");
    assert_ok(&export_en, "disk-map export-html en");

    let html_en = fs::read_to_string(&html_en_path).expect("read report-en.html");
    assert!(html_en.starts_with("<!DOCTYPE html>"));
    assert!(html_en.contains("lang=\"en\""));
    assert!(html_en.contains("#9CB5A8"));
    assert!(html_en.contains("#C9B7A2"));
    assert!(
        !html_en.contains("零散文件 · 汇总"),
        "English export-html must never contain Chinese loose files summary label"
    );
    assert!(
        !html_en.contains("其余项目 · 汇总"),
        "English export-html must never contain Chinese other items summary label"
    );

    // Drop a stale .tmp file into cache_dir to test cache list & clean.
    write_bytes(&cache.path().join("snap-stale.123.0.tmp"), 4096);

    let list_before = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "cache",
            "list",
            "--format",
            "json",
        ])
        .output()
        .expect("run cache list");
    assert_ok(&list_before, "disk-map cache list");
    let inv_before: Value =
        serde_json::from_slice(&list_before.stdout).expect("parse cache list JSON");
    assert!(inv_before["snapshot_count"].as_u64().unwrap_or(0) >= 1);
    assert!(inv_before["history_baseline_count"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(inv_before["temp_file_count"].as_u64(), Some(1));
    assert!(inv_before["total_bytes"].as_u64().unwrap_or(0) > 0);

    // Clean all
    let clean_out = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "cache",
            "clean",
            "--all",
        ])
        .output()
        .expect("run cache clean --all");
    assert_ok(&clean_out, "disk-map cache clean --all");
    let clean_text = String::from_utf8_lossy(&clean_out.stdout);
    assert!(clean_text.contains("Cleaned cache dir"));
    assert!(clean_text.contains("freed:"));

    // Verify cache is now empty
    let list_after = cli_cmd()
        .args([
            "--lang",
            "en",
            "--cache-dir",
            cache.path().to_str().unwrap(),
            "cache",
            "list",
            "--format",
            "json",
        ])
        .output()
        .expect("run cache list after clean");
    assert_ok(&list_after, "disk-map cache list after clean");
    let inv_after: Value =
        serde_json::from_slice(&list_after.stdout).expect("parse cache list after clean JSON");
    assert_eq!(inv_after["snapshot_count"].as_u64(), Some(0));
    assert_eq!(inv_after["history_baseline_count"].as_u64(), Some(0));
    assert_eq!(inv_after["temp_file_count"].as_u64(), Some(0));
    assert_eq!(inv_after["total_bytes"].as_u64(), Some(0));
}
