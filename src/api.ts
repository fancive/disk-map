import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import type {
  AccessError,
  BatchTrashResult,
  BreadcrumbItem,
  CleanupInsights,
  DeepCulprit,
  ExcludedEntry,
  HistoryBaselineMeta,
  MenuAction,
  MountedVolume,
  PhysicalLedger,
  ScanProgress,
  ScanStartedEvent,
  SearchResult,
  SnapshotDiff,
  TaggedScanEvent,
  TrashPreflight,
  TreemapNodeView,
  ViewPayload,
} from "./types";
import { classifyPathPurpose } from "./utils/purpose";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function getDefaultRoot(): Promise<string> {
  if (!isTauriRuntime()) {
    return "/System/Volumes/Data/Users/dev/projects";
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
    applyDemoOptions(includeCloud, summarizeSmall);
    return buildBrowserDemoPayload(0, maxDepth, forceFull ? "full" : "incremental");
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
    applyDemoOptions(includeCloud, summarizeSmall);
    return buildBrowserDemoPayload(currentNodeId, maxDepth, "incremental");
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
    applyDemoOptions(includeCloud, summarizeSmall);
    return buildBrowserDemoPayload(currentNodeId, maxDepth, "full");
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
    demoExpandedNodeIds.add(nodeId);
    return buildBrowserDemoPayload(currentNodeId, maxDepth, "incremental");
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
    return buildBrowserDemoPayload(currentNodeId, maxDepth, "subtree_refresh");
  }
  return invoke<ViewPayload>("refresh_directory", {
    path,
    currentNodeId,
    maxDepth,
  });
}

export async function getView(nodeId: number, maxDepth: number): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    return buildBrowserDemoPayload(nodeId, maxDepth, "incremental");
  }
  return invoke<ViewPayload>("get_view", { nodeId, maxDepth });
}

export async function getAccessErrors(): Promise<AccessError[]> {
  if (!isTauriRuntime()) {
    return DEMO_ERRORS;
  }
  return invoke<AccessError[]>("get_access_errors");
}

export async function getNodeCulprits(nodeId: number): Promise<DeepCulprit[]> {
  if (!isTauriRuntime()) {
    return buildDemoCulprits(nodeId);
  }
  return invoke<DeepCulprit[]>("get_node_culprits", { nodeId });
}

export async function searchNodes(query: string, limit?: number): Promise<SearchResult[]> {
  if (!isTauriRuntime()) {
    return searchDemoNodes(query, limit);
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
    return buildDemoTrashPreflight(path);
  }
  return invoke<TrashPreflight>("inspect_trash_target", { path });
}

export async function trashPath(
  path: string,
  currentNodeId: number,
  maxDepth: number,
): Promise<ViewPayload> {
  if (!isTauriRuntime()) {
    const target = findDemoNodeByPath(DEMO_TREE, path);
    if (target) {
      demoTrashBytes += target.allocated_bytes;
    }
    return buildBrowserDemoPayload(currentNodeId, maxDepth, "subtree_refresh");
  }
  return invoke<ViewPayload>("trash_path", { path, currentNodeId, maxDepth });
}

export async function listVolumes(): Promise<MountedVolume[]> {
  if (!isTauriRuntime()) {
    return DEMO_VOLUMES;
  }
  return invoke<MountedVolume[]>("list_volumes");
}

export async function getCleanupInsights(): Promise<CleanupInsights> {
  if (!isTauriRuntime()) {
    return buildDemoCleanupInsights();
  }
  return invoke<CleanupInsights>("get_cleanup_insights");
}

export async function listHistoryBaselines(): Promise<HistoryBaselineMeta[]> {
  if (!isTauriRuntime()) {
    return [...demoBaselines];
  }
  return invoke<HistoryBaselineMeta[]>("list_history_baselines");
}

export async function pinHistoryBaseline(label: string | null): Promise<HistoryBaselineMeta> {
  if (!isTauriRuntime()) {
    const meta: HistoryBaselineMeta = {
      id: `demo-pin-${Date.now()}`,
      root_path: DEMO_TREE.path,
      captured_at_unix: Math.floor(Date.now() / 1000),
      total_bytes: DEMO_TREE.allocated_bytes,
      dir_count: DEMO_TREE.dir_count,
      pinned: true,
      label: label && label.trim().length > 0 ? label.trim() : null,
    };
    demoBaselines = [meta, ...demoBaselines];
    return meta;
  }
  return invoke<HistoryBaselineMeta>("pin_history_baseline", { label });
}

export async function getSnapshotDiff(baselineId: string): Promise<SnapshotDiff> {
  if (!isTauriRuntime()) {
    return buildDemoSnapshotDiff(baselineId);
  }
  return invoke<SnapshotDiff>("get_snapshot_diff", { baselineId });
}

export async function inspectTrashBatch(paths: string[]): Promise<TrashPreflight[]> {
  if (!isTauriRuntime()) {
    return paths.map((p) => buildDemoTrashPreflight(p));
  }
  return invoke<TrashPreflight[]>("inspect_trash_batch", { paths });
}

