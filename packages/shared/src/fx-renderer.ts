import type { FxConfig, OccluderRect } from "./index";
import { isSpecialFx } from "./index";

export type FxParticle = {
  x: number;
  y: number;
  z: number;
  vx: number;
  vy: number;
  seed: number;
};

export type FxFish = {
  x: number;
  y: number;
  vx: number;
  size: number;
  hue: number;
  phase: number;
};

export type FxDrip = {
  x: number;
  y: number;
  vx: number;
  vy: number;
  life: number;
};

export type FxQualityBudget = {
  maxParticles: number;
  fps: number;
};

export const FX_QUALITY: Record<FxConfig["quality"], FxQualityBudget> = {
  battery: { maxParticles: 400, fps: 30 },
  balanced: { maxParticles: 900, fps: 60 },
  high: { maxParticles: 1800, fps: 60 },
};

export type FxDrawState = {
  particles: FxParticle[];
  flashes: number[];
  waterLevel: number;
  fish: FxFish[];
  fishSpawned: boolean;
  drips: FxDrip[];
  splashT: number;
};

export function createFxDrawState(): FxDrawState {
  return {
    particles: [],
    flashes: [],
    waterLevel: 0,
    fish: [],
    fishSpawned: false,
    drips: [],
    splashT: 0,
  };
}

export function spawnFxParticles(
  count: number,
  w: number,
  h: number,
): FxParticle[] {
  const list: FxParticle[] = [];
  for (let i = 0; i < count; i += 1) {
    list.push({
      x: Math.random() * w,
      y: Math.random() * h,
      z: Math.random(),
      vx: 0,
      vy: 0,
      seed: Math.random(),
    });
  }
  return list;
}

export function effectiveIntensity(cfg: FxConfig): number {
  if (cfg.paused) return 0;
  const p = cfg.preset;
  if (p === "clear") return 0;
  if (p === "cloudy") return Math.max(cfg.intensity, 0.25);
  if (p === "fog" || p === "frost") return Math.max(cfg.intensity, 0.55);
  if (p === "sandstorm" || p === "wind" || p === "leaves") return Math.max(cfg.intensity, 0.6);
  if (p === "fireflies" || p === "aurora" || p === "rainbow") return Math.max(cfg.intensity, 0.55);
  return Math.max(cfg.intensity, 0.55);
}

export function demoIntensityFor(preset: FxConfig["preset"]): number {
  switch (preset) {
    case "clear":
      return 0;
    case "cloudy":
      return 0.2;
    case "fog":
    case "frost":
      return 0.5;
    case "drizzle":
      return 0.45;
    case "rain":
    case "shower":
      return 0.75;
    case "snow":
    case "snow_shower":
      return 0.7;
    case "thunder":
    case "hail":
      return 0.9;
    case "sandstorm":
      return 0.7;
    case "wind":
      return 0.55;
    case "rainbow":
      return 0.4;
    case "leaves":
      return 0.5;
    case "fireflies":
    case "aurora":
      return 0.45;
    default:
      return 0.7;
  }
}

function inRect(x: number, y: number, r: OccluderRect): boolean {
  return x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
}

function onVisibleTopEdge(x: number, r: OccluderRect, slack = 6): boolean {
  const segs = r.topEdges?.length
    ? r.topEdges
    : [{ x1: r.x, x2: r.x + r.w }];
  for (const s of segs) {
    if (x >= s.x1 - slack && x <= s.x2 + slack) return true;
  }
  return false;
}

function hitsOccluder(
  x: number,
  y: number,
  occluders: OccluderRect[] | undefined,
): boolean {
  if (!occluders || occluders.length === 0) return false;
  for (const r of occluders) {
    if (r.kind && r.kind !== "window" && r.kind !== "box") continue;
    if (inRect(x, y, r)) return true;
  }
  return false;
}

/** Exclude window interiors from free-fall rain (evenodd clip). */
function clipOutWindows(
  ctx: CanvasRenderingContext2D,
  w: number,
  h: number,
  occluders: OccluderRect[],
): void {
  ctx.beginPath();
  ctx.rect(0, 0, w, h);
  for (const r of occluders) {
    if (r.w < 4 || r.h < 4) continue;
    ctx.rect(r.x, r.y, r.w, r.h);
  }
  ctx.clip("evenodd");
}

