import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  cancelScan,
  expandDirectory,
  exportOfflineHtml,
  getAccessErrors,
  getDefaultRoot,
  getNodeCulprits,
  getView,
  isTauriRuntime,
  openFdaSettings,
  openRoot,
  pickDirectory,
  refreshDirectory,
  refreshFull,
  refreshIncremental,
  revealPath,
  searchNodes,
  subscribeScanEvents,
  trashPath,
} from "./api";
import { AccessErrorsView } from "./components/AccessErrorsView";
import { DetailSidebar } from "./components/DetailSidebar";
import { DiskDetailsView } from "./components/DiskDetailsView";
import { TopHeader } from "./components/TopHeader";
import { TrashConfirmModal } from "./components/TrashConfirmModal";
import { TreemapCanvas } from "./components/TreemapCanvas";
import { VolumeSummary } from "./components/VolumeSummary";
import { localizeNodeName, useI18n } from "./i18n";
import { useTheme } from "./theme";
import type {
  AccessError,
  DeepCulprit,
  DiskRowItem,
  ScanProgress,
  SearchResult,
  TreemapNodeView,
  ViewPayload,
} from "./types";
import { formatBytes, formatCount } from "./utils/format";

type ActiveTab = "map" | "details" | "errors";

const SUMMARIZE_SMALL_KEY = "disk-map-summarize-small";
const INCLUDE_CLOUD_KEY = "disk-map-include-cloud";

function readStoredBool(key: string, fallback: boolean): boolean {
  try {
    const raw = window.localStorage.getItem(key);
    if (raw === "true") return true;
    if (raw === "false") return false;
  } catch {
    // Ignore storage access failures in restricted environments.
  }
  return fallback;
}

function writeStoredBool(key: string, value: boolean): void {
  try {
    window.localStorage.setItem(key, value ? "true" : "false");
  } catch {
    // Ignore storage write failures in restricted environments.
  }
}

interface PendingTrash {
  name: string;
  path: string;
  allocatedBytes: number;
}

function findNodeByKey(node: TreemapNodeView, key: string): TreemapNodeView | null {
  if (node.key === key) return node;
  for (const child of node.children) {
    const found = findNodeByKey(child, key);
    if (found) return found;
  }
  return null;
}

