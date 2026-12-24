//! One table for every visual constant in the app.
//!
//! The complaint this exists for: the glass material was written twice — the
//! native painter had `GLASS_TOP / GLASS_SPAN / GLASS_ALPHA / GLASS_RIM_ALPHA`
//! plus its own radii, and the WebView had the `--glass-*` tokens in
//! `packages/app-ui/src/glass.css`. Both were hand-tuned to *look* alike, so any
//! tweak in one place left the other behind and the app read as two materials.
//!
//! Now every number lives here. Native code reads it directly; the CSS keeps its
//! `:root` defaults (a WebView must still boot if the native side never
//! injected anything), and [`tests`] fails the build if those defaults drift
//! from this table. That is the enforcement — a token that is only *supposed* to
//! match is the bug this module replaces.
//!
//! ## Presets
//! The last section of this file turns the table above into a *manageable* set:
//! a [`Prefs`] triple (material / motion / radius) that the settings page edits,
//! persisted with the rest of the config, applied live to every WebView through
//! one token map ({@link css_tokens}) and to the native painter through
//! [`glass_alpha`] / [`glass_rim`]. The `const` values stay the "graphite /
//! standard" defaults so nothing has to thread a parameter through the paint
//! calls — a preset only moves the multipliers.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

// ---------------------------------------------------------------------------
// Material — the graphite glass shared by the dock capsule, the hover card,
// the tooltip bubbles and the WebView plates.
// ---------------------------------------------------------------------------

/// Base tone of the glass (0..255) at the top of the surface.
pub const GLASS_TOP: f32 = 26.0;
/// How much darker the bottom of the surface is than its top.
pub const GLASS_SPAN: f32 = 14.0;
/// Cool shift added to green/blue so a warm wallpaper cannot tint it brown.
pub const GLASS_COOL_G: f32 = 3.0;
pub const GLASS_COOL_B: f32 = 8.0;
/// Body opacity: low enough that a bright wallpaper reads through as light,
/// high enough that white ink keeps its contrast.
pub const GLASS_ALPHA: f32 = 205.0;
/// The 1px lit rim inside the arc (white at ~13%).
pub const GLASS_RIM_ALPHA: f32 = 34.0;

// ---------------------------------------------------------------------------
// Geometry — radii are shared with CSS, so they are pixels, not device pixels.
// ---------------------------------------------------------------------------

/// Windows: launchpad, settings panel.
pub const WINDOW_RADIUS: f32 = 22.0;
/// Desktop boxes.
pub const BOX_RADIUS: f32 = 14.0;
/// Chips and small controls.
pub const CHIP_RADIUS: f32 = 9.0;
/// The dock's system-key flyout. Mirrored by `.fly__glass`'s
/// `--glass-radius-sm` override in flyout.css, which is now the ONLY consumer:
/// the flyout's 1-bit window region was retired (it cut the page's antialiased
/// arc into a stair-step and exposed the WebView's black background), so the
/// silhouette comes from CSS alone. Kept because the token contract in the
/// parity tests is written against these numbers.
#[allow(dead_code)]
pub const FLYOUT_RADIUS: f32 = 18.0;
/// The dock's hover preview card.
pub const PREVIEW_RADIUS: f32 = 16.0;
/// The thumbnail hole inside that card (and the thumb window's own clip).
pub const PREVIEW_HOLE_RADIUS: f32 = 9.0;
/// Backdrop blur offered to WebView plates (`--glass-blur`). The native
/// surfaces blur by capturing the desktop instead, so they ignore this.
pub const GLASS_BLUR: f32 = 26.0;

// f64 aliases: `platform` speaks CSS pixels as f64 and would otherwise carry a
// cast at every call site.
#[allow(dead_code)]
pub const FLYOUT_RADIUS_CSS: f64 = FLYOUT_RADIUS as f64;

// ---------------------------------------------------------------------------
// Motion — milliseconds. `FLYOUT_EXIT_MS` is a *contract*: the native side keeps
// the flyout window alive for exactly this long so the page's exit animation
// finishes on the last visible frame. flyout.css reads `--dur-fly-out`; the
// parity test below is what keeps the two halves honest.
// ---------------------------------------------------------------------------

pub const DUR_FAST_MS: u32 = 140;
pub const DUR_MS: u32 = 220;
pub const DUR_SLOW_MS: u32 = 320;
/// Arrival of a surface anchored to the key that opened it.
pub const FLYOUT_IN_MS: u32 = 168;
/// Departure. Shorter than the arrival on purpose.
pub const FLYOUT_EXIT_MS: u32 = 120;

/// The numeric half of the CSS token layer, as the declarations a window would
/// receive. Kept as one string so a preset swap has exactly one thing to push.
#[allow(dead_code)]
pub fn css_vars() -> String {
    let p = prefs();
    css_vars_for(p)
}

pub fn css_vars_for(p: Prefs) -> String {
    css_vars_with(p, &active_doc())
}

