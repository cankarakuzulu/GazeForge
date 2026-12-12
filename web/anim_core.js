export const ANIM_FORMAT = "gazeforge-anim/1";
export const EASES = ["step", "linear", "sin_in", "sin_out", "sin_in_out", "exp_in", "exp_out", "exp_in_out", "bounce_in", "bounce_out",
  "bounce_in_out", "elastic_in", "elastic_out", "elastic_in_out", "cubic"];
export const DEFAULT_HANDLES = [0.42, 0, 0.58, 1];

export class ClipError extends Error {
  constructor(key, vars = {}) {
    super(key);
    this.key = key;
    this.vars = vars;
  }
}

export async function loadClipEngine(source = "gf_wasm.wasm") {
  const bytes = typeof source === "string" ? await (await fetch(source)).arrayBuffer() : source;
  const { instance } = await WebAssembly.instantiate(bytes, {});
  return new ClipEngine(instance.exports);
}

export class ClipEngine {
  constructor(exports) {
    this.w = exports;
    this.enc = new TextEncoder();
    this.dec = new TextDecoder();
  }

  text(ptr, len) {
    return this.dec.decode(new Uint8Array(this.w.memory.buffer, ptr, len));
  }

  rig(doc) {
    const w = this.w;
    const bytes = this.enc.encode(JSON.stringify(doc));
    const p = w.gf_alloc(bytes.length);
    new Uint8Array(w.memory.buffer, p, bytes.length).set(bytes);
    const h = w.gf_rig_open(p, bytes.length);
    w.gf_free(p, bytes.length);
    if (!h) throw new ClipError("anim.error.clip", { reason: this.text(w.gf_clip_error_ptr(), w.gf_clip_error_len()) });
    let open = true;
    return { h, close: () => { if (open) { w.gf_rig_close(h); open = false; } } };
  }

  open(clip, rig = null) {
    const w = this.w;
    const bytes = this.enc.encode(JSON.stringify(clip));
    const p = w.gf_alloc(bytes.length);
    new Uint8Array(w.memory.buffer, p, bytes.length).set(bytes);
    const h = w.gf_clip_open_rig(p, bytes.length, rig ? rig.h : 0);
    w.gf_free(p, bytes.length);
    if (!h) throw new ClipError("anim.error.clip", { reason: this.text(w.gf_clip_error_ptr(), w.gf_clip_error_len()) });
    const layout = JSON.parse(this.text(w.gf_clip_layout_ptr(h), w.gf_clip_layout_len(h)));
    const face = layout.face || [];
    const n = 4 * layout.rotations.length + 3 * layout.translations.length + layout.weights.length + layout.values.length + face.length;
    let open = true;
    return {
      layout,
      sample: (t) => {
        if (!open) throw new ClipError("anim.error.closed");
        const s = new Float64Array(w.memory.buffer, w.gf_clip_sample(h, t), n);
        let k = 0;
        const out = { rotations: new Map(), translations: new Map(), weights: new Map(), values: new Map(), face: new Map() };
        for (const b of layout.rotations) { out.rotations.set(b, [s[k], s[k + 1], s[k + 2], s[k + 3]]); k += 4; }
        for (const b of layout.translations) { out.translations.set(b, [s[k], s[k + 1], s[k + 2]]); k += 3; }
        for (const [m, t2] of layout.weights) out.weights.set(`${m}/${t2}`, s[k++]);
        for (const v of layout.values) out.values.set(v, s[k++]);
        for (const f of face) out.face.set(f, s[k++]);
        return out;
      },
      close: () => { if (open) { w.gf_clip_close(h); open = false; } },
    };
  }

