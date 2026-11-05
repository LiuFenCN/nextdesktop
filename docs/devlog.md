# NexDesk 开发日志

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
  Explorer 一律 `err 5`；NexDesk 自己是 High，所以**探针必须提权跑**，否则症状是"每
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
desktop_shell: dblclick at (388,484) hidden=false hit=None    probe=not-asked -> landed on a box | raw=0x6304b8:'Chrome_RenderWidgetHostHWND' target=0x3510ea:'Tauri Window' "NexDesk Wallpaper"
desktop_shell: dblclick at (300,684) hidden=false hit=None    probe=not-asked -> belongs to another window | raw=0x7a08c6:'DirectUIHWND' target=0x4e075e:'CabinetWClass' "zzzNexDeskHitProof - 文件资源管理器"
desktop_shell: dblclick at (268,972) hidden=true  hit=None    probe=not-asked -> belongs to another window | raw=0x1cd0f8e:'WindowsForms10.Static.app…' target=0x6409c0:'WindowsForms10.Window.8.app…' "NexDeskHitProofHolder"
```

`raw=` 是 `WindowFromPoint` 的原始回答（用来看它又被自家哪层骗了），`target=` 是走完
Z 序之后的真实归属，四种结论里只有 `blank wallpaper` 会动图标。倒数第二行正是**用户报的
那个泄漏**：`raw` 指着文件夹窗口的 `DirectUIHWND`（它和桌面图标列表同名同类），但 `target`
爬到顶层 owner 认出 `CabinetWClass` → 拒绝。最后一行是同一个判定的另一种形态——`target`
是测试脚本自己造的 WinForms 窗口，说明"别人家的窗口"这条路不依赖资源管理器。第三行则相反：
`target` 一路爬到自家壁纸窗口 `NexDesk Wallpaper`，但因为该点落在盒子矩形里，被
`point_in_box` 判成盒子；这一条是**对的**，只是我的验证脚本原先不知道盒子在哪，把它当成了
"空白桌面"（见下面第 10 轮的坑）。

`hit=` 是图标探针给的答案：`Some(-1)` = 这里确实没图标，`Some(n)` = 压着第 n 号图标，
`None` = 探针没跑或跑不通。`probe=` 把"没跑"和"跑不通"分开：图标已经隐藏时**不需要**问
Explorer（`not-asked`），图标开着却没答上来才给失败原因（`failed:SendMessageTimeout` 这
样，取自 `probe_where_name`）——以前这里打的是 `probe=?`，读日志的人分不清"这次没问"和
"问了但废了"。

**验证矩阵**（第 10/11/12 轮全在同一个 build 上：`NexDesk.exe` SHA256 前缀
`4C09C86AA87C`，2560×1440、`GetDoubleClickTime()=500`、图标列铺到 679 项，每一次点击
的 `SetCursorPos` 实测 `drift=0`）：

| 想要的行为 | 真跑出来的点 | App 自己那行日志 |
| --- | --- | --- |
| 空白处双击 → 显示 | `(292,876)`、`(252,876)` | `hidden=true … -> blank wallpaper` + `toggled -> shown` |
| 空白处双击 → 隐藏 | `(252,1068)`、`(364,972)` | `hit=Some(-1) probe=ok -> blank wallpaper` + `toggled -> hidden` |
| 落在图标上 → 不动 | `(348,788)`，`find:` 确认过是自家 `zzzNexDeskHitProof` 的 item 663 | `hit=Some(663) probe=ok -> landed on an icon` |
| 落在别人窗口里 → 不动 | `(268,972)` 被自家 WinForms 测试窗盖住 | `target=…'WindowsForms10.Window.8…' "NexDeskHitProofHolder" -> belongs to another window` |
| 落在整理盒子上 → 不动 | `(388,484)`、`(348,404)`（盒子矩形 `118,184→923,547`） | `-> landed on a box` |
| 同一个像素挪开窗口后 → 又能动 | `(268,972)` 窗口关掉再点 | `-> blank wallpaper` + `toggled -> shown` |

最后一行是**反向对照**：拒绝只有在"把窗口挪开、同一点立刻就能切换"时才算证明了归属判
定，否则可能只是那个点本来就不行。另外资源管理器文件夹窗口的文件区、任务栏
`Shell_TrayWnd` 在更早几轮同样全部拒绝，闲置 60 秒以后再双击仍然有日志——钩子没被解绑。

**验证脚本自己踩的坑**（这轮返工四次全是它）：
- 天气层建的时候传的是类名 `"STATIC"`，`GetClassNameW` 报回来的是 **`Static`**；按
  `STATIC` 找永远找不到，害得我判定"雨没开"。按标题 `NexDeskWeather` 找才对。
- 图标隐藏时 `LVM_GETSELECTEDCOUNT` 拿到的是**隐藏前遗留的选中项**（非 0），探针里
  凡写"必须等于 0 才算空白点"就会拒绝屏幕上每一个点，看起来像"找不到空白桌面"。
- 从脚本里拉 NexDesk 会挂：manifest 是 `highestAvailable`，未提权的调用方要等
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
  的**——`nexdesk-boxes.json` 里"桌面"盒子占 `118,184 → 923,547`，而 679 个图标的列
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
- dock 的 tip 是 GDI 画的，UIA 只暴露窗口标题 `NexDesk Dock Label`，读不到文案。键的身份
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

这些图标的几何没法靠"读代码"确认,而启动 NexDesk 会隐藏系统任务栏、重挂壁纸,不该拿用户的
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
分支里,`FindWindowW("NexDesk")` 找不到可见窗口时会 `signal_open_settings()` 让已在跑的实例去
**创建**设置窗——本意是"让双击别像没反应",实际变成"双击启动就冒出一个我没要的设置框"。更坑的是
拿新构建覆盖旧实例时:新进程被判成第二实例直接 `return` 退出,还顺手弹了旧实例的设置窗,看着像
新构建跑起来了,其实新构建根本没启动。改成第二实例只在有可见窗口时把它唤到前台,否则安静退出;
随之失效的 `signal_open_settings` / `start_open_settings_listener` 一并删掉。要测新构建,先从托盘
退出旧实例——这是后台桌面工具的常态,不该靠弹设置窗来提示"已经在跑了"。

## 2026-10-12 · 退出后桌面恢复不回:三个叠在一起的坑

现象是退出 NexDesk 后壁纸没换回去。真正的原因不是一个,是三个叠在一起,任修一个都还会坏:

1. **异步 SPI 撞上进程退出**。`set_system_wallpaper` 把 `SystemParametersInfoW` 丢给一个后台
   SPI 线程(容量 4 的 sync_channel,`try_send` 还不看结果)。壁纸切换路径要它异步是为了不卡首帧,
   但还原只在 `RunEvent::Exit` 跑一次,那里 closure 一返回进程就几乎立刻死了——最后一次换壁纸
   根本没发出去就被杀掉。所以还原专用 `set_system_wallpaper_blocking`,同步等 SPI 落定。
2. **`original_wallpaper` 从来没抓到过**。读真实的 `nexdesk-config.json` 发现这个字段是空的。
   抓原壁纸发生在 `ensure_default_wallpaper` 里,只在为空时抓一次;要是那一次没抓到(时序、或
   注册表当时就是空),之后永远没有原图可还原。没有原图时,现在回落到 `windows_default_wallpaper()`
   (按 `%SystemRoot%\Web\Wallpaper\…\img0.jpg` 探测),而不是干脆不恢复。
3. **自我污染**。注册表里当时存的是一张 NexDesk 自家目录的图,于是"抓原壁纸"把自家壁纸当成了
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

上一条把回填搬进 Rust 之后，真机跑出来的结果是：`nexdesk-thumbs` 一个文件都没多（还是
129 个，最新 `03:03:15`），`nexdesk-config.json` 的 mtime 却在往前走（`22:23:38.135` →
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
  NexDesk 陪着死。视频分支早就 clamp 了，图片分支漏了。
- 失败原因日志按源去重（进程内 `OnceLock<HashSet>`）。回填会反复醒来，一个永不生成的
  源如果不带去重，就是把调试日志往 1MB 上限上喂。

没验证到的部分，说清楚：真机结果在下一条之前先记在这里 —— 新 exe 起来后
`nexdesk-thumbs` 从 129 涨到 141，正好是那 12 个"扩展名撒谎"的源；日志里一条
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
[06:42:51.876] startup: NexDesk 0.1.0 (debug) root=…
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
- 顺手补掉一个倒退：单实例逻辑靠 `FindWindowW("NexDesk")` 把第二次双击变成"抬起
  设置窗"。现在开机根本没这个窗口，第二实例就成了"什么都没发生"，而那不叫防重复
  启动，那叫像崩了。改成命名自动重置事件 `NexDeskOpenSettings`：老实例一个线程挂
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

`NexDeskOpenSettings` 的握手在真机上验过：测试时误启了第二个实例，老实例立刻把设置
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
`All checks passed`。上面两段时间戳来自已暂存并正在运行的 `NexDesk.exe`，本轮四个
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
不该静音天气层"），`scripts/check.cmd` 全绿 0 警告，`NexDesk.exe --selftest` 重新跑过并打印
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
未知名字报错全钉住）；`scripts/build.cmd` 重新编过并暂存 `NexDesk.exe`。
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

验证：`scripts/build.cmd` 从 `[2/3] rust` 走到 `OK: …\NexDesk.exe`（1m49s，仓库根已重新暂存）。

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
`scan_dir_reaches_into_subfolders_and_groups_by_album` 用 `target/nexdesk-scan-test` 下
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
多行、上一版 grep 没抓到），`nexdesk://display` 也确实由 display_watch 发出 —— 除 panel 之外没有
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
   `%TEMP%\nexdesk-boxes-debug.log` 提供，不需要占用桌面。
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
`theme_overridden`、`keep_awake`、`nexdesk://weather-refresh`、`organize_execute`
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
   的 `nexdesk://boxes-refresh` 事件；700ms 去抖（拷 200 张照片只刷一次），2 秒重建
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
6. **README** 补「诊断」（`--selftest`、`%TEMP%\nexdesk-selftest.log` /
   `nexdesk-boxes-debug.log`）与「系统行为」（多屏+DPI/分辨率变更响应、自动暂停、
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

