import { expect, it } from "vitest";
import { pageBounds } from "./pagination";

it.each([0, 1, 100, 101, 500, 501, 10_000])("visits all %i records exactly once", (count) => {
  const records = Array.from({ length: count }, (_, i) => i);
  const shown: number[] = [];
  for (let page = 0; ; page++) {
    const bounds = pageBounds(count, page, 100);
    const rows = records.slice(bounds.start, bounds.end);
    if (count) expect(rows.length).toBeGreaterThan(0);
    expect(rows.length).toBeLessThanOrEqual(100);
    shown.push(...rows);
    if (page === bounds.lastPage) break;
  }
  expect(shown).toEqual(records);
});

it("clamps a stale page after a rescan", () => {
  expect(pageBounds(104, 9, 100)).toEqual({ page: 1, lastPage: 1, start: 100, end: 104 });
});
