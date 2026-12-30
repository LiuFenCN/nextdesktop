# NextDesktop

桌面美化引擎：壁纸 + 天气特效 + **程序壁纸（3D 角色）** + **桌面盒子(DeskBox 式)** + **桌面小组件(Rainmeter 式)** + Dock。
当前实现面向 Windows（raw Win32/Shell FFI）；Linux/macOS 仅有窗口层回退，尚未实现。

**项目主页**：https://liufencn.github.io/nextdesktop/  
**发布短片**：https://www.bilibili.com/video/BV1XXSxziEbC/  
**下载安装**：https://github.com/LiuFenCN/nextdesktop/releases/tag/v0.1.0

## 技术栈

- Tauri 2 + Rust(raw Win32/Shell FFI,零 windows-crate 依赖)
- React 19 + TypeScript + Vite
- Open-Meteo 天气、自研 Canvas 粒子特效

## 快速开始

```powershell
# 依赖：Node 20+、Rust (rustup)、Visual Studio Build Tools(桌面 C++ 工作负载)、WebView2 Runtime
# 所有脚本用 %~dp0 定位仓库根，不含机器专属绝对路径。

npm install
npm run build          # 只构建前端 dist
npm run tauri:dev      # 开发运行（Vite + Tauri）

.\scripts\build.cmd            # 前端 + Rust，产物拷到仓库根 NextDesktop.exe
.\scripts\build.cmd --release  # release 版本
.\NextDesktop.exe                  # 或 .\scripts\restart.cmd 重启
.\scripts\check.cmd            # 提交前校验：typecheck + 前端构建 + cargo check
.\scripts\check.cmd --clippy   # 用 clippy 代替 check
.\scripts\check.cmd --test     # 再加 cargo test
```

## 诊断（exe 没有控制台）

程序是 GUI 子系统，`println!` 看不到；一切排障走日志和只读自检：

```powershell
.\NextDesktop.exe --selftest        # 只读体检，结果写 %TEMP%\nextdesktop-selftest.log
```

报告包含：版本号与 debug/release、数据根目录、每个显示器的
bounds/work/dpi/scale、虚拟桌面并集、按当前 dock 设置预测的每屏 dock 矩形
(异常标 `OFF-VIRTUAL-DESKTOP` / `HIT-TEST-MISMATCH`)、`from_point` 命中回环、
遮挡物采样与其 Z 序明细、配置 serde 往返与脏退出标记。
它不写注册表、不换壁纸、不起窗口，所以可以随时跑；多显示器/DPI 出问题时在
真实桌面开着最大化窗口跑一次即可闭环。运行期日志追加在
`%TEMP%\nextdesktop-boxes-debug.log`（超限轮转为 `.1`）。

Rust 侧需要 MSVC 环境（`cl.exe`/`INCLUDE`/`LIB`）。脚本会自动定位 `vcvars64.bat`；
若已在 Developer Command Prompt 中则跳过。另一个 cargo 项目占用包缓存时，
用 `set NEXDESK_CARGO_TARGET_DIR=...` 指定独立 target 目录。

## 功能

### 桌面盒子（对标 DeskBox，一盒一窗）

- **每个盒子是一个独立的无边框透明窗**（`box_windows.rs` + `box.html`），矩形即命中区，
  壁纸由系统画，盒子**不再遮挡桌面图标**
- 窗口带 `WS_EX_NOACTIVATE + WS_EX_TOOLWINDOW`：点盒子不抢焦点、不进 Alt+Tab、
  不会盖到正在用的程序前面
- 标题栏拖动 = 拖窗口（`startDragging`），右下角把手 = 直接用 `screenX/Y` 增量拉窗口，
  落地后写回 `nextdesktop-boxes.json`（`box_move` / `box_resize`）
