// Warfarin Studio model fetcher — local program-wallpaper asset mirror.
//
// Pulls selected GLB models (plus shared buffers/textures and optional clip
// animation bins) from the fan viewer into a local folder that NextDesktop's
// Three.js wallpaper can render offline.
//
// Layout mirrored from the site:
//   models/<hash>.glb              main model (GLB)
//   textures/<hash>                shared buffer / image blob (extensionless,
//                                  matching the GLB's internal relative URI)
//   data/<hash>.json               clip descriptor list
//   clips/<hash>.glb               optional clip animation bin
//   clips/index.json               flattened clip manifest
//   manifest.json                  per-model summary
//
// Usage examples:
//   node scripts/fetch-warfarin.mjs --match rabbit --out ./programs
//   node scripts/fetch-warfarin.mjs --id anm_5077_rabbit01 --out ./programs
//   node scripts/fetch-warfarin.mjs --match slug --limit 3 --no-clips
//
// Legal note: these are extracted game assets hosted by a non-official fan
// site. Keep the mirror local for personal use; do NOT bundle fetched models
// into the NextDesktop installer or redistribute them.

import { mkdir, readFile, stat, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const ASSET_BASE =
  "https://assets.warfarin.wiki/studio/c0727135872664fd4c33eabd73c925dd";
const CATALOG_URL = `${ASSET_BASE}/data/catalog-v8.json`;
const HEADERS = {
  "User-Agent":
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) NextDesktop/0.1 (local mirror)",
  Referer: "https://studio.warfarin.wiki/",
  Origin: "https://studio.warfarin.wiki",
};

function parseArgs(argv) {
  const args = {
    out: path.join(ROOT, "programs"),
    match: [],
    id: [],
    limit: 0,
    includeClips: true,
    dryRun: false,
    catalogCache: "",
    curatedClips: false,
    cnNames: "",
  };
  for (let i = 2; i < argv.length; i++) {
    const a = argv[i];
    switch (a) {
      case "--out":
        args.out = path.resolve(argv[++i]);
        break;
      case "--curated-clips":
        // Only download the viewer's featured menu states plus standing/idle loops.
        args.curatedClips = true;
        break;
      case "--cn-names":
        args.cnNames = path.resolve(argv[++i]);
        break;
      case "--match":
        args.match.push(argv[++i].toLowerCase());
        break;
      case "--id":
        args.id.push(argv[++i]);
        break;
      case "--limit":
        args.limit = Number(argv[++i]);
        break;
      case "--no-clips":
        args.includeClips = false;
        break;
      case "--dry-run":
        args.dryRun = true;
        break;
      case "--catalog":
        args.catalogCache = path.resolve(argv[++i]);
        break;
      default:
        throw new Error(`Unknown argument: ${a}`);
    }
  }
  return args;
}

function safeId(id) {
  return id.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
}

async function fetchJson(url) {
  const res = await fetch(url, { headers: HEADERS });
  if (!res.ok) throw new Error(`GET ${url} -> ${res.status}`);
  return res.json();
}

async function fetchBuffer(url, expectedSize) {
  const res = await fetch(url, { headers: HEADERS });
  if (!res.ok) throw new Error(`GET ${url} -> ${res.status}`);
  const buf = Buffer.from(await res.arrayBuffer());
  if (expectedSize && buf.length !== expectedSize) {
    console.warn(
      `  ! size mismatch ${path.basename(url)}: got ${buf.length}, expected ${expectedSize}`,
    );
  }
  return buf;
}

async function saveIfMissing(file, buf, expectedSize) {
  try {
    const s = await stat(file);
    if (!expectedSize || s.size === expectedSize) return false;
  } catch {
    /* missing -> download */
  }
  await mkdir(path.dirname(file), { recursive: true });
  await writeFile(file, buf);
  return true;
}

