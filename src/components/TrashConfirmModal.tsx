import { useMemo } from "react";
import { TrashDialog } from "./TrashDialog";
import { useTrashInspection } from "./useTrashInspection";
import { useI18n } from "../i18n";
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
  const paths = useMemo(() => [path], [path]);
  const {
    reports, checking, incomplete, error, hasActiveHandles, confirmDisabled,
    forceWithHandles, setForceWithHandles, recheck,
  } = useTrashInspection(paths, busy);
  const preflightError = incomplete ? error || messages.collector.incompletePreflight : null;
  const preflight = reports[0];
  const activeHandles = preflight?.active_handles ?? [];
  const visibleHandles = activeHandles.slice(0, 5);
  const extraHandleCount = Math.max(0, activeHandles.length - visibleHandles.length);
  const hasHardlinks = Boolean(preflight && preflight.hardlinked_files > 0);
  const hasSparse = Boolean(preflight && preflight.sparse_files > 0);

  return (
    <TrashDialog titleId="trash-modal-title" busy={busy} onCancel={onCancel}>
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
              <button type="button" className="btn-recheck" onClick={recheck} disabled={busy}>
                {messages.trashModal.recheck}
              </button>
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
                      onClick={recheck}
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
    </TrashDialog>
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
