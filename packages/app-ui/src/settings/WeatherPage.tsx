import {
  FX_PRESET_OPTIONS,
  fxFromWmo,
  isSpecialFx,
  type FxPreset,
  type WeatherSnapshot,
} from "@nextdesktop/shared";
import type { AppConfig } from "./types";

export type CityHit = {
  name: string;
  lat: number;
  lon: number;
  country: string;
  admin: string;
};

type Props = {
  cfg: AppConfig;
  busy: boolean;
  overlayMode: "wallpaper" | "immersive";
  fxPreset: FxPreset;
  fxStart: string;
  fxEnd: string;
  previewing: boolean;
  cityQuery: string;
  cityHits: CityHit[];
  taskbarMode: string;
  lastWeather: string;
  cachedWeather: WeatherSnapshot | null;
  onToggleWeather: () => void;
  onGeoIp: () => void;
  onOverlayMode: (mode: "wallpaper" | "immersive") => void;
  onFxPreset: (preset: FxPreset) => void;
  onFxStart: (value: string) => void;
  onFxEnd: (value: string) => void;
  onClearSchedule: () => void;
  onPreview: () => void;
  onCityQuery: (value: string) => void;
  onSearchCity: () => void;
  onPickCity: (hit: CityHit) => void;
  onTaskbarMode: (mode: string) => void;
};

export function WeatherPage(props: Props) {
  return (
    <section className="card">
      <h2>天气</h2>
      <div className="row">
        <button
          className={props.cfg.weather.enabled ? "primary" : ""}
          disabled={props.busy}
          onClick={props.onToggleWeather}
        >
          {props.cfg.weather.enabled ? "关闭天气层" : "开启天气层"}
        </button>
        <button disabled={props.busy} onClick={props.onGeoIp}>
          IP 自动定位
        </button>
        <label className="field">
          叠加模式
          <select
            value={props.overlayMode}
            onChange={(e) =>
              props.onOverlayMode(e.target.value as "wallpaper" | "immersive")
            }
          >
            <option value="wallpaper">壁纸层(全屏雨,窗口在上)</option>
            <option value="immersive">沉浸(窗边飞溅/滴水/积水,不盖窗口)</option>
          </select>
        </label>
        <label className="field">
          特效预设
          <select
            value={props.fxPreset}
            onChange={(e) => props.onFxPreset(e.target.value as FxPreset)}
          >
            <optgroup label="天气(跟随天气层)">
              {FX_PRESET_OPTIONS.filter((o) => !isSpecialFx(o.value)).map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
            </optgroup>
            <optgroup label="特效(可定时)">
              {FX_PRESET_OPTIONS.filter((o) => isSpecialFx(o.value)).map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
            </optgroup>
          </select>
        </label>
        {isSpecialFx(props.fxPreset) && (
          <label className="field">
            出现时间(留空=不定时)
            <span style={{ display: "flex", gap: 4, alignItems: "center" }}>
              <input
                type="time"
                className="input input--tight"
                value={props.fxStart}
                onChange={(e) => props.onFxStart(e.target.value)}
              />
              <span>至</span>
              <input
                type="time"
                className="input input--tight"
                value={props.fxEnd}
                onChange={(e) => props.onFxEnd(e.target.value)}
              />
              {(props.fxStart || props.fxEnd) && (
                <button onClick={props.onClearSchedule}>清除</button>
              )}
            </span>
          </label>
        )}
        <button
          disabled={props.busy || !props.cfg.weather.enabled}
          className={props.previewing ? "primary" : ""}
          onClick={props.onPreview}
        >
          {props.previewing ? "返回真实天气" : "预览天气效果"}
        </button>
      </div>
      <div className="row" style={{ marginTop: 10 }}>
        <label className="field grow">
          搜索城市/地区
          <div className="file-row">
            <input
              className="input"
              value={props.cityQuery}
              onChange={(e) => props.onCityQuery(e.target.value)}
              placeholder="惠州 / Shanghai / Tokyo…"
              onKeyDown={(e) => {
                if (e.key === "Enter") props.onSearchCity();
              }}
            />
            <button disabled={props.busy} onClick={props.onSearchCity}>
              搜索
            </button>
          </div>
        </label>
      </div>
      {props.cityHits.length > 0 && (
        <div className="seq">
          {props.cityHits.map((h, i) => (
            <button
              key={`${h.name}-${i}`}
              className="seq-item"
              onClick={() => props.onPickCity(h)}
            >
              {h.name} · {h.admin} {h.country} · {Number(h.lat).toFixed(2)},
              {Number(h.lon).toFixed(2)}
            </button>
          ))}
        </div>
      )}
      <div className="row" style={{ marginTop: 10 }}>
        <label className="field">
          任务栏
          <select
            value={props.taskbarMode}
            onChange={(e) => props.onTaskbarMode(e.target.value)}
          >
            <option value="off">默认(系统外观)</option>
            <option value="key">全透明(保图标 · 本机待系统开放)</option>
            <option value="keyblur">毛玻璃(系统模糊)</option>
          </select>
        </label>
        <span className="hint" style={{ alignSelf: "center", maxWidth: 430 }}>
          全透明已经不会再动任务栏:本机 Win11 把底色和图标画在同一张合成面,只裁底色必然连图标一起消失。
          实测过的接口(WCA 四态×6 组、DWM 四种背景、色键、区域裁剪)全部无效或牺牲图标,所以这一档现在只保图标、不改外观。
          <br />毛玻璃:保留任务栏,向系统申请模糊背景,部分 Win11 版本会拒绝。
        </span>
      </div>
      {props.lastWeather && (
        <p className="hint" style={{ whiteSpace: "normal" }}>
          {props.lastWeather}
        </p>
      )}
      <p className="hint">
        当前：{props.cfg.weather.city} ({props.cfg.weather.country}) ·{" "}
        {props.cfg.weather.lat.toFixed(3)}, {props.cfg.weather.lon.toFixed(3)} ·{" "}
        {props.cfg.weather.mode === "auto"
          ? "IP 定位"
          : props.cfg.weather.mode === "manual"
            ? "手动选择"
            : "内置默认"}
      </p>
      {props.cachedWeather && (
        <p className="hint">
          Dock 挂件读数：{props.cachedWeather.temperatureC.toFixed(1)}° ·{" "}
          {fxFromWmo(props.cachedWeather.weatherCode)} ·{" "}
          {new Date(props.cachedWeather.fetchedAt).toLocaleTimeString()}
        </p>
      )}
    </section>
  );
}
