# 程序壁纸 Shader 反推记录

> 目标：搞清 fan 站 `studio.warfarin.wiki` 查看器到底用什么 shader 渲染抓取下来的 Endfield 角色 GLB，
> 作为本地 NextDesktop 程序壁纸对齐参考观感的依据。本文档是离线反推结论，源码片段已存于 `./glsl/`。

## 1. 总体结论

查看器**不是** three.js 标准 PBR 开箱即用，也**不是**裸 `ShaderMaterial`：它在 GLTFLoader 生成的标准材质上，按材质族（skin / hair / cloth / eye）用 `onBeforeCompile` 给 shader 打补丁，注入自定义 NPR 光照函数、私有通道采样和替换标准 chunk。

- 框架：SvelteKit 前端；three.js + GLTFLoader 打包在 `DSmKIQGp.js`；自研材质/着色逻辑在 `CpRXILXf.js`。chunk 内 `ShaderMaterial` 出现 0 次、`onBeforeCompile` 5 处、`fragmentShader` 替换 16 处——可据此确认是补丁路线。
- 每个材质从 GLB 的 `extras` 读取 `shader / floats / colors / textures / srgb / keywords`，
  据此选 shader 族、拼 defines、绑 uniform、绑私有贴图通道。
- GLSL 源码被 **AES-128-GCM + deflate** 加密内嵌在 chunk 里，运行时解密解压成一个 71 段的字符串数组 `A`。
  已在本地离线复现解密，71 段 GLSL 全部导出到 `./glsl/`，索引见 `./glsl-index.json`。

## 2. 解密方式（可复现）

chunk 内：`const Ts = atob("<base64>")`；

- 字节流 `We = Ts.charCodeAt(n)`；
- `key = We[0:16]`，`iv = We[16:28]`，密文 = `We[28:]`；
- AES-128-GCM 解密（GCM tag 在末 16 字节）→ `inflate` 解压 → `JSON.parse` 得到 `A[]`。

本地离线脚本在 `.tmp-shot/shader-probe/`（中间产物，不打进安装包）。

## 3. 材质族（extras.shader 混淆值 → 角色）

| extras.shader | 族 | 说明 |
|---|---|---|
| `Qebg` | skin | 皮肤（脸/身体），含 SDF 面阴影、次表面染色、emotion atlas、LUT 染色 |
| `Qktu` | hair | 头发，含各向异性高光、发丝线、高细节法线 HN |
| `Qpgh` | cloth | 服装/护甲 |
| `Qxkp` | eye | 眼睛/眉毛，含 matcap、虹膜 |
| `Q8fb` | shadow overlay | 头发投影/眼白阴影/眼影等半透明色罩，按 `extras.colors.Qq2o` 着色 |

## 4. 私有贴图通道（extras.textures 混淆键 → 后缀 / 角色）

以 Chen 模型实测为准，贴图键名是查看器内部混淆键，后缀名是原始资源名：

| 混淆键 | 资源后缀 | 通道角色 | 标准 three 槽位可否直接用 |
|---|---|---|---|
| `Qzd7` | `_N` | 切线法线（打包 rg，z 反推） | ❌ 内置 normalMap 直接用 `.z`，需注入 chunk 反推 |
| `Qkij` | `_HN` | 高细节法线（头发） | ❌ 同上 |
| `Qy3l` | `_P` | 打包金属/粗糙/AO 私有包 | ❌ 非 glTF 标准 MR 打包 |
| `Qwcx` | `_RS` | 光滑/粗糙 | ❌ 私有打包 |
| `Q4v8` | `_ST` | 高光/透射相关 | ❌ 私有 |
| `Qlc8` | `_RD` | 细节/粗糙细节通道 | ❌ 私有 |
| `Qtvf` | `_LUT_D` / `_lut_D` | 卡通色阶 ramp 查找表 | ❌ 需片元内采样 ramp |
| `Q58x` | `_E` | 自发光 | 可作 emissiveMap（标准槽位可用） |
| `Qmtx` | `_SDF` | 面部 SDF 阴影 | ❌ 自定义片元 |
| `Q3kk` | `_cm_M` | 颜色遮罩 | ❌ |
| `Q0g0` | `_hl_M` | 高光遮罩 | ❌ |
| `Q12r` | `_emotion_atlas_D` | 表情图集 | ❌ 自定义层叠 |
| `Qaai` | `_matcap_D` | 视角 matcap | ❌ |
| `Q4nk` | `_hairline_M` | 发际线遮罩 | ❌ |
| `Q58x`(cloth) | `_E` | 自发光 | 标准 emissiveMap 可用 |

> 反照率/baseColor 走标准 glTF `pbrMetallicRoughness.baseColorTexture`，本地现有代码已绑定。

## 5. 查看器着色包含的能力（对照 `./glsl/`）

- IBL：cube-UV 环境贴图，漫反射辐照度 + GGX 镜面（`shader-27`）。
- PCF 级联/级联阴影贴图（`shader-15`）。
- 法线：rg 打包 + z 反推（`shader-30`），头发高细节法线 HN。
- 自发光多通道（`shader-31`：R 基色 / G / B / A 四路叠加）。
- 头发各向异性高光（`shader-51`）。
- 卡通色阶 LUT 采样（`shader-42`）。
- 面部 SDF 软阴影 + 皮肤次表面染色（`shader-14`、`shader-41`、`shader-48`）。
- 外描边反向外壳（`shader-61`）、卡牌遮罩 alpha（`shader-22/23`）。
- 饱和度提升（`shader-33/34`）、发光/贴花/粒子/地面网格（`shader-62/70` 等）。
- 主顶点 = `A[25]`，主片元 = `A[26] + A[32] + A[27]`。

## 6. 为什么本地标准 PBR 还原不出参考观感

本地当前是 three.js 标准 `MeshStandardMaterial` + 通用 IBL，只能消费：反照率 + 环境光 + 主/补光。
而参考观感里的皮肤明暗、眼妆/腮红、头发高光、织物质感、色阶分层、面阴影，
都依赖上表私有通道 + 查看器自定义 shader 片元。标准 three 槽位拿不到这些通道，
打包 N/P/ST/RS/RD 的字节排布也与标准 glTF 不一致，硬塞标准槽位会更难看。

## 7. 落地路线（分阶段，避免一次性大改把渲染搞崩）

### 阶段 A：extras 解析 + 标准槽位安全通道（当前可做，低风险）
- 解析每材质 `extras`，记录族、floats、colors、textures。
- 标准可直接用的 `_E`（emissiveMap）绑到对应槽位。
- 反照率维持现有按材质名/索引绑定。

### 阶段 B：标准材质 `onBeforeCompile` 补丁（对齐观感的核心）
- 载体：保留 GLTFLoader 的 `MeshStandardMaterial`（保住蒙皮、three 内置属性/uniform 管线），在 `onBeforeCompile` 里：
  1. `Object.assign(o.uniforms, i)` 注入光照与私有通道 uniform；
  2. `.replace("#include <common>", ...)` 注入解密 GLSL 的 NPR 函数（`A[26]/[32]/[27]`）；
  3. 逐族替换 `map_fragment / normal_fragment_maps / emissivemap_fragment / alphamap_fragment / colorspace_fragment` 等标准 chunk（`A[21]…[31]`）。
- 复刻顺序：先 cloth / skin / hair 三族基础 pass，接入解密 GLSL：
  - 法线 chunk（rg + z 反推）、LUT 色阶、皮肤 SDF 阴影、头发各向异性高光；
  - 接入 NPR 光照阵列（wrap / ramped / specular / rim / fog）与主光/边缘光 uniform。
