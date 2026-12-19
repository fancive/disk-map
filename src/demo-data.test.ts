import { describe, expect, it } from "vitest";
import { demoSearchNodes } from "./demo-data";

describe("preview search", () => {
  it("applies path, type and size filters before limiting results", () => {
    const results = demoSearchNodes("TYPE:file ipa >=1.84GB <4.65g", 1);
    expect(results.map((r) => r.name)).toEqual(["GalaxyOnFire2-AdHoc.ipa"]);
    expect(demoSearchNodes("type:file ipa >1840MB <=4650M").map((r) => r.name))
      .toEqual(["GalaxyOnFire2.ipa"]);
  });

  it("supports filter-only queries and empty intersections", () => {
    const dirs = demoSearchNodes("type:dir >1G");
    expect(dirs.length).toBeGreaterThan(0);
    expect(dirs.every((item) => item.kind === "directory" && item.allocated_bytes > 1e9)).toBe(true);
    expect(demoSearchNodes("type:dir type:file")).toEqual([]);
    expect(demoSearchNodes(">=1G <1000M")).toEqual([]);
    expect(demoSearchNodes("  ")).toEqual([]);
  });
});
