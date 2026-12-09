import { describe, expect, it } from "vitest";
import type { TreemapNodeView } from "../types";
import { buildNestedTreemapLayout, hashName, hitTestLayout, type Rect } from "./squarify";

function makeNode(
  name: string,
  allocatedBytes: number,
  options: Partial<Omit<TreemapNodeView, "name" | "allocated_bytes">> = {},
): TreemapNodeView {
  const children = options.children ?? [];
  const kind = options.kind ?? (children.length > 0 ? "directory" : "file");
  return {
    key: options.key ?? `key:${name}`,
    node_id: options.node_id ?? 1,
    name,
    path: options.path ?? `/${name}`,
    kind,
    allocated_bytes: allocatedBytes,
    file_count: options.file_count ?? (kind === "file" ? 1 : children.length),
    dir_count: options.dir_count ?? (kind === "directory" ? children.length : 0),
    mtime_secs: options.mtime_secs ?? 1_700_000_000,
    complete: options.complete ?? true,
    aggregated: options.aggregated,
    folded_segments: options.folded_segments,
    children,
  };
}

describe("hashName", () => {
  it("produces deterministic unsigned 32-bit hashes", () => {
    const h1 = hashName("Documents");
    const h2 = hashName("Documents");
    const h3 = hashName("Downloads");

    expect(h1).toBe(h2);
    expect(Number.isInteger(h1)).toBe(true);
    expect(h1).toBeGreaterThanOrEqual(0);
    expect(h1).not.toBe(h3);
  });
});