- eye / 描边外壳 / matcap / emotion atlas / 贴花粒子后置。
- ⚠️ 不要用裸 `ShaderMaterial` 承载角色：会跳过骨骼蒙皮，模型变形错误；`viewer-shader.ts` 里拼出的完整片元仅作 GLSL 参考，不是可直接 `new ShaderMaterial` 的成品。

### 阶段 C：自定义 ShaderMaterial 族（完全复刻）
- 按查看器结构自建 skin/hair/cloth/eye 材质，复用 `./glsl/` 片段，
  补齐描边、matcap、emotion atlas、贴花/粒子。

## 8. 本地落地进度

### 已完成（阶段 A，`packages/app-ui/src/program-wallpaper.tsx`）
- 解析每材质 `extras`，按族（skin/hair/cloth/eye/overlay）打日志，列出私有通道角色。
- `Q8fb` overlay 色罩：无贴图，可见色 `colors.Qq2o`，透明度 `colors.Qo3u.a`；之前兜底到身体贴图已修正。
- `_E`（`Q58x`）自发光贴图绑到 `emissiveMap`。
- 反照率沿用标准 glTF baseColorTexture，按材质名优先绑定；去掉会因遍历顺序漂移的索引兜底（实测 overlay 被错绑成身体 D）。
- overlay 色罩强制清掉继承的反照率贴图，只保留 `Qq2o` 染色与 `Qo3u.a` 透明度。
- 光照对齐查看器默认：hemi 0.725、主光白约 1.0、冷补光 0.45、软轮廓光 0.35；RoomEnvironment 中性 IBL。
- 已重编嵌入调试 exe（build25，8:34），真机日志确认 11 材质族识别、overlay 染色、703 clips、贴图绑定正常。

### 阶段 B 第一切片（`program-wallpaper.tsx`，已随 build27 嵌入）
- 按族给保守 PBR 默认：skin roughness 0.58 / env 0.7，hair 0.45 / 1.0，cloth 0.85 / 0.05 金属 / 0.5，eye 0.18 / 1.2；私有 P/RS/ST 打包通道尚未接入，先避免 stock 默认全哑光。
- 光照对比：主光顶前向 1.15，冷补光降到 0.3，后侧轮廓光 0.45，避免把形体洗平；查看器真实环境由 NPR rig 喂入，当前是 stand-in。
- 待机段选择补日志：落地 `idle clip=<name> loop=<bool>`，便于核对姿态是否切到放松待机。
- **已落地法线切片（build32）**：布料 N=Qzd7(img6)、头发 HN=Qkij(img26) 绑定到 `MeshStandardMaterial.normalMap`。复刻 chunk30：切线法线只存于 rg，z 由 `sqrt(1-r²-g²)` 反推；解码后在 canvas 重建蓝色通道再喂给 three（three normalMap 需要完整 RGB）。运行日志实测 cloth/hair 两张 2048² 法线均绑定、无解码报错。
- 待接：P/RS/ST/RD 打包粗糙度/金属度、LUT 色阶（chunk 42）、面部 SDF（chunk 14）、头发各向异性高光（chunk 51）、matcap（Qaai）、emotion atlas（Q12r）。注意：查看器布料/皮肤 NPR 高光走自定义片元（chunk 12/13/45/55），**不使用标准 roughnessMap/metalnessMap**，直接把打包图塞标准槽位会错配。

### 查看器 uniform / 光照装配（从 `CpRXILXf.js` 解出，2026-12-12）
**基色/漫反射**（`Vi(source)` + `al`）：`Qsqi`=map(D)，`Qebj`=`n.color.clone()`（baseColorFactor，Chen 全白），`Qbg4`=opacity，`Q9dl`=overlay 染色 `Qq2o`。族颜色 **不乘进漫反射**，基色由 D/RD 贴图自带。

**私有通道 → uniform**（`ya`/`wa`/`ga`/`va`/`pa`/`ma`/`fa`）：
- `Q6s8`=RD(`Qlc8`) 1D 着色渐变（`.a`=AO/遮挡，`.rgb`=色阶）；`Qof2`=RS(`Qwcx`)；`Q514`=P(`Qy3l`)；`Qgmp`=SDF(`Qmtx`)；`Qqm5`=cm_M(`Q3kk`)；`Qli6`=hl_M(`Q0g0`)；`Qqej`=LUT(`Qtvf`)，`Qfcs`=图集高度；`Q12r`=emotion 图集。
- 族专用着色：`Qx3x`=skin 次表面色 `Qdng`；`Q7ek`=hair 各向异性/发色 `Qnsb`；`Q3dd`=eye 色 `Qt8d`。

**主片元光照模型**（`Qwz9`，chunk60）：N 法线、`Quh1` 光向、V 视线；`Quhs`=RD 渐变按 `dot(N,光)` 采样；皮肤 `Q441`=亮度×`Qnvg`(cm_M)；`Qb4g`=漫反射×mix(白,`Qx3x`,皮肤SS)；`Qb4t`=mix(亮度,漫反射,`Qsk9`) 的 toon 明暗；再叠环境/镜面与 `Qpbv` 饱和提升。门控：`Qkjp`=skin、`Q8g4`=hair、`Qw55`=cloth、`Qih1`=eye；`Qsfa`=LUT 生效；`Qq9p`=cloth 备用渐变；`Q3wj`=描边受光。

**为什么标准 PBR 对齐不上**：标准材质自己算 BRDF/IBL/环境反射，缺查看器的 RD 渐变明暗、皮肤次表面、头发各向异性、matcap 与 emotion；在标准链上调灯光/曝光只能改亮度，补不回这些片元。阶段 B 主线是把这套自定义片元按族组装进 ShaderMaterial（`viewer-shader.ts` 已有骨架），逐通道补 uniform 与门控。

**族 NPR 片元分段装配（chunk 序号 → 作用）**：
- 顶点：37/25/8/16（`#include <common>` + `skinning_pars_vertex`，varying `vUv/Qpyr/Q67v`，切线 `Qrog`）。
- 片元：45（uniform/varying 声明）→ 48（`Qco9` 颜色分级/饱和度）→ 51（`Qx14` SDF 发际线/发丝）→ 55（`Qr0s` 头发各向异性）→ 60（`Qwz9` NPR 主光照：RD 渐变、皮肤 SS、toon 明暗、环境/镜面）；辅助 41（`Qv1s` 皮肤权重）、42（`Q11p` LUT）、44（`Q81c` 亮度）、36（`Qxt8` 去饱和 / `Q7b0` 基色采样）、57（入口漫反射）。
- 门控 define（来自 `la()`）：`Qkjp`=skin、`Q8g4`=hair、`Qw55`=cloth、`Qih1`=eye；`Qsfa`=LUT 生效；`Qq9p`=cloth 备用渐变；`Qacq`=cm_M 皮肤；`Qs9l`=hl_M；`Qmcu`/`Q39o`/`Q1o2`=法线切线通道；`Qpbv`=饱和提升；`Q3wj`=描边受光。
- 待接私有贴图对应：RD=Qlc8→`Q6s8`，RS=Qwcx→`Qof2`，P=Qy3l→`Q514`，SDF=Qmtx→`Qgmp`，cm_M=Q3kk→`Qqm5`，hl_M=Q0g0→`Qli6`，LUT=Qtvf→`Qqej/Qfcs`，emotion=Q12r，hairline_M=Q20/Q25，matcap=Q29→`Qga0`。

