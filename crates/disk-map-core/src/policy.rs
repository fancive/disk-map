use crate::snapshot::default_cache_dir;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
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
        || normalized.contains(".mlx")
        || normalized.contains(".mlpackage")
        || normalized.contains("/huggingface/")
        || normalized.contains("/ollama/")
        || normalized.contains("/lmstudio/")
        || normalized.contains("/.lmstudio/")
        || normalized.contains("/comfyui/")
        || normalized.contains("/diffusers/")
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
        || normalized.contains("/npm-cache")
        || normalized.contains("/.pnpm")
        || normalized.contains("/pnpm/store")
        || normalized.contains("/yarn/cache")
        || normalized.contains("/.bun/install/cache")
        || normalized.contains("/.cargo/registry")
        || normalized.contains("/go-build")
        || normalized.contains("/__pycache__")
        || normalized.contains("/.uv/")
        || normalized.contains("/uv/cache")
        || normalized.contains("/pip/")
        || normalized.contains("/.gradle/caches")
        || normalized.contains("/.m2/repository")
        || normalized.contains("/homebrew/")
        || normalized.contains("/coresimulator/caches")
    {
        return PathPurpose::RebuildableCache;
    }

    if normalized.contains("/target/")
        || normalized.contains("/node_modules")
        || normalized.contains("/build/")
        || normalized.contains("/dist/")
        || normalized.contains("/.next/")
        || normalized.contains("/.nuxt/")
        || normalized.contains("/.turbo/")
        || normalized.contains("/pods/")
        || normalized.contains("/intermediates.noindex")
        || normalized.contains("/archives/")
        || normalized.contains("/coresimulator/devices/")
        || normalized.contains("/cmake-build-")
    {
        return PathPurpose::BuildOutput;
    }

    if normalized.contains("/containers/")
        || normalized.contains("/library/containers/")
        || normalized.contains("/group containers/")
        || normalized.contains("/application support/")
        || normalized.contains("/library/mail/")
        || normalized.contains("/library/messages/")
        || normalized.contains("/docker/")
        || normalized.contains("/.docker/")
        || normalized.contains("docker.raw")
        || normalized.contains("/orbstack/")
        || normalized.contains("/parallels/")
        || normalized.contains("/utm/")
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

#[cfg(target_os = "macos")]
fn is_dataless_path(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    const SF_DATALESS: u32 = 0x4000_0000;
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        libc::lstat(cpath.as_ptr(), &mut st) == 0 && (st.st_flags & SF_DATALESS) != 0
    }
}

#[cfg(not(target_os = "macos"))]
fn is_dataless_path(_path: &Path) -> bool {
    false
}

/// Decide whether a user folder (`Desktop` or `Documents`) should be excluded by default:
/// exclude when iCloud Desktop & Documents appears enabled, when the folder is a symlink/dataless,
/// or when reading it fails with `PermissionDenied` (TCC not granted). Purely local and readable
/// folders are NOT silently excluded.
fn should_exclude_user_folder(home_path: &Path, folder_name: &str) -> bool {
    let icloud_mirror = home_path
        .join("Library/Mobile Documents/com~apple~CloudDocs")
        .join(folder_name);
    if std::fs::symlink_metadata(&icloud_mirror).is_ok() {
        return true;
    }

    let folder_path = home_path.join(folder_name);
    match std::fs::symlink_metadata(&folder_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || is_dataless_path(&folder_path) {
                return true;
            }
        }
        Err(err) => {
            return err.kind() == ErrorKind::PermissionDenied;
        }
    }

    match std::fs::read_dir(&folder_path) {
        Ok(_) => false,
        Err(err) => err.kind() == ErrorKind::PermissionDenied,
    }
}

pub(crate) fn cloud_exclusions_for_home(home_path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(4);
    for rel in ["Library/Mobile Documents", "Library/CloudStorage"] {
        let candidate = normalize_policy_path(&home_path.join(rel));
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }

    for folder in ["Desktop", "Documents"] {
        if should_exclude_user_folder(home_path, folder) {
            let candidate = normalize_policy_path(&home_path.join(folder));
            if !out.contains(&candidate) {
                out.push(candidate);
            }
        }
    }

    out
}

