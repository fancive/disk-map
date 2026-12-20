import { describe, expect, it } from "vitest";
import { demoSearchNodes } from "../demo-data";
import { parseSearchQuery } from "./search";

describe("allocated size search", () => {
  it("intersects repeated comparisons and keeps path words", () => {
    expect(parseSearchQuery("  Caches >500M  >=1.25GB  SDK <=2t <1500g ")).toEqual({
      query: "Caches SDK", minBytes: 1_250_000_000, maxBytes: 1_499_999_999_999,
    });
  });

  it.each([
    [">1.001K <2kb", 1002, 1999],
    [">=1.001K <=2kb", 1001, 2000],
    [">=1.1B <3.5", 2, 3],
    [">0.5 <=1.9", 1, 1],
    [">=0 <0", 0, -1],
  ] as const)("handles exact and fractional bytes in %s", (raw, minBytes, maxBytes) => {
    expect(parseSearchQuery(raw)).toEqual({ query: "", minBytes, maxBytes });
  });

  it("keeps unrecognized tokens literal", () => {
    const query = "a>b >5dogs <2GB.zip >99999999999999T";
    expect(parseSearchQuery(query)).toEqual({ query, minBytes: undefined, maxBytes: undefined });
  });

  it("applies bounds before the limit and still visits children of oversized folders", () => {
    const all = demoSearchNodes("/", 200);
    const size = all.find((r) => r.allocated_bytes < all[0].allocated_bytes)!.allocated_bytes;
    expect(demoSearchNodes(`>=${size} <=${size}`, 1)).toEqual([all.find((r) => r.allocated_bytes === size)]);
    expect(demoSearchNodes(`>${size} <=${size}`, 1)).toEqual([]);
    expect(demoSearchNodes("   ")).toEqual([]);
  });
});