describe("buildNestedTreemapLayout", () => {
  const bounds: Rect = { x: 6, y: 6, w: 1000, h: 600 };

  it("lays out sibling rectangles proportionally to allocated_bytes", () => {
    const root = makeNode("root", 1000, {
      kind: "directory",
      children: [
        makeNode("big", 500, { key: "big" }),
        makeNode("medium", 300, { key: "medium" }),
        makeNode("small", 200, { key: "small" }),
        makeNode("empty", 0, { key: "empty" }),
      ],
    });

    const boxes = buildNestedTreemapLayout(root, bounds, 1);
    expect(boxes).toHaveLength(3);
    expect(boxes.find((b) => b.node.key === "empty")).toBeUndefined();

    const totalArea = boxes.reduce((sum, b) => sum + b.rect.w * b.rect.h, 0);
    const areaShare = (key: string) => {
      const box = boxes.find((b) => b.node.key === key)!;
      return (box.rect.w * box.rect.h) / totalArea;
    };

    // Allow small tolerance for the fixed 1.5px visual gap inset on each side.
    expect(areaShare("big")).toBeCloseTo(0.5, 1);
    expect(areaShare("medium")).toBeCloseTo(0.3, 1);
    expect(areaShare("small")).toBeCloseTo(0.2, 1);
    expect(areaShare("big")).toBeGreaterThan(areaShare("medium"));
    expect(areaShare("medium")).toBeGreaterThan(areaShare("small"));
  });

  it("keeps all rectangles strictly within container and parent bounds", () => {
    const childA1 = makeNode("a1", 320, { key: "a1" });
    const childA2 = makeNode("a2", 280, {
      key: "a2",
      kind: "directory",
      children: [
        makeNode("a2-1", 180, { key: "a2-1" }),
        makeNode("a2-2", 100, { key: "a2-2" }),
      ],
    });
    const dirA = makeNode("dirA", 600, {
      key: "dirA",
      kind: "directory",
      children: [childA1, childA2],
    });
    const dirB = makeNode("dirB", 400, {
      key: "dirB",
      kind: "directory",
      children: [
        makeNode("b1", 250, { key: "b1" }),
        makeNode("b2", 150, { key: "b2" }),
      ],
    });
    const root = makeNode("root", 1000, {
      kind: "directory",
      children: [dirA, dirB],
    });

    const boxes = buildNestedTreemapLayout(root, bounds, 4);
    expect(boxes.length).toBeGreaterThan(2);

    const eps = 1e-6;
    for (const box of boxes) {
      expect(box.rect.w).toBeGreaterThanOrEqual(2);
      expect(box.rect.h).toBeGreaterThanOrEqual(2);
      expect(box.rect.x).toBeGreaterThanOrEqual(bounds.x - eps);
      expect(box.rect.y).toBeGreaterThanOrEqual(bounds.y - eps);
      expect(box.rect.x + box.rect.w).toBeLessThanOrEqual(bounds.x + bounds.w + eps);
      expect(box.rect.y + box.rect.h).toBeLessThanOrEqual(bounds.y + bounds.h + eps);
    }

    const dirABox = boxes.find((b) => b.node.key === "dirA")!;
    expect(dirABox.isContainer).toBe(true);
    for (const childKey of ["a1", "a2"]) {
      const childBox = boxes.find((b) => b.node.key === childKey)!;
      expect(childBox.depth).toBe(2);
      expect(childBox.rect.x).toBeGreaterThanOrEqual(dirABox.rect.x - eps);
      expect(childBox.rect.y).toBeGreaterThanOrEqual(dirABox.rect.y + dirABox.headerHeight - eps);
      expect(childBox.rect.x + childBox.rect.w).toBeLessThanOrEqual(
        dirABox.rect.x + dirABox.rect.w + eps,
      );
      expect(childBox.rect.y + childBox.rect.h).toBeLessThanOrEqual(
        dirABox.rect.y + dirABox.rect.h + eps,
      );
    }
  });

  it("triggers umbrella coloring only for depth-1 containers >= 28% area with >= 2 children", () => {
    const largeMulti = makeNode("Users", 600, {
      key: "users",
      kind: "directory",
      children: [
        makeNode("Alpha", 320, { key: "alpha" }),
        makeNode("Beta", 280, { key: "beta" }),
      ],
    });
    const smallMulti = makeNode("Logs", 200, {
      key: "logs",
      kind: "directory",
      children: [
        makeNode("app.log", 120, { key: "app-log" }),
        makeNode("err.log", 80, { key: "err-log" }),
      ],
    });
    const largeSingle = makeNode("Single", 200, {
      key: "single",
      kind: "directory",
      children: [makeNode("only.bin", 200, { key: "only-bin" })],
    });

    const root = makeNode("root", 1000, {
      kind: "directory",
      children: [largeMulti, smallMulti, largeSingle],
    });

    const boxes = buildNestedTreemapLayout(root, bounds, 3);
    const usersBox = boxes.find((b) => b.node.key === "users")!;
    const logsBox = boxes.find((b) => b.node.key === "logs")!;

    expect(usersBox.isUmbrella).toBe(true);
    expect(logsBox.isUmbrella).toBe(false);

    // Non-umbrella container propagates its colorIndex to children.
    const appLogBox = boxes.find((b) => b.node.key === "app-log")!;
    const errLogBox = boxes.find((b) => b.node.key === "err-log")!;
    expect(appLogBox.colorIndex).toBe(logsBox.colorIndex);
    expect(errLogBox.colorIndex).toBe(logsBox.colorIndex);

    // Umbrella container lets depth-2 children take distinct sibling colors.
    const alphaBox = boxes.find((b) => b.node.key === "alpha")!;
    const betaBox = boxes.find((b) => b.node.key === "beta")!;
    expect(alphaBox.colorIndex).not.toBe(betaBox.colorIndex);

    // Even when >= 28% area, a directory with only 1 child is NOT an umbrella.
    const singleRoot = makeNode("single-root", 1000, {
      kind: "directory",
      children: [
        makeNode("BigSingle", 800, {
          key: "big-single",
          kind: "directory",
          children: [makeNode("huge.iso", 800, { key: "huge-iso" })],
        }),
        makeNode("Tiny", 200, { key: "tiny" }),
      ],
    });
    const singleBoxes = buildNestedTreemapLayout(singleRoot, bounds, 3);
    const bigSingleBox = singleBoxes.find((b) => b.node.key === "big-single")!;
    expect(bigSingleBox.isContainer).toBe(true);
    expect(bigSingleBox.isUmbrella).toBe(false);
  });

  it("expands up to 6 levels in Auto mode (maxDepth === 0) when boxes are large enough", () => {
    const level6 = makeNode("level6.bin", 900, { key: "l6" });
    const level5 = makeNode("level5", 920, { key: "l5", kind: "directory", children: [level6] });
    const level4 = makeNode("level4", 940, { key: "l4", kind: "directory", children: [level5] });
    const level3 = makeNode("level3", 960, { key: "l3", kind: "directory", children: [level4] });
    const level2 = makeNode("level2", 980, { key: "l2", kind: "directory", children: [level3] });
    const level1 = makeNode("level1", 1000, { key: "l1", kind: "directory", children: [level2] });
    const root = makeNode("root", 1000, { kind: "directory", children: [level1] });

    const largeBounds: Rect = { x: 0, y: 0, w: 1400, h: 900 };
    const autoBoxes = buildNestedTreemapLayout(root, largeBounds, 0);
    const maxObservedAutoDepth = Math.max(...autoBoxes.map((b) => b.depth));
    expect(maxObservedAutoDepth).toBe(6);

    const fixedDepth2 = buildNestedTreemapLayout(root, largeBounds, 2);
    expect(Math.max(...fixedDepth2.map((b) => b.depth))).toBe(2);
  });

  it("returns empty array when bounds are too small", () => {
    const root = makeNode("root", 100, {
      kind: "directory",
      children: [makeNode("a", 100, { key: "a" })],
    });
    expect(buildNestedTreemapLayout(root, { x: 0, y: 0, w: 0, h: 0 }, 2)).toEqual([]);
    expect(buildNestedTreemapLayout(root, { x: 0, y: 0, w: 10, h: 10 }, 2)).toEqual([]);
  });
});