/// The same table resolved against an explicit theme document — used by the
/// tests (which must not depend on whatever theme is live) and by
/// `theme_get` once the active theme is known.
pub fn css_vars_with(p: Prefs, doc: &ThemeDoc) -> String {
    let t = tune_of(p.material);
    let r = radius_scale(p.radius) * doc.radius.scale;
    let m = motion_scale(p.motion) * doc.motion.scale;
    let mat = &doc.material;
    // The dock plate, as channel triplets + alpha, so a WebView window can paint
    // *the same plate*. Boxes and widgets are windows of their own, and
    // `backdrop-filter` has nothing to sample behind them, so they cannot frost
    // the desktop — but they can be the identical sheet of glass instead of the
    // hand-picked near-opaque values they used to carry.
    let tone = (t.bright / tune_of(Material::Graphite).bright).clamp(0.7, 1.35);
    let cool = (t.sat / tune_of(Material::Graphite).sat).clamp(1.0, 2.2);
    let top = mat.top * tone;
    let bot = top + mat.span * tone;
    let mid = top + mat.span * tone * 0.5;
    let channels = |base: f32| {
        (
            base as u8,
            (base + mat.cool_g * cool).min(255.0) as u8,
            (base + mat.cool_b * cool).min(255.0) as u8,
        )
    };
    let plate_a = ((mat.alpha * t.alpha).clamp(110.0, 255.0) / 255.0 * 1000.0).round() / 1000.0;
    let plate_rim = ((mat.rim * t.rim).clamp(0.0, 96.0) / 255.0 * 1000.0).round() / 1000.0;
    // Two forms of the same plate colour: whole `rgba(...)` strings for plain
    // CSS (no modern `rgb(space / alpha)` syntax, nothing to fail to parse), and
    // channel triplets + alpha for pages that need to scale it per item.
    let (tr, tg, tb) = channels(top);
    let (mr, mg, mb) = channels(mid);
    let (br, bg, bb) = channels(bot);
    format!(
        concat!(
            "--glass-radius:{}px;",
            "--glass-radius-sm:{}px;",
            "--glass-radius-xs:{}px;",
            "--glass-blur:{}px;",
            "--dur-fast:{}ms;",
            "--dur:{}ms;",
            "--dur-slow:{}ms;",
            "--dur-fly-in:{}ms;",
            "--dur-fly-out:{}ms;",
            "--mat-alpha:{};",
            "--mat-rim:{};",
            "--mat-sat:{};",
            "--mat-bright:{};",
            "--mat-blur:{}px;",
            "--radius-scale:{};",
            "--accent:{};",
            "--accent-soft:{};",
            "--accent-rgb:{};",
            "--fg:{};",
            "--fg-dim:{};",
            "--fg-rgb:{};",
            "--danger:{};",
            "--ok:{};",
            "--warn:{};",
            "--dock-rgb-top:{} {} {};",
            "--dock-rgb-mid:{} {} {};",
            "--dock-rgb-bot:{} {} {};",
            "--dock-plate-a:{};",
            "--dock-plate-top:rgba({},{},{},{});",
            "--dock-plate-mid:rgba({},{},{},{});",
            "--dock-plate-bot:rgba({},{},{},{});",
            "--dock-plate-rim:rgba(255,255,255,{});"
        ),
        round1(WINDOW_RADIUS * r),
        round1(BOX_RADIUS * r),
        round1(CHIP_RADIUS * r),
        round1(mat.blur * t.blur),
        ((DUR_FAST_MS as f64) * m).round() as u32,
        ((DUR_MS as f64) * m).round() as u32,
        ((DUR_SLOW_MS as f64) * m).round() as u32,
        ((FLYOUT_IN_MS as f64) * m).round() as u32,
        ((FLYOUT_EXIT_MS as f64) * m).round() as u32,
        t.alpha,
        t.rim,
        t.sat,
        t.bright,
        round1(mat.blur * t.blur),
        round1(r),
        doc.color.accent.as_str(),
        doc.color.accent_soft.as_str(),
        rgb_triplet(&doc.color.accent),
        doc.color.fg.as_str(),
        doc.color.fg_dim.as_str(),
        rgb_triplet(&doc.color.fg),
        doc.color.danger.as_str(),
        doc.color.ok.as_str(),
        doc.color.warn.as_str(),
        tr,
        tg,
        tb,
        mr,
        mg,
        mb,
        br,
        bg,
        bb,
        plate_a,
        tr,
        tg,
        tb,
        plate_a,
        mr,
        mg,
        mb,
        plate_a,
        br,
        bg,
        bb,
        plate_a,
        plate_rim
    )
}

/// Round to one decimal *in f64 space*: a f32 product like `22 * 1.25 * 1.1`
/// is 30.299999 and would otherwise reach the CSS as sixteen digits of it.
fn round1(v: f32) -> f64 {
    let v = v as f64;
    (v * 10.0).round() / 10.0
}

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------

/// How much glass the app shows. The dock capsule, the hover card, the flyout
/// plate and every box read the same preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    /// The hand-tuned graphite default.
    #[default]
    Graphite,
    /// More of the wallpaper reads through: thinner body, bigger blur.
    Clear,
    /// Almost solid: a calm, high-contrast plate for busy wallpapers.
    Solid,
    /// Keeps the wallpaper's own hue instead of the drained cool graphite.
    Wallpaper,
}

/// How much the surfaces move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    #[default]
    Standard,
    /// About half the travel time — the same shapes, less waiting.
    Calm,
    /// No animations at all (also what `prefers-reduced-motion` asked for).
    Off,
}

/// Corner personality. One knob, three landing spots, every radius follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Radius {
    /// Sharper: 0.78× the standard radii.
    Tight,
    #[default]
    Standard,
    /// Rounder: 1.25×.
    Round,
}

/// The whole appearance choice, persisted in `nextdesktop-config.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    #[serde(default)]
    pub material: Material,
    #[serde(default)]
    pub motion: Motion,
    #[serde(default)]
    pub radius: Radius,
}