/** Skip the network entirely when a mirror of the right size is already on disk. */
async function fetchToFile(url, file, expectedSize) {
  try {
    const s = await stat(file);
    if (expectedSize ? s.size === expectedSize : s.size > 0) return "exists";
  } catch {
    /* missing -> download */
  }
  const buf = await fetchBuffer(url, expectedSize);
  await mkdir(path.dirname(file), { recursive: true });
  await writeFile(file, buf);
  return "saved";
}

async function runPool(items, limit, worker) {
  let next = 0;
  let done = 0;
  const run = async () => {
    while (next < items.length) {
      const i = next++;
      try {
        await worker(items[i], i);
      } catch (err) {
        console.warn(`  ! ${err.message}`);
      }
      done += 1;
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, run));
  return done;
}

async function loadCatalog(args) {
  const cache = args.catalogCache || path.join(args.out, ".catalog-v8.json");
  try {
    const raw = await readFile(cache, "utf8");
    return JSON.parse(raw);
  } catch {
    console.log(`Fetching catalog ${CATALOG_URL}`);
    const catalog = await fetchJson(CATALOG_URL);
    await mkdir(path.dirname(cache), { recursive: true });
    await writeFile(cache, JSON.stringify(catalog));
    return catalog;
  }
}

function selectEntries(catalog, args) {
  const entries = Object.entries(catalog.models || {});
  let picked = entries.filter(([id, e]) => {
    if (args.id.length) return args.id.includes(id);
    if (!args.match.length) return false;
    const name = String(e.name || "").toLowerCase();
    return args.match.some((m) => name.includes(m) || id.toLowerCase().includes(m));
  });
  if (args.limit > 0) picked = picked.slice(0, args.limit);
  return picked;
}

