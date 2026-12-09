import { useState } from "react";
import { localizeNodeName, useI18n } from "../i18n";
import type { DeepCulprit, TreemapNodeView } from "../types";
import { formatBytes, formatCount, formatTimestamp } from "../utils/format";
import { classifyPathPurpose } from "../utils/purpose";

interface DetailSidebarProps {
  selected: TreemapNodeView;
  rootPath: string;
  culprits: DeepCulprit[];
  datalessFileCount?: number;
  isQueued?: boolean;
  refreshingDir: boolean;
  expandingDir?: boolean;
  onDrillDown: (node: TreemapNodeView) => void;
  onSelectChild: (node: TreemapNodeView) => void;
  onNavigateCulprit: (culprit: DeepCulprit) => void;
  onRefreshDir: (path: string) => void;
  onExpandDirectory: (nodeId: number) => void;
  onReveal: (path: string) => void;
  onOpenInTerminal: (path: string) => void;
  onQuickLook: (path: string) => void;
  onToggleQueue: (node: TreemapNodeView) => void;
  onViewAllInDetails?: () => void;
  onRequestTrash: (node: TreemapNodeView) => void;
}

export function DetailSidebar({
  selected,
  rootPath,
  culprits,
  datalessFileCount = 0,
  isQueued = false,
  refreshingDir,
  expandingDir = false,
  onDrillDown,
  onSelectChild,
  onNavigateCulprit,
  onRefreshDir,
  onExpandDirectory,
  onReveal,
  onOpenInTerminal,
  onQuickLook,
  onToggleQueue,
  onViewAllInDetails,
  onRequestTrash,
}: DetailSidebarProps) {
  const { locale, messages } = useI18n();
  const [detailsOpen, setDetailsOpen] = useState(true);
  const [copied, setCopied] = useState(false);

  const isDirectory = selected.kind === "directory" && selected.node_id !== null;
  const isSummary = selected.kind === "summary" || Boolean(selected.summary_kind);
  const isRoot = selected.path === rootPath;
  const canTrash = !isSummary && !isRoot;
  const displayName = localizeNodeName(selected, messages);
  const purpose = isSummary ? null : (selected.purpose ?? classifyPathPurpose(selected.path));

  async function handleCopyPath() {
    try {
      await navigator.clipboard.writeText(selected.path);
      setCopied(true);
      setTimeout(() => setCopied(false), 1400);
    } catch {
      // Ignore clipboard failures in restricted environments.
    }
  }

  return (
    <aside className="detail-sidebar" aria-label={messages.sidebar.ariaLabel}>
      <div className="sidebar-header">
        <div className="sidebar-title-wrap">
          <h2 className="sidebar-title" title={displayName}>
            {displayName}
          </h2>
          {isDirectory && !isRoot && (
            <button
              type="button"
              className="btn-inline-icon"
              title={messages.sidebar.openFolder}
              aria-label={messages.sidebar.openFolder}
              onClick={() => onDrillDown(selected)}
            >
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <line x1="5" y1="12" x2="19" y2="12" />
                <polyline points="12 5 19 12 12 19" />
              </svg>
            </button>
          )}
        </div>

        <div className="sidebar-header-actions">
          {isDirectory && (
            <button
              type="button"
              className="btn-inline-icon"
              title={messages.sidebar.rescanFolder}
              aria-label={messages.sidebar.rescanFolder}
              disabled={refreshingDir}
              onClick={() => onRefreshDir(selected.path)}
            >
              <svg
                className={refreshingDir ? "icon-spin" : ""}
                width="15"
                height="15"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              >
                <path d="M21 12a9 9 0 1 1-2.64-6.36" />
                <polyline points="21 3 21 9 15 9" />
              </svg>
            </button>
          )}
          <button
            type="button"
            className="btn-inline-icon"
            title={copied ? messages.sidebar.copiedPath : messages.sidebar.copyPath}
            aria-label={messages.sidebar.copyPath}
            onClick={handleCopyPath}
          >
            {copied ? (
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="#4D7C59" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
                <polyline points="20 6 9 17 4 12" />
              </svg>
            ) : (
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
                <rect x="9" y="9" width="13" height="13" rx="2" />
                <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
              </svg>
            )}
          </button>
        </div>
      </div>

      <div className="sidebar-path-row">
        <button
          type="button"
          className="sidebar-path-text"
          onClick={handleCopyPath}
          title={messages.sidebar.pathClickToCopy(selected.path)}
        >
          {selected.path}
        </button>
        <button
          type="button"
          className="btn-inline-icon"
          title={messages.sidebar.revealInFinder}
          aria-label={messages.sidebar.revealInFinder}
          onClick={() => onReveal(selected.path)}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
            <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" />
          </svg>
        </button>
      </div>

      {selected.folded_segments && selected.folded_segments.length > 1 && (
        <div className="sidebar-folded-note">
          {messages.sidebar.foldedNote(selected.folded_segments.length)}
        </div>
      )}

      <div className="sidebar-size-row">
        <div className="sidebar-size-meta">
          <div className="sidebar-size-value">{formatBytes(selected.allocated_bytes)}</div>
          <div className="sidebar-size-note">
            {selected.complete ? messages.sidebar.refreshed : messages.sidebar.partialStats}
          </div>
        </div>

        {canTrash && (
          <button
            type="button"
            className="btn-trash"
            onClick={() => onRequestTrash(selected)}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <polyline points="3 6 5 6 21 6" />
              <path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6" />
              <path d="M10 11v6" />
              <path d="M14 11v6" />
              <path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2" />
            </svg>
            <span>{messages.sidebar.moveToTrash}</span>
          </button>
        )}
      </div>

      {!isSummary && (
        <div className="sidebar-quick-actions">
          <button
            type="button"
            className="sidebar-action-chip"
            onClick={() => onQuickLook(selected.path)}
            title={`${messages.sidebar.quickLook} (Space)`}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z" />
              <circle cx="12" cy="12" r="3" />
            </svg>
            <span>{messages.sidebar.quickLook}</span>
          </button>

          <button
            type="button"
            className="sidebar-action-chip"
            onClick={() => onOpenInTerminal(selected.path)}
            title={messages.sidebar.openInTerminal}
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <polyline points="4 17 10 11 4 5" />
              <line x1="12" y1="19" x2="20" y2="19" />
            </svg>
            <span>{messages.sidebar.openInTerminal}</span>
          </button>

          {canTrash && (
            <button
              type="button"
              className={`sidebar-action-chip ${isQueued ? "queued" : ""}`}
              onClick={() => onToggleQueue(selected)}
            >
              <span>{isQueued ? messages.sidebar.inQueue : messages.sidebar.addToQueue}</span>
            </button>
          )}
        </div>
      )}

      {isSummary && onViewAllInDetails && (
        <div className="sidebar-aggregated-action">
          <button
            type="button"
            className="btn-expand-aggregated"
            onClick={onViewAllInDetails}
          >
            <span>{messages.sidebar.viewAllInDetails}</span>
          </button>
        </div>
      )}

      {selected.aggregated && selected.node_id !== null && (
        <div className="sidebar-aggregated-action">
          <button
            type="button"
            className="btn-expand-aggregated"
            disabled={expandingDir}
            onClick={() => onExpandDirectory(selected.node_id!)}
          >
            <svg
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
              <polyline points="15 3 21 3 21 9" />
              <polyline points="9 21 3 21 3 15" />
              <line x1="21" y1="3" x2="14" y2="10" />
              <line x1="3" y1="21" x2="10" y2="14" />
            </svg>
            <span>
              {expandingDir
                ? messages.sidebar.expandingContents
                : messages.sidebar.expandContents}
            </span>
          </button>
        </div>
      )}

      <div className="sidebar-divider" />

      <div className="sidebar-details">
        <button
          type="button"
          className="details-toggle"
          onClick={() => setDetailsOpen((v) => !v)}
          aria-expanded={detailsOpen}
        >
          <span className={`disclosure-arrow ${detailsOpen ? "open" : ""}`}>▸</span>
          <span>{messages.sidebar.details}</span>
        </button>

        {detailsOpen && (
          <div className="details-body">
            <dl className="meta-list">
              <div className="meta-row">
                <dt>{messages.sidebar.kindLabel}</dt>
                <dd>{messages.sidebar.kind[selected.kind]}</dd>
              </div>
              <div className="meta-row">
                <dt>{messages.sidebar.filesLabel}</dt>
                <dd>{formatCount(selected.file_count, locale)}</dd>
              </div>
              {selected.kind !== "file" && (
                <div className="meta-row">
                  <dt>{messages.sidebar.subfoldersLabel}</dt>
                  <dd>{formatCount(selected.dir_count, locale)}</dd>
                </div>
              )}
              <div className="meta-row">
                <dt>{messages.sidebar.modifiedLabel}</dt>
                <dd>{formatTimestamp(selected.mtime_secs)}</dd>
              </div>
              {purpose && (
                <div className="meta-row">
                  <dt>{messages.sidebar.purposeLabel}</dt>
                  <dd title={messages.purpose[purpose].hint}>{messages.purpose[purpose].label}</dd>
                </div>
              )}
            </dl>

            {datalessFileCount > 0 && (
              <div className="sidebar-dataless-note">
                {messages.sidebar.datalessNote(formatCount(datalessFileCount, locale))}
              </div>
            )}

            {selected.children.length > 0 && (
              <div className="top-children">
                <div className="top-children-label">{messages.sidebar.topItems}</div>
                <ul className="top-children-list">
                  {selected.children.slice(0, 6).map((child) => {
                    const childLabel = localizeNodeName(child, messages);
                    return (
                      <li key={child.key}>
                        <button
                          type="button"
                          className="child-row-btn"
                          onClick={() => onSelectChild(child)}
                          onDoubleClick={() => {
                            if (child.kind === "directory" && child.node_id !== null) {
                              onDrillDown(child);
                            }
                          }}
                        >
                          <span className="child-row-name" title={childLabel}>
                            {childLabel}
                          </span>
                          <span className="child-row-size">
                            {formatBytes(child.allocated_bytes)}
                          </span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </div>
            )}

            {culprits.length > 0 && (
              <div className="top-children">
                <div className="top-children-label">{messages.sidebar.deepHotspots}</div>
                <ul className="top-children-list">
                  {culprits.slice(0, 5).map((culprit) => {
                    const lastSlash = culprit.relative_path.lastIndexOf("/");
                    const prefix = lastSlash >= 0 ? culprit.relative_path.slice(0, lastSlash) : "";
                    const leaf =
                      lastSlash >= 0 ? culprit.relative_path.slice(lastSlash) : culprit.relative_path;
                    return (
                      <li key={culprit.key}>
                        <button
                          type="button"
                          className="child-row-btn culprit-row-btn"
                          title={culprit.relative_path}
                          onClick={() => onNavigateCulprit(culprit)}
                        >
                          <span className="culprit-path-wrap">
                            {prefix && <span className="culprit-path-prefix">{prefix}</span>}
                            <span className="culprit-path-leaf">{leaf}</span>
                          </span>
                          <span className="child-row-size">
                            {formatBytes(culprit.allocated_bytes)}
                          </span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </div>
            )}
          </div>
        )}
      </div>
    </aside>
  );
}
