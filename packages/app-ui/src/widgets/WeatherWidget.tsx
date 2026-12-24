// Weather widget — reuses the engine's cached Open-Meteo reading (the same one
// the dock gadget and the FX preset use), so nothing here spends a second
// request on the same sky.
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { WeatherSnapshot } from "@nextdesktop/shared";
import type { BodyProps } from "./Panel";

type Location = { city: string; lat: number; lon: number };

function label(code: number): string {
  if (code === 0) return "晴";
  if (code === 1) return "晴间多云";
  if (code === 2) return "多云";
  if (code === 3) return "阴";
  if (code === 45 || code === 48) return "雾";
  if (code >= 51 && code <= 55) return "毛毛雨";
  if (code === 56 || code === 57) return "冻毛雨";
  if (code === 61) return "小雨";
  if (code === 63) return "中雨";
  if (code === 65) return "大雨";
  if (code === 66 || code === 67) return "冻雨";
  if (code === 71) return "小雪";
  if (code === 73) return "中雪";
  if (code === 75) return "大雪";
  if (code === 77) return "雪粒";
  if (code === 80 || code === 81) return "阵雨";
  if (code === 82) return "强阵雨";
  if (code === 85 || code === 86) return "阵雪";
  if (code === 95) return "雷雨";
  if (code === 96 || code === 99) return "雷暴";
  return "多云";
}

function glyph(code: number, day: boolean): string {
  if (code === 0 || code === 1) return day ? "☀" : "🌙";
  if (code === 2) return day ? "⛅" : "☁";
  if (code === 3) return "☁";
  if (code === 45 || code === 48) return "🌫";
  if (code >= 51 && code <= 57) return "🌦";
  if (code >= 61 && code <= 67) return "🌧";
  if (code >= 71 && code <= 77) return "🌨";
  if (code >= 80 && code <= 82) return "🌧";
  if (code >= 85 && code <= 86) return "🌨";
  if (code >= 95) return "⛈";
  return "☁";
}

export function WeatherWidget({ widget, onOptions }: BodyProps) {
  const [snap, setSnap] = useState<WeatherSnapshot | null>(null);
  const [loc, setLoc] = useState<Location | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  // Mirrors `snap` for the retry loop below: a state read inside a timer would
  // capture the first render's value.
  const snapRef = useRef<WeatherSnapshot | null>(null);

  const pull = useCallback(async () => {
    try {
      const [w, cfg] = await Promise.all([
        invoke<WeatherSnapshot | null>("weather_last"),
        invoke<{ weather?: { city?: string; lat?: number; lon?: number } }>("config_get"),
      ]);
      snapRef.current = w ?? null;
      setSnap(w ?? null);
      if (cfg?.weather) {
        setLoc({
          city: cfg.weather.city || "",
          lat: Number(cfg.weather.lat ?? 0),
          lon: Number(cfg.weather.lon ?? 0),
        });
      }
    } catch {
      /* the engine may still be booting */
    }
  }, []);

  useEffect(() => {
    // The startup warm-up finishes about a second after these windows are
    // created, i.e. often *before* this page has mounted — the event then has
    // no listener and the interval would leave the panel empty for a minute.
    // So: read now, and if there is still nothing, come back a few times.
    let tries = 0;
    let retry = 0;
    let alive = true;
    const kick = () => {
      void pull().then(() => {
        if (!alive || snapRef.current || tries >= 12) return;
        tries += 1;
        retry = window.setTimeout(kick, 5000);
      });
    };
    kick();
    // The background refresher parks a new reading every few minutes; reading
    // it back is a memory clone, not a request.
    const id = window.setInterval(() => void pull(), 60_000);
    // ...and any later fetch announces itself, so a push lands immediately.
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) => listen("weather://changed", () => void pull()))
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => undefined);
    return () => {
      alive = false;
      window.clearTimeout(retry);
      window.clearInterval(id);
      unlisten?.();
    };
  }, [pull]);

  const refresh = async () => {
    if (!loc || busy) return;
    setBusy(true);
    setError("");
    try {
      const w = await invoke<WeatherSnapshot>("weather_ensure", { lat: loc.lat, lon: loc.lon });
      setSnap(w);
    } catch (e) {
      setError(String(e).slice(0, 40) || "更新失败");
    } finally {
      setBusy(false);
    }
  };

  if (!snap) {
    return (
      <div className="nw-weather nw-empty">
        <span className="nw-empty-glyph">☁</span>
        <div>
          <div className="nw-empty-title">还没有天气读数</div>
          <div className="nw-empty-hint">
            {loc?.city ? `${loc.city} · 点击刷新` : "先在「天气」页设置城市"}
          </div>
        </div>
        <button className="nw-ghost-corner" data-no-drag disabled={!loc || busy} onClick={() => void refresh()}>
          ↻
        </button>
      </div>
    );
  }

  const temp = Math.round(snap.temperatureC);
  const sector = widget.options.wind !== false;

  return (
    <div className="nw-weather">
      <div className="nw-weather-main">
        <span className="nw-weather-glyph">{glyph(snap.weatherCode, snap.isDay)}</span>
        <div className="nw-weather-temp">
          {temp}
          <span>°</span>
        </div>
        <button
          className="nw-ghost-corner"
          data-no-drag
          title="立即刷新"
          disabled={busy || !loc}
          onClick={() => void refresh()}
        >
          {busy ? "…" : "↻"}
        </button>
      </div>
      <div className="nw-weather-cond">{label(snap.weatherCode)}</div>
      <div className="nw-weather-meta">
        <span>{loc?.city || "当前位置"}</span>
        {sector ? <span>风 {Math.round(snap.windSpeedKmh)} km/h</span> : null}
        {snap.precipitationMm > 0 ? <span>降水 {snap.precipitationMm.toFixed(1)} mm</span> : null}
      </div>
      {error ? <div className="nw-error">{error}</div> : null}
      <div className="nw-weather-src">
        {snap.fetchedAt ? `更新 ${new Date(snap.fetchedAt).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" })}` : ""}
      </div>
    </div>
  );
}
