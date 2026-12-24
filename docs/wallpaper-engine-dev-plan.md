# 跨平台壁纸引擎开发计划

> 项目代号：**NextDesktop**（工作目录 `nextdesktop`）  
> 目标平台：Windows / Linux / Android  
> 技术偏好：Rust + React  
> 文档版本：v0.1 · 2026-09-18

---

## 1. 需求拆解

| 模块 | 需求 | 优先级 |
|------|------|--------|
| 壁纸引擎 | 图片、视频、网页/WebGL 场景壁纸 | P0 |
| 时间组件 | 独立可放置的时钟挂件 | P1 |
| 天气组件 | 数据展示 + **覆盖在壁纸上的动态仿真**（雨/雪/雾/雷电等） | P0（差异化） |
| 桌面整理盒子 | 区域盒子 / 图标分区（类似 Fences） | P1 |
| 底部 Dock | 应用启动栏，跨平台 | P1 |
| 跨平台 | Windows → Linux → Android | 分阶段 |

---

## 2. 开源方案调研（2026-09）

### 2.1 壁纸引擎本体

| 项目 | 平台 | 技术栈 | Stars | 许可 | 对本项目的参考价值 |
|------|------|--------|------:|------|-------------------|
| [Lively Wallpaper](https://github.com/rocksdanister/lively) | Windows | C# / WinUI3 | 19.6k | GPL-3.0 | **最成熟**的开源壁纸引擎：视频/GIF/HTML/Shader、全屏自动暂停、多显示器、库管理。Windows 桌面层与省电策略必读 |
| [WallpaperEM](https://github.com/oneincase/WallpaperEM) | Win/macOS/Linux | **Tauri 2 + Rust + React 19** | 4（新） | MIT | **与你的技术选型几乎完全一致**。已实现 Progman/WorkerW 桌面层（含 Win11）、视频/GIF/Web/WebGL 场景、Steam 工坊、音频可视化、MCP 创作。建议重点研读架构 |
| [lwe](https://github.com/YangYuS8/lwe) | Linux | Rust + Tauri 2 + Svelte | 137 | Apache-2.0 | Linux 上管理 Wallpaper Engine 内容；Wayland/niri 实测。场景壁纸逆向成本高、优先视频——印证「不要一上来就兼容 WE 私有格式」 |
| [open-wallpaper-engine](https://github.com/waywallen/open-wallpaper-engine) | Linux | C++ | 216 | GPL-2.0 | Linux 侧 WE 兼容尝试 |
| [Vivid](https://github.com/ayasa520/Vivid) | Linux | C | 42 | GPL-2.0 | WE 的 Linux 重实现，较早期 |
| [komorebi](https://github.com/christianloopp/komorebi) | Linux | Vala | 3.8k | GPL-3.0 | Linux 动态壁纸管理器经典方案 |
| [AutoWall](https://github.com/SegoCode/AutoWall) | Windows | AutoIt | 756 | GPL-3.0 | 调用开源引擎播放 WE 内容的轻量壳 |
| [weebp](https://github.com/Francesco149/weebp) | Windows | C | 603 | Unlicense | 「任意窗口当壁纸」的极简思路，适合 Spike |
| [Kaleidux](https://github.com/Mjoyufull/Kaleidux) | Linux | Rust | 39 | AGPL-3.0 | Wayland layer-shell + X11 双栈壁纸 daemon，Rust 实现可参考 |
| [vibe](https://github.com/TornaxO7/vibe) | Wayland | Rust + wgpu | 107 | AGPL-3.0 | 音频可视化 + Shader 壁纸，wgpu 管线参考 |

### 2.2 桌面整理 / Dock / 挂件

| 项目 | 平台 | 技术栈 | Stars | 参考点 |
|------|------|--------|------:|--------|
| [DeskMakeover](https://github.com/nicepkg/deskmakeover) | Windows | **Tauri 2 + Rust + React 19** | 170 | **桌面分区盒子（zones）** + 图标美化 + 一键还原；与你的「整理盒子」需求高度同构。架构：`dm-icon-core`（WASM 预览=原生烘焙）、快照/还原账本 |
| [Zebar](https://github.com/glzr-io/zebar) | Win/macOS/Linux | Rust + WebView | 3.1k | **跨平台任务栏/Dock/挂件**。Providers 模型（date/weather/audio/media/battery…）非常适合你的时间+天气组件设计 |
| [dash-to-dock](https://github.com/micheleg/dash-to-dock) | GNOME | JS | 4.4k | Linux Dock 交互参考 |
| [latte-dock](https://github.com/KDE/latte-dock) | KDE | C++ | 2.0k | Plasma Dock（已基本停滞） |

### 2.3 Android 动态壁纸

| 项目 | Stars | 参考点 |
|------|------:|--------|
| [Muzei](https://github.com/muzei/muzei) | 4.9k | 成熟 Live Wallpaper 框架、插件生态、省电策略 |
| [ShaderEditor](https://github.com/markusfisch/ShaderEditor) | 1.1k | GLSL → Live Wallpaper，与桌面 Shader 壁纸格式对齐 |
| [Peristyle](https://github.com/Hamza417/Peristyle) | 714 | 现代 Compose 壁纸管理 UI |
| [Unity-Android-Live-Wallpaper](https://github.com/PavelDoGreat/Unity-Android-Live-Wallpaper) | 257 | 游戏引擎跑壁纸的 Android 宿主思路 |

### 2.4 关键基础设施

| 方向 | 推荐方案 | 说明 |
|------|----------|------|
| 桌面壳 | **Tauri 2** | Rust 后端 + 系统 WebView；体积/内存远小于 Electron；与 WallpaperEM、DeskMakeover、lwe 同栈，社区已有壁纸/挂件实践 |
| 天气数据 | **[Open-Meteo](https://open-meteo.com)** | 免 Key、开源数据模型聚合；支持 `current` / `hourly` / WMO `weather_code` / 风速风向 / 降水；有 Geocoding API |
| Windows 桌面层 | Progman / WorkerW | Win11 raised-desktop：挂到 `Progman` 下、`SHELLDLL_DefView` 之下；Win10：兄弟 `WorkerW`（WallpaperEM 已验证） |
| Linux 桌面层 | X11 桌面窗口 + **wlr-layer-shell** | Wayland：`background` 层放壁纸，`top`/`overlay` 放 Dock/挂件/盒子；`exclusive_zone=-1` 可铺满；**GNOME Wayland 原生不支持 layer-shell 壁纸**，需降级策略 |
| 天气仿真渲染 | WebGL2 / Canvas2D + 粒子系统（可选 wgpu 原生） | 透明窗口叠加；优先 WebView 内渲染以复用一套 FX 代码到 Android |
| 库/配置 | SQLite（rusqlite） | 壁纸库、挂件布局、盒子布局、设置 |
| 媒体 | 系统 WebView `<video>` 起步；后续可选 mpv/ffmpeg 外挂 | Linux 需 GStreamer 插件；性能热点再上原生解码 |

### 2.5 结论：不是「从零」，而是「组合 + 差异化」

开源生态现状：

- **Windows 有成熟参考**（Lively），但 **跨平台 + 天气仿真 + 盒子 + Dock 一体化** 没有现成产品。
- **Rust + React 路线已被 WallpaperEM / DeskMakeover / Zebar 验证**，不必换 Electron。
- **最大空白与你的卖点重合**：壁纸之上的动态天气仿真层 + 时间/天气挂件 + 桌面盒子 + Dock，做成一套统一的「桌面环境引擎」。

**建议策略**：自研核心引擎，**研读/借鉴架构**（MIT/Apache 项目优先），**不要直接 fork GPL 项目再闭源**；若开源发布，注意 Lively/komorebi 是 GPL，代码不可直接混入 MIT 主仓。

---

## 3. 技术选型与架构

### 3.1 推荐技术栈

```
┌──────────────────────────────────────────────────────────┐
│  React 19 + TypeScript + Vite + Tailwind                 │
│  ├─ 管理界面（库 / 设置 / 挂件编辑器 / 盒子编辑器）          │
│  ├─ 壁纸渲染页（image/video/web/canvas FX）               │
│  └─ Dock / 时间 / 天气 UI（透明 WebView 窗口）             │
├──────────────────────────────────────────────────────────┤
│  Tauri 2 (Rust)                                          │
│  ├─ platform/   桌面层窗口（win / linux-x11 / linux-wl）  │
│  ├─ wallpaper/  壁纸会话、多显示器、暂停策略               │
│  ├─ overlay/    天气 FX 覆盖层窗口                        │
│  ├─ widget/     时间/天气挂件窗口                         │
│  ├─ dock/       Dock 窗口 + 启动器                        │
│  ├─ boxes/      桌面整理盒子（图标区）                     │
│  ├─ weather/    Open-Meteo 客户端 + WMO→FX 映射           │
│  ├─ library/    SQLite 壁纸库                             │
│  └─ bridge/     IPC + 本地内容服务器（同源消除 CORS）      │
├──────────────────────────────────────────────────────────┤
│  Android（后期独立壳）                                     │
│  Kotlin Live Wallpaper Service + WebView/OpenGL           │
│  共用：.nwp 壁纸包格式 + React 渲染资源 + FX 模块           │
└──────────────────────────────────────────────────────────┘
```

### 3.2 桌面分层模型（核心设计）

```
 z ↑
   │  应用窗口 / 系统任务栏
   │  ─────────────────────
   │  Dock（可选自动隐藏，接收点击）
   │  ─────────────────────
   │  桌面整理盒子 + 图标分区（编辑模式可拖拽）
   │  ─────────────────────
   │  时间 / 天气挂件（可拖动、可穿透）
   │  ─────────────────────
   │  天气仿真覆盖层（透明，默认 click-through）
   │  ─────────────────────
   │  壁纸层：图片 | 视频 | 网页 | WebGL 场景
   │  ─────────────────────
   │  系统静态壁纸（引擎未运行时的兜底）
   └──────────────────────────────────────→ 桌面
```

要点：

1. **壁纸层**与**覆盖层**分离：天气仿真不嵌进每一张壁纸，而是全局叠加，任意壁纸都能「下雨」。
2. **挂件/Dock/盒子**与壁纸同属「桌面成员」，但是不同 Z 序与输入策略。
3. Windows 上图标默认在壁纸之上；盒子可以是「图标区绘制层」或「承载图标的容器」——v1 先做**视觉分区 + 图标吸附网格**，避免过早碰 Shell 图标 API。

### 3.3 自定义壁纸包格式 `.nwp`

```text
my-wallpaper.nwp  (zip)
├── manifest.json      # id, name, type, author, version, props schema
├── preview.webp       # 1280×720 预览
├── content/
│   ├── image | video | web | scene
└── assets/            # 字体、贴图等
```

```json
{
  "schema": 1,
  "id": "rainy-city-night",
  "name": "雨夜城市",
  "type": "video",
  "entry": "content/main.mp4",
  "props": [
    { "key": "playbackRate", "type": "range", "min": 0.5, "max": 2, "default": 1 }
  ],
  "compat": { "weatherOverlay": true, "audioReactive": false }
}
```

设计原则：

- **不依赖 Steam/WE 私有格式**（lwe 也指出 scene 逆向成本过高）。
- `type: web` 的工程就是普通静态站点 + 可选 `nextdesktop.js` Bridge（时间、天气、系统音频、用户属性）。
- 后续可做 **可选的 WE 资源导入器**（视频/GIF/网页），场景格式后置。

### 3.4 天气仿真系统（差异化核心）

**数据层（Rust）**

- 定位：系统定位（Win: 定位 API；Linux: GeoClue；Android: Fused）或手动城市（Geocoding）。
- 拉取：Open-Meteo `current` + 短时 `hourly`/`minutely_15`（可选）。
- 关键字段：`weather_code`（WMO）、`temperature_2m`、`wind_speed_10m`、`wind_direction_10m`、`precipitation`、`rain`、`snowfall`、`cloud_cover`、`is_day`。
- 刷新：前台 10–15 min，后台/省电 60 min；失败降级为上次缓存。

**WMO → FX 预设映射（初版）**

| WMO code | 现象 | FX |
|----------|------|-----|
| 0 | 晴 | 微光/阳光粒子（可选）、无降水 |
| 1–3 | 多云 | 云层漂移、压暗 |
| 45, 48 | 雾 | 噪声雾层、对比度下降 |
| 51–57 | 毛毛雨 | 细雨丝、弱溅射 |
| 61–67 | 雨 | GPU 雨丝 + 溅射 + 可选玻璃水珠 |
| 71–77 | 雪 | 飘雪粒子、风偏移 |
| 80–82 | 阵雨 | 密度脉冲雨 |
| 85–86 | 阵雪 | 密度脉冲雪 |
| 95–99 | 雷暴 | 雨 + 闪电闪烁 + 低频音效（可选） |

**渲染层（透明 WebView / WebGL2）**

- 全屏透明窗口，`pointer-events: none`（编辑模式时可临时开启）。
- 粒子：Instanced 雨丝/雪花；风场 = 基础风向 + 噪声扰动。
- 强度参数：由 `precipitation` / 用户滑杆驱动（0–100）。
- 性能档位：省电 30fps 低粒子 / 标准 60fps / 高清高粒子+玻璃效果。
- 全屏应用/游戏时：与壁纸一起暂停（Lively 策略）。

### 3.5 时间 / 天气挂件

- 独立透明窗口（或与覆盖层同窗分区），React 渲染。
- Provider 模型（参考 Zebar）：
  - `time`: formatted / timezone / locale
  - `weather`: temp / code / wind / icon / location
- 布局：屏幕坐标持久化；支持多显示器。
- 样式：玻璃拟态 / 线框 / 极简数字三套预设。

### 3.6 桌面整理盒子

**v1（推荐）**

- 在壁纸/覆盖层上绘制半透明分区盒子（标题、材质、圆角）。
- 桌面图标按网格**吸附到盒子区域**（Windows：读写图标位置；Linux：受限，先只做视觉层）。
- 预设布局模板一键应用；**任何修改先快照，一键还原**（DeskMakeover 的核心产品原则）。

**v2**

- 盒子内嵌小挂件（便签、天气迷你卡）。
- 自动分类规则（扩展名/路径）。

### 3.7 Dock

- 底部（可配置上/下/左/右）透明条，WebView 渲染。
- 功能：固定应用、运行指示、点击启动、简单缩放动画。
- Windows：读开始菜单/快捷方式；Linux：`.desktop`；Android：不做系统 Dock，改为 App 内启动器页。
- 注意与系统任务栏共存策略（默认不替代系统任务栏，作为「第二 Dock」）。

---

## 4. 仓库与模块划分

```text
nextdesk/
├─ docs/                          # 本计划、ADR、平台笔记
├─ packages/
│  ├─ app-ui/                     # React 主界面（Tauri 前端）
│  ├─ renderer-wallpaper/         # 壁纸渲染页
│  ├─ renderer-fx/                # 天气仿真 / 覆盖层
│  ├─ renderer-widgets/           # 时间/天气挂件
│  ├─ renderer-dock/              # Dock
│  └─ shared/                     # 类型、Bridge 协议、WMO 映射
├─ src-tauri/
│  ├─ src/
│  │  ├─ platform/{windows,linux_x11,linux_wayland}.rs
│  │  ├─ wallpaper/
│  │  ├─ overlay/
│  │  ├─ widgets/
│  │  ├─ dock/
│  │  ├─ boxes/
│  │  ├─ weather/
│  │  ├─ library/
│  │  ├─ content_server.rs
│  │  ├─ power.rs                 # 全屏检测/暂停
│  │  └─ db.rs
│  └─ tauri.conf.json
├─ android/                       # Phase 6+
├─ examples/wallpapers/           # 示例 .nwp
└─ tools/nwp-pack/                # 打包 CLI（Rust）
```

---

## 5. 分阶段开发计划

> 假设：1–2 名全职开发者，兼职设计。工期为**有效开发周**，可按人力缩放。  
> 原则：**每个阶段结束都有可演示的可运行产物**。

### Phase 0 — 技术验证 Spike（2 周）

**目标**：证明「Tauri 窗口能稳定进入桌面层，且能叠透明覆盖层」。

| 任务 | 产出 |
|------|------|
| 搭建 Tauri 2 + React 19 + TS 脚手架 | 可 `pnpm tauri dev` |
| Windows WorkerW/Progman 桌面层 Spike（Win10 + Win11） | 视频壁纸在图标之下 |
| 透明 click-through 覆盖窗口 Spike | 模拟雨丝叠在壁纸上 |
| Open-Meteo 拉取 + WMO code 映射表 | 控制台可切换天气预设 |
| 评估 WallpaperEM / Lively / DeskMakeover 架构笔记 | `docs/adr/` |

**退出标准**：Windows 上「视频壁纸 + 半透明雨滴覆盖 + 图标可点」录屏通过。

**风险**：Win11 桌面层结构变化；WebView2 透明窗口兼容性。 → 对照 WallpaperEM 的 windows.rs 策略。

---

### Phase 1 — Windows 壁纸引擎 MVP（4–5 周）

**目标**：能管理并应用图片/视频壁纸。

| 任务 | 说明 |
|------|------|
| 壁纸库（SQLite） | 导入、预览、删除、收藏 |
| `.nwp` v1 解析 + 示例包 | image / video 两类 |
| 桌面层窗口管理 | 多显示器、分辨率变化、睡眠恢复 |
| 渲染：静态图 + `<video>` | 循环、静音、帧率上限（24/30/60） |
| 电源策略 | 全屏/游戏自动暂停；仅桌面时播放 |
| 托盘 + 全局快捷键 | 暂停/恢复、下一张 |
| 系统静态壁纸同步 | 代表帧写入系统壁纸（兜底观感） |
| 管理 UI | 库网格、应用按钮、基础设置 |

**退出标准**：日常可替换系统壁纸使用；CPU/GPU 在桌面空闲时可接受（目标：图片 ~0%，视频暂停时 ~0%）。

---

### Phase 2 — 网页壁纸 + 时间挂件（3–4 周）

| 任务 | 说明 |
|------|------|
| 本地内容服务器 | 渲染页与媒体同源，消除 CORS |
| `type: web` 壁纸 | 加载本地 HTML/JS/WebGL |
| Bridge SDK（`nextdesktop.js`） | 时间、用户属性、日志、暂停回调 |
| 时间挂件 | 可拖动、多时区、三套皮肤 |
| 壁纸属性面板 | manifest `props` 驱动的滑杆/开关 |

**退出标准**：导入一个自定义 HTML 壁纸 + 桌面显示可拖动时钟。

---

### Phase 3 — 天气数据 + 动态仿真覆盖层（4–5 周）⭐ 差异化

| 任务 | 说明 |
|------|------|
| WeatherService（Rust） | Open-Meteo + Geocoding + 缓存 + 手动城市 |
| 天气挂件 | 温度/图标/简述；点击展开详情 |
| `renderer-fx` 粒子引擎 | 雨、雪、雾、云、闪电 |
| WMO 自动映射 + 手动覆盖 | 「强制演示模式」便于调效果 |
| 性能档位 | 省电/标准/高清；与壁纸一同暂停 |
| 视觉打磨 | 溅射、风偏、玻璃水珠（高清档） |

**退出标准**：切到「演示：大雨」时，任意图片/视频壁纸上出现稳定、可接受性能的降雨；真实天气自动切换正确。

---

### Phase 4 — 桌面整理盒子 + Dock（4–5 周）

| 任务 | 说明 |
|------|------|
| 盒子编辑器 | 拖拽分区、材质/标题、预设模板 |
| 图标吸附（Windows） | 网格对齐 + 可选「隐藏桌面图标改用盒子列表」 |
| 快照/还原 | 任何桌面改动可一键回滚 |
| Dock v1 | 固定应用、启动、运行中指示、图标大小/位置 |
| 与挂件/盒子 Z 序协调 | 统一桌面成员管理器 |

**退出标准**：一键套用「工作区」布局：3 个盒子 + Dock + 天气雨效同屏稳定。

---

### Phase 5 — Linux 移植（4–6 周）

| 任务 | 说明 |
|------|------|
| X11 桌面层 | 对齐 WallpaperEM linux 策略 |
| Wayland wlr-layer-shell | 壁纸 `background`；Dock/挂件 `top`/`overlay` |
| 桌面环境矩阵 | 优先：KDE / Hyprland / Sway / niri；GNOME Wayland 降级说明 |
| GStreamer 依赖检查 | 视频壁纸黑屏自检与安装提示 |
| 打包 | deb / rpm / AppImage + AUR 可选 |
| Linux 盒子限制 | 视觉分区优先；图标 API 因 DE 而异，文档写明 |

**退出标准**：在 Hyprland 或 KDE Wayland 上应用视频壁纸 + 雨效 + Dock。

---

### Phase 6 — Android 壁纸客户端（6–8 周）

| 任务 | 说明 |
|------|------|
| Live Wallpaper Service | 图片/视频壁纸 |
| WebView/Canvas 渲染 | 复用 web 壁纸 + FX 资源 |
| 包格式同步 | 通过局域网/云盘导入 `.nwp` |
| 天气仿真（精简） | 低粒子、跟随系统省电 |
| 管理 App | 库、预览、设置（Compose） |
| **不做** | 系统级 Dock / 桌面盒子（Android 桌面不适合；App 内管理即可） |

**退出标准**：手机上应用同一 `.nwp` 视频壁纸，并开启降雨覆盖。

---

### Phase 7 — 打磨与生态（持续）

- 多显示器独立壁纸 / 跨屏拼接
- 轮播播放列表、定时换壁纸
- 音频可视化（WASAPI / PipeWire）
- 壁纸商店/社区（可选，注意合规）
- 插件 API 与第三方 FX
- 性能回归测试与安装包签名
- Steam Workshop **只读导入**（可选；需用户自有 WE，法律与 ToS 评估）

---

## 6. 里程碑与粗略时间线

```text
月份    1     2     3     4     5     6     7     8     9    10
      ├─P0─┤
            ├──── P1 Windows MVP ────┤
                        ├─ P2 Web+Time ─┤
                                  ├─ P3 Weather FX ─┤
                                          ├─ P4 Box+Dock ─┤
                                                    ├── P5 Linux ──┤
                                                              ├── P6 Android ──┤
```

| 里程碑 | 大约时点 | 可演示内容 |
|--------|----------|------------|
| M0 Spike | 第 2 周 | Win 桌面层 + 透明雨滴原型 |
| M1 MVP | 第 7 周 | Windows 图片/视频壁纸产品级可用 |
| M2 Web+Time | 第 10 周 | 网页壁纸 + 时钟挂件 |
| M3 Weather | 第 14 周 | **真天气驱动的壁纸仿真**（核心卖点） |
| M4 Desktop | 第 18 周 | 盒子 + Dock 完整桌面改造 |
| M5 Linux | 第 23 周 | 主流 Linux DE 可用 |
| M6 Android | 第 30 周 | 手机动态壁纸 + 雨效 |

---

## 7. 关键风险与对策

| 风险 | 等级 | 对策 |
|------|------|------|
| Win11 桌面层/WebView2 兼容 | 高 | Spike 先行；对照 WallpaperEM；保留系统壁纸兜底 |
| GNOME Wayland 无 layer-shell 壁纸协议 | 高 | 文档标明支持矩阵；提供 X11 会话/扩展/降级方案 |
| 天气 FX 掉帧/耗电 | 中 | 档位 + 全屏暂停 + 目标 GPU 预算；真机 profiling |
| 视频解码差异（Linux GStreamer） | 中 | 启动自检；文档依赖；后续可选 mpv 后端 |
| 桌面图标 API 脆弱（盒子） | 中 | v1 视觉分区 + 吸附；强快照还原；避免改系统关键配置 |
| GPL 污染 | 中 | 主仓 MIT/Apache；GPL 项目只读学习；依赖选许可证兼容库 |
| 范围蔓延（Dock+盒子+商店） | 高 | 严格按 Phase 退出标准；天气仿真优先于生态 |
| Android 与桌面体验预期差 | 中 | 明确 Android 只做壁纸+天气，不做系统 Dock/盒子 |

---

## 8. 性能与体验预算（验收用）

| 场景 | 目标 |
|------|------|
| 静态图片壁纸空闲 | CPU ≈ 0%，GPU ≈ 0% |
| 视频壁纸 + 全屏游戏 | 自动暂停，占用接近 0 |
| 视频壁纸桌面显示 | 帧率上限可配；默认 30fps 可接受 |
| 天气 FX 标准档 | GPU < 8–12%（1080p，核显） |
| 安装包体积 | Tauri 目标 < 30MB（不含 WebView2） |
| 冷启动到壁纸显示 | < 3s（SSD） |

---

## 9. 近期行动项（本周可做）

1. 确认产品名与开源许可（建议 **MIT**，避免 GPL 依赖混入）。
2. 初始化仓库结构（§4），Tauri 2 + React 19 脚手架。
3. 完成 Phase 0：Windows 桌面层 + 透明覆盖 Spike。
4. 精读 `WallpaperEM` 的 `src-tauri/src/wallpaper/windows.rs` 与 DeskMakeover 的 zones/快照设计，写 2 篇 ADR。
5. 定 `.nwp` schema v1 与 Bridge 协议草案（`packages/shared`）。
6. 用 Open-Meteo 做一个独立的天气→FX 演示页（浏览器内），确认雨雪观感后再进 Tauri。

---

## 10. 参考链接

- Lively: https://github.com/rocksdanister/lively  
- WallpaperEM: https://github.com/oneincase/WallpaperEM  
- lwe: https://github.com/YangYuS8/lwe  
- DeskMakeover: https://github.com/nicepkg/deskmakeover  
- Zebar: https://github.com/glzr-io/zebar  
- Kaleidux: https://github.com/Mjoyufull/Kaleidux  
- vibe: https://github.com/TornaxO7/vibe  
- komorebi: https://github.com/christianloopp/komorebi  
- Open-Meteo Docs: https://open-meteo.com/en/docs  
- wlr-layer-shell: https://github.com/swaywm/wlr-protocols/blob/master/unstable/wlr-layer-shell-unstable-v1.xml  
- Muzei: https://github.com/muzei/muzei  
- ShaderEditor: https://github.com/markusfisch/ShaderEditor  

---

*计划以「天气仿真覆盖层 + 统一桌面成员」为差异化主轴；先 Windows 打透，再 Linux，最后 Android。*
