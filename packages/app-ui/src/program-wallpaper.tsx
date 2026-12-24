import { useEffect, useRef, useState } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import * as THREE from "three";
import "./program-wallpaper.css";
import {
  buildFaceFrame,
  buildHairFrame,
  buildOrigin,
  createNprMaterial,
  createNprOutlineMaterial,
  createNprOverlayMaterial,
  createNprRig,
  familyOfShader,
  headFrameNode,
} from "./program-wallpaper-npr";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";
import { scaleOccludersToCss, type OccluderRect } from "@nextdesktop/shared";

type Props = {
  /** 经 convertFileSrc 转换后的本地 GLB 地址。 */
  src: string;
  /** GLB 的原始本地路径，用于定位同级 clips/、textures/ 兄弟资源。 */
  rawPath: string;
};

type ClipEntry = {
  file: string;
  name: string;
  duration?: number;
  loop?: boolean;
};


type ProgramCtrl = {
  playing: boolean;
  speed: number;
  autoRotate: boolean;
  clip: string;
  cameraRev: number;
  posX: number;
  posY: number;
  rotY: number;
  scale: number;
};

type ProgramClipInfo = { name: string; duration: number; loop: boolean };

/** 待机/放松类动作排在动作选择面板前面。 */
const IDLE_HINT_RE = /girl_idle_loop|relax_loop|ui_relax_loop|state_idle_loop|uiteam_idle/i;

type LoadedGltf = {
  scene: THREE.Object3D;
  animations: THREE.AnimationClip[];
};

/** 动作/战斗/交谈/规避/转向段，不作为待机候选。 */
const ACTION_RE =
  /battle|attack|atk|hit|die|walk|run|react|talk|nod|shake|knock|spreadhands|wipe|scratch|skill|burst|jump|dash|land|fall|blown|air|to_idle|to_battle|idle_to|to_relax|turn|avoid|bump|react|sp_0|react_loop/;
/** 明确的待机/呼吸/放松循环。 */
const IDLE_LOOP_RE = /idle_loop|relax_loop|ui_relax_loop|standwall_loop|state_idle|breath_loop/;
const IDLE_RE = /idle|stand|breath|home|wait|relax|casual/;
/**
 * 站姿优先级（由静到动）：纯呼吸站立 > relax 站立 > UI relax > 队伍待机 > dialog 状态待机。
 * 参考图是从容站姿，优先不带交谈/外展手臂的循环。
 */
const CALM_RANKS: Array<RegExp> = [
  /(?:^|_)girl_idle_loop$/,
  /_relax_loop$/,
  /_ui_relax_loop$/,
  /_uiteam_idle_0[1-4]$/,
  /state_idle_loop$/,
];

/** extras.textures 混淆键 → 通道角色（仅日志用）。 */
const TEX_ROLE: Record<string, string> = {
  Qzd7: "N",
  Qkij: "HN",
  Qy3l: "P",
  Qwcx: "RS",
  Q4v8: "ST",
  Qlc8: "RD",
  Qtvf: "LUT",
  Q58x: "E",
  Qmtx: "SDF",
  Q3kk: "cm_M",
  Q0g0: "hl_M",
  Q12r: "emotion",
  Qaai: "matcap",
  Q4nk: "hairline_M",
};

/**
 * 从一批动画片段里挑一个适合待机循环的。
 * 找不到明确待机段时返回 null（保持静止姿态），而不是误播动作/战斗段。
 */
type ClipCandidate = {
  clip: THREE.AnimationClip;
  name: string;
  duration?: number;
  loop?: boolean;
};

function pickIdleClip(entries: ClipCandidate[]): ClipCandidate | null {
  if (!entries.length) return null;
  const calm = entries.filter((e) => !ACTION_RE.test(e.name));
  for (const re of CALM_RANKS) {
    const hit = calm.find((e) => re.test(e.name));
    if (hit) return hit;
  }
  const tier1 = calm.filter((e) => IDLE_LOOP_RE.test(e.name));
  const tier2 = calm.filter((e) => IDLE_RE.test(e.name));
  return tier1[0] ?? tier2[0] ?? null;
}

/**
 * 把原始本地路径拆成目录段，兼容正反斜杠。返回去掉末尾 `models/<file>` 后的 id 根目录。
 */
function rootSegments(rawPath: string): string[] {
  const parts = rawPath.split(/[\\/]/).filter(Boolean);
  return parts.length > 2 ? parts.slice(0, -2) : parts;
}

function rootAssetUrl(rawPath: string, rel: string): string {
  const root = rootSegments(rawPath).join("/");
  return convertFileSrc(`${root}/${rel}`);
}

const GLB_MAGIC = 0x4654_6c67; // "glTF"
const CHUNK_JSON = 0x4e4f534a; // "JSON"
const CHUNK_BIN = 0x004e4942; // "BIN\0"

type GltfBuffer = { uri?: string; byteLength?: number };
type GltfBufferView = { buffer: number; byteOffset?: number; byteLength: number };
type GltfImage = { name?: string; bufferView?: number; uri?: string; mimeType?: string };
type GltfTexture = {
  sampler?: number;
  extensions?: { EXT_texture_webp?: { source: number } };
};
type GltfExtras = {
  shader?: string;
  floats?: Record<string, number>;
  colors?: Record<string, number[]>;
  textures?: Record<string, number>;
  srgb?: string[];
  keywords?: string[];
  st?: Record<string, number[]>;
  Q91f?: number;
};

