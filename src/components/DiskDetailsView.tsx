import { useMemo, useState } from "react";
import { localizeNodeName, useI18n } from "../i18n";
import type {
  ApfsVolumeEntry,
  DiskRowItem,
  FileCategory,
  FileCategoryStat,
  PhysicalLedger,
} from "../types";
import { formatBytes, formatCount, formatPercent, formatTimestamp } from "../utils/format";

interface DiskDetailsViewProps {
  directRows: DiskRowItem[];
  largestFiles: DiskRowItem[];
  fileCategories?: FileCategoryStat[];
  totalDirectRows?: number;
  totalLargestFiles?: number;
  ledger?: PhysicalLedger | null;
  scannedBytes: number;
  queuedPaths?: Set<string>;
  onDrillDown: (nodeId: number) => void;
  onLocateRow?: (item: DiskRowItem) => void;
  onToggleQueue?: (item: DiskRowItem) => void;
  onReveal: (path: string) => void;
  onRequestTrash: (item: DiskRowItem) => void;
  onContextMenuRow?: (item: DiskRowItem, clientX: number, clientY: number) => void;
}

type DetailsMode = "children" | "files" | "categories" | "ledger";
type SortColumn = "name" | "size" | "files" | "modified";
type SortDirection = "asc" | "desc";
type KindFilter = "all" | "directory" | "file";

const VOLUME_PALETTE = [
  "#90A58B",
  "#CF9E85",
  "#CCB686",
  "#96AEBF",
  "#B8A9B8",
  "#A3B5AF",
];
const METADATA_COLOR = "#B8B4AC";

const CATEGORY_COLORS: Record<FileCategory, string> = {
  video: "#C2847A",
  audio: "#B89CB0",
  image: "#CCB686",
  archive_installer: "#CF9E85",
  disk_image_vm: "#A88B7D",
  model_weights: "#8D9DB6",
  code_text: "#90A58B",
  document: "#96AEBF",
  binary_lib: "#8FA8A2",
  other: "#B8B4AC",
};

function pickVolumeColor(
  vol: ApfsVolumeEntry,
  index: number,
  dataDevice: string | null,
): string {
  if ((dataDevice && vol.device === dataDevice) || vol.name === "Data") {
    return "#90A58B";
  }
  const lower = vol.name.toLowerCase();
  if (lower.includes("macintosh")) return "#CF9E85";
  if (lower === "vm") return "#CCB686";
  if (lower === "preboot") return "#96AEBF";
  if (lower === "recovery") return "#B8A9B8";
  return VOLUME_PALETTE[index % VOLUME_PALETTE.length];
}

const READ_ONLY_SNAPSHOT_CMD = "tmutil listlocalsnapshots /";

