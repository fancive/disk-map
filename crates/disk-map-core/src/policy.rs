use crate::snapshot::default_cache_dir;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathPurpose {
    RebuildableCache,
    BuildOutput,
    AppData,
    ModelWeights,
    General,
}

/// Classify a filesystem path by its likely cleanup risk / purpose.
pub fn classify_path_purpose(path: &Path) -> PathPurpose {
    let raw = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let trimmed = raw.trim_matches('/');
    let normalized = if trimmed.is_empty() {
        "/".to_string()
    } else {
        format!("/{}/", trimmed)
    };

    if normalized.contains(".gguf")
        || normalized.contains(".safetensors")
        || normalized.contains("/huggingface/")
        || normalized.contains("/ollama/")
        || normalized.contains("/checkpoints/")
        || normalized.contains("weights")
        || normalized.contains("models/")
    {
        return PathPurpose::ModelWeights;
    }

    if normalized.contains("/caches/")
        || normalized.contains("/cache/")
        || normalized.contains("/.cache/")
        || normalized.contains("/deriveddata/")
        || normalized.contains("/modulecache")
        || normalized.contains("/.npm")
        || normalized.contains("/.pnpm")
        || normalized.contains("/.bun/install/cache")
        || normalized.contains("/.cargo/registry")
        || normalized.contains("/go-build")
        || normalized.contains("/__pycache__")
    {
        return PathPurpose::RebuildableCache;
    }

    if normalized.contains("/target/")
        || normalized.contains("/node_modules")
        || normalized.contains("/build/")
        || normalized.contains("/dist/")
        || normalized.contains("/.next/")
        || normalized.contains("/pods/")
        || normalized.contains("/intermediates.noindex")
    {
        return PathPurpose::BuildOutput;
    }

    if normalized.contains("/containers/")
        || normalized.contains("/group containers/")
        || normalized.contains("/application support/")
        || normalized.contains("/library/mail/")
        || normalized.contains("/library/messages/")
    {
        return PathPurpose::AppData;
    }

    PathPurpose::General
}

pub const SMALL_FILE_BYTES: u64 = 128 * 1024;
pub const DENSE_SMALL_MIN_FILES: u32 = 1000;
pub const DENSE_SMALL_RATIO: f64 = 0.95;

/// Normalize macOS APFS Data volume paths (`/System/Volumes/Data/Users/...` -> `/Users/...`)
/// so exclusion matching works identically whether scanning `/` / `~` or `/System/Volumes/Data`.
pub fn canonical_data_path(path: &Path) -> PathBuf {
    if let Ok(rest) = path.strip_prefix("/System/Volumes/Data") {
        if rest.components().next().is_some() {
            return PathBuf::from("/").join(rest);
        }
    }
    path.to_path_buf()
}

/// Canonicalize `path` if it exists (or its deepest existing ancestor if it does not yet exist)
/// and normalize `/System/Volumes/Data/...` prefixes.
fn normalize_policy_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canonical_data_path(&canon);
    }

    let mut tail: Vec<Component<'_>> = Vec::new();
    let mut cur = Some(path);
    while let Some(p) = cur {
        if let Ok(canon) = std::fs::canonicalize(p) {
            let mut out = canon;
            for comp in tail.into_iter().rev() {
                out.push(comp.as_os_str());
            }
            return canonical_data_path(&out);
        }
        if let Some(comp) = p.components().next_back() {
            tail.push(comp);
        }
        cur = p.parent();
    }

    canonical_data_path(path)
}

/// Default cloud-synced / privacy-sensitive user folders excluded unless `include_cloud == true`.
pub fn default_cloud_exclusions() -> Vec<PathBuf> {
    let Ok(home) = std::env::var("HOME") else {
        return Vec::new();
    };
    let home_path = PathBuf::from(home);
    let rels = [
        "Desktop",
        "Documents",
        "Library/Mobile Documents",
        "Library/CloudStorage",
    ];
    let mut out = Vec::with_capacity(rels.len());
    for rel in rels {
        let candidate = normalize_policy_path(&home_path.join(rel));
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    out
}

pub fn is_known_small_file_component(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "node_modules"
            | ".pnpm"
            | "pnpm"
            | ".venv"
            | "venv"
            | "target"
            | "vendor"
            | "Pods"
            | "DerivedData"
            | ".next"
            | ".nuxt"
            | ".turbo"
            | "__pycache__"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | "site-packages"
            | "Index.noindex"
            | "ModuleCache.noindex"
            | "SDKStatCaches.noindex"
            | "CompilationCache.noindex"
    )
}

pub fn should_aggregate_dir(name: &str, direct_file_count: u32, small_file_count: u32) -> bool {
    if is_known_small_file_component(name) {
        return true;
    }
    direct_file_count >= DENSE_SMALL_MIN_FILES
        && (small_file_count as f64 / direct_file_count as f64) >= DENSE_SMALL_RATIO
}

/// Build the normalized path -> reason exclusion map for a scan rooted at `root_path`.
/// Never excludes `root_path` itself.
pub fn build_exclusions(include_cloud: bool, root_path: &Path) -> FxHashMap<PathBuf, &'static str> {
    let mut map: FxHashMap<PathBuf, &'static str> = FxHashMap::default();
    let self_cache = normalize_policy_path(&default_cache_dir());
    map.insert(self_cache, "self_cache");

    if !include_cloud {
        for p in default_cloud_exclusions() {
            map.entry(p).or_insert("cloud_sync");
        }
    }

    let norm_root = normalize_policy_path(root_path);
    map.remove(&norm_root);
    map
}

/// Fast path lookup against the normalized exclusion map (zero syscalls).
pub fn exclusion_reason(
    path: &Path,
    exclusions: &FxHashMap<PathBuf, &'static str>,
) -> Option<&'static str> {
    if exclusions.is_empty() {
        return None;
    }
    let normalized = canonical_data_path(path);
    exclusions.get(&normalized).copied()
}
