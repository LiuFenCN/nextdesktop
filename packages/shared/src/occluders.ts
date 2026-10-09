import type { OccluderRect } from "./index";

type Seg = { x1: number; x2: number };

function scaleSegs(segs: Seg[] | undefined, scale: number): Seg[] {
  if (!segs || segs.length === 0) return [];
  return segs
    .map((s) => ({ x1: s.x1 * scale, x2: s.x2 * scale }))
    .filter((s) => s.x2 - s.x1 > 2);
}

/**
 * Convert physical-pixel occluders from Rust into CSS pixels for the canvas.
 * `meta` rows carry physical screen width in `w`.
 * Window rows may include topEdges/bottomEdges (visible segments only).
 */
export function scaleOccludersToCss(
  rects: OccluderRect[],
  cssWidth: number,
  cssHeight: number,
  physicalTaskbarH?: number,
): { occluders: OccluderRect[]; taskbarHeight: number; physW: number } {
  let physW = 0;
  for (const r of rects) {
    if (r.kind === "meta") physW = Math.max(physW, r.w);
  }
  if (physW <= 0) {
    return {
      occluders: rects
        .filter((r) => r.kind === "window" && r.h > 0)
        .map((r) => ({
          ...r,
          topEdges: scaleSegs(r.topEdges ?? [{ x1: r.x, x2: r.x + r.w }], 1),
          bottomEdges: scaleSegs(r.bottomEdges ?? [{ x1: r.x, x2: r.x + r.w }], 1),
        })),
      taskbarHeight: physicalTaskbarH ?? 48,
      physW: cssWidth,
    };
  }
  const scale = cssWidth / physW;
  const out: OccluderRect[] = [];
  for (const r of rects) {
    if (r.kind === "meta" || r.kind === "taskbar") continue;
    if (r.h <= 0) continue;
    const topEdges =
      scaleSegs(r.topEdges, scale).length > 0
        ? scaleSegs(r.topEdges, scale)
        : [{ x1: r.x * scale, x2: (r.x + r.w) * scale }];
    const bottomEdges =
      scaleSegs(r.bottomEdges, scale).length > 0
        ? scaleSegs(r.bottomEdges, scale)
        : [{ x1: r.x * scale, x2: (r.x + r.w) * scale }];
    out.push({
      x: r.x * scale,
      y: r.y * scale,
      w: r.w * scale,
      h: r.h * scale,
      kind: "window",
      topEdges,
      bottomEdges,
    });
  }
  // Real taskbar height (physical px from Rust) scaled to CSS; fall back to
  // the 48px estimate only when the sampler didn't report one.
  const taskbarH = physicalTaskbarH && physicalTaskbarH > 10 ? physicalTaskbarH : 48;
  const taskbarHeight = Math.max(24, Math.min(80, taskbarH * scale));
  void cssHeight;
  return { occluders: out, taskbarHeight, physW };
}