describe("hitTestLayout", () => {
  it("returns the deepest matching child box, parent header, or null outside", () => {
    const nestedLeaf = makeNode("deep.dat", 600, { key: "deep" });
    const subDir = makeNode("sub", 600, {
      key: "sub",
      kind: "directory",
      children: [nestedLeaf],
    });
    const topDir = makeNode("top", 1000, {
      key: "top",
      kind: "directory",
      children: [subDir, makeNode("side.bin", 400, { key: "side" })],
    });
    const root = makeNode("root", 1000, {
      kind: "directory",
      children: [topDir],
    });

    const bounds: Rect = { x: 0, y: 0, w: 1000, h: 600 };
    const boxes = buildNestedTreemapLayout(root, bounds, 4);

    const deepBox = boxes.find((b) => b.node.key === "deep")!;
    const topBox = boxes.find((b) => b.node.key === "top")!;
    expect(deepBox.depth).toBe(3);

    // Center of deepest leaf returns depth-3 box, not depth-1 or depth-2 container.
    const leafHit = hitTestLayout(
      boxes,
      deepBox.rect.x + deepBox.rect.w / 2,
      deepBox.rect.y + deepBox.rect.h / 2,
    );
    expect(leafHit?.node.key).toBe("deep");

    // Top header strip of topDir returns the depth-1 container itself.
    const headerHit = hitTestLayout(
      boxes,
      topBox.rect.x + 12,
      topBox.rect.y + Math.min(10, topBox.headerHeight / 2),
    );
    expect(headerHit?.node.key).toBe("top");

    // Coordinates outside the canvas return null.
    expect(hitTestLayout(boxes, -5, -5)).toBeNull();
    expect(hitTestLayout(boxes, 2000, 2000)).toBeNull();
  });
});
