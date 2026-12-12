import { tr } from "../i18n.js";
import { parseGlb, PoseError } from "../gltf.js";
import { Rig, qmul, qconj, qnorm, axisQ, eulerQ, qEulerNear } from "../pose_core.js";
import { sha256Hex } from "../anim_core.js";
import { mountTimeline } from "./anim_timeline.js";

const AXES = ["x", "y", "z"];
const JOINT_COLOR = [1.0, 0.55, 0.1];
const PICKED_COLOR = [0.2, 0.9, 1.0];
const RING_COLORS = [[0.95, 0.25, 0.25], [0.3, 0.9, 0.3], [0.3, 0.5, 1.0]];
const RING_GRABBED = [1.0, 0.95, 0.3];
const TARGET_COLOR = [1.0, 0.2, 0.9];
const RING_N = 48;
const GRAB_PX = 8;

function segDist(px, py, a, b) {
  const dx = b.x - a.x, dy = b.y - a.y, l = dx * dx + dy * dy;
  const t = l > 0 ? Math.max(0, Math.min(1, ((px - a.x) * dx + (py - a.y) * dy) / l)) : 0;
  return Math.hypot(px - a.x - t * dx, py - a.y - t * dy);
}

function el(tag, attrs, text) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
}

function toView(src, turn, out = new Float32Array(src.length)) {
  for (let i = 0; i < src.length; i += 3) {
    const x = src[i], y = src[i + 1], z = src[i + 2];
    out[i] = turn * x; out[i + 1] = -turn * z; out[i + 2] = y;
  }
  return out;
}

function finestLods(meshes) {
  const best = new Map();
  meshes.forEach((m, k) => {
    const hit = /^(.*?)[_.]?LOD(\d+)$/i.exec(m.name || "");
    const base = hit ? hit[1] : `#${k}`, lod = hit ? Number(hit[2]) : 0;
    const was = best.get(base);
    if (!was || lod < was.lod) best.set(base, { k, lod });
  });
  return new Set([...best.values()].map((v) => v.k));
}

function facesBack(rig) {
  const G = rig.globals(new Map());
  let sum = 0, n = 0;
  for (const i of rig.jointSet) {
    if (/(_l|\.L|Left)$/.test(rig.nodes[i].name || "")) { sum += G[i][3]; n++; }
  }
  return n > 0 && sum / n < -1e-3;
}

function message(err) {
  return err instanceof PoseError ? tr(err.key, err.vars) : String(err && err.message ? err.message : err);
}

async function imageRgba(gltf, imageIndex) {
  const img = gltf.doc.images && gltf.doc.images[imageIndex];
  if (!img || img.bufferView === undefined) return null;
  const v = gltf.doc.bufferViews[img.bufferView];
  const bytes = gltf.bin.slice(v.byteOffset || 0, (v.byteOffset || 0) + v.byteLength);
  const bmp = await createImageBitmap(new Blob([bytes], { type: img.mimeType || "image/png" }));
  const c = new OffscreenCanvas(bmp.width, bmp.height);
  const g = c.getContext("2d");
  g.drawImage(bmp, 0, 0);
  return { width: bmp.width, height: bmp.height, rgba: new Uint8Array(g.getImageData(0, 0, bmp.width, bmp.height).data.buffer) };
}

