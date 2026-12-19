import { describe, expect, it, vi } from "vitest";
import { demoGetView } from "../demo-data";
import { acceptsScanEvent, navigationChangedSnapshot, rootRecovery, scanRoot } from "./scanRoot";

const current = () => true;

describe("scan events", () => {
  it("accepts progress but keeps partial previews out of a pending refresh", () => {
    expect(acceptsScanEvent("refresh", "preview")).toBe(false);
    expect(acceptsScanEvent("refresh", "progress")).toBe(true);
  });

  it("keeps previews during root opens and ignores late events after settlement", () => {
    expect(acceptsScanEvent("root", "preview")).toBe(true);
    expect(acceptsScanEvent("root", "progress")).toBe(true);
    expect(acceptsScanEvent(null, "preview")).toBe(false);
    expect(acceptsScanEvent(null, "progress")).toBe(false);
  });
});

describe("failed root recovery", () => {
  const failure = { path: "/b", message: "Not readable" };

  it("keeps Refresh for A when switching to B failed before any preview", () => {
    expect(rootRecovery({ root_path: "/a" }, "/a", failure)).toEqual({
      previewOnly: false,
      retryFailure: null,
      notice: failure,
    });
  });

  it("preserves the failure and retry target with or without a preview", () => {
    expect(rootRecovery(null, null, failure).retryFailure).toBe(failure);
    expect(rootRecovery({ root_path: "/b" }, null, failure)).toEqual({
      previewOnly: true,
      retryFailure: failure,
      notice: null,
    });
    expect(rootRecovery({ root_path: "/b" }, "/b", null).retryFailure).toBeNull();
  });
});

describe("implicit expansion during navigation", () => {
  it("detects a summarized target in the tree or list with unchanged error totals", () => {
    const root = demoGetView(0, 6);
    const parent = demoGetView(1, 1);
    const target = demoGetView(9, 1);
    expect(root.error_count).toBe(target.error_count);
    expect(navigationChangedSnapshot(root, target)).toBe(true);
    expect(navigationChangedSnapshot({ ...parent, tree: { ...parent.tree, children: [] } }, target))
      .toBe(true);
  });

  it("uses search hints and changed root totals for targets outside the rendered tree", () => {
    const root = demoGetView(0, 1);
    const target = demoGetView(9, 1);
    expect(navigationChangedSnapshot(root, target, true)).toBe(true);
    expect(navigationChangedSnapshot(root, { ...target, total_dirs: root.total_dirs + 1 }))
      .toBe(true);
  });

  it("keeps the cache for ordinary navigation and depth changes", () => {
    const root = demoGetView(0, 1);
    expect(navigationChangedSnapshot(root, demoGetView(1, 1))).toBe(false);
    expect(navigationChangedSnapshot(root, demoGetView(0, 6))).toBe(false);
  });
});

describe("root scan lifecycle", () => {
  it("retries a failed default lookup without attempting to open an unknown path", async () => {
    const lookup = vi.fn(async () => "/home").mockRejectedValueOnce(new Error("No home"));
    const open = vi.fn(async (path: string) => path);
    const first = await scanRoot(null, lookup, open, current);
    if (!first || !("failure" in first)) throw new Error("expected lookup failure");
    expect(first.failure).toEqual({ path: null, message: "No home" });
    expect(open).not.toHaveBeenCalled();
    expect(await scanRoot(first.failure.path, lookup, open, current)).toEqual({ view: "/home" });
    expect(lookup).toHaveBeenCalledTimes(2);
  });

  it.each([null, "/manual"])("retries the exact failed path for %s", async (path) => {
    const lookup = vi.fn(async () => "/home");
    const open = vi.fn(async (target: string) => target).mockRejectedValueOnce("Not readable");
    const first = await scanRoot(path, lookup, open, current);
    if (!first || !("failure" in first)) throw new Error("expected open failure");
    expect(first.failure).toEqual({ path: path ?? "/home", message: "Not readable" });
    const retry = await scanRoot(first.failure.path, lookup, open, current);
    expect(retry).toEqual({ view: path ?? "/home" });
    expect(lookup).toHaveBeenCalledTimes(path === null ? 1 : 0);
  });

  it("never opens a late default or reports its rejection after a manual scan starts", async () => {
    let sequence = 0;
    const open = vi.fn(async (path: string) => path);
    const late = scanRoot(null, async () => "/home", open, () => sequence === 0);
    const failed = scanRoot(null, () => Promise.reject("offline"), open, () => sequence === 0);
    sequence++;
    const manual = scanRoot("/manual", vi.fn(), open, current);
    expect(await Promise.all([late, failed, manual])).toEqual([null, null, { view: "/manual" }]);
    expect(open).toHaveBeenCalledExactlyOnceWith("/manual");
  });

  it("ignores superseded success and failure but preserves the latest cancelled partial view", async () => {
    let sequence = 0;
    const first = scanRoot("/a", vi.fn(), async () => "obsolete", () => sequence === 0);
    const second = scanRoot("/b", vi.fn(), () => Promise.reject("obsolete"), () => sequence === 0);
    sequence++;
    const partial = { cancelled: true, root_path: "/c" };
    const latest = scanRoot("/c", vi.fn(), async () => partial, current);
    expect(await Promise.all([first, second, latest])).toEqual([null, null, { view: partial }]);
  });
});
