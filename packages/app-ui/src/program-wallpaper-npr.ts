/**
 * 查看器 NPR 自定义着色链路（阶段 B，完整版）。
 *
 * 对照 fan 站查看器反推代码（CpRXILXf.js）逐函数移植：
 *  - 生成 defines：la()（含 Qczv 头发高光、Qa2j 布料高光、Qpbv 饱和提升、Qtvs 发际线、HAS_MATCAP 等）
 *  - 装配 uniforms：ca() = rig.uniforms + cut(Hr) + Vi + da + pa + ma + Qa + ya + Ni(hair) + wa + ga + frame + va + fa + ua
 *  - 贴图门控：vr()（只绑定被 floats 打开的通道）
 *  - 色彩空间：albedo 与 extras.srgb 命中项 SRGBColorSpace，其余私有通道 NoColorSpace
 *  - LUT（Qtvf）最近邻 + 关 mipmap
 *  - rig：主光随相机前向（Yr 方位 10°/最低仰角 32°），逐帧更新
 *  - 逐帧动态量：faceFrame（Qwsf/Q5cn/Qeld）、hairFrame（Qfpv=Head_Local 旋转矩阵）、origin（Qsjt=根骨骼世界坐标）
 *  - Q8fb overlay：MeshBasicMaterial 平涂 + 预乘混合（Rl）
 */
import * as THREE from "three";
import vertRaw from "./program-wallpaper-shader/viewer-main.vert?raw";
import fragRaw from "./program-wallpaper-shader/viewer-main.frag?raw";
import outlineVertRaw from "./program-wallpaper-shader/viewer-outline.vert?raw";
import outlineFragRaw from "./program-wallpaper-shader/viewer-outline.frag?raw";

/** 顶点 shader 运行时补丁（与 .tmp-shot/preview/npr.html 验证通过版本一致）。 */
function patchVertex(raw: string): string {
  let s = raw;
  s = s.replace(
    /#ifdef Qmcu\s*attribute vec4 tangent;varying vec4 Qrog;\s*#endif/,
    "attribute vec4 tangent;varying vec4 Qrog;",
  );
  s = s.replace(
    "vec4 Qsfn=modelMatrix*vec4(transformed,1.0);",
    "Qrog=vec4(0.0,0.0,0.0,1.0);vec4 Qsfn=modelMatrix*vec4(transformed,1.0);",
  );
  return s;
}