export async function trashPathsBatch(
  paths: string[],
  currentNodeId: number,
  maxDepth: number,
): Promise<BatchTrashResult> {
  if (!isTauriRuntime()) {
    let trashed = 0;
    for (const p of paths) {
      const target = findDemoNodeByPath(DEMO_TREE, p);
      trashed += target?.allocated_bytes ?? Math.round(128 * MB);
    }
    demoTrashBytes += trashed;
    return {
      view: buildBrowserDemoPayload(currentNodeId, maxDepth, "subtree_refresh"),
      succeeded: [...paths],
      failed: [],
      trashed_bytes: trashed,
      trash_total_bytes: demoTrashBytes,
    };
  }
  return invoke<BatchTrashResult>("trash_paths_batch", { paths, currentNodeId, maxDepth });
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
    return demoTrashBytes;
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

// ---------------------------------------------------------------------------
// Realistic browser-only preview dataset (never used inside Tauri runtime)
// ---------------------------------------------------------------------------

const GB = 1_000_000_000;
const MB = 1_000_000;

let demoIncludeCloud = false;
let demoSummarizeSmall = true;
let demoTrashBytes = Math.round(6.42 * GB);
const demoExpandedNodeIds = new Set<number>();

const DEMO_VOLUMES: MountedVolume[] = [
  {
    mount_point: "/System/Volumes/Data",
    name: "Macintosh HD — Data",
    device: "/dev/disk3s5",
    fs_type: "apfs",
    total_bytes: Math.round(500.28 * GB),
    available_bytes: Math.round(22.55 * GB),
    is_internal: true,
    is_data_volume: true,
  },
];

let demoBaselines: HistoryBaselineMeta[] = [
  {
    id: "demo-baseline-7d",
    root_path: "/System/Volumes/Data/Users/dev/projects",
    captured_at_unix: Math.floor(Date.now() / 1000) - 7 * 86400,
    total_bytes: Math.round(54.2 * GB),
    dir_count: 18_120,
    pinned: true,
    label: "Before Unity iOS release",
  },
  {
    id: "demo-baseline-1d",
    root_path: "/System/Volumes/Data/Users/dev/projects",
    captured_at_unix: Math.floor(Date.now() / 1000) - 86400,
    total_bytes: Math.round(58.8 * GB),
    dir_count: 19_050,
    pinned: false,
    label: null,
  },
];

function applyDemoOptions(includeCloud?: boolean, summarizeSmall?: boolean) {
  if (typeof includeCloud === "boolean") {
    demoIncludeCloud = includeCloud;
  }
  if (typeof summarizeSmall === "boolean") {
    if (summarizeSmall !== demoSummarizeSmall) {
      demoExpandedNodeIds.clear();
    }
    demoSummarizeSmall = summarizeSmall;
  }
}

const DEMO_EXCLUDED_PATHS: ExcludedEntry[] = [
  {
    path: "/System/Volumes/Data/Users/dev/Desktop",
    reason: "cloud_sync",
  },
  {
    path: "/System/Volumes/Data/Users/dev/Documents",
    reason: "cloud_sync",
  },
  {
    path: "/System/Volumes/Data/Users/dev/Library/Mobile Documents",
    reason: "cloud_sync",
  },
  {
    path: "/System/Volumes/Data/Users/dev/Library/CloudStorage",
    reason: "cloud_sync",
  },
  {
    path: "/System/Volumes/Data/Users/dev/Library/Caches/com.fancive.disk-map",
    reason: "self_cache",
  },
];

const DEMO_LEDGER: PhysicalLedger = {
  physical_device: "disk0",
  physical_bytes: Math.round(500.28 * GB),
  layout_remainder_bytes: Math.round(5.9 * GB),
  data_volume_device: "disk3s5",
  data_volume_used_bytes: Math.round(420.01 * GB),
  same_data_volume: true,
  containers: [
    {
      device: "disk3",
      capacity_bytes: Math.round(494.38 * GB),
      free_bytes: Math.round(22.55 * GB),
      metadata_remainder_bytes: Math.round(14.74 * GB),
      volumes: [
        {
          device: "disk3s5",
          name: "Data",
          used_bytes: Math.round(420.01 * GB),
        },
        {
          device: "disk3s6",
          name: "VM",
          used_bytes: Math.round(16.11 * GB),
        },
        {
          device: "disk3s1s1",
          name: "Macintosh HD",
          used_bytes: Math.round(11.24 * GB),
        },
        {
          device: "disk3s2",
          name: "Preboot",
          used_bytes: Math.round(7.49 * GB),
        },
        {
          device: "disk3s3",
          name: "Recovery",
          used_bytes: Math.round(2.24 * GB),
        },
      ],
    },
  ],
  local_snapshots: [
    {
      name: "com.apple.TimeMachine.2026-12-08-180412.local",
      xid: 9482104,
      date: "2026-12-08 18:04:12",
      purgeable: true,
    },
    {
      name: "com.apple.os.update-4E2A91B0C7",
      xid: 9461002,
      date: "2026-12-05 09:15:00",
      purgeable: false,
    },
  ],
};

const DEMO_ERRORS: AccessError[] = [
  {
    path: "/System/Volumes/Data/Users/dev/Library/Mail/V10",
    reason: "permission_denied",
    detail: "Operation not permitted (os error 1)",
  },
  {
    path: "/System/Volumes/Data/Users/dev/Library/Messages/Attachments",
    reason: "permission_denied",
    detail: "Operation not permitted (os error 1)",
  },
  {
    path: "/System/Volumes/Data/private/var/db/Spotlight-V100",
    reason: "permission_denied",
    detail: "Permission denied (os error 13)",
  },
];

const DEMO_TREE: TreemapNodeView = {
  key: "dir:0",
  node_id: 0,
  name: "projects",
  path: "/System/Volumes/Data/Users/dev/projects",
  kind: "directory",
  allocated_bytes: 61 * GB,
  file_count: 184_230,
  dir_count: 19_412,
  mtime_secs: 1796690000,
  complete: true,
  children: [
    {
      key: "dir:1",
      node_id: 1,
      name: "Galaxy-on-Fire-2-Unity-Remake-2026",
      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026",
      kind: "directory",
      allocated_bytes: Math.round(33.82 * GB),
      file_count: 68_420,
      dir_count: 5_210,
      mtime_secs: 1796688200,
      complete: true,
      children: [
        {
          key: "dir:2",
          node_id: 2,
          name: "Build",
          path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build",
          kind: "directory",
          allocated_bytes: 15 * GB,
          file_count: 12_340,
          dir_count: 840,
          mtime_secs: 1796685000,
          complete: true,
          children: [
            {
              key: "dir:3",
              node_id: 3,
              name: "IPA",
              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA",
              kind: "directory",
              allocated_bytes: Math.round(6.73 * GB),
              file_count: 32,
              dir_count: 4,
              mtime_secs: 1796685000,
              complete: true,
              children: [
                {
                  key: "dir:30",
                  node_id: 30,
                  name: "Release-2026.04",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA/Release-2026.04",
                  kind: "directory",
                  allocated_bytes: Math.round(4.82 * GB),
                  file_count: 18,
                  dir_count: 2,
                  mtime_secs: 1796685000,
                  complete: true,
                  children: [
                    {
                      key: "file:30:GalaxyOnFire2.ipa",
                      node_id: null,
                      name: "GalaxyOnFire2.ipa",
                      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA/Release-2026.04/GalaxyOnFire2.ipa",
                      kind: "file",
                      allocated_bytes: Math.round(4.65 * GB),
                      file_count: 1,
                      dir_count: 0,
                      mtime_secs: 1796685000,
                      complete: true,
                      children: [],
                    },
                  ],
                },
                {
                  key: "dir:31",
                  node_id: 31,
                  name: "AdHoc-Staging",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA/AdHoc-Staging",
                  kind: "directory",
                  allocated_bytes: Math.round(1.91 * GB),
                  file_count: 14,
                  dir_count: 1,
                  mtime_secs: 1796678000,
                  complete: true,
                  children: [
                    {
                      key: "file:31:GalaxyOnFire2-AdHoc.ipa",
                      node_id: null,
                      name: "GalaxyOnFire2-AdHoc.ipa",
                      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA/AdHoc-Staging/GalaxyOnFire2-AdHoc.ipa",
                      kind: "file",
                      allocated_bytes: Math.round(1.84 * GB),
                      file_count: 1,
                      dir_count: 0,
                      mtime_secs: 1796678000,
                      complete: true,
                      children: [],
                    },
                  ],
                },
              ],
            },
            {
              key: "dir:4",
              node_id: 4,
              name: "iOS",
              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS",
              kind: "directory",
              allocated_bytes: Math.round(5.45 * GB),
              file_count: 4_812,
              dir_count: 412,
              mtime_secs: 1796682000,
              complete: true,
              children: [
                {
                  key: "dir:40",
                  node_id: 40,
                  name: "Frameworks",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/Frameworks",
                  kind: "directory",
                  allocated_bytes: Math.round(3.62 * GB),
                  file_count: 1_940,
                  dir_count: 180,
                  mtime_secs: 1796682000,
                  complete: true,
                  children: [
                    {
                      key: "dir:41",
                      node_id: 41,
                      name: "UnityFramework.framework",
                      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/Frameworks/UnityFramework.framework",
                      kind: "directory",
                      allocated_bytes: Math.round(2.78 * GB),
                      file_count: 1_120,
                      dir_count: 96,
                      mtime_secs: 1796682000,
                      complete: true,
                      children: [
                        {
                          key: "dir:42",
                          node_id: 42,
                          name: "Versions",
                          path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/Frameworks/UnityFramework.framework/Versions",
                          kind: "directory",
                          allocated_bytes: Math.round(2.74 * GB),
                          file_count: 1_090,
                          dir_count: 90,
                          mtime_secs: 1796682000,
                          complete: true,
                          children: [
                            {
                              key: "dir:43",
                              node_id: 43,
                              name: "A",
                              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/Frameworks/UnityFramework.framework/Versions/A",
                              kind: "directory",
                              allocated_bytes: Math.round(2.74 * GB),
                              file_count: 1_088,
                              dir_count: 88,
                              mtime_secs: 1796682000,
                              complete: true,
                              children: [
                                {
                                  key: "file:43:UnityFramework",
                                  node_id: null,
                                  name: "UnityFramework",
                                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/Frameworks/UnityFramework.framework/Versions/A/UnityFramework",
                                  kind: "file",
                                  allocated_bytes: Math.round(2.18 * GB),
                                  file_count: 1,
                                  dir_count: 0,
                                  mtime_secs: 1796682000,
                                  complete: true,
                                  children: [],
                                },
                                {
                                  key: "dir:49",
                                  node_id: 49,
                                  name: "Resources",
                                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/Frameworks/UnityFramework.framework/Versions/A/Resources",
                                  kind: "directory",
                                  allocated_bytes: Math.round(560 * MB),
                                  file_count: 1_087,
                                  dir_count: 87,
                                  mtime_secs: 1796681000,
                                  complete: true,
                                  children: [],
                                },
                              ],
                            },
                          ],
                        },
                      ],
                    },
                    {
                      key: "file:40:MetalShaders.metallib",
                      node_id: null,
                      name: "MetalShaders.metallib",
                      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/Frameworks/MetalShaders.metallib",
                      kind: "file",
                      allocated_bytes: Math.round(840 * MB),
                      file_count: 1,
                      dir_count: 0,
                      mtime_secs: 1796681500,
                      complete: true,
                      children: [],
                    },
                  ],
                },
                {
                  key: "dir:44",
                  node_id: 44,
                  name: "DerivedData",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData",
                  kind: "directory",
                  allocated_bytes: Math.round(1.83 * GB),
                  file_count: 2_872,
                  dir_count: 232,
                  mtime_secs: 1796681200,
                  complete: true,
                  children: [
                    {
                      key: "dir:45",
                      node_id: 45,
                      name: "Build",
                      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData/Build",
                      kind: "directory",
                      allocated_bytes: Math.round(1.41 * GB),
                      file_count: 2_140,
                      dir_count: 184,
                      mtime_secs: 1796681200,
                      complete: true,
                      children: [
                        {
                          key: "dir:46",
                          node_id: 46,
                          name: "Intermediates.noindex",
                          path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData/Build/Intermediates.noindex",
                          kind: "directory",
                          allocated_bytes: Math.round(1.38 * GB),
                          file_count: 2_090,
                          dir_count: 176,
                          mtime_secs: 1796681200,
                          complete: true,
                          children: [
                            {
                              key: "dir:47",
                              node_id: 47,
                              name: "ArchiveIntermediates",
                              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData/Build/Intermediates.noindex/ArchiveIntermediates",
                              kind: "directory",
                              allocated_bytes: Math.round(1.12 * GB),
                              file_count: 1_540,
                              dir_count: 120,
                              mtime_secs: 1796681200,
                              complete: true,
                              children: [
                                {
                                  key: "file:47:libil2cpp.a",
                                  node_id: null,
                                  name: "libil2cpp.a",
                                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData/Build/Intermediates.noindex/ArchiveIntermediates/libil2cpp.a",
                                  kind: "file",
                                  allocated_bytes: Math.round(920 * MB),
                                  file_count: 1,
                                  dir_count: 0,
                                  mtime_secs: 1796681200,
                                  complete: true,
                                  children: [],
                                },
                              ],
                            },
                          ],
                        },
                      ],
                    },
                    {
                      key: "dir:48",
                      node_id: 48,
                      name: "Logs",
                      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData/Logs",
                      kind: "directory",
                      allocated_bytes: Math.round(420 * MB),
                      file_count: 732,
                      dir_count: 48,
                      mtime_secs: 1796680500,
                      complete: true,
                      children: [],
                    },
                  ],
                },
              ],
            },
            {
              key: "dir:5",
              node_id: 5,
              name: "Previous-Metal-Backup",
              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/Previous-Metal-Backup",
              kind: "directory",
              allocated_bytes: Math.round(2.82 * GB),
              file_count: 1_900,
              dir_count: 160,
              mtime_secs: 1796512000,
              complete: true,
              children: [],
            },
          ],
        },
        {
          key: "dir:6",
          node_id: 6,
          name: "Library",
          path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library",
          kind: "directory",
          allocated_bytes: Math.round(15.45 * GB),
          file_count: 45_200,
          dir_count: 3_800,
          mtime_secs: 1796687000,
          complete: true,
          children: [
            {
              key: "dir:7",
              node_id: 7,
              name: "Bee",
              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee",
              kind: "directory",
              allocated_bytes: Math.round(8.9 * GB),
              file_count: 19_400,
              dir_count: 1_200,
              mtime_secs: 1796687000,
              complete: true,
              children: [
                {
                  key: "dir:70",
                  node_id: 70,
                  name: "artifacts",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee/artifacts",
                  kind: "directory",
                  allocated_bytes: Math.round(8.1 * GB),
                  file_count: 17_200,
                  dir_count: 980,
                  mtime_secs: 1796687000,
                  complete: true,
                  children: [
                    {
                      key: "dir:71",
                      node_id: 71,
                      name: "iOS",
                      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee/artifacts/iOS",
                      kind: "directory",
                      allocated_bytes: Math.round(6.4 * GB),
                      file_count: 12_800,
                      dir_count: 720,
                      mtime_secs: 1796687000,
                      complete: true,
                      children: [
                        {
                          key: "dir:72",
                          node_id: 72,
                          name: "il2cpp_cache",
                          path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee/artifacts/iOS/il2cpp_cache",
                          kind: "directory",
                          allocated_bytes: Math.round(4.95 * GB),
                          file_count: 8_420,
                          dir_count: 410,
                          mtime_secs: 1796687000,
                          complete: true,
                          children: [
                            {
                              key: "file:72:GameAssembly.o",
                              node_id: null,
                              name: "GameAssembly.o",
                              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee/artifacts/iOS/il2cpp_cache/GameAssembly.o",
                              kind: "file",
                              allocated_bytes: Math.round(2.84 * GB),
                              file_count: 1,
                              dir_count: 0,
                              mtime_secs: 1796687000,
                              complete: true,
                              children: [],
                            },
                          ],
                        },
                      ],
                    },
                  ],
                },
              ],
            },
            {
              key: "dir:8",
              node_id: 8,
              name: "Artifacts",
              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Artifacts",
              kind: "directory",
              allocated_bytes: Math.round(6.55 * GB),
              file_count: 25_800,
              dir_count: 2_600,
              mtime_secs: 1796686500,
              complete: true,
              children: [
                {
                  key: "dir:80",
                  node_id: 80,
                  name: "ShaderCache",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Artifacts/ShaderCache",
                  kind: "directory",
                  allocated_bytes: Math.round(4.12 * GB),
                  file_count: 16_200,
                  dir_count: 1_400,
                  mtime_secs: 1796686500,
                  complete: true,
                  children: [],
                },
                {
                  key: "dir:81",
                  node_id: 81,
                  name: "AssetDatabase",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Artifacts/AssetDatabase",
                  kind: "directory",
                  allocated_bytes: Math.round(2.43 * GB),
                  file_count: 9_600,
                  dir_count: 1_200,
                  mtime_secs: 1796686200,
                  complete: true,
                  children: [],
                },
              ],
            },
          ],
        },
        {
          key: "dir:9",
          node_id: 9,
          name: ".git",
          path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/.git",
          kind: "directory",
          allocated_bytes: Math.round(3.37 * GB),
          file_count: 1_420,
          dir_count: 210,
          mtime_secs: 1796688200,
          complete: true,
          aggregated: true,
          children: [
            {
              key: "dir:90",
              node_id: 90,
              name: "objects",
              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/.git/objects",
              kind: "directory",
              allocated_bytes: Math.round(3.18 * GB),
              file_count: 1_240,
              dir_count: 196,
              mtime_secs: 1796688200,
              complete: true,
              children: [
                {
                  key: "file:90:pack-8f2c.pack",
                  node_id: null,
                  name: "pack-8f2c.pack",
                  path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/.git/objects/pack/pack-8f2c.pack",
                  kind: "file",
                  allocated_bytes: Math.round(2.74 * GB),
                  file_count: 1,
                  dir_count: 0,
                  mtime_secs: 1796688200,
                  complete: true,
                  children: [],
                },
              ],
            },
            {
              key: "dir:91",
              node_id: 91,
              name: "logs",
              path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/.git/logs",
              kind: "directory",
              allocated_bytes: Math.round(190 * MB),
              file_count: 180,
              dir_count: 14,
              mtime_secs: 1796687500,
              complete: true,
              children: [],
            },
          ],
        },
      ],
    },
    {
      key: "dir:10",
      node_id: 10,
      name: "Unity-installers / 7000.0.0a23",
      folded_segments: ["Unity-installers", "7000.0.0a23"],
      path: "/System/Volumes/Data/Users/dev/projects/Unity-installers/7000.0.0a23",
      kind: "directory",
      allocated_bytes: Math.round(4.87 * GB),
      file_count: 18,
      dir_count: 2,
      mtime_secs: 1796420000,
      complete: true,
      children: [
        {
          key: "file:10:Unity-7000.0.0a23.pkg",
          node_id: null,
          name: "Unity-7000.0.0a23.pkg",
          path: "/System/Volumes/Data/Users/dev/projects/Unity-installers/7000.0.0a23/Unity-7000.0.0a23.pkg",
          kind: "file",
          allocated_bytes: Math.round(4.11 * GB),
          file_count: 1,
          dir_count: 0,
          mtime_secs: 1796420000,
          complete: true,
          children: [],
        },
        {
          key: "file:10:iOS-Build-Support.pkg",
          node_id: null,
          name: "iOS-Build-Support.pkg",
          path: "/System/Volumes/Data/Users/dev/projects/Unity-installers/7000.0.0a23/iOS-Build-Support.pkg",
          kind: "file",
          allocated_bytes: Math.round(760 * MB),
          file_count: 1,
          dir_count: 0,
          mtime_secs: 1796419800,
          complete: true,
          children: [],
        },
      ],
    },
    {
      key: "dir:11",
      node_id: 11,
      name: "smart-lab-cz",
      path: "/System/Volumes/Data/Users/dev/projects/smart-lab-cz",
      kind: "directory",
      allocated_bytes: Math.round(3.72 * GB),
      file_count: 24_110,
      dir_count: 2_310,
      mtime_secs: 1796600000,
      complete: true,
      children: [
        {
          key: "dir:17",
          node_id: 17,
          name: "node_modules",
          path: "/System/Volumes/Data/Users/dev/projects/smart-lab-cz/node_modules",
          kind: "directory",
          allocated_bytes: Math.round(3.5 * GB),
          file_count: 22_000,
          dir_count: 1_900,
          mtime_secs: 1796600000,
          complete: true,
          aggregated: true,
          children: [
            {
              key: "dir:170",
              node_id: 170,
              name: "@esbuild",
              path: "/System/Volumes/Data/Users/dev/projects/smart-lab-cz/node_modules/@esbuild",
              kind: "directory",
              allocated_bytes: Math.round(1.92 * GB),
              file_count: 9_800,
              dir_count: 740,
              mtime_secs: 1796600000,
              complete: true,
              children: [],
            },
            {
              key: "dir:171",
              node_id: 171,
              name: "typescript",
              path: "/System/Volumes/Data/Users/dev/projects/smart-lab-cz/node_modules/typescript",
              kind: "directory",
              allocated_bytes: Math.round(1.58 * GB),
              file_count: 12_200,
              dir_count: 1_160,
              mtime_secs: 1796599500,
              complete: true,
              children: [],
            },
          ],
        },
      ],
    },
    {
      key: "dir:12",
      node_id: 12,
      name: "disk-map-workspace",
      path: "/System/Volumes/Data/Users/dev/projects/disk-map-workspace",
      kind: "directory",
      allocated_bytes: Math.round(3.59 * GB),
      file_count: 31_400,
      dir_count: 4_100,
      mtime_secs: 1796695000,
      complete: true,
      children: [
        {
          key: "dir:13",
          node_id: 13,
          name: "src-tauri",
          path: "/System/Volumes/Data/Users/dev/projects/disk-map-workspace/src-tauri",
          kind: "directory",
          allocated_bytes: Math.round(3.41 * GB),
          file_count: 28_900,
          dir_count: 3_500,
          mtime_secs: 1796695000,
          complete: true,
          children: [],
        },
      ],
    },
    {
      key: "dir:14",
      node_id: 14,
      name: "nxnative",
      path: "/System/Volumes/Data/Users/dev/projects/nxnative",
      kind: "directory",
      allocated_bytes: Math.round(1.23 * GB),
      file_count: 18_200,
      dir_count: 2_120,
      mtime_secs: 1796580000,
      complete: true,
      children: [],
    },
    {
      key: "dir:15",
      node_id: 15,
      name: "sword-engine",
      path: "/System/Volumes/Data/Users/dev/projects/sword-engine",
      kind: "directory",
      allocated_bytes: Math.round(877.84 * MB),
      file_count: 12_400,
      dir_count: 1_610,
      mtime_secs: 1796490000,
      complete: true,
      children: [],
    },
    {
      key: "dir:16",
      node_id: 16,
      name: "Touchable",
      path: "/System/Volumes/Data/Users/dev/projects/Touchable",
      kind: "directory",
      allocated_bytes: Math.round(864.72 * MB),
      file_count: 9_800,
      dir_count: 1_120,
      mtime_secs: 1796450000,
      complete: true,
      children: [],
    },
  ],
};

function searchDemoNodes(query: string, limit = 50): SearchResult[] {
  const tokens = query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean);
  if (tokens.length === 0) return [];

  const matches: SearchResult[] = [];

  function walk(node: TreemapNodeView, parentNodeId: number) {
    if (node.kind !== "summary") {
      const haystack = `${node.path} ${node.name}`.toLowerCase();
      if (tokens.every((token) => haystack.includes(token))) {
        matches.push({
          key: node.key,
          node_id: node.node_id,
          parent_node_id: parentNodeId,
          name: node.name,
          path: node.path,
          kind: node.kind,
          allocated_bytes: node.allocated_bytes,
          complete: node.complete,
        });
      }
    }
    const nextParentId = node.node_id ?? parentNodeId;
    for (const child of node.children) {
      walk(child, nextParentId);
    }
  }

  walk(DEMO_TREE, DEMO_TREE.node_id ?? 0);
  matches.sort((a, b) => b.allocated_bytes - a.allocated_bytes);
  return matches.slice(0, limit);
}

