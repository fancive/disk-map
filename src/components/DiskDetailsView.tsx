import { useState } from "react";
import { localizeNodeName, useI18n } from "../i18n";
import type { ApfsVolumeEntry, DiskRowItem, PhysicalLedger } from "../types";
import { formatBytes, formatCount, formatPercent, formatTimestamp } from "../utils/format";

interface DiskDetailsViewProps {
  directRows: DiskRowItem[];
  largestFiles: DiskRowItem[];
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

const VOLUME_PALETTE = [
  "#90A58B",
  "#CF9E85",
  "#CCB686",
  "#96AEBF",
  "#B8A9B8",
  "#A3B5AF",
];
const METADATA_COLOR = "#B8B4AC";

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
  const [mode, setMode] = useState<"children" | "files" | "ledger">("children");
  const [copiedCmd, setCopiedCmd] = useState(false);
  const rows = mode === "children" ? directRows : largestFiles;
  const totalCount =
    mode === "children"
      ? (totalDirectRows ?? directRows.length)
      : (totalLargestFiles ?? largestFiles.length);
  const isTruncated = mode !== "ledger" && totalCount > rows.length;
  const localSnapshots = ledger?.local_snapshots ?? [];

  async function handleCopyDiagCommand() {
    try {
      await navigator.clipboard.writeText(READ_ONLY_SNAPSHOT_CMD);
      setCopiedCmd(true);
      setTimeout(() => setCopiedCmd(false), 1600);
    } catch {
      // Ignore clipboard failures in restricted environments.
    }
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
      ) : (
        <>
          {isTruncated && (
            <div className="details-truncation-banner" role="status">
              {messages.details.truncationBanner(
                formatCount(rows.length, locale),
                formatCount(totalCount, locale),
              )}
            </div>
          )}
          <div className="table-scroll">
            <table className="disk-table">
              <thead>
                <tr>
                  <th>{messages.details.columns.nameAndPath}</th>
                  <th className="col-num">{messages.details.columns.size}</th>
                  <th className="col-bar">{messages.details.columns.share}</th>
                  <th className="col-num">{messages.details.columns.files}</th>
                  <th className="col-num">{messages.details.columns.modified}</th>
                  <th className="col-actions">{messages.details.columns.actions}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => {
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
                {rows.length === 0 && (
                  <tr>
                    <td colSpan={6} className="table-empty">
                      {messages.details.empty}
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
