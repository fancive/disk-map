# Disk Map – Folder Sizes

A read-only folder map for macOS 13 and later. This Mac App Store edition has its own app identifier and runs in App Sandbox. The [direct download](../README.md) and its CLI remain separate.

## Support

- Choose a folder with **⌘O**. Open a tile to explore a folder, or click a file to show it in Finder. Use **⌘[** to go back and **⌘R** to rescan the original folder. The app restores your current folder and filter when possible. If that folder disappeared, it returns to the closest remaining parent and clears the filter.
- The list shows all immediate matches, largest first. The map shows up to 80 nonempty matches. Filtering applies to the current level. The count and size above the list cover all matches, including items outside the map.
- Totals use logical file sizes, including hidden files. Links, inaccessible entries and paths beyond the depth limit are skipped. Compression, shared blocks and cloud storage can make physical disk use different.
- [Report a problem](https://github.com/fancive/disk-map/issues/new) with your macOS and app versions. Omit private paths and personal files. [Privacy](PRIVACY.md)

## 使用与支持

商店版支持 macOS 13 及以上版本，只读访问所选文件夹，与[全盘扫描版](../README.zh-CN.md)及命令行工具相互独立。

- 按 **⌘O** 选择文件夹。点按文件夹进入下一级，点按文件在访达中显示。按 **⌘[** 返回上一级，按 **⌘R** 重新扫描最初选择的文件夹。重扫后保留当前位置和筛选词。如果当前文件夹已消失，会返回最近仍可访问的上级目录并清空筛选词。
- 列表按大小排列当前层级的匹配项，地图最多显示前 80 个非空项目。筛选只作用于当前层级。列表上方的数量和大小包含所有匹配项，包括地图未显示的部分。
- 总数按文件逻辑大小计算，包含隐藏文件，跳过链接、无法读取的项目和超过深度限制的路径。压缩、共享数据块和云存储可能让实际磁盘占用与统计结果不同。
- [反馈问题](https://github.com/fancive/disk-map/issues/new)时请提供 macOS 和应用版本，避免公开个人文件或路径。[隐私政策](PRIVACY.md)

## Build

Run `./store/build.sh` on macOS with Swift and the Command Line Tools. The default test build is ad hoc signed. For distribution set `STORE_PROFILE` to an App Store provisioning profile and `STORE_APP_IDENTITY` and `STORE_INSTALLER_IDENTITY` to the matching signing identities in Keychain. The script tests the scanner, builds a universal app and verifies the package. Run `./store/preview.sh` to render English and Simplified Chinese screenshots with sample data. Outputs stay under `target/store/`.
