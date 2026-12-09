import { useEffect, useState } from "react";
import { inspectTrashTarget } from "../api";
import { useI18n } from "../i18n";
import type { TrashPreflight } from "../types";
import { formatBytes, formatCount } from "../utils/format";

interface TrashConfirmModalProps {
  name: string;
  path: string;
  allocatedBytes: number;
  busy: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}

export function TrashConfirmModal({
  name,
  path,
  allocatedBytes,
  busy,
  onCancel,
  onConfirm,
}: TrashConfirmModalProps) {
  const { locale, messages } = useI18n();
  const [checking, setChecking] = useState(true);
  const [preflight, setPreflight] = useState<TrashPreflight | null>(null);
  const [preflightError, setPreflightError] = useState<string | null>(null);
  const [recheckSeq, setRecheckSeq] = useState(0);
  const [forceWithHandles, setForceWithHandles] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setChecking(true);
    setPreflight(null);
    setPreflightError(null);
    setForceWithHandles(false);

    inspectTrashTarget(path)
      .then((result) => {
        if (!cancelled) {
          setPreflight(result);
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
  }, [path, recheckSeq]);

  const activeHandles = preflight?.active_handles ?? [];
  const hasActiveHandles = activeHandles.length > 0;
  const visibleHandles = activeHandles.slice(0, 5);
  const extraHandleCount = Math.max(0, activeHandles.length - visibleHandles.length);
  const hasHardlinks = Boolean(preflight && preflight.hardlinked_files > 0);
  const hasSparse = Boolean(preflight && preflight.sparse_files > 0);
  const confirmDisabled =
    busy || checking || Boolean(preflightError) || (hasActiveHandles && !forceWithHandles);

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-labelledby="trash-modal-title"
    >
      <div className="modal-sheet">
        <h3 id="trash-modal-title">{messages.trashModal.title}</h3>
        <p className="modal-desc">{messages.trashModal.desc}</p>
        <div className="modal-target-box">
          <div className="modal-target-name">
            <span>{name}</span>
            <strong>{formatBytes(allocatedBytes)}</strong>
          </div>
          <div className="modal-target-path">{path}</div>
        </div>

        <div className="modal-preflight" aria-live="polite">
          {checking ? (
            <div className="modal-preflight-loading">{messages.trashModal.checking}</div>
          ) : preflightError ? (
            <div className="modal-preflight-warning" role="alert">
              <div className="modal-preflight-warning-title">
                {messages.trashModal.preflightFailed}
              </div>
              <div className="modal-preflight-warning-detail">{preflightError}</div>
            </div>
          ) : preflight ? (
            <>
              <div className="modal-preflight-row">
                <span className="modal-preflight-label">
                  {messages.trashModal.purposePrefix}:
                </span>{" "}
                <strong>{messages.purpose[preflight.purpose].label}</strong>
                <div className="modal-preflight-hint">
                  {messages.purpose[preflight.purpose].hint}
                </div>
              </div>

              {(hasHardlinks || hasSparse) && (
                <div className="modal-preflight-caveat">
                  {hasHardlinks && hasSparse
                    ? messages.trashModal.hardlinksAndSparseCaveat(
                        formatCount(preflight.hardlinked_files, locale),
                        formatCount(preflight.sparse_files, locale),
                      )
                    : hasHardlinks
                      ? messages.trashModal.hardlinksCaveat(
                          formatCount(preflight.hardlinked_files, locale),
                        )
                      : messages.trashModal.sparseCaveat(
                          formatCount(preflight.sparse_files, locale),
                        )}
                </div>
              )}

              {hasActiveHandles && (
                <div className="modal-preflight-warning" role="alert">
                  <div className="modal-preflight-warning-header">
                    <div className="modal-preflight-warning-title">
                      {messages.trashModal.activeHandlesTitle}
                    </div>
                    <button
                      type="button"
                      className="btn-recheck"
                      onClick={() => setRecheckSeq((seq) => seq + 1)}
                      disabled={busy || checking}
                    >
                      {messages.trashModal.recheck}
                    </button>
                  </div>
                  <ul className="modal-handle-list">
                    {visibleHandles.map((handle) => (
                      <li
                        key={`${handle.pid}-${handle.command}-${handle.path}`}
                        className="modal-handle-item"
                      >
                        <div className="modal-handle-proc">
                          PID {handle.pid} · {handle.command}
                        </div>
                        {handle.path && (
                          <div className="modal-handle-path" title={handle.path}>
                            {formatHandlePath(handle.path, path)}
                          </div>
                        )}
                      </li>
                    ))}
                  </ul>
                  {extraHandleCount > 0 && (
                    <div className="modal-handle-more">
                      {messages.trashModal.activeHandlesMore(extraHandleCount)}
                    </div>
                  )}
                  <label className={`modal-force-checkbox${busy ? " is-disabled" : ""}`}>
                    <input
                      type="checkbox"
                      checked={forceWithHandles}
                      onChange={(e) => setForceWithHandles(e.target.checked)}
                      disabled={busy}
                    />
                    <span>{messages.trashModal.forceWithHandlesLabel}</span>
                  </label>
                </div>
              )}

              {!preflight.lsof_checked && (
                <div className="modal-preflight-note">{messages.trashModal.lsofSkipped}</div>
              )}

              {preflight.partial_inspection && (
                <div className="modal-preflight-note">
                  {messages.trashModal.partialInspection}
                </div>
              )}
            </>
          ) : null}
        </div>

        <div className="modal-actions">
          <button type="button" className="btn-secondary" onClick={onCancel} disabled={busy}>
            {messages.trashModal.cancel}
          </button>
          <button
            type="button"
            className="btn-danger-solid"
            onClick={onConfirm}
            disabled={confirmDisabled}
          >
            {busy ? messages.trashModal.moving : messages.trashModal.confirm}
          </button>
        </div>
      </div>
    </div>
  );
}

function formatHandlePath(handlePath: string, targetPath: string): string {
  const trimmedTarget =
    targetPath.endsWith("/") && targetPath.length > 1 ? targetPath.slice(0, -1) : targetPath;
  if (handlePath === trimmedTarget) {
    const lastSlash = handlePath.lastIndexOf("/");
    return lastSlash >= 0 ? handlePath.slice(lastSlash + 1) || handlePath : handlePath;
  }
  const prefix = trimmedTarget === "/" ? "/" : `${trimmedTarget}/`;
  if (handlePath.startsWith(prefix)) {
    return handlePath.slice(prefix.length);
  }
  return handlePath;
}
