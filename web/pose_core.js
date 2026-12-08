import { colToRow, PoseError } from "./gltf.js";

export const POSE_FORMAT = "gazeforge-pose/1";
const D2R = Math.PI / 180;

export function qmul(a, b) {
  const [ax, ay, az, aw] = a, [bx, by, bz, bw] = b;
  return [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz];
}

export function qconj(q) {
  return [-q[0], -q[1], -q[2], q[3]];
}

export function qnorm(q) {
  const l = Math.hypot(q[0], q[1], q[2], q[3]) || 1;
  return q.map((x) => x / l);
}

export function axisQ(axis, deg) {
  const h = deg * D2R / 2, s = Math.sin(h);
  const q = [0, 0, 0, Math.cos(h)];
  q[axis] = s;
  return q;
}

export function eulerQ(d) {
  return qmul(qmul(axisQ(0, d[0]), axisQ(1, d[1])), axisQ(2, d[2]));
}

export function qmat3(q) {
  const [x, y, z, w] = q;
  return [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w), 2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w), 2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)];
}

function wrap(a) {
  let x = ((a + 180) % 360 + 360) % 360 - 180;
  if (x === -180) x = 180;
  return x;
}

export function qEuler(q) {
  const m = qmat3(qnorm(q));
  const sy = Math.max(-1, Math.min(1, m[2]));
  const y = Math.atan2(sy, Math.hypot(m[0], m[1]));
  let x, z;
  if (Math.hypot(m[0], m[1]) > 1e-9) {
    x = Math.atan2(-m[5], m[8]);
    z = Math.atan2(-m[1], m[0]);
  } else {
    x = Math.atan2(m[7], m[4]);
    z = 0;
  }
  return [wrap(x / D2R), wrap(y / D2R), wrap(z / D2R)];
}

export function qEulerNear(q, prev) {
  const a = qEuler(q);
  const b = [wrap(a[0] + 180), wrap(180 - a[1]), wrap(a[2] + 180)];
  const gap = (d) => d.reduce((s, x, k) => s + Math.abs(wrap(x - prev[k])), 0);
  return gap(b) < gap(a) ? b : a;
}

export function mat4(q, t, s) {
  const r = qmat3(q);
  const m = new Float64Array(16);
  for (let i = 0; i < 3; i++) {
    for (let j = 0; j < 3; j++) m[i * 4 + j] = r[i * 3 + j] * s[j];
    m[i * 4 + 3] = t[i];
  }
  m[15] = 1;
  return m;
}

export function mul4(a, b) {
  const m = new Float64Array(16);
  for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) {
    let s = 0;
    for (let k = 0; k < 4; k++) s += a[i * 4 + k] * b[k * 4 + j];
    m[i * 4 + j] = s;
  }
  return m;
}

export function inv4(m) {
  const a = Array.from(m), inv = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  for (let c = 0; c < 4; c++) {
    let p = c;
    for (let r = c + 1; r < 4; r++) if (Math.abs(a[r * 4 + c]) > Math.abs(a[p * 4 + c])) p = r;
    if (Math.abs(a[p * 4 + c]) < 1e-12) throw new PoseError("pose.error.singular");
    for (let j = 0; j < 4; j++) {
      [a[c * 4 + j], a[p * 4 + j]] = [a[p * 4 + j], a[c * 4 + j]];
      [inv[c * 4 + j], inv[p * 4 + j]] = [inv[p * 4 + j], inv[c * 4 + j]];
    }
    const d = a[c * 4 + c];
    for (let j = 0; j < 4; j++) { a[c * 4 + j] /= d; inv[c * 4 + j] /= d; }
    for (let r = 0; r < 4; r++) {
      if (r === c) continue;
      const f = a[r * 4 + c];
      for (let j = 0; j < 4; j++) { a[r * 4 + j] -= f * a[c * 4 + j]; inv[r * 4 + j] -= f * inv[c * 4 + j]; }
    }
  }
  return Float64Array.from(inv);
}

export class Rig {
  constructor(gltf) {
    this.g = gltf;
    this.nodes = gltf.nodes;
    this.parent = gltf.parent;
    this.rest = this.nodes.map((n) => ({
      matrix: n.matrix ? colToRow(n.matrix) : null,
      q: n.rotation ? n.rotation.slice() : [0, 0, 0, 1],
      t: n.translation ? n.translation.slice() : [0, 0, 0],
      s: n.scale ? n.scale.slice() : [1, 1, 1],
    }));
    this.byName = new Map();
    this.nodes.forEach((n, i) => { if (n.name !== undefined) this.byName.set(n.name, this.byName.has(n.name) ? -1 : i); });
    this.meshes = gltf.skinnedMeshes();
    this.skins = new Map();
    for (const m of this.meshes) if (!this.skins.has(m.skin)) this.skins.set(m.skin, gltf.skin(m.skin));
    this.jointSet = new Set([...this.skins.values()].flatMap((s) => s.joints));
  }