export function App() {
  const { locale, messages } = useI18n();
  const { themePreference, setThemePreference, resolvedTheme } = useTheme();
  const [view, setView] = useState<ViewPayload | null>(null);
  const [activeTab, setActiveTab] = useState<ActiveTab>("map");
  const [maxDepth, setMaxDepth] = useState<number>(0);
  const [selectedNode, setSelectedNode] = useState<TreemapNodeView | null>(null);
  const [fetchedCulprits, setFetchedCulprits] = useState<{
    nodeId: number;
    items: DeepCulprit[];
  } | null>(null);
  const [crumbMenuOpen, setCrumbMenuOpen] = useState<boolean>(false);
  const crumbMenuRef = useRef<HTMLSpanElement>(null);
  const [searchQuery, setSearchQuery] = useState<string>("");
  const [searchResults, setSearchResults] = useState<SearchResult[]>([]);
  const [searchOpen, setSearchOpen] = useState<boolean>(false);
  const [searchLoading, setSearchLoading] = useState<boolean>(false);
  const searchSeqRef = useRef<number>(0);
  const scanSeqRef = useRef<number>(0);
  const searchWrapRef = useRef<HTMLDivElement>(null);
  const [errors, setErrors] = useState<AccessError[]>([]);
  const [scanning, setScanning] = useState<boolean>(true);
  const [stopping, setStopping] = useState<boolean>(false);
  const [refreshingDir, setRefreshingDir] = useState<boolean>(false);
  const [expandingDir, setExpandingDir] = useState<boolean>(false);
  const [summarizeSmall, setSummarizeSmall] = useState<boolean>(() =>
    readStoredBool(SUMMARIZE_SMALL_KEY, true),
  );
  const [includeCloud, setIncludeCloud] = useState<boolean>(() =>
    readStoredBool(INCLUDE_CLOUD_KEY, false),
  );
  const summarizeSmallRef = useRef<boolean>(summarizeSmall);
  const includeCloudRef = useRef<boolean>(includeCloud);
  summarizeSmallRef.current = summarizeSmall;
  includeCloudRef.current = includeCloud;
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [errorToast, setErrorToast] = useState<string | null>(null);
  const [infoToast, setInfoToast] = useState<string | null>(null);
  const [exportingHtml, setExportingHtml] = useState<boolean>(false);
  const [pendingTrash, setPendingTrash] = useState<PendingTrash | null>(null);
  const [trashing, setTrashing] = useState<boolean>(false);

  const showError = useCallback((msg: unknown) => {
    const text = typeof msg === "string" ? msg : msg instanceof Error ? msg.message : String(msg);
    setErrorToast(text);
    setTimeout(() => {
      setErrorToast((cur) => (cur === text ? null : cur));
    }, 5000);
  }, []);

  const showInfo = useCallback((text: string) => {
    setInfoToast(text);
    setTimeout(() => {
      setInfoToast((cur) => (cur === text ? null : cur));
    }, 4000);
  }, []);

  const pickDefaultSelection = useCallback((payload: ViewPayload): TreemapNodeView => {
    // Prefer selecting the first sizable directory child so the sidebar shows rich detail immediately.
    if (payload.tree.children.length > 0) {
      const first = payload.tree.children[0];
      if (first.children.length > 0 && first.children[0].kind === "directory") {
        return first.children[0];
      }
      return first;
    }
    return payload.tree;
  }, []);

  const loadRoot = useCallback(
    async (path: string, depth: number, forceFull: boolean) => {
      const seq = ++scanSeqRef.current;
      setScanning(true);
      setStopping(false);
      setProgress(null);
      setSearchQuery("");
      setSearchResults([]);
      setSearchOpen(false);
      try {
        const next = await openRoot(
          path,
          depth,
          forceFull,
          includeCloudRef.current,
          summarizeSmallRef.current,
        );
        if (scanSeqRef.current !== seq) return;
        setView(next);
        setSelectedNode(pickDefaultSelection(next));
        if (next.error_count > 0) {
          getAccessErrors()
            .then((items) => {
              if (scanSeqRef.current === seq) {
                setErrors(items);
              }
            })
            .catch(() => {});
        } else {
          setErrors([]);
        }
      } catch (err) {
        if (scanSeqRef.current === seq) {
          showError(err);
        }
      } finally {
        if (scanSeqRef.current === seq) {
          setScanning(false);
          setStopping(false);
          setProgress(null);
        }
      }
    },
    [pickDefaultSelection, showError],
  );

  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | undefined;

    (async () => {
      try {
        const unlisten = await subscribeScanEvents({
          onCachedView: (cached) => {
            if (disposed) return;
            setView(cached);
            setSelectedNode((prev) => prev ?? pickDefaultSelection(cached));
          },
          onLiveView: (live) => {
            if (disposed) return;
            setView((prev) =>
              !prev || prev.current_node_id === 0 || prev.root_path !== live.root_path
                ? live
                : prev,
            );
            setSelectedNode((prev) =>
              prev
                ? (findNodeByKey(live.tree, prev.key) ?? pickDefaultSelection(live))
                : pickDefaultSelection(live),
            );
          },
          onProgress: (p) => {
            if (disposed) return;
            setProgress(p);
          },
        });
        if (disposed) {
          unlisten();
          return;
        }
        cleanup = unlisten;
      } catch (err) {
        if (!disposed) {
          showError(err);
        }
      }

      if (disposed) return;
      try {
        const root = await getDefaultRoot();
        if (!disposed) {
          await loadRoot(root, 0, false);
        }
      } catch (err) {
        if (!disposed) {
          showError(err);
        }
      }
    })();

    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [loadRoot, pickDefaultSelection, showError]);

  useEffect(() => {
    if (!crumbMenuOpen) return;
    const onMouseDown = (e: MouseEvent) => {
      if (crumbMenuRef.current && !crumbMenuRef.current.contains(e.target as Node)) {
        setCrumbMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", onMouseDown);
    return () => document.removeEventListener("mousedown", onMouseDown);
  }, [crumbMenuOpen]);

  useEffect(() => {
    const trimmed = searchQuery.trim();
    if (!trimmed) {
      searchSeqRef.current += 1;
      setSearchResults([]);
      setSearchLoading(false);
      setSearchOpen(false);
      return;
    }

    const seq = ++searchSeqRef.current;
    setSearchLoading(true);
    setSearchOpen(true);

    const timer = window.setTimeout(() => {
      searchNodes(trimmed, 30)
        .then((items) => {
          if (searchSeqRef.current === seq) {
            setSearchResults(items);
            setSearchLoading(false);
          }
        })
        .catch(() => {
          if (searchSeqRef.current === seq) {
            setSearchResults([]);
            setSearchLoading(false);
          }
        });
    }, 160);

    return () => window.clearTimeout(timer);
  }, [searchQuery]);

  useEffect(() => {
    if (!searchOpen) return;
    const onMouseDown = (e: MouseEvent) => {
      if (searchWrapRef.current && !searchWrapRef.current.contains(e.target as Node)) {
        setSearchOpen(false);
      }
    };
    document.addEventListener("mousedown", onMouseDown);
    return () => document.removeEventListener("mousedown", onMouseDown);
  }, [searchOpen]);

  // Keyboard navigation: Escape closes open menus/modals first; Escape / Backspace goes up one directory.
  const keyDownHandlerRef = useRef<(e: KeyboardEvent) => void>(() => {});
  keyDownHandlerRef.current = (e: KeyboardEvent) => {
    if (pendingTrash) {
      if (e.key === "Escape") setPendingTrash(null);
      return;
    }
    if (searchOpen) {
      if (e.key === "Escape") {
        e.preventDefault();
        setSearchOpen(false);
      }
      return;
    }
    if (crumbMenuOpen) {
      if (e.key === "Escape") {
        e.preventDefault();
        setCrumbMenuOpen(false);
      }
      return;
    }
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    if ((e.key === "Backspace" || e.key === "Escape") && view && view.breadcrumbs.length > 1) {
      const parent = view.breadcrumbs[view.breadcrumbs.length - 2];
      handleNavigateNode(parent.id);
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => keyDownHandlerRef.current(e);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  async function handleNavigateNode(nodeId: number, depthOverride?: number) {
    const depth = depthOverride ?? maxDepth;
    setCrumbMenuOpen(false);
    try {
      const next = await getView(nodeId, depth);
      setView(next);
      setSelectedNode(pickDefaultSelection(next));
      setActiveTab("map");
    } catch (err) {
      showError(err);
    }
  }

  async function handleNavigateCulprit(culprit: DeepCulprit) {
    setCrumbMenuOpen(false);
    if (culprit.kind === "directory" && culprit.node_id !== null) {
      await handleNavigateNode(culprit.node_id);
      return;
    }
    try {
      const next = await getView(culprit.parent_node_id, maxDepth);
      setView(next);
      const found = findNodeByKey(next.tree, culprit.key);
      setSelectedNode(found ?? pickDefaultSelection(next));
      setActiveTab("map");
    } catch (err) {
      showError(err);
    }
  }

  async function handleDepthChange(nextDepth: number) {
    setMaxDepth(nextDepth);
    if (!view) return;
    try {
      const next = await getView(view.current_node_id, nextDepth);
      setView(next);
      setSelectedNode((prev) =>
        prev ? (findNodeByKey(next.tree, prev.key) ?? prev) : pickDefaultSelection(next),
      );
    } catch (err) {
      showError(err);
    }
  }

  async function handleSelectSearchResult(item: SearchResult) {
    setSearchOpen(false);
    setCrumbMenuOpen(false);
    if (item.kind === "directory" && item.node_id !== null) {
      await handleNavigateNode(item.node_id);
      return;
    }
    try {
      const next = await getView(item.parent_node_id, maxDepth);
      setView(next);
      const foundInTree = findNodeByKey(next.tree, item.key);
      if (foundInTree) {
        setSelectedNode(foundInTree);
      } else {
        const row = next.direct_rows.find((r) => r.key === item.key);
        setSelectedNode({
          key: item.key,
          node_id: item.node_id,
          name: item.name,
          path: item.path,
          kind: item.kind,
          allocated_bytes: item.allocated_bytes,
          file_count: row?.file_count ?? (item.kind === "file" ? 1 : 0),
          dir_count: row?.dir_count ?? 0,
          mtime_secs: row?.mtime_secs ?? 0,
          complete: item.complete,
          children: [],
        });
      }
      setActiveTab("map");
    } catch (err) {
      showError(err);
    }
  }

  async function handleCancelScan() {
    if (!scanning || stopping) return;
    setStopping(true);
    try {
      await cancelScan();
    } catch (err) {
      setStopping(false);
      showError(err);
    }
  }

  async function handleRefreshIncremental(overrides?: {
    includeCloud?: boolean;
    summarizeSmall?: boolean;
  }) {
    if (!view || scanning) return;
    const seq = ++scanSeqRef.current;
    const nextIncludeCloud = overrides?.includeCloud ?? includeCloudRef.current;
    const nextSummarizeSmall = overrides?.summarizeSmall ?? summarizeSmallRef.current;
    setScanning(true);
    setStopping(false);
    setProgress(null);
    try {
      const next = await refreshIncremental(
        view.current_node_id,
        maxDepth,
        nextIncludeCloud,
        nextSummarizeSmall,
      );
      if (scanSeqRef.current !== seq) return;
      setView(next);
      setSelectedNode(pickDefaultSelection(next));
      if (next.error_count > 0) {
        getAccessErrors()
          .then((items) => {
            if (scanSeqRef.current === seq) {
              setErrors(items);
            }
          })
          .catch(() => {});
      } else {
        setErrors([]);
      }
    } catch (err) {
      if (scanSeqRef.current === seq) {
        showError(err);
      }
    } finally {
      if (scanSeqRef.current === seq) {
        setScanning(false);
        setStopping(false);
        setProgress(null);
      }
    }
  }

  async function handleRefreshFull() {
    if (!view || scanning) return;
    const seq = ++scanSeqRef.current;
    setScanning(true);
    setStopping(false);
    setProgress(null);
    try {
      const next = await refreshFull(
        view.current_node_id,
        maxDepth,
        includeCloudRef.current,
        summarizeSmallRef.current,
      );
      if (scanSeqRef.current !== seq) return;
      setView(next);
      setSelectedNode(pickDefaultSelection(next));
      if (next.error_count > 0) {
        getAccessErrors()
          .then((items) => {
            if (scanSeqRef.current === seq) {
              setErrors(items);
            }
          })
          .catch(() => {});
      } else {
        setErrors([]);
      }
    } catch (err) {
      if (scanSeqRef.current === seq) {
        showError(err);
      }
    } finally {
      if (scanSeqRef.current === seq) {
        setScanning(false);
        setStopping(false);
        setProgress(null);
      }
    }
  }

  async function handleToggleSummarizeSmall(nextValue: boolean) {
    setSummarizeSmall(nextValue);
    summarizeSmallRef.current = nextValue;
    writeStoredBool(SUMMARIZE_SMALL_KEY, nextValue);
    if (view && !scanning) {
      await handleRefreshIncremental({
        includeCloud: includeCloudRef.current,
        summarizeSmall: nextValue,
      });
    }
  }

  async function handleToggleIncludeCloud(nextValue: boolean) {
    setIncludeCloud(nextValue);
    includeCloudRef.current = nextValue;
    writeStoredBool(INCLUDE_CLOUD_KEY, nextValue);
    if (view && !scanning) {
      await handleRefreshIncremental({
        includeCloud: nextValue,
        summarizeSmall: summarizeSmallRef.current,
      });
    }
  }

  async function handleExpandDirectory(nodeId: number) {
    if (!view || expandingDir) return;
    setExpandingDir(true);
    try {
      const next = await expandDirectory(nodeId, maxDepth, view.current_node_id);
      setView(next);
      const updated = findNodeByKey(next.tree, `dir:${nodeId}`);
      setSelectedNode(updated ?? pickDefaultSelection(next));
    } catch (err) {
      showError(err);
    } finally {
      setExpandingDir(false);
    }
  }

  async function handleRefreshDirectory(path: string) {
    if (!view || refreshingDir) return;
    setRefreshingDir(true);
    try {
      const next = await refreshDirectory(path, view.current_node_id, maxDepth);
      setView(next);
      setSelectedNode(pickDefaultSelection(next));
    } catch (err) {
      showError(err);
    } finally {
      setRefreshingDir(false);
    }
  }

  async function handlePickFolder() {
    const picked = await pickDirectory(view?.root_path, messages.header.menu.pickFolderTitle);
    if (picked) {
      await loadRoot(picked, maxDepth, false);
    }
  }

  async function handleExportHtml() {
    if (!view || exportingHtml) return;
    if (!isTauriRuntime()) {
      showInfo(messages.toast.exportDesktopOnly);
      return;
    }
    setExportingHtml(true);
    try {
      const savedPath = await exportOfflineHtml(
        view.current_node_id,
        maxDepth,
        locale,
        view.current_name || rootTitle,
      );
      if (savedPath) {
        const fileName = savedPath.split(/[\\/]/).pop() || savedPath;
        showInfo(messages.toast.exportSuccess(fileName, savedPath));
      }
    } catch (err) {
      showError(err);
    } finally {
      setExportingHtml(false);
    }
  }

  async function handleOpenErrorsTab() {
    setActiveTab("errors");
    try {
      const list = await getAccessErrors();
      setErrors(list);
    } catch (err) {
      showError(err);
    }
  }

  async function handleConfirmTrash() {
    if (!pendingTrash || !view) return;
    setTrashing(true);
    try {
      const next = await trashPath(pendingTrash.path, view.current_node_id, maxDepth);
      setView(next);
      setSelectedNode(pickDefaultSelection(next));
      setPendingTrash(null);
    } catch (err) {
      showError(err);
    } finally {
      setTrashing(false);
    }
  }

  const rootTitle = useMemo(() => {
    if (!view) return "Disk Map";
    const segs = view.root_path.split("/").filter(Boolean);
    return segs[segs.length - 1] || "/";
  }, [view]);

  const activeSelected = selectedNode ?? view?.tree ?? null;

  useEffect(() => {
    if (
      !view ||
      !activeSelected ||
      activeSelected.kind !== "directory" ||
      activeSelected.node_id === null ||
      activeSelected.node_id === view.current_node_id
    ) {
      return;
    }

    let cancelled = false;
    const targetNodeId = activeSelected.node_id;
    getNodeCulprits(targetNodeId)
      .then((items) => {
        if (!cancelled) {
          setFetchedCulprits({ nodeId: targetNodeId, items });
        }
      })
      .catch(() => {
        if (!cancelled) {
          setFetchedCulprits({ nodeId: targetNodeId, items: [] });
        }
      });

    return () => {
      cancelled = true;
    };
  }, [activeSelected, view]);

  const activeCulprits = useMemo<DeepCulprit[]>(() => {
    if (
      !view ||
      !activeSelected ||
      activeSelected.kind !== "directory" ||
      activeSelected.node_id === null
    ) {
      return [];
    }
    if (activeSelected.node_id === view.current_node_id) {
      return view.deep_culprits ?? [];
    }
    return fetchedCulprits?.nodeId === activeSelected.node_id ? fetchedCulprits.items : [];
  }, [activeSelected, fetchedCulprits, view]);

  const rootPrefix = useMemo(() => {
    if (!view) return "";
    return view.root_path.endsWith("/") ? view.root_path : `${view.root_path}/`;
  }, [view]);

  return (
    <div className="app-shell">
      <TopHeader
        rootName={rootTitle}
        rootPath={view?.root_path ?? messages.header.loadingRootPath}
        scanning={scanning}
        stopping={stopping}
        cancelled={Boolean(view?.cancelled)}
        progress={progress}
        lastMode={view?.last_mode ?? "full"}
        lastDurationMs={view?.last_duration_ms ?? 0}
        lastDirtyDirs={view?.last_dirty_dirs ?? 0}
        themePreference={themePreference}
        onThemeChange={setThemePreference}
        summarizeSmall={summarizeSmall}
        includeCloud={includeCloud}
        onToggleSummarizeSmall={handleToggleSummarizeSmall}
        onToggleIncludeCloud={handleToggleIncludeCloud}
        onRefreshIncremental={() => handleRefreshIncremental()}
        onCancelScan={handleCancelScan}
        onRefreshFull={handleRefreshFull}
        onPickFolder={handlePickFolder}
        onScanHome={async () => {
          const home = await getDefaultRoot();
          loadRoot(home, maxDepth, false);
        }}
        onScanDataVolume={() => loadRoot("/System/Volumes/Data", maxDepth, false)}
        exportingHtml={exportingHtml}
        onExportHtml={handleExportHtml}
        onOpenFda={() => openFdaSettings().catch(showError)}
      />

      {errorToast && (
        <div className="error-toast" role="alert">
          <span>{errorToast}</span>
          <button
            type="button"
            onClick={() => setErrorToast(null)}
            aria-label={messages.toast.close}
          >
            ×
          </button>
        </div>
      )}

      {infoToast && (
        <div className="info-toast" role="status" aria-live="polite">
          <span>{infoToast}</span>
          <button
            type="button"
            onClick={() => setInfoToast(null)}
            aria-label={messages.toast.close}
          >
            ×
          </button>
        </div>
      )}

      {view ? (
        <>
          <VolumeSummary volume={view.volume} onOpenUnlocated={handleOpenErrorsTab} />

          <nav className="tab-bar" aria-label={messages.tabs.ariaLabel}>
            <button
              type="button"
              className={`tab-btn ${activeTab === "map" ? "active" : ""}`}
              onClick={() => setActiveTab("map")}
            >
              {messages.tabs.map}
            </button>
            <button
              type="button"
              className={`tab-btn ${activeTab === "details" ? "active" : ""}`}
              onClick={() => setActiveTab("details")}
            >
              {messages.tabs.details}
            </button>
            <button
              type="button"
              className={`tab-btn ${activeTab === "errors" ? "active" : ""}`}
              onClick={handleOpenErrorsTab}
            >
              <span>{messages.tabs.errors}</span>
              {view.error_count + (view.excluded_paths?.length ?? 0) > 0 && (
                <span className="tab-count">
                  {formatCount(view.error_count + (view.excluded_paths?.length ?? 0), locale)}
                </span>
              )}
            </button>
          </nav>

          {activeTab === "map" && (
            <main className="workspace-split">
              <div className="workspace-main">
                <div className="map-toolbar">
                  <div className="breadcrumb-wrap">
                    <button
                      type="button"
                      className="btn-up"
                      disabled={view.breadcrumbs.length <= 1}
                      title={messages.toolbar.goUp}
                      aria-label={messages.toolbar.goUp}
                      onClick={() => {
                        if (view.breadcrumbs.length > 1) {
                          handleNavigateNode(view.breadcrumbs[view.breadcrumbs.length - 2].id);
                        }
                      }}
                    >
                      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                        <line x1="12" y1="19" x2="12" y2="5" />
                        <polyline points="5 12 12 5 19 12" />
                      </svg>
                    </button>

                    <div className="breadcrumbs" aria-label={messages.toolbar.breadcrumbsAria}>
                      {view.breadcrumbs.length > 4 ? (
                        <>
                          <span className="crumb-item">
                            <button
                              type="button"
                              className="crumb-btn"
                              title={view.breadcrumbs[0].name}
                              onClick={() => handleNavigateNode(view.breadcrumbs[0].id)}
                            >
                              {view.breadcrumbs[0].name}
                            </button>
                          </span>

                          <span className="crumb-item crumb-ellipsis-anchor" ref={crumbMenuRef}>
                            <span className="crumb-sep">/</span>
                            <button
                              type="button"
                              className={`crumb-btn crumb-ellipsis-btn ${crumbMenuOpen ? "open" : ""}`}
                              aria-label={messages.toolbar.expandCollapsedCrumbs}
                              aria-expanded={crumbMenuOpen}
                              aria-haspopup="menu"
                              onClick={() => setCrumbMenuOpen((open) => !open)}
                            >
                              …
                            </button>
                            {crumbMenuOpen && (
                              <div
                                className="crumb-dropdown"
                                role="menu"
                                aria-label={messages.toolbar.collapsedCrumbsMenu}
                              >
                                {view.breadcrumbs.slice(1, -2).map((ancestor) => (
                                  <button
                                    key={ancestor.id}
                                    type="button"
                                    role="menuitem"
                                    className="crumb-dropdown-item"
                                    title={ancestor.path}
                                    onClick={() => handleNavigateNode(ancestor.id)}
                                  >
                                    {ancestor.name}
                                  </button>
                                ))}
                              </div>
                            )}
                          </span>

                          {view.breadcrumbs.slice(-2).map((crumb, offset) => {
                            const isLast = offset === 1;
                            return (
                              <span className="crumb-item" key={crumb.id}>
                                <span className="crumb-sep">/</span>
                                <button
                                  type="button"
                                  className={`crumb-btn ${isLast ? "current" : ""}`}
                                  title={crumb.name}
                                  onClick={() => !isLast && handleNavigateNode(crumb.id)}
                                  disabled={isLast}
                                >
                                  {crumb.name}
                                </button>
                              </span>
                            );
                          })}
                        </>
                      ) : (
                        view.breadcrumbs.map((crumb, idx) => {
                          const isLast = idx === view.breadcrumbs.length - 1;
                          return (
                            <span className="crumb-item" key={crumb.id}>
                              {idx > 0 && <span className="crumb-sep">/</span>}
                              <button
                                type="button"
                                className={`crumb-btn ${isLast ? "current" : ""}`}
                                title={crumb.name}
                                onClick={() => !isLast && handleNavigateNode(crumb.id)}
                                disabled={isLast}
                              >
                                {crumb.name}
                              </button>
                            </span>
                          );
                        })
                      )}
                    </div>
                  </div>

                  <div className="search-wrap" ref={searchWrapRef}>
                    <svg
                      className="search-wrap-icon"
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
                      id="global-search"
                      type="search"
                      className="global-search-input"
                      placeholder={messages.toolbar.searchPlaceholder}
                      aria-label={messages.toolbar.searchAria}
                      value={searchQuery}
                      onChange={(e) => setSearchQuery(e.target.value)}
                      onFocus={() => {
                        if (searchQuery.trim().length > 0) {
                          setSearchOpen(true);
                        }
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Escape") {
                          e.preventDefault();
                          e.stopPropagation();
                          setSearchOpen(false);
                          e.currentTarget.blur();
                        }
                      }}
                    />

                    {searchOpen && (
                      <div
                        className="search-dropdown"
                        role="listbox"
                        aria-label={messages.toolbar.searchResultsAria}
                      >
                        {searchLoading ? (
                          <div className="search-dropdown-empty">
                            {messages.toolbar.searchLoading}
                          </div>
                        ) : searchResults.length === 0 ? (
                          <div className="search-dropdown-empty">
                            {messages.toolbar.searchEmpty}
                          </div>
                        ) : (
                          searchResults.map((item) => {
                            const displayName = localizeNodeName(
                              { kind: item.kind, name: item.name, dir_count: 0 },
                              messages,
                            );
                            const relPath =
                              rootPrefix && item.path.startsWith(rootPrefix)
                                ? item.path.slice(rootPrefix.length)
                                : item.path;
                            return (
                              <button
                                key={item.key}
                                type="button"
                                role="option"
                                className="search-result-item"
                                title={item.path}
                                onClick={() => handleSelectSearchResult(item)}
                              >
                                <span className="search-result-kind" aria-hidden="true">
                                  {item.kind === "directory" ? (
                                    <svg
                                      width="14"
                                      height="14"
                                      viewBox="0 0 24 24"
                                      fill="none"
                                      stroke="currentColor"
                                      strokeWidth="1.9"
                                      strokeLinecap="round"
                                      strokeLinejoin="round"
                                    >
                                      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z" />
                                    </svg>
                                  ) : (
                                    <svg
                                      width="14"
                                      height="14"
                                      viewBox="0 0 24 24"
                                      fill="none"
                                      stroke="currentColor"
                                      strokeWidth="1.9"
                                      strokeLinecap="round"
                                      strokeLinejoin="round"
                                    >
                                      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                                      <polyline points="14 2 14 8 20 8" />
                                    </svg>
                                  )}
                                </span>
                                <span className="search-result-text">
                                  <span className="search-result-name">{displayName}</span>
                                  <span className="search-result-path">{relPath}</span>
                                </span>
                                <span className="search-result-size">
                                  {formatBytes(item.allocated_bytes)}
                                </span>
                              </button>
                            );
                          })
                        )}
                      </div>
                    )}
                  </div>

                  <div className="map-controls">
                    <span className="current-dir-stat">
                      {messages.toolbar.currentFolder}{" "}
                      <strong>{formatBytes(view.current_allocated_bytes)}</strong>
                    </span>
                    <label className="depth-control" htmlFor="depth-select">
                      <span>{messages.toolbar.depthLabel}</span>
                      <select
                        id="depth-select"
                        name="depth"
                        value={maxDepth}
                        onChange={(e) => handleDepthChange(Number(e.target.value))}
                      >
                        <option value={0}>{messages.toolbar.depthAuto}</option>
                        <option value={1}>{messages.toolbar.depth1}</option>
                        <option value={2}>{messages.toolbar.depth2}</option>
                        <option value={3}>{messages.toolbar.depth3}</option>
                        <option value={4}>{messages.toolbar.depth4}</option>
                      </select>
                    </label>
                  </div>
                </div>

                {scanning && (
                  <div className="scan-progress-bar" role="status" aria-live="polite">
                    <span className="scan-progress-dot" aria-hidden="true" />
                    <span className="scan-progress-count">
                      {stopping
                        ? messages.header.stopping
                        : progress
                          ? messages.toolbar.scanProgressDirs(
                              formatCount(progress.scanned_dirs, locale),
                            )
                          : messages.header.scanning}
                    </span>
                    {progress?.current_path && (
                      <span className="scan-progress-path" title={progress.current_path}>
                        {progress.current_path}
                      </span>
                    )}
                  </div>
                )}

                <TreemapCanvas
                  root={view.tree}
                  maxDepth={maxDepth}
                  selectedKey={activeSelected?.key ?? null}
                  resolvedTheme={resolvedTheme}
                  scanning={scanning}
                  onSelect={(node) => setSelectedNode(node)}
                  onDrillDown={(node) => {
                    if (node.node_id !== null) {
                      handleNavigateNode(node.node_id);
                    }
                  }}
                />
              </div>

              {activeSelected && (
                <DetailSidebar
                  selected={activeSelected}
                  rootPath={view.root_path}
                  culprits={activeCulprits}
                  refreshingDir={refreshingDir}
                  expandingDir={expandingDir}
                  onDrillDown={(node) => {
                    if (node.node_id !== null) handleNavigateNode(node.node_id);
                  }}
                  onSelectChild={(child) => setSelectedNode(child)}
                  onNavigateCulprit={handleNavigateCulprit}
                  onRefreshDir={handleRefreshDirectory}
                  onExpandDirectory={handleExpandDirectory}
                  onReveal={(p) => revealPath(p).catch(showError)}
                  onRequestTrash={(node) =>
                    setPendingTrash({
                      name: localizeNodeName(node, messages),
                      path: node.path,
                      allocatedBytes: node.allocated_bytes,
                    })
                  }
                />
              )}
            </main>
          )}

          {activeTab === "details" && (
            <DiskDetailsView
              directRows={view.direct_rows}
              largestFiles={view.largest_files}
              ledger={view.ledger}
              scannedBytes={view.volume.scanned_bytes}
              onDrillDown={(nodeId) => handleNavigateNode(nodeId)}
              onReveal={(p) => revealPath(p).catch(showError)}
              onRequestTrash={(row: DiskRowItem) =>
                setPendingTrash({
                  name: localizeNodeName(row, messages),
                  path: row.path,
                  allocatedBytes: row.allocated_bytes,
                })
              }
            />
          )}

          {activeTab === "errors" && (
            <AccessErrorsView
              errors={errors}
              excludedPaths={view.excluded_paths ?? []}
              includeCloud={includeCloud}
              scanning={scanning}
              onOpenFda={() => openFdaSettings().catch(showError)}
              onRefreshFull={handleRefreshFull}
              onEnableIncludeCloud={() => handleToggleIncludeCloud(true)}
            />
          )}
        </>
      ) : (
        <div className="initial-loading">
          <div className="loading-spinner" />
          <p className="loading-title">{messages.loading.scanningTitle}</p>
          {progress && (
            <p className="loading-sub">
              {messages.loading.progress(
                formatCount(progress.scanned_dirs, locale),
                formatCount(progress.scanned_files, locale),
                formatBytes(progress.scanned_bytes),
              )}
            </p>
          )}
        </div>
      )}

      {pendingTrash && (
        <TrashConfirmModal
          name={pendingTrash.name}
          path={pendingTrash.path}
          allocatedBytes={pendingTrash.allocatedBytes}
          busy={trashing}
          onCancel={() => setPendingTrash(null)}
          onConfirm={handleConfirmTrash}
        />
      )}
    </div>
  );
}
