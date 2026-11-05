use serde_json::json;

/// Multi-provider IP geolocation. Does NOT silently fall back to Beijing.
pub async fn geo_from_ip() -> Result<serde_json::Value, String> {
    let client = crate::weather::http_client();

    // Free tiers are per-IP and modest (ip-api.com is HTTP-only and capped
    // around 45 req/min, ipapi.co around 1000/day), so this list must stay
    // duplicate-free: it used to carry the same ip-api.com URL twice, which
    // spent two hits of the cheapest quota on every failed lookup.
    let endpoints: [(&str, &str); 4] = [
        // Fast local-friendly first; HTTPS fallbacks after.
        (
            "ip-api.com",
            "http://ip-api.com/json/?fields=status,lat,lon,city,countryCode",
        ),
        ("ipwho.is", "https://ipwho.is/"),
        ("ipapi.co", "https://ipapi.co/json/"),
        ("ipinfo.io", "https://ipinfo.io/json"),
    ];

    for (source, url) in endpoints {
        let Ok(r) = client.get(url).send().await else {
            continue;
        };
        let Ok(v) = r.json::<serde_json::Value>().await else {
            continue;
        };
        let (lat, lon, city, country) = extract_geo(source, &v);
        if lat.abs() > 0.01 || lon.abs() > 0.01 {
            return Ok(json!({
                "lat": lat,
                "lon": lon,
                "city": city,
                "country": country,
                "source": source
            }));
        }
    }

    Err("IP 定位失败，请手动搜索城市".into())
}

fn extract_geo(source: &str, v: &serde_json::Value) -> (f64, f64, String, String) {
    match source {
        "ip-api.com" | "ip-api.com-proto" => {
            if v.get("status").and_then(|x| x.as_str()) != Some("success") {
                return (0.0, 0.0, String::new(), String::new());
            }
            (
                v.get("lat").and_then(|x| x.as_f64()).unwrap_or(0.0),
                v.get("lon").and_then(|x| x.as_f64()).unwrap_or(0.0),
                v.get("city").and_then(|x| x.as_str()).unwrap_or("").into(),
                v.get("countryCode")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .into(),
            )
        }
        "ipwho.is" => (
            v.pointer("/latitude")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0),
            v.pointer("/longitude")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0),
            v.pointer("/city")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .into(),
            v.pointer("/country_code")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .into(),
        ),
        "ipapi.co" => (
            v.get("latitude").and_then(|x| x.as_f64()).unwrap_or(0.0),
            v.get("longitude").and_then(|x| x.as_f64()).unwrap_or(0.0),
            v.get("city").and_then(|x| x.as_str()).unwrap_or("").into(),
            v.get("country_code")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .into(),
        ),
        "ipinfo.io" => {
            // "loc": "39.9,116.4"
            let loc = v.get("loc").and_then(|x| x.as_str()).unwrap_or("");
            let mut it = loc.split(',');
            let lat = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0.0);
            let lon = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0.0);
            (
                lat,
                lon,
                v.get("city").and_then(|x| x.as_str()).unwrap_or("").into(),
                v.get("country")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .into(),
            )
        }
        _ => (0.0, 0.0, String::new(), String::new()),
    }
}

pub async fn geocode_city(name: &str) -> Result<serde_json::Value, String> {
    let client = crate::weather::http_client();
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=8&language=zh&format=json",
        urlencoding_lite(name)
    );
    let r = client.get(&url).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("geocoding HTTP {}", r.status()));
    }
    let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
    let mut list = Vec::new();
    if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
        for it in arr.iter().take(8) {
            list.push(json!({
                "name": it.get("name").cloned().unwrap_or(json!("")),
                "lat": it.get("latitude").cloned().unwrap_or(json!(0)),
                "lon": it.get("longitude").cloned().unwrap_or(json!(0)),
                "country": it.get("country_code").cloned().unwrap_or(json!("")),
                "admin": it.get("admin1").cloned().unwrap_or(json!("")),
            }));
        }
    }
    Ok(json!({ "results": list }))
}

fn urlencoding_lite(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
