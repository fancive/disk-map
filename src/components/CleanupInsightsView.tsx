import { useEffect, useMemo, useState } from "react";
import { getCleanupInsights } from "../api";
import { useI18n } from "../i18n";
import type { CleanupInsights, InsightGroup, InsightItem } from "../types";
import { formatBytes, formatCount } from "../utils/format";

type AgeFilter = 0 | 30 | 90;

interface CleanupInsightsViewProps {
  refreshKey: number;
  queuedPaths: Set<string>;
  onLocateItem: (item: InsightItem) => void;
  onToggleQueue: (item: InsightItem) => void;
  onOpenTrash: () => void;
  onError: (err: unknown) => void;
}

export function CleanupInsightsView({
  refreshKey,
  queuedPaths,
  onLocateItem,
  onToggleQueue,
  onOpenTrash,
  onError,
}: CleanupInsightsViewProps) {
  const { locale, messages } = useI18n();
  const [data, setData] = useState<CleanupInsights | null>(null);
  const [loading, setLoading] = useState(true);
  const [ageFilter, setAgeFilter] = useState<AgeFilter>(0);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    getCleanupInsights()
      .then((res) => {
        if (!cancelled) {
          setData(res);
          setLoading(false);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setLoading(false);
          onError(err);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [refreshKey, onError]);

  const filteredGroups = useMemo<InsightGroup[]>(() => {
    if (!data) return [];
    return data.groups
      .map((group) => {
        const items =
          ageFilter === 0
            ? group.items
            : group.items.filter((item) => item.age_days >= ageFilter);
        const total = items.reduce((sum, item) => sum + item.allocated_bytes, 0);
        return {
          ...group,
          items,
          item_count: items.length,
          total_bytes: total,
        };
      })
      .filter((group) => group.items.length > 0);
  }, [data, ageFilter]);

  const filteredReclaimableBytes = useMemo(() => {
    if (!data) return 0;
    if (ageFilter === 0) return data.total_reclaimable_bytes;
    return filteredGroups
      .filter((g) => g.id === "rebuildable_cache" || g.id === "build_output")
      .reduce((sum, g) => sum + g.total_bytes, 0);
  }, [data, ageFilter, filteredGroups]);

  const hasAnyOriginalItems = Boolean(data && data.groups.some((g) => g.items.length > 0));

  return (
    <section className="insights-panel" aria-label={messages.insights.ariaLabel}>
      {loading && !data ? (
        <div className="panel-loading-state">{messages.insights.loading}</div>
      ) : (
        <div className="insights-scroll">
          <div className="insights-banner">
            <div className="insights-banner-metrics">
              <div className="insights-metric">
                <span className="insights-metric-label">{messages.insights.reclaimableLabel}</span>
                <strong className="insights-metric-value">
                  {formatBytes(filteredReclaimableBytes)}
                </strong>
                <span className="insights-metric-hint">{messages.insights.reclaimableHint}</span>
              </div>

              {data && data.trash_bytes > 0 && (
                <div className="insights-trash-card">
                  <div className="insights-trash-info">
                    <span className="insights-metric-label">{messages.insights.trashLabel}</span>
                    <strong className="insights-trash-value">
                      {formatBytes(data.trash_bytes)}
                    </strong>
                  </div>
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={onOpenTrash}
                  >
                    {messages.insights.openTrash}
                  </button>
                </div>
              )}
            </div>

            <div className="insights-filter-row">
              <div className="segmented-control" role="group" aria-label={messages.insights.ariaLabel}>
                <button
                  type="button"
                  className={ageFilter === 0 ? "seg-active" : ""}
                  onClick={() => setAgeFilter(0)}
                >
                  {messages.insights.ageAll}
                </button>
                <button
                  type="button"
                  className={ageFilter === 30 ? "seg-active" : ""}
                  onClick={() => setAgeFilter(30)}
                >
                  {messages.insights.age30d}
                </button>
                <button
                  type="button"
                  className={ageFilter === 90 ? "seg-active" : ""}
                  onClick={() => setAgeFilter(90)}
                >
                  {messages.insights.age90d}
                </button>
              </div>
            </div>
          </div>

          {filteredGroups.length === 0 ? (
            <div className="panel-empty-state">
              {hasAnyOriginalItems ? messages.insights.emptyFiltered : messages.insights.empty}
            </div>
          ) : (
            <div className="insights-groups">
              {filteredGroups.map((group) => {
                const groupMeta = messages.insights.groups[group.id];
                const riskLabel = messages.insights.risk[group.risk];
                return (
                  <article className="insight-card" key={group.id}>
                    <header className="insight-card-header">
                      <div className="insight-card-title-group">
                        <div className="insight-card-title-row">
                          <h3 className="insight-card-title">{groupMeta.title}</h3>
                          <span className={`risk-badge risk-${group.risk}`}>{riskLabel}</span>
                        </div>
                        <p className="insight-card-desc">{groupMeta.desc}</p>
                      </div>
                      <div className="insight-card-total">
                        <strong>{formatBytes(group.total_bytes)}</strong>
                        <span>{formatCount(group.item_count, locale)}</span>
                      </div>
                    </header>

                    <ul className="insight-item-list">
                      {group.items.map((item) => {
                        const isQueued = queuedPaths.has(item.path);
                        const ageText =
                          item.age_days <= 0
                            ? messages.insights.ageToday
                            : messages.insights.ageDaysAgo(formatCount(item.age_days, locale));
                        return (
                          <li key={item.key} className="insight-item-row">
                            <div className="insight-item-main">
                              <div className="insight-item-name-line">
                                <span className="insight-item-name" title={item.name}>
                                  {item.name}
                                </span>
                                <span className="insight-item-age">{ageText}</span>
                              </div>
                              <span className="insight-item-path" title={item.path}>
                                {item.relative_path || item.path}
                              </span>
                            </div>

                            <span className="insight-item-size">
                              {formatBytes(item.allocated_bytes)}
                            </span>

                            <div className="insight-item-actions">
                              <button
                                type="button"
                                className="table-action-btn"
                                onClick={() => onLocateItem(item)}
                              >
                                {messages.insights.locate}
                              </button>
                              <button
                                type="button"
                                className={`table-action-btn ${isQueued ? "queued" : ""}`}
                                onClick={() => onToggleQueue(item)}
                              >
                                {isQueued
                                  ? messages.insights.queued
                                  : messages.insights.addToQueue}
                              </button>
                            </div>
                          </li>
                        );
                      })}
                    </ul>
                  </article>
                );
              })}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
