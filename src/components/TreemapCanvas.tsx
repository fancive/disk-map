import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { localizeNodeName, useI18n, type Messages } from "../i18n";
import type { ResolvedTheme } from "../theme";
import type { PathPurpose, TreemapColorMode, TreemapNodeView } from "../types";
import { formatBytes, formatCount, formatPercent } from "../utils/format";
import { classifyPathPurpose } from "../utils/purpose";
import { buildNestedTreemapLayout, hitTestLayout, type LayoutBox } from "../utils/squarify";

interface TreemapCanvasProps {
  root: TreemapNodeView;
  maxDepth: number;
  selectedKey: string | null;
  resolvedTheme: ResolvedTheme;
  colorMode?: TreemapColorMode;
  growthByNodeId?: Map<number, number>;
  scanning?: boolean;
  onSelect: (node: TreemapNodeView) => void;
  onDrillDown: (node: TreemapNodeView) => void;
  onContextMenuNode?: (node: TreemapNodeView, clientX: number, clientY: number) => void;
}

interface LabelColors {
  text: string;
  sub: string;
}

interface PaletteFamily extends LabelColors {
  shades: [string, string, string, string];
  border: string;
}

interface UmbrellaStyle extends LabelColors {
  fill: string;
  border: string;
}

// Curated 8-color Morandi earthy palette with clear container-vs-leaf contrast.
const LIGHT_PALETTE: PaletteFamily[] = [
  // 1. Sage green
  {
    shades: ["#D7E0D3", "#C9D6C3", "#BBCBB4", "#AEC1A6"],
    border: "#F8F6F1",
    text: "#1E251C",
    sub: "#445240",
  },
  // 2. Warm clay / terracotta
  {
    shades: ["#E3CFC2", "#D9BFAE", "#CEAE9A", "#C39E87"],
    border: "#F8F6F1",
    text: "#271E18",
    sub: "#564336",
  },
  // 3. Dusty slate blue
  {
    shades: ["#CED9E2", "#BDCDDA", "#ACC0D1", "#9CB4C8"],
    border: "#F8F6F1",
    text: "#1B232B",
    sub: "#3E4E5E",
  },
  // 4. Warm sand / ochre
  {
    shades: ["#E4DBBE", "#DAD0AC", "#CFC399", "#C4B686"],
    border: "#F8F6F1",
    text: "#252116",
    sub: "#534B34",
  },
  // 5. Seafoam teal
  {
    shades: ["#CCE0DC", "#BAD4CF", "#A8C8C2", "#96BCB5"],
    border: "#F8F6F1",
    text: "#192624",
    sub: "#3B524E",
  },
  // 6. Soft plum-rose
  {
    shades: ["#DFD0D6", "#D4C0C8", "#C8B0BA", "#BCA0AC"],
    border: "#F8F6F1",
    text: "#261E22",
    sub: "#52414A",
  },
  // 7. Muted olive
  {
    shades: ["#DBDEC7", "#CDD2B5", "#BFC6A3", "#B1B991"],
    border: "#F8F6F1",
    text: "#222519",
    sub: "#4B5038",
  },
  // 8. Soft rose-stone
  {
    shades: ["#E2CFCB", "#D7BEB9", "#CBADA7", "#BF9C95"],
    border: "#F8F6F1",
    text: "#271E1D",
    sub: "#564240",
  },
];

const LIGHT_UMBRELLA: UmbrellaStyle = {
  fill: "#EAE5DC",
  border: "#F8F6F1",
  text: "#231F1C",
  sub: "#645D54",
};