type GltfMaterial = {
  name?: string;
  extras?: GltfExtras;
  pbrMetallicRoughness?: {
    baseColorTexture?: { index: number };
    metallicRoughnessTexture?: { index: number };
  };
  occlusionTexture?: { index: number };
  normalTexture?: { index: number };
  emissiveTexture?: { index: number };
};
type GltfNode = { name?: string; mesh?: number; skin?: number };
type GltfSkin = { joints?: number[]; extras?: { rootBone?: number } };
type GltfMesh = { name?: string };
type GltfJson = {
  buffers: GltfBuffer[];
  bufferViews: GltfBufferView[];
  images?: GltfImage[];
  textures?: GltfTexture[];
  materials?: GltfMaterial[];
  nodes?: GltfNode[];
  skins?: GltfSkin[];
  meshes?: GltfMesh[];
};

/**
 * 解析原始 GLB，建立「材质 → 反照率图片 → 贴图文件 hash」的映射。
 * 多材质模型（服装/脸/头发/身体各一张 D）必须按材质分别注入，不能用全局单张。
 */
function buildTextureMap(json: GltfJson): {
  /** 材质索引 → 图片索引；材质名 → 图片索引（兜底）。 */
  matByIndex: Map<number, number>;
  matByName: Map<string, number>;
  /** 材质索引/名 → extras。 */
  extrasByIndex: Map<number, GltfExtras>;
  extrasByName: Map<string, GltfExtras>;
  /** 图片索引 → 贴图文件 hash（相对 textures/）。 */
  imageHash: Map<number, string>;
  /** 图片索引 → 图片名。 */
  imageName: Map<number, string | undefined>;
  /** 网格节点名 → 皮肤根骨骼节点名（glTF skin.extras.rootBone，查看器 Qsjt 原点）。 */
  rootBoneByMeshName: Map<string, string>;
} {
  const matByIndex = new Map<number, number>();
  const matByName = new Map<string, number>();
  const extrasByIndex = new Map<number, GltfExtras>();
  const extrasByName = new Map<string, GltfExtras>();
  const imageHash = new Map<number, string>();
  const imageName = new Map<number, string | undefined>();
  const rootBoneByMeshName = new Map<string, string>();

  (json.nodes ?? []).forEach((node) => {
    if (node.mesh === undefined || node.skin === undefined) return;
    const rb = json.skins?.[node.skin]?.extras?.rootBone;
    if (typeof rb !== "number") return;
    const rbName = json.nodes?.[rb]?.name;
    const meshName = node.name ?? json.meshes?.[node.mesh]?.name;
    if (rbName && meshName) rootBoneByMeshName.set(meshName, rbName);
  });

  (json.images ?? []).forEach((im, i) => {
    const bv = json.bufferViews[im.bufferView ?? -1];
    const buf = bv ? json.buffers[bv.buffer] : undefined;
    const hash = buf?.uri?.split("/").pop();
    if (hash) imageHash.set(i, hash);
    imageName.set(i, im.name);
  });

  (json.materials ?? []).forEach((mat, mi) => {
    const ex = mat.extras;
    if (ex) {
      extrasByIndex.set(mi, ex);
      if (mat.name) extrasByName.set(mat.name, ex);
    }
    const texIndex = mat.pbrMetallicRoughness?.baseColorTexture?.index;
    if (texIndex === undefined) return;
    const tex = json.textures?.[texIndex];
    const source = tex?.extensions?.EXT_texture_webp?.source;
    if (source === undefined) return;
    matByIndex.set(mi, source);
    if (mat.name) matByName.set(mat.name, source);
  });

  return { matByIndex, matByName, extrasByIndex, extrasByName, imageHash, imageName, rootBoneByMeshName };
}

/** 重建一个只保留几何体的自包含 GLB：剥离图片/贴图引用，几何 BIN 原样保留。 */
function buildGeometryOnlyGlb(arrayBuffer: ArrayBuffer): Uint8Array {
  const view = new DataView(arrayBuffer);
  const jsonLen = view.getUint32(12, true);
  const json = JSON.parse(
    new TextDecoder().decode(new Uint8Array(arrayBuffer, 20, jsonLen)),
  ) as GltfJson;

  const binStart = 20 + jsonLen;
  const binLen = view.getUint32(binStart, true);
  const geoBody = new Uint8Array(arrayBuffer, binStart + 8, binLen);

  json.materials?.forEach((mat) => {
    if (mat.pbrMetallicRoughness) {
      delete mat.pbrMetallicRoughness.baseColorTexture;
      delete mat.pbrMetallicRoughness.metallicRoughnessTexture;
    }
    delete mat.occlusionTexture;
    delete mat.normalTexture;
    delete mat.emissiveTexture;
  });
  json.images = [];
  json.textures = [];
  json.buffers = [{ byteLength: geoBody.length }];

  const jsonOut = new TextEncoder().encode(JSON.stringify(json));
  // 注意：three 的 GLB chunk 遍历只按 chunkLength 前进、不跳过填充字节，
  // 因此重建块之间不能留 4 字节填充，否则下一块头错位、二进制体被读成 null。
  const total = 12 + 8 + jsonOut.length + 8 + geoBody.length;

  const out = new Uint8Array(total);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, GLB_MAGIC, true);
  dv.setUint32(4, 2, true);
  dv.setUint32(8, total, true);

  let off = 12;
  dv.setUint32(off, jsonOut.length, true);
  dv.setUint32(off + 4, CHUNK_JSON, true);
  out.set(jsonOut, off + 8);
  off += 8 + jsonOut.length;

  dv.setUint32(off, geoBody.length, true);
  dv.setUint32(off + 4, CHUNK_BIN, true);
  out.set(geoBody, off + 8);
  return out;
}

/**
 * 把贴图字节解码为可上传纹理的位图。
 * 优先走 createImageBitmap：解码在浏览器工作线程完成，29 张贴图并发时不会
 * 把 WebView 主线程卡住；旧内核不支持时退回 HTMLImageElement。
 */
