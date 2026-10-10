// IPC contract audit: every `#[tauri::command]` / `invoke()` / serialized struct /
// emitted event is compared against the side that consumes it. Run with
//   node scripts/audit-ipc.mjs
// It reads source only — no build, no app launch — and exits 1 when a mismatch lands.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const RUST = path.join(ROOT, 'src-tauri', 'src');
const FE = path.join(ROOT, 'packages', 'app-ui', 'src');

let problems = 0;
const fail = (msg) => { problems++; console.log('  MISMATCH ' + msg); };

function walk(dir, exts) {
  const out = [];
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) out.push(...walk(p, exts));
    else if (exts.some((x) => e.name.endsWith(x))) out.push(p);
  }
  return out;
}
const rel = (p) => path.relative(ROOT, p).replace(/\\/g, '/');
const camelOf = (s) => s.replace(/_([a-z0-9])/g, (_, c) => c.toUpperCase());
const snakeOf = (s) => s.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase();

const rustFiles = walk(RUST, ['.rs']);
const feFiles = walk(FE, ['.ts', '.tsx']);
const feText = feFiles.map((f) => fs.readFileSync(f, 'utf8')).join('\n');
const readsInFe = (tok) => new RegExp(`["'.\\[\\s:]${tok}["'\\]\\s:,\\)]`).test(feText);

