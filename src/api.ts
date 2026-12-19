import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import type {
  AccessError,
  BatchTrashResult,
  CleanupInsights,
  DeepCulprit,
  HistoryBaselineMeta,
  MenuAction,
  MountedVolume,
  ScanProgress,
  ScanStartedEvent,
  SearchResult,
  SnapshotDiff,
  TaggedScanEvent,
  TrashPreflight,
  ViewPayload,
} from "./types";

let demoModPromise: Promise<typeof import("./demo-data")> | null = null;

async function loadDemoModule() {
  return (demoModPromise ??= import("./demo-data"));
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function getDefaultRoot(): Promise<string> {
  if (!isTauriRuntime()) {
    return (await loadDemoModule()).DEMO_DEFAULT_ROOT;
  }
  return invoke<string>("default_root");
}

export async function openRoot(
  path: string,
  maxDepth: number,
  forceFull: boolean,
  includeCloud?: boolean,
  summarizeSmall?: boolean,
): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoOpenRoot(path, maxDepth, forceFull, includeCloud, summarizeSmall);
  }
  return invoke<ViewPayload>("open_root", {
    path,
    maxDepth,
    forceFull,
    includeCloud,
    summarizeSmall,
  });
}

export async function refreshIncremental(
  currentNodeId: number,
  maxDepth: number,
  includeCloud?: boolean,
  summarizeSmall?: boolean,
): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoRefreshIncremental(currentNodeId, maxDepth, includeCloud, summarizeSmall);
  }
  return invoke<ViewPayload>("refresh_incremental", {
    currentNodeId,
    maxDepth,
    includeCloud,
    summarizeSmall,
  });
}

export async function refreshFull(
  currentNodeId: number,
  maxDepth: number,
  includeCloud?: boolean,
  summarizeSmall?: boolean,
): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoRefreshFull(currentNodeId, maxDepth, includeCloud, summarizeSmall);
  }
  return invoke<ViewPayload>("refresh_full", {
    currentNodeId,
    maxDepth,
    includeCloud,
    summarizeSmall,
  });
}

export async function expandDirectory(
  nodeId: number,
  maxDepth: number,
  currentNodeId: number,
): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoExpandDirectory(nodeId, maxDepth, currentNodeId);
  }
  return invoke<ViewPayload>("expand_directory", {
    nodeId,
    maxDepth,
    currentNodeId,
  });
}

export async function refreshDirectory(
  path: string,
  currentNodeId: number,
  maxDepth: number,
): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoRefreshDirectory(path, currentNodeId, maxDepth);
  }
  return invoke<ViewPayload>("refresh_directory", {
    path,
    currentNodeId,
    maxDepth,
  });
}

export async function getView(nodeId: number, maxDepth: number): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoGetView(nodeId, maxDepth);
  }
  return invoke<ViewPayload>("get_view", { nodeId, maxDepth });
}

export async function getAccessErrors(): Promise<AccessError[]> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoGetAccessErrors();
  }
  return invoke<AccessError[]>("get_access_errors");
}

export async function getNodeCulprits(nodeId: number): Promise<DeepCulprit[]> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoGetNodeCulprits(nodeId);
  }
  return invoke<DeepCulprit[]>("get_node_culprits", { nodeId });
}

export async function searchNodes(query: string, limit?: number): Promise<SearchResult[]> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoSearchNodes(query, limit);
  }
  return invoke<SearchResult[]>("search_nodes", { query, limit });
}

export async function cancelScan(): Promise<boolean> {
  if (!isTauriRuntime()) {
    return false;
  }
  return invoke<boolean>("cancel_scan");
}

export async function revealPath(path: string): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("reveal_path", { path });
}

export async function inspectTrashTarget(path: string): Promise<TrashPreflight> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoInspectTrashTarget(path);
  }
  return invoke<TrashPreflight>("inspect_trash_target", { path });
}

export async function trashPath(
  { path, identity }: TrashPreflight,
  currentNodeId: number,
  maxDepth: number,
): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoTrashPath(path, currentNodeId, maxDepth);
  }
  return invoke<ViewPayload>("trash_path", { path, identity, currentNodeId, maxDepth });
}

export async function listVolumes(): Promise<MountedVolume[]> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoListVolumes();
  }
  return invoke<MountedVolume[]>("list_volumes");
}

export async function getCleanupInsights(): Promise<CleanupInsights> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoGetCleanupInsights();
  }
  return invoke<CleanupInsights>("get_cleanup_insights");
}

export async function listHistoryBaselines(): Promise<HistoryBaselineMeta[]> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoListHistoryBaselines();
  }
  return invoke<HistoryBaselineMeta[]>("list_history_baselines");
}

export async function pinHistoryBaseline(label: string | null): Promise<HistoryBaselineMeta> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoPinHistoryBaseline(label);
  }
  return invoke<HistoryBaselineMeta>("pin_history_baseline", { label });
}

export async function getSnapshotDiff(baselineId: string): Promise<SnapshotDiff> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoGetSnapshotDiff(baselineId);
  }
  return invoke<SnapshotDiff>("get_snapshot_diff", { baselineId });
}

export async function inspectTrashBatch(paths: string[]): Promise<TrashPreflight[]> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoInspectTrashBatch(paths);
  }
  return invoke<TrashPreflight[]>("inspect_trash_batch", { paths });
}

