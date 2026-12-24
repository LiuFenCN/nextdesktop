// The dock's plate, rebuilt in the page.
//
// The dock paints its glass natively (a vertical tone ramp plus a 1px lit rim),
// and a WebView window has nothing behind it to `backdrop-filter`, so the desktop
// items paint the same sheet instead of a second, hand-tuned glass. The tokens
// come from `theme.rs` via `theme_get`: channel triplets plus the plate alpha,
// which lets the per-item transparency slider scale the same material rather
// than replace it.
//
// Values are composed into plain `rgba(...)` strings on purpose — no
// `rgb(space / alpha)` and no `calc()` inside a colour, both of which drop the
// whole declaration when they fail to parse.

const FALLBACK = {
  top: "26 29 34",
  mid: "33 36 41",
  bot: "40 43 48",
  alpha: 0.804,
  rim: 0.133,
};

function token(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

function channels(name: string, fallback: string): [number, number, number] {
  const raw = token(name) || fallback;
  const parts = raw.split(/[\s,]+/).map((n) => Number(n));
  if (parts.length < 3 || parts.some((n) => !Number.isFinite(n))) {
    return fallback.split(" ").map(Number) as [number, number, number];
  }
  return [parts[0], parts[1], parts[2]];
}

/**
 * Vertical gradient identical to the dock's, with the alpha scaled by `mul`
 * (the per-item transparency, 1 = exactly the dock).
 */
export function plateGradient(mul = 1): string {
  const a = Number(token("--dock-plate-a")) || FALLBACK.alpha;
  const alpha = Math.min(1, Math.max(0.08, a * mul));
  const stop = (ch: [number, number, number]) =>
    `rgba(${ch[0]}, ${ch[1]}, ${ch[2]}, ${Number(alpha.toFixed(3))})`;
  return `linear-gradient(180deg, ${stop(channels("--dock-rgb-top", FALLBACK.top))} 0%, ${stop(
    channels("--dock-rgb-mid", FALLBACK.mid),
  )} 55%, ${stop(channels("--dock-rgb-bot", FALLBACK.bot))} 100%)`;
}

/** The dock's 1px lit rim, as a colour that can go straight into a shadow. */
export function plateRim(): string {
  const rim = Number(token("--dock-plate-rim")) || FALLBACK.rim;
  return `rgba(255, 255, 255, ${Number(Math.min(0.6, rim).toFixed(3))})`;
}

/** The rim + inner highlight + drop shadow the dock's plate reads as. */
export function plateShadow(): string {
  return `inset 0 0 0 1px ${plateRim()}, inset 0 1px 0 rgba(255, 255, 255, 0.18), 0 10px 32px rgba(0, 0, 0, 0.35)`;
}

/**
 * Same rim, no drop shadow.
 *
 * A desktop box lives in its *own* transparent window sized exactly to the
 * panel. An outer shadow is drawn outside the element but inside the window
 * rect it cannot escape, so it gets cut off along the four straight window
 * edges — the faint "square corner" left over next to the round one. Depth
 * therefore has to come from inset shadows only, which never leave the shape.
 */
export function plateShadowInner(): string {
  return [
    `inset 0 0 0 1px ${plateRim()}`,
    "inset 0 1px 0 rgba(255, 255, 255, 0.18)",
    "inset 0 -1px 0 rgba(0, 0, 0, 0.26)",
    "inset 0 13px 20px -16px rgba(255, 255, 255, 0.12)",
    "inset 0 -16px 24px -18px rgba(0, 0, 0, 0.42)",
  ].join(", ");
}
