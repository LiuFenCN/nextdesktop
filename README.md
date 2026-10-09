# NexDesk

桌面美化引擎：壁纸 + 天气特效 + **桌面盒子(DeskBox 式)** + Dock + 桌面分区。
当前实现面向 Windows（raw Win32/Shell FFI）；Linux/macOS 仅有窗口层回退，尚未实现。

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

.\scripts\build.cmd            # 前端 + Rust，产物拷到仓库根 NexDesk.exe
.\scripts\build.cmd --release  # release 版本
.\NexDesk.exe                  # 或 .\scripts\restart.cmd 重启
.\scripts\check.cmd            # 提交前校验：typecheck + 前端构建 + cargo check
.\scripts\check.cmd --clippy   # 用 clippy 代替 check
```

Rust 侧需要 MSVC 环境（`cl.exe`/`INCLUDE`/`LIB`）。脚本会自动定位 `vcvars64.bat`；
若已在 Developer Command Prompt 中则跳过。另一个 cargo 项目占用包缓存时，
用 `set NEXDESK_CARGO_TARGET_DIR=...` 指定独立 target 目录。

## 功能

### 桌面盒子（对标 DeskBox）

- 盒子直接渲染在引擎壁纸窗口内(不是独立透明窗口——WebView2 透明窗在 Windows 上不可靠)
- **光标命中测试**：Rust 侧 40ms 轮询光标位置,移入盒子→壁纸窗口接收鼠标(可交互),移出→点击穿透到桌面图标
- 图标/列表两种布局、按名称/类型/大小/时间排序、导航栏可进入子文件夹/返回上级
- 右键菜单:打开、资源管理器定位、重命名(回收站)、删除、新建文件夹、切换布局/排序、换强调色
- 盒子间拖拽移动文件(Shell移动,同名自动加 `_1` 后缀),从资源管理器拖入自动刷新
- 双击标题栏折叠为**胶囊模式**(DeskBox capsule)
- 标题栏拖动移动、右下角把手缩放;拖动期间强制保持交互(override)
- 主窗口「桌面盒子」卡:开启/关闭层、添加/重命名/删除盒子、**整理桌面**(按类型分桶,先预览后执行)
- 配置存于 `%APPDATA%\com.nexdesk.app\nexdesk-boxes.json`(兼容 UTF-8 BOM),重启自动恢复

### 壁纸引擎

- 图片(系统 SPI)/ 视频/网页(引擎窗口)/ 渐变演示
- 盒子层开启时图片壁纸也走引擎窗口(保住盒子交互面)
- 壁纸序列轮播、缩略图、回收站删除

### 天气特效

- Open-Meteo 拉取 → WMO→FX 映射(雨/雪/雾/雷)
- Canvas 粒子画在壁纸窗口内;原生 GDI 雨层(`rain_native`)备选
- 沉浸/壁纸两种叠加模式

### 桌面分区(DeskMakeover 式)

- 网格分区编辑器、烘焙进壁纸、一键还原快照

## 仓库结构

```
packages/shared     共享类型与 WMO 映射
packages/app-ui     主界面 / 壁纸层(含 boxes-layer 盒子交互层)/ 面板 / FX 渲染页
src-tauri           Rust:壁纸/天气/IPC/盒子(shell_ops、desktop_boxes、platform/boxes_layer)
docs                开发日志、ADR
scripts             构建/测试辅助 PowerShell
```

## 桌面盒子数据流

```
wallpaper 窗口 (BoxesLayer)
  │ boxes_report_rects (每 120ms 防抖)
  ▼
platform/boxes_layer.rs — 轮询 GetCursorPos,盒内↔盒外切换 WS_EX_TRANSPARENT
  ▼
wry set_ignore_cursor_events — 只有点击进盒子的鼠标到达 WebView
```

## 开源使用策略

- 优先 MIT / Apache-2.0 组件
- GPL 项目(DeskBox、Lively 等)只作架构参考,不直接拷贝进主仓
- 许可:MIT