  local(i, pose) {
    const r = this.rest[i];
    const p = pose && pose.get(i);
    if (r.matrix) {
      if (p) throw new PoseError("pose.error.matrix_node", { name: this.nodes[i].name });
      return r.matrix;
    }
    return mat4(p && p.q ? p.q : r.q, p && p.t ? p.t : r.t, r.s);
  }

  globals(pose) {
    const out = new Array(this.nodes.length).fill(null);
    const walk = (i) => {
      if (out[i]) return out[i];
      const l = this.local(i, pose);
      out[i] = this.parent[i] >= 0 ? mul4(walk(this.parent[i]), l) : l;
      return out[i];
    };
    for (let i = 0; i < this.nodes.length; i++) walk(i);
    return out;
  }

  skinned(pose, only = null) {
    const G = this.globals(pose);
    const res = [];
    for (const [index, m] of this.meshes.entries()) {
      if (only && !only.has(index)) continue;
      const sk = this.skins.get(m.skin);
      const meshInv = inv4(G[m.node]);
      const S = sk.joints.map((j, k) => mul4(meshInv, mul4(G[j], sk.ibm[k])));
      const n = m.positions.length / 3;
      const P = new Float32Array(n * 3), N = m.normals ? new Float32Array(n * 3) : null;
      const acc = new Float64Array(12);
      for (let v = 0; v < n; v++) {
        acc.fill(0);
        let tot = 0;
        for (const [J, W] of m.sets) {
          for (let c = 0; c < 4; c++) {
            const w = W[v * 4 + c];
            if (w <= 0) continue;
            const s = S[J[v * 4 + c]];
            for (let e = 0; e < 12; e++) acc[e] += w * s[e];
            tot += w;
          }
        }
        if (tot <= 0) throw new PoseError("pose.error.no_weight", { mesh: m.name, vertex: v });
        const x = m.positions[v * 3], y = m.positions[v * 3 + 1], z = m.positions[v * 3 + 2];
        for (let r = 0; r < 3; r++) P[v * 3 + r] = (acc[r * 4] * x + acc[r * 4 + 1] * y + acc[r * 4 + 2] * z + acc[r * 4 + 3]) / tot;
        if (N) {
          const a = m.normals[v * 3], b = m.normals[v * 3 + 1], c = m.normals[v * 3 + 2];
          const nx = acc[0] * a + acc[1] * b + acc[2] * c, ny = acc[4] * a + acc[5] * b + acc[6] * c, nz = acc[8] * a + acc[9] * b + acc[10] * c;
          const l = Math.hypot(nx, ny, nz) || 1;
          N[v * 3] = nx / l; N[v * 3 + 1] = ny / l; N[v * 3 + 2] = nz / l;
        }
      }
      res.push({ mesh: m, index, positions: P, normals: N });
    }
    return { globals: G, meshes: res };
  }

  poseFromDegrees(degrees, rootOffset) {
    const pose = new Map();
    for (const [name, d] of Object.entries(degrees)) {
      const i = this.byName.get(name);
      if (i === undefined || i < 0) throw new PoseError("pose.error.no_node", { name });
      if (d[0] || d[1] || d[2]) pose.set(i, { q: qnorm(qmul(this.rest[i].q, eulerQ(d))) });
    }
    if (rootOffset && rootOffset.name && rootOffset.t.some((x) => x)) {
      const i = this.byName.get(rootOffset.name);
      const r = this.rest[i];
      pose.set(i, { ...(pose.get(i) || {}), t: r.t.map((x, k) => x + rootOffset.t[k]) });
    }
    return pose;
  }

  toFile(degrees, rootOffset) {
    const bones = {};
    for (const [i, p] of this.poseFromDegrees(degrees, rootOffset)) {
      const e = {};
      e.q_local = (p.q || this.rest[i].q).map((x) => Math.round(x * 1e9) / 1e9);
      if (p.t) e.t_local = p.t.map((x) => Math.round(x * 1e9) / 1e9);
      bones[this.nodes[i].name] = e;
    }
    return { format: POSE_FORMAT, bones };
  }

  fromFile(file) {
    if (!file || file.format !== POSE_FORMAT || typeof file.bones !== "object") throw new PoseError("pose.error.not_pose_file", { format: POSE_FORMAT });
    const degrees = {};
    let rootOffset = null;
    for (const [name, b] of Object.entries(file.bones)) {
      const i = this.byName.get(name);
      if (i === undefined || i < 0) throw new PoseError("pose.error.no_node", { name });
      if (b.q_local) degrees[name] = qEuler(qmul(qconj(this.rest[i].q), qnorm(b.q_local)));
      if (b.t_local) rootOffset = { name, t: b.t_local.map((x, k) => x - this.rest[i].t[k]) };
    }
    return { degrees, rootOffset };
  }
}