1. **单实例**:CreateMutexW("NexDeskSingleInstance") —— 第二实例启动时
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
   "NexDesk Wallpaper" + WS_EX_TOOLWINDOW(从 Alt+Tab/任务视图消失)
2. **所有窗口正式命名**:ensure_window 按 label 设 title(Dock/Panel/FX…),
   dock builder 同步 .title("NexDesk Dock")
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

### 已移植(NexDesk dock)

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
  安装 TranslucentTB + NexDesk 选「默认」共存,互不冲突。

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
（含折叠胶囊）暴露到 `window.__nexdeskBoxRects`，壁纸窗口轮询时以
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
| 数据 | `desktop_boxes.rs` | BoxesFile{layerEnabled,boxes} → `%APPDATA%\com.nexdesk.app\nexdesk-boxes.json`,兼容 UTF-8 BOM;旧仓库路径一次性迁移 |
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
- 调试日志 `%TEMP%\nexdesk-boxes-debug.log`(`blog()`)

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
| 构建 | `scripts/build-nexdesk.cmd`（`target2`，关 incremental/debug） |

### 运行

```powershell
.\src-tauri\target2\debug\nexdesk.exe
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
cargo build   # 或运行 target2\debug\nexdesk.exe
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
.\src-tauri\target\debug\nexdesk.exe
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