const DARK_PALETTE: PaletteFamily[] = [
  // 1. Sage green
  {
    shades: ["#2B3629", "#324030", "#3A4B37", "#435640"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
  // 2. Warm clay / terracotta
  {
    shades: ["#3E2E26", "#48362C", "#533E33", "#5E473B"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
  // 3. Dusty slate blue
  {
    shades: ["#28333D", "#2F3D49", "#374856", "#405363"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
  // 4. Warm sand / ochre
  {
    shades: ["#3B3524", "#453E2A", "#504831", "#5B5239"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
  // 5. Seafoam teal
  {
    shades: ["#243634", "#2B403E", "#334B48", "#3B5653"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
  // 6. Soft plum-rose
  {
    shades: ["#3B2E35", "#45363E", "#503E47", "#5B4751"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
  // 7. Muted olive
  {
    shades: ["#333726", "#3C412D", "#464B34", "#50563C"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
  // 8. Soft rose-stone
  {
    shades: ["#3E2D2C", "#483534", "#533D3C", "#5E4645"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C4BCB2",
  },
];

const DARK_UMBRELLA: UmbrellaStyle = {
  fill: "#292622",
  border: "#1B1916",
  text: "#EFEAE2",
  sub: "#ADA599",
};

const LIGHT_PURPOSE_PALETTE: Record<PathPurpose, PaletteFamily> = {
  rebuildable_cache: {
    shades: ["#D3E1CE", "#C4D6BE", "#B4CBAD", "#A4BF9C"],
    border: "#F8F6F1",
    text: "#1B2619",
    sub: "#3F533B",
  },
  build_output: {
    shades: ["#CBE0DC", "#B8D4CF", "#A5C8C2", "#93BCB5"],
    border: "#F8F6F1",
    text: "#182624",
    sub: "#38524E",
  },
  model_weights: {
    shades: ["#EADCB8", "#E0CE9E", "#D6C086", "#CBB26F"],
    border: "#F8F6F1",
    text: "#2A2112",
    sub: "#5B4A2A",
  },
  app_data: {
    shades: ["#E5CEC5", "#DBBEB2", "#D0AD9F", "#C59C8C"],
    border: "#F8F6F1",
    text: "#2A1E1A",
    sub: "#594139",
  },
  general: {
    shades: ["#E0DCD4", "#D5D0C6", "#CAC4B9", "#BEB8AC"],
    border: "#F8F6F1",
    text: "#24211E",
    sub: "#544F48",
  },
};

const DARK_PURPOSE_PALETTE: Record<PathPurpose, PaletteFamily> = {
  rebuildable_cache: {
    shades: ["#263625", "#2E422C", "#364E34", "#3F5B3C"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C1CBBF",
  },
  build_output: {
    shades: ["#213634", "#28413F", "#304D4A", "#385A56"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#BACBC9",
  },
  model_weights: {
    shades: ["#3E331F", "#4B3D25", "#58482B", "#665332"],
    border: "#1B1916",
    text: "#F4EFE7",
    sub: "#D3C6B0",
  },
  app_data: {
    shades: ["#3F2C27", "#4B352F", "#573E37", "#644840"],
    border: "#1B1916",
    text: "#F4EFE7",
    sub: "#D1BFB9",
  },
  general: {
    shades: ["#2D2B27", "#35322E", "#3E3A35", "#47433D"],
    border: "#1B1916",
    text: "#EDE8E0",
    sub: "#B5AEA3",
  },
};

type AgeBucket = "recent" | "warm" | "cool" | "cold";

const LIGHT_AGE_PALETTE: Record<AgeBucket, PaletteFamily> = {
  recent: {
    shades: ["#E9D6B1", "#E0C798", "#D6B880", "#CCA968"],
    border: "#F8F6F1",
    text: "#2A2011",
    sub: "#5A4728",
  },
  warm: {
    shades: ["#E4DEC8", "#DBD3B7", "#D1C7A5", "#C7BC94"],
    border: "#F8F6F1",
    text: "#252218",
    sub: "#524C37",
  },
  cool: {
    shades: ["#CFD9E1", "#BFCDD8", "#AFC1CF", "#9FB4C5"],
    border: "#F8F6F1",
    text: "#1B232B",
    sub: "#3F4F5E",
  },
  cold: {
    shades: ["#C2CCD5", "#B1BFC9", "#A0B1BD", "#8FA3B1"],
    border: "#F8F6F1",
    text: "#182129",
    sub: "#3A4956",
  },
};

const DARK_AGE_PALETTE: Record<AgeBucket, PaletteFamily> = {
  recent: {
    shades: ["#42341F", "#4F3E25", "#5D492C", "#6B5433"],
    border: "#1B1916",
    text: "#F5EFE6",
    sub: "#D4C6B1",
  },
  warm: {
    shades: ["#393527", "#433F2E", "#4E4936", "#59533E"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#C7C0B0",
  },
  cool: {
    shades: ["#27333D", "#2E3D49", "#364856", "#3F5363"],
    border: "#1B1916",
    text: "#F2EDE6",
    sub: "#BAC5CF",
  },
  cold: {
    shades: ["#212B35", "#273440", "#2F3E4C", "#374858"],
    border: "#1B1916",
    text: "#EFEAE2",
    sub: "#B0BDC8",
  },
};

type GrowthBucket = "growHigh" | "growMid" | "growLow" | "shrunk" | "neutral";

const LIGHT_GROWTH_PALETTE: Record<GrowthBucket, PaletteFamily> = {
  growHigh: {
    shades: ["#E5B2A0", "#DC9F8B", "#D38C76", "#C97A62"],
    border: "#F8F6F1",
    text: "#2A1813",
    sub: "#5B3429",
  },
  growMid: {
    shades: ["#EAC9B7", "#E2B9A3", "#D9A88F", "#D0987B"],
    border: "#F8F6F1",
    text: "#2A1D16",
    sub: "#5C4032",
  },
  growLow: {
    shades: ["#ECDCBE", "#E4CFA9", "#DBC295", "#D2B581"],
    border: "#F8F6F1",
    text: "#282114",
    sub: "#57492E",
  },
  shrunk: {
    shades: ["#D1E1CF", "#C0D6BD", "#AFCBAC", "#9EC09B"],
    border: "#F8F6F1",
    text: "#192618",
    sub: "#3B5439",
  },
  neutral: {
    shades: ["#E4E0D8", "#DAD5CC", "#CFCAC0", "#C5BFB4"],
    border: "#F8F6F1",
    text: "#262320",
    sub: "#5B554E",
  },
};

const DARK_GROWTH_PALETTE: Record<GrowthBucket, PaletteFamily> = {
  growHigh: {
    shades: ["#542E24", "#62352A", "#713E31", "#804738"],
    border: "#1B1916",
    text: "#F8F1EA",
    sub: "#E0C3B9",
  },
  growMid: {
    shades: ["#452F25", "#51382C", "#5E4133", "#6B4B3B"],
    border: "#1B1916",
    text: "#F6EFE8",
    sub: "#D6C1B6",
  },
  growLow: {
    shades: ["#3E3422", "#493D28", "#55472F", "#615136"],
    border: "#1B1916",
    text: "#F4EFE6",
    sub: "#CEC3AF",
  },
  shrunk: {
    shades: ["#243625", "#2B412D", "#334D35", "#3B593D"],
    border: "#1B1916",
    text: "#F1ECE5",
    sub: "#BCCEBD",
  },
  neutral: {
    shades: ["#2A2825", "#322F2B", "#3A3732", "#433F3A"],
    border: "#1B1916",
    text: "#E8E3DB",
    sub: "#A8A196",
  },
};

function resolveAgeBucket(mtimeSecs: number, nowSecs: number): AgeBucket {
  if (!mtimeSecs || mtimeSecs <= 0) return "cold";
  const ageDays = Math.max(0, (nowSecs - mtimeSecs) / 86400);
  if (ageDays <= 7) return "recent";
  if (ageDays <= 90) return "warm";
  if (ageDays <= 365) return "cool";
  return "cold";
}

function resolveGrowthBucket(
  node: TreemapNodeView,
  growthByNodeId: Map<number, number> | undefined,
  maxPositiveDelta: number,
): GrowthBucket {
  if (!growthByNodeId || node.node_id === null) return "neutral";
  const delta = growthByNodeId.get(node.node_id);
  if (delta === undefined || delta === 0) return "neutral";
  if (delta < 0) return "shrunk";
  const ratio = maxPositiveDelta > 0 ? delta / maxPositiveDelta : 1;
  if (ratio >= 0.45) return "growHigh";
  if (ratio >= 0.15) return "growMid";
  return "growLow";
}

const FONT_STACK = '-apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", sans-serif';

export function TreemapCanvas({
  root,
  maxDepth,
  selectedKey,
  resolvedTheme,
  colorMode = "branch",
  growthByNodeId,
  scanning = false,
  onSelect,
  onDrillDown,
  onContextMenuNode,
}: TreemapCanvasProps) {
  const { locale, messages } = useI18n();
  const containerRef = useRef<HTMLDivElement>(null);
  const baseCanvasRef = useRef<HTMLCanvasElement>(null);
  const overlayCanvasRef = useRef<HTMLCanvasElement>(null);
  const tooltipRef = useRef<HTMLDivElement | null>(null);
  const cursorPosRef = useRef({ x: 0, y: 0 });
  const [size, setSize] = useState({ width: 820, height: 480 });
  const [hoveredBox, setHoveredBox] = useState<LayoutBox | null>(null);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect && rect.width > 10 && rect.height > 10) {
        setSize({
          width: Math.floor(rect.width),
          height: Math.floor(rect.height),
        });
      }
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const boxes = useMemo(() => {
    return buildNestedTreemapLayout(
      root,
      { x: 6, y: 6, w: Math.max(0, size.width - 12), h: Math.max(0, size.height - 12) },
      maxDepth,
    );
  }, [root, maxDepth, size.width, size.height]);

  // Draw shallow-to-deep so child rectangles paint cleanly inside parent containers.
  const orderedBoxes = useMemo(() => [...boxes].sort((a, b) => a.depth - b.depth), [boxes]);
  const hoveredKey = hoveredBox?.node.key ?? null;

  const maxPositiveGrowth = useMemo(() => {
    if (!growthByNodeId || growthByNodeId.size === 0) return 0;
    let maxVal = 0;
    for (const delta of growthByNodeId.values()) {
      if (delta > maxVal) maxVal = delta;
    }
    return maxVal;
  }, [growthByNodeId]);

  // Static base layer: background, rectangles, borders, and labels.
  useEffect(() => {
    const canvas = baseCanvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    syncCanvasSize(canvas, size.width, size.height, dpr);

    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const isDark = resolvedTheme === "dark";
    const activePalette = isDark ? DARK_PALETTE : LIGHT_PALETTE;
    const purposePalette = isDark ? DARK_PURPOSE_PALETTE : LIGHT_PURPOSE_PALETTE;
    const agePalette = isDark ? DARK_AGE_PALETTE : LIGHT_AGE_PALETTE;
    const growthPalette = isDark ? DARK_GROWTH_PALETTE : LIGHT_GROWTH_PALETTE;
    const umbrellaStyle = isDark ? DARK_UMBRELLA : LIGHT_UMBRELLA;
    const nowSecs = Math.floor(Date.now() / 1000);

    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, size.width, size.height);
    ctx.fillStyle = isDark ? "#1E1C19" : "#F7F5F0";
    drawRoundedRect(ctx, 0, 0, size.width, size.height, 8);
    ctx.fill();

    for (const box of orderedBoxes) {
      const { x, y, w, h } = box.rect;

      let fill: string;
      let border: string;
      let labelColors: LabelColors;

      if (box.isUmbrella) {
        fill = umbrellaStyle.fill;
        border = umbrellaStyle.border;
        labelColors = umbrellaStyle;
      } else {
        let palette: PaletteFamily;
        if (colorMode === "purpose") {
          const purpose: PathPurpose =
            box.node.kind === "summary"
              ? "general"
              : (box.node.purpose ?? classifyPathPurpose(box.node.path));
          palette = purposePalette[purpose];
        } else if (colorMode === "age") {
          const bucket = resolveAgeBucket(box.node.mtime_secs, nowSecs);
          palette = agePalette[bucket];
        } else if (colorMode === "growth") {
          const bucket = resolveGrowthBucket(box.node, growthByNodeId, maxPositiveGrowth);
          palette = growthPalette[bucket];
        } else {
          palette = activePalette[box.colorIndex % activePalette.length];
        }
        const shadeIdx = box.isContainer
          ? Math.max(0, Math.min(box.depth - 1, palette.shades.length - 2))
          : Math.max(1, Math.min(box.depth, palette.shades.length - 1));
        fill =
          box.node.kind === "summary" || box.node.aggregated
            ? palette.shades[Math.min(shadeIdx + 1, palette.shades.length - 1)]
            : palette.shades[shadeIdx];
        border = palette.border;
        labelColors = palette;
      }

      const radius = box.depth === 1 ? 6 : box.depth <= 3 ? 4 : 3;
      drawRoundedRect(ctx, x, y, w, h, radius);
      ctx.fillStyle = fill;
      ctx.fill();

      // Crisp inner light separator border
      drawRoundedRect(ctx, x + 0.5, y + 0.5, Math.max(0, w - 1), Math.max(0, h - 1), radius);
      ctx.lineWidth = box.depth === 1 ? 1.2 : box.depth <= 3 ? 1 : 0.85;
      ctx.strokeStyle = border;
      ctx.stroke();

      // Label rendering
      ctx.save();
      drawRoundedRect(
        ctx,
        x + 1,
        y + 1,
        Math.max(0, w - 2),
        Math.max(0, h - 2),
        Math.max(1, radius - 1),
      );
      ctx.clip();

      if (box.isContainer) {
        // Compact header strip on container top edge: "FolderName  15 GB"
        const padX = box.depth <= 2 ? 8 : 6;
        const sizeLabel = formatBytes(box.node.allocated_bytes);
        const fontSize = box.depth === 1 ? 12.5 : box.depth === 2 ? 11.75 : 11;
        ctx.font = `400 ${fontSize - 0.5}px ${FONT_STACK}`;
        const sizeWidth = ctx.measureText(sizeLabel).width;
        const availNameW = w - padX * 2 - sizeWidth - 8;

        if (availNameW > 24) {
          const textY = y + box.headerHeight * 0.69;
          const nameWidth = drawNodeLabel(
            ctx,
            box.node,
            messages,
            x + padX,
            textY,
            availNameW,
            fontSize,
            labelColors,
          );

          ctx.font = `400 ${fontSize - 0.5}px ${FONT_STACK}`;
          ctx.fillStyle = labelColors.sub;
          ctx.fillText(sizeLabel, x + padX + nameWidth + 7, textY);
        }
      } else if (w >= 46 && h >= 28) {
        // Leaf block: title + size stacked cleanly inside the rectangle
        const padX = box.depth <= 3 ? 10 : 8;
        const padY = box.depth <= 3 ? 12 : 9;
        const titleSize = w >= 120 && h >= 64 ? 13.5 : box.depth >= 4 ? 11.25 : 12;
        const sizeFontSize = titleSize - 1;

        const startY = h >= 88 ? y + h * 0.44 : y + padY + titleSize * 0.85;
        drawNodeLabel(
          ctx,
          box.node,
          messages,
          x + padX,
          startY,
          w - padX * 2,
          titleSize,
          labelColors,
        );

        if (h >= 42) {
          ctx.font = `400 ${sizeFontSize}px ${FONT_STACK}`;
          ctx.fillStyle = labelColors.sub;
          const sizeStr = formatBytes(box.node.allocated_bytes);
          ctx.fillText(fitText(ctx, sizeStr, w - padX * 2), x + padX, startY + titleSize + 5);
        }
      }

      ctx.restore();
    }

    ctx.restore();
  }, [orderedBoxes, messages, resolvedTheme, colorMode, growthByNodeId, maxPositiveGrowth, size.width, size.height]);

  // Interactive overlay layer: hover tint and selected frame only.
  useEffect(() => {
    const canvas = overlayCanvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    syncCanvasSize(canvas, size.width, size.height, dpr);

    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const isDark = resolvedTheme === "dark";

    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, size.width, size.height);

    if (hoveredKey && hoveredKey !== selectedKey) {
      const hovered = boxes.find((b) => b.node.key === hoveredKey);
      if (hovered) {
        const { x, y, w, h } = hovered.rect;
        const radius = hovered.depth === 1 ? 6 : hovered.depth <= 3 ? 4 : 3;
        drawRoundedRect(ctx, x, y, w, h, radius);
        ctx.fillStyle = isDark ? "rgba(255, 255, 255, 0.09)" : "rgba(255, 255, 255, 0.16)";
        ctx.fill();
      }
    }

    // Draw selected frame on top so it's never occluded by sibling borders.
    if (selectedKey) {
      const selected = boxes.find((b) => b.node.key === selectedKey);
      if (selected) {
        const { x, y, w, h } = selected.rect;
        const radius = selected.depth === 1 ? 6 : selected.depth <= 3 ? 4 : 3;
        drawRoundedRect(ctx, x + 1, y + 1, Math.max(0, w - 2), Math.max(0, h - 2), radius);
        ctx.lineWidth = 2;
        ctx.strokeStyle = isDark ? "#F2EDE6" : "#1E1B18";
        ctx.stroke();
      }
    }

    ctx.restore();
  }, [boxes, hoveredKey, selectedKey, resolvedTheme, size.width, size.height]);

  // Synchronously position tooltip on initial mount or when hovered tile / viewport changes.
  useLayoutEffect(() => {
    const tip = tooltipRef.current;
    if (!hoveredBox || !tip) return;
    const { tx, ty } = computeTooltipCoords(
      cursorPosRef.current.x,
      cursorPosRef.current.y,
      hoveredBox,
      size.width,
      size.height,
    );
    tip.style.transform = `translate3d(${tx}px, ${ty}px, 0)`;
  }, [hoveredBox, size.width, size.height]);

  function locateEvent(e: React.MouseEvent<HTMLCanvasElement>): {
    x: number;
    y: number;
    hit: LayoutBox | null;
  } {
    const rect = e.currentTarget.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    cursorPosRef.current = { x, y };
    return { x, y, hit: hitTestLayout(boxes, x, y) };
  }

  return (
    <div className={`treemap-stage${scanning ? " is-scanning" : ""}`} ref={containerRef}>
      {root.children.length === 0 ? (
        <div className="treemap-empty">{messages.treemap.empty}</div>
      ) : (
        <>
          <canvas
            ref={baseCanvasRef}
            className="treemap-canvas"
            onMouseMove={(e) => {
              const { x, y, hit } = locateEvent(e);
              if (hit && tooltipRef.current) {
                const { tx, ty } = computeTooltipCoords(x, y, hit, size.width, size.height);
                tooltipRef.current.style.transform = `translate3d(${tx}px, ${ty}px, 0)`;
              }
              setHoveredBox((prev) => (prev?.node.key === hit?.node.key ? prev : hit));
            }}
            onMouseLeave={() => setHoveredBox(null)}
            onClick={(e) => {
              const { hit } = locateEvent(e);
              if (hit) onSelect(hit.node);
            }}
            onDoubleClick={(e) => {
              const { hit } = locateEvent(e);
              if (hit && hit.node.kind === "directory" && hit.node.node_id !== null) {
                onDrillDown(hit.node);
              }
            }}
            onContextMenu={(e) => {
              if (!onContextMenuNode) return;
              const { hit } = locateEvent(e);
              if (hit) {
                e.preventDefault();
                onContextMenuNode(hit.node, e.clientX, e.clientY);
              }
            }}
          />
          <canvas
            ref={overlayCanvasRef}
            className="treemap-canvas treemap-canvas-overlay"
            aria-hidden="true"
          />

          {hoveredBox && (() => {
            const folded = hoveredBox.node.folded_segments;
            const isFolded = Boolean(folded && folded.length > 1);
            const growthDelta =
              colorMode === "growth" && hoveredBox.node.node_id !== null
                ? growthByNodeId?.get(hoveredBox.node.node_id)
                : undefined;
            const hoveredPurpose =
              colorMode === "purpose" && hoveredBox.node.kind !== "summary"
                ? (hoveredBox.node.purpose ?? classifyPathPurpose(hoveredBox.node.path))
                : null;
            return (
              <div ref={tooltipRef} className="treemap-tooltip">
                <div className="tooltip-name">
                  {isFolded && folded ? (
                    <>
                      {folded.map((seg, idx) => (
                        <span key={`${seg}-${idx}`}>
                          {idx > 0 && <span className="tooltip-sep"> / </span>}
                          {seg}
                        </span>
                      ))}
                      {hoveredBox.node.kind === "directory" && hoveredBox.node.aggregated && (
                        <span className="tooltip-sep"> · {messages.summary.suffix}</span>
                      )}
                    </>
                  ) : (
                    localizeNodeName(hoveredBox.node, messages)
                  )}
                </div>
                <div className="tooltip-meta">
                  <span>{formatBytes(hoveredBox.node.allocated_bytes)}</span>
                  <span>{formatPercent(hoveredBox.node.allocated_bytes, root.allocated_bytes)}</span>
                  <span>
                    {messages.treemap.fileCount(
                      formatCount(hoveredBox.node.file_count, locale),
                      hoveredBox.node.file_count,
                    )}
                  </span>
                </div>
                {hoveredPurpose && (
                  <div className="tooltip-folded">
                    {messages.purpose[hoveredPurpose].label}
                  </div>
                )}
                {growthDelta !== undefined && growthDelta !== 0 && (
                  <div className="tooltip-folded">
                    {messages.treemap.growthTooltip(
                      `${growthDelta > 0 ? "+" : "-"}${formatBytes(Math.abs(growthDelta))}`,
                    )}
                  </div>
                )}
                {isFolded && folded && (
                  <div className="tooltip-folded">
                    {messages.treemap.foldedHint(folded.length, hoveredBox.node.path)}
                  </div>
                )}
              </div>
            );
          })()}
        </>
      )}
    </div>
  );
}

function syncCanvasSize(canvas: HTMLCanvasElement, width: number, height: number, dpr: number) {
  const targetW = Math.max(1, Math.floor(width * dpr));
  const targetH = Math.max(1, Math.floor(height * dpr));
  if (canvas.width !== targetW) {
    canvas.width = targetW;
  }
  if (canvas.height !== targetH) {
    canvas.height = targetH;
  }
  const styleW = `${width}px`;
  const styleH = `${height}px`;
  if (canvas.style.width !== styleW) {
    canvas.style.width = styleW;
  }
  if (canvas.style.height !== styleH) {
    canvas.style.height = styleH;
  }
}

function computeTooltipCoords(
  x: number,
  y: number,
  box: LayoutBox,
  stageWidth: number,
  stageHeight: number,
): { tx: number; ty: number } {
  const folded = box.node.folded_segments;
  const isFolded = Boolean(folded && folded.length > 1);
  const tooltipMaxW = isFolded ? 310 : 250;
  const tooltipEstH = isFolded ? 116 : 86;
  return {
    tx: Math.min(x + 14, Math.max(12, stageWidth - tooltipMaxW)),
    ty: Math.min(y + 14, Math.max(12, stageHeight - tooltipEstH)),
  };
}

function drawRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.lineTo(x + w - radius, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + radius);
  ctx.lineTo(x + w, y + h - radius);
  ctx.quadraticCurveTo(x + w, y + h, x + w - radius, y + h);
  ctx.lineTo(x + radius, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - radius);
  ctx.lineTo(x, y + radius);
  ctx.quadraticCurveTo(x, y, x + radius, y);
  ctx.closePath();
}

function drawNodeLabel(
  ctx: CanvasRenderingContext2D,
  node: TreemapNodeView,
  messages: Messages,
  x: number,
  y: number,
  maxWidth: number,
  fontSize: number,
  palette: LabelColors,
): number {
  const boldFont = `600 ${fontSize}px ${FONT_STACK}`;
  const sepFont = `400 ${Math.max(10, fontSize - 0.5)}px ${FONT_STACK}`;

  ctx.font = boldFont;
  const isFolded = Boolean(node.folded_segments && node.folded_segments.length > 1);

  if (!isFolded) {
    const fitted = fitText(ctx, localizeNodeName(node, messages), maxWidth);
    ctx.fillStyle = palette.text;
    ctx.fillText(fitted, x, y);
    return ctx.measureText(fitted).width;
  }

  const baseChain = node.folded_segments!.join(" / ");
  const fullChain =
    node.kind === "directory" && node.aggregated
      ? `${baseChain} · ${messages.summary.suffix}`
      : baseChain;
  const fitted = fitText(ctx, fullChain, maxWidth);
  const parts = fitted.split(" / ");
  let cursorX = x;

  parts.forEach((part, idx) => {
    if (idx > 0) {
      ctx.font = sepFont;
      ctx.fillStyle = palette.sub;
      const sep = " / ";
      ctx.fillText(sep, cursorX, y);
      cursorX += ctx.measureText(sep).width;
    }
    ctx.font = boldFont;
    ctx.fillStyle = palette.text;
    ctx.fillText(part, cursorX, y);
    cursorX += ctx.measureText(part).width;
  });

  return cursorX - x;
}

function fitText(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string {
  if (maxWidth <= 8) return "";
  if (ctx.measureText(text).width <= maxWidth) return text;
  const ellipsis = "…";
  const ellipsisW = ctx.measureText(ellipsis).width;
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (ctx.measureText(text.slice(0, mid)).width + ellipsisW <= maxWidth) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }
  return lo > 0 ? text.slice(0, lo) + ellipsis : "";
}