function findDemoNode(node: TreemapNodeView, id: number): TreemapNodeView | null {
  if (node.node_id === id) return node;
  for (const c of node.children) {
    const found = findDemoNode(c, id);
    if (found) return found;
  }
  return null;
}

function findDemoNodeByPath(node: TreemapNodeView, targetPath: string): TreemapNodeView | null {
  if (node.path === targetPath) return node;
  for (const c of node.children) {
    const found = findDemoNodeByPath(c, targetPath);
    if (found) return found;
  }
  return null;
}

function buildDemoTrashPreflight(path: string): TrashPreflight {
  const matched = findDemoNodeByPath(DEMO_TREE, path);
  const segs = path.split("/").filter(Boolean);
  const fallbackName = segs[segs.length - 1] || path;
  const allocated = matched?.allocated_bytes ?? Math.round(128 * MB);
  return {
    path,
    name: matched?.name ?? fallbackName,
    is_dir: matched ? matched.kind === "directory" : true,
    file_count: matched?.file_count ?? 1,
    allocated_bytes: allocated,
    logical_bytes: allocated,
    hardlinked_files: 0,
    sparse_files: 0,
    purpose: classifyPathPurpose(path),
    active_handles: [],
    lsof_checked: true,
    partial_inspection: false,
  };
}

