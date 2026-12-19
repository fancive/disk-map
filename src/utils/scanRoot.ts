import type { TreemapNodeView, ViewPayload } from "../types";

export type ScanEventSource = "root" | "refresh" | null;

// A refresh has a usable snapshot. Only its final, sequence-checked response can replace it.
export function acceptsScanEvent(source: ScanEventSource, event: "preview" | "progress") {
  return source === "root" || (source === "refresh" && event === "progress");
}

export interface ScanFailure {
  path: string | null;
  message: string;
}

export function rootRecovery(
  view: Pick<ViewPayload, "root_path"> | null,
  settledRoot: string | null,
  failure: ScanFailure | null,
) {
  // A failed switch without a preview leaves the previous snapshot usable.
  const previewOnly = view !== null && view.root_path !== settledRoot;
  const canRefresh = view !== null && !previewOnly;
  return {
    previewOnly,
    retryFailure: canRefresh ? null : failure,
    notice: canRefresh ? failure : null,
  };
}

export function findNodeByKey(node: TreemapNodeView, key: string): TreemapNodeView | null {
  if (node.key === key) return node;
  for (const child of node.children) {
    const found = findNodeByKey(child, key);
    if (found) return found;
  }
  return null;
}

// getView implicitly expands fast summaries. The IPC exposes aggregation and root
// totals, but an expansion can replace error paths without changing any counts.
export function navigationChangedSnapshot(
  before: ViewPayload,
  after: ViewPayload,
  aggregated = false,
): boolean {
  const target = after.current_node_id;
  return (
    aggregated ||
    before.error_count !== after.error_count ||
    before.total_dirs !== after.total_dirs ||
    before.total_files !== after.total_files ||
    before.volume.scanned_bytes !== after.volume.scanned_bytes ||
    before.direct_rows.some((row) => row.node_id === target && row.aggregated) ||
    findNodeByKey(before.tree, `dir:${target}`)?.aggregated === true
  );
}

// A null path means the lookup itself needs retrying. Once resolved, retry that exact path.
export async function scanRoot<T>(
  path: string | null,
  getDefault: () => Promise<string>,
  open: (path: string) => Promise<T>,
  isCurrent: () => boolean,
): Promise<{ view: T } | { failure: ScanFailure } | null> {
  try {
    path ??= await getDefault();
    if (!isCurrent()) return null;
    const view = await open(path);
    return isCurrent() ? { view } : null;
  } catch (err) {
    if (!isCurrent()) return null;
    return { failure: { path, message: err instanceof Error ? err.message : String(err) } };
  }
}
