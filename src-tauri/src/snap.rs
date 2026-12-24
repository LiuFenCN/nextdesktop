//! Magnetic alignment for the per-item desktop windows.
//!
//! Each widget/box is its own window moved by `platform::drag_by_cursor`, which
//! otherwise just follows the cursor. This module supplies the snapping part:
//! the moving window's left / centre / right edges are pulled onto
//!   * the monitor work area's left edge, centre line and right edge,
//!   * the same for top / middle / bottom (so a widget can sit dead centre),
//!   * every other widget and box (edge-to-edge and centre-to-centre), and
//!   * the dock strip.
//!
//! Targets are collected once, when the drag starts: nothing else can move while
//! the user is dragging, and re-reading two config files 125 times a second from
//! the drag thread would be wasteful.

use crate::platform::monitors;

/// Vertical (x) and horizontal (y) guide lines, physical pixels, plus the
/// magnet radius in the same unit.
pub struct Targets {
    v: Vec<i32>,
    h: Vec<i32>,
    tol: i32,
}

/// Collect every guide line relevant to the window `hwnd`, skipping the window
/// being dragged (`self_label`, e.g. `widget-w-clock` / `box-box-desktop`).
pub fn collect(hwnd: isize, self_label: &str) -> Targets {
    let mon = monitors::from_hwnd(hwnd).unwrap_or_else(monitors::primary);
    let s = mon.scale();
    let l = mon.work_x;
    let t = mon.work_y;
    let r = l + mon.work_width;
    let b = t + mon.work_height;

    let mut v = vec![l, (l + r) / 2, r];
    let mut h = vec![t, (t + b) / 2, b];

    // Other widgets.
    let widgets = crate::widgets::load_widgets();
    if widgets.layer_enabled {
        for w in &widgets.widgets {
            if !w.visible || w.id.is_empty() {
                continue;
            }
            if self_label == format!("widget-{}", w.id) {
                continue;
            }
            push_rect(&mut v, &mut h, w.x, w.y, w.w, w.h, s);
        }
    }

    // Other boxes. A collapsed box is a capsule (see `box_windows::win_size`).
    let boxes = crate::desktop_boxes::load_boxes();
    if boxes.layer_enabled {
        for b in &boxes.boxes {
            if !b.visible || b.id.is_empty() {
                continue;
            }
            if self_label == format!("box-{}", b.id) {
                continue;
            }
            let bh = if b.collapsed { 36.0 } else { b.h };
            push_rect(&mut v, &mut h, b.x, b.y, b.w, bh, s);
        }
    }

    // The dock strip: physical pixels already. A dock drag passes `"dock"` as
    // its own label so it does not magnet onto itself.
    if !self_label.starts_with("dock") {
        if let Some((dl, dt, dr, db)) = crate::dock_native::dock_window_rect() {
            v.push(dl);
            v.push((dl + dr) / 2);
            v.push(dr);
            h.push(dt);
            h.push((dt + db) / 2);
            h.push(db);
        }
    }

    Targets {
        v,
        h,
        // 12 logical px of pull — enough to feel decisive, small enough that a
        // deliberate 20 px offset stays where the user put it.
        tol: (12.0 * s).round() as i32,
    }
}

fn push_rect(v: &mut Vec<i32>, h: &mut Vec<i32>, x: f64, y: f64, w: f64, hh: f64, s: f32) {
    let l = (x * s as f64).round() as i32;
    let t = (y * s as f64).round() as i32;
    let r = l + (w * s as f64).round() as i32;
    let b = t + (hh * s as f64).round() as i32;
    v.push(l);
    v.push((l + r) / 2);
    v.push(r);
    h.push(t);
    h.push((t + b) / 2);
    h.push(b);
}

impl Targets {
    /// Pull `(x, y, w, h)` onto the nearest guide line per axis.
    pub fn apply(&self, x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
        (x + best_delta(&self.v, &[x, x + w / 2, x + w], self.tol),
         y + best_delta(&self.h, &[y, y + h / 2, y + h], self.tol))
    }

    /// Nearest vertical guide to `x` within the magnet radius — used by the dock
    /// so a dragged strip can centre itself on a box or widget.
    pub fn nearest_v(&self, x: i32) -> Option<i32> {
        let mut best: Option<i32> = None;
        for &line in &self.v {
            let d = line - x;
            if d.abs() <= self.tol
                && best
                    .map(|b: i32| d.abs() < (b - x).abs())
                    .unwrap_or(true)
            {
                best = Some(line);
            }
        }
        best
    }
}

fn best_delta(lines: &[i32], edges: &[i32], tol: i32) -> i32 {
    let mut best: Option<i32> = None;
    for &line in lines {
        for &edge in edges {
            let d = line - edge;
            if d.abs() <= tol && best.map(|b| d.abs() < b.abs()).unwrap_or(true) {
                best = Some(d);
            }
        }
    }
    best.unwrap_or(0)
}
