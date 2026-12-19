import { describe, expect, it, vi } from "vitest";
import type { AccessError } from "../types";
import { accessKey, accessState, createAccessLoader } from "./accessErrors";

const root = { root_path: "/home", error_count: 1 };
const key = accessKey(root, 1);
const rows = [{ path: "/home/private", reason: "permission_denied", detail: "Denied" }];

function pendingErrors() {
  let resolve!: (errors: AccessError[]) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<AccessError[]>((accept, fail) => {
    resolve = accept;
    reject = fail;
  });
  return { promise, resolve, reject };
}

describe("access error requests", () => {
  it("keeps settled rows through a rejected refresh and hides them on a new version", () => {
    const settled = { ...root, error_count: 503 };
    const settledKey = accessKey(settled, 1)!;
    const errors = Array.from({ length: 503 }, (_, i) => ({ ...rows[0], path: `/home/${i}` }));
    const result = { key: settledKey, status: "ready" as const, errors };

    expect(accessState(settledKey, result, true).errors).toBe(errors);
    expect(accessState(settledKey, result, false).errors).toBe(errors);
    expect(accessState(accessKey(settled, 2), result, false)).toEqual({
      errors: [],
      errorsLoading: true,
      errorsFailed: false,
    });
  });

  it("skips hidden tabs, absent/clean snapshots and active scans", async () => {
    const fetch = vi.fn(async () => rows);
    const load = createAccessLoader(fetch, vi.fn());
    await load(key, false, false);
    await load(accessKey(null, 0), true, false);
    await load(accessKey({ ...root, error_count: 0 }, 1), true, false);
    await load(key, true, true);
    expect(fetch).not.toHaveBeenCalled();
    await load(key, true, false);
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("deduplicates in-flight calls, tab revisits and unchanged snapshots after a failed scan", async () => {
    const pending = pendingErrors();
    const fetch = vi.fn(() => pending.promise);
    const publish = vi.fn();
    const load = createAccessLoader(fetch, publish);
    const first = load(key, true, false);
    expect(publish).toHaveBeenLastCalledWith({ key, status: "loading", errors: [] });
    await load(key, false, false);
    await load(key, true, false);
    pending.resolve(rows);
    await first;
    await load(key, false, false);
    await load(accessKey({ ...root, error_count: 2 }, 1), true, true);
    await load(accessKey({ ...root }, 1), true, false);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(publish).toHaveBeenLastCalledWith({ key, status: "ready", errors: rows });
  });

  it("retains failure until explicit retry and deduplicates retries", async () => {
    const fetch = vi.fn(async () => rows).mockRejectedValueOnce(new Error("offline"));
    const publish = vi.fn();
    const load = createAccessLoader(fetch, publish);
    await load(key, true, false);
    await load(key, false, false);
    await load(key, true, false);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(publish).toHaveBeenLastCalledWith({ key, status: "failed", errors: [] });
    const retry = load(key, true, false, true);
    expect(publish).toHaveBeenLastCalledWith({ key, status: "loading", errors: [] });
    await load(key, true, false, true);
    await retry;
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(publish).toHaveBeenLastCalledWith({ key, status: "ready", errors: rows });
  });

  it("replaces cached paths once after expansion even when the error count stays the same", async () => {
    const expanded = [{ ...rows[0], path: "/home/new" }];
    const fetch = vi.fn(async () => expanded).mockResolvedValueOnce(rows);
    const publish = vi.fn();
    const load = createAccessLoader(fetch, publish);
    await load(key, true, false);
    await load(key, false, true);
    const nextKey = accessKey(root, 2);
    await load(nextKey, false, false);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(publish).toHaveBeenLastCalledWith(null);
    await load(nextKey, true, false);
    await load(nextKey, false, false);
    await load(nextKey, true, false);
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(publish).toHaveBeenLastCalledWith({ key: nextKey, status: "ready", errors: expanded });
  });

  it.each([
    ["root change", accessKey({ ...root, root_path: "/other" }, 1)],
    ["same-root refresh", accessKey(root, 2)],
  ])("ignores late successes and failures after a %s", async (_, nextKey) => {
    const pending = pendingErrors();
    const later = pendingErrors();
    const fetch = vi.fn(async (): Promise<AccessError[]> => [])
      .mockReturnValueOnce(pending.promise)
      .mockReturnValueOnce(later.promise);
    const publish = vi.fn();
    const load = createAccessLoader(fetch, publish);
    const first = load(key, true, false);
    const second = load(nextKey, true, false);
    await load(key, true, false);
    pending.resolve(rows);
    later.reject(new Error("obsolete"));
    await Promise.all([first, second]);
    expect(fetch).toHaveBeenCalledTimes(3);
    expect(publish).toHaveBeenLastCalledWith({ key, status: "ready", errors: [] });
  });

  it("discards pending errors when the new snapshot is clean, even while hidden", async () => {
    const pending = pendingErrors();
    const publish = vi.fn();
    const load = createAccessLoader(() => pending.promise, publish);
    const first = load(key, true, false);
    await load(null, false, false);
    pending.resolve(rows);
    await first;
    expect(publish).toHaveBeenLastCalledWith(null);
  });
});
