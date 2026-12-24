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

fn compute_intensity(
    precipitation_mm: f64,
    rain_mm: f64,
    snowfall_cm: f64,
    code: i32,
    fx: &str,
) -> f64 {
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

/// A parked reading younger than the refresher's own cadence (10 min) is one the
/// app can reuse instead of asking the API again. Anything unparsable or from
/// the future counts as stale, so a clock jump backwards re-reads the sky rather
/// than serving a reading that never expires.
pub fn reading_is_fresh(fetched_at: &str) -> bool {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(fetched_at) else {
        return false;
    };
    chrono::Utc::now()
        .signed_duration_since(t.with_timezone(&chrono::Utc))
        .to_std()
        .ok()
        .is_some_and(|age| age < std::time::Duration::from_secs(600))
}

/// One client for the whole process. `Client::builder().build()` allocates a
/// fresh connection pool and TLS config, so building it per request threw away
/// the keep-alive connection the 10-minute refresher had already paid for: every
/// weather action re-did DNS and a handshake.
pub fn http_client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(6))
            .connect_timeout(std::time::Duration::from_secs(3))
            .build()
            .unwrap_or_default()
    })
}

pub async fn fetch_current(lat: f64, lon: f64) -> Result<WeatherSnapshotDto, String> {
    // One endpoint. The second candidate used to be the *same host* with the
    // coordinates rounded to three decimals, so a stall there retried the very
    // same request and the worst case was two full timeouts back to back — with
    // the settings panel disabled throughout. The 10-minute round is the retry.
    let urls = [format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}\
         &current=temperature_2m,weather_code,wind_speed_10m,wind_direction_10m,\
         precipitation,rain,snowfall,cloud_cover,is_day\
         &timezone=auto"
    )];

    let client = http_client();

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
    // Open-Meteo is unreachable for some networks (measured on this machine:
    // connect simply hangs while other hosts answer in milliseconds), which left
    // the widget on "还没有天气读数" forever. wttr.in answers on those networks,
    // at the cost of a much coarser (WW-style) condition code.
    match fetch_wttr(lat, lon).await {
        Ok(snap) => Ok(snap),
        Err(e) => Err(format!("{last_err}；备用源 wttr.in 也失败: {e}")),
    }
}

/// Fallback reading. wttr.in speaks WW codes and text, so the numbers are
/// mapped back onto the WMO codes the rest of the app already understands.
async fn fetch_wttr(lat: f64, lon: f64) -> Result<WeatherSnapshotDto, String> {
    #[derive(Deserialize)]
    struct Current {
        #[serde(rename = "temp_C")]
        temp_c: String,
        #[serde(rename = "weatherCode")]
        code: String,
        #[serde(rename = "windspeedKmph")]
        wind_kmph: String,
        #[serde(rename = "winddirDegree")]
        wind_deg: String,
        #[serde(rename = "precipMM")]
        precip_mm: String,
        #[serde(rename = "cloudcover")]
        cloud: String,
    }
    #[derive(Deserialize)]
    struct Root {
        current_condition: Vec<Current>,
    }

    let url = format!("https://wttr.in/{lat:.4},{lon:.4}?format=j1");
    let resp = http_client()
        .get(&url)
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| format!("wttr.in 请求失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("wttr.in HTTP {}", resp.status()));
    }
    let body: Root = resp
        .json()
        .await
        .map_err(|e| format!("wttr.in 解析失败: {e}"))?;
    let cur = body
        .current_condition
        .first()
        .ok_or_else(|| "wttr.in 没有当前读数".to_string())?;

    let ww: i32 = cur.code.trim().parse().unwrap_or(113);
    let code = ww_to_wmo(ww);
    let temperature_c: f64 = cur.temp_c.trim().parse().unwrap_or(0.0);
    let wind_speed_kmh: f64 = cur.wind_kmph.trim().parse().unwrap_or(0.0);
    let wind_direction_deg: f64 = cur.wind_deg.trim().parse().unwrap_or(0.0);
    let precipitation_mm: f64 = cur.precip_mm.trim().parse().unwrap_or(0.0);
    let cloud_cover: f64 = cur.cloud.trim().parse().unwrap_or(0.0);
    let fx = fx_from_wmo(code).to_string();
    let snowfall_cm = if matches!(code, 71 | 73 | 75 | 77 | 85 | 86) {
        precipitation_mm * 0.7
    } else {
        0.0
    };
    let rain_mm = if snowfall_cm > 0.0 { 0.0 } else { precipitation_mm };
    let intensity = compute_intensity(precipitation_mm, rain_mm, snowfall_cm, code, &fx);
    // wttr.in does not report day/night; six-to-six is close enough for the
    // sun/moon glyph on a clock-sized panel.
    let hour = chrono::Local::now().format("%H").to_string();
    let hour: u32 = hour.parse().unwrap_or(12);
    let is_day = (6..18).contains(&hour);

    Ok(WeatherSnapshotDto {
        latitude: lat,
        longitude: lon,
        timezone: "auto".to_string(),
        temperature_c,
        weather_code: code,
        wind_speed_kmh,
        wind_direction_deg,
        precipitation_mm,
        rain_mm,
        snowfall_cm,
        cloud_cover,
        is_day,
        fx,
        intensity,
        fetched_at: chrono::Utc::now().to_rfc3339(),
    })
}

/// WW (wttr.in) → WMO, coarse but honest: every bucket lands on a code that
/// `condition_zh` and `fx_from_wmo` already know.
fn ww_to_wmo(ww: i32) -> i32 {
    match ww {
        113 => 0,
        116 => 2,
        119 | 122 => 3,
        143 | 248 | 260 => 45,
        176 | 263 | 266 | 293 | 296 | 353 => 61,
        299 | 302 | 356 => 63,
        305 | 308 | 359 => 65,
        179 | 323 | 326 | 368 => 71,
        227 | 230 | 329 | 332 | 335 | 338 | 371 | 392 | 395 => 73,
        182 | 185 | 281 | 284 | 311 | 314 | 362 | 365 | 374 | 377 => 63,
        350 => 77,
        200 | 386 | 389 => 95,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::reading_is_fresh;

    fn stamp(age_secs: i64) -> String {
        (chrono::Utc::now() - chrono::Duration::seconds(age_secs)).to_rfc3339()
    }

    /// The toggle path may only serve the parked reading while it is younger
    /// than the refresher's own round; older than that it goes to the network.
    #[test]
    fn only_a_reading_within_the_refresh_period_counts_as_fresh() {
        assert!(reading_is_fresh(&stamp(60)));
        assert!(reading_is_fresh(&stamp(599)));
        assert!(!reading_is_fresh(&stamp(601)));
        assert!(!reading_is_fresh(&stamp(3600)));
    }

    /// A clock that jumped backwards leaves the stamp in the future, which is
    /// not a reading to keep serving forever.
    #[test]
    fn unparsable_and_future_timestamps_are_stale() {
        assert!(!reading_is_fresh("not a timestamp"));
        assert!(!reading_is_fresh(&stamp(-3600)));
    }
}