function findDemoAncestors(node: TreemapNodeView, targetId: number): TreemapNodeView[] | null {
  if (node.node_id === targetId) return [node];
  for (const child of node.children) {
    const chain = findDemoAncestors(child, targetId);
    if (chain) return [node, ...chain];
  }
  return null;
}

function isDemoNodeAggregated(node: TreemapNodeView): boolean {
  return Boolean(
    demoSummarizeSmall &&
      node.aggregated &&
      node.node_id !== null &&
      !demoExpandedNodeIds.has(node.node_id),
  );
}

function pruneDemoTree(
  node: TreemapNodeView,
  depthRemaining: number,
  depthFromViewRoot = 0,
): TreemapNodeView {
  const suppressChildren = depthFromViewRoot >= 1 && isDemoNodeAggregated(node);
  if (suppressChildren || depthRemaining <= 0 || node.children.length === 0) {
    return { ...node, aggregated: suppressChildren, children: [] };
  }
  return {
    ...node,
    aggregated: false,
    children: node.children.map((child) =>
      pruneDemoTree(child, depthRemaining - 1, depthFromViewRoot + 1),
    ),
  };
}

function buildDemoCulprits(nodeId: number, limit = 6): DeepCulprit[] {
  const root = findDemoNode(DEMO_TREE, nodeId) ?? DEMO_TREE;
  const denom = Math.max(root.allocated_bytes, 1);
  const rootPrefix = root.path.endsWith("/") ? root.path : `${root.path}/`;

  interface Candidate {
    node: TreemapNodeView;
    parentNodeId: number;
    depth: number;
  }

  const candidates: Candidate[] = [];

  function walk(parent: TreemapNodeView, depth: number) {
    const parentId = parent.node_id ?? 0;
    for (const child of parent.children) {
      if (child.kind === "summary") continue;
      if (depth >= 2) {
        const largestChild = child.children.reduce(
          (max, c) => Math.max(max, c.allocated_bytes),
          0,
        );
        const isPassthroughDir =
          child.kind === "directory" &&
          child.children.length > 0 &&
          largestChild / Math.max(child.allocated_bytes, 1) >= 0.85;

        if (!isPassthroughDir) {
          candidates.push({ node: child, parentNodeId: parentId, depth });
        }
      }
      if (child.kind === "directory" && child.children.length > 0) {
        walk(child, depth + 1);
      }
    }
  }

  walk(root, 1);
  candidates.sort((a, b) => b.node.allocated_bytes - a.node.allocated_bytes);

  const selected: DeepCulprit[] = [];
  for (const cand of candidates) {
    if (selected.length >= limit) break;
    const overlaps = selected.some(
      (existing) =>
        cand.node.path.startsWith(`${existing.path}/`) ||
        existing.path.startsWith(`${cand.node.path}/`),
    );
    if (overlaps) continue;
    const rel = cand.node.path.startsWith(rootPrefix)
      ? cand.node.path.slice(rootPrefix.length)
      : cand.node.name;
    selected.push({
      key: cand.node.key,
      node_id: cand.node.node_id,
      parent_node_id: cand.parentNodeId,
      name: cand.node.name,
      relative_path: rel,
      path: cand.node.path,
      kind: cand.node.kind,
      allocated_bytes: cand.node.allocated_bytes,
      share_pct: (cand.node.allocated_bytes / denom) * 100,
      file_count: cand.node.file_count,
    });
  }

  return selected;
}

