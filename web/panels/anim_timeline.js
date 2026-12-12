import { tr } from "../i18n.js";
import { EASES, DEFAULT_HANDLES, ClipError, loadClipEngine, emptyClip, keyAt, removeKeys, moveKeys, copyKeys, pasteKeys, setEase, setLength, trackId, eventId, setFace, removeFace, addEvent, animationNames, importAnimation, sha256Hex } from "../anim_core.js";
import { inv4 } from "../pose_core.js";
import { parseGlb, PoseError } from "../gltf.js";

const SPEEDS = [0.25, 0.5, 1, 2];
const REACH_TARGETS = ["point", "bone", "lock"];
const REACH_FIRST = ["hand_l", "hand_r", "foot_l", "foot_r"];
const ROW_H = 16;
const LABEL_W = 150;
const KEY_R = 4;
const CURVE_W = 180;
const CURVE_H = 120;

function el(tag, attrs, text) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
}

function message(err) {
  return err instanceof ClipError || err instanceof PoseError ? tr(err.key, err.vars) : String(err && err.message ? err.message : err);
}

function labelled(text, input, attrs) {
  const l = el("label", attrs || { class: "row" }, `${text} `);
  l.appendChild(input);
  return l;
}

export function mountTimeline(root, pose, api) {
  const A = { engine: null, clip: emptyClip("clip"), handle: null, t: 0, playing: false, loop: true, speed: 1, picks: [], drag: null, auto: false, gltf: null, sha: "", bytes: null, file: "", last: 0, curveDrag: null, copied: null };
  const box = el("details", { open: "" });
  box.appendChild(el("summary", {}, tr("anim.title")));
  const status = el("div", { class: "muted" }, tr("anim.status_loading"));
  const nameIn = el("input", { type: "text", value: "clip", style: "width:9em", "aria-label": tr("anim.name") });
  const fpsIn = el("input", { type: "number", min: "1", max: "240", step: "1", value: "30", style: "width:4.5em", "aria-label": tr("anim.fps") });
  const lenIn = el("input", { type: "number", min: "0.05", step: "0.05", value: "2", style: "width:5em", "aria-label": tr("anim.length") });
  const meta = el("div", { class: "row" });
  meta.append(labelled(tr("anim.name"), nameIn, {}), labelled(tr("anim.fps"), fpsIn, {}), labelled(tr("anim.length"), lenIn, {}));
  const playBtn = el("button", {}, tr("anim.play"));
  const loopBox = el("input", { type: "checkbox", "aria-label": tr("anim.loop") });
  loopBox.checked = true;
  const speedSel = el("select", { "aria-label": tr("anim.speed") });
  for (const s of SPEEDS) speedSel.appendChild(el("option", { value: String(s) }, `${s}x`));
  speedSel.value = "1";
  const timeIn = el("input", { type: "range", min: "0", max: "2", step: "0.001", value: "0", style: "flex:1", "aria-label": tr("anim.time") });
  const timeOut = el("span", { class: "muted", style: "min-width:6em;display:inline-block" }, "0.000 s");
  const transport = el("div", { class: "row" });
  transport.append(playBtn, labelled(tr("anim.loop"), loopBox, {}), speedSel, timeIn, timeOut);
  const keyBone = el("button", { title: tr("anim.key_bone_tip") }, tr("anim.key_bone"));
  const keyAll = el("button", { title: tr("anim.key_all_tip") }, tr("anim.key_all"));
  const autoBox = el("input", { type: "checkbox", "aria-label": tr("anim.auto_key") });
  const delBtn = el("button", {}, tr("anim.delete_keys"));
  const copyBtn = el("button", { title: tr("anim.copy_keys_tip") }, tr("anim.copy_keys"));
  const pasteBtn = el("button", { title: tr("anim.paste_keys_tip") }, tr("anim.paste_keys"));
  const keyRow = el("div", { class: "row" });
  keyRow.append(keyBone, keyAll, labelled(tr("anim.auto_key"), autoBox, { title: tr("anim.auto_key_tip") }), delBtn, copyBtn, pasteBtn);
  const reachEnd = el("select", { "aria-label": tr("anim.reach_end") });
  const reachTarget = el("select", { "aria-label": tr("anim.reach_target") });
  for (const k of REACH_TARGETS) reachTarget.appendChild(el("option", { value: k }, tr(`anim.reach_target.${k}`)));
  const reachBone = el("select", { "aria-label": tr("anim.reach_bone") });
  const swivelIn = el("input", { type: "number", step: "1", value: "0", style: "width:4.5em", "aria-label": tr("anim.reach_swivel") });
  const weightIn = el("input", { type: "number", min: "0", max: "1", step: "0.05", value: "1", style: "width:4.5em", "aria-label": tr("anim.reach_weight") });
  const keepBox = el("input", { type: "checkbox", "aria-label": tr("anim.reach_keep_end") });
  const keyReach = el("button", { title: tr("anim.key_reach_tip") }, tr("anim.key_reach"));
  const reachRow = el("div", { class: "row" });
  const together = { style: "white-space:nowrap" };
  reachRow.append(labelled(tr("anim.reach_end"), reachEnd, together), labelled(tr("anim.reach_target"), reachTarget, together), labelled(tr("anim.reach_bone"), reachBone, together));
  const reachRow2 = el("div", { class: "row" });
  reachRow2.append(labelled(tr("anim.reach_swivel"), swivelIn, together), labelled(tr("anim.reach_weight"), weightIn, together),
    labelled(tr("anim.reach_keep_end"), keepBox, { ...together, title: tr("anim.reach_keep_end_tip") }), keyReach);
  const morphMesh = el("select", { "aria-label": tr("anim.morph_mesh") });
  const morphTarget = el("select", { "aria-label": tr("anim.morph_target") });
  const morphIn = el("input", { type: "number", min: "0", max: "1", step: "0.05", value: "0", style: "width:4.5em", "aria-label": tr("anim.morph_value") });
  const keyWeight = el("button", { title: tr("anim.key_weight_tip") }, tr("anim.key_weight"));
  const weightRow = el("div", { class: "row" });
  weightRow.append(labelled(tr("anim.morph_mesh"), morphMesh, together), labelled(tr("anim.morph_target"), morphTarget, together),
    labelled(tr("anim.morph_value"), morphIn, together), keyWeight);
  const valueName = el("input", { type: "text", value: "", style: "width:8em", "aria-label": tr("anim.value_name") });
  const valueIn = el("input", { type: "number", step: "0.05", value: "0", style: "width:4.5em", "aria-label": tr("anim.value_number") });
  const keyValue = el("button", { title: tr("anim.key_value_tip") }, tr("anim.key_value"));
  const eventName = el("input", { type: "text", value: "", style: "width:8em", "aria-label": tr("anim.event_name") });
  const addEventBtn = el("button", { title: tr("anim.add_event_tip") }, tr("anim.add_event"));
  const valueRow = el("div", { class: "row" });
  valueRow.append(labelled(tr("anim.value_name"), valueName, together), labelled(tr("anim.value_number"), valueIn, together), keyValue,
    labelled(tr("anim.event_name"), eventName, together), addEventBtn);
  const faceInput = el("input", { type: "file", accept: ".json", "aria-label": tr("anim.face_take") });
  const faceStart = el("input", { type: "number", step: "0.05", value: "0", style: "width:4.5em", "aria-label": tr("anim.face_start") });
  const faceRemove = el("button", {}, tr("anim.face_remove"));
  const faceRow = el("div", { class: "row" });
  faceRow.append(labelled(tr("anim.face_take"), faceInput, { ...together, title: tr("anim.face_take_tip") }), labelled(tr("anim.face_start"), faceStart, together), faceRemove);
  const sheet = el("canvas", { width: "560", height: "120", style: "width:100%;height:120px;background:#15171b;border:1px solid #333;cursor:pointer", "aria-label": tr("anim.sheet") });
  const easeSel = el("select", { "aria-label": tr("anim.ease") });
  for (const e of EASES) easeSel.appendChild(el("option", { value: e }, tr(`anim.ease.${e}`)));
  const curve = el("canvas", { width: String(CURVE_W), height: String(CURVE_H), style: `width:${CURVE_W}px;height:${CURVE_H}px;flex:none;background:#15171b;border:1px solid #333`, "aria-label": tr("anim.curve") });
  const easeRow = el("div", { class: "row" });
  const easeInfo = el("div", { class: "muted" }, tr("anim.no_keys_picked"));
  easeRow.append(labelled(tr("anim.ease"), easeSel, {}), curve);
  const newBtn = el("button", {}, tr("anim.new"));
  const saveBtn = el("button", {}, tr("anim.save"));
  const exportBtn = el("button", { title: tr("anim.export_glb_tip") }, tr("anim.export_glb"));
  const clipInput = el("input", { type: "file", accept: ".json", "aria-label": tr("anim.load") });
  const animSel = el("select", { "aria-label": tr("anim.from_character") });
  const importBtn = el("button", {}, tr("anim.import"));
  const fileRow = el("div", { class: "row" });
  fileRow.append(newBtn, saveBtn, exportBtn, labelled(tr("anim.load"), clipInput, {}));
  const importRow = el("div", { class: "row" });
  importRow.append(labelled(tr("anim.from_character"), animSel, {}), importBtn);
  const retargetClip = el("input", { type: "file", accept: ".json", "aria-label": tr("anim.retarget_clip") });
  const retargetFrom = el("input", { type: "file", accept: "model/gltf-binary,.glb", "aria-label": tr("anim.retarget_from") });
  const retargetBtn = el("button", { title: tr("anim.retarget_tip") }, tr("anim.retarget"));
  const retargetRow = el("div", { class: "row" });
  const retargetRow2 = el("div", { class: "row" });
  retargetRow.append(labelled(tr("anim.retarget_clip"), retargetClip, {}));
  retargetRow2.append(labelled(tr("anim.retarget_from"), retargetFrom, {}), retargetBtn);
  const captureFile = el("input", { type: "file", accept: ".json,.bvh", "aria-label": tr("anim.capture_file") });
  const captureUpZ = el("input", { type: "checkbox", "aria-label": tr("anim.capture_up_z") });
  const captureBtn = el("button", { title: tr("anim.capture_tip") }, tr("anim.capture"));
  const captureRow = el("div", { class: "row" });
  captureRow.append(labelled(tr("anim.capture_file"), captureFile, {}), labelled(tr("anim.capture_up_z"), captureUpZ, { title: tr("anim.capture_up_z_tip") }), captureBtn);
  box.append(status, meta, transport, keyRow, reachRow, reachRow2, weightRow, valueRow, faceRow, sheet, easeInfo, easeRow, fileRow, importRow, retargetRow, retargetRow2, captureRow);
  root.appendChild(box);

  const bindRig = () => {
    if (A.rig || !A.engine || !A.gltf) return;
    try {
      A.rig = A.engine.rig(A.gltf.doc);
    } catch (err) {
      api.toast(message(err));
    }
  };

  const reopen = () => {
    if (A.handle) A.handle.close();
    A.handle = null;
    if (!A.engine) return;
    try {
      A.handle = A.engine.open(A.clip, A.rig);
    } catch (err) {
      api.toast(message(err));
    }
  };

  const tracks = () => A.clip.tracks;
  const faceTrack = () => A.clip.tracks.find((t2) => t2.kind === "face");
  const rows = () => {
    const out = A.clip.tracks.map((t2) => ({ id: trackId(t2), track: t2, keys: t2.keys || [] }));
    const names = [...new Set((A.clip.events || []).map((e) => e.name))];
    for (const n of names) out.push({ id: eventId({ name: n }), event: n, keys: A.clip.events.filter((e) => e.name === n) });
    return out;
  };
  const rowLabel = (r) => {
    if (r.event !== undefined) return `${r.event} · ${tr("anim.kind.event")}`;
    const t2 = r.track;
    return `${t2.bone || t2.name || t2.chain_end || t2.clip || `${t2.mesh}/${t2.target}`} · ${tr(`anim.kind.${t2.kind}`)}`;
  };
  const hasPick = (clip, p) => p.id.startsWith("event/")
    ? (clip.events || []).some((e) => eventId(e) === p.id && e.t === p.t)
    : clip.tracks.some((t2) => trackId(t2) === p.id && (t2.keys || []).some((k) => k.t === p.t));
  const fieldOf = (tr2) => ({ bone: "q_local", move: "t_local" }[tr2.kind] || "v");

  const sync = () => {
    nameIn.value = A.clip.name;
    fpsIn.value = String(A.clip.fps);
    lenIn.value = String(A.clip.length);
    timeIn.max = String(A.clip.length);
    timeIn.value = String(A.t);
    timeOut.textContent = `${A.t.toFixed(3)} s`;
    playBtn.textContent = A.playing ? tr("anim.pause") : tr("anim.play");
    const has = !!pose.rig();
    for (const b of [keyBone, keyAll, playBtn, importBtn]) b.disabled = !has || !A.engine;
    keyBone.disabled = keyBone.disabled || !pose.bone();
    keyReach.disabled = !has || !A.engine || !reachEnd.value;
    const rp = A.picks[0];
    const rk = rp && rp.id.startsWith("reach/") ? firstPick() : null;
    if (rk) {
      const t2 = tracks().find((x) => trackId(x) === rp.id);
      const tg = rk.target || {};
      reachEnd.value = t2.chain_end;
      keepBox.checked = t2.keep_end === true;
      reachTarget.value = tg.lock ? "lock" : tg.bone !== undefined ? "bone" : "point";
      if (tg.bone !== undefined) reachBone.value = tg.bone;
      swivelIn.value = String(rk.swivel ?? 0);
      weightIn.value = String(rk.weight ?? 1);
    }
    reachBone.disabled = reachTarget.value !== "bone";
    const wk = rp && (rp.id.startsWith("weight/") || rp.id.startsWith("value/")) ? firstPick() : null;
    if (wk && A.shownPick !== `${rp.id}@${rp.t}`) {
      const t2 = tracks().find((x) => trackId(x) === rp.id);
      if (t2.kind === "weight") {
        morphMesh.value = t2.mesh;
        fillTargets();
        morphTarget.value = t2.target;
        morphIn.value = String(wk.v);
      } else {
        valueName.value = t2.name;
        valueIn.value = String(wk.v);
      }
    }
    A.shownPick = rp ? `${rp.id}@${rp.t}` : "";
    keyWeight.disabled = !has || !A.engine || !morphMesh.value || !morphTarget.value;
    keyValue.disabled = !A.engine || !valueName.value.trim();
    addEventBtn.disabled = !A.engine || !eventName.value.trim();
    const ft = faceTrack();
    faceRemove.disabled = !ft;
    faceStart.disabled = !ft;
    if (ft && document.activeElement !== faceStart) faceStart.value = String(ft.start);
    delBtn.disabled = !A.picks.length;
    easeSel.disabled = !A.picks.length;
    const k = firstPick();
    easeInfo.textContent = A.picks.length ? tr("anim.keys_picked", { n: A.picks.length }) : tr("anim.no_keys_picked");
    if (k) easeSel.value = k.ease || "linear";
    drawSheet();
    drawCurve();
  };

  const setClip = (clip, keepPicks = false) => {
    A.clip = clip;
    if (!keepPicks) A.picks = [];
    A.picks = A.picks.filter((p) => hasPick(clip, p));
    A.t = Math.min(A.t, clip.length);
    reopen();
    show();
    sync();
  };

  const edit = (next, label, keepPicks = false) => {
    if (next === A.clip) return;
    const was = A.clip;
    setClip(next, keepPicks);
    api.pushUndo({ label, undo: () => setClip(was), redo: () => setClip(next) });
  };

  const show = () => {
    if (!A.handle || !pose.rig()) return;
    pose.showSample(A.handle.sample(A.t));
    showWeight();
  };

  const firstPick = () => {
    const p = A.picks[0];
    if (!p) return null;
    const t2 = tracks().find((x) => trackId(x) === p.id);
    return t2 && t2.keys && t2.keys.find((k) => k.t === p.t);
  };

  const xOf = (t) => LABEL_W + (t / A.clip.length) * (sheet.width - LABEL_W - 8);
  const tOf = (x) => Math.max(0, Math.min(A.clip.length, ((x - LABEL_W) / (sheet.width - LABEL_W - 8)) * A.clip.length));

  const drawSheet = () => {
    const list = rows();
    const h = Math.max(60, 18 + Math.max(1, list.length) * ROW_H);
    const w = Math.max(240, Math.round(sheet.clientWidth || 560));
    if (sheet.width !== w) sheet.width = w;
    if (sheet.height !== h) { sheet.height = h; sheet.style.height = `${h}px`; }
    const g = sheet.getContext("2d");
    g.clearRect(0, 0, sheet.width, sheet.height);
    g.font = "11px sans-serif";
    g.fillStyle = "#777";
    for (let s = 0; s <= A.clip.length + 1e-9; s += A.clip.length > 4 ? 1 : 0.5) {
      const x = xOf(s);
      g.fillRect(x, 0, 1, sheet.height);
      g.fillText(`${s.toFixed(1)}`, x + 2, 10);
    }
    list.forEach((row, r) => {
      const y = 18 + r * ROW_H + ROW_H / 2;
      g.fillStyle = "#bbb";
      g.fillText(rowLabel(row), 4, y + 4, LABEL_W - 8);
      const id = row.id;
      if (row.track && row.track.kind === "face") {
        const tk = row.track.take.times;
        const a = Math.max(0, row.track.start), b = Math.min(A.clip.length, row.track.start + tk[tk.length - 1] - tk[0]);
        g.fillStyle = "#5d7fd6";
        if (b > a) g.fillRect(xOf(a), y - KEY_R + 1, Math.max(2, xOf(b) - xOf(a)), 2 * KEY_R - 2);
        return;
      }
      for (const k of row.keys) {
        const picked = A.picks.some((p) => p.id === id && p.t === k.t);
        const dx = A.drag && picked ? A.drag.dx : 0;
        const x = xOf(Math.max(0, Math.min(A.clip.length, k.t + dx)));
        g.fillStyle = picked ? "#ffd24a" : row.event !== undefined ? "#7fd18b" : "#e0a84a";
        g.beginPath();
        g.moveTo(x, y - KEY_R); g.lineTo(x + KEY_R, y); g.lineTo(x, y + KEY_R); g.lineTo(x - KEY_R, y);
        g.closePath();
        g.fill();
      }
    });
    g.fillStyle = "#4ac3ff";
    g.fillRect(xOf(A.t), 0, 2, sheet.height);
  };

  const curvePt = (u, v) => [8 + u * (CURVE_W - 16), CURVE_H - 24 - v * (CURVE_H - 48)];

  const drawCurve = () => {
    const g = curve.getContext("2d");
    g.clearRect(0, 0, CURVE_W, CURVE_H);
    const k = firstPick();
    if (!k || !A.engine) return;
    const ease = k.ease || "linear", h = k.handles || DEFAULT_HANDLES;
    g.strokeStyle = "#333";
    g.strokeRect(...curvePt(0, 1), CURVE_W - 16, CURVE_H - 48);
    g.strokeStyle = "#e0a84a";
    g.beginPath();
    for (let i = 0; i <= 100; i++) {
      const [x, y] = curvePt(i / 100, A.engine.ease(ease, i / 100, h));
      if (i) g.lineTo(x, y); else g.moveTo(x, y);
    }
    g.stroke();
    if (ease === "cubic") {
      const ends = [curvePt(0, 0), curvePt(1, 1)];
      [[h[0], h[1]], [h[2], h[3]]].forEach(([u, v], j) => {
        const [x, y] = curvePt(u, v);
        g.strokeStyle = "#4ac3ff";
        g.beginPath(); g.moveTo(...ends[j]); g.lineTo(x, y); g.stroke();
        g.fillStyle = "#4ac3ff";
        g.fillRect(x - 4, y - 4, 8, 8);
      });
    }
  };

  const keyHit = (x, y) => {
    const r = Math.floor((y - 18) / ROW_H);
    const row = rows()[r];
    if (!row) return null;
    let best = null;
    for (const k of row.keys) {
      const d = Math.abs(xOf(k.t) - x);
      if (d <= KEY_R + 2 && (!best || d < best.d)) best = { d, id: row.id, t: k.t };
    }
    return best;
  };

  const canvasXY = (c, e) => {
    const r = c.getBoundingClientRect();
    return [(e.clientX - r.left) * (c.width / r.width), (e.clientY - r.top) * (c.height / r.height)];
  };

  sheet.addEventListener("pointerdown", (e) => {
    const [x, y] = canvasXY(sheet, e);
    const hit = keyHit(x, y);
    if (!hit) {
      if (!e.shiftKey) A.picks = [];
      setTime(tOf(x));
      return;
    }
    const on = A.picks.some((p) => p.id === hit.id && p.t === hit.t);
    if (e.shiftKey) A.picks = on ? A.picks.filter((p) => !(p.id === hit.id && p.t === hit.t)) : [...A.picks, { id: hit.id, t: hit.t }];
    else if (!on) A.picks = [{ id: hit.id, t: hit.t }];
    A.drag = { x0: x, dx: 0 };
    sheet.setPointerCapture(e.pointerId);
    sync();
  });
  sheet.addEventListener("pointermove", (e) => {
    if (!A.drag) return;
    const [x] = canvasXY(sheet, e);
    A.drag.dx = Math.round(((x - A.drag.x0) / (sheet.width - LABEL_W - 8)) * A.clip.length * A.clip.fps) / A.clip.fps;
    drawSheet();
  });
  sheet.addEventListener("pointerup", () => {
    const d = A.drag;
    A.drag = null;
    if (!d || !d.dx) { drawSheet(); return; }
    const next = moveKeys(A.clip, A.picks, d.dx);
    A.picks = A.picks.map((p) => ({ id: p.id, t: Math.min(A.clip.length, Math.max(0, Math.round((p.t + d.dx) * A.clip.fps) / A.clip.fps)) }));
    edit(next, tr("anim.undo_move", { n: A.picks.length }), true);
  });

  curve.addEventListener("pointerdown", (e) => {
    const k = firstPick();
    if (!k || k.ease !== "cubic") return;
    const [x, y] = canvasXY(curve, e);
    const h = k.handles || DEFAULT_HANDLES;
    const j = [0, 1].find((q) => { const [px, py] = curvePt(h[2 * q], h[2 * q + 1]); return Math.hypot(px - x, py - y) < 8; });
    if (j === undefined) return;
    A.curveDrag = { j, from: A.clip, h: h.slice() };
    curve.setPointerCapture(e.pointerId);
  });
  curve.addEventListener("pointermove", (e) => {
    const d = A.curveDrag;
    if (!d) return;
    const [x, y] = canvasXY(curve, e);
    const u = Math.max(0, Math.min(1, (x - 8) / (CURVE_W - 16)));
    const v = (CURVE_H - 24 - y) / (CURVE_H - 48);
    d.h[2 * d.j] = Math.round(u * 1000) / 1000;
    d.h[2 * d.j + 1] = Math.round(v * 1000) / 1000;
    setClip(setEase(d.from, A.picks, "cubic", d.h), true);
  });
  curve.addEventListener("pointerup", () => {
    const d = A.curveDrag;
    A.curveDrag = null;
    if (!d) return;
    const next = A.clip, was = d.from;
    if (next === was) return;
    api.pushUndo({ label: tr("anim.undo_handles"), undo: () => setClip(was, true), redo: () => setClip(next, true) });
  });

  const setTime = (t) => {
    A.t = Math.max(0, Math.min(A.clip.length, t));
    show();
    sync();
  };

  const tick = (now) => {
    if (!A.playing) return;
    const dt = A.last ? (now - A.last) / 1000 : 0;
    A.last = now;
    let t = A.t + dt * A.speed;
    if (t > A.clip.length) {
      if (A.loop) t = t % A.clip.length;
      else { t = A.clip.length; A.playing = false; }
    }
    setTime(t);
    if (A.playing) requestAnimationFrame(tick);
  };

  const keyBones = (names, label) => {
    const rig = pose.rig();
    if (!rig || !names.length) return;
    let next = A.clip;
    for (const n of names) {
      const v = pose.boneValue(n);
      if (v.q) next = keyAt(next, { kind: "bone", bone: n }, A.t, v.q);
      if (v.t) next = keyAt(next, { kind: "move", bone: n }, A.t, v.t);
    }
    edit(next, label, true);
  };

  const fillReach = () => {
    const rig = pose.rig();
    reachEnd.textContent = "";
    reachBone.textContent = "";
    if (!rig) return;
    const joints = [...rig.byName].filter(([, i]) => i >= 0 && rig.jointSet.has(i)).map(([n]) => n).sort();
    const ends = joints.filter((n) => rig.chainTo(rig.byName.get(n)));
    const first = REACH_FIRST.filter((n) => ends.includes(n));
    for (const n of [...first, ...ends.filter((n) => !first.includes(n))]) reachEnd.appendChild(el("option", { value: n }, n));
    for (const n of joints) reachBone.appendChild(el("option", { value: n }, n));
    if (joints.includes("head")) reachBone.value = "head";
  };

  const keyReachNow = () => {
    const rig = pose.rig(), G = pose.globals();
    const end = reachEnd.value, e = rig ? rig.byName.get(end) : undefined;
    if (!G || e === undefined || e < 0) return;
    const p = [G[e][3], G[e][7], G[e][11]];
    let target = { point: p };
    if (reachTarget.value === "lock") target = { lock: true };
    else if (reachTarget.value === "bone") {
      const b = rig.byName.get(reachBone.value);
      if (b === undefined || b < 0) return;
      const m = inv4(G[b]);
      target = { bone: reachBone.value, offset: [0, 1, 2].map((r) => m[r * 4] * p[0] + m[r * 4 + 1] * p[1] + m[r * 4 + 2] * p[2] + m[r * 4 + 3]) };
    }
    const num = (inp, d) => (Number.isFinite(Number(inp.value)) && inp.value !== "" ? Number(inp.value) : d);
    const value = { target, swivel: num(swivelIn, 0), weight: Math.min(1, Math.max(0, num(weightIn, 1))) };
    const spec = { kind: "reach", chain_end: end, ...(keepBox.checked ? { keep_end: true } : {}) };
    edit(keyAt(A.clip, spec, A.t, value), tr("anim.undo_key_reach", { bone: end, t: A.t.toFixed(3) }), true);
  };

  keyReach.addEventListener("click", keyReachNow);

  const fillMorphs = () => {
    const meshes = pose.morphMeshes();
    morphMesh.textContent = "";
    for (const m of meshes.keys()) morphMesh.appendChild(el("option", { value: m }, m));
    fillTargets();
  };
  const fillTargets = () => {
    const keep = morphTarget.value;
    morphTarget.textContent = "";
    for (const n of pose.morphMeshes().get(morphMesh.value) || []) morphTarget.appendChild(el("option", { value: n }, n));
    if ([...morphTarget.options].some((o) => o.value === keep)) morphTarget.value = keep;
    showWeight();
  };
  const showWeight = () => {
    if (morphMesh.value && morphTarget.value && document.activeElement !== morphIn) morphIn.value = String(pose.weight(morphMesh.value, morphTarget.value));
  };
  const numberOf = (inp) => (inp.value !== "" && Number.isFinite(Number(inp.value)) ? Number(inp.value) : null);
  morphMesh.addEventListener("change", () => { fillTargets(); sync(); });
  morphTarget.addEventListener("change", () => { showWeight(); sync(); });
  morphIn.addEventListener("input", () => {
    const w = numberOf(morphIn);
    if (w !== null && morphMesh.value && morphTarget.value) pose.previewWeight(morphMesh.value, morphTarget.value, w);
  });
  keyWeight.addEventListener("click", () => {
    const w = numberOf(morphIn);
    if (w === null || !morphMesh.value || !morphTarget.value) return;
    const spec = { kind: "weight", mesh: morphMesh.value, target: morphTarget.value };
    edit(keyAt(A.clip, spec, A.t, w), tr("anim.undo_key_weight", { target: spec.target, mesh: spec.mesh, t: A.t.toFixed(3) }), true);
  });
  valueName.addEventListener("input", () => sync());
  eventName.addEventListener("input", () => sync());
  keyValue.addEventListener("click", () => {
    const v = numberOf(valueIn), name = valueName.value.trim();
    if (v === null || !name) return;
    edit(keyAt(A.clip, { kind: "value", name }, A.t, v), tr("anim.undo_key_value", { name, t: A.t.toFixed(3) }), true);
  });
  addEventBtn.addEventListener("click", () => {
    const name = eventName.value.trim();
    if (!name) return;
    edit(addEvent(A.clip, A.t, name), tr("anim.undo_event", { name, t: A.t.toFixed(3) }), true);
  });
  faceInput.addEventListener("change", async () => {
    const f = faceInput.files && faceInput.files[0];
    faceInput.value = "";
    if (!f || !A.engine) return;
    try {
      const take = JSON.parse(await f.text());
      const next = setFace(A.clip, f.name, numberOf(faceStart) ?? 0, take);
      A.engine.open(next, A.rig).close();
      edit(next, tr("anim.undo_face", { name: f.name }), true);
    } catch (err) {
      api.toast(message(err));
    }
  });
  faceStart.addEventListener("change", () => {
    const ft = faceTrack(), start = numberOf(faceStart);
    if (!ft || start === null) { sync(); return; }
    edit(setFace(A.clip, ft.clip, start), tr("anim.undo_face_start", { start: start.toFixed(3) }), true);
  });
  faceRemove.addEventListener("click", () => edit(removeFace(A.clip), tr("anim.undo_face_remove"), true));
  reachTarget.addEventListener("change", () => sync());

  playBtn.addEventListener("click", () => {
    A.playing = !A.playing;
    A.last = 0;
    if (A.playing) {
      if (A.t >= A.clip.length) A.t = 0;
      requestAnimationFrame(tick);
    }
    sync();
  });
  loopBox.addEventListener("change", () => { A.loop = loopBox.checked; });
  speedSel.addEventListener("change", () => { A.speed = Number(speedSel.value); });
  timeIn.addEventListener("input", () => setTime(Number(timeIn.value)));
  keyBone.addEventListener("click", () => keyBones([pose.bone()], tr("anim.undo_key", { bone: pose.bone(), t: A.t.toFixed(3) })));
  keyAll.addEventListener("click", () => keyBones(pose.posedBones(), tr("anim.undo_key_all", { t: A.t.toFixed(3) })));
  autoBox.addEventListener("change", () => { A.auto = autoBox.checked; });
  delBtn.addEventListener("click", () => { if (A.picks.length) edit(removeKeys(A.clip, A.picks), tr("anim.undo_delete", { n: A.picks.length })); });
  copyBtn.addEventListener("click", () => {
    if (!A.picks.length) return;
    A.copied = copyKeys(A.clip, A.picks);
    const n = A.copied.tracks.reduce((s, t) => s + t.keys.length, 0) + A.copied.events.length;
    status.textContent = tr("anim.copied_keys", { n });
  });
  pasteBtn.addEventListener("click", () => {
    if (!A.copied) return;
    const next = pasteKeys(A.clip, A.copied, A.t);
    if (next) edit(next, tr("anim.undo_paste", { t: A.t.toFixed(3) }));
  });
  easeSel.addEventListener("change", () => { if (A.picks.length) edit(setEase(A.clip, A.picks, easeSel.value), tr("anim.undo_ease", { ease: tr(`anim.ease.${easeSel.value}`) }), true); });
  nameIn.addEventListener("change", () => {
    const n = nameIn.value.trim();
    if (!n || n === A.clip.name) { nameIn.value = A.clip.name; return; }
    edit({ ...JSON.parse(JSON.stringify(A.clip)), name: n }, tr("anim.undo_name"), true);
  });
  const lengthChange = () => {
    const len = Number(lenIn.value), fps = Math.round(Number(fpsIn.value));
    if (!(len > 0) || !(fps >= 1 && fps <= 240)) { sync(); return; }
    if (len === A.clip.length && fps === A.clip.fps) return;
    edit(setLength(A.clip, len, fps), tr("anim.undo_length"));
  };
  lenIn.addEventListener("change", lengthChange);
  fpsIn.addEventListener("change", lengthChange);
  newBtn.addEventListener("click", () => edit(emptyClip(A.clip.name, A.clip.fps, A.clip.length), tr("anim.undo_new")));
  const fullClip = () => ({ ...A.clip, ...(A.sha ? { character: { glb_sha256: A.sha } } : {}) });
  const download = (data, type, filename) => {
    const a = el("a", { href: URL.createObjectURL(new Blob([data], { type })), download: filename });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  saveBtn.addEventListener("click", () => download(JSON.stringify(fullClip(), null, 1), "application/json", `${A.clip.name}.anim.json`));
  exportBtn.addEventListener("click", () => {
    if (!A.engine || !A.bytes) return;
    try {
      const out = A.engine.bake(fullClip(), A.bytes, A.clip.name);
      download(out, "model/gltf-binary", `${A.file.replace(/\.glb$/i, "") || "character"}_${A.clip.name}.glb`);
    } catch (err) {
      api.toast(message(err));
    }
  });
  clipInput.addEventListener("change", async () => {
    const f = clipInput.files && clipInput.files[0];
    clipInput.value = "";
    if (!f || !A.engine) return;
    try {
      const clip = JSON.parse(await f.text());
      A.engine.open(clip, A.rig).close();
      edit(clip, tr("anim.undo_load", { name: f.name }));
    } catch (err) {
      api.toast(message(err));
    }
  });
  importBtn.addEventListener("click", () => {
    if (!A.gltf || !animSel.value) return;
    try {
      const r = importAnimation(A.gltf, animSel.value, A.sha);
      A.engine.open(r.clip, A.rig).close();
      edit(r.clip, tr("anim.undo_import", { name: animSel.value }));
      if (r.ignored.length) api.toast(tr("anim.ignored_channels", { n: r.ignored.length }));
    } catch (err) {
      api.toast(message(err));
    }
  });

  retargetBtn.addEventListener("click", async () => {
    const clipFile = retargetClip.files && retargetClip.files[0];
    const fromFile = retargetFrom.files && retargetFrom.files[0];
    if (!A.engine || !A.gltf) return;
    if (!clipFile || !fromFile) { api.toast(tr("anim.retarget_need")); return; }
    try {
      const clip = JSON.parse(await clipFile.text());
      const buffer = await fromFile.arrayBuffer();
      const made = clip.character && clip.character.glb_sha256;
      if (made && made !== await sha256Hex(buffer)) throw new ClipError("anim.error.retarget_other", { file: fromFile.name });
      const r = A.engine.retarget(clip, parseGlb(buffer).doc, A.gltf.doc);
      A.engine.open(r.clip, A.rig).close();
      edit(r.clip, tr("anim.undo_retarget", { name: clipFile.name }));
      A.retarget = { scale: r.scale, skipped: r.skipped, renamed: r.renamed, presets: r.presets };
      api.toast(r.skipped.length ? tr("anim.retarget_skipped", { n: r.skipped.length, list: r.skipped.slice(0, 6).join(", ") })
        : tr("anim.retarget_done", { scale: r.scale.toFixed(3) }));
    } catch (err) {
      api.toast(message(err));
    }
  });

  captureBtn.addEventListener("click", async () => {
    const f = captureFile.files && captureFile.files[0];
    if (!A.engine || !A.gltf) return;
    if (!f) { api.toast(tr("anim.capture_need")); return; }
    try {
      const name = f.name.replace(/\.(json|bvh)$/i, "") || "capture";
      const r = A.engine.captureSolve(f.name, new Uint8Array(await f.arrayBuffer()), A.gltf.doc, { up_z: captureUpZ.checked, name });
      A.engine.open(r.clip, A.rig).close();
      edit(r.clip, tr("anim.undo_capture", { name: f.name }));
      const { clip, ...report } = r;
      A.capture = report;
      const counts = { frames: r.solved_frames, skipped: r.skipped_frames.length, keys: r.reduced ? r.reduced.keys_after : Object.values(r.keys).reduce((a, b) => a + b, 0) };
      api.toast(r.skipped_frames.length ? tr("anim.capture_skipped", counts) : tr("anim.capture_done", counts));
    } catch (err) {
      api.toast(message(err));
    }
  });

  pose.onLoad((gltf, sha, bytes, file) => {
    A.gltf = gltf;
    A.sha = sha;
    A.bytes = bytes;
    A.file = file || "";
    if (A.rig) A.rig.close();
    A.rig = null;
    bindRig();
    fillReach();
    fillMorphs();
    reopen();
    A.playing = false;
    animSel.textContent = "";
    const names = animationNames(gltf);
    for (const n of names) animSel.appendChild(el("option", { value: n }, n));
    animSel.disabled = !names.length;
    status.textContent = names.length ? tr("anim.status_animations", { n: names.length }) : tr("anim.status_no_animations");
    show();
    sync();
  });
  pose.onEdit((bones) => {
    if (!A.auto || A.playing) return;
    keyBones(bones, tr("anim.undo_auto", { t: A.t.toFixed(3) }));
  });
  pose.onSelect(() => sync());

  window.gfAnimTest = {
    state: () => ({ t: A.t, playing: A.playing, picks: A.picks.slice(), clip: JSON.parse(JSON.stringify(A.clip)) }),
    setTime,
    pick: (id, t) => { A.picks = [{ id, t }]; sync(); },
    sampleAt: (t) => (A.handle ? A.handle.sample(t) : null),
    retarget: () => (A.retarget ? JSON.parse(JSON.stringify(A.retarget)) : null),
    capture: () => (A.capture ? JSON.parse(JSON.stringify(A.capture)) : null),
  };

  loadClipEngine().then((engine) => {
    A.engine = engine;
    status.textContent = tr("anim.status_ready");
    bindRig();
    reopen();
    sync();
  }).catch((err) => {
    status.textContent = tr("anim.status_no_engine", { error: String(err && err.message ? err.message : err) });
  });
  sync();
}
