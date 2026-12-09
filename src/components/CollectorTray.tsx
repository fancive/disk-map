import { useEffect, useMemo, useState } from "react";
import { inspectTrashBatch } from "../api";
import { useI18n } from "../i18n";
import type { CollectorItem, TrashPreflight } from "../types";
import { formatBytes, formatCount } from "../utils/format";

interface CollectorTrayProps {
  items: CollectorItem[];
  busy: boolean;
  onRemoveItem: (path: string) => void;
  onClearAll: () => void;
  onConfirmBatchTrash: (items: CollectorItem[]) => Promise<boolean>;
}

export function CollectorTray({
  items,
  busy,
  onRemoveItem,
  onClearAll,
  onConfirmBatchTrash,
}: CollectorTrayProps) {
  const { locale, messages } = useI18n();
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [reviewOpen, setReviewOpen] = useState(false);
  const [checking, setChecking] = useState(false);
  const [preflights, setPreflights] = useState<TrashPreflight[]>([]);
  const [preflightError, setPreflightError] = useState<string | null>(null);
  const [recheckSeq, setRecheckSeq] = useState(0);
  const [forceWithHandles, setForceWithHandles] = useState(false);

  const totalBytes = useMemo(
    () => items.reduce((sum, item) => sum + item.allocatedBytes, 0),
    [items],
  );

  const pathsKey = useMemo(() => items.map((i) => i.path).join("\n"), [items]);

  useEffect(() => {
    if (items.length === 0) {
      setDrawerOpen(false);
      setReviewOpen(false);
    }
  }, [items.length]);

  useEffect(() => {
    if (!reviewOpen || items.length === 0) return;
    let cancelled = false;
    setChecking(true);
    setPreflightError(null);
    setForceWithHandles(false);

    const paths = items.map((item) => item.path);
    inspectTrashBatch(paths)
      .then((results) => {
        if (!cancelled) {
          setPreflights(results);
          setChecking(false);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          const text =
            typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
          setPreflightError(text);
          setChecking(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [reviewOpen, pathsKey, recheckSeq, items.length]);

  useEffect(() => {
    if (!reviewOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !busy) {
        e.preventDefault();
        e.stopPropagation();
        setReviewOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [reviewOpen, busy]);

  if (items.length === 0) return null;

  const preflightByPath = new Map(preflights.map((p) => [p.path, p]));
  const totalHandles = preflights.reduce((sum, p) => sum + p.active_handles.length, 0);
  const hasActiveHandles = totalHandles > 0;
  const confirmDisabled =
    busy || checking || Boolean(preflightError) || (hasActiveHandles && !forceWithHandles);

  async function handleConfirm() {
    const ok = await onConfirmBatchTrash(items);
    if (ok) {
      setReviewOpen(false);
      setDrawerOpen(false);
    }
  }

  return (
    <>
      <section className="collector-tray" aria-label={messages.collector.ariaLabel}>
        {drawerOpen && (
          <div className="collector-drawer">
            <ul className="collector-list">
              {items.map((item) => (
                <li key={item.path} className="collector-list-row">
                  <div className="collector-item-main">
                    <span className="collector-item-name" title={item.name}>
                      {item.name}
                    </span>
                    <span className="collector-item-path" title={item.path}>
                      {item.path}
                    </span>
                  </div>
                  <span className={`purpose-pill purpose-${item.purpose}`}>
                    {messages.purpose[item.purpose].label}
                  </span>
                  <span className="collector-item-size">{formatBytes(item.allocatedBytes)}</span>
                  <button
                    type="button"
                    className="btn-inline-icon collector-remove-btn"
                    title={messages.collector.remove}
                    aria-label={`${messages.collector.remove} ${item.name}`}
                    onClick={() => onRemoveItem(item.path)}
                    disabled={busy}
                  >
                    ×
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}

        <div className="collector-bar">
          <div className="collector-bar-left">
            <button
              type="button"
              className="collector-toggle-btn"
              onClick={() => setDrawerOpen((open) => !open)}
              aria-expanded={drawerOpen}
            >
              <span className={`collector-chevron ${drawerOpen ? "open" : ""}`} aria-hidden="true">
                ▴
              </span>
              <span className="collector-summary">
                {messages.collector.stagedSummary(
                  formatCount(items.length, locale),
                  items.length,
                  formatBytes(totalBytes),
                )}
              </span>
              <span className="collector-toggle-hint">
                {drawerOpen ? messages.collector.hideList : messages.collector.showList}
              </span>
            </button>
          </div>

          <div className="collector-bar-actions">
            <button
              type="button"
              className="btn-secondary collector-clear-btn"
              onClick={onClearAll}
              disabled={busy}
            >
              {messages.collector.clear}
            </button>
            <button
              type="button"
              className="btn-danger-solid"
              onClick={() => setReviewOpen(true)}
              disabled={busy}
            >
              {messages.collector.reviewAndTrash}
            </button>
          </div>
        </div>
      </section>

      {reviewOpen && (
        <div
          className="modal-backdrop"
          role="dialog"
          aria-modal="true"
          aria-labelledby="batch-trash-modal-title"
        >
          <div className="modal-sheet modal-sheet-wide">
            <h3 id="batch-trash-modal-title">{messages.collector.modalTitle}</h3>
            <p className="modal-desc">{messages.collector.modalDesc}</p>

            <div className="batch-modal-summary">
              <span>
                {messages.collector.totalLabel(
                  formatCount(items.length, locale),
                  items.length,
                  formatBytes(totalBytes),
                )}
              </span>
              <button
                type="button"
                className="btn-recheck"
                onClick={() => setRecheckSeq((s) => s + 1)}
                disabled={busy || checking}
              >
                {messages.collector.recheck}
              </button>
            </div>

            {checking ? (
              <div className="modal-preflight-loading batch-loading">
                {messages.collector.checking}
              </div>
            ) : preflightError ? (
              <div className="modal-preflight-warning" role="alert">
                <div className="modal-preflight-warning-title">
                  {messages.collector.preflightFailed}
                </div>
                <div className="modal-preflight-warning-detail">{preflightError}</div>
              </div>
            ) : (
              <>
                <div className="batch-preflight-list">
                  {items.map((item) => {
                    const pf = preflightByPath.get(item.path);
                    const purpose = pf?.purpose ?? item.purpose;
                    const handles = pf?.active_handles ?? [];
                    const hasHardlinks = Boolean(pf && pf.hardlinked_files > 0);
                    const hasSparse = Boolean(pf && pf.sparse_files > 0);
                    return (
                      <div key={item.path} className="batch-preflight-item">
                        <div className="batch-preflight-top">
                          <span className="batch-preflight-name" title={item.name}>
                            {item.name}
                          </span>
                          <span className={`purpose-pill purpose-${purpose}`}>
                            {messages.purpose[purpose].label}
                          </span>
                          <strong className="batch-preflight-size">
                            {formatBytes(pf?.allocated_bytes ?? item.allocatedBytes)}
                          </strong>
                        </div>
                        <div className="batch-preflight-path" title={item.path}>
                          {item.path}
                        </div>

                        {(hasHardlinks || hasSparse) && pf && (
                          <div className="batch-preflight-caveat">
                            {hasHardlinks && hasSparse
                              ? messages.trashModal.hardlinksAndSparseCaveat(
                                  formatCount(pf.hardlinked_files, locale),
                                  formatCount(pf.sparse_files, locale),
                                )
                              : hasHardlinks
                                ? messages.trashModal.hardlinksCaveat(
                                    formatCount(pf.hardlinked_files, locale),
                                  )
                                : messages.trashModal.sparseCaveat(
                                    formatCount(pf.sparse_files, locale),
                                  )}
                          </div>
                        )}

                        {handles.length > 0 && (
                          <div className="batch-preflight-handles">
                            <ul className="modal-handle-list">
                              {handles.slice(0, 3).map((handle) => (
                                <li
                                  key={`${handle.pid}-${handle.command}-${handle.path}`}
                                  className="modal-handle-item"
                                >
                                  <div className="modal-handle-proc">
                                    PID {handle.pid} · {handle.command}
                                  </div>
                                  {handle.path && (
                                    <div className="modal-handle-path" title={handle.path}>
                                      {handle.path}
                                    </div>
                                  )}
                                </li>
                              ))}
                            </ul>
                            {handles.length > 3 && (
                              <div className="modal-handle-more">
                                {messages.trashModal.activeHandlesMore(handles.length - 3)}
                              </div>
                            )}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>

                {hasActiveHandles && (
                  <div className="modal-preflight-warning batch-handles-warning" role="alert">
                    <div className="modal-preflight-warning-title">
                      {messages.collector.activeHandlesBanner}
                    </div>
                    <label className={`modal-force-checkbox${busy ? " is-disabled" : ""}`}>
                      <input
                        type="checkbox"
                        checked={forceWithHandles}
                        onChange={(e) => setForceWithHandles(e.target.checked)}
                        disabled={busy}
                      />
                      <span>{messages.collector.forceWithHandlesLabel}</span>
                    </label>
                  </div>
                )}
              </>
            )}

            <div className="modal-actions">
              <button
                type="button"
                className="btn-secondary"
                onClick={() => setReviewOpen(false)}
                disabled={busy}
              >
                {messages.trashModal.cancel}
              </button>
              <button
                type="button"
                className="btn-danger-solid"
                onClick={handleConfirm}
                disabled={confirmDisabled}
              >
                {busy
                  ? messages.collector.moving
                  : messages.collector.confirmBatch(
                      formatCount(items.length, locale),
                      items.length,
                    )}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