/// Multipliers a [`Material`] applies to the table above.
#[derive(Clone, Copy, Debug)]
pub struct Tune {
    /// Body opacity multiplier.
    pub alpha: f32,
    /// Rim brightness multiplier.
    pub rim: f32,
    /// Backdrop saturation — the "how much wallpaper hue leaks in" knob.
    pub sat: f32,
    /// Backdrop brightness press.
    pub bright: f32,
    /// Blur multiplier.
    pub blur: f32,
}

pub fn tune_of(m: Material) -> Tune {
    match m {
        Material::Graphite => Tune { alpha: 1.0, rim: 1.0, sat: 0.22, bright: 0.72, blur: 1.0 },
        Material::Clear => Tune { alpha: 0.78, rim: 1.10, sat: 0.34, bright: 0.80, blur: 1.25 },
        Material::Solid => Tune { alpha: 1.30, rim: 1.40, sat: 0.14, bright: 0.60, blur: 0.78 },
        Material::Wallpaper => Tune { alpha: 0.92, rim: 1.0, sat: 0.92, bright: 0.88, blur: 1.0 },
    }
}

fn radius_scale(r: Radius) -> f32 {
    match r {
        Radius::Tight => 0.78,
        Radius::Standard => 1.0,
        Radius::Round => 1.25,
    }
}

fn motion_scale(m: Motion) -> f64 {
    match m {
        Motion::Standard => 1.0,
        Motion::Calm => 0.55,
        Motion::Off => 1.0,
    }
}

// ---------------------------------------------------------------------------
// Live state — the one place a preset swap lands.
// ---------------------------------------------------------------------------

static LIVE_MATERIAL: AtomicU8 = AtomicU8::new(0);
static LIVE_MOTION: AtomicU8 = AtomicU8::new(0);
static LIVE_RADIUS: AtomicU8 = AtomicU8::new(1);
/// Set by any preset change so the native painter can tell whether its cached
/// frame is still current.
static LIVE_CHANGED: AtomicBool = AtomicBool::new(false);

fn material_of(v: u8) -> Material {
    match v {
        1 => Material::Clear,
        2 => Material::Solid,
        3 => Material::Wallpaper,
        _ => Material::Graphite,
    }
}

fn material_id(m: Material) -> u8 {
    match m {
        Material::Graphite => 0,
        Material::Clear => 1,
        Material::Solid => 2,
        Material::Wallpaper => 3,
    }
}

fn motion_of(v: u8) -> Motion {
    match v {
        1 => Motion::Calm,
        2 => Motion::Off,
        _ => Motion::Standard,
    }
}

fn motion_id(m: Motion) -> u8 {
    match m {
        Motion::Standard => 0,
        Motion::Calm => 1,
        Motion::Off => 2,
    }
}

fn radius_of(v: u8) -> Radius {
    match v {
        0 => Radius::Tight,
        2 => Radius::Round,
        _ => Radius::Standard,
    }
}

fn radius_id(r: Radius) -> u8 {
    match r {
        Radius::Tight => 0,
        Radius::Standard => 1,
        Radius::Round => 2,
    }
}

pub fn prefs() -> Prefs {
    Prefs {
        material: material_of(LIVE_MATERIAL.load(Ordering::Relaxed)),
        motion: motion_of(LIVE_MOTION.load(Ordering::Relaxed)),
        radius: radius_of(LIVE_RADIUS.load(Ordering::Relaxed)),
    }
}

pub fn set_prefs(p: Prefs) {
    LIVE_MATERIAL.store(material_id(p.material), Ordering::Relaxed);
    LIVE_MOTION.store(motion_id(p.motion), Ordering::Relaxed);
    LIVE_RADIUS.store(radius_id(p.radius), Ordering::Relaxed);
    LIVE_CHANGED.store(true, Ordering::Relaxed);
}

/// Native glass opacity for the current preset, on the active theme's base.
pub fn glass_alpha() -> f32 {
    (active_doc().material.alpha * tune_of(prefs().material).alpha).clamp(110.0, 255.0)
}

/// Native rim brightness for the current preset, on the active theme's base.
pub fn glass_rim() -> f32 {
    (active_doc().material.rim * tune_of(prefs().material).rim).clamp(0.0, 96.0)
}

/// The `bright` knob as a scale on the body tone. Graphite is 0.72, so 1.0
/// means "unchanged"; a denser material lands darker, a clearer one lighter.
fn tone_scale() -> f32 {
    (tune_of(prefs().material).bright / tune_of(Material::Graphite).bright).clamp(0.7, 1.35)
}

/// The `sat` knob as a scale on the cool shift — "跟随壁纸" is 0.92 against
/// graphite's 0.22, capped at ~2× so the capsule tints rather than turns blue.
fn cool_scale() -> f32 {
    (tune_of(prefs().material).sat / tune_of(Material::Graphite).sat).clamp(1.0, 2.2)
}

/// Body tone of the native glass at the top of the surface. The base comes from
/// the active theme document, the preset only moves the multiplier — so a theme
/// can decide *what colour* the glass is and a preset decides *how much* of it.
pub fn glass_top() -> f32 {
    active_doc().material.top * tone_scale()
}

/// How much darker the bottom of the surface is than its top.
pub fn glass_span() -> f32 {
    active_doc().material.span * tone_scale()
}

pub fn glass_cool_g() -> f32 {
    active_doc().material.cool_g * cool_scale()
}

pub fn glass_cool_b() -> f32 {
    active_doc().material.cool_b * cool_scale()
}

