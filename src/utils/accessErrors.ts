import { useEffect, useState } from "react";
import { getAccessErrors } from "../api";
import type { AccessError, ViewPayload } from "../types";

type Snapshot = Pick<ViewPayload, "root_path" | "error_count">;
type Result = {
  key: string;
  status: "loading" | "ready" | "failed";
  errors: AccessError[];
};

export function accessKey(view: Snapshot | null, version: number) {
  return view && view.error_count > 0
    ? `${version}:${view.error_count}:${view.root_path}`
    : null;
}

// Keep just the latest snapshot, including in-flight and failed requests, across tab changes.
export function createAccessLoader(
  fetchErrors: () => Promise<AccessError[]>,
  publish: (result: Result | null) => void,
) {
  let current: Result | null = null;
  return async (key: string | null, visible: boolean, busy: boolean, retry = false) => {
    // Ignore transient preview counts. A failed scan may leave the old snapshot in place.
    if (busy) return;
    if (current && current.key !== key) {
      current = null;
      publish(null);
    }
    if (!key || !visible) return;
    if (current && !(retry && current.status === "failed")) return;

    const request: Result = { key, status: "loading", errors: [] };
    current = request;
    publish(request);
    let next: Result;
    try {
      const errors = await fetchErrors();
      next = { key, status: "ready", errors };
    } catch {
      next = { key, status: "failed", errors: [] };
    }
    if (current !== request) return;
    current = next;
    publish(next);
  };
}

export function accessState(key: string | null, result: Result | null, busy: boolean) {
  // Preserve rows and pagination while refreshing the same snapshot. A new key
  // must hide old rows immediately, before the request effect runs.
  const match = result?.key === key ? result : null;
  return {
    errors: match?.errors ?? [],
    errorsLoading: busy
      ? match?.status !== "ready"
      : key !== null && (!match || match.status === "loading"),
    errorsFailed: !busy && match?.status === "failed",
  };
}

export function useAccessErrors(
  view: Snapshot | null,
  version: number,
  visible: boolean,
  busy: boolean,
) {
  const key = accessKey(view, version);
  const [result, setResult] = useState<Result | null>(null);
  const [load] = useState(() => createAccessLoader(getAccessErrors, setResult));
  useEffect(() => {
    void load(key, visible, busy);
  }, [load, key, visible, busy]);

  return {
    ...accessState(key, result, busy),
    onRetryErrors: () => void load(key, visible, busy, true),
  };
}
