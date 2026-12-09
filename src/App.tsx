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
  listVolumes,
  openFdaSettings,
  openInTerminal,
  openRoot,
  openTrash,
  pickDirectory,
  quickLook,
  refreshDirectory,
  refreshFull,
  refreshIncremental,
  revealPath,
  searchNodes,
  subscribeDragDrop,
  subscribeMenuActions,
  subscribeScanEvents,
  trashPath,
  trashPathsBatch,
} from "./api";
import { AccessErrorsView } from "./components/AccessErrorsView";
import { CleanupInsightsView } from "./components/CleanupInsightsView";
import { CollectorTray } from "./components/CollectorTray";
import { ContextMenu, type ContextMenuTarget } from "./components/ContextMenu";
import { DetailSidebar } from "./components/DetailSidebar";
import { DiskDetailsView } from "./components/DiskDetailsView";
import { GrowthDiffView } from "./components/GrowthDiffView";
import { TopHeader } from "./components/TopHeader";
import { TrashConfirmModal } from "./components/TrashConfirmModal";
import { TreemapCanvas } from "./components/TreemapCanvas";
import { VolumeSummary } from "./components/VolumeSummary";
import { localizeNodeName, useI18n } from "./i18n";
import { useTheme } from "./theme";
import type {
  AccessError,
  CollectorItem,
  DeepCulprit,
  DiffEntry,
  DiskRowItem,
  InsightItem,
  MenuAction,
  MountedVolume,
  ScanProgress,
  SearchResult,
  SnapshotDiff,
  TreemapColorMode,
  TreemapNodeView,
  ViewPayload,
} from "./types";
import { formatBytes, formatCount } from "./utils/format";
import { classifyPathPurpose } from "./utils/purpose";

type ActiveTab = "map" | "details" | "insights" | "growth" | "errors";

const SUMMARIZE_SMALL_KEY = "disk-map-summarize-small";
const INCLUDE_CLOUD_KEY = "disk-map-include-cloud";
const RECENT_ROOTS_KEY = "disk-map-recent-roots";
const MAX_RECENT_ROOTS = 6;