/// Default cloud-synced / privacy-sensitive user folders excluded unless `include_cloud == true`.
/// Always excludes `Library/Mobile Documents` and `Library/CloudStorage`, and conditionally
/// excludes `Desktop`/`Documents` only when iCloud-synced, symlinked/dataless, or TCC-restricted.
pub fn default_cloud_exclusions() -> Vec<PathBuf> {
    let Ok(home) = std::env::var("HOME") else {
        return Vec::new();
    };
    cloud_exclusions_for_home(&PathBuf::from(home))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn classify_path_purpose_matches_expanded_developer_and_ai_patterns() {
        // ModelWeights additions
        for p in [
            "/Users/alice/ai/qwen.mlx",
            "/Users/alice/CoreML/Whisper.mlpackage",
            "/Users/alice/lmstudio/hub/llama",
            "/Users/alice/.lmstudio/models/gemma",
            "/Users/alice/ComfyUI/input/flux",
            "/Users/alice/.cache/diffusers/sdxl",
        ] {
            assert_eq!(
                classify_path_purpose(Path::new(p)),
                PathPurpose::ModelWeights,
                "expected ModelWeights for {}",
                p
            );
        }

        // RebuildableCache additions
        for p in [
            "/Users/alice/.uv/python",
            "/Users/alice/Library/Application Support/uv/cache/wheels",
            "/Users/alice/Library/Caches/pip/http",
            "/Users/alice/.gradle/caches/modules-2",
            "/Users/alice/.m2/repository/org/apache",
            "/opt/homebrew/Cellar",
            "/Users/alice/Library/Developer/CoreSimulator/Caches/dyld",
            "/Users/alice/tmp/npm-cache/_cacache",
            "/Users/alice/Library/Yarn/Cache/v6",
            "/Users/alice/Library/pnpm/store/v3",
        ] {
            assert_eq!(
                classify_path_purpose(Path::new(p)),
                PathPurpose::RebuildableCache,
                "expected RebuildableCache for {}",
                p
            );
        }

        // BuildOutput additions
        for p in [
            "/Users/alice/web/.nuxt/dist",
            "/Users/alice/mono/.turbo/runs",
            "/Users/alice/Library/Developer/Xcode/Archives/2026-04-10",
            "/Users/alice/Library/Developer/CoreSimulator/Devices/UUID",
            "/Users/alice/cpp/cmake-build-release/app",
        ] {
            assert_eq!(
                classify_path_purpose(Path::new(p)),
                PathPurpose::BuildOutput,
                "expected BuildOutput for {}",
                p
            );
        }

        // AppData additions
        for p in [
            "/Users/alice/.docker/desktop",
            "/Users/alice/vms/Docker.raw",
            "/Users/alice/OrbStack/docker",
            "/Users/alice/Library/Containers/com.apple.Notes",
            "/Users/alice/Parallels/Windows 11.pvm",
            "/Users/alice/UTM/ubuntu.utm",
        ] {
            assert_eq!(
                classify_path_purpose(Path::new(p)),
                PathPurpose::AppData,
                "expected AppData for {}",
                p
            );
        }
    }

    #[test]
    fn smart_cloud_exclusions_keep_local_readable_folders_and_exclude_icloud_or_unreadable() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path();
        let desktop = home.join("Desktop");
        let documents = home.join("Documents");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&documents).unwrap();

        // Purely local and readable Desktop & Documents should NOT be excluded;
        // Library/Mobile Documents & Library/CloudStorage are always excluded.
        let local_excl = cloud_exclusions_for_home(home);
        let norm_mobile = normalize_policy_path(&home.join("Library/Mobile Documents"));
        let norm_cloud = normalize_policy_path(&home.join("Library/CloudStorage"));
        let norm_desktop = normalize_policy_path(&desktop);
        let norm_documents = normalize_policy_path(&documents);

        assert!(local_excl.contains(&norm_mobile));
        assert!(local_excl.contains(&norm_cloud));
        assert!(!local_excl.contains(&norm_desktop));
        assert!(!local_excl.contains(&norm_documents));

        // Simulate iCloud Desktop sync via com~apple~CloudDocs/Desktop -> Desktop gets excluded.
        fs::create_dir_all(home.join("Library/Mobile Documents/com~apple~CloudDocs/Desktop"))
            .unwrap();
        let icloud_excl = cloud_exclusions_for_home(home);
        assert!(icloud_excl.contains(&norm_desktop));
        assert!(!icloud_excl.contains(&norm_documents));

        // Simulate TCC/unreadable Documents -> Documents gets excluded.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&documents, fs::Permissions::from_mode(0o000)).unwrap();
            let tcc_excl = cloud_exclusions_for_home(home);
            fs::set_permissions(&documents, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(tcc_excl.contains(&norm_documents));
        }
    }
}