- 图标/列表两种布局、按名称/类型/大小/时间排序、导航栏可进入子文件夹/返回上级
- 右键菜单:打开、资源管理器定位、重命名、删除、新建文件夹、切换布局/排序、换强调色
- 盒子间拖拽移动文件(Shell移动,同名自动加 `_1` 后缀),从资源管理器拖入自动刷新
- 双击标题栏折叠为**胶囊模式**(DeskBox capsule)，胶囊也是一个小窗，高度 36
- 主窗口「桌面盒子」卡:开启/关闭层、添加/重命名/删除盒子、**整理桌面**(按类型分桶,先预览后执行)
- 配置存于 `%APPDATA%\com.nextdesktop.app\nextdesktop-boxes.json`(兼容 UTF-8 BOM),重启自动恢复
- 双击桌面空白只切 Explorer 的图标层，盒子/组件/天气层都不受影响

### 桌面小组件（对标 Rainmeter，一项一窗）

- **每个组件是一个独立的无边框透明小窗**（`widget_windows.rs` + `widget.html`），
  浮在桌面图标层之上、只覆盖自己那一块矩形。壁纸仍由系统绘制，所以**图标始终可见、
  可点**——这就是 Wallpaper Engine / Rainmeter 的实际排布（实测把 WebView2 挂进
  `SHELLDLL_DefView` 底层会画出黑屏，那条路已废弃）
- 窗口带 `WS_EX_NOACTIVATE + WS_EX_TOOLWINDOW`：点它不抢焦点、不进 Alt+Tab，
  不会跳到正在用的程序前面
- 8 类组件：时钟（数字/指针双表盘）、天气（复用引擎缓存的 Open-Meteo 读数）、
  系统监控（CPU/内存环形仪表 + 60s CPU 曲线 + 磁盘/电量/开机时长）、日历、便签、
  媒体（正在播放 + 主音量 + 上/下一首）、倒计时、启动器（文件/程序磁贴）
- 雨滴式外观：毛玻璃 + 强调色发丝线 + 投影；页面根节点透明，窗体四周是真桌面
- 拖动走原生 `startDragging`，窗口 `Moved` 事件回写配置（220ms 防抖）
- 控制面板「小组件」页：总开关、组件库、逐组件显示/固定/穿透/不透明度、
  便签内容、主题不透明度与模糊、投影/吸附/类型小字
- 首次开启自动放置时钟、天气、系统监控三个默认组件（Rainmeter 套件的信息列布局）
- 配置存于 `%APPDATA%\com.nextdesktop.app\nextdesktop-widgets.json`，重启自动恢复；
  分辨率变化时越界组件会被钳回屏内
- 双击桌面空白 → 只切 Explorer 的图标层，组件与天气层不受影响

### 程序壁纸（3D 角色）

- 壁纸分类支持静态图片、动态壁纸与 3D 程序壁纸；程序壁纸使用 three.js + 自研 NPR 着色器渲染 GLB 角色
- 桌面壁纸底部 HUD 直接操作动画：动作/状态分组切换、中文精选状态标签、干员切换面板（中文名 / 星级 / 预览图）
- 模型姿态控件：水平位置、垂直位置、旋转、缩放，修改按角色持久化
- 运行时抓帧生成预览缩略图；材质按 skin / hair / cloth / eye 等族注入 NPR 着色
- 角色模型与贴图属于第三方粉丝站资源，**不随仓库分发**；可用 `scripts/fetch-warfarin.mjs` 按需下载到本地 `programs/`

### 壁纸引擎

- 图片(系统 SPI)/ 视频/网页(引擎窗口)/ 渐变演示
- 盒子层开启时图片壁纸也走引擎窗口(保住盒子交互面)
- 壁纸序列轮播、缩略图、回收站删除
- 设置界面采用 Apple 设计语言：中性石墨配色 + 单一强调蓝

### 天气特效

- Open-Meteo 拉取 → WMO→FX 映射(雨/雪/雾/雷)
- Canvas 粒子画在壁纸窗口内;原生 GDI 雨层(`rain_native`)备选
- 沉浸/壁纸两种叠加模式

### 系统行为