### 查看器材质架构（已从 CpRXILXf.js 核实，纠正早先“onBeforeCompile 补丁”判断）
- 主材质不是 MeshStandardMaterial 打补丁，而是**按族直接编译 ShaderMaterial**：`surfaceMaterial()` 内 `new st({uniforms:ca(...), defines:o, vertexShader:Jr, fragmentShader:$r})`。
  - 顶点 `Jr=A[37]`；片元 `$r=A[45]` 起，拼 `Bi/_r/Pi/Ci/Gs/Di/qi/Li` 等约 20 段 GLSL，并把 rig 标量直接写死进字符串（`Lt.ambient`、`Zr`、`Ae.floor/ceiling/panel/panelCos`、`xn`、`Lt.sdfBias`）。
  - `onBeforeCompile` 仅用于 overlay 透明贴图通道（`Vn`）和另一处 define 补丁，不负责主 PBR。
- uniform 组装器 `ca(n,t,e,s)` 合并：rig 自带 uniform/cut + `Vi/da/pa/ma/Qa/ya/wa/ga/va/fa/ua` 等十余助手函数，按 extras 通道键（纹理/浮点/颜色）取值；hair 族额外 `Ni()` 各向异性 uniform。
- `la(n,t)` 按 floats/tex 开关生成 `defines`（Q40d 漫反射斜坡、Q8vz/Qwcx、Qqvq/Qy3l、face、Q3kk/Q0g0 面部遮罩等）。
- 族判定：`gr()` 把 shader 混淆值映射 skin/hair/cloth/eye；`wr()` 出特性 diffRamp/iris/fur/glowDefines。
- **移植含义**：本地要真正对齐观感，需要为每个族复刻这套 ShaderMaterial（含蒙皮顶点 shader，避免裸 ShaderMaterial 跳骨骼）+ 一套 rig 标量/defines 装配；标准材质槽位只能做近似兜底。这是阶段 B 的主体工程。
- **嵌入式 WebView2 调试不可用（已复现确认）**：`NEXDESK_DEBUG_WEBVIEW=1` 会把 `--remote-debugging-port=9222` 写进 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`（日志可见 args），但嵌入式 WebView2 未在 9222 开端口（9210 为 QQ 自带服务，勿混淆）；CDP 仍拒连。

### 独立调试预览链路（已打通，`.tmp-shot/preview/`）
脱离嵌入层与桌面遮挡，用普通 Edge + CDP 抓帧做 shader 目视迭代：
- `server.mjs`：零依赖静态服务，根目录 nextdesktop；`/preview/` 映射到 `.tmp-shot/preview/`，`/programs/`、`/node_modules/` 直出。`node .tmp-shot/preview/server.mjs 5199`。
- `index.html`：three 0.187 + GLTFLoader/OrbitControls/RoomEnvironment，复刻组件相机/灯光/族 PBR；加载 Chen GLB，按优先级取外部 `girl_idle_loop`/`relax_loop`/`ui_relax_loop` 段并播放。
- `cdp-shot.mjs`：连 `--remote-debugging-port=9333` 的 Edge，等 `window.__model` 就绪后 `Page.captureScreenshot` 存 PNG，并抓取 `Runtime.exceptionThrown`/控制台 error。`node .tmp-shot/preview/cdp-shot.mjs 9333 out.png 8000`。
- 启动：Edge `--remote-debugging-port=9333 --user-data-dir=%TEMP%\edge-preview http://127.0.0.1:5199/preview/index.html`。
- 实测：正面 idle 站姿全身、贴图在位、抓帧稳定；当前仍是标准 PBR 兜底基线，NPR 移植在此链路内迭代验收。
- 预览页已复刻组件的 extras 绑定：buildTextureMap（材质名→图片/extras）、overlay 清反照率 + Qq2o 染色 + Qo3u.a 透明度、私有 N/HN 法线 z 重建、`_E` 自发光、族 PBR。GLTFLoader 内部对外部纹理 URI 的 `Couldn't load texture Promise` 警告是噪声，不影响手动绑定。
- 迭代闭环：改 `index.html` → 重启/刷新 Edge → `cdp-shot.mjs` 抓帧对比；观感达标后回灌 `program-wallpaper.tsx` 并重编嵌入应用。

### LUT 色阶（chunk42）——已接通并随构建部署
- 图集实测尺寸：skin/cloth LUT 均 **1024×32**（VP8L），标准 `n×n×n` 条带布局，`n = image.height = 32`，宽 = `n²`；matcap(img29) 256×256。
- 移植口径（`Q11p`）：输入线性色 → `Q24d` 编码 sRGB → 按 `b` 分槽、`g` 取行、`r` 取列，双槽线性插值 → `Qf6v` 解码回线性；图集采样用 raw texel（NoColorSpace）。
- **噪点根因**：图集默认开 mipmap + 线性滤波，跨 32³ 格边界混叠出黄色点状色块/紫边（`cdp-shot7.png`）。修复：LUT 纹理 `minFilter/magFilter=NearestFilter`、`generateMipmaps=false`，噪点消失（`cdp-shot10.png`）。浏览器 canvas 采样（`diag-lut.mjs`）确认网格朝向与 `v` 公式正确。
- 门控：仅 `extras.floats.Qmg6===1` 且有 `Qtvf` 的材质挂 LUT（hair Qktu 无 Qtvf）。Chen 实测 body_01 / face_01 / cloth_01 / brow_01 的 Qmg6=1；iris/cloth_02/hair_01/hairt_01 为 0。
- 落地位置：`program-wallpaper.tsx` 的 `resolveLUT` + 遍历内 `onBeforeCompile`（`#include <common>` 注入 `lutGrade`，`#include <map_fragment>` 后作用于 `diffuseColor.rgb`）；预览页 `index.html` 同构。
- 实测日志：`body_01 lut=img13 n=32`、`cloth_01 lut=img4 n=32`、`face_01/brow_01 lut=img13 n=32`，与法线/待机段一并就位。

### 面板与黑屏修复（`WallpaperPage.tsx` / `lib.rs`，已随 build29 嵌入）
- 壁纸序列面板加「全部 / 图片 / 视频 / 程序 3D」筛选，程序项带 3D 角标；之前 60 一页、程序项排在末页又无分类，用户无法切到 chen.glb。
- **修 SPI 黑屏**：退出/脏退出修复路径 `restore_system_state` 原先把当前序列项的路径直接推给系统壁纸，程序项是 `.glb`，Windows 无法解码 → 桌面回退纯黑。现只对 `image/system_image` 推 SPI；非图片项回退 `original_wallpaper`（系统默认壁纸）。
- 站姿优先级（`pickIdleClip`）：纯 `girl_idle_loop` > `relax_loop` > `ui_relax_loop` > `uiteam_idle_01..04` > `state_idle_loop`；`turn/avoid/bump/jump/react/knock/spreadhands/talk/nod/shake/wipe/sp_0` 等动作段排除。本地实测落地 `A_actor_girl_idle_loop loop=true`（参考图为从容站姿，不再用 dialog 外展手臂段）。
- 遗留：旧提权实例退出后残留 3 个卡住的守护/子进程（PID 30932/2168/42928），普通与提权辅助都未能结束；它们只占互斥锁、不挡新实例，待查守护等待句柄为何不唤醒。

### 已解码、阶段 B 待接的颜色/标量（Chen 实测）
- overlay（`Q8fb`）：`Qq2o` 为色罩底色，`Qo3u.a` 为透明度。
- skin：`Qdng` 肤色（face/body 共用）；`Qmd5/Qeez/Qwv3/Q1tw` 为眼影/腮红/唇彩类遮罩色；`Qea8` 通常为 alpha。
- hair：`Qnsb` 头发基色；`Qwtn/Q6zv/Qp1t` 为高光/发丝相关标量。
- cloth：`Qmx7/Qmd5/Qeez` 等为面料染色；`Q46z` 一类标量待对表。
- 注意：查看器 `al` 主漫反射基色取 `n.color`（即 glTF baseColorFactor），上述 extras 颜色多服务于自定义片元的遮罩/高光，不能直接乘到漫反射，否则会偏色。

