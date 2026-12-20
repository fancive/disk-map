import { describe, expect, it } from "vitest";
import { demoInspectTrashTarget } from "../demo-data";
import { matchesSelection, reviewStatus } from "./useTrashReview";

describe("Trash confirmation", () => {
  const paths = ["/example/a", "/example/b"];
  const results = paths.map(demoInspectTrashTarget);
  const request = { paths, attempt: 0 };
  const review = { request, results, acknowledged: false, error: null };

  it("rejects pending, failed, and previous sessions even with identical names", () => {
    expect(reviewStatus(request, null, false).confirmDisabled).toBe(true);
    const failed = { ...review, results: [], error: "unavailable" };
    expect(reviewStatus(request, failed, false).confirmDisabled).toBe(true);
    for (const next of [{ ...request }, { paths, attempt: 1 }, { paths: null, attempt: 0 }]) {
      expect(reviewStatus(next, { ...review, acknowledged: true }, false)).toMatchObject({
        checking: true, confirmDisabled: true, forceWithHandles: false, preflights: [],
      });
    }
  });

  it("requires a matching path and identity for every item", () => {
    expect(matchesSelection(paths, results)).toBe(true);
    for (const invalid of [
      [], [results[0]], [results[0], results[0]], [...results].reverse(),
      [results[0], { ...results[1], identity: "" }],
    ]) {
      expect(matchesSelection(paths, invalid)).toBe(false);
    }
  });

  it("requires acknowledgement of open files and blocks repeat moves while busy", () => {
    const open = {
      ...review,
      results: [
        results[0],
        { ...results[1], active_handles: [{ pid: "10", command: "editor", path: paths[1] }] },
      ],
    };
    const acknowledged = { ...open, acknowledged: true };
    expect(reviewStatus(request, review, false).confirmDisabled).toBe(false);
    expect(reviewStatus(request, open, false).confirmDisabled).toBe(true);
    expect(reviewStatus(request, acknowledged, false).confirmDisabled).toBe(false);
    expect(reviewStatus(request, acknowledged, true).confirmDisabled).toBe(true);
  });
});
