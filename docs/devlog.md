# NextDesktop 开发日志

# 2026-11-20 · 七件事：圆角、沉浸模式、连续预览、五类特效、设置窗、任务栏

1. **圆角直角残留** — 盒子在自己的透明窗口里，`plateShadow()` 带外阴影
   `0 10px 32px rgba(0,0,0,.35)`，外阴影画不出窗口边界、被窗口矩形裁掉，就在圆角旁边留下
   淡方块。新增 `plateShadowInner()`（rim + 顶高光 + 底暗线 + 内上/下柔影，全部 inset），
   plate / light 两种表面都换成它。另一层：折叠时 Rust 立刻把窗口压到 `CAPSULE_H=36`，而
   CSS 高度还在 240ms 过渡中，动画被窗口裁掉也会留方角。`box_windows` 加 `defer_shrink()`：
   折叠首次 sync 只登记，260ms 后再 set_size，撤出的像素随动画一起走完。
   圆角也从硬编码改回 token：`calc(10px * var(--radius-scale, 1))`，胶囊态是
   `calc(CAPSULE_H/2 * var(--radius-scale,1))`，不再因为窗口变矮而显得"圆角变大"。
   另外 `border-radius + overflow:hidden` 在 WebView2 里挡不住**自带合成层**的子元素
   （blur / backdrop-filter / transform），那些子元素会从圆角处溢出成淡方块；加
   `clip-path: inset(0 round <同上半径>)`，裁的是合成树本身。`glass.css` 里
   `.nx-glass--box` 的外阴影 `0 6px 24px` 也是同一类（画到窗外被裁成直边），改成 inset。

2. **沉浸模式无效、不自动保存** — `onOverlayMode` 只 `setState`，既不 invoke 也不落盘；
   真源是 Rust 的 `fx.overlay_mode`（`rain_params_from_fx` 逐帧读 `cfg.immersive`）。
   新增 `changeOverlayMode()`：setState + `fx_get_config` 读回整份 + `fx_set_config({...cur,
   overlayMode})`，持久化与热生效一次搞定。启动时 `fx_get_config` 的 then 里补回
   `setOverlayMode` / `setFxPreset` —— 之前重启就退回默认值，才有"没自动保存"的错觉。
   更根本的一刀：雨层是 `HWND_TOP` 的**普通层**，而沉浸模式唯一新增的东西恰好都是画在
   "别人窗口的边沿"（顶边溅射、底边滴水）—— 层在窗口后面，那些水滴画在了没人看的像素上，
   所以沉浸和壁纸层看起来一模一样。现在沉浸态每 450ms 把雨层重新提到普通层最顶
   （仍不用 TOPMOST，任务栏照旧在上面），并且当前台窗口属于自己时不动，避免配置面板
   被雨盖住。

3. **预览要重开按钮才生效** — 新增 `changeFxPreset()`：`previewing` 为真时切换即
   `fx_set_config({...cur, preset, intensity: max(demoIntensityFor(p), .45), paused:false,
   followWeather:false})`，连续预览不用再关一次按钮。

4. **五类定制特效** — `Mood` 加 Thunder/Rainbow/Leaves/Fireflies/Aurora/Frost，
   `clouded()` 覆盖 Cloudy/Rain/Drizzle/Thunder/Snow/Hail；粒子配额 Thunder 1000、
   Rainbow 160（轻雨）、Leaves 150、Fireflies 96、Aurora/Frost 0。

5. **天气联动** — 新增 `draw_cloud_deck()`：`mood.clouded()` 时画云，密度跟 intensity、
   漂移跟 `wind_kmh × dir_sign(wind_deg)`。雷雨走冷灰版、其它走暖白版。
   这版云返工了三次：① 单个宽椭圆 = 一条横向雾痕；② 暗云（58,66,84）在深色壁纸上直接
   消失，"雷雨还是看不到乌云"；③ 加 `puff()`（`(1-d)` 线性边沿，内部接近全不透明，
   和 `soft_blob` 的 `(1-d)^2` 相反）之后轮廓才有了，但一圈同样大小的圆看着像飞碟 / 泡泡膜。
   最终结构是三排圆团：底排 7 个宽而扁、中排 6 个、顶排 4 个，每团半径带 sin 抖动、加一条
   软底影和一条偏左的冷高光；`puff` 边沿坡 2.4 正好让相邻团融成一块。
   雷雨重写：每帧 `rand() < dt*0.55` 触发（约 2 秒一次，原来 dt*0.12 约 8 秒还常抓不到），
   `flash` 1→0 按 1.6/s 衰减；天光用 3 个宽 `soft_blob`（去掉原来的 step-3 点阵和 0.55h 横线），
   `flash>0.30` 才画 3px 通道（白芯 + 两侧冷光肩 + `(1-t)^0.4` 收细）+ 宽 halo + 两处分叉。
   彩虹从 3px 描线改成角度×径向填充的软带（7 色、带宽 ±9px、`(1-|d|/half)^1.6`、两端 12% 淡出）。
   极光从"细烟线"重写成 4 条光帘：每 4px 一层 `soft_blob`（绿 `(56,224,148)` → 紫
   `(174,106,232)`）+ 每帘 7 条竖向亮丝。
   落叶：`put()` 是 **(b,g,r)**，旧代码把秋色 RGB 直传 → 出帧是冷蓝小点，已改成 `(cb,cg,cr)`；
   形状也从"两个 2px 圆点"改成按航向旋转的椭圆叶片 + 深色中脉 + 短茎。
   霜冻：遮罩一次生成（`42*exp(-d/40) + 26*exp(-corner*6)` + 逐像素 grain，上限 72 的边缘霜晕
   ＋每边 78 颗种子的蕨状冰晶），每帧按 intensity 叠 `(246,250,255)`。
   两处硬坑：四条边的向内角度全部写反（top 应为 `+π/2`），以及用 `sin(坐标)` 做曲率会让每根
   茎卷成圆圈，改成每颗蕨一个常量 `curve`、分支继承 `-curve*0.6`、茎宽单像素。

6. **设置窗口在窗口切换里不可见** — `ensure_settings` 里的 `hide_from_taskbar()` 走的是
   `mark_tool_window`，设 `WS_EX_TOOLWINDOW`，Windows 会把工具窗口从 Alt+Tab / Task View
   里删掉：窗口开着，但再也切不回来。删掉该调用，只保留 `skip_taskbar(true)`（tao 用
   ITaskbarList 删任务栏按钮，不影响 Alt+Tab）。

7. **任务栏全透明** — Win11 24H2 实测（PowerShell + C# P/Invoke）：`Shell_TrayWnd` 条 32px 高，
   子窗口 `Windows.UI.Composition.DesktopWindowContentBridge` 是画"亚克力底 + 图标"的那一层。
   `SetWindowCompositionAttribute` 四种 state 全部返回 1 但条底像素纹丝不动；
   `SetLayeredWindowAttributes(LWA_COLORKEY)` 打在容器或桥上都改不了条底；
   只有 `SetWindowRgn(空区域)` 能让壁纸透过来 —— 代价是图标一起消失。
   **结论：不向 explorer 注入 DLL，就做不到"去掉底色、保留图标"**（TranslucentTB 在 Win11
   正是靠注入 ExplorerTAP）。所以全透明 = 整条裁掉、图标由 Dock 提供。
   代码：`taskbar_strips()`（主 + 所有 `Shell_SecondaryTrayWnd`）、`taskbar_clip(hide)`；
   `off` 还原、`key`/`hidden` 每 200ms 重做裁切、`keyblur` 保留条并尝试 WCA blur；
   UI 文案如实写成"整条已透明 · 壁纸直通 · 图标请用 Dock"。
   
   **补第二刀（黑带的真正原因）**：裁掉之后条区不是壁纸而是纯黑 —— DWM 只画任务栏自己的
   合成层，底下没有壁纸。实测：裁掉后放一个**普通层**（非 topmost）窗口在条区，像素能抓
   到（品红 255,0,255），所以这条黑带可以自己填。新增 `platform/taskbar_patch.rs`：
   读 `HKCU\Control Panel\Desktop` 的 `WallPaper` / `WallpaperStyle` / `TileWallpaper`，
   按 Explorer 的 Fill/Fit/Stretch/Center/Tile 规则算出条区该出现的那 32 行壁纸，
   写进一个透明分层窗口盖在条上（`TaskbarPatch` 窗口，可穿透点击）。
   两个细节：① 有**别人的窗口**压到条区时立刻隐藏补丁，让窗口自己的像素露出来（否则
   最大化窗口底部会被壁纸盖住 32px）；② 壁纸/分辨率/条区没变就不重画，只做一次窗口枚举。
   任务栏线程改成"模式变化才还原"，`key`/`hidden` 每 200ms 顺带 sync 补丁。

   **一个必须先说清的发现**：用户当前壁纸 `hue-teo-2.jpg` 是 1920×1144 的**带黑边**图
   （内容只到 y=1020，下面 124 行纯黑）。屏幕 2560×1440 按 Fill 放大 1.333、居中后，
   屏幕最后 ~123px 全是这张图自己的黑边 —— 也就是说任务栏那 32px **本来就是壁纸的黑边**。
   在这种壁纸上做全透明，肉眼只能看到黑。（所以第三次"仍然无效"至少一半来自壁纸本身，
   不是任务栏代码。）换一张底部不黑的壁纸，或者用"毛玻璃"，才看得出差别。

# 2026-11-19 · 缩放看不见的原因：面板按配置定尺寸，而不是按窗口

连着两次没修好，复盘出来的第 ② 层原因（第 ① 层是手柄被内容层盖住）：

组件的面板一直是 `width/height = 配置里的 w/h`。拖右下角时窗口在长，面板却还是加载时那个
尺寸 —— 数字不变、手柄也不在窗口角上，看起来就是「拖不动 / 手柄消失了」。配置要等松手才
写回，所以松开之后才勉强跳一下。日志里那几次 430→620→649 是真的在改窗口，只是画面没跟着。

改成：

- `WidgetPanel` 新增 `fill`：组件窗里面板 `100% × 100%`，手柄永远钉在窗口右下角。
- 瑞士数字不再用 JS 算字号，改 CSS `min(66vh, 34vw)`：窗口就是视口，`vh/vw` 每帧跟着窗口
  变，零 JS、零状态、零配置往返。日期用 `clamp(11px, 1.45vw, 22px)` 一起缩放。
- 缩放循环 8ms → 16ms，且尺寸没变化就不调 `SetWindowPos`。原来 125 次/秒地让 WebView 重排
  同一个尺寸，这才是「还卡」的来源。
- 上一次加的 `onResized → setState` 整个删掉：它是逐帧 React 重渲染，正是卡顿的另一半。

日志现在会打印 `cursor_delta=dx,dy`，下次再不对，能直接看出是光标没动还是循环断了。

# 2026-11-19 · 缩放改成原生循环（点一下就卡死的原因）

第一版缩放是 JS `pointermove` 里逐帧 `getCurrentWindow().setSize()`。每帧一次
IPC + WebView 重排，按下手柄的第一秒就把窗口的消息循环堵住 —— 用户体感是
「点了一下右下角那个卡死了」。而且手柄常驻显示，透明面板上那两道斜线又太抢眼。

改成和拖动同一套做法：Rust 里自己跑循环。

- 新增 `platform::resize_by_cursor`：记录按下时的光标与窗口尺寸，每 8ms 读一次
  `GetCursorPos`，按增量 `SetWindowPos(SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE)`，
  最小 180×110，松开左键后回调最终尺寸。
- 新增命令 `resize_native`：从窗口 label（`widget-<id>`）取组件 id，缩放结束后按
  `scale_factor` 把物理尺寸换算成逻辑尺寸写回 `nextdesktop-widgets.json`，再 `sync` +
  广播，重启后沿用。
- 页面侧只负责「按下就叫一次」：`onResizeStart` → `invoke('resize_native')`，不再
  自己算尺寸。
- 手柄默认 `opacity: 0`，指针进到组件上才淡到 0.6，尺寸 26px（比玻璃卡片大一号，
  否则透明面板上找不到抓取点）。

顺带把设置页的组件库放开回全量（时钟 / 天气 / 系统监控 / 日历 / 便签 / 媒体 /
倒计时 / 启动器）：桌面上默认只有一个时钟，但用户想再加一个的时候，组件库得列得出来。

已知边界：缩放只从右下角（Rainmeter 的常见做法）；左上角缩放需要另一个起点计算。

# 2026-11-19 · 收敛成「一个时钟」，并补上缩放

用户留了极简那一版（无框、超细数字、分钟降灰、日期小字），其余四种造型不要了。
同时把组件从「一个信息栏」收敛成一个时钟 —— 天气归天气层，音乐 / CPU / 磁盘要进 dock，
桌面上再摆一份就是重复。

- `WIDGET_STYLES` 只剩 `swiss`，旧 id（plate/bare/capsule/ring/hairline/lcd/glass/hud/
  press/moss）在 `LEGACY_STYLE` 里统一映射过来，老配置不会跳回别的样子。
- `KIND_ORDER` 只剩 `clock`，设置页的组件库不再列天气/系统监控/日历/便签/媒体/倒计时/
  启动器；组件代码仍然编译着，想再放出来改一行就行。
- `ensure_starter_widgets` 只播种一个 430×212 的时钟（style = swiss）。

**缩放为什么一直没用**：组件窗里传给 `WidgetPanel` 的 `locked` 被硬编码成 `true`，
而面板的缩放手柄只在 `!locked` 时渲染，`onResizeStart` 又是空函数 —— 手柄根本不存在。
现在：

- 用 `widget.locked` 的真值，手柄恢复；无底板的极简造型把手柄放大到 26px 并常驻一点
  透明度，悬停时到 0.75，否则透明面板上找不到抓取点。
- `onResizeStart` 用屏幕坐标（`e.screenX/Y`）算增量，因为指针一越过窗边就离开了页面；
  `getCurrentWindow().setSize()` 实时跟随，松手时 `invoke('widget_resize')` 落库。
- Rust 新增 `widget_resize` → `widget_windows::resize_widget`，夹到 180×110 以上（低于
  这个尺寸数字和日期会撞在一起），存盘后 `sync` + 广播，下次启动沿用。

顺带修了文字色翻转的时序 bug：主题 effect 里的取色在组件加载前跑，带的是整张图的平均
（当时 121），后到并覆盖了按矩形取到的 146，于是深色壁纸上白字、亮壁纸上还是白字。
现在没有矩形就不取色，只认按组件矩形的结果。

已知边界：极简造型没有底板，窗口矩形内的透明区域仍会吃掉桌面图标的点击。

# 2026-11-19 · 小组件重做：五种设计语言

上一版的六个造型被否了 —— 原话「都不好看，没有风格和设计」。复盘问题不在颜色和边框，
而在六个预设其实是**同一套排版换了六个壳**：一样的字号层级、一样的「时间 + 日期 +
说明」三段式，所以看上去像六个窗口皮肤，而不是六种设计。

重做成五套设计语言，每套自己决定字体、字号、留白、装饰和信息取舍：

| id | 名字 | 字体 | 装饰 | 信息取舍 |
| --- | --- | --- | --- | --- |
| `glass` | 液态玻璃 | Segoe UI Light | 顶部一道渐变强调线、日期做成药丸 | 全信息 |
| `swiss` | 瑞士极简 | Segoe UI ExtraLight | 只有日期上方一条 58px 细线 | 丢掉控件与角标，分钟降一档灰度 |
| `hud` | 工业 HUD | Cascadia Mono / Consolas | 四角括号 + 底部刻度尺 + 左上板号 | 板号 `SYS // CLK 01`，其余等宽排列 |
| `press` | 编辑报刊 | Georgia / 宋体 | 上下细分隔线 + 一枚朱红点 | 只留年月日，控件悬停才出现 |
| `moss` | 量子主机 550W | 等宽 | 两道同心轨道环 + 缓慢扫描光带 | 标签 `550W · 量子算力`，青色辉光 |

关键实现：

- `WIDGET_STYLES` 换成五个 id，旧文件里的 `plate/bare/capsule/ring/hairline/lcd` 在
  `styleOf` 里映射到新 id，老桌面不会突然跳回默认。
- `Panel.tsx` 多了一个装饰层 `.nw-orn`：HUD 的四角括号是八条 1px 渐变，底部刻度尺是
  `repeating-linear-gradient`；MOSS 的环是两道 `radial-gradient` 细环加一道呼吸动画，
  扫描光带是独立伪元素。全部纯 CSS，不碰几何与命中框。
- 时钟的数字被拆成 `.nw-hh / .nw-colon / .nw-mm / .nw-sec` 四段，这样瑞士能把分钟压到
  42% 不透明度、MOSS 能让冒号按 2 秒节奏呼吸，而不用改数据层。
- 字号不再只看高度：等宽体的秒数会横向撑出面板（第一版 HUD 的秒被右边缘切掉），
  所以 HUD/MOSS 按 `(宽 - 留白) / 4.8` 反算字号。
- 墨色按「底板是谁画的」分三类：玻璃/HUD/MOSS 自己画深底，永远亮字；报刊自带纸底，
  永远墨字；只有瑞士要读壁纸明暗（`theme_luma` 的矩形取样）。瑞士在亮壁纸上的白描边
  会把深字洗成灰，所以亮底只留 1px 的淡白投影。
- 仪表脸的 sysmon 去掉了 sparkline：它在深色板上变成一块近黑的色块，像面板破了个洞。

已知边界没变：命中测试仍是矩形，无底板的瑞士会把透明区域也吃掉；圆环类装饰在非正方形
面板上是椭圆（MOSS 的轨道按椭圆画，反而更稳）。

# 2026-11-19 · 小组件的六种造型

雨滴（Rainmeter）那套生态看下来，无边框组件的路数其实只有四条：底板有无、形状
即风格、排版当主角、只留必要信息。YYNote 打的就是 "No box, no border, no window
frame"，Linux 上的 WeatherWidget 干脆只剩字和图标，Minimal Widgets 用无框色块 +
超大字号，TimeDash 直接把七十年代卡西欧的液晶当设计语言。按这四条做了六个预设：

| id | 名字 | 底板 | 形状 |
| --- | --- | --- | --- |
| `plate` | 玻璃板 | dock 同款玻璃 | 18px 圆角矩形 |
| `bare` | 无框浮字 | 无 | 只有字，无边框无阴影 |
| `capsule` | 胶囊条 | 玻璃 + 强调色描边 | 高度一半的圆角（药丸） |
| `ring` | 圆环仪表 | 玻璃 / 半透 | 正圆，内圈一道刻度环 |
| `hairline` | 发丝框 | 无 | 1px 细线 + 四角 L 形取景标记 |
| `lcd` | 液晶 | 近黑（0.92） | 10px 圆角 + 扫描线 + 强调色外发光 |

数据层给 `WidgetDto` 加了一个 `style` 字段（未知值回落 `plate`），前端
`WIDGET_STYLES` 是唯一目录，`Panel.tsx` 用 switch 产出各家的 `look`，`widgets.css`
里六套 `.nw-s-*` 规则负责形状、描边、扫描线和文字投影。右键菜单里多出「造型」
一组，点一下 `patchWidget(id, { style })` 就落库。

**文字色成了这一轮真正的坑。** 无框的两款（`bare`/`hairline`）没有底板，字直接
压在壁纸上，明亮壁纸上白字必然糊掉。所以给 `theme_luma` 加了一个可选 `rect` 参数：
传了四个分量就按这个矩形在 64×64 的壁纸缩略图上取均值（`wallpaper::luma_region`），
不再拿整张图的平均冒充局部。组件窗启动时、`theme://changed`、`wallpaper://changed`
各取一次色，大于 140 就换成深墨字。

第一版把「亮→深墨」套到了所有造型上，结果玻璃板上的天气在亮壁纸上变成了深蓝字
压在深蓝玻璃上。所以文字色按底板分成两档：自己画底板的（`plate`/`lcd`）永远是白字，
底板是半透明的（`capsule`/`ring`）和没底板的（`bare`/`hairline`）才跟着壁纸明暗翻。

已知边界：Rust 侧命中测试还是矩形，`bare`/`hairline`/`ring` 的透明区域照样会挡住
桌面图标的点击；`ring` 在非正方形尺寸下会变成椭圆（圆环预设只适合近似正方形）。

2026-11-19 · 盒子里的图片终于有预览图

现象：盒子里每张 PNG/JPG 都顶着同一张「粉发女孩 + 放大镜」小图。放大截图对着干的
宿主文件看：`1_albedo.jpg` 是人脸 albedo、`1_normal.jpg` 是紫蓝法线图、`0000.png`
是蓝衣女孩 —— 三者内容都和格子里那个「粉发女孩」无关。旁边 `%APPDATA%\com.nextdesktop.app\
dock-icons` 里的 400 个图标也排除了「这就是图片关联图标」的可能。

查下去是两层问题叠在一起：

1. **队列条件写反了**（`config::thumb_want`）。原句是
   `if !thumb_path_for(p).is_file() || … { continue; }` —— 真正的意思是「已经有封面
   的文件才入队，没封面的跳过」。于是盒子每次列目录都在给 590 个「缺封面」的条目
   喊了个空，缩略图缓存的最新 mtime 停在了 2026-10-11，五个星期里一张新图没生成。
   格子没有 `thumb`，`BoxView` 只能走 `FileIcon`，显示的是 shell 给图片的**通用关联
   图标** —— 就是那个粉发女孩（用户装过某个看图/MG 工具的图标）。所以「每格都一样」
   而且和文件内容无关。
   改法：条件取正 —— `is_file()` 时跳过，另外把 `thumb_gave_up(p)` 也跳过，
   顺手把 `thumb_complain` 的「每进程只报一次」集合复用成**放弃清单**，
   同一张解码不了的文件不会被下一次列目录反复重试。
2. **解码路线太贵**。`image` 把 4096×4096 的 JPEG 整幅解出来再缩到 256，
   而这套 exe 是 debug 构建（`panic = "abort"` + 未优化），八张一批从「一秒」变成
   「一分钟」，`render.png`（20480×9904，200 兆像素）直接把整个 backfill 线程卡死，
   新的 `thumb: too large to preview` / `Memory limit exceeded` 才把它揭出来。
   改法：新增 `src-tauri/src/thumb_win.rs`，先用 **`IShellItemImageFactory::GetImage`**
   问 Explorer 要 256×144 —— 它走的是系统缩略图提供者（JPEG 的 DCT 缩放、WIC、
   视频首帧），能读 webp/avif/psd/mp4，`image` 读不了的那些也有封面，代价是毫秒级。
   COM 是手写 vtable 调用（`GetImage` 是 `IUnknown` 之后第一个槽），不额外拉
   `windows` crate 的 feature。原生路径拿不到图（或尺寸离谱）时，才落回 `image`
   解码，并且 decode 前先读 header 尺寸，超过 60 兆像素直接判「不值得预览」。
   两条路径都在落盘前 `to_rgb8()` —— JPEG 编码器不收 RGBA，之前 PNG 封面
   就是这么静默失败的（`cannot write cover … color type Rgba8`）。

实测：缩略图缓存 141 → 278+ 张，最新 mtime 回到当天；盒子截图里
`0000.png` 是黑发女孩、`1_albedo.jpg` 是人脸、`1_normal.jpg` 是紫色法线图、
`8k_stars_milky_way.jpg` 是星空、`0195533…png` 是粉色猫贴纸，全部对得上文件内容。
非图片（`7z`/`flv` 之类）继续走 shell 图标 —— 那本来就是它们该有的样子。

## 2026-09-19 → 2026-11-19 · 启动自动隐藏桌面图标，退出自动恢复

诉求：一开机跑起来就是「壁纸 + 盒子 + 组件」，桌面图标不该在；退出软件必须原样还回去。

- 启动：`RunEvent::Ready` 的第一件事就是 `desktop_shell::set_desktop_icons_hidden(true)`，
  比 `restore_boxes_layer` 还早，所以没有哪一帧是「图标和盒子并存」的。
  顺手把 `nextdesktop-boxes.json` 的 `hideIcons` 写成 true（`desktop_boxes::set_hide_icons_pref`），
  否则控制面板那个开关会显示「关」而图标明明不在，用户只会以为开关坏了。
- 退出：没加新逻辑 —— `RunEvent::Exit` → `restore_system_state("exit")` 本来就调
  `desktop_shell::restore_desktop_icons()`（清 `HideIcons` / Shell Bags 的 `NOICONS`，
  再 `ShowWindow(list, SW_SHOW)` + `ShowWindow(def, SW_SHOW)`）。这条路径原来只服务
  「崩溃后下次启动补救」，现在它也是正常退出的收尾。
- 只藏 `SysListView32`，`SHELLDLL_DefView` 永远 `ShowWindow` 都不碰 —— DefView 同时画壁纸，
  藏它就是把桌面弄黑（2026-11-19 已经踩过一次，见下文）。
- 强制结束进程（任务管理器）不会触发导出，图标会留到下次启动；`nextdesktop-run.json` 的脏标记
  会在下次 `setup` 时先跑一遍同样的 `restore_system_state`，所以不会永久黑着。
- 实测：启动后截图 666 个图标全无、壁纸 + 3 组件 + 1 盒子都在；`--icons=show` 4 秒后
  图标全回；再 `--icons=hide` 又消失。日志 `startup: desktop icons hidden (restored on exit)`。

## 2026-11-19 · 盒子和组件终于和 dock 是同一种玻璃

用户的判断是对的：盒子/组件**根本不受主题管理**。dock 是从 `theme.rs` 拿
`glass_alpha / glass_rim / glass_top / glass_span / glass_cool_*` 自绘的，
而这两个窗口里是两处手写常量 —— `box.html` 里 `--mat-alpha: 1.8 !important`、
`box-main.tsx` 里再写一遍 1.85、`widget-main.tsx` 里 `Math.max(0.82, asked)`。
三块玻璃三个数，所以永远合不上。更麻烦的是 `1.8` 这种「超 1 的 alpha」把
`glass.css` 里那套主题乘数整个废掉了 —— 于是「更实 / 更透 / 跟随壁纸」只动 dock，
不动桌面项。

改法：把这些手写值全部删掉，改成**画 dock 那张板**。

- `theme.rs::css_vars_for` 多吐一组 token：`--dock-rgb-top/mid/bot`（通道三元组）、
  `--dock-plate-a`（就是 `glass_alpha()/255`）、`--dock-plate-top/mid/bot`（完整
  `rgba()` 字符串）、`--dock-plate-rim`（`rgba(255,255,255,rim/255)`）。
  同一套 `tone_scale` / `cool_scale` 也在 Rust 里算，保证和 dock 逐像素一致。
- `glass.css` 末尾的 `.nx-plate` 用完整 rgba 字符串画竖直线性渐变（26→40 灰，
  带 +3/+8 冷偏），`backdrop-filter: none`，box-shadow 用同一个 rim。
- 为什么要在 token 里同时给通道和成品色：`rgb(var(--x) / calc(...))` 这种现代语法
  一旦解析失败会把整条声明丢掉（第一版就这么踩了，盒子变成 0.46 的半透明）。
  成品 `rgba()` 字符串不可能解析失败；需要按每项透明度缩放时，由页面自己算
  （`src/plate.ts` 读 `--dock-rgb-*` 和 `--dock-plate-a`，拼 `rgba()` 字符串）。
- 每个项目自己的透明度仍然有效：盒子的 `theme.opacity` / 组件的 opacity 现在是
  **dock alpha 的倍数**（0.72 = 1.0 = 和 dock 一模一样），不再是另一个 rgba 值。
- 这两个页面是自己的 WebView，拿不到主窗口 boot 时注入的 token，所以在
  `box-main.tsx` / `widget-main.tsx` 里各调一次 `theme_get` 并监听
  `theme://changed`（payload 只有 prefs，收到就重新取）；取到后 bump 一次
  state 让 `BoxView`（memo，比数据 props）/ `WidgetPanel` 重算内联背景。
- 实测：亮黄壁纸上的组件板像素 `rgb(29,34,40)`，就是 token 的 26–40 灰档，
  图标压到 0.8 后面若隐若现 —— 与 dock 同一张板。

已知边界：浅色主题下盒子仍走 `.nx-glass--light` 的老白色规则，因为 dock 的浅色
tone 目前没有对应的 token；桌面是深色底，暂不影响。

## 2026-11-19 · 吸附：屏幕中线 + 组件/盒子/dock 互相咬合

新增 `src-tauri/src/snap.rs`，把「吸附」从感性变成可数：拖动开始时收一次参考线，之后每帧只做算术。

- **参考线**：工作区的左 / 中 / 右三条竖线，上 / 中 / 下三条横线（所以要机身居中、垂直居中都能咬住）；
  其余每个组件、每个盒子的左中右 + 上中下；再加 dock 条的左中右 + 上中下。
- **判定**：被拖窗口的左 / 中 / 右三个边分别和每条竖线比，取最小差值；差值在 12 逻辑像素内就吸过去。
  横轴同理。一次只吸最近的一条，避免两个候选来回抢。
- **收集时机**：只在 `drag_native` 起始收一次。拖动过程中别人不会动，而拖动循环是 125Hz，
  每帧读两个 json 完全不值得。
- **接法**：`platform::drag_by_cursor` 多了一个 `adjust(x,y,w,h)->(x,y)` 回调，
  循环里「跟手 → 交给调用方吸附 → SetWindowPos」，落了库的仍是吸附后的位置。
- **dock 反向吸附**：拖 dock 时，如果落点不在三等分吸附区，会再去试着咬住某个盒子/组件的中线
  （`nearest_v`），所以 dock 能停在某个盒子正下方对齐，而不是随便一个 custom 坐标。
  注意：dock 的垂直方向被工作区底带锚定，只有水平方向参与吸附。
- **开关**：组件用自身的「吸附」设置（`settings.snap`），关掉就纯跟手；盒子一直吸。

坑：`snap::collect` 内部会读 dock 自身的矩形（`dock_window_rect` 要锁 `SHARED`），
所以在 `WM_LBUTTONUP` 里必须在**取 `SHARED` 之前**收集，否则又是一次同线程二次加锁。
`collect` 对 label 以 `dock` 开头的调用会跳过 dock，免得 dock 吸到自己。

## 2026-11-19 · 拖 dock 就卡死：`DOCK_MOVE` 自己锁死自己

现象：拖完 dock 松手，整个程序不再响应（时钟停在拖动那一刻），随后进程消失；
Windows 事件日志里 `AppHangTransient` / `P1: NextDesktop.exe`，时间正好在 `dock: lbtn up` 之后，
日志里也缺了本该紧跟其后的 `dock: drag ended, align=…`。

原因在 `WM_LBUTTONUP` 的收尾分支：它先 `DOCK_MOVE.lock()` 拿下拖拽状态，
在这个 guard 还活着的时候去锁 `SHARED`，然后在里面调 `apply_layout` / `dock_reposition`——
而 `dock_reposition` 为了「拖动中不要被重排」自己又会 `DOCK_MOVE.lock()`。
`std::sync::Mutex` 不可重入，同一个线程二次加锁 = 永远等下去。于是每次「拖整个 dock」松手必挂。
顺带还和绘制线程形成了锁序反转：绘制线程是 `SHARED` → `DOCK_MOVE`，这里是 `DOCK_MOVE` → `SHARED`。

改法：先把拖拽状态 `take()` 出来、**释放 guard**，再去拿 `SHARED`。
锁序统一成 `SHARED` 在外、`DOCK_MOVE` 在内（`begin_dock_move` 本来就是这个顺序）。
教训：只要 `DOCK_MOVE` 的 guard 跨过任何会回调 `dock_reposition` 的调用，就一定会死。

## 2026-11-19 · 组件和盒子拖不动：`WS_EX_NOACTIVATE` 窗口根本不会进入标题拖动

改成「一项一窗」之后，拖动交给 `getCurrentWindow().startDragging()`——它本质上是
`ReleaseCapture()` + `SendMessage(WM_NCLBUTTONDOWN, HTCAPTION)`，指望 DefWindowProc 进入
系统自带的移动循环。但桌面项的窗口都带 `WS_EX_NOACTIVATE`（点了不能抢焦点，正是需求），
DefWindowProc 对这种窗口不进循环，函数照样返回成功，于是**拖了等于没拖**。盒子也有同一处。

现在改成自己搬：新增 `platform::drag_by_cursor`（命令 `drag_native`）——记住光标在窗口内的偏移，
每 8ms 按针位 `SetWindowPos(SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE)`，左键抬起即停，
`onMoved` / `onResized` 的回写逻辑原样复用。日志里能看 `drag: started` / `drag: ended frames=N`。

一点说明：本机这个会话里 `SetCursorPos`/`SendInput` 都是哑的（实测光标坐标不动），
所以「注入鼠标去点」验证不了任何交互；这条只能靠真手验。

用户手拖之后确认「可以拖动了」，但复查配置发现**位置没写回**：拖动痕迹在日志里有
（`drag: ended ... -> 143,549` 等三条），两个 json 的 mtime 还停在 22:33 / 22:56。
原因是落点回写挂在页面的 `onMoved` 防抖上，窗口事件的时序和拖拽结束对不上。
现在改成 `drag_native` 在循环结束时按 label 前缀直接落库（`widget-*` → `move_widget`、
`box-*` → `save_boxes`，物理像素除以 `scale_factor` 转逻辑像素），日志留
`drag: saved widget/box … at x,y`。前端那套监听保留，重复写同一位置无害。

## 2026-11-19 · 双击桌面把壁纸弄黑：`SHELLDLL_DefView` 既是图标层，也是壁纸层

用户报「双击桌面后，怎么壁纸黑了」。日志里 23:59 两次 `dblclick toggled desktop icons`
之后画面变黑，而盒子/组件还在——因为它们是我们自己的窗口。

根因：`set_desktop_icons_hidden(true)` 走 `ShowWindow(SHELLDLL_DefView, SW_HIDE)`。
在 Win11 上 DefView 本身就是合成面，壁纸和图标都由它画（这也是 Explorer 让它常驻
`WS_EX_LAYERED` 的原因），把它藏了就一起没了。所以现在**只藏 `SysListView32`**，
父窗口永远不动——这正是 Coodesker 的摆法。

顺带踩到的第二个坑：单独 `ShowWindow(list, SW_SHOW)` 恢复不回来（实测 DefView
`vis=True`、列表 666 项、`vis=False`、桌面光板），所以**显示时还要 `ShowWindow(def, SW_SHOW)`**；
显示不会拿走壁纸，隐藏才会。

为了不再靠手点验证，加了 `NextDesktop.exe --icons=hide|show|toggle`（在单实例互斥之前处理，
所以对正在运行的实例也有效）。实测：hide → 壁纸在、图标没了、盒子组件都在；show → 666 个图标全回来。

## 2026-11-18 · 一盒一窗之后：天气真正有读数、盒子能打字、自启的真相

**天气三处硬伤**（三处叠在一起才让面板永远是「还没有天气读数」）：

1. 读数只有点刷新才取 → `restore_widgets_layer` 启动预热（`weather::fetch_current` +
   `remember_weather`，**不**走 `apply_weather_to_fx`，否则每次开机都把天气特效顶开）；失败重试 3 次、间隔 5s。
2. 预热常在组件页 mount 之前完成，事件没人接 → `remember_weather` 现在 `emit("weather://changed")`，组件页监听立刻重读；仍为空时每 5s 自取，最多 12 次。
3. Open-Meteo 在本机网络上会直接挂死（同一刻 baidu 秒回）→ `fetch_current` 失败后回落到 wttr.in（WW 码映射回 WMO，日夜按本地 6–18 点估）。预热日志会写 `(attempt N)`，这次实测第 1 次就成功：`weather warmup: 1°C code=0`。

**独立窗里没有模糊**（和盒子同源的问题）：`backdrop-filter` 只能模糊自己窗口内的东西，桌面组件窗里空无一物，
0.72 的底板直接贴在花壁纸上等于「只有文字」。`widget-main.tsx` 在窗口模式下把底板提到 0.82，与盒子
（`--mat-alpha: 1.8`）对齐。盒子那版的坑也记在这里：写在 `:root` 上会被 `glass.css` 元素级规则压掉，
必须写在 `.nx-glass` 上；4（钳到 1.0）能生效、1.8 也正常。

**盒子重命名借键盘**：盒子窗是 `WS_EX_NOACTIVATE`，输入框永远收不到按键。新增
`platform::set_noactivate(win, on)` + 命令 `box_editing(id, on)`：编辑开始清掉该位并 `set_focus()`，
提交/取消补回并 `set_always_on_bottom()`，打完仍然沉底。

**「开机自启没生效」这个判断本身是错的**：`LastBootUpTime` 仍是 2026-11-12 07:30（6 天 uptime），
这期间没有真正重启过；Run 键是今天才写的。也就是说机制还没被真实登录验证，不是坏了。

**事故**：用户第二次要求「不要随便关闭我的电脑」。原因是我往 explorer 的主窗口发了 `WM_CLOSE` 想关
自己开的文件夹——关 shell 窗口等于注销/关机，系统因此弹出「关闭所有应用，然后关闭电脑」。
以后任何「关掉桌面窗口」都不得用这条路径。

## 2026-11-18 · 盒子也改成一盒一窗 + 黑桌面真凶

**一盒一窗**（路线 1 的最后一块）：

- `src-tauri/src/box_windows.rs`：`sync()` 按 `nextdesktop-boxes.json` 建/改/删 `box-<id>`
  窗口，尺寸 = 盒子 `w×h`（折叠时 `w×36`）；无边框、透明、`shadow(false)`、
  `skip_taskbar`、`resizable(true)`，最后写 `WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW`
  并 700ms 后再补一次（同组件，`set_always_on_bottom` 会重刷 tao 缓存的样式）。
  没目录的“空盒子”不建窗。
- `box.html` + `src/box-main.tsx`：单盒子页，复用整条 `BoxesLayer`（选择、右键、
  标签页、拖入、排序都在），只多两个参数：
  - `only`：只画这个 id
  - `surface=false`：不报命中矩形（窗口本身就是命中区）、不碰
    `boxes_set_interactive_override`/`boxes_set_menu_open`、拖动走
    `startDragging()`、右下角把手用 `screenX/Y` 增量 + `setSize()` 自己拉窗口
- 新命令 `box_move` / `box_resize`（逻辑像素），`boxes_save` 之后自动 sync。
- `restore_boxes_layer` 不再创建全屏引擎窗（`platform::set_enabled(false)`），
  只 sync 盒子窗口；`wallpaper-main` 的盒子层恒 `enabled={false}`，避免双份。
- 双击桌面空白：改成**只切 Explorer 图标层**。盒子和组件是独立窗，藏图标照样在
  （含天气层），这正是 Wallpaper Engine 的手势。
- 盒子玻璃：独立窗口里 `backdrop-filter` 采不到别的窗口背后的桌面，等于没有磨砂，
  只靠 0.46 的底色几乎就是“没有面板”。`box.html` 里对 `.nx-glass` 直接
  `--mat-alpha: 1.8 !important`（≈0.82 实色板）、`--mat-blur: 0`，实测出深色玻璃板。
  记一笔坑：写在 `:root` 上会被 `glass.css` 元素级规则压掉，必须写在 `.nx-glass` 上；
  且 1.85 那版第一次没生效，4（钳到 1.0）能生效、1.8 也正常，说明值本身没问题。

**黑桌面（“重启后桌面文件看不到”）的真凶抓到了**：

- 现象：开机启动 NextDesktop 后桌面纯黑——壁纸没有、图标不画，但
  `SHELLDLL_DefView` `IsWindowVisible=true`、`SysListView32` 仍报 `items=666`。
  重启 explorer 才恢复。
- 元凶是 `desktop_shell::unlayer_icon_window()`：它把 `WS_EX_LAYERED` 从
  `SHELLDLL_DefView` / `SysListView32` 上**清掉**，本意是“清掉残留的 layered 位让
  图标复活”。Windows 11 的 DefView 本来就是 layered 窗（逐像素 alpha 合成壁纸与
  图标），清掉这一位后 Explorer 直接不画了。
- 证据：`23:23:13.533 desktop_shell: cleared leftover WS_EX_LAYERED on icon layer`
  紧跟 `restore: desktop icons shown`，随后桌面全黑；同一行在 22:42:58 也出现过
  一次，正是上一轮被我误判为“adopt 残留”的那次。
- 修复：该函数改成只打日志、**绝不动样式**（`icon layer is layered (left alone)`）。
  复测：脏退出恢复走完后桌面仍正常绘制（采样 `(200,1000)=127,130,125`、
  `(2400,300)=82,127,62`），壁纸、666 个图标、三个组件、盒子同时可见。

## 2026-11-18 · 小组件改成「一项一窗」（Rainmeter 模型）

用户选了「壁纸在图标层下面 + 盒子/组件/图标三者同时可见」。既然全屏 WebView 摆在
`Progman` 之上就一定盖图标、挂进 `DefView` 底层又会黑屏，那就换窗口模型：

- `src-tauri/src/widget_windows.rs`：按 `nextdesktop-widgets.json` 给每个可见组件建一个
  `widget-<id>` 窗口 —— 无边框、`transparent(true)`、`background_color(0,0,0,0)`、
  `shadow(false)`、`skip_taskbar(true)`、`focused(false)`，尺寸/坐标直接来自配置。
  `sync()` 幂等：有则改尺寸坐标、无则建、删/隐藏则 `destroy()`。`widgets_save`、
  `widget_move` 启动后都调它，配置文件依旧是唯一事实来源。
- 窗口样式必须**在 `set_always_on_bottom` 之后**再写：tao 的 `set_window_level` 会拿
  缓存的样式重刷 exstyle，先写的话实测 `0x8000190` 被打回 `0x40110`，组件就会一被点
  就抢焦点。现在 `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` 生效（复核 `0x8040190`），
  并在 700ms 后再补一次，防首帧重建。
- `widget.html` + `src/widget-main.tsx`：单组件页。`?id=` 取配置，复用
  `WidgetPanel` 与 8 个 body 组件；面板按窗口坐标画在 (0,0)，页面根节点全透明，
  圆角外就是真桌面。拖动走 `getCurrentWindow().startDragging()`，`onMoved` 里按
  `scaleFactor` 换算回逻辑像素，220ms 防抖后 `widget_move` 落盘。
- `restore_widgets_layer` 不再为组件拉起引擎壁纸窗（`set_widgets_enabled(false)`），
  壁纸由系统 SPI 画，图标天然在上层；`wallpaper-main` 里的组件层固定关闭，避免
  盒子层回来时画出第二份。
- 构建：`vite` 增加 `widget.html` 输入；`npm run typecheck`、`cargo build`、
  `scripts\build.cmd` 全过。运行期日志 `widget windows: layer=true wanted=3 open=3`，
  实拍已存 `docs/widgets-desktop.jpg`（666 个桌面图标与三个组件同屏）。

**顺带记一笔**：当天多次重启 explorer 后，桌面曾出现「图标层 flag 可见但画不出」的
状态（`items=666` 却没像素），重启 explorer 即恢复 —— 与 adopt 实验同源，不是本功能
引入的。

## 2026-11-18 · 壁纸层与桌面图标的实测（Wallpaper Engine 模型为什么在这套架构里走不通）

用户的诉求：壁纸要像 Wallpaper Engine 那样「在图标层下面」，不遮挡图标；盒子、组件、
图标同时可见；双击桌面空白只隐藏图标，盒子和组件（含天气层）留着。

**当场修掉的两个故障**（不是代码问题，是状态问题）：

- 开机没自启：`HKCU\...\Run` 里根本没有 `NextDesktop` 项，从来没写进去过。补写指向当前 exe。
- 桌面文件看不见：`HKCU\...\Explorer\Advanced\HideIcons=1` 残留 + Shell Bags 里的
  `NOICONS`（0x1000）没清。进程被重启打断时没跑到还原逻辑，图标隐藏就被 Explorer
  记进了注册表。清完向 `SHELLDLL_DefView` 发 `WM_COMMAND 0x7402`（和右键菜单同一动作），
  `SysListView32` 恢复可见、条目数 666。

**实测：`SHELLDLL_DefView` 底层adopt 会黑屏**（别再盲试）

- `SetParent(hwnd, DefView)` + `SetWindowPos(hwnd, HWND_BOTTOM)` + 把 `SysListView32`
  提到顶层，日志回 `已挂进 SHELLDLL_DefView（overlapped）；2560x1440 置于 DefView 底层`。
- 结果：整个桌面变黑——壁纸没有、图标也不画，杀掉进程才恢复。`HWND_TOP` 时能画，但那时
  它盖住图标列表，正是要摆脱的「壁纸挡住图标」。
- 结论：WebView2 作为 DefView 的底层子窗不会合成。回滚 `adopt_requested()` 默认 false，
  只在 `NEXDESK_ADOPT_DESKTOP=1` 时保留实验。`reassert_adopted_geometry` 的
  `HWND_BOTTOM + raise_icon_list(def)` 保留（adopt 开启时才走）。
- 另外把双击空白的语义改了：adopt 生效时切的是**图标**（内容留着），只有退回顶层窗口
  布局时才切内容层——否则一开盒子，双击就把盒子藏了，和用户要的相反。

**为什么「三者同时可见」在单窗口架构里不成立**

顶层置底窗按定义在 `Progman` 之上，所以只要它铺满全屏，图标一定在它下面；挂进 DefView
又画不出来。Wallpaper Engine 能做到，是因为壁纸那层是**它自己的原生渲染窗**（在图标下），
图标和皮肤是别的窗口。Rainmeter 则是**每个皮肤一个原生小窗**（在图标上，挡住的只是自己
那一小块）。两条路都不是「一个全屏 WebView 画所有东西」。

下一步要真做，只有两个方向：

1. 原生壁纸层（D3D/GDI 画渐变/视频）+ 盒子/组件拆成每项一个小窗（Rainmeter 模型）；
2. 保留单窗：壁纸走系统壁纸（图标天然在上），盒子/组件改成「只覆盖自身矩形」的窗口区域，
   视频壁纸则退回「隐藏图标」模式。

**待办（不该在没实测的情况下继续改）**：`hideIcons` 与图标还原的幂等性；Explorer 重启后
adopt 重建链路（`ensure_desktop_adopted` 已存在但 adopt 默认关，未被真实跑过）。

## 2026-11-18 · 桌面小组件：把 Rainmeter 的效果拆成能在这套图层里跑的东西

需求是"增加小组件功能"。先把 Rainmeter 那一派的实际效果看了一遍，再决定哪些能做、
哪些做了会跟现有架构打架。

**调研到的东西（不是皮肤清单，是它们共有的做法）**：主流套件（Mond、Sonder、Dense、
CircuitousTwo、SysDash、QuickNote）基本是同一套语言——左上角一条「信息列」，时钟/天气/
系统监控竖着叠；全套只用一个强调色；数字用细字重 + tabular-nums；系统监控用环形或细条
仪表而不是数字表格；控制按钮平时隐藏，鼠标悬停才出现；每个皮肤自己能设透明度、锁定位置、
鼠标穿透；右键菜单管复制/删除/层级。Windows 11 自带的 widgets board 是另一条路（独立
进程 + WinUI 面板），学它要再管一套窗口生命周期，收益不大，所以不学。

**架构选择：不新开窗口，直接复用盒子层**。小组件和桌面盒子是同一种东西——画在壁纸上的
实心面板，只有面板像素该吃鼠标。于是：

- `src-tauri/src/widgets.rs` 负责 `nextdesktop-widgets.json`（`layerEnabled` + `settings` +
  `widgets[]`）、首启播种、越界钳制；`WidgetDto` 的 `options` 是自由 JSON，加新组件类型
  不用改 schema。
- 命中测试没有另起一套 hook：`HitState` 增加 `widgets_enabled` 和独立的 `widget_rects`。
  **矩形必须分开存**——两个层各自按自己的节奏上报，混在一个 `rects` 里任何一层的
  空上报都会把另一层的命中区擦掉。判定取并集，`any_enabled()` 决定壁纸窗口要不要活着。
  `point_in_box` 也改成并集，否则点在组件上会被桌面双击钩子当成"点空白"，把内容藏起来。
- 系统监控没有引 `sysinfo`（多一个 crate、多一轮枚举）：CPU 用两次 `GetSystemTimes`
  的 idle/total 差值（kernel 时间本身含 idle，别重复减），内存 `GlobalMemoryStatusEx`，
  磁盘 `GetDiskFreeSpaceExW`，开机时长 `GetTickCount64`，电量复用 `platform::power_status`。
  首次采样没有前值就返回 0，前端 1.5s 轮询自然补上。
- 媒体组件走已有的 `platform::now_playing()`（窗口标题探测，和 Dock 同源）与
  `audio_panel`/`audio_set_master`，没有假装有频谱——没有 WASAPI 回环就不画可视化。

**做出来的效果**：毛玻璃面板 + 顶部强调色发丝线 + 投影，浅色壁纸自动切浅玻璃；悬停上浮
2px、类型小字淡入；拖动吸附 8px 网格/屏幕边缘/相邻组件对齐；右下角把手缩放；右键菜单
（固定、穿透、四档不透明度、复制、移到最上层、删除）。8 类组件：时钟（数字/指针双表盘）、
天气、系统监控（双环 + 60s CPU 真实曲线 + 磁盘/电量/开机时长）、日历、便签、媒体、
倒计时、启动器。

**踩到的几个坑**：

1. 隐藏的组件必须留在前端 state 里。盒子层是 `load` 时过滤 `visible !== false`，保存时
   又把过滤后的数组写回去——一旦有隐藏盒子，任何一次保存都会把它删掉。小组件层改成
   "全量持有、渲染时过滤"，保存写全量。
2. 保存回显会把正在拖的组件弹回去。`widgets://changed` 到达时如果 `dragRef` 非空就跳过
   重载；外部改（设置页）才重载。
3. 右键菜单会伸到面板矩形之外，按矩形命中就会出现"画出来了但点不到"。沿用盒子菜单的
   `boxes_set_menu_open`：菜单开着时整层保持可交互，菜单关掉立刻收回。
4. 拖动期间每帧都上报矩形会打爆 IPC；沿用盒子的 120ms 去抖 + 拖动时
   `boxes_set_interactive_override` 强制保持交互，松手再解。
5. 内容隐藏（双击桌面空白）要把组件命中区一起清掉，否则隐藏后点组件位置仍被壁纸窗口
   吃掉；恢复时按持久化的 `layer_enabled` 重新打开，而不是无条件 true。

**验证**：`npm run typecheck`、`npm run build`（vite 84 modules）、`cargo check -j 2`
全部通过；`cargo check` 第一次被 rustc 自身 `STATUS_STACK_BUFFER_OVERRUN` 打断（编译
`windows` crate 时崩，非代码问题），降并行度重跑即过。新增代码零告警。

**复核（同日二次构建）**：`npm run typecheck`、`cargo clippy -p nextdesktop`（0 error，
warnings 全是仓库既有项）、`scripts\build.cmd` 全部通过，产物 `NextDesktop.exe`
18.5 MB 已覆盖到仓库根。运行期验证：写 `nextdesktop-widgets.json` 只留
`layerEnabled: true` 与空组件表后启动，日志出现
`restore(widgets): layer_enabled=true widgets=0`，随后 `ensure_starter_widgets`
播下时钟/天气/系统监控三条（40,40 / 40,200 / 40,370），壁纸页 `boxes_get`
显示 `layer=true`，进程稳定无崩。注：当时前台是全屏游戏，桌面合成被盖住，
没能截到小组件的实拍图——组件确实画在壁纸窗口里，按 Win+D 回到桌面即可见。

**已知边界**：壁纸窗口本质是 WebView2，透明合成在极端时序下仍可能闪一帧黑（README 里
记过）；组件层不强制隐藏桌面图标，图标可见时靠窗口透明让位，和盒子"保留图标"模式同源。

## 2026-11-04 · 桌面双击隐藏图标：五个根因，最后一个是修完前四个才暴露的

用户一句"桌面双击隐藏显示图标为啥不在桌面点击也会响应啊"，底下压着四条各自独立的
原因；把前四条修好以后自己做回归验证，又挖出第五条——而且第五条是我自己改出来的。

**根因1 类名撞车**。`is_desktop_hwnd` 顺着祖先链匹配 `SHELLDLL_DefView` /
`SysListView32`，命中就算"桌面"。问题是**资源管理器的文件夹窗口就是用这同两个类名
摆图标列表的**（`CabinetWClass ← ShellTabWindowClass ← DUIViewWndClassName ←
DirectUIHWND / SHELLDLL_DefView ← SysListView32`），于是每一个文件夹窗口都是"桌面"，
在它中间双击当然会切图标。现在只信顶层 owner：`Progman`、`WorkerW`（外加
`GetDesktopWindow()`），别的类名一律不算桌面——只有 shell 自己会拥有这两个顶层。

**根因2 自家的全屏穿透层骗过 hit-test**。天气特效层是 `WS_EX_LAYERED |
WS_EX_TRANSPARENT` 的全屏 `WS_POPUP`，建的时候挂 `HWND_TOP`，而
`WindowFromPoint` **不管穿透**：只要点在它矩形里就把它交回来。所以下雨的时候在 Qoder
里双击，hit-test 拿到的是自家天气层 → 旧代码判成"桌面"。修法是新加
`click_target_at()`：从 `WindowFromPoint` 出发，按 Z 序 `GetWindow(GW_HWNDNEXT)`
往下走，跳过每一个"自家进程 + `WS_EX_TRANSPARENT` + 覆盖该点"的窗口，停在第一个真
正吃输入的窗口上；worker 在**做任何 UI 决定之前**用它重新判一次
（`click_lands_on_desktop`）。这条对右键菜单同样有效。

**根因3 `&&` 短路把盒子判定整个跳过**：
`on_box = !icons_hidden() && point_in_box(x, y)`。图标隐藏时（恰恰是用户最想用的状
态）`point_in_box` 压根没被调用，于是双击整理盒子的标题栏就把图标显示出来。改成
`on_desktop`、`on_box` 各自独立计算，判定顺序
`another window → box → icon → blank wallpaper`。

**根因4 在鼠标钩子里取窗口标题**（最难发现的一条）。钩子要判"这点是不是桌面"就得看
标题，而 `GetWindowTextW` 对**别的进程**的窗口是发 `WM_GETTEXT` 然后等对方线程回话。
低层钩子的 proc 一旦超过 `LowLevelHooksTimeout`，Windows 的做法是**静默解绑钩子**——
不报错、不崩、不写日志，之后桌面双击再也不响应。日志上的形状就是：20:53 还在正常拒
绝别人的窗口，21:06 注入的双击之后**永久沉默**。现在钩子只做一件事：把坐标打进原子
变量、置 pending、唤醒 worker，一个窗口查询都不发（`WindowFromPoint`/`GetAncestor`/
`GetWindow`/`GetWindowLongPtrW` 这类读内核窗口数据的才留在钩子里）；所有要标题、要
发消息的判定全在 worker。worker 里对 Explorer 的 `LVM_GETSELECTEDCOUNT` 也从裸
`SendMessageW` 换成 `SendMessageTimeoutW(SMTO_ABORTIFHUNG |
SMTO_NOTIMEOUTIFNOTHUNG, 200ms)`，超时当作"有选中"保守拒绝；`title_of()` 对外来窗口
先过 `IsHungAppWindow`。

**根因5 是第 4 条修完才露出来的**，而且是功能反方向坏掉：判"这次双击有没有落在图标
上"用的是 Explorer 的选中数，可钩子跑在消息送到 Explorer **之前**——worker 被唤醒那
一刻读到的选中数是这次双击**之前**遗留的值（图标隐藏时那个选中项不会消失）。于是图标
一显示出来，右下角随便点哪儿都是 `landed on an icon`，"再隐藏回去"整条路不通
（`(2500,1350)`、`(2350,1250)`、`(2500,900)` 六个点全部被拒，`hidden=false`）。
先按"等 150 ms 再读选中数"补过一版，能跑，但它终究是**代理指标**：任何一次没被清掉
的选中（比如刚用方向键选过图标）都会把空白处双击永久判成图标。所以正解是别再猜，直
接问 Explorer——`icon_index_at()` 用 `LVM_SUBITEMHITTEST` 拿"这个屏幕点压着第几号图
标"，`-1` 就是真空白；选中数只在该探针跑不起来时（比如拿不到 Explorer 的进程权限）才
退回，并且只有这一支付 150 ms 的等待。

**跨进程读图标这件事本身的四个坑**（`icon_index_at` / `--iconprobe` 这轮才真正跑
通）：
- `LVM_SUBITEMHITTEST` 的 `lParam` 是**指向 `LVHITTESTINFO` 的指针**，而指针必须指在
  **Explorer 的地址空间**里——本进程的地址发过去对面读不到。要 `OpenProcess` +
  `VirtualAllocEx` + `WriteProcessMemory` 把点写过去，再把结果读回来。
- **`OpenProcess` 需要的权限是 `VM_READ|VM_WRITE|VM_OPERATION`**，不是 `QUERY_INFORMATION`
  那几样。而 agent 这边 Git Bash 起的子进程跑在 **Low IL**（`elevated=false`），对
  Explorer 一律 `err 5`；NextDesktop 自己是 High，所以**探针必须提权跑**，否则症状是"每
  一个点都答不上来"，看起来像探针坏了。`probe_access_ladder()` 就是把 4 个权限位逐个
  试一遍打出来，一眼看出卡在哪个权限还是卡在 IL。
- `VirtualAllocEx` **别按点分配**：一屏幕 1590 个点alloc/free 来回几千次之后直接失
  败。改成**每个 Explorer pid 缓存一块 4 KiB** 的 scratch，点、结构体、结果都往固定
  偏移里塞（`REMOTE_TEXT/REMOTE_FIND/REMOTE_POINT`）。
- **Explorer 重排图标的那段时间不回消息**：桌面上新增/删除一个图标会让它重新铺 679 个
  图标，这期间 `SendMessageTimeoutW` 超时（`err 1460`），紧接着还可能一片 `err 6`。
  这些点是"shell 正忙"，不是"不知道是不是桌面"；所以只有**写/读失败**才丢弃缓存的
  scratch（那块内存或句柄本身可疑），**发送失败**绝不丢弃——否则一次重排就把后面每个
  点都拖成"双重失败"。脚本侧同样要"探到 inconclusive 很少为止"再采信。

日志现在一次双击一行、直接说结论（下面是真跑出来的，不是示意）：

```
desktop_shell: dblclick at (348,588) hidden=true  hit=None    probe=not-asked -> blank wallpaper | raw=0x65190c:'Progman' target=0x65190c:'Progman' "Program Manager"
desktop_shell: dblclick toggled desktop icons -> shown
desktop_shell: dblclick at (348,588) hidden=false hit=Some(-1) probe=ok        -> blank wallpaper | raw=0x360d12:'SysListView32' target=0x65190c:'Progman' "Program Manager"
desktop_shell: dblclick toggled desktop icons -> hidden
desktop_shell: dblclick at (247,600) hidden=false hit=Some(30) probe=ok        -> landed on an icon
desktop_shell: dblclick at (388,484) hidden=false hit=None    probe=not-asked -> landed on a box | raw=0x6304b8:'Chrome_RenderWidgetHostHWND' target=0x3510ea:'Tauri Window' "NextDesktop Wallpaper"
desktop_shell: dblclick at (300,684) hidden=false hit=None    probe=not-asked -> belongs to another window | raw=0x7a08c6:'DirectUIHWND' target=0x4e075e:'CabinetWClass' "zzzNextDesktopHitProof - 文件资源管理器"
desktop_shell: dblclick at (268,972) hidden=true  hit=None    probe=not-asked -> belongs to another window | raw=0x1cd0f8e:'WindowsForms10.Static.app…' target=0x6409c0:'WindowsForms10.Window.8.app…' "NextDesktopHitProofHolder"
```

`raw=` 是 `WindowFromPoint` 的原始回答（用来看它又被自家哪层骗了），`target=` 是走完
Z 序之后的真实归属，四种结论里只有 `blank wallpaper` 会动图标。倒数第二行正是**用户报的
那个泄漏**：`raw` 指着文件夹窗口的 `DirectUIHWND`（它和桌面图标列表同名同类），但 `target`
爬到顶层 owner 认出 `CabinetWClass` → 拒绝。最后一行是同一个判定的另一种形态——`target`
是测试脚本自己造的 WinForms 窗口，说明"别人家的窗口"这条路不依赖资源管理器。第三行则相反：
`target` 一路爬到自家壁纸窗口 `NextDesktop Wallpaper`，但因为该点落在盒子矩形里，被
`point_in_box` 判成盒子；这一条是**对的**，只是我的验证脚本原先不知道盒子在哪，把它当成了
"空白桌面"（见下面第 10 轮的坑）。

`hit=` 是图标探针给的答案：`Some(-1)` = 这里确实没图标，`Some(n)` = 压着第 n 号图标，
`None` = 探针没跑或跑不通。`probe=` 把"没跑"和"跑不通"分开：图标已经隐藏时**不需要**问
Explorer（`not-asked`），图标开着却没答上来才给失败原因（`failed:SendMessageTimeout` 这
样，取自 `probe_where_name`）——以前这里打的是 `probe=?`，读日志的人分不清"这次没问"和
"问了但废了"。

**验证矩阵**（第 10/11/12 轮全在同一个 build 上：`NextDesktop.exe` SHA256 前缀
`4C09C86AA87C`，2560×1440、`GetDoubleClickTime()=500`、图标列铺到 679 项，每一次点击
的 `SetCursorPos` 实测 `drift=0`）：

| 想要的行为 | 真跑出来的点 | App 自己那行日志 |
| --- | --- | --- |
| 空白处双击 → 显示 | `(292,876)`、`(252,876)` | `hidden=true … -> blank wallpaper` + `toggled -> shown` |
| 空白处双击 → 隐藏 | `(252,1068)`、`(364,972)` | `hit=Some(-1) probe=ok -> blank wallpaper` + `toggled -> hidden` |
| 落在图标上 → 不动 | `(348,788)`，`find:` 确认过是自家 `zzzNextDesktopHitProof` 的 item 663 | `hit=Some(663) probe=ok -> landed on an icon` |
| 落在别人窗口里 → 不动 | `(268,972)` 被自家 WinForms 测试窗盖住 | `target=…'WindowsForms10.Window.8…' "NextDesktopHitProofHolder" -> belongs to another window` |
| 落在整理盒子上 → 不动 | `(388,484)`、`(348,404)`（盒子矩形 `118,184→923,547`） | `-> landed on a box` |
| 同一个像素挪开窗口后 → 又能动 | `(268,972)` 窗口关掉再点 | `-> blank wallpaper` + `toggled -> shown` |

最后一行是**反向对照**：拒绝只有在"把窗口挪开、同一点立刻就能切换"时才算证明了归属判
定，否则可能只是那个点本来就不行。另外资源管理器文件夹窗口的文件区、任务栏
`Shell_TrayWnd` 在更早几轮同样全部拒绝，闲置 60 秒以后再双击仍然有日志——钩子没被解绑。

**验证脚本自己踩的坑**（这轮返工四次全是它）：
- 天气层建的时候传的是类名 `"STATIC"`，`GetClassNameW` 报回来的是 **`Static`**；按
  `STATIC` 找永远找不到，害得我判定"雨没开"。按标题 `NextDesktopWeather` 找才对。
- 图标隐藏时 `LVM_GETSELECTEDCOUNT` 拿到的是**隐藏前遗留的选中项**（非 0），探针里
  凡写"必须等于 0 才算空白点"就会拒绝屏幕上每一个点，看起来像"找不到空白桌面"。
- 从脚本里拉 NextDesktop 会挂：manifest 是 `highestAvailable`，未提权的调用方要等
  consent，而 `-WindowStyle Hidden` 的授权框很容易被错过。已经提权的调用方直接用
  `UseShellExecute=false`（=裸 `CreateProcess`）最稳。
- **计划任务拉起来的实例是半启动**：`schtasks /Create /RL HIGHEST` + `/Run` 确实不
  卡，dock 和天气层都在，但壁纸层、盒子层和 `WH_MOUSE_LL` 永远不来，日志停在
  `webview2 args: --disable-http-cache`。别用计划任务拉它；自启动走的是 HKCU Run
  键，不受影响。
- **隐藏脚本 + `Say` 未定义 = 零输出**：拼接脚本时 `sed` 切片少了 `function Say`，
  于是隐藏窗口里每一行上报都是"命令不认识"（非终止错误），脚本跑完了、桌面也重启好
  了，结果文件里只有第一行。以后拼脚本必须 `grep -c '^function '` 验一遍再上机。
  更稳的是用 AST 而不是 grep：`Parser::ParseFile` 收集所有 `FunctionDefinitionAst`
  的名字，再把脚本里每个 `CommandAst` 对着"本地函数 + cmdlet 白名单"核一遍——能查出
  名字拼错、别名遮蔽这类 grep 看不到的问题（`.workbuddy/psparse.ps1`）。
- **`mcp/agent` 侧的 bash 会把 PowerShell 变量吃掉**：`pwsh -Command "... $i++"`
  里的 `$i` 被 bash 展开成空字符串，PowerShell 收到裸 `++` 直接语法报错，等待脚本立
  刻退出——症状是"我起的 waiter 秒退"。给 `pwsh -Command` 传参一律用**单引号**包。
- **PowerShell 数组扁平化**（这轮返工的主因）：`$gaps += $pair` 会把 `$pair` 摊平成
  两个元素，于是 `$g[1]` 是 `$null`，`Dbl([int]$x,[int]$y)` 静默把 `y` 收成 0——日志
  里每一条都是 `dblclick at (x,0)`，看起来像"探针全在拒绝"。累加器要用 `+= ,@(...)`；
  哈希表**值**用 `@(a,b)` 才对（那条路径不摊平）。
- **`$null` 当字符串参数会被 marshal 成 `""`**：`FindWindowExW(0,0,'Progman',$null)`
  实际在找"标题为空"的 Progman。P/Invoke 签名里标题写成 `IntPtr` 就没这个歧义。
- **注入的点击会漂**：`SetCursorPos(252,588)` 之后 `GetCursorPos` 报 `(247,600)`，
  实测最大 ~12 px。所以"探针说这点是空白"不足够，脚本必须要求**这点周围一圈**（±12 和
  ±24 的 8 个邻居）全空白才拿它当双击靶子，并且每次点击都把 asked/actual 两个坐标打进
  报告。
- **"哪个图标是我新建的"不能用 blank→icon 差分找**：`LVM_SUBITEMHITTEST` 回的是
  item 的**序号**，而序号取决于排序；桌面 679 项里插进去一个会把后面全部挪位，差分只能
  说"这一片变了"。要认准自己的图标只能 `LVM_FINDITEMW`（`wParam=-1`，`LVFI_STRING`）
  拿 index + `LVM_GETITEMPOSITION` 拿位置，再用同一支探针反查"哪个像素命中的是这个
  index"。`--iconprobe find:<名字>` 就是为此加的。
- **`find:` 第一次跑出来是 `index=0 pos=0,0`**——三个常量全是我凭印象写的：
  `LVM_GETITEMPOSITION` 我写成 `WM_USER+0`（那其实是 `LVM_GETBKCOLOR`，它把**背景色
  0** 写进我准备的 POINT 里，于是"位置"就是 (0,0)）；`LVM_FINDITEMW` 写成 `WM_USER+19`
  （正确 `WM_USER+83`=4179）；`LVF_STRING` 写成 `0x0001`（`0x0001` 是 `LVFI_PARAM`，
  比的是 lParam，而我那边正好是 0）。改完对上一个真存在的桌面文件 `11.png` 当**对照
  品**：`index=12 pos=13,1080 clickable=13,1088` 才对。**教训**：原始 Win32 常量必须在
  本机的 `windows`/`winapi` crate 绑定里 grep（`~/.cargo/registry/src/*/windows-0.57.0/...`），
  并且要用一个已知答案的输入验证，不能只测"我要测的那个案例"——错的常量在正确答案上
  也可能看起来对。
- **桌面图标的列会跑到屏幕外面**：679 个图标按 95×107 铺，纵向填满 1440 px 只需要
  ~13 个，剩下的列一直排到 4800+ px。上一轮新建的 marker 就落在 `x=2563`（屏宽 2560）
  ——探针能回答这个点（hit-test 不裁剪屏幕），但脚本**点不到**。所以 `--iconprobe` 又加了
  `move:<名字>,<屏幕x>,<屏幕y>`：`LVM_SETITEMPOSITION`（4111，`lParam` 是 `MAKEPOINT`
  **值**不是指针，因此不需要远端内存）把自家图标搬到有空位的地方，再 `find:` 确认。
- **±24 px 的"空白环"在这种桌面上根本不存在**：图标 75×82 放在 95×107 的格子里，
  相邻图标之间的缝隙只有 ~20 px，所以"周围一圈都空白"的候选点为 0（上一轮就是这么
  FATAL 的）。改成实测**余量**：以候选点为中心做 8 px 步长的细网格，取"离最近的图标
  命中点最远"的那个点，扣掉网格本身的 8 px 采样误差。阈值最后落到 **≥4 px**——不是
  要求松了，而是这台桌面上余量的上限就只有 8 px，而 pwsh 7 的 `SetCursorPos` 连续三
  轮实测 `drift=0`；真正说了算的是 App 自己为这次点击打的那行日志，不是几何猜测。
- **探针只问 Explorer"这里有没有图标"，它不知道自家盒子的存在**：第 10 轮两个"空白
  点" `(388,484)`、`(348,404)` 被拒成 `landed on a box`，看着像误判，其实**是 App 对
  的**——`nextdesktop-boxes.json` 里"桌面"盒子占 `118,184 → 923,547`，而 679 个图标的列
  正好也在那一片。脚本必须自己读盒子矩形并把它们扣掉（CSS px 在这台 96 dpi 的机器上
  就等于屏幕 px，另外再留 40~60 px 余量）。顺带一条：marker 的**落点**也要扣掉盒子，
  否则"双击自己那个图标"测的其实是"双击盒子"。
- **marker 别做成文件夹**：双击桌面文件夹图标会让 Explorer 把新位置**并成用户已开窗口
  的一个 tab**（第 10 轮就是这么把 `T4` 搞丢的）。改成一个指向不存在路径的 `.lnk`：
  最坏只弹一个"Windows 正在查找…"对话框。但要注意这个对话框是 **Explorer 自己线程的
  模态框**，卡住之后 `LVM_SUBITEMHITTEST` 会全线超时，所以脚本要轮询把它关掉，不能只
  看一眼。
- **`DllImport` 光写 `W` 结尾的函数名不等于 Unicode 编组**：`[DllImport("user32",
  ExactSpelling=true)] extern IntPtr FindWindowW(IntPtr cls, string title)` 和
  `GetWindowTextW(IntPtr, StringBuilder, int)` 少了 `CharSet=CharSet.Unicode`，字符串就按
  **ANSI 单字节**送进 API，而 API 按 UTF-16 读回来——于是 `FindWindowW` 永远匹配不到（第
  12 轮 `holder window never appeared` 就是这个，窗口明明 `EnumWindows` 能数出来），
  `GetWindowTextW` 读回来的标题是 `:\隸wc筫_` 这种字节汤。**判别式**：同一份脚本里
  `GetClassNameW`（声明时写了 Unicode）一直正常、只有标题乱码，那就是自己的声明漏了
  `CharSet`，不是跨进程/跨 IL 的锅。控制台是 GBK，所以真 Unicode 标题打印出来也会花脸，
  两种"花脸"要分开看——把字符打回 UTF-16 hex 一眼就能分辨。


## 2026-11-02 · 混音器"没有应用在使用声音"：三个 COM IID 是我记出来的，不是查出来的

用户两张截图两条抱怨：混音器只有主音量，下面写着"当前没有应用在使用声音"；面板本身"太丑"。

**空列表的根因是 IID 和 vtable 槽位写错**。`IAudioSessionManager2` 我写成
`{77AA99A0-1BD6-48F8-853B-4445E5E55288}`（正确尾段是 `-8BC7-2C654C9A9B6F`），
`IAudioSessionControl2`、`ISimpleAudioVolume` 的 d4 也一样是"看着眼熟"填的，
`GetSessionEnumerator` 的槽位记成了 6（正确是 5）。错的后果**不是崩溃也不是报错，
是静默空列表**：`Activate` 返回失败 → manager 是 null → 后面一行都走不到，UI 只能显示
"没有应用"。而主音量走的是另一条路（endpoint 自己的 `ISimpleAudioVolume`），一直是好的 ——
它恰好把问题盖住了，看起来像"功能正常，只是这台机没应用在出声"。
- 权威来源就在本机：`windows` crate 0.57/0.61 生成的 vtable 就是逐字节的槽位表，
  再对 MSDN 的方法表；raw FFI 的 IID 不能凭记忆。
- 一个容易记错的地方：**`IAudioSessionControl` 没有 `GetType`**（很多人以为有）。
  以为有它，就会把下面所有槽位整体错位一格，读出来的名字全是别的方法的返回值。
- 现在 `collect_raw()` 收尾打一行 `audio: enum=true count=3 rows=3`，空列表能一眼看出
  断在哪一步；另外加了 `examples/mixer_dump.rs`（`--play` 自己发一个 6 秒正弦，
  `--master=N` 绝对设主音量），不开 UI 也能证明枚举是对的。
- 系统声音那行的 `GetDisplayName` 返回的是资源引用 `@%SystemRoot%\System32\AudioSrv.Dll,-202`
  而不是文案，以 `@` 开头就当没有名字，直接给"系统声音"。

**"太丑"是 460px 的固定玻璃**。一个预热窗口服务所有 dock 面板，尺寸写死 380×460，
两行音量的面板就是一大片空。改成面板自报内容高度：行数变化时 `invoke("flyout_fit", {height})`，
Rust 用 `SetWindowPos` **保持底边不动**改高度（面板锚在点开的键正上方，动底边就等于飘走），
然后**必须重新 `apply_round_region`** —— 圆角裁剪区是按旧 client rect 建的，不重切的话
窗口变矮了、四个角还留着旧高度的弧。实测：混音器 380×253（三行）/221（两行），
托盘 380×257，网络保持 380×460（列表长，高度是在干活的）。

**面板开着时 dock 的悬浮提示压在面板角上**（截图里"音量 10%"那块）。tip 的 dwell 规则是
"同一个 slot 只触发一次"，所以只要在算 `tip_want` 时加一个 `!platform::flyout_showing()`：
面板开着 → `tip_want` 变 None → 走已有的 `tip_hide()` 分支；面板关掉 → slot 从 None 变回 Some
→ 自己重新计时。不用新增状态位，也不会把提示永久弄没。三态验证：悬停 `True` / 面板开着 `False` /
关闭后 `True`。

**验证脚本自己踩的坑**（这轮返工三次都是它）：
- PowerShell 函数会把 Win32 的 `bool` 返回值漏进输出流：`SetCursorPos` 的 22 次调用变成
  21 个"点击 (0,0)"，看上去像"音量键点不开面板"。所有 Win32 调用都要 `[void](...)`。
- dock 鼠标一离开就滑到屏幕外，记住的 y 下一次点下去打在壁纸上**且不报错**。每次注入点击前
  都要重新唤醒 dock、重新取 rect。
- dock 的 tip 是 GDI 画的，UIA 只暴露窗口标题 `NextDesktop Dock Label`，读不到文案。键的身份
  只能靠几何（音量键 = dock 右边缘 − 116）+ Rust 日志 `flyout: show {kind} @({ax},{ay})`。
- 刚链接出来的未签名 exe 往共享 temp 目录写文件会被拒（os error 5），项目目录有 Defender
  白名单 —— 诊断产物写到 `.workbuddy/`。
- 收尾恢复用户音频**不能依赖 UI**（面板可能已经关不掉）：用 `mixer_dump --master=N` 绝对设置，
  再 `vol_check` 复核一遍。这轮实测退出时 `Some((10, false))`，和测试前一致。


## 2026-10-24 · 启动台圆角、玻璃统一、盒子分类型、任务栏与桌面图标

一轮用户反馈打包处理,核心是三件事:**启动台的圆角一直是错的、三个界面的玻璃各画一套、
好几处行为和系统状态打架**。

**启动台圆角**。截图左上角那块"黑方块缺口"不是 CSS 没写圆角,是**窗体和面板两层都不圆**:
窗口是 opaque + 靠 DWM 圆角,但 `decorations(false)` 把 frame 去掉了,而 DWM 只给带 frame 的
窗口做圆角,于是四个角是窗体的深色底;`.lp-panel` 又写着 `border-radius: 0` 指望 DWM,
两处都指望对方,结果谁也没圆。改成和 panel 窗口同一套:窗口 per-pixel 透明、CSS 自己画圆角
(`--glass-radius`),`make_webview_transparent` 保证 WebView2 表面不漏黑。
`.lp-backdrop`(模糊壁纸)原来是 panel 的**兄弟节点**,`inset:-14%` 直接铺到窗口四角,
这也是缺口的一部分 —— 挪进 panel 里,由同一个圆角裁掉。

**玻璃统一**。三处各写一套:启动台 rgba(58,62,70)/…,盒子 rgba(16,24,38)/…(偏蓝),
dock 是软件光栅(26..40 + 蓝 22)。在 `glass.css` 立了 token(`--glass-radius/-tint/--glass-border/
--glass-sheen/--glass-shadow/--glass-blur`),启动台、盒子、下拉菜单全部引用;盒子边框从 0.20 收到
0.14(和启动台一致)。启动台改成标准三层:模糊壁纸 → 染色+高光 → 内容,`::after` 承担染色和
inset 高光。**dock 例外**:它是纯软件光栅、没有 backdrop-filter,要真正一致得先做"抓背景条
再模糊",这轮没动,单独列进待办。

**盒子按类型子分类**。盒子增加了 `filter` 字段(`image/video/audio/doc/archive/exe/folder`),
右键"按文件类型拆分子盒子"会按当前文件夹里实际存在的类型生成若干子盒子,各自只看自己那一族;
文件不动,只是同一文件夹的不同视图。`filter` 进了 Rust 的 `DesktopBoxDto`,否则拖拽/改名/换主题
的 JSON 往返会把它丢掉。过滤放在前端 `boxes-layer` 的 `folder_list` 之后,切筛选不用往返。

**启动台合并桌面盒子**。新增 `launchpad_import_desktop_boxes`:把每个带 folder 的桌面盒子
导成一个启动台盒子(按 folder 去重,tabs 一并带过来)。单向导入,两边之后各自独立。
入口在"添加"菜单里。

**原生任务栏自己消失又出现**。根因在 `dock_set_enabled`:`want = autohide_taskbar || enabled`
—— 只要开 dock 就**改写系统任务栏的自动隐藏**,哪怕用户没勾。这是系统级状态,Windows 之后
（全屏切换、explorer 重启）又会自己恢复,于是"消失 → 点个软件又回来"。现在只有勾选框能碰它,
`dock_set_settings` 里同样的 `|| dock_on` 也去掉了(存个图标大小不该重新隐藏任务栏)。

**桌面图标偶发重现**。Explorer 在 shell 重启/分辨率变化时会重建 `SHELLDLL_DefView`,新窗口
默认可见,图标就回来了。`desktop_shell` 的 worker 现在每 2s 用一个 `IsWindowVisible` 校对:
`ICONS_HIDDEN` 为真但图层又可见时立刻重新隐藏,并记日志。

**动画**。加了 macOS 那套曲线(`--ease-mac` 0.32/0.72/0/1 用于位移,`--ease-mac-out` 用于到达,
`--ease-mac-spring` 用于按压),启动台每次打开会重放一个 320ms 的入场:面板 18px 上浮 + 0.982
缩放,盒子和图标按 nth-child 逐级 18ms 递延。窗口是预热的,只在 show 时重挂 `lp-in` class
（强制 reflow 重启动画),否则这个动画一辈子只在预热那一次播。

## 2026-10-24 · 时钟跟音量隔了 80px:系统区宽度不该是常量

用户截图问"时间和音量中间为啥相隔那么远"。量一下才发现不是间距没调,是**右边那块区域
被写死成了 118 设计 px**:`SYS_W` 当初按"电池 + 日期 + 秒针 + 天气"最宽的情形留的,
理由是"插电源不该让 dock 变宽"。但这台机没有电池(桌面机)、没开秒、没开天气,
真实内容只有 70 多 px —— 多出来的 40 多 px 就变成了音量键和时间之间的一段空白,
再加上文字是**右对齐**,更窄的时间行左边缘又往里缩了 30px,实际距离 80px 开外。

- **宽度改成实测**:新 `sys_col_w()` 用 `text_mask` 量三条样例串的最大值
  (`00:00` / `00:00:00`、`00月00日` + gap + `周三`),加两侧 inset,有电池时再加
  `BATT_W + BATT_GAP`。样例取全数字和最长星期,所以真实读数永远不会比预留宽。
  `compute_width` 不再拼常量,改成接收算好的 `sys_block`;`SharedDock.sys_w` 存下来给
  `sys_span` / `media_span` / 命中测试共用,布局只在 apply_layout 里做一次。
- **文字改左对齐**:Win11 的时钟两行共用左边缘。右对齐时窄的时间行被推向右侧,
  左边就空出一条 —— 空间不是消失了,是挪到了错的一侧。左对齐后时间紧贴托盘,
  参差落在整条的右端(也就是原本的右内边距位置)。
- 结果:音量键 → 时间 80px 缩到 18px(= `SEP_W 12` + `SYS_INSET 6`),整条 dock 收窄 32px。
- `--selftest` 加了一行 `clock column: Npx reserved, widest line Npx, tray->text gap Npx`,
  字体度量一变就能在日志里看见,不用等截图。
- `tools_tray_preview.py` 改成同时渲染新旧两种布局,校样图上下对照。

## 2026-10-24 · 托盘照 Win11 重画一遍:格子不够宽,图标才会挤成一坨

上一版的托盘是"自己发明"的比例:四个键塞在 96 设计 px 里,每键 24px,而扇形外径画到了 12px
半径 —— 一个键的宽度正好等于图标宽度,图标左右都顶到格子边上,视觉上就等于没有间距;
输入法又是一个 13px 的裸字,和图标不是一个量纲的东西,看过去像夹在图标中间的一个字。
截图里那块"挤、乱、不像系统"的来源就是这两件事,不是配色。

于是按 Windows 11 任务栏托盘的规格重排:

- **格子**:一键 32 设计 px(条高 64、应用图标 48,和 Win11 的 32 键 / 16 字形是同比例放大),
  字形统一压在 20px 见方的光箱里。扇形的三段环半径从 2/6/10 收到 2/4 · 5/7 · 8/10,
  圆点顶点从 +6 提到 +5,整个 WiFi 字形 20px 宽、15px 高 —— 不再顶到格子边。
  地球收到 8px 半径,喇叭锥形与两道波纹整体 19px 宽。
  波纹起点从 `cx-2` 挪到 `cx-1`、半径改 4/7/10、张角 ±1.1:原来第一道弧贴着锥形,
  两条弧糊成了 `|)`,现在是两个清楚的 `))`。
- **顺序**改成 Win11 的 `^ | 中 | 网络 | 音量`(输入法在箭头右边、网络左边)。
  命中测试、hover 提示、右键菜单、滚轮改音量的索引全部跟着这四格走,只改这一处。
- **输入法做成小徽标**:22×17 的圆角描边方框,里面 11px 的字。裸字看着像浮在图标中间,
  有了框就是一个有尺寸的键 —— 和旁边三个字形等重。
- **整条单色**:扇形原来带蓝调(150,206,255),喇叭波纹也是蓝的,和白色箭头/徽标并列时
  像出现了第二种强调色。现在统一 `(232,240,252)`,断开/无音频端点才降灰。
- **静音不再用斜杠**:喇叭的锥形本来就在往右张开,斜杠方向和它同一条对角线,两笔一叠就成了
  一个箭头。改成在波纹位置画一个 `×`(两条 1.5px 交叉线),20px 下也读得出"没输出"。
- **悬停板改成方形**:原来按整条高做(26×42),Win11 亮的是方形键,现在是 26×26 居中;
  时钟区也补了同一块悬停板 —— 否则那块静态文字看着像贴在条上、没有交互感。
- **溢出面板对着箭头开**:`open_tray_overflow` 原来把面板居中在整个 dock 上,条一宽面板就
  飘到离箭头很远的地方,像一块无关的浮窗。现在算箭头键中心(`tray_span` + 半个键宽)当锚点,
  面板底边离条 8px,再夹进工作区。

离线校样脚本 `tools_tray_preview.py` 跟着同一套坐标改了,顺带在最左边画一个 48px 应用图标
占位,这样"应用行 → 托盘"的分组过渡能一起看。

## 2026-10-24 · Dock 托盘加音量键、时钟分色,顺手把「每帧画一遍」改成「变了才画」

托盘块原来只有三个键:溢出箭头、三格信号柱、输入法徽标。三个键都是"摆设"——信号柱只会亮/灭,
点了开网络面板;输入法只有字。这次扩成四键,并且把每键都做成有状态的：

- **网络**：从 `InternetGetConnectedState` 一个布尔值,升级到 `NetKind{Offline,Wifi,Wired}`。
  Wi-Fi 走 `wlanapi` 的 `WlanEnumInterfaces`,遍历接口看 `state == connected || ad_hoc`;
  没有关联的 WLAN 才退回 wininet 的连通标志判有线。图标按类型分三种:三段扇形(无线)、
  地球(有线)、灰地球(断开)。断开原本画的是"扇形 + 红斜杠",和右边音量键的静音斜杠并排时
  两条斜杠连成一根长笔画,整块看着像坏了 —— 于是断开只换颜色,全条最多留一个斜杠。
  扇形的纵向留白最容易画歪,所以圆心压在格子底部,三段环半径 2/6/10 设计 px,底部补一个圆点当顶点。
- **音量**(新键)：`IAudioEndpointVolume` 的 `GetMasterVolumeLevelScalar` + `GetMute`,
  点一下切静音,格子里那颗喇叭的波纹条数跟着百分比走(0 / ≤33 / ≤66 / 其余)。
  静音斜杠用中性灰而不是红色 —— 静音是正常状态,红杠像在报警。
  这一路是手写 COM vtable 派发 —— 本仓库不带 `windows` crate,只能用固定槽位调用
  (枚举器 4 = GetDefaultAudioEndpoint,设备 3 = Activate,音量 7/9/14/15)。
  槽位号写错不会有编译错误,只会在运行期读到垃圾值,所以 `--selftest` 里加了一行
  `tray probe: volume=… network=…`,真机跑一次就知道槽位对不对。
- **提示**：托盘四键和时钟都有 hover 提示(300ms 停留),托盘键显示"音量 42%""无线网络 已连接",
  时钟显示带年份与完整星期的日期 —— 两行胶囊放不下,提示里补全。tip 窗口是全局共用的一个,
  所以托盘逻辑在 pin 标签抢走它时要把自己的 `tip_slot` 清掉,否则下一帧"指针离开我的槽位"
  会把别人的提示一起拆了。

时钟那块只改了两处观感:时间 15px → 16px,日期行**拆成两个 mask** —— 日期数字用浅灰、
星期用强调蓝,一个色块的日期看着像占位符。日期宽度没变(原来中间那个空格换成了 4px 间距),
带电池的机器 `SYS_W` 仍放得下。

这些图标的几何没法靠"读代码"确认,而启动 NextDesktop 会隐藏系统任务栏、重挂壁纸,不该拿用户的
桌面当测试画布。所以补了 `tools_tray_preview.py`:按 `paint_tray_area`/`paint_sys_area` 的
同一套坐标(2x 超采样 + 盒式降采样)离线画一张托盘/时钟预览,调形状时看它就行。

**性能**这一半的根子是同一个观察:这条 dock 每帧都在软件光栅化一张 2x 画布,
空闲时也按 250ms 节拍重画一遍,而绝大多数帧的内容和上一帧**逐像素相同**。四处改动:

1. **变了才画**。`visual_stamp` 把 paint 会读到的所有动态量(悬停 x、swell 的量化值、slide、
   前景 hwnd、运行列表长度、图标数、托盘/时钟/媒体的 rev 计数、电池、遮挡态、有无 flash)
   哈希成一个 u64;指纹没变且没有动画在跑,就整帧跳过。mask 缓冲不能用指针当身份
   (Vec 释放后 malloc 会复用同一地址),所以 refresh 时递增 `clock_rev`/`tray_rev` 代替。
   另加每 30 秒一次的强制重画兜底,免得驱动重置后留下一张空白条。
2. **capsule 逐行算跨度**。原来对 2x 画布每个像素跑一次 `in_round_rect`(含 sqrt),
   1920 宽的条一次 40 万次;而每行填充色只跟 y 有关,于是按行算左右两个圆角内缩量、
   中间直接连续填。视觉不变,悬停帧的成本掉一个量级。
3. **mask 与探测都上缓存**。时钟/日期/天气的 mask 按源字符串做 key,分钟没跳就不重建 ——
   老版本每秒重建 3 个 TextOut DIB。网络探测 5s、音量 2s(键盘/混音器改音量不发事件)、
   输入法标签 1s;原来 wininet 每秒一次、音量根本没有。
4. **work area 不再每帧查**。`dock_rect` 被自动收起的 tick 每帧调用,连带
   `MonitorFromWindow` + `GetMonitorInfoW` 每帧两次。改成把工作区与显示器底边缓存进
   SharedDock,只在启动、配置重载、DISPLAYCHANGE/DPICHANGED 时刷新。顺带把空闲 sleep
   从"永远 50ms 一醒"改成只有自动收起开着时才 50ms,否则 250ms。

还有一个**卡死隐患**顺手修掉了：输入法徽标原来用 `SendMessageW` 问 IME 窗口开没开,
这是跨进程同步调用,前台某个卡住的程序(安装器、全屏游戏)会把 dock 线程一起挂在那里 ——
整条 dock 都不动了。换成 `SendMessageTimeoutW` + `SMTO_ABORTIFHUNG`,40ms 拿不到就按语言默认值画。

## 2026-10-12 · 拖动 dock 又卡又抖:窗口跟着动,参考系就不能再是窗口

现象是整条 dock 拖起来卡顿且持续水平抖动。根因不在性能,在参考系选错了。`WM_MOUSEMOVE` 里算新位置
用的是窗口相对坐标 `x`(消息自带的 client 坐标),再 `start_win_x + (x - start_mouse_x)` 得目标。可
这个 `x` 是相对**正在移动的窗口**量的:窗口每挪一次,同一个光标位置的 `x` 就跟着跳一档,于是光标增量
里混进了窗口自己的位移——正反馈,拖一条抖一条。而每帧又把 `start_win_x` 重新基准成 `nx - (x -
start_mouse_x)`,把这个抖动又锁进状态里,配合 12ms 节流,看起来就是"跟手但一直在颤"。

修法是让两个轴都只信屏幕坐标:`begin_dock_move` 起手时用 `GetCursorPos` 抓屏幕光标点当基准,移动时
`nx = start_win_x + (my.x - start_mouse_x)`、`ny` 同式,`my` 每帧从 `GetCursorPos` 取。基准一旦定死,
窗口怎么动都不反馈进增量,抖动消失;删掉那两行 `start_win_x/start_win_y` 重基准也是同一道理——它们本
就是正反馈的载体。窗口相对的 `x` 仍留给"把图钉从条里拽出来=移动 dock、横向=重排"那条分支,那里量的
就是 strip 内的相对位移,不该改。节流保留:抖没了,12ms 只是省 SetWindowPos 调用,不再是抖源。

## 2026-10-12 · 整理盒子长文件名截断:flex/grid 的 min-width 默认值把格子撑爆

盒子(尤其图标网格)里一遇到长文件名就排版崩:名字要么整条溢出压到隔壁列,要么把列宽顶宽、打乱
`auto-fill` 布局。省略号样式其实早写了(`overflow:hidden; text-overflow:ellipsis; white-space:nowrap`),
不生效是因为省略号只在"盒子宽度受限"时才画——而这里宽度根本没被限住:

- 图标模式:名字是 `<span>`(inline),inline 元素不吃 `text-overflow`;而且网格单元作为 grid item,
  `min-width` 默认是 `auto`,对 `nowrap` 文本就等于整串宽度,于是 72px 的轨道被硬撑开、和邻居重叠。
  改成名字 `display:block; width:100%` 去填满并裁剪那一格,同时给单元加 `min-width:0` 让固定轨道赢。
- 列表模式:名字是 flex 行里的 `flex:1` 子项,而 flex item 的 `min-width` 同样默认 `auto`,不写 `0`
  就不肯收缩到内容以下,长名会把右侧的大小/类型列顶出边界。给它补 `min-width:0`。

两个模式共用 `renderName`,用参数区分:列表 `inline-block + flex:1 + minWidth:0`,图标
`block + width:100%`。截断后完整名仍可 hover(整行/整格有 `title={it.path}`),不丢信息。



用户真机截图两问:"启动后残留了一个设置框" 和 "天气特效和屏幕宽度不符合"。

**画布宽度**:`startFxLoop` 用 `canvas.clientWidth > 10` 把画布分成"小预览"和"全屏"两条尺寸
路径。但壁纸 FX 画布是 `width:100%/height:100%` 的全屏画布,挂载那一刻 client 尺寸就非零,于是
被误判成预览——只按创建时的视口定了一次后备缓冲,而且**不注册 resize 监听**。壁纸窗是先以
1280×720 建出来、随后被 `place_wallpaper_bottom` 放大到整个虚拟桌面(这台是 2560×1440)的,缓冲
停在旧宽度、每帧又拿新的 `clientWidth` 去画,位图被拉伸,特效就跟屏幕宽度对不上。改成统一按画布
自身 client 尺寸定大小:预览画布和全屏画布走同一条,谁也不再被猜错。

但"加一个 `window.addEventListener('resize')`"这一版还是不对——用户真机二次反馈"还是不对",截图
里云还是糊在半屏。原因是壁纸窗是被原生 `SetWindowPos` 直接放大的,这条路径**不保证**把 DOM `resize`
事件派发进 WebView,监听器根本没被触发,缓冲依旧停在创建时的 1280×720。真正管用的是对画布元素本身
挂 `ResizeObserver`:窗被放大时画布的盒尺寸一定重排,observer 就会回调;设置预览那个小画布也顺带覆
盖。`resize` 监听仍保留,但只负责 DPI-only 变化(切显示器缩放、clientWidth 不动但 devicePixelRatio
变)这种 observer 看不见的情形。教训:跨原生/WebView 边界时,"我改了窗口尺寸,网页里肯定收到 resize"
是想当然,量不出来就别赌——直接观察真正会变的几何量(画布盒)比观察"应该发生的事件"可靠。

**残留设置框**:这个不是渲染问题,是单实例逻辑。设置窗早已改成按需创建(开机不建),但二次启动
分支里,`FindWindowW("NextDesktop")` 找不到可见窗口时会 `signal_open_settings()` 让已在跑的实例去
**创建**设置窗——本意是"让双击别像没反应",实际变成"双击启动就冒出一个我没要的设置框"。更坑的是
拿新构建覆盖旧实例时:新进程被判成第二实例直接 `return` 退出,还顺手弹了旧实例的设置窗,看着像
新构建跑起来了,其实新构建根本没启动。改成第二实例只在有可见窗口时把它唤到前台,否则安静退出;
随之失效的 `signal_open_settings` / `start_open_settings_listener` 一并删掉。要测新构建,先从托盘
退出旧实例——这是后台桌面工具的常态,不该靠弹设置窗来提示"已经在跑了"。

## 2026-10-12 · 退出后桌面恢复不回:三个叠在一起的坑

现象是退出 NextDesktop 后壁纸没换回去。真正的原因不是一个,是三个叠在一起,任修一个都还会坏:

1. **异步 SPI 撞上进程退出**。`set_system_wallpaper` 把 `SystemParametersInfoW` 丢给一个后台
   SPI 线程(容量 4 的 sync_channel,`try_send` 还不看结果)。壁纸切换路径要它异步是为了不卡首帧,
   但还原只在 `RunEvent::Exit` 跑一次,那里 closure 一返回进程就几乎立刻死了——最后一次换壁纸
   根本没发出去就被杀掉。所以还原专用 `set_system_wallpaper_blocking`,同步等 SPI 落定。
2. **`original_wallpaper` 从来没抓到过**。读真实的 `nextdesktop-config.json` 发现这个字段是空的。
   抓原壁纸发生在 `ensure_default_wallpaper` 里,只在为空时抓一次;要是那一次没抓到(时序、或
   注册表当时就是空),之后永远没有原图可还原。没有原图时,现在回落到 `windows_default_wallpaper()`
   (按 `%SystemRoot%\Web\Wallpaper\…\img0.jpg` 探测),而不是干脆不恢复。
3. **自我污染**。注册表里当时存的是一张 NextDesktop 自家目录的图,于是"抓原壁纸"把自家壁纸当成了
   原图写进配置,下次还原又换回自家图,桌面永远出不去。`ensure_default_wallpaper` 现在用
   `is_our_wallpaper` 比对目录前缀,自家图一律不记为原图。

维持既有决定:还原仍然是退出/脏退出时自动跑,不加任何手动入口(只读探针除外)。日志会打
`restore: wallpaper reset to … (captured original / Windows default)`,真机验证就认这行。

## 2026-10-12 · 双击桌面空白处隐藏/显示图标:钩子根本不上报双击

这功能之前"存在但完全不动",不是缺实现,是死代码。`WH_MOUSE_LL` 低层鼠标钩子只会上报
`WM_MOUSEMOVE` 和按下/抬起,双击的第二次按下是系统在钩子**之后**才合并成 `WM_LBUTTONDBLCLK`
的,所以那个 `wparam == WM_LBUTTONDBLCLK` 分支永远进不去(右键能用,是因为 `WM_RBUTTONUP` 本身就是
LL 事件)。

改成在钩子里从连续两次 `WM_LBUTTONDOWN` 自己合成双击:按 `GetDoubleClickTime()` 的时间窗 + 8px
位置容差判定。钩子照旧只干最便宜的事——原子 swap 比较时间戳和打包成一个 u64 的坐标,加一次
`WindowFromPoint` + `is_desktop_hwnd`,不锁、不 spawn、不解码。双击间隔在安装时用
`GetDoubleClickTime` 缓存进 `DBLCLICK_MS`,不在每次点击现调;取到 0 兜底 500ms(否则 0 容差会把
单击当双击)。

判"点的是图标还是空白"放在 worker 上做,不能进钩子:用 `LVM_GETSELECTEDCOUNT`(LVM_FIRST+14)
`SendMessage` 问 Explorer 的 `SysListView32` 当前选中数。它只传整数不跨进程传指针结构(这正是
`LVM_HITTEST` 跨进程会静默失败的原因),所以安全。选中数 > 0 说明双击落在图标上,交回 Explorer,
不改图标状态;图标已隐藏时列表窗本就不可见,任何桌面双击都表示"要显示回来",此时跳过选中判定。
探针拿不到列表窗时保守返回"有选中",宁可不隐藏,也不误把用户正要双击的图标藏掉。

## 2026-10-12 · 天气特效改二次元：先否掉"下素材"这条路的隐藏账单

用户原话"天气效果做的好烂,能不能像二次元那种风格,素材你去找点免费的"。前半是明确的美术
方向,后半我特意没照着做——先记为什么。

现成的"免费素材"要么是可下载的 sprite 包(OpenGameArt / Kenney / itch.io),要么是靠生成
的 PNG。这条路有三笔看不见的账:1) 打包要进 tauri 的 resources 或 frontendDist,加载要接
`convertFileSrc` 并把 CSP `img-src` 放开到 asset 协议——这一整套我们为了壁纸已经踩过一次;
2) "免费"不等于"可再分发",CC0 才干净,CC-BY 还得随包署名,混着下很容易带进一个说不清
来源的文件;3) 位图 sprite 每帧要解码/缩放,而我刚在 dock 那边把"逐图标重解码"当成性能问题
修掉,不该在天气层(每帧跑)重新引入同一类开销。

所以我先用**纯程序化**把二次元的美术语言直接画进 Canvas2D:这些是二次元的标志性画法,不需要
外部图也能成立——樱花瓣(两条 bezier 渐变 + 尖部高光,替代原来泛黄的椭圆叶)、有高光头的水滴
(线性渐变淡尾 + 白点,替代细线)、星芒雪(亮核 + 四向柔光,近处再长六条臂)、kirakira 四角星
替代原来像激光点的萤火虫圆点、赛璐璐云(冷色阴影层 + 上移的亮层拉出平涂两色边,替代一团灰),
雷光从临床蓝改成偏暖的淡紫。物理(重力/风/脉动/遮挡物挖空/溅水)一行没动,只换了画法。原生
GDI 雨层是系统壁纸模式下的唯一画手,也同步改成柔蓝渐变水滴 + 带光晕的雪,免得更 webview 层
打架。

这套改完:`tsc --noEmit` 干净、`check.cmd` All checks passed、`cargo check --all-targets` 0 warning、
31 个单测全过,零新增依赖、零授权负担、零每帧解码。如果真机看过之后仍想要**手绘**的立绘级
素材(比如一整张和风云/花瓣 sprite 表),那是第二步:挑一个纯 CC0 包、把授权原件连文件一起进
仓库、再走一遍 asset 协议加载——那时会先要确认,因为它动 CSP 和打包。

## 2026-10-12 · dock 该在什么时候消失：遮挡判定只查前台窗口

用户提的是「全屏应用时、或有窗口遮挡时应该自动隐藏,或者不要在最上层」。两条路里我选了
前者:常驻最上层是 dock 的立身之本(Finder / Windows 任务栏都这样),把它降到普通 Z 序等于
让用户每次点窗口就得先找回它。真正该改的是"被别人占了地方还赖着"。

判定的关键约束是不能再引入一次 `EnumWindows`——上一条刚把 dock 的枚举风暴按下去,自动收起
是个每帧都要跑的状态机,要是每次唤醒都全量扫顶层窗口,等于把刚省下的钱加倍花回去。所以只查
**前台那一个窗口**:GetForegroundWindow → 跳过自己进程、shell 窗口、最小化窗口 →
GetWindowRect 看它是否压到 dock 所在的那条带。全屏游戏、最大化窗口都会命中;一个只盖住桌面
上半部分的小窗不会,那是合理的——它没占 dock 的位置,dock 也没理由躲。

"压到那条带"用 capsule 的 grace 边距判定:窗口底边要够到屏幕下沿往上 `CAP_MARGIN+GRACE` 之
内才算数,否则一个悬在半空的窗口边缘擦到透明空气就触发收起,太敏感。收起是把 strip 沿 Y 滑到
屏幕下沿外(tuck_offset 保证至少滑出一个自身高度,margin 情形下贴住 display bottom,绝不会出现
滑一半露个头);鼠标探到边缘 `AUTOHIDE_EDGE_PX` 内就 hold 住不收回,离开超过
`AUTOHIDE_LEAVE_MS` 才再滑进去——没有这个宽限,光标划过底部会来回抽搐。

动画必须并进 `busy` 谓词,否则滑到一半就降到 250ms 空闲帧率,看着像卡帧。空闲 sleep 也从 250ms
封到 `AUTOHIDE_POLL_MS`(50ms):边缘检测和前台切换要在下一帧被看见,不能等满四分之一个钟点。
`slide != slide_applied` 决定是否需要 SetWindowPos:`UpdateLayeredWindow` 的 ptDst 传 null 时位置
由 SetWindowPos 定,纯移动不必重画那 16KB 位图。

默认开着(`auto_hide: true`),`DockSettings` 的 container-level default 让老配置直接获得这个能力。
面板保存走 `dock_set_settings`,那里显式带上 `current.auto_hide` 才不会被整份覆盖冲掉;右键菜单
和设置页共用一个专门的 `dock_set_auto_hide` 命令,是这条开关的唯一真源。

验证:`cargo check --all-targets` 0 warning,31 个单测全过(新增 tuck_offset / band_in_use 两条几何
判定),`tsc --noEmit` 干净,`scripts/check.cmd` All checks passed。真机手感(尤其多屏 + 全屏切换)
待确认。

## 2026-10-12 · dock 的 EnumWindows 风暴：正主不是钩子范围，是每次枚举里的重复劳动

挂在 #34 的那条：WinEvent 钩子第一段范围是 `EVENT_OBJECT_CREATE..EVENT_OBJECT_REORDER`
（0x8000..0x8004），也就是 CREATE、DESTROY、**SHOW、HIDE**、REORDER 全都收。桌面看着没人
动，其实任何顶层窗口的显示/隐藏/换序都会点亮 `RUNNING_DIRTY`，dock 线程下一帧就来一次
`EnumWindows` 全量。日志里实测到的节奏就是 `00:12:04.169 / .329 / .451` 这种 0.1~0.3s 一
组。

基线（`0:11:33` 起的那版，n=10 个窗口，60 组）：**单次枚举 min 11 / p50 14 / p90 17 ms**；
桌面彻底安静时退到 4 s 一次（那是设计里的安全网）。

然后我把"砍窄钩子范围"这条路否了：SHOW/HIDE 去掉以后，最小化到托盘的程序从托盘恢复时
dock 要等最多 4 s 才补上图标 —— 用可见的正确性去换几毫秒，不划算。何况真正的钱不在这里：

1. `running_apps()` 的 `enum_run` 对**每一个**可见窗口调一次 `dock::load()`，只为查
   `blocked` 列表 —— 那是打开文件 + 解析整份 dock 配置 JSON，10 个窗口就是 10 次。
2. `load_running_native()` 对每个 app 都读一次图标 PNG、`image::load_from_memory` 解码、
   Lanczos3 缩到 64、再逐像素翻成 BGRA。10 个 app 每 0.25 s 一轮，而这批 PNG 只有 exe
   自己变了才会变。

改法两条都不动行为：`blocked` 提到枚举外只读一次（进 `Ctx`）；解码结果按图标路径做进程
内 memo（`RUN_ICON_CACHE`），命中就克隆那 16 KB —— 克隆和再解一次不是一笔账。

改完实测（同一台机器、同一份日志，切在 `00:17:52` 重启那一下）：

| | 单次枚举 | 按窗口摊 |
| --- | --- | --- |
| 改前（n=10，60 组） | min 11 / p50 14 / p90 17 / avg 14.6 ms | 1.46 ms/窗口 |
| 改后（n=9，153 组） | min 3 / p50 4 / p90 5 / avg 5.01 ms | 0.56 ms/窗口 |

也就是单次约 3 倍、按窗口摊约 2.6 倍的改善；桌面这段时间的触发节奏是 **1.71 次枚举/秒**
（153 组 / 89 s），换算成 CPU：改前 2.5% 单核 → 改后 0.86%。两头窗口数不一样（我关了
一个程序），所以同时给了按窗口摊的一列。

改后仍 >20 ms 的只有 6 组，全在 `00:17:53~00:17:55` 开机那三秒（1048 / 410 / 106 ms ——
和 WebView2 首帧、壁纸引擎加载抢同一段 CPU），外加 `00:18:26` 那次 118 ms 是我自己在
tail 那份 1 MB 日志。1.71 次/秒这个节奏本身没动，那是钩子范围的固有代价，砍窄它要付
托盘恢复的可见延迟，不划得来。

验证：`cargo check --all-targets` 0 warning，29 个单测全过。见任务 #34。

## 2026-10-11 · 盒子切列表/网格卡：卡的是三样我以为不相干的东西

用户点名的这一条（"整理盒子切换列表和网格的性能"）读下来是三笔独立的账，都不在"切换"
本身：

1. **网格视图里每个图片项是原图**。`<img src={convertFileSrc(it.path)}>`，一盒最多
   300 项 —— 盒子映射到壁纸目录时，屏幕上 52x38 的小格子背后解码的是 8K PNG。切一次
   视图就是把这些位图整批卸载再整批重建，这才是"卡"的主菜。
2. **FileIcon 每个组件自己发一次 IPC**。`iconUrlCache` 只在响应回来后写，300 个同扩展名
   文件首屏就是 300 次一模一样的 `icon_for_lnk`；失败还没有记录，每次重挂都再问一遍。
3. **一次点击渲染两遍**。`patchBox` 改 layout → 本地重渲染 → 300ms debounce 的
   `boxes_save` → Rust 广播 `boxes://changed` → 前端 `boxes_get` 全量替换 boxes 数组，
   对象身份全换 → 所有盒子体再渲染一遍。

改法：`folder_list` 顺带返回**已经存在**的小封面（`config::existing_thumb`，一次
`is_file` 统计，不在这条路径上解码，生成仍然只在回填线程），网格优先加载 256px 封面；
`<img>` 加 `loading="lazy" decoding="async"`，把折叠线以下的解码摘掉；FileIcon 用一张
in-flight Promise 表按扩展名合流，失败也记进 dead 集合；回声那边加 `sameBox` 比较，
字段一个没变就把 `prev` 数组原样交回去 —— React 于是整批跳过重渲染。顺带堵掉一个同类
隐患：debounce 还没落盘时收到的回声，会把刚点的 layout/排序拽回旧值（和之前修过的
"折叠后展不开"是同一个机制），所以 pending 期间保留本地这几个字段。

没做的：不上虚拟列表，300 项 DOM 还在，只是不再解码原图；不给盒子目录**生成**封面，
所以映射到一个普通照片目录时，第一次看到的仍是原图 + lazy（回填只覆盖壁纸序列）。
切换耗时我没法从这里量 —— WebView 的渲染成本不在这套日志里，手感要真机确认。

验证：`cargo check --all-targets` 0 warning，`tsc --noEmit` 干净，29 个单测全过，
`scripts/check.cmd` All checks passed。见任务 #40。

## 2026-10-11 · 封面回填在空转，而空转的原因是文件名在骗人

上一条把回填搬进 Rust 之后，真机跑出来的结果是：`nextdesktop-thumbs` 一个文件都没多（还是
129 个，最新 `03:03:15`），`nextdesktop-config.json` 的 mtime 却在往前走（`22:23:38.135` →
`22:23:52.648`，那会儿就是"现在"）。141 项里 12 项没封面，封面数不涨、配置一直被重写
= 我的线程在空转。老前端那句 `if (!r.generated) break` 的闸，我搬的时候漏了。

先是被自己的取数姿势骗了一次：`Get-Content -Raw` 不带 `-Encoding UTF8`，PowerShell 按
GBK 解那份 UTF-8 JSON，所有中文路径变成乱码，`Test-Path` 自然全 `False`，我一度得出
"这 12 个源已经被删了"。补上编码重测：目录在、141 个文件在、12 个源一个不少。

把 12 个源的头 16 个字节 dump 出来才看见真凶：**扩展名和内容不是一对**。11 个 `.png`
里装的是 `ff d8 ff e0 JFIF`（JPEG），那个 `.jpg` 里装的是 `89 50 4e 47`（PNG）。而
`image::open()` 是按**扩展名**选解码器的，于是 12 个全部报"格式不对"，一个封面也生不成。
壁纸本身显示正常，是因为那条路交给系统按内容识别 —— 所以"壁纸预览缓慢"里有一半根本不是
慢，是**永远出不来**。修法是改按魔术字节选解码器：`ImageReader::open(..).with_guessed_format()`，
并补一个复刻这个骗局的单测（JPEG 存成 `.png` 也必须出封面）。

顺手把同一条链路上另外三处一起收掉：
- 线程 `generated == 0 && remaining > 0` 时 park 300s，并只在 backlog 数字变化时说一句
  "这些源解不开"。写盘也加了同样的闸：`if done > 0 { save() }` —— 没产出就不值当重写
  那份 50KB 配置。
- `crop_imm` 前把高度 clamp 了。一张全景图 resize 到 256x60 之后没有 144 行可裁，
  `crop_imm` 越界就 panic，而 release 是 `panic = "abort"`：那不是这个线程死，是整个
  NextDesktop 陪着死。视频分支早就 clamp 了，图片分支漏了。
- 失败原因日志按源去重（进程内 `OnceLock<HashSet>`）。回填会反复醒来，一个永不生成的
  源如果不带去重，就是把调试日志往 1MB 上限上喂。

没验证到的部分，说清楚：真机结果在下一条之前先记在这里 —— 新 exe 起来后
`nextdesktop-thumbs` 从 129 涨到 141，正好是那 12 个"扩展名撒谎"的源；日志里一条
`thumb:` 失败都没有，也没有"parked"那句，说明 backlog 归零、线程安静挂在唤醒上。
配置也不再被回填线程重写：现在 30s 一次的写盘来自 `auto-switch` 推进序列，那是它自己
要持久化的东西。视频封面那条路没动：ffmpeg 不在 PATH 时以前是静默返回 None（现在会说是
哪一类失败），而 `image::open(&tmp)` 读不到首帧时仍然把 dest 当成功返回，可能写回一个
指向不存在文件的 thumb 路径 —— 那是下一个独立缺陷，记成 #39。

验证：`cargo check --all-targets` 0 warning，29 个单测全过（新增封面骗局那条），
`scripts/check.cmd` `All checks passed`。真机确认仍挂在 #37。

## 2026-10-11 · 我把「启动关闭缓慢」读错了：慢的是天气层开关和壁纸封面

需求原话是「天气功能还是有问题.并且启动关闭缓慢」。我把后半句当成程序启停，量了一整天
启停 —— 那些数字本身没白拿（启停确认不是问题），但用户指的是两件别的事：天气层
**开/关**那一下的手感，和壁纸页的**封面（预览）**出得慢。这一节记这两件。

**壁纸封面**：回填代码住在设置页里 —— `pumpThumbs` 先 `await sleep(12000)`，再每批 3 张、
批间睡 220ms、最多 60 轮，每 5 轮整份 config 重读一次。那个 12 秒和被我删掉的 1500ms
空睡是同一个物种：一句"让启动先稳一稳"的猜测。更要命的是它跟着 `loadCfg` 跑在设置窗里，
而设置窗刚改成按需创建 —— 开机不再有那个窗口，于是**封面永远不再回填**，壁纸页一排
"…"占位，这才是"壁纸预览缓慢"的真身。搬到 Rust：`spawn_thumb_backfill` 在
`RunEvent::Ready` 里排队（壁纸、开始菜单预热之后），每批 3 张、批间 300ms，剩余为 0 就
挂在 `config::THUMB_WAKE` 上；`config::save()` 看见序列里还有没封面的项就唤醒它 ——
唤醒写在 `save` 里而不是各个改序列的地方，因为只有那儿不会抢在写盘之前。全屏/省电挂起
期间不干。前端删掉 `pumpThumbs` 和三处调用，改监听 `thumbs://batch`，而且只把 `thumb`
字段合并进本地 cfg：整份覆盖会连带回滚用户还没保存的编辑（比如刚选的目录）。
`thumbs_generate_batch` 命令没人调了，一并删掉。

**天气层开关**：`toggleWeather` 串行 await 四次 IPC（`weather_fetch` → `fx_set_config` →
`weather_set_enabled` → `weather_layer_start`），全程按钮 `disabled`，标签等最后一跳才翻
—— 所以点下去像卡住。第一跳最贵：`weather.rs` 每次请求都 `Client::builder().build()`，
等于把 10 分钟轮询已经建好的 keep-alive 连接丢掉，重新走一遍 DNS + TLS；超时是 10s +
连接 5s，而两个候选 URL 是**同一个 host**、只差坐标小数位，失败要连撞两次 = 最坏 20s。
改法三条：新增 `weather_ensure`，内存里 `state.weather` 的读数在 10 分钟内（跟轮询同
周期）就直接用，点击路径不再等网络；进程内共享一个 `Client`（`OnceLock`），
`weather_geo` 两处跟着复用，超时收到 6s + 3s，重复的那条候选删掉；前端标签乐观翻转，
失败在 `catch` 里回滚。新鲜度判断带两个单测（新鲜/过期/不可解析/未来时间戳），28 个测试
全过。

诚实写下没解决的部分：冷缓存的第一次点击仍然要走网络，只是不再撞两次超时；开启之后
还剩 `apply_weather_to_fx` → `show_surface_windows`（整屏 `SetWindowPos`）这段本地活，
它的数字我没测 —— 如果真机上手感还是不对，下一个该切的就是这里。顺带撞见两个独立
性能项，各开一条：dock 的 WinEvent 钩子挂了 `CREATE..REORDER` 整段（含 SHOW/HIDE），
没人动桌面时也每 0.2~2s 重跑一次 EnumWindows；天气层开着时遮挡物有两套采样器同时在转
（WebView 500ms + 原生雨层 400ms）。

验证：`cargo check --all-targets` 0 warning，28 个单测全过，`tsc --noEmit` 干净，
`scripts/check.cmd` `All checks passed`。两个提交：`9afdfa4`（封面回填搬进 Rust）、
`739948a`（天气开启不再等网络）。手感要真机确认 —— 见任务 #37。

## 2026-10-11 · 启动慢的那 1.5 秒，等的是一个还不存在的窗口

`startup → restore: engine wallpaper shown` 在最近几次启动里是 1.9s、2.0s、2.97s、5.1s
和一次 **37.8s**（`03:02:39.619` 建窗 → `03:03:15.694` 才 shown），其中固定的一段来自
`restore_boxes_layer`：

```
[06:42:51.876] startup: NextDesktop 0.1.0 (debug) root=…
[06:42:52.128] restore: layer_enabled=true boxes=5
[06:42:53.654] restore: wallpaper window created     ← +1526ms，全是 sleep(1500)
[06:42:54.841] restore: engine wallpaper shown
```

那 1500ms 的注释写的是"等壁纸 WebView 加载完，好把盒子的 rect 报上来"。可盒子 UI
就住在壁纸窗口**里面** —— rect 只可能在 `ensure_wallpaper` 建窗之后才有人报，等在建窗
之前等的不是页面加载，是一段凭空的时间。真正的就绪信号早就存在：`boxes_report_rects`
→ `platform::set_rects` → `poke()` 会把命中测试线程叫醒。删掉。

删掉之后露出第二个缺陷，是这段 sleep 一直在掩护的：`ensure_wallpaper` 跑在
`async_runtime::spawn` 的 worker 线程上，而 Tauri 在非主线程建窗只是把请求塞进
event-loop proxy 就返回（`send_user_message`：`current_thread == main_thread_id` 才
同步执行）。所以紧跟着的 `get_webview_window("wallpaper")` 完全可能还是 `None`，
`show_engine_wallpaper` 于是"成功"却什么都没做 —— 日志里那句 shown 有 168ms 也有
1.19s，就是这个race。现在整段搬到 `RunEvent::Ready`：setup 已经跑完、事件循环自己的
线程、没有第二个建窗者，`ensure_wallpaper` 同步落地，后面那句 show 才真的看得见窗口。
顺带把开机时序摆正：天气层是 `spawn_blocking` 起的，如今壁纸窗先建好，雨层再挂上去。

关闭那半边这次**只测不改**：`RunEvent::Exit` 逐步打印耗时
（`exit: native layers stopped / desktop detached / clean shutdown +Nms`）。要改退出时的
壁纸还原顺序就得动 `SPI_SETDESKWALLPAPER` 的时机，那是碰真桌面的动作，先拿数字再说。

为了剩下的那 ~1.4s 不再是猜测，所有启动行都带 `+Nms`，起点是 `run()` 第一行
（`STARTED`），不是 setup —— 双击到 setup 之间还有 loader/WebView2/配置解析，以前这段在
日志里根本不存在。setup 里唯一同步建 WebView 的 `prewarm_start_menu` 单独一行
（`startup: start-menu webview warm`），`setup done` 一行，进 Builder 之前再切一刀
（`entering builder`）—— `tauri.conf.json` 声明的 `main` 窗口是在 `.build()` 里连
WebView2 一起建好的，它发生在 setup 之前，所以那一段现在有了名字。

真机跑一次（debug 版）确认删除生效，也确认剩下的钱在别处：

```
[20:16:56.658] startup: … setup entered +1391ms   ← setup 之前，全在 builder/WebView2
[20:16:56.673] startup: dirty exit from pid 63404 — repairing
[20:16:57.046] startup: start-menu webview warm +1779ms   ← 预热吃掉 388ms
[20:16:57.067] startup: setup done +1800ms
[20:16:57.068] restore: layer_enabled=true boxes=5 +1801ms
[20:16:57.300] restore: engine wallpaper shown +2033ms    ← 原来这里是 2965ms
```

壁纸这一路从 2.97s 到 2.03s，凭空等的 1.5s 没了；剩下的两处候选（`main` 窗口的
提前创建、开始菜单预热）现在有数字可挑。

挑得到的那一项已经挑了：`prewarm_start_menu` 一个人 388ms，而且排在壁纸之前 ——
用户看不见开始菜单，却要先为它等半秒。搬到 `RunEvent::Ready`，排在
`restore_boxes_layer` 后面：看得见的层先落地，看不见的预热排队。线程没变（还是主
线程，还是开机建一次 —— worker 线程运行时建窗正是当年 deadlock 的原因），只是
不再是 setup 的一部分。

`main` 窗口那 1391ms 是另一个决策：它由 `tauri.conf.json` 声明，`.build()` 里连
WebView2 一起建好，钱花在 setup 之前。要改成按需创建，等于取消"双击之后设置窗口
自己弹出来"这个行为 —— 问过，用户点头了。

- `tauri.conf.json` 的 `"windows"` 现在是空数组。没有 `deferred`/`skip` 这种标志，
  只能真的不声明。
- 新增 `platform::ensure_settings()`：自带 builder，不走 `ensure_window` —— 设置窗
  要标题栏、要进任务栏、不要透明，而壁纸/面板/开始菜单那三个正好相反。
  `open_settings_panel()`（托盘菜单「显示」、托盘左键、dock 右键「设置」）先 ensure
  再 unminimize/show/set_focus。确认过 Tauri v2 不会因为"最后一个窗口没了"退出：
  `manager::on_window_close` 只是把 label 从表里摘掉，没有隐藏的后半段。
- 顺手补掉一个倒退：单实例逻辑靠 `FindWindowW("NextDesktop")` 把第二次双击变成"抬起
  设置窗"。现在开机根本没这个窗口，第二实例就成了"什么都没发生"，而那不叫防重复
  启动，那叫像崩了。改成命名自动重置事件 `NextDesktopOpenSettings`：老实例一个线程挂
  在 `WaitForSingleObject(INFINITE)` 上（不烧 CPU），第二实例 `OpenEventW + SetEvent`
  把它叫醒去开设置。`CreateEventW/SetEvent/WaitForSingleObject` 的签名跟 `box_watch`
  那份逐字一致 —— 同一个 crate 里同名 FFI 符号只允许一种签名，改了就是 warning。

真机换过 exe 再跑一次（同一个 `scripts/build.cmd` 暂存版，日志里仍是 debug），21:39
那次：

```
[21:39:10.683] startup: entering builder +2ms
[21:39:10.723] startup: … setup entered +42ms      ← 原来这里是 1391ms
[21:39:10.747] startup: setup done +66ms           ← 原来 1800ms
[21:39:10.747] restore: layer_enabled=true boxes=5 +66ms
[21:39:12.104] restore: wallpaper window created +1422ms
[21:39:12.134] restore: engine wallpaper shown +1453ms
[21:39:12.350] startup: start-menu webview warm +1669ms
[21:39:21.647] settings window: created on demand in 224ms
```

`setup entered` 从 1391ms 掉到 42ms，但那笔钱没消失，只是**搬家了**：1391ms 测的是
"本进程第一次建 WebView 时初始化 WebView2 环境"，谁先建谁付。以前是 `main` 在
`.build()` 里付，现在是壁纸窗在 `Ready` 里付 —— `wallpaper window created +1422ms`
就是它。所以壁纸出现的总账是 2965ms → 2033ms → **1453ms**，而"程序开始干活"提前到
66ms，这半秒里托盘、单实例、监听线程都已就位。

按需创建那笔代价是 **224ms**，比预想的小一个数量级（环境已经由壁纸窗初始化过，
第二次只是建窗 + 加载页面）。224ms 不值得在 `Ready` 里提前付，所以没有预热。

`NextDesktopOpenSettings` 的握手在真机上验过：测试时误启了第二个实例，老实例立刻把设置
窗弹了出来 —— 这既是验证，也是那次打扰你桌面的原因，抱歉。

关闭那半边最后拆成了四段。第一次退出让外面的进程监视器抓到"最后一行日志 → 进程消失"
= **59ms**（`21:51:13.756` → `13.815`），也就是 Tauri 拆 4 个 WebView2 的实际开销 ——
之前那个"退出卡在 WebView2 拆解上"的猜测到此为止。补上 `exit: quit clicked in tray`
和 `exit: request delivered` 两行后再退一次：

```
[21:56:30.138] exit: quit clicked in tray
[21:56:30.139] exit: request delivered (code=Some(0))   ← 1ms
[21:56:30.140] exit: native layers stopped +0ms         ← 又 1ms
[21:56:30.183] exit: desktop detached +43ms
[21:56:30.330] exit: clean shutdown +190ms
```

`app.exit()` 只往 proxy 塞消息，那消息 1ms 就回到事件循环；`ExitRequested` 到
`Exit` 也只有 1ms —— Tauri **没有**在中间拆窗口，窗口是在我们 handler 之后
`cleanup_before_exit()` 里掉的。所以全链路 = 点击 1 + 1 + 我们 190 + Tauri 59
≈ **250ms**，其中 190ms 里还包括 `SPI_SETDESKWALLPAPER` 还原原壁纸和任务栏 accent
复位，注册表 `Wallpaper` 与配置存的 `originalWallpaper` 逐字一致，还原真的落地了。

结论：**退出慢不在进程里的任何一段**。250ms 没有一段能被称作"缓慢"，剩下的可能只有
观感 —— 我们的壁纸窗是 attach 在桌面 worker 上的子窗口，`SetParent(0)+SW_HIDE` 之后
那块区域要由 Explorer 重画，切换瞬间可能闪一下。这一条没法从日志里证明或证伪，需要一次
具体描述（黑屏一闪？dock 残留一块？几秒点不动？）才值得去动 `SPI_SETDESKWALLPAPER`
的时机 —— 那是碰真桌面的动作，没有症状就对不上药。

验证：`cargo check --all-targets` 0 warning，26 个单测全过，`scripts/check.cmd`
`All checks passed`。上面两段时间戳来自已暂存并正在运行的 `NextDesktop.exe`，本轮四个
改动（删 sleep、`Ready` 落地、预热换位、去窗口化 + 第二实例握手）都在里面。

## 2026-10-11 · 天气链路：抓取被挂件的开关挡住了，预览被十分钟后的轮询改掉

先把"天气还是有问题"变成一行能打印的事实。`--selftest` 现在输出

```
weather chain: enabled=false mode=auto located=Guangzhou @23.132,113.266 |
               fx: preset=clear intensity=0.00 follow_weather=true blocked_by_schedule_now=false
```

这台机器上今天整条链路一个字节都没跑：`weather.enabled=false`（用户上次把天气关了）、
dock 的天气列 `weather=false`、`fx.preset=clear`。顺着这条链找到六个各自独立的缺陷：

- **十分钟轮询的闸门接错了对象。** `refresh_gadget_weather` 第一行是
  `if !settings.show_clock || !settings.show_weather { return 600s }` —— 闸门是**dock 挂件那一列**，
  而它的默认值是关。结果：挂件关着 → 永远不抓天气 → 天气层拿不到真实读数，"真实天气"只在
  用户点面板按钮的那一次存在过。闸门改成"挂件要 或 天气层开着"，并且抓到之后**除了**喂 dock
  列，**还在天气层开着时**把读数写进 FX（preset/intensity/wind），天气变化才不用重启。
  函数改名 `refresh_weather`：它不再只服务挂件。
- **预览/真实是面板的 React 局部 state**，重启就丢，而且下一次轮询会毫无顾忌地覆盖它。
  新增持久化 `fx.followWeather`（默认 true）。轮询看到 `false` 就只更新挂件、不动画面；
  只有显式动作（点「返回真实天气」、打开天气）算 `takeover`，才结束预览并解除手动暂停。
  面板的按钮文案改成从配置初始化，所以重启后不再把"我正在预览"这件事忘掉。
- **`weather_layer_start` 里写着 `intensity.max(0.7)`。** 这跟上一轮修掉的"没有降水也强行
  rain 0.7"是同一个毛病的另一半：小雨一开层就变暴雨。改成 `clamp(0.0, 1.0)`；旁边硬编码的
  `paused: false` 一起改成读真正的暂停判定。
- **schedule 只有一半实现认它。** WebView 渲染器（`fx-renderer.ts:402`）会按时间窗放行，
  原生雨层完全忽略 —— 于是"21:30–06:00 下雨"在沉浸模式下不生效。判定搬到 Rust 侧成为
  唯一真源：`FxConfigDto::schedule_blocks/is_paused`，两个层共用。跨午夜是这功能的存在理由，
  所以单独测；半截窗口、`banana`、`25:00` 一律视为"没有窗口"，不能让一个填错的输入把天气层
  永久静音。
- **开机不还原天气层。** `weather.enabled` 被面板写进配置，但 setup 里没有任何人读它，
  所以每次重启后面板显示"开"、层却是停的。补 `spawn_blocking` 启动（1080p，跟面板一致）。
  注意它即使 `preset=clear` 也会起层：层拥有那个窗口，而第一次真实读数总得有个地方画。
- **日志里唯一的 PANIC 不是天气，但值得记：`overflow when subtracting durations`。**
  全仓只有一处 `Duration - Duration`，就是轮播的 `(period - last.elapsed())`：`last.elapsed()`
  被读了两次，一次比较一次相减，第二次跨过期线就下溢，把壁纸轮播线程整个会话打死。
  现在读一次共用。定位靠的是 std 源码里那条 `expect` 文案 —— `Instant - Duration` 的 panic
  文案是"removed … which is more than …"，所以 `box_watch.rs` 那处 `Instant::now() - 700ms`
  可以排除，不是所有"时长相减"都是嫌疑人。

面板侧顺手两处：`toggleWeather` 原来两条分支都先 `weather_fetch`，**关**天气也要烧一次请求，
现在只在开的时候取；前端那份 intensity 计算规则删掉（后端 `weather_fetch` 已经算过并应用了），
只留"天气源不可达 → 兜底多云"这一条还需要前端写配置。`fx_apply` 加了 `refresh_surfaces`：
后台轮询不再每十分钟把壁纸层重新 `SetWindowPos` 一次，那是给没人动过的值加一次可见抖动。

验证：`cargo test` **26/26**（新增 `fx::schedule_tests` 三个：白天窗、跨午夜窗、"什么输入都
不该静音天气层"），`scripts/check.cmd` 全绿 0 警告，`NextDesktop.exe --selftest` 重新跑过并打印
上面那行 chain。
**真机判据**：开天气后十分钟内雨/云跟着真实读数变；预览某个特效，十分钟后**仍是那个特效**；
设 21:30–06:00 后白天看不到雨、晚上自动出现；重启程序天气层自己回来；30 秒档连续轮播不再出现
PANIC 行。

## 2026-10-11 · 任务栏透明重做：背景抠掉，图标不许跟着变淡

用户的原话是"我只需要任务栏全透明和模糊，但是不能影响任务栏图标的透明度啊"。翻代码确认
这不是参数没调好，而是**原来给的四个档里没有一个是图标安全的**，机制上就做不到：

- `alpha:150` / `alpha:90` 走 `SetLayeredWindowAttributes(Shell_TrayWnd, …, LWA_ALPHA)`。
  这是对**整个窗口**取 alpha，而 Win11 的图标、时钟、托盘全都画在这条窗口里 —— 背景变淡
  多少，图标就跟着变淡多少。名字叫"图标保留"，实际是"图标一起半透明"。
- `hidden`（当时前端标签写的是"全透明(壁纸穿透,无图标)"）走
  `SetWindowRgn(DesktopWindowContentBridge, 空区域)`。整条 XAML 层被裁掉，壁纸确实透出来，
  但图标就在这层里，一起没了。
- `blur` / `acrylic` 在设 accent 之前**先调用了 `taskbar_xaml_set_visible(false)`**
  （注释写的是"Blur/acrylic are only visible when the XAML layer is clipped"）。
  也就是说"模糊"这一档被实现成"必须先没图标"，从入口上就堵死了。

根因：Win11 把整条任务栏（背景 **和** 图标）都画在 `Shell_TrayWnd` 的子层
`Windows.UI.Composition.DesktopWindowContentBridge` 里，视觉走 DirectComposition，设在容器上的
accent policy 在那个层上基本被忽略。不往 explorer 注入 DLL 的前提下，进程内唯一能"只动背景、
不动图标"的办法是 **`LWA_COLORKEY`**：把那条底色自己抠成透明，其余像素（图标是别的颜色）
按原样原强度绘制。所以最终只留两个用户要的档，都建立在色键上。

实现要点（都是踩过的坑，记下来免得回退）：

- `taskbar_key_enable(resample)`：先用 `PrintWindow` 从 XAML 层统计出占比最高的颜色当 key，
  再 `SetLayeredWindowAttributes(xaml, key, 0, LWA_COLORKEY)`。key **缓存**在
  `TASKBAR_KEY`（`NO_KEY` 表示没生效）：后台重应用循环 5 次/秒，每秒 PrintWindow 取色一次太贵；
  更要命的是**在已经 keyed 的条上重新取色，抓回来的可能就是被抠掉的那个颜色**，再拿它当 key
  就把图标抠没了。所以循环里只传 `false`（用缓存），只有用户显式切档时先 `taskbar_key_disable()`
  把旧 key 摘掉、再传 `true` 重采。
- `WS_EX_LAYERED` 和 `SetLayeredWindowAttributes` 必须当成一对：只加扩展样式而不设属性，
  窗口会整个不画，任务栏直接消失。所以设属性失败时要立刻把样式位回滚，成功才写缓存。
- `keyblur` = 色键 + 容器上的 `ACCENT_ENABLE_BLURBEHIND`。部分 build 会拒绝这条 accent，
  拒绝了就退回 `key`（依然是"图标完好 + 背景透明"），并且返回文案会明说"系统不接受模糊背景，
  已退成全透明"，不假装成功。
- `apply_taskbar` 的失败退回改成**只退到同类**：`blur` 被拒只试 `acrylic`，反之亦然；
  `transparent gradient` 被拒才去试这两种模糊。原来那条链会把"模糊"退成纯透明渐变，
  却照样返回"任务栏已模糊"——那是骗人。另外当目标状态本来就是 `ACCENT_DISABLED` 时直接返回
  false，不再拿"关掉"去走模糊的退路。
- 老的 `alpha:` 档从 UI 撤了，但**模式名继续接受**：`clear`/`colorkey` → `key`，
  `blur`/`acrylic` → `keyblur`，`alpha:NNN` → `off`（等于把那条整窗压暗的样式卸掉，正是用户抱怨的
  东西），未知名字报错而不是静默。必须兼容是因为启动时 `lib.rs` 会把配置里存的
  `taskbar_accent` 原样回放一次，旧配置文件里写的就是这些名字。
- `hidden` 没删（旧配置里可能有），但标签改成实话："整条隐形(图标一起消失)"。
- 顺带删掉 `taskbar_apply_alpha`、`set_plain_accent` 和 `taskbar_colorkey_set`（前者是唯一还会
  压暗图标的路径，后两者被新的 `taskbar_key_*` 取代）；`taskbar_alpha_disable(tray)` 留着，
  专门用来把上一次会话遗留的整窗 alpha 复原。

前端 `App.tsx` 的下拉换成 默认 / 全透明(图标不变淡) / 毛玻璃(图标不变淡) / 整条隐形，
提示文案不再让用户"配合 TranslucentTB"，而是说明白：抠的是底色，模糊被系统拒绝时会退回全透明。

验证：`scripts/check.cmd` 全绿、0 警告；`cargo test` **23/23**（新增
`taskbar_mode_tests::legacy_modes_map_to_the_icon_safe_ones`，把六条 legacy 映射 + 四条原样 +
未知名字报错全钉住）；`scripts/build.cmd` 重新编过并暂存 `NextDesktop.exe`。
**真机判据**：切"全透明"后任务栏图标的边缘仍然是原来的实心强度、壁纸从条底透出来；切"毛玻璃"
如果这台机拒绝模糊，面板要显示"已退成全透明"而不是静默；重启后旧配置里的 `alpha:*` 不再把图标
压暗。后台 200ms 的重应用循环照旧（它仍是已记录的待清理项）。

## 2026-10-11 · 删掉 "fx" 窗口的一切死引用：读代码的人不再被注释骗

`fx` 这个 WebView 窗口早就被原生 rain overlay 取代了，全仓只有
`main / wallpaper / panel / start` 四个 label 会被 `ensure_window` 或
`WebviewWindowBuilder` 创建。但还有 9 处在 `app.get_webview_window("fx")` 上做
hide / show / set_ignore_cursor_events —— 永远是 `None`，永远不执行。

真正的问题不是空转，是**误导**：旁边还写着 `// Fullscreen FX overlay stays hidden.`
和 `// Hide WebView FX — on Windows it often paints an opaque white window.`，
读代码的人会相信存在一个 fx 窗口并且"它被故意藏起来了"。panel 窗口那次断线就是同一种藏法
（见前几天的条目），所以这次把它们清干净：

- `platform/windows.rs`：`show_surface_windows` 两处、`detach_desktop`、
  `apply_image_as_system_wallpaper`、`weather_layer_start`、`weather_layer_stop` 里的
  fx 分支全删。
- `platform/mod.rs`：三个 `#[cfg(not(windows))]` 桩里的 fx 分支删掉，返回文案从
  "weather webview shown/hidden" 改成"非 Windows：天气层未实现"——原来的文案在
  描述一个不存在的东西。
- 级联清理（留着就是新死代码）：`apply_click_through` 只有 fx 分支调用，删；
  它用的两个顶层常量 `WS_EX_TRANSPARENT` / `WS_EX_NOACTIVATE` 随之没人用（其它地方用的是
  函数内部的同名局部常量），删；前端 `DesktopLayerRole` 里那个 `"fx"` 角色，以及整个
  从没被引用过的 `DesktopLayerRole` 类型，删。
- `SpikeState.fx_hwnd` **不删**，但改名 `weather_layer_hwnd`：它在
  `weather_layer_start` 里真的被写成 `rain.hwnd()`（原生 overlay 的句柄），只是名字叫得像
  WebView。加了一行注释说明它目前没有任何读取方，纯粹是诊断留痕，免得下一个人在这里再找
  WebView。

顺手把 `weather_layer_stop` 的签名行改了回来 —— 它不知何时被压成了
`) -> Result<String, String> {    state.rain...`，函数体和签名挤在同一行。

验证：`scripts/check.cmd`（含 IPC 对账：88 commands / 152 invoke sites）全绿 0 警告，
`cargo test` 22/22。**真机判据**：天气层开/关、系统壁纸与引擎壁纸来回切，行为与改动前一致
（这些分支本来就不执行，所以"看不出差别"正是预期）。

## 2026-10-11 · build.cmd 编不过：`/Z7` 让 MSVC 14.50 在 ring 上 D8050

现象是 `scripts/build.cmd` 卡在 `[2/3] rust`：`error: failed to run custom build command for
ring v0.17.14`，cc-rs 只给一句"command did not execute successfully (status code exit code: 2)"，
`cargo check` 却全绿。把 `cl.exe` 的原始输出逼出来（`-vv` + `chcp 65001`）才看到真正的错：

```
cl: 命令行 error D8050 : 无法执行“…\c1.dll”: 未能将命令行放入调试记录中
```

`D8050` 说的是**写调试记录**失败，而调试记录只在"要 debug info"时才存在。cc-rs 判断依据是
`CARGO_PROFILE_DEV_DEBUG`（没有就用 build script 环境里的 `DEBUG`）：默认 dev profile
`debug` 未设即视为 true → 每条 cl 命令带 `/Z7`；把 debug 关掉，`/Z7` 消失，ring 立刻编过。

值得记下来的是**排除法**，因为几条常见嫌疑都在这台机器上被逐一否掉了：手工复现 cl 的**同一条**
命令行（照 cc-rs 那样逐参数加引号、源路径保留 `crypto/curve25519/curve25519.c` 这种混合斜杠、
`-Fo` 指向 cargo 用的那个长 `target\debug\build\ring-<hash>\out\` 目录、再把 cwd 换成 ring
自己的 crate 目录）都能正常产出 .o；把 `TMP/TEMP` 从沙箱给的目录换成真实用户目录也没有影响。
所以触发条件不是"路径太长"或"斜杠混用"本身，而是它们**在 cargo 的调用环境里 + 要写调试记录时**
一起把新版工具集（VS 18 / toolset 14.50）顶到了 D8050 —— 完整机制没有 isolate 到底，
但仓库侧的修法唯一且确定：不要向 cl 要 debug info。

修在 `src-tauri/Cargo.toml`：显式 `[profile.dev] debug = 0`。这等于把 `check.cmd` 一直在手工用的
`CARGO_PROFILE_DEV_DEBUG=0` 变成仓库**默认**，`cargo build`、`cargo test`、IDE 和新人第一次克隆
都不会再撞上；dev 构建本来就不做优化，而这个项目排障靠的是日志和 `--selftest`，符号信息的价值
远低于"编得过"。要恢复符号就改回 `debug = 2`，但先确认工具集能吃下 `/Z7`。

顺带值得记住的排查套路：cargo 只在**构建脚本失败**时打印它的 stderr，cl 的错误在 stdout，
所以 `--message-format short` 会把真正的报错吞掉 —— 用 `cargo build -p <crate> -vv` 才能看到；
中文错误信息还要先 `chcp 65001`，否则全是乱码。

验证：`scripts/build.cmd` 从 `[2/3] rust` 走到 `OK: …\NextDesktop.exe`（1m49s，仓库根已重新暂存）。

## 2026-10-11 · dock 媒体控制：⏮ ⏯ ⏭ 三个键 + 一行"正在播放"

用户要的"新的桌面小组件（媒体控制）"落在 **dock 右端系统区域左边**（和时钟/电量/天气同一套
胶囊渲染），不是新窗口：dock 已经是原生 Win32 分层窗口，多一个 HWND 就多一层焦点、DPI、
跨屏和透明合成的麻烦，而这三颗按键本身只需要一个命中矩形。

**为什么是窗口标题而不是 WinRT SMTC。** SMTC（`GlobalSystemMediaTransportControlsSessionManager`）
才是 Windows 的正解：它能给出曲名、艺术家、播放状态。但本项目**只有裸 Win32 FFI**，
没有 `windows` crate，SMTC 要的是 WinRT activation + COM 接口查询，为此引入整个 WinRT 绑定
不划算（也不符合现有 `win32.rs` 的取向）。折中方案是枚举顶层窗口标题：
`platform/media.rs` 的 `probe` 只在标题命中**已知播放器**（18 个桌面端 + 12 个网页域名/浏览器关键词）
且**含分隔符**时才认，前台窗口计 2 分、其他 1 分，取最高分；再从右往左按 `-`/`—`/`–`
剥掉"… - Spotify"这类尾巴，截到能放进 `(MEDIA_W-10)*2` 的掩码宽度为止。
代价写在 UI 提示里：**暂停时仍显示上一首**，标题里没有曲名的播放器（某些极简模式）取不到。

**按键走 `WM_APPCOMMAND`，不是真媒体键。** `PostMessageW(hwnd, 0x0319, code << 16, 0)`，
code 是 next=11 / prev=12 / stop=13 / play-pause=14。发给**探测到的那个播放器窗口**，
探测失败才退回 `HWND_BROADCAST`（0xFFFF）。经典播放器（foobar、AIMP、VLC、PotPlayer、Windows
Media Player）后台也认这条消息；**浏览器和商店应用不认** —— 它们的媒体键由 SMTC 路由，
这正是我们没走那条路的结果，所以提示里明说"网页播放器和商店应用可能不响应这三个按键"。
按下时**重新探测一次**目标窗口，避免用两秒前的陈旧 hwnd 发消息。

**⏯ 是一个图形而不是状态。** 没有播放状态可查，所以画的是"三角形 + 两条竖杠"叠在一起，
代表"这键能切播放/暂停"，不承诺指示当前是否在播。第二键发的是 play/pause，不是 stop。

**开销：** "正在播放"文字需要 `EnumWindows`，所以是 **2 秒节流**（`media_probe_at`），
而且只在标题**真的变了**才重渲染覆盖掩码 —— 原生 dock 的绘制路径不许调用 GDI 或任何系统调用，
文字全部由 pump 上的 `refresh_media_text` 预渲染成掩码。宽度 `MEDIA_W = 132` 设计像素，
`compute_width` 的 5 个调用点同步加参数，关掉时那段连同分隔线一起消失。

**默认关闭。** 它靠猜标题、还要每 2 秒枚举窗口，属于"用户明确要才开"的功能。两处都能开关：
设置卡片里那段标题改成"时钟 · 电量 · 天气 · 媒体"，新行的 `needsClock = false`
（所以藏了时钟也能单开媒体）；dock 右键菜单加了系统区域的"显示媒体控制"和媒体段自己的菜单。
两边都走 `set_clock_flags` 的第 5 个参数 `media`；`dock_set_settings` 继续把它当 `Option` 保起来，
调滑块不会把媒体块弄没。

验证：`cargo test` 22/22（新增 3 个 `media_tests`：尾巴剥离、只认已知应用、未知命令被拒），
`scripts/check.cmd` 全绿。`--selftest` 现在还打印 dock 系统区域的五个开关和一次
`now_playing` 探测结果，所以不用启动引擎就能确认这台机器上标题猜测到底取没取到：
`now playing: mozilla firefox — Download for Windows — Godot Engine`。
**真机判据**：开着 foobar/VLC 时打开开关，dock 右端出现三颗键和曲名；
点中间那颗能播放/暂停，左右切歌；点⏮⏭对浏览器里的 YouTube 无效是**预期**；关掉开关后整段宽度收回。

## 2026-10-11 · dock 拖不动：能拖的位置只有一圈 16px 的边

"dock栏无法拖动吗?" —— 能，但几乎没人能找到。整条胶囊的按下命中是 `hit_test` 返回 `None`
才算"空白处"，而空白处只有胶囊四周那圈约 `dpix(PAD)=16px` 的边和图标间隙；用户按在图标上
进入的是**重排**分支（横向拖动换顺序），于是体感就是"拖不动"。

把这条规则写清楚：**按住图标往上抽出胶囊 = 移动 dock，横向 = 重排**。`WM_MOUSEMOVE` 的重排
分支在 `!moved` 时先取 `y`，一旦越过胶囊顶边（`sh.height - CAP_H - CAP_MARGIN` 再留 6px 余量）
就调用新的 `begin_dock_move` 接管，清掉 `sh.drag` 并直接返回。图标按下时已经 `SetCapture`，
所以指针离开窗口也继续收到 move，转换后不需要重新捕获；松手走的是整条 dock 的结束逻辑
（吸附到 left/center/right/custom、落到哪块屏就换哪块屏的锚点和 DPI），不会被误判成重排保存。

原来那段建 `DockMoveState` 的代码从 `WM_LBUTTONDOWN` 里抽成 `begin_dock_move(sh, x)` 复用：
它自己读 `GetWindowRect` + `GetCursorPos`，所以调用方不必传 y 参考点，两个入口都是"以当前
指针为准"，切换瞬间不会跳。顺带更正 `WM_MOUSEMOVE` 那条注释 —— 它写着"horizontal only"，
实际拖动过程**两个轴都跟随指针**，只有松手时保留横向选择（`dock_rect` 把 dock 重新锚回工作区
底边）。拖动上限仍是 `drag_envelope()`（所有屏工作区的并集）配 `clamp_into_env`，跨屏拖动可以
把 dock 甩到副屏，小工作区也不会 panic。

验证：`cargo test` 19/19、`scripts/check.cmd` 全绿。**真机判据**：按住任意图标向上拖，整条
胶囊跟着走；松手吸附到最近的三分之一并把位置写回配置；横向拖图标仍然是换顺序。

## 2026-10-11 · 天气：沉浸模式不下雨、"返回真实天气"还在下雨，两个都修

**症状 1：点"返回真实天气"之后雨还在下，跟预览没区别。** 看代码发现这个按钮根本不是
"返回真实"，而是"再猜一次"：旧的 `togglePreview` 无条件调 `weather_fetch`（每次点都烧一次
配额），然后 `preset = 有降水 ? 真实 : "rain"`、`intensity = max(真实, 0.7, 演示值)` ——
真实天气没雨时它**强制下 0.7 的雨**。于是"返回真实天气"和"预览雨"落到完全相同的参数上。
改法：先读缓存 `weather_last`，读不到才发网络请求（这是对用户定的"别超额度"约束的正面收益）；
参数直接取真实的 `w.fx` 和 `w.intensity`，不再抬到 0.7；无降水时日志明说"无降水,特效已停"，
让"没雨"这件事在界面上是可确认的，而不是看起来像坏了。

**症状 2：沉浸模式预览里一滴雨都没有。** `fx-renderer.ts` 里有条策略
`drawFreeFall = !immersive || hasWindows`，加上更早的
`if (immersive && !hasWindows) { particles = []; return; }` —— 意图是"topmost 层不许盖住窗口"。
但这张画布挂在 **HWND_BOTTOM**，它**物理上不可能**盖住任何窗口，于是这条保护把自己变成了 bug：
预览画布既没有窗口矩形（`occluders` 只有 `wallpaper-main.tsx` 喂，主窗预览拿到的是默认 `[]`），
沉浸式就永久空转。现在帘幕无条件绘制，沉浸模式只额外叠加窗边细节。

顺带把遮挡物分成两种用途，之前是一个列表两用：
`windowRects`（排除 `kind === "box"`）**只用来挖洞省填充率**，盒子继续参与水花和反弹。
原来给盒子挖洞会在它自己的玻璃上留出一块无雨矩形 —— 而盒子本来就画在同一张窗口的画布之上，
挖洞纯属多余。

**补一个真会漏雨的场景：** 系统壁纸模式下 `sync_rain_from_fx` 只跑原生 overlay、画布被隐藏
（`show_surface_windows` 在 `system_wallpaper && !boxes_enabled` 时 hide 壁纸窗），
而 `rain_native.rs` 的 immersive 分支是"只画窗边水花、不画全屏落雨"。也就是说切到系统壁纸
+ 沉浸模式时，**两层都不下帘幕**。改法和画布一致：原生 overlay 两种模式都画落雨，
immersive 只额外叠加水花/滴落/任务栏水洼；文件头的性能注释和 `immersive` 字段注释同步改写
（旧注释写"max ~350 particles"，代码实际是 drizzle 220 / snow 320 / rain 480）。
`weather_layer_start` 里 `intensity.max(0.7)` 的下限**保留**：那是用户主动点"启动天气层"，
而 `clear` / `paused` 在 overlay 线程里仍然短路成不画，所以这个下限只保证"看得见"，不会无中生有。

验证：`cargo test` 19/19、`scripts/check.cmd` 全绿。**真机判据**：预览里选雨 + 沉浸应当立刻
看到满屏落雨；点"返回真实天气"在无降水时应立刻停；系统壁纸模式沉浸开关来回切，雨不能消失。

## 2026-10-11 · 壁纸序列：子目录真的进得来，折叠的不会被切掉，也能随机

真机反馈"默认没完全显示，有很多折叠的好像也不会随机到"，拆成三个各自独立的 bug：

1. **扫不到子目录。** `scan_dir` 是单层 `read_dir`，用户把壁纸按相册分文件夹放着，
   序列里就只有根目录那几张 —— 所谓"折叠的不会随机到"，是它们**从来没进过序列**。
   改成有界 DFS（栈迭代，不递归，`MAX_DEPTH = 3`、`MAX_ITEMS = 3000` 两个上限兜住
   误选 `C:\Users` 这种目录），遇到目录只入栈不计项；非图片扩展名照旧跳过。
   排序用**整条 path 字典序**而不是文件名：这样同一相册的文件天然聚在一起，
   组内又按名排序，顺序浏览时不会出现"跨相册乱跳"。
2. **前端把列表切了。** `cfg.sequence.slice(0, visibleCount)` + "显示更多"按钮，
   默认 24 张，用户看到的"没显示全"就是这个 `slice`。删掉切片和按钮改全量渲染，
   预览开销不靠"少渲染几条数据"来省，而是给 `.seq-card` 加
   `content-visibility: auto` + `contain-intrinsic-size: 112px 104px` ——
   屏外的卡片直接跳过 layout 和 paint，占位尺寸写死所以滚动条不抖。几千张也扛得住。
3. **没有随机。** `AppConfig` 加 `sequence_random`（默认 false，保持旧行为），
   `next_item` 在开启且长度 > 1 时随机取，并重取直到不等于当前 index（避免"随机到同一张"
   的体感 bug）；新增 `sequence_random_set` 命令走 IPC 契约对账，前端在"填充方式"那行加复选框，
   并把"序列共 N 张 · 子目录里的壁纸已一并计入"写进 hint，让数量当场可见 —— 上一条 bug
   之所以难被发现，就是因为界面上说不出序列到底有多少张。

两条新单测（共 19 个，全部 `--test-threads=1`，因为 `paths::init` 是进程级 `OnceLock`）：
`scan_dir_reaches_into_subfolders_and_groups_by_album` 用 `target/nextdesktop-scan-test` 下
构造的嵌套目录断言深度上限、非图片过滤和相册聚合；
`sequence_random_jumps_around_without_repeating` 拿 12 项连抽 200 次，断言跳转次数 > 20
且覆盖 ≥ 8 项。验证：`scripts/check.cmd`（bare，含前端）全绿。

## 2026-10-11 · 共享样式建了玻璃层：只有主窗口被样式管到过

"优化盒子的滚动条"这件事查下去发现范围比预期大：**`styles.css` 只被 `main.tsx` import**，
而 vite 是多入口（index / wallpaper / panel / start）。CSS 是按入口打包的，所以盒子层
（跑在 wallpaper 窗里）、面板、开始菜单三个窗口从来没吃过这份样式 —— 用的是系统粗白条和
浏览器默认控件，这才是"滚动条难看"的真正原因，而不只是宽度问题。

改法是把**透明窗口能安全共用**的那一层单独拆成 `glass.css`：字体与 `box-sizing`、玻璃圆角
滚动条、以及 200 多行控件样式（`button/select/.input/.seq-card/.thumb…`）从 `styles.css`
原样搬过去，四个入口全部 import；`styles.css` 只留主窗口的深色底（`#0b0f14` + 渐变 body）。
拆分的判据写在文件头注释里：**glass 层刻意不设任何 background** —— 主窗的实色底一旦混进共享
层，透明窗口就会重演"盖黑桌面"那个 bug。

滚动条本身三个坑：

1. `::-webkit-scrollbar` 只作用于**真正拥有滚动条的那个元素**，类加在父容器上完全无效，
   所以 `overflowY:"auto"` 的那个 body div 才是挂类名的地方。
2. 一旦设了 `scrollbar-color`/`scrollbar-width`（标准属性），webkit 伪元素规则会被**整体忽略**，
   两边不能混用 —— 只留 webkit 那套。
3. thumb 用 `border:3px transparent` + `background-clip:padding-box` 做出悬浮细条的呼吸感，
   `min-height:32px` 防止短列表时滑块缩成点；轨道和 corner 保持透明，玻璃底才露得出来。

浅色壁纸下的盒子会翻成白玻璃，白条在上面等于隐身，于是加了 `.scroll-light` 变体（深灰滑块），
由 `boxes-layer.tsx` 按主题挂类。顺带回答"盒子能不能调透明/模糊"：设置中心早就有 opacity/blur
滑杆；但 `backdrop-filter` **只能模糊同一个页面里的内容**，透明 WebView2 窗口背后的 OS 壁纸
它够不着 —— 这是平台限制，不是没做。

验证：`scripts/check.cmd` 全绿，产物里多出 `assets/glass-*.css 4.14 kB`，主窗口的
`main-*.css` 只剩 2.51 kB，说明控件样式确实搬进了共享 chunk 并被各入口引用。**真机判据**：盒子、
面板、开始菜单三个窗口的滚动条都应是细圆角玻璃条，浅色壁纸的盒子应是深灰滑块。

## 2026-10-11 · CSP 从来没放行 asset origin，图标和预览图集体消失

真机反馈"盒子里的图标看不到""壁纸预览完全看不到""分区画布空白"三个症状，根因是**同一个**：
全项目的图片/视频都走 `convertFileSrc(path)`，Windows 上它产出的不是 `asset://localhost/…`
而是 `http://asset.localhost/…`（scheme 是 `http`，authority 才是 `asset.localhost`）。
旧 CSP 里 `default-src`/`connect-src` 放行的是 `asset://localhost` —— 一个**永远匹配不上**的
origin；`img-src` 更是完全没有 asset。每张图都被 WebView2 拦成网络错误，落到 `onError` 之后
就是"空白 + 图标消失"，且**没有任何可见报错**，所以只能从"三处同时坏"反推。

改法：把 `asset: http://asset.localhost` 同时加进 `img-src`、`media-src`、`default-src`、
`connect-src`。两个容易漏的点：

1. `media-src` 原本**不存在**，会回退到 `default-src`，而 `default-src` 里那个
   `asset://localhost` 匹配不到真实 URL，所以视频预览同样被拦 —— 补 `default-src` 只是兜底，
   `media-src` 要单独写全（视频还要留 `http: https:`，网络壁纸是真的走 URL 的）。
2. `assetProtocol.scope` 是 `["**"]`，也就是**授权一直是通的**，坏的可控性只出在 CSP 这一层；
   不要看到 scope 就以为没问题。

同批把 `script-src 'self'` 保留（不放开 inline script），只放 style 的 `unsafe-inline`
—— 各 html 入口的内联底色样式需要它。验证：`scripts/check.cmd` 全绿；**必须真机看**，
判据是盒子图标、序列缩略图、视频预览同时出现，且控制台不再报 CSP violation。

## 2026-10-11 · 引擎壁纸窗把用户的桌面盖成了黑底

真机截图：启动后整个桌面是纯黑的，盒子还在，壁纸没了。而代码自己的注释写着
（wallpaper-main.tsx:139）**"Transparent mode — the OS shows the wallpaper, nothing to sample"**
—— image 模式下这个全屏窗口本来就该是透明的，只承载 FX 画布和盒子层。窗口建出来确实
`.transparent(true)` + `always_on_bottom(true)`，可是页面里有**两层不透明底色**盖在上面：

1. `wallpaper.html` 的内联样式 `html, body, #root { background: #000; }`；
2. 页面根 div 的 `background: "#0b0f14"`。

`kind` 是 `image`/`system_image` 时中间那层媒体渲染的是 `null`，于是露出的就是这两层黑。
透明窗口 + 不透明页面 = 一块结结实实的黑板压在 OS 壁纸上。

改法：两处都换成 `transparent`。另外把页面的**初始** payload 从 `{kind:"gradient"}` 换成
`{kind:"none"}`（新增到本地类型联合里，渲染时和 image 一样画 null）—— 原来在
`wallpaper_current` 返回之前会先刷一层蓝色渐变盖住桌面，而这个调用是 `.catch(() => undefined)`
的，一旦失败那层渐变就**永久**留在桌面上。现在"没被告知要画什么"就等于"不画"。

顺带确认了两件相关的事：`payload.kind` 为 `gradient` 且 `path` 为空既是用户主动选的渐变、
也是没应用过任何东西时的默认值（`WallpaperPayloadDto::default()`），两者在线上无法区分，
所以不能拿它当"别遮挡"的信号 —— 只能用页面初始态；另外退出还原路径
（`restore_system_state`）确实会用 `cfg.original_wallpaper` 把 OS 壁纸换回去，这块没坏。

验证：`scripts/check.cmd` 全绿（typecheck + vite：`wallpaper.html` 0.62→0.78 kB、
`wallpaper-*.js` 5.44→5.45 kB，说明改动真的进了产物）。**只能真机看**：启动后应该直接看见
自己的桌面，盒子浮在上面；只有主动选了渐变/颜色/视频时桌面才被换掉。

## 2026-10-11 · IPC 契约全量对账：六类"两边对不上"只有一处真错

`panel` 那类断线的根因是**前端和 Rust 从来没被机器地对过账**，所以这次把 87 个
`#[tauri::command]` 和 150 个 `invoke()` 调用点全部脚本化对账，六类各扫一遍：

1. **命令存在性**：`invoke("…")` 指向不存在的命令 —— 0 处（上一批删掉的 24 个是最后残留）。
2. **参数名**：Tauri 默认按 **lowerCamelCase** 取参数（`tauri-macros/wrapper.rs` 的
   `ArgumentCase::Camel`），脚本把每个发送的 key 反向映射后与签名比对 —— 只有
   `dock_set_settings` 少发 `custom_x`，而那是**故意**的：`Option<i32>` 缺键在 Tauri 2 里
   走 `deserialize_option → visit_none`（`tauri/src/ipc/command.rs:134`），命令内部
   `unwrap_or(current.custom_x)` 保住自由拖拽出来的 x，不是 bug。
3. **返回结构体字段名**：19 个序列化结构里 16 个 `rename_all = "camelCase"`，另外 3 个
   （`WeatherSnapshotDto`/`WallpaperPayloadDto`/`RunMarker`）用字段级 `#[serde(rename)]` ——
   没有任何一个字段是"线上 snake_case、TS 读 camelCase"。
4. **手写 `json!` 返回的 key**：全部单个词或已经是 camelCase（`byCategory`）—— 0 处不一致。
5. **命令名与实现是否相符**：35 个短函数体逐个看过，都是薄委托给真实实现，**没有返回假的
   桩命令**。
6. **事件 payload 形状**：`panel://suspend{…}`/`wallpaper://changed{kind,path}`/
   `boxes://state{layerEnabled}`/`wallpaper://video{playing,muted,volume}`/`desktop://icons{hidden}`
   与 emit 侧逐字段对齐 —— 0 处不一致。

这六类已经固化成 **`scripts/audit-ipc.mjs`**，并且挂在 `scripts/check.cmd` 的**每一种模式**
最前面（几百毫秒的纯源码解析，不需要构建）：命令存在性、参数名、序列化字段名、`json!` key、
`emit`↔`listen` 事件名。以后再加一个只有单边存在的 IPC，`check.cmd` 直接红。

真正错的是**第 7 类：同一个系统状态被两个命令用两套规则拥有**。`dock_set_enabled(true)` 会强制把系统任务栏收起来；`dock_set_settings` 却按
`settings.autohide_taskbar`（默认 false）重新下发 —— 于是"开 dock → 拖一下图标大小滑杆"
就把任务栏重新放回来，压在 dock 底下。顺带 `dock_set_settings` 还 `let _ =` 吞掉了
`SHAppBarMessage` 的失败，前端照样显示"Dock 外观已更新"。

现在两条命令共用一条规则：`autohide = 用户勾选 || dock 正在运行`，`taskbar_autohide_forced`
记的是这个**有效值**，退出还原路径不用改就仍然正确；失败不再静默，按 `dock_set_enabled` 的
方式回一条消息（设置已保存，只有任务栏那步没成）。

验证：`scripts/check.cmd --test` 全绿、17 个单测通过、0 警告。**这条改动会真的动任务栏**，
只能真机验：dock 开着改图标大小，任务栏不该冒出来；dock 关掉且没勾"自动隐藏"，任务栏该回来。

## 2026-10-11 · 左下角热角：半秒驻留 + 开/关，而不是路过就砸出面板

面板刚被修活，热角就暴露出一个新问题：**它压在 Win11 的开始按钮上**。原来的逻辑是
"进入角落的那一帧立刻 `show_panel()`"，于是每一次往左下角去点开始，都会把一个
520×640、还抢焦点的面板砸在正在干活的窗口上，而且**没有任何手势能把它收回去**。

现在：
- `CORNER_DWELL = 500ms` —— 指针得在角落里停住（80ms 的采样至少连续 6 次命中）才算请求，
  路过不算；
- 触发的是 `platform::toggle_panel()`：面板没开就开，已经开着就收起 —— 同一个手势能开也能关；
  托盘「文件面板」和 Ctrl+Alt+F 仍然是"总是打开"，那是明确的点按，不需要犹豫。
- 可见性的读取也放进 `run_on_main_thread` 里（连同建窗），worker/hook 线程不碰窗口状态。

验证：`scripts/check.cmd --test` 全绿、17 个单测通过。**热角本身只能真机验**：慢慢划过左下角
不应弹面板；停住半秒弹；再停半秒收；期间不该影响开始按钮。

## 2026-10-11 · 面板第一次真的能打开，先补它身上三处立刻会撞上的事

上一批让 `panel` 窗口真的被创建之后，这个页面第一次有运行时的机会，读完发现：

1. **文案里的快捷键是假的**：状态行写 `Ctrl+Shift+F 呼出`，而 Rust 注册的是
   `RegisterHotKey(hwnd, 2, 0x0006, 0x46)` = Ctrl+**Alt**+F（desktop_shell.rs:532）。
   照着文案按键的人永远等不到反应。顺带把另一条 Ctrl+Alt+D 也写进去。
2. **窗口没有标题栏，也没有任何东西可拖**：`decorations(false)` 而整个项目零个
   `data-tauri-drag-region` —— 面板建出来就再也挪不动。现在标题行可以拖，行内的按钮不受影响。
3. **落点和打开它的手势无关**：热角在屏幕左下角，面板却开在正中间。新增
   `windows::place_panel()`：停在主屏工作区左下角、任务栏上方 16px，且**只在首次创建时**定位，
   之后用户拖到哪就在哪重开；工作区放不下这个尺寸（小屏/高 DPI）就干脆不定位，
   不做会把窗口推出屏幕的摆放。

同类审计收尾（找的是 panel 那种"两边都对不上"的缺陷）：把 Rust 侧所有 `emit` 的事件名跟前端
所有 `listen` 的名字逐条对了一遍。`wallpaper://video` 确实有人听（wallpaper-main.tsx:104，只是写成
多行、上一版 grep 没抓到），`nextdesktop://display` 也确实由 display_watch 发出 —— 除 panel 之外没有
第二起"发了没人听"或"听了没人发"。窗口标签同样对了一遍：main / wallpaper / panel / start 都有
创建方；`fx` 只剩若干 `if let Some(w) = get_webview_window("fx")` 的隐藏操作，属于无害空转，留着。

**只能真机验证**：托盘「文件面板」→ 面板出现在左下 → 拖标题行能移动 → 收起 → Ctrl+Alt+F 再开，
位置保持用户拖到的地方。

## 2026-10-11 · 前端一次都没调用的 24 个 IPC，和那个从来没被创建过的 panel 窗口

审计方法：把 `packages/app-ui/src/**` 里所有 `invoke("…")` 的名字列出来，跟 `generate_handler!`
的注册表对了一遍。**24 个命令**是 Rust 侧写着、前端从来没调过的：
`spike_status` `spike_attach_desktop` `spike_detach` `windows_show` `windows_hide` `main_focus`
`rain_debug_toplevel` `rain_desktop_remount` `rain_status` `backup_daily_now` `desktop_icons_status`
`wallpaper_rect_debug` `wallpaper_apply_solid` `boxes_create_mapped` `dock_block` `folder_items`
`dock_move` `running_apps` `focus_window` `close_window` `battery_status` `show_panel_window`
`zones_set_applied` `box_files`。（`dock_unblock` 差点被误删 —— dock-manager.tsx:158 确实在调，留下了。）

删掉命令入口之后，靠它们养着的死代码整座塌下来（43 条 dead_code 警告 → 0）：

- `platform::windows` 里那套 Progman/WorkerW 挂接实验：`attach_desktop`、`resolve_desktop_parent`、
  `find_progman` / `find_workerw` / `find_shell_defview` / `enum_workerw_proc` / `spawn_workerw_once`、
  `fit_window_to_primary`、`focus_main_window`、`bring_main_to_front`、`hide_surface_windows`、
  `wallpaper_rect_debug`、`rain_debug_toplevel` / `rain_desktop_remount`。这条路只有
  `NEXDESK_EXPERIMENTAL_DESKTOP=1` 才走得到，而唯一入口就是被我删掉的 `spike_attach_desktop`；
  引擎壁纸从来都是普通顶层窗口置底（WebView2 挂到桌面上经常不画，这是当初的结论）。
- 跟着失效的 FFI 也删了：`GetWindow` / `GetShellWindow` / `SendMessageW` / `SetForegroundWindow`、
  `WPARAM` / `LRESULT` 别名、`WM_SPAWN_WORKERW` / `GW_HWNDNEXT` / `SW_RESTORE` / `HWND_NOTOPMOST`。
- `dock::{move_item, folder_items, battery_status}`、`desktop_boxes::{create_mapped_box, box_files}`、
  `rain_native::describe_desktop`。映射盒子的真实路径是 App.tsx:456 走 `boxes_save`。

然后是审计过程中撞见的真问题：**panel 窗口从来没被创建过**。`tauri.conf.json` 只声明 `main`；
`ensure_panel()` 没有任何调用者；`emit_show_panel_event()` 只 emit 一个 `panel://show`，而前端
没有任何 `listen("panel://show")`。于是三条打开面板的路 —— 托盘「文件面板」、左下角热角、
Ctrl+Alt+F —— 全是静默无效，而 `panel-main.tsx` 这几天一直在被改动，运行时根本到不了那里。

现在 `platform::show_panel()` 负责懒创建 + 显示，整段放在 `run_on_main_thread` 里（热角轮询和
`WH_MOUSE_LL` 回调都不在主线程，而在别的线程运行时新建 WebView 以前把整个应用死锁过）；
创建失败写 blog，不再静默。

验证：`cargo check` 0 警告、17 个单测通过、`scripts/check.cmd` 全绿（产物里 panel chunk 22.14 kB
仍在）、`--selftest` 正常收尾。面板真正弹出来仍要真机点一次托盘菜单 —— 这是它第一次有机会被打开。

## 2026-10-11 · 色键任务栏：失败路径会把任务栏弄丢

`taskbar_colorkey_set(true)` 原来的顺序是：先 `SetWindowLongPtrW(ex | WS_EX_LAYERED)`，
**再**去取背景色，取不到就 `return Err`。而一个带 `WS_EX_LAYERED`、却还没调过
`SetLayeredWindowAttributes` 的窗口是**什么都不画**的 —— 于是"取色失败"这条错误路径
的真实后果是任务栏整条消失，而且函数返回的是 Err，看起来像"什么都没改"。
`SetLayeredWindowAttributes` 自己失败时同样留着那位子不回滚。

现在：
- 先 `PrintWindow` 取色（这一步不需要 layered 位），失败就直接返回，任务栏一点没动；
- 加 `WS_EX_LAYERED` 后**读回校验**，被外壳拒绝就报错（`SetWindowLongPtrW` 的返回值
  判不出失败 —— 0 可能只是原来的旧值，只能回读）；
- `SetLayeredWindowAttributes` 失败就把 ex 位还原回原值，错误文案改成"已还原原来的样式"；
- 关闭分支同样回读校验，色键位没摘掉时报错，而不是照旧返回"已关闭"。

同一类的 `taskbar_apply_alpha`(半透明档) 没有改：它失败时 200ms 的重应用循环会持续补，
而且上层文案本来就写着"系统暂未接受，后台持续重试中"，谎报的只有色键这一条。

**只能真机验证**：色键是实验档，`--selftest` 不碰它（它会改活动任务栏）。要验的是
切到色键 → 任务栏变透明且图标还在 → 切回默认能恢复；以及 XAML 层找不到时的报错。

## 2026-10-11 · 自定义整理规则把失败说成"跳过"

`organize_by_rules` 只返回 `(moved, skipped)`，而 `skipped` 里混着三种完全不同的事：

| 情况 | 本来上报 | 应该 |
| --- | --- | --- |
| 没有规则匹配（正常，文件留在桌面） | 跳过 | 跳过 |
| 规则指向的盒子已被删除 | 跳过 | 失败 |
| 盒子没设目录（规则不可能生效） | 跳过 | 失败 |
| `rename` 返回错误（文件被占用/权限/跨卷） | 跳过 | 失败 |

用户点「立即整理」看到"移动 3 个，跳过 5 个"，永远不会知道其中一个是**他的 PDF 规则
指向了一个已删除的盒子**，或者那份 docx 正被 Word 占用而根本没挪走。对照内置分类的
`organize_desktop`：它一直有 `errors` 列表和 copy→delete 兜底，说明这不是项目的取舍，
只是自定义规则这条后加的路径漏了。

现在返回 `(moved, skipped, failed)`，三种失败各写一行运行日志（带文件名、盒子 id、
`rename` 的 OS 错误），面板文案改成「移动 N 个，留在桌面 M 个，K 个没能移动（详见日志）」。
`failed` 不并进 `skipped` 是关键：前者需要用户去修配置或解锁文件，后者什么都没发生。

## 2026-10-11 · 桌面鼠标钩子与两个热键：失败不再无声

`install_desktop_dblclick_hook` 里是 `let _ = SetWindowsHookExW(WH_MOUSE_LL, ..)`，
`RegisterHotKey` 两处也是 `let _ =`。这三处失败都没有任何痕迹，而 worker 的
`POLLED_TICK`(250ms) 兜底让热角继续能用 —— 也就是说钩子没装上时，用户只发现
"桌面上双击/右键没反应"，日志里却一切正常。这类 bug 排查成本最高，因为唯一的
证据（日志）在撒谎。

- 钩子：安装结果写进运行日志（成功带句柄值，失败带 `GetLastError`），注释里点明
  为什么必须写 —— 兜底路径正是失败不可见的原因。
- 热键：`Ctrl+Alt+D`(隐图标) / `Ctrl+Alt+F`(开面板) 注册失败各写一行，说明面板仍然
  在宣传这个快捷键。1409 就是被别的应用抢走了，这是最常见的实际原因。
- `--selftest` 那句 `hot corner + hotkey + dblclick installed on setup` 是**假话**：
  探针在 `tauri::Builder`/setup 之前就返回了，它压根没安装任何东西。现在改成
  "由 setup 安装，本探针跳过 —— 安装结果看运行日志"。

顺带加了模块内私有的 `last_error()`：`GetLastError` 必须紧贴失败的那次调用，
所以只能由各调用点自己取，helper 只负责省掉重复的 `extern` 声明。

## 2026-10-11 · dock 运行窗口槽位会被"接班人"继承

`run_order_assign` 用「窗口第一次出现」的递增序号给运行窗口定位，这是对的（按 z-order 排
会随用户点哪个窗口而乱抖）。错的是 key **只有 HWND**，而且**从不清理**：

1. Windows 会回收句柄。关掉一个程序后，很快就有别的窗口拿到同一个 HWND，于是这个新程序
   直接继承死者那个格子 —— 出现在一排图标的中间，而且**永远不会移动**，因为 map 里已经有
   这个 key 了。用户看到的就是"随机插队且钉死"。
2. map 只增不减，一个长会话里每次窗口创建都会留一条。

现在 key 改成 `(hwnd, exe)`，并在每轮枚举后 `run_order_prune`：
- 这轮见到了但 exe 对不上 → 删（就是句柄被别的程序接手的时刻）；
- 这轮没见到但 `IsWindow` 还有效 → **保留**。这一半很关键：UWP/Store 应用被 DWM cloak
  掉的时候会从 `running_apps()` 里消失一轮，如果按"没见到就删"处理，它回来时会被甩到最
  右边，那是新的可见抖动。同名 exe 重开也仍然落回原来的格子，符合任务栏的行为。

`alive` 集合在图标加载**之前**构建：某次图标读取失败被 `continue` 掉的窗口不算消失，否则
一次失败就会让它丢格子。

`HashMap::new()` 不是 const，静态量用 `LazyLock` 包（原代码是函数内 `static Option<HashMap>`
+ 每次判断 `is_none()`，现在两处共用模块级 static，锁顺序固定为 MAP→NEXT）。新增 2 个单测：
句柄被不同 exe 接手必须拿新格子；`GetShellWindow()` 的句柄在一轮缺席后必须保留原格子
（沙箱里这条真的跑到了 `IsWindow` 分支，没有走 skip）。测试 15 → 17。

## 2026-10-11 · 「隐藏桌面图标」以前从来没真正生效过

用户可见的两个假象，根因都在 `desktop_shell.rs` 这一小块：

1. **注册表写错了类型**。`HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\HideIcons`
   必须是 **REG_DWORD**，老代码写的是 REG_SZ 的 `"1"`/`"0"`。`RegSetValueExW` 对类型
   完全不设防 —— 它返回 0（成功），日志也记成功，但 Explorer 读它时按 DWORD 解释，
   REG_SZ 直接被忽略。表现就是：当场用 `ShowWindow` 隐了，**重启 Explorer 后图标又全部回来**，
   而且没有任何报错可查。更糟的是这条值项本来就归 Explorer 管（右键桌面 → 查看 →
   显示桌面图标，写的就是 REG_DWORD），我们用 SZ 盖上去等于**弄坏了用户在系统菜单里
   自己设的那个开关**。现在写 DWORD，并且因为 `RegSetValueExW` 是连类型一起替换，
   老版本留下的那条坏 REG_SZ 会被这次写入顺手修好。
   本机 `--selftest` 实测读到 `HideIcons=REG_DWORD(1)`，说明用户确实从系统菜单里隐过图标。
2. **找不到图标层时谎报成功**。`SHELLDLL_DefView` 没找到（某些 WorkerW 布局、或图标层
   已被别的程序摘掉）时，老代码仍然翻动 `ICONS_HIDDEN` 并写注册表，然后返回成功。
   后果不只是骗了 UI：状态位从此和真实桌面不同步，**之后每次 toggle 都朝反方向走**，
   也就是「按钮按了没反应」那个症状。现在这条路径 `blog` 一行、返回 `Err`，
   状态位和注册表都不碰。`toggle_desktop_icons` / `desktop_icons_toggle` /
   `desktop_icons_set` 一路改成 `Result`，面板按钮补 `.catch`（`boxes-manager` 原本就有），
   内部 3 处 toggle 站点改 `if let Ok(..)` 才发事件，5 处开机自动修复站点显式 `let _ =`
   —— 那几处是尽力而为的还原，不该因为图标层不存在就让启动失败。
3. **加了一个只读探针**：`--selftest` 现在打印 `hide-icons registry:`，直接报告 Explorer
   会看到什么（`REG_DWORD(n)` / `REG_SZ — WRONG TYPE` / `absent`）。写 API 的返回值在这里
   证明不了任何东西，所以必须把类型读回来。
4. 顺带把 `RegOpenKeyExW`/`RegQueryValueExW`/`RegSetValueExW`/`RegCloseKey` 合并进
   `win32.rs` 统一声明（原先 5 个模块各自 `extern` 一份，签名写法都不一样），
   `RegDeleteValueW`/`RegGetValueW` 只用一次，留在原地。

**仍需真机确认**（沙箱里改不了 Explorer 重启）：隐图标 → 重启 Explorer 进程 → 图标应保持隐藏；
以及盒子层开着时切换图标显隐，重启后设置仍对得上。

## 2026-10-11 · 分区编辑器原来没有任何入口 + %TEMP% 烘焙图无限累积

1. **整个 DeskMakeover 分区功能在 UI 里不可达**：`zone-editor.tsx` 有 660+ 行完整实现
   （画布绘制、半格吸附、拖拽建区/移动/八向缩放、材质与标题样式、预设布局、烘焙应用、
   一键还原），Rust 侧 5 条命令全部注册（`zones_get/save/capture_snapshot/set_applied/
   restore` + `wallpaper_apply_baked`），`shared/zones.ts` 的 zone 数学和绘制也齐全 ——
   但**没有任何文件 import 过 ZoneEditor**。同时 `panel-main.tsx` 自己调 `zones_get`
   把结果存进 `zones`/`zonesRef`，而这两个 state 从头到尾没有被读取。也就是说后端和
   算法都在，只差一个入口。
   现在给面板加了第三个标签「分区」，`wallpaperPath` 用 `wallpaper_current` 取。
   **取值时机是关键**：烘焙前的快照存的是*路径*不是字节，所以必须在打开标签时才读，
   不能挂载时读一次 —— 用户可能在同一个面板会话里从「文件」页换过壁纸，快照就会指到
   旧的上面。顺手删掉面板里那份重复且无人读取的 zones state（ZoneEditor 自己会 load）。
   验证方式很实在：vite 产物从 55 个模块变 56，`panel-*.js` 从 3.85 kB 涨到 22.08 kB，
   说明这个组件真的进了面板包，而不是只加了个 import 被 tree-shake 掉。
   两个待真机确认项（本机 `--selftest` 覆盖不到 webview 渲染）：
   - 面板 CSP 是 `img-src 'self' data: blob:`，没有列 `asset:`/`http://asset.localhost`，
     而 ZoneEditor 靠 `convertFileSrc(wallpaperPath)` 把壁纸喂进 canvas。若被 CSP 拦掉，
     它会走 `img.onerror → 渐变兜底`，表现是**画布显示深色渐变而不是你的壁纸**，
     此时烘焙出来的就是渐变图。修法是在 `img-src` 里加上 asset 协议（属于放宽安全边界，
     所以没有顺手改）。
   - 面板窗口尺寸是否容得下画布 + 工具栏（画布按容器宽度自适应，16:9）。
2. **每次应用分区都在 `%TEMP%` 留一张全屏 PNG，且永远不删**：`wallpaper_apply_baked`
   用 `timestamp_millis()` 生成新文件名，单张约 1–5 MB，重度用户点多少次就多几张。
   现在 `desktop_zones::gc_temp_bakes(3)` 在应用成功后清理，只保留最新 3 张。
   **两个不能碰的东西**：(a) 最新那张可能就是当前生效壁纸；(b) `zones_restore` 是
   重新应用快照*路径*，且只判断 `.exists()` —— 如果 GC 把快照那张删了，一键还原会
   **静默变成空操作还返回成功**，桌面上分区依然在。所以 `protected_name` 传快照的文件名，
   永远跳过。
   排序用文件名里嵌的毫秒而不是 mtime（mtime 会因复制而变，文件名不会说谎），
   非数字后缀的同前缀文件一律视为别人家的、不删。文件名模式从 `lib.rs` 的内联
   `format!` 挪进 `desktop_zones::temp_bake_path()`，写入者和 GC 共用同一个常量 ——
   否则两边字面量一旦漂移，GC 就会安静地什么都能不到。
   GC 逻辑接受 `dir` 参数，因此单测不需要碰真实 `%TEMP%`（顺带发现沙箱里 `%TEMP%`
   根本不可写，测试目录只能在 `target/` 下）。测试 13 → 15。

## 2026-10-10 · 把「IP 自动定位」做成真功能，并算清免费额度

上一节把 `mode` 的默认值改成 `manual` 是因为当时**根本没有自动解析器**。现在补上，
默认值又翻回 `auto` —— 这次是诚实的。

1. **`spawn_startup_geolocate()`**：每次启动**只解析一次** IP 位置，排在
   `spawn_weather_refresher` 的 15 秒首轮之前（自己在 8 秒），这样首轮挂件读到的就是
   刚解析出的坐标，而不是上次遗留的。两条硬门槛：`weather.enabled == false` 或
   `mode != "auto"` 时**一个请求都不发** —— 没开天气层的机器不消耗任何额度，用户手工
   选过城市（`manual`）的永不被覆盖。解析失败就保留原位置并记一行日志，不会把城市清成
   空串。
2. **额度核算**（这是不改成「定时重解析」的依据）：
   - Open-Meteo：免费非商用、无需 key，公平使用上限约 1 万次/天。现在的 10 分钟一轮
     = **144 次/天 ≈ 4,300 次/月**，约占上限的 1.4%。失败时退到 2 分钟（最坏 720 次/天，
     仍远低于上限）；全屏/电池挂起期间只是 60 秒后重新判断，**不发请求**。
   - IP 定位：成功即在第一个端点返回，只有前面全挂才会依次打到 4 个端点。ip-api.com
     免费档约 45 次/分钟且只有 HTTP，ipapi.co 免费约 1,000 次/天，ipinfo.io 无 token
     同样限流 —— 按「开机一次」的量级（哪怕一天重启五次）离上限差两个数量级。
     正因为如此，**没有**把 IP 重解析塞进 10 分钟天气循环里：那会把一份小额度
     变成和天气同等频率的消耗，而位置几小时都不会变。
   - 城市搜索（geocoding）只在用户主动点搜索时发，无轮询。
3. **`weather_geo.rs` 的端点表有重复**：5 个条目里第 0 个和第 3 个是同一个
   `http://ip-api.com/json/?fields=...`（标签还叫 `ip-api.com-proto`，看着像另一个协议
   其实完全一样）。定位失败时白烧两次 ip-api 的额度，删成 4 个。
4. **`config::set_weather_location()`**：位置字段的写入原本在命令里手铺五个字段，
   新增的启动解析器如果再铺一遍就可能漏一个（比如忘了写 `mode`）。抽成单一写入者，
   命令和启动任务共用。

## 2026-10-10 · 三处「用户看得见」的缺陷：文件页误设壁纸、桌面调试条、天气定位方式撒谎

这一批全部在前端可见路径上，`--selftest` 覆盖不到，靠 typecheck + 单测 + 代码读证。

1. **面板「文件」页点任何文件都会去设壁纸**。`panel-main.tsx` 的 `openItem` 在非目录
   分支直接 `wallpaper_apply`，没有任何类型判断 —— 点一个 PDF/zip 会走设壁纸流程并报
   错。现在只有真正能当壁纸的后缀（图/视频）走 `wallpaper_apply`，其余交给
   `shell_open`（用系统默认程序打开）。后缀判断从 `it.path` 换成 `it.name`（同一
   判断，但配合新的 `VIDEO_EXT`/`IMAGE_EXT` 常量复用），并把列表图标从
   `isDir ? "📁" : "🖼️"`（所有文件都显示图片图标）换成按类型分流的 `glyph()`：
   目录/视频/图片/其它。
2. **桌面左上角长期挂着开发读数**。`wallpaper-main.tsx` 的调试条是无条件渲染的
   `{fxInfo} · {kind} · ok`，fps/preset/遮挡物计数直接压在用户桌面上。改成
   **只在 `imgError` 时出现**的错误条（深红底、`role="status"`），保留 `fxInfo` 作为
   副行供排错；fps/preset 这类读数已由 `--selftest` 和
   `%TEMP%\nextdesktop-boxes-debug.log` 提供，不需要占用桌面。
3. **`weather.mode` 三处不一致，合起来是一个撒谎的字段**：
   - 配置默认值和前端 `emptyCfg()` 都写 `mode: "auto"`，但坐标是硬编码的北京
     （`config.rs`），而全仓没有任何地方消费 `mode` —— 唯一会写 `"auto"` 的
     `geoIp()` 只由「IP 自动定位」按钮触发，启动时从不自动定位。默认值因此声称
     了一个并不存在的解析器。改成 `"manual"`（= 只有用户操作才会变），语义诚实。
   - 更实际的坑：`WeatherConfig` 用的是 **derive 出来的 `Default`**，而容器级
     `#[serde(default)]` 恰恰查的就是它。所以配置里只要有一个不完整的 `weather`
     对象（缺 lat/lon），就会落到 `lat 0, lon 0` —— 几内亚湾的 Null Island，
     城市空字符串，而 `fetch_current` 还会正常返回成功，表现为「天气死活不对但
     没有任何报错」。按同文件 `SequenceItem`（130 行）已有的写法，给
     `WeatherConfig` 手写 `Default` 返回北京兜底，并让 `AppConfig::default()`
     直接复用 `WeatherConfig::default()`，消掉两份重复的字面量。
   - UI 上 `mode` 原样输出英文 `auto`/`manual`，现在显示「IP 定位 / 手动选择 /
     内置默认」；第三分支不是装饰 —— 修 bug 前落盘的配置里确实可能是空字符串。
   补 1 个回归单测 `partial_weather_object_never_lands_on_null_island`，测试 12 → 13。

## 2026-10-10 · 去掉最后一处固定轮询 + 两个会导致线程死亡的 clamp

第二轮审计（这次逐条按名字全仓 grep 并读到定义行才动手）里确认的三处：

1. **`box_watch` 不再每 2 秒重读盒子配置**。原来等待句柄集的「重建周期」是
   `WaitForMultipleObjects(2000)` 的超时，等于把刚删掉的轮询换到了 Rust 侧
   （每 2 秒一次 `load_boxes()` 读盘 + JSON 解析）。现在等集里多带一个
   `CreateEventW` 自动重置事件，`desktop_boxes::save_boxes` 成功后
   `box_watch::request_rebuild()` 直接 `SetEvent`，线程立刻按新目录集重挂；
   超时退化成 20 秒兜底（只防「没经过 save 的外部改动」）。
   坑：`OnceLock<*mut c_void>` 不能放进 `static`（裸指针不是 `Sync`），
   改成 `OnceLock<isize>` 存句柄数值。
   `--selftest` 的探针同步扩到这条新路径，本机实测
   `folder watch probe: write=true wait=0 signalled=true wake_event=true`。
2. **拖拽 dock 的两处 `i32::clamp` 会 panic**。`dock_native.rs:1617/1619` 写成
   `.clamp(env.left, env.right - sh.width)`：当可用区比 dock 还窄（合并工作区、
   或 `monitors.rs` 兜底的 800×600 虚拟屏）时 `min > max`，`clamp` 直接 panic，
   而这段跑在 dock 线程上 —— 表现是 dock 整个消失。抽出纯函数
   `clamp_into_env(desired, min, max_edge, size)`（上界 `.max(min)`），
   和同文件其它四处摆放代码（`align_x` 527、拖到屏内 1729、预览卡 3271/3452）
   已有的 `.max(...)` 保护对齐 —— 拖拽这两处是唯一漏掉的。补 2 个单测（左屏负
   坐标、信封比 dock 窄）。测试 10 → 12。
3. **空图标缓冲区同样会 panic**：`blend_icon_scaled` 的源尺寸来自
   `isqrt(icon.len()/4)`，图标解码失败时 `src_size = 0` →
   `.clamp(0, src_size - 1)` = `clamp(0, -1)`。函数开头加「没有可用像素就
   直接返回」的前置判断（图标是从任意 .lnk/.exe 里取的，属于外部数据边界）。
4. **设置中心不再永久压在所有应用之上**：`focus_main_window` 注释写着
   「bring-to-front 之后取消 topmost」，但代码是两句 `let _ = HWND_NOTOPMOST;`
   / `let _ = HWND_TOP;` 空表达式，同时还 `set_always_on_top(true)`。现在做
   成真正的 TOPMOST→NOTOPMOST 一次性置顶（非前台进程唯一可靠的置顶写法），
   去掉 always_on_top；`HWND_TOP` 常量因此无人引用，删掉。

## 2026-10-10 · 盒子层三处真实缺陷

代码审计（两个 Explore 子代理）在这三处给出证据后我逐条看过源码才动手：

1. **进子目录/切标签后列表还是旧目录**：`refreshFiles` 的触发条件是
   `filesMap[id] === undefined`，而这个 map 只按盒子 id 存 —— 目录一变，条目
   已存在就不再重列。改成用 `cwd[id] !== b.folder` 判断（`cwd` 本来就是
   「这批文件来自哪个目录」），一次事件也不会重复拉盘（effect 依赖仍是 folderKey）。
2. **面板调主题，桌面不生效**：`boxes_theme_set` 写完盘只发 `boxes://changed`，
   而盒子层的这个 handler 只重读 `boxes`，`settings` 只有 `load()` 会读 —— 于
   是透明度/模糊/标题栏要等到下一次目录变更（或壁纸窗口重启）才反映出来。
   handler 里补 `setTheme({ ...DEFAULT_THEME, ...r.settings })`。
3. **降序把文件夹也翻到底部**：`sortItems` 先在比较器里做「目录优先」，再对整
   个结果 `reverse()`，方向因此也作用在分组上。把方向移进比较器
   （`dir * cmpKey(a, b)`），目录优先无条件保留。

**审计可靠性教训**：两份报告都有编造的标识符（`dock_settings` 命令、
`theme_overridden`、`keep_awake`、`nextdesktop://weather-refresh`、`organize_execute`
扫用户目录、`theme/` 目录、`legacy-store.ts`、`wallpaper-anim.tsx`），实际都不
存在；`DockSettings` 的 11 个字段全被消费（原生 dock 右键菜单 +
`dock-manager.tsx` 的外观卡片，保存后 `native_request_config_reload()` 立即生
效），`organize_by_rules` 用的是 `known_desktop_dir()`。
自己也差点把一次 grep 漏判写进结论：`platform::is_enabled()` 其实存在，它在
`platform/boxes_layer.rs:64` 返回盒子层开关（不在 `platform/mod.rs`，只 grep 一
个文件就下「编造」的结论是错的）。
**规矩：子代理给的每条结论，要按名字在全仓 grep + 读到定义行，才能进代码或进日志。**

复核后确认还真实存在、留待处理：`panel-main.tsx:61-77` 文件页对任何非目录项
一律 `wallpaper_apply`（点 PDF 去设壁纸）；`zone-editor.tsx` 的 `ZoneEditor`
全仓无引用（分区功能前端没有入口，Rust 侧只在 `wallpaper_apply_baked`
lib.rs:1135/1161 与 `zones_restore` 里自用）；`wallpaper-main.tsx:308-326` 的
`preset · intensity · fps` 调试条无条件常开。

## 2026-10-10 · 盒子目录改内核通知驱动 + release 构建配置

1. **`box_watch`：5 秒轮询 → `FindFirstChangeNotificationW`**。原来盒子层在
   WebView 里 `setInterval(5000)` 逐个 `folder_list`：每 tick N 次 IPC + 一轮磁盘
   遍历，永不停歇，而 Explorer 拖进来的文件还是要等最多 5 秒才出现。现在 Rust 侧
   一个线程为每个盒子目录（含 tabs 的目录，去重、上限 60 —— `WaitForMultipleObjects`
   只吃 63 个句柄）开一个变更通知，`WaitForMultipleObjects` 等待任一命中就复用已有
   的 `nextdesktop://boxes-refresh` 事件；700ms 去抖（拷 200 张照片只刷一次），2 秒重建
   句柄集（这是新增/删除盒子、重命名目录的纳管路径，重建只是 `exists()` + 一次内核
   调用，不是列目录）。只监听直接子项（`subtree=0`）：盒子列的就是这一层，递归进
   Pictures 会被每个子目录刷屏。
2. **前端**：删掉 `setInterval` 那个 effect，监听里改成 `load()` 返回盒子列表后
   再逐个 `refreshFiles` —— 不在 `setState` updater 里发 IPC（StrictMode 双调用会
   重复拉盘），并保留 `enabled` 门槛：盒子层关闭时不再因为目录写入白做 IPC 往返。
3. **非 GUI 验证**：`--selftest` 增加 `folder watch probe`（临时目录挂通知 → 写
   文件 → `WaitForSingleObject(2000)`），本机实测
   `write=true wait=0 signalled=true`；机制闭环，端到端延迟需真机拖一次文件复核。
4. **踩坑（重要）**：`scripts/check.cmd --test` 会 `SKIP_FE=1`，**不跑 typecheck**。
   这次就是被它骗过：`refreshFiles` 用在声明之前（TS2448/TS2454）只有完整
   `check.cmd` 才报。约定：**提交前跑不带 flag 的 `scripts/check.cmd`**，
   `--test` 只用于纯 Rust 迭代的快速回路。
5. **release 配置**：`opt-level=3` + `lto="fat"` + `codegen-units=1` +
   `strip="symbols"`（首次 release 6m25s，产物 14.4MB）。`panic="unwind"` 是刻意
   保留的 —— `lib.rs` 里的 `set_hook` 要靠展开栈把崩溃写进日志，改 `abort` 就只剩
   一个静默退出码。
6. **README** 补「诊断」（`--selftest`、`%TEMP%\nextdesktop-selftest.log` /
   `nextdesktop-boxes-debug.log`）与「系统行为」（多屏+DPI/分辨率变更响应、自动暂停、
   单实例、开机自启 HKCU Run、脏退出自动修复、%APPDATA% 配置）。

## 2026-10-10 · 警告清零 + `--selftest` 成为多屏/DPI 体检入口

1. **cargo 警告 84 → 0**：先把 23 处签名冲突的 Win32 声明收敛到
   `src-tauri/src/win32.rs`（每个导出只声明一次，签名写错在调用点即编译错误）；
   再删 461 行无引用代码（`thumb.rs` 整文件、WebView 时代 `dock::toggle_window`、
   rain 早期自建窗口类、迁移前 `paths.rs` 旧路径函数、若干只有声明没有调用的
   FFI）。`cfg(windows)/cfg(not(windows))` 成对删除，不留悬空桩。
2. **`--selftest` 扩体检项**（只读，不动注册表/壁纸，可在任何机器上一条命令复核）：
   每显示器 `bounds/work/dpi/scale`、`virtual_bounds`、`work_union`、
   按当前 dock 设置预测的**每屏 dock 矩形**、`from_point` 中心命中回环，
   异常直接标 `OFF-VIRTUAL-DESKTOP` / `HIT-TEST-MISMATCH`。
   配套把 dock 摆放规则拆成纯函数 `dock_rect_for` / `dock_preview`，
   新增 6 个几何单测（左屏负坐标、右对齐内缩、custom_x 越界钳制、
   150% DPI 下宽高与底部锚定）。测试 4 → 10。
3. **遮挡物采样两处修正**：
   - `weather_occluders_debug` 走 Z 序用了 `GetWindow(hwnd, 5)`(GW_OWNER)，
     第一步就断 → 日志显示「walked 1 windows」，误以为枚举坏掉；改 GW_HWNDNEXT(2)。
   - 「桌面幽灵」判定原来是纯面积 ≥95%，最大化窗口(2560×1408 = 97.8%)会被
     整片吞掉，正是上一条注释声称要修的那个 case。改为
     **≥95% 且 WS_EX_TRANSPARENT**：shell 的墨迹/岛层仍然跳过，最大化应用
     重新算作遮挡物（边缘水花不再画在它上面）。
   - 本机 `--selftest` 实测：387–389 个顶层窗口里只有 3 个 ≥95%（均为 shell 层），
     普通应用窗口为 0 —— 该会话桌面上没有可见应用窗口，所以**最大化窗口不再被吞**
     这一条只做了代码级验证，需要在真实桌面开一个最大化窗口跑 `--selftest`
     看 `weather_occluders: windows>0` 才算闭环。

## 2026-10-03 · 预览回归:预缩放快照 + SetDIBitsToDevice 1:1 绘制

悬停预览重新启用,Paint 改为安全形态:

- capture 时把快照**就地缩放**到预览卡尺寸(最近邻,O(dst) 像素),
  PREVIEW_SHOT 存小图
- 预览窗口 WM_PAINT 只做 SetDIBitsToDevice 1:1 blit —— 不再对 14MB
  全屏源做 StretchDIBits,排除大源缩放路径的崩溃嫌疑

若仍崩溃:嫌疑收敛到 PrintWindow 跨进程捕获本身(部分窗口/驱动组合),
下轮可加白名单/失败回退。最小化 toggle(上轮)已由用户确认可用。

---

## 2026-10-03 · 运行图标点击 toggle(AttachThreadInput 方案)

- 点击运行图标:**已在前台 → 最小化**(ShowWindowAsync,不阻塞);
  否则 → 恢复/切换(AttachThreadInput 输入队列附加绕过前台锁,
  移除之前的合成 ALT hack —— 那会触发菜单/Alt UI)。

---

## 2026-10-03 · 单实例保护 + 运行窗口稳定排序

1. **单实例**:CreateMutexW("NextDesktopSingleInstance") —— 第二实例启动时
   激活已有主窗口(SW_RESTORE + SetForegroundWindow)并退出。
2. **运行窗口稳定排序**:run_order_assign(首次出现分配递增序号),
   dock 图标位置不再随 Z 序/焦点变化跳到首位。

---

## 2026-10-03 · 悬停预览浮层禁用（原生 AV 无法定位）

PrintWindow 快照方案仍闪退（无 PANIC 行 = 原生 AV，非 Rust panic）。
悬停预览整条链（PrintWindow 跨进程捕获 + 独立预览窗口 Paint + StretchDIBits）
在用户系统上触发 ntdll 堆崩溃，无 dump 无法精确定位。

**决定**：悬停预览浮层暂时禁用（渲染循环跳过整条链），Dock 回归稳定核心：
胶囊 + 图标 + 泳动 + 运行指示点 + 点击切换/启动。堆崩溃的定位需要完整
用户转储（LocalDumps 需管理员注册），后续立项处理。

---

## 2026-10-03 · 颜色通道修复 + 预览改 PrintWindow 快照

- **棕胶囊/图标反色根因**:blend_pixel 按 RGB 序写、DIB 内存是 BGRA ——
  红蓝互换。修正写入顺序 [B,G,R],一处修复覆盖胶囊与图标。
- **预览改 PrintWindow 快照**:DWM 缩略图 + ULW dock 窗口组合触发 ntdll
  堆崩溃(c0000005,两次同偏移)—— 预览浮层改 PrintWindow 静态捕获
  (PW_RENDERFULLCONTENT),无 DWM 合成交互,稳定。
- autohide:Win11 对 ABM_SETAUTOHIDEBAR 支持有限,需用户手动设置
  「任务栏自动隐藏」。

---

## 2026-10-03 · 原生 Dock 显示修复:渲染泵

「看不到 dock」根因:最终版 dock_thread 用了**阻塞式 GetMessage 循环** ——
ULW 窗口不依赖 WM_PAINT 渲染,没人触发就永远空白。

修复:消息循环改为 **PeekMessage 泵 + 固定节奏合成帧**(16ms,与雨层同款
模型),运行窗口 2s 刷新、悬停 350ms 预览逻辑并入循环。

沙箱截图:胶囊 + 10 个运行应用图标 + 指示点全部正确渲染 ✓。

---

## 2026-10-03 · 原生 Dock 交互定稿:点击切换 / 悬停预览 / 分区穿透

用户反馈"点击出大框"与"样式差"后,交互定稿:

1. **点击运行图标 = 直接切换窗口**(focus),不再展开任何大框
2. **悬停运行图标 350ms** = 图标上方浮出 230×150 预览卡(DWM 实时画面 +
   标题条),移开即收
3. **NCHITTEST 分区**:窗口下半(胶囊带)= 可交互;上方预览带平时
   **HTTRANSPARENT 点击穿透**(悬停预览显示时其卡片区域可点)
4. 窗口常驻 WIN_H(252px):上带留给预览浮层,下带 92px 为胶囊
5. hover 名称标签:暂以小胶囊占位(GDI 文字渲染排 M3)

沙箱截图:胶囊正常渲染于底部中央,无双层边框。

---

## 2026-10-03 · 通道序修复:棕胶囊/图标反色

根因:blend_pixel 按 RGB 序写像素,DIB 内存是 BGRA —— 红蓝互换(深蓝→棕、
图标颜色翻转)。修正写入顺序 [B,G,R],一处修复同时覆盖胶囊与图标。

---

## 2026-10-03 · 原生 Dock M2:运行窗口段 + 分隔线 + 刷新

沙箱截图验证:12 个应用图标 + 运行指示点在深色胶囊中正确渲染,宽度
动态贴合,无双层边框。

- **运行窗口段**:EnumWindows 数据(2s 刷新)渲染为小图标 + 运行点,
  最小化半透明;变化时窗口宽度自动重算并居中
- **交互**:固定图标点击启动;运行图标点击展开/收起预览托盘(DWM 实时
  画面);右键关闭运行窗口
- **分隔线**区分固定段与运行段

M3 候选:悬停名称标签(GDI 文字)、任务进度条(ITaskbarList3)、
右键原生菜单、最小化动画。

---

## 2026-10-02 · 原生 Dock M1:两个 ULW bug 修复

1. **UpdateLayeredWindow 的 ppt_dst=(0,0) 会把窗口移动到屏幕左上角** ——
   首绘后 dock 消失的根因。改为传 NULL(保持当前位置)。
2. **WM_PAINT 未验证导致消息风暴**:ULW 窗口虽自管渲染,系统仍持续发
   WM_PAINT —— 加 BeginPaint/EndPaint 验证。

沙箱自动验证受限(验证环境与用户桌面是隔离视图),M1 渲染交由用户重启
确认:底部中央应出现深色玻璃胶囊(固定应用图标、泳动、点击启动)。

---

## 2026-10-02 · Dock 诊断增强：dock 窗口 rect 加入诊断行

「dock 很窄」「两层边框」连续盲调无效 —— 诊断行加入 dock 窗口实测数据
（dock rect=(...) w= h= dpi=），与壁纸窗口 rect、viewport 并列。
用户回传数字后即可精确定位（窗口尺寸错/DPI 虚拟化/rgn 偏移）。

---

## 2026-10-02 · Dock 重新评估:鼠标卡死根因 + 回归稳定形态

### 鼠标卡死根因(确认)

`dock_set_size`(动态宽度)由 **ResizeObserver** 触发 → SetWindowPos 改窗口 →
WebView 尺寸/位置变 → RO 再次触发 → **高频 SetWindowPos + 圆角 rgn 重建 +
acrylic 重应用**的反馈死循环,拖垮系统输入。用户"启动后鼠标卡死"即此。

### 重新评估结论

- **砍掉**:SystemBackdrop(用户机上灰实心)、圆角 rgn、透明窗 —— 三层
  叠加既丑又参与反馈循环
- **回归**:不透明深色玻璃条(纯 CSS 渐变 + 高光,稳定零开销);
  透明胶囊待 dock 稳定后再以安全方式回归
- **修复**:set_dock_size 增加**同 rect 跳过**;reportSize **去抖 250ms +
  同尺寸跳过** —— RO 循环被物理打断
- set_window_backdrop/SystemBackdrop 代码保留未调用(未来可选)

### 保持不变

泳动悬停(单图标)、运行指示点、DWM 实时预览托盘、文件夹堆叠、拖放固定、
开始菜单选择、时钟电池。

---

## 2026-10-02 · Dock 收尾：边框线 + 图标 fallback + 动态宽度自锁修复

- **SystemBackdrop 白边**：带 SystemBackdrop 的窗口 DWM 自动画强调色边框 →
  DwmSetWindowAttribute(DWMWA_BORDER_COLOR=34, DWMWA_COLOR_NONE) 去除。
- **动态宽度自锁**：strip 改为 100% 填窗后 scrollWidth=窗口宽，上报自锁成
  全屏。改回 fit-content 胶囊，dock_set_size 以胶囊真实 rect 上报。
- **图标空缺 fallback**：SHGetFileInfo 失败（WindowsApps/权限）时用
  SHGFI_USEFILEATTRIBUTES + dummy .exe 取默认程序图标。

---

## 2026-10-02 · 「Tauri App」幽灵窗口修复

用户看到 "Tauri App" 窗口(任务视图/Alt+Tab/运行列表):三个来源与修复:

1. **壁纸窗口**(title 默认 'Tauri App',全屏可见):加正式 title
   "NextDesktop Wallpaper" + WS_EX_TOOLWINDOW(从 Alt+Tab/任务视图消失)
2. **所有窗口正式命名**:ensure_window 按 label 设 title(Dock/Panel/FX…),
   dock builder 同步 .title("NextDesktop Dock")
3. **运行列表**:窗口标题为默认 "Tauri App"/空 时改显示 exe 文件名
   (ZCode 等第三方 Tauri 应用不再显示无名条目)

---

## 2026-10-02 · Dock 样式收敛：恒定深色玻璃 + 悬停单图标放大

用户反馈：胶囊随壁纸变浅色显脏、图标高低不齐（"窗口控制标签栏"实为
explorer 对拖入文件夹的 tooltip，系统行为无法去除）。

- 泳动移除（高斯波及 + 实时 rect 反馈抖动），改为**仅悬停图标放大**
  （scale 1.16 + 上浮 6px，干净稳定）
- 胶囊背景加**恒定深色调**（rgba 18-26，0.55-0.62 渐变）盖在系统亚克力
  上：亚克力继续提供模糊与壁纸染色，深色层统一观感不随壁纸漂移

---

## 2026-10-02 · Dock v7:对齐 MyDockFinder 核心体验(拖入/堆叠/悬停预览)

用户给出 MyDockFinder 功能图集作为基准。本轮实现:

1. **文件(夹)拖入 Dock**:监听 webview onDragDropEvent,拖入 exe/lnk/
   文件夹即自动固定(批量)—— 对标"文件(夹)直接拖放进 dock"。
2. **文件夹堆叠弹出**:固定文件夹点击 → 上方网格弹出完整内容(40 项,
   图标自动提取,含子目录),对标"显示完整文件夹内容"。
3. **悬停实时预览卡片**:悬停运行图标 350ms → 图标上方浮出预览卡片
   (标题栏 + DWM 实时缩略图),对标悬停预览;移开即收。
4. 基础样式沿用 v4-v6(macOS 胶囊/泳动/指示点/系统亚克力)。

未做(后续):最小化动画(需注入/D3D11,MyDockFinder 也是常驻驱动实现)、
任务进度条(需 ITaskbarList3 per-window COM)、拖动排序。

---

## 2026-10-02 · Dock v6：系统云母/亚克力背景 + 开始菜单应用发现

用户点名 Win11 云母材质 + 指出功能移植不足。修正：

1. **DWM SystemBackdrop**（WinUI3 SystemBackdrop 的底层正解）：
   DwmExtendFrameIntoClientArea(-1) 扩帧 +
   DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE=38, DWMSBT_TRANSIENTWINDOW=3)
   → DWM 亲自绘制的系统亚克力（磨砂、壁纸染色）铺满 dock 窗口，WebView 透明
   区直接透出它 —— 图标完整、真系统材质、零程序开销。关闭档还原 DWMSBT_NONE。
   此前 SetWindowCompositionAttribute 的灰实心问题不再存在（那是另一条老路径）。
2. **开始菜单应用发现**（对标 aero-dock apps.rs）：读用户+公共开始菜单
   Programs 递归 .lnk/url → 「从开始菜单选择」picker，去重排序。
3. 参考的开源项目均为活跃维护的新项目（aero-dock/Seelen-UI 均为
   2024-2025 持续更新）；aero-dock 为 MIT 可移植，Seelen-UI（AGPL）/
   Nectar（GPL）只读参考。

---

## 2026-10-02 · Dock v5:动态宽度 + WinUI3 式系统 Acrylic

用户要求:①宽度动态(随图标数);②透明用 WinUI3 方案。

1. **动态宽度**:胶囊 `ResizeObserver` + scrollWidth 实测 → `dock_set_size(w,h)`
   → Rust `SetWindowPos`(居中重算)+ 圆角 rgn 重建。窗口紧贴内容,悬浮居中。
2. **系统 Acrylic 背景**:`SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND,
   tint 0x8C321E14)` 对**自建窗口**生效(此前失败只因作用于 explorer 任务栏)+
   `CreateRoundRectRgn` 圆角裁剪。效果:胶囊内真实模糊透出壁纸(WinUI3
   SystemBackdrop 观感),CSS 层保持透明,图标完整。
3. 注意:`SetWindowCompositionAttribute` 不在 user32 导入库,自建窗口同样
   需要 GetProcAddress 动态解析(与任务栏那次同款)。
4. expandTray/collapseTray(预览托盘 300px)同样经 dock_set_size。

沙箱截图:胶囊动态包裹图标、acrylic 模糊透出后方网页、圆角悬浮 ✓。

---

## 2026-10-01 · Dock v4:macOS 风格(悬浮胶囊/泳动放大/真透明)

- **透明窗口突破**:dock 窗口 `transparent(true)` + 页面背景透明 —— 此前
  "WebView2 透明窗白板"的坑在 dock 上未复发(壁纸页当时的失败原因与
  WebView2 DefaultBackgroundColor 无关,是页面布局问题)。透明度自此完全
  自由:胶囊外透壁纸,四角圆润。
- **macOS 视觉**:
  - 悬浮玻璃胶囊(圆角 22、内高光、深色渐变 + backdrop blur)
  - **泳动放大**:鼠标 X 距图标中心的高斯衰减 scale(1+0.5·e^(-d²/2σ²)),
    σ=58px;移开回弹过渡
  - 运行应用下方蓝色指示点;悬停名称标签
  - 运行段点击 → 展开 DWM 实时预览托盘(v3)
  - 右侧电池 + 时钟/日期
- 窗口:70% 屏宽 × 108px(底部留 4px),上余空间给放大/预览。

沙箱像素验证:胶囊区=玻璃色、胶囊外=壁纸色(透明成功)。

---

## 2026-10-01 · Dock 修复:运行窗口列表为空

根因:`running_apps` 用 `GetWindow(0, 4)` 起始枚举 —— **4 是 GW_OWNER**
(注释误写 HWNDFIRST),`GetWindow(NULL, GW_OWNER)` 返回空 → 循环零次,
永远空列表。改用 **EnumWindows**(与遮挡器同款回调),用户桌面/沙箱均稳。

---

## 2026-10-01 · Dock v3:DWM 实时窗口预览(移植自 aero-dock,MIT)

用户批评"只找几个项目就否决方案"成立 —— 深挖 GitHub 后找到真正可用的
开源 dock 生态:

| 项目 | 语言/许可 | 结论 |
|------|-----------|------|
| **Seelen-UI**(⭐17.9k) | Rust / **AGPL-3.0** | Win11 完整桌面环境(含 dock);代码不可进 MIT 项目,只读参考 |
| **zebar**(⭐3.1k) | Rust / GPL-3.0 | taskbar/widgets,只读参考 |
| **Nectar** | Rust / GPL-3.0 | Windows dock,只读参考 |
| **aero-dock**(MIT ✓) | **Tauri + TS,同栈** | **可自由移植**:live window previews、玻璃效果、六主题 |

**aero-dock 的 live preview 机制**(windows_cmd.rs + thumbnails.rs,MIT):
`DwmRegisterThumbnail(dock_hwnd, src_hwnd)` + `DwmUpdateThumbnailProperties`
—— DWM 合成器把源窗口的**实时画面**零拷贝画进 dock 窗口指定矩形;公开
API、无需注入。这就是此前所有尝试没碰到的正解。

### 已移植(NextDesktop dock)

- `dock.rs`:show/hide_window_previews(slots = dock 客户区物理 px)、
  `set_dock_height`(76px 条 ↔ 300px 预览托盘)
- `dock-main.tsx`:点击运行窗口图标 → dock 展开(300px)→ 每个未最小化
  窗口一个槽位(id=runslot-*,rect×DPR 上报)→ DWM 在槽位上合成实时画面
  (盖过 DOM,槽内画标题浮层)→ 点击槽位切换窗口、Esc/再点收起
- 版权:移植部分标注 TheAgencyMGE/aero-dock (MIT)

### 待验证/后续

- DWM 槽位与 DOM 卡片对齐精度(devicePixelRatio 换算)
- 窗口移动时缩略图跟随(已挂 resize,拖动场景待观察)
- 更多 aero-dock 能力可移植:玻璃折射背景(useLiquidGlass)、光标放大

---

## 2026-10-01 · Dock v2:任务栏真实数据(运行中窗口/时钟/电池)

用户指出 Dock 缺任务栏的核心数据。按 Cairo Shell / RetroBar 的实现思路
(`EnumWindows` + 每进程图标 + 前台切换)补齐:

- **运行中窗口段**:`EnumWindows` 枚举可见顶层窗口(排除工具窗/自身),
  `QueryFullProcessImageName` 取 exe → 图标缓存复用;运行中窗口底部
  有指示条,最小化半透明
- **点击** = 前台切换(最小化先恢复);**右键** = WM_CLOSE 优雅关闭
- **固定段**保持(自选应用);右侧**系统区**:时钟(HH:mm + 日期) +
  电池(GetSystemPowerStatus:百分比/AC)
- 刷新:运行列表 2s、电池 30s、时钟 15s

开源参考(思路而非代码库):Cairo Shell / RetroBar(均为 C# 完整应用,
无可嵌入组件;核心机制即 EnumWindows + 图标提取,已按同思路在
Rust/WebView 实现)。

---

## 2026-09-30 · 第十三轮：闪烁修复 + 任务栏档位收敛

- **闪烁根因**:200ms 重应用循环每次先 ACCENT_DISABLED 再切回目标态 ——
  任务栏每 200ms 在两种视觉间跳。修复:循环内直接幂等重复目标状态,DISABLED
  只在档位切换时出现。
- **档位收敛**:用户明确"不需要隐藏图标和托盘" —— XAML 裁剪系(全透明/模糊/
  隐形)必然连图标一起消失,全部撤下。任务栏下拉只留「默认」。
- **图标保留的真透明**只有注入路线(TranslucentTB 的 ExplorerTAP/
  ITaskbarAppearanceService 已确认是 explorer 进程内服务),UI 引导:
  安装 TranslucentTB + NextDesktop 选「默认」共存,互不冲突。

---

## 2026-09-30 · 第十二轮：用户实测定案 —— 全部有效档位基于 XAML 裁剪

**用户实测**：「隐形」生效（壁纸穿透）、再选「模糊」也生效（截图可见模糊
壁纸条带）—— 证明：**blur/acrylic 之所以"之前无效"，是因为 XAML 层没被
裁掉**；「全透明」（TRANSPARENTGRADIENT）在 Win11 上是不存在的状态
（TranslucentTB 也不用它）。

### 定案

| 档位 | 实现 |
|------|------|
| 默认 | XAML 恢复 + ACCENT_DISABLED |
| 全透明（壁纸穿透，无图标） | =「隐形」：XAML 裁剪 + 容器透壁（"clear" 作为别名） |
| 模糊（壁纸穿透） | XAML 裁剪 + BLURBEHIND（独立选择时补裁剪） |
| 重应用循环 | hidden/clear → 裁剪+clear；blur/acrylic → 裁剪+对应 accent |

菜单同步：移除无效的纯"全透明"项，"hidden" 更名为「全透明（壁纸穿透）」。

---

## 2026-09-30 · 第十一轮：TranslucentTB 源码对比 → XAML 层真相 + 「隐形」档

读 TranslucentTB(release 分支)源码,真相:

- **Win11 任务栏的视觉层是 XAML 宿主(DesktopWindowContentBridge)**,
  `Shell_TrayWnd` 只是容器 —— 对容器调 `SetWindowCompositionAttribute`
  "成功但无效"(视觉层根本不读它),这就是此前所有 accent 尝试都失败的
  原因。
- TranslucentTB 在新 Win11 上真正用的是 **WindowsUdk TaskbarService**
  私有 WinRT API(SetTaskbarBlur/SetTaskbarAppearance)。
- 它的可借鉴点:`ACCENT_NORMAL` 恢复默认要发一次
  `WM_DWMCOMPOSITIONCHANGED`;非 acrylic 的 flags=2;acrylic 不吃零透明。

### 新档位「隐形(壁纸穿透,无图标)」

- `EnumChildWindows(Shell_TrayWnd)` 找 class=
  `Windows.UI.Composition.DesktopWindowContentBridge`
- 对它 `SetWindowRgn(空区域)` → XAML 层整体裁没 → 任务栏条带直接透出壁纸
- 叠加 TrayWnd 的 TRANSPARENTGRADIENT accent + 200ms 重应用维持
  (任务栏重建后自动恢复隐形)
- 选「默认」时 `SetWindowRgn(nullptr)` 还原 XAML 层

取舍:XAML 裁没后开始菜单/图标/时钟不可点也不可见 —— 视觉上等于
"自动隐藏任务栏",但无需系统设置。若要"图标还在的半透明",正确路线
是照抄 TranslucentTB 的 TaskbarService(逆向接口,工程量大)。

---

## 2026-09-30 · 第十轮：红屏实验定案 + 溢出补丁 + SPI 同步

**红屏实验结果(用户截图)**:红屏时左缘/底部不红,缝隙里是**第一张壁纸
(= 启动时设置的 SPI 系统壁纸)**。结论:引擎窗口的 WebView2 内容区域
比窗口 rect 小一圈,缝隙露出的是 SPI 桌面 —— 且 SPI 只在启动时设置过
一次,所以缝隙永远"残留第一张"。

| 修复 | 内容 |
|------|------|
| 溢出补丁 | 壁纸窗口 SetWindowPos(-48,-48, pw+96, ph+96) 四周外溢 48px —— 无论 WebView2 视口滞后多少,缝隙都被窗口内容盖住(溢出部分在屏幕外) |
| 缝隙残留根治 | `wallpaper::apply` 对 kind=image 同步 `set_system_wallpaper` —— 切换壁纸时 SPI 同步更新,即使有泄漏,露出的也是同一张当前图 |
| 视口诊断 | 壁纸页上报 innerWidth/Height/dpr → 诊断行追加 `viewport=…` —— 若溢出后仍见缝,数字直接暴露 WebView2 bounds 缺口 |
| 任务栏透明强化 | re-apply 间隔 400→200ms + apply 后 InvalidateRect/UpdateWindow 强制重绘 |

注:红屏后恢复逻辑用 `wallpaper::apply`,恰好同步 SPI → 恢复后 SPI=当前图 ✓。

---

## 2026-09-30 · 第九轮：诊断数据定案 / 任务栏常驻重应用 / 红屏检测

**诊断行结论**:`rect=(0,0)-(2560,1440) dpi=96 | screen=2560x1440` —— 窗口
物理上精确铺满整屏、无 DPI 缩放。窗口级缝隙不存在 → 用户所见"缝"极可能是
壁纸图片自身边缘的像素列(待红屏实验确认)。

| 问题 | 修复 |
|------|------|
| 任务栏透明"无报错但一直有主题色" | **API 成功但被 explorer 回置** —— Win11 任务栏会重建并重置合成属性。新增 `taskbar_reapply_loop`:400ms 常驻重应用(TranslucentTB 同款行为),flags 改回 DRAW_ALL(0x1F0),模式存 static,off 时空闲 |
| 空隙定性 | `wallpaper_apply_solid`:引擎壁纸灌纯色 6 秒自动恢复 + 主窗口「红屏检测 6s」按钮 —— 边缘变红=已铺满(缝=图片边缘),不变红=回传诊断行 |

---

## 2026-09-30 · 第八轮：空隙真因 / 假雨 / 任务栏透明

| 反馈 | 根因 | 修复 |
|------|------|------|
| 空隙依旧 | 引擎窗口(工作区 cover)与 SPI 壁纸(整屏 cover)**缩放基准不同** → 接缝处图像错位条 | 壁纸窗口恢复**全屏**(单一整屏 cover,与 SPI 完全一致);雨层从 TOPMOST 降为 **HWND_TOP**(普通组顶)—— topmost 组的任务栏永远压在雨层上,任务栏不再被埋,壁纸得以全屏 |
| 无降水却下雨 | `toggleWeather` 兜底:非雨天 fx(intensity=0)被强改成 `"rain"` + 0.7 | **尊重真实天气**:preset=w.fx、intensity=真实降水(晴天=0 无效果);网络失败才回落多云,不再假雨 |
| 任务栏透明失败 | TranslucentTB 差异:border flags、未先重置 | flags=0、先 ACCENT_DISABLED 再设置、失败回落 blur、错误带 GetLastError |

关键认知:**全屏窗口埋任务栏的元凶是 TOPMOST 全屏雨层**,不是 BOTTOM 壁纸窗口
—— 雨层降组后,壁纸可以放心全屏,空隙与任务栏同时解决。

---

## 2026-09-30 · 第七轮：壁纸每次启动随机 / 预览 toggle / 空隙真因 / 任务栏

| 反馈 | 根因 | 修复 |
|------|------|------|
| 启动后仍没壁纸 | 旧逻辑首启即置 `defaultWallpaperDone=true`,挡住了目录随机版 | 改为**每次启动**从 `image_dir` 随机选一张:SPI 设系统壁纸 + 更新引擎 `wallpaper_current` 并广播(盒子层开着也显示同图);目录未设置则跳过 |
| 预览按钮与天气层冲突 | 语义混乱(直接改配置) | 改为 **toggle**:`disabled={!天气层开启}`;开=应用所选预设特效,关=`weather_fetch` 回到定位真实天气;关天气层时预览态一并复位 |
| 覆盖空隙仍在 | **wallpaper 页 body 默认 8px margin**(boxes 页设过,壁纸页漏了)——四周 8px 露底 | `body margin:0 + overflow hidden`;同时壁纸窗口高度改用**工作区**(顶→任务栏上沿) |
| 天气层导致任务栏消失 | 覆盖整屏的窗口触发 Win11「全屏⇒隐藏任务栏」 | 窗口只到任务栏上沿(其下由系统壁纸同一张图补齐,视觉无缝)+ `raise_taskbar` 双保险 |
| 任务栏透明失败 | 部分 Win11 XAML 任务栏拒绝 TRANSPARENTGRADIENT | 失败自动回落 BLURBEHIND;仍失败报「系统不支持」并回传日志 |

验证截图:启动即出目录随机壁纸、任务栏可见、四边无缝、`拉取ok:1+3`(系统窗口+盒子遮挡)。

---

## 2026-09-30 · 第六轮：默认壁纸目录化 / 任务栏 / 天气质感 / 特效分类

| 反馈 | 修复 |
|------|------|
| 默认壁纸不该是生成图 | `ensure_default_wallpaper` 改为从 `image_dir` **随机选一张**应用；目录未设置则跳过并在主界面提示（生成图代码已删除） |
| 点预览后任务栏消失 | 全屏雨层（TOPMOST）后创建，压住同组的任务栏。新增 `raise_taskbar()`：壁纸窗口/雨层每次显示后把 `Shell_TrayWnd` 重新插回 TOPMOST 顶 |
| 覆盖仍有空隙 | Tauri `set_size/set_position` 走 DPI 转换留缝 → `place_wallpaper_bottom` 改为**原生 SetWindowPos(0,0,物理宽,物理高)** 一步到位（与雨层同款，无缝已证） |
| 天气效果烂 | 雨：三层深度（长度/宽度/透明度/亮点头）；雪：大小速度层次+近景软光晕+侧摆；雷：全屏闪电衰减+概率双闪；云：径向渐变软边；雾：漂移分带 |
| 2/3 要做 | 已做：预设分组「天气/特效」optgroup；特效类显示**出现时间窗**（起止 time 输入，localStorage 共享，跨午夜支持），窗外渲染层直接空帧 |
| 任务栏透明 | `taskbar_accent_set("clear"/"blur"/"off")`：动态解析 `SetWindowCompositionAttribute`（不在 user32.lib，GetProcAddress），ACCENT_TRANSPARENTGRADIENT/BLURBEHIND；天气卡新下拉（默认/全透明/模糊），实验性标注 |

---

## 2026-09-30 · 第五轮：跟随速度 / 壁纸消失 / 图标开关 / UI 整理

| 反馈 | 根因 | 修复 |
|------|------|------|
| 窗口移动后飞溅跟随慢 | occluders 轮询 2s | 500ms 轮询；且仅在沉浸模式+特效运行时拉取（壁纸层/无特效时零开销）。Rust 端 400ms 缓存兜底 |
| 开天气后壁纸经常消失 | 图片壁纸走 SPI 时 kind=`system_image`，壁纸窗口前端不识别 → 回落渐变背景；盒子层开启时引擎窗口用渐变盖住系统壁纸 | 前端支持 `system_image` 渲染同一张图 → 引擎窗口显示与系统壁纸一致的图 |
| 桌面图标必须隐藏？ | 自动隐藏是 DeskBox 工作流，但应可关 | `BoxesFile.hideIcons` 配置（默认 true）+ 盒子管理卡复选框；关闭后开启盒子层不动图标 |
| 预览按钮语义 | 「应用特效/重载天气层」实际就是预览+自动开启 | 文案改「预览天气效果」（自动开启天气层的行为原本就有） |
| DeskMakeover 分区没用 | 与盒子功能重叠（静态画在壁纸 vs 活的盒子） | 主界面撤下分区卡（zone-editor 代码保留） |

---

## 2026-09-30 · 第四轮：窗沿飞溅增强 + 雨打盒子

雨已通（n=675），但窗沿飞溅太弱：slot 间距 70px、概率 `dt*intensity*2`、
弧半径 2-5px、alpha 0.75 —— 在雨幕里几乎不可见。

### 增强（drawImmersiveEdges 重写）

| 项 | 旧 | 新 |
|----|----|----|
| slot 间距 | 70px | 42px |
| 溅射概率 | ×2 | ×7 |
| 弧 | r2-5, α0.75, 线宽1.2 | r2.5-7, α0.85, 线宽1.4 |
| 水膜亮线 | 无 | 沿顶沿随机闪烁短亮线（×3 概率） |
| 溅射水珠 | 无 | 每次溅射弹起 2-4 颗水珠（抛物线，FxDrip 增加 vx） |
| 滴水线 | 竖直短线 | 按速度方向倾斜 |

### 雨打盒子

盒子是壁纸上的实体面板，雨理应打在它上面：BoxesLayer 把盒子矩形
（含折叠胶囊）暴露到 `window.__nextdesktopBoxRects`，壁纸窗口轮询时以
`kind:"box"` 合并进 occluders —— 雨在盒子处挖空、顶沿飞溅、底部滴水。
渲染器过滤放宽为 `window | box`。

---

## 2026-09-30 · 第三轮：沉浸模式无雨 —— 枚举器根因

### 症状

沉浸模式：任务栏积水+鱼正常，但全屏雨、窗沿飞溅、滴水全无。调试条
`n=0 · 窗9`（raw 有值但 n=0）。

### 根因（selftest 实证）

`weather_occluders` 用 **GetTopWindow(0) → GW_HWNDNEXT 走链枚举**，
在部分环境下第一链节就是一个 IME 辅助窗口（MSCTFIME UI），GW_HWNDNEXT
立刻返回 0 —— `walked 1 windows in 1 iterations`，枚举器只看到自己。
窗口矩形列表为空 → 渲染器 `hasWindows=false` → 免费落雨被挖空策略
提前 return（n=0），只剩积水。

### 修复

| 项 | 内容 |
|----|------|
| 枚举器 | 换 **EnumWindows**（front→back 自带 Z 序，topmost 组在前），与 desktop_shell 的 WorkerW 枚举同一模式 |
| 幽灵过滤 | `read_rect` 旧启发式 `w≥2000 && h≥1000 && 原点在屏` 会吞掉 2560×1352 的**最大化窗口**；改为仅吞 ≥95% 物理屏幕面积的窗口 |
| 任务栏积水高度 | `scaleOccludersToCss` 用 Rust 返回的真实物理 taskbar 高度 ×scale，不再硬编码 48×scale |
| 仪表化 | 渲染循环 try/catch（异常显示 `FX异常: …`）；调试条显示 `窗raw/fil/首kind · 拉取ok:N`，一次运行即可定位数据链 |

### 验证

- selftest 输出 occluder walk 逐窗口诊断（类名/可见/矩形/exstyle/跳过原因）
- 沙箱实例调试条：`窗1/1/window · 拉取ok:1`（沙箱桌面仅 1 窗，管道通）
- 用户桌面验证点：调试条应显示 `窗N/N/window · 拉取ok:N` 且 n>0

### 教训

GetTopWindow→GW_HWNDNEXT 链式枚举在 job/沙箱/IME 场景不可靠；
EnumWindows 是唯一稳定的顶层窗口枚举 API。

---

## 2026-09-30 · 第二轮：沉浸模式 / 切换抖动 / 天气开关 / 桌面文件

| 问题 | 根因 | 修复 |
|------|------|------|
| 沉浸模式无效果 | 壁纸窗口从不调用 `weather_occluders`，渲染器 `occluders` 恒空 → 沉浸分支画不出窗沿/滴水 | wallpaper-main 每 2s 拉取 occluders 并用 `scaleOccludersToCss` 换算合入 fxConfig；调试条「窗N」>0 即生效 |
| 切壁纸抖动+抢前台 | `show/hide_surface_windows` 每次都 `focus_main_window`；`place_wallpaper_bottom` 每次无条件 SetWindowPos 移动缩放 | 移除三处抢焦点（仅显式路径保留）；rect 未变化时只重申 Z 序（SWP_NOMOVE\|NOSIZE），不再触碰位置尺寸 |
| 下雨但天气开关是关的 | Rust/前端默认 FX=preset rain → 启动即雨；关开关只停了原生 GDI 雨层，壁纸窗口 canvas 雨还在下 | 双侧默认改 `clear`；关闭天气层时同步 `fx_set_config(clear)` 清掉 canvas 特效。开关=视觉，所见即所控 |
| 看不到桌面文件 | 盒子层开启后引擎壁纸窗口盖住桌面图标（引擎壁纸模式固有） | 采用 DeskBox 工作流：开启盒子层 → `ensure_desktop_box()` 自动建「桌面」盒子（绑定真实桌面目录）+ 隐藏桌面图标；关闭 → 恢复图标；壁纸若为纯渐变则连引擎窗口一起隐藏，桌面完全还原 |

验证：cargo build / vite build 通过；真机截图确认启动 `clear · 0% · n=0`（不再自动下雨）、
桌面图标隐藏、盒子正常渲染（调试条在壁纸窗口左上角）。

---

## 2026-09-30 · 桌面盒子（对标 DeskBox）落地

### 结论

盒子做成**壁纸窗口内的交互层**,而不是独立透明 WebView 窗口(透明窗在 Windows
上渲染成白板的坑之前就踩过)。光标命中测试由 Rust 轮询完成。

### 架构

| 层 | 文件 | 职责 |
|----|------|------|
| 数据 | `desktop_boxes.rs` | BoxesFile{layerEnabled,boxes} → `%APPDATA%\com.nextdesktop.app\nextdesktop-boxes.json`,兼容 UTF-8 BOM;旧仓库路径一次性迁移 |
| 命中 | `platform/boxes_layer.rs` | 40ms 轮询 GetCursorPos,光标在盒子矩形内↔外切换壁纸窗口 `set_ignore_cursor_events`;前端每 120ms 防抖上报 rects;拖动时 override 强制交互 |
| Shell | `shell_ops.rs` | ShellExecuteW 打开、SHFileOperationW 回收站删除、explorer /select、重命名/移动(跨卷回退 copy+del)、SHGetKnownFolderPath 真实桌面目录 |
| UI | `boxes-layer.tsx` | 图标/列表布局、四种排序、↑ 导航、右键菜单、F2/右键重命名、回收站删除、盒间拖拽(同 WebView 内 window 变量传 paths)、胶囊折叠(双击标题栏)、移动/缩放 |
| 管理 | `boxes-manager.tsx` | 主窗口/面板卡片:开关层、增删盒子、整理桌面(预览→执行,按类型分桶) |

### 关键坑

1. **`WS_EX_NOACTIVATE` 不能加在壁纸窗口上**——`apply_click_through` 会把盒子
   里的重命名输入框锁死拿不到焦点。点击穿透只用 wry 的
   `set_ignore_cursor_events`。
2. **serde_json 拒绝 UTF-8 BOM**——PowerShell 5.1 `Set-Content -Encoding UTF8`
   带 BOM,解析失败静默回退成空配置,盒子层看起来"没启动"。`load_boxes`
   现在 `trim_start_matches('\u{feff}')`;测试脚本用
   `[IO.File]::WriteAllText` 无 BOM 写入。
3. **盒子层开启时图片壁纸不能走系统 SPI**——否则引擎壁纸窗口被隐藏,盒子
   一起消失。`wallpaper::apply` 与 `wallpaper_apply_baked`/`zones_restore`
   均按 `platform::is_enabled()` 分流。
4. 命中测试用 `outer_position + rects × scale_factor` 换算物理像素,多 DPI
   下正确。

### 验证

- `tsc --noEmit` + `vite build` + `cargo build` 通过
- 真机截图:渐变壁纸+雨铺满,三个盒子(Documents 图标/Pictures 列表/Downloads)
  标题栏、导航栏、强调色、项数正确;42fps
- 调试日志 `%TEMP%\nextdesktop-boxes-debug.log`(`blog()`)

### 已知限制

- 光标移出盒子后有 ≤40ms 的轮询间隙,期间点击会被 WebView 吞掉(不落桌面)
- Explorer→盒子拖放依赖 Shell 写盘后的定时刷新(2~5s 内出现)——**已解决**，见
  2026-10-10「盒子目录改内核通知驱动」
- 盒子标题中文经 PowerShell ANSI 误读会乱码(仅测试脚本问题;UI 内重命名正常)

---

## 2026-09-18 · 卡死与不可见修复

### 现象

- 用户截图：`parentKind=progman_child`、HWND 有值、雨 70%
- 桌面看不到壁纸/雨，软件卡死

### 根因

1. **WebView2 `SetParent` 到 Progman** 后经常不绘制，并可能与 `SendMessageW`/主线程 invoke 死锁
2. `fx_set_config` 每次都调用桌面层挂载 → 拖动强度时连环 `SetParent` → 卡死
3. 机器上有其它 cargo（`dada-tsf`）占用包缓存/编译资源，构建极慢

### 修复

| 项 | 做法 |
|----|------|
| 默认模式 | **普通置底/置顶窗口**，不挂 Progman |
| 桌面层 | 仅 `NEXDESK_EXPERIMENTAL_DESKTOP=1` 时尝试 |
| 配置更新 | 只 `emit` + 必要时 `show`，**绝不 SetParent** |
| 可见性 | 控制面板内嵌 **实时 FX 预览** |
| 启动 | 自动渐变壁纸 + 大雨演示 |
| 构建 | `scripts/build-nextdesktop.cmd`（`target2`，关 incremental/debug） |

### 运行

```powershell
.\src-tauri\target2\debug\nextdesktop.exe
```

**验证顺序：** 面板上方预览是否有雨 → 「显示壁纸窗口」→ 桌面上是否有置底渐变窗口。

---

## 2026-09-18 · 修复「看不到天气效果」

### 根因

1. FX 窗口默认 `visible: false`，改配置/拉天气时**没有强制显示**
2. 北京若晴天，Open-Meteo `intensity=0`，粒子直接不画
3. 独立透明 WebView2 在 Windows 上背景/合成不稳定，效果可能整层不可见
4. 控制面板在最前，用户容易只盯着面板看

### 修复

- 天气粒子改为画在 **wallpaper 窗口内**（渐变/图片/视频之上 canvas 叠加）
- 启动即应用「渐变壁纸 + rain 85%」演示
- `fx_set_config` / 应用壁纸 / 一键演示都会 `windows_show` + `attach`
- 演示预设强制最低可见强度；晴天真实天气会在日志中提示
- 壁纸窗口左上角有调试条：`preset · intensity · fps`
- 控制台增加「一键演示：壁纸 + 大雨」

### 运行

```powershell
npm run build
$env:CARGO_TARGET_DIR="<repo>\src-tauri\target2"
cargo build   # 或运行 target2\debug\nextdesktop.exe
```

看**桌面壁纸窗口**，不是控制面板。

---

## 2026-09-18 · Phase 0 启动

### 已完成

- 开发计划：`docs/wallpaper-engine-dev-plan.md`
- 开源策略 ADR：`docs/adr/001-open-source-policy.md`（MIT 主仓；GPL 只读参考）
- 仓库骨架：Tauri 2 + React 19 monorepo
- 共享层：WMO → FX 映射、天气/FX/壁纸类型
- 控制台 UI：桌面层挂载、天气演示、壁纸应用、日志
- 渲染页：`wallpaper.html`（图/视频/渐变）、`fx.html`（雨/雪/雾/雷粒子）
- Rust：Progman/WorkerW 桌面层（raw user32 FFI）、Open-Meteo、IPC
- 构建：`cargo build` 通过，前端 `vite build` + `tsc` 通过

### 运行

```powershell
npm install
npm run build
npm run tauri:dev
# 或直接运行
.\src-tauri\target\debug\nextdesktop.exe
```

### Phase 0 退出标准（待真机验证）

- [ ] Windows 上壁纸窗口位于桌面图标之下
- [ ] FX 覆盖层透明且不拦截鼠标
- [ ] Open-Meteo 拉取后自动切换降雨演示
- [ ] 可应用本地图片/视频壁纸
- [ ] 挂载状态 HWND 在 UI 中可见

### 开源使用说明

- 可直接用 MIT/Apache 组件
- GPL（Lively 等）只读架构，不拷贝源码
- 桌面层为公开 Win32 技术自研实现（raw FFI），避免依赖版本冲突
# 2026-11-19 · 为什么「固定」「鼠标穿透」勾了没用：权限白名单漏了组件窗

`src-tauri/capabilities/default.json` 的 `windows` 只列了 main / wallpaper / start / flyout。
组件窗（`widget-*`）和盒子窗（`box-*`）不在里面，于是这两类页面里：

- `listen("widgets://changed")` 直接被拒 → 设置页改了「固定 / 穿透 / 尺寸」，组件窗收不到，
  仍然按启动时那份配置跑，所以照样能拖、能缩；
- `setIgnoreCursorEvents(clickThrough)` 被拒 → 鼠标穿透从来没生效过；
- `onMoved` 也拿不到事件（位置回写靠的是原生路径，才一直看起来正常）。

把 `widget-*`、`box-*` 加进 `windows` 即可。副作用是组件窗现在能真正订阅主题/壁纸变化，
亮暗墨色也会实时翻转，不用重启。
# 2026-11-19 · dock 系统区加 CPU / 内存 / 磁盘三根小柱

桌面组件的系统监控收进 dock 之后，dock 右侧那个系统列只有时间和日期。这次往里加了
三根 4px 宽的竖柱：

- 位置在钟表文字左边，`GAUGE_W = 34` 设计像素，`sys_col_w` 同步加宽，所以托盘图标、音量键
  不会被挤。
- 颜色沿用 dock 的既有语义：CPU 蓝 `150,206,255`、内存绿 `116,214,142`、磁盘琥珀
  `255,196,120`；超过 88% 统一转成告警红 `255,122,106`。
- 数据两秒采一次（`crate::widgets::system_stats()`，两次 FFI），只有百分比变化时才
  `clock_rev += 1` 触发重绘，静止的机器不会 4Hz 空转。
- 日期行改成右对齐到列右缘并留 12px 给胶囊圆角：之前左对齐时「周四」被圆角吃掉半个字。

还没有做：悬停这三根柱子显示具体数字；音乐曲目名（dock 目前只有上一首/播放/下一首三个键，
`media_label` 字段在，但只在有 SMTC 时才有值）。
# 2026-11-19 · dock 四组读数：CPU / 内存 / GPU / 每块磁盘

三根柱子改成四组：

- CPU 蓝、内存绿、GPU 紫、磁盘簇琥珀；任一超过 88% 转告警红。
- **磁盘不再是「一个平均值」**：一块固定盘一根 3px 的细柱，最多四根，按占用从高到低排，
  所以最满的那块永远在最左边。这台机器 C/D/F/G 四块，一眼能看出是三块快满 + 一块 86%。
  只取 DRIVE_FIXED，读卡器和网络盘不进来（会忽有忽无的柱子比没有更糟）。
- **GPU 走 NVML**：`LoadLibraryW("nvml.dll")` + `nvmlDeviceGetUtilizationRates`，不 spawn
  进程、不碰 PDH 计数器；拿不到就返回 None，dock 直接不画那根柱子，而不是常年空着。
- 列宽 `GAUGE_W` 34 → 54 设计像素，`sys_col_w` 跟着加宽，时钟与日期整体右移。
# 2026-11-19 · dock 系统区改成上下滚动的翻页预览

四组读数并排放进一个 50px 高的胶囊里，挤得看不清。改成翻页：

- 五个脸轮播：**时钟**（时间 + 日期 + 电量）→ **CPU** → **内存** → **GPU** → **磁盘**。
  时钟停 8 秒，其余各 3 秒（`sys_page`、`page_at`、`dwell`）。桌面时钟大部分时间得是时钟，
  五页均分的话它一天里八成时间都不见了。
- 每页有**笔画画的图标**：CPU 是带引脚的芯片框、内存三根不同高的内存条、GPU 是带风扇点的
  显卡、磁盘是四根微柱。都在 2x 画布上用 `fill_vbar` 直接画，不引进图标字体/GDI 位图。
- **鼠标滚轮在系统列上翻页**（`WM_MOUSEWHEEL` 命中 `sys_span`），滚轮不再误触音量；
  翻页会把 `page_at` 重置，所以手动看的那一页至少留满自己的停留时间。
- **放音乐时不翻页**：`media_label` 有值就锁在时钟脸，旁边的上一首/播放/下一首保持可见——
  信息轮播和播放控件抢同一块地方只会两样都难用。
- 磁盘页不再是平均值：一根柱一块固定盘（C/D/F/G），按占用降序，超 88% 转告警红，
  数字给最满的那块。
- 时钟脸原本并排的四根柱删掉了，`GAUGE_W` 54 → 6，胶囊跟着瘦回来。
### 信息页字号与版式（同日晚些）

- 数值 15px → 22px，标题 9px → 8px（全大写小字，只当标签用），图标 11 → 15。
- 整块（图标 + 标题/数值）按列宽**居中**，不再贴着左边：此前胶囊右侧三分之二空着，
  像数字被随手丢在图标旁边。
- 磁盘页四根柱子跟着加宽到 5px、间距 3px，和图标槽同宽，版式不再错位。
### 图标改成真机轮廓（同上）

抽象的三根柱子换掉，改用能直接对得上硬件的轮廓，全部在 2x 画布上用新加的
`fill_rect_ic` / `stroke_rect_ic` / `ring_ellipse_ic` 画：

- **CPU**：方形封装 + 四边引脚 + 内部一块浅色裸片。
- **内存**：一根横着的 DIMM，里面三颗颗粒，底边中间留防呆缺口。
- **GPU**：长条形扩展卡 + 左侧挡板 + 一枚风扇圆环。
- **磁盘**：保留四根微柱（这是数据不是图标）——一根一块固定盘，最满的在最左。
### 图标不再随数字位数晃动

- 版面按**最宽的可能值**（`100%`）预留文本宽度，`page_val_w` 只在第一次渲染时量一次；
  图标和文字的起点因此是常量。之前按当前值居中，`9%` → `14%` 每多一位数字，整块就横移。
- 轮播顺序改成「先判断翻页、再重建文字」：原来是先建字后翻页，于是翻页那一秒会出现
  `CPU` 标签压在内存图标上的错位。
# 2026-11-19 · 单实例：第二次启动不再开一整套窗口

问题：程序没有单实例保护。多启动一次（双点图标、开机自启和手动启动撞在一起、旧进程还在
退出时又启动）就等于又建了一整套窗口——壁纸、dock、start、每个盒子和组件各来一份。

做法：`run()` 一开始就抢一个命名内核互斥量 `Local\com.nextdesktop.app.instance`：

- 抢到 → 继续启动；抢不到 → **在建任何窗口之前直接返回**。
- 互斥量随进程退出自动释放，崩溃也不会留下"另一个副本在跑"的假标记（锁文件会）。
- 最多重试 12 × 300ms：重启时旧进程还在收尾，新进程等它 3 秒再决定，避免"启动后桌面一片空白"。
- 实测：第一次启动 1 个进程，第二次启动后仍是 1 个。
# 2026-11-19 · 天气层动效重做（原生 rain_native）

原先所有 preset 都落到同一套 480 颗"垂直白线"：fog/cloudy/thunder 全是小雨，
雨滴不随风倾斜、没有落地反馈、雪片是实心方块（960x540 缓冲被 2.6× 最近邻放大成砖块）。

1. 先修一个真 bug：`UpdateLayeredWindow` 读的是 `buf_dib`（960x540 的小缓冲），
   而请求的尺寸是 2560x1440 —— GDI 读越界，整层实际是空白。改成选入全尺寸 `dst_dib`
   （直接写 `buf_bits`/`dst_bits` 本来就不需要选中），天气层这才真正可见。
2. `Mood` 分档：Rain / Drizzle / Snow / Hail / Sand / Wind / Fog / Cloudy 各自一套参数，
   不再全部走雨。
3. 风改成"阵风"：全幕一条 `gust = 0.55 + 0.45 sin(0.45t) + 0.12 sin(1.6t)` 的曲线，
   雨线沿速度矢量画（头亮尾淡），风一吹整片雨一起斜，而不是常量斜角。
4. 落地反馈：近景雨滴/冰雹砸到画面底部时生成水花（两点向外扩散、0.34s 淡出，池上限 52）。
5. 雪：单颗自成相位（x 用 sin/cos 双频漂移），画成径向衰减的软圆，近大远小。
6. 雾/阴：8 个大椭圆软斑缓慢漂移 + 呼吸，叠加细弱毛毛雨；沙尘暴另加 4 团琥珀色尘幕。
7. 雷雨：只在上方 42% 区域做一次柔和微闪（alpha≤34），不做全屏闪白——这是这个层
   一开始就定的性能红线。
8. 密度：雨 480→900、毛毛雨 400、雪 430/300、冰雹 450、风 170，仍远低于每帧写入预算。
9. `examples/weather_probe.rs` 诊断程序：独立起天气层、临时置顶、指定 preset 跑 N 秒，
   用来逐档截图验收，不碰用户的窗口。
# 2026-11-19 · 天气层第二轮：云、积水、积雪、默认开启

1. `WeatherConfig::default().enabled` 改成 true（新装/缺字段时天气层直接开）；用户配置同步置 true。
   启动时若 enabled 就恢复原生层（日志已确认：`weather layer restored at boot ... buf 1920x1080`）。
2. 云：阴天不再下雨，改成 3 条宽扁云带挂在天际 + 2 条高空薄云，各自不同漂移速度，呼吸式明暗。
   雾仍是近地圆雾（低处、慢、8 团），两者形态分开。
3. 积水：不再只在 immersive 下出现。雨/毛毛雨/冰雹时持续累积，水面线用双频正弦起伏（不是一条直线），
   下半部更深、更暗，面上有掠过的水光短线，水面下一条细高光。雪天不积水。
4. 积雪：雪天地面积出一层雪，雪线双频抖动（长波 + 短波 + 慢漂），越靠底部越白，雪线上撒 40 颗亮晶。
5. `put()` 原来是覆盖写，雪堆和雪花共用底部一条带时会"挖"出半透明方洞；改成标准 source-over 合成，
   重叠处自然叠加。
6. 壁纸诊断：`C:\Users\Public\Pictures\Wallpapers\横版壁纸` 目录已不存在，配置里 141 张壁纸 0 张可达，
   `pick_random_image` 返回 None，启动就不设壁纸，桌面回落到 Windows 默认图。不是配置被重置。
## 2026-11-19 · 天气层第三轮：离屏渲染验收 + 云/积水/积雪重做

1. 验收方式改掉：新增 `NEXDESK_WEATHER_DUMP=<目录>`。带这个环境变量启动时，
   天气层窗口既不 `SetWindowPos` 也不 `ShowWindow`，一帧都不往屏幕上画，
   只把合成结果写成 `frame-%03d.png`。此前的做法（置顶窗口 + 截屏）会盖在用户正在用的窗口上，
   这是明确禁止的，已彻底停用。
2. 云：`Mood::Cloudy` 重做为「平底 + 崩顶」的积云——一片宽而低的白body + 6 团高度不一的顶端
   凸起 + 1 个受光帽，全部用 `soft_blob` 椭圆软斑叠加；顶部再压一层极淡的过曝天光
   （alpha 34），保证任何时刻都读得出「阴天」。cloud alpha 150。
   过程中踩到的坑：给主体描一圈略大的灰边会变成「贴纸」，在主体内侧画暗底会切成一道灰口子
   （用户看到的"云是个圈/有洞"就是这个），最后改成纯白堆叠、不加任何描边。
3. 积雪：`build_snow_profile()` 生成一次性的雪脊剖面（三频 + 平滑噪声，0.28..1.0），
   每列按自己的高度堆雪 → 起伏的雪堆而不是白雾带；雪脊下 7px 有冷灰暗面；alpha 205→250；
   底部最大厚度 0.17h。原来撒 45 颗「雪晶」在图上像撒了一层碎石，减到 8 颗。
4. 积水：不再横贯全屏。`build_puddles()` 生成 8 个扁平水洼（贴在屏幕底部、避开任务栏高度），
   每个水洼 = 深蓝灰软椭圆 + 3 条横向水光；原来的亮边和整条深色水带都去掉。
5. 雪天不积水、雨/毛毛雨/冰雹不积雪；离屏模式下按 preset 预置累积量，
   否则 3 秒的 dump 只能看到两三个像素的雪。
## 2026-11-19 · 修「启动时把我窗口放大又缩小」+ 桌面图标还原 + 动漫风格雪/水

1. 窗口被反复缩放的真凶：`dock_native.rs::cold_capture_minimized()`。它为了一张任务栏缩略图，
   把已最小化的第三方窗口用 `SetWindowPlacement` 挪到 -32000 显示 600ms 再最小化回去。
   每次冷启动/缩略图刷新都会把用户的窗口"弹出来又收回去"。整段已删除，最小化窗口以后只显示图标瓦片，
   不再动任何别的程序的窗口状态。
2. 桌面图标还原失败：`restore_desktop_icons()` 只找第一个 `WorkerW` 下的 `SHELLDLL_DefView`，
   而图标层可能挂在后面的 WorkerW 上 → 找不到就直接 return（图标永远不回来）。改成遍历所有 WorkerW。
3. 天气改为动漫/赛璐璐风格：
   - 积雪：纯色平涂 + 硬边轮廓 + 雪脊下 4px 阶梯状冷灰阴影，撒少量 3px 硬边亮点；
     去掉空气刷渐变（那是"很假、难看"的来源）。剖面不再量化成几档，避免出现台阶和缺口。
   - 雪片：硬边白色圆片 + 右下 1px 冷蓝边，替换径向渐变软圆。
   - 水洼：硬边椭圆，上半天空色、下半深水色，顶部一条干净的白色水线；`put` 是 BGRA，
     之前把 (r,g,b) 直接传进去导致水洼发褐，已修正通道顺序。
### 雪片：从"白点"改成真正的六角晶体
- 新增近景层 `BigFlake` + `draw_flake()`：六条主臂，每条臂两对侧枝（0.46r 处 34°、0.72r 处 30°），
  中间一个六角核，外圈一层极淡晕，避免在花纹壁纸上像贴纸。
- 半径按缓冲区高度算（1080p 约 19～32 px），臂线宽 2 px；远景仍是小点，那是距离感，不是偷懒。
- 近景雪花下落更慢、摆动更大、带缓慢自转（完全静止的晶体像贴图）。

### 盒子缩放卡顿
- 盒子是独立窗口，缩放时页面每一帧都收到 WM_SIZE，CSS grid 把最多 300 个瓦片（每个是 <img> 或图标）
  重新排版，这就是"拖一下卡一下"的全部成本。
- 改法：缩放期间把 `interactId` 置为该盒子，BoxView 用已有的 `live` 标记把网格换成一块纯色占位板，
  抬手后再恢复真实内容；`setSize` 从 60 Hz 降到 30 Hz（每次 SetWindowPos 都会重排整个 WebView2 表面）。
- 顺带把两次并发构建的残留进程清掉：tauri 编译本身吃 3GB 内存，多开必然 OOM 失败。

### 盒子：折叠高度修复 / 自动折叠 / 锁定
- **折叠后展开变矮的根因**：折叠态窗口高度变成胶囊高 36px，`onResized` 把这个胶囊高通过 `box_resize`
  写回配置，覆盖了原本保存的展开高度。Rust `box_resize`/`box_resize_native` 在 `collapsed` 时只更新 `w`、
  保留 `h`；前端本地跟随同样折叠态只补 `w`。
- **自动折叠（全局开关）**：`BoxThemeSettings.auto_collapse`（前端 `autoCollapse`，默认关），设置页
  「盒子主题」新增「自动折叠（鼠标经过展开、离开折叠）」。开启时：离开展开盒 350ms 后折叠，悬停折叠胶囊
  300ms 后展开；定时器在进入/按下时清除，组件卸载时清理。
- **锁定（逐盒）**：盒配置新增 `locked`。标题栏工具簇 🔒/🔓 切换；锁定后禁用移动、缩放手柄隐藏、禁止
  双击/按钮折叠，悬停自动折叠与悬停展开都不生效；Rust `box_move`/`box_resize`/`box_resize_native`
  在 locked 时直接拒绝。折叠胶囊上锁定态显示 🔒 标记。

### 自动折叠首启不生效 + 展开卡顿（二轮）
- **首启不生效根因**：勾选自动折叠时，已展开的盒子没有发生过 `pointerleave`，折叠定时器不会启动，要等手动折叠/展开一轮才进入自动态。BoxView 增加 `hoverRef` 与 settle 定时器：开关打开后，未被悬停、未锁定的展开盒 350ms 后自动折叠；悬停中的盒子交给离开事件处理。
- **展开卡顿**：① 折叠/展开的配置写入从 300ms 几何防抖改为立即落盘，面板动画和原生窗口扩尺寸同一拍发生，不再"面板先动、窗口隔一拍再跳"；② `box_windows::sync` 先比对窗口当前尺寸/位置，已一致就跳过 `set_size`/`set_position`，消除重复 `boxes_save` 带来的冗余 WM_SIZE 与整面重排。

### 标题栏 Win 化 / 天气落窗 / 任务栏透明 / Dock 媒体（三轮）
- **设置标题栏**：去掉 macOS 红绿灯三点，改为 Windows 风格——标题居左，右侧最小化/最大化还原/关闭方形命中区，关闭悬停红底。
- **雨天落窗飞溅失效**：原生天气层 `rain_native` 旧的 `GetTopWindow→GW_HWNDNEXT` 采样在部分机器上首个 IME 辅助窗后断链，几乎采不到真实窗口；且尺寸启发式把最大化窗口误判为全屏幽灵剔除。改为复用 `windows::weather_occluders` 的 EnumWindows 采样（按类名/穿透幽灵过滤，保留最大化真实窗口）。
- **任务栏全透明**：`key` 模式除 XAML 层色键抠背景外，容器再叠加透明渐变（ACCENT_ENABLE_TRANSPARENTGRADIENT），消除部分残留的亚克力底罩；重申请循环同步。
- **Dock 媒体控制重做**：三个传输键改为圆角胶囊底托 + 居中干净字形；中间键不再把播放三角和暂停双杠叠在一起，改为对称暂停双杠；新增 SDF 抗锯齿 `fill_round_rect` 辅助。

### 盒子折叠位移 / 展开流畅度 / 圆角跳变（四轮）
- **移动后首次折叠轻微位移**：独立盒子窗口原生拖拽只把位置写回 Rust 配置，本地面板 x/y 没跟着更新；下次折叠触发配置同步时面板按旧坐标跳一下。`onMoved` 现在同时本地 `patchBox({x,y})`，面板与 HWND 同位。
- **展开动画不流畅**：① 高度过渡从 320ms 收到 240ms；② 宽度退出过渡列表（折叠/展开宽度不变，不再参与 relayout）；③ 展开后 180ms 内网格保持占位板，避开 300 项图标/缩略图与窗口放大重绘抢帧。
- **圆角直角↔圆角扫变**：border-radius 移出过渡动画，按状态即时定值——展开 10px，折叠胶囊 18px 全圆角，动画过程中不再扫角。

### 霜冻改冰晶 / 雷雨云改纹理 / 极光改光帘 / 删除落叶与彩虹（五轮）
- **落叶、雨后彩虹下线**：Rust 侧删掉 `RainPreset::Rainbow|Leaves`（`parse` 仍把这两个旧字符串落到 `Rain`，
  老配置不会读崩）、`Mood` 变体、粒子配额、运动与绘制分支、整段叶片绘制和 `draw_rainbow`；前端删掉
  `FxPreset` 的两个成员、`FX_PRESET_OPTIONS` 两项、`FX_SPECIAL_PRESETS` 两项、`computeIntensity`/
  `effectiveIntensity`/`demoIntensityFor` 的对应臂，以及不再被引用的 `sakuraPetal`。
- **霜冻：羽毛 → 冰晶**。旧 `build_frost` 每根主枝带常量弯曲、侧枝张角 1.05~0.85 rad，形状就是蕨叶。
  现在：① 主针完全**直线**生长，只在起点有 ±0.28 rad 抖动，中途绝不弯；② 每 4 px 在**精确 ±60°** 分叉，
  子枝长度 = 剩余长度 × 0.5，alpha 递减，代深到 3；③ 新增**六臂冰花**核（60° 均布、起始角随机、长 5~21，
  核上叠半径 2.5~4.5 的**六边形环**）；④ 边缘霜晕压到 30/22 上限 54，让晶体主导；⑤ 边缘种子分三档长度
  （5~18 / 22~48 / 48~92），避免整圈长成一排同样大小的"小枞树"；⑥ 孤立闪点只留在靠边 90 px 以内。
  单像素 + 半强度邻像素，保证线是线。
- **雷雨云：圆团堆叠 → 噪声纹理**。旧方案把 `puff` 椭圆按排堆出来，用户判定"太假"（气泡膜）。
  改成**预生成可平铺云纹理**：`hash01`/`vnoise`/`fbm`（4 层、横向 16 格周期，天然无缝），
  阈值 0.46 × 2.6 得到真实空隙，叠一层 x/34、y/22 的中频细节做云边锯齿；垂直包络 `(rel*2.3)^0.55`
  让顶部是实心云盖、到 62% 高度散尽；着色用**横向+纵向梯度做山体阴影**（光从左上），底部暗、顶面亮，
  密度低处不压暗，形成柔和亮边。每帧两层纹理按 drift 平移混贴（后层 0.55、前层 0.86）做视差。
  纹理按 dark/light 两套调色、两张不同种子，首次用到时才构建并缓存（避免天气层启动时卡住）。
- **极光：光团+竖丝 → 逐列光帘**。下沿曲线 `sin(0.0055x + 0.15t)·amp1 + sin(0.015x − 0.22t)·amp2`，
  厚度沿 x 呼吸；竖直方向 t=0 在下沿、1 在顶，`prof = 0.30(1-t)^2 + 0.70(1-t)^0.55` 让帘体到 3/4 高度仍有亮度，
  再叠 `0.42(1-t)^16` 的锐利唇边；带状竖纹取三列平均（单像素梳齿会变成"条纹管"）。
  **关键**：极光是自发光，不能用 source-over——新增 `add_px`/`soft_blob_add` 做加法混合（并抬 alpha），
  否则亮绿叠在壁纸上会变成灰烟。另加 9 枚大半径加法辉光做"天空发亮"，下沿辉光稀疏化（x%24）避免累加成
  第二条亮线；第二层只做低增益雾，不加唇边，两层边缘不再交叉。
- **离屏帧**：`.tmp-shot\d51`–`d57`（frost/thunder/aurora）。探针 960×540 dump，不改桌面。


### 雷雨遮挡关系 / 霜冻照照片重做 / 极光修 bug 与虚无化（六轮）
- **雷雨：遮挡关系修正**。旧代码把闪电画在降水粒子之后、通道从 `y=0` 起笔，等于「云上一条线、雨下一条线」全反了。
  现在 `draw_lightning()` 从降水块里抽出来，放进**天空层**（云层之后、`sky_mask` 擦除之前），起点落在
  云底内部 `y0 = h*(0.19+0.05|sin|)`，终点 `0.70h`；沉浸模式下会和其它天空元素一起被窗口遮罩正确擦掉。
  云与雨的前后关系因此成立：闪电自云中劈出，雨丝压在通道之上。
- **雷雨：通道重画**。原实现是等分正弦抖动，出来是锯齿轮廓（像折线图）。改为**不等距折线**：节点纵向步长
  `0.45+1.15*h` 随机，横向幅度从云底最大向地面收紧，转角处做加法辉光（光池在折点）；通道三层（白心 / 侧亮 / 上沿），
  靠近云的一段更粗、末端收成发丝；侧向分叉三条，长度 3–7% 高度、角度浅，很快衰减。
- **霜冻：先查真实微距照片，再重做第四版**。结论三条：① 真实窗霜是**银白冷调**；② 是**成片的冰壳**（乳白、有厚度），
  不是雾也不是砂；③ 结构上是**极细的晶界丝网 + 少量羽状枝晶**，并且枝晶长在冰里，不浮在空玻璃上。
  据此三层构建：`dens` 覆盖场（大尺度 fbm + 中尺度 fbm + 边缘加权）→ **冰体**（`116→138` 基值 + 中/细两级噪声做厚度，
  上限 208）→ **晶界丝网**（ridged noise `1-|2n-1|` 三个尺度，`r^6/r^4/r^4` 细化成线）→ **羽枝**（`d>0.62` 的密集区里
  3–6 根长度 12–26 px、±60° 带须的主肋）→ 六臂核（仅 `d>0.34`，不再散落空玻璃）→ 闪点。
  另加**松散颗粒**：`0.16<d<0.30` 时按细噪声零星长粒，把生硬的边界变成结霜前缘的毛边。
  颜色由暖奶油 `(255,236,214)` 改为冷白 `(255,249,238)`。
- **极光：两个致命 bug + 虚无化**。① `blur_rgb` 滑动窗口**原地写回**，累加器减到的是自己刚写出的值，两趟后整幅归零 ——
  这就是极光「一直不出图」的真因，改为每趟从副本读、向 `buf` 写；② dump 模式仍 `collect_occluders()`，
  桌面窗口把 `occl_mask` 铺满、天空层被整片擦掉，加 `dump.is_none()` 守卫。
  出图后按「虚无缥缈」调：高空薄雾 `58→34`、竖纹幅度 `0.32→0.48`、帘体逐像素加 `fbm` 有机调制
  `a *= 0.42+0.72*nz` 把光带打散成一片一片的光，增益 `268/172→312/196`、帘厚 `0.34/0.26→0.38/0.28`。
  现在没有硬边、没有平板感，光是一团团浮在暗天里。
- **离屏帧**：`.tmp-shot\d70`–`d82`（frost / thunder / aurora）。`NextDesktop.exe` 已按此版重建。


### 沉浸真正生效 / 霜冻毛玻璃 / 雷电极光重画 / 任务栏实测结论（七轮）
- **沉浸不盖窗口：真因不是 z-order，而是降水没有按遮罩裁**。旧逻辑只把**天空层**（云/极光/沙雾）按 `sky_mask`
  擦掉，降水粒子与霜层完全不裁，于是雨丝直直画在浏览器窗口上——实测截图里「沉浸失败」的本体。
  新增 `erase_occluded()`（按 `sky_mask` 逐像素整 4 字节清零），只在沉浸模式跑两趟：降水粒子画完、落地涟漪之前，
  以及 `draw_frost` 之后。窗口顶边另加**溅射**：粒子记录 `prev_y`，若 `gx` 落在某个 occluder 的 x 区间内且
  `prev_y < top <= y`，就在 `(gx, top-2)` 压一个 `Splash` 并把粒子重置回屏幕上方，溅点刻意留在一格矩形外，
  因此不会被擦除。
- **沉浸↔壁纸层切换不即时**：`rain_loop` 原来只有 `immersive` 分支会 `SetWindowPos(HWND_TOP)`，切回壁纸层
  没有任何代码把它**放下去**，层就停在前台——两种模式看起来一模一样，必须重开天气层才复位。改为记录
  `last_immersive`，模式一变就把 `last_z` 提前 10s 立刻重排；非沉浸时取 `FindWindowW("Progman")` 作参照窗，
  `SetWindowPos(hwnd, desk, … SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_SHOWWINDOW)`，把层插到桌面之上、
  所有普通窗口之下。
- **霜冻改「毛玻璃 + 分形雪花」**。用户否掉的是「白 alpha 遮罩」，要的是玻璃质感。`build_frost` 整段重写：
  先按注册表壁纸（`HKCU\Control Panel\Desktop\WallPaper` + `WallpaperStyle`）以 Fill 规则缩放，再做可分离 box blur
  （两趟≈高斯，`radius=(bw/90).max(6)`）得到**模糊壁纸**；冰体 `cov=(0.44+0.22*v+0.22*edge).clamp(0.22,0.84)`，
  颜色= `blurred*(1-milk)+冷白*milk`，`milk` 由大/中尺度 fbm 与 1.45px 细颗粒调制——乳白但不糊。
  雪花用 `fstamp/frib/flake` 递归画**六臂分形**：主轴每 `steps/3` 分 ±60° 子肋，子肋再分一级，alpha 沿线衰减；
  大朵 `dmax=2`、小朵 `dmax=1`；放 10 朵在左右两侧、1.45×半径做拒绝采样避免叠成一团，中间补 2 朵小的，全屏闪点。
  踩过的坑：整屏 `ridged noise` 细网（周期 7px）出来是「苔藓/迷宫」，删掉换细颗粒才对；`put()` 参数序是 **b,g,r,a**。
- **雷雨：形状与分叉**。① 主干节点横向位移原来不受纵向步长约束，云底附近一步能横跳 40px 而只下降 5px，
  出图是一条横贯云顶的虚线——现在 `dx` 夹在 `±dy*1.35` 内，每一段都必须是「往下走的折」。② 分叉重写为固定
  五条，位置 0.36/0.44/0.58/0.72/0.84、长度 6–15% 高度、左右交替；侧枝斜率 20–38° 且带回归项
  `vx += sin*0.26 + (slope-vx)*0.22` 并夹 ±0.85，保证始终「落大于横」；侧枝每 4px 加淡蓝光池，alpha 沿长度 `(1-q)^0.75` 收。
- **极光：加色**。新增 `aurora_color(t, warm)`：下沿氧绿 `(86,236,168)` → 中层氮青 `(62,214,208)` →
  高空氧紫 `(176,138,238)` → 顶缘品红 `(232,122,198)`；`warm` 由 fbm 给出，让部分柱带粉调。
  上帘 `tt = t + 0.40`，因此两条帘分别读成「低空绿」与「高空紫粉」，薄雾也走同一调色板（`0.18+0.42*fy`）。
- **任务栏「全透明」：本机实测结论（不可达，已改行为）**。写了两支诊断 example 逐项实测：
  `SetWindowCompositionAttribute` 四态 × flags/color 六变体共 48 组，对 `Shell_TrayWnd` 与
  `Windows.UI.Composition.DesktopWindowContentBridge` 全部「返回 1、像素零变化」（对 bridge 更是 E_INVALIDARG）；
  `DwmSetWindowAttribute(38)` 四种 backdrop（none/2/3/4）对 tray 接受、对 bridge E_INVALIDARG，条区均值
  `63,63,63 → 63,63,63` 一字未变；`SetLayeredWindowAttributes` 色键把条区变白；只裁 bridge 或 tray+bridge
  都是「壁纸直通、图标全无」。结论：该 build 把**底色与图标画在同一张 XAML 合成面**，进程外只能整层连图标一起去掉。
  既然「不要影响任务栏图标」是硬约束，`key`/`hidden` 不再裁剪：恢复整条任务栏、保留图标，并返回说明；
  前端选项与提示同步改成「全透明(保图标 · 本机待系统开放)」，把 48 组实测写进提示，不再假装能做到。
- **离屏帧**：`.tmp-shot\d95`–`d99`（frost 迭代链 / thunder 分叉迭代）、`e00`（雷雨终帧）。`NextDesktop.exe` 已按此版重建。

### 开机启动改计划任务 / 混音器行不再假装空闲（八轮）
- **开机启动为什么一直失败**：查注册表 `HKCU\...\Run`，`NextDesktop` 这个值**根本不存在**；而代码里写的字符串是
  `format!("\\\"{exe}\\\"")`，在 Rust 里等于 `\"C:\...\NextDesktop.exe\"`（字面带反斜杠的引号），就算写进去
  Windows 也解析不出可执行路径。更根本的是本程序要求管理员权限，Run 键是由 explorer 以**未提权**身份启动的，
  要么静默失败、要么在登录时就弹 UAC——两者用户都只会说“没启动”。
  所以改成**登录计划任务**：`schtasks /Create /TN NextDesktop /TR "<exe>" /SC ONLOGON /RL HIGHEST /F`，
  由任务计划服务用高权限令牌拉起，不弹 UAC。关闭时 `/Delete /F`；`autostart_get` 改为 `/Query`。
  另外启动时跑一次 `autostart_refresh`：若任务存在，就用当前 exe 路径重写一次，避免重建/移动 exe 后指向旧路径。
  旧的 Run 值在每次写入前顺手清掉。
- **混音器里看不到浏览器**：用 `mixer_dump` 实测——Edge 播着音频时后端**是**能看到 `msedge` 这一行的，
  但所有非系统会话的 `GetState` 都答 `ApplicationSilent`，`IAudioMeterInformation` 的峰值也读成 0，
  于是每行都按“空闲”渲染（`.mix__row--idle` 只有 0.48 不透明度），看上去就像浏览器根本没出现。
  系统自带的混音器并不猜“是否在响”，有会话就按正常强度列出，这里改成同一口径：未静音的活会话一律按活动行显示，
  并给 `IAudioMeterInformation::GetPeakValue` 留了峰值判断（真读到非零时优先用它）。
  顺带修了跨设备去重：同一会话在另一端点上是“活动”时，要覆盖掉先前的“空闲”记录，否则一直是灰的。

### 屏蔽可以只针对一个窗口（九轮）
- **问题**：`dock.json` 的 `blocked` 只存 exe 路径，而 `running_apps()` 在枚举时按 exe 过滤，所以
  对桌面歌词右键「屏蔽此应用」等于把整个 DadaMusic 从 Dock 里抹掉——主程序图标也没了。
- **数据模型**：屏蔽项现在有两种形态：`<exe>`（整个应用）与 `<exe>|<窗口类名>`（只这一个窗口）。
  匹配函数 `entry_matches(entry, exe, cls)` 统一处理；`unblock_app` 传窗口项只删自己，传 exe 则连带清掉该程序的窗口项。
- **身份来源**：`RunningApp`/`NativeRun` 增补 `cls` 字段（窗口类名）。同一程序的两个窗口共用 exe、但类名不同，
  这就是「只屏蔽其中一个」能成立的依据。
- **交互**：右键 Dock 运行图标的「屏蔽此应用」现在先看该 exe 在条上有几个窗口——多于一个就写 `exe|cls`（只藏这个窗口），
  只有一个才按整个应用屏蔽，避免单窗口程序被写成永远等不到 ⁄ 的窗口项。
- **设置页**：屏蔽列表按条目渲染，`exe · 整个应用` / `exe · 仅隐藏窗口 <class>`，解除时把整条原样回传。
- **顺手修复现状**：你现在的 `blocked` 里是 `<ProgramFiles>\DadaMusic\dadamusic.exe`（整应用），已备份为
  `nextdesktop-dock.json.bak-blockfix` 并清空，主图标会回来；新版本里对歌词那个图标再屏蔽一次即只藏歌词。

### 霜冻改成“玻璃上的凝结”（十轮）
- **方向**：用户指出真实窗霜的主体是**玻璃**——阳光透过毛玻璃很好看，且凝结是缓慢形成的，不该是一堆摆上去的白色雪花。
  所以 `build_frost` 的主权重从「晶体」挪到「玻璃」，晶体退成极淡的沉积。
- **玻璃层**：模糊壁纸 → 乳白遮罩 `milk=0.40+0.13*v+0.10*grain+0.10*cov`（比上一版更厚、更均匀）→ 暖色阳光叠加
  `sun = exp(-(((sx-0.20)*1.45)^2 + ((sy-0.12)*1.80)^2))`，`warm = 20*sun*(0.30+0.70*cov)`，
  按 BGRA 分别加到三通道（红多蓝少），让冰面透出阳光的暖调，而不是灰塑料。
- **晶体改为独立掩膜**：`crys: Vec<u8>` 单通道，`crib` 沿长度衰减 `1-0.42t`、子肋在 `t<0.85` 才分叉；
  画完先 `blur_mask(r=2)` 再 `blur_mask(r=1)` 两趟可分离盒模糊，**软化到看不见硬边**，然后才叠回玻璃：
  提亮 `k=(c*0.42).min(0.42)`、透明度 `+c*72`。数量 16 朵（2 大、3 中、其余极小）+ 中间 3 朵点缀，alpha 74–108。
- **边缘扇状生长**：真窗霜从窗框往里长。新增 16 组「风扇」：随机取四条边之一、沿边随机点，向内侧发 5 条长短递减的肋
  （`len=bw*0.020..0.058`、alpha 58–84），一并进掩膜再模糊——这是让画面读成“缓慢凝结”而非“撒粉”的结构。
- **闪点**：密度从 `bw*bh/2200` 降到 `/6000`，alpha 196，避免变成糖霜。
- **离屏帧**：`.tmp-shot\e01`（首版毛玻璃+极淡雪花）→ `e02`（再降对比、加阳光）→ `e03`（补边缘扇状生长，终帧）。

### 沉浸模式不能“擦干净”（十一轮）
- **现象**：开了沉浸，屏幕上什么都没有。
- **原因**：上一轮为了「不盖窗口」，把落在窗口矩形里的降水**整像素清零**（`erase_occluded` 写 0）。
  只要有一个最大化窗口，遮罩就铺满整屏，于是整幅降水被擦光——用户看到的不是“克制”，是“没有”。
- **改法**：不清零，改成**降强度**：被窗口覆盖的像素四通道同比缩到 `OVER_WINDOW = 0.45`（缓冲是预乘 alpha，
  所以颜色必须跟 alpha 一起缩，否则会透出白边）。这样沉浸层仍然浮在窗口之上、雨丝看得见，
  但只有 45% 强度，读内容不受影响；窗口顶边的溅射与积水仍在。
- **可调**：想更明显把 `OVER_WINDOW` 提到 0.7~1.0；想更淡就降到 0.3。
## 第十二轮 · 设置改动即时生效 + 标题栏按钮并入玻璃风

- 新增后端命令 `settings_live_apply`：从内存里的 FX 配置推给所有天气表面（`fx_apply(..., refresh_surfaces=false)`，只换参数不重摆窗口，所以拖滑杆不闪），再 `native_request_config_reload()` 让 Dock 重新排版条带，最后按 `config.taskbar_accent` 重新断言任务栏模式。
- `App.tsx` 统一入口：监听 `cfg / fxPreset / overlayMode / fxStart / fxEnd / taskbarMode / hwAccel / pauseFs / pauseBattery / boxTheme`，变化后 180ms 去抖调一次 `settings_live_apply`，首次渲染跳过。此前每个页面各自调重应用，漏一项就得重开设置窗口。
- `config_set`（换壁纸/视频根目录）保存后补 `repaint_native_surfaces()`，序列改变立刻反映到壁纸层与启动台。
- 标题栏三个按钮重做：从 46px 满高方块（Windows 深色 chrome 观感）改为 30×30、9px 圆角玻璃片，6px 间距、10px 右内边距；hover 提亮 + 描边，close hover 走低饱和珊瑚红而不是 `#e81123` 硬红，active 轻微缩放到 0.94。light tone 下另有白色半透明覆盖，保证暖色玻璃界面上是浅色胶囊而不是黑块。

## 第十三轮 · 沉浸为什么一片空白（真因不是 z-order）

现场证据：`NextDesktopWeather` 窗口存在、可见、2560×1440、未被 cloaked，但渲染线程 `z-raise` 日志里的 hwnd 与系统枚举到的窗口句柄不是同一个；被反复 `SetWindowPos`/`UpdateLayeredWindow` 的那个 hwnd `IsWindow=false`（早已销毁）。也就是说：旧的渲染线程没退出，新的窗口没有人在画。

- 真因：`RainOverlay::stop()` 只把共享的 `running` 置 false 后直接 detach 线程，随后 `start_overlay()` 又把同一个 `Arc<AtomicBool>` 置回 true。旧线程还没来得及看到 false 就又被"续命"，于是继续往已 `DestroyWindow` 的句柄上画帧；新窗口本身没有任何循环在刷新，自然全透明。
- 切模式会走 `fx_set_config → fx_apply → show_surface_windows`，正好触发一次 layer 重启 —— 所以"壁纸层有雨、一按沉浸就什么都没有"。
- 修法：每次 `start_overlay` 分配新的 generation 旗标（旧线程只认自己那一代，必退），并给渲染循环加自愈：每秒 `IsWindow(hwnd)`，窗口没了就 break，不再对死句柄画帧。
- 第二个叠加因素：全屏应用在前台时 suspend 会 `SW_HIDE` 整层。壁纸层这样省电合理，但沉浸的语义就是盖在应用之上，所以 immersive 分支现在忽略 fullscreen 暂停（电量暂停仍然生效）。
- z-order 侧：实测本机正常窗口带里，天气层上方只有 4 个普通窗口（其余 59 个是 topmost），即 `HWND_TOP` 本身是有效的；之前"以为是 z-order 问题"是被死句柄误导。抬升时加了 `AttachThreadInput`（后台进程改 z-order 会被前台锁静默忽略），只记一次 `z-raise` 日志。
- 诊断工具：`examples\zprobe.rs`（测后台进程能否改自己 z-order，并输出上方 topmost/normal 数量）、`examples\zprobe_paint.rs`（用 UpdateLayeredWindow 画一块半透明红验证合成链路）。结论：独占全屏游戏在前台时任何普通层都不会出现，这也解释了全屏场景"看不见"。

## 第十四轮 · 启动台/设置"点了没反应"：不是窗口逻辑，是整实例没有 WebView 窗口

现象：点 Dock 启动台按钮、右键 Dock 菜单、托盘"显示 NextDesktop"，全部无声失败；日志统一是
`start toggle / menu / flyout: w.hwnd() failed, aborting show`。

实测（P/Invoke `EnumWindows` 按 pid 枚举）：坏实例 pid 22164 只有 Dock、DockPreview、DockTip、
NextDesktopWeather、DisplayWatch、Hotkeys、ime、tray_icon_app、`Tao Thread Event Target`，
**一个 `Tauri Window` 都没有**（连日志里刚打印 "box window: created" 的盒子和时钟窗也不在）。
`w.hwnd()` 返回 `the underlying handle is not available` 是 tao 在"创建消息还没落地/句柄拿不到"时的文案，
也就是说这些 WebView 窗口在管理器里存在、在桌面上不存在。

对照：干净重启后的同一份二进制，窗口清单里 `NextDesktop`×2、`NextDesktop Start`、`NextDesktop 盒子 桌面`、
`NextDesktop clock` 全都在，`health: 5 webview windows, all handles ok`。
所以这不是窗口绘制逻辑的回归，而是**启动竞态**：上一个实例（或它的 WebView2 环境）
还没退干净，新实例拿到 mutex 后去建 WebView2，整批建窗全部"报成功但不落地"。

修法（`src-tauri\src\lib.rs`）：
1. `single_instance_guard` 重试窗口 12×300ms → 20×300ms；**只要经历过重试**才拿到 mutex，
   再补 2500ms 让旧进程丢完 WebView2 环境，并打一行 `guard: previous instance released the mutex, settled +2500ms`；
   6 秒仍被占则打 `guard: another instance still holds the desktop — exiting` 后退出。
2. 新增启动体检：+6s 遍历 `webview_windows()` 逐个 `hwnd()`，输出
   `health: N webview windows, all handles ok` 或
   `health: ALARM ... no HWND for [...] — this instance cannot open those windows; restart NextDesktop`。
   以后再出现这种"活着但点不开"的实例，日志第一眼就能定性。

顺带（`rain_native.rs`）：沉浸抬 z-order 的 `AttachThreadInput` 在当前前台是全屏独占程序时跳过
（`suspend::REASON_FULLSCREEN`）——那种情况下层本来就不可合成，借前台线程输入队列只会多一个卡死别人的机会。

## 第十五轮 · 沉浸不该覆盖窗口：窗面清零，只留落沿与沿边流下的水

用户反馈："沉浸就只是让雨落在窗口上而已，不要遮挡窗口。"

问题在 `rain_native.rs::erase_occluded`：上一轮为了让"整屏被一个最大化窗口盖住时沉浸不至于什么都看不见"，
把窗口矩形内的降水**保留 45%**（`OVER_WINDOW = 0.45`）。实际观感就是整个窗口正面糊了一层半透明的雨膜 ——
窗口自己的像素被压暗、被雨丝盖住，正是"遮挡窗口"。

现在的语义按物理来：雨在窗外，落在窗口上沿、从下沿滴下来，窗面本身一个像素都不碰。
- `erase_occluded` 改为把窗口矩形内的像素**整块清零**（不再缩放 alpha）。天空、地面、降水全部被清掉。
- 窗口上沿的火花不再当场 `put`（那样会被随后的清零一起抹掉），改为塞进 `splashes` 队列——
这一批是在清零**之后**才画的，所以"雨打在窗口上沿"能留下，而窗面依然是干净的。
- 下沿滴水本来就生成在 `ry + rh`（矩形之外），不受清零影响。
- 图层仍是 `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`，点击直接穿透到下面的窗口。

顺带记一笔：这轮之前，沉浸的雨丝在窗口正面按 45% 铺满，是唯一一处"看得见但不对"的地方；
现在窗口区域只剩三样东西：上沿的溅点、下沿的水线、桌面空隙里的雨。

## 第十六轮 · 天气层开关"开一秒就没了"：遮罩在首帧之后才生成

现象：点「开启天气层」能看到一秒钟，然后干干净净；「预览天气效果」同样什么都看不到。

原因在 `rain_native.rs::rain_loop`：`occl_mask` 初始化是全零，第一次真正采样要等到循环里
`last_occ` 的 400ms 节拍。也就是说图层开头约 0.4–1 秒是"没有遮罩"的版本 ——
云层、地面、全强度雨丝压在每一个窗口上；遮罩一落地，窗口矩形被处理掉，画面就"没了"。
用户读到的正是"开启和关闭能看到一秒，然后没了"。

修法一：`occl_mask` 在进入循环前就用 `collect_occluders()` 建好（headless dump 仍留空掩码），首帧即正确。
修法二：`erase_occluded` 从"整块清零"改成**只留雨滴的亮核**（`alpha >= 170`）：
- 整块清零 → 窗口干净但雨也没了（上一轮的样子，"沉浸就是什么都没有"）；
- 保留 45% → 整面窗口糊一层半透明雨膜（"把窗口盖住了"）；
- 保留亮核 → 雨滴还在窗口上看得见，但只是一颗颗像素点，没有长尾、没有软边、没有雾。
云、地面、积水在窗口矩形内依旧整块清掉（那才是真正"挡窗口"的部分）。
窗口上沿的溅点、下沿的水痕不受影响，它们本来就画在矩形之外 / 清零之后。

预览按钮走的是 `fx_set_config`（`followWeather=false`、强度 0.45），和开关同一条链路，因此一起恢复。

## 第十七轮 · 真正的病根：天气层根本不在最上层（z-order 被 Windows 拒绝）

现象串起来：开关"开一秒就没了"、预览"预览不出来"、雨"只有屏幕顶部一毫米、下不下来"、沉浸"什么都看不到"。
前两轮一直在改遮罩和雨滴回收，但截图逐像素比对给出了另一个结论：窗口区域内**一秒内变化像素 = 0**，
而桌面空隙里有几十处变化 —— 雨确实在画，只是画在了应用窗口**后面**。

证据链：
1. `z-raise: hwnd=0x… idx=61..82`：图层首次抬升后，在 z-order 里仍有 61~82 个窗口压在它上面。
2. 现有抬升是 `SetWindowPos(hwnd, HWND_TOP, …)` + `AttachThreadInput` 借用前台队列，450ms 一次。
   后台进程没有前台权，这个调用返回 TRUE 但**什么也不做**（topmost 位始终没置上）。
3. 桌面端老注释写着"HWND_TOP，不要 TOPMOST，雨要盖住普通窗口但待在任务栏下面" ——
   这句话前半句在 Windows 上不成立：普通带内"置顶"是前台进程的特权。

修法：**在创建窗口时就把 TOPMOST 位带上**。
- `CreateWindowExW` 的 ex 加上 `WS_EX_TOPMOST`（0x8 —— 注意不是 0x80000，那是 LAYERED；
  同样的常量错误这一轮在 `weather_occluders` 里也修过一次）。
- 创建发生在任何人能派发输入事件之前，窗口管理器直接把它放进 topmost 带，之后任何普通窗口都不可能再压住它。
- 450ms 的抬升逻辑改成"只自检 topmost 位还在不在"，不再每 450ms 去借别人线程的输入队列。
- 壁纸层模式（`overlay_mode = wallpaper`）仍然创建在普通带：band 在创建时就固定，改不回来，
  所以 `沉浸 ↔ 壁纸层` 的切换改成**重建图层**（`rain_native::rematch_display`），
  否则离开沉浸后它还会浮在所有窗口上面，而进沉浸时又永远抬不上去。
  `RainOverlay` 新增 `mode_now`，`sync_rain_from_fx` 比对后重建并打日志 `weather: mode switch → rebuilt layer`。

同一个改动带来的两个副作用，一并处理：
- 图层现在压在任务栏和 Dock 之上。天空/地面/积水是"板子"，会糊住托盘图标，所以
  `collect_occluders` 把任务栏那一条（`weather_occluders` 只报高度不报矩形）补成一个遮挡矩形，
  与窗口矩形同等对待。雨丝不受影响 —— 雨点落在任务栏上是雨，不是板子。
- 雨滴在窗口正面**不再做任何裁剪**。`erase_occluded` 现在只服务霜冻：霜冻是一整张玻璃，
  盖住窗口就是盖住窗口，该裁；雨滴是 1–2px 的线，盖不住任何东西。
  这同时干掉了本系列里两个互相矛盾的结论（"什么都没有" / "把窗口盖住了" / "只有亮核"）。

实测（`NextDesktop.exe` hash `A36429F8…`，pid 5228）：
- 天气层 ex = `0x80800A8`，topmost=True，`z-raise: idx=25`。
- 两帧间隔 130ms 逐点比对：左栏 75、右栏 429、中部 726（此前全是 0），桌面空隙 151。
- 截图里雨丝同时落在壁纸、豆包窗口、WeGame 窗口和任务栏上，窗口内容清晰可读。

## 第十八轮 · 把两种模式的差别收成一句话

用户给的判定标准：**沉浸和默认的差别只有一条 —— 沉浸的雨会落在窗口上，窗口上沿有溅点、下沿有滴水；两种模式都不遮挡窗口。**

对照现有实现，两条都对得上：
- 遮挡类的东西（云层、雾、地面水、霜冻）只在"板子"里，沉浸下按窗口矩形整块裁掉；
- 雨滴是 1–2px 的线，不裁，所以"落在窗口上"看得见、挡不住字。

但 `壁纸层` 的定位一直是错的，而且错法和上一轮同源：
- 代码写的是 `SetWindowPos(hwnd, progman, …)`，注释读成"排在 Progman 之后 = 贴着桌面"；
  实际上 `hWndInsertAfter` 的含义是"放到这个句柄**下面**"，字面意思就是钻到壁纸后面。
- 更根本的是：后台进程改 z-order 会被拒，所以这句多半根本没生效，图层停在创建时的位置 ——
  普通带最上面，也就是**压在所有应用窗口之上**。于是"默认"看起来和沉浸只差溅点/滴水，
  正是"两种模式看起来一样"的来源。

改法：锚点换成"当前坐在桌面正上方的那扇窗"（`GetWindow(progman, GW_HWNDPREV)`），
插到它下面 —— 这是唯一一个"在壁纸之上、在所有应用之下"的位置。
并加一次性日志 `z-desk: hwnd=… idx=…`，两边模式都能在日志里看到图层最终落在第几层。

顺带说明：`NextDesktop.exe` 需要管理员权限，工具侧（非提权 shell）无法代为启动，
所以这一版是换好二进制 + 留给你双击启动。

## 第十九轮 · 窗口是"挡雨的东西"，不是"屏幕"

用户判定："是落在窗口顶部，而不是窗口上。你不要影响窗口内容。现在窗口内也下雨，这明显不对啊。
之前做的窗口顶部水花和底部滴水的效果呢？"

上一轮我把雨滴的裁剪整个撤了，赌"雨滴是 1–2px 的线，挡不住字"。方向就是错的：
沉浸的雨是**落在窗口上沿**（窗口是个立体物件，雨打在你眼前的窗口边框上），不是把雨斜投影到窗口玻璃上。
窗口内容必须一动不动。

改法三条：
1. 降水重新进遮挡表：`erase_occluded` 在 precipitation 之后整块清空窗口矩形（天空/地面本来就更早清）。
   窗口正面回到"完全干净"，字一个像素都不受影响。
2. 上沿水花重做。旧版是三个 2px 点、alpha 130，压在深色窗口上根本看不见。
   现在是一颗常亮的核（alpha 230）+ 左右横向跑开的火花 + 两粒向上溅起的水星，统一按 0.34s 衰减；
   触发量改成按上沿宽度算（`dt * intensity * (4 + rw * 0.012)`，1982px 的窗口约 6 个/秒），
   雨滴穿过上沿的那一刻再加一次（概率 0.15 → 0.3）。池子上限 52 → 90。
3. 下沿滴水之前"消失"的真正原因：滴水像素画在遮挡清理**之前**，被同帧清掉了。
   现在只保留物理推进，像素挪到清理之后、和上沿水花同一段画；`z` 字段存生成高度，
   从下沿往下 64px 内渐隐（旧公式按屏幕高度衰减，窗口底边在 1300 左右时 alpha 只剩 20，等于没有）。

预期观感：雨在窗口四周的桌面上正常下；落到窗口上沿就"停下"并溅起水花；窗口正面干净；
下沿每隔一会儿掉几滴水下来。

## 第二十轮 · 深度关系定死：天气层在窗口下面

用户一句话定了模型："本身天气层就在窗口下边，根本就不会挡住窗口，沉浸模式只是读取窗口位置和大小，
在顶部和底部加效果而已。"

这条把前面十几轮的"遮罩/裁剪"全部证伪了：根本不需要算遮挡。
天气层是雨所在的那一层深度，应用窗口在它**前面**，合成器天然就把窗口盖在雨上；
窗口矩形只有两个用处 —— 上沿画水花、下沿画滴水。所谓"沉浸"就是这两个边缘效果，仅此而已。

于是删掉：
- `build_occluder_mask` / `occl_mask`（每 400ms 扫一遍全屏 2M 像素再逐帧清零，纯浪费）；
- `erase_occluded` 及其两处调用（降水后、霜冻后）；
- 上一版把窗口矩形里降水和天空全部清掉的那套逻辑（它让窗口正面干净，但代价是整层都要算遮挡）；
- `WS_EX_TOPMOST`：窗口不再创建在 topmost 带 —— 这才是"窗口内也下雨"的真正来源（上一版把图层抬到了应用之上）。
- 沉浸↔壁纸层的"重建图层"（band 不再随模式变化，edge 效果跟着 flag 实时开关）。

保留并加固：
- 两个模式共用一条定位规则：**桌面之上、所有应用之下**。锚点是"当前坐在 Progman 正上方的那扇窗"，
  插到它下面。
- 这条定位在**创建时立刻做一次**，不再等循环里的 450ms 节拍。刚创建的窗口在普通带最上面 ——
  也就是压在所有应用之上 —— 那 0.45 秒的"雨糊在窗口上"正是"开一秒就没了"的最后一层来源。
- 上沿水花（核 alpha 230 + 左右火花 + 向上水星，0.34s）落在窗口上沿**之上 1–9px**，也就是桌面可见的那条缝里；
  下沿滴水从窗口下沿往下掉，64px 内渐隐。两者都在窗口外的可见区域，所以"看得见"。

日志：`z-desk: hwnd=… idx=… immersive=…`（idx 越大越靠下；贴着桌面时应该是几十而不是 1x）。

## 第二十一轮 · 雨滴在窗口上沿"用完就没了"，窗口下方不下雨

用户判定（附截图）："顶部的水花和底部的滴水呢？并且窗口正下方不应下雨，因为被窗口挡住了，当然，只改沉浸模式的效果。"

两个独立问题。

**一、上沿水花其实一直在生成，但画到了窗口里面（被窗口挡住）。**
`y: (top - 2.0) / ky` —— 方向反了。映射是 `buffer = screen * ky`，所以要把屏幕 y 换算进缓冲是 `* ky`，
而 `/ ky`（ky≈0.75）把 112px 的上沿算成了 149px，也就是窗口内部约 85px 处：水花一直在画，
一直躲在窗口后面。改成 `(top - 2.0) * ky`。

**二、雨滴穿窗继续往下落，所以窗口正下方一直在下雨。**
上一版让雨滴"穿过"窗口（以为合成器会遮住），但合成器只遮窗口**后面**，遮不住窗口**下面**。
窗口是雨所在那一层深度里的障碍物，正确行为是"打到上沿就用完了"：
- 雨滴进入任何窗口的 x 范围且已到下沿或更靠下 → 判定为被窗口吃掉（`spent`），归还天空重新落；
- 恰好跨过该窗口上沿的那一帧 → 先记一次水花（概率 0.55，上沿在屏幕最顶上时跳过，避免 y=0 出现一条火花线）；
- 因此窗口下方那一条不再有雨，只剩"下沿滴水"。

只改沉浸：`cfg.immersive` 为假时整段跳过，壁纸层行为完全不变。

## 第二十二轮 · 模式切换看得见、拖窗口不重下雨、水花加大 + 底部积水后滴水

用户三条（只针对沉浸，两种模式都不许碰窗口内容）：
①普通/沉浸切换后天气无法直接预览；②沉浸下移动窗口，雨又开始下了；③顶部水花再大一些，底部要"先有一点积水再滴水"。

**一、切换模式后看不到天气。**
定位链路查了一遍：`changeOverlayMode` 只写 `overlay_mode`，`fx_apply` → `sync_rain_from_fx`
只做 `set_params`（不重建图层），z 序实测天气层仍贴着桌面（`idx=304`，正上方是自家 Dock/clock）。
问题不在"图层被杀"，而在"没人在切换后去确认它还看得见"。于是补了两层：
- 新命令 `weather_layer_reassert`：显示图层 + 按桌面锚点重放 + 若图层已停且 `weather.enabled` 为真则重启；
  前端 `changeOverlayMode` 写完配置立刻调用，切完就是可预览的。
- 循环自愈：450ms 节拍直接校验"我是不是 Progman 正上方那扇窗"，不是就重放（`z-desk repair` 日志，最多 6 次）。

顺带修掉一个真 bug：上一版定位里 `after` 在"已经正确"时会退化成 `desk`，而 `SetWindowPos(hwnd, desk)` 的语义是
"放到 desk **下面**"，于是每 450ms 有一拍把图层塞到壁纸后面再捞回来 —— 一闪一闪的。现在正确位置直接跳过。

**二、拖窗口时雨又下起来。**
原因不是"没有遮挡模型"，而是**采样滞后**：`EnumWindows` 每 400ms 才做一次，拖动时窗口一帧能跑几十像素，
期间用的是旧矩形，雨滴从那几帧的空隙里漏了下去。
- `weather_occluders()` 的 JSON 里加了 `hwnd`；图层记下来，**每帧**对这十几个句柄做 `GetWindowRect`
  （几微秒），矩形永远是最新的；`EnumWindows` 仍然 400ms 一次，只负责"哪些窗还在"。
- 积水带的匹配从"18px 内第一个"改成"最近的一个（dy×1.6+dx×0.6）"，拖动时水跟着边缘走，而不是每帧新建一个。

**三、顶部水花加大 + 底部先积水再滴水。**
- 水花重做：不再是一颗亮核 + 五颗 2px 火花。现在是"薄水片 + 9 束水冠 + 撞击珠"，
  射线沿方向每 0.35px 采样（上一版按整数步长取点，出来是虚线），底部再补一个水包；
  生成率 ×2、寿命 0.34s→0.52s、每颗自带 `power`（0.75–1.35）大小不一。
- 底部新增 `Band`：每条窗口下沿一条水带，按 `dt` 累积（封顶按**屏幕像素**换算，缓冲分辨率不同也一致），
  画法 = 贴着玻璃的 1px 高光 + 蓝灰渐变水体（带噪声，不是一条直杠）+ 下缘第二道微光 + 一串水珠；
  水面下缘用两条正弦叠加做起伏，所以是"水"不是"高亮边框"。
- 滴水顺序反过来：**只有水带攒到一定厚度**才从水带上掉（`level >= 2.4*sy`），
  掉出来的珠子改成"亮头 + 渐细尾巴"，重力 620。这样先有水，再有滴。
- 壁纸层里把 `bands/drips/splashes` 全部清空，模式来回切换不会留残水。

离屏验证（`NEXDESK_WEATHER_DUMP` + `weather_probe`，960×540 缓冲）：水冠连续成束、水带贴着下沿并带水珠、窗口区域不放雨。

## 第二十三轮 · 拖窗漏雨补漏、水花再加大、积水水体改回冷蓝

**一、拖窗口后窗口下方重新下雨（继续补）。**
- 遮挡吃掉雨滴的判定原先还卡着一道 `p.y > prev_y`（必须正在向下落）。被风刮平、
  或已经横在新覆盖区里的雨滴不满足这条，就从刚盖住的区域漏了下去。现在只要落在
  某扇窗的 x 区间、且竖直位置在 `[top, bottom]` 之内就吃掉，不再看运动方向；
  同时补回底边判定，落到窗口下方桌面上的雨保留，不再被误吃。
- 遮挡表重采样 400ms → 150ms，拖动态窗口掉出列表后能更快补回。

**二、顶部水花再加大（第三次）。**
- 水冠 9 束 → 12 束，喷射半径 `4+22t` → `6+34t`，水包/水片半径与透明度上调；
  生成率、`power`（0.95–1.6）、寿命 0.52→0.62s 一并加大。

**三、底部积水：水体加厚、先积水后滴水、颜色修正。**
- 水带厚度上限 `(7+13·i)·sy` → `(11+18·i)·sy`，累积速度上调；滴水门槛
  `2.4·sy` → `3.2·sy`，先攒出可见一层水再往下掉；水珠挂得更低、更大。
- 修掉一个颜色顺序 bug：`put` 直写是 BGR，而水花/积水/滴水的直写颜色按 RGB 传，
  整层水体被反相写成暖米黄；现已全部换回冷蓝（`soft_blob`/`streak` 本来就是 RGB，不动）。

离屏 dump 复核：水冠成束冷白、水带贴下沿带蓝灰水体与水珠、窗口区域不放雨。

## 第二十四轮 · 水花去烟花化、底部改成流动积水、拖窗回种错开

**一、顶部水花：去掉对称放射冠。**
上一版 12 束水冠按上半圆均匀排布，出来是一圈圈白色星芒，像烟花而不是水。
- 改为"低矮水膜 + 少量不规则溅射滴"：一片沿窗沿铺开的宽扁水膜，加一小团贴边薄雾；
  每次撞击只溅 2–4 滴，各自随机方向 / 仰角 / 射程，按抛弧先升后落回水膜，不再有
  每束都带亮点尖的放射射线。
- 每颗水花带独立随机种子，相邻撞击的朝向、大小都不同，不再是模板化的一排。

**二、底部积水：连续流动的水层，再滴落。**
- 水体重写成一整条贴着窗沿的冷蓝水层：上沿一条明亮液面，向下渐隐的蓝灰水体，
  下缘起伏；层内加三条缓慢横向漂移的短亮流纹，读成"在流的水"而不是一条画上去的杠。
- 水珠悬挂在水层下缘，攒到厚度门槛后才往下掉（先积水、后滴水）。

**三、拖窗不再整幕从顶部重下。**
- 被遮挡吃掉的雨滴原先集中回种在 y≈-10 的一条窄带；拖动窗口一次扫掉一大批，
  这批雨同时回到顶部，看起来就是"雨没了、从上边重新下"。现在回种位置错开在屏幕
  顶部 15% 高度内，落下来不再是同步浪头。
- 遮挡判定继续跟随窗口矩形（每帧 GetWindowRect），被盖住的位置保持干燥、随窗口走。

## 第二十五轮 · 重叠窗口边段裁剪接入雨层、底部积水重做

**一、多窗遮挡：边效只画在可见段内。**
采样器早就把每扇窗的上沿/下沿按"前面的窗"裁成了可见段（topEdges/bottomEdges），
但雨层之前把这两个字段丢了，水花和积水沿整窗宽绘制，被前面窗口压住的部分也画出来，
还会溢到旁边壁纸上——截图里那条莫名白线、以及重叠处的越界边效都来自这里。
- `R` 现在携带上/下沿可见段；水花、积水都按段生成，段外不画。
- 水花记下所在段的左右边界，绘制时水膜居中夹紧、溅滴像素越界即跳过，不再超出窗口尺寸。

**二、底部积水重做。**
- 去掉发灰的宽水体和像划痕的横向流纹（之前读成一条画上去的杠）。
- 改成贴窗沿的薄亮水膜：一条贴边高光 + 向下渐隐的冷蓝薄膜，下缘起伏；
  边缘挂珠改成"圆头 + 细尾"的水滴形，像正要顺着边沿滑落，攒够厚度再滴出去。

**三、拖窗雨幕中断（未在真机闭环）。**
离屏无法复现拖动，本轮先把遮挡跟随与回种错开收紧；快速拖动时新盖住区域的干燥跟随、
以及雨幕是否还有整段断流，仍需真机拖一段确认。

## 第二十六轮 · 去掉底部积水滴水、排除桌面歌词浮层、清理陈旧遮挡矩形

**一、底部效果整体去掉。**
- 沉浸生成段不再累积窗底积水带、不再由积水 spawn 滴水，也不再做滴水下落物理；
  每帧 `bands`/`drips` 清空。只保留窗沿顶部水花。
- 积水/滴水绘制循环仍保留为空数组空跑，画面不再出现底部水膜、挂珠与下沿滴水。

**二、音乐桌面歌词浮层不参与遮挡、不画边效。**
- `windows.rs` 新增 `window_title()` 与 `is_lyric_overlay()`；类名或标题含
  lyric / xlyric / desktoplyric / 歌词 / 桌面歌词 的浮层在 `usable()` 阶段直接排除，
  雨不再避开它、也不在它上下沿画水花。

**三、拖动/隐藏时剔除陈旧遮挡矩形。**
- 每帧矩形刷新原先拿不到新矩形（窗口最小化/隐藏/尺寸过小/句柄失效）时保留旧矩形，
  旧位置留在壁纸上就成了那条莫名白线/边效。现在这类遮挡项直接从列表剔除，
  等 150ms 采样重新枚举回来，避免陈旧矩形在已离开的位置画边效。

**四、仍未闭环。**
按住拖动不松手时的雨幕中断，离屏无法复现；本轮先从陈旧矩形一端收紧。真机若仍断流，
需对照断点位置（窗口正下方 / 旁边壁纸 / 整屏）与持续时长再加遮挡矩形快照日志定位。

产物 hash `6221534A02ACB295490427E5F5EE8D7A91EAB7FE15E0787B87D6494F7A44BB7A`。

## 第二十七轮 · 真机枚举定位歌词窗、同进程副窗兜底排除

**一、真机窗口身份（win_probe 原始枚举）。**
- 桌面歌词：`cls=Tauri Window title=桌面歌词`，pid 与主窗 `Dada Music` 相同（36512），
  434×120、置顶；主窗 1280×820 正常计入遮挡。
- 自家 Dock / 盒子 / 时钟 / 天气层均为本进程（pid 35536），已由 self_pid 排除。

**二、排除规则分两层（按窗口，不按进程）。**
- 标题/类名关键词：含 lyric / xlyric / desktoplyric / 歌词 / 桌面歌词 的浮层直接排除。
- 同进程兜底：同一 pid 内保留面积最大的主窗；其余高度 ≤160、置顶或工具型、
  面积不足主窗一半的副窗（歌词条）一并排除。这样即使播放器把歌词窗标题改成
  当前歌词文本，也不会被当成需要挡雨的窗口；主音乐窗仍正常挡雨。
- 探针复核：`Dada Music` 主窗在列表内，`桌面歌词` 已不在列表。

**三、按住拖动停留问题（仍未闭环）。**
离屏无法复现拖动；现有 `NEXDESK_WEATHER_DEBUG_OCC=1` 调试计数会每秒打印遮挡矩形与
below_top/inside 计数。真机复现按住拖动时，可据此对照是矩形陈旧还是粒子未回种。

产物 hash `6553595FABE5CDFA4E2985AA9FF888A4AB1A35A348D0BBD19BC70B843A613917`。

## 第二十八轮 · 开机竞态：图标隐藏重试 + 丢失句柄窗口自动重建

**现象（重启后真机日志）：**
- 进入桌面后图标未自动隐藏；盒子、时钟小组件不见；Dock 启动台点击无反应。
- 日志：`SHELLDLL_DefView not found — icon state untouched`（开机时 Explorer 图标层尚未注册，
  一次性隐藏直接放弃）；`health: ALARM no HWND for ["box-…","start","widget-w-clock"]`。
- 那条 `guard: another instance still holds … exiting` 是重复启动的第二个实例正常退出，
  不是当前实例。

**一、图标隐藏改为轮询重试。**
- 开机若一次性找不到 `SHELLDLL_DefView`，后台线程每秒重试一次，最多 20 秒，
  等图标层注册出现后再隐藏；成功即停。

**二、健康检查加自动重建。**
- 开机 6 秒后巡检各 WebView 窗口句柄；发现丢失的，再等 6 秒让 WebView2 环境缓过来，
  仍无句柄的窗口在主线程销毁后按配置重建（盒子 sync、小组件 sync、启动台 prewarm），
  重建后再巡检一次并写入日志。

**三、仍需真机复核。**
- 本轮无法离屏复现开机竞态；重启进入桌面后观察：图标是否自动隐藏、时钟/盒子是否出现、
  启动台能否点开。若个别窗口重建后仍无句柄，日志里 `health: after rebuild …` 会列出剩余
  broken 标签，据此再定位。

产物 hash `58B39EDCD4B05932B0D2EBD4EFE06FB10C09127A19FBEAE07262A9F84BCEBE34`。

## 第二十九轮 · 拖窗断流：卡顿快照从 stderr 改写到调试日志

白线已消除；按住拖动不松手时的雨幕停留/断流仍未在真机闭环（离屏无法复现拖动）。

**诊断改造：**
- 看门狗与每秒遮挡计数原先走 `eprintln`，脱离终端后 stderr 被丢弃，历史上的 stalled
  告警是假象。现统一改走 `crate::blog` 落盘到 `nextdesktop-boxes-debug.log`。
- 新增帧间隔快照：单帧间隔 >250ms 时（400ms 节流）写一条
  `rain stall: gap=… stage=… occ=… parts=… suspended=… rects=[…]`，记录当时遮挡矩形、
  粒子数、挂起状态与所处阶段，用于区分是矩形陈旧、锁卡顿还是误判挂起。
- `NEXDESK_WEATHER_DEBUG_OCC=1` 下的 below_top/inside/occ-debug 同样落盘。

**下一步（需真机复现）：** 启动后按住一个窗口拖一段并保持不松手，复现断流；把日志里
`rain stall` / `[watchdog]` / `[occ-debug]` 行发回，按 stage 与 rects 定位卡点。

产物 hash `38AE1D0D640255A8EDBDBDD03243DCBC3AAB6C76F311C8F7E42C47822A07F414`。

# 2026-11-20 · 第三十轮：遮挡计数摘要去 env 门槛，抓拖动态回种/陈旧矩形

上一轮日志结论：全文件仅开机预热时刻一条 `rain stall`（gap=340ms stage=1），
拖动态下没有帧间隔超标记录，雨线程未卡死；断流更像局部干燥/遮挡回种问题，但遮挡
计数因 env 未开未落盘。

**改动：**
- `rain_native.rs` 遮挡摘要块去掉 `NEXDESK_WEATHER_DEBUG_OCC` 门槛，改为无条件每
  1.5s 落盘一条 `[occ-debug]`：`occ / below_top / inside / parts / tested / flat /
  spent / frames / maxgap / 各段耗时`，并逐条打印 `rect=(l,t,r,b) hwnd=…`。
  - 拖动态若 `inside` 持续 >0 不衰减 → 陈旧/错位矩形把雨误吃；
  - 若计数正常、maxgap 无尖峰 → 帧不卡，问题在被盖住/离开区域的粒子回种分布。
- 未改遮挡判定、回种与 z 序；既有修法（顶部水花、歌词/同进程副窗排除、开机图标重试
  与窗口重建、陈旧矩形剔除、去底部积水滴水）全部保留。

**下一步（需真机复现）：** 双击 `NextDesktop.exe`，按住一个窗口标题栏拖动并保持不松手，
复现断流后把 `%TEMP%\nextdesktop-boxes-debug.log` 里启动时刻之后的
`[occ-debug]` / `rain stall` 行发回。

产物 hash `20505AAF1963EAB8748FA9BAD5BE34C8D0D8AE11A1BF821874C0C29D9E16A391`。

# 2026-11-20 · 第三十一轮：认出漏进遮挡列表的顶部横带 + 常开看门狗

真机日志（16:07–16:09）把现象拆成两类：

- **帧确实卡死过**：16:09:30 gap=377ms、16:09:50 gap=2597ms（2.6s），当时
  `frames=1 tested=900`，雨线程整段没进循环；stall 快照只能读到唤醒后的 stage=1，
  定位不到真正阻塞阶段。
- **雨滴被大面积误吃**：拖动时段 `inside=810~838 / 900`。除豆包
  `0x106DC`、LM Studio `0x3800BC` 两个真实窗，还混进第三个遮挡窗
  `0xD0CE6`，矩形 `(0,0,2560,360)`——整宽顶部 360px 横带；它 16:07:35 出现、
  16:08:01 消失，句柄段与自家 Dock `0xD0CF0` 相邻。该窗已关闭，本轮无法直接读
  身份，现补调试输出下次点名。

**改动（rain_native.rs）：**
- 遮挡调试行追加身份描述：按 hwnd 现读 `pid / exstyle / class / title`
  （新增 `GetClassNameW`、`GetWindowTextW` 外声明与 `describe_occ()`）。
- 看门狗去掉 `NEXDESK_WEATHER_DEBUG_OCC` 门槛，改为常开：每 120ms 采样现场
  stage，挂起 >350ms 时每 500ms 写一条 `[watchdog] stalled stage=… gap=…`，
  用于区分阻塞在 pump / 锁 / 采样 / 刷新 / 呈现哪一段。
- 既有修法与排除规则全部保留。

**下一步（需真机复现）：** 双击 `NextDesktop.exe`，按住窗口标题栏拖动并保持不松手
复现断流/停留；回传日志里启动后的 `[watchdog]`、`rain stall`、`[occ-debug]` 及
每条 `rect=… pid=… cls=… title=…`。重点看横带的 pid/class/标题，以及 2.6s 卡住时
看门狗记录的 stage。

产物 hash `D12556D99020710C881EC0814EB8E11C79C7B0B678A9B542655AF337766EA721`。

# 2026-11-20 · 第三十二轮：识别并排除 Win11 贴靠/开始菜单 XAML 岛宿主

上一轮补的身份描述拿到了漏进遮挡列表的横带身份：

```
pid=13960 (explorer) ex=0x2800A8 cls=XamlExplorerHostIslandWindow title=""
rect=(0,0,2560,360)
```

这是 Win11 Shell 的 XAML 岛宿主，承载开始菜单 / 贴靠布局浮层 / 搜索浮层；拖动
窗口靠近顶部时贴靠浮层弹出，其矩形是宿主外接框（整宽、顶部 360px），比真实浮层
大得多。它不含 NOACTIVATE 位，现有 TRANSPARENT+NOACTIVATE、纯 NOACTIVATE 两条
排除都漏过，于是被当成应用窗，把顶部一整宽 360px 的雨一直挡掉，读起来就是
"一拖窗口雨就断了"。该窗出现的时段 `inside=764~827 / 900`，消失后立刻回落到
`inside≈70~110`。

**改动（windows.rs）：**
- `skip_class()` 增加 `XamlExplorerHostIslandWindow`，与 Progman / WorkerW /
  Shell_TrayWnd / CoreWindow / TabProxyWindow 等外壳宿主一并跳过，不参与雨幕遮挡。
- 本轮未改粒子回种、呈现与 z 序；第三十一轮的常开看门狗与遮挡身份描述保留。

**旁证（未闭环）：** 16:17:55 一条 335ms stall，同期 `drawmax=281ms`，说明那一次
卡顿落在绘制段（stage 9）而非加锁/呈现；看门狗阈值 350ms 未触发。本轮复现未再
出现上一轮的 2.6s 长卡。

产物 hash `505E2DCDC21C1EE5EA7063AF930C781E5B6895CAA5DA37B673B5961408458426`。

# 2026-11-20 · 第三十三轮：顶部水花两侧内收，不再超出窗口边线

第三十二轮的 XAML 岛宿主排除经真机验证，拖动断流已修复。

用户反馈：顶部水花（窗沿水膜 + 雾团）横向铺得太宽，两侧溢出到窗口外的壁纸上。

**改动（rain_native.rs 水花渲染段）：**
- 水膜横向半径由 `(5 + 15t)·pw` 收到 `(4 + 11t)·pw`。
- 渲染时按当前水膜半宽把落点 `cx` 向内夹到 `[lo+pad, hi-pad]`；段宽不足两个
  pad 时取中点，避免左右夹反。雾团与飞溅水滴仍在原段内，不再从窗沿两侧 bleed
  到壁纸。

产物 hash `EB0FAFBF54946BC58B5E1F7F6DA49CDCF4727A12225BF0EDC1B447810CA0317C`。

# 2026-11-20 · 第三十四轮：消除云层横向平铺接缝

真机截图里云层顶部有一道随云漂移的竖向接缝。根因：云纹噪声按固定格子周期
（16 格、每格 118px；细节 28 格、每格 34px）生成，而纹理宽等于缓冲宽，左右两
条边的噪声值对不上；`blend_cloud_layer` 按纹理宽横向回绕，不匹配的两边接在一起
就成了可见竖缝。

**改动（rain_native.rs `build_cloud_tex`）：**
- 水平坐标归一化到纹理宽 `ux = x / tw`；主噪声以 8 个周期铺满宽度（fbm 周期
  8→16→32→64，全部整除宽度），细节层 24 个周期铺满宽度，左右边缘严格相等、
  回绕无缝。
- 删除不再使用的 `lx` 常量。
- 离屏 dump 两帧（960×540）左右边缘云纹连续，未见竖缝。

产物 hash `6446173CF0C2D1DCCBAD7504486FCF992A8CA476317F6361FD6BA2AD9B0CB8CD`。

# 2026-11-20 · 第三十五轮：release 打包 NSIS 安装包 .exe 与 MSI

此前一直跑的是 debug 中间产物（`target/debug/nextdesktop.exe`），未走正式安装目录；
盒子/组件开机恢复等问题部分依赖真实安装路径与注册表项，本轮出正式安装包验证。

**流程：**
- `npm run build` 前端生产构建 → `node scripts/tauri-cli.cjs build`（release，
  fat LTO / codegen-units=1 / strip symbols，profile 见 Cargo.toml）。
- release 编译约 9 分钟，仅既有告警，无错误。
- 产物（`src-tauri/target/release/bundle/`，已复制到项目 `dist/`）：
  - NSIS 安装包：`NextDesktop_0.1.0_x64-setup.exe`（4.37 MB）
    SHA256 `578CD9B6BFFCE8189B0CDE1467781E9E72C4F48E10A634C1FB5D50F605BD0FA0`
  - MSI：`NextDesktop_0.1.0_x64_en-US.msi`（6.47 MB）
    SHA256 `CD85C2B0D1E52AD746167D6D19A7CFEF4C2A873F119894D6BC4081D536C570EF`
- WebView2 安装方式为 downloadBootstrapper（缺运行时由安装器拉取）。
- 安装包含本轮全部修复：XAML 岛宿主排除、顶部水花两侧内收、云层横向无缝、常开看门狗。

# 2026-11-21 · 第三十六轮：非降雨预设关闭窗沿水花

**现象：** 除晴天外，雾/阴/雪/沙尘/风/萤火/极光/霜等不下雨的预设，
沉浸模式下窗口顶部仍出现水火花（水花）。

**根因：** 顶部水花有两个生成入口，都只判 `active`/`immersive`，没按
"是否含水"门禁：
- 沉浸模式沿窗顶边段批量撒水花（occluders 遍历）；
- 粒子撞进窗顶时推一枚水花。
落地水花原本已限定降雨类，但判断条件散落在三处枚举匹配里。

**修复（rain_native.rs）：**
- 新增 `Mood::water()`：仅 Rain / Drizzle / Hail / Thunder 为含水。
- 批量撒水花段包进 `if mood.water() { … } else { 清残留 splashes }`，
  从降雨切到干燥预设时不留下旧火花残影。
- 粒子撞窗沿水花条件补 `mood.water()`。
- 落地水花、地面积水水位两处原有的 `matches!` 集合统一改用 `mood.water()`，
  避免两处枚举漂移。
- 核对 RainPreset 全枚举：`_ => Mood::Rain` 兜底只覆盖 Rain/Shower，均为降雨类；
  壁纸 SPI 层（wallpaper_fx.rs）无窗沿水花概念，无需改动。

**验证：** `cargo check` / `cargo build` dev 通过，仅既有告警；
staged debug 二进制 SHA256 `6597DF5E3332065A351B153EF7385082AA8093143C269B465FAA2FAA6A62A9F1`
（项目根 `NextDesktop.exe`，与 target/debug 一致）。待真机切换各预设复核。

# 2026-11-21 · 第三十七轮：重打 release 安装包（含水花门禁修复）

在第三十六轮非降雨预设水花门禁基础上重新出正式包，release LTO 编译 8m05s，
108 条既有告警、无 error，candle/light 出 MSI、makensis 出 NSIS，共 2 个 bundle。

**产物（`src-tauri/target/release/bundle/`，已覆盖复制到项目 `dist/`，源包与副本哈希一致）：**
- NSIS 安装包：`NextDesktop_0.1.0_x64-setup.exe`（4.37 MB）
  SHA256 `7DF17DC7B272883282AE2324E9A66AE2BE5A7CE984564E7A2699D07DE936E28E`
- MSI：`NextDesktop_0.1.0_x64_en-US.msi`（6.47 MB）
  SHA256 `09595400FF3A411047471508E04BC00FA1943501EF2E56D5A9B6449D7D4D97A9`
- release 裸 exe：`target/release/nextdesktop.exe`（17.3 MB，12:19:25）。

本包含本轮全部修复：XAML 岛宿主排除、顶部水花两侧内收、云层横向无缝、
常开看门狗、非降雨预设关闭窗沿水花。

# 2026-11-21 · 第三十八轮：幽灵遮挡剔雨、水花去同步、菜单首开黑底

**现象：**
1. 壁纸区域的雨被一个"最高的窗口"整块挡住，实际桌面上并没有那个窗口；
2. 多个窗口顶部的水花扩张/消退节奏一致，像齐步走；
3. 会话内第一次右键 Dock 弹出启动台菜单时，底板是一片纯黑，之后再开正常。

**修复一 · 被合成器隐藏的幽灵窗口不再挡雨（windows.rs）：**
- `weather_occluders()` → `usable()` 在可见性/最小化判断之后，新增 DWM
  cloaked 检测：`DwmGetWindowAttribute` + `DWMWA_CLOAKED(14)`，cloaked≠0
  直接 `return None`。
- dwmapi extern 补 `DwmGetWindowAttribute` 声明（dwmapi 已链接，无需新依赖）。
- 实测枚举里那个 explorer 拥有的全屏 `ApplicationFrameWindow`
  (0,0,2560,1408，空标题) 带 CLOAK 标记：合成器隐藏、不可见却报 visible
  且全屏，被旧逻辑当成遮挡窗口，全屏矩形把壁纸区的雨滴全部 spent 掉。
  剔除后 occ_probe 列表里它消失；真实最大化的 Firefox（非 cloaked）按设计保留。

**修复二 · 多窗口水花去同步（rain_native.rs）：**
- `Splash` 结构新增 `life: f32`，三处出生点（沉浸批量撒窗顶、粒子撞窗沿、
  落地水花）各自写随机寿命：窗顶/撞沿 0.46–0.72s，落地 0.34–0.52s；
  保留条件与绘制归一化由写死的 `0.62s` 改用 `s.life`，不再同帧出生的水花
  一起扩张、一起消退。
- 新增 `occ_jitter(hwnd)`：按窗口句柄哈希出稳定的 0.72–1.28 生成密度系数，
  批量撒水花概率乘上它，不同窗口的水花密度/相位错开，不再同一节奏填边段。

**修复三 · 菜单首开黑底竞态（mod.rs）：**
- 排查：wry 在控制器创建时已把默认底色设为透明（transparent 分支
  `SetDefaultBackgroundColor(0,0,0,0)`），前端菜单行/底板/壳层均为透明或
  半透明，`--mat-alpha` 有默认值；黑底来自首帧合成前宿主/控制器表面的竞态——
  此前几次透明断言都在控制器/首帧尚未就绪时执行。
- `open_menu_on_main` 在 show、reveal 之后，另起后台线程睡 120ms 再切回主线程，
  若 flyout 仍可见则重断言 `make_webview_transparent` + `repair_transparent_surface`，
  让控制器就绪后表面重绘为透明，避免首帧留下黑板。仅作用于菜单打开路径。

**验证：** `cargo check` / release 编译通过，仅既有告警；occ_probe 复核幽灵矩形
已剔除。release LTO 出 NSIS + MSI 两个 bundle，已覆盖复制到 `dist/`，源包与副本
哈希一致。首开黑底与水花节奏需真机右键菜单、多窗落雨复核。

**产物（`dist/`，与 `target/release/bundle/` 哈希一致）：**
- NSIS：`NextDesktop_0.1.0_x64-setup.exe`（4.4 MB）
  SHA256 `497BA8F85EA5C49F257495CD80D4C553548922F9CABD77FC4363439683CB10BA`
- MSI：`NextDesktop_0.1.0_x64_en-US.msi`（6.5 MB）
  SHA256 `1DAFE13F3D19554ADF2997E98686033993169206C577EF071D1BF405AC7C762F`
- release 裸 exe：`target/release/nextdesktop.exe`（16.5 MB）
  SHA256 `1B601D16B6484E998703D8E6D694645F49775AD6C059F32C611822E901B1C3B3`