### 阻塞项
- 主 ShaderMaterial 需复刻查看器 NPR 光照阵列（wrap/ramped/specular/rim/fog）。基础 uniform `no` 默认全置零（主光色 `Qcd9=0`、环境 `Qx00=0`、环境贴图 `Qewf=0`、轮廓 `Qlfo=0`），真实值由光照阵列 rig 覆盖；直接用默认值会渲染成全黑。
- 光照阵列把 16 槽灯光（wrap/ramped/specular/rim/fog）写入主片元的主光 `Qj5w/Qcd9`、次光 `Quxb/Q3fh/Qlfx/Q8qs/Q1zj/Qeh9`、环境 cone `Qw2t/Q0kx/Qzzs/Qx00`、环境贴图 `Qcf0/Qewf/Qb75`、轮廓 `Qb6l/Qlfo`。
- **主 BRDF = chunk40 `Qd77`（已核实）**：循环 `Qnxy` 盏灯，每灯 `Qdcf[i]`(位置+衰减)、`Qaoz[i]`(色+模式 o93)、`Qt14[i]`(衰减/模式参数)、`Qmn5[i]`(遮罩/漫反射权重)、`Q6b8[i]`(粗糙度/SS 参数)；模式 0=方向漫反射、1=toon 漫反射(混 `Q9aw/Qra8`)、2=贴花/遮罩、3=rim/SS、4=环境 cone 染色。头发各向异性高光走 `Q8fx`（chunk38，采样 RS=`Qof2`），其余族走 `Qeby` GGX。**本地标准材质的 BRDF/IBL 与这套阵列完全不同，标准链调灯只能改亮度，补不回片元明暗与高光。**
- chunk40 内未把发色 `Q7ek=Qnsb` 乘进基色；头发基色仍取自 D 贴图×白色材质色。参考的深炭发/深青夹克/薄荷围裙，差异主要来自阵列 RD 渐变明暗、皮肤 SS、头发各向异性与面料染色片元，而非贴图本身取错。

### 主 shader 装配（2026-12-13，已从 CpRXILXf.js 恢复并固化）
装配脚本 `.tmp-shot/shader-probe/assemble.mjs`，产物 `glsl/assembled/viewer-main.vert`（871 B）/ `viewer-main.frag`（28722 B）。

- **顶点 `Jr = A[37]`**：`#include <common/skinning_pars_vertex>`；varying `vUv/Qpyr(法线)/Q67v(世界位置)`；`Qmcu` 时带 tangent varying `Qrog`；main 走 `skinbase/skinnormal/begin_vertex/skinning_vertex`，输出 `projectionMatrix*viewMatrix*Qsfn`。裸 ShaderMaterial 必须显式定义 `USE_SKINNING` 并提供骨骼属性，否则蒙皮失效。
- **片元 `$r` 拼接顺序**（常量已替换）：
  1. `A[45]`（uniform/varying 声明）
  2. `Bi = A[36] + A[35]`
  3. `A[38]`（头发各向异性 Q8fx 段，门控 `Q8g4 && Qczv`）
  4. `Pi = A[39] + Hs(=16) + A[40]`（Qd77 主 BRDF 循环）
  5. `Ci=A[14]` + `A[46]` + `Gs=A[15]` + `A[47]` + `Di`（Di=`A[42]+Lt.ambient(.725)+A[43]+Zr(.2877)+A[44]`）
  6. `qi=A[41]`（皮肤权重 Qv1s）
  7. `Li=A[32]`（Q9k3 切线法线方差）+ `A[48]`+`xn(.03)`+`A[49]`+`xn(.03)`+`A[50]`+`Lt.sdfBias(0)`+`A[51]`+`Ae.floor(.5)`+`A[52]`+`Ae.ceiling(2)`+`A[53]`+`Ae.panel(6)`+`A[54]`+`Ae.panelCos(.85)`+`A[55]`
- **rig 默认灯光（`Kr`，来自 `N`/`Lt`）**：主光 `Qwtg` 方向默认 `(.35,.7,1)` 归一；主光色 `Qjf5 = color×intensity`，`color` 白、`intensity=.9`；环境锥 `Qrgw=Qczb=(.878,.93,1.122)` 冷、`Qpg7=Qmsw×intensity` 白；皮肤影调 `Qk3e=(1.187,.927,.813)`；`Qx57=Q99y=-.4`、`Q5jt=Qlvk=.8`、`Qeyn=Q294=.8`、`Qbp1=mainLightIntensity=2`；`Qnxy=0`（灯光数组默认无槽位，照明由固定主光/环境锥/rim 给，本地 stand-in 灯光与之同构，**无需重建 16 灯动态阵列**）。
- **片元主流程**（main 末尾）：基色 `Qtm4` → 皮肤/布/发 toon 明暗（`Qb4g/Qb4t/color`）→ 头发各向异性 `Q8fx`/`Q7ek` → GGX/Quea 镜面 → eye matcap（`Qga0/Q3dd`）→ cloth/hair toon 镜面 → `Qd77(color,N,Qsci,Qkp6,V,Qd66,Qn4w,Qnpn,ff8.a)` → 布料/发 specular → `Qco9` 颜色分级 `Qq1z` → `gl_FragColor`，尾部 `tonemapping_fragment/colorspace_fragment`。
- **uniform 装配 `ca(n,t,e,s)`**：合并 `rig.uniforms`、`rig.cut`、`Vi(source=map)`、`da/pa/ma/Qa/ya/wa/ga/va/fa/ua` 助手，hair 族额外 `Ni()`（`Qt65/Qkud`）；`Qtsk=1`。`la(n,t)` 按 extras.floats/tex 生成族 define（`Qkjp/Q8g4/Qw55/Qih1` 等）。
- **待接**：把上述装配进 `viewer-shader.ts` 的 ShaderMaterial，按族喂 uniform（RD=Q6s8、RS=Qof2、P=Q514、SDF=Qgmp、cm_M=Qqm5、hl_M=Qli6、LUT=Qqej/Qfcs、emotion、hairline_M、matcap=Qga0），预览链逐段编译抓帧后再回灌组件。

### NPR 材质本地装配进展（2026-12-13，独立预览页 `.tmp-shot/preview/npr.html`）
- 装配好的 vert/frag 已在 harness 跑通：**蒙皮保留、待机站姿、贴图采样生效**（首帧 `npr8.png`：头发/皮肤着色正常）。
- 已解决的编译/门控问题：
  1. 本地 three 0.187 无旧 chunk `cube_uv_reflection_fragment`，剥离 `Q118` env 反射块（含 `#if defined(Q118)` 分支与 include）。
  2. 基色采样被 `Qhc6` 门控：有反照率图时必须定义 `Qhc6`，否则 `Q7b0` 不采样 map、整体发白。
  3. 切线 varying `Qrog`：顶点只在 `Qmcu` 下发、片元 `Q39o/Q1o2` 分支也用；harness 改为无条件声明/赋值规避门控不一致。法线通道存在时同时定义 `Qmcu`。