function spawnFish(w: number, waterTop: number, waterBottom: number): FxFish[] {
  const n = 3 + Math.floor(Math.random() * 3);
  const fish: FxFish[] = [];
  for (let i = 0; i < n; i += 1) {
    fish.push({
      x: Math.random() * w,
      y: waterTop + 6 + Math.random() * Math.max(8, waterBottom - waterTop - 12),
      vx: (Math.random() > 0.5 ? 1 : -1) * (16 + Math.random() * 24),
      size: 7 + Math.random() * 9,
      hue: Math.random() * 60 + 20,
      phase: Math.random() * Math.PI * 2,
    });
  }
  return fish;
}

function drawFish(
  ctx: CanvasRenderingContext2D,
  f: FxFish,
  now: number,
  waterTop: number,
  waterBottom: number,
): void {
  const bob = Math.sin(now / 700 + f.phase) * 2;
  const y = Math.min(waterBottom - 4, Math.max(waterTop + 6, f.y + bob));
  const s = f.size;
  const dir = f.vx >= 0 ? 1 : -1;
  ctx.save();
  ctx.translate(f.x, y);
  ctx.scale(dir, 1);
  ctx.beginPath();
  ctx.fillStyle = `hsla(${f.hue}, 75%, 62%, 0.85)`;
  ctx.ellipse(0, 0, s, s * 0.45, 0, 0, Math.PI * 2);
  ctx.fill();
  ctx.beginPath();
  ctx.fillStyle = `hsla(${f.hue}, 70%, 50%, 0.75)`;
  ctx.moveTo(-s * 0.7, 0);
  ctx.lineTo(-s * 1.35, -s * 0.45);
  ctx.lineTo(-s * 1.35, s * 0.45);
  ctx.closePath();
  ctx.fill();
  ctx.beginPath();
  ctx.fillStyle = "rgba(20,30,40,0.9)";
  ctx.arc(s * 0.45, -s * 0.08, Math.max(1.2, s * 0.12), 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

function drawTaskbarPuddle(
  ctx: CanvasRenderingContext2D,
  state: FxDrawState,
  cfg: FxConfig,
  dt: number,
  now: number,
  w: number,
  h: number,
): { waterTop: number; waterBottom: number } {
  const immersive = cfg.overlayMode === "immersive";
  const intensity = effectiveIntensity(cfg);
  const isRain =
    cfg.preset === "rain" ||
    cfg.preset === "shower" ||
    cfg.preset === "drizzle" ||
    cfg.preset === "thunder";

  const taskbarH = Math.max(24, Math.min(cfg.taskbarHeight ?? 48, h * 0.12));

  if (immersive && isRain && !cfg.paused && intensity > 0.05) {
    state.waterLevel = Math.min(1, state.waterLevel + dt * intensity * 0.08);
  } else {
    state.waterLevel = Math.max(0, state.waterLevel - dt * 0.03);
  }

  const waterBottom = h;
  const waterH = state.waterLevel * taskbarH;
  const waterTop = h - waterH;
  if (waterH < 1) {
    state.fish = [];
    state.fishSpawned = false;
    return { waterTop: h, waterBottom: h };
  }

  const grad = ctx.createLinearGradient(0, waterTop, 0, waterBottom);
  grad.addColorStop(0, "rgba(90, 140, 200, 0.4)");
  grad.addColorStop(0.5, "rgba(40, 90, 160, 0.58)");
  grad.addColorStop(1, "rgba(20, 50, 100, 0.75)");
  ctx.fillStyle = grad;
  ctx.beginPath();
  ctx.moveTo(0, waterBottom);
  ctx.lineTo(0, waterTop + 3);
  const waves = Math.floor(w / 36) + 2;
  for (let i = 0; i <= waves; i += 1) {
    const x = (i / waves) * w;
    const yy = waterTop + Math.sin(now / 450 + i) * 2;
    ctx.lineTo(x, yy);
  }
  ctx.lineTo(w, waterBottom);
  ctx.closePath();
  ctx.fill();

  if (state.waterLevel > 0.4 && !state.fishSpawned && waterH > 16) {
    state.fish = spawnFish(w, waterTop + 2, waterBottom - 2);
    state.fishSpawned = true;
  }
  if (state.waterLevel < 0.12) {
    state.fish = [];
    state.fishSpawned = false;
  }
  for (const f of state.fish) {
    f.x += f.vx * dt;
    if (f.x > w + 16) f.x = -16;
    if (f.x < -16) f.x = w + 16;
    drawFish(ctx, f, now, waterTop + 2, waterBottom - 4);
  }

  return { waterTop, waterBottom };
}

function drawImmersiveEdges(
  ctx: CanvasRenderingContext2D,
  state: FxDrawState,
  cfg: FxConfig,
  dt: number,
  w: number,
  h: number,
  occluders: OccluderRect[],
): void {
  const intensity = effectiveIntensity(cfg);
  if (intensity <= 0.05 || cfg.paused) return;

  for (const r of occluders) {
    if (r.w < 8 || r.h < 8) continue;

    // --- top edge: water film glints + splash arcs + bouncing droplets ---
    const topSegs = r.topEdges?.length
      ? r.topEdges
      : [{ x1: r.x, x2: r.x + r.w }];
    for (const seg of topSegs) {
      const segW = Math.max(1, seg.x2 - seg.x1);
      const slotW = 42;
      const slots = Math.max(2, Math.floor(segW / slotW));
      for (let i = 0; i < slots; i += 1) {
        const sx = seg.x1 + (i / slots) * segW;
        // flickering water film along the edge
        if (Math.random() < dt * intensity * 3) {
          ctx.strokeStyle = `rgba(210, 232, 255, ${0.22 + Math.random() * 0.36})`;
          ctx.lineWidth = 1.6;
          ctx.beginPath();
          ctx.moveTo(sx, r.y + 0.5);
          ctx.lineTo(sx + 6 + Math.random() * 16, r.y + 0.5);
          ctx.stroke();
        }
        // splash arc + bouncing droplets
        if (Math.random() < dt * intensity * 7) {
          const x = sx + Math.random() * (segW / slots);
          const rad = 2.5 + Math.random() * 4.5;
          ctx.strokeStyle = "rgba(205, 228, 255, 0.85)";
          ctx.lineWidth = 1.4;
          ctx.beginPath();
          ctx.arc(x, r.y, rad, Math.PI, Math.PI * 2);
          ctx.stroke();
          const drops = 2 + Math.floor(Math.random() * 3);
          for (let k = 0; k < drops; k += 1) {
            state.drips.push({
              x,
              y: r.y,
              vx: (Math.random() - 0.5) * 140,
              vy: -(70 + Math.random() * 110),
              life: 0.25 + Math.random() * 0.35,
            });
          }
        }
      }
    }

    // --- bottom edge: gravity drips falling off the window ---
    const botSegs = r.bottomEdges?.length
      ? r.bottomEdges
      : [{ x1: r.x, x2: r.x + r.w }];
    for (const seg of botSegs) {
      const segW = Math.max(1, seg.x2 - seg.x1);
      const dripN = Math.max(1, Math.floor((segW / 90) * intensity));
      for (let i = 0; i < dripN; i += 1) {
        if (Math.random() < dt * intensity * 2.5) {
          state.drips.push({
            x: seg.x1 + Math.random() * segW,
            y: r.y + r.h,
            vx: 0,
            vy: 60 + Math.random() * 100,
            life: 0.7 + Math.random() * 0.7,
          });
        }
      }
    }
  }

  const next: FxDrip[] = [];
  for (const d of state.drips) {
    d.vy += 380 * dt;
    d.x += d.vx * dt;
    d.y += d.vy * dt;
    d.life -= dt;
    if (d.life <= 0 || d.y > h + 8) continue;
    if (hitsOccluder(d.x, d.y, occluders)) continue;
    next.push(d);
    ctx.strokeStyle = "rgba(170, 205, 255, 0.8)";
    ctx.lineWidth = 1.3;
    ctx.beginPath();
    ctx.moveTo(d.x, d.y);
    ctx.lineTo(d.x - d.vx * 0.02, d.y - Math.min(6, d.vy * 0.02));
    ctx.stroke();
  }
  if (next.length > 420) next.length = 420;
  state.drips = next;
}

export function drawFxFrame(
  ctx: CanvasRenderingContext2D,
  cfg: FxConfig,
  state: FxDrawState,
  dt: number,
  now: number,
  w: number,
  h: number,
): void {
  ctx.clearRect(0, 0, w, h);

  // Special-FX schedule: outside the window the layer renders nothing.
  if (
    isSpecialFx(cfg.preset) &&
    cfg.scheduleStart &&
    cfg.scheduleEnd
  ) {
    const [sh, sm] = cfg.scheduleStart.split(":").map(Number);
    const [eh, em] = cfg.scheduleEnd.split(":").map(Number);
    const d = new Date();
    const cur = d.getHours() * 60 + d.getMinutes();
    const s = (sh || 0) * 60 + (sm || 0);
    const e = (eh || 0) * 60 + (em || 0);
    const inWindow = s <= e ? cur >= s && cur < e : cur >= s || cur < e;
    if (!inWindow) {
      state.particles = [];
      state.flashes = [];
      state.drips = [];
      return;
    }
  }

  const intensity = effectiveIntensity(cfg);
  const immersive = cfg.overlayMode === "immersive";
  const occluders = (cfg.occluders ?? []).filter(
    (r) => !r.kind || r.kind === "window" || r.kind === "box",
  );
  // Boxes live in THIS window, painted above the canvas: digging holes for them
  // would leave rain-free rectangles showing through their own glass. Only real
  // app windows get clipped out; boxes still get splashes and bounces.
  const windowRects = occluders.filter((r) => r.kind !== "box");
  const hasSplashTargets = immersive && occluders.length > 0;

  const pool = drawTaskbarPuddle(ctx, state, cfg, dt, now, w, h);

  if (hasSplashTargets) {
    drawImmersiveEdges(ctx, state, cfg, dt, w, h, occluders);
  }

  if (intensity <= 0.01) {
    state.particles = [];
    state.flashes = [];
    return;
  }

  const budget = FX_QUALITY[cfg.quality] ?? FX_QUALITY.balanced;
  const wind =
    (cfg.windSpeedKmh / 40) * Math.cos((cfg.windDeg * Math.PI) / 180);
  const target = Math.max(24, Math.floor(budget.maxParticles * intensity));
  if (state.particles.length < target) {
    state.particles = state.particles.concat(
      spawnFxParticles(target - state.particles.length, w, h),
    );
  } else if (state.particles.length > target) {
    state.particles.length = target;
  }

  ctx.save();
  if (windowRects.length > 0) {
    clipOutWindows(ctx, w, h, windowRects);
  }

  const preset = cfg.preset;
  const isSnow = preset === "snow" || preset === "snow_shower";
  const isRain =
    preset === "rain" ||
    preset === "shower" ||
    preset === "drizzle" ||
    preset === "thunder" ||
    preset === "hail";
  const isSpecial =
    preset === "sandstorm" ||
    preset === "wind" ||
    preset === "leaves" ||
    preset === "fireflies" ||
    preset === "aurora" ||
    preset === "rainbow" ||
    preset === "frost";

  // Atmospheric / special FX — always visible enough on desktop
  if (preset === "fog" || preset === "frost") {
    ctx.save();
    if (windowRects.length > 0) clipOutWindows(ctx, w, h, windowRects);
    if (preset === "frost") {
      const a = 0.18 + intensity * 0.12;
      ctx.fillStyle = `rgba(200, 210, 220, ${a})`;
      ctx.fillRect(0, 0, w, h);
      const n = Math.floor(60 + intensity * 80);
      for (let i = 0; i < n; i += 1) {
        const x = Math.random() * w;
        const y = Math.random() * h;
        ctx.strokeStyle = "rgba(230,240,255,0.55)";
        ctx.lineWidth = 1.4;
        ctx.beginPath();
        for (let k = 0; k < 6; k += 1) {
          const ang = (k / 6) * Math.PI * 2;
          ctx.moveTo(x, y);
          ctx.lineTo(x + Math.cos(ang) * 7, y + Math.sin(ang) * 7);
        }
        ctx.stroke();
      }
    } else {
      // Drifting translucent bands — reads as rolling fog instead of a
      // flat gray wash.
      for (let i = 0; i < 4; i += 1) {
        const yy = ((now * (0.006 + i * 0.004) * (30 + i * 12)) % (h + 260)) - 130;
        const g = ctx.createLinearGradient(0, yy - 95, 0, yy + 95);
        g.addColorStop(0, "rgba(204, 212, 224, 0)");
        g.addColorStop(0.5, `rgba(204, 212, 224, ${0.05 + intensity * 0.1})`);
        g.addColorStop(1, "rgba(204, 212, 224, 0)");
        ctx.fillStyle = g;
        ctx.fillRect(0, yy - 95, w, 190);
      }
    }
    ctx.restore();
  }

  if (preset === "cloudy") {
    ctx.save();
    if (windowRects.length > 0) clipOutWindows(ctx, w, h, windowRects);
    for (let i = 0; i < 9; i += 1) {
      const cx = ((i * 197 + now * 0.012 * (8 + i)) % (w + 340)) - 170;
      const cy = h * (0.05 + (i % 4) * 0.13);
      const rx = 96 + (i % 3) * 52;
      const ry = 26 + (i % 3) * 10;
      // Radial falloff gives soft, cloud-like edges instead of hard blobs.
      const g = ctx.createRadialGradient(cx, cy, 4, cx, cy, rx);
      g.addColorStop(0, `rgba(206, 215, 229, ${0.16 + intensity * 0.15})`);
      g.addColorStop(1, "rgba(206, 215, 229, 0)");
      ctx.save();
      ctx.translate(cx, cy);
      ctx.scale(1, ry / rx);
      ctx.translate(-cx, -cy);
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(cx, cy, rx, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }
    ctx.restore();
  }

  if (preset === "aurora") {
    ctx.save();
    if (windowRects.length > 0) clipOutWindows(ctx, w, h, windowRects);
    for (let i = 0; i < 6; i += 1) {
      const y0 = h * (0.05 + i * 0.06);
      ctx.beginPath();
      for (let x = 0; x <= w; x += 6) {
        const yy =
          y0 +
          Math.sin(x * 0.007 + now / 1800 + i) * 28 +
          Math.sin(x * 0.018 + i * 2) * 10;
        if (x === 0) ctx.moveTo(x, yy);
        else ctx.lineTo(x, yy);
      }
      ctx.strokeStyle = `hsla(${130 + i * 22}, 85%, ${58 + i * 4}%, ${0.22 + intensity * 0.2})`;
      ctx.lineWidth = 22 + i * 8;
      ctx.stroke();
    }
    ctx.restore();
  }

  if (preset === "rainbow") {
    ctx.save();
    if (windowRects.length > 0) clipOutWindows(ctx, w, h, windowRects);
    const cx = w * 0.5;
    const cy = h * 1.02;
    const r0 = Math.min(w, h) * 0.5;
    const colors = ["#f55", "#fc6", "#5d6", "#5cf", "#85f", "#c6f"];
    colors.forEach((c, i) => {
      ctx.beginPath();
      ctx.strokeStyle = c;
      ctx.globalAlpha = 0.45 + intensity * 0.35;
      ctx.lineWidth = 12;
      ctx.arc(cx, cy, r0 + i * 14, Math.PI * 1.05, Math.PI * 1.95);
      ctx.stroke();
    });
    ctx.globalAlpha = 1;
    ctx.restore();
  }

  if (
    preset === "sandstorm" ||
    preset === "wind" ||
    preset === "leaves" ||
    preset === "fireflies" ||
    preset === "hail"
  ) {
    ctx.save();
    if (windowRects.length > 0) clipOutWindows(ctx, w, h, windowRects);
    const n = Math.floor(80 + intensity * 220);
    for (let i = 0; i < n; i += 1) {
      const t = now / 1000;
      const speed = preset === "sandstorm" || preset === "wind" ? 120 : 40;
      const x = (((i * 97) % w) + t * speed + i * 13) % (w + 40) - 20;
      const y =
        preset === "fireflies"
          ? (((i * 53) % h) + Math.sin(t + i) * 30) % h
          : (((i * 53) % h) + t * (preset === "leaves" ? 55 : 110) + i * 7) % (h + 20);
      if (preset === "sandstorm") {
        ctx.fillStyle = `rgba(210, 155, 70, ${0.35 + intensity * 0.3})`;
        ctx.fillRect(x, y, 4 + (i % 8), 2 + (i % 3));
      } else if (preset === "wind") {
        ctx.strokeStyle = `rgba(220,230,240,${0.35 + intensity * 0.25})`;
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.moveTo(x, y);
        ctx.lineTo(x + 36, y - 3);
        ctx.stroke();
      } else if (preset === "leaves") {
        const hue = (i * 37) % 70 + 8;
        ctx.fillStyle = `hsla(${hue}, 75%, 48%, 0.9)`;
        ctx.beginPath();
        ctx.ellipse(x, y, 5, 2.8, (t + i) % Math.PI, 0, Math.PI * 2);
        ctx.fill();
      } else if (preset === "fireflies") {
        const a = 0.45 + 0.45 * Math.abs(Math.sin(t * 2 + i));
        ctx.fillStyle = `rgba(210, 255, 140, ${a})`;
        ctx.beginPath();
        ctx.arc(x, y, 2.4, 0, Math.PI * 2);
        ctx.fill();
        ctx.fillStyle = `rgba(210, 255, 140, ${a * 0.25})`;
        ctx.beginPath();
        ctx.arc(x, y, 8, 0, Math.PI * 2);
        ctx.fill();
      } else if (preset === "hail") {
        ctx.fillStyle = "rgba(240,248,255,0.9)";
        ctx.beginPath();
        ctx.arc(x, y, 2.8, 0, Math.PI * 2);
        ctx.fill();
      }
    }
    ctx.restore();
  }

  const fallBase =
    isSnow ? 45
    : preset === "drizzle" ? 420
    : preset === "hail" ? 900
    : 780;
  const pulse =
    preset === "shower" || preset === "snow_shower"
      ? 0.65 + 0.35 * Math.sin(now / 400)
      : 1;

  // The curtain always falls: this canvas sits at HWND_BOTTOM, so it can never
  // cover a window. Immersive only adds the window-edge detail on top — and
  // when app windows are known, their bodies are cut out to save the fill rate.
  const drawFreeFall = true;

  // Thunderstorm: occasional full-screen flashes with decay (double-strike
  // when lucky). Flashes composite over everything, below rain strokes.
  const isThunder = preset === "thunder";
  if (isThunder && !cfg.paused && intensity > 0.05) {
    if (Math.random() < dt * 0.4) {
      state.flashes.push(0.5 + Math.random() * 0.5);
      if (Math.random() < 0.65) state.flashes.push(0.2 + Math.random() * 0.2);
    }
  }
  if (state.flashes.length > 0) {
    const decay = Math.pow(0.0015, dt);
    state.flashes = state.flashes
      .map((v) => v * decay)
      .filter((v) => v > 0.02);
    let a = 0;
    for (const v of state.flashes) a = Math.max(a, v);
    if (a > 0) {
      ctx.fillStyle = `rgba(188, 208, 255, ${a * 0.3})`;
      ctx.fillRect(0, 0, w, h);
    }
  }

  if (drawFreeFall && (isSnow || isRain)) {
    for (const p of state.particles) {
      if (isSnow) {
        p.vy = fallBase * (0.45 + p.z * 0.9) * pulse;
        p.vx = wind * 45 + Math.sin(now / 900 + p.seed * 10) * (16 + p.z * 26);
      } else {
        p.vy = fallBase * (0.75 + p.z * 0.55) * pulse;
        p.vx = wind * 100 + 12;
      }
      p.x += p.vx * dt;
      p.y += p.vy * dt;

      const floor =
        immersive && pool.waterTop < h ? pool.waterTop - 2 : h + 24;
      if (p.y > floor) {
        p.y = -24;
        p.x = Math.random() * w;
      }

      if (hasSplashTargets) {
        let bounced = false;
        for (const r of occluders) {
          if (r.w < 8 || r.h < 8) continue;
          if (
            p.x >= r.x &&
            p.x <= r.x + r.w &&
            p.y >= r.y &&
            p.y <= r.y + 4 &&
            onVisibleTopEdge(p.x, r)
          ) {
            p.y = -24 - Math.random() * 40;
            p.x = Math.random() * w;
            bounced = true;
            break;
          }
        }
        if (bounced) continue;
        if (hitsOccluder(p.x, p.y, occluders)) continue;
      }

      if (p.x > w + 40) p.x = -24;
      if (p.x < -40) p.x = w + 24;

      if (isSnow) {
        // Layered snowfall: far flakes are small/slow/dim, near ones big,
        // fast and soft-glowed; lateral sway keeps it organic.
        const r = 1.3 + p.z * 3.4;
        const a = 0.32 + p.z * 0.55;
        ctx.beginPath();
        ctx.fillStyle = `rgba(240, 246, 255, ${a})`;
        ctx.arc(p.x, p.y, r, 0, Math.PI * 2);
        ctx.fill();
        if (p.z > 0.72) {
          ctx.beginPath();
          ctx.fillStyle = `rgba(240, 246, 255, ${(a * 0.28).toFixed(3)})`;
          ctx.arc(p.x, p.y, r * 2.2, 0, Math.PI * 2);
          ctx.fill();
        }
      } else if (preset === "hail") {
        ctx.beginPath();
        ctx.fillStyle = `rgba(235, 245, 255, ${0.7 + p.z * 0.25})`;
        ctx.arc(p.x, p.y, 2.2 + p.z * 2.4, 0, Math.PI * 2);
        ctx.fill();
      } else {
        // Layered rain: long faint tails, brighter denser near-layer with a
        // small highlight head so depth reads clearly.
        const len = 12 + p.z * 34;
        const a = 0.2 + p.z * 0.52;
        ctx.strokeStyle = `rgba(172, 204, 246, ${a})`;
        ctx.lineWidth = 0.9 + p.z * 1.35;
        ctx.beginPath();
        ctx.moveTo(p.x, p.y);
        ctx.lineTo(p.x - p.vx * 0.022, p.y - len);
        ctx.stroke();
        if (p.z > 0.82) {
          ctx.fillStyle = "rgba(222, 238, 255, 0.5)";
          ctx.beginPath();
          ctx.arc(p.x, p.y, 1.1, 0, Math.PI * 2);
          ctx.fill();
        }
      }
    }
  }

  ctx.restore();
}

export function startFxLoop(
  canvas: HTMLCanvasElement,
  getConfig: () => FxConfig,
  opts?: { onDebugInfo?: (info: string) => void },
): () => void {
  const ctx = canvas.getContext("2d");
  if (!ctx) return () => undefined;

  const state = createFxDrawState();
  let raf = 0;
  let last = performance.now();
  let acc = 0;
  let frames = 0;
  let fps = 0;
  let fpsWindow = performance.now();

  const resize = () => {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = window.innerWidth;
    const h = window.innerHeight;
    canvas.width = Math.max(1, Math.floor(w * dpr));
    canvas.height = Math.max(1, Math.floor(h * dpr));
    canvas.style.width = `${w}px`;
    canvas.style.height = `${h}px`;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  };
  // small preview canvases use client size
  if (canvas.clientWidth > 10 && canvas.clientHeight > 10) {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = canvas.clientWidth;
    const h = canvas.clientHeight;
    canvas.width = Math.max(1, Math.floor(w * dpr));
    canvas.height = Math.max(1, Math.floor(h * dpr));
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  } else {
    resize();
    window.addEventListener("resize", resize);
  }

  const frame = (now: number) => {
    raf = requestAnimationFrame(frame);
    const cfg = getConfig();
    const budget = FX_QUALITY[cfg.quality] ?? FX_QUALITY.balanced;
    const dtMs = now - last;
    last = now;
    acc += dtMs;
    if (acc < 1000 / budget.fps) return;
    const dt = Math.min(acc / 1000, 0.05);
    acc = 0;

    frames += 1;
    if (now - fpsWindow >= 500) {
      fps = Math.round((frames * 1000) / (now - fpsWindow));
      frames = 0;
      fpsWindow = now;
      const mode = cfg.overlayMode === "immersive" ? "沉浸·挖空窗口" : "壁纸层";
      const raw = cfg.occluders?.length ?? 0;
      const fil = (cfg.occluders ?? []).filter(
        (r) => !r.kind || r.kind === "window",
      ).length;
      const k0 = cfg.occluders?.[0]?.kind ?? "-";
      opts?.onDebugInfo?.(
        `${cfg.preset} · ${Math.round(effectiveIntensity(cfg) * 100)}% · ${fps}fps · n=${state.particles.length} · ${mode} · 水${Math.round(state.waterLevel * 100)}% · 鱼${state.fish.length} · 窗${raw}/${fil}/${k0}`,
      );
    }

    const cw = canvas.clientWidth || window.innerWidth;
    const ch = canvas.clientHeight || window.innerHeight;
    try {
      drawFxFrame(ctx, cfg, state, dt, now, cw, ch);
    } catch (err) {
      opts?.onDebugInfo?.(`FX异常: ${String(err)}`);
    }
  };

  raf = requestAnimationFrame(frame);

  return () => {
    cancelAnimationFrame(raf);
    window.removeEventListener("resize", resize);
  };
}