/// The composed corner scale: the user's radius preset times the theme's own.
/// Anything native that has a CSS counterpart (the hover card, the thumb hole)
/// must multiply by this, or a theme that rounds the pages leaves the native
/// pieces square — which is exactly what the first theme with `radius.scale`
/// would have done.
pub fn radius_now() -> f32 {
    radius_scale(prefs().radius) * active_doc().radius.scale
}

/// GDI ink for the dock's clock/value line, as channels. A light theme flips
/// this to dark; the painter blends it with the same coverage mask either way,
/// so nothing else has to know the theme is light.
pub fn ink() -> (u8, u8, u8) {
    hex_rgb(&active_doc().color.ink)
}

/// Secondary ink (date line, labels).
pub fn ink_dim() -> (u8, u8, u8) {
    hex_rgb(&active_doc().color.ink_dim)
}

/// The theme's accent as channels — used by the native clock's weekday tint.
pub fn accent_rgb() -> (u8, u8, u8) {
    hex_rgb(&active_doc().color.accent)
}

/// The lighter accent, which is what the native weekday tint used before it was
/// tokenised (150,206,255) — kept as its own slot so a theme can warm the accent
/// without touching the weekday's contrast on the glass.
pub fn accent_soft_rgb() -> (u8, u8, u8) {
    hex_rgb(&active_doc().color.accent_soft)
}

/// The theme's warning/warm tone as channels (weather temperature).
pub fn warn_rgb() -> (u8, u8, u8) {
    hex_rgb(&active_doc().color.warn)
}

/// Arc of the dock flyout window, for the native `SetWindowRgn` clip. Must equal
/// the plate's `--glass-radius-sm`, which flyout.css computes from the same
/// knobs (`calc(18px * var(--radius-scale))`, where `--radius-scale` already
/// carries the theme's own radius scale).
#[allow(dead_code)]
pub fn flyout_radius() -> f64 {
    round1(FLYOUT_RADIUS * radius_scale(prefs().radius) * active_doc().radius.scale)
}

// ---------------------------------------------------------------------------
// Theme documents
//
// The presets above answer "how much"; a theme document answers "what". It is a
// JSON file in `<config>/themes/` that supplies the *base* every surface derives
// from — the glass tone/span/cool shift/alpha/rim/blur, the corner and motion
// scales, and the ink colours. A doc with nothing but an id and a name is valid
// and resolves to the graphite defaults field by field, so a hand-written theme
// can be three lines long:
//
//     { "id": "ink", "name": "墨", "color": { "accent": "#7C5CFF" } }
//
// The split mirrors how Seelen UI separates design tokens from widget styles:
// a theme may replace every surface at once, but the *numbers* stay in this
// module — the document only supplies values for the slots defined here, it
// cannot invent a new rendering path. That is also why there is no light theme
// yet: the native painter draws white ink over the plate, so a light body would
// need the ink tokenised in the GDI painters first, not just in CSS.
// ---------------------------------------------------------------------------

/// Ink and accent colours. Hex strings, applied to CSS as `--accent`, `--fg`, …
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThemeColor {
    pub accent: String,
    pub accent_soft: String,
    pub fg: String,
    pub fg_dim: String,
    /// Native (GDI) ink. Separate from `fg` because the CSS ink has always been
    /// pure white while the painter blends a hair-cooler white onto the glass;
    /// keeping both lets a theme lighten one without moving the other.
    pub ink: String,
    pub ink_dim: String,
    pub danger: String,
    pub ok: String,
    pub warn: String,
}

impl Default for ThemeColor {
    fn default() -> Self {
        Self {
            accent: "#3B82F6".into(),
            accent_soft: "#96CEFF".into(),
            fg: "#FFFFFF".into(),
            fg_dim: "#A9B6C8".into(),
            // Exactly what the painters hardcoded before: (245,249,255) for the
            // clock and (196,208,226) for the date line.
            ink: "#F5F9FF".into(),
            ink_dim: "#C4D0E2".into(),
            danger: "#FF6B6B".into(),
            ok: "#3DDC97".into(),
            warn: "#FFB454".into(),
        }
    }
}

/// The glass body, in the same units as the constants at the top of this file
/// (0..255 channels). The presets multiply these; they never replace them.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThemeMaterial {
    pub top: f32,
    pub span: f32,
    pub cool_g: f32,
    pub cool_b: f32,
    pub alpha: f32,
    pub rim: f32,
    pub blur: f32,
}