- 通道门控对照：`Qhc6`=反照率、`Qjrh`=P(Q514)、`Qasm/Qacq`=cm_M(Qqm5)、`Qs9l`=hl_M(Qli6)、`Q39o`=N(Qgbd)、`Qmcu`=HN(Qbji)、`Qsfa`=LUT(Qqej)。
- **布料发黑定位（逐帧二分结论，2026-12-13）**：
  - 已排除（对照帧）：① 贴图/UV/绑定——`?dbg=albedo` 直出 albedo，青夹克/薄荷围裙白徽章/深色靴手套/皮肤/头发全部正确；② 法线贴图重建——`?dbg=noNmap` 剥离 `Q39o` 块后布料仍黑；③ 双面——材质改 `DoubleSide` 无变化；④ RD 渐变压暗项——`?dbg=noRD` 去掉 `mix(1,Quhs.rgb,Q5mi)` 仍黑；⑤ 光照项——`?dbg=albLight` 强制 `color=albedo*light`，角色整体正确（仅脸罩 emotion/SDF 区域发黑，属另一路）。
  - **结论（经世界法线/贴图绑定复核后修正）**：albedo、UV、世界法线、`light`、RD/P 贴图绑定全部正常。世界空间布料法线点积主光为正（cloth_01 0.63、cloth_03 0.77），排除朝向/蒙皮法线翻转；P(`img2`) 蓝通道≈150/255、RD(`img1`) alpha≈61/255，遮罩不为 0。
  - **真正压黑点**：布料通用分支（`#else` 282–319）卡通漫反射 `Qsa1=Qoyd=Q11p(Qtm4)` 走布料 LUT(`img4`，1024×32 格点色相 ramp) 返回近黑；`Qb4t=mix(toon,Qsa1,Qq0u)` 落进暗调，再被 `mix(1,Quhs.rgb,Q5mi)` 压暗。对照：`?dbg=forceQ` 强制 `Qq0u=1` 后布料基本恢复参考观感（青夹克/薄荷围裙徽章/灰靴手套/灰发）；`?dbg=albLight` 强制 `color=albedo*light` 同样正确。
  - **LUT 核实（2026-12-13）**：`Q11p` 与标准链 `lutGrade` 数学逐行一致；`Qfcs`=LUT 高度 32、`Qqej` 已绑 `img4`（1024×32，avg [92,87,95]、max 221，贴图内容非黑）。`?dbg=lut` 直出 `Q11p(albedo)`：布料/头发近黑、皮肤桃色——说明采样坐标落到了布料 atlas 的暗区，或输入色空间与 atlas 预期不符（MeshStandardMaterial 会把 sRGB 贴图自动解码成 linear 再进 LUT；自定义 ShaderMaterial 不解码，`Qtm4.rgb` 仍是 sRGB，`Q24d` 再编码一次存在往返错配，待核）。
  - **色空间对照（已排除）**：`?dbg=lutLin` 去掉 `Q11p` 内 `Q24d` 再编码（albedo 当 linear 直接索引 atlas），布料/头发仍近黑、皮肤桃色不变——色空间往返错配不是元凶。
  - **交叉对照（2026-12-13，`cross-shot.mjs`）**：把 cloth 材质的 `Qqej` 临时换成皮肤 atlas(`img13`)，布料变亮可见（夹克灰青/围裙薄荷/靴棕褐/手套深灰）。
  - **atlas 像素复核（`atlas-read.mjs`）**：img4 青区（B 层 20、G 10–22、R 0–31）亮度 51~146，青格 **不黑**；高 R 格 (177,139,75)。排除「atlas 内容本身发黑」。剩余嫌疑：LUT 索引坐标在 harness 输入空间下错位（层/纵/横轴映射偏差），或 Q11p 末尾 `f6v` 解码与整条链 tone map 空间不一致。
  - **已排除假设**：`dbg=linIn`（传入前先 `f6v` 解码成 linear）布料更黑；`dbg=lutLin`（去 `Q24d` 再编码）仍黑——双重 sRGB 编码/往返不是元凶。
  - **当前判断与可行兜底（2026-12-13）**：**验证 `?noLut=1`（布料/头发不激活 `Qsfa`，改走非 LUT 兜底 `Qxt8(Qtm4)*Qg60`）后整个人物可见**：青夹克、薄荷围裙徽章、深色靴手套、灰黑发、皮肤均正常（`noLut.png`），为当前 harness 最佳观感。观感排序：`albLight`(albedo*light) ≈ `forceQ` > `noLut` > 错色 LUT。`Qx57=-.4`、`Qbrb=N.y` 灯光偏置待按 rig 默认值复核。
  - 观感差距（相对 fan 参考）：头发缺青色内挑染高光（RS/各向异性未接全）、整体略偏 desat/暗、脸部偏平；这些在兜底漫反射之上再叠族专用明暗/镜面解决。
  - 注意：大贴图（P/N 各 3.9MB webp）异步解码慢，冷启动采样前需等够 25s，否则会误判为 null（时序问题，非映射错误）。
- 未接通道：`Qwsf/Q5cn/Qeld`（局部坐标基，默认 0）、`Q1dd/Quxd/Qdk3/Qvhg/Qz36/Qb3y/Qkfx/Qua9/Qnnb`、hairline `Q4nk`、emotion `Q12r`；`Qfpv` 暂用单位矩阵。
- harness 脚本：`npr-shot.mjs`（新开 npr.html 抓帧+异常）、`npr-diag.mjs`（导出每材质 albedo/RD/RS/LUT/defines）、`rd-sample.mjs`（采样 RD 渐变各列 RGB/A）、`geo-diag.mjs`（网格法线/切线/面朝向）、`node-diag.mjs`（节点缩放/位置）、`cross-shot.mjs`（cloth LUT 临时换皮肤 atlas 交叉对照）、`atlas-read.mjs`（浏览器读回 atlas 格点亮度矩阵）、`lut-diag2.mjs`（每材质 define/Qqej 绑定状态）。
- npr.html 调试开关（`?dbg=`）：`albedo` 直出贴图跳过光照、`noNmap` 剥离法线贴图重建、`noRD` 去 RD 压暗、`albLight` 强制 `color=albedo*light`、`normal` 直出 N、`forceQ` 强制 `Qq0u=1`、`lut` 直出 `Q11p(albedo)`、`lutLin` 去 `Q24d` 再编码、`linIn` 传入前 `f6v` 解码、`lutNoF6v` 去末尾 `f6v`；URL 标记 `?noLut=1` 布料/头发不激活 `Qsfa`、`?lutFlip=1` LUT `flipY=true`。
- **阶段 B 收口结论（2026-12-17，已闭合）**：布料发黑的真正根因是**查看器纹理色彩空间规则**——`CpRXILXf.js` 的 `loadTextures(t,e,s,i)`：`const h = s.has(a) ? Ft : pe; o[a] = f.colorSpace===h ? f : this.spaceCopy(f,h)`，`s = new Set(材质 extras.srgb ?? [])`，`Ft`=SRGBColorSpace、`pe`=NoColorSpace。即**只有 extras.srgb 名单里的通道用 sRGB，其余一律 raw(NoColorSpace)**。Chen：cloth_01=`["Q58x"]`、face_01=`["Q12r"]`、iris_01=`["Qaai"]`，body/cloth_02/hair 无；LUT(`Qtvf`)/RD/RS/P/SDF/cm_M/hl_M 全不在名单 → 查看器里都是 NoColorSpace。harness 原先对所有 resolveImage 贴图设 `SRGBColorSpace`，GPU 自动线性化 + `Q11p` 内 `Qf6v` 再解码，双重线性化把低亮度青布料压成近黑。
- 修复：`resolveImage(map, idx, srgb)` 按通道传色彩空间（albedo 与 extras.srgb 命中通道 sRGB，其余 NoColorSpace；缓存 key 带空间后缀）。修复后角色完整出现（`cs-fix2.png`），但深色区出现黄绿噪点——来自 LUT 默认 LinearFilter+mipmap 跨色块串色；改 **NearestFilter + 关 mipmap** 后噪点消失，`cs-fix-near2.png`/`npr-final.png` 观感已非常接近 fan 参考图。`npr.html` 默认已改为 LUT 最近邻+关 mipmap（保留 `?lutLinear` 调试开关）。

