<div align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="72" height="72" alt="Disk Map icon" />
  <h1>Disk Map</h1>
  <p>A fast macOS disk space map with full and FSEvents incremental scanning.</p>
  <p>
    <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
  </p>
  <p>
    <img src="https://img.shields.io/badge/platform-macOS-221F1C?style=flat-square" alt="macOS" />
    <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20Tauri-B3553B?style=flat-square" alt="Rust + Tauri" />
    <img src="https://img.shields.io/badge/license-MIT-686259?style=flat-square" alt="MIT License" />
  </p>
</div>

<br />

<p align="center">
  <img src="docs/screenshot-en.png" alt="Disk Map Space Map" width="100%" />
</p>

## Highlights

- **Seconds to scan, instant to reopen.** Multi-threaded `getattrlistbulk` scanning builds a local snapshot; subsequent opens and refreshes replay macOS `FSEvents` and rescan only changed directories.
- **Built for deep trees.** Area-adaptive auto depth expands up to 6 levels where space allows, folds single-dominant directory chains (`dev / github.com / fancive`), and surfaces deep hotspots in the sidebar for one-click navigation.
- **Safe by default.** Supports Reveal in Finder and recoverable Move to Trash with confirmation and system-path guards. Never deletes permanently, and lists permission-blocked paths transparently.
- **Shared CLI engine.** Ships a standalone `disk-map` binary backed by the same incremental cache for scripts and coding agents.

## Find large files and folders

In the desktop app, press **⌘F** or **⌘K** to focus search. Use ↑ and ↓ to select a result, Return to open it and Esc to dismiss. The CLI accepts the same queries. Quote the entire query so your shell passes the comparison operators through.

```bash
disk-map search 'type:file >=500M <2G' ~/Downloads --limit 10 --format json
disk-map search 'type:dir caches >1GB' ~/Library
```

Each space-separated condition must match. Path fragments ignore case. Size filters compare **allocated bytes** with `>`, `>=`, `<` or `<=`. Units are decimal (1 GB = 1,000,000,000 bytes). Use K, M, G or T with an optional B, or omit the unit for bytes. Results are ranked largest first after filtering.

For scripts, `--min-bytes` and `--max-bytes` set inclusive bounds in allocated bytes. These bounds combine with conditions in the query. Pass an empty string to filter by size alone.

```bash
disk-map search "" . --min-bytes 500000000 --max-bytes 1999999999 --limit 10 --format json
```

The app shows up to 30 results and the CLI accepts up to 200. In **Inaccessible**, use the status filter to distinguish read errors from skipped items.

The snapshot includes scanned directories and up to 12 of the largest files per directory. Expand a summarized folder in the app before searching its contents. The [read-only Mac App Store edition](store/README.md) filters the current folder by name and reports logical sizes.

Before moving items to Trash, Disk Map checks their paths and file identities again. If an item has been replaced, rescan and review the selection. Moving files to Trash alone does not free their space.

## Benchmark

Measured on Apple M5 (10 cores) over **40,458 directories / 269,239 files (18.64 GB)**, 5 interleaved warm runs including process startup (all methods matched 18.64 GB with 0 errors; reproduce via `python3 scripts/bench_scan.py <dir>`):

| Method | Median | Range | vs Python |
|---|---:|---:|---:|
| Python `os.scandir` + `lstat` (1 thread) | 5.92 s | 5.62 s to 6.40 s | 1.0× |
| macOS `du -skx` (C `fts`/`lstat`, 1 thread) | 3.16 s | 2.96 s to 3.88 s | 1.9× |
| **Disk Map full** (`getattrlistbulk`, multi-thread) | **745 ms** | 688 ms to 782 ms | **7.9×** |
| **Disk Map incremental** (snapshot + `FSEvents`) | **102 ms** | 67 ms to 199 ms | **58.1×** |

## Install

### Homebrew (recommended)

```bash
# macOS desktop app
brew install --cask fancive/tap/disk-map

# Standalone CLI
brew install --formula fancive/tap/disk-map
```

Download the app or CLI for Apple silicon (`arm64`) or Intel (`x64`) from [GitHub Releases](https://github.com/fancive/disk-map/releases/latest). Verify the downloaded archive against `SHA256SUMS.txt` in the same release.

### Build from source

Requires macOS, Rust, Node.js 22.12+ and `pnpm`.

```bash
pnpm install
pnpm tauri build --bundles app
ditto "target/release/bundle/macos/Disk Map.app" "/Applications/Disk Map.app"
```

Optional CLI binary:

```bash
cargo build --release -p disk-map-cli
ln -sf "$(pwd)/target/release/disk-map" ~/.local/bin/disk-map
```

> **Full Disk Access:** To inspect protected macOS locations (Mail, Messages, system containers) when scanning `/System/Volumes/Data`, grant Disk Map Full Disk Access via the top-right `⋯` menu, then run a full rescan.

## Credits

Interface and space map design inspired by [devinhurry/mac-treemap](https://github.com/devinhurry/mac-treemap).

## License

MIT