export function DiskDetailsView({
  directRows,
  largestFiles,
  fileCategories,
  totalDirectRows,
  totalLargestFiles,
  ledger,
  scannedBytes,
  queuedPaths,
  onDrillDown,
  onLocateRow,
  onToggleQueue,
  onReveal,
  onRequestTrash,
  onContextMenuRow,
}: DiskDetailsViewProps) {
  const { locale, messages } = useI18n();
  const [mode, setMode] = useState<DetailsMode>("children");
  const [sortCol, setSortCol] = useState<SortColumn>("size");
  const [sortDir, setSortDir] = useState<SortDirection>("desc");
  const [filterText, setFilterText] = useState("");
  const [kindFilter, setKindFilter] = useState<KindFilter>("all");
  const [copiedCmd, setCopiedCmd] = useState(false);

  const sourceRows = mode === "children" ? directRows : largestFiles;
  const totalCount =
    mode === "children"
      ? (totalDirectRows ?? directRows.length)
      : (totalLargestFiles ?? largestFiles.length);
  const isTableMode = mode === "children" || mode === "files";
  const isTruncated = isTableMode && totalCount > sourceRows.length;
  const localSnapshots = ledger?.local_snapshots ?? [];

  const handleSortClick = (col: SortColumn) => {
    if (sortCol === col) {
      setSortDir((prev) => (prev === "desc" ? "asc" : "desc"));
    } else {
      setSortCol(col);
      setSortDir(col === "name" ? "asc" : "desc");
    }
  };

  const processedRows = useMemo(() => {
    if (!isTableMode) return [];
    const query = filterText.trim().toLowerCase();
    const filtered = sourceRows.filter((row) => {
      if (mode === "children" && kindFilter !== "all" && row.kind !== kindFilter) {
        return false;
      }
      if (!query) return true;
      const displayName = localizeNodeName(row, messages).toLowerCase();
      return (
        displayName.includes(query) ||
        row.name.toLowerCase().includes(query) ||
        row.path.toLowerCase().includes(query)
      );
    });

    const dir = sortDir === "asc" ? 1 : -1;
    return [...filtered].sort((a, b) => {
      let cmp = 0;
      switch (sortCol) {
        case "name":
          cmp = localizeNodeName(a, messages).localeCompare(
            localizeNodeName(b, messages),
            locale,
            { sensitivity: "base", numeric: true },
          );
          break;
        case "size":
          cmp = a.allocated_bytes - b.allocated_bytes;
          break;
        case "files":
          cmp = a.file_count - b.file_count;
          break;
        case "modified":
          cmp = a.mtime_secs - b.mtime_secs;
          break;
      }
      if (cmp !== 0) return cmp * dir;
      return b.allocated_bytes - a.allocated_bytes;
    });
  }, [filterText, isTableMode, kindFilter, locale, messages, mode, sortCol, sortDir, sourceRows]);

  const sortedCategories = useMemo(() => {
    const items = (fileCategories ?? []).filter(
      (c) => c.allocated_bytes > 0 || c.file_count > 0,
    );
    return [...items].sort((a, b) => {
      if (b.allocated_bytes !== a.allocated_bytes) {
        return b.allocated_bytes - a.allocated_bytes;
      }
      return b.file_count - a.file_count;
    });
  }, [fileCategories]);

  const categoryTotals = useMemo(() => {
    let bytes = 0;
    let files = 0;
    for (const c of sortedCategories) {
      bytes += c.allocated_bytes;
      files += c.file_count;
    }
    return { bytes, files };
  }, [sortedCategories]);

  const isFiltered =
    filterText.trim().length > 0 || (mode === "children" && kindFilter !== "all");

  async function handleCopyDiagCommand() {
    try {
      await navigator.clipboard.writeText(READ_ONLY_SNAPSHOT_CMD);
      setCopiedCmd(true);
      setTimeout(() => setCopiedCmd(false), 1600);
    } catch {
      // Ignore clipboard failures in restricted environments.
    }
  }

  function renderSortHeader(
    col: SortColumn,
    label: string,
    alignRight = false,
  ) {
    const active = sortCol === col;
    const ariaSort = active
      ? sortDir === "asc"
        ? "ascending"
        : "descending"
      : "none";
    const arrow = active ? (sortDir === "desc" ? "↓" : "↑") : "↕";
    return (
      <th className={alignRight ? "col-num" : undefined} aria-sort={ariaSort}>
        <button
          type="button"
          className={`sort-header-btn${active ? " is-active" : ""}${alignRight ? " is-right" : ""}`}
          aria-label={messages.details.sortBy(label)}
          onClick={() => handleSortClick(col)}
        >
          <span>{label}</span>
          <span className="sort-arrow" aria-hidden="true">
            {arrow}
          </span>
        </button>
      </th>
    );
  }

  return (
    <section className="details-panel">
      <div className="details-toolbar">
        <div
          className="segmented-control"
          role="tablist"
          aria-label={messages.details.viewSwitchAria}
        >
          <button
            type="button"
            role="tab"
            aria-selected={mode === "children"}
            className={mode === "children" ? "seg-active" : ""}
            onClick={() => setMode("children")}
          >
            {messages.details.directItems(formatCount(directRows.length, locale))}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "files"}
            className={mode === "files" ? "seg-active" : ""}
            onClick={() => setMode("files")}
          >
            {messages.details.largestFiles(formatCount(largestFiles.length, locale))}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "categories"}
            className={mode === "categories" ? "seg-active" : ""}
            onClick={() => setMode("categories")}
          >
            {messages.details.fileTypes}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "ledger"}
            className={mode === "ledger" ? "seg-active" : ""}
            onClick={() => setMode("ledger")}
          >
            {messages.details.apfsLedger}
          </button>
        </div>
      </div>

      {mode === "ledger" ? (
        <div className="ledger-scroll">
          {!ledger ? (
            <div className="ledger-empty">{messages.details.ledger.unavailable}</div>
          ) : (
            <div className="ledger-content">
              <div className="ledger-header">
                <h3 className="ledger-title">
                  {ledger.physical_device} · {formatBytes(ledger.physical_bytes)}
                </h3>
                <p className="ledger-note">{messages.details.ledger.diskImagesNote}</p>
              </div>

              <div className="ledger-containers">
                {ledger.containers.map((container) => {
                  const capacity = Math.max(container.capacity_bytes, 1);
                  const coloredVolumes = container.volumes.map((vol, idx) => ({
                    vol,
                    color: pickVolumeColor(vol, idx, ledger.data_volume_device),
                  }));

                  return (
                    <div className="ledger-container" key={container.device}>
                      <div className="ledger-container-header">
                        <span className="ledger-container-title">
                          {messages.details.ledger.containerLabel(container.device)}
                        </span>
                        <span className="ledger-container-cap">
                          {formatBytes(container.capacity_bytes)}
                        </span>
                      </div>

                      <div className="ledger-bar" role="img" aria-label={container.device}>
                        {coloredVolumes.map(({ vol, color }) =>
                          vol.used_bytes > 0 ? (
                            <div
                              key={vol.device}
                              className="ledger-bar-seg"
                              style={{
                                width: `${(vol.used_bytes / capacity) * 100}%`,
                                backgroundColor: color,
                              }}
                              title={`${vol.name} (${vol.device}): ${formatBytes(vol.used_bytes)} (${formatPercent(vol.used_bytes, capacity)})`}
                            />
                          ) : null,
                        )}
                        {container.metadata_remainder_bytes > 0 && (
                          <div
                            className="ledger-bar-seg"
                            style={{
                              width: `${(container.metadata_remainder_bytes / capacity) * 100}%`,
                              backgroundColor: METADATA_COLOR,
                            }}
                            title={`${messages.details.ledger.metadataAndOverhead}: ${formatBytes(container.metadata_remainder_bytes)} (${formatPercent(container.metadata_remainder_bytes, capacity)})`}
                          />
                        )}
                      </div>

                      <div className="ledger-rows">
                        {coloredVolumes.map(({ vol, color }) => (
                          <div className="ledger-row" key={vol.device}>
                            <span
                              className="ledger-swatch"
                              style={{ backgroundColor: color }}
                              aria-hidden="true"
                            />
                            <span className="ledger-row-name">
                              <span>{vol.name}</span>
                              <span className="ledger-row-device"> · {vol.device}</span>
                            </span>
                            <span className="ledger-row-bytes">{formatBytes(vol.used_bytes)}</span>
                            <span className="ledger-row-pct">
                              {formatPercent(vol.used_bytes, capacity)}
                            </span>
                          </div>
                        ))}
                        <div className="ledger-row">
                          <span
                            className="ledger-swatch"
                            style={{ backgroundColor: METADATA_COLOR }}
                            aria-hidden="true"
                          />
                          <span className="ledger-row-name">
                            {messages.details.ledger.metadataAndOverhead}
                          </span>
                          <span className="ledger-row-bytes">
                            {formatBytes(container.metadata_remainder_bytes)}
                          </span>
                          <span className="ledger-row-pct">
                            {formatPercent(container.metadata_remainder_bytes, capacity)}
                          </span>
                        </div>
                        <div className="ledger-row">
                          <span
                            className="ledger-swatch ledger-swatch-track"
                            aria-hidden="true"
                          />
                          <span className="ledger-row-name">
                            {messages.details.ledger.freeSpace}
                          </span>
                          <span className="ledger-row-bytes">
                            {formatBytes(container.free_bytes)}
                          </span>
                          <span className="ledger-row-pct">
                            {formatPercent(container.free_bytes, capacity)}
                          </span>
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>

              <div className="ledger-summary">
                <div className="ledger-summary-row">
                  <span className="ledger-summary-label">
                    {messages.details.ledger.partitionRemainder}
                  </span>
                  <span className="ledger-summary-bytes">
                    {formatBytes(ledger.layout_remainder_bytes)}
                  </span>
                  <span className="ledger-summary-pct">
                    {formatPercent(
                      ledger.layout_remainder_bytes,
                      Math.max(ledger.physical_bytes, 1),
                    )}
                  </span>
                </div>
                {ledger.same_data_volume && ledger.data_volume_used_bytes != null && (
                  <>
                    <div className="ledger-summary-row">
                      <span className="ledger-summary-label">
                        {messages.details.ledger.mappedInSpaceMap}
                      </span>
                      <span className="ledger-summary-bytes">{formatBytes(scannedBytes)}</span>
                      <span className="ledger-summary-pct">
                        {formatPercent(
                          scannedBytes,
                          Math.max(ledger.data_volume_used_bytes, 1),
                        )}
                      </span>
                    </div>
                    <div className="ledger-summary-row">
                      <span className="ledger-summary-label">
                        {messages.details.ledger.unlocatedOnDataVolume}
                      </span>
                      <span className="ledger-summary-bytes">
                        {formatBytes(Math.max(0, ledger.data_volume_used_bytes - scannedBytes))}
                      </span>
                      <span className="ledger-summary-pct">
                        {formatPercent(
                          Math.max(0, ledger.data_volume_used_bytes - scannedBytes),
                          Math.max(ledger.data_volume_used_bytes, 1),
                        )}
                      </span>
                    </div>
                  </>
                )}
              </div>

              <div className="ledger-snapshots">
                <div className="ledger-snapshots-header">
                  <h4 className="ledger-snapshots-title">
                    {messages.details.ledger.snapshotsTitle}
                  </h4>
                  <div className="ledger-diag-cmd">
                    <span className="ledger-diag-label">
                      {messages.details.ledger.snapshotDiagLabel}
                    </span>
                    <code>{READ_ONLY_SNAPSHOT_CMD}</code>
                    <button
                      type="button"
                      className="table-action-btn"
                      onClick={handleCopyDiagCommand}
                    >
                      {copiedCmd
                        ? messages.details.ledger.copiedCommand
                        : messages.details.ledger.copyCommand}
                    </button>
                  </div>
                </div>

                {localSnapshots.length === 0 ? (
                  <div className="ledger-snapshots-empty">
                    {messages.details.ledger.snapshotsEmpty}
                  </div>
                ) : (
                  <table className="disk-table snapshots-table">
                    <thead>
                      <tr>
                        <th>{messages.details.ledger.snapshotName}</th>
                        <th>{messages.details.ledger.snapshotDate}</th>
                        <th className="col-num">{messages.details.ledger.snapshotPurgeable}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {localSnapshots.map((snap) => (
                        <tr key={`${snap.name}-${snap.xid}`}>
                          <td className="snapshot-name-cell" title={snap.name}>
                            {snap.name}
                          </td>
                          <td className="muted-cell">{snap.date || "-"}</td>
                          <td className="col-num">
                            {snap.purgeable
                              ? messages.details.ledger.purgeableYes
                              : messages.details.ledger.purgeableNo}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
            </div>
          )}
        </div>
      ) : mode === "categories" ? (
        <div className="categories-scroll">
          {sortedCategories.length === 0 ? (
            <div className="ledger-empty">{messages.details.categories.empty}</div>
          ) : (
            <div className="categories-content">
              <div className="categories-header">
                <h3 className="ledger-title">{messages.details.categories.title}</h3>
                <p className="ledger-note">
                  {messages.details.categories.subtitle(
                    formatCount(categoryTotals.files, locale),
                    formatBytes(categoryTotals.bytes),
                  )}
                </p>
              </div>

              <div className="ledger-container">
                <div
                  className="ledger-bar categories-stacked-bar"
                  role="img"
                  aria-label={messages.details.categories.title}
                >
                  {sortedCategories.map((stat) => {
                    const total = Math.max(categoryTotals.bytes, 1);
                    const pct = (stat.allocated_bytes / total) * 100;
                    if (pct <= 0) return null;
                    const label = messages.details.categories.labels[stat.category];
                    return (
                      <div
                        key={stat.category}
                        className="ledger-bar-seg"
                        style={{
                          width: `${pct}%`,
                          backgroundColor: CATEGORY_COLORS[stat.category],
                        }}
                        title={`${label}: ${formatBytes(stat.allocated_bytes)} (${formatPercent(stat.allocated_bytes, total)})`}
                      />
                    );
                  })}
                </div>

                <table className="disk-table categories-table">
                  <thead>
                    <tr>
                      <th>{messages.details.categories.columnCategory}</th>
                      <th className="col-num">{messages.details.columns.files}</th>
                      <th className="col-num">{messages.details.columns.size}</th>
                      <th className="col-bar categories-bar-col">{messages.details.columns.share}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {sortedCategories.map((stat) => {
                      const total = Math.max(categoryTotals.bytes, 1);
                      const pct = (stat.allocated_bytes / total) * 100;
                      const color = CATEGORY_COLORS[stat.category];
                      const label = messages.details.categories.labels[stat.category];
                      return (
                        <tr key={stat.category}>
                          <td>
                            <span className="category-name-cell">
                              <span
                                className="ledger-swatch"
                                style={{ backgroundColor: color }}
                                aria-hidden="true"
                              />
                              <span className="category-label">{label}</span>
                            </span>
                          </td>
                          <td className="col-num">{formatCount(stat.file_count, locale)}</td>
                          <td className="col-num category-bytes-cell">
                            {formatBytes(stat.allocated_bytes)}
                          </td>
                          <td className="col-bar categories-bar-col">
                            <div className="share-bar-wrap">
                              <div className="share-bar-track">
                                <div
                                  className="share-bar-fill"
                                  style={{
                                    width: `${Math.min(100, Math.max(1, pct))}%`,
                                    backgroundColor: color,
                                  }}
                                />
                              </div>
                              <span className="share-bar-pct">
                                {formatPercent(stat.allocated_bytes, total)}
                              </span>
                            </div>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </div>
          )}
        </div>
      ) : (
        <>
          <div className="details-filter-bar">
            <div className="details-filter-input-wrap">
              <svg
                className="details-filter-icon"
                width="14"
                height="14"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <circle cx="11" cy="11" r="8" />
                <line x1="21" y1="21" x2="16.65" y2="16.65" />
              </svg>
              <input
                type="text"
                className="details-filter-input"
                placeholder={messages.details.filterPlaceholder}
                aria-label={messages.details.filterAria}
                value={filterText}
                onChange={(e) => setFilterText(e.target.value)}
              />
              {filterText && (
                <button
                  type="button"
                  className="details-filter-clear"
                  aria-label={messages.details.clearFilter}
                  onClick={() => setFilterText("")}
                >
                  ×
                </button>
              )}
            </div>

            {mode === "children" && (
              <div
                className="details-kind-pills"
                role="group"
                aria-label={messages.details.kindFilterAria}
              >
                {(
                  [
                    ["all", messages.details.kindAll],
                    ["directory", messages.details.kindFolders],
                    ["file", messages.details.kindFiles],
                  ] as const
                ).map(([value, label]) => (
                  <button
                    key={value}
                    type="button"
                    className={`kind-pill-btn${kindFilter === value ? " is-active" : ""}`}
                    aria-pressed={kindFilter === value}
                    onClick={() => setKindFilter(value)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            )}

            {isFiltered && (
              <span className="details-filter-count" role="status">
                {messages.details.filteredCount(
                  formatCount(processedRows.length, locale),
                  formatCount(sourceRows.length, locale),
                )}
              </span>
            )}
          </div>

          {isTruncated && (
            <div className="details-truncation-banner" role="status">
              {messages.details.truncationBanner(
                formatCount(sourceRows.length, locale),
                formatCount(totalCount, locale),
              )}
            </div>
          )}

          <div className="table-scroll">
            <table className="disk-table">
              <thead>
                <tr>
                  {renderSortHeader("name", messages.details.columns.nameAndPath)}
                  {renderSortHeader("size", messages.details.columns.size, true)}
                  <th className="col-bar">{messages.details.columns.share}</th>
                  {renderSortHeader("files", messages.details.columns.files, true)}
                  {renderSortHeader("modified", messages.details.columns.modified, true)}
                  <th className="col-actions">{messages.details.columns.actions}</th>
                </tr>
              </thead>
              <tbody>
                {processedRows.map((row) => {
                  const displayName = localizeNodeName(row, messages);
                  const isSummary = row.kind === "summary";
                  const isQueued = Boolean(queuedPaths?.has(row.path));
                  return (
                    <tr
                      key={row.key}
                      onContextMenu={(e) => {
                        if (!onContextMenuRow) return;
                        e.preventDefault();
                        onContextMenuRow(row, e.clientX, e.clientY);
                      }}
                    >
                      <td>
                        <div className="row-name-cell">
                          {row.kind === "directory" && row.node_id !== null ? (
                            <button
                              type="button"
                              className="row-link"
                              onClick={() => onDrillDown(row.node_id!)}
                            >
                              {displayName}
                            </button>
                          ) : (
                            <span className="row-filename">{displayName}</span>
                          )}
                          <span className="row-subpath" title={row.path}>
                            {row.path}
                          </span>
                        </div>
                      </td>
                      <td className="col-num">{formatBytes(row.allocated_bytes)}</td>
                      <td className="col-bar">
                        <div className="share-bar-wrap">
                          <div className="share-bar-track">
                            <div
                              className="share-bar-fill"
                              style={{ width: `${Math.min(100, Math.max(1, row.share_pct))}%` }}
                            />
                          </div>
                          <span className="share-bar-pct">{row.share_pct.toFixed(1)}%</span>
                        </div>
                      </td>
                      <td className="col-num">{formatCount(row.file_count, locale)}</td>
                      <td className="col-num">{formatTimestamp(row.mtime_secs)}</td>
                      <td className="col-actions">
                        {onLocateRow && !isSummary && (
                          <button
                            type="button"
                            className="table-action-btn"
                            onClick={() => onLocateRow(row)}
                          >
                            {messages.details.actionLocate}
                          </button>
                        )}
                        {onToggleQueue && !isSummary && (
                          <button
                            type="button"
                            className={`table-action-btn ${isQueued ? "queued" : ""}`}
                            onClick={() => onToggleQueue(row)}
                          >
                            {isQueued
                              ? messages.details.actionQueued
                              : messages.details.actionQueue}
                          </button>
                        )}
                        {!isSummary && (
                          <button
                            type="button"
                            className="table-action-btn"
                            onClick={() => onReveal(row.path)}
                          >
                            {messages.details.actionFinder}
                          </button>
                        )}
                        {!isSummary && (
                          <button
                            type="button"
                            className="table-action-btn danger"
                            onClick={() => onRequestTrash(row)}
                          >
                            {messages.details.actionTrash}
                          </button>
                        )}
                      </td>
                    </tr>
                  );
                })}
                {processedRows.length === 0 && (
                  <tr>
                    <td colSpan={6} className="table-empty">
                      {isFiltered && sourceRows.length > 0
                        ? messages.details.emptyFiltered
                        : messages.details.empty}
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        </>
      )}
    </section>
  );
}