function buildBrowserDemoPayload(
  nodeId: number,
  maxDepth: number,
  mode: "full" | "incremental" | "subtree_refresh",
): ViewPayload {
  const current = findDemoNode(DEMO_TREE, nodeId) ?? DEMO_TREE;
  const denom = Math.max(current.allocated_bytes, 1);
  const effectiveDepth = maxDepth === 0 ? 6 : maxDepth;
  const prunedTree = pruneDemoTree(current, effectiveDepth);
  const ancestors = findDemoAncestors(DEMO_TREE, current.node_id ?? 0) ?? [DEMO_TREE];
  const breadcrumbs: BreadcrumbItem[] = ancestors.map((item) => ({
    id: item.node_id ?? 0,
    name:
      item.folded_segments && item.folded_segments.length > 1
        ? item.folded_segments[item.folded_segments.length - 1]
        : item.name,
    path: item.path,
  }));

  return {
    root_path: DEMO_TREE.path,
    current_node_id: current.node_id ?? 0,
    current_path: current.path,
    current_name: current.name,
    current_allocated_bytes: current.allocated_bytes,
    current_file_count: current.file_count,
    current_dir_count: current.dir_count,
    current_mtime_secs: current.mtime_secs,
    current_complete: current.complete,
    breadcrumbs,
    volume: {
      volume_mount: "/System/Volumes/Data",
      total_bytes: Math.round(500.28 * GB),
      scanned_bytes: Math.round(363.57 * GB),
      unlocated_bytes: Math.round(56.44 * GB),
      system_and_other_bytes: Math.round(51.82 * GB),
      system_reserved_bytes: Math.round(5.89 * GB),
      available_bytes: Math.round(22.55 * GB),
      purgeable_bytes: Math.round(8.35 * GB),
      scanned_overcount_bytes: 0,
    },
    tree: prunedTree,
    direct_rows: current.children.map((c) => ({
      key: c.key,
      node_id: c.node_id,
      name: c.name,
      path: c.path,
      kind: c.kind,
      allocated_bytes: c.allocated_bytes,
      share_pct: (c.allocated_bytes / denom) * 100,
      file_count: c.file_count,
      dir_count: c.dir_count,
      mtime_secs: c.mtime_secs,
      complete: c.complete,
      aggregated: isDemoNodeAggregated(c),
      purpose: c.purpose ?? classifyPathPurpose(c.path),
      summary_kind: c.summary_kind ?? null,
    })),
    largest_files: [
      {
        key: "file:30:GalaxyOnFire2.ipa",
        node_id: null,
        name: "GalaxyOnFire2.ipa",
        path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA/Release-2026.04/GalaxyOnFire2.ipa",
        kind: "file",
        allocated_bytes: Math.round(4.65 * GB),
        share_pct: (4.65 * GB * 100) / denom,
        file_count: 1,
        dir_count: 0,
        mtime_secs: 1796685000,
        complete: true,
        purpose: "build_output",
      },
      {
        key: "file:10:Unity-7000.0.0a23.pkg",
        node_id: null,
        name: "Unity-7000.0.0a23.pkg",
        path: "/System/Volumes/Data/Users/dev/projects/Unity-installers/7000.0.0a23/Unity-7000.0.0a23.pkg",
        kind: "file",
        allocated_bytes: Math.round(4.11 * GB),
        share_pct: (4.11 * GB * 100) / denom,
        file_count: 1,
        dir_count: 0,
        mtime_secs: 1796420000,
        complete: true,
        purpose: "general",
      },
      {
        key: "file:72:GameAssembly.o",
        node_id: null,
        name: "GameAssembly.o",
        path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee/artifacts/iOS/il2cpp_cache/GameAssembly.o",
        kind: "file",
        allocated_bytes: Math.round(2.84 * GB),
        share_pct: (2.84 * GB * 100) / denom,
        file_count: 1,
        dir_count: 0,
        mtime_secs: 1796687000,
        complete: true,
        purpose: "rebuildable_cache",
      },
    ],
    deep_culprits: buildDemoCulprits(current.node_id ?? 0, 6),
    error_count: DEMO_ERRORS.length,
    last_mode: mode,
    last_duration_ms: mode === "full" ? 3180 : 124,
    last_dirty_dirs: mode === "full" ? 19_412 : 4,
    scanned_at_unix: Math.floor(Date.now() / 1000),
    total_dirs: 19_413,
    total_files: 184_230,
    include_cloud: demoIncludeCloud,
    summarize_small: demoSummarizeSmall,
    excluded_paths: demoIncludeCloud
      ? DEMO_EXCLUDED_PATHS.filter((entry) => entry.reason !== "cloud_sync")
      : DEMO_EXCLUDED_PATHS,
    ledger: DEMO_LEDGER,
    dataless_file_count: 14,
    total_direct_rows: current.children.length,
    total_largest_files: 3,
  };
}