  bake(clip, glb, name) {
    const w = this.w;
    const put = (bytes) => {
      const p = w.gf_alloc(bytes.length);
      new Uint8Array(w.memory.buffer, p, bytes.length).set(bytes);
      return [p, bytes.length];
    };
    const args = [put(this.enc.encode(JSON.stringify(clip))), put(glb), put(this.enc.encode(name))];
    const n = w.gf_clip_bake(...args.flat());
    for (const [p, len] of args) w.gf_free(p, len);
    if (!n) throw new ClipError("anim.error.bake", { reason: this.text(w.gf_clip_error_ptr(), w.gf_clip_error_len()) });
    return new Uint8Array(w.memory.buffer, w.gf_clip_bake_ptr(), n).slice();
  }

  retarget(clip, fromDoc, toDoc) {
    const w = this.w;
    const put = (bytes) => {
      const p = w.gf_alloc(bytes.length);
      new Uint8Array(w.memory.buffer, p, bytes.length).set(bytes);
      return [p, bytes.length];
    };
    const args = [clip, fromDoc, toDoc].map((v) => put(this.enc.encode(JSON.stringify(v))));
    const n = w.gf_clip_retarget(...args.flat());
    for (const [p, len] of args) w.gf_free(p, len);
    if (!n) throw new ClipError("anim.error.retarget", { reason: this.text(w.gf_clip_error_ptr(), w.gf_clip_error_len()) });
    return JSON.parse(this.text(w.gf_clip_bake_ptr(), n));
  }

  captureSolve(fileName, takeBytes, doc, request) {
    const w = this.w;
    const put = (bytes) => {
      const p = w.gf_alloc(bytes.length);
      new Uint8Array(w.memory.buffer, p, bytes.length).set(bytes);
      return [p, bytes.length];
    };
    const args = [this.enc.encode(fileName), takeBytes, this.enc.encode(JSON.stringify(doc)), this.enc.encode(JSON.stringify(request))].map(put);
    const n = w.gf_capture_solve(...args.flat());
    for (const [p, len] of args) w.gf_free(p, len);
    if (!n) throw new ClipError("anim.error.capture", { reason: this.text(w.gf_clip_error_ptr(), w.gf_clip_error_len()) });
    return JSON.parse(this.text(w.gf_clip_bake_ptr(), n));
  }

  ease(name, u, handles = DEFAULT_HANDLES) {
    const k = EASES.indexOf(name);
    return this.w.gf_ease(k < 0 ? 999 : k, u, handles[0], handles[1], handles[2], handles[3]);
  }
}

export function trackId(t) {
  if (t.kind === "bone") return `bone/${t.bone}`;
  if (t.kind === "move") return `move/${t.bone}`;
  if (t.kind === "weight") return `weight/${t.mesh}/${t.target}`;
  if (t.kind === "reach") return `reach/${t.chain_end}`;
  if (t.kind === "face") return "face";
  return `${t.kind}/${t.name}`;
}

const keyed = (tr) => tr.kind !== "face";
export const eventId = (e) => `event/${e.name}`;
const isPicked = (picks, id, k) => picks.some((p) => p.id === id && p.t === k.t);

export function emptyClip(name, fps = 30, length = 2) {
  return { format: ANIM_FORMAT, name, fps, length, tracks: [], events: [] };
}

function sameValue(a, b) {
  if (Array.isArray(a)) return Array.isArray(b) && a.length === b.length && a.every((x, i) => sameValue(x, b[i]));
  if (a && typeof a === "object") {
    if (!b || typeof b !== "object" || Array.isArray(b)) return false;
    const ka = Object.keys(a);
    return ka.length === Object.keys(b).length && ka.every((k) => k in b && sameValue(a[k], b[k]));
  }
  return a === b;
}

const FIELD = { bone: "q_local", move: "t_local", weight: "v", value: "v" };
export const REACH_FIELDS = ["target", "swivel", "weight"];
const clone = (v) => (v && typeof v === "object" ? JSON.parse(JSON.stringify(v)) : v);

