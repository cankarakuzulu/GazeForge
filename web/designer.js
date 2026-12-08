import { Viewer, MODES, MODE_INDEX, LIGHT_PRESETS, MAX_LIGHTS, LAYOUTS, vertexNormals } from "./viewer.js";
import { ViewCube, elementName, elementDir, yawPitch } from "./cube.js";
import { createWizards } from "./wizard.js";
import { tr, loadLocale, applyDom, readable } from "./i18n.js";

const params = new URLSearchParams(location.search);
let store = params.get("store");
const opt = (k) => params.get(k) || undefined;
const $ = (id) => document.getElementById(id);

function offline(on) {
  let bar = document.getElementById("gf-offline");
  if (!on) { bar?.remove(); return; }
  if (bar) return;
  bar = document.createElement("div");
  bar.id = "gf-offline";
  bar.setAttribute("role", "alert");
  const text = document.createElement("span");
  text.textContent = tr("designer.offline", { host: location.host });
  const retry = document.createElement("button");
  retry.textContent = tr("designer.offline_retry");
  retry.addEventListener("click", () => fetch("/v1/commands").then(() => offline(false)).catch(() => {}));
  bar.append(text, retry);
  document.body.append(bar);
}

async function api(name, input) {
  let r;
  try {
    r = await fetch(`/v1/${name}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(input) });
  } catch (e) {
    offline(true);
    throw e;
  }
  offline(false);
  const env = await r.json();
  if (!env.ok) {
    const e = new Error(`${name}: ${env.error?.message || r.status}`);
    Object.assign(e, { code: env.error?.code, details: env.error?.details, hint: env.error?.hint, plain: env.error?.message });
    throw e;
  }
  return env.result;
}

const bytesOf = (b64) => {
  const s = atob(b64);
  const u = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) u[i] = s.charCodeAt(i);
  return u.buffer;
};
const decodeF32 = (b64) => new Float32Array(bytesOf(b64));
const decodeU32 = (b64) => new Uint32Array(bytesOf(b64));

const D = {
  targets: [], index: new Map(), w: null, w0: null, start: {}, macros: null, macroW: {}, macroW0: {}, macroDelta: {}, macroSamples: {}, macroSampling: null, macroFallback: [], anchorKeys: {},
  base: {}, kernel: 0, wasm: null, n: 0, tri: 0, settled: null, preview: null, settleCount: 0, settling: false,
  stats: { frames: [], used: [], intervals: [], settles: [], errors: [], flips: [] }, measure: params.get("measure") === "1",
  dirty: false, pendingSettle: 0, lastSent: null, hooks: { beforeFrame: null },
  history: { done: [], undone: [], limit: 300 }, pickHandlers: [], poses: new Map(), listeners: [], panelDefs: [], panels: [], optWriters: [],
  link: true, refSource: "start", extraStart: new Map(), extraSnap: new Map(), extraNeutral: new Map(), neutralQueued: false, lastTarget: -1, lastPick: null, tab: "shape", preset: "studio", theme: "dark",
  panelHooks: new Map(),
  grid: null, gridPromise: null, probe: null, probeMode: false, probeListeners: [], pinListeners: [], eyeListeners: [], eyeLooks: new Map(), eyeBaseKey: null,
  skinListeners: [], skinStatus: { state: "none" }, skinHave: null, skinBusy: false, skinAgain: false,
  wearLookErrors: new Map(), wearLookListeners: [], wearAutoColours: new Map(),
  project: { name: null, doc: null, active: 0, savedSig: null, dirty: false, autosaved: false, saving: false, leaving: false, autosaves: 0, recovered: false, slotShared: false, slotLock: null },
};
window.gfDesigner = D;
let V = null;
let gl = null;

const SHORTCUTS = [
  ["Ctrl+Z", "undo"], ["Ctrl+Y / Ctrl+Shift+Z", "redo"], ["F", "frame_the_head_active_view"], ["Shift+F", "frame_the_selection_last_slider_"],
  ["double-click", "set_the_orbit_pivot_on_the_surfa"], ["left drag", "orbit"], ["right / middle / Shift+left drag", "pan"],
  ["wheel", "zoom_alt_wheel_moves_clip_plane_"], ["O or 5", "perspective_orthographic_matched"], ["1 / Shift+1", "front_back_view"],
  ["3 / Shift+3", "left_right_side_view"], ["7 / Shift+7", "top_bottom_view"], ["9", "three_quarter_view"],
  ["Home", "home_view_of_the_active_viewport"], ["view cube", "top_right_of_each_viewport_click"], ["[ / ]", "narrower_wider_field_of_view_fra"],
  ["L", "layout_single_side_by_side_quad"], ["N", "next_viewport"], ["M / Shift+M", "next_previous_render_mode"],
  [", / .", "coarser_finer_level_of_detail"], ["W", "wireframe_overlay"], ["X", "hidden_edges_through_the_surface"], ["P", "vertex_points"],
  ["B", "back_face_highlight"], ["E", "seams_and_boundary_edges"], ["C", "clip_plane_1_on_off"], ["G", "light_gizmo"],
  ["H / Alt+H", "hide_the_head_show_everything"], ["I", "isolate_the_head"], ["K / Shift+K", "png_of_the_active_view_the_whole"],
  ["T", "face_grid_cells_fixed_to_the_top"], ["R", "millimetre_grid_axis_aligned_ort"], ["Q / Alt+click", "probe_mode_a_click_shows_the_add"],
  ["J", "go_to_an_address_a_cell_dense_n_"], ["Ctrl+N / Ctrl+O", "new_open_project"], ["Ctrl+S / Ctrl+Shift+S", "save_save_the_project_as"],
  ["D", "dark_light_interface"], ["?", "this_help"], ["Esc", "close_the_help"],
];
D.shortcuts = SHORTCUTS;

function setStatus(kind, text) {
  const el = $("status");
  el.className = `status ${kind}`;
  el.textContent = text;
  $("label").textContent = kind === "preview" ? tr("designer.preview_hint") : "";
}

function toast(text) {
  const el = $("toast");
  el.textContent = text;
  el.classList.add("on");
  clearTimeout(D.toastTimer);
  D.toastTimer = setTimeout(() => el.classList.remove("on"), 2200);
}

const SKEY = "gazeforge.designer.v1";
function loadSettings() { try { return JSON.parse(localStorage.getItem(SKEY) || "{}") || {}; } catch { return {}; } }
function saveSettings() {
  clearTimeout(D.saveTimer);
  D.saveTimer = setTimeout(() => {
    try {
      const { hiddenRegions, box, ...opts } = V.opts;
      localStorage.setItem(SKEY, JSON.stringify({ opts, layout: V.layout, vp: V.vp, link: D.link, refSource: D.refSource, tab: D.tab, preset: D.preset, theme: D.theme,
        cams: V.cams.map((c) => ({ fov: c.goal.fov, ortho: c.ortho })) }));
    } catch {}
  }, 300);
}
function applySettings(s) {
  if (!s || typeof s !== "object") return;
  const o = s.opts || {};
  for (const k of Object.keys(V.opts)) {
    if (k === "hiddenRegions" || k === "box" || o[k] === undefined) continue;
    if (k === "lights" && Array.isArray(o.lights)) o.lights.slice(0, MAX_LIGHTS).forEach((l, i) => Object.assign(V.opts.lights[i], l));
    else if (k === "clip" && Array.isArray(o.clip)) o.clip.slice(0, 3).forEach((c, i) => Object.assign(V.opts.clip[i], c));
    else if (k === "heat" && typeof o.heat === "object") Object.assign(V.opts.heat, o.heat);
    else if (typeof o[k] === typeof V.opts[k]) V.opts[k] = o[k];
  }
  if (LAYOUTS[s.layout]) V.layout = s.layout;
  if (Array.isArray(s.vp)) s.vp.slice(0, 4).forEach((x, i) => { if (MODES[x?.mode]) V.vp[i].mode = x.mode; if (Number.isInteger(x?.lod)) V.vp[i].lod = x.lod; });
  if (Array.isArray(s.cams)) s.cams.slice(0, 4).forEach((c, i) => { if (c && Number.isFinite(c.fov)) V.cams[i].set({ fov: c.fov, ortho: !!c.ortho }, true); });
  if (typeof s.link === "boolean") D.link = s.link;
  if (["start", "neutral", "snapshot"].includes(s.refSource)) D.refSource = s.refSource;
  if (typeof s.tab === "string") D.tab = s.tab;
  if (typeof s.preset === "string") D.preset = s.preset;
  if (s.theme === "light" || s.theme === "dark") setTheme(s.theme, false);
}

function setTheme(name, save = true) {
  D.theme = name === "light" ? "light" : "dark";
  document.documentElement.dataset.theme = D.theme;
  const use = $("theme-btn")?.querySelector("use");
  if (use) use.setAttribute("href", D.theme === "light" ? "#i-sun" : "#i-moon");
  if (V) request(false);
  if (save && V) saveSettings();
}

function views() {
  const e = D.wasm, mem = e.memory.buffer, k = D.kernel, n3 = D.n * 3;
  if (D.mem === mem) return D.v;
  D.mem = mem;
  D.v = {
    weights: new Float32Array(mem, e.gf_weights(k), D.targets.length),
    anchor: new Float32Array(mem, e.gf_anchor(k), n3),
    extra: new Float32Array(mem, e.gf_extra(k), n3),
    reference: new Float32Array(mem, e.gf_reference(k), n3),
    positions: new Float32Array(mem, e.gf_positions(k), n3),
    normals: new Float32Array(mem, e.gf_normals(k), n3),
  };
  return D.v;
}

async function loadKernel(pack, blob) {
  const { instance } = await WebAssembly.instantiateStreaming(fetch("gf_wasm.wasm"), {});
  const e = instance.exports;
  D.wasm = e;
  const L = pack.layout;
  const put = (name, Ctor) => {
    const src = new Ctor(blob, L[name].offset, L[name].count);
    const ptr = e.gf_alloc(src.byteLength);
    new Uint8Array(e.memory.buffer, ptr, src.byteLength).set(new Uint8Array(src.buffer, src.byteOffset, src.byteLength));
    return ptr;
  };
  const tris = put("triangles", Uint32Array), offs = put("offsets", Uint32Array), idx = put("index", Uint32Array);
  const del = put("delta", Int16Array), sc = put("scale", Float32Array);
  D.kernel = e.gf_kernel_new(pack.vertices, tris, pack.triangles, pack.targets.length, offs, idx, pack.entries, del, sc);
  if (!D.kernel) throw new Error(tr("designer.err.kernel"));
  D.n = pack.vertices;
  D.tri = pack.triangles;
  D.indices = new Uint32Array(blob, L.triangles.offset, L.triangles.count).slice();
  D.rows3 = { offs: new Uint32Array(blob, L.offsets.offset, L.offsets.count), index: new Uint32Array(blob, L.index.offset, L.index.count),
              delta: new Int16Array(blob, L.delta.offset, L.delta.count), scale: new Float32Array(blob, L.scale.offset, L.scale.count) };
}

function targetVertices(t, fraction = 0.25) {
  const R = D.rows3, out = [];
  let top = 0;
  const mags = [];
  for (let e = R.offs[t]; e < R.offs[t + 1]; e++) {
    const m = Math.hypot(R.delta[e * 3], R.delta[e * 3 + 1], R.delta[e * 3 + 2]) * R.scale[t];
    mags.push(m);
    if (m > top) top = m;
  }
  for (let e = R.offs[t], j = 0; e < R.offs[t + 1]; e++, j++) if (mags[j] >= top * fraction && top > 0) out.push(R.index[e]);
  return out;
}

const REGION_ISLAND_MAX = 40;

function fillRegionIslands(reg, weak, tris) {
  const n = reg.length, next = Array.from({ length: n }, () => []);
  for (let t = 0; t + 2 < tris.length; t += 3) for (let k = 0; k < 3; k++) for (let j = 0; j < 3; j++) if (k !== j && tris[t + k] < n) next[tris[t + k]].push(tris[t + j]);
  const seen = new Uint8Array(n), fill = [];
  for (let v = 0; v < n; v++) {
    if (reg[v] !== 0 || seen[v]) continue;
    const part = [v];
    seen[v] = 1;
    for (let i = 0; i < part.length && part.length <= REGION_ISLAND_MAX; i++) {
      for (const u of next[part[i]]) if (u < n && reg[u] === 0 && !seen[u]) { seen[u] = 1; part.push(u); }
    }
    if (part.length <= REGION_ISLAND_MAX) { for (const u of part) if (weak[u] !== 0) fill.push(u); continue; }
    const stack = part;
    while (stack.length) { const w = stack.pop(); for (const u of next[w]) if (u < n && reg[u] === 0 && !seen[u]) { seen[u] = 1; stack.push(u); } }
  }
  for (const v of fill) reg[v] = weak[v];
}

function buildRegions() {
  const R = D.rows3, cats = [...new Set(D.targets.map((t) => t.category))].filter((c) => c !== "head");
  const names = ["rest of head", ...cats], best = new Float32Array(D.n), reg = new Uint8Array(D.n);
  const weakBest = new Float32Array(D.n), weak = new Uint8Array(D.n);
  let skipped = 0;
  D.targets.forEach((t, ti) => {
    const id = names.indexOf(t.category);
    if (id <= 0) return;
    const lo = R.offs[ti], hi = R.offs[ti + 1], mag = new Float32Array(hi - lo);
    let top = 0;
    for (let e = lo; e < hi; e++) { mag[e - lo] = Math.hypot(R.delta[e * 3], R.delta[e * 3 + 1], R.delta[e * 3 + 2]); top = Math.max(top, mag[e - lo]); }
    if (top <= 0) return;
    let wide = 0;
    for (let j = 0; j < mag.length; j++) if (mag[j] >= 0.5 * top) wide++;
    if (wide > 0.2 * D.n) { skipped++; return; }
    for (let e = lo; e < hi; e++) {
      const g = R.index[e], f = mag[e - lo] / top;
      if (f >= 0.35 && f > best[g]) { best[g] = f; reg[g] = id; }
      if (f > weakBest[g]) { weakBest[g] = f; weak[g] = id; }
    }
  });
  fillRegionIslands(reg, weak, D.indices);
  const counts = names.map(() => 0);
  for (let g = 0; g < D.n; g++) counts[reg[g]]++;
  D.regions = { names, counts, skipped_wide_targets: skipped };
  V.setRegions(reg, names);
}

async function context() {
  for (let attempt = 0; attempt < 8; attempt++) {
    let canvas = $("gl");
    if (attempt > 0) {
      const fresh = canvas.cloneNode(false);
      canvas.replaceWith(fresh);
      canvas = fresh;
      await new Promise((r) => setTimeout(r, 400));
    }
    const g = canvas.getContext("webgl2", { antialias: true, preserveDrawingBuffer: true, stencil: true });
    if (g && !g.isContextLost()) {
      canvas.addEventListener("webglcontextlost", (e) => {
        e.preventDefault();
        D.contextLost = (D.contextLost || 0) + 1;
        setStatus("busy", tr("designer.status.context_lost"));
      });
      canvas.addEventListener("webglcontextrestored", () => {
        D.contextRestored = (D.contextRestored || 0) + 1;
        if (V) {
          V.restore();
          D.eyeLooks.clear();
          D.eyeBaseKey = null;
          refreshEyes().catch((e) => toast(tr("designer.err.eyes", { error: e.message || e })));
          request(true);
        }
        setStatus("settled", tr("designer.status.context_restored"));
      });
      D.contextAttempts = attempt + 1;
      return g;
    }
  }
  return null;
}

function computePreview() {
  const v = views();
  for (let i = 0; i < D.targets.length; i++) v.weights[i] = D.w[i] - D.w0[i];
  let extra = 0;
  v.extra.fill(0);
  const fallback = [];
  for (const name of Object.keys(D.macroW)) {
    const to = D.macroW[name] ?? 0, from = D.macroW0[name] ?? 0, dm = to - from;
    if (dm === 0) continue;
    const sm = macroSampled(name);
    if (sm) {
      for (const [k, c] of macroCoefficients(sm.values, from, to)) {
        const L = sm.layers[k];
        for (let i = 0; i < L.length; i++) v.extra[i] += c * L[i];
      }
      extra = 1;
      continue;
    }
    const d = D.macroDelta[name];
    if (!d) continue;
    const s = dm > 0 ? d.up : d.down;
    for (let i = 0; i < s.length; i++) v.extra[i] += dm * s[i];
    fallback.push(name);
    extra = 1;
  }
  if (fallback.length) {
    const text = tr("designer.status.preview_macro", { macros: fallback.join(", ") });
    if ($("status").textContent !== text) setStatus("preview", text);
    if (fallback.join() !== D.macroFallback.join()) for (const name of fallback) macroSamplesFor(name);
  } else if (D.macroFallback.length && changed()) setStatus("preview", tr("designer.status.preview"));
  D.macroFallback = fallback;
  return D.wasm.gf_preview(D.kernel, extra);
}

const MACRO_PREFETCH = ["age", "gender"];
function anchorInput() {
  const weights = {};
  D.targets.forEach((t, i) => { if (D.w0[i] > 0) weights[t.id] = D.w0[i]; });
  const input = { store, pack: D.base.pack, catalog: D.base.catalog, game: D.base.game, placement: D.start.placement, name: D.start.name, weights, residual: D.start.residual,
                  macros: { sliders: { ...D.macroW0 }, mode: D.start.macros?.mode || "gf", head_scale: D.start.macros?.head_scale ?? 1 }, macro: opt("macro") };
  if (opt("eyes")) input.eyes = opt("eyes");
  if (D.eyeballs) input.eyeballs = D.eyeballs;
  return input;
}
function macroKey(name) {
  if (D.keyW0 !== D.w0 || D.keyM0 !== D.macroW0 || D.keyE0 !== D.eyeballs) { D.keyW0 = D.w0; D.keyM0 = D.macroW0; D.keyE0 = D.eyeballs; D.anchorKeys = {}; }
  if (!(name in D.anchorKeys)) {
    const input = anchorInput();
    delete input.macros.sliders[name];
    D.anchorKeys[name] = `${name} ${JSON.stringify(input)}`;
  }
  return D.anchorKeys[name];
}
function macroSampled(name) {
  const key = macroKey(name);
  return (D.macroSamples[name] || []).find((s) => s.key === key);
}
function sampleSegment(values, x) {
  const last = values.length - 1;
  x = Math.min(Math.max(x, values[0]), values[last]);
  let i = 0;
  while (i < last - 1 && values[i + 1] <= x) i++;
  const span = values[i + 1] - values[i];
  return [i, span > 0 ? Math.min(Math.max((x - values[i]) / span, 0), 1) : 0];
}
function macroCoefficients(values, from, to) {
  const [a, ta] = sampleSegment(values, to), [b, tb] = sampleSegment(values, from);
  const c = new Map();
  for (const [k, w] of [[a, 1 - ta], [a + 1, ta], [b, tb - 1], [b + 1, -tb]]) c.set(k, (c.get(k) || 0) + w);
  return [...c].filter(([, w]) => w !== 0);
}
async function macroSamplesFor(name) {
  if (!D.macros?.available || D.macroSampling || macroSampled(name) || !(name in D.macroW0)) return;
  const key = macroKey(name), input = { ...anchorInput(), slider: name, sampled: true };
  D.macroSampling = name;
  const t0 = performance.now();
  try {
    const r = await api("designer.macro_delta", input);
    const list = (D.macroSamples[name] || []).filter((s) => s.key !== key);
    list.unshift({ key, values: r.values, layers: r.layers_f32_b64.map(decodeF32), ms: performance.now() - t0 });
    D.macroSamples[name] = list.slice(0, 4);
    request(true);
  } catch (e) {
    $("label").textContent = tr("designer.macro_samples_unavailable", { error: e.message });
    D.macroSampling = null;
    return;
  }
  D.macroSampling = null;
  prefetchMacroSamples();
}
function prefetchMacroSamples() {
  if (!D.macros?.available || D.macroSampling) return;
  const names = [...D.macroFallback, ...MACRO_PREFETCH].filter((n) => D.macros.sliders.some((s) => s.name === n));
  const next = names.find((n) => !macroSampled(n));
  if (next) macroSamplesFor(next);
}

function activePose() { let last = null; for (const p of D.poses.values()) last = p; return last; }

function frame(ts) {
  D.raf = 0;
  const t0 = performance.now();
  if (D.hooks.beforeFrame) D.hooks.beforeFrame();
  if (V.opts.faceGrid && !D.gridPromise && D.ready) ensureGrid().catch(() => {});
  if (D.dirty && V.meshes.has("head")) {
    const pose = activePose();
    if (pose) V.updateHead(pose.positions, pose.normals);
    else {
      D.lastUsed = computePreview();
      const v = views();
      V.updateHead(v.positions, v.normals);
    }
    D.dirty = false;
  }
  const dt = D.lastTs ? Math.max(0, (ts - D.lastTs) / 1000) : 0.016;
  const moving = V.render(dt);
  if (D.cube) D.cube.update();
  if (D.measure) gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
  const t1 = performance.now();
  if (D.dragging) {
    D.stats.frames.push(t1 - t0);
    D.stats.used.push(D.lastUsed);
    if (D.lastTs) D.stats.intervals.push(ts - D.lastTs);
    performance.measure("gf-frame", { start: t0, end: t1 });
  }
  D.lastTs = ts;
  D.frameCount = (D.frameCount || 0) + 1;
  if (moving) request(false);
}

function request(dirty = true) {
  if (dirty) D.dirty = true;
  if (!D.raf && V) D.raf = requestAnimationFrame(frame);
}

function changed() {
  for (let i = 0; i < D.targets.length; i++) if (D.w[i] !== D.w0[i]) return true;
  return Object.keys(D.macroW).some((k) => D.macroW[k] !== D.macroW0[k]);
}

function weightsMap() {
  const out = {};
  D.targets.forEach((t, i) => { if (D.w[i] > 0) out[t.id] = D.w[i]; });
  return out;
}

function settleInput() {
  const input = { store, pack: D.base.pack, catalog: D.base.catalog, game: D.base.game, placement: D.start.placement, name: D.start.name, weights: weightsMap(), residual: D.start.residual };
  if (D.start.skin) input.skin = D.start.skin;
  if (D.start.body) input.body = D.start.body;
  if (D.macros?.available && (D.start.macros || Object.keys(D.macroW).some((k) => D.macroW[k] !== D.macroBase[k]))) {
    input.macros = { sliders: { ...D.macroW }, mode: D.start.macros?.mode || "gf", head_scale: D.start.macros?.head_scale ?? 1 };
    input.macro = opt("macro");
  }
  if (opt("eyes")) input.eyes = opt("eyes");
  if (D.eyeballs) input.eyeballs = D.eyeballs;
  return input;
}

function setEyeballs(spec, origin) {
  D.eyeballs = spec ? JSON.parse(JSON.stringify(spec)) : null;
  refreshEyes().catch((e) => toast(tr("designer.err.eyes", { error: e.message || e })));
  for (const cb of D.eyeListeners) { try { cb(origin); } catch (e) { console.error(e); } }
  notify("slider");
  scheduleDirty();
  scheduleSettle();
  eyeNote();
}

const DEFAULT_EYE = "brown-medium";

function eyeNote() {
  let hidden = false;
  try { hidden = localStorage.getItem("gf.eyeNoteHidden") === "1"; } catch {}
  $("eye-note").classList.toggle("hidden", hidden || !D.eyerig || !!opt("eyes") || !!D.eyeballs?.model);
}

function defaultEyeballs(before) {
  const blank = () => ({ offset_mm: [0, 0, 0], rotation_deg: [0, 0, 0], scale: 1 });
  return { follow: "makehuman-helper/1", rig: D.eyerig, model: { id: DEFAULT_EYE, radius_mm: 12 }, left: before?.left || blank(), right: before?.right || blank() };
}

function addEyes() {
  const before = D.eyeballs ? JSON.parse(JSON.stringify(D.eyeballs)) : null;
  const after = defaultEyeballs(before);
  setEyeballs(after);
  pushUndo({ label: tr("eyes.undo_model", { name: tr(`eyes.model.${DEFAULT_EYE}`) }), undo: () => setEyeballs(before), redo: () => setEyeballs(after) });
}

function needUV() { return V.opts.seams || V.vp.some((s) => s.mode === MODE_INDEX.uv); }

function notify(kind, extra = {}) {
  if (!D.listeners.length) return;
  if (kind === "slider") {
    if (D.sliderNotice) return;
    D.sliderNotice = setTimeout(() => { D.sliderNotice = 0; fire("slider", {}); }, 0);
    return;
  }
  setTimeout(() => fire(kind, extra), 0);
}
function fire(kind, extra) {
  const state = JSON.parse(JSON.stringify(settleInput()));
  for (const cb of D.listeners) { try { cb(state, { kind, ...extra }); } catch (e) { console.error(e); } }
}

async function settle(full) {
  if (D.settling) { D.pendingSettle = 1; return; }
  clearTimeout(D.fullTimer);
  D.settling = true;
  setStatus("busy", tr("designer.status.settling"));
  const wSent = D.w.slice(), mSent = { ...D.macroW };
  const t0 = performance.now();
  let r;
  const wantUV = needUV();
  try {
    const input = settleInput();
    if (params.get("fast") === "1" && !full) input.fast = true;
    if (wantUV) input.uvs = true;
    r = await api("designer.settle", input);
  } catch (e) {
    D.settling = false;
    setStatus("preview", tr("designer.status.settle_failed", { error: e.message }));
    return;
  }
  const pos = decodeF32(r.positions_f32_b64);
  const rtt = performance.now() - t0;
  const same = wSent.every((x, i) => x === D.w[i]) && Object.keys(mSent).every((k) => mSent[k] === D.macroW[k]);
  if (D.settleCount > 0 && same) {
    computePreview();
    const p = views().positions;
    const err = new Float32Array(D.n);
    for (let g = 0; g < D.n; g++) err[g] = Math.hypot(p[g * 3] - pos[g * 3], p[g * 3 + 1] - pos[g * 3 + 1], p[g * 3 + 2] - pos[g * 3 + 2]) * 1000;
    views().reference.set(pos);
    const flipsVsSettled = D.wasm.gf_flips(D.kernel, 1), flipsVsAnchor = D.wasm.gf_flips(D.kernel, 0);
    D.stats.errors.push(Array.from(err));
    D.stats.flips.push({ vs_settled: flipsVsSettled, vs_anchor: flipsVsAnchor });
  }
  D.stats.settles.push({ rtt_ms: rtt, server: r.timing_ms, same, draft: !!r.approximate });
  views().anchor.set(pos);
  if (!D.startPositions) D.startPositions = pos.slice();
  if (r.triangle_uvs_f32_b64 && V.meshes.get("head")) { V.setLodUVs(V.meshes.get("head").lods[0], decodeF32(r.triangle_uvs_f32_b64)); D.placedUVs = true; }
  D.w0 = wSent;
  D.macroW0 = mSent;
  D.macroDelta = {};
  prefetchMacroSamples();
  D.settled = r;
  D.settledPositions = pos;
  D.settleCount++;
  placeEyes(r.eyes);
  D.settling = false;
  const ms = rtt.toFixed(0);
  const ready = r.approximate ? tr("designer.status.draft", { ms, rounds: r.draft.rounds, full: r.draft.full_rounds }) : tr("designer.status.settled", { ms });
  setStatus(changed() ? "preview" : "settled", changed() ? tr("designer.status.preview") : ready);
  $("status").title = tr("designer.status.placement", { placement: r.placement });
  $("info").textContent = tr("designer.info", { vertices: D.n, triangles: D.tri, targets: D.targets.length });
  $("info").title = V.renderer || "";
  request(true);
  notify("settle", { positions: pos, measurements: r.measurements, revision: r.revision, placement: r.placement });
  if (D.pendingSettle) { D.pendingSettle = 0; settle(); }
  else if (r.approximate && !changed()) D.fullTimer = setTimeout(() => { if (!changed() && !D.settling) settle(true); }, 3000);
}

function scheduleSettle() {
  clearTimeout(D.timer);
  clearTimeout(D.fullTimer);
  D.timer = setTimeout(settle, 150);
}

function renderHistory() {
  const H = D.history, list = $("history");
  $("undo").disabled = !H.done.length;
  $("redo").disabled = !H.undone.length;
  $("undo").title = H.done.length ? tr("designer.undo_title", { what: H.done[H.done.length - 1].label }) : tr("designer.undo_none");
  $("redo").title = H.undone.length ? tr("designer.redo_title", { what: H.undone[H.undone.length - 1].label }) : tr("designer.redo_none");
  scheduleDirty();
  if (!list) return;
  const rows = [`<li class="${H.done.length ? "" : "now"}" data-at="0">${tr("designer.history_start")}</li>`];
  H.done.forEach((e, i) => rows.push(`<li class="${i === H.done.length - 1 ? "now" : ""}" data-at="${i + 1}">${escapeHtml(e.label)}</li>`));
  [...H.undone].reverse().forEach((e, i) => rows.push(`<li class="undone" data-at="${H.done.length + i + 1}">${escapeHtml(e.label)}</li>`));
  list.innerHTML = rows.join("");
}
const escapeHtml = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

function pushUndo(entry) {
  if (!entry || typeof entry.undo !== "function" || typeof entry.redo !== "function") throw new Error("pushUndo needs { label, undo(), redo() }");
  histRun(() => recordUndo(entry), true);
}
function recordUndo(entry) {
  const H = D.history;
  H.done.push({ label: String(entry.label || tr("designer.edit")), undo: entry.undo, redo: entry.redo });
  if (H.done.length > H.limit) H.done.shift();
  H.undone.length = 0;
  renderHistory();
}
const histQueue = [];
let histPending = false;
function histRun(op, edit = false) {
  histQueue.push({ op, edit });
  while (histQueue.length && !histPending) histQueue.shift().op();
}
function histSettle(r, e, from, to, key) {
  if (!r || typeof r.then !== "function") return;
  histPending = true;
  r.catch((err) => {
    toast(tr(key, { error: err?.message || String(err) }));
    histQueue.splice(0, histQueue.length, ...histQueue.filter((q) => q.edit));
    const i = from.lastIndexOf(e);
    if (i >= 0) from.splice(i, 1);
    if (!to.includes(e)) to.push(e);
    renderHistory();
  }).finally(() => {
    histPending = false;
    histRun(() => {});
  });
}
function doUndo() {
  const e = D.history.done.pop();
  if (!e) return;
  let r;
  try { r = e.undo(); } catch (err) { toast(tr("designer.undo_failed", { error: err.message })); }
  D.history.undone.push(e);
  renderHistory();
  toast(tr("designer.undone", { what: e.label }));
  histSettle(r, e, D.history.undone, D.history.done, "designer.undo_failed");
}
function doRedo() {
  const e = D.history.undone.pop();
  if (!e) return;
  let r;
  try { r = e.redo(); } catch (err) { toast(tr("designer.redo_failed", { error: err.message })); }
  D.history.done.push(e);
  renderHistory();
  toast(tr("designer.redone", { what: e.label }));
  histSettle(r, e, D.history.done, D.history.undone, "designer.redo_failed");
}
function undo() { histRun(doUndo); }
function redo() { histRun(doRedo); }
function historyTo(at) {
  const H = D.history;
  if (!Number.isFinite(Number(at))) return;
  const to = Math.max(0, Math.min(H.done.length + H.undone.length, Math.round(Number(at))));
  const step = () => {
    if (H.done.length > to) { doUndo(); histQueue.unshift({ op: step, edit: false }); }
    else if (H.done.length < to && H.undone.length) { doRedo(); histQueue.unshift({ op: step, edit: false }); }
  };
  histRun(step);
}

function sliderRow(label, value, onInput, onChange, onDown) {
  const row = document.createElement("div");
  row.className = "slider";
  row.innerHTML = `<span class="name" title="${label}">${label}</span><input type="range" min="0" max="1" step="0.001"><span class="value"></span>`;
  const input = row.querySelector("input"), out = row.querySelector(".value");
  input.setAttribute("aria-label", label);
  input.value = value;
  out.textContent = Number(value).toFixed(3);
  input.addEventListener("input", () => { out.textContent = Number(input.value).toFixed(3); onInput(Number(input.value)); });
  input.addEventListener("change", onChange);
  if (onDown) input.addEventListener("pointerdown", onDown);
  return { row, input, out };
}

function showWeight(i) {
  const s = D.rows[i], t = D.targets[i];
  s.input.value = D.w[i];
  s.out.textContent = D.w[i].toFixed(3);
  s.row.classList.toggle("changed", D.w[i] !== (D.start.weights[t.id] || 0));
}

function setWeights(pairs, macros) {
  for (const [i, x] of pairs) { D.w[i] = x; D.committed[i] = x; showWeight(i); }
  if (macros) for (const [name, x] of Object.entries(macros)) {
    D.macroW[name] = x;
    D.macroCommitted[name] = x;
    const m = (D.macroRows || []).find((r) => r.name === name);
    if (m) { m.input.value = x; m.out.textContent = Number(x).toFixed(3); }
  }
  setStatus("preview", tr("designer.status.preview"));
  request(true);
  notify("slider");
  scheduleSettle();
}

function buildSliders() {
  const list = $("list"), cats = $("category");
  let current = "";
  D.rows = [];
  D.committed = D.w.slice();
  D.targets.forEach((t, i) => {
    if (t.category !== current) {
      current = t.category;
      const h = document.createElement("div");
      h.className = "group";
      h.dataset.category = current;
      h.textContent = `${tr(`category.${current}`, null, current)} (${D.categories[current]})`;
      list.appendChild(h);
      const o = document.createElement("option");
      o.value = current;
      o.textContent = tr(`category.${current}`, null, current);
      cats.appendChild(o);
    }
    const name = readable(t.id.split("/").pop());
    const s = sliderRow(name, D.w[i], (x) => {
      D.w[i] = x;
      D.lastTarget = i;
      s.row.classList.toggle("changed", x !== (D.start.weights[t.id] || 0));
      setStatus("preview", tr("designer.status.preview"));
      request(true);
      notify("slider");
    }, () => {
      const from = D.committed[i], to = D.w[i];
      if (from !== to) {
        D.committed[i] = to;
        pushUndo({ label: `${name} ${from.toFixed(3)} → ${to.toFixed(3)}`, undo: () => setWeights([[i, from]]), redo: () => setWeights([[i, to]]) });
      }
      scheduleSettle();
    });
    s.row.dataset.id = t.id;
    s.row.dataset.label = name.toLowerCase();
    s.row.querySelector(".name").title = t.id;
    s.row.dataset.category = t.category;
    s.input.addEventListener("dblclick", () => { s.input.value = D.start.weights[t.id] || 0; s.input.dispatchEvent(new Event("input")); s.input.dispatchEvent(new Event("change")); });
    list.appendChild(s.row);
    D.rows.push(s);
  });
  const filter = () => {
    const q = $("search").value.toLowerCase(), c = cats.value;
    D.rows.forEach((s) => s.row.classList.toggle("hidden", !((s.row.dataset.id.toLowerCase().includes(q) || s.row.dataset.label.includes(q)) && (!c || s.row.dataset.category === c))));
    list.querySelectorAll(".group").forEach((h) => h.classList.toggle("hidden", !!c && h.dataset.category !== c));
  };
  $("search").addEventListener("input", filter);
  cats.addEventListener("change", filter);
  $("reset").addEventListener("click", () => {
    const before = D.w.slice(), mBefore = { ...D.macroW }, eBefore = D.eyeballs;
    const after = D.targets.map((t) => D.start.weights[t.id] || 0), mAfter = { ...D.macroStart }, eAfter = D.start.eyeballs ?? null;
    const apply = (w, m, e) => { setWeights(w.map((x, i) => [i, x]), m); if (JSON.stringify(e) !== JSON.stringify(D.eyeballs)) setEyeballs(e); };
    const changed = JSON.stringify([before, mBefore, eBefore ?? null]) !== JSON.stringify([after, mAfter, eAfter]);
    if (!changed) return;
    apply(after, mAfter, eAfter);
    pushUndo({ label: tr("designer.undo.reset"), undo: () => apply(before, mBefore, eBefore), redo: () => apply(after, mAfter, eAfter) });
    toast(tr("designer.undo_hint", { what: tr("designer.undo.reset") }));
  });
}

function buildMacros() {
  const box = $("macro-list");
  D.macroBase = {};
  D.macroStart = {};
  for (const s of D.macros.sliders) { D.macroBase[s.name] = s.base; D.macroStart[s.name] = s.value; D.macroW[s.name] = s.value; }
  D.macroW0 = { ...D.macroW };
  D.macroCommitted = { ...D.macroW };
  if (!D.macros.available) {
    box.innerHTML = `<div class="note">${tr("designer.macros_unavailable", { reason: D.macros.reason })}</div>`;
    return;
  }
  D.macroRows = D.macros.sliders.map((m) => {
    const s = sliderRow(readable(m.name), m.value, (x) => { D.macroW[m.name] = x; setStatus("preview", tr("designer.status.preview")); request(true); notify("slider"); }, () => {
      const from = D.macroCommitted[m.name], to = D.macroW[m.name];
      if (from !== to) {
        D.macroCommitted[m.name] = to;
        pushUndo({ label: tr("designer.undo.macro", { name: readable(m.name), from: Number(from).toFixed(3), to: Number(to).toFixed(3) }), undo: () => setWeights([], { [m.name]: from }), redo: () => setWeights([], { [m.name]: to }) });
      }
      scheduleSettle();
    }, async () => {
      if (D.macroDelta[m.name] || macroSampled(m.name)) return;
      macroSamplesFor(m.name);
      const input = { ...settleInput(), macro: opt("macro"), slider: m.name, macros: { sliders: { ...D.macroW0 }, mode: D.start.macros?.mode || "gf", head_scale: D.start.macros?.head_scale ?? 1 } };
      delete input.eyes;
      delete input.uvs;
      try {
        const r = await api("designer.macro_delta", input);
        D.macroDelta[m.name] = { up: decodeF32(r.up_f32_b64), down: decodeF32(r.down_f32_b64).map((x) => -x) };
        request(true);
      } catch (e) {
        $("label").textContent = tr("designer.macro_preview_unavailable", { error: e.message });
      }
    });
    s.name = m.name;
    s.row.querySelector(".name").title = m.name;
    box.appendChild(s.row);
    return s;
  });
}

function slotsUsed() { return V.rects().map((r) => r.slot); }
function setMode(i) {
  const k = ((i % MODES.length) + MODES.length) % MODES.length;
  if (D.link) for (const s of slotsUsed()) V.vp[s].mode = k; else V.activeVp().mode = k;
  if (k === MODE_INDEX.displacement) ensureReference();
  if (needUV() && !D.placedUVs && D.ready) settle();
  refreshToolbar();
  request(false);
  saveSettings();
}
function setLod(i) {
  const head = V.meshes.get("head"), n = head ? head.lods.length : 1, k = Math.max(0, Math.min(n - 1, i));
  if (D.link) for (const s of slotsUsed()) V.vp[s].lod = k; else V.activeVp().lod = k;
  refreshToolbar();
  request(false);
  saveSettings();
}
function setLayout(name) {
  if (!LAYOUTS[name]) return;
  const mode = V.activeVp().mode, lod = V.activeVp().lod;
  V.layout = name;
  V.active = Math.min(V.active, LAYOUTS[name].length - 1);
  if (D.link) for (const s of slotsUsed()) { V.vp[s].mode = mode; V.vp[s].lod = lod; }
  refreshToolbar();
  request(false);
  saveSettings();
}
const NAMED = { front: [0, 0], back: [Math.PI, 0], left: [Math.PI / 2, 0], right: [-Math.PI / 2, 0], top: [0, Math.PI / 2], bottom: [0, -Math.PI / 2], threequarter: [0.61, 0.14] };
function namedView(name) {
  const v = NAMED[name];
  if (!v) return;
  const cam = V.activeCam();
  cam.view(v[0], v[1]);
  cam.name = name === "threequarter" ? "three-quarter" : name;
  refreshToolbar();
  request(false);
}
const HOME = [["perspective", 0, 0.08], ["front", 0, 0], ["side", Math.PI / 2, 0], ["top", 0, Math.PI / 2]];
function homeView() {
  const r = V.rects(), cam = V.cams[(r[V.active] || r[0]).cam], h = HOME[V.cams.indexOf(cam)] || HOME[0];
  cam.view(h[1], h[2]);
  cam.name = h[0];
  frameHead();
  refreshToolbar();
}
function cubeSnap(slot, bits) {
  V.active = slot;
  const name = elementName(bits);
  if (NAMED[name]) { namedView(name); return; }
  const [yaw, pitch] = yawPitch(elementDir(bits)), cam = V.activeCam();
  cam.view(yaw, pitch);
  cam.name = name;
  V.pivotFlash = 0.4;
  refreshToolbar();
}
const cubeActions = {
  activate: (slot) => { V.active = slot; refreshToolbar(); },
  orbit: (slot, dx, dy) => {
    const r = V.rects().find((x) => x.slot === slot), cam = V.cams[r.cam];
    cam.set({ yaw: cam.goal.yaw - dx * 0.008, pitch: cam.goal.pitch + dy * 0.008 });
    if (cam.name !== "perspective") cam.name = "free";
    V.pivotFlash = 0.4;
    request(false);
  },
  snap: cubeSnap,
  home: (slot) => { V.active = slot; homeView(); },
  three: (slot) => { V.active = slot; namedView("threequarter"); },
};
function toggleOrtho() {
  const cam = V.activeCam();
  cam.ortho = !cam.ortho;
  refreshToolbar();
  request(false);
  saveSettings();
}
function setFov(f) {
  const cam = V.activeCam(), old = cam.goal.fov, nf = Math.max(10, Math.min(90, f));
  cam.set({ fov: nf, dist: (cam.goal.dist * Math.tan((old * Math.PI) / 360)) / Math.tan((nf * Math.PI) / 360) });
  refreshToolbar();
  request(false);
  saveSettings();
}
function frameHead() {
  const head = V.meshes.get("head");
  if (!head?.cpuPos) return;
  const parts = [...V.meshes.values()].filter((m) => m.cpuPos && (m === head || m.visible)).map((m) => V.computeBounds(m.cpuPos)).filter((b) => Number.isFinite(b.radius));
  const lo = [0, 1, 2].map((k) => Math.min(...parts.map((b) => b.lo[k]))), hi = [0, 1, 2].map((k) => Math.max(...parts.map((b) => b.hi[k])));
  V.frameBox({ lo, hi, centre: lo.map((x, k) => (x + hi[k]) / 2), radius: Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) / 2 }, [V.activeCam()]);
  V.pivotFlash = 0.6;
  request(false);
}
function frameSelection() {
  const head = V.meshes.get("head");
  if (!head?.cpuPos) return;
  let pts = [];
  if (D.lastTarget >= 0) pts = targetVertices(D.lastTarget);
  if (pts.length) {
    const sel = new Float32Array(pts.length * 3);
    pts.forEach((g, j) => sel.set(head.cpuPos.subarray(g * 3, g * 3 + 3), j * 3));
    const b = V.computeBounds(sel);
    b.radius = Math.max(b.radius, 0.01);
    V.frameBox(b, [V.activeCam()]);
    toast(tr("designer.framed_target", { target: D.targets[D.lastTarget].id, count: pts.length }));
  } else if (D.lastPick) {
    V.frameBox({ centre: D.lastPick, radius: 0.03 }, [V.activeCam()]);
    toast(tr("designer.framed_point"));
  } else { toast(tr("designer.nothing_selected")); return; }
  V.pivotFlash = 0.6;
  request(false);
}

async function ensureReference() {
  const head = V.meshes.get("head");
  if (!head) return;
  try {
    let ref = null;
    if (D.refSource === "start") ref = D.startPositions;
    else if (D.refSource === "snapshot") ref = head.cpuPos ? head.cpuPos.slice() : null;
    else {
      if (!D.neutral) {
        toast(tr("designer.settling_neutral"));
        const input = { store, ...D.base, placement: D.start.placement, name: "neutral", weights: {} };
        if (opt("eyes")) input.eyes = opt("eyes");
        D.neutral = decodeF32((await api("designer.settle", input)).positions_f32_b64);
      }
      ref = D.neutral;
    }
    V.setReference(ref);
    if (D.refSource === "neutral") {
      const hook = D.panelHooks.get("stitch")?.neutral;
      if (hook && [...V.meshes.values()].some(extraMeasured) && V.vp.some((s) => s.mode === MODE_INDEX.displacement)) D.extraNeutral = await hook();
    }
    if (D.refSource === "snapshot") D.extraSnap = new Map([...V.meshes.values()].filter(extraMeasured).map((m) => [m.key, m.cpuPos.slice()]));
    for (const m of V.meshes.values()) if (extraMeasured(m)) extraReference(m.id);
    request(false);
  } catch (e) { toast(tr("designer.reference_failed", { error: e.message })); }
}

const extraMeasured = (m) => m.kind === "extra" && m.cpuPos;
function extraReference(id) {
  const m = V.meshes.get(id);
  if (!m || !extraMeasured(m)) return;
  if (D.extraStart.get(m.key)?.length !== m.cpuPos.length) D.extraStart.set(m.key, m.cpuPos.slice());
  const ref = D.refSource === "start" ? D.extraStart.get(m.key) : D.refSource === "snapshot" ? D.extraSnap.get(m.key) : D.extraNeutral.get(m.key);
  V.setReference(ref || null, id);
}

function screenshot(which) {
  V.render(0);
  const url = V.screenshot(which);
  const a = document.createElement("a");
  a.href = url;
  a.download = `gazeforge_${which}_${new Date().toISOString().replace(/[:.]/g, "-")}.png`;
  document.body.appendChild(a);
  a.click();
  a.remove();
  return url;
}

function visItems() {
  const items = [];
  for (const m of V.meshes.values()) items.push({ kind: "mesh", id: m.id, key: m.key || m.id, label: m.label || m.id, on: m.visible });
  for (const o of V.overlays.values()) items.push({ kind: "overlay", id: o.id, label: tr("designer.overlay_item", { id: o.id }), on: o.visible });
  return items;
}
function visState() {
  const out = visItems().map((x) => [x.kind, x.key || x.id, x.on]);
  for (const [k, on] of V.keyVis) if (!meshByKey(k)) out.push(["mesh", k, on]);
  for (const [k, on] of V.overlayVis) if (!V.overlays.has(k)) out.push(["overlay", k, on]);
  return out;
}
function meshByKey(key) { return V.meshes.get(key) || [...V.meshes.values()].find((m) => m.key === key); }
function applyVis(state) {
  const listed = new Set(state.filter((s) => s[0] === "mesh").map((s) => s[1]));
  for (const k of [...V.keyVis.keys()]) if (!listed.has(k) && !meshByKey(k)) V.keyVis.delete(k);
  const lines = new Set(state.filter((s) => s[0] === "overlay").map((s) => s[1]));
  for (const k of [...V.overlayVis.keys()]) if (!lines.has(k) && !V.overlays.has(k)) V.overlayVis.delete(k);
  for (const [kind, id, on] of state) { const t = kind === "mesh" ? meshByKey(id) : V.overlays.get(id); if (t) t.visible = on; else if (kind === "mesh") V.keyVis.set(id, on); else V.overlayVis.set(id, on); }
  renderVisibility();
  request(false);
}
function visEdit(label, mutate) {
  const before = visState();
  mutate();
  const after = visState();
  if (JSON.stringify(before) === JSON.stringify(after)) return;
  applyVis(after);
  pushUndo({ label, undo: () => applyVis(before), redo: () => applyVis(after) });
}
function setVisible(kind, id, on) {
  visEdit(on ? tr("designer.undo.show", { what: id }) : tr("designer.undo.hide", { what: id }), () => { const t = kind === "mesh" ? V.meshes.get(id) : V.overlays.get(id); if (t) t.visible = on; });
}
function isolate(kind, id) {
  visEdit(tr("designer.undo.isolate", { what: id }), () => { for (const m of V.meshes.values()) m.visible = kind === "mesh" && m.id === id; for (const o of V.overlays.values()) o.visible = kind === "overlay" && o.id === id; });
}
function showAll() {
  visEdit(tr("designer.undo.show_all"), () => { V.keyVis.clear(); V.overlayVis.clear(); for (const m of V.meshes.values()) m.visible = true; for (const o of V.overlays.values()) o.visible = true; });
  if (V.opts.hiddenRegions) setRegionMask(0, tr("designer.undo.show_regions"));
}
function renderVisibility() {
  const box = $("visibility");
  if (!box) return;
  box.innerHTML = "";
  for (const it of visItems()) {
    const row = document.createElement("div");
    row.className = "vis";
    row.innerHTML = `<label><input type="checkbox" ${it.on ? "checked" : ""}> ${escapeHtml(it.label)}</label><button class="small">${tr("designer.isolate")}</button>`;
    row.querySelector("input").addEventListener("change", (e) => setVisible(it.kind, it.id, e.target.checked));
    row.querySelector("button").addEventListener("click", () => isolate(it.kind, it.id));
    box.appendChild(row);
  }
}
function setRegionMask(mask, label) {
  const before = V.opts.hiddenRegions;
  if (before === mask) return;
  const apply = (m) => { V.opts.hiddenRegions = m; renderRegions(); request(false); };
  apply(mask);
  pushUndo({ label, undo: () => apply(before), redo: () => apply(mask) });
}
function renderRegions() {
  const box = $("regions");
  if (!box || !D.regions) return;
  box.innerHTML = "";
  D.regions.names.forEach((name, i) => {
    const row = document.createElement("label");
    row.className = "region";
    const hidden = (V.opts.hiddenRegions >>> i) & 1;
    row.innerHTML = `<input type="checkbox" ${hidden ? "" : "checked"}> ${escapeHtml(tr(`category.${name}`, null, name))} <span class="muted">${D.regions.counts[i]}</span>`;
    row.querySelector("input").addEventListener("change", (e) => setRegionMask(e.target.checked ? V.opts.hiddenRegions & ~(1 << i) : V.opts.hiddenRegions | (1 << i), e.target.checked ? tr("designer.undo.show_region", { name: tr(`category.${name}`, null, name) }) : tr("designer.undo.hide_region", { name: tr(`category.${name}`, null, name) })));
    box.appendChild(row);
  });
}
function bindOpt(el) {
  const path = el.dataset.opt.split(".");
  const holder = () => path.slice(0, -1).reduce((o, k) => o[k], V.opts);
  const key = path[path.length - 1];
  const numeric = el.type === "range" || el.type === "number" || "num" in el.dataset;
  const read = () => (el.type === "checkbox" ? el.checked : numeric ? Number(el.value) : el.value);
  const out = el.parentElement.querySelector(".val");
  const write = () => {
    const v = holder()[key];
    if (el.type === "checkbox") el.checked = !!v; else el.value = v;
    if (out) out.textContent = el.dataset.fmt === "mm" ? `${(Number(v) * 1000).toFixed(1)} ${tr("unit.mm")}` : Number.isFinite(Number(v)) && el.type === "range" ? Number(v).toFixed(Number(el.step) < 0.1 ? 2 : 0) : "";
  };
  const isBox = path[0] === "box";
  let boxBefore = null;
  el.addEventListener("pointerdown", () => { if (isBox) boxBefore = JSON.stringify(V.opts.box); });
  el.addEventListener("input", () => {
    if (isBox && boxBefore === null) boxBefore = JSON.stringify(V.opts.box);
    holder()[key] = read();
    write();
    if (path[0] === "lights" || path[0] === "ambient" || path[0] === "ground") { D.preset = "custom"; $("preset").value = "custom"; }
    if (path[0] === "seams" && needUV() && !D.placedUVs && D.ready) settle();
    request(false);
    if (!isBox) saveSettings();
  });
  if (isBox) el.addEventListener("change", () => {
    const before = boxBefore || JSON.stringify(V.opts.box), after = JSON.stringify(V.opts.box);
    boxBefore = null;
    if (before === after) return;
    const apply = (s) => { Object.assign(V.opts.box, JSON.parse(s)); refreshOpts(); request(false); };
    pushUndo({ label: path[1] === "on" ? (V.opts.box.on ? tr("designer.undo.box_hide") : tr("designer.undo.box_show")) : tr("designer.undo.box_move"), undo: () => apply(before), redo: () => apply(after) });
  });
  D.optWriters.push(write);
  write();
}
function refreshOpts() { for (const w of D.optWriters) w(); }

function applyPreset(name) {
  const p = LIGHT_PRESETS[name];
  if (!p) return;
  D.preset = name;
  V.opts.ambient = p.ambient;
  V.opts.ground = p.ground;
  V.opts.lights.forEach((l, i) => Object.assign(l, p.lights[i] ? { on: true, ...p.lights[i] } : { on: false }));
  refreshOpts();
  $("preset").value = name;
  request(false);
  saveSettings();
}

function toggleOpt(path, label) {
  const parts = path.split("."), holder = parts.slice(0, -1).reduce((o, k) => o[k], V.opts), key = parts[parts.length - 1];
  holder[key] = !holder[key];
  refreshOpts();
  if (path === "seams" && needUV() && !D.placedUVs && D.ready) settle();
  toast(holder[key] ? tr("designer.on", { what: label }) : tr("designer.off", { what: label }));
  request(false);
  saveSettings();
}

function refreshToolbar() {
  const st = V.activeVp(), cam = V.activeCam();
  $("mode").value = String(st.mode);
  $("lod").value = String(st.lod);
  document.querySelectorAll("#layout button").forEach((b) => b.classList.toggle("on", b.dataset.layout === V.layout));
  $("proj").querySelector("span").textContent = cam.ortho ? tr("designer.ortho") : tr("ui.persp");
  $("proj").classList.toggle("on", cam.ortho);
  $("fov").value = cam.goal.fov;
  $("fov-val").textContent = `${cam.goal.fov.toFixed(0)}°`;
  $("link").checked = D.link;
  request(false);
}

function buildControls() {
  const mode = $("mode");
  MODES.forEach((m, i) => { const o = document.createElement("option"); o.value = String(i); o.textContent = tr(`mode.${m.id}`); mode.appendChild(o); });
  mode.addEventListener("input", () => setMode(Number(mode.value)));
  const lod = $("lod"), head = V.meshes.get("head");
  head.lods.forEach((l, i) => { const o = document.createElement("option"); o.value = String(i); o.textContent = tr("designer.lod_option", { level: i, triangles: l.tri }); lod.appendChild(o); });
  lod.addEventListener("input", () => setLod(Number(lod.value)));
  document.querySelectorAll("#layout button").forEach((b) => b.addEventListener("click", () => setLayout(b.dataset.layout)));
  let wantLayout = V.layout;
  Object.defineProperty($("layout"), "value", { get: () => V.layout, set: (v) => { wantLayout = v; } });
  $("layout").addEventListener("input", () => setLayout(wantLayout));
  $("proj").addEventListener("click", toggleOrtho);
  $("three").addEventListener("click", () => namedView("threequarter"));
  $("home").addEventListener("click", homeView);
  $("theme-btn").addEventListener("click", () => setTheme(D.theme === "light" ? "dark" : "light"));
  $("frame").addEventListener("click", frameHead);
  $("frame-sel").addEventListener("click", frameSelection);
  $("shot").addEventListener("click", (e) => screenshot(e.shiftKey ? "layout" : "viewport"));
  $("shot-layout").addEventListener("click", () => screenshot("layout"));
  $("help-btn").addEventListener("click", () => $("help").classList.toggle("hidden"));
  $("help").addEventListener("click", (e) => { if (e.target === $("help")) $("help").classList.add("hidden"); });
  $("undo").addEventListener("click", undo);
  $("redo").addEventListener("click", redo);
  $("history").addEventListener("click", (e) => { const li = e.target.closest("li"); if (li) historyTo(Number(li.dataset.at)); });
  $("fov").addEventListener("input", (e) => setFov(Number(e.target.value)));
  $("link").addEventListener("change", (e) => { D.link = e.target.checked; saveSettings(); });
  $("show-all").addEventListener("click", showAll);
  $("ref").value = D.refSource;
  $("ref").addEventListener("input", (e) => { D.refSource = e.target.value; ensureReference(); saveSettings(); });
  $("ref-now").addEventListener("click", () => { D.refSource = "snapshot"; $("ref").value = "snapshot"; ensureReference(); saveSettings(); });
  const preset = $("preset");
  for (const k of Object.keys(LIGHT_PRESETS)) { const o = document.createElement("option"); o.value = k; o.textContent = tr(`preset.${k}`); preset.appendChild(o); }
  const c = document.createElement("option"); c.value = "custom"; c.textContent = tr("preset.custom"); preset.appendChild(c);
  preset.value = D.preset;
  preset.addEventListener("input", () => applyPreset(preset.value));
  const lights = $("lights");
  for (let i = 0; i < MAX_LIGHTS; i++) {
    const row = document.createElement("div");
    row.className = "light";
    row.innerHTML = `<label class="ttl"><input type="checkbox" data-opt="lights.${i}.on"> ${tr("designer.light_n", { n: i + 1 })}</label>
      <label>${tr("designer.azimuth")} <input type="range" min="-180" max="180" step="1" data-opt="lights.${i}.az"><span class="val"></span></label>
      <label>${tr("designer.elevation")} <input type="range" min="-90" max="90" step="1" data-opt="lights.${i}.el"><span class="val"></span></label>
      <label>${tr("designer.intensity")} <input type="range" min="0" max="3" step="0.01" data-opt="lights.${i}.i"><span class="val"></span></label>
      <label>${tr("designer.colour_k")} <input type="range" min="2000" max="12000" step="100" data-opt="lights.${i}.k"><span class="val"></span></label>`;
    lights.appendChild(row);
  }
  const clips = $("clips");
  for (let i = 0; i < 3; i++) {
    const row = document.createElement("div");
    row.className = "clip";
    row.innerHTML = `<label class="ttl"><input type="checkbox" data-opt="clip.${i}.on"> ${tr("designer.plane_n", { n: i + 1 })}</label>
      <label>${tr("designer.axis")} <select data-opt="clip.${i}.axis"><option value="x">${tr("designer.axis_x")}</option><option value="y">${tr("designer.axis_y")}</option><option value="z">${tr("designer.axis_z")}</option><option value="free">${tr("designer.axis_free")}</option></select></label>
      <label>${tr("designer.offset")} <input type="range" min="-0.15" max="0.15" step="0.0005" data-opt="clip.${i}.offset" data-fmt="mm"><span class="val"></span></label>
      <label>${tr("designer.azimuth_free")} <input type="range" min="-180" max="180" step="1" data-opt="clip.${i}.az"><span class="val"></span></label>
      <label>${tr("designer.elevation_free")} <input type="range" min="-90" max="90" step="1" data-opt="clip.${i}.el"><span class="val"></span></label>
      <label><input type="checkbox" data-opt="clip.${i}.flip"> ${tr("designer.keep_other_side")}</label>
      <label><input type="checkbox" data-opt="clip.${i}.slab"> ${tr("designer.slab")} <input type="range" min="0.0005" max="0.05" step="0.0005" data-opt="clip.${i}.thick" data-fmt="mm"><span class="val"></span></label>`;
    clips.appendChild(row);
  }
  document.querySelectorAll("[data-opt]").forEach(bindOpt);
  document.querySelectorAll(".tabs button").forEach((b) => b.addEventListener("click", () => showTab(b.dataset.tab)));
  $("help-list").innerHTML = SHORTCUTS.map(([k, id]) => `<tr><td><kbd>${escapeHtml(tr(`shortcut_key.${k}`, null, k))}</kbd></td><td>${escapeHtml(tr(`shortcut.${id}`))}</td></tr>`).join("");
  showTab(D.tab);
  refreshToolbar();
  renderHistory();
  renderVisibility();
  renderRegions();
}

function showTab(name) {
  if (!$(`tab-${name}`)) name = "shape";
  D.tab = name;
  document.querySelectorAll(".tabs button").forEach((b) => b.classList.toggle("on", b.dataset.tab === name));
  document.querySelectorAll(".tab").forEach((t) => t.classList.toggle("on", t.id === `tab-${name}`));
  saveSettings();
}

function interaction() {
  const c = gl.canvas;
  let drag = null;
  c.addEventListener("contextmenu", (e) => e.preventDefault());
  c.addEventListener("pointerdown", (e) => {
    const r = V.rectAt(e.clientX, e.clientY);
    V.active = r.slot;
    drag = { x: e.clientX, y: e.clientY, pan: e.button === 1 || e.button === 2 || e.shiftKey, cam: V.cams[r.cam], h: r.h };
    c.setPointerCapture(e.pointerId);
    V.pivotFlash = 0.4;
    refreshToolbar();
  });
  c.addEventListener("pointermove", (e) => {
    if (!drag) return;
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y, cam = drag.cam;
    drag.x = e.clientX;
    drag.y = e.clientY;
    if (drag.pan) {
      const b = cam.basis(cam.goal), wpp = (2 * cam.goal.dist * Math.tan((cam.goal.fov * Math.PI) / 360)) / drag.h;
      cam.set({ target: cam.goal.target.map((x, k) => x - b.s[k] * dx * wpp + b.u[k] * dy * wpp) });
    } else {
      cam.set({ yaw: cam.goal.yaw - dx * 0.008, pitch: cam.goal.pitch + dy * 0.008 });
      if (cam.name !== "perspective") cam.name = "free";
    }
    V.pivotFlash = 0.4;
    request(false);
  });
  const end = () => { drag = null; };
  c.addEventListener("pointerup", end);
  c.addEventListener("pointercancel", end);
  c.addEventListener("wheel", (e) => {
    e.preventDefault();
    if (e.altKey) {
      const p = V.opts.clip[0];
      p.on = true;
      p.offset = Math.max(-0.15, Math.min(0.15, p.offset - Math.sign(e.deltaY) * 0.001));
      refreshOpts();
      request(false);
      return;
    }
    const r = V.rectAt(e.clientX, e.clientY), cam = V.cams[r.cam];
    cam.set({ dist: cam.goal.dist * Math.exp(e.deltaY * 0.0012) });
    request(false);
  }, { passive: false });
  c.addEventListener("dblclick", (e) => {
    const hit = V.pick(e.clientX, e.clientY);
    if (!hit) { toast(tr("designer.no_surface")); return; }
    const r = V.rectAt(e.clientX, e.clientY);
    V.cams[r.cam].set({ target: hit.point });
    D.lastPick = hit.point;
    D.lastTarget = -1;
    V.pivotFlash = 0.8;
    toast(tr("designer.pivot", { mesh: hit.mesh, point: hit.point.map((x) => (x * 1000).toFixed(1)).join(", ") }));
    request(false);
  });
  window.addEventListener("resize", () => request(false));
  window.addEventListener("keydown", (e) => {
    const k = e.key, ctrl = e.ctrlKey || e.metaKey;
    if (ctrl && !e.altKey && D.ready) {
      const kl = k.toLowerCase();
      if (kl === "s") { e.preventDefault(); if (e.shiftKey) saveProjectAs(); else saveProject(); return; }
      if (kl === "o") { e.preventDefault(); openProject(); return; }
      if (kl === "n") { e.preventDefault(); newProject(); return; }
    }
    if (k === "Escape" && P.dialogDone) { P.dialogDone(false); return; }
    if (e.target.matches?.("input:not([type=range],[type=checkbox],[type=radio],[type=button],[type=color]), select, textarea, [contenteditable]") || e.target.closest?.("#wizard") || P.dialogDone) return;
    if (ctrl && (k === "z" || k === "Z") && !e.shiftKey) { e.preventDefault(); undo(); return; }
    if (ctrl && (k === "y" || ((k === "z" || k === "Z") && e.shiftKey))) { e.preventDefault(); redo(); return; }
    if (ctrl || (e.altKey && k !== "h" && k !== "H")) return;
    const code = e.code, handled = () => e.preventDefault();
    if (k === "?") { $("help").classList.toggle("hidden"); return handled(); }
    if (k === "Escape") { $("help").classList.add("hidden"); return; }
    if (code === "Digit1" || code === "Numpad1") { namedView(e.shiftKey ? "back" : "front"); return handled(); }
    if (code === "Digit3" || code === "Numpad3") { namedView(e.shiftKey ? "right" : "left"); return handled(); }
    if (code === "Digit7" || code === "Numpad7") { namedView(e.shiftKey ? "bottom" : "top"); return handled(); }
    if (code === "Digit9" || code === "Numpad9") { namedView("threequarter"); return handled(); }
    if (code === "Digit5" || code === "Numpad5" || k === "o" || k === "O") { toggleOrtho(); return handled(); }
    if (k === "Home" && !e.target.matches?.("input, select")) { homeView(); return handled(); }
    switch (k.toLowerCase()) {
      case "f": e.shiftKey ? frameSelection() : frameHead(); break;
      case "l": setLayout({ single: "side", side: "quad", quad: "single" }[V.layout]); break;
      case "n": V.active = (V.active + 1) % V.rects().length; V.pivotFlash = 0.4; refreshToolbar(); break;
      case "m": setMode(V.activeVp().mode + (e.shiftKey ? -1 : 1)); toast(tr(`mode.${MODES[V.activeVp().mode].id}`)); break;
      case "w": toggleOpt("wire", tr("designer.opt.wire")); break;
      case "x": toggleOpt("xray", tr("designer.opt.xray")); break;
      case "p": toggleOpt("points", tr("designer.opt.points")); break;
      case "b": toggleOpt("backHi", tr("designer.opt.back")); break;
      case "e": toggleOpt("seams", tr("designer.opt.seams")); break;
      case "c": toggleOpt("clip.0.on", tr("designer.opt.clip")); break;
      case "g": toggleOpt("lightGizmo", tr("designer.opt.gizmo")); break;
      case "h": if (e.altKey) showAll(); else setVisible("mesh", "head", !V.meshes.get("head").visible); break;
      case "i": isolate("mesh", "head"); break;
      case "k": screenshot(e.shiftKey ? "layout" : "viewport"); break;
      case "t": toggleOpt("faceGrid", tr("designer.opt.grid")); break;
      case "d": setTheme(D.theme === "light" ? "dark" : "light"); toast(D.theme === "light" ? tr("designer.theme_light") : tr("designer.theme_dark")); break;
      case "r": toggleOpt("normalGrid", tr("designer.opt.mm")); break;
      case "q": setProbeMode(!D.probeMode); break;
      case "j": $("addr").classList.remove("hidden"); $("goto").focus(); $("goto").select(); break;
      case "[": setFov(V.activeCam().goal.fov - 5); break;
      case "]": setFov(V.activeCam().goal.fov + 5); break;
      case ",": setLod(V.activeVp().lod + 1); break;
      case ".": setLod(V.activeVp().lod - 1); break;
      default: return;
    }
    handled();
  });
}

function placeEyes(report) {
  if (!D.eyeBase?.length) return;
  const pos = [], idx = [], uvs = [], parts = [];
  const look = D.eyeBase[0].model ? D.eyeLooks.get(D.eyeBase[0].model) : null;
  for (const e of D.eyeBase) {
    const t = (report || []).find((x) => x.side === e.side);
    const o = pos.length / 3;
    for (let k = 0; k < e.verts.length; k += 3) {
      const p = [e.verts[k], e.verts[k + 1], e.verts[k + 2]];
      if (!t) { pos.push(...p); continue; }
      for (let i = 0; i < 3; i++) pos.push(t.scale * (t.rotation[i][0] * p[0] + t.rotation[i][1] * p[1] + t.rotation[i][2] * p[2]) + t.translation[i]);
    }
    const first = idx.length / 3;
    for (const x of e.tris) idx.push(x + o);
    if (e.uvs) for (const u of e.uvs) uvs.push(u);
    for (const p of e.parts || []) parts.push({ first: first + p.first_triangle, count: p.triangles, look: look ? look.findIndex((l) => l.part === p.name) : -1 });
  }
  D.eyesPlaced = report || null;
  const shaded = look && uvs.length === (pos.length / 3) * 2;
  V.setExtra("eyes", { positions: pos, indices: idx, color: [0.93, 0.93, 0.95], label: tr("mesh.eyes"), uvs: shaded ? uvs : null, parts: shaded ? parts : null, look: shaded ? look : null }, "eyes");
  request(false);
}

function eyeInput() {
  const input = { store, ...D.base };
  if (opt("eyes")) input.eyes = opt("eyes");
  if (D.eyeballs?.model) input.eyeballs = D.eyeballs;
  return input;
}

function eyeKey() { return D.eyeballs?.model ? `${D.eyeballs.rig}|${D.eyeballs.model.id}|${D.eyeballs.model.radius_mm ?? 12}|${D.eyeballs.seat !== false}` : `file|${opt("eyes") || ""}`; }

async function eyeLook(model) {
  if (!model || D.eyeLooks.has(model)) return;
  const r = await api("eyes.look", { model });
  D.eyeLooks.set(model, r.parts.map((p) => ({
    part: p.part, colour: p.colour, roughness: p.roughness, glass: p.transmission != null,
    tex: p.texture ? V.materialTexture(p.texture.width, p.texture.height, new Uint8Array(bytesOf(p.texture.rgba_u8_b64))) : null,
  })));
}

function setEyeBase(eyes) {
  D.eyeBase = eyes.map((e) => ({ side: e.side, verts: decodeF32(e.vertices_f32_b64), tris: decodeU32(e.triangles_u32_b64),
                                 model: e.model || null, uvs: e.uvs_f32_b64 ? decodeF32(e.uvs_f32_b64) : null, parts: e.parts || null }));
}

async function refreshEyes() {
  const key = eyeKey();
  if (key === D.eyeBaseKey || !D.scene) return;
  D.eyeBaseKey = key;
  const r = await api("designer.eyes", eyeInput());
  if (key !== D.eyeBaseKey) return;
  await eyeLook(r.eyes[0]?.model);
  if (key !== D.eyeBaseKey) return;
  setEyeBase(r.eyes);
  if (!D.eyeBase.length) V.setExtra("eyes", null);
  placeEyes(D.settled?.eyes);
}

async function loadScene() {
  D.eyeBaseKey = eyeKey();
  const sc = await api("designer.scene", eyeInput());
  D.scene = { lods: sc.lods.map((l) => ({ target: l.target, triangles: l.triangles, dropped: l.dropped_triangles })), eyes: sc.eyes };
  const head = V.setHead(D.n, D.indices, sc.triangle_uvs_f32_b64 ? decodeF32(sc.triangle_uvs_f32_b64) : null);
  head.label = tr("mesh.head_lod0");
  for (const l of sc.lods) V.addHeadLod(decodeU32(l.triangles_u32_b64), decodeF32(l.triangle_uvs_f32_b64), `LOD ${l.target}`);
  await eyeLook(sc.eyes[0]?.model);
  setEyeBase(sc.eyes);
  placeEyes(D.settled?.eyes);
}

function gridTargets() { return D.targets.map((t) => t.id); }

function ensureGrid() {
  if (!D.gridPromise) D.gridPromise = (async () => {
    const r = await api("grid.chart", { store, ...D.base, targets: gridTargets() });
    const uv = decodeF32(r.chart_f32_b64), cells = decodeU32(r.cells_u32_b64), regions = new Uint8Array(bytesOf(r.regions_u8_b64)), dense = decodeU32(r.dense_u32_b64);
    const head = V.meshes.get("head");
    let regionDiff = 0;
    for (let g = 0; g < D.n; g++) if (head.regionCPU[g] !== regions[g]) regionDiff++;
    const anchors = r.anchors.map(([label, g]) => ({ label, g, col: cells[g] >>> 24, row: (cells[g] >>> 4) & 0xfffff }));
    const gameOf = new Map();
    dense.forEach((d, g) => gameOf.set(d, g));
    D.grid = { def: r.definition, letters: r.definition.letters, uv, cells, regions, dense, gameOf, anchors, sanity: r.sanity, regionDiff,
               namesMatch: JSON.stringify(r.region_names) === JSON.stringify(D.regions.names), cached: r.cached };
    V.setChart(uv, r.definition, anchors);
    request(false);
    return D.grid;
  })().catch((e) => { D.gridPromise = null; toast(tr("designer.err.grid", { error: e.message })); throw e; });
  return D.gridPromise;
}

const cellName = (p) => `${D.grid.letters[p >>> 24]}${(p >>> 4) & 0xfffff}.${p & 15}`;
const nearestCorner = (b) => (b[0] >= b[1] && b[0] >= b[2] ? 0 : b[1] >= b[2] ? 1 : 2);

function pointCell(corners, bary) {
  const uv = D.grid.uv, c = corners;
  return D.wasm.gf_chart_point_cell(uv[c[0] * 2], uv[c[0] * 2 + 1], uv[c[1] * 2], uv[c[1] * 2 + 1], uv[c[2] * 2], uv[c[2] * 2 + 1], bary[0], bary[1], bary[2]);
}

function headPos(g) { const p = V.meshes.get("head").cpuPos; return [p[g * 3], p[g * 3 + 1], p[g * 3 + 2]]; }

function pointOf(tri, bary, lod = 0) {
  const idx = V.meshes.get("head").lods[lod].idxCPU, out = [0, 0, 0];
  for (let k = 0; k < 3; k++) { const q = headPos(idx[tri * 3 + k]); for (let i = 0; i < 3; i++) out[i] += bary[k] * q[i]; }
  return out;
}

function normalOf(tri, lod = 0) {
  const head = V.meshes.get("head"), idx = head.lods[lod].idxCPU, [a, b, c] = [0, 1, 2].map((k) => headPos(idx[tri * 3 + k]));
  const e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]], e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
  const n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]], l = Math.hypot(...n) || 1, s = head.wind || 1;
  return n.map((x) => (x / l) * s);
}

function baryOn(tri, p) {
  const idx = D.indices, [a, b, c] = [0, 1, 2].map((k) => headPos(idx[tri * 3 + k]));
  const v0 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]], v1 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]], v2 = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
  const d = (x, y) => x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
  const d00 = d(v0, v0), d01 = d(v0, v1), d11 = d(v1, v1), d20 = d(v2, v0), d21 = d(v2, v1), den = d00 * d11 - d01 * d01;
  if (Math.abs(den) < 1e-30) return [1, 0, 0];
  const v = (d11 * d20 - d01 * d21) / den, w = (d00 * d21 - d01 * d20) / den;
  return [1 - v - w, v, w];
}

function closestOnTriangle(p, a, b, c) {
  const sub3 = (x, y) => [x[0] - y[0], x[1] - y[1], x[2] - y[2]], dot3 = (x, y) => x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
  const ab = sub3(b, a), ac = sub3(c, a), ap = sub3(p, a), d1 = dot3(ab, ap), d2 = dot3(ac, ap);
  if (d1 <= 0 && d2 <= 0) return [1, 0, 0];
  const bp = sub3(p, b), d3 = dot3(ab, bp), d4 = dot3(ac, bp);
  if (d3 >= 0 && d4 <= d3) return [0, 1, 0];
  const vc = d1 * d4 - d3 * d2;
  if (vc <= 0 && d1 >= 0 && d3 <= 0) { const v = d1 / (d1 - d3); return [1 - v, v, 0]; }
  const cp = sub3(p, c), d5 = dot3(ab, cp), d6 = dot3(ac, cp);
  if (d6 >= 0 && d5 <= d6) return [0, 0, 1];
  const vb = d5 * d2 - d1 * d6;
  if (vb <= 0 && d2 >= 0 && d6 <= 0) { const w = d2 / (d2 - d6); return [1 - w, 0, w]; }
  const va = d3 * d6 - d5 * d4;
  if (va <= 0 && d4 - d3 >= 0 && d5 - d6 >= 0) { const w = (d4 - d3) / (d4 - d3 + (d5 - d6)); return [0, 1 - w, w]; }
  const den = 1 / (va + vb + vc), v = vb * den, w = vc * den;
  return [1 - v - w, v, w];
}

function toLod0(hit) {
  if (hit.lod === 0) return { tri: hit.triangle, bary: hit.bary.slice(), err_mm: 0 };
  const idx = D.indices, pos = V.meshes.get("head").cpuPos, p = hit.point;
  let best = null, bd2 = Infinity;
  for (let t = 0; t < idx.length; t += 3) {
    const a = idx[t] * 3, b = idx[t + 1] * 3, c = idx[t + 2] * 3;
    let out2 = 0;
    for (let k = 0; k < 3; k++) {
      const lo = Math.min(pos[a + k], pos[b + k], pos[c + k]), hi = Math.max(pos[a + k], pos[b + k], pos[c + k]);
      const d = p[k] < lo ? lo - p[k] : p[k] > hi ? p[k] - hi : 0;
      out2 += d * d;
    }
    if (out2 >= bd2) continue;
    const A = [pos[a], pos[a + 1], pos[a + 2]], B = [pos[b], pos[b + 1], pos[b + 2]], C = [pos[c], pos[c + 1], pos[c + 2]];
    const w = closestOnTriangle(p, A, B, C), q = [0, 1, 2].map((k) => w[0] * A[k] + w[1] * B[k] + w[2] * C[k]);
    const d2 = (q[0] - p[0]) ** 2 + (q[1] - p[1]) ** 2 + (q[2] - p[2]) ** 2;
    if (d2 < bd2) { bd2 = d2; best = { tri: t / 3, bary: w }; }
  }
  return { tri: best.tri, bary: best.bary, err_mm: Math.sqrt(bd2) * 1000 };
}

function charTag() {
  const rev = D.settled?.revision || "";
  return `${D.start.name || "character"}${rev ? ` ${rev.replace("sha256:", "").slice(0, 12)}` : ""}`;
}

function describeAt(lod, tri, bary, point) {
  const head = V.meshes.get("head"), corners = Array.from(head.lods[lod].idxCPU.subarray(tri * 3, tri * 3 + 3));
  const at = point || pointOf(tri, bary, lod);
  const gap = corners.map((g) => { const q = headPos(g); return Math.hypot(q[0] - at[0], q[1] - at[1], q[2] - at[2]); });
  const game = corners[gap.indexOf(Math.min(...gap))], dense = D.grid.dense[game], cell = cellName(pointCell(corners, bary)), vcell = cellName(D.grid.cells[game]);
  const region = D.regions.names[head.regionCPU[game]] ?? "?";
  const where = vcell === cell ? cell : `${cell} (v in ${vcell})`;
  const p = { cell, vcell, region, game, dense, lod, triangle: tri, bary: bary.slice(), corners, point: at, character: charTag() };
  p.address = `GF@ ${where} | region ${region} | game v${game} = dense ${dense} | LOD${lod} t${tri} b(${bary[1].toFixed(3)},${bary[2].toFixed(3)}) | ${at.map((x) => (x * 1000).toFixed(1)).join(",")} mm | ${p.character}`;
  return p;
}

function showCard(p) {
  $("addr").classList.remove("hidden");
  $("addr-line").textContent = p ? p.address : "";
  $("addr-note").textContent = p && p.lod0 && p.lod > 0 ? tr("designer.pin_lod_note", { mm: p.lod0.err_mm.toFixed(3), level: p.lod }) : "";
  $("addr-copy").disabled = $("addr-pin").disabled = !p;
}

async function probeAt(clientX, clientY) {
  await ensureGrid();
  const hit = V.pick(clientX, clientY);
  if (!hit || hit.mesh !== "head") { toast(hit ? tr("designer.probe_not_head", { mesh: V.meshes.get(hit.mesh)?.label || hit.mesh }) : tr("designer.no_surface")); return null; }
  const p = describeAt(hit.lod, hit.triangle, hit.bary, hit.point);
  p.lod0 = toLod0(hit);
  D.probe = p;
  D.lastPick = hit.point;
  showCard(p);
  V.flash = { pos: hit.point, until: performance.now() + 900 };
  for (const cb of D.probeListeners) { try { cb(p); } catch (e) { console.error(e); } }
  request(false);
  return p;
}

async function goTo(text) {
  await ensureGrid();
  const t = String(text || "").trim(), head = V.meshes.get("head");
  if (!t) return null;
  let target = null, what = "", radius = 0.03;
  const lm = t.match(/LOD(\d+) t(\d+) b\(([-\d.]+),([-\d.]+)\)/);
  let warn = "";
  if (/^GF@/.test(t)) {
    const r = await api("grid.resolve", { store, ...D.base, targets: gridTargets(), address: t, accept_inconsistent: true });
    if (r.warnings && r.warnings.length) warn = tr("designer.frag.goto_warning", { warnings: r.warnings.join("; ") });
  }
  if (lm && Number(lm[1]) < head.lods.length && Number(lm[2]) < head.lods[Number(lm[1])].tri) {
    const b1 = Number(lm[3]), b2 = Number(lm[4]);
    target = pointOf(Number(lm[2]), [1 - b1 - b2, b1, b2], Number(lm[1]));
    what = `LOD${lm[1]} t${lm[2]}`;
  } else {
    const r = await api("grid.resolve", { store, ...D.base, targets: gridTargets(), address: t });
    const g = r.nearest_game ?? r.game;
    if (g == null) throw new Error(tr("designer.goto_none", { address: t, note: r.note || tr("designer.goto_no_vertex"), cell: r.cell }));
    target = headPos(g);
    what = r.kind === "vertex" ? `game v${g} = dense ${r.dense} (${r.cell})` : tr("designer.goto_cell", { cell: r.cell, count: r.game_count, game: g });
    if (r.kind !== "vertex") {
      let ext = 0;
      for (const v of r.game_vertices) { const q = headPos(v); ext = Math.max(ext, Math.hypot(q[0] - target[0], q[1] - target[1], q[2] - target[2])); }
      radius = Math.max(0.02, ext * 1.4);
    }
  }
  V.frameBox({ centre: target, radius }, [V.activeCam()]);
  V.flash = { pos: target, until: performance.now() + 2500 };
  D.lastPick = target;
  D.lastGoTo = { text: t, target, what, warning: warn };
  toast(tr("designer.go_to", { what, warn }));
  request(false);
  return D.lastGoTo;
}

function gridApi() {
  return {
    ensure: ensureGrid,
    lastProbe: () => D.probe,
    onProbe: (cb) => { if (typeof cb === "function") D.probeListeners.push(cb); },
    onPin: (cb) => { if (typeof cb === "function") D.pinListeners.push(cb); },
    describe: (tri, bary) => describeAt(0, tri, bary),
    pointOf: (tri, bary) => pointOf(tri, bary, 0),
    normalOf: (tri) => normalOf(tri, 0),
    goTo,
    setMarkers: (id, list) => { V.setMarkers(String(id), list); request(false); },
    character: charTag,
    definition: () => D.grid?.def || null,
  };
}

function setBody(spec) {
  if (spec) D.start.body = JSON.parse(JSON.stringify(spec));
  else delete D.start.body;
  notify("body");
  scheduleDirty();
  scheduleSettle();
  refreshSkin();
}

function skinChanged() {
  for (const cb of D.skinListeners) { try { cb(D.skinStatus); } catch (e) { console.error(e); } }
}

function setSkin(spec) {
  if (spec) D.start.skin = JSON.parse(JSON.stringify(spec));
  else delete D.start.skin;
  scheduleDirty();
  skinChanged();
  refreshSkin();
}

async function refreshSkin() {
  if (D.skinBusy) { D.skinAgain = true; return; }
  const skin = D.start.skin ? JSON.parse(JSON.stringify(D.start.skin)) : null;
  const body = typeof D.start.body?.pack === "string" ? D.start.body.pack : null;
  const key = skin ? JSON.stringify({ skin, body }) : null;
  if (key === D.skinHave) return;
  if (!skin) {
    V.setSkin(0, 0, null);
    V.setBodySkin(0, 0, null);
    D.skinHave = null;
    D.skinStatus = { state: "none" };
    skinChanged();
    request(false);
    return;
  }
  D.skinBusy = true;
  D.skinStatus = { state: "busy" };
  skinChanged();
  try {
    const r = await api("skin.preview", body ? { store, game: D.base.game, skin, body } : { store, game: D.base.game, skin });
    if (r.vertices !== D.n) throw new Error(tr("skin.base_mismatch", { head: D.n, skin: r.vertices }));
    V.setSkin(r.size, r.size, new Uint8Array(bytesOf(r.albedo_rgba_u8_b64)));
    if (r.body?.albedo_rgba_u8_b64) V.setBodySkin(r.body.size, r.body.size, new Uint8Array(bytesOf(r.body.albedo_rgba_u8_b64)));
    else V.setBodySkin(0, 0, null);
    D.skinHave = key;
    D.skinStatus = { state: "ready", problems: [...(r.problems || []), ...(r.body?.error ? [tr("skin.body_failed", { error: r.body.error })] : [])] };
  } catch (e) {
    D.skinHave = undefined;
    D.skinStatus = { state: "error", error: e.message || String(e) };
  } finally {
    D.skinBusy = false;
    skinChanged();
    request(false);
    if (D.skinAgain) { D.skinAgain = false; refreshSkin(); }
  }
}

function setPose(id, positions) {
  if (positions == null) {
    D.poses.delete(id);
  } else {
    const p = positions instanceof Float32Array ? positions : Float32Array.from(positions);
    if (p.length !== D.n * 3) throw new Error(`setPose needs ${D.n * 3} floats (game LOD0 order), got ${p.length}`);
    D.poses.delete(id);
    D.poses.set(id, { positions: p, normals: vertexNormals(p, D.indices, D.n) });
  }
  request(true);
}

function makeApi(panelId) {
  return {
    call: (command, input) => api(command, input ?? {}),
    option: (k) => (params.has(k) ? params.get(k) : null),
    setOption: (k, v) => {
      if (!PROJECT_OPTIONS.includes(k)) throw new Error(`setOption: ${k} is not a project option`);
      if (v) params.set(k, v); else params.delete(k);
      history.replaceState(null, "", `?${params.toString()}`);
      scheduleDirty();
    },
    character: () => JSON.parse(JSON.stringify(settleInput())),
    project: () => P.name || "untitled",
    onCharacterChange: (cb) => { if (typeof cb === "function") D.listeners.push(cb); },
    setPose,
    setExtraMesh: (id, spec) => {
      V.setExtra(String(id), spec || null);
      extraReference(String(id));
      if (D.refSource === "neutral" && !D.neutralQueued && V.vp.some((s) => s.mode === MODE_INDEX.displacement)) {
        D.neutralQueued = true;
        setTimeout(() => { D.neutralQueued = false; ensureReference(); }, 0);
      }
      renderVisibility();
      request(false);
    },
    materialTexture: (width, height, rgba, repeat) => V.materialTexture(width, height, rgba, repeat),
    dropTexture: (t) => { if (t) V.gl.deleteTexture(t); },
    updateExtraMesh: (id, positions, normals) => { const ok = V.updateExtra(String(id), positions, normals || null); request(false); return ok; },
    onPick: (cb, prefix) => { if (typeof cb === "function") D.pickHandlers.push({ cb, only: prefix ? (id) => id.startsWith(prefix) : null }); },
    toClient: (p, clientX, clientY) => V.toClient(p, clientX, clientY),
    showOnly: (prefix, label) => visEdit(label, () => { for (const m of V.meshes.values()) m.visible = m.id.startsWith(prefix); for (const o of V.overlays.values()) o.visible = o.id.startsWith(prefix); }),
    frameMeshes: (positions) => { if (positions && positions.length >= 3) { V.frameBox(V.computeBounds(positions)); request(false); } },
    poseExtraMesh: (id, rotation, centre) => { const ok = V.poseExtra(String(id), rotation || null, centre || null); request(false); return ok; },
    setOverlay: (id, spec) => { V.setOverlay(String(id), spec || null); renderVisibility(); request(false); },
    pushUndo,
    toast,
    tasks: { open: (id) => D.wizards.openTask(id) },
    requestRender: () => request(false),
    grid: gridApi(),
    eyes: { get: () => (D.eyeballs ? JSON.parse(JSON.stringify(D.eyeballs)) : null), set: setEyeballs, rig: () => D.eyerig, placed: () => D.eyesPlaced, hasEyes: () => !!D.eyeBase?.length,
            seated: (rig) => !!D.eyerigSeats?.[rig],
            onChange: (cb) => { if (typeof cb === "function") D.eyeListeners.push(cb); } },
    body: { get: () => (D.start.body ? JSON.parse(JSON.stringify(D.start.body)) : null), set: setBody },
    skin: { get: () => (D.start.skin ? JSON.parse(JSON.stringify(D.start.skin)) : null), set: setSkin, status: () => D.skinStatus, game: () => D.base.game,
            shown: () => V.opts.skin !== false, show: (on) => { V.opts.skin = !!on; saveSettings(); request(false); },
            onChange: (cb) => { if (typeof cb === "function") D.skinListeners.push(cb); } },
    wearLooks: {
      error: (asset) => D.wearLookErrors.get(String(asset)) || null,
      set: (asset, error) => {
        const k = String(asset), was = D.wearLookErrors.get(k) || null, now = error ? String(error) : null;
        if (was === now) return;
        if (now) D.wearLookErrors.set(k, now); else D.wearLookErrors.delete(k);
        for (const cb of D.wearLookListeners) { try { cb(k, now); } catch (e) { console.error(e); } }
      },
      onChange: (cb) => { if (typeof cb === "function") D.wearLookListeners.push(cb); },
      autoColour: (asset) => D.wearAutoColours.get(String(asset)) || null,
      setAutoColour: (asset, tint) => { if (Array.isArray(tint)) D.wearAutoColours.set(String(asset), tint.slice()); else D.wearAutoColours.delete(String(asset)); },
    },
    panel: panelId,
  };
}

function setProbeMode(on) {
  D.probeMode = !!on;
  $("probe-mode").checked = D.probeMode;
  toast(D.probeMode ? tr("designer.probe_on") : tr("designer.probe_off"));
}

function gridControls() {
  $("probe-mode").addEventListener("change", (e) => setProbeMode(e.target.checked));
  $("addr-close").addEventListener("click", () => $("addr").classList.add("hidden"));
  $("addr-copy").addEventListener("click", async () => {
    if (!D.probe) return;
    try { await navigator.clipboard.writeText(D.probe.address); toast(tr("designer.copied")); }
    catch { const r = document.createRange(); r.selectNodeContents($("addr-line")); getSelection().removeAllRanges(); getSelection().addRange(r); toast(tr("designer.clipboard_refused")); }
  });
  $("addr-pin").addEventListener("click", () => {
    if (!D.probe) return;
    if (!D.pinListeners.length) { toast(tr("designer.pins_not_loaded")); return; }
    for (const cb of D.pinListeners) { try { cb(D.probe); } catch (e) { console.error(e); } }
  });
  const go = () => goTo($("goto").value).catch((e) => toast(e.message));
  $("goto-btn").addEventListener("click", go);
  $("goto").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); go(); } if (e.key === "Escape") e.target.blur(); });
  const c = gl.canvas, view = $("view");
  const control = (el) => el !== c && !!el.closest("button, input, select, textarea, label, a, summary, [contenteditable], .vcube");
  let down = null;
  view.addEventListener("pointerdown", (e) => { down = e.button === 0 && !control(e.target) ? { x: e.clientX, y: e.clientY, alt: e.altKey } : null; }, true);
  view.addEventListener("pointerup", (e) => {
    const d = down;
    down = null;
    if (!d || Math.hypot(e.clientX - d.x, e.clientY - d.y) > 4) return;
    const b = c.getBoundingClientRect();
    if (e.clientX < b.left || e.clientX >= b.right || e.clientY < b.top || e.clientY >= b.bottom) return;
    if (!(d.alt || D.probeMode)) {
      for (const h of D.pickHandlers) h.cb(V.pick(e.clientX, e.clientY, h.only));
      return;
    }
    probeAt(e.clientX, e.clientY).catch((err) => toast(tr("designer.err.probe", { error: err.message })));
  }, true);
  let hoverAt = 0, hoverT = 0;
  const hover = (x, y) => {
    hoverAt = performance.now();
    let next = null;
    if (V.opts.faceGrid && D.grid) {
      const hit = V.pick(x, y);
      if (hit && hit.mesh === "head") {
        const q = describeAt(hit.lod, hit.triangle, hit.bary, hit.point);
        next = { pos: hit.point, slot: hit.slot, text: q.vcell === q.cell ? q.cell : `${q.cell} (v in ${q.vcell})` };
      }
    }
    if (JSON.stringify(next) !== JSON.stringify(V.hover)) { V.hover = next; request(false); }
  };
  view.addEventListener("pointermove", (e) => {
    clearTimeout(hoverT);
    if (e.buttons) return;
    if (performance.now() - hoverAt > 80) hover(e.clientX, e.clientY);
    else hoverT = setTimeout(() => hover(e.clientX, e.clientY), 90);
  });
  view.addEventListener("pointerleave", () => { clearTimeout(hoverT); if (V.hover) { V.hover = null; request(false); } });
}

window.GF = {
  version: 1,
  registerPanel(def) {
    if (!def || typeof def.id !== "string" || typeof def.mount !== "function") throw new Error("registerPanel needs { id, title, order, mount(rootEl, api) }");
    D.panelDefs.push(def);
  },
};

async function loadPanels() {
  const box = $("panels");
  let ids = [];
  try { ids = await (await fetch("panels/index.json", { cache: "no-store" })).json(); } catch (e) { box.innerHTML = `<div class="note">${escapeHtml(tr("designer.no_panels", { error: e.message }))}</div>`; return; }
  if (!Array.isArray(ids)) ids = [];
  for (const [k, id] of ids.entries()) {
    if (typeof id !== "string" || !/^[A-Za-z0-9_-]+$/.test(id)) continue;
    const before = D.panelDefs.length;
    try { await import(`./panels/${id}.js`); } catch (e) { D.panels.push({ id, error: e.message }); box.insertAdjacentHTML("beforeend", `<div class="note">${escapeHtml(tr("designer.panel_load_failed", { id, error: e.message }))}</div>`); continue; }
    for (const def of D.panelDefs.slice(before)) def._index = k;
  }
  const defs = [...D.panelDefs].sort((a, b) => (a.order ?? a._index ?? 0) - (b.order ?? b._index ?? 0) || (a._index ?? 0) - (b._index ?? 0));
  for (const def of defs) {
    const d = document.createElement("details");
    d.className = "panel";
    d.dataset.panel = def.id;
    d.open = true;
    d.innerHTML = `<summary>${escapeHtml(tr(`panel.${def.id}`, null, def.title || def.id))}</summary><div class="panel-body"></div>`;
    box.appendChild(d);
    try {
      const ret = def.mount(d.querySelector(".panel-body"), makeApi(def.id)) || {};
      const getState = typeof ret.getState === "function" ? ret.getState : typeof def.getState === "function" ? def.getState : null;
      const setState = typeof ret.setState === "function" ? ret.setState : typeof def.setState === "function" ? def.setState : null;
      if (getState || setState) D.panelHooks.set(def.id, { getState, setState, neutral: typeof ret.neutralReferences === "function" ? ret.neutralReferences : null });
      D.panels.push({ id: def.id, mounted: true, state: !!getState });
    }
    catch (e) { d.querySelector(".panel-body").innerHTML = `<div class="note">${escapeHtml(tr("designer.mount_failed", { error: e.message }))}</div>`; D.panels.push({ id: def.id, error: e.message }); }
  }
  renderVisibility();
  if (D.settled) notify("settle", { positions: D.settledPositions, measurements: D.settled.measurements, revision: D.settled.revision, placement: D.settled.placement });
}

async function save() {
  const out = $("out").value.trim();
  if (!out) { $("saved").textContent = tr("designer.give_path"); return; }
  try {
    const input = { ...settleInput(), out };
    delete input.eyes;
    const r = await api("designer.save", input);
    $("saved").textContent = tr("designer.saved_spec", { out: r.path || r.out, revision: r.revision });
  } catch (e) {
    $("saved").textContent = e.message;
  }
}

const P = D.project;
const PROJECT_OPTIONS = ["macro", "eyes", "face_morphs", "face_prefix"];
const RKEY = "gazeforge.designer.recent";
const rootArg = () => (opt("root") ? { root: opt("root") } : {});
const slotName = () => P.name || "untitled";

function viewerState() {
  return JSON.parse(JSON.stringify({
    opts: V.opts, layout: V.layout, active: V.active, vp: V.vp, link: D.link, refSource: D.refSource, preset: D.preset,
    cams: V.cams.map((c) => ({ yaw: c.goal.yaw, pitch: c.goal.pitch, dist: c.goal.dist, target: c.goal.target, fov: c.goal.fov, ortho: c.ortho, name: c.name })),
    visibility: visState(),
  }));
}

function applyViewerState(s) {
  if (!s || typeof s !== "object" || !s.opts) return;
  applySettings(s);
  const o = s.opts;
  if (o.box && Array.isArray(o.box.lo) && Array.isArray(o.box.hi)) Object.assign(V.opts.box, { on: !!o.box.on, lo: o.box.lo.slice(0, 3), hi: o.box.hi.slice(0, 3) });
  if (Number.isInteger(o.hiddenRegions)) V.opts.hiddenRegions = o.hiddenRegions;
  if (Array.isArray(s.cams)) s.cams.slice(0, 4).forEach((c, i) => {
    if (!c) return;
    V.cams[i].set({ yaw: c.yaw, pitch: c.pitch, dist: c.dist, target: c.target, fov: c.fov, ortho: !!c.ortho }, true);
    if (typeof c.name === "string") V.cams[i].name = c.name;
  });
  if (Number.isInteger(s.active)) V.active = Math.max(0, Math.min(s.active, LAYOUTS[V.layout].length - 1));
  if (Array.isArray(s.visibility)) for (const [kind, id, on] of s.visibility) {
    const t = kind === "mesh" ? meshByKey(id) : V.overlays.get(id);
    if (t) t.visible = !!on; else if (kind === "mesh") V.keyVis.set(id, !!on); else V.overlayVis.set(id, !!on);
  }
  $("preset").value = D.preset;
  $("ref").value = D.refSource;
  refreshOpts();
  refreshToolbar();
  renderRegions();
  renderVisibility();
  if (V.vp.some((x) => x.mode === MODE_INDEX.displacement)) ensureReference();
  if (needUV() && !D.placedUVs) settle();
  request(false);
}

function panelStates() {
  const out = {};
  for (const [id, h] of D.panelHooks) {
    if (!h.getState) continue;
    try { out[id] = JSON.parse(JSON.stringify(h.getState() ?? null)); } catch (e) { console.warn(`panel ${id} getState: ${e.message}`); }
  }
  return out;
}

function applyPanelStates(states) {
  if (!states || typeof states !== "object") return;
  for (const [id, s] of Object.entries(states)) {
    const h = D.panelHooks.get(id);
    if (!h?.setState) continue;
    try { h.setState(s); } catch (e) { toast(tr("designer.panel_restore_failed", { id, error: e.message })); }
  }
}

function characterInput() {
  const c = settleInput();
  for (const k of ["store", "eyes", "uvs", "fast"]) delete c[k];
  return JSON.parse(JSON.stringify(c));
}

const keepsEmpty = (k) => k === "face_prefix";

function currentOptions() {
  const o = {};
  for (const k of PROJECT_OPTIONS) if (opt(k) || (keepsEmpty(k) && params.has(k))) o[k] = params.get(k);
  return o;
}

function projectSig() {
  return JSON.stringify({ c: characterInput(), p: panelStates(), n: $("p-notes").value, o: currentOptions() });
}

function scheduleDirty() {
  if (P.dirtyTimer) return;
  P.dirtyTimer = setTimeout(() => { P.dirtyTimer = 0; updateDirty(); }, 0);
}

function updateDirty() {
  if (!D.ready || P.savedSig === null) return;
  P.dirty = P.recovered || P.relinked || projectSig() !== P.savedSig;
  const label = P.name || tr("designer.untitled");
  $("p-name").textContent = label;
  $("p-name").classList.toggle("dirty", P.dirty);
  $("p-name").title = P.dirty ? tr("designer.unsaved") : tr("designer.saved");
  document.title = tr("designer.doc_title", { dirty: P.dirty ? "* " : "", name: label });
}

function projectInput(name) {
  const doc = P.doc, a = P.active;
  const chars = doc ? doc.characters.map((c, i) => (i === a ? { id: c.id, designer: characterInput(), history: c.history } : { id: c.id, spec: c.spec, history: c.history }))
    : [{ id: "c1", designer: characterInput() }];
  return { name, ...rootArg(), store, characters: chars, active: a, panels: panelStates(), viewer: viewerState(), notes: $("p-notes").value, options: currentOptions() };
}

function readRecent() { try { const r = JSON.parse(localStorage.getItem(RKEY) || "[]"); return Array.isArray(r) ? r.filter((x) => typeof x === "string") : []; } catch { return []; } }
function addRecent(name) { try { localStorage.setItem(RKEY, JSON.stringify([name, ...readRecent().filter((x) => x !== name)].slice(0, 8))); } catch {} }

async function renderRecent() {
  const sel = $("p-recent");
  let names = readRecent();
  try {
    const l = await api("project.list", rootArg());
    const have = new Set(l.projects.filter((p) => !p.error).map((p) => p.name));
    names = [...names.filter((n) => have.has(n)), ...l.projects.filter((p) => !p.error && !names.includes(p.name)).map((p) => p.name)].slice(0, 8);
  } catch {}
  sel.innerHTML = `<option value="">${tr("ui.option.recent")}</option>` + names.map((n) => `<option value="${escapeHtml(n)}">${escapeHtml(n)}</option>`).join("");
}

function renderProjectTab() {
  const doc = P.doc;
  $("p-info").textContent = doc
    ? tr("designer.project_info", { name: doc.name, modified: localTime(doc.modified), created: localTime(doc.created), store: doc.store })
    : tr("designer.project_unsaved");
  $("p-info").title = doc ? tr("designer.project_info_title", { pack: doc.base.pack, blobs: doc.base.blobs }) : "";
  $("p-chars").innerHTML = (doc ? doc.characters : [{ id: "c1", name: D.start.name, revision: "", history: [] }])
    .map((c, i) => `<li class="${i === P.active ? "now" : ""}" data-i="${i}" title="${escapeHtml(`${c.id} ${c.revision || ""}`)}">${escapeHtml(c.name)} <span class="muted">· ${tr("designer.revisions", { n: (c.history || []).length })}</span></li>`).join("");
  $("p-export").disabled = !P.name;
}

function leave(url) {
  P.leaving = true;
  location.href = url;
}

function projectUrl(name, extra = {}) {
  const q = new URLSearchParams();
  for (const k of ["root", "fast", "measure"]) if (params.get(k)) q.set(k, params.get(k));
  if (name) q.set("project", name);
  for (const [k, v] of Object.entries(extra)) if (v != null && (v !== "" || keepsEmpty(k))) q.set(k, String(v));
  return `${location.pathname}?${q}`;
}

function dialog({ title, note = "", name = null, list = null, ok = tr("ui.p-dlg-ok") }) {
  return new Promise((resolve) => {
    const box = $("p-dialog"), input = $("p-dlg-name"), ul = $("p-dlg-list");
    $("p-dlg-title").textContent = title;
    $("p-dlg-note").textContent = note;
    $("p-dlg-ok").textContent = ok;
    input.classList.toggle("hidden", name === null);
    input.value = name ?? "";
    ul.innerHTML = "";
    let picked = null;
    for (const it of list || []) {
      const li = document.createElement("li");
      li.textContent = it.label;
      li.dataset.value = it.value;
      li.addEventListener("click", () => { picked = it.value; ul.querySelectorAll("li").forEach((x) => x.classList.toggle("now", x === li)); });
      li.addEventListener("dblclick", () => { picked = it.value; done(true); });
      ul.appendChild(li);
    }
    const done = (yes) => {
      box.classList.add("hidden");
      $("p-dlg-ok").onclick = $("p-dlg-cancel").onclick = input.onkeydown = null;
      P.dialogDone = null;
      resolve(yes ? (name !== null ? input.value.trim() : list ? picked : true) : null);
    };
    P.dialogDone = done;
    $("p-dlg-ok").onclick = () => done(true);
    $("p-dlg-cancel").onclick = () => done(false);
    input.onkeydown = (e) => { if (e.key === "Enter") done(true); if (e.key === "Escape") done(false); };
    box.classList.remove("hidden");
    if (name !== null) input.focus();
  });
}

async function confirmDiscard(what) {
  updateDirty();
  if (!P.dirty) return true;
  return !!(await dialog({ title: tr("designer.unsaved"), note: tr("designer.discard_note", { name: P.name || tr("designer.untitled"), what }), ok: tr("designer.discard_changes") }));
}

async function saveProject(asName) {
  const name = asName || P.name;
  if (!name) return saveProjectAs();
  P.saveError = null;
  if (D.start.macros && !D.macros?.available) { toast(tr("designer.needs_macro")); return false; }
  const was = P.name;
  const ownedSlot = !P.slotShared;
  P.saving = true;
  try {
    const r = await api("project.save", { ...projectInput(name), ...(ownedSlot && !P.slotShared ? {} : { keep_recovery: true }) });
    if (!was && name !== "untitled" && ownedSlot && !P.slotShared && P.recoveryOffer?.name !== "untitled") { try { await api("project.discard", { name: "untitled", ...rootArg() }); } catch {} }
    if (P.recoveryOffer?.name === name) {
      P.recoveryOffer = null;
      $("p-recover").classList.add("hidden");
      request(false);
    }
    P.name = name;
    await claimSlot();
    P.doc = r.project;
    P.recovered = false;
    P.relinked = false;
    P.autosaved = false;
    P.savedSig = projectSig();
    params.set("project", name);
    params.delete("recovery");
    params.delete("spec");
    history.replaceState(null, "", `${location.pathname}?${params}`);
    addRecent(name);
    renderRecent();
    renderProjectTab();
    updateDirty();
    $("p-status").textContent = tr("designer.project_saved", { path: r.path, bytes: r.bytes, modified: localTime(r.modified) });
    toast(tr("designer.saved_name", { name }));
    return true;
  } catch (e) {
    P.saveError = e.plain || e.message;
    $("p-status").textContent = tr("designer.save_failed", { error: e.message });
    toast(tr("designer.save_failed", { error: e.message }));
    return false;
  } finally { P.saving = false; }
}

async function saveProjectAs() {
  let name = P.name || D.start.name || "", note = tr("designer.name_rule");
  for (;;) {
    name = await dialog({ title: tr("designer.save_as_title"), note, name, ok: tr("designer.save") });
    if (!name) return false;
    if (await saveProject(name)) return true;
    if (!P.saveError) return false;
    note = tr("designer.save_failed", { error: P.saveError });
  }
}

async function openProject(name) {
  if (!name) {
    let items = [];
    try { items = (await api("project.list", rootArg())).projects.filter((p) => !p.error).map((p) => ({ value: p.name, label: tr("designer.project_row", { name: p.name, modified: localTime(p.modified), count: p.characters }) })); } catch (e) { toast(e.message); return; }
    if (!items.length) { toast(tr("designer.no_projects")); return; }
    name = await dialog({ title: tr("designer.open_title"), list: items, ok: tr("designer.open") });
    if (!name) return;
  }
  if (!(await confirmDiscard(tr("designer.frag.opening", { name })))) return;
  leave(projectUrl(name));
}

async function newProject() {
  if (!(await confirmDiscard(tr("designer.frag.new_project")))) return;
  try { localStorage.removeItem("gf.stitch.v1"); } catch {}
  leave(projectUrl(null, { store, ...currentOptions() }));
}

async function autosave(reason = "settle") {
  if (!D.ready || P.saving || P.autosaving || P.slotShared || P.recoveryCheck || P.recoveryOffer?.name === slotName()) return;
  updateDirty();
  const name = slotName();
  if (!P.dirty) {
    if (P.autosaved) { P.autosaved = false; try { await api("project.discard", { name, ...rootArg() }); } catch {} }
    return;
  }
  const sig = projectSig();
  if (reason === "settle" && sig === P.lastAutoSig) return;
  P.autosaving = true;
  try {
    const r = await api("project.save", { ...projectInput(name), recovery: true });
    P.autosaved = true;
    P.lastAutoSig = sig;
    P.autosaves++;
    P.lastAutosave = r.modified;
    P.unresolved = r.unresolved || [];
    $("p-status").textContent = tr("designer.autosaved", { reason, modified: localTime(r.modified) }) + (P.unresolved.length ? tr("designer.not_found_suffix", { list: unresolvedText(P.unresolved) }) : "");
  } catch (e) {
    $("p-status").textContent = tr("designer.autosave_failed", { error: e.message });
  } finally { P.autosaving = false; }
}

function unresolvedText(list) {
  return list.map((u) => `${u.role} (${u.path})`).join(", ");
}

function relinkDialog(unresolved, message, given) {
  return new Promise((resolve) => {
    const box = $("p-relink"), rows = $("p-relink-rows");
    $("p-relink-note").textContent = tr("designer.relink_note", { message });
    rows.innerHTML = "";
    const items = [];
    for (const u of unresolved) {
      const row = document.createElement("div");
      row.className = "relink-row";
      row.dataset.role = u.role;
      const label = document.createElement("label");
      label.textContent = `${u.role} (${u.kind}${u.file ? `, ${u.file}` : ""})`;
      const why = document.createElement("div");
      why.className = "note";
      why.textContent = u.reason || "";
      const input = document.createElement("input");
      input.type = "text";
      input.className = "wide";
      input.placeholder = tr("designer.relink_path");
      input.value = given[u.role] || "";
      row.append(label, why, input);
      let skip = null;
      if (u.optional) {
        const l = document.createElement("label");
        skip = document.createElement("input");
        skip.type = "checkbox";
        l.append(skip, document.createTextNode(" " + tr("designer.open_without")));
        row.append(l);
      }
      rows.append(row);
      items.push({ role: u.role, input, skip });
    }
    const done = (yes) => {
      box.classList.add("hidden");
      $("p-relink-ok").onclick = $("p-relink-cancel").onclick = null;
      if (!yes) { resolve(null); return; }
      const resources = {}, skip = [];
      for (const it of items) {
        if (it.skip?.checked) skip.push(it.role);
        else if (it.input.value.trim()) resources[it.role] = it.input.value.trim();
      }
      resolve({ resources, skip });
    };
    $("p-relink-ok").onclick = () => done(true);
    $("p-relink-cancel").onclick = () => done(false);
    box.classList.remove("hidden");
    items[0]?.input.focus();
  });
}

async function startCard() {
  const card = document.createElement("div");
  card.className = "start-card";
  card.innerHTML = `<h2>${tr("designer.start.title")}</h2><p class="note">${tr("designer.start.note")}</p>
    <label>${tr("designer.start.store")}<input id="sc-store" type="text" placeholder="${tr("designer.start.store_hint")}"></label>
    <label>${tr("designer.start.macro")}<input id="sc-macro" type="text" placeholder="${tr("designer.start.macro_hint")}"></label>
    <div class="buttons"><button id="sc-open">${tr("designer.start.open")}</button><button id="sc-setup">${tr("designer.start.setup")}</button></div>
    <h3>${tr("designer.start.projects")}</h3><div id="sc-projects" class="note">${tr("designer.start.no_projects")}</div>`;
  $("view").appendChild(card);
  const remembered = (k) => { try { return localStorage.getItem(k) || ""; } catch { return ""; } };
  $("sc-store").value = remembered("gf.lastStore");
  $("sc-macro").value = remembered("gf.lastMacro");
  const open = () => {
    const s = $("sc-store").value.trim(), m = $("sc-macro").value.trim();
    if (!s) { $("sc-store").focus(); return; }
    leave(projectUrl(null, { store: s, macro: m }));
  };
  $("sc-open").addEventListener("click", open);
  for (const id of ["sc-store", "sc-macro"]) $(id).addEventListener("keydown", (e) => { if (e.key === "Enter") open(); });
  $("sc-setup").addEventListener("click", () => D.wizards.open().catch((e) => toast(tr("designer.err.tasks", { error: e.message }))));
  try {
    const projects = (await api("project.list", rootArg())).projects.filter((p) => !p.error);
    if (projects.length) {
      const box = $("sc-projects");
      box.textContent = "";
      for (const p of projects) {
        const b = document.createElement("button");
        b.textContent = tr("designer.project_row", { name: p.name, modified: localTime(p.modified), count: p.characters });
        b.addEventListener("click", () => leave(projectUrl(p.name)));
        box.appendChild(b);
      }
    }
  } catch {}
}

function localTime(iso) {
  return Number.isNaN(Date.parse(iso)) ? iso : new Date(iso).toLocaleString();
}

async function holdSlot(name) {
  if (P.slotLock?.name === name) return true;
  P.slotLock?.release();
  P.slotLock = null;
  if (P.slotWait && P.slotWait.name !== name) {
    P.slotWait.ctl.abort();
    P.slotWait = null;
  }
  if (!navigator.locks) return true;
  const release = await new Promise((resolve) => {
    navigator.locks.request(`gf-slot:${name}`, { ifAvailable: true }, (lock) => (lock ? new Promise((done) => resolve(done)) : resolve(null)));
  });
  if (!release) return P.slotLock?.name === name;
  P.slotLock = { name, release };
  return true;
}

function waitSlot(name) {
  if (!navigator.locks || P.slotWait?.name === name) return;
  const ctl = new AbortController();
  P.slotWait = { name, ctl };
  navigator.locks.request(`gf-slot:${name}`, { signal: ctl.signal }, () => {
    if (P.slotWait?.ctl !== ctl || name !== slotName()) return;
    return new Promise((release) => {
      P.slotWait = null;
      P.slotLock = { name, release };
      P.slotShared = false;
      $("p-status").textContent = tr("designer.slot_free", { name });
      offerRecovery();
    });
  }).catch(() => {});
}

async function claimSlot() {
  P.slotShared = !(await holdSlot(slotName()));
  if (P.slotShared) {
    $("p-status").textContent = tr("designer.slot_shared", { name: slotName() });
    waitSlot(slotName());
  }
  return !P.slotShared;
}

async function offerRecovery() {
  P.recoveryCheck = (P.recoveryCheck || 0) + 1;
  try {
    if (!(await claimSlot()) || P.recovered) return;
    let slot = null;
    try { slot = (await api("project.list", rootArg())).recoveries.find((r) => r.name === slotName() && r.newer_than_saved); } catch {}
    if (slot) showRecovery(slot);
  } finally { P.recoveryCheck--; }
}

function showRecovery(slot) {
  P.recoveryOffer = slot;
  $("p-recover-text").textContent = tr("designer.recover", { name: slot.name, modified: localTime(slot.modified) });
  $("p-recover").classList.remove("hidden");
  request(false);
}

function buildProjectControls() {
  $("p-new").addEventListener("click", newProject);
  $("p-open").addEventListener("click", () => openProject());
  $("p-save").addEventListener("click", () => saveProject());
  $("p-saveas").addEventListener("click", saveProjectAs);
  $("p-recent").addEventListener("input", (e) => { const n = e.target.value; e.target.value = ""; if (n) openProject(n); });
  $("p-notes").addEventListener("input", scheduleDirty);
  $("p-export").addEventListener("click", async () => {
    try { const r = await api("project.export", { name: P.name, ...rootArg() }); $("p-status").textContent = tr("designer.portable", { out: r.out, bytes: r.bytes, blobs: r.character_blobs }); }
    catch (e) { $("p-status").textContent = tr("designer.export_failed", { error: e.message }); }
  });
  $("p-chars").addEventListener("click", async (e) => {
    const li = e.target.closest("li");
    if (!li || !P.doc || Number(li.dataset.i) === P.active) return;
    if (!(await confirmDiscard(tr("designer.frag.switching")))) return;
    leave(projectUrl(P.name, { character: li.dataset.i }));
  });
  $("p-restore").addEventListener("click", async () => {
    const name = P.recoveryOffer?.name || slotName();
    updateDirty();
    if (P.dirty && !(await dialog({ title: tr("designer.unsaved"), note: tr("designer.restore_note", { name: P.name || tr("designer.untitled") }), ok: tr("designer.discard_changes") }))) return;
    $("p-recover").classList.add("hidden");
    leave(projectUrl(name, { recovery: 1, ...(name === "untitled" ? { store } : {}) }));
  });
  $("p-discard").addEventListener("click", async () => {
    const name = P.recoveryOffer?.name || slotName();
    $("p-recover").classList.add("hidden");
    request(false);
    try { await api("project.discard", { name, ...rootArg() }); toast(tr("designer.autosave_discarded")); } catch (e) { toast(e.message); }
    P.recoveryOffer = null;
    scheduleDirty();
  });
  window.addEventListener("beforeunload", (e) => {
    updateDirty();
    if (P.dirty && !P.leaving) { e.preventDefault(); e.returnValue = ""; }
  });
  P.timer = setInterval(() => autosave("timer"), 60000);
  renderRecent();
  renderProjectTab();
}

async function loadProjectDoc() {
  const name = params.get("project");
  if (!name) return null;
  const recovery = params.get("recovery") === "1";
  let extra = {}, r;
  for (;;) {
    try {
      r = await api("project.load", { name, recovery, ...rootArg(), ...extra });
      break;
    } catch (e) {
      const un = e.details?.unresolved;
      if (!Array.isArray(un) || !un.length) throw e;
      const answer = await relinkDialog(un, e.message, extra.resources || {});
      if (!answer) throw e;
      extra = { resources: { ...(extra.resources || {}), ...answer.resources }, skip: [...new Set([...(extra.skip || []), ...answer.skip])] };
      P.relinked = true;
    }
  }
  const doc = r.project;
  P.loadUnresolved = Object.entries(r.checked?.resources || {}).filter(([, v]) => v.unresolved).map(([role, v]) => ({ role, path: v.hint, reason: v.unresolved }));
  P.name = name === "untitled" ? null : name;
  P.doc = name === "untitled" ? null : doc;
  P.recovered = recovery;
  P.loadReport = r.checked;
  if (!params.get("store")) { store = doc.store; params.set("store", store); }
  for (const k of PROJECT_OPTIONS) {
    const v = doc.options?.[k];
    if (typeof v === "string" && (v || keepsEmpty(k)) && !(params.get(k) || (keepsEmpty(k) && params.has(k)))) params.set(k, v);
  }
  history.replaceState(null, "", `${location.pathname}?${params}`);
  const k = params.get("character") !== null ? Number(params.get("character")) : doc.active ?? 0;
  P.active = Number.isInteger(k) && k >= 0 && k < doc.characters.length ? k : 0;
  $("p-notes").value = doc.notes || "";
  if (P.name) addRecent(P.name);
  return doc;
}

function wireTasks() {
  D.wizards = createWizards({
    api, root: $("wizard"), toast,
    showMesh: (id, spec) => { if (!V) return false; V.setExtra(id, spec); renderVisibility(); request(false); return true; },
    canShow: () => !!V,
    openSpec: (s, spec) => { const q = new URLSearchParams(location.search); if (s || store) q.set("store", s || store); q.set("spec", spec); location.search = q.toString(); },
    prepare: async () => {
      if (!store || !D.base) return { project: P.name || "untitled", values: store ? { store } : {}, after: async () => ({}) };
      return {
        project: P.name || "untitled",
        values: { store, ...D.base, ...(opt("macro") ? { macro: opt("macro") } : {}) },
        after: async (dir) => {
          const spec = `${dir}/character.gfchar.json`;
          const input = { ...settleInput(), out: spec };
          delete input.eyes;
          await api("designer.save", input);
          return { character: { store, spec }, export: { out: `${dir}/export.glb` } };
        },
      };
    },
  });
}

async function main() {
  await loadLocale(params.get("lang") || navigator.language);
  applyDom();
  $("tasks-btn").addEventListener("click", () => D.wizards.open().catch((e) => toast(tr("designer.err.tasks", { error: e.message }))));
  wireTasks();
  const doc = await loadProjectDoc();
  if (!store) {
    setStatus("preview", tr("designer.no_store"));
    $("label").textContent = "";
    startCard();
    return;
  }
  try { localStorage.setItem("gf.lastStore", store); if (opt("macro")) localStorage.setItem("gf.lastMacro", opt("macro")); } catch {}
  const startFrom = doc ? { character: doc.characters[P.active].spec } : { spec: opt("spec") };
  const sl = await api("designer.sliders", { store, ...startFrom, macro: opt("macro"), game: opt("game") });
  D.base = { pack: sl.pack, catalog: sl.catalog, game: sl.game };
  D.start = sl.start;
  D.eyeballs = sl.start.eyeballs ?? null;
  D.eyerig = sl.eyerig ?? null;
  D.eyerigSeats = sl.eyerig_seats || {};
  if (!D.eyeballs && D.eyerig && !opt("eyes")) {
    D.eyeballs = defaultEyeballs(null);
    D.start.eyeballs = defaultEyeballs(null);
  }
  D.categories = sl.categories;
  D.macros = sl.macros;
  const order = [...sl.targets].sort((a, b) => a.category.localeCompare(b.category) || a.id.localeCompare(b.id));
  const pack = await api("designer.pack", { store, ...D.base, targets: order.map((t) => t.id) });
  D.targets = pack.targets.map((id) => order.find((t) => t.id === id));
  D.w = D.targets.map((t) => D.start.weights[t.id] || 0);
  D.w0 = D.w.slice();
  const hex = pack.blob.replace("sha256:", "");
  const blob = await (await fetch(`/v1/blob/${hex}?store=${encodeURIComponent(store)}`)).arrayBuffer();
  await loadKernel(pack, blob);
  gl = await context();
  if (!gl) throw new Error(tr("designer.no_webgl"));
  for (let attempt = 0; !V; attempt++) {
    if (gl.isContextLost()) await new Promise((r) => { gl.canvas.addEventListener("webglcontextrestored", r, { once: true }); setTimeout(r, 15000); });
    try { V = new Viewer(gl, $("vps")); } catch (e) { if (!gl.isContextLost() || attempt >= 2) throw e; }
  }
  D.viewer = V;
  D.renderer = V.renderer;
  await loadScene();
  if (D.start.skin) refreshSkin();
  buildRegions();
  applySettings(loadSettings());
  buildMacros();
  buildSliders();
  buildControls();
  interaction();
  gridControls();
  D.cube = new ViewCube($("cubes"), V, cubeActions);
  $("out").value = opt("out") || "";
  $("save").addEventListener("click", save);
  D.pack = pack;
  await settle();
  const a = views().anchor;
  V.bounds = V.computeBounds(a);
  V.frameBox(V.bounds, V.cams, true);
  if (V.vp.some((s) => s.mode === MODE_INDEX.displacement)) ensureReference();
  request(true);
  await loadPanels();
  if (doc) {
    applyViewerState(doc.viewer);
    applyPanelStates(doc.panels);
  }
  buildProjectControls();
  if (P.loadUnresolved?.length) $("p-status").textContent = tr("designer.not_found", { list: unresolvedText(P.loadUnresolved) });
  else if (P.relinked) $("p-status").textContent = tr("designer.relinked");
  D.ui = { setMode, setLod, setLayout, namedView, homeView, setTheme, cube: { snap: cubeSnap, pointOf: (slot, name) => D.cube.pointOf(slot, name), buttonOf: (slot, act) => D.cube.buttonOf(slot, act) }, toggleOrtho, setFov, frameHead, frameSelection, applyPreset, toggleOpt, refreshOpts, undo, redo, historyTo, setVisible, isolate, showAll,
           setRegionMask, screenshot, showTab, ensureReference, settle, pushUndo, setPose, api: makeApi("harness"), macroReady: (name) => !!macroSampled(name),
           grid: { ensureGrid, probeAt, goTo, describeAt, pointOf, toLod0, setProbeMode, headPos },
           project: { save: saveProject, saveAs: saveProjectAs, open: openProject, newProject, autosave, viewerState, applyViewerState, panelStates, projectSig, updateDirty, dialog } };
  D.ready = true;
  $("eye-add").addEventListener("click", addEyes);
  $("eye-hide").addEventListener("click", () => { try { localStorage.setItem("gf.eyeNoteHidden", "1"); } catch {} eyeNote(); });
  eyeNote();
  P.savedSig = projectSig();
  updateDirty();
  D.listeners.push((s, info) => { if (info.kind === "settle") autosave("settle"); });
  offerRecovery();
}

setTheme(D.theme, false);
main().catch((e) => { setStatus("preview", tr("designer.err.main", { error: e.message })); D.error = e.message; console.error(e); });