### 标准链对照试拍（2026-12-13，预览链路）
- 基线 `cdp-shot11`：标准 PBR + LUT/法线，头发银灰、夹克浅青、围裙近白、皮肤偏冷偏平。
- 压低 IBL/环境抬光后 `cdp-shot13`：家族 env 下调（skin 0.45 / hair 0.35 / cloth 0.3 / eye 0.8），hemi 0.35、key 1.15、fill 0.18、rim 0.32、曝光 1.0；观感仅略深，头发仍偏银、围裙仍偏白，确认不是灯光/曝光能闭合的差距。
- 抓帧注意：贴图/待机段是异步绑定，冷启动需等约 25s 再抓；过早抓帧会全白且 `clip=rest`。脚本 `cdp-reload-shot.mjs`（先 reload 再等 `__model`）。
- 嵌入式 WebView2 无远程调试；当前前台游戏窗口遮挡，无法拍干净画面验收。
- 部署锁：运行中的 NextDesktop 是提权/受保护实例，持有 `target/debug/nextdesktop.exe` 锁；普通 `taskkill` 与 `WM_CLOSE` 均被拒（access denied）。改前端后必须先从托盘退出该实例（或在提权 UAC 上同意结束进程），才能 `cargo build` 重新链接并把前端嵌进 exe。

### NPR 链路移植进嵌入应用（2026-12-17）
- `packages/app-ui/src/program-wallpaper-shader/viewer-main.{vert,frag}`：装配好的真实查看器 shader 源码副本。
- `packages/app-ui/src/program-wallpaper-npr.ts`：运行时 patch（去 `Q118` 块、`Qrog` 无条件声明）、`NPR_VERTEX_SHADER/NPR_FRAGMENT_SHADER`、`createNprMaterial(input, fetchers)`（defines/uniform 装配 + 异步贴图绑定；LUT 绑定时设 NearestFilter+关 mipmap+needsUpdate）。
- `packages/app-ui/src/program-wallpaper.tsx`：`applyNprMaterials(model, map)` 按材质名匹配 extras，有 `extras.shader` 且族已知则替换为 NPR ShaderMaterial（未知保留 GLTF 默认材质）；`resolveImage(idx, srgb)` 与查看器同规则（albedo/srgb 名单 sRGB，其余 NoColorSpace）；`resolveNormalTexture` 保留 canvas 重建 z。
- 嵌入验证（2026-12-17 02:32）：debug `nextdesktop.exe` 日志 `npr materials replaced=12`（12 个材质 defines 与 harness 一致），`frame=60 calls=12 tris=91161 centerAlpha=4096/4096 glErr=0`，无 shader 编译错误；提权置顶壁纸窗口截屏 `app-npr-live.png` 可见完整 Chen（透明背景叠在 OS 桌面上），观感与 harness `npr-final.png` 一致。
- 嵌入验证注意：壁纸窗口属于提权进程，非提权 shell 的 SetWindowPos/HWND_TOPMOST 会被 UIPI 静默拒绝——用 `.tmp-shot\capture-wallpaper.ps1`（Start-Process pwsh -Verb RunAs）提权置顶→整屏 CopyFromScreen→恢复 `HWND_NOTOPMOST`。`NEXDESK_DEBUG_WEBVIEW=1` 需在提权进程里设置（`restart-elevated.ps1`），否则自提权重启会丢环境变量。
- 仍可继续优化：头发青色内挑染高光（RS/各向异性）、脸部 emotion/SDF 未全接、`Qx57/Qbrb` 灯光偏置；嵌入应用的取景（targetH 1.35、相机 0,0.2,3.1）与 harness 不同。

## 9. 备注

- 素材仅本地个人把玩，不打包进安装包、不分发。
- 71 段 GLSL 是反推所得的查看器私有着色代码；商业使用需自行确认授权。
- Chen 实测 extras 全量 dump 见 `./chen-extras-chen.json`。

### 查看器完整材质链路 v2（2026-12-17）
- program-wallpaper-npr.ts 重写为对齐查看器 \la()/vr()/ha()/Kr()/Xs\ 的完整版：补齐法线强度 \Qvb1/Q8lc\、头发各向异性高光（\Qczv/Qtvs/hairline/Q7ek/Q5kq/Qdex/Qwp6/Qfpv\）、布料 \Qa2j\ 高光与 E 自发光贴图（\Q58x→Qvhg/Qmf6\）、\Qpbv\ 饱和提升、\Q39o/Qmcu\ 切线门控、matcap 着色（iris）。
- 逐帧动态量（\createNprRig\ + \
prUpdaters\）：主光跟随相机（\Yr(cameraForward, 10, 32)\，intensity .9、ambient .725、\Qczb/Qk3e\ 色偏）、\aceFrame(Qwsf/Q5cn/Qeld)\、\hairFrame(Qfpv=Head_Local 世界旋转)\、\origin(Qsjt=rootBone 世界坐标)\；tick 内 \scene.updateMatrixWorld(true)\ 后先 update rig 再 render。
- overlay 三件（\M_hairshadow_common_03 / M_eyewhiteshadow_common_01 / M_eyeshadow_common_03\）按查看器 \Rl()\ 改为 MeshBasicMaterial 平涂：linear 色、opacity=alpha²、Custom 混合(Zero/SrcColor)、polygonOffset -1、alphaMap=baseColor 克隆、替换 alphamap/colorspace chunk。stencil 未复刻。
- **关键色彩修复**：查看器 WebGLRenderer 为默认 \NoToneMapping\，嵌入应用是 \ACESFilmicToneMapping(1.1)\；ShaderMaterial 末尾的 \#include <tonemapping_fragment>\ 会被 ACES 二次压缩洗灰（颜色发淡、发白）。已在 \createNprMaterial\ 与 overlay 材质设 \	oneMapped=false\，重拍后炭黑发、饱和青蓝夹克、薄荷围裙纹样、暖肤色均与 fan 参考图一致。
- 嵌入抓帧：z-order 守护会秒清 topmost 截屏，改为页面内 canvas \	oDataURL\ 按 30000 字符分块写 page_log（\shot:i/n:\），\.tmp-shot/preview/decode-shot.cjs\ 跨日志轮转还原 PNG → \pp-npr-canvas.png\（1100x615 缩略，实际画布 2656x1486）。

- 抓帧增强（2026-12-17）：探针改为等待 idle 动画启用后再跑 90 帧才抓（避免隐藏页面 rAF 批量追帧时贴图/姿态未就绪拍出黑 T 姿）；同时按原生分辨率导出上半身局部（headshot 分块，.tmp-shot/preview/app-npr-native-upper.png，362x556），用于核对眼睛/刘海/各向异性高光细节。原生局部核对：发色 (77,72,71)≈参考 (81~95,78~92,74~88)，青蓝夹克均值 (91,119,141)，薄荷围裙纹样清晰，虹膜 matcap 青色+红眼线正确；唯一残留差距是脸部比参考略亮（R 通道接近 255），及查看器 overlay stencil（发影/眼影限定在头骨区域）尚未复刻。

