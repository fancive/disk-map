import { useCallback, useEffect, useState } from "react";
import { getSnapshotDiff, listHistoryBaselines, pinHistoryBaseline } from "../api";
import { useI18n } from "../i18n";
import type { DiffEntry, HistoryBaselineMeta, SnapshotDiff } from "../types";
import { formatBytes, formatTimestamp } from "../utils/format";

interface GrowthDiffViewProps {
  refreshKey: number;
  queuedPaths: Set<string>;
  onDiffLoaded: (diff: SnapshotDiff | null) => void;
  onHighlightOnMap: (diff: SnapshotDiff) => void;
  onLocateEntry: (entry: DiffEntry) => void;
  onToggleQueue: (entry: DiffEntry) => void;
  onBaselinePinned: () => void;
  onError: (err: unknown) => void;
}

function formatSignedBytes(delta: number): string {
  if (delta === 0) return "0 B";
  const prefix = delta > 0 ? "+" : "-";
  return `${prefix}${formatBytes(Math.abs(delta))}`;
}

export function GrowthDiffView({
  refreshKey,
  queuedPaths,
  onDiffLoaded,
  onHighlightOnMap,
  onLocateEntry,
  onToggleQueue,
  onBaselinePinned,
  onError,
}: GrowthDiffViewProps) {
  const { messages } = useI18n();
  const [baselines, setBaselines] = useState<HistoryBaselineMeta[]>([]);
  const [selectedId, setSelectedId] = useState<string>("");
  const [diff, setDiff] = useState<SnapshotDiff | null>(null);
  const [loadingBaselines, setLoadingBaselines] = useState(true);
  const [loadingDiff, setLoadingDiff] = useState(false);
  const [pinning, setPinning] = useState(false);
  const [pinLabel, setPinLabel] = useState("");

  const loadBaselines = useCallback(async () => {
    setLoadingBaselines(true);
    try {
      const list = await listHistoryBaselines();
      setBaselines(list);
      setSelectedId((prev) => {
        if (prev && list.some((b) => b.id === prev)) return prev;
        return list[0]?.id ?? "";
      });
    } catch (err) {
      onError(err);
    } finally {
      setLoadingBaselines(false);
    }
  }, [onError]);

  useEffect(() => {
    loadBaselines();
  }, [loadBaselines, refreshKey]);

  useEffect(() => {
    if (!selectedId) {
      setDiff(null);
      onDiffLoaded(null);
      return;
    }
    let cancelled = false;
    setLoadingDiff(true);
    getSnapshotDiff(selectedId)
      .then((result) => {
        if (!cancelled) {
          setDiff(result);
          onDiffLoaded(result);
          setLoadingDiff(false);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setLoadingDiff(false);
          onError(err);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [selectedId, refreshKey, onDiffLoaded, onError]);

  async function handlePin() {
    if (pinning) return;
    setPinning(true);
    try {
      const trimmed = pinLabel.trim();
      const created = await pinHistoryBaseline(trimmed.length > 0 ? trimmed : null);
      setPinLabel("");
      setBaselines((prev) => [created, ...prev.filter((b) => b.id !== created.id)]);
      setSelectedId(created.id);
      onBaselinePinned();
    } catch (err) {
      onError(err);
    } finally {
      setPinning(false);
    }
  }

  function formatBaselineOption(b: HistoryBaselineMeta): string {
    const time = formatTimestamp(b.captured_at_unix);
    const size = formatBytes(b.total_bytes);
    const tag = b.label ? `${b.label} · ` : b.pinned ? `[${messages.growth.pinnedBadge}] ` : "";
    return `${tag}${time} (${size})`;
  }

  const hasDiffContent = Boolean(
    diff &&
      (diff.top_grown.length > 0 || diff.top_shrunk.length > 0 || diff.moved_dirs.length > 0),
  );

  return (
    <section className="growth-panel" aria-label={messages.growth.ariaLabel}>
      <div className="growth-toolbar">
        <div className="growth-toolbar-left">
          <label className="growth-select-wrap" htmlFor="baseline-select">
            <span>{messages.growth.baselineSelectLabel}</span>
            <select
              id="baseline-select"
              value={selectedId}
              disabled={baselines.length === 0 || loadingBaselines}
              onChange={(e) => setSelectedId(e.target.value)}
            >
              {baselines.map((b) => (
                <option key={b.id} value={b.id}>
                  {formatBaselineOption(b)}
                </option>
              ))}
            </select>
          </label>

          {diff && (
            <button
              type="button"
              className="btn-primary-soft"
              onClick={() => onHighlightOnMap(diff)}
            >
              {messages.growth.highlightOnMap}
            </button>
          )}
        </div>

        <div className="growth-pin-controls">
          <input
            type="text"
            className="growth-pin-input"
            placeholder={messages.growth.pinPlaceholder}
            value={pinLabel}
            onChange={(e) => setPinLabel(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                handlePin();
              }
            }}
          />
          <button
            type="button"
            className="btn-secondary"
            disabled={pinning}
            onClick={handlePin}
          >
            {pinning ? messages.growth.pinning : messages.growth.pinBaseline}
          </button>
        </div>
      </div>

      <div className="growth-scroll">
        {loadingBaselines || (loadingDiff && !diff) ? (
          <div className="panel-loading-state">{messages.growth.loading}</div>
        ) : baselines.length === 0 || !diff ? (
          <div className="panel-empty-state">{messages.growth.emptyFirstScan}</div>
        ) : (
          <div className="growth-content">
            <div className="growth-summary-bar">
              <div className="growth-stat">
                <span className="growth-stat-label">{messages.growth.netDelta}</span>
                <strong
                  className={`growth-stat-value ${
                    diff.net_delta_bytes > 0
                      ? "delta-up"
                      : diff.net_delta_bytes < 0
                        ? "delta-down"
                        : ""
                  }`}
                >
                  {formatSignedBytes(diff.net_delta_bytes)}
                </strong>
              </div>
              <div className="growth-stat">
                <span className="growth-stat-label">{messages.growth.baselineTotal}</span>
                <strong className="growth-stat-value">
                  {formatBytes(diff.baseline_total_bytes)}
                </strong>
              </div>
              <div className="growth-stat">
                <span className="growth-stat-label">{messages.growth.currentTotal}</span>
                <strong className="growth-stat-value">
                  {formatBytes(diff.current_total_bytes)}
                </strong>
              </div>
            </div>

            {!hasDiffContent ? (
              <div className="panel-empty-state">{messages.growth.emptyNoChanges}</div>
            ) : (
              <div className="growth-sections">
                <article className="growth-card">
                  <h3 className="growth-card-title">{messages.growth.topGrown}</h3>
                  {diff.top_grown.length === 0 ? (
                    <div className="growth-section-empty">{messages.growth.sectionEmpty}</div>
                  ) : (
                    <ul className="growth-list">
                      {diff.top_grown.map((entry) => {
                        const isQueued = queuedPaths.has(entry.path);
                        return (
                          <li key={entry.key} className="growth-row">
                            <div className="growth-row-main">
                              <span className="growth-row-name" title={entry.name}>
                                {entry.name}
                              </span>
                              <span className="growth-row-path" title={entry.path}>
                                {entry.relative_path || entry.path}
                              </span>
                            </div>
                            <span className="growth-row-delta delta-up">
                              {formatSignedBytes(entry.delta_bytes)}
                            </span>
                            <span className="growth-row-now">
                              {formatBytes(entry.current_bytes)}
                            </span>
                            <div className="growth-row-actions">
                              <button
                                type="button"
                                className="table-action-btn"
                                onClick={() => onLocateEntry(entry)}
                              >
                                {messages.growth.locate}
                              </button>
                              <button
                                type="button"
                                className={`table-action-btn ${isQueued ? "queued" : ""}`}
                                onClick={() => onToggleQueue(entry)}
                              >
                                {isQueued
                                  ? messages.growth.queued
                                  : messages.growth.addToQueue}
                              </button>
                            </div>
                          </li>
                        );
                      })}
                    </ul>
                  )}
                </article>

                <article className="growth-card">
                  <h3 className="growth-card-title">{messages.growth.topShrunk}</h3>
                  {diff.top_shrunk.length === 0 ? (
                    <div className="growth-section-empty">{messages.growth.sectionEmpty}</div>
                  ) : (
                    <ul className="growth-list">
                      {diff.top_shrunk.map((entry) => (
                        <li key={entry.key} className="growth-row">
                          <div className="growth-row-main">
                            <span className="growth-row-name" title={entry.name}>
                              {entry.name}
                            </span>
                            <span className="growth-row-path" title={entry.path}>
                              {entry.relative_path || entry.path}
                            </span>
                          </div>
                          <span className="growth-row-delta delta-down">
                            {formatSignedBytes(entry.delta_bytes)}
                          </span>
                          <span className="growth-row-now">
                            {formatBytes(entry.current_bytes)}
                          </span>
                          <div className="growth-row-actions">
                            <button
                              type="button"
                              className="table-action-btn"
                              onClick={() => onLocateEntry(entry)}
                            >
                              {messages.growth.locate}
                            </button>
                          </div>
                        </li>
                      ))}
                    </ul>
                  )}
                </article>

                {diff.moved_dirs.length > 0 && (
                  <article className="growth-card">
                    <h3 className="growth-card-title">{messages.growth.movedDirs}</h3>
                    <ul className="growth-list">
                      {diff.moved_dirs.map((moved) => (
                        <li
                          key={`${moved.ino}-${moved.to_path}`}
                          className="growth-row growth-moved-row"
                        >
                          <div className="growth-moved-paths">
                            <div className="growth-moved-line" title={moved.from_path}>
                              <span className="growth-moved-tag">{messages.growth.movedFrom}</span>
                              <span className="growth-moved-text">{moved.from_path}</span>
                            </div>
                            <div className="growth-moved-line" title={moved.to_path}>
                              <span className="growth-moved-tag">{messages.growth.movedTo}</span>
                              <span className="growth-moved-text">{moved.to_path}</span>
                            </div>
                          </div>
                          <span className="growth-row-now">
                            {formatBytes(moved.allocated_bytes)}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </article>
                )}
              </div>
            )}
          </div>
        )}
      </div>
    </section>
  );
}
