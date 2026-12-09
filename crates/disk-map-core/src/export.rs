use crate::model::{DiskRowItem, SummaryKind, TreeItemKind, TreemapNodeView, ViewPayload};
use std::time::{SystemTime, UNIX_EPOCH};

/// Escape a JSON string so it is completely safe to embed inside a `<script>` tag.
/// Escapes `<`, `>`, `&`, U+2028, and U+2029 so `</script>` or HTML tags inside
/// filenames can never terminate the script element or cause XSS.
fn escape_json_for_script(json: &str) -> String {
    let mut out = String::with_capacity(json.len() + 64);
    for ch in json.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escape plain text for HTML element content and attribute values.
fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn localized_summary_label(
    summary_kind: Option<SummaryKind>,
    kind: &TreeItemKind,
    name: &str,
    dir_count: u64,
    is_zh: bool,
) -> Option<&'static str> {
    let resolved = summary_kind.or_else(|| {
        if matches!(kind, TreeItemKind::Summary) {
            if name.starts_with(".git") {
                Some(SummaryKind::Git)
            } else if dir_count > 0 {
                Some(SummaryKind::OtherItems)
            } else {
                Some(SummaryKind::LooseFiles)
            }
        } else {
            None
        }
    })?;

    Some(match (resolved, is_zh) {
        (SummaryKind::Git, true) => ".git · 汇总",
        (SummaryKind::Git, false) => ".git · Summary",
        (SummaryKind::OtherItems, true) => "其余项目 · 汇总",
        (SummaryKind::OtherItems, false) => "Other items",
        (SummaryKind::LooseFiles, true) => "零散文件 · 汇总",
        (SummaryKind::LooseFiles, false) => "Loose files",
    })
}

fn localize_treemap_node(node: &mut TreemapNodeView, is_zh: bool) {
    if let Some(label) = localized_summary_label(
        node.summary_kind,
        &node.kind,
        &node.name,
        node.dir_count,
        is_zh,
    ) {
        node.name = label.to_string();
    }
    for child in &mut node.children {
        localize_treemap_node(child, is_zh);
    }
}

fn localize_row_item(row: &mut DiskRowItem, is_zh: bool) {
    if let Some(label) =
        localized_summary_label(row.summary_kind, &row.kind, &row.name, row.dir_count, is_zh)
    {
        row.name = label.to_string();
    }
}

fn localized_i18n_json(is_zh: bool) -> String {
    if is_zh {
        serde_json::json!({
            "exportedAt": "导出时间",
            "scannedAt": "扫描时间",
            "currentSize": "当前大小",
            "volumeTotal": "总容量",
            "scanned": "已扫描",
            "unlocated": "未定位/受限",
            "systemOther": "系统与其他",
            "systemReserved": "系统保留",
            "available": "可用空间",
            "purgeableEstimate": "可清除（估算）",
            "localSnapshots": "APFS 本地快照",
            "snapshotSingular": "1 个快照",
            "snapshotPluralSuffix": " 个快照",
            "up": "返回上级",
            "reset": "回到导出根",
            "hint": "单击选中查看详情，双击文件夹在已导出层级内下钻",
            "noDeeper": "该项没有更深层的已导出数据",
            "inspector": "详情面板",
            "kindDir": "文件夹",
            "kindFile": "文件",
            "kindSummary": "汇总项",
            "summarySuffix": "汇总",
            "summaryGit": ".git · 汇总",
            "summaryOtherItems": "其余项目 · 汇总",
            "summaryLooseFiles": "零散文件 · 汇总",
            "allocated": "占用空间",
            "share": "当前占比",
            "files": "文件数",
            "dirs": "文件夹数",
            "modified": "修改时间",
            "childrenTitle": "子项列表（点击选中 / 双击下钻）",
            "emptyChildren": "无更深层已导出子项",
            "copyPath": "复制路径",
            "copied": "已复制",
            "drillIn": "进入此目录",
            "emptyCanvas": "当前目录无可视化占用数据",
            "doubleClickTip": "双击可下钻",
        })
        .to_string()
    } else {
        serde_json::json!({
            "exportedAt": "Exported",
            "scannedAt": "Scanned",
            "currentSize": "Current size",
            "volumeTotal": "Capacity",
            "scanned": "Scanned",
            "unlocated": "Unlocated",
            "systemOther": "System & Other",
            "systemReserved": "System Reserved",
            "available": "Available",
            "purgeableEstimate": "Purgeable (est.)",
            "localSnapshots": "APFS Local Snapshots",
            "snapshotSingular": "1 snapshot",
            "snapshotPluralSuffix": " snapshots",
            "up": "Up",
            "reset": "Reset Root",
            "hint": "Click to inspect, double-click a folder to drill down within exported levels",
            "noDeeper": "No deeper exported levels for this item",
            "inspector": "Inspector",
            "kindDir": "Folder",
            "kindFile": "File",
            "kindSummary": "Summary",
            "summarySuffix": "Summary",
            "summaryGit": ".git · Summary",
            "summaryOtherItems": "Other items",
            "summaryLooseFiles": "Loose files",
            "allocated": "Allocated",
            "share": "Share",
            "files": "Files",
            "dirs": "Folders",
            "modified": "Modified",
            "childrenTitle": "Children (click to select / double-click to drill in)",
            "emptyChildren": "No deeper exported children",
            "copyPath": "Copy Path",
            "copied": "Copied",
            "drillIn": "Drill In",
            "emptyCanvas": "No allocated items to display",
            "doubleClickTip": "Double-click to drill in",
        })
        .to_string()
    }
}

/// Render a self-contained, zero-dependency offline HTML snapshot of `view`.
pub fn render_offline_html(view: &ViewPayload, locale: &str) -> String {
    let is_zh = locale.to_ascii_lowercase().starts_with("zh");
    let html_lang = if is_zh { "zh-CN" } else { "en" };
    let notice_text = if is_zh {
        "离线只读快照"
    } else {
        "Offline snapshot (read-only)"
    };
    let title_suffix = if is_zh {
        "Disk Map 离线快照"
    } else {
        "Disk Map Offline Snapshot"
    };

    let exported_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(view.scanned_at_unix);

    let mut localized_view = view.clone();
    localize_treemap_node(&mut localized_view.tree, is_zh);
    for row in &mut localized_view.direct_rows {
        localize_row_item(row, is_zh);
    }
    for row in &mut localized_view.largest_files {
        localize_row_item(row, is_zh);
    }

    let view_json = serde_json::to_string(&localized_view).unwrap_or_else(|_| "{}".to_string());
    let safe_view_json = escape_json_for_script(&view_json);

    let meta_json = serde_json::json!({
        "locale": html_lang,
        "exportedAtUnix": exported_at_unix,
    })
    .to_string();
    let safe_meta_json = escape_json_for_script(&meta_json);

    let i18n_json = localized_i18n_json(is_zh);
    let safe_i18n_json = escape_json_for_script(&i18n_json);

    let safe_name = escape_html(&localized_view.current_name);
    let safe_path = escape_html(&localized_view.current_path);
    let safe_title = format!("{} — {}", safe_name, title_suffix);

    HTML_TEMPLATE
        .replace("__HTML_LANG__", html_lang)
        .replace("__PAGE_TITLE__", &safe_title)
        .replace("__ROOT_NAME__", &safe_name)
        .replace("__ROOT_PATH__", &safe_path)
        .replace("__NOTICE_TEXT__", notice_text)
        .replace("__VIEW_JSON__", &safe_view_json)
        .replace("__META_JSON__", &safe_meta_json)
        .replace("__I18N_JSON__", &safe_i18n_json)
}