export function keyAt(clip, spec, t, value, ease = "linear", handles = null) {
  const out = JSON.parse(JSON.stringify(clip));
  const id = trackId(spec);
  let tr = out.tracks.find((x) => trackId(x) === id);
  if (!tr) { tr = { ...spec, keys: [] }; out.tracks.push(tr); }
  const fields = tr.kind === "reach" ? REACH_FIELDS : [FIELD[tr.kind]];
  let headerChanged = false;
  if (tr.kind === "reach" && (spec.keep_end === true) !== (tr.keep_end === true)) {
    headerChanged = true;
    if (spec.keep_end === true) tr.keep_end = true; else delete tr.keep_end;
  }
  const eps = 0.5 / out.fps;
  const at = tr.keys.findIndex((k) => Math.abs(k.t - t) < eps);
  const key = { t };
  if (tr.kind === "reach") { for (const f of REACH_FIELDS) if (value && value[f] !== undefined) key[f] = clone(value[f]); }
  else key[fields[0]] = clone(value);
  key.ease = ease;
  if (ease === "cubic") key.handles = (handles || DEFAULT_HANDLES).slice();
  if (at >= 0) {
    const old = tr.keys[at];
    key.t = old.t;
    if (old.ease) {
      key.ease = old.ease;
      if (old.handles) key.handles = old.handles.slice(); else delete key.handles;
    }
    if (fields.every((f) => (old[f] === undefined) === (key[f] === undefined) && (old[f] === undefined || sameValue(old[f], key[f]))) && old.ease === key.ease && !headerChanged) return clip;
    tr.keys[at] = key;
  } else {
    tr.keys.push(key);
    tr.keys.sort((a, b) => a.t - b.t);
  }
  return out;
}

export function removeKeys(clip, picks) {
  const out = JSON.parse(JSON.stringify(clip));
  for (const tr of out.tracks.filter(keyed)) {
    const id = trackId(tr);
    tr.keys = tr.keys.filter((k) => !isPicked(picks, id, k));
  }
  out.tracks = out.tracks.filter((tr) => !keyed(tr) || tr.keys.length);
  out.events = (out.events || []).filter((e) => !isPicked(picks, eventId(e), e));
  return out;
}

export function moveKeys(clip, picks, dt) {
  const out = JSON.parse(JSON.stringify(clip));
  const snap = (t) => Math.round(t * out.fps) / out.fps;
  out.events = out.events || [];
  for (const e of out.events) if (isPicked(picks, eventId(e), e)) e.t = Math.min(out.length, Math.max(0, snap(e.t + dt)));
  const seenEvents = new Set();
  out.events = out.events.filter((e) => { const key = `${eventId(e)}@${e.t.toFixed(9)}`; if (seenEvents.has(key)) return false; seenEvents.add(key); return true; });
  out.events.sort((a, b) => a.t - b.t);
  for (const tr of out.tracks.filter(keyed)) {
    const id = trackId(tr);
    const moving = tr.keys.filter((k) => picks.some((p) => p.id === id && p.t === k.t));
    if (!moving.length) continue;
    const staying = tr.keys.filter((k) => !moving.includes(k));
    for (const k of moving) k.t = Math.min(out.length, Math.max(0, snap(k.t + dt)));
    for (const k of moving) {
      const clash = staying.findIndex((s) => Math.abs(s.t - k.t) < 0.5 / out.fps);
      if (clash >= 0) staying.splice(clash, 1);
    }
    const seen = new Set();
    tr.keys = [...staying, ...moving].sort((a, b) => a.t - b.t).filter((k) => { const key = k.t.toFixed(9); if (seen.has(key)) return false; seen.add(key); return true; });
  }
  return out;
}

export function copyKeys(clip, picks) {
  const tracks = [];
  let t0 = Infinity;
  for (const tr of clip.tracks.filter(keyed)) {
    const id = trackId(tr);
    const keys = tr.keys.filter((k) => isPicked(picks, id, k));
    if (!keys.length) continue;
    for (const k of keys) t0 = Math.min(t0, k.t);
    tracks.push(JSON.parse(JSON.stringify({ ...tr, keys })));
  }
  const events = (clip.events || []).filter((e) => isPicked(picks, eventId(e), e)).map((e) => ({ ...e }));
  for (const e of events) t0 = Math.min(t0, e.t);
  return { t0: Number.isFinite(t0) ? t0 : 0, tracks, events };
}