// --- 1. Rust commands ------------------------------------------------------
const cmds = new Map();
for (const f of rustFiles) {
  const lines = fs.readFileSync(f, 'utf8').split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    if (!/^#\[tauri::command\]/.test(lines[i])) continue;
    let j = i + 1;
    while (j < lines.length && !/(async )?fn\s+[a-z_0-9]+\s*\(/.test(lines[j])) j++;
    if (j >= lines.length) continue;
    const name = lines[j].match(/fn\s+([a-z_0-9]+)/)[1];
    const from = lines.slice(j).join('\n');
    const start = from.indexOf('(');
    const open = from.indexOf('(', start);
    let depth = 0, inner = '';
    for (let p = open; p < from.length; p++) {
      if (from[p] === '(') depth++;
      else if (from[p] === ')') { depth--; if (depth === 0) break; }
      else if (depth > 0) inner += from[p];
    }
    const parts = [];
    let buf = '', d = 0;
    for (const ch of inner) {
      if ('<(['.includes(ch)) d++;
      if (')]>'.includes(ch)) d--;
      if (ch === ',' && d === 0) { parts.push(buf); buf = ''; } else buf += ch;
    }
    if (buf.trim()) parts.push(buf);
    const params = parts
      .map((p) => p.match(/^\s*(?:mut\s+)?([a-z_0-9]+)\s*:\s*([\s\S]+)$/))
      .filter(Boolean)
      .map((m) => ({ name: m[1], type: m[2].trim().replace(/\s+/g, ' ') }))
      // context injectors are not IPC arguments
      .filter((p) => !/^(AppHandle|Window|WebviewWindow|State|Manager|tauri::)/.test(p.type))
      .filter((p) => !['app', 'window', 'webview_window', 'state', '_state', 'handle'].includes(p.name));
    const bodyStart = from.indexOf('{');
    const body = bodyStart < 0 ? '' : from.slice(bodyStart);
    cmds.set(name, { file: rel(f), line: i + 1, params, body });
  }
}

// --- 2. frontend invoke() sites -------------------------------------------
const calls = [];
for (const f of feFiles) {
  const src = fs.readFileSync(f, 'utf8');
  const re = /invoke\s*(?:<[^>]*>)?\s*\(\s*["']([a-z_0-9]+)["']/g;
  let m;
  while ((m = re.exec(src))) {
    let i = re.lastIndex;
    while (i < src.length && /[\s,]/.test(src[i])) i++;
    let keys = [], text = '';
    if (src[i] === '{') {
      let d = 0, k = i;
      for (; k < src.length; k++) {
        if (src[k] === '{') d++;
        else if (src[k] === '}') { d--; if (d === 0) break; }
      }
      text = src.slice(i + 1, k);
      let d2 = 0, b2 = '';
      const segs = [];
      for (const ch of text) {
        if ('{(['.includes(ch)) d2++;
        if (')]}'.includes(ch)) d2--;
        if (ch === ',' && d2 === 0) { segs.push(b2); b2 = ''; } else b2 += ch;
      }
      if (b2.trim()) segs.push(b2);
      for (const seg of segs) {
        const s = seg.trim();
        if (!s) continue;
        if (s.startsWith('...')) { keys.push('<spread>'); continue; }
        const km = s.match(/^["']?([A-Za-z_$0-9]+)["']?\s*(:|$)/);
        if (km) keys.push(km[1]);
      }
    } else if (src[i] !== ')') keys.push('<spread>');
    calls.push({
      file: rel(f),
      line: src.slice(0, m.index).split('\n').length,
      name: m[1],
      keys,
    });
  }
}

console.log('=== 1. invoke() targets an unregistered command ===');
for (const c of calls)
  if (!cmds.has(c.name)) fail(`${c.file}:${c.line}  invoke("${c.name}") has no #[tauri::command]`);

console.log('=== 2. argument names (Tauri looks args up as lowerCamelCase) ===');
for (const c of calls) {
  const cmd = cmds.get(c.name);
  if (!cmd) continue;
  if (c.keys.some((k) => k === '<spread>')) continue; // payload built elsewhere
  const want = cmd.params.map((p) => p.name);
  const got = c.keys.map(snakeOf);
  const extra = got.filter((g) => !want.includes(g));
  const absent = want.filter((w) => !got.includes(w) && !w.startsWith('_'));
  for (const e of extra) fail(`${c.file}:${c.line} ${c.name} sends "${e}" which is not a parameter`);
  for (const a of absent) {
    const p = cmd.params.find((x) => x.name === a);
    if (!/^Option</.test(p.type)) {
      fail(`${c.file}:${c.line} ${c.name} omits required param "${a}" (${p.type}) — the call will reject`);
      continue;
    }
    // Option<T> may legally be omitted (deserialize_option -> visit_none). It is
    // only a defect when the body then overwrites the stored value with None.
    const keepsCurrent = new RegExp(`${a}\\s*\\.\\s*unwrap_or|unwrap_or\\(\\s*current\\.${a}`).test(cmd.body);
    if (keepsCurrent) console.log(`  note: ${c.name} omits "${a}" — body keeps the stored value, intentional`);
    else fail(`${c.file}:${c.line} ${c.name} omits Option param "${a}" and the body does not keep the current value`);
  }
}

// --- 3. serialized structs -------------------------------------------------
const structs = [];
for (const f of rustFiles) {
  const lines = fs.readFileSync(f, 'utf8').split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const m = lines[i].match(/^\s*(?:pub )?(?:struct|enum)\s+([A-Z][A-Za-z0-9]*)/);
    if (!m) continue;
    let derives = '', serde = '';
    for (let k = i - 1; k >= 0 && /^\s*#/.test(lines[k]); k--) {
      const l = lines[k].trim();
      if (l.startsWith('#[derive')) derives += ' ' + l;
      if (l.includes('serde(')) serde += ' ' + l;
    }
    if (!/Serialize/.test(derives)) continue;
    const renameAll = (serde.match(/rename_all\s*=\s*"([a-zA-Z]+)"/) || [])[1] || 'none';
    const joined = lines.slice(i).join('\n');
    const start = joined.indexOf('{');
    if (start < 0) continue;
    let d = 0, body = '';
    for (let p = start; p < joined.length; p++) {
      if (joined[p] === '{') d++;
      if (joined[p] === '}') d--;
      body += joined[p];
      if (d === 0) break;
    }
    const bl = body.split('\n');
    const fields = [];
    for (let b = 0; b < bl.length; b++) {
      const fm = bl[b].match(/^\s*(?:pub\s+)?([a-z_0-9]+)\s*:/);
      if (!fm) continue;
      let attr = '';
      for (let k = b - 1; k >= 0 && /^\s*#/.test(bl[k]); k--) attr = bl[k] + ' ' + attr;
      const fr = attr.match(/rename\s*=\s*"([^"]+)"/);
      let wire = fm[1];
      if (fr) wire = fr[1];
      else if (renameAll === 'camelCase') wire = camelOf(fm[1]);
      fields.push({ rust: fm[1], wire });
    }
    if (fields.length) structs.push({ name: m[1], file: rel(f), line: i + 1, fields });
  }
}
console.log('=== 3. wire field name vs what the TS reads ===');
for (const s of structs)
  for (const f of s.fields) {
    if (!f.rust.includes('_')) continue;
    const camel = camelOf(f.rust);
    if (camel !== f.wire && readsInFe(camel) && !readsInFe(f.wire))
      fail(`${s.file}:${s.line} ${s.name}.${f.rust} ships "${f.wire}" but TS only reads "${camel}"`);
  }

// --- 4. hand-built json! keys ---------------------------------------------
const jsonKeys = new Set();
for (const f of rustFiles)
  for (const m of fs.readFileSync(f, 'utf8').matchAll(/"(?:[a-z][a-z0-9_]{2,})"(?=\s*:)/g))
    jsonKeys.add(m[0].slice(1, -1));
console.log('=== 4. json! response keys ===');
for (const k of jsonKeys) {
  if (!k.includes('_')) continue;
  if (readsInFe(camelOf(k)) && !readsInFe(k)) fail(`json key "${k}" is read by TS as "${camelOf(k)}"`);
}

// --- 5. emit vs listen ----------------------------------------------------
const emitted = new Map(); // event name -> [files]
for (const f of rustFiles) {
  const src = fs.readFileSync(f, 'utf8');
  for (const m of src.matchAll(/\.emit\(\s*"([^"]+)"/g)) {
    if (!emitted.has(m[1])) emitted.set(m[1], []);
    emitted.get(m[1]).push(rel(f));
  }
  for (const m of src.matchAll(/\.emit_(?:to|filter)\(\s*[^,]+,\s*"([^"]+)"/g)) {
    if (!emitted.has(m[1])) emitted.set(m[1], []);
    emitted.get(m[1]).push(rel(f));
  }
  for (const m of src.matchAll(/EVENT_([A-Z_]+)\s*:\s*&?"([^"]+)"/g)) {
    if (!emitted.has(m[2])) emitted.set(m[2], []);
    emitted.get(m[2]).push(rel(f));
  }
}
const listened = new Map();
for (const f of feFiles) {
  const src = fs.readFileSync(f, 'utf8');
  for (const m of src.matchAll(/\.?listen(?:<[^>]*>)?\s*\(\s*["']([^"']+)["']/g)) {
    if (!listened.has(m[1])) listened.set(m[1], []);
    listened.get(m[1]).push(rel(f) + ':' + src.slice(0, m.index).split('\n').length);
  }
}
console.log('=== 5. events ===');
for (const [ev, sites] of listened)
  if (!emitted.has(ev)) fail(`TS listens "${ev}" at ${sites.join(', ')} but Rust never emits it`);
for (const [ev, sites] of emitted)
  if (!listened.has(ev)) console.log(`  note: "${ev}" emitted at ${sites[0]} has no TS listener (native-only?)`);

console.log(
  `\nscanned ${cmds.size} commands, ${calls.length} invoke sites, ${structs.length} serialized structs, ` +
  `${emitted.size} emitted / ${listened.size} listened events`,
);
console.log(problems ? `${problems} mismatch(es)` : 'no mismatches');
process.exit(problems ? 1 : 0);