function mount(root, api) {
  const S = { rig: null, name: "", degrees: {}, root: null, moves: new Map(), bone: "", drawn: 0, textures: [], pending: false, joints: true, turn: 1, shown: new Set(), rings: true, ringR: 0.08, globals: null, grab: null, ik: null, ikArm: false, keepEnd: true, morph: { weights: new Map(), face: new Map() }, sampled: new Set(), sampledMoves: new Set() };
  const status = el("div", { class: "muted" }, tr("pose.status_empty"));
  const glbInput = el("input", { type: "file", accept: ".glb", "aria-label": tr("pose.load_character") });
  const loadRow = el("label", { class: "row" }, `${tr("pose.load_character")} `);
  loadRow.appendChild(glbInput);
  const boneSel = el("select", { "aria-label": tr("pose.bone") });
  const boneRow = el("label", { class: "row" }, `${tr("pose.bone")} `);
  boneRow.appendChild(boneSel);
  const hint = el("div", { class: "muted" }, tr("pose.pick_hint"));
  const sliders = {};
  const sliderBox = el("div");
  for (const a of AXES) {
    const row = el("div", { class: "row" });
    const range = el("input", { type: "range", min: "-180", max: "180", step: "0.5", value: "0", "aria-label": tr(`pose.axis.${a}`) });
    const num = el("input", { type: "number", min: "-180", max: "180", step: "0.5", value: "0", style: "width:5.5em", "aria-label": tr(`pose.axis.${a}`) });
    let from = null;
    const live = (v) => {
      if (!S.bone) return;
      if (from === null) from = current(S.bone).slice();
      setAxis(S.bone, a, v);
      range.value = String(v);
      num.value = String(v);
      schedule();
    };
    const commit = () => {
      if (!S.bone || from === null) return;
      const bone = S.bone, was = from, to = current(bone).slice();
      from = null;
      if (was.every((x, k) => x === to[k])) return;
      api.pushUndo({ label: tr("pose.undo_bone", { bone }), undo: () => setBone(bone, was), redo: () => setBone(bone, to) });
      edited([bone]);
    };
    range.addEventListener("input", () => live(Number(range.value)));
    range.addEventListener("change", commit);
    num.addEventListener("input", () => { const v = Number(num.value); if (Number.isFinite(v)) live(Math.max(-180, Math.min(180, v))); });
    num.addEventListener("change", commit);
    sliders[a] = { range, num };
    row.append(el("label", { style: "display:inline-block;min-width:3em" }, tr(`pose.axis.${a}`)), range, num);
    sliderBox.appendChild(row);
  }
  const resetBone = el("button", {}, tr("pose.reset_bone"));
  const resetAll = el("button", {}, tr("pose.reset_all"));
  const jointsBox = el("input", { type: "checkbox", "aria-label": tr("pose.show_joints") });
  jointsBox.checked = true;
  const ringsBox = el("input", { type: "checkbox", "aria-label": tr("pose.rings") });
  ringsBox.checked = true;
  const turnBox = el("input", { type: "checkbox", "aria-label": tr("pose.turn") });
  const turnRow = el("div", { class: "row" });
  const turnLabel = el("label", { title: tr("pose.turn_tip") });
  turnLabel.append(turnBox, ` ${tr("pose.turn")}`);
  turnRow.append(turnLabel);
  const tools = el("div", { class: "row" });
  tools.append(resetBone, resetAll, el("label", {}, ` ${tr("pose.show_joints")} `), jointsBox, el("label", { title: tr("pose.rings_tip") }, ` ${tr("pose.rings")} `), ringsBox);
  const saveBtn = el("button", {}, tr("pose.save"));
  const poseInput = el("input", { type: "file", accept: ".json", "aria-label": tr("pose.load_pose") });
  const poseRow = el("label", { class: "row" }, `${tr("pose.load_pose")} `);
  poseRow.appendChild(poseInput);
  const fileRow = el("div", { class: "row" });
  fileRow.append(saveBtn);
  const onlyBox = el("input", { type: "checkbox", "aria-label": tr("pose.show_only") });
  const onlyRow = el("div", { class: "row" });
  const onlyLabel = el("label", { title: tr("pose.show_only_tip") });
  onlyLabel.append(onlyBox, ` ${tr("pose.show_only")}`);
  onlyRow.append(onlyLabel);
  onlyBox.addEventListener("change", () => { if (api.soloMeshes) api.soloMeshes(onlyBox.checked ? "pose-" : null); });
  const ikBox = el("details");
  ikBox.appendChild(el("summary", {}, tr("pose.ik")));
  const ikChain = el("div", { class: "muted" }, tr("pose.ik_no_chain"));
  const ikPick = el("button", { title: tr("pose.ik_pick_tip") }, tr("pose.ik_pick"));
  const ikPickRow = el("div", { class: "row" });
  ikPickRow.append(ikPick);
  const keepBox = el("input", { type: "checkbox", "aria-label": tr("pose.ik_keep") });
  keepBox.checked = true;
  const keepRow = el("div", { class: "row" });
  const keepLabel = el("label");
  keepLabel.append(keepBox, ` ${tr("pose.ik_keep")}`);
  keepRow.append(keepLabel);
  const swivel = el("input", { type: "range", min: "-180", max: "180", step: "1", value: "0", "aria-label": tr("pose.ik_swivel") });
  const swivelRow = el("div", { class: "row" });
  const swivelLabel = el("label", { title: tr("pose.ik_swivel_tip") }, `${tr("pose.ik_swivel")} `);
  swivelLabel.appendChild(swivel);
  swivelRow.append(swivelLabel);
  const ikStatus = el("div", { class: "muted" });
  ikBox.append(ikChain, ikPickRow, keepRow, swivelRow, ikStatus);
  root.append(status, loadRow, turnRow, onlyRow, boneRow, hint, sliderBox, tools, ikBox, fileRow, poseRow);
  const hooks = { load: [], edit: [], select: [] };
  const edited = (bones) => {
    for (const b of bones) { S.sampled.delete(b); S.sampledMoves.delete(b); }
    for (const f of hooks.edit) f(bones.filter(Boolean));
  };

  const current = (bone) => S.degrees[bone] || [0, 0, 0];
  const setAxis = (bone, a, v) => {
    const d = current(bone).slice();
    d[AXES.indexOf(a)] = v;
    if (d.every((x) => x === 0)) delete S.degrees[bone]; else S.degrees[bone] = d;
  };
  const setBone = (bone, d) => {
    if (d.every((x) => x === 0)) delete S.degrees[bone]; else S.degrees[bone] = d.slice();
    if (bone === S.bone) syncSliders();
    schedule();
  };
  const setAll = (degrees) => {
    S.degrees = JSON.parse(JSON.stringify(degrees));
    S.sampled = new Set();
    syncSliders();
    schedule();
  };
  const syncSliders = () => {
    const d = current(S.bone);
    AXES.forEach((a, k) => {
      const v = Math.round(d[k] * 100) / 100;
      sliders[a].range.value = String(v);
      sliders[a].num.value = String(v);
      sliders[a].range.disabled = !S.bone;
      sliders[a].num.disabled = !S.bone;
    });
  };
  const schedule = () => {
    if (S.pending) return;
    S.pending = true;
    requestAnimationFrame(() => { S.pending = false; draw(); });
  };

  const jointName = (i) => S.rig.nodes[i].name;
  const posable = () => [...S.rig.jointSet].filter((i) => jointName(i) !== undefined && S.rig.byName.get(jointName(i)) === i).sort((a, b) => a - b);

  const weightsOf = (m) => m.targetNames.map((n, k) => {
    const w = S.morph.weights.get(`${m.meshName}/${n}`);
    if (w !== undefined) return w;
    const f = S.morph.face.get(n);
    return f !== undefined ? f : m.defaults[k];
  });

  const drawnPose = () => {
    const p = S.rig.poseFromDegrees(S.degrees, S.root);
    for (const [name, t] of S.moves) {
      const i = S.rig.byName.get(name);
      if (i !== undefined && i >= 0) p.set(i, { ...(p.get(i) || {}), t: t.slice() });
    }
    return p;
  };

  const draw = () => {
    if (!S.rig) return;
    let out;
    try {
      const p = drawnPose();
      out = S.rig.skinned(p, S.shown, true, weightsOf);
    } catch (err) {
      api.toast(message(err));
      return;
    }
    out.meshes.forEach((r) => {
      api.updateExtraMesh(`pose-${r.index}`, toView(r.positions, S.turn), r.normals ? toView(r.normals, S.turn) : null);
    });
    S.globals = out.globals;
    drawRings();
    if (!S.joints) { api.setOverlay("pose-joints", null); api.setOverlay("pose-picked", null); return; }
    const pts = [], lines = [];
    const at = (i) => { const m = out.globals[i]; return [S.turn * m[3], -S.turn * m[11], m[7]]; };
    for (const i of S.rig.jointSet) {
      pts.push(...at(i));
      const p = S.rig.parent[i];
      if (p >= 0 && S.rig.jointSet.has(p)) lines.push(...at(p), ...at(i));
    }
    api.setOverlay("pose-joints", { points: pts, lines, color: JOINT_COLOR });
    const b = S.bone && S.rig.byName.get(S.bone);
    api.setOverlay("pose-picked", b !== undefined && b !== "" && b >= 0 ? { points: at(b), color: PICKED_COLOR } : null);
  };

  const ringFrame = () => {
    const b = S.bone ? S.rig.byName.get(S.bone) : -1;
    if (!S.rings || !S.globals || b === undefined || b < 0) return null;
    const m = S.globals[b];
    const v = (x, y, z) => [S.turn * x, -S.turn * z, y];
    const axes = [0, 1, 2].map((k) => { const a = v(m[k], m[4 + k], m[8 + k]); const l = Math.hypot(a[0], a[1], a[2]) || 1; return a.map((x) => x / l); });
    return { b, c: v(m[3], m[7], m[11]), axes };
  };

  const ringPoints = (f, k) => {
    const u = f.axes[(k + 1) % 3], w = f.axes[(k + 2) % 3], pts = [];
    for (let i = 0; i <= RING_N; i++) {
      const t = (i / RING_N) * 2 * Math.PI, c = Math.cos(t), sn = Math.sin(t);
      pts.push([0, 1, 2].map((j) => f.c[j] + S.ringR * (c * u[j] + sn * w[j])));
    }
    return pts;
  };

  const drawRings = () => {
    const f = ringFrame();
    for (let k = 0; k < 3; k++) {
      if (!f) { api.setOverlay(`pose-ring-${"xyz"[k]}`, null); continue; }
      const pts = ringPoints(f, k), lines = [];
      for (let i = 0; i < RING_N; i++) lines.push(...pts[i], ...pts[i + 1]);
      api.setOverlay(`pose-ring-${"xyz"[k]}`, { lines, color: S.grab && S.grab.k === k ? RING_GRABBED : RING_COLORS[k] });
    }
  };

  const nearRing = (x, y) => {
    const f = ringFrame();
    if (!f || !api.toClient) return null;
    let best = null;
    for (let k = 0; k < 3; k++) {
      const pts = ringPoints(f, k).map((p) => api.toClient(p, x, y));
      for (let i = 0; i < RING_N; i++) {
        if (!pts[i] || !pts[i + 1]) continue;
        const d = segDist(x, y, pts[i], pts[i + 1]);
        if (d < GRAB_PX && (!best || d < best.d)) best = { k, d };
      }
    }
    return best ? { ...best, f } : null;
  };

  const onCanvas = (e) => e.target && e.target.tagName === "CANVAS" && !!e.target.closest("#view");

  window.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || e.altKey || !S.rig || !S.bone || !onCanvas(e)) return;
    const hit = nearRing(e.clientX, e.clientY);
    if (!hit) return;
    const c = api.toClient(hit.f.c, e.clientX, e.clientY);
    if (!c) return;
    e.stopPropagation();
    e.preventDefault();
    const axis = hit.f.axes[hit.k];
    const toEye = c.ortho ? c.f.map((x) => -x) : c.eye.map((x, j) => x - hit.f.c[j]);
    const sign = axis[0] * toEye[0] + axis[1] * toEye[1] + axis[2] * toEye[2] >= 0 ? 1 : -1;
    const bone = S.bone, i = hit.f.b, d0 = current(bone).slice();
    const a0 = Math.atan2(e.clientY - c.y, e.clientX - c.x);
    S.grab = { k: hit.k, bone, i, d0, q0: qnorm(qmul(S.rig.rest[i].q, eulerQ(d0))), c, last: a0, total: 0, sign };
    schedule();
  }, true);

  window.addEventListener("pointermove", (e) => {
    const g = S.grab;
    if (!g) return;
    e.stopPropagation();
    const a = Math.atan2(e.clientY - g.c.y, e.clientX - g.c.x);
    let step = a - g.last;
    if (step > Math.PI) step -= 2 * Math.PI;
    if (step < -Math.PI) step += 2 * Math.PI;
    g.total += step;
    g.last = a;
    const q = qnorm(qmul(g.q0, axisQ(g.k, (-g.total * 180 / Math.PI) * g.sign)));
    setBone(g.bone, qEulerNear(qmul(qconj(S.rig.rest[g.i].q), q), current(g.bone)));
  }, true);

  window.addEventListener("pointerup", (e) => {
    const g = S.grab;
    if (!g) return;
    e.stopPropagation();
    S.grab = null;
    const to = current(g.bone).slice();
    if (to.some((x, k) => x !== g.d0[k])) {
      api.pushUndo({ label: tr("pose.undo_bone", { bone: g.bone }), undo: () => setBone(g.bone, g.d0), redo: () => setBone(g.bone, to) });
      edited([g.bone]);
    }
    schedule();
  }, true);

  window.gfPoseTest = {
    ringClient: (k, i) => {
      const f = ringFrame(), cv = document.querySelector("#view canvas");
      if (!f || !cv) return null;
      const r = cv.getBoundingClientRect();
      return api.toClient(ringPoints(f, k)[i], r.left + r.width / 2, r.top + r.height / 2);
    },
    centreClient: () => {
      const f = ringFrame(), cv = document.querySelector("#view canvas");
      if (!f || !cv) return null;
      const r = cv.getBoundingClientRect();
      return api.toClient(f.c, r.left + r.width / 2, r.top + r.height / 2);
    },
    degrees: (bone) => current(bone).slice(),
    jointClient: (name) => {
      const i = S.rig ? S.rig.byName.get(name) : -1, cv = document.querySelector("#view canvas");
      if (i === undefined || i < 0 || !S.globals || !cv) return null;
      const m = S.globals[i], r = cv.getBoundingClientRect();
      return api.toClient([S.turn * m[3], -S.turn * m[11], m[7]], r.left + r.width / 2, r.top + r.height / 2);
    },
    ik: () => (S.ik ? { miss: S.ik.miss, reachable: S.ik.reachable, swivel: S.ik.swivel } : null),
    weights: () => (S.rig ? Object.fromEntries(S.rig.meshes.filter((m) => m.targetNames.length).map((m) => {
      const w = weightsOf(m);
      return [m.name, Object.fromEntries(m.targetNames.map((n, k) => [n, w[k]]))];
    })) : null),
    meshWorld: (name) => {
      const k = S.rig ? S.rig.meshes.findIndex((m) => m.name === name) : -1;
      if (k < 0) return null;
      const r = S.rig.skinned(drawnPose(), new Set([k]), true, weightsOf).meshes[0];
      return { positions: Array.from(r.positions), weights: weightsOf(S.rig.meshes[k]) };
    },
    world: () => {
      if (!S.rig || !S.globals) return null;
      const out = {};
      for (const i of S.rig.jointSet) if (jointName(i) !== undefined) out[jointName(i)] = Array.from(S.globals[i]);
      return out;
    },
  };

  const clearMeshes = () => {
    for (const k of S.shown) api.setExtraMesh(`pose-${k}`, null);
    for (const t of S.textures) if (t && api.dropTexture) api.dropTexture(t);
    S.shown = new Set();
    S.textures = [];
    api.setOverlay("pose-joints", null);
    api.setOverlay("pose-picked", null);
    for (const a of "xyz") api.setOverlay(`pose-ring-${a}`, null);
    api.setOverlay("pose-target", null);
    S.globals = null;
    S.ik = null;
    S.ikArm = false;
  };

  const fillBones = () => {
    boneSel.textContent = "";
    boneSel.appendChild(el("option", { value: "" }, tr("pose.bone_none")));
    for (const i of posable()) boneSel.appendChild(el("option", { value: jointName(i) }, jointName(i)));
    boneSel.value = S.bone;
  };

  const select = (bone) => {
    if (bone !== S.bone) { S.ik = null; S.ikArm = false; }
    S.bone = bone;
    boneSel.value = bone;
    syncSliders();
    syncIk();
    schedule();
    for (const f of hooks.select) f(bone);
  };

  const chainOfBone = () => {
    const i = S.rig && S.bone ? S.rig.byName.get(S.bone) : -1;
    return i !== undefined && i >= 0 ? S.rig.chainTo(i) : null;
  };

  const syncIk = () => {
    const chain = chainOfBone();
    ikChain.textContent = chain ? tr("pose.ik_chain", { chain: chain.map(jointName).join(" > ") }) : tr("pose.ik_no_chain");
    ikPick.disabled = !chain;
    ikPick.textContent = S.ikArm ? tr("pose.ik_picking") : tr("pose.ik_pick");
    swivel.disabled = !S.ik;
    swivel.value = String(S.ik ? S.ik.swivel : 0);
    ikStatus.textContent = S.ik ? (S.ik.reachable ? tr("pose.ik_reached", { mm: (S.ik.miss * 1000).toFixed(1) }) : tr("pose.ik_out_of_reach", { mm: (S.ik.miss * 1000).toFixed(1) })) : "";
    api.setOverlay("pose-target", S.ik ? { points: S.ik.view, color: TARGET_COLOR } : null);
  };

  const solveIk = (ik, sw) => {
    const r = S.rig.solveTwoBone(ik.start, S.root, ik.chain, ik.target, { pole: ik.pole, swivel: sw, keepEnd: ik.keepEnd });
    return { ...ik, swivel: sw, pole: ik.pole || r.pole, degrees: r.degrees, miss: r.miss, reachable: r.reachable };
  };

  const applyIk = (ik) => {
    S.ik = ik;
    S.degrees = JSON.parse(JSON.stringify(ik ? ik.degrees : S.degrees));
    syncSliders();
    syncIk();
    schedule();
  };

  const setIkState = (degrees, ik) => {
    S.ik = ik;
    S.degrees = JSON.parse(JSON.stringify(degrees));
    syncSliders();
    syncIk();
    schedule();
  };

  const pickTarget = (hit) => {
    if (!S.ikArm || !S.rig) return;
    S.ikArm = false;
    const chain = chainOfBone();
    if (!hit || !chain) { syncIk(); return; }
    const v = hit.point, t = S.turn;
    const target = [t * v[0], v[2], -t * v[1]];
    const was = JSON.parse(JSON.stringify(S.degrees)), wasIk = S.ik;
    const ik = solveIk({ chain, target, view: [v[0], v[1], v[2]], start: was, pole: null, keepEnd: S.keepEnd }, 0);
    applyIk(ik);
    const to = JSON.parse(JSON.stringify(S.degrees));
    api.pushUndo({ label: tr("pose.undo_ik", { bone: jointName(chain[2]) }), undo: () => setIkState(was, wasIk), redo: () => setIkState(to, ik) });
    edited(chain.map(jointName));
  };

  const loadCharacter = async (file) => {
    let rig, gltf, sha = "", textures = [], buffer = null;
    try {
      buffer = await file.arrayBuffer();
      gltf = parseGlb(buffer);
      sha = await sha256Hex(buffer).catch(() => "");
      rig = new Rig(gltf);
      if (!rig.meshes.length) throw new PoseError("pose.error.no_skin");
      const cache = new Map();
      const shown = finestLods(rig.meshes);
      for (const [k, m] of rig.meshes.entries()) {
        if (!shown.has(k)) { textures.push(null); continue; }
        const mat = m.material !== undefined ? gltf.doc.materials[m.material] : null;
        const pbr = (mat && mat.pbrMetallicRoughness) || {};
        const ti = pbr.baseColorTexture ? gltf.doc.textures[pbr.baseColorTexture.index].source : undefined;
        if (ti !== undefined && !cache.has(ti)) {
          const img = await imageRgba(gltf, ti).catch(() => null);
          cache.set(ti, img && api.materialTexture ? api.materialTexture(img.width, img.height, img.rgba, true) : null);
        }
        textures.push({ tex: ti !== undefined ? cache.get(ti) : null, colour: pbr.baseColorFactor || [0.75, 0.72, 0.7, 1], cut: mat && mat.alphaMode === "MASK" ? (mat.alphaCutoff ?? 0.5) : 0 });
      }
    } catch (err) {
      for (const t of new Set(textures.map((x) => x && x.tex).filter(Boolean))) if (api.dropTexture) api.dropTexture(t);
      api.toast(message(err));
      return;
    }
    clearMeshes();
    S.textures = [...new Set(textures.map((t) => t && t.tex).filter(Boolean))];
    S.rig = rig;
    S.name = file.name;
    S.degrees = {};
    S.root = null;
    S.moves = new Map();
    S.morph = { weights: new Map(), face: new Map() };
    S.sampled = new Set();
    S.sampledMoves = new Set();
    S.bone = "";
    S.turn = facesBack(rig) ? -1 : 1;
    turnBox.checked = S.turn < 0;
    let all = [];
    S.shown = finestLods(rig.meshes);
    S.grab = null;
    const restWorld = new Map(rig.skinned(new Map(), S.shown, true).meshes.map((r) => [r.index, r]));
    rig.meshes.forEach((m, k) => {
      if (!S.shown.has(k)) return;
      const t = textures[k];
      const rw = restWorld.get(k);
      const spec = { positions: toView(rw.positions, S.turn), indices: m.indices, normals: rw.normals ? toView(rw.normals, S.turn) : null, uvs: m.uvs, color: t.colour.slice(0, 3), label: m.name, key: `pose:${m.name}` };
      if (t.tex && m.uvs) {
        spec.parts = [{ first: 0, count: m.indices.length / 3, look: 0 }];
        spec.look = [{ colour: [1, 1, 1, 1], roughness: 0.8, glass: false, tex: t.tex, cut: t.cut }];
      }
      api.setExtraMesh(`pose-${k}`, spec);
      all = all.concat(Array.from(spec.positions));
    });
    fillBones();
    syncSliders();
    syncIk();
    status.textContent = tr("pose.status_loaded", { name: file.name, meshes: S.shown.size, all: rig.meshes.length, joints: rig.jointSet.size });
    {
      let lo = Infinity, hi = -Infinity;
      for (let i = 2; i < all.length; i += 3) { lo = Math.min(lo, all[i]); hi = Math.max(hi, all[i]); }
      S.ringR = Number.isFinite(hi - lo) && hi > lo ? 0.05 * (hi - lo) : 0.08;
    }
    api.frameMeshes(all);
    draw();
    for (const f of hooks.load) f(gltf, sha, new Uint8Array(buffer), file.name);
  };

  const pickBone = (hit) => {
    if (S.ikArm || !S.rig || !hit || !String(hit.mesh).startsWith("pose-")) return;
    const k = Number(String(hit.mesh).slice(5));
    const m = S.rig.meshes[k];
    if (!m || !S.shown.has(k)) return;
    const corner = hit.corners[hit.bary.indexOf(Math.max(...hit.bary))];
    const sk = S.rig.skins.get(m.skin);
    let best = -1, bw = 0;
    for (const [J, W] of m.sets) for (let c = 0; c < 4; c++) if (W[corner * 4 + c] > bw) { bw = W[corner * 4 + c]; best = sk.joints[J[corner * 4 + c]]; }
    while (best >= 0 && /twist/i.test(jointName(best)) && S.rig.parent[best] >= 0) best = S.rig.parent[best];
    if (best >= 0) select(jointName(best));
  };

  glbInput.addEventListener("change", () => { const f = glbInput.files && glbInput.files[0]; if (f) loadCharacter(f); glbInput.value = ""; });
  boneSel.addEventListener("change", () => select(boneSel.value));
  resetBone.addEventListener("click", () => {
    if (!S.bone) return;
    const bone = S.bone, was = current(bone).slice();
    if (was.every((x) => x === 0)) return;
    setBone(bone, [0, 0, 0]);
    api.pushUndo({ label: tr("pose.undo_reset_bone", { bone }), undo: () => setBone(bone, was), redo: () => setBone(bone, [0, 0, 0]) });
    edited([bone]);
  });
  resetAll.addEventListener("click", () => {
    const was = JSON.parse(JSON.stringify(S.degrees));
    if (!Object.keys(was).length) return;
    setAll({});
    api.pushUndo({ label: tr("pose.undo_reset_all"), undo: () => setAll(was), redo: () => setAll({}) });
    edited(Object.keys(was));
  });
  jointsBox.addEventListener("change", () => { S.joints = jointsBox.checked; schedule(); });
  ringsBox.addEventListener("change", () => { S.rings = ringsBox.checked; schedule(); });
  turnBox.addEventListener("change", () => { S.turn = turnBox.checked ? -1 : 1; schedule(); });
  saveBtn.addEventListener("click", () => {
    if (!S.rig) return;
    const text = JSON.stringify(S.rig.toFile(S.degrees, S.root), null, 1);
    const a = el("a", { href: URL.createObjectURL(new Blob([text], { type: "application/json" })), download: `${S.name.replace(/\.glb$/i, "")}.pose.json` });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  });
  poseInput.addEventListener("change", async () => {
    const f = poseInput.files && poseInput.files[0];
    poseInput.value = "";
    if (!f || !S.rig) return;
    try {
      const { degrees, rootOffset } = S.rig.fromFile(JSON.parse(await f.text()));
      const was = JSON.parse(JSON.stringify(S.degrees)), wasRoot = S.root;
      S.root = rootOffset;
      setAll(degrees);
      api.pushUndo({ label: tr("pose.undo_load", { name: f.name }), undo: () => { S.root = wasRoot; setAll(was); }, redo: () => { S.root = rootOffset; setAll(degrees); } });
    } catch (err) {
      api.toast(message(err));
    }
  });
  api.onPick(pickBone, "pose-");
  api.onPick(pickTarget);
  ikPick.addEventListener("click", () => { if (!chainOfBone()) return; S.ikArm = !S.ikArm; syncIk(); });
  keepBox.addEventListener("change", () => { S.keepEnd = keepBox.checked; });
  {
    let from = null;
    swivel.addEventListener("input", () => {
      if (!S.ik) return;
      if (from === null) from = { degrees: JSON.parse(JSON.stringify(S.degrees)), ik: S.ik };
      applyIk(solveIk(S.ik, Number(swivel.value)));
    });
    swivel.addEventListener("change", () => {
      if (!S.ik || from === null) return;
      const was = from, to = { degrees: JSON.parse(JSON.stringify(S.degrees)), ik: S.ik };
      from = null;
      if (was.ik.swivel === to.ik.swivel) return;
      api.pushUndo({ label: tr("pose.undo_swivel", { deg: to.ik.swivel }), undo: () => setIkState(was.degrees, was.ik), redo: () => setIkState(to.degrees, to.ik) });
      edited(to.ik.chain.map(jointName));
    });
  }
  syncSliders();

  const restIndex = (name) => {
    const i = S.rig ? S.rig.byName.get(name) : undefined;
    return i !== undefined && i >= 0 ? i : -1;
  };
  mountTimeline(root, {
    rig: () => S.rig,
    globals: () => (S.rig ? S.rig.globals(drawnPose()) : null),
    morphMeshes: () => {
      const out = new Map();
      if (S.rig) for (const m of S.rig.meshes) if (m.targetNames.length && !out.has(m.meshName)) out.set(m.meshName, m.targetNames.slice());
      return out;
    },
    weight: (mesh, target) => {
      const w = S.morph.weights.get(`${mesh}/${target}`);
      if (w !== undefined) return w;
      const m = S.rig && S.rig.meshes.find((x) => x.meshName === mesh);
      const k = m ? m.targetNames.indexOf(target) : -1;
      const f = S.morph.face.get(target);
      return f !== undefined ? f : k >= 0 ? m.defaults[k] : 0;
    },
    previewWeight: (mesh, target, w) => { S.morph.weights.set(`${mesh}/${target}`, w); schedule(); },
    bone: () => S.bone,
    posedBones: () => [...new Set([...Object.keys(S.degrees), ...(S.root && S.root.name ? [S.root.name] : []), ...S.moves.keys()])],
    boneValue: (name) => {
      const i = restIndex(name);
      if (i < 0) return {};
      const r = S.rig.rest[i];
      const out = { q: qnorm(qmul(r.q, eulerQ(current(name)))) };
      if (S.moves.has(name)) out.t = S.moves.get(name).slice();
      else if (S.root && S.root.name === name) out.t = r.t.map((x, k) => x + S.root.t[k]);
      return out;
    },
    showSample: (s) => {
      S.morph = { weights: s.weights || new Map(), face: s.face || new Map() };
      const turned = new Set(), moved = new Set();
      for (const [name, q] of s.rotations) {
        const i = restIndex(name);
        if (i < 0) continue;
        const was = current(name);
        const d = qEulerNear(qmul(qconj(S.rig.rest[i].q), q), was);
        if (d.every((x) => Math.abs(x) < 1e-9)) delete S.degrees[name]; else S.degrees[name] = d;
        if (S.sampled.has(name) || d.some((x, k) => Math.abs(x - was[k]) > 1e-9)) turned.add(name);
      }
      for (const name of S.sampled) if (!turned.has(name)) delete S.degrees[name];
      S.sampled = turned;
      for (const [name, t] of s.translations) {
        const i = restIndex(name);
        if (i < 0) continue;
        if (!S.moves.size && (!S.root || S.root.name === name)) S.root = { name, t: t.map((x, k) => x - S.rig.rest[i].t[k]) };
        else S.moves.set(name, t.slice());
        moved.add(name);
      }
      for (const name of S.sampledMoves) {
        if (moved.has(name)) continue;
        if (S.root && S.root.name === name) S.root = null;
        else S.moves.delete(name);
      }
      S.sampledMoves = moved;
      syncSliders();
      schedule();
    },
    onLoad: (f) => hooks.load.push(f),
    onEdit: (f) => hooks.edit.push(f),
    onSelect: (f) => hooks.select.push(f),
  }, api);
}

window.GF.registerPanel({ id: "pose", title: "Body pose", order: 35, mount });