async function decodeImage(url: string): Promise<ImageBitmap | HTMLImageElement> {
  const res = await fetch(url);
  const blob = await res.blob();
  if (typeof createImageBitmap === "function") {
    try {
      return await createImageBitmap(blob, {
        premultiplyAlpha: "none",
        colorSpaceConversion: "none",
      });
    } catch {
      /* fall back to <img> below */
    }
  }
  return new Promise<HTMLImageElement>((resolve, reject) => {
    const obj = URL.createObjectURL(blob);
    const img = new Image();
    img.onload = () => {
      URL.revokeObjectURL(obj);
      resolve(img);
    };
    img.onerror = () => {
      URL.revokeObjectURL(obj);
      reject(new Error("image decode failed"));
    };
    img.src = obj;
  });
}

/**
 * 程序壁纸：本地 WebGL 渲染的可交互 3D 场景。
 *
 * - 背景透明，透出 OS 桌面 / 渐变层；
 * - 画面底部预留任务栏高度，模型不压到任务栏；
 * - 模型自动居中、缩放到适配可用高度；
 * - 优先播放同目录 clips/ 下的待机动画，否则用模型内置片段；
 * - 拖拽环绕视角，阻尼开启，无动画时缓慢自转。
 */
export function ProgramWallpaper({ src, rawPath }: Props) {
  const hostRef = useRef<HTMLDivElement>(null);
  const [, setCtrl] = useState<ProgramCtrl>({
    playing: true,
    speed: 1,
    autoRotate: false,
    clip: "",
    cameraRev: 0,
    posX: 0,
    posY: 0,
    rotY: 0,
    scale: 1,
  });

  useEffect(() => {
    const host = hostRef.current;
    if (!host || !src) return;
    const mountAt = performance.now();
    // 最早把主模型请求发出去：与 renderer / PMREM / 灯光初始化并行，
    // 不再等全部场景初始化完才开始读 5MB GLB。
    const modelFetch = fetch(src);

    const log = (msg: string) =>
      void invoke("page_log", { msg: `[program-wallpaper] ${msg}` }).catch(() => {});

    // 读取任务栏物理高度并换算成 CSS 像素，作为底部留白。
    let taskbarCss = 0;
    void invoke<{ rects: unknown[]; taskbarHeight: number }>("weather_occluders")
      .then((r) => {
        const scaled = scaleOccludersToCss(
          (r.rects ?? []) as OccluderRect[],
          window.innerWidth,
          window.innerHeight,
          r.taskbarHeight,
        );
        taskbarCss = scaled.taskbarHeight;
        if (host) host.style.bottom = `${taskbarCss}px`;
      })
      .catch(() => undefined);

    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, stencil: true });
    } catch (err) {
      log(`renderer init failed: ${String(err).slice(0, 160)}`);
      return;
    }
    const dprMax = Math.min(window.devicePixelRatio || 1, 1.5);
    // 动态渲染分辨率：帧时间持续偏高时自动降 pixelRatio（最低 0.65），
    // 富裕时再慢慢升回，避免 2K/4K 全屏复杂 NPR + 描边把帧率拖崩。
    let pixelRatio = dprMax;
    renderer.setPixelRatio(pixelRatio);
    renderer.setSize(host.clientWidth, host.clientHeight);
    renderer.setClearColor(0x000000, 0);
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.1;
    host.appendChild(renderer.domElement);

    // 嵌入 WebView 无法开控制台：把 GL 设备、上下文丢失、shader 编译错误都落到主日志。
    const gl = renderer.getContext();
    try {
      const dbgExt = gl.getExtension("WEBGL_debug_renderer_info");
      log(
        `gl: ${dbgExt ? gl.getParameter(dbgExt.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER)}`,
      );
    } catch {
      /* ignore */
    }
    renderer.domElement.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      log("webgl context lost");
    });
    renderer.debug.onShaderError = (g, program, vs, fs) => {
      log(
        `shader error program=[${g.getProgramInfoLog(program) ?? ""}] vs=[${g.getShaderInfoLog(vs) ?? ""}] fs=[${g.getShaderInfoLog(fs) ?? ""}]`,
      );
    };

    const scene = new THREE.Scene();
    // tick 里已经手动 scene.updateMatrixWorld(true) 喂给 NPR 动态量；
    // 关掉渲染器内部再遍历一遍矩阵，省掉每帧一次全骨架重复更新。
    scene.matrixWorldAutoUpdate = false;
    // 用户摆放层：模型先居中放进 modelStage，位置/旋转/缩放只作用在这一层，
    // 不破坏模型自身的居中偏移和动画绑定。
    const modelStage = new THREE.Group();
    scene.add(modelStage);
    const camera = new THREE.PerspectiveCamera(
      38,
      host.clientWidth / Math.max(1, host.clientHeight),
      0.1,
      100,
    );
    camera.position.set(0, 1.5, 3.4);

    // 中性工作室环境光（IBL），贴近参考图的明亮、柔和、低反差观感。
    const pmrem = new THREE.PMREMGenerator(renderer);
    scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;

    // 光照：参考图是明亮、柔和、偏暖中性的棚拍光。主光顶前向给形体，弱冷补光填暗部，
    // 后侧轮廓光把头发/肩部从蓝色背景里分出来。查看器真实环境由 NPR rig 喂入，这里是保守 stand-in。
    const hemi = new THREE.HemisphereLight(0xfff6ec, 0x5a6070, 0.55);
    scene.add(hemi);
    const key = new THREE.DirectionalLight(0xfff1e0, 1.25);
    key.position.set(1.5, 2.6, 3.8);
    scene.add(key);
    const fill = new THREE.DirectionalLight(0xe6eeff, 0.28);
    fill.position.set(-2.0, 1.0, -1.5);
    scene.add(fill);
    const rim = new THREE.DirectionalLight(0xdfeaff, 0.5);
    rim.position.set(-0.9, 2.2, 2.6);
    scene.add(rim);

    const controls = new OrbitControls(camera, renderer.domElement);
    controls.enableDamping = true;
    controls.dampingFactor = 0.06;
    controls.autoRotate = true;
    controls.autoRotateSpeed = 0.7;
    controls.enablePan = false;
    controls.minDistance = 1.2;
    controls.maxDistance = 6;
    controls.target.set(0, 0, 0);

    const loader = new GLTFLoader();
    let mixer: THREE.AnimationMixer | null = null;
    const clock = new THREE.Clock();
    let disposed = false;
    const loadedScenes: THREE.Object3D[] = [];
    // 查看器 NPR rig（主光随相机前向）+ 逐帧动态量回调（faceFrame / hairFrame / origin）
    const nprRig = createNprRig();
    const nprUpdaters: Array<() => void> = [];

    // ── 动画/镜头控件状态（由设置面板经 Rust 广播同步） ──
    let ctrlState: ProgramCtrl = {
      playing: true,
      speed: 1,
      autoRotate: false,
      clip: "",
      cameraRev: 0,
      posX: 0,
      posY: 0,
      rotY: 0,
      scale: 1,
    };
    let cameraRevSeen = 0;
    let currentAction: THREE.AnimationAction | null = null;
    let currentClipName = "";
    /**
     * 动作库来自 `<package>/clips/index.json`，只有“要播的那一段”才会去读它的
     * GLB。旧实现把所有 703 个兄弟 GLB 一起并发解析，光等它们就是几十秒——
     * 这是“程序壁纸加载太慢”的主因。
     */
    let clipIndex: ClipEntry[] = [];
    let idleEntry: ClipEntry | null = null;
    let wantedName = "";
    const clipCache = new Map<string, THREE.AnimationClip>();
    const clipPromiseCache = new Map<string, Promise<LoadedGltf | null>>();
    let clipIndexPromise: Promise<ClipEntry[]> | null = null;
    const loadClipIndex = (): Promise<ClipEntry[]> => {
      if (!clipIndexPromise) {
        clipIndexPromise = invoke<ClipEntry[]>("program_clips_list", { path: rawPath })
          .then((list) => (list ?? []).filter((e) => !!e.file))
          .catch((err) => {
            log(`clips index failed: ${String(err).slice(0, 120)}`);
            return [];
          });
      }
      return clipIndexPromise;
    };
    const loadClipGltf = (entry: ClipEntry): Promise<LoadedGltf | null> => {
      const hit = clipPromiseCache.get(entry.file);
      if (hit) return hit;
      const url = rootAssetUrl(rawPath, entry.file);
      const p = new Promise<LoadedGltf | null>((resolve) => {
        loader.load(url, (g) => resolve(g), undefined, () => resolve(null));
      });
      clipPromiseCache.set(entry.file, p);
      return p;
    };
    const DEFAULT_CAMERA = new THREE.Vector3(0, 0.2, 3.1);

    const findEntry = (name: string): ClipEntry | undefined =>
      name ? clipIndex.find((c) => c.name === name) : undefined;

    /** 站姿优先级（与旧版一致，只是改在 name 上判断，不需要先读动画）。 */
    const pickIdleEntry = (entries: ClipEntry[]): ClipEntry | null => {
      const calm = entries.filter((e) => !ACTION_RE.test(e.name));
      for (const re of CALM_RANKS) {
        const hit = calm.find((e) => re.test(e.name));
        if (hit) return hit;
      }
      const tier1 = calm.filter((e) => IDLE_LOOP_RE.test(e.name));
      const tier2 = calm.filter((e) => IDLE_RE.test(e.name));
      return tier1[0] ?? tier2[0] ?? null;
    };

    const playClip = (clip: THREE.AnimationClip, meta?: ClipEntry) => {
      if (!mixer) return;
      if (currentAction) {
        currentAction.stop();
        currentAction = null;
      }
      const action = mixer.clipAction(clip);
      action.reset();
      action.loop = meta?.loop ? THREE.LoopRepeat : THREE.LoopOnce;
      action.clampWhenFinished = !meta?.loop;
      action.paused = !ctrlState.playing;
      action.play();
      currentAction = action;
      currentClipName = meta?.name ?? "";
      mixer.timeScale = ctrlState.speed;
    };

    /** 按需加载并播放一段动作（同名动作只解析一次）。 */
    const playEntry = async (entry: ClipEntry | null) => {
      if (!entry || !mixer || disposed) return;
      let clip = clipCache.get(entry.file);
      if (!clip) {
        const gltf = await loadClipGltf(entry);
        if (!gltf || disposed) return;
        loadedScenes.push(gltf.scene);
        clip = gltf.animations[0];
        if (!clip) {
          log(`clip ${entry.name} has no animation`);
          return;
        }
        clipCache.set(entry.file, clip);
      }
      if (disposed) return;
      playClip(clip, entry);
      log(`clip playing=${entry.name} loop=${entry.loop ?? true}`);
    };

    const switchTo = (name: string) => {
      if (!clipIndex.length) return;
      const entry = findEntry(name) ?? idleEntry;
      if (!entry) return;
      void playEntry(entry);
    };

    const applyModelTransform = () => {
      modelStage.position.set(ctrlState.posX || 0, ctrlState.posY || 0, 0);
      modelStage.rotation.set(0, THREE.MathUtils.degToRad(ctrlState.rotY || 0), 0);
      modelStage.scale.setScalar(ctrlState.scale > 0 ? ctrlState.scale : 1);
      modelStage.updateMatrixWorld(true);
      // 动态量（face frame / hair frame / origin）依赖世界矩阵，位置一变立即刷新，
      // 不等下一次 tick 的 scene.updateMatrixWorld。
      if (nprUpdaters.length) {
        scene.updateMatrixWorld(true);
        for (const u of nprUpdaters) u();
      }
    };

    const applyProgramCtrl = (next: ProgramCtrl) => {
      if (!next) return;
      ctrlState = { ...ctrlState, ...next };
      log(
        `program ctrl playing=${ctrlState.playing} speed=${ctrlState.speed} rotate=${ctrlState.autoRotate} clip=${ctrlState.clip || "(auto)"} rev=${ctrlState.cameraRev} pos=${ctrlState.posX},${ctrlState.posY} rotY=${ctrlState.rotY} scale=${ctrlState.scale}`,
      );
      applyModelTransform();
      if (cameraRevSeen !== ctrlState.cameraRev) {
        cameraRevSeen = ctrlState.cameraRev;
        camera.position.copy(DEFAULT_CAMERA);
        controls.target.set(0, 0, 0);
        controls.update();
      }
      controls.autoRotate = ctrlState.autoRotate;
      if (mixer) {
        mixer.timeScale = ctrlState.speed;
        if (currentAction) currentAction.paused = !ctrlState.playing;
      }
      if (ctrlState.clip !== wantedName) {
        wantedName = ctrlState.clip;
        switchTo(wantedName);
      }
    };

    // 先订阅再拉快照，避免漏掉早期事件。HUD 状态与渲染状态同步镜像。
    const programEventUn = listen<ProgramCtrl>("wallpaper://program", (e) => {
      setCtrl(e.payload);
      applyProgramCtrl(e.payload);
    });
    void invoke<ProgramCtrl>("wallpaper_program_get")
      .then((c) => {
        wantedName = c.clip;
        setCtrl(c);
        applyProgramCtrl(c);
      })
      .catch(() => undefined);

    /**
     * 动作库：只读 index.json（几 KB），挑一段待机动作读它的 GLB。
     * 703 段全部载入的做法没有了——面板里的列表直接来自 index。
     */
    const setupClips = async (model: THREE.Object3D) => {
      const t0 = performance.now();
      // index 在壁纸开始抓主模型时就已经并行去读了；这里只等它（通常已就绪）。
      clipIndex = await loadClipIndex();
      if (disposed) return;
      log(`clips index=${clipIndex.length} in ${Math.round(performance.now() - t0)}ms`);
      // 供设置面板/诊断看的清单（不再触发任何 GLB 解析）。
      void invoke("wallpaper_program_clips_set", {
        clips: clipIndex.map((c) => ({
          name: c.name,
          duration: c.duration ?? 0,
          loop: c.loop ?? false,
        })),
      }).catch(() => undefined);

      idleEntry = pickIdleEntry(clipIndex);
      if (!idleEntry) {
        log("clips: no idle candidate");
        return;
      }
      mixer = new THREE.AnimationMixer(model);
      const first = findEntry(wantedName) ?? idleEntry;
      log(`idle clip=${idleEntry.name}`);
      await playEntry(first);
    };