async function downloadModel(id, entry, args) {
  const dir = path.join(args.out, safeId(id));
  const model = entry.model || {};
  const glbFile = model.glb ? path.join(dir, "models", path.basename(model.glb).replace(/\.bin$/, ".glb")) : null;

  if (glbFile && model.glb) {
    const expected = model.bytes ? model.bytes[model.glb] : undefined;
    const r = await fetchToFile(`${ASSET_BASE}/models/${model.glb}`, glbFile, expected);
    console.log(`  model ${r} ${path.relative(args.out, glbFile)}`);
  }

  // Shared buffers / images referenced by the GLB. Keys already carry a `.bin`
  // suffix; local files are saved extensionless to match the GLB's internal
  // relative URIs (`../textures/<hash>`).
  const bytes = model.bytes || {};
  const assets = Object.entries(bytes).filter(([file]) => file !== model.glb);
  let savedAssets = 0;
  await runPool(assets, 8, async ([file, size]) => {
    const hash = file.replace(/\.bin$/, "");
    const texFile = path.join(dir, "textures", hash);
    const r = await fetchToFile(`${ASSET_BASE}/textures/${file}`, texFile, size);
    if (r === "saved") savedAssets += 1;
  });
  console.log(`  textures ${savedAssets} new / ${assets.length} total`);

  let clips = [];
  let menuStates = null;
  if (args.includeClips && (entry.clips || entry.menu)) {
    const clipJson = await fetchJson(`${ASSET_BASE}/data/${entry.clips}`);
    const clipJsonFile = path.join(dir, "data", entry.clips);
    await saveIfMissing(clipJsonFile, Buffer.from(JSON.stringify(clipJson)));

    let allClips = Array.isArray(clipJson) ? clipJson : Object.values(clipJson);
    if (args.curatedClips) {
      // Mirror what the studio viewer puts in its featured/menu states, plus the
      // looping idle/relax clips the wallpaper needs to stand still naturally.
      let menu = null;
      if (entry.menu) {
        try {
          menu = await fetchJson(`${ASSET_BASE}/data/${entry.menu}`);
          const menuFile = path.join(dir, "data", entry.menu);
          await saveIfMissing(menuFile, Buffer.from(JSON.stringify(menu)));
        } catch (err) {
          console.warn(`  ! menu ${entry.menu}: ${err.message}`);
        }
      }
      const menuFiles = new Set();
      const stateLabels = {};
      if (menu && menu.states) {
        for (const [key, st] of Object.entries(menu.states)) {
          if (st && st.clip) {
            menuFiles.add(st.clip);
            if (!stateLabels[st.clip]) stateLabels[st.clip] = key;
          }
        }
      }
      const IDLE_RE =
        /(?:idle_loop|relax_loop|ui_relax_loop|dialog_state_idle_loop|uiteam_idle_0[1-4]|standwall_loop|breath_loop)$/i;
      const picked = new Map();
      for (const clip of allClips) {
        if (!clip.file) continue;
        const name = String(clip.name || "");
        const isMenu = menuFiles.has(clip.file);
        const isIdle =
          IDLE_RE.test(name) && !/talk|nod|shake|avoid|bump|turn|jump/i.test(name);
        if (isMenu || isIdle) picked.set(clip.file, { ...clip, featured: isMenu });
      }
      allClips = [...picked.values()];
      menuStates = Object.fromEntries(
        Object.entries(stateLabels).map(([file, state]) => [file, state]),
      );
      console.log(`  curated clips ${allClips.length}/${Object.keys(clipJson).length}`);
    }

    const index = [];
    const okClip = new Array(allClips.length).fill(false);
    let savedClips = 0;
    await runPool(
      allClips.map((clip, i) => ({ clip, i })),
      8,
      async ({ clip, i }) => {
        if (!clip.file) return;
        const clipName = path.basename(clip.file).replace(/\.bin$/, ".glb");
        const clipFile = path.join(dir, "clips", clipName);
        const r = await fetchToFile(`${ASSET_BASE}/clips/${clip.file}`, clipFile, clip.bytes);
        if (r === "saved") savedClips += 1;
        okClip[i] = true;
      },
    );
    for (let i = 0; i < allClips.length; i++) {
      if (!okClip[i]) continue;
      const clip = allClips[i];
      const clipName = path.basename(clip.file).replace(/\.bin$/, ".glb");
      const stateKey = menuStates && menuStates[clip.file];
      index.push({
        file: `clips/${clipName}`,
        name: clip.name,
        duration: clip.duration,
        loop: !!clip.loop,
        ...(stateKey ? { featured: true, state: stateKey } : {}),
      });
    }
    const missingClips = allClips.length - index.length;
    if (missingClips > 0) console.warn(`  ! ${missingClips} clip(s) failed`);
    clips = allClips.filter((_, i) => okClip[i]);
    await writeFile(path.join(dir, "clips", "index.json"), JSON.stringify(index, null, 2));
    console.log(`  clips ${savedClips} new / ${index.length} indexed`);
  }

  const displayName = (args.cnMap && args.cnMap[id]) || entry.name || id;
  await writeFile(
    path.join(dir, "manifest.json"),
    JSON.stringify(
      {
        id,
        name: entry.name,
        displayName,
        glb: glbFile ? path.relative(dir, glbFile) : null,
        clips,
        fetchedAt: new Date().toISOString(),
      },
      null,
      2,
    ),
  );
  return dir;
}

async function main() {
  const args = parseArgs(process.argv);
  if (args.cnNames) {
    try {
      args.cnMap = JSON.parse(await readFile(args.cnNames, "utf8"));
    } catch (err) {
      console.warn(`  ! cn names ${args.cnNames}: ${err.message}`);
    }
  }
  const catalog = await loadCatalog(args);
  const picked = selectEntries(catalog, args);

  if (!picked.length) {
    console.log("No models matched. Pass --match <name> or --id <id>.");
    process.exit(0);
  }

  console.log(`Selected ${picked.length} model(s):`);
  for (const [id, entry] of picked) console.log(`  - ${id}  ${entry.name || ""}`);

  if (args.dryRun) return;

  let ok = 0;
  for (const [id, entry] of picked) {
    try {
      await downloadModel(id, entry, args);
      ok += 1;
    } catch (err) {
      console.error(`  ! failed ${id}: ${err.message}`);
    }
  }
  console.log(`Done: ${ok}/${picked.length} mirrored to ${args.out}`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