/** 片元 shader 运行时补丁。 */
function patchFragment(raw: string): string {
  let s = raw;
  // Keep the analytic fallback of `#ifdef Q118 … #else … #endif` blocks:
  // dropping the whole block removed the `Qq0m` declaration that normal cloth
  // reflections still reference, which broke the fragment shader on several
  // six-star outfits (Yvonne, Camille, Typhoeus, Liino…).
  s = s.replace(
    /#ifdef Q118\s*\n(?:(?!#endif)[\s\S])*?#else\s*\n((?:(?!#endif)[\s\S])*?)#endif\s*\n?/g,
    (_m, elseBody: string) => elseBody,
  );
  s = s.replace(/#ifdef Q118[\s\S]*?#endif\s*\n?/g, "");
  s = s.replace(/#if defined\(Q118\)[\s\S]*?#endif\s*\n?/g, "");
  s = s.replace(/#include <cube_uv_reflection_fragment>\s*\n?/g, "");
  s = s.replace(/#ifdef Qmcu\s*varying vec4 Qrog;\s*#endif/, "varying vec4 Qrog;");
  return s;
}

export const NPR_VERTEX_SHADER = patchVertex(vertRaw);
export const NPR_FRAGMENT_SHADER = patchFragment(fragRaw);

export type NprExtras = {
  shader?: string;
  floats?: Record<string, number>;
  colors?: Record<string, number[]>;
  textures?: Record<string, number>;
  srgb?: string[];
  keywords?: string[];
  /** 贴图平铺/偏移：[repeatX, repeatY, offsetX, offsetY]（查看器 st 字段）。 */
  st?: Record<string, number[]>;
};

export type NprTextureFetchers = {
  /**
   * 通用贴图通道：srgb=true 用 SRGBColorSpace，否则 NoColorSpace。
   * 同一图片可能在不同角色下以不同色彩空间被引用，实现侧需按 (index, srgb) 分开缓存。
   */
  image: (imageIndex: number, srgb: boolean) => Promise<THREE.Texture | null>;
  /** 私有法线（N=Qzd7 / HN=Qkij）：rg 存 xy，z = sqrt(1-r²-g²) 重建，NoColorSpace。 */
  normal: (imageIndex: number) => Promise<THREE.Texture | null>;
};

export type NprMaterialInput = {
  /** glTF 材质名（仅日志用）。 */
  name: string;
  /** 材质族：skin / hair / cloth / eye。 */
  family: "skin" | "hair" | "cloth" | "eye";
  extras: NprExtras;
  /** glTF baseColorTexture 的图片索引（反照率）。 */
  albedoIndex?: number;
  /** 原 glTF 材质（side / blending / alphaTest / opacity / depthWrite 等沿用）。 */
  source: THREE.Material;
  /** 原材质是否带 baseColorTexture（Qhc6）。 */
  hasMap: boolean;
  /** 几何是否带 tangent 属性（Q39o/Q1o2/Qmcu 门控）。 */
  hasTangent: boolean;
  /** 几何是否带 uv1 属性（Qnes 门控）。 */
  hasUv1: boolean;
  /** faceFrame 的 Qwsf/Q5cn/Qeld（仅 face 皮肤材质传入，其余用默认前向/右向）。 */
  faceUniforms?: Record<string, THREE.IUniform>;
  /** hairFrame 的 Qfpv（hair 族与位于头部的 eye 材质）。 */
  hairFrameUniform?: THREE.IUniform<THREE.Matrix3>;
  /** 根骨骼世界坐标 Qsjt。 */
  originUniform?: THREE.IUniform<THREE.Vector3>;
};

/** 查看器 la() 的「布料通用特征」门控列表与允许子集。 */
const CLOTH_FEATURES = [
  "Q6lo",
  "Qpnn",
  "Q5di",
  "Qqly",
  "Qmsj",
  "Qpgd",
  "Qbgu",
  "Qn7l",
  "Q8z5",
  "Q9ch",
  "Qrqu",
];

/** sRGB→线性（查看器 wt()）。 */
function toLin(v: number): number {
  return v <= 0.04045 ? v / 12.92 : v < 1 ? Math.pow((v + 0.055) / 1.055, 2.4) : Math.pow(v, 2.2);
}

function linColor(colors: Record<string, number[]> | undefined, key: string, def: [number, number, number]): THREE.Color {
  const a = colors?.[key] ?? def;
  return new THREE.Color(toLin(a[0]), toLin(a[1]), toLin(a[2]));
}

function rawColor(colors: Record<string, number[]> | undefined, key: string, def: [number, number, number]): THREE.Color {
  const a = colors?.[key] ?? def;
  return new THREE.Color(a[0], a[1], a[2]);
}

function vec4From(arr: number[] | undefined, def: [number, number, number, number]): THREE.Vector4 {
  const a = arr ?? def;
  return new THREE.Vector4(a[0] ?? 0, a[1] ?? 0, a[2] ?? 0, a[3] ?? 1);
}

const DEF_TIME: THREE.IUniform<number> = { value: 1 };

/** 查看器 rig 默认光照参数（N / Lt / gn / vn）。 */
const RIG_N = {
  azimuth: 10,
  minElevation: 32,
  intensity: 0.9,
  color: [1, 1, 1] as [number, number, number],
  ambient: [0.725, 0.725, 0.725] as [number, number, number],
  shadowTint: [0.878, 0.93, 1.122] as [number, number, number],
  skinTint: [1.187, 0.927, 0.813] as [number, number, number],
  shadowLift: -0.4,
  skinSpec: 0.8,
  clothSpec: 0.8,
  mainIntensity: 2,
};

/**
 * 查看器主光方向计算（Yr）：相机前向 + 方位偏置，仰角不低于 32°。
 */
function lightDirFromForward(f: THREE.Vector3, azimuthDeg: number, minElDeg: number, out: THREE.Vector3): void {
  const i = -f.x;
  const az = (Math.atan2(i, f.z) * 180) / Math.PI + azimuthDeg;
  const el = (Math.asin(Math.max(-1, Math.min(1, -f.y))) * 180) / Math.PI;
  const a = Math.max(minElDeg, el);
  const l = (az * Math.PI) / 180;
  const c = (a * Math.PI) / 180;
  out.set(Math.sin(l) * Math.cos(c), Math.sin(c), -Math.cos(l) * Math.cos(c));
}

export type NprRig = {
  uniforms: Record<string, THREE.IUniform>;
  cut: Record<string, THREE.IUniform>;
  update: (camera: THREE.Camera) => void;
};

/** 查看器 Kr（rig）+ Hr（cut）默认值。所有材质共享同一批 {value} 对象引用。 */
export function createNprRig(): NprRig {
  const arr16 = () => Array.from({ length: 16 }, () => new THREE.Vector4());
  const uniforms: Record<string, THREE.IUniform> = {
    // kr() 动态灯阵列
    Qnxy: { value: 0 },
    Qdcf: { value: arr16() },
    Qaoz: { value: arr16() },
    Qt14: { value: arr16() },
    Qmn5: { value: arr16() },
    Q6b8: { value: arr16() },
    // Ei() 自阴影
    Qdk3: { value: null },
    Qkbm: { value: new THREE.Matrix4() },
    Qbz7: { value: new THREE.Vector3(0, 1, 0) },
    Q5tw: { value: new THREE.Vector2() },
    Qjd8: { value: new THREE.Vector4(1, 1, 1, 1) },
    // Kr 主光/环境
    Qwtg: { value: new THREE.Vector3(0.35, 0.7, 1).normalize() },
    Qjf5: { value: new THREE.Color(1, 1, 1).multiplyScalar(RIG_N.intensity) },
    Ql7q: { value: new THREE.Color(1, 1, 1).multiplyScalar(0.25) },
    Q38g: { value: 0.3 },
    Qukm: { value: 0.5 },
    Qrgw: { value: new THREE.Color(0, 0, 0) },
    uSkinShadowTint: { value: new THREE.Color(0, 0, 0) },
    Qpg7: { value: new THREE.Color(0, 0, 0) },
    Qx57: { value: 0 },
    Q5jt: { value: 0 },
    Qeyn: { value: 0 },
    Qbp1: { value: RIG_N.mainIntensity },
    Qz36: { value: null },
    Qse7: { value: 0 },
    Q6cx: { value: new THREE.Color(0, 0, 0) },
    Qeat: { value: 0 },
    Qspm: { value: new THREE.Vector2(0, 0) },
  };
  // Hr()：cut 默认值
  const cut: Record<string, THREE.IUniform> = {
    Qnv2: { value: 0 },
    Qtky: { value: new THREE.Vector3() },
    Qvqb: { value: 0 },
    Qs6l: { value: 0 },
    Quxd: { value: null },
    Qbct: { value: new THREE.Vector4(1, 1, 0, 0) },
    Qsbt: { value: 1 },
    Qp9f: { value: 0 },
    Q9qv: { value: new THREE.Color(0, 0, 0) },
  };
  const dir = new THREE.Vector3();
  const update = (camera: THREE.Camera) => {
    camera.getWorldDirection(dir);
    lightDirFromForward(dir, RIG_N.azimuth, RIG_N.minElevation, uniforms.Qwtg.value as THREE.Vector3);
    uniforms.Qse7.value = Math.atan2(-dir.x, -dir.z);
    (uniforms.Qwtg.value as THREE.Vector3).normalize();
    (uniforms.Qjf5.value as THREE.Color).setRGB(...RIG_N.color).multiplyScalar(RIG_N.intensity);
    (uniforms.Qrgw.value as THREE.Color).setRGB(...RIG_N.shadowTint);
    (uniforms.uSkinShadowTint.value as THREE.Color).setRGB(...RIG_N.skinTint);
    (uniforms.Qpg7.value as THREE.Color).setRGB(...RIG_N.ambient).multiplyScalar(RIG_N.intensity);
    uniforms.Qx57.value = RIG_N.shadowLift;
    uniforms.Q5jt.value = RIG_N.skinSpec;
    uniforms.Qeyn.value = RIG_N.clothSpec;
    uniforms.Qbp1.value = RIG_N.mainIntensity;
  };
  update(new THREE.PerspectiveCamera());
  return { uniforms, cut, update };
}

/** 查看器 gr()：shader 混淆值 → 族。 */
export function familyOfShader(shader: string | undefined, floats: Record<string, number> = {}): "skin" | "hair" | "cloth" | "eye" | null {
  if (shader === "Qebg") return "skin";
  if (shader === "Qktu") return "hair";
  if (shader === "Qpgh") return "cloth";
  if (shader === "Qxkp") {
    const isIris = floats.Qyaa === 1;
    if (isIris) return "eye";
    if (floats.Qyaa !== 1 && floats.Qmnj !== 1 && floats.Q40d === 1) return "eye";
  }
  return null;
}

/** 查看器 Tn()：找头部局部节点（Head_Local / Root）。 */
export function headFrameNode(mesh: THREE.Object3D): THREE.Object3D {
  const sm = mesh as THREE.SkinnedMesh;
  let e: THREE.Object3D | null =
    (sm.isSkinnedMesh ? sm.skeleton.bones[0] : mesh.parent) ?? null;
  const bip = /^Bip001(_\d+)?$/;
  while (e && !e.children.some((s) => bip.test(s.name))) e = e.parent;
  if (!e) return mesh;
  // BFS 查找 Head_Local
  const headLocal = /^Head_Local(_\d+)?$/;
  const queue: THREE.Object3D[] = [e];
  while (queue.length) {
    const cur = queue.shift() as THREE.Object3D;
    if (headLocal.test(cur.name)) return cur;
    queue.push(...cur.children);
  }
  if (/^Root(_\d+)?$/.test(e.name)) return e;
  return mesh;
}

/** 查看器 faceFrame()：从待机姿态几何 + 主导头骨权重求脸部前向/右向（头部局部空间）。 */
export function buildFaceFrame(mesh: THREE.SkinnedMesh): {
  uniforms: Record<string, THREE.IUniform>;
  update: () => void;
} | null {
  const geo = mesh.geometry as THREE.BufferGeometry;
  const pos = geo.getAttribute("position");
  const nor = geo.getAttribute("normal");
  const uv = geo.getAttribute("uv");
  const sw = geo.getAttribute("skinWeight");
  const si = geo.getAttribute("skinIndex");
  if (!pos || !nor || !uv || !sw || !si) return null;
  const c = new THREE.Vector3();
  const u = new THREE.Vector3();
  const f = new THREE.Vector3();
  let h = 0;
  let p = 0;
  const weights = new Map<number, number>();
  const tmp = new THREE.Vector3();
  for (let i = 0; i < pos.count; i++) {
    const E = uv.getX(i);
    const C = uv.getY(i);
    for (let W = 0; W < 4; W++) {
      const q = si.getComponent(i, W);
      weights.set(q, (weights.get(q) ?? 0) + sw.getComponent(i, W));
    }
    if (E < 0.2 || E > 0.8 || C < 0.25 || C > 0.7) continue;
    tmp.fromBufferAttribute(pos, i);
    if (E < 0.4) {
      c.add(tmp);
      h++;
    } else if (E > 0.6) {
      u.add(tmp);
      p++;
    } else {
      f.add(tmp.fromBufferAttribute(nor, i));
    }
  }
  if (h === 0 || p === 0 || f.lengthSq() === 0) return null;
  const top = [...weights.entries()].sort((a, b) => b[1] - a[1])[0][0];
  const w = mesh.skeleton.bones[top];
  if (!w) return null;
  let y: THREE.Object3D = w;
  while (y.parent && !/head/i.test(y.name)) y = y.parent;
  if (!/head/i.test(y.name)) y = w;
  w.updateWorldMatrix(true, false);
  y.updateWorldMatrix(true, false);
  const g = w.matrixWorld.clone().multiply(mesh.skeleton.boneInverses[top]).multiply(mesh.bindMatrix);
  const x = y.matrixWorld.clone().invert();
  const k = f.transformDirection(g).transformDirection(x);
  const M = u
    .divideScalar(p)
    .sub(c.divideScalar(h))
    .transformDirection(g)
    .transformDirection(x);
  M.addScaledVector(k, -M.dot(k)).normalize();
  const qwsf: THREE.IUniform = { value: k.clone() };
  const q5cn: THREE.IUniform = { value: M.clone() };
  const qeld: THREE.IUniform = { value: new THREE.Vector3() };
  const update = () => {
    // 调用方在每帧 updater 之前已执行 scene.updateMatrixWorld(true)；
    // 这里不再重复向上 updateWorldMatrix（骨骼层级深，重复遍历很浪费）。
    (qwsf.value as THREE.Vector3).copy(k).transformDirection(y.matrixWorld);
    (q5cn.value as THREE.Vector3).copy(M).transformDirection(y.matrixWorld);
    (qeld.value as THREE.Vector3).setFromMatrixPosition(y.matrixWorld);
  };
  update();
  return { uniforms: { Qwsf: qwsf, Q5cn: q5cn, Qeld: qeld }, update };
}

/** 查看器 hairFrame()/Cn()：节点世界旋转矩阵（mat3）写入 Qfpv，逐帧更新。 */
export function buildHairFrame(node: THREE.Object3D): {
  uniform: THREE.IUniform<THREE.Matrix3>;
  update: () => void;
} {
  const uniform: THREE.IUniform<THREE.Matrix3> = { value: new THREE.Matrix3() };
  const m4 = new THREE.Matrix4();
  const update = () => {
    uniform.value.setFromMatrix4(m4.extractRotation(node.matrixWorld));
  };
  update();
  return { uniform, update };
}

/** 查看器 origin()/Rn()：根骨骼（glTF skin.extras.rootBone）世界坐标写入 Qsjt，逐帧更新。 */
export function buildOrigin(node: THREE.Object3D): {
  uniform: THREE.IUniform<THREE.Vector3>;
  update: () => void;
} {
  const uniform: THREE.IUniform<THREE.Vector3> = { value: new THREE.Vector3() };
  const update = () => {
    uniform.value.setFromMatrixPosition(node.matrixWorld);
  };
  update();
  return { uniform, update };
}

export type NprMaterialResult = {
  material: THREE.ShaderMaterial;
  /** 材质自身不改 uniforms，逐帧更新由调用方保存的 update 回调负责。 */
};

/**
 * 按查看器 la()/ca()/vr() 的规则，为一个 glTF 材质构造 NPR ShaderMaterial。
 * 贴图异步绑定（先用 null 采样，解码完成后写入 uniform 自动生效）。
 */
export function createNprMaterial(
  input: NprMaterialInput,
  fetchers: NprTextureFetchers,
  rig: NprRig,
): NprMaterialResult {
  const {
    family,
    extras,
    albedoIndex,
    source,
    hasMap,
    hasTangent,
    hasUv1,
    faceUniforms,
    hairFrameUniform,
    originUniform,
  } = input;
  const tex = extras.textures ?? {};
  const colors = extras.colors ?? {};
  const c = extras.floats ?? {};
  const st = extras.st ?? {};

  // ───── la()：defines（t=saturationLift 默认 true；hairShine 默认 true 另加 Qczv）─────
  const defines: Record<string, string> = {};
  const add = (k: string) => {
    defines[k] = "";
  };
  add(family === "skin" ? "Qkjp" : family === "hair" ? "Q8g4" : family === "cloth" ? "Qw55" : "Qih1");
  if (c.Q40d === 1) add("Qigr");
  if (family === "hair" && !("Qigr" in defines)) add("Qq9p");
  if (c.Q8vz === 1 && tex.Qwcx !== undefined) add("Q4f1");
  if (c.Qqvq === 1 && tex.Qy3l !== undefined) {
    add("Qvvr");
    if (family === "cloth" || family === "hair") add("Qjrh");
  }
  const face = family === "skin" && c.Qamu === 1 && tex.Qmtx !== undefined;
  if (face) add("Qasm");
  if (face && tex.Q3kk !== undefined) add("Qacq");
  if (face && tex.Q0g0 !== undefined) add("Qs9l");
  if (c.Qmg6 === 1 && tex.Qtvf !== undefined) add("Qsfa"); // 1024x32 = 32² 图集
  const clothFeat = CLOTH_FEATURES.filter((k) => (c[k] ?? 0) !== 0);
  const genCloth = family === "cloth" && clothFeat.every((k) => k === "Q6lo" || k === "Q5di");
  if (genCloth && !("Qigr" in defines)) add("Qtfs");
  if (genCloth) {
    add("Qa2j");
    if ((c.Q5di ?? 0) !== 0) add("Qsuu");
  }
  if (genCloth && c.Qmnj === 1) add("Qped");
  if (family === "cloth" && c.Qhyr === 1 && tex.Q58x !== undefined) add("Qyb9");
  if (family === "cloth" && c.Qiex === 1 && tex.Q588 !== undefined) add("Qszw");
  if (c.Qy70 === 1) add("Qmc3");
  if (family === "hair" && tex.Q4nk !== undefined) add("Qtvs");
  if (family === "eye" && c.Qyaa === 1) add("Qe5p");
  if (family === "eye" && c.Qyaa === 1 && c.Qmnj === 1 && tex.Qaai !== undefined) add("HAS_MATCAP");
  if (family === "cloth" && c.Qbvv === 1 && tex.Q9u6 !== undefined) add("Qmby");
  if (family === "cloth" && c.Q6lo === 1) add("Q0ap");
  if (family === "cloth" && c.Qrqu === 1 && tex.Quty !== undefined && hasUv1) add("Qnes");
  if (c.Qrko === 1 && (family !== "skin" || tex.Qy8b !== undefined)) {
    add(family === "skin" ? "Q42s" : family === "hair" ? "Qeks" : family === "cloth" ? "Qjs1" : "Quih");
  }
  if (source.transparent && c.Qena === 1) add("Qmij");
  if ((c.Qnti ?? 0) > 0.5) add("Qco9");
  if (hasMap) add("Qhc6");
  if (source.alphaTest > 0) add("Qcn3");
  if (source.transparent) add("Qmij");
  // saturationLift = true（查看器默认）
  if (("Qigr" in defines || "Qq9p" in defines) && (family === "cloth" || family === "hair" || family === "skin")) {
    add("Qpbv");
  }
  if (hasTangent && tex.Qzd7 !== undefined) add("Q39o");
  if (hasTangent && family === "hair" && tex.Qkij !== undefined) add("Q1o2");
  if (hasTangent && ("HAS_MATCAP" in defines || "Q39o" in defines || family === "hair")) add("Qmcu");
  // hairShine = true（查看器默认）
  if (family === "hair") add("Qczv");

  // ───── ca()：uniforms ─────
  const srcColor = colors.Qq2o ? linColor(colors, "Qq2o", [1, 1, 1]) : ((source as THREE.MeshBasicMaterial).color?.clone() ?? new THREE.Color(1, 1, 1));
  const srcAlpha = colors.Qq2o?.[3] ?? 1;
  const skinTint = family === "skin" ? rig.uniforms.uSkinShadowTint : rig.uniforms.Qrgw;

  const uniforms: Record<string, THREE.IUniform> = {
    ...rig.uniforms,
    ...rig.cut,
    // Vi(source)
    Qj7a: { value: null },
    Q9dl: { value: srcColor },
    Qd76: { value: source.opacity * srcAlpha },
    Qjsh: { value: source.alphaTest },
    // da()
    Qhxe: {
      value:
        (family === "cloth" || family === "hair") && c.Qqvq === 1
          ? new THREE.Vector4(1, 1, 1, 1)
          : new THREE.Vector4(toLin(c.Qcrw ?? 0), c.Qj88 ?? 1, 1, c.Qove ?? 0.5),
    },
    // pa()
    Q3od: { value: c.Qena ?? 0 },
    Qvhg: { value: null },
    Qmf6: { value: linColor(colors, "Qea8", [0, 0, 0]).multiplyScalar(c.Qz4u ?? 1) },
    Qua9: { value: null },
    Q70n: { value: vec4From(st.Q588, [1, 1, 0, 0]) },
    Qay2: { value: linColor(colors, "Qcjt", [0, 0, 0]) },
    Qiir: { value: c.Qffu ?? 0.5 },
    Qu12: { value: c.Qzbe ?? 3 },
    // ma()
    Qb3y: { value: null },
    Q0bn: { value: vec4From(st.Q9u6, [1, 1, 0, 0]) },
    Qf5v: { value: c.Qy8x ?? 1 },
    Qkfx: { value: null },
    Qkyj: { value: linColor(colors, "Qpsy", [1, 1, 1]) },
    Qof1: { value: linColor(colors, "Q37u", [1, 1, 1]) },
    // Qa()
    Qf1x: { value: linColor(colors, "Q1l9", [1, 1, 1]) },
    Q35c: {
      value: new THREE.Vector4(
        linColor(colors, "Qpya", [0, 0, 0]).r,
        linColor(colors, "Qpya", [0, 0, 0]).g,
        linColor(colors, "Qpya", [0, 0, 0]).b,
        colors.Qpya?.[3] ?? 1,
      ),
    },
    Q1ae: { value: new THREE.Vector2(c.Qxl9 ?? 0, c.Q26k ?? 0.9) },
    // ya()
    Q6s8: { value: null },
    Qof2: { value: null },
    Q514: { value: null },
    Qgmp: { value: null },
    Qqm5: { value: null },
    Qqej: { value: null },
    Qfcs: { value: 0 },
    Qg60: { value: c.Queh ?? 0.5 },
    Qcd0: { value: c.Q7u8 ?? 1 },
    Qfuh: { value: c.Qj88 ?? 1 },
    Q23g: { value: c.Ql17 ?? 0 },
    // Ni() hair
    Qt65: { value: null },
    Qkud: { value: 0 },
    // wa()
    Q5kq: { value: new THREE.Vector4(c.Q6zv ?? 0.5, c.Qp1t ?? 0.5, c.Quo5 ?? 1, c.Qp5x ?? 1) },
    Q7ek: {
      value: new THREE.Vector4(
        linColor(colors, "Qnsb", [0, 0, 0]).r,
        linColor(colors, "Qnsb", [0, 0, 0]).g,
        linColor(colors, "Qnsb", [0, 0, 0]).b,
        Math.trunc(200 * Math.max(1 - (c.Qwtn ?? 0), 0)),
      ),
    },
    Qzs4: { value: -(c.Qjyo ?? 0) },
    Q1dd: { value: null },
    Q50i: { value: vec4From(st.Q4nk, [1, 1, 0, 0]) },
    Qdex: { value: new THREE.Vector4(c.Qy3e ?? 1, c.Qt59 ?? 0, c.Qoi8 ?? 0.5, c.Qv90 ?? 1) },
    Qwp6: { value: new THREE.Vector2(Math.trunc(200 * Math.max(1 - (c.Q1hg ?? 1), 0)), c.Qck6 ?? 1) },
    Qfpv: hairFrameUniform ?? { value: new THREE.Matrix3() },
    // ga()
    Qrgw: skinTint,
    Qrxm: { value: family === "skin" ? 0 : 1 },
    Qt44: { value: (c.Qngu ?? 0) * 2 - 1 },
    Qx3x: { value: linColor(colors, "Qdng", [1, 1, 1]) },
    Qdc6: { value: c.Qw8e ?? 1 },
    Qlgi: { value: c.Qhiy ?? 1 },
    Qli6: { value: null },
    Qb5q: {
      value: new THREE.Vector2(...((colors.Qoc9 ?? [0, 0]).slice(0, 2) as [number, number])),
    },
    // faceFrame / 默认前向
    Qwsf: faceUniforms?.Qwsf ?? { value: new THREE.Vector3(0, 0, 1) },
    Q5cn: faceUniforms?.Q5cn ?? { value: new THREE.Vector3(1, 0, 0) },
    Qeld: faceUniforms?.Qeld ?? { value: new THREE.Vector3(0, 0, 0) },
    // va()
    Q6e7: { value: rawColor(colors, "Qbro", [1, 1, 1]) },
    Qaax: { value: rawColor(colors, "Q0ds", [1, 1, 1]) },
    Qa63: { value: c.Q7b1 ?? 1 },
    Qkac: { value: c.Qffu ?? 0 },
    Qga0: { value: null },
    Q3dd: {
      value: new THREE.Vector4(
        rawColor(colors, "Qt8d", [0, 0, 0]).r,
        rawColor(colors, "Qt8d", [0, 0, 0]).g,
        rawColor(colors, "Qt8d", [0, 0, 0]).b,
        colors.Qt8d?.[3] ?? 1,
      ),
    },
    // fa()
    Qy4q: { value: linColor(colors, "Qrlt", [1, 1, 1]) },
    Q814: { value: linColor(colors, "Qair", [1, 1, 1]) },
    Q836: { value: linColor(colors, "Qylk", [1, 1, 1]) },
    Qkmh: { value: linColor(colors, "Qe0t", [1, 1, 1]) },
    Qn1m: { value: linColor(colors, "Q7hq", [1, 1, 1]) },
    Q0n7: { value: linColor(colors, "Qfha", [1, 1, 1]) },
    Qnnb: { value: null },
    Qnni: {
      value: new THREE.Vector4(
        linColor(colors, "Qh8v", [1, 1, 1]).r,
        linColor(colors, "Qh8v", [1, 1, 1]).g,
        linColor(colors, "Qh8v", [1, 1, 1]).b,
        colors.Qh8v?.[3] ?? 1,
      ),
    },
    Q741: { value: new THREE.Vector4(c.Q7nk ?? 0.2, c.Qlf4 ?? 0, c.Qtv9 ?? 0, c.Qph2 ?? 0.5) },
    Qe63: { value: new THREE.Vector4(c.Qfw9 ?? 0, c.Qahp ?? 0, c.Qa55 ?? 0, c.Qlxs ?? 0) },
    Ql5k: { value: c.Qqeh ?? 0.7 },
    // ua()
    Q0qz: { value: new THREE.Vector3(c.Qq2v ?? 1, c.Q2xb ?? 1, c.Q1dk ?? 1) },
    Qdh0: { value: vec4From(colors.Qo3u, [1, 1, 1, 0]) },
    Qmil: { value: linColor(colors, "Q0af", [1, 1, 1]).multiplyScalar(c.Qliu ?? 4) },
    Qtoe: { value: c.Q0k7 ?? 0.35 },
    // ha()
    Qgbd: { value: null },
    Qbji: { value: null },
    Qvb1: { value: c.Q8oz ?? 1 },
    Q8lc: { value: c.Q0cm ?? 1 },
    // 原点（根骨骼世界坐标）
    Qsjt: originUniform ?? { value: new THREE.Vector3() },
    Qtsk: DEF_TIME,
  };

  const mat = new THREE.ShaderMaterial({
    uniforms,
    defines,
    vertexShader: NPR_VERTEX_SHADER,
    fragmentShader: NPR_FRAGMENT_SHADER,
  });
  // 查看器 WebGLRenderer 为 NoToneMapping；应用渲染器开了 ACES，不关会被 tonemapping_fragment 洗灰。
  mat.toneMapped = false;
  // Oa(source)：沿用原材质渲染状态
  mat.side = source.side;
  mat.transparent = source.transparent;
  mat.blending = source.blending;
  mat.blendSrc = source.blendSrc;
  mat.blendDst = source.blendDst;
  mat.blendEquation = source.blendEquation;
  mat.depthWrite = source.depthWrite;
  mat.depthTest = source.depthTest;
  mat.depthFunc = source.depthFunc;
  mat.stencilWrite = source.stencilWrite;
  mat.stencilRef = source.stencilRef;
  mat.stencilFunc = source.stencilFunc;
  mat.stencilFuncMask = source.stencilFuncMask;
  mat.stencilWriteMask = source.stencilWriteMask;
  mat.stencilFail = source.stencilFail;
  mat.stencilZFail = source.stencilZFail;
  mat.stencilZPass = source.stencilZPass;

  // 查看器 Xs：不透明主材质写 stencil 位，供面部投影 overlay（Q8fb）按位等值测试。
  // Al()：skin=oo|ue(36)；cloth=Qkif??36；eye=Qkif??36|16(52)；hair=36|2|(Qr2m===1?1:0)，写掩码 Rt&~Mt(39)；
  // 其余写掩码 Rt=55；Q91f>=2900 时 ref=0。
  if (!source.transparent) {
    const q91f = (extras as unknown as { Q91f?: number }).Q91f;
    let mask = 0;
    let writeMask = 55;
    if (!(q91f !== undefined && q91f >= 2900)) {
      const base = 32 | 4;
      switch (family) {
        case "skin":
          mask = base;
          break;
        case "cloth":
          mask = c.Qkif ?? base;
          break;
        case "eye":
          mask = c.Qkif ?? (base | 16);
          break;
        case "hair":
          mask = base | 2 | (c.Qr2m === 1 ? 1 : 0);
          writeMask = 55 & ~16;
          break;
      }
    }
    mat.stencilWrite = true;
    mat.stencilFunc = THREE.AlwaysStencilFunc;
    mat.stencilRef = mask;
    mat.stencilWriteMask = writeMask;
    mat.stencilFail = THREE.KeepStencilOp;
    mat.stencilZFail = THREE.KeepStencilOp;
    mat.stencilZPass = THREE.ReplaceStencilOp;
  }

  // ───── loadTextures：按 vr() 门控绑定；全部通道并发拉取，不再逐张 await 串行 ─────
  const srgbSet = new Set(extras.srgb ?? []);
  const srgbOf = (k: string) => srgbSet.has(k);

  const jobs: Array<Promise<void>> = [];
  const img = (key: string, slot: string) => {
    const idx = tex[key];
    if (idx === undefined) return;
    jobs.push(
      fetchers.image(idx, srgbOf(key)).then(
        (t) => {
          uniforms[slot].value = t;
        },
        () => undefined,
      ),
    );
  };
  if (albedoIndex !== undefined) {
    jobs.push(
      fetchers.image(albedoIndex, true).then(
        (t) => {
          uniforms.Qj7a.value = t;
        },
        () => undefined,
      ),
    );
  }
  if (c.Q40d === 1) img("Qlc8", "Q6s8");
  if (c.Q8vz === 1) img("Qwcx", "Qof2");
  if (c.Qqvq === 1) img("Qy3l", "Q514");
  if (c.Qmg6 === 1 && tex.Qtvf !== undefined) {
    jobs.push(
      fetchers.image(tex.Qtvf, srgbOf("Qtvf")).then(
        (t) => {
          if (!t) return;
          t.minFilter = THREE.NearestFilter;
          t.magFilter = THREE.NearestFilter;
          t.generateMipmaps = false;
          t.needsUpdate = true;
          const h = (t.image as { height?: number } | undefined)?.height;
          if (h) uniforms.Qfcs.value = h;
          uniforms.Qqej.value = t;
        },
        () => undefined,
      ),
    );
  }
  if (family === "skin" && c.Qamu === 1) {
    img("Qmtx", "Qgmp");
    img("Q3kk", "Qqm5");
    img("Q0g0", "Qli6");
  }
  if (family === "skin" && c.Qrko === 1 && tex.Qy8b !== undefined) {
    img("Qy8b", "Qnnb");
  }
  if (family === "cloth") {
    if (c.Qhyr === 1) img("Q58x", "Qvhg");
    if (c.Qiex === 1) img("Q588", "Qua9");
    if (c.Qbvv === 1) img("Q9u6", "Qb3y");
    if (c.Qrqu === 1 && hasUv1) img("Quty", "Qkfx");
  }
  if (family === "cloth" || family === "skin" || family === "hair") {
    if (tex.Qzd7 !== undefined) {
      jobs.push(
        fetchers.normal(tex.Qzd7).then(
          (t) => {
            uniforms.Qgbd.value = t;
          },
          () => undefined,
        ),
      );
    }
  }
  if (family === "hair") {
    if (tex.Qkij !== undefined) {
      jobs.push(
        fetchers.normal(tex.Qkij).then(
          (t) => {
            uniforms.Qbji.value = t;
          },
          () => undefined,
        ),
      );
    }
    if (tex.Q4nk !== undefined) {
      jobs.push(
        fetchers.image(tex.Q4nk, srgbOf("Q4nk")).then(
          (t) => {
            uniforms.Q1dd.value = t;
          },
          () => undefined,
        ),
      );
    }
  }
  if (family === "eye" && c.Qmnj === 1 && tex.Qaai !== undefined) {
    img("Qaai", "Qga0");
  }
  if (jobs.length) void Promise.all(jobs).catch(() => undefined);

  return { material: mat };
}

/** 查看器 Rl()：Q8fb 面部投影阴影 overlay（平涂 + 预乘混合）。 */
export function createNprOverlayMaterial(
  extras: NprExtras,
  albedoIndex: number | undefined,
  fetchers: NprTextureFetchers,
): THREE.MeshBasicMaterial {
  const f = extras.floats ?? {};
  const q = extras.colors?.Qq2o ?? [1, 1, 1, 1];
  const material = new THREE.MeshBasicMaterial({
    color: new THREE.Color().setRGB(q[0], q[1], q[2], THREE.SRGBColorSpace),
    opacity: (q[3] ?? 1) * (q[3] ?? 1),
    transparent: true,
    depthWrite: false,
    depthTest: true,
    side: THREE.FrontSide,
    blending: THREE.CustomBlending,
    blendEquation: THREE.AddEquation,
    blendSrc: THREE.ZeroFactor,
    blendDst: THREE.SrcColorFactor,
    polygonOffset: true,
    polygonOffsetFactor: -1,
    // Q95a===1（hairshadow）会被 addPreDepth 添加深度预写网格，原 overlay 的 units 再 -=4
    polygonOffsetUnits: f.Q95a === 1 ? -5 : -1,
    // Rl()：stencil 等值测试，仅落在主材质写入的对应 skin/eye 位区域
    stencilWrite: true,
    stencilFunc: THREE.EqualStencilFunc,
    stencilRef: f.Q1qk ?? 4,
    stencilFuncMask: 4 | 16 | (f.Qk37 === 1 ? 0 : 2),
    stencilWriteMask: 0,
  });
  material.toneMapped = false;
  material.defines = { Qsj5: "" };
  material.onBeforeCompile = (shader) => {
    shader.fragmentShader = shader.fragmentShader
      .replace(
        "#include <alphamap_fragment>",
        `#ifdef USE_ALPHAMAP
diffuseColor.a*=texture2D(alphaMap,vAlphaMapUv).r;
#endif`,
      )
      .replace(
        "#include <colorspace_fragment>",
        `gl_FragColor=vec4(mix(vec3(1.0),gl_FragColor.rgb,gl_FragColor.a),1.0);
#include <colorspace_fragment>`,
      );
  };
  if (f.Qb4x === 1 && albedoIndex !== undefined) {
    void fetchers.image(albedoIndex, false).then((t) => {
      if (!t) return;
      const alpha = t.clone();
      alpha.colorSpace = THREE.NoColorSpace;
      alpha.needsUpdate = true;
      material.alphaMap = alpha;
      material.needsUpdate = true;
    });
  }
  return material;
}

/** 查看器默认值：litOutlines = true，描边网格由 addOutline 为 Qfcj===1 的蒙皮网格生成。 */
const OUTLINE_SHARED_UNIFORMS = [
  "Q6s8",
  "Qqej",
  "Qfcs",
  "Qg60",
  "Qcd0",
  "Qrgw",
  "Qx3x",
  "Qdc6",
  "Qlgi",
  "Qqm5",
  "Qwsf",
  "Q5cn",
];

export type NprOutlineMaterial = {
  material: THREE.ShaderMaterial;
  /** 供外部创建 SkinnedMesh / 设置 renderOrder / 调整每帧视口尺寸。 */
  uniforms: Record<string, THREE.IUniform>;
};

/**
 * 查看器 Xs.addOutline：反壳描边（BackSide 沿法线外扩）。
 * defines 拷贝规则：Ui(source) 基础三件 + [族 define, Qigr, Qq9p, Qsfa, Qacq, Qpbv] ∪ {Q3wj(litOutlines)} ∪ na 命中项；
 * uniforms：rig + cut + Vi(source 共享) + 描边参数 + 主材质共享通道（ba 列表）。
 */
export function createNprOutlineMaterial(
  family: "skin" | "hair" | "cloth" | "eye",
  extras: NprExtras,
  source: THREE.Material,
  main: THREE.ShaderMaterial,
  rig: NprRig,
): NprOutlineMaterial {
  const c = extras.floats ?? {};
  const colors = extras.colors ?? {};
  const mainDef = main.defines ?? {};
  const mainU = main.uniforms;
  const defines: Record<string, string> = {};
  // Ui(source)
  if (mainDef.Qhc6 !== undefined) defines.Qhc6 = "";
  if (mainDef.Qcn3 !== undefined) defines.Qcn3 = "";
  if (mainDef.Qmij !== undefined) defines.Qmij = "";
  // An(features)：Chen 的 Qfcj 材质均有 Q40d===1 或属 hair 族
  const u = c.Q40d === 1 || family === "hair";
  if (u) {
    const famDef = family === "skin" ? "Qkjp" : family === "hair" ? "Q8g4" : family === "cloth" ? "Qw55" : "Qih1";
    for (const q of [famDef, "Qigr", "Qq9p", "Qsfa", "Qacq", "Qpbv"]) {
      if (mainDef[q] !== undefined) defines[q] = "";
    }
    defines.Q3wj = ""; // litOutlines（查看器默认 true）
  }
  for (const q of ["Qjs1", "Qeks"]) {
    if (mainDef[q] !== undefined) defines[q] = "";
  }

  const uniforms: Record<string, THREE.IUniform> = {
    ...rig.uniforms,
    ...rig.cut,
    // Vi(source)：与主材质共享，保证 Qj7a 异步绑定后描边同步生效
    Qj7a: mainU.Qj7a,
    Q9dl: mainU.Q9dl,
    Qd76: mainU.Qd76,
    Qjsh: mainU.Qjsh,
    Qvwp: { value: null },
    Qnhj: { value: c.Qs6f ?? 0.5 },
    Qfn0: { value: c.Q83f ?? 0 },
    Q0f4: { value: new THREE.Vector2(1, 1) },
    Qy82: { value: c.Q2m7 ?? 0.5 },
    Qbgh: { value: (c.Qtl8 ?? 1) * 1.9 },
    Q3od: { value: c.Qena ?? 0 },
    Qh16: { value: linColor(colors, "Qbpv", [1, 1, 1]) },
    Qsjt: mainU.Qsjt,
    Qy4q: mainU.Qy4q,
    Q814: mainU.Q814,
    Q836: mainU.Q836,
    Qkmh: mainU.Qkmh,
    Qn1m: mainU.Qn1m,
  };
  if (family === "hair") {
    uniforms.Qt65 = { value: null };
    uniforms.Qkud = { value: 0 };
  }
  if (u) {
    for (const q of OUTLINE_SHARED_UNIFORMS) {
      if (mainU[q]) uniforms[q] = mainU[q];
    }
  }

  const material = new THREE.ShaderMaterial({
    uniforms,
    defines,
    vertexShader: outlineVertRaw,
    fragmentShader: outlineFragRaw,
    side: THREE.BackSide,
  });
  material.toneMapped = false;
  if (family === "hair") {
    material.depthFunc = THREE.LessDepth;
  }
  if (source.transparent) {
    material.transparent = true;
    material.blending = source.blending;
    material.blendSrc = source.blendSrc;
    material.blendDst = source.blendDst;
    material.blendEquation = source.blendEquation;
    material.premultipliedAlpha = source.premultipliedAlpha;
    material.depthFunc = THREE.LessDepth;
    material.depthWrite = c.Qero !== 0;
  } else if (source.alphaTest > 0) {
    material.alphaToCoverage = true;
  }
  material.onBeforeRender = (renderer) => {
    renderer.getDrawingBufferSize(uniforms.Q0f4.value as THREE.Vector2);
  };
  return { material, uniforms };
}