use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeatherSnapshotDto {
    pub latitude: f64,
    pub longitude: f64,
    pub timezone: String,
    #[serde(rename = "temperatureC")]
    pub temperature_c: f64,
    #[serde(rename = "weatherCode")]
    pub weather_code: i32,
    #[serde(rename = "windSpeedKmh")]
    pub wind_speed_kmh: f64,
    #[serde(rename = "windDirectionDeg")]
    pub wind_direction_deg: f64,
    #[serde(rename = "precipitationMm")]
    pub precipitation_mm: f64,
    #[serde(rename = "rainMm")]
    pub rain_mm: f64,
    #[serde(rename = "snowfallCm")]
    pub snowfall_cm: f64,
    #[serde(rename = "cloudCover")]
    pub cloud_cover: f64,
    #[serde(rename = "isDay")]
    pub is_day: bool,
    pub fx: String,
    pub intensity: f64,
    #[serde(rename = "fetchedAt")]
    pub fetched_at: String,
}

/// Short Chinese condition text for the dock gadget. Kept to three characters
/// so the column never overflows its fixed width.
pub fn condition_zh(code: i32) -> &'static str {
    match code {
        0 => "晴",
        1 => "多云",
        2 => "多云",
        3 => "阴",
        45 | 48 => "雾",
        51 | 53 | 55 => "毛毛雨",
        56 | 57 => "冻毛雨",
        61 => "小雨",
        63 => "中雨",
        65 => "大雨",
        66 | 67 => "冻雨",
        71 => "小雪",
        73 | 75 => "中雪",
        77 => "雪粒",
        80 | 81 => "阵雨",
        82 => "强阵雨",
        85 | 86 => "阵雪",
        95 => "雷雨",
        96 | 99 => "雷暴",
        _ => "多云",
    }
}

/// Big line of the dock gadget. Rounding -0.4 would print `-0°`, so normalise
/// the negative zero away before it reaches the label.
pub fn gadget_temp(temperature_c: f64) -> String {
    let rounded = temperature_c.round();
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{rounded}°")
}

fn fx_from_wmo(code: i32) -> &'static str {
    match code {
        0 | 1 => "clear",
        2 | 3 => "cloudy",
        45 => "fog",
        48 => "frost",
        51 | 53 | 55 | 56 => "drizzle",
        57 => "frost",
        61 | 63 | 65 | 66 => "rain",
        67 => "hail",
        71 | 73 | 75 => "snow",
        77 => "frost",
        80 | 81 | 82 => "shower",
        85 | 86 => "snow_shower",
        95 | 96 | 99 => "thunder",
        _ => "cloudy",
    }
}

fn compute_intensity(precipitation_mm: f64, rain_mm: f64, snowfall_cm: f64, code: i32, fx: &str) -> f64 {
    match fx {
        "thunder" => 0.85,
        "fog" => 0.45,
        "clear" | "cloudy" => 0.0,
        _ => {
            let precip = precipitation_mm.max(rain_mm).max(snowfall_cm * 10.0);
            if precip > 0.0 {
                (0.25 + precip / 8.0).min(1.0)
            } else if code >= 65 || code >= 82 {
                0.9
            } else if code >= 61 || code >= 80 {
                0.65
            } else if code >= 71 || code >= 85 {
                0.7
            } else if code >= 51 {
                0.35
            } else {
                0.4
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct OpenMeteoResponse {
    latitude: f64,
    longitude: f64,
    timezone: String,
    current: OpenMeteoCurrent,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoCurrent {
    temperature_2m: f64,
    weather_code: i32,
    wind_speed_10m: f64,
    wind_direction_10m: f64,
    precipitation: f64,
    rain: f64,
    snowfall: f64,
    cloud_cover: f64,
    is_day: i32,
}

pub async fn fetch_current(lat: f64, lon: f64) -> Result<WeatherSnapshotDto, String> {
    // Primary + fallback endpoints (CN networks often stall on the first host).
    let urls = [
        format!(
            "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}\
             &current=temperature_2m,weather_code,wind_speed_10m,wind_direction_10m,\
             precipitation,rain,snowfall,cloud_cover,is_day\
             &timezone=auto"
        ),
        format!(
            "https://api.open-meteo.com/v1/forecast?latitude={lat:.3}&longitude={lon:.3}\
             &current=temperature_2m,weather_code,wind_speed_10m,wind_direction_10m,\
             precipitation,rain,snowfall,cloud_cover,is_day\
             &timezone=auto"
        ),
    ];

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .connect_timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;

    let mut last_err = String::from("Open-Meteo 不可达");
    for url in &urls {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => {
                let body: OpenMeteoResponse = match resp.json().await {
                    Ok(b) => b,
                    Err(e) => {
                        last_err = format!("Open-Meteo 解析失败: {e}");
                        continue;
                    }
                };
                let fx = fx_from_wmo(body.current.weather_code).to_string();
                let intensity = compute_intensity(
                    body.current.precipitation,
                    body.current.rain,
                    body.current.snowfall,
                    body.current.weather_code,
                    &fx,
                );
                return Ok(WeatherSnapshotDto {
                    latitude: body.latitude,
                    longitude: body.longitude,
                    timezone: body.timezone,
                    temperature_c: body.current.temperature_2m,
                    weather_code: body.current.weather_code,
                    wind_speed_kmh: body.current.wind_speed_10m,
                    wind_direction_deg: body.current.wind_direction_10m,
                    precipitation_mm: body.current.precipitation,
                    rain_mm: body.current.rain,
                    snowfall_cm: body.current.snowfall,
                    cloud_cover: body.current.cloud_cover,
                    is_day: body.current.is_day == 1,
                    fx,
                    intensity,
                    fetched_at: chrono::Utc::now().to_rfc3339(),
                });
            }
            Ok(resp) => {
                last_err = format!("Open-Meteo HTTP {}", resp.status());
            }
            Err(e) => {
                last_err = format!("Open-Meteo 请求失败: {e}");
            }
        }
    }
    Err(last_err)
}