- 色彩二次校正（2026-12-17）：无 tone map 后角色仍比 fan 参考图偏亮发白（脸 R 通道 255 溢出、蓝布均值 (92,118,140) vs 参考 (73,109,126)）。把 rig 环境光由 `ambient=[1,1,1]` 改为查看器光源预设里的环境系数 `0.725`（`Qpg7=Qmsw*0.725*intensity`）后，脸部实测 (248,210,196) 对齐参考 (232,211,199) 的 G/B 且 R 不再溢出，鼻/颌阴影和腮红过渡显现。布料走 LUT 分支不受该环境光影响，蓝布仍略亮于参考（见侧对比 `side-upper.png`），属残留小差距。

- 描边 pass 落地（2026-12-17）：查看器默认 `outlines=true` / `litOutlines=true`，`Xs.addOutline` 对 `floats.Qfcj===1` 的蒙皮网格追加反壳描边。已用同法装配 `ta`/`ea`（`viewer-outline.{vert,frag}`，BackSide + 屏幕空间法线外扩 + `Q3wj` 受光描边色），`createNprOutlineMaterial` 按查看器规则拷贝 defines（Ui 三件 + 族/Qigr/Qq9p/Qsfa/Qacq/Qpbv + Q3wj + na）与 uniforms（rig/cut + Vi(source 共享主材质 Qj7a 等 + ba 共享通道 + 描边厚度 Qnhj/偏移 Qfn0/尺寸 Q0f4）；Chen 生成 7 条描边网格（cloth_01、cloth_02/hair、face、hair、hairt、body 等）。实机日志 `npr materials replaced=9 overlays=3 outlines=7 face=1 hairFrame=5`，`calls=19 tris=181310 glErr=0`，无 shader 编译错误；轮廓/发梢/衣褶边缘明显变锐，更接近 fan 参考。

- 面部投影 overlay stencil 复刻（2026-12-17）：查看器 `prepare()`/`Al()`/`bl()` 让不透明主材质写 stencil 位（skin=oo|ue=36、cloth=Qkif??36、eye=Qkif??52、hair=36|2|(Qr2m===1?1:0) 写掩码 55&~16=39，其余 55，Always 测试 + ZPass Replace）；`Rl()` 的 Q8fb overlay 用 Equal 测试 `ref=Q1qk??4`、`mask=4|16|(Qk37===1?0:2)`、写掩码 0，只有落在对应位区域（如皮肤/眼白）才混合；`Q95a===1`（hairshadow）另加 colorWrite:false 的深度预写 SkinnedMesh（polygonOffsetUnits -1，overlay 原材质 -5）。已落地：renderer 开 `stencil:true`、createNprMaterial 写 stencil、createNprOverlayMaterial 设 Equal 测试、applyNprMaterials 建 1 个 depth 网格。实机日志 `outlines=8`（7 描边 + 1 depth）、`calls=20 tris=181548 glErr=0`。另把 tick 的 dt 钳到 0.1s，避免系统休眠/隐藏页恢复后 mixer 一次吃掉超大 delta 导致待机动画跳到转头侧身相位（抓帧时曾遇到）。

- 观感对齐增强（2026-12-17）：参考图相对默认参数更暗更饱和，在主片元最终色（tonemapping 前线性空间）追加轻量 grade：饱和度 mix(luma,color,1.22) + 中间调 gamma 1.08；同时描边宽度 Qbgh 默认乘 1.5（参考近景轮廓约 2px/650px，本地原 1px/556px 偏细）。重拍后轮廓更利落，蓝夹克/围裙更接近参考的深青绿。

- 待机朝向修复（2026-12-17）：①`loadSiblingClips` 703 个 clip 的 Promise 完成顺序与 index 不对齐，导致按 index 匹配名字选错待机段（误播 dialog_state_idle 一类导致角色侧身），改为每个 GLB 与 index 条目成对收集后再挑；②Chen 绑定姿态正面朝 +X（侧对相机），模型整体 `rotation.y = -Math.PI/2` 面向相机并用旋转后的包围盒重新居中；③抓帧时用 `mixer.setTime(1.6)` 固定待机相位，消除后台节流导致的姿态漂移。重拍确认 A_actor_girl_idle_loop 正面自然站姿，描边/色彩同步生效。

- 观感微调 2（2026-12-17）：描边宽度倍率 1.5→1.9、grade 饱和度 1.22→1.28、中间调 gamma 1.08→1.12；蓝夹克更深青、轮廓在壁纸整幅尺寸下更清晰，肤色仍保持暖调。

- 发布同步（2026-12-17 16:00）：重新 `cargo build -p nextdesktop --release`（含最新前端/NPR 代码），已覆盖根目录 `NextDesktop.exe` 与 `dist\\NextDesktop.exe`，避免从根目录启动仍看到 12/12 的旧构建。

- 皮肤校色修正（2026-12-17）：全局 grade（sat 1.28 / gamma 1.12）把皮肤染橙且 R 溢出到 250+；改为在片元末尾按 `#ifdef Qkjp` 区分皮肤族——皮肤不套全局 grade，只做线性 `r*=0.84, b*=1.02`。实拍脸颊从约 (250,205,185) 降到 (228,211,199)，与参考 (230,209,197) 基本一致。

- 动画/镜头控件（2026-12-17）：新增 Rust 状态 `ProgramCtrl`（playing/speed/autoRotate/clip/cameraRev）与 `ProgramClipInfo` 列表；命令 `wallpaper_program_get/set`、`wallpaper_program_clips_get/set`，经由 `wallpaper://program` / `wallpaper://program-clips` 广播。设置「壁纸序列」页在程序壁纸激活时显示：动作下拉（703 条，待机类置顶 + 自动待机）、暂停/播放、速度 0.25–2.0×、自动旋转镜头开关、重置镜头；壁纸 WebView 监听并即时应用（switch clip/暂停/timeScale/相机复位）。

### 设置 UI 重做 · 壁纸三分类 · 壁纸内 HUD（2026-12-18）
- **设置窗口 Apple 化**：`styles.css` 末尾新增只作用于 `html body .nx-win` 的整套样式——不透明 `#1e1e20` 窗口、`#252527` 侧边栏、`#2c2c2e` 分组卡、`#3a3a3c` 控件、`#0a84ff` 系统蓝；彻底隐藏 `nx-win__backdrop/__tint/::after`，不再受壁纸亮度或 `html[data-tone="light"]` 影响。`win-shell.tsx` 的标题栏改为左侧红黄绿交通灯 + 居中标题；`App.tsx` 侧栏改为三组带彩色圆角图标的导航，内容区加页头大标题/副标题。
- **壁纸页三分类**：`settings/WallpaperPage.tsx` 重写，顶部为「静态 / 动态 / 程序」分段控件并带数量徽标（`kind === "video"` → 动态，`kind === "program"` → 程序，其余 → 静态），默认落在当前壁纸所属分类；网格卡片带 IMG/VID/3D/WEB 角标、选中蓝环、悬停删除；播放设置改为行式控件。设置页不再放动作/暂停/速度/镜头/音量控件。
- **程序壁纸 HUD**：`program-wallpaper.tsx` + 新建 `program-wallpaper.css`，在壁纸右下（任务栏之上）渲染 macOS 暗玻璃胶囊：暂停/播放、动作按钮（弹出可搜索的 320px 动作面板，待机类优先，最多先渲染 160 条，其余靠搜索）、速度滑杆 0.25–2.0×、自动旋转、重置镜头、收起为圆钮。HUD 不等 703 段动作全部解析完成即出现，播放/速度/镜头/Rust 状态立即可用，动作列表加载完再填充面板（加载中显示「载入中…」，无外部动作时面板为空但控件保留）。状态从 `wallpaper_program_get` / `wallpaper://program` 初始化并同步，修改先乐观更新再 `wallpaper_program_set` 由 Rust 返回值校正。HUD 全部选择器前缀 `.pw-stage .pw-hud` 以压过 light-tone 按钮规则。
- **动态壁纸 HUD**：`wallpaper-main.tsx` 在视频壁纸右下渲染同类胶囊：播放/暂停、静音切换、音量滑杆 + 数值，直接调用 `wallpaper_video_set`。
- **其他设置页行式化**：`AppearancePage.tsx` 改用分段控件与主题行样式；`DockManager` 去掉了下拉框的内联旧按钮样式；全局 `.nx-win label:has(> input[type=checkbox]|input[type=range]|select)` 将 Dock/桌面盒子等旧页面的行自动排成 macOS 右侧开关/滑杆布局。
- 预览验证（非实机）：`.tmp-shot/preview-ui/` 独立 harness（esbuild IIFE + headless Edge `shot.cjs`）逐页截图，壁纸三分类、常规、外观、天气、Dock、桌面盒子、小组件、备份、关于与程序 HUD 在亮色壁纸底上均不透明可读。

### 任务栏 / 删除 / 预览 / 加载速度 / 悬浮 HUD 窗口（2026-12-18 晚）
- **设置窗口回到任务栏与 Alt+Tab**：`ensure_settings` 去掉 `.skip_taskbar(true)`（tao 用它调 `ITaskbarList::DeleteTab`，会同时把窗口从 Alt+Tab 与任务视图摘掉——这就是“任务栏没图标、Alt+Tab 也找不到”的根因），并给窗口设置应用图标；进程启动时 `SetCurrentProcessExplicitAppUserModelID("com.nextdesktop.app")`，任务栏按 NextDesktop 分组而不是落到默认 bucket。
- **移除壁纸不再卡住**：`config::delete_to_recycle` 从 `powershell + Shell.Application.MoveHere` 改为 `SHFileOperationW(FOF_ALLOWUNDO)`（毫秒级，不再起 PowerShell）；程序壁纸按 `<package>/models/*.glb` 定位整个包目录一起回收；命令 `wallpaper_delete` 改为 `async` + `spawn_blocking`，删的是当前壁纸时自动应用下一项。前端去掉阻塞的 `window.confirm`，改为卡片内两步确认（× → 红色“确认”）+ 单项转圈，删除按钮常显（旧样式只在悬停时浮现）。
- **程序壁纸预览图**：GLB 没有系统缩略图提供者，新增两条来源——设置页 `program-preview.ts` 用 three.js 离屏渲一帧（384×512、透明底、与壁纸同取景），壁纸页在待机动作跑满 90 帧后抓自己的 NPR 画面；都经 `program_preview_save` 存成 `<hash>.png` 并写回 `sequence[].thumb`（`existing_thumb` 同时认 jpg/png）。卡片改为 3:4 竖版槽 + `object-fit: contain`，无图时显示“3D / 预览生成中…”。
- **程序壁纸加载加速**：动作列表改读 `<package>/clips/index.json`（新命令 `program_clips_list`），只解析当前要播的那一个 GLB（`playEntry` 带缓存），不再并发解析 703 个兄弟 GLB——启动从数十秒降到一次 JSON + 一次加载。
- **控件搬到桌面底部中间且真的可点**：壁纸窗口整块 `set_ignore_cursor_events(true)`，画在其中的按钮永远收不到鼠标（上一版“控件没法用”）。新增 `hud_window.rs` + `hud.html`：独立透明小窗口，`always_on_bottom` + `WS_EX_TOOLWINDOW` + `skip_taskbar`，位置按主屏工作区底部居中、尺寸由页面 `ResizeObserver` 量出后调 `hud_resize`（动作面板展开时向上长）。动作面板改用分组 chips + 搜索框（`allow_activate` 清掉 `WS_EX_NOACTIVATE` 让搜索框能收键盘）。
- 预览验证：`.tmp-shot/preview-ui/hud-entry.tsx|html`（esbuild IIFE + headless Edge）截了胶囊态、面板展开态、动态壁纸态；设置页程序分类卡片另行截图核对。

### 模型位置 / 旋转 / 缩放（2026-12-19 凌晨）
- **HUD「模型」面板**：程序壁纸胶囊条新增「模型」按钮，展开面板提供水平位置、垂直位置、旋转（-180°..180°）、缩放（0.4×..2.4×）四个滑块和「恢复默认」。拖动实时生效，松手/失焦时持久化。
- **渲染层**：`program-wallpaper.tsx` 在 `scene` 下增加 `modelStage` 作为用户摆放层，模型先按原逻辑居中后挂到 `modelStage`，位置/旋转/缩放只作用在该层，不破坏动画绑定和 NPR 动态量；每次 `wallpaper://program` 更新立即重算世界矩阵。
- **持久化**：`ProgramCtrl` 增加 `posX/posY/rotY/scale`；`AppConfig.programTransforms`（按 GLB 路径索引）写入 `nextdesktop-config.json`；`wallpaper_program_set` 新增对应参数与 `persist` 开关；切换壁纸和退出时都会把当前摆放落盘，切回/重启自动恢复。
- 预览验证：`.tmp-shot/preview-ui/hud-model.png`（HUD 模型面板展开态）。

### 加载速度与运行性能优化（2026-12-19 早）
- **主模型请求前置并与其他加载并行**：`program-wallpaper.tsx` 在 effect 开始就发出 `fetch(src)`，与 renderer/PMREM/灯光初始化并行；`clips/index.json` 与待机动作 GLB 也在抓主模型时并行预取（`clipPromiseCache` / `loadClipIndex`），主模型 ready 后不再排队等索引和待机段；待机 GLB 只解析一次。
- **贴图并发加载**：`decodeImage` 改 `fetch → blob → createImageBitmap`（不可用回退 blob URL + Image）；图片解码与 `THREE.Texture` 各自用 Promise 缓存共享在途请求；`program-wallpaper-npr.ts` 的 `bind()` 从逐张 `await` 改为每个材质内所有通道同时发起、`Promise.all` 收口，LUT 的 NearestFilter/关 mipmap 写在完成回调里。
- **去掉法线图 JS 逐像素重写**：`Qzd7` / `Qkij` 由查看器 shader 自己重建 z（`Qgbd` 读 rg，`Qbji` 读 RGBA 两套法线），现在直接上传解码后的 raw 纹理（NoColorSpace），删掉两张 2048² 的同步 canvas 像素循环，`Qkij` 的 RGBA 第二套法线也不再被破坏。
- **每帧与启动开销**：`scene.matrixWorldAutoUpdate=false`（tick 手动 `updateMatrixWorld(true)` 后渲染，不再重复遍历）；`face/hair/origin` updater 不再逐帧 `updateWorldMatrix(true,false)` 向上爬骨骼；模型就绪后调用 `renderer.compileAsync` 预热 NPR 着色器。
- **运行期自适应**：每 45 个有效帧统计平均帧时间（后台节流/遮挡超长帧不计入），平均 >23ms 降 `pixelRatio`（最低 0.65），<15.5ms 再逐步升回（上限仍为 min(dpr,1.5)），日志 `perf avg=... pixelRatio=...`；预览图抓帧改为 2D canvas 384×512（3:4 居中裁剪）再 `toDataURL`，不再同步编码整张 2K 画布。
- 日志可核对：`model ready in Xms`、`clips index=N in Xms`、`textures ready n=N in Xms`、`shaders compiled in Xms`、`preview saved=...`。
- 顺带修复朝向：Chen 的绑定姿态实际正面朝 +Z（鼻尖/脚尖 +Z、左右眼沿 X），原 `model.rotation.y = -Math.PI/2` 会把角色转成侧身；改为默认朝向 0 后正面面对 +Z 相机，缩略图也随之恢复正面。