export function pasteKeys(clip, copied, at) {
  const out = JSON.parse(JSON.stringify(clip));
  out.events = out.events || [];
  const place = (t) => { const x = Math.max(0, Math.round((at + t - copied.t0) * out.fps) / out.fps); return x <= out.length + 1e-9 ? x : null; };
  for (const src of copied.tracks) {
    const id = trackId(src);
    let tr = out.tracks.find((x) => trackId(x) === id);
    if (!tr) { tr = { ...JSON.parse(JSON.stringify(src)), keys: [] }; out.tracks.push(tr); }
    for (const k of src.keys) {
      const t = place(k.t);
      if (t === null) continue;
      tr.keys = tr.keys.filter((o) => Math.abs(o.t - t) >= 0.5 / out.fps);
      tr.keys.push({ ...JSON.parse(JSON.stringify(k)), t });
    }
    tr.keys.sort((a, b) => a.t - b.t);
  }
  for (const e of copied.events) {
    const t = place(e.t);
    if (t === null) continue;
    if (!out.events.some((x) => x.name === e.name && Math.abs(x.t - t) < 0.5 / out.fps)) out.events.push({ t, name: e.name });
    out.events.sort((a, b) => a.t - b.t);
  }
  out.tracks = out.tracks.filter((tr) => !keyed(tr) || tr.keys.length);
  return JSON.stringify(out) === JSON.stringify(clip.events ? clip : { ...clip, events: [] }) ? null : out;
}

export function setEase(clip, picks, ease, handles = null) {
  const out = JSON.parse(JSON.stringify(clip));
  for (const tr of out.tracks.filter(keyed)) {
    const id = trackId(tr);
    for (const k of tr.keys) {
      if (!picks.some((p) => p.id === id && p.t === k.t)) continue;
      k.ease = ease;
      if (ease === "cubic") k.handles = (handles || k.handles || DEFAULT_HANDLES).slice(); else delete k.handles;
    }
  }
  return out;
}

export function setLength(clip, length, fps) {
  const out = JSON.parse(JSON.stringify(clip));
  out.length = length;
  out.fps = fps;
  for (const tr of out.tracks.filter(keyed)) tr.keys = tr.keys.filter((k) => k.t <= length + 1e-9);
  out.tracks = out.tracks.filter((tr) => !keyed(tr) || tr.keys.length);
  out.events = (out.events || []).filter((e) => e.t <= length + 1e-9);
  return out;
}

export function setFace(clip, name, start, take = null) {
  const at = clip.tracks.findIndex((tr) => !keyed(tr));
  if (!take && at < 0) throw new ClipError("anim.error.no_face");
  const track = { kind: "face", clip: name, start, take: clone(take || clip.tracks[at].take) };
  if (at >= 0 && sameValue(clip.tracks[at], track)) return clip;
  const out = JSON.parse(JSON.stringify(clip));
  if (at >= 0) out.tracks[at] = track; else out.tracks.push(track);
  return out;
}

export function removeFace(clip) {
  if (!clip.tracks.some((tr) => !keyed(tr))) return clip;
  const out = JSON.parse(JSON.stringify(clip));
  out.tracks = out.tracks.filter(keyed);
  return out;
}

export function addEvent(clip, t, name) {
  const at = Math.min(clip.length, Math.max(0, Math.round(t * clip.fps) / clip.fps));
  const e = { t: at, name };
  if ((clip.events || []).some((x) => eventId(x) === eventId(e) && Math.abs(x.t - at) < 0.5 / clip.fps)) return clip;
  const out = JSON.parse(JSON.stringify(clip));
  out.events = [...(out.events || []), e].sort((a, b) => a.t - b.t);
  return out;
}

export async function sha256Hex(bytes) {
  const d = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(d), (b) => b.toString(16).padStart(2, "0")).join("");
}