impl Default for ThemeMaterial {
    fn default() -> Self {
        Self {
            top: GLASS_TOP,
            span: GLASS_SPAN,
            cool_g: GLASS_COOL_G,
            cool_b: GLASS_COOL_B,
            alpha: GLASS_ALPHA,
            rim: GLASS_RIM_ALPHA,
            blur: GLASS_BLUR,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThemeMotion {
    pub scale: f64,
}

impl Default for ThemeMotion {
    fn default() -> Self {
        Self { scale: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThemeRadius {
    pub scale: f32,
}

impl Default for ThemeRadius {
    fn default() -> Self {
        Self { scale: 1.0 }
    }
}

/// One theme document. Serialised camelCase so a user sees the same spelling in
/// the JSON as in `nextdesktop-config.json` (`accentSoft`, `coolB`, …).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThemeDoc {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Purely informational for the picker; the CSS keeps light ink for now.
    pub dark: bool,
    pub color: ThemeColor,
    pub material: ThemeMaterial,
    pub motion: ThemeMotion,
    pub radius: ThemeRadius,
}

impl Default for ThemeDoc {
    fn default() -> Self {
        Self {
            id: "graphite".into(),
            name: "石墨".into(),
            description: "默认。桌面亮度能透上来，白字仍然压得住。".into(),
            dark: true,
            color: ThemeColor::default(),
            material: ThemeMaterial::default(),
            motion: ThemeMotion::default(),
            radius: ThemeRadius::default(),
        }
    }
}

impl ThemeDoc {
    pub fn graphite() -> Self {
        Self::default()
    }

    /// 午夜蓝: a colder, denser plate with the cool shift pushed up — the "work
    /// at night" look, still graphite-family so nothing has to be re-tuned.
    pub fn midnight() -> Self {
        Self {
            id: "midnight".into(),
            name: "午夜蓝".into(),
            description: "更冷更实的底板，蓝色偏重，夜里看屏幕不刺眼。".into(),
            dark: true,
            color: ThemeColor {
                accent: "#4C7DFF".into(),
                accent_soft: "#7FA6FF".into(),
                fg: "#EAF0FF".into(),
                fg_dim: "#9DAEC9".into(),
                ..ThemeColor::default()
            },
            material: ThemeMaterial {
                top: 16.0,
                span: 10.0,
                cool_g: 2.0,
                cool_b: 16.0,
                alpha: 218.0,
                rim: 40.0,
                blur: 30.0,
            },
            ..Self::default()
        }
    }

    /// 紫夜: the accent moves to violet and the plate keeps a touch more colour;
    /// geometry and motion are untouched so it reads as a repaint, not a redesign.
    pub fn violet() -> Self {
        Self {
            id: "violet".into(),
            name: "紫夜".into(),
            description: "紫色强调色，底板略带环境色，圆角更软一点。".into(),
            dark: true,
            color: ThemeColor {
                accent: "#8B7CFF".into(),
                accent_soft: "#B0A5FF".into(),
                fg: "#F3F0FF".into(),
                fg_dim: "#B4ADD4".into(),
                ..ThemeColor::default()
            },
            material: ThemeMaterial {
                top: 22.0,
                span: 12.0,
                cool_g: 6.0,
                cool_b: 20.0,
                alpha: 210.0,
                rim: 36.0,
                blur: 28.0,
            },
            radius: ThemeRadius { scale: 1.1 },
            ..Self::default()
        }
    }

    /// Shipped with the app; seeded to disk on first run so they can be copied
    /// and edited rather than only selected.
    pub fn builtins() -> Vec<ThemeDoc> {
        vec![Self::graphite(), Self::midnight(), Self::violet(), Self::mist()]
    }

    /// 浅雾 — the light one. It only became possible once the ink was tokenised:
    /// the plate turns near-white, `fg`/`ink` turn near-black, and every
    /// `rgba(var(--fg-rgb), …)` hairline in the CSS inverts with them. The lit
    /// rim stays white (it reads as a highlight on a frosted edge), which is the
    /// one thing a light theme inherits rather than flips.
    pub fn mist() -> Self {
        Self {
            id: "mist".into(),
            name: "浅雾".into(),
            description: "浅色玻璃，深色文字。适合白天/浅色壁纸；原生文字与网页文字一起反相。".into(),
            dark: false,
            color: ThemeColor {
                accent: "#2F6FE4".into(),
                accent_soft: "#4C86F0".into(),
                fg: "#12161C".into(),
                fg_dim: "#4B5563".into(),
                ink: "#12161C".into(),
                ink_dim: "#3E4756".into(),
                danger: "#C4342F".into(),
                ok: "#1E7F5C".into(),
                warn: "#9A5B00".into(),
            },
            material: ThemeMaterial {
                top: 236.0,
                span: 14.0,
                cool_g: 0.0,
                cool_b: 4.0,
                alpha: 232.0,
                rim: 58.0,
                blur: 26.0,
            },
            ..Self::default()
        }
    }

    /// A picker row without the full material table.
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "description": self.description,
            "dark": self.dark,
            "accent": self.color.accent,
        })
    }
}

fn note(msg: &str) {
    use std::io::Write as _;
    let path = crate::paths::work_dir().join("nextdesktop-boxes-debug.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(path) {
        let _ = writeln!(f, "[{}] {msg}", chrono::Local::now().format("%H:%M:%S%.3f"));
    }
}

fn theme_state() -> &'static std::sync::Mutex<ThemeDoc> {
    static ACTIVE_DOC: std::sync::OnceLock<std::sync::Mutex<ThemeDoc>> =
        std::sync::OnceLock::new();
    ACTIVE_DOC.get_or_init(|| std::sync::Mutex::new(ThemeDoc::graphite()))
}

/// The live document. Cloned rather than borrowed: every caller wants a handful
/// of fields for one paint, and a lock held across a GDI call is worse than a
/// 300-byte copy.
pub fn active_doc() -> ThemeDoc {
    theme_state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn set_doc(doc: ThemeDoc) {
    *theme_state().lock().unwrap_or_else(|e| e.into_inner()) = doc;
    LIVE_CHANGED.store(true, Ordering::Relaxed);
}

/// `<config>/themes` — the folder the settings page can open in Explorer.
pub fn themes_dir() -> std::path::PathBuf {
    crate::paths::root().join("themes")
}

/// Write the built-ins that are not on disk yet. Never overwrites: a theme the
/// user edited must survive an app update that re-ships the same id.
pub fn seed_themes() {
    let dir = themes_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    for doc in ThemeDoc::builtins() {
        let path = dir.join(format!("{}.json", doc.id));
        if path.exists() {
            continue;
        }
        if let Ok(text) = serde_json::to_string_pretty(&doc) {
            let _ = std::fs::write(path, format!("{text}\n"));
        }
    }
}

/// Every parseable `*.json` in the themes folder, sorted by id, plus any
/// built-in whose file the user deleted (so the picker is never empty).
pub fn list_themes() -> Vec<ThemeDoc> {
    let mut out: Vec<ThemeDoc> = Vec::new();
    if let Ok(read) = std::fs::read_dir(themes_dir()) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            match serde_json::from_str::<ThemeDoc>(&text) {
                Ok(mut doc) => {
                    // A file's own name wins over a missing id: the id has to be
                    // stable for the config to point at it, the stem is what the
                    // user sees in the folder.
                    if doc.id.trim().is_empty() {
                        doc.id = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("theme")
                            .to_string();
                    }
                    if doc.name.trim().is_empty() {
                        doc.name = doc.id.clone();
                    }
                    if !out.iter().any(|d| d.id == doc.id) {
                        out.push(doc);
                    }
                }
                Err(e) => {
                    note(&format!("theme: {} unreadable: {e}", path.display()));
                }
            }
        }
    }
    for doc in ThemeDoc::builtins() {
        if !out.iter().any(|d| d.id == doc.id) {
            out.push(doc);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn load_theme(id: &str) -> Option<ThemeDoc> {
    let path = themes_dir().join(format!("{id}.json"));
    if let Ok(text) = std::fs::read_to_string(&path) {
        match serde_json::from_str::<ThemeDoc>(&text) {
            Ok(mut doc) => {
                if doc.id.trim().is_empty() {
                    doc.id = id.to_string();
                }
                if doc.name.trim().is_empty() {
                    doc.name = doc.id.clone();
                }
                return Some(doc);
            }
            Err(e) => note(&format!("theme: {id} unreadable: {e}")),
        }
    }
    ThemeDoc::builtins().into_iter().find(|d| d.id == id)
}

/// Make `id` live. Returns the resolved document so the caller can persist the
/// id and answer the page in one shot.
pub fn activate(id: &str) -> Result<ThemeDoc, String> {
    let doc = load_theme(id).ok_or_else(|| format!("主题不存在：{id}"))?;
    set_doc(doc.clone());
    Ok(doc)
}

/// Write a document to `<themes>/<id>.json`. Used by the settings page when it
/// edits the live theme (accent colour, duplicate), so a picker-made theme and
/// a hand-written one are the same artifact on disk.
pub fn save_doc(doc: &ThemeDoc) -> Result<(), String> {
    let id = doc.id.trim();
    if id.is_empty() {
        return Err("主题 id 不能为空".into());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("主题 id 只能用字母、数字、- 和 _".into());
    }
    let dir = themes_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建主题目录失败：{e}"))?;
    let text = serde_json::to_string_pretty(doc).map_err(|e| format!("序列化失败：{e}"))?;
    std::fs::write(dir.join(format!("{id}.json")), format!("{text}\n"))
        .map_err(|e| format!("写主题文件失败：{e}"))?;
    Ok(())
}

/// Delete a user theme. Built-ins are refused: their ids are also the fallback
/// path, and `list_themes` would re-create the row from the built-in table
/// anyway, so deleting one would look like a no-op with a scary dialog.
pub fn delete_doc(id: &str) -> Result<(), String> {
    if ThemeDoc::builtins().iter().any(|d| d.id == id) {
        return Err("内置主题不能删除，直接覆盖它即可".into());
    }
    let path = themes_dir().join(format!("{id}.json"));
    if !path.exists() {
        return Err(format!("主题不存在：{id}"));
    }
    std::fs::remove_file(path).map_err(|e| format!("删除失败：{e}"))
}

/// A fresh id near `base` that no theme is using (`base-copy`, `base-copy-2`, …).
pub fn fresh_id(base: &str) -> String {
    let taken = |id: &str| load_theme(id).is_some();
    let first = format!("{base}-copy");
    if !taken(&first) {
        return first;
    }
    for n in 2..200 {
        let id = format!("{base}-copy-{n}");
        if !taken(&id) {
            return id;
        }
    }
    format!("{base}-copy-{}", chrono::Local::now().timestamp())
}

/// `#rrggbb` / `#rgb` → channels. Anything else resolves to the graphite accent
/// blue, because a typo in a hand-written theme should cost the accent colour,
/// not the window.
pub fn hex_rgb(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim().trim_start_matches('#');
    let expand = |c: u32, scale: u32| ((c * 255 + scale / 2) / scale) as u8;
    match h.len() {
        6 => {
            let v = u32::from_str_radix(h, 16).unwrap_or(0x3B82F6);
            (((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8)
        }
        3 => {
            let v = u32::from_str_radix(h, 16).unwrap_or(0x38F);
            (expand((v >> 8) & 0xF, 0xF), expand((v >> 4) & 0xF, 0xF), expand(v & 0xF, 0xF))
        }
        _ => (0x3B, 0x82, 0xF6),
    }
}

/// `r g b` — the form `rgba(var(--accent-rgb), .4)` needs.
pub fn rgb_triplet(hex: &str) -> String {
    let (r, g, b) = hex_rgb(hex);
    format!("{r} {g} {b}")
}

/// The same tokens as [`css_vars_for`], as name/value pairs a page can apply
/// with `setProperty` one by one — a page must not have its whole `style`
/// attribute replaced, several of them already hang inline styles there.
pub fn css_tokens_for(p: Prefs) -> Vec<(String, String)> {
    let vars = css_vars_for(p);
    vars.split(';')
        .filter_map(|decl| {
            let decl = decl.trim();
            if decl.is_empty() {
                return None;
            }
            let (k, v) = decl.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLASS_CSS: &str = include_str!("../../packages/app-ui/src/glass.css");
    const FLYOUT_CSS: &str = include_str!("../../packages/app-ui/src/flyout.css");

    /// Read a `--token: <number><unit>` declaration. Returns the number only;
    /// the unit is checked by the caller so a `26` in px cannot silently stand
    /// in for `26` in ms.
    fn token(css: &str, name: &str) -> Option<(f64, String)> {
        let needle = format!("{name}:");
        let at = css.find(&needle)? + needle.len();
        let rest = &css[at..];
        let end = rest.find([';', '}'])?;
        let raw = rest[..end].trim();
        let cut = raw
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .unwrap_or(raw.len());
        let num: f64 = raw[..cut].parse().ok()?;
        Some((num, raw[cut..].trim().to_string()))
    }

    fn assert_token(css: &str, name: &str, want: f32, unit: &str) {
        let (got, got_unit) = token(css, name).unwrap_or_else(|| panic!("{name} missing"));
        assert_eq!(got_unit, unit, "{name} unit drifted to {got_unit}");
        assert!(
            (got as f32 - want).abs() < 0.01,
            "{name}: css {got} vs theme {want} — theme.rs is the source of truth"
        );
    }

    #[test]
    fn glass_css_tokens_match_theme() {
        assert_token(GLASS_CSS, "--glass-radius", WINDOW_RADIUS, "px");
        assert_token(GLASS_CSS, "--glass-radius-sm", BOX_RADIUS, "px");
        assert_token(GLASS_CSS, "--glass-radius-xs", CHIP_RADIUS, "px");
        assert_token(GLASS_CSS, "--glass-blur", GLASS_BLUR, "px");
        assert_token(GLASS_CSS, "--dur-fast", DUR_FAST_MS as f32, "ms");
        assert_token(GLASS_CSS, "--dur", DUR_MS as f32, "ms");
        assert_token(GLASS_CSS, "--dur-slow", DUR_SLOW_MS as f32, "ms");
        assert_token(GLASS_CSS, "--dur-fly-in", FLYOUT_IN_MS as f32, "ms");
        assert_token(GLASS_CSS, "--dur-fly-out", FLYOUT_EXIT_MS as f32, "ms");
    }

    /// The flyout overrides the plate radius for its own surface; it must still
    /// be the number the native rounded region is built with, or the plate's arc
    /// and its clip would disagree by a pixel. Both scale with the preset, so
    /// the declaration is a `calc()` over `--radius-scale` with the bare number
    /// inside — checked as a string because there is no single value to read.
    #[test]
    fn flyout_css_radius_matches_native_region() {
        let want = format!("calc({}px * var(--radius-scale))", FLYOUT_RADIUS as i32);
        assert!(
            FLYOUT_CSS.contains(&want),
            "flyout.css --glass-radius-sm must be `{want}` — theme.rs is the source of truth"
        );
        // And at the standard preset the two resolutions agree exactly.
        assert_eq!(round1(FLYOUT_RADIUS * radius_scale(Radius::Standard)), FLYOUT_RADIUS as f64);
    }

    /// The string pushed to a window has to carry every token the CSS reads,
    /// otherwise a preset swap would silently miss one.
    #[test]
    fn css_vars_cover_the_numeric_tokens() {
        let vars = css_vars();
        for name in [
            "--glass-radius:",
            "--glass-radius-sm:",
            "--glass-radius-xs:",
            "--glass-blur:",
            "--dur-fast:",
            "--dur:",
            "--dur-slow:",
            "--dur-fly-in:",
            "--dur-fly-out:",
            "--mat-alpha:",
            "--mat-rim:",
            "--mat-sat:",
            "--mat-bright:",
            "--mat-blur:",
            "--radius-scale:",
        ] {
            assert!(vars.contains(name), "css_vars() lost {name}");
        }
    }

    /// The CSS literals are the graphite default. If those drift the app boots
    /// with a different material than the preset says.
    #[test]
    fn css_mat_literals_are_the_graphite_default() {
        let g = tune_of(Material::Graphite);
        assert_token(GLASS_CSS, "--mat-alpha", g.alpha, "");
        assert_token(GLASS_CSS, "--mat-rim", g.rim, "");
        assert_token(GLASS_CSS, "--mat-sat", g.sat, "");
        assert_token(GLASS_CSS, "--radius-scale", 1.0, "");
    }

    /// A preset is a multiplier, so the ordering has to survive: 更透 < 石墨 < 更实,
    /// and 圆润 > 标准 > 紧凑. Cheap guard against a tune table edit that flips one.
    #[test]
    fn presets_keep_their_intended_order() {
        assert!(tune_of(Material::Clear).alpha < tune_of(Material::Graphite).alpha);
        assert!(tune_of(Material::Solid).alpha > tune_of(Material::Graphite).alpha);
        assert!(radius_scale(Radius::Round) > radius_scale(Radius::Standard));
        assert!(radius_scale(Radius::Standard) > radius_scale(Radius::Tight));
        assert!(motion_scale(Motion::Calm) < motion_scale(Motion::Standard));
    }

    /// The default document *is* the table at the top of this file, value for
    /// value. If someone edits a constant and forgets the doc default, the
    /// graphite theme would boot with a material nobody chose.
    #[test]
    fn graphite_doc_reproduces_the_constants() {
        let d = ThemeDoc::graphite();
        assert_eq!(d.material.top, GLASS_TOP);
        assert_eq!(d.material.span, GLASS_SPAN);
        assert_eq!(d.material.cool_g, GLASS_COOL_G);
        assert_eq!(d.material.cool_b, GLASS_COOL_B);
        assert_eq!(d.material.alpha, GLASS_ALPHA);
        assert_eq!(d.material.rim, GLASS_RIM_ALPHA);
        assert_eq!(d.material.blur, GLASS_BLUR);
        assert_eq!(d.motion.scale, 1.0);
        assert_eq!(d.radius.scale, 1.0);
    }

    /// A three-line theme has to parse: every field is `#[serde(default)]`, so a
    /// user writing only an accent must not be forced to copy the whole table.
    #[test]
    fn a_minimal_theme_falls_back_field_by_field() {
        let doc: ThemeDoc =
            serde_json::from_str(r##"{ "id": "ink", "name": "墨", "color": { "accent": "#7C5CFF" } }"##)
                .expect("minimal theme must parse");
        assert_eq!(doc.color.accent, "#7C5CFF");
        assert_eq!(doc.color.fg, ThemeColor::default().fg, "unset ink must default");
        assert_eq!(doc.material, ThemeMaterial::default(), "unset material must default");
        assert!(doc.dark, "dark defaults to true");
    }

    /// Colours travel through `css_vars_with` as written, and the accent also as
    /// a channel triplet so `rgba(var(--accent-rgb), .4)` works.
    #[test]
    fn theme_colors_reach_the_token_map() {
        let mut doc = ThemeDoc::violet();
        doc.color.accent = "#8B7CFF".into();
        let vars = css_vars_with(Prefs::default(), &doc);
        assert!(vars.contains("--accent:#8B7CFF;"), "accent missing: {vars}");
        assert!(vars.contains("--accent-rgb:139 124 255;"), "accent rgb wrong: {vars}");
        assert!(vars.contains("--fg:#F3F0FF;"), "fg missing: {vars}");
    }

    /// A theme's own scales compose with the presets instead of replacing them.
    #[test]
    fn theme_scales_multiply_with_the_presets() {
        let doc = ThemeDoc {
            radius: ThemeRadius { scale: 1.1 },
            motion: ThemeMotion { scale: 0.5 },
            ..ThemeDoc::graphite()
        };
        let vars = css_vars_with(Prefs { material: Material::Graphite, motion: Motion::Standard, radius: Radius::Round }, &doc);
        // 22 * 1.25 * 1.1 = 30.25 -> rounded to one decimal
        assert!(vars.contains("--glass-radius:30.3px;"), "radius composition wrong: {vars}");
        // 220 * 1.0 * 0.5 = 110
        assert!(vars.contains("--dur:110ms;"), "motion composition wrong: {vars}");
    }

    /// What gets written to `themes/<id>.json` must parse back to the same
    /// document — the picker, the disk and `activate()` must agree on the field
    /// spelling, or a built-in would silently lose its material on reload.
    #[test]
    fn builtins_survive_a_disk_round_trip() {
        for doc in ThemeDoc::builtins() {
            let text = serde_json::to_string_pretty(&doc).expect("builtin must serialise");
            let back: ThemeDoc = serde_json::from_str(&text).expect("builtin must parse back");
            assert_eq!(back, doc, "{} lost fields on a round trip", doc.id);
        }
    }

    /// The graphite document must reproduce what the native painters hardcoded
    /// before the ink was tokenised — the clock was (245,249,255), the date line
    /// and labels (196,208,226), the weekday tint (150,206,255). A "themeable"
    /// default that shifts the shipped look is a bug, not a feature.
    #[test]
    fn graphite_ink_matches_the_painted_literals() {
        let d = ThemeDoc::graphite();
        assert_eq!(hex_rgb(&d.color.ink), (245, 249, 255));
        assert_eq!(hex_rgb(&d.color.ink_dim), (196, 208, 226));
        assert_eq!(hex_rgb(&d.color.accent_soft), (150, 206, 255));
        assert_eq!(hex_rgb(&d.color.fg), (255, 255, 255));
    }

    /// A light theme must invert the ink and lift the plate; if someone edits
    /// 浅雾 to a dark palette by accident the ink would vanish on the glass.
    #[test]
    fn the_light_theme_inverts_ink_against_its_plate() {
        let d = ThemeDoc::mist();
        assert!(!d.dark, "mist is the light one");
        let (r, g, b) = hex_rgb(&d.color.ink);
        assert!(
            (r as u32 + g as u32 + b as u32) / 3 < 80,
            "light theme needs dark ink, got {r},{g},{b}"
        );
        assert!(d.material.top > 200.0, "light theme needs a light plate");
    }

    #[test]
    fn hex_colors_parse_in_both_forms_and_survive_typos() {
        assert_eq!(hex_rgb("#3B82F6"), (0x3B, 0x82, 0xF6));
        assert_eq!(hex_rgb("3b82f6"), (0x3B, 0x82, 0xF6));
        assert_eq!(hex_rgb("#fff"), (255, 255, 255));
        assert_eq!(hex_rgb("nonsense"), (0x3B, 0x82, 0xF6), "a typo must fall back, not panic");
        assert_eq!(rgb_triplet("#8B7CFF"), "139 124 255");
    }
}
