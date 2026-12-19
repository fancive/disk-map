export type ScanMode = "full" | "incremental" | "subtree_refresh";

export type TreeItemKind = "directory" | "file" | "summary";

export type SummaryKind = "git" | "other_items" | "loose_files";

export type FileCategory =
  | "video"
  | "audio"
  | "image"
  | "archive_installer"
  | "disk_image_vm"
  | "model_weights"
  | "code_text"
  | "document"
  | "binary_lib"
  | "other";

export interface FileCategoryStat {
  category: FileCategory;
  allocated_bytes: number;
  file_count: number;
}

export interface ApfsLocalSnapshot {
  name: string;
  xid: number;
  date: string;
  purgeable: boolean;
}

export interface MountedVolume {
  mount_point: string;
  name: string;
  device: string;
  fs_type: string;
  total_bytes: number;
  available_bytes: number;
  is_internal: boolean;
  is_data_volume: boolean;
}

export interface BreadcrumbItem {
  id: number;
  name: string;
  path: string;
}

export interface VolumeSummary {
  volume_mount: string;
  total_bytes: number;
  scanned_bytes: number;
  unlocated_bytes: number;
  system_and_other_bytes: number;
  system_reserved_bytes: number;
  available_bytes: number;
  purgeable_bytes: number;
  scanned_overcount_bytes?: number;
}

export interface TreemapNodeView {
  key: string;
  node_id: number | null;
  name: string;
  folded_segments?: string[];
  path: string;
  kind: TreeItemKind;
  allocated_bytes: number;
  file_count: number;
  dir_count: number;
  mtime_secs: number;
  complete: boolean;
  aggregated?: boolean;
  purpose?: PathPurpose;
  summary_kind?: SummaryKind | null;
  children: TreemapNodeView[];
}

export interface DeepCulprit {
  key: string;
  node_id: number | null;
  parent_node_id: number;
  name: string;
  relative_path: string;
  path: string;
  kind: TreeItemKind;
  allocated_bytes: number;
  share_pct: number;
  file_count: number;
  purpose?: PathPurpose;
}

export interface DiskRowItem {
  key: string;
  node_id: number | null;
  name: string;
  path: string;
  kind: TreeItemKind;
  allocated_bytes: number;
  share_pct: number;
  file_count: number;
  dir_count: number;
  mtime_secs: number;
  complete: boolean;
  aggregated?: boolean;
  purpose?: PathPurpose;
  summary_kind?: SummaryKind | null;
}

export interface ExcludedEntry {
  path: string;
  reason: string;
}

export interface ApfsVolumeEntry {
  device: string;
  name: string;
  used_bytes: number;
}

export interface ApfsContainerLedger {
  device: string;
  capacity_bytes: number;
  free_bytes: number;
  metadata_remainder_bytes: number;
  volumes: ApfsVolumeEntry[];
}

export interface PhysicalLedger {
  physical_device: string;
  physical_bytes: number;
  layout_remainder_bytes: number;
  data_volume_device: string | null;
  data_volume_used_bytes: number | null;
  same_data_volume: boolean;
  containers: ApfsContainerLedger[];
  local_snapshots?: ApfsLocalSnapshot[];
}

export interface AccessError {
  path: string;
  reason: string;
  detail: string;
}

export interface SearchResult {
  key: string;
  node_id: number | null;
  parent_node_id: number;
  name: string;
  path: string;
  kind: TreeItemKind;
  allocated_bytes: number;
  complete: boolean;
  aggregated?: boolean;
}

export type PathPurpose =
  | "rebuildable_cache"
  | "build_output"
  | "app_data"
  | "model_weights"
  | "general";

export type InsightGroupId =
  | "rebuildable_cache"
  | "build_output"
  | "model_weights"
  | "large_installers";

export type InsightRisk = "low" | "medium" | "caution";