function readRecentRoots(): string[] {
  try {
    const raw = window.localStorage.getItem(RECENT_ROOTS_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const seen = new Set<string>();
    const out: string[] = [];
    for (const item of parsed) {
      if (typeof item !== "string") continue;
      const trimmed = item.trim();
      if (!trimmed) continue;
      const norm = normalizePathNoTrailing(trimmed);
      if (seen.has(norm)) continue;
      seen.add(norm);
      out.push(norm);
      if (out.length >= MAX_RECENT_ROOTS) break;
    }
    return out;
  } catch {
    return [];
  }
}

function writeRecentRoots(roots: string[]): void {
  try {
    window.localStorage.setItem(RECENT_ROOTS_KEY, JSON.stringify(roots.slice(0, MAX_RECENT_ROOTS)));
  } catch {
    // Ignore storage write failures in restricted environments.
  }
}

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

interface TrashClosureToast {
  message: string;
  isWarning?: boolean;
}

interface ContextMenuState {
  target: ContextMenuTarget;
  x: number;
  y: number;
}

function findNodeByKey(node: TreemapNodeView, key: string): TreemapNodeView | null {
  if (node.key === key) return node;
  for (const child of node.children) {
    const found = findNodeByKey(child, key);
    if (found) return found;
  }
  return null;
}

function normalizePathNoTrailing(p: string): string {
  return p.length > 1 && p.endsWith("/") ? p.slice(0, -1) : p;
}

function isPathDescendantOf(childPath: string, parentPath: string): boolean {
  const c = normalizePathNoTrailing(childPath);
  const p = normalizePathNoTrailing(parentPath);
  if (p === "/") return c !== "/";
  return c.startsWith(`${p}/`);
}

function parseSearchQuery(raw: string): { backendQuery: string; minBytes: number | null } {
  const tokens = raw.trim().split(/\s+/).filter(Boolean);
  let minBytes: number | null = null;
  const remaining: string[] = [];
  const sizeRe = /^>=?(\d+(?:\.\d+)?)([kmgt]?b?)$/i;

  for (const token of tokens) {
    const match = token.match(sizeRe);
    if (match) {
      const num = Number.parseFloat(match[1]);
      const unit = match[2].toLowerCase();
      if (Number.isFinite(num) && num >= 0) {
        let mult = 1;
        if (unit === "k" || unit === "kb") mult = 1_000;
        else if (unit === "m" || unit === "mb") mult = 1_000_000;
        else if (unit === "g" || unit === "gb") mult = 1_000_000_000;
        else if (unit === "t" || unit === "tb") mult = 1_000_000_000_000;
        const threshold = Math.round(num * mult);
        minBytes = minBytes === null ? threshold : Math.max(minBytes, threshold);
        continue;
      }
    }
    remaining.push(token);
  }

  return {
    backendQuery: remaining.join(" "),
    minBytes,
  };
}

export function App() {
  const { locale, messages } = useI18n();
  const { themePreference, setThemePreference, resolvedTheme } = useTheme();
  const [view, setView] = useState<ViewPayload | null>(null);
  const [activeTab, setActiveTab] = useState<ActiveTab>("map");
  const [maxDepth, setMaxDepth] = useState<number>(0);
  const [colorMode, setColorMode] = useState<TreemapColorMode>("branch");
  const [growthByNodeId, setGrowthByNodeId] = useState<Map<number, number>>(() => new Map());
  const [selectedNode, setSelectedNode] = useState<TreemapNodeView | null>(null);
  const [fetchedCulprits, setFetchedCulprits] = useState<{
    nodeId: number;
    items: DeepCulprit[];
  } | null>(null);
  const [crumbMenuOpen, setCrumbMenuOpen] = useState<boolean>(false);
  const crumbMenuRef = useRef<HTMLSpanElement>(null);

  // Navigation history stack (Cmd+[ / Cmd+])
  const [historyStack, setHistoryStack] = useState<number[]>([0]);
  const [historyIndex, setHistoryIndex] = useState<number>(0);
  const historyRef = useRef<{ stack: number[]; index: number }>({ stack: [0], index: 0 });
  historyRef.current = { stack: historyStack, index: historyIndex };

  // Search state + keyboard selection
  const [searchQuery, setSearchQuery] = useState<string>("");
  const [searchResults, setSearchResults] = useState<SearchResult[]>([]);
  const [searchOpen, setSearchOpen] = useState<boolean>(false);
  const [searchLoading, setSearchLoading] = useState<boolean>(false);
  const [activeSearchIndex, setActiveSearchIndex] = useState<number>(0);
  const searchSeqRef = useRef<number>(0);
  const scanSeqRef = useRef<number>(0);
  const searchWrapRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);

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
  const [trashToast, setTrashToast] = useState<TrashClosureToast | null>(null);
  const [exportingHtml, setExportingHtml] = useState<boolean>(false);
  const [pendingTrash, setPendingTrash] = useState<PendingTrash | null>(null);
  const [trashing, setTrashing] = useState<boolean>(false);
  const [batchTrashing, setBatchTrashing] = useState<boolean>(false);

  // Phase 3B state: context menu, collector tray, drag-drop, scan version
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const [collectorItems, setCollectorItems] = useState<CollectorItem[]>([]);
  const [dragHover, setDragHover] = useState<boolean>(false);
  const [scanVersion, setScanVersion] = useState<number>(0);

  // Phase 4B state: mounted volumes & recent roots
  const [volumes, setVolumes] = useState<MountedVolume[]>([]);
  const [recentRoots, setRecentRoots] = useState<string[]>(() => readRecentRoots());

  const refreshVolumes = useCallback(async () => {
    try {
      const list = await listVolumes();
      setVolumes(list);
    } catch {
      // Ignore volume enumeration errors; fallback action remains available.
    }
  }, []);

  const recordRecentRoot = useCallback((path: string) => {
    const trimmed = path.trim();
    if (!trimmed) return;
    const norm = normalizePathNoTrailing(trimmed);
    setRecentRoots((prev) => {
      const next = [
        norm,
        ...prev.filter((p) => normalizePathNoTrailing(p) !== norm),
      ].slice(0, MAX_RECENT_ROOTS);
      writeRecentRoots(next);
      return next;
    });
  }, []);

  const queuedPaths = useMemo(
    () => new Set(collectorItems.map((item) => item.path)),
    [collectorItems],
  );

  const showError = useCallback((msg: unknown) => {
    const text = typeof msg === "string" ? msg : msg instanceof Error ? msg.message : String(msg);
    setErrorToast(text);
    setTimeout(() => {
      setErrorToast((cur) => (cur === text ? null : cur));
    }, 5500);
  }, []);

  const showInfo = useCallback((text: string) => {
    setInfoToast(text);
    setTimeout(() => {
      setInfoToast((cur) => (cur === text ? null : cur));
    }, 4000);
  }, []);

  const showTrashClosure = useCallback((toast: TrashClosureToast) => {
    setTrashToast(toast);
    setTimeout(() => {
      setTrashToast((cur) => (cur?.message === toast.message ? null : cur));
    }, 8000);
  }, []);

  const copyPathToClipboard = useCallback(
    async (path: string) => {
      try {
        await navigator.clipboard.writeText(path);
        showInfo(messages.toast.pathCopied);
      } catch {
        // Ignore clipboard failures in restricted environments.
      }
    },
    [messages.toast.pathCopied, showInfo],
  );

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

  const toggleCollectorItem = useCallback((candidate: CollectorItem) => {
    setCollectorItems((prev) => {
      const exists = prev.some((item) => item.path === candidate.path);
      if (exists) {
        return prev.filter((item) => item.path !== candidate.path);
      }
      // If an ancestor is already staged, keep the ancestor to avoid double-counting.
      if (prev.some((item) => isPathDescendantOf(candidate.path, item.path))) {
        return prev;
      }
      // Fold any nested children when their parent folder is added.
      const withoutChildren = prev.filter(
        (item) => !isPathDescendantOf(item.path, candidate.path),
      );
      return [...withoutChildren, candidate];
    });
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
      setContextMenu(null);
      setCollectorItems([]);
      setGrowthByNodeId(new Map());
      setColorMode((prev) => (prev === "growth" ? "branch" : prev));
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
        setHistoryStack([next.current_node_id]);
        setHistoryIndex(0);
        setScanVersion((v) => v + 1);
        recordRecentRoot(next.root_path);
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
    [pickDefaultSelection, recordRecentRoot, showError],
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
      refreshVolumes();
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
  }, [loadRoot, pickDefaultSelection, refreshVolumes, showError]);

  // Drag-and-drop folder onto window
  const maxDepthRef = useRef<number>(maxDepth);
  maxDepthRef.current = maxDepth;
  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | undefined;
    subscribeDragDrop({
      onHover: (active) => {
        if (!disposed) setDragHover(active);
      },
      onDrop: (paths) => {
        if (disposed || paths.length === 0) return;
        loadRoot(paths[0], maxDepthRef.current, false);
      },
    })
      .then((unlisten) => {
        if (disposed) unlisten();
        else cleanup = unlisten;
      })
      .catch(() => {});

    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [loadRoot]);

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

  // Search with size filter token parsing (>500M, >1G, etc.)
  useEffect(() => {
    const trimmed = searchQuery.trim();
    if (!trimmed) {
      searchSeqRef.current += 1;
      setSearchResults([]);
      setSearchLoading(false);
      setSearchOpen(false);
      setActiveSearchIndex(0);
      return;
    }

    const { backendQuery, minBytes } = parseSearchQuery(trimmed);
    const effectiveQuery = backendQuery || (minBytes !== null ? "/" : "");
    if (!effectiveQuery) {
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
      searchNodes(effectiveQuery, minBytes !== null ? 80 : 30)
        .then((items) => {
          if (searchSeqRef.current === seq) {
            const filtered =
              minBytes !== null
                ? items.filter((item) => item.allocated_bytes >= minBytes).slice(0, 30)
                : items;
            setSearchResults(filtered);
            setActiveSearchIndex(0);
            setSearchLoading(false);
          }
        })
        .catch(() => {
          if (searchSeqRef.current === seq) {
            setSearchResults([]);
            setActiveSearchIndex(0);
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

  async function navigateToNodeInternal(
    nodeId: number,
    options?: { depthOverride?: number; recordHistory?: boolean; selectKey?: string | null },
  ) {
    const depth = options?.depthOverride ?? maxDepth;
    const recordHistory = options?.recordHistory ?? true;
    setCrumbMenuOpen(false);
    setContextMenu(null);
    try {
      const next = await getView(nodeId, depth);
      setView(next);
      if (options?.selectKey) {
        const found = findNodeByKey(next.tree, options.selectKey);
        setSelectedNode(found ?? pickDefaultSelection(next));
      } else {
        setSelectedNode(pickDefaultSelection(next));
      }
      setActiveTab("map");

      if (recordHistory) {
        const { stack, index } = historyRef.current;
        if (stack[index] !== next.current_node_id) {
          const nextStack = [...stack.slice(0, index + 1), next.current_node_id].slice(-64);
          setHistoryStack(nextStack);
          setHistoryIndex(nextStack.length - 1);
        }
      }
    } catch (err) {
      showError(err);
    }
  }

  async function handleNavigateNode(nodeId: number, depthOverride?: number) {
    await navigateToNodeInternal(nodeId, { depthOverride, recordHistory: true });
  }

  async function handleGoBack() {
    const { stack, index } = historyRef.current;
    if (index <= 0) return;
    const nextIdx = index - 1;
    setHistoryIndex(nextIdx);
    await navigateToNodeInternal(stack[nextIdx], { recordHistory: false });
  }

  async function handleGoForward() {
    const { stack, index } = historyRef.current;
    if (index >= stack.length - 1) return;
    const nextIdx = index + 1;
    setHistoryIndex(nextIdx);
    await navigateToNodeInternal(stack[nextIdx], { recordHistory: false });
  }

  async function handleNavigateCulprit(culprit: DeepCulprit) {
    setCrumbMenuOpen(false);
    if (culprit.kind === "directory" && culprit.node_id !== null) {
      await handleNavigateNode(culprit.node_id);
      return;
    }
    await navigateToNodeInternal(culprit.parent_node_id, {
      recordHistory: true,
      selectKey: culprit.key,
    });
  }

  async function handleLocateInsight(item: InsightItem) {
    if (item.kind === "directory" && item.node_id !== null) {
      await handleNavigateNode(item.node_id);
      return;
    }
    await navigateToNodeInternal(item.parent_node_id, {
      recordHistory: true,
      selectKey: item.key,
    });
  }

  async function handleLocateDiffEntry(entry: DiffEntry) {
    if (entry.node_id !== null) {
      await handleNavigateNode(entry.node_id);
    } else {
      setActiveTab("map");
    }
  }

  async function handleLocateDiskRow(row: DiskRowItem) {
    if (row.kind === "directory" && row.node_id !== null) {
      await handleNavigateNode(row.node_id);
      return;
    }
    if (!view) return;
    const found = findNodeByKey(view.tree, row.key);
    if (found) {
      setSelectedNode(found);
    } else {
      setSelectedNode({
        key: row.key,
        node_id: row.node_id,
        name: row.name,
        path: row.path,
        kind: row.kind,
        allocated_bytes: row.allocated_bytes,
        file_count: row.file_count,
        dir_count: row.dir_count,
        mtime_secs: row.mtime_secs,
        complete: row.complete,
        aggregated: row.aggregated,
        purpose: row.purpose,
        summary_kind: row.summary_kind,
        children: [],
      });
    }
    setActiveTab("map");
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
      const { stack, index } = historyRef.current;
      if (stack[index] !== next.current_node_id) {
        const nextStack = [...stack.slice(0, index + 1), next.current_node_id].slice(-64);
        setHistoryStack(nextStack);
        setHistoryIndex(nextStack.length - 1);
      }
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
      setScanVersion((v) => v + 1);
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
      setScanVersion((v) => v + 1);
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
      setScanVersion((v) => v + 1);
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
    const trashedBytes = pendingTrash.allocatedBytes;
    const trashedPath = pendingTrash.path;
    try {
      const next = await trashPath(trashedPath, view.current_node_id, maxDepth);
      setView(next);
      setSelectedNode((prev) =>
        prev && prev.path !== trashedPath
          ? (findNodeByKey(next.tree, prev.key) ?? pickDefaultSelection(next))
          : pickDefaultSelection(next),
      );
      setCollectorItems((prev) => prev.filter((item) => item.path !== trashedPath));
      setPendingTrash(null);
      setScanVersion((v) => v + 1);
      showTrashClosure({
        message: messages.toast.trashedSingle(formatBytes(trashedBytes)),
      });
    } catch (err) {
      showError(err);
    } finally {
      setTrashing(false);
    }
  }

  async function handleConfirmBatchTrash(items: CollectorItem[]): Promise<boolean> {
    if (!view || items.length === 0) return false;
    setBatchTrashing(true);
    try {
      const res = await trashPathsBatch(
        items.map((i) => i.path),
        view.current_node_id,
        maxDepth,
      );
      setView(res.view);
      const succeededSet = new Set(res.succeeded);
      setSelectedNode((prev) =>
        prev && !succeededSet.has(prev.path)
          ? (findNodeByKey(res.view.tree, prev.key) ?? pickDefaultSelection(res.view))
          : pickDefaultSelection(res.view),
      );
      setCollectorItems((prev) => prev.filter((item) => !succeededSet.has(item.path)));
      setScanVersion((v) => v + 1);

      if (res.failed.length > 0) {
        const failDetail = res.failed
          .slice(0, 2)
          .map((f) => `${f.path.split("/").pop() || f.path}: ${f.error}`)
          .join("; ");
        showTrashClosure({
          message: `${messages.toast.trashedPartial(
            formatBytes(res.trashed_bytes),
            formatCount(res.succeeded.length, locale),
            formatCount(res.failed.length, locale),
          )}${failDetail ? ` (${failDetail})` : ""}`,
          isWarning: true,
        });
      } else {
        showTrashClosure({
          message: messages.toast.trashedBatch(
            formatBytes(res.trashed_bytes),
            formatCount(res.succeeded.length, locale),
            res.succeeded.length,
          ),
        });
      }
      return res.failed.length === 0;
    } catch (err) {
      showError(err);
      return false;
    } finally {
      setBatchTrashing(false);
    }
  }

  const focusGlobalSearch = useCallback(() => {
    setActiveTab("map");
    window.requestAnimationFrame(() => {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    });
  }, []);

  const handleDiffLoaded = useCallback((diff: SnapshotDiff | null) => {
    if (!diff) {
      setGrowthByNodeId(new Map());
      return;
    }
    setGrowthByNodeId(new Map(diff.growth_by_node_id));
  }, []);

  const handleHighlightDiffOnMap = useCallback((diff: SnapshotDiff) => {
    setGrowthByNodeId(new Map(diff.growth_by_node_id));
    setColorMode("growth");
    setActiveTab("map");
  }, []);

  const rootTitle = useMemo(() => {
    if (!view) return "Disk Map";
    const segs = view.root_path.split("/").filter(Boolean);
    return segs[segs.length - 1] || "/";
  }, [view]);

  const activeSelected = selectedNode ?? view?.tree ?? null;

  // Native macOS menu events
  const menuActionHandlerRef = useRef<(action: MenuAction) => void>(() => {});
  menuActionHandlerRef.current = (action: MenuAction) => {
    switch (action) {
      case "menu-open-folder":
        handlePickFolder();
        break;
      case "menu-export-html":
        handleExportHtml();
        break;
      case "menu-open-trash":
        openTrash().catch(showError);
        break;
      case "menu-refresh":
        handleRefreshIncremental();
        break;
      case "menu-refresh-full":
        handleRefreshFull();
        break;
      case "menu-search":
        focusGlobalSearch();
        break;
    }
  };

  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | undefined;
    subscribeMenuActions((action) => {
      if (!disposed) menuActionHandlerRef.current(action);
    })
      .then((unlisten) => {
        if (disposed) unlisten();
        else cleanup = unlisten;
      })
      .catch(() => {});

    return () => {
      disposed = true;
      cleanup?.();
    };
  }, []);

  // Global macOS keyboard shortcuts
  const keyDownHandlerRef = useRef<(e: KeyboardEvent) => void>(() => {});
  keyDownHandlerRef.current = (e: KeyboardEvent) => {
    if (pendingTrash) {
      if (e.key === "Escape") setPendingTrash(null);
      return;
    }
    if (document.querySelector('[role="dialog"]')) {
      return;
    }
    if (contextMenu) {
      if (e.key === "Escape") {
        e.preventDefault();
        setContextMenu(null);
      }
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

    const isMeta = e.metaKey || e.ctrlKey;
    const tag = (e.target as HTMLElement | null)?.tagName;
    const isEditing =
      tag === "INPUT" ||
      tag === "TEXTAREA" ||
      tag === "SELECT" ||
      Boolean((e.target as HTMLElement | null)?.isContentEditable);

    // Shortcuts that work even from non-input contexts; Cmd+K / Cmd+F focus search anywhere
    if (isMeta && !e.altKey && (e.key.toLowerCase() === "k" || e.key.toLowerCase() === "f")) {
      e.preventDefault();
      focusGlobalSearch();
      return;
    }

    if (isEditing) return;

    if (isMeta && !e.altKey && e.key.toLowerCase() === "r") {
      e.preventDefault();
      if (e.shiftKey) {
        handleRefreshFull();
      } else {
        handleRefreshIncremental();
      }
      return;
    }

    if (isMeta && !e.shiftKey && !e.altKey && e.key === "[") {
      e.preventDefault();
      handleGoBack();
      return;
    }

    if (isMeta && !e.shiftKey && !e.altKey && e.key === "]") {
      e.preventDefault();
      handleGoForward();
      return;
    }

    if (isMeta && e.shiftKey && !e.altKey && e.key.toLowerCase() === "c") {
      if (activeSelected && activeSelected.kind !== "summary") {
        e.preventDefault();
        copyPathToClipboard(activeSelected.path);
      }
      return;
    }

    if (isMeta && !e.shiftKey && !e.altKey && e.key === "Backspace") {
      if (
        view &&
        activeSelected &&
        activeSelected.kind !== "summary" &&
        activeSelected.path !== view.root_path
      ) {
        e.preventDefault();
        setPendingTrash({
          name: localizeNodeName(activeSelected, messages),
          path: activeSelected.path,
          allocatedBytes: activeSelected.allocated_bytes,
        });
      }
      return;
    }

    if (activeTab === "map" && activeSelected) {
      if (e.key === "Enter" && !isMeta && !e.altKey && !e.shiftKey) {
        if (
          view &&
          activeSelected.kind === "directory" &&
          activeSelected.node_id !== null &&
          activeSelected.node_id !== view.current_node_id
        ) {
          e.preventDefault();
          handleNavigateNode(activeSelected.node_id);
        }
        return;
      }

      if (e.key === " " && !isMeta && !e.altKey && !e.shiftKey) {
        if (activeSelected.kind !== "summary") {
          e.preventDefault();
          quickLook(activeSelected.path).catch(showError);
        }
        return;
      }
    }

    if ((e.key === "Backspace" || e.key === "Escape") && !isMeta && view && view.breadcrumbs.length > 1) {
      const parent = view.breadcrumbs[view.breadcrumbs.length - 2];
      handleNavigateNode(parent.id);
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => keyDownHandlerRef.current(e);
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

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

  const hasGrowthOverlay = growthByNodeId.size > 0;
  const canGoBack = historyIndex > 0;
  const canGoForward = historyIndex < historyStack.length - 1;

  function openContextMenuForNode(node: TreemapNodeView, x: number, y: number) {
    setSelectedNode(node);
    setContextMenu({
      target: {
        key: node.key,
        nodeId: node.node_id,
        name: node.name,
        displayName: localizeNodeName(node, messages),
        path: node.path,
        kind: node.kind,
        allocatedBytes: node.allocated_bytes,
        aggregated: node.aggregated,
        purpose: node.purpose ?? classifyPathPurpose(node.path),
      },
      x,
      y,
    });
  }

  function openContextMenuForRow(row: DiskRowItem, x: number, y: number) {
    setContextMenu({
      target: {
        key: row.key,
        nodeId: row.node_id,
        name: row.name,
        displayName: localizeNodeName(row, messages),
        path: row.path,
        kind: row.kind,
        allocatedBytes: row.allocated_bytes,
        aggregated: row.aggregated,
        purpose: row.purpose ?? classifyPathPurpose(row.path),
      },
      x,
      y,
    });
  }

  return (
    <div className={`app-shell${collectorItems.length > 0 ? " has-collector" : ""}`}>
      {dragHover && (
        <div className="drop-overlay" aria-live="polite">
          <div className="drop-overlay-card">{messages.toast.dropOverlay}</div>
        </div>
      )}

      <TopHeader
        rootName={rootTitle}
        rootPath={view?.root_path ?? messages.header.loadingRootPath}
        volumes={volumes}
        recentRoots={recentRoots}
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
        onSelectRoot={(path) => loadRoot(path, maxDepth, false)}
        onRefreshVolumes={refreshVolumes}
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

      {trashToast && (
        <div
          className={`info-toast trash-closure-toast${trashToast.isWarning ? " is-warning" : ""}`}
          role="status"
          aria-live="polite"
        >
          <span>{trashToast.message}</span>
          <div className="trash-toast-actions">
            <button
              type="button"
              className="btn-toast-action"
              onClick={() => openTrash().catch(showError)}
            >
              {messages.toast.openTrash}
            </button>
            <button
              type="button"
              className="btn-toast-close"
              onClick={() => setTrashToast(null)}
              aria-label={messages.toast.close}
            >
              ×
            </button>
          </div>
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
              className={`tab-btn ${activeTab === "insights" ? "active" : ""}`}
              onClick={() => setActiveTab("insights")}
            >
              {messages.tabs.insights}
            </button>
            <button
              type="button"
              className={`tab-btn ${activeTab === "growth" ? "active" : ""}`}
              onClick={() => setActiveTab("growth")}
            >
              {messages.tabs.growth}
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
                    <div className="nav-history-group">
                      <button
                        type="button"
                        className="btn-up"
                        disabled={!canGoBack}
                        title={messages.toolbar.goBack}
                        aria-label={messages.toolbar.goBack}
                        onClick={handleGoBack}
                      >
                        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                          <polyline points="15 18 9 12 15 6" />
                        </svg>
                      </button>
                      <button
                        type="button"
                        className="btn-up"
                        disabled={!canGoForward}
                        title={messages.toolbar.goForward}
                        aria-label={messages.toolbar.goForward}
                        onClick={handleGoForward}
                      >
                        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                          <polyline points="9 18 15 12 9 6" />
                        </svg>
                      </button>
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
                    </div>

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
                      ref={searchInputRef}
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
                          return;
                        }
                        if (!searchOpen || searchResults.length === 0) return;
                        if (e.key === "ArrowDown") {
                          e.preventDefault();
                          setActiveSearchIndex((idx) => (idx + 1) % searchResults.length);
                        } else if (e.key === "ArrowUp") {
                          e.preventDefault();
                          setActiveSearchIndex(
                            (idx) => (idx - 1 + searchResults.length) % searchResults.length,
                          );
                        } else if (e.key === "Enter") {
                          e.preventDefault();
                          const chosen = searchResults[activeSearchIndex] ?? searchResults[0];
                          if (chosen) {
                            handleSelectSearchResult(chosen);
                          }
                        }
                      }}
                    />

                    {searchOpen && (
                      <div
                        className="search-dropdown"
                        role="listbox"
                        aria-label={messages.toolbar.searchResultsAria}
                      >
                        <div className="search-dropdown-list">
                          {searchLoading ? (
                            <div className="search-dropdown-empty">
                              {messages.toolbar.searchLoading}
                            </div>
                          ) : searchResults.length === 0 ? (
                            <div className="search-dropdown-empty">
                              {messages.toolbar.searchEmpty}
                            </div>
                          ) : (
                            searchResults.map((item, idx) => {
                              const displayName = localizeNodeName(
                                { kind: item.kind, name: item.name, dir_count: 0 },
                                messages,
                              );
                              const relPath =
                                rootPrefix && item.path.startsWith(rootPrefix)
                                  ? item.path.slice(rootPrefix.length)
                                  : item.path;
                              const isActive = idx === activeSearchIndex;
                              return (
                                <button
                                  key={item.key}
                                  type="button"
                                  role="option"
                                  aria-selected={isActive}
                                  className={`search-result-item${isActive ? " is-active" : ""}`}
                                  title={item.path}
                                  onMouseEnter={() => setActiveSearchIndex(idx)}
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
                        <div className="search-dropdown-footer">
                          {messages.toolbar.searchFooter}
                        </div>
                      </div>
                    )}
                  </div>

                  <div className="map-controls">
                    <div
                      className="color-lens-control"
                      role="group"
                      aria-label={messages.toolbar.colorModeAria}
                    >
                      <button
                        type="button"
                        className={colorMode === "branch" ? "lens-active" : ""}
                        aria-pressed={colorMode === "branch"}
                        onClick={() => setColorMode("branch")}
                      >
                        {messages.toolbar.colorModeBranch}
                      </button>
                      <button
                        type="button"
                        className={colorMode === "purpose" ? "lens-active" : ""}
                        aria-pressed={colorMode === "purpose"}
                        onClick={() => setColorMode("purpose")}
                      >
                        {messages.toolbar.colorModePurpose}
                      </button>
                      <button
                        type="button"
                        className={colorMode === "age" ? "lens-active" : ""}
                        aria-pressed={colorMode === "age"}
                        onClick={() => setColorMode("age")}
                      >
                        {messages.toolbar.colorModeAge}
                      </button>
                      {hasGrowthOverlay && (
                        <button
                          type="button"
                          className={colorMode === "growth" ? "lens-active" : ""}
                          aria-pressed={colorMode === "growth"}
                          onClick={() => setColorMode("growth")}
                        >
                          {messages.toolbar.colorModeGrowth}
                        </button>
                      )}
                    </div>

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
                  colorMode={colorMode}
                  growthByNodeId={growthByNodeId}
                  scanning={scanning}
                  onSelect={(node) => setSelectedNode(node)}
                  onDrillDown={(node) => {
                    if (node.node_id !== null) {
                      handleNavigateNode(node.node_id);
                    }
                  }}
                  onContextMenuNode={openContextMenuForNode}
                />
              </div>

              {activeSelected && (
                <DetailSidebar
                  selected={activeSelected}
                  rootPath={view.root_path}
                  culprits={activeCulprits}
                  datalessFileCount={view.dataless_file_count ?? 0}
                  isQueued={queuedPaths.has(activeSelected.path)}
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
                  onOpenInTerminal={(p) => openInTerminal(p).catch(showError)}
                  onQuickLook={(p) => quickLook(p).catch(showError)}
                  onToggleQueue={(node) =>
                    toggleCollectorItem({
                      key: node.key,
                      path: node.path,
                      name: localizeNodeName(node, messages),
                      allocatedBytes: node.allocated_bytes,
                      kind: node.kind,
                      purpose: node.purpose ?? classifyPathPurpose(node.path),
                    })
                  }
                  onViewAllInDetails={() => setActiveTab("details")}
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
              fileCategories={view.file_categories}
              totalDirectRows={view.total_direct_rows}
              totalLargestFiles={view.total_largest_files}
              ledger={view.ledger}
              scannedBytes={view.volume.scanned_bytes}
              queuedPaths={queuedPaths}
              onDrillDown={(nodeId) => handleNavigateNode(nodeId)}
              onLocateRow={handleLocateDiskRow}
              onToggleQueue={(row) =>
                toggleCollectorItem({
                  key: row.key,
                  path: row.path,
                  name: localizeNodeName(row, messages),
                  allocatedBytes: row.allocated_bytes,
                  kind: row.kind,
                  purpose: row.purpose ?? classifyPathPurpose(row.path),
                })
              }
              onReveal={(p) => revealPath(p).catch(showError)}
              onRequestTrash={(row: DiskRowItem) =>
                setPendingTrash({
                  name: localizeNodeName(row, messages),
                  path: row.path,
                  allocatedBytes: row.allocated_bytes,
                })
              }
              onContextMenuRow={openContextMenuForRow}
            />
          )}

          {activeTab === "insights" && (
            <CleanupInsightsView
              refreshKey={scanVersion}
              queuedPaths={queuedPaths}
              onLocateItem={handleLocateInsight}
              onToggleQueue={(item) =>
                toggleCollectorItem({
                  key: item.key,
                  path: item.path,
                  name: item.name,
                  allocatedBytes: item.allocated_bytes,
                  kind: item.kind,
                  purpose: item.purpose,
                })
              }
              onOpenTrash={() => openTrash().catch(showError)}
              onError={showError}
            />
          )}

          {activeTab === "growth" && (
            <GrowthDiffView
              refreshKey={scanVersion}
              queuedPaths={queuedPaths}
              onDiffLoaded={handleDiffLoaded}
              onHighlightOnMap={handleHighlightDiffOnMap}
              onLocateEntry={handleLocateDiffEntry}
              onToggleQueue={(entry) =>
                toggleCollectorItem({
                  key: entry.key,
                  path: entry.path,
                  name: entry.name,
                  allocatedBytes: entry.current_bytes,
                  kind: "directory",
                  purpose: entry.purpose,
                })
              }
              onBaselinePinned={() => showInfo(messages.toast.baselinePinned)}
              onError={showError}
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

      {contextMenu && view && (
        <ContextMenu
          target={contextMenu.target}
          x={contextMenu.x}
          y={contextMenu.y}
          isRoot={contextMenu.target.path === view.root_path}
          isQueued={queuedPaths.has(contextMenu.target.path)}
          onClose={() => setContextMenu(null)}
          onDrillDown={(nodeId) => handleNavigateNode(nodeId)}
          onExpandDirectory={handleExpandDirectory}
          onQuickLook={(p) => quickLook(p).catch(showError)}
          onReveal={(p) => revealPath(p).catch(showError)}
          onOpenInTerminal={(p) => openInTerminal(p).catch(showError)}
          onCopyPath={copyPathToClipboard}
          onRefreshDir={handleRefreshDirectory}
          onToggleQueue={(target) =>
            toggleCollectorItem({
              key: target.key,
              path: target.path,
              name: target.displayName,
              allocatedBytes: target.allocatedBytes,
              kind: target.kind,
              purpose: target.purpose,
            })
          }
          onRequestTrash={(target) =>
            setPendingTrash({
              name: target.displayName,
              path: target.path,
              allocatedBytes: target.allocatedBytes,
            })
          }
          onViewAllInDetails={() => setActiveTab("details")}
        />
      )}

      <CollectorTray
        items={collectorItems}
        busy={batchTrashing}
        onRemoveItem={(path) =>
          setCollectorItems((prev) => prev.filter((item) => item.path !== path))
        }
        onClearAll={() => setCollectorItems([])}
        onConfirmBatchTrash={handleConfirmBatchTrash}
      />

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