export async function trashPathsBatch(
  reviewed: TrashPreflight[],
  currentNodeId: number,
  maxDepth: number,
): Promise<BatchTrashResult> {
  const paths = reviewed.map((item) => item.path);
  const identities = Object.fromEntries(reviewed.map((item) => [item.path, item.identity]));
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoTrashPathsBatch(paths, currentNodeId, maxDepth);
  }
  return invoke<BatchTrashResult>("trash_paths_batch", { paths, identities, currentNodeId, maxDepth });
}

export async function openInTerminal(path: string): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("open_in_terminal", { path });
}

export async function quickLook(path: string): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("quick_look", { path });
}

export async function openTrash(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("open_trash");
}

export async function getTrashBytes(): Promise<number> {
  if (!isTauriRuntime()) {
    const demo = await loadDemoModule();
    return demo.demoGetTrashBytes();
  }
  return invoke<number>("get_trash_bytes");
}

export async function subscribeMenuActions(
  onAction: (action: MenuAction) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const unlisten = await listen<MenuAction>("disk-map://menu-action", (event) => {
    if (typeof event.payload === "string") {
      onAction(event.payload);
    }
  });
  return () => {
    unlisten();
  };
}

export async function subscribeDragDrop(handlers: {
  onHover?: (active: boolean) => void;
  onDrop: (paths: string[]) => void;
}): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const win = getCurrentWindow();
  const unlisten = await win.onDragDropEvent((event) => {
    const payload = event.payload;
    if (payload.type === "enter" || payload.type === "over") {
      handlers.onHover?.(true);
    } else if (payload.type === "drop") {
      handlers.onHover?.(false);
      if (Array.isArray(payload.paths) && payload.paths.length > 0) {
        handlers.onDrop(payload.paths);
      }
    } else {
      handlers.onHover?.(false);
    }
  });
  return () => {
    unlisten();
  };
}

export async function exportOfflineHtml(
  currentNodeId: number,
  maxDepth: number,
  locale: string,
  defaultName: string,
): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  const safeName =
    defaultName
      .trim()
      .replace(/[^a-zA-Z0-9._-]+/g, "-")
      .replace(/^-+|-+$/g, "") || "snapshot";
  const outputPath = await saveDialog({
    defaultPath: `disk-map-${safeName}.html`,
    filters: [{ name: "HTML", extensions: ["html"] }],
  });
  if (!outputPath) {
    return null;
  }
  return invoke<string>("export_offline_html", {
    currentNodeId,
    maxDepth,
    locale,
    outputPath,
  });
}

export async function openFdaSettings(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("open_fda_settings");
}

export async function pickDirectory(defaultPath?: string, title?: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await openDialog({
    directory: true,
    multiple: false,
    defaultPath,
    title: title ?? "Choose folder to scan",
  });
  return typeof selected === "string" ? selected : null;
}

function unpackTaggedEvent<T>(
  raw: TaggedScanEvent<T> | T,
): { scanId: number | null; payload: T } {
  if (
    raw !== null &&
    typeof raw === "object" &&
    "scan_id" in raw &&
    typeof (raw as TaggedScanEvent<T>).scan_id === "number" &&
    "payload" in raw
  ) {
    const tagged = raw as TaggedScanEvent<T>;
    return { scanId: tagged.scan_id, payload: tagged.payload };
  }
  return { scanId: null, payload: raw as T };
}

export async function subscribeScanEvents(handlers: {
  onCachedView?: (view: ViewPayload) => void;
  onLiveView?: (view: ViewPayload) => void;
  onProgress?: (progress: ScanProgress) => void;
}): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const unlisteners: UnlistenFn[] = [];
  let maxScanId = 0;

  const acceptScanId = (scanId: number | null): boolean => {
    if (scanId === null) return true;
    if (scanId < maxScanId) return false;
    if (scanId > maxScanId) {
      maxScanId = scanId;
    }
    return true;
  };

  unlisteners.push(
    await listen<ScanStartedEvent>("disk-map://scan-started", (e) => {
      const scanId = e.payload?.scan_id;
      if (typeof scanId === "number" && scanId > maxScanId) {
        maxScanId = scanId;
      }
    }),
  );

  if (handlers.onCachedView) {
    unlisteners.push(
      await listen<TaggedScanEvent<ViewPayload> | ViewPayload>("disk-map://cached-view", (e) => {
        const { scanId, payload } = unpackTaggedEvent(e.payload);
        if (acceptScanId(scanId)) {
          handlers.onCachedView?.(payload);
        }
      }),
    );
  }
  if (handlers.onLiveView) {
    unlisteners.push(
      await listen<TaggedScanEvent<ViewPayload> | ViewPayload>("disk-map://live-view", (e) => {
        const { scanId, payload } = unpackTaggedEvent(e.payload);
        if (acceptScanId(scanId)) {
          handlers.onLiveView?.(payload);
        }
      }),
    );
  }
  if (handlers.onProgress) {
    unlisteners.push(
      await listen<TaggedScanEvent<ScanProgress> | ScanProgress>("disk-map://scan-progress", (e) => {
        const { scanId, payload } = unpackTaggedEvent(e.payload);
        if (acceptScanId(scanId)) {
          handlers.onProgress?.(payload);
        }
      }),
    );
  }
  return () => {
    unlisteners.forEach((fn) => fn());
  };
}