function buildDemoCleanupInsights(): CleanupInsights {
  const nowSecs = Math.floor(Date.now() / 1000);
  const cacheItems = [
    {
      key: "dir:72",
      node_id: 72,
      parent_node_id: 71,
      name: "il2cpp_cache",
      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee/artifacts/iOS/il2cpp_cache",
      relative_path: "Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee/artifacts/iOS/il2cpp_cache",
      kind: "directory" as const,
      allocated_bytes: Math.round(4.95 * GB),
      file_count: 8_420,
      mtime_secs: nowSecs - 12 * 86400,
      age_days: 12,
      purpose: "rebuildable_cache" as const,
    },
    {
      key: "dir:80",
      node_id: 80,
      parent_node_id: 8,
      name: "ShaderCache",
      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Artifacts/ShaderCache",
      relative_path: "Galaxy-on-Fire-2-Unity-Remake-2026/Library/Artifacts/ShaderCache",
      kind: "directory" as const,
      allocated_bytes: Math.round(4.12 * GB),
      file_count: 16_200,
      mtime_secs: nowSecs - 48 * 86400,
      age_days: 48,
      purpose: "rebuildable_cache" as const,
    },
    {
      key: "dir:44",
      node_id: 44,
      parent_node_id: 4,
      name: "DerivedData",
      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData",
      relative_path: "Galaxy-on-Fire-2-Unity-Remake-2026/Build/iOS/DerivedData",
      kind: "directory" as const,
      allocated_bytes: Math.round(1.83 * GB),
      file_count: 2_872,
      mtime_secs: nowSecs - 115 * 86400,
      age_days: 115,
      purpose: "rebuildable_cache" as const,
    },
  ];
  const buildItems = [
    {
      key: "dir:3",
      node_id: 3,
      parent_node_id: 2,
      name: "IPA",
      path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA",
      relative_path: "Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA",
      kind: "directory" as const,
      allocated_bytes: Math.round(6.73 * GB),
      file_count: 32,
      mtime_secs: nowSecs - 38 * 86400,
      age_days: 38,
      purpose: "build_output" as const,
    },
    {
      key: "dir:17",
      node_id: 17,
      parent_node_id: 11,
      name: "node_modules",
      path: "/System/Volumes/Data/Users/dev/projects/smart-lab-cz/node_modules",
      relative_path: "smart-lab-cz/node_modules",
      kind: "directory" as const,
      allocated_bytes: Math.round(3.5 * GB),
      file_count: 22_000,
      mtime_secs: nowSecs - 96 * 86400,
      age_days: 96,
      purpose: "build_output" as const,
    },
  ];
  const installerItems = [
    {
      key: "file:10:Unity-7000.0.0a23.pkg",
      node_id: null,
      parent_node_id: 10,
      name: "Unity-7000.0.0a23.pkg",
      path: "/System/Volumes/Data/Users/dev/projects/Unity-installers/7000.0.0a23/Unity-7000.0.0a23.pkg",
      relative_path: "Unity-installers/7000.0.0a23/Unity-7000.0.0a23.pkg",
      kind: "file" as const,
      allocated_bytes: Math.round(4.11 * GB),
      file_count: 1,
      mtime_secs: nowSecs - 140 * 86400,
      age_days: 140,
      purpose: "general" as const,
    },
    {
      key: "file:10:iOS-Build-Support.pkg",
      node_id: null,
      parent_node_id: 10,
      name: "iOS-Build-Support.pkg",
      path: "/System/Volumes/Data/Users/dev/projects/Unity-installers/7000.0.0a23/iOS-Build-Support.pkg",
      relative_path: "Unity-installers/7000.0.0a23/iOS-Build-Support.pkg",
      kind: "file" as const,
      allocated_bytes: Math.round(760 * MB),
      file_count: 1,
      mtime_secs: nowSecs - 140 * 86400,
      age_days: 140,
      purpose: "general" as const,
    },
  ];

  const cacheTotal = cacheItems.reduce((sum, i) => sum + i.allocated_bytes, 0);
  const buildTotal = buildItems.reduce((sum, i) => sum + i.allocated_bytes, 0);
  const installerTotal = installerItems.reduce((sum, i) => sum + i.allocated_bytes, 0);

  return {
    total_reclaimable_bytes: cacheTotal + buildTotal,
    trash_bytes: demoTrashBytes,
    groups: [
      {
        id: "rebuildable_cache",
        risk: "low",
        total_bytes: cacheTotal,
        item_count: cacheItems.length,
        items: cacheItems,
      },
      {
        id: "build_output",
        risk: "medium",
        total_bytes: buildTotal,
        item_count: buildItems.length,
        items: buildItems,
      },
      {
        id: "large_installers",
        risk: "caution",
        total_bytes: installerTotal,
        item_count: installerItems.length,
        items: installerItems,
      },
    ],
  };
}