const HTML_TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="__HTML_LANG__">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>__PAGE_TITLE__</title>
  <style>
    :root {
      color-scheme: light dark;
      --bg: #f6f3ee;
      --surface: #fcfaf6;
      --surface-alt: #f0ece4;
      --border: #e1dbd0;
      --text: #26231f;
      --text-muted: #6c655c;
      --accent: #5e7e72;
      --accent-soft: rgba(94, 126, 114, 0.14);
      --badge-bg: #f3ead7;
      --badge-text: #7b5d2b;
      --badge-border: #e3d2b1;
      --shadow: 0 8px 24px rgba(40, 34, 26, 0.06);
      --tooltip-bg: rgba(34, 31, 27, 0.94);
      --tooltip-text: #faf8f4;
      --c-scanned: #8aa89b;
      --c-unlocated: #c9b7a2;
      --c-system: #a6b5c6;
      --c-reserved: #b9aebe;
      --c-available: #b5b99e;
      --c-purgeable: #c7ba99;
      --c-snapshots: #a8b7b9;
      --radius: 12px;
      --font-sans: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
      --font-mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    }

    @media (prefers-color-scheme: dark) {
      :root {
        --bg: #151718;
        --surface: #1d2022;
        --surface-alt: #25292c;
        --border: #33383c;
        --text: #eceae4;
        --text-muted: #9da2a6;
        --accent: #9cb5a8;
        --accent-soft: rgba(156, 181, 168, 0.18);
        --badge-bg: rgba(199, 186, 153, 0.16);
        --badge-text: #ded2b6;
        --badge-border: rgba(199, 186, 153, 0.34);
        --shadow: 0 10px 30px rgba(0, 0, 0, 0.42);
        --tooltip-bg: rgba(20, 22, 24, 0.96);
        --tooltip-text: #f3f1ec;
      }
    }

    * {
      box-sizing: border-box;
    }

    html, body {
      margin: 0;
      padding: 0;
      height: 100%;
      background: var(--bg);
      color: var(--text);
      font-family: var(--font-sans);
      font-size: 13px;
      line-height: 1.45;
    }

    .app {
      display: flex;
      flex-direction: column;
      min-height: 100vh;
      max-width: 1680px;
      margin: 0 auto;
      padding: 16px 20px 20px;
      gap: 14px;
    }

    .header {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: var(--radius);
      padding: 14px 18px;
      box-shadow: var(--shadow);
    }

    .header-main {
      min-width: 0;
      flex: 1 1 320px;
    }

    .header-title-row {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: 10px;
    }

    .header-title {
      margin: 0;
      font-size: 18px;
      font-weight: 650;
      letter-spacing: -0.01em;
    }

    .readonly-badge {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      font-size: 11px;
      font-weight: 600;
      padding: 3px 9px;
      border-radius: 999px;
      background: var(--badge-bg);
      color: var(--badge-text);
      border: 1px solid var(--badge-border);
    }

    .header-path {
      margin-top: 4px;
      font-family: var(--font-mono);
      font-size: 12px;
      color: var(--text-muted);
      word-break: break-all;
    }

    .header-meta {
      display: flex;
      flex-wrap: wrap;
      gap: 14px;
      font-size: 12px;
      color: var(--text-muted);
    }

    .header-meta-item strong {
      color: var(--text);
      font-weight: 600;
    }

    .volume-card {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 20px;
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: var(--radius);
      padding: 12px 18px;
    }

    .donut-wrap {
      position: relative;
      width: 96px;
      height: 96px;
      flex-shrink: 0;
    }

    .donut-wrap svg {
      width: 100%;
      height: 100%;
      transform: rotate(-90deg);
    }

    .donut-center {
      position: absolute;
      inset: 0;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      text-align: center;
      pointer-events: none;
    }

    .donut-total {
      font-size: 13px;
      font-weight: 700;
      line-height: 1.15;
    }

    .donut-sub {
      font-size: 10px;
      color: var(--text-muted);
    }

    .volume-legend {
      flex: 1 1 360px;
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
      gap: 8px 16px;
    }

    .legend-item {
      display: flex;
      align-items: center;
      gap: 8px;
      min-width: 0;
    }

    .legend-dot {
      width: 10px;
      height: 10px;
      border-radius: 3px;
      flex-shrink: 0;
    }

    .legend-dot-outline {
      width: 10px;
      height: 10px;
      border-radius: 3px;
      flex-shrink: 0;
      border: 2px solid var(--c-purgeable);
      background: transparent;
    }

    .legend-label {
      color: var(--text-muted);
      font-size: 12px;
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }

    .legend-val {
      margin-left: auto;
      font-variant-numeric: tabular-nums;
      font-weight: 600;
      font-size: 12px;
      white-space: nowrap;
    }

    .workspace {
      display: grid;
      grid-template-columns: minmax(0, 1fr) 340px;
      gap: 14px;
      flex: 1 1 520px;
      min-height: 520px;
    }

    @media (max-width: 980px) {
      .workspace {
        grid-template-columns: 1fr;
      }
    }

    .treemap-panel, .inspector-panel {
      background: var(--surface);
      border: 1px solid var(--border);
      border-radius: var(--radius);
      display: flex;
      flex-direction: column;
      overflow: hidden;
    }

    .toolbar {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 10px;
      padding: 10px 14px;
      border-bottom: 1px solid var(--border);
      background: var(--surface-alt);
      flex-wrap: wrap;
    }

    .breadcrumbs {
      display: flex;
      align-items: center;
      flex-wrap: wrap;
      gap: 4px;
      min-width: 0;
      flex: 1;
    }

    .crumb-btn {
      appearance: none;
      border: 1px solid transparent;
      background: transparent;
      color: var(--text);
      font: inherit;
      font-weight: 500;
      padding: 3px 8px;
      border-radius: 6px;
      cursor: pointer;
      max-width: 240px;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .crumb-btn:hover {
      background: var(--accent-soft);
      color: var(--accent);
    }

    .crumb-btn.active {
      background: var(--accent-soft);
      color: var(--accent);
      font-weight: 650;
    }

    .crumb-sep {
      color: var(--text-muted);
      user-select: none;
    }

    .toolbar-actions {
      display: flex;
      align-items: center;
      gap: 8px;
    }

    .btn {
      appearance: none;
      border: 1px solid var(--border);
      background: var(--surface);
      color: var(--text);
      font: inherit;
      font-size: 12px;
      font-weight: 500;
      padding: 4px 10px;
      border-radius: 7px;
      cursor: pointer;
    }

    .btn:hover:not(:disabled) {
      border-color: var(--accent);
      color: var(--accent);
    }

    .btn:disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }

    .hint-bar {
      font-size: 11px;
      color: var(--text-muted);
      padding: 6px 14px;
      border-bottom: 1px solid var(--border);
      display: flex;
      justify-content: space-between;
      gap: 8px;
    }

    .status-toast {
      color: var(--accent);
      font-weight: 500;
    }

    .canvas-host {
      position: relative;
      flex: 1;
      min-height: 440px;
      width: 100%;
    }

    canvas {
      display: block;
      width: 100%;
      height: 100%;
      cursor: pointer;
    }

    .inspector-header {
      padding: 12px 14px;
      border-bottom: 1px solid var(--border);
      background: var(--surface-alt);
      font-weight: 650;
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
    }

    .inspector-body {
      padding: 14px;
      overflow-y: auto;
      display: flex;
      flex-direction: column;
      gap: 12px;
      flex: 1;
    }

    .sel-name {
      font-size: 15px;
      font-weight: 650;
      word-break: break-word;
    }

    .kind-pill {
      display: inline-block;
      font-size: 11px;
      font-weight: 600;
      padding: 2px 8px;
      border-radius: 999px;
      background: var(--accent-soft);
      color: var(--accent);
    }

    .sel-path {
      font-family: var(--font-mono);
      font-size: 11px;
      color: var(--text-muted);
      background: var(--surface-alt);
      border: 1px solid var(--border);
      border-radius: 8px;
      padding: 8px 10px;
      word-break: break-all;
    }

    .stats-grid {
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 8px;
    }

    .stat-box {
      background: var(--surface-alt);
      border: 1px solid var(--border);
      border-radius: 8px;
      padding: 8px 10px;
    }

    .stat-label {
      font-size: 11px;
      color: var(--text-muted);
    }

    .stat-value {
      font-size: 14px;
      font-weight: 650;
      font-variant-numeric: tabular-nums;
      margin-top: 2px;
    }

    .children-heading {
      font-size: 12px;
      font-weight: 650;
      color: var(--text-muted);
      margin-top: 4px;
    }

    .child-list {
      display: flex;
      flex-direction: column;
      gap: 4px;
    }

    .child-row {
      display: flex;
      align-items: center;
      gap: 8px;
      padding: 6px 8px;
      border-radius: 7px;
      border: 1px solid transparent;
      cursor: pointer;
      background: transparent;
      color: var(--text);
      text-align: left;
      font: inherit;
      width: 100%;
    }

    .child-row:hover {
      background: var(--surface-alt);
      border-color: var(--border);
    }

    .child-row.selected {
      background: var(--accent-soft);
      border-color: var(--accent);
    }

    .child-name {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: 12px;
    }

    .child-size {
      font-variant-numeric: tabular-nums;
      font-size: 12px;
      color: var(--text-muted);
      white-space: nowrap;
    }

    .tooltip {
      position: fixed;
      z-index: 1000;
      pointer-events: none;
      max-width: 340px;
      background: var(--tooltip-bg);
      color: var(--tooltip-text);
      padding: 8px 11px;
      border-radius: 8px;
      box-shadow: 0 10px 28px rgba(0, 0, 0, 0.35);
      font-size: 12px;
      display: none;
    }

    .tooltip-title {
      font-weight: 650;
      word-break: break-word;
    }

    .tooltip-meta {
      margin-top: 3px;
      font-variant-numeric: tabular-nums;
      opacity: 0.9;
    }

    .tooltip-path {
      margin-top: 4px;
      font-family: var(--font-mono);
      font-size: 10.5px;
      opacity: 0.72;
      word-break: break-all;
    }
  </style>
