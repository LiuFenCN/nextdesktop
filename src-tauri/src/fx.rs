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