- **多显示器**：Dock/盒子/天气层按 `settings.monitor` 锚定到具体显示器，每屏用
  自己的 DPI 换算尺寸；分辨率或插拔触发 `WM_DISPLAYCHANGE` 后重新摆放，
  拔掉副屏时越界的 `custom_x` 会被钳回锚定显示器内
- **自动暂停**：检测到全屏/独占应用或改用电池供电时，暂停天气层、合成帧与轮播，
  条件解除自动恢复（面板状态条显示原因）
- **单实例**：`CreateMutexW` 保护，第二次启动只是唤起已有窗口
- **开机自启**：注册表 `HKCU\...\Run` 指向当前 exe 路径，面板可开关
- **脏退出还原**：启动写 `nextdesktop-run.json` 标记、正常退出删除；崩溃后下次启动
  据残留标记自动还原桌面（图标显示、任务栏自动隐藏、系统壁纸）
- 所有偏好与盒子/Dock 配置统一存 `%APPDATA%\com.nextdesktop.app\`，
  不再依赖启动目录

## 仓库结构

```
packages/shared     共享类型与 WMO 映射
packages/app-ui     主界面 / 壁纸层(静态/动态/程序壁纸、boxes-layer 盒子交互层、widgets 小组件层、HUD)/ 面板 / FX 渲染页
src-tauri           Rust:壁纸/天气/IPC/盒子(shell_ops、desktop_boxes、platform/boxes_layer)/小组件(widgets)/HUD 窗口
docs                开发日志、ADR、程序壁纸着色器反推记录
scripts             构建/测试辅助脚本、程序壁纸资源抓取脚本(fetch-warfarin.mjs)
```

## 桌面盒子数据流

```
wallpaper 窗口 (BoxesLayer)
  │ boxes_report_rects (每 120ms 防抖)
  ▼
platform/boxes_layer.rs — WH_MOUSE_LL 钩子唤醒,盒内↔盒外切换 WS_EX_TRANSPARENT
  ▼
wry set_ignore_cursor_events — 只有点击进盒子的鼠标到达 WebView
```

## 授权许可

- 本项目以 **LiuFenCN NonCommercial Attribution License 1.0**（基于 PolyForm Noncommercial 1.0.0 + Additional Attribution Terms）授权，全文见 [LICENSE](LICENSE)，中文导读见 [LICENSE.zh-CN.md](LICENSE.zh-CN.md)，商业授权说明见 [COMMERCIAL.md](COMMERCIAL.md)。非商业用途免费；分发副本及产品界面 / 关于页须展示仓库、作者和联系方式；商业用途需事先取得书面授权。
- 仓库：<https://github.com/LiuFenCN/nextdesktop> · 作者：LiuFenCN（六六） · 联系：792818521@qq.com
- 2026-12-30 之前已发布的版本仍按原 GNU AGPL-3.0 授权，详见 [LICENSE-CHANGE.md](LICENSE-CHANGE.md)。
- 优先使用 MIT / Apache-2.0 等宽松许可依赖；GPL 项目（DeskBox、Lively 等）只作架构参考，不直接拷贝进主仓。
- 程序壁纸使用的第三方角色模型、贴图与动作资源不包含在本仓库中，其版权归原权利方所有；请勿将抓取脚本用于商业分发。

## 使用限制补充 / Use restrictions

- 不向 Anthropic, PBC 及其关联方、继承方，以及为其工作的员工、承包商、代理人，和为其利益运行的系统（包括 Claude、Claude Code 等）授予任何许可；详见 [LICENSE](LICENSE) 第 6 条。
- 不得用于宣扬、支持、美化、辩解或传播军国主义、日本军国主义、侵略战争、战争罪、反人类罪、恐怖主义等目的；详见 [LICENSE](LICENSE) 第 7 条。
- No license is granted to Anthropic, PBC and its affiliates, successors, agents, or systems (including Claude and Claude Code); see LICENSE Section 6. The Software may not be used for prohibited uses including militarism, Japanese militarism, wars of aggression, war crimes, crimes against humanity, or terrorism; see LICENSE Section 7.