</head>
<body>
  <div class="app">
    <header class="header">
      <div class="header-main">
        <div class="header-title-row">
          <h1 class="header-title" id="root-name">__ROOT_NAME__</h1>
          <span class="readonly-badge" id="readonly-badge">__NOTICE_TEXT__</span>
        </div>
        <div class="header-path" id="root-path">__ROOT_PATH__</div>
      </div>
      <div class="header-meta" id="header-meta"></div>
    </header>

    <section class="volume-card" aria-label="Volume Summary">
      <div class="donut-wrap">
        <svg viewBox="0 0 120 120" id="volume-donut"></svg>
        <div class="donut-center">
          <div class="donut-total" id="donut-total">-</div>
          <div class="donut-sub" id="donut-sub">-</div>
        </div>
      </div>
      <div class="volume-legend" id="volume-legend"></div>
    </section>

    <main class="workspace">
      <section class="treemap-panel">
        <div class="toolbar">
          <nav class="breadcrumbs" id="breadcrumbs"></nav>
          <div class="toolbar-actions">
            <button type="button" class="btn" id="btn-up"></button>
            <button type="button" class="btn" id="btn-reset"></button>
          </div>
        </div>
        <div class="hint-bar">
          <span id="hint-text"></span>
          <span class="status-toast" id="status-toast"></span>
        </div>
        <div class="canvas-host" id="canvas-host">
          <canvas id="treemap-canvas"></canvas>
        </div>
      </section>

      <aside class="inspector-panel">
        <div class="inspector-header">
          <span id="inspector-title"></span>
          <span class="kind-pill" id="inspector-kind"></span>
        </div>
        <div class="inspector-body" id="inspector-body"></div>
      </aside>
    </main>
  </div>

  <div class="tooltip" id="tooltip"></div>

  <script>
    (function () {
      "use strict";

      const VIEW = __VIEW_JSON__;
      const META = __META_JSON__;
      const I18N = __I18N_JSON__;
      const isZh = String(META.locale || "").toLowerCase().startsWith("zh");

      function fmtBytes(bytes) {
        if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
        const units = ["B", "KB", "MB", "GB", "TB", "PB"];
        let v = bytes;
        let idx = 0;
        while (v >= 1000 && idx < units.length - 1) {
          v /= 1000;
          idx++;
        }
        const digits = idx === 0 ? 0 : v >= 100 ? 0 : v >= 10 ? 1 : 2;
        return v.toFixed(digits) + " " + units[idx];
      }

      function fmtPct(part, total) {
        if (!total || total <= 0) return "0%";
        const p = (part / total) * 100;
        if (p >= 10) return p.toFixed(1) + "%";
        if (p >= 0.1) return p.toFixed(2) + "%";
        return "<0.1%";
      }

      function fmtTime(unixSecs) {
        if (!unixSecs || unixSecs <= 0) return "-";
        try {
          return new Date(unixSecs * 1000).toLocaleString(isZh ? "zh-CN" : "en-US");
        } catch (_) {
          return String(unixSecs);
        }
      }

      function kindLabel(kind) {
        if (kind === "directory") return I18N.kindDir;
        if (kind === "file") return I18N.kindFile;
        return I18N.kindSummary;
      }

      function localizeNodeName(node) {
        if (!node) return "/";
        if (node.kind === "directory" && node.aggregated) {
          return (node.name || "") + " · " + I18N.summarySuffix;
        }
        if (node.summary_kind === "git") return I18N.summaryGit;
        if (node.summary_kind === "other_items") return I18N.summaryOtherItems;
        if (node.summary_kind === "loose_files") return I18N.summaryLooseFiles;
        if (node.kind === "summary") {
          if (String(node.name || "").startsWith(".git")) return I18N.summaryGit;
          if ((node.dir_count || 0) > 0) return I18N.summaryOtherItems;
          return I18N.summaryLooseFiles;
        }
        return node.name || "/";
      }

      function el(tag, className, text) {
        const node = document.createElement(tag);
        if (className) node.className = className;
        if (text !== undefined && text !== null) node.textContent = String(text);
        return node;
      }

      // Header metadata
      const headerMeta = document.getElementById("header-meta");
      function addMeta(label, value) {
        const wrap = el("div", "header-meta-item");
        wrap.appendChild(document.createTextNode(label + ": "));
        wrap.appendChild(el("strong", "", value));
        headerMeta.appendChild(wrap);
      }
      addMeta(I18N.currentSize, fmtBytes(VIEW.current_allocated_bytes || 0));
      addMeta(I18N.exportedAt, fmtTime(META.exportedAtUnix));
      addMeta(I18N.scannedAt, fmtTime(VIEW.scanned_at_unix));

      document.getElementById("btn-up").textContent = I18N.up;
      document.getElementById("btn-reset").textContent = I18N.reset;
      document.getElementById("hint-text").textContent = I18N.hint;
      document.getElementById("inspector-title").textContent = I18N.inspector;

      // Volume donut + legend
      function renderVolume() {
        const vol = VIEW.volume || {};
        const total = Math.max(vol.total_bytes || 0, 1);
        const segments = [
          { label: I18N.scanned, value: vol.scanned_bytes || 0, color: "var(--c-scanned)" },
          { label: I18N.unlocated, value: vol.unlocated_bytes || 0, color: "var(--c-unlocated)" },
          { label: I18N.systemOther, value: vol.system_and_other_bytes || 0, color: "var(--c-system)" },
          { label: I18N.systemReserved, value: vol.system_reserved_bytes || 0, color: "var(--c-reserved)" },
          { label: I18N.available, value: vol.available_bytes || 0, color: "var(--c-available)" },
        ];

        const svg = document.getElementById("volume-donut");
        while (svg.firstChild) svg.removeChild(svg.firstChild);

        const r = 46;
        const circ = 2 * Math.PI * r;
        const bgCircle = document.createElementNS("http://www.w3.org/2000/svg", "circle");
        bgCircle.setAttribute("cx", "60");
        bgCircle.setAttribute("cy", "60");
        bgCircle.setAttribute("r", String(r));
        bgCircle.setAttribute("fill", "none");
        bgCircle.setAttribute("stroke", "var(--border)");
        bgCircle.setAttribute("stroke-width", "14");
        svg.appendChild(bgCircle);

        let offset = 0;
        for (const seg of segments) {
          if (seg.value <= 0) continue;
          const frac = Math.min(1, seg.value / total);
          const len = frac * circ;
          const circle = document.createElementNS("http://www.w3.org/2000/svg", "circle");
          circle.setAttribute("cx", "60");
          circle.setAttribute("cy", "60");
          circle.setAttribute("r", String(r));
          circle.setAttribute("fill", "none");
          circle.setAttribute("stroke", seg.color);
          circle.setAttribute("stroke-width", "14");
          circle.setAttribute("stroke-dasharray", len.toFixed(2) + " " + circ.toFixed(2));
          circle.setAttribute("stroke-dashoffset", (-offset).toFixed(2));
          svg.appendChild(circle);
          offset += len;
        }

        document.getElementById("donut-total").textContent = fmtBytes(vol.total_bytes || 0);
        document.getElementById("donut-sub").textContent = vol.volume_mount || I18N.volumeTotal;

        const legend = document.getElementById("volume-legend");
        while (legend.firstChild) legend.removeChild(legend.firstChild);
        for (const seg of segments) {
          const item = el("div", "legend-item");
          const dot = el("span", "legend-dot");
          dot.style.background = seg.color;
          item.appendChild(dot);
          item.appendChild(el("span", "legend-label", seg.label));
          item.appendChild(
            el("span", "legend-val", fmtBytes(seg.value) + " (" + fmtPct(seg.value, total) + ")")
          );
          legend.appendChild(item);
        }
        if ((vol.purgeable_bytes || 0) > 0) {
          const item = el("div", "legend-item");
          item.appendChild(el("span", "legend-dot-outline"));
          item.appendChild(el("span", "legend-label", I18N.purgeableEstimate));
          item.appendChild(el("span", "legend-val", fmtBytes(vol.purgeable_bytes)));
          legend.appendChild(item);
        }
        const localSnapshots =
          VIEW.ledger && Array.isArray(VIEW.ledger.local_snapshots)
            ? VIEW.ledger.local_snapshots
            : [];
        if (localSnapshots.length > 0) {
          const item = el("div", "legend-item");
          const dot = el("span", "legend-dot");
          dot.style.background = "var(--c-snapshots)";
          item.appendChild(dot);
          item.appendChild(el("span", "legend-label", I18N.localSnapshots));
          const snapCountLabel =
            localSnapshots.length === 1
              ? I18N.snapshotSingular
              : localSnapshots.length + I18N.snapshotPluralSuffix;
          item.appendChild(el("span", "legend-val", snapCountLabel));
          legend.appendChild(item);
        }
      }
      renderVolume();

      // Navigation & selection state
      let navStack = [VIEW.tree];
      let selectedNode = VIEW.tree;
      let hoveredNode = null;
      let hitRects = [];
      let statusTimer = null;

      function showToast(msg) {
        const toast = document.getElementById("status-toast");
        toast.textContent = msg;
        if (statusTimer) clearTimeout(statusTimer);
        statusTimer = setTimeout(function () {
          toast.textContent = "";
        }, 2400);
      }

      function currentRoot() {
        return navStack[navStack.length - 1];
      }

      function findPathInSubtree(root, targetKey) {
        if (root.key === targetKey) return [root];
        const children = root.children || [];
        for (let i = 0; i < children.length; i++) {
          const sub = findPathInSubtree(children[i], targetKey);
          if (sub) return [root].concat(sub);
        }
        return null;
      }

      function drillInto(node) {
        if (!node || !node.children || node.children.length === 0) {
          showToast(I18N.noDeeper);
          return;
        }
        const cur = currentRoot();
        if (node.key === cur.key) return;
        const relPath = findPathInSubtree(cur, node.key);
        if (relPath && relPath.length > 1) {
          navStack = navStack.concat(relPath.slice(1));
        } else {
          navStack.push(node);
        }
        selectedNode = node;
        hoveredNode = null;
        renderAll();
      }

      function navigateToIndex(idx) {
        if (idx < 0 || idx >= navStack.length) return;
        navStack = navStack.slice(0, idx + 1);
        selectedNode = currentRoot();
        hoveredNode = null;
        renderAll();
      }

      document.getElementById("btn-up").addEventListener("click", function () {
        if (navStack.length > 1) navigateToIndex(navStack.length - 2);
      });

      document.getElementById("btn-reset").addEventListener("click", function () {
        if (navStack.length > 1) navigateToIndex(0);
      });

      window.addEventListener("keydown", function (ev) {
        if (ev.key === "Escape" && navStack.length > 1) {
          navigateToIndex(navStack.length - 2);
        }
      });

      function renderBreadcrumbs() {
        const container = document.getElementById("breadcrumbs");
        while (container.firstChild) container.removeChild(container.firstChild);
        navStack.forEach(function (node, idx) {
          if (idx > 0) {
            container.appendChild(el("span", "crumb-sep", "/"));
          }
          const displayName = localizeNodeName(node);
          const btn = el(
            "button",
            "crumb-btn" + (idx === navStack.length - 1 ? " active" : ""),
            displayName
          );
          btn.type = "button";
          btn.title = node.path || displayName;
          btn.addEventListener("click", function () {
            navigateToIndex(idx);
          });
          container.appendChild(btn);
        });
        document.getElementById("btn-up").disabled = navStack.length <= 1;
        document.getElementById("btn-reset").disabled = navStack.length <= 1;
      }

      function renderInspector() {
        const node = selectedNode || currentRoot();
        const root = currentRoot();
        document.getElementById("inspector-kind").textContent = kindLabel(node.kind);

        const body = document.getElementById("inspector-body");
        while (body.firstChild) body.removeChild(body.firstChild);

        body.appendChild(el("div", "sel-name", localizeNodeName(node)));
        body.appendChild(el("div", "sel-path", node.path || ""));

        const actionRow = el("div", "toolbar-actions");
        const copyBtn = el("button", "btn", I18N.copyPath);
        copyBtn.type = "button";
        copyBtn.addEventListener("click", function () {
          if (navigator.clipboard && navigator.clipboard.writeText) {
            navigator.clipboard.writeText(node.path || "").then(function () {
              showToast(I18N.copied);
            });
          }
        });
        actionRow.appendChild(copyBtn);

        if (node.key !== root.key && node.children && node.children.length > 0) {
          const drillBtn = el("button", "btn", I18N.drillIn);
          drillBtn.type = "button";
          drillBtn.addEventListener("click", function () {
            drillInto(node);
          });
          actionRow.appendChild(drillBtn);
        }
        body.appendChild(actionRow);

        const grid = el("div", "stats-grid");
        function addStat(label, value) {
          const box = el("div", "stat-box");
          box.appendChild(el("div", "stat-label", label));
          box.appendChild(el("div", "stat-value", value));
          grid.appendChild(box);
        }
        addStat(I18N.allocated, fmtBytes(node.allocated_bytes || 0));
        addStat(I18N.share, fmtPct(node.allocated_bytes || 0, root.allocated_bytes || 0));
        addStat(I18N.files, (node.file_count || 0).toLocaleString());
        addStat(I18N.dirs, (node.dir_count || 0).toLocaleString());
        body.appendChild(grid);

        if (node.mtime_secs) {
          const mBox = el("div", "stat-box");
          mBox.appendChild(el("div", "stat-label", I18N.modified));
          mBox.appendChild(el("div", "stat-value", fmtTime(node.mtime_secs)));
          body.appendChild(mBox);
        }

        const children = (node.children || []).slice().sort(function (a, b) {
          return (b.allocated_bytes || 0) - (a.allocated_bytes || 0);
        });
        body.appendChild(el("div", "children-heading", I18N.childrenTitle));

        if (children.length === 0) {
          body.appendChild(el("div", "stat-label", I18N.emptyChildren));
        } else {
          const list = el("div", "child-list");
          children.slice(0, 60).forEach(function (child) {
            const row = el(
              "button",
              "child-row" + (selectedNode && selectedNode.key === child.key ? " selected" : "")
            );
            row.type = "button";
            row.appendChild(el("span", "child-name", localizeNodeName(child)));
            row.appendChild(el("span", "child-size", fmtBytes(child.allocated_bytes || 0)));
            row.addEventListener("click", function () {
              selectedNode = child;
              renderInspector();
              drawTreemap();
            });
            row.addEventListener("dblclick", function () {
              drillInto(child);
            });
            list.appendChild(row);
          });
          body.appendChild(list);
        }
      }

      // Squarified treemap layout
      function squarify(items, x, y, w, h) {
        const result = [];
        const valid = items
          .filter(function (it) { return (it.allocated_bytes || 0) > 0; })
          .slice()
          .sort(function (a, b) { return b.allocated_bytes - a.allocated_bytes; });
        if (valid.length === 0 || w <= 0 || h <= 0) return result;

        let totalVal = 0;
        for (let i = 0; i < valid.length; i++) totalVal += valid[i].allocated_bytes;
        if (totalVal <= 0) return result;

        const scale = (w * h) / totalVal;
        const areas = valid.map(function (it) { return it.allocated_bytes * scale; });

        let rx = x;
        let ry = y;
        let rw = w;
        let rh = h;
        let idx = 0;

        function worstRatio(rowAreas, sideLen) {
          if (rowAreas.length === 0 || sideLen <= 0) return Infinity;
          let sum = 0;
          let maxA = 0;
          let minA = Infinity;
          for (let i = 0; i < rowAreas.length; i++) {
            const a = rowAreas[i];
            sum += a;
            if (a > maxA) maxA = a;
            if (a < minA) minA = a;
          }
          if (minA <= 0 || sum <= 0) return Infinity;
          const s2 = sideLen * sideLen;
          const sum2 = sum * sum;
          return Math.max((s2 * maxA) / sum2, sum2 / (s2 * minA));
        }

        while (idx < valid.length && rw > 0.5 && rh > 0.5) {
          const horizontal = rw >= rh;
          const shortSide = horizontal ? rh : rw;
          const rowItems = [valid[idx]];
          const rowAreas = [areas[idx]];
          idx++;

          let best = worstRatio(rowAreas, shortSide);
          while (idx < valid.length) {
            rowAreas.push(areas[idx]);
            const candidate = worstRatio(rowAreas, shortSide);
            if (candidate <= best) {
              rowItems.push(valid[idx]);
              best = candidate;
              idx++;
            } else {
              rowAreas.pop();
              break;
            }
          }

          let rowSum = 0;
          for (let i = 0; i < rowAreas.length; i++) rowSum += rowAreas[i];
          const stripThickness = rowSum / shortSide;

          if (horizontal) {
            let cy = ry;
            for (let i = 0; i < rowItems.length; i++) {
              const itemH = stripThickness > 0 ? rowAreas[i] / stripThickness : 0;
              result.push({ node: rowItems[i], x: rx, y: cy, w: stripThickness, h: itemH });
              cy += itemH;
            }
            rx += stripThickness;
            rw = Math.max(0, rw - stripThickness);
          } else {
            let cx = rx;
            for (let i = 0; i < rowItems.length; i++) {
              const itemW = stripThickness > 0 ? rowAreas[i] / stripThickness : 0;
              result.push({ node: rowItems[i], x: cx, y: ry, w: itemW, h: stripThickness });
              cx += itemW;
            }
            ry += stripThickness;
            rh = Math.max(0, rh - stripThickness);
          }
        }

        return result;
      }

      // Warm Morandi palette aligned with the Disk Map desktop app.
      const MORANDI_PALETTE = [
        "#9CB5A8",
        "#C9B7A2",
        "#A6B5C6",
        "#C5B0B4",
        "#B5B99E",
        "#C7BA99",
        "#A8B7B9",
        "#B9AEBE",
      ];
      const darkMedia = window.matchMedia("(prefers-color-scheme: dark)");

      function parseHex(hex) {
        const clean = hex.replace("#", "");
        return [
          parseInt(clean.slice(0, 2), 16),
          parseInt(clean.slice(2, 4), 16),
          parseInt(clean.slice(4, 6), 16),
        ];
      }

      function mixHex(hexA, hexB, weightB) {
        const a = parseHex(hexA);
        const b = parseHex(hexB);
        const w = Math.max(0, Math.min(1, weightB));
        const r = Math.round(a[0] * (1 - w) + b[0] * w);
        const g = Math.round(a[1] * (1 - w) + b[1] * w);
        const bl = Math.round(a[2] * (1 - w) + b[2] * w);
        return "rgb(" + r + ", " + g + ", " + bl + ")";
      }

      function tileColors(node, hueIndex, depth, isDark) {
        if (node.kind === "summary") {
          return isDark
            ? { fill: "#282c31", header: "#32373d", border: "#181b1e", text: "#d7d3cb" }
            : { fill: "#e6e0d6", header: "#dbd4c8", border: "#f8f6f1", text: "#38332c" };
        }
        const base = MORANDI_PALETTE[hueIndex % MORANDI_PALETTE.length];
        if (isDark) {
          const darkBase = "#181a1c";
          if (node.kind === "file") {
            const w = Math.min(0.72, 0.44 + depth * 0.06);
            return {
              fill: mixHex(base, darkBase, w),
              header: mixHex(base, darkBase, Math.max(0.32, w - 0.1)),
              border: "rgba(18, 20, 22, 0.85)",
              text: "#f0ede7",
            };
          }
          const w = Math.min(0.78, 0.56 + depth * 0.05);
          return {
            fill: mixHex(base, darkBase, w),
            header: mixHex(base, darkBase, Math.max(0.36, w - 0.14)),
            border: "rgba(18, 20, 22, 0.9)",
            text: "#f0ede7",
          };
        }
        const ivory = "#faf8f4";
        if (node.kind === "file") {
          const w = Math.min(0.45, 0.14 + depth * 0.07);
          return {
            fill: mixHex(base, ivory, w),
            header: base,
            border: "#f8f6f1",
            text: "#221f1b",
          };
        }
        const fillWeight = Math.min(0.62, 0.34 + depth * 0.07);
        const headerWeight = Math.max(0.05, fillWeight - 0.24);
        return {
          fill: mixHex(base, ivory, fillWeight),
          header: mixHex(base, ivory, headerWeight),
          border: "#f8f6f1",
          text: "#221f1b",
        };
      }

      const canvas = document.getElementById("treemap-canvas");
      const canvasHost = document.getElementById("canvas-host");
      const ctx = canvas.getContext("2d");

      function truncateText(text, maxWidth) {
        if (maxWidth <= 8) return "";
        if (ctx.measureText(text).width <= maxWidth) return text;
        let lo = 0;
        let hi = text.length;
        while (lo < hi) {
          const mid = (lo + hi + 1) >> 1;
          if (ctx.measureText(text.slice(0, mid) + "…").width <= maxWidth) {
            lo = mid;
          } else {
            hi = mid - 1;
          }
        }
        return lo > 0 ? text.slice(0, lo) + "…" : "";
      }

      function drawTreemap() {
        const rect = canvasHost.getBoundingClientRect();
        const width = Math.max(200, Math.floor(rect.width));
        const height = Math.max(240, Math.floor(rect.height));
        const dpr = window.devicePixelRatio || 1;
        canvas.width = Math.floor(width * dpr);
        canvas.height = Math.floor(height * dpr);
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

        const isDark = darkMedia.matches;
        ctx.fillStyle = isDark ? "#151718" : "#f2eee7";
        ctx.fillRect(0, 0, width, height);

        hitRects = [];
        const root = currentRoot();
        const topChildren = root.children || [];
        if (topChildren.length === 0) {
          ctx.fillStyle = isDark ? "#9da2a6" : "#6c655c";
          ctx.font = "13px -apple-system, BlinkMacSystemFont, sans-serif";
          ctx.textAlign = "center";
          ctx.textBaseline = "middle";
          ctx.fillText(I18N.emptyCanvas, width / 2, height / 2);
          return;
        }

        const pad = 4;
        function renderLevel(items, x, y, w, h, depth, branchHue) {
          const placed = squarify(items, x, y, w, h);
          for (let i = 0; i < placed.length; i++) {
            const p = placed[i];
            if (p.w < 1.5 || p.h < 1.5) continue;
            const hueIdx = depth === 0 ? i : branchHue;
            const colors = tileColors(p.node, hueIdx, depth, isDark);
            const hasChildren =
              p.node.kind === "directory" &&
              p.node.children &&
              p.node.children.length > 0;
            const headerH = 19;
            const canNest = hasChildren && p.w >= 54 && p.h >= headerH + 26 && depth < 4;

            ctx.fillStyle = colors.fill;
            ctx.fillRect(p.x, p.y, p.w, p.h);

            if (canNest) {
              ctx.fillStyle = colors.header;
              ctx.fillRect(p.x, p.y, p.w, headerH);
            }

            ctx.strokeStyle = colors.border;
            ctx.lineWidth = 1;
            ctx.strokeRect(p.x + 0.5, p.y + 0.5, Math.max(0, p.w - 1), Math.max(0, p.h - 1));

            hitRects.push({
              node: p.node,
              x: p.x,
              y: p.y,
              w: p.w,
              h: p.h,
            });

            if (p.w >= 38 && p.h >= 18) {
              ctx.save();
              ctx.fillStyle = colors.text;
              ctx.font =
                (canNest ? "600 11px " : "500 11px ") +
                "-apple-system, BlinkMacSystemFont, sans-serif";
              ctx.textAlign = "left";
              ctx.textBaseline = "top";
              const displayName = localizeNodeName(p.node);
              const label = displayName + (p.w >= 110 ? " · " + fmtBytes(p.node.allocated_bytes) : "");
              const clipped = truncateText(label, p.w - 10);
              if (clipped) {
                ctx.fillText(clipped, p.x + 5, p.y + (canNest ? 3 : 4));
              }
              ctx.restore();
            }

            if (canNest) {
              const innerPad = 3;
              renderLevel(
                p.node.children,
                p.x + innerPad,
                p.y + headerH + innerPad,
                p.w - innerPad * 2,
                p.h - headerH - innerPad * 2,
                depth + 1,
                hueIdx
              );
            }
          }
        }

        renderLevel(topChildren, pad, pad, width - pad * 2, height - pad * 2, 0, 0);

        // Draw selection & hover overlays
        function drawHighlight(target, stroke, lineWidth) {
          if (!target) return;
          for (let i = hitRects.length - 1; i >= 0; i--) {
            if (hitRects[i].node.key === target.key) {
              const r = hitRects[i];
              ctx.save();
              ctx.strokeStyle = stroke;
              ctx.lineWidth = lineWidth;
              ctx.strokeRect(r.x + 1, r.y + 1, Math.max(0, r.w - 2), Math.max(0, r.h - 2));
              ctx.restore();
              break;
            }
          }
        }

        drawHighlight(selectedNode, isDark ? "#9cb5a8" : "#4b6b5f", 2.5);
        if (hoveredNode && (!selectedNode || hoveredNode.key !== selectedNode.key)) {
          drawHighlight(hoveredNode, isDark ? "#eceae4" : "#26231f", 1.75);
        }
      }

      function hitTest(clientX, clientY) {
        const rect = canvas.getBoundingClientRect();
        const x = clientX - rect.left;
        const y = clientY - rect.top;
        for (let i = hitRects.length - 1; i >= 0; i--) {
          const r = hitRects[i];
          if (x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h) {
            return r.node;
          }
        }
        return null;
      }

      const tooltip = document.getElementById("tooltip");
      function showTooltip(node, clientX, clientY) {
        if (!node) {
          tooltip.style.display = "none";
          return;
        }
        while (tooltip.firstChild) tooltip.removeChild(tooltip.firstChild);
        const rootBytes = currentRoot().allocated_bytes || 0;
        tooltip.appendChild(el("div", "tooltip-title", localizeNodeName(node)));
        let metaText =
          kindLabel(node.kind) +
          " · " +
          fmtBytes(node.allocated_bytes || 0) +
          " (" +
          fmtPct(node.allocated_bytes || 0, rootBytes) +
          ")";
        if (node.children && node.children.length > 0) {
          metaText += " · " + I18N.doubleClickTip;
        }
        tooltip.appendChild(el("div", "tooltip-meta", metaText));
        if (node.path) {
          tooltip.appendChild(el("div", "tooltip-path", node.path));
        }

        tooltip.style.display = "block";
        const tw = tooltip.offsetWidth;
        const th = tooltip.offsetHeight;
        const left = Math.min(window.innerWidth - tw - 12, clientX + 14);
        const top = Math.min(window.innerHeight - th - 12, clientY + 14);
        tooltip.style.left = Math.max(8, left) + "px";
        tooltip.style.top = Math.max(8, top) + "px";
      }

      canvas.addEventListener("mousemove", function (ev) {
        const hit = hitTest(ev.clientX, ev.clientY);
        if (hit !== hoveredNode) {
          hoveredNode = hit;
          drawTreemap();
        }
        showTooltip(hit, ev.clientX, ev.clientY);
      });

      canvas.addEventListener("mouseleave", function () {
        if (hoveredNode !== null) {
          hoveredNode = null;
          drawTreemap();
        }
        tooltip.style.display = "none";
      });

      canvas.addEventListener("click", function (ev) {
        const hit = hitTest(ev.clientX, ev.clientY);
        if (hit) {
          selectedNode = hit;
          renderInspector();
          drawTreemap();
        }
      });

      canvas.addEventListener("dblclick", function (ev) {
        const hit = hitTest(ev.clientX, ev.clientY);
        if (hit) {
          drillInto(hit);
        }
      });

      function renderAll() {
        renderBreadcrumbs();
        renderInspector();
        drawTreemap();
      }

      if (typeof ResizeObserver !== "undefined") {
        new ResizeObserver(function () {
          drawTreemap();
        }).observe(canvasHost);
      } else {
        window.addEventListener("resize", drawTreemap);
      }

      if (darkMedia.addEventListener) {
        darkMedia.addEventListener("change", drawTreemap);
      }

      renderAll();
    })();
  </script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ApfsLocalSnapshot, PhysicalLedger, ScanMode, SummaryKind, TreeItemKind, TreemapNodeView,
        ViewPayload, VolumeSummary,
    };
    use crate::policy::PathPurpose;

    fn sample_view_with_summaries_and_ledger() -> ViewPayload {
        ViewPayload {
            root_path: "/tmp/demo".to_string(),
            current_node_id: 0,
            current_path: "/tmp/demo".to_string(),
            current_name: "demo".to_string(),
            current_allocated_bytes: 1_000_000,
            current_file_count: 15,
            current_dir_count: 4,
            current_mtime_secs: 1_700_000_000,
            current_complete: true,
            breadcrumbs: Vec::new(),
            volume: VolumeSummary {
                volume_mount: "/".to_string(),
                total_bytes: 500_000_000_000,
                scanned_bytes: 1_000_000,
                unlocated_bytes: 0,
                system_and_other_bytes: 100_000_000_000,
                system_reserved_bytes: 10_000_000_000,
                available_bytes: 389_999_000_000,
                purgeable_bytes: 12_345_678_900,
                scanned_overcount_bytes: 0,
            },
            tree: TreemapNodeView {
                key: "dir:0".to_string(),
                node_id: Some(0),
                name: "demo".to_string(),
                folded_segments: Vec::new(),
                path: "/tmp/demo".to_string(),
                kind: TreeItemKind::Directory,
                allocated_bytes: 1_000_000,
                file_count: 15,
                dir_count: 4,
                mtime_secs: 1_700_000_000,
                complete: true,
                aggregated: false,
                purpose: PathPurpose::General,
                summary_kind: None,
                children: vec![
                    TreemapNodeView {
                        key: "summary:1".to_string(),
                        node_id: None,
                        name: "零散文件 · 汇总".to_string(),
                        folded_segments: Vec::new(),
                        path: "/tmp/demo".to_string(),
                        kind: TreeItemKind::Summary,
                        allocated_bytes: 400_000,
                        file_count: 5,
                        dir_count: 0,
                        mtime_secs: 1_700_000_000,
                        complete: true,
                        aggregated: false,
                        purpose: PathPurpose::General,
                        summary_kind: Some(SummaryKind::LooseFiles),
                        children: Vec::new(),
                    },
                    TreemapNodeView {
                        key: "summary:2".to_string(),
                        node_id: None,
                        name: "其余项目 · 汇总".to_string(),
                        folded_segments: Vec::new(),
                        path: "/tmp/demo".to_string(),
                        kind: TreeItemKind::Summary,
                        allocated_bytes: 350_000,
                        file_count: 6,
                        dir_count: 2,
                        mtime_secs: 1_700_000_000,
                        complete: true,
                        aggregated: false,
                        purpose: PathPurpose::General,
                        summary_kind: Some(SummaryKind::OtherItems),
                        children: Vec::new(),
                    },
                    TreemapNodeView {
                        key: "summary:3".to_string(),
                        node_id: None,
                        name: ".git · 汇总".to_string(),
                        folded_segments: Vec::new(),
                        path: "/tmp/demo/.git".to_string(),
                        kind: TreeItemKind::Summary,
                        allocated_bytes: 250_000,
                        file_count: 4,
                        dir_count: 1,
                        mtime_secs: 1_700_000_000,
                        complete: true,
                        aggregated: false,
                        purpose: PathPurpose::General,
                        summary_kind: Some(SummaryKind::Git),
                        children: Vec::new(),
                    },
                ],
            },
            direct_rows: Vec::new(),
            largest_files: Vec::new(),
            deep_culprits: Vec::new(),
            error_count: 0,
            last_mode: ScanMode::Full,
            last_duration_ms: 12,
            last_dirty_dirs: 0,
            scanned_at_unix: 1_700_000_000,
            total_dirs: 5,
            total_files: 15,
            cancelled: false,
            include_cloud: false,
            summarize_small: true,
            excluded_paths: Vec::new(),
            ledger: Some(PhysicalLedger {
                physical_device: "disk0".to_string(),
                physical_bytes: 500_000_000_000,
                layout_remainder_bytes: 0,
                data_volume_device: Some("disk3s5".to_string()),
                data_volume_used_bytes: Some(110_000_000_000),
                same_data_volume: true,
                containers: Vec::new(),
                local_snapshots: vec![
                    ApfsLocalSnapshot {
                        name: "com.apple.TimeMachine.2026-01-01-000000.local".to_string(),
                        xid: 101,
                        date: "2026-01-01-000000".to_string(),
                        purgeable: true,
                    },
                    ApfsLocalSnapshot {
                        name: "com.apple.TimeMachine.2026-01-02-000000.local".to_string(),
                        xid: 102,
                        date: "2026-01-02-000000".to_string(),
                        purgeable: true,
                    },
                ],
            }),
            dataless_file_count: 0,
            file_categories: Vec::new(),
            total_direct_rows: 0,
            total_largest_files: 0,
        }
    }

    #[test]
    fn offline_html_uses_morandi_palette_and_localizes_summaries_and_volume_details() {
        let view = sample_view_with_summaries_and_ledger();

        let html_en = render_offline_html(&view, "en");
        for hex in [
            "#9CB5A8", "#C9B7A2", "#A6B5C6", "#C5B0B4", "#B5B99E", "#C7BA99", "#A8B7B9", "#B9AEBE",
        ] {
            assert!(
                html_en.contains(hex),
                "expected Morandi palette color {} in offline HTML",
                hex
            );
        }
        assert!(html_en.contains("Loose files"));
        assert!(html_en.contains("Other items"));
        assert!(html_en.contains(".git · Summary"));
        assert!(
            !html_en.contains("零散文件 · 汇总"),
            "English HTML export must not contain Chinese loose files summary label"
        );
        assert!(
            !html_en.contains("其余项目 · 汇总"),
            "English HTML export must not contain Chinese other items summary label"
        );
        assert!(
            !html_en.contains(".git · 汇总"),
            "English HTML export must not contain Chinese git summary label"
        );
        assert!(html_en.contains("Purgeable (est.)"));
        assert!(html_en.contains("APFS Local Snapshots"));
        assert!(html_en.contains("\"local_snapshots\""));

        let html_zh = render_offline_html(&view, "zh-CN");
        assert!(html_zh.contains("零散文件 · 汇总"));
        assert!(html_zh.contains("其余项目 · 汇总"));
        assert!(html_zh.contains(".git · 汇总"));
        assert!(html_zh.contains("可清除（估算）"));
        assert!(html_zh.contains("APFS 本地快照"));
    }
}
