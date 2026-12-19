# Disk Map 质量验收

## 优先级与范围

仓库质量可以从三个角度衡量。**操作正确性**看用户能否找到目标、核对范围并安全撤销。**扫描性能**看同一目录、同一统计口径下的耗时和峰值内存。**发布可靠性**看每个发行版本是否都能通过自动构建和测试。

本轮优先处理操作正确性和发布可靠性。旧访问表只渲染前 500 行，路径预检与实际移动对链接的处理有差异，原 CI 也没有运行独立的 Swift 构建。这些问题都能用固定样本验证。扫描引擎已有[基准脚本](../scripts/bench_scan.py)，调整扫描算法前还需要确定目标目录分布和可接受的内存上限。

## 验收目标

在保留本地快照格式、可恢复的废纸篓操作和商店版只读权限的前提下，让用户能按分配空间查找项目，浏览快照已记录的全部访问问题，核对每个待清理目标，并在重扫后继续浏览。每次拉取请求同时检查桌面版、CLI 和商店版。

| 优先级 | 术语与含义 | 验收方法 |
| --- | --- | --- |
| 1 | [路径规范化](../crates/disk-map-core/src/actions.rs)把不同形式的路径解析到同一位置 | 用临时目录测试单项和批量共用的校验函数。拒绝根目录本身、末端符号链接及经父级链接指向根外的目标。预检缺项或项目不对应时禁止确认。 |
| 2 | [筛选与分页](https://www.postgresql.org/docs/current/queries-limit.html)先确定符合条件的有序集合，再取其中一段 | 用 `>=500M <2G` 核对边界。大目录超出上限时，仍应找到里面符合条件的文件。用 501 条访问记录翻到最后一条，再筛选并确认回到首页。 |
| 3 | [组合框](https://www.w3.org/WAI/ARIA/apg/patterns/combobox/)和[模态对话框](https://www.w3.org/WAI/ARIA/apg/patterns/dialog-modal/)规定键盘焦点如何移动 | 搜索时方向键改变选项，输入框保留焦点。清理对话框打开时聚焦取消，Tab 和 Shift+Tab 留在框内，Esc 关闭后返回触发控件。 |
| 4 | [持续集成](https://docs.github.com/en/actions/get-started/continuous-integration)在代码变更时重复构建和测试 | [CI](../.github/workflows/ci.yml)检查锁文件、Rust、前端和 Swift。商店版用临时签名验证双架构应用，不依赖发布证书。 |

分页借用了数据库查询的思路。搜索引擎在快照上维护有限数量的最大匹配项，访问表在本地数组上分页。两者都只覆盖扫描时保留的数据，无法用翻页找回未索引文件。若需要任意文件名检索，应先评估全量索引对快照大小、内存及隐私的影响。

## 本地复验

在 macOS 仓库根目录运行以下命令。浏览器预览使用示例数据，可用 `pnpm dev` 检查键盘操作，无需移动真实文件。

```bash
pnpm install --frozen-lockfile
pnpm test
pnpm build
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
env -u STORE_PROFILE ./store/build.sh
```
