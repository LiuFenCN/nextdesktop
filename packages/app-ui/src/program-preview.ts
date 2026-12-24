// Offscreen previews for program (3D) wallpapers.
//
// A `.glb` has no thumbnail provider in Explorer, so `generate_thumb_blocking`
// gave up on it and the settings grid showed a grey "3D" tile — the "程序壁纸
// 怎么没预览图" report. The renderer that draws the wallpaper itself is far too
// heavy to boot inside the settings page, but a plain PBR pass with the same
// camera framing is enough for a 384×512 card: textures and silhouette read
// correctly, and the result is cached on disk so it costs one render per file.
import * as THREE from "three";
import { convertFileSrc } from "@tauri-apps/api/core";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";

const WIDTH = 384;
const HEIGHT = 512;

let queue: Promise<unknown> = Promise.resolve();

/**
 * Render the first frame of a GLB and return it as a `data:image/png;base64,…`
 * URL. Serialized: one WebGL context and one multi-MB parse at a time.
 */
export function renderProgramPreview(rawPath: string): Promise<string | null> {
  const run = () => renderOnce(rawPath);
  const next = queue.then(run, run);
  // Keep the chain alive even if this render throws.
  queue = next.catch(() => undefined);
  return next;
}

async function renderOnce(rawPath: string): Promise<string | null> {
  let renderer: THREE.WebGLRenderer | null = null;
  try {
    renderer = new THREE.WebGLRenderer({
      antialias: true,
      alpha: true,
      preserveDrawingBuffer: true,
    });
    renderer.setPixelRatio(1);
    renderer.setSize(WIDTH, HEIGHT, false);
    renderer.setClearColor(0x000000, 0);
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.1;

    const scene = new THREE.Scene();
    const pmrem = new THREE.PMREMGenerator(renderer);
    scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;

    const hemi = new THREE.HemisphereLight(0xfff6ec, 0x5a6070, 0.6);
    scene.add(hemi);
    const key = new THREE.DirectionalLight(0xfff1e0, 1.3);
    key.position.set(1.5, 2.6, 3.8);
    scene.add(key);
    const fill = new THREE.DirectionalLight(0xe6eeff, 0.32);
    fill.position.set(-2.0, 1.0, -1.5);
    scene.add(fill);

    const camera = new THREE.PerspectiveCamera(38, WIDTH / HEIGHT, 0.1, 100);

    const loader = new GLTFLoader();
    const gltf = await loader.loadAsync(convertFileSrc(rawPath));
    const model = gltf.scene;

    const box = new THREE.Box3().setFromObject(model);
    const size = box.getSize(new THREE.Vector3());
    const target = 1.35;
    const scale = size.y > 1e-5 ? target / size.y : 1;
    // Same convention as the wallpaper: the bind pose already faces +Z (camera).
    model.rotation.y = 0;
    model.scale.setScalar(scale);
    model.updateMatrixWorld(true);
    const boxR = new THREE.Box3().setFromObject(model);
    const center = boxR.getCenter(new THREE.Vector3());
    model.position.set(-center.x, -center.y, -center.z);
    scene.add(model);
    camera.position.set(0, 0.16, 3.0);
    camera.lookAt(0, 0, 0);

    renderer.render(scene, camera);
    const url = renderer.domElement.toDataURL("image/png");

    model.traverse((node) => {
      if (node instanceof THREE.Mesh) {
        node.geometry?.dispose();
        const mats = Array.isArray(node.material) ? node.material : [node.material];
        for (const m of mats) m.dispose();
      }
    });
    pmrem.dispose();
    return url.startsWith("data:image/png") ? url : null;
  } catch {
    return null;
  } finally {
    renderer?.dispose();
    renderer?.forceContextLoss();
  }
}