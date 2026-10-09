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