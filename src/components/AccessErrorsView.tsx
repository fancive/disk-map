import { useCallback, useEffect, useMemo, useState } from "react";
import { getAccessErrors } from "../api";
import { useI18n } from "../i18n";
import type { AccessError, ExcludedEntry } from "../types";
import { pageBounds } from "../utils/pagination";
import { formatCount } from "../utils/format";

interface AccessErrorsViewProps {
  errorCount: number;
  scanVersion: number;
  excludedPaths: ExcludedEntry[];
  includeCloud: boolean;
  scanning?: boolean;
  onOpenFda: () => void;
  onRefreshFull: () => void;
  onEnableIncludeCloud: () => void;
}

interface UnifiedRow {
  key: string;
  kind: "excluded" | "inaccessible";
  path: string;
  statusLabel: string;
  reasonRaw: string;
  reasonLabel: string;
  detail: string;
}

export function AccessErrorsView({
  errorCount,
  scanVersion,
  excludedPaths,
  includeCloud,
  scanning = false,
  onOpenFda,
  onRefreshFull,
  onEnableIncludeCloud,
}: AccessErrorsViewProps) {
  const { locale, messages } = useI18n();
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("all");
  const [requestedPage, setRequestedPage] = useState(0);

  const [errors, setErrors] = useState<AccessError[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const [loading, setLoading] = useState(errorCount > 0);

  useEffect(() => {
    let cancelled = false;
    setErrors([]);
    setLoadError(null);
    setLoading(errorCount > 0);
    if (!errorCount || scanning) return;
    getAccessErrors().then(
      (items) => {
        if (!cancelled) {
          setErrors(items);
          setLoading(false);
        }
      },
      (err) => {
        if (!cancelled) {
          setLoadError(String(err));
          setLoading(false);
        }
      },
    );
    return () => { cancelled = true; };
  }, [errorCount, scanVersion, scanning, retry]);

  const localizeErrorReason = useCallback(
    (reason: string): string => {
      switch (reason) {
        case "permission_denied":
          return messages.errors.reasons.permission_denied;
        case "not_found":
          return messages.errors.reasons.not_found;
        case "not_a_directory":
          return messages.errors.reasons.not_a_directory;
        case "symlink_loop":
          return messages.errors.reasons.symlink_loop;
        case "io_error":
          return messages.errors.reasons.io_error;
        default:
          return reason;
      }
    },
    [messages],
  );

  const localizeExcludedReason = useCallback(
    (reason: string): string => {
      switch (reason) {
        case "cloud_sync":
          return messages.errors.excludedReasons.cloud_sync;
        case "self_cache":
          return messages.errors.excludedReasons.self_cache;
        default:
          return reason;
      }
    },
    [messages],
  );

  const localizeExcludedDetail = useCallback(
    (reason: string): string => {
      switch (reason) {
        case "cloud_sync":
          return messages.errors.excludedDetails.cloud_sync;
        case "self_cache":
          return messages.errors.excludedDetails.self_cache;
        default:
          return "";
      }
    },
    [messages],
  );

  const hasCloudExcluded = useMemo(
    () => excludedPaths.some((entry) => entry.reason === "cloud_sync"),
    [excludedPaths],
  );

  const allRows = useMemo<UnifiedRow[]>(() => {
    const excludedRows: UnifiedRow[] = excludedPaths.map((entry, idx) => ({
      key: `excluded:${entry.path}:${idx}`,
      kind: "excluded",
      path: entry.path,
      statusLabel: messages.errors.status.excluded,
      reasonRaw: entry.reason,
      reasonLabel: localizeExcludedReason(entry.reason),
      detail: localizeExcludedDetail(entry.reason),
    }));

    const errorRows: UnifiedRow[] = errors.map((err, idx) => ({
      key: `error:${err.path}:${idx}`,
      kind: "inaccessible",
      path: err.path,
      statusLabel: messages.errors.status.inaccessible,
      reasonRaw: err.reason,
      reasonLabel: localizeErrorReason(err.reason),
      detail: err.detail,
    }));

    return [...excludedRows, ...errorRows];
  }, [
    errors,
    excludedPaths,
    localizeErrorReason,
    localizeExcludedDetail,
    localizeExcludedReason,
    messages.errors.status.excluded,
    messages.errors.status.inaccessible,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q && status === "all") return allRows;
    return allRows.filter(
      (row) =>
        (status === "all" || row.kind === status) &&
        (!q ||
          row.path.toLowerCase().includes(q) ||
          row.statusLabel.toLowerCase().includes(q) ||
          row.reasonRaw.toLowerCase().includes(q) ||
          row.reasonLabel.toLowerCase().includes(q) ||
          row.detail.toLowerCase().includes(q)),
    );
  }, [allRows, query, status]);

  const { page, lastPage, start, end } = pageBounds(filtered.length, requestedPage, 100);
  const count = (n: number) => formatCount(n, locale);

  const bannerTitle =
    errorCount > 0 && excludedPaths.length > 0
      ? messages.errors.bannerTitleCombined(
          formatCount(errorCount, locale),
          errorCount,
          formatCount(excludedPaths.length, locale),
        )
      : errorCount === 0 && excludedPaths.length > 0
        ? messages.errors.bannerTitleExcludedOnly(
            formatCount(excludedPaths.length, locale),
            excludedPaths.length,
          )
        : messages.errors.bannerTitle(formatCount(errorCount, locale), errorCount);

  const bannerDesc =
    errorCount === 0 && excludedPaths.length > 0
      ? hasCloudExcluded
        ? messages.errors.bannerDescExcludedOnly
        : messages.errors.excludedDetails.self_cache
      : messages.errors.bannerDesc;

  return (
    <section className="errors-panel">
      {(errorCount > 0 || excludedPaths.length > 0) && (
        <div className="fda-banner">
          <div>
            <h3>{bannerTitle}</h3>
            <p>{bannerDesc}</p>
          </div>
          <div className="fda-actions">
            {hasCloudExcluded && !includeCloud && (
              <button
                type="button"
                className="btn-secondary"
                disabled={scanning}
                onClick={onEnableIncludeCloud}
              >
                {messages.errors.includeCloudButton}
              </button>
            )}
            {errorCount > 0 && (
              <>
                <button type="button" className="btn-secondary" onClick={onOpenFda}>
                  {messages.errors.openSettings}
                </button>
                <button
                  type="button"
                  className="btn-primary-soft"
                  disabled={scanning}
                  onClick={onRefreshFull}
                >
                  {messages.errors.rescanAfterGranting}
                </button>
              </>
            )}
          </div>
        </div>
      )}
      {loadError !== null && (
        <div className="errors-search-row" role="alert">
          <span>{loadError}</span>
          <button type="button" className="btn-secondary" onClick={() => setRetry(retry + 1)}>
            {messages.errors.retry}
          </button>
        </div>
      )}

      <div className="errors-search-row">
        <input
          type="search"
          className="search-input"
          aria-label={messages.errors.searchPlaceholder}
          placeholder={messages.errors.searchPlaceholder}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setRequestedPage(0);
          }}
        />
        <select
          className="search-input"
          aria-label={messages.errors.columns.status}
          value={status}
          onChange={(e) => {
            setStatus(e.target.value);
            setRequestedPage(0);
          }}
        >
          <option value="all">{messages.errors.allStatuses}</option>
          <option value="inaccessible">{messages.errors.status.inaccessible}</option>
          <option value="excluded">{messages.errors.status.excluded}</option>
        </select>
        <span className="errors-count-hint" role="status">
          {loading
            ? messages.errors.loading
            : messages.errors.shownCount(
                lastPage ? `${count(start + 1)}–${count(end)}` : count(filtered.length),
                lastPage ? count(filtered.length) : count(allRows.length),
              )}
        </span>
        {lastPage > 0 && (
          <>
            <button
              type="button"
              className="btn-secondary"
              disabled={page === 0}
              onClick={() => setRequestedPage(page - 1)}
            >
              {messages.errors.previousPage}
            </button>
            <button
              type="button"
              className="btn-secondary"
              disabled={page === lastPage}
              onClick={() => setRequestedPage(page + 1)}
            >
              {messages.errors.nextPage}
            </button>
          </>
        )}
      </div>

      <div className="table-scroll" key={JSON.stringify([page, query, status])}>
        <table className="disk-table">
          <thead>
            <tr>
              <th>{messages.errors.columns.path}</th>
              <th>{messages.errors.columns.status}</th>
              <th>{messages.errors.columns.reason}</th>
              <th>{messages.errors.columns.detail}</th>
            </tr>
          </thead>
          <tbody>
            {filtered.slice(start, end).map((row) => (
              <tr key={row.key}>
                <td className="error-path-cell">{row.path}</td>
                <td
                  className={
                    row.kind === "excluded" ? "access-status-excluded" : "access-status-error"
                  }
                >
                  {row.statusLabel}
                </td>
                <td className="access-reason-cell">{row.reasonLabel}</td>
                <td className="muted-cell">{row.detail}</td>
              </tr>
            ))}
            {!loading && loadError === null && filtered.length === 0 && (
              <tr>
                <td colSpan={4} className="table-empty">
                  {allRows.length === 0
                    ? messages.errors.emptyAllAccessible
                    : messages.errors.emptyNoMatch}
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </section>
  );
}