export interface InsightItem {
  key: string;
  node_id: number | null;
  parent_node_id: number;
  name: string;
  path: string;
  relative_path: string;
  kind: TreeItemKind;
  allocated_bytes: number;
  file_count: number;
  mtime_secs: number;
  age_days: number;
  purpose: PathPurpose;
}

export interface InsightGroup {
  id: InsightGroupId;
  risk: InsightRisk;
  total_bytes: number;
  item_count: number;
  items: InsightItem[];
}

export interface CleanupInsights {
  total_reclaimable_bytes: number;
  trash_bytes: number;
  groups: InsightGroup[];
}

export interface HistoryBaselineMeta {
  id: string;
  root_path: string;
  captured_at_unix: number;
  total_bytes: number;
  dir_count: number;
  pinned: boolean;
  label: string | null;
}

export interface DiffEntry {
  key: string;
  node_id: number | null;
  name: string;
  path: string;
  relative_path: string;
  current_bytes: number;
  baseline_bytes: number;
  delta_bytes: number;
  purpose: PathPurpose;
}

export interface MovedDirEntry {
  ino: number;
  from_path: string;
  to_path: string;
  allocated_bytes: number;
}

export interface SnapshotDiff {
  baseline: HistoryBaselineMeta;
  current_total_bytes: number;
  baseline_total_bytes: number;
  net_delta_bytes: number;
  top_grown: DiffEntry[];
  top_shrunk: DiffEntry[];
  moved_dirs: MovedDirEntry[];
  growth_by_node_id: [number, number][];
}

export interface BatchTrashFailure {
  path: string;
  error: string;
}

export interface BatchTrashResult {
  view: ViewPayload;
  succeeded: string[];
  failed: BatchTrashFailure[];
  trashed_bytes: number;
  trash_total_bytes: number;
}

export interface CollectorItem {
  key: string;
  path: string;
  name: string;
  allocatedBytes: number;
  kind: TreeItemKind;
  purpose: PathPurpose;
}

export type TreemapColorMode = "branch" | "purpose" | "age" | "growth";

export type MenuAction =
  | "menu-open-folder"
  | "menu-export-html"
  | "menu-open-trash"
  | "menu-refresh"
  | "menu-refresh-full"
  | "menu-search";

export interface ActiveHandle {
  pid: string;
  command: string;
  path: string;
}

export interface TrashPreflight {
  identity: string;
  path: string;
  name: string;
  is_dir: boolean;
  file_count: number;
  allocated_bytes: number;
  logical_bytes: number;
  hardlinked_files: number;
  sparse_files: number;
  purpose: PathPurpose;
  active_handles: ActiveHandle[];
  lsof_checked: boolean;
  partial_inspection: boolean;
}

export interface ScanProgress {
  mode: ScanMode;
  scanned_dirs: number;
  scanned_files: number;
  scanned_bytes: number;
  errors: number;
  current_path: string;
}

export interface ScanStartedEvent {
  scan_id: number;
}

export interface TaggedScanEvent<T> {
  scan_id: number;
  payload: T;
}

export interface ViewPayload {
  root_path: string;
  current_node_id: number;
  current_path: string;
  current_name: string;
  current_allocated_bytes: number;
  current_file_count: number;
  current_dir_count: number;
  current_mtime_secs: number;
  current_complete: boolean;
  breadcrumbs: BreadcrumbItem[];
  volume: VolumeSummary;
  tree: TreemapNodeView;
  direct_rows: DiskRowItem[];
  largest_files: DiskRowItem[];
  deep_culprits: DeepCulprit[];
  error_count: number;
  last_mode: ScanMode;
  last_duration_ms: number;
  last_dirty_dirs: number;
  scanned_at_unix: number;
  total_dirs: number;
  total_files: number;
  cancelled?: boolean;
  include_cloud?: boolean;
  summarize_small?: boolean;
  excluded_paths?: ExcludedEntry[];
  ledger?: PhysicalLedger | null;
  dataless_file_count?: number;
  file_categories?: FileCategoryStat[];
  total_direct_rows?: number;
  total_largest_files?: number;
}
