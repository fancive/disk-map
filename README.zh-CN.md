<div align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="72" height="72" alt="Disk Map 图标" />
  <h1>Disk Map</h1>
  <p>支持全量与 FSEvents 增量扫描的 macOS 磁盘空间地图。</p>
  <p>
    <a href="README.md">English</a> · <strong>简体中文</strong>
  </p>
  <p>
    <img src="https://img.shields.io/badge/platform-macOS-221F1C?style=flat-square" alt="macOS" />
    <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20Tauri-B3553B?style=flat-square" alt="Rust + Tauri" />
    <img src="https://img.shields.io/badge/license-MIT-686259?style=flat-square" alt="MIT License" />
  </p>
</div>

<br />

<p align="center">
  <img src="docs/screenshot.png" alt="Disk Map 空间地图界面" width="100%" />
</p>

## 特性

- **秒级全量，毫秒增量。** 首次通过 `getattrlistbulk` 多线程快扫并缓存本地快照；再次打开或刷新时结合 macOS `FSEvents` 仅重扫变动目录。
- **为深目录而生。** 自动深度按方块面积动态展开至多 6 层，自动合并单主导路径（`dev / github.com / fancive`），并在侧边栏列出「深层大户」一键直达。
- **默认安全。** 仅提供「在访达中显示」与可恢复的「移到废纸篓」，内置系统与主目录防误删保护，并透明展示无权限目录。
- **共享 CLI 引擎。** 同源编译 `disk-map` 命令行工具，复用同一份增量缓存，方便脚本或 Agent 直接调用。

## 查找大文件和目录

桌面版按 **⌘F** 或 **⌘K** 聚焦搜索框，↑ 和 ↓ 选择结果，回车打开，Esc 收起。CLI 支持相同语法，查询整体加引号可避免 Shell 把比较符当作重定向。

```bash
disk-map search 'type:file >=500M <2G' ~/Downloads --limit 10 --format json
disk-map search 'type:dir caches >1GB' ~/Library
```

第一条列出下载目录中占用至少 500 MB 且小于 2 GB 的前 10 个文件。第二条查找路径包含 `caches`、占用超过 1 GB 的目录。用空格组合条件，路径匹配忽略大小写，先筛选再按占用从大到小排列。

`>`、`>=`、`<`、`<=` 比较**已分配字节数**。单位按十进制计算，1 GB 为 10 亿字节。支持 K、M、G、T，可加 B，省略单位表示字节。

脚本可使用 `--min-bytes` 和 `--max-bytes` 指定已分配字节数的上下限，均包含边界。它们和查询词中的条件同时生效。只按大小筛选时，查询词传入空字符串。

```bash
disk-map search "" . --min-bytes 500000000 --max-bytes 1999999999 --limit 10 --format json
```

桌面版最多显示 30 条，CLI 最多返回 200 条。「无法访问」页可按状态区分读取失败和默认跳过的路径。

快照包含已扫描目录和每个目录中最大的至多 12 个文件。要搜索汇总目录的内部，请先在应用中展开该目录。[只读的 Mac App Store 版](store/README.md)按名称筛选当前层级，显示逻辑大小。

移到废纸篓前，应用会再次核对路径和文件身份。如果项目已被替换，请重新扫描并复核。移到废纸篓后，文件仍会占用空间。

## 性能基准

测试环境：Apple M5（10 核），目标目录 **40,458 个目录 / 269,239 个文件（18.64 GB）**，热缓存下 5 轮交替运行（含进程启动耗时，各方案统计体积均为 18.64 GB、0 报错；可通过 `python3 scripts/bench_scan.py <目录>` 复现）：

| 方案 | 中位数 | 波动区间 | 对比 Python |
|---|---:|---:|---:|
| Python `os.scandir` + `lstat`（单线程） | 5.92 s | 5.62 s ~ 6.40 s | 1.0× |
| macOS `du -skx`（C `fts`/`lstat`，单线程） | 3.16 s | 2.96 s ~ 3.88 s | 1.9× |
| **Disk Map 全量**（`getattrlistbulk`，多线程） | **745 ms** | 688 ms ~ 782 ms | **7.9×** |
| **Disk Map 增量**（本地快照 + `FSEvents`） | **102 ms** | 67 ms ~ 199 ms | **58.1×** |

## 安装

### Homebrew（推荐）

```bash
# macOS 桌面应用
brew install --cask fancive/tap/disk-map

# 独立命令行工具
brew install --formula fancive/tap/disk-map
```

也可以在 [GitHub Releases](https://github.com/fancive/disk-map/releases/latest) 下载桌面应用或命令行工具。Apple 芯片选 `arm64`，Intel 选 `x64`。可用同一版本的 `SHA256SUMS.txt` 核对下载文件。

### 从源码构建

需要 macOS、Rust、Node.js 22.12+ 和 `pnpm`。

```bash
pnpm install
pnpm tauri build --bundles app
ditto "target/release/bundle/macos/Disk Map.app" "/Applications/Disk Map.app"
```

如需同时安装命令行工具：

```bash
cargo build --release -p disk-map-cli
ln -sf "$(pwd)/target/release/disk-map" ~/.local/bin/disk-map
```

> **完全磁盘访问权限**：如需扫描整个数据卷（`/System/Volumes/Data`）下的受限目录，可在应用右上角 `⋯` 菜单中打开系统权限设置，为 Disk Map 授权后执行一次全量重扫。

## 致谢

界面与空间地图设计灵感源自 [devinhurry/mac-treemap](https://github.com/devinhurry/mac-treemap)。

## License

MIT