/**
     * 把查看器 NPR 自定义着色链路应用到模型：按材质名匹配 extras，替换为
     * 自定义 ShaderMaterial，并按查看器规则异步绑定贴图通道。
     * 色彩空间：albedo / extras.srgb 名单用 SRGBColorSpace，其余私有通道 NoColorSpace；
     * LUT 图集最近邻 + 关 mipmap。未知 shader 的材质保留 GLTFLoader 默认材质。
     */
    const applyNprMaterials = (
      model: THREE.Object3D,
      map: ReturnType<typeof buildTextureMap>,
    ) => {
      // 缓存的是 Promise：同一张图被多材质/同材质多次引用时只读盘、解码一次；
      // 并发调用也能共享同一个在途请求，不会被重复发两遍。
      const bitmapCache = new Map<number, Promise<ImageBitmap | HTMLImageElement | null>>();
      const texCache = new Map<string, Promise<THREE.Texture | null>>();
      let texStarted = 0;
      let texDone = 0;
      let texLogged = false;
      const track = <T,>(p: Promise<T>): Promise<T> => {
        texStarted += 1;
        const done = () => {
          texDone += 1;
          if (!texLogged && texStarted > 0 && texDone === texStarted) {
            texLogged = true;
            log(`textures ready n=${texDone} in ${Math.round(performance.now() - mountAt)}ms`);
          }
        };
        p.then(done, done);
        return p;
      };

      const loadBitmap = (imageIndex: number) => {
        const hit = bitmapCache.get(imageIndex);
        if (hit) return hit;
        const hash = map.imageHash.get(imageIndex);
        const p: Promise<ImageBitmap | HTMLImageElement | null> = hash
          ? decodeImage(rootAssetUrl(rawPath, `textures/${hash}`)).catch((e) => {
              log(`tex img${imageIndex} decode failed: ${String(e).slice(0, 90)}`);
              return null;
            })
          : Promise.resolve(null);
        bitmapCache.set(imageIndex, p);
        return p;
      };

      const resolveImage = (
        imageIndex: number,
        srgb: boolean,
      ): Promise<THREE.Texture | null> => {
        const key = `img${imageIndex}:${srgb ? "s" : "l"}`;
        const hit = texCache.get(key);
        if (hit) return hit;
        const p = (async () => {
          const source = await loadBitmap(imageIndex);
          if (!source) return null;
          const tex = new THREE.Texture(source);
          tex.flipY = false;
          tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
          // 查看器 loadTextures：只有 albedo / extras.srgb 名单用 SRGBColorSpace；
          // 其余私有通道 NoColorSpace，否则 GPU 自动解码 + 着色器内解码双重线性化压黑布料。
          tex.colorSpace = srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
          tex.needsUpdate = true;
          return tex;
        })();
        const tracked = track(p);
        texCache.set(key, tracked);
        return tracked;
      };

      let replaced = 0;
      let overlayed = 0;
      let outlined = 0;
      let faceCount = 0;
      let hairCount = 0;
      const pendingOutlines: Array<{ parent: THREE.Object3D; mesh: THREE.SkinnedMesh }> = [];
      // 法线通道也是查看器 shader 自己重建 z：Qgbd 直接读 rg（g/alpha 掩码），
      // Qbji 读 RGBA 两套法线（xy + zw）；这里原样上传解码后的位图即可，
      // 不再做 2048² 逐像素 canvas 重写（原来的同步像素循环是加载卡顿的大头）。
      const fetchers = {
        image: resolveImage,
        normal: (imageIndex: number) => resolveImage(imageIndex, false),
      };
      scene.updateMatrixWorld(true);

      // 查找网格对应的皮肤根骨骼（glTF skin.extras.rootBone → 查看器 Qsjt 原点）
      const resolveOriginNode = (mesh: THREE.Mesh): THREE.Object3D => {
        let cur: THREE.Object3D | null = mesh;
        while (cur) {
          const rbName = map.rootBoneByMeshName.get(cur.name);
          if (rbName) {
            const node = model.getObjectByName(rbName);
            if (node) return node;
          }
          cur = cur.parent;
        }
        return mesh;
      };

      model.traverse((o) => {
        const mesh = o as THREE.Mesh;
        if (!mesh.isMesh) return;
        const mats = Array.isArray(mesh.material)
          ? (mesh.material as THREE.Material[])
          : [mesh.material as THREE.Material];
        const out: THREE.Material[] = [];
        for (const m of mats) {
          if (!m) continue;
          // 按材质名匹配 glTF extras：遍历顺序与 glTF 材质索引不保证一致。
          const ex = m.name ? map.extrasByName.get(m.name) : undefined;
          const albedoIndex = m.name ? map.matByName.get(m.name) : undefined;
          if (!ex || !ex.shader) {
            out.push(m);
            continue;
          }
          // Q8fb：面部投影阴影 overlay（查看器 Rl：平涂 + 预乘混合）
          if (ex.shader === "Q8fb") {
            const overlayMat = createNprOverlayMaterial(ex, albedoIndex, fetchers);
            out.push(overlayMat);
            mesh.renderOrder = ex.Q91f !== undefined && ex.Q91f >= 0 ? ex.Q91f : 2900;
            overlayed += 1;
            // addPreDepth：Q95a===1 的投影 overlay 追加深度预写网格（colorWrite:false，写深度做自身遮挡）
            const skd = mesh as THREE.SkinnedMesh;
            if (ex.floats?.Q95a === 1 && skd.isSkinnedMesh && mesh.parent) {
              const depthMat = new THREE.MeshBasicMaterial({
                colorWrite: false,
                depthWrite: true,
                depthTest: true,
                transparent: true,
                side: THREE.FrontSide,
                polygonOffset: true,
                polygonOffsetFactor: -1,
                polygonOffsetUnits: -1,
                stencilWrite: true,
                stencilFunc: THREE.EqualStencilFunc,
                stencilRef: overlayMat.stencilRef,
                stencilFuncMask: 4 | 16,
                stencilWriteMask: 0,
              });
              const dm = new THREE.SkinnedMesh(mesh.geometry, depthMat);
              dm.name = `${mesh.name} (depth)`;
              dm.bind(skd.skeleton, skd.bindMatrix);
              dm.renderOrder = mesh.renderOrder - 0.001;
              dm.frustumCulled = false;
              pendingOutlines.push({ parent: mesh.parent, mesh: dm });
              outlined += 1;
            }
            continue;
          }
          const family = familyOfShader(ex.shader, ex.floats ?? {});
          if (!family) {
            out.push(m);
            continue;
          }
          const geo = mesh.geometry as THREE.BufferGeometry;
          const hasTangent = !!geo.getAttribute("tangent");
          const hasUv1 = !!geo.getAttribute("uv1");
          // 脸部 SDF/emotion 坐标架（仅带 Qamu=1 + SDF 的皮肤材质）
          const face =
            family === "skin" && ex.floats?.Qamu === 1 && ex.textures?.Qmtx !== undefined && (mesh as THREE.SkinnedMesh).isSkinnedMesh
              ? buildFaceFrame(mesh as THREE.SkinnedMesh)
              : null;
          if (face) {
            nprUpdaters.push(face.update);
            faceCount += 1;
          }
          // 头发 / 头部眼睛：Qfpv = Head_Local 世界旋转矩阵
          const tn = headFrameNode(mesh);
          const useHairFrame = family === "hair" || (family === "eye" && tn !== mesh);
          const hairFrame = useHairFrame ? buildHairFrame(tn) : null;
          if (hairFrame) {
            nprUpdaters.push(hairFrame.update);
            hairCount += 1;
          }
          // Qsjt = 根骨骼世界坐标
          const origin = buildOrigin(resolveOriginNode(mesh));
          nprUpdaters.push(origin.update);

          const { material: npr } = createNprMaterial(
            {
              name: m.name ?? "",
              family,
              extras: ex,
              albedoIndex,
              source: m,
              hasMap: albedoIndex !== undefined,
              hasTangent,
              hasUv1,
              faceUniforms: face?.uniforms,
              hairFrameUniform: hairFrame?.uniform,
              originUniform: origin.uniform,
            },
            fetchers,
            nprRig,
          );
          out.push(npr);
          replaced += 1;
          // 查看器默认 outlines=true / litOutlines=true：Qfcj===1 的蒙皮网格追加反壳描边子网格。
          const skinned = mesh as THREE.SkinnedMesh;
          if (
            ex.floats?.Qfcj === 1 &&
            (!m.transparent || family === "hair" || family === "cloth") &&
            skinned.isSkinnedMesh &&
            mesh.parent
          ) {
            const { material: outlineMat } = createNprOutlineMaterial(family, ex, m, npr, nprRig);
            const om = new THREE.SkinnedMesh(mesh.geometry, outlineMat);
            om.name = `${mesh.name} (outline)`;
            om.bind(skinned.skeleton, skinned.bindMatrix);
            om.renderOrder = m.transparent ? mesh.renderOrder - 0.001 : mesh.renderOrder;
            om.frustumCulled = false;
            pendingOutlines.push({ parent: mesh.parent, mesh: om });
            outlined += 1;
          }
          if (ex.Q91f !== undefined && ex.Q91f >= 0) mesh.renderOrder = ex.Q91f;
          const channels = Object.entries(ex.textures ?? {})
            .map(([k, idx]) => `${TEX_ROLE[k] ?? k}=img${idx}`)
            .join(", ");
          log(
            `npr ${m.name} family=${family} defines=${Object.keys(npr.defines).join(",")}${channels ? ` [${channels}]` : ""}`,
          );
        }
        mesh.material = out.length === 1 ? out[0] : out;
      });
      for (const { parent, mesh: om } of pendingOutlines) parent.add(om);
      log(`npr materials replaced=${replaced} overlays=${overlayed} outlines=${outlined} face=${faceCount} hairFrame=${hairCount}`);
    };

    const onModelLoaded = (gltf: LoadedGltf, map: ReturnType<typeof buildTextureMap>) => {
      if (disposed) return;
      const model = gltf.scene;
      const box = new THREE.Box3().setFromObject(model);
      const size = box.getSize(new THREE.Vector3());
      // 目标世界高度按可用高度收紧，避免耳朵/武器顶到画面上沿。
      const targetH = size.y > 1e-5 ? 1.35 : 1;
      const scale = size.y > 1e-5 ? targetH / size.y : 1;
      // Chen 的绑定姿态正面朝 +Z（鼻/脚尖 +Z，左右眼沿 X），相机也在 +Z，
// 所以保持默认朝向即可正面面对镜头；之前再绕 Y 转 -90° 反而把角色转成侧身。
      model.rotation.y = 0;
      model.scale.setScalar(scale);
      model.updateMatrixWorld(true);
      const boxR = new THREE.Box3().setFromObject(model);
      const centerR = boxR.getCenter(new THREE.Vector3());
      // 包围盒中心对齐到原点，模型在预留出任务栏的画面内居中。
      model.position.set(-centerR.x, -centerR.y, -centerR.z);
      modelStage.add(model);
      // 模型加载前 HUD 可能已经改过摆放（或从 config 恢复了上次的修改）。
      applyModelTransform();
      loadedScenes.push(model);
      controls.target.set(0, 0, 0);
      camera.position.set(0, 0.2, 3.1);

      if (gltf.animations && gltf.animations.length > 0) {
        mixer = new THREE.AnimationMixer(model);
        playClip(gltf.animations[0]);
      }
      applyNprMaterials(model, map);
      log(`model ready in ${Math.round(performance.now() - mountAt)}ms`);
      // 趁贴图还在解码，提前并行编译 NPR 着色器程序，减轻第一帧的同步编译卡顿。
      if (typeof renderer.compileAsync === "function") {
        void renderer
          .compileAsync(scene, camera)
          .then(() => log(`shaders compiled in ${Math.round(performance.now() - mountAt)}ms`))
          .catch(() => undefined);
      }
      void setupClips(model);
    };

    const emptyMap = (): ReturnType<typeof buildTextureMap> => ({
      matByIndex: new Map(),
      matByName: new Map(),
      extrasByIndex: new Map(),
      extrasByName: new Map(),
      imageHash: new Map(),
      imageName: new Map(),
      rootBoneByMeshName: new Map(),
    });

    const onParseError = (err: unknown) => {
      log(`glb parse failed: ${String(err).slice(0, 140)}`);
      loader.load(src, (g) => onModelLoaded(g, emptyMap()), undefined, (e) => {
        log(`glb load failed: ${String(e).slice(0, 120)}`);
      });
    };

    // 动作索引和待机动作在抓 5MB 主模型的同时就并行开始读，模型解析完不再
    // 额外排队等 index.json / 待机 GLB。
    void loadClipIndex().then((entries) => {
      if (disposed || !entries.length) return;
      const idle = pickIdleEntry(entries);
      if (idle) void loadClipGltf(idle);
    });

    modelFetch
      .then((res) => res.arrayBuffer())
      .then(async (buffer) => {
        let json: GltfJson;
        let glb: Uint8Array;
        try {
          const view = new DataView(buffer);
          const jsonLen = view.getUint32(12, true);
          json = JSON.parse(
            new TextDecoder().decode(new Uint8Array(buffer, 20, jsonLen)),
          );
          glb = buildGeometryOnlyGlb(buffer);
        } catch (inlineErr) {
          onParseError(inlineErr);
          return;
        }
        const map = buildTextureMap(json);
        loader.parse(glb.buffer as ArrayBuffer, "", (g) => onModelLoaded(g, map), onParseError);
      })
      .catch((err) => log(`glb fetch failed: ${String(err).slice(0, 120)}`));

    const onResize = () => {
      const w = host.clientWidth;
      const h = Math.max(1, host.clientHeight);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setPixelRatio(pixelRatio);
      renderer.setSize(w, h);
    };
    const ro = new ResizeObserver(onResize);
    ro.observe(host);

    let raf = 0;
    let frameNo = 0;
    let shotMixerFrame = 0;
    let shotDone = false;
    // 性能自适应：每 45 帧统计一次真实帧时间（后台节流/全屏遮挡导致的超长帧不计入）。
    let perfAccum = 0;
    let perfFrames = 0;
    let perfCooldown = 0;
    let prevPerfTime = performance.now();
    const thumbCanvas = document.createElement("canvas");
    thumbCanvas.width = 384;
    thumbCanvas.height = 512;
    const thumbCtx = thumbCanvas.getContext("2d");
    const tick = () => {
      raf = requestAnimationFrame(tick);
      const rawDt = clock.getDelta();
      const dt = Math.min(rawDt, 0.1);
      mixer?.update(dt);
      // 抓帧时把动画时间复位到固定相位，避免后台节流时 90 帧累计时长不同导致待机姿态漂移。
      if (!shotDone && shotMixerFrame && frameNo === shotMixerFrame + 90) mixer?.setTime(1.6);
      if (mixer && !shotMixerFrame) shotMixerFrame = frameNo;
      controls.update();
      // 查看器 Xs.update(camera)：rig 主光跟相机 + 逐帧动态量（在渲染前更新世界矩阵）
      scene.updateMatrixWorld(true);
      if (nprUpdaters.length) {
        nprRig.update(camera);
        for (const u of nprUpdaters) u();
      }
      renderer.render(scene, camera);
      frameNo += 1;

      const now = performance.now();
      const realDt = (now - prevPerfTime) / 1000;
      prevPerfTime = now;
      if (!document.hidden && realDt > 0.004 && realDt < 0.08) {
        perfAccum += realDt;
        perfFrames += 1;
        if (perfFrames >= 45) {
          const avgMs = (perfAccum / perfFrames) * 1000;
          perfAccum = 0;
          perfFrames = 0;
          if (perfCooldown > 0) {
            perfCooldown -= 1;
          } else if (avgMs > 23 && pixelRatio > 0.66) {
            pixelRatio = Math.max(0.65, pixelRatio - 0.15);
            renderer.setPixelRatio(pixelRatio);
            renderer.setSize(host.clientWidth, Math.max(1, host.clientHeight));
            perfCooldown = 1;
            log(`perf avg=${avgMs.toFixed(1)}ms -> pixelRatio=${pixelRatio.toFixed(2)}`);
          } else if (avgMs < 15.5 && pixelRatio < dprMax - 0.01) {
            pixelRatio = Math.min(dprMax, pixelRatio + 0.1);
            renderer.setPixelRatio(pixelRatio);
            renderer.setSize(host.clientWidth, Math.max(1, host.clientHeight));
            perfCooldown = 2;
            log(`perf avg=${avgMs.toFixed(1)}ms -> pixelRatio=${pixelRatio.toFixed(2)}`);
          }
          if (frameNo % 360 < 45) log(`perf avg=${avgMs.toFixed(1)}ms pixelRatio=${pixelRatio.toFixed(2)} frames=${frameNo}`);
        }
      }
      /**
       * 预览图：等待机动作跑满 90 帧（贴图与姿态都稳定），把这真实的一帧缩成
       * 384×512 写给设置面板当缩略图。只编码小图，不再同步 toDataURL 整张 2K 画布
       *（那会卡住主线程一大拍）。
       */
      if (!shotDone && shotMixerFrame && frameNo >= shotMixerFrame + 90) {
        shotDone = true;
        try {
          const sw = renderer.domElement.width;
          const sh = renderer.domElement.height;
          if (thumbCtx && sw > 0 && sh > 0) {
            let cw: number;
            let ch: number;
            if (sw / sh > 0.75) {
              ch = sh;
              cw = sh * 0.75;
            } else {
              cw = sw;
              ch = sw / 0.75;
            }
            const sx = Math.max(0, (sw - cw) / 2);
            const sy = Math.max(0, (sh - ch) / 2);
            thumbCtx.clearRect(0, 0, thumbCanvas.width, thumbCanvas.height);
            thumbCtx.drawImage(
              renderer.domElement,
              sx,
              sy,
              Math.min(cw, sw),
              Math.min(ch, sh),
              0,
              0,
              thumbCanvas.width,
              thumbCanvas.height,
            );
            const url = thumbCanvas.toDataURL("image/png");
            if (url.length > 2048) {
              void invoke<string>("program_preview_save", { path: rawPath, dataUrl: url })
                .then((p) => log(`preview saved=${p}`))
                .catch((e) => log(`preview save failed ${String(e).slice(0, 90)}`));
            }
          }
        } catch (e) {
          log(`preview capture failed ${String(e).slice(0, 80)}`);
        }
      }
    };
    tick();

    return () => {
      disposed = true;
      void programEventUn.then((f) => f()).catch(() => undefined);
      cancelAnimationFrame(raf);
      ro.disconnect();
      controls.dispose();
      pmrem.dispose();
      for (const obj of loadedScenes) {
        obj.traverse((node) => {
          if (node instanceof THREE.Mesh) {
            node.geometry?.dispose();
            const mats = Array.isArray(node.material) ? node.material : [node.material];
            for (const m of mats) m.dispose();
          }
        });
      }
      renderer.dispose();
      if (renderer.domElement.parentNode === host) {
        host.removeChild(renderer.domElement);
      }
    };
  }, [src, rawPath]);

  return (
    <div className="pw-stage">
      {/* 控件不在这里：壁纸窗口整块 `ignore_cursor_events`（桌面要能右键/穿透），
          所以任何画在它上面的按钮都点不到。播放/动作/速度/镜头全部交给
          底部居中的 HUD 小窗口（hud.html），通过 Rust 的 ProgramCtrl 同步。 */}
      <div ref={hostRef} style={{ position: "absolute", left: 0, right: 0, top: 0, bottom: 0, pointerEvents: "auto" }} />
    </div>
  );
}