export function animationNames(gltf) {
  return (gltf.doc.animations || []).map((a, i) => a.name || `#${i}`);
}

function unitQuat(q) {
  const n = Math.sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
  return Math.abs(n - 1) < 1e-12 ? q : q.map((x) => x / n);
}

export function importAnimation(gltf, name, glbSha256, frames = false) {
  const doc = gltf.doc;
  const anim = (doc.animations || []).find((a, i) => (a.name || `#${i}`) === name);
  if (!anim) throw new ClipError("anim.error.no_animation", { name });
  const stored = anim.extras && anim.extras.gazeforge_anim && anim.extras.gazeforge_anim.clip;
  if (!frames && stored && typeof stored === "object") return { clip: JSON.parse(JSON.stringify(stored)), source: "keys", ignored: [] };
  const tracks = [], ignored = [], steps = [], weightSeen = new Map();
  let length = 0;
  for (const [i, ch] of (anim.channels || []).entries()) {
    const node = ch.target.node, path = ch.target.path;
    const nodeName = doc.nodes[node] && doc.nodes[node].name;
    if (nodeName === undefined) throw new ClipError("anim.error.unnamed_node", { node });
    const s = anim.samplers[ch.sampler];
    const interp = s.interpolation || "LINEAR";
    if (interp !== "LINEAR" && interp !== "STEP") throw new ClipError("anim.error.interpolation", { kind: interp });
    const ease = interp === "STEP" ? "step" : "linear";
    if (doc.accessors[s.input].componentType !== 5126 || doc.accessors[s.output].componentType !== 5126) throw new ClipError("anim.error.not_float", { channel: i });
    const times = Array.from(gltf.accessor(s.input));
    const values = Array.from(gltf.accessor(s.output));
    for (let k = 1; k < times.length; k++) if (times[k] <= times[k - 1]) throw new ClipError("anim.error.times", { channel: i });
    if (!times.length || times[0] < 0) throw new ClipError("anim.error.times", { channel: i });
    length = Math.max(length, times[times.length - 1]);
    for (let k = 1; k < times.length; k++) steps.push(times[k] - times[k - 1]);
    const width = values.length / times.length;
    if (path === "rotation" && width === 4) {
      tracks.push({ kind: "bone", bone: nodeName, keys: times.map((t, k) => ({ t, q_local: unitQuat(values.slice(4 * k, 4 * k + 4)), ease })) });
    } else if (path === "translation" && width === 3) {
      tracks.push({ kind: "move", bone: nodeName, keys: times.map((t, k) => ({ t, t_local: values.slice(3 * k, 3 * k + 3), ease })) });
    } else if (path === "weights") {
      const mesh = doc.meshes[doc.nodes[node].mesh];
      const names = (mesh.extras && mesh.extras.targetNames) || [];
      if (names.length !== width) throw new ClipError("anim.error.weights", { mesh: mesh.name });
      const cols = names.map((_, k) => times.map((_, j) => values[j * width + k]));
      const key = JSON.stringify(cols);
      if (weightSeen.has(mesh.name)) {
        if (weightSeen.get(mesh.name) !== key) throw new ClipError("anim.error.weights_differ", { mesh: mesh.name });
        continue;
      }
      weightSeen.set(mesh.name, key);
      names.forEach((tn, k) => tracks.push({ kind: "weight", mesh: mesh.name, target: tn, keys: times.map((t, j) => ({ t, v: cols[k][j], ease })) }));
    } else {
      ignored.push({ channel: i, node: nodeName, path });
    }
  }
  if (!tracks.length) throw new ClipError("anim.error.no_tracks", { name });
  steps.sort((a, b) => a - b);
  const mid = steps.length ? steps[Math.floor(steps.length / 2)] : 1 / 30;
  const fps = Math.min(1000, Math.max(1, Math.round(1 / mid)));
  const clip = { format: ANIM_FORMAT, name, fps, length: Math.max(length, 1 / fps), tracks, events: [], character: { glb_sha256: glbSha256 } };
  return { clip, source: "frames", ignored };
}
