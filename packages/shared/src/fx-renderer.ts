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

// ---- 二次元 / anime sprite painters ----------------------------------------
// These keep the existing physics untouched and change only the *look*: a
// pastel cel palette, sakura petals, glossy teardrop rain, star-glow snow and
// kirakira sparkles. All procedural — no external art, so there is nothing to
// license and nothing to load at frame time.

function sakuraPetal(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  s: number,
  rot: number,
  alpha: number,
  deep: boolean,
): void {
  ctx.save();
  ctx.translate(x, y);
  ctx.rotate(rot);
  // Two-tone teardrop: a pale face grading into a shaded edge is what makes it
  // read as cel-shaded rather than a flat pink blob.
  const g = ctx.createLinearGradient(-s, -s, s, s);
  if (deep) {
    g.addColorStop(0, `rgba(255, 186, 212, ${alpha})`);
    g.addColorStop(1, `rgba(238, 126, 168, ${alpha})`);
  } else {
    g.addColorStop(0, `rgba(255, 228, 240, ${alpha})`);
    g.addColorStop(1, `rgba(255, 176, 205, ${alpha})`);
  }
  ctx.fillStyle = g;
  ctx.beginPath();
  ctx.moveTo(0, -s);
  ctx.bezierCurveTo(s * 0.95, -s * 0.65, s * 0.78, s * 0.72, 0, s);
  ctx.bezierCurveTo(-s * 0.78, s * 0.72, -s * 0.95, -s * 0.65, 0, -s);
  ctx.fill();
  // Soft highlight near the tip — the anime petal gloss.
  ctx.fillStyle = `rgba(255, 255, 255, ${alpha * 0.5})`;
  ctx.beginPath();
  ctx.ellipse(-s * 0.26, -s * 0.3, s * 0.2, s * 0.11, -0.6, 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
}

function raindrop(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  len: number,
  tiltX: number,
  alpha: number,
): void {
  // A tapered streak (faint at the tail, bright at the head) capped with a
  // glossy dot, instead of the old thin geometric line. Pale cyan so it sits
  // on the wallpaper without going grey.
  const g = ctx.createLinearGradient(x - tiltX, y - len, x, y);
  g.addColorStop(0, `rgba(198, 226, 255, 0)`);
  g.addColorStop(0.6, `rgba(206, 230, 255, ${alpha * 0.75})`);
  g.addColorStop(1, `rgba(232, 244, 255, ${alpha})`);
  ctx.strokeStyle = g;
  ctx.lineCap = "round";
  ctx.lineWidth = 1.5 + alpha * 1.5;
  ctx.beginPath();
  ctx.moveTo(x - tiltX, y - len);
  ctx.lineTo(x, y);
  ctx.stroke();
  ctx.fillStyle = `rgba(255, 255, 255, ${Math.min(0.9, alpha + 0.2)})`;
  ctx.beginPath();
  ctx.arc(x, y, 1.3 + alpha, 0, Math.PI * 2);
  ctx.fill();
}

function snowflake(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  r: number,
  alpha: number,
  spin: number,
): void {
  // Fluffy glowing puff; nearer/bigger flakes also grow six sparkle arms so the
  // fall reads as stylized anime snow rather than plain dots.
  ctx.fillStyle = `rgba(206, 228, 255, ${alpha * 0.22})`;
  ctx.beginPath();
  ctx.arc(x, y, r * 2.1, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = `rgba(248, 251, 255, ${alpha})`;
  ctx.beginPath();
  ctx.arc(x, y, r, 0, Math.PI * 2);
  ctx.fill();
  if (r > 3) {
    ctx.save();
    ctx.translate(x, y);
    ctx.rotate(spin);
    ctx.strokeStyle = `rgba(255, 255, 255, ${alpha * 0.85})`;
    ctx.lineWidth = 0.9;
    ctx.lineCap = "round";
    for (let k = 0; k < 6; k += 1) {
      const a = (k / 6) * Math.PI * 2;
      ctx.beginPath();
      ctx.moveTo(0, 0);
      ctx.lineTo(Math.cos(a) * r * 1.7, Math.sin(a) * r * 1.7);
      ctx.stroke();
    }
    ctx.restore();
  }
}

function sparkle(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  r: number,
  alpha: number,
): void {
  // kirakira four-point glint over a warm glow — the old firefly was a bare
  // circle that looked like a laser dot.
  ctx.fillStyle = `rgba(255, 244, 186, ${alpha * 0.32})`;
  ctx.beginPath();
  ctx.arc(x, y, r * 2.2, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = `rgba(255, 250, 214, ${alpha})`;
  ctx.beginPath();
  ctx.moveTo(x, y - r * 2.6);
  ctx.quadraticCurveTo(x + r * 0.4, y, x, y + r * 2.6);
  ctx.quadraticCurveTo(x - r * 0.4, y, x, y - r * 2.6);
  ctx.fill();
  ctx.beginPath();
  ctx.moveTo(x - r * 2.6, y);
  ctx.quadraticCurveTo(x, y - r * 0.4, x + r * 2.6, y);
  ctx.quadraticCurveTo(x, y + r * 0.4, x - r * 2.6, y);
  ctx.fill();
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
    // Cel-shaded cumulus: a cool shaded base and a lighter, upward-offset lit
    // pass give the flat two-tone silhouette anime clouds are drawn with,
    // replacing the old single grey blob.
    for (let i = 0; i < 8; i += 1) {
      const cx = ((i * 205 + now * 0.012 * (7 + i)) % (w + 360)) - 180;
      const cy = h * (0.06 + (i % 4) * 0.12);
      const s = 30 + (i % 3) * 16;
      const a = 0.5 + intensity * 0.28;
      const puffs: number[][] = [
        [-1.4, 0.2, 1.0],
        [-0.5, -0.3, 1.25],
        [0.6, -0.1, 1.05],
        [1.4, 0.3, 0.85],
      ];
      ctx.fillStyle = `rgba(176, 196, 222, ${a * 0.7})`;
      for (const [ox, oy, rad] of puffs) {
        ctx.beginPath();
        ctx.arc(cx + ox * s, cy + (oy + 0.18) * s, rad * s, 0, Math.PI * 2);
        ctx.fill();
      }
      ctx.fillStyle = `rgba(244, 248, 255, ${a})`;
      for (const [ox, oy, rad] of puffs) {
        ctx.beginPath();
        ctx.arc(cx + ox * s, cy + (oy - 0.12) * s, rad * s * 0.94, 0, Math.PI * 2);
        ctx.fill();
      }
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
        // 二次元: cherry-blossom petals tumbling down, alternating a pale and
        // a deeper pink so the drift has depth.
        const rot = (t * 0.9 + i) % (Math.PI * 2);
        const s = 4 + (i % 5);
        sakuraPetal(ctx, x, y, s, rot, 0.9, i % 3 === 0);
      } else if (preset === "fireflies") {
        const a = 0.4 + 0.5 * Math.abs(Math.sin(t * 2 + i));
        sparkle(ctx, x, y, 2.2 + (i % 3) * 0.5, a);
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
      ctx.fillStyle = `rgba(216, 206, 255, ${a * 0.32})`;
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
        const r = 1.4 + p.z * 3.6;
        const a = 0.34 + p.z * 0.56;
        snowflake(ctx, p.x, p.y, r, a, now / 1400 + p.seed * 6.28);
      } else if (preset === "hail") {
        ctx.beginPath();
        ctx.fillStyle = `rgba(238, 246, 255, ${0.72 + p.z * 0.25})`;
        ctx.arc(p.x, p.y, 2.2 + p.z * 2.4, 0, Math.PI * 2);
        ctx.fill();
        ctx.fillStyle = `rgba(255, 255, 255, ${0.5 + p.z * 0.3})`;
        ctx.beginPath();
        ctx.arc(p.x - 0.8, p.y - 0.8, 0.9 + p.z * 0.6, 0, Math.PI * 2);
        ctx.fill();
      } else {
        // Layered rain, now drawn as glossy anime teardrops: far drops are
        // short/faint, near ones long/bright with a lit head.
        const len = 14 + p.z * 38;
        const a = 0.22 + p.z * 0.56;
        raindrop(ctx, p.x, p.y, len, p.vx * 0.022, a);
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

  // Size from the canvas's OWN client rect, and re-run on every resize. This
  // one loop drives two very different canvases: the full-screen wallpaper FX
  // canvas, and the small fixed-size preview canvas in the settings window.
  // Both fill their parent via CSS (width/height:100%), so clientWidth is the
  // right measure for each. The old code split on `clientWidth > 10` and, for
  // the wallpaper canvas, sized the backing buffer once from the creation-time
  // viewport and never attached a resize handler — but the OS grows the
  // wallpaper window from its 1280×720 creation size to the whole virtual
  // desktop a beat after mount, so the bitmap was left at the old width and
  // stretched across the real screen. Reading clientWidth and re-running on
  // resize keeps the buffer matched to the display for both canvases.
  const resize = () => {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = canvas.clientWidth || window.innerWidth;
    const h = canvas.clientHeight || window.innerHeight;
    canvas.width = Math.max(1, Math.floor(w * dpr));
    canvas.height = Math.max(1, Math.floor(h * dpr));
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  };
  resize();
  // The wallpaper window is grown with a raw Win32 SetWindowPos, which does not
  // reliably dispatch a `resize` event into the WebView — so a window listener
  // alone left the buffer stuck at the creation-time 1280×720 while the element
  // filled 2560×1440, and the FX got drawn at full-screen coordinates into a
  // half-size buffer (right half clipped, everything stretched, clouds ending
  // up mid-screen). Observe the canvas box directly: it reflows when the window
  // grows and fires for the settings preview canvas too. Keep the window
  // listener as well, for DPR-only changes (a monitor-scale switch that doesn't
  // move clientWidth) that ResizeObserver won't see.
  let ro: ResizeObserver | undefined;
  if (typeof ResizeObserver !== "undefined") {
    ro = new ResizeObserver(() => resize());
    ro.observe(canvas);
  }
  window.addEventListener("resize", resize);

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
    ro?.disconnect();
  };
}