function buildDemoSnapshotDiff(baselineId: string): SnapshotDiff {
  const baseline =
    demoBaselines.find((b) => b.id === baselineId) ??
    demoBaselines[0] ?? {
      id: baselineId,
      root_path: DEMO_TREE.path,
      captured_at_unix: Math.floor(Date.now() / 1000) - 86400,
      total_bytes: Math.round(58.8 * GB),
      dir_count: 19_050,
      pinned: false,
      label: null,
    };

  const scale = baseline.id === "demo-baseline-1d" ? 0.35 : 1;
  const g1 = Math.round(4.65 * GB * scale);
  const g2 = Math.round(2.4 * GB * scale);
  const g3 = Math.round(1.15 * GB * scale);
  const s1 = -Math.round(1.4 * GB * scale);

  return {
    baseline,
    current_total_bytes: DEMO_TREE.allocated_bytes,
    baseline_total_bytes: baseline.total_bytes,
    net_delta_bytes: DEMO_TREE.allocated_bytes - baseline.total_bytes,
    top_grown: [
      {
        key: "dir:3",
        node_id: 3,
        name: "IPA",
        path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA",
        relative_path: "Galaxy-on-Fire-2-Unity-Remake-2026/Build/IPA",
        current_bytes: Math.round(6.73 * GB),
        baseline_bytes: Math.round(6.73 * GB) - g1,
        delta_bytes: g1,
        purpose: "build_output",
      },
      {
        key: "dir:7",
        node_id: 7,
        name: "Bee",
        path: "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee",
        relative_path: "Galaxy-on-Fire-2-Unity-Remake-2026/Library/Bee",
        current_bytes: Math.round(8.9 * GB),
        baseline_bytes: Math.round(8.9 * GB) - g2,
        delta_bytes: g2,
        purpose: "rebuildable_cache",
      },
      {
        key: "dir:13",
        node_id: 13,
        name: "src-tauri",
        path: "/System/Volumes/Data/Users/dev/projects/disk-map-workspace/src-tauri",
        relative_path: "disk-map-workspace/src-tauri",
        current_bytes: Math.round(3.41 * GB),
        baseline_bytes: Math.round(3.41 * GB) - g3,
        delta_bytes: g3,
        purpose: "build_output",
      },
    ],
    top_shrunk: [
      {
        key: "dir:14",
        node_id: 14,
        name: "nxnative",
        path: "/System/Volumes/Data/Users/dev/projects/nxnative",
        relative_path: "nxnative",
        current_bytes: Math.round(1.23 * GB),
        baseline_bytes: Math.round(1.23 * GB) - s1,
        delta_bytes: s1,
        purpose: "general",
      },
    ],
    moved_dirs: [
      {
        ino: 81492031,
        from_path: "/System/Volumes/Data/Users/dev/projects/Archive/Previous-Metal-Backup",
        to_path:
          "/System/Volumes/Data/Users/dev/projects/Galaxy-on-Fire-2-Unity-Remake-2026/Build/Previous-Metal-Backup",
        allocated_bytes: Math.round(2.82 * GB),
      },
    ],
    growth_by_node_id: [
      [1, g1 + g2],
      [2, g1],
      [3, g1],
      [30, g1],
      [6, g2],
      [7, g2],
      [70, g2],
      [71, g2],
      [72, g2],
      [12, g3],
      [13, g3],
      [14, s1],
    ],
  };
}
