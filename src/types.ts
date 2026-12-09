export type ScanMode = "full" | "incremental" | "subtree_refresh";

export type TreeItemKind = "directory" | "file" | "summary";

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

export interface ActiveHandle {
  pid: string;
  command: string;
  path: string;
}

export interface TrashPreflight {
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
}
