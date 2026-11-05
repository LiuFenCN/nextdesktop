use serde::{Deserialize, Serialize};

pub type FxPresetDto = String;

/// Frontend sends camelCase (`windDeg`); also accept snake_case aliases.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FxConfigDto {
    pub preset: FxPresetDto,
    pub intensity: f64,
    pub quality: String,
    #[serde(alias = "wind_deg")]
    pub wind_deg: f64,
    #[serde(alias = "wind_speed_kmh")]
    pub wind_speed_kmh: f64,
    pub paused: bool,
    /// wallpaper | immersive
    #[serde(alias = "overlay_mode")]
    pub overlay_mode: String,
    /// The live weather is allowed to drive preset/intensity/wind. `false` =
    /// the user is previewing a chosen effect, so the periodic fetch updates
    /// the dock gadget but must leave the visuals alone. This used to be a
    /// panel-local flag, so a restart (or the next fetch round) threw the
    /// preview away without telling anyone.
    #[serde(alias = "follow_weather")]
    pub follow_weather: bool,
    /// Special-FX schedule window ("HH:mm", cross-midnight allowed).
    /// `None` = not stated by this payload, keep what is stored; `Some("")`
    /// = explicitly cleared. Partial saves (preset only) rely on this.
    #[serde(alias = "schedule_start")]
    pub schedule_start: Option<String>,
    #[serde(alias = "schedule_end")]
    pub schedule_end: Option<String>,
}

impl Default for FxConfigDto {
    fn default() -> Self {
        // Boot stays silent: rain only after the user enables the weather
        // layer or applies an FX preset — otherwise the toggle lies.
        Self {
            preset: "clear".into(),
            intensity: 0.0,
            quality: "balanced".into(),
            wind_deg: 200.0,
            wind_speed_kmh: 12.0,
            paused: false,
            overlay_mode: "wallpaper".into(),
            follow_weather: true,
            schedule_start: None,
            schedule_end: None,
        }
    }
}

impl FxConfigDto {
    /// A payload that omits the schedule keeps the stored one — partial saves
    /// (weather preset only) must not clear the user's window.
    pub fn keep_schedule_from(&mut self, current: &Self) {
        if self.schedule_start.is_none() {
            self.schedule_start = current.schedule_start.clone();
        }
        if self.schedule_end.is_none() {
            self.schedule_end = current.schedule_end.clone();
        }
    }

    /// True when `minutes` (since local midnight) falls OUTSIDE the FX schedule
    /// window, i.e. the layer must hold still. No window, an unparsable one or
    /// a zero-length one never blocks — a schedule the user did not write has to
    /// stay out of the way. Cross-midnight (`21:30` → `06:00`) is the whole
    /// point of the feature, so it is the normal case, not an error.
    pub fn schedule_blocks(&self, minutes: u32) -> bool {
        let (Some(start), Some(end)) = (
            self.schedule_start.as_deref().and_then(parse_hhmm),
            self.schedule_end.as_deref().and_then(parse_hhmm),
        ) else {
            return false;
        };
        if start == end {
            return false;
        }
        if start < end {
            minutes < start || minutes >= end
        } else {
            minutes < start && minutes >= end
        }
    }

    /// Whether the particles should be held: the panel's own pause, or a closed
    /// schedule window. Both the wallpaper layer and the native rain layer read
    /// this, so the two can no longer disagree about when the FX is "on".
    pub fn is_paused(&self) -> bool {
        self.paused || self.schedule_blocks(minutes_of_day())
    }
}

fn parse_hhmm(raw: &str) -> Option<u32> {
    let (h, m) = raw.trim().split_once(':')?;
    let h: u32 = h.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}

/// Minutes since local midnight — `--selftest` asks the schedule directly, so a
/// "weather does nothing" report has an answer without launching the engine.
pub(crate) fn minutes_of_day() -> u32 {
    use chrono::{Local, Timelike};
    let now = Local::now();
    now.hour() * 60 + now.minute()
}

pub struct FxState {
    pub config: FxConfigDto,
}
impl Default for FxState {
    fn default() -> Self {
        Self {
            config: FxConfigDto::default(),
        }
    }
}
#[cfg(test)]
mod schedule_tests {
    use super::FxConfigDto;

    fn window(start: &str, end: &str) -> FxConfigDto {
        let mut cfg = FxConfigDto::default();
        cfg.schedule_start = Some(start.into());
        cfg.schedule_end = Some(end.into());
        cfg
    }

    #[test]
    fn a_day_window_blocks_the_night() {
        let cfg = window("08:00", "22:00");
        assert!(!cfg.schedule_blocks(9 * 60), "inside the window");
        assert!(!cfg.schedule_blocks(8 * 60), "the start minute is inside");
        assert!(cfg.schedule_blocks(22 * 60), "the end minute is outside");
        assert!(cfg.schedule_blocks(3 * 60), "before the window");
    }

    #[test]
    fn a_cross_midnight_window_blocks_the_day() {
        // The advertised case: rain from 21:30 until 06:00 the next morning.
        let cfg = window("21:30", "06:00");
        assert!(!cfg.schedule_blocks(22 * 60), "late evening is inside");
        assert!(!cfg.schedule_blocks(2 * 60), "early morning is inside");
        assert!(!cfg.schedule_blocks(21 * 60 + 30), "exactly at the start");
        assert!(cfg.schedule_blocks(6 * 60), "exactly at the end");
        assert!(cfg.schedule_blocks(12 * 60), "midday is outside");
    }

    #[test]
    fn nothing_useful_closes_the_window() {
        let mut none = FxConfigDto::default();
        assert!(!none.schedule_blocks(0));
        none.schedule_start = Some("21:30".into());
        assert!(!none.schedule_blocks(12 * 60), "half a window is no window");
        assert!(
            window("21:30", "21:30").schedule_blocks(12 * 60) == false,
            "empty window"
        );
        assert!(
            !window("banana", "06:00").schedule_blocks(3 * 60),
            "unparsable input must not silence the layer"
        );
        assert!(
            !window("25:00", "06:00").schedule_blocks(3 * 60),
            "out of range"
        );
    }
}
