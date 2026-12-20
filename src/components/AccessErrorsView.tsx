import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useI18n, type Locale, type Messages } from "../i18n";
import type { AccessError, ExcludedEntry } from "../types";
import {
  ACCESS_ERRORS_PAGE_SIZE,
  filterAccessRows,
  paginateItems,
} from "../utils/accessPagination";
import { formatCount } from "../utils/format";

export interface AccessErrorsViewProps {
  errors: AccessError[];
  excludedPaths: ExcludedEntry[];
  includeCloud: boolean;
  scanning?: boolean;
  errorsLoading?: boolean;
  errorsFailed?: boolean;
  onRetryErrors?: () => void;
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

function getBannerCopy(params: {
  isLoading: boolean;
  isFailed: boolean;
  scanning: boolean;
  errorCount: number;
  excludedCount: number;
  hasCloudExcluded: boolean;
  locale: Locale;
  messages: Messages;
}): { title: string; desc: string } {
  const { isLoading, isFailed, scanning, errorCount, excludedCount, locale, messages } = params;
  const errFmt = formatCount(errorCount, locale);
  const exclFmt = formatCount(excludedCount, locale);

  if (isLoading) {
    return excludedCount > 0
      ? {
          title: messages.errors.bannerTitleLoadingWithExcluded(exclFmt),
          desc: messages.errors.bannerDescLoadingWithExcluded,
        }
      : {
          title: messages.errors.bannerTitleLoading,
          desc: messages.errors.bannerDescLoading,
        };
  }

  if (isFailed) {
    return excludedCount > 0
      ? {
          title: messages.errors.bannerTitleFailedWithExcluded(exclFmt),
          desc: messages.errors.bannerDescFailedWithExcluded,
        }
      : {
          title: messages.errors.bannerTitleFailed,
          desc: messages.errors.bannerDescFailed,
        };
  }

  if (scanning && errorCount === 0 && excludedCount === 0) {
    return {
      title: messages.errors.bannerTitleScanning,
      desc: messages.errors.bannerDescScanning,
    };
  }

  if (errorCount > 0 && excludedCount > 0) {
    return {
      title: messages.errors.bannerTitleCombined(errFmt, errorCount, exclFmt),
      desc: messages.errors.bannerDesc,
    };
  }

  if (errorCount === 0 && excludedCount > 0) {
    return {
      title: messages.errors.bannerTitleExcludedOnly(exclFmt, excludedCount),
      desc: params.hasCloudExcluded
        ? messages.errors.bannerDescExcludedOnly
        : messages.errors.excludedDetails.self_cache,
    };
  }

  return {
    title: messages.errors.bannerTitle(errFmt, errorCount),
    desc: messages.errors.bannerDesc,
  };
}

export function AccessErrorsView({
  errors,
  excludedPaths,
  includeCloud,
  scanning = false,
  errorsLoading = false,
  errorsFailed = false,
  onRetryErrors,
  onOpenFda,
  onRefreshFull,
  onEnableIncludeCloud,
}: AccessErrorsViewProps) {
  const { locale, messages } = useI18n();
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("all");
  const [page, setPage] = useState(1);
  const tableScrollRef = useRef<HTMLDivElement>(null);

  const isLoading = errorsLoading;
  const isFailed = !errorsLoading && errorsFailed;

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
    const rows = status === "all" ? allRows : allRows.filter((row) => row.kind === status);
    return filterAccessRows(rows, query);
  }, [allRows, query, status]);

  const pagination = useMemo(
    () => paginateItems(filtered, page, ACCESS_ERRORS_PAGE_SIZE),
    [filtered, page],
  );

  useEffect(() => {
    if (page !== pagination.page) {
      setPage(pagination.page);
    }
  }, [page, pagination.page]);

  useEffect(() => {
    if (tableScrollRef.current) {
      tableScrollRef.current.scrollTop = 0;
    }
  }, [pagination.page, query, status]);

  const handleQueryChange = (nextQuery: string) => {
    setQuery(nextQuery);
    setPage(1);
  };

  const handlePrevPage = () => {
    setPage(Math.max(1, pagination.page - 1));
  };

  const handleNextPage = () => {
    setPage(Math.min(pagination.totalPages, pagination.page + 1));
  };

  const banner = getBannerCopy({
    isLoading,
    isFailed,
    scanning,
    errorCount: errors.length,
    excludedCount: excludedPaths.length,
    hasCloudExcluded,
    locale,
    messages,
  });

  const isWaitingOrFailedEmpty = allRows.length === 0 && (isLoading || isFailed || scanning);
  const hasQuery = query.trim().length > 0 || status !== "all";
  const formattedTotal = formatCount(allRows.length, locale);
  const formattedFiltered = formatCount(filtered.length, locale);
  const formattedRange = `${formatCount(pagination.rangeStart, locale)}–${formatCount(
    pagination.rangeEnd,
    locale,
  )}`;

  let countSummary: string;
  if (allRows.length === 0) {
    countSummary = messages.errors.shownCount(formatCount(0, locale), formatCount(0, locale));
  } else if (filtered.length === 0) {
    countSummary = messages.errors.filteredZeroCount(formattedTotal);
  } else if (hasQuery) {
    countSummary = messages.errors.filteredRangeCount(
      formattedRange,
      formattedFiltered,
      formattedTotal,
      filtered.length,
    );
  } else {
    countSummary = messages.errors.rangeCount(
      formatCount(pagination.rangeStart, locale),
      formatCount(pagination.rangeEnd, locale),
      formattedTotal,
    );
  }

  const bannerRole = isFailed
    ? "alert"
    : isLoading || (scanning && allRows.length === 0)
      ? "status"
      : undefined;

  return (
    <section className="errors-panel">
      {(allRows.length > 0 || isWaitingOrFailedEmpty) && (
        <div
          className={`fda-banner${isFailed ? " is-error" : isLoading ? " is-loading" : ""}`}
          role={bannerRole}
          aria-live={bannerRole === "status" ? "polite" : undefined}
        >
          <div>
            <h3 className="fda-banner-title">
              {isLoading && <span className="scan-progress-dot" aria-hidden="true" />}
              <span>{banner.title}</span>
            </h3>
            <p>{banner.desc}</p>
          </div>
          <div className="fda-actions">
            {isFailed && onRetryErrors && (
              <button
                type="button"
                className="btn-secondary access-retry-btn"
                disabled={scanning}
                onClick={onRetryErrors}
              >
                {messages.errors.retryLoad}
              </button>
            )}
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
            {errors.length > 0 && (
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

      {!isWaitingOrFailedEmpty && (
        <>
          <div className="errors-search-row">
            <input
              type="search"
              className="search-input"
              aria-label={messages.errors.searchAria}
              placeholder={messages.errors.searchPlaceholder}
              value={query}
              onChange={(e) => handleQueryChange(e.target.value)}
            />
            <select
              className="search-input"
              aria-label={messages.errors.columns.status}
              value={status}
              onChange={(e) => {
                setStatus(e.target.value);
                setPage(1);
              }}
            >
              <option value="all">{messages.errors.allStatuses}</option>
              <option value="inaccessible">{messages.errors.status.inaccessible}</option>
              <option value="excluded">{messages.errors.status.excluded}</option>
            </select>
            <span className="errors-count-hint" aria-live="polite">
              {countSummary}
            </span>
          </div>

          <div className="table-scroll" ref={tableScrollRef}>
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
                {pagination.pageItems.map((row) => (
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
                {filtered.length === 0 && (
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

          {pagination.totalPages > 1 && (
            <nav className="errors-pagination" aria-label={messages.errors.paginationAria}>
              <button
                type="button"
                className="btn-secondary access-page-btn"
                disabled={!pagination.hasPrev}
                onClick={handlePrevPage}
              >
                {messages.errors.previousPage}
              </button>
              <span className="errors-page-status" aria-live="polite">
                {messages.errors.pageIndicator(
                  formatCount(pagination.page, locale),
                  formatCount(pagination.totalPages, locale),
                )}
              </span>
              <button
                type="button"
                className="btn-secondary access-page-btn"
                disabled={!pagination.hasNext}
                onClick={handleNextPage}
              >
                {messages.errors.nextPage}
              </button>
            </nav>
          )}
        </>
      )}
    </section>
  );
}
