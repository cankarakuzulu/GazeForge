export class PoseError extends Error {
  constructor(key, vars = {}) {
    super(key);
    this.key = key;
    this.vars = vars;
  }
}

const COMPONENTS = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4, MAT4: 16 };
const TYPES = { 5120: Int8Array, 5121: Uint8Array, 5122: Int16Array, 5123: Uint16Array, 5125: Uint32Array, 5126: Float32Array };
const NORM = { 5120: 127, 5121: 255, 5122: 32767, 5123: 65535 };

export function parseGlb(buffer) {
  const view = new DataView(buffer);
  if (view.getUint32(0, true) !== 0x46546c67 || view.getUint32(4, true) !== 2) throw new PoseError("pose.error.not_glb");
  const jsonLen = view.getUint32(12, true);
  const doc = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, 20, jsonLen)));
  const binLen = view.getUint32(20 + jsonLen, true);
  const bin = new Uint8Array(buffer, 28 + jsonLen, binLen);
  if ((doc.buffers || []).length > 1 || (doc.buffers || []).some((b) => b.uri)) throw new PoseError("pose.error.external_buffer");
  return new Gltf(doc, bin);
}

export class Gltf {
  constructor(doc, bin) {
    this.doc = doc;
    this.bin = bin;
    this.nodes = doc.nodes || [];
    this.parent = new Array(this.nodes.length).fill(-1);
    this.nodes.forEach((n, i) => (n.children || []).forEach((c) => { this.parent[c] = i; }));
  }

  read(view, offset, count, width, componentType, normalized, out, at = null) {
    const Type = TYPES[componentType];
    const v = this.doc.bufferViews[view];
    const size = Type.BYTES_PER_ELEMENT;
    const stride = v.byteStride || width * size;
    const start = (v.byteOffset || 0) + (offset || 0);
    const dv = new DataView(this.bin.buffer, this.bin.byteOffset, this.bin.byteLength);
    const read = {
      5120: (o) => dv.getInt8(o), 5121: (o) => dv.getUint8(o), 5122: (o) => dv.getInt16(o, true),
      5123: (o) => dv.getUint16(o, true), 5125: (o) => dv.getUint32(o, true), 5126: (o) => dv.getFloat32(o, true),
    }[componentType];
    const scale = normalized ? NORM[componentType] : 0;
    for (let e = 0; e < count; e++) {
      const to = at ? at[e] : e;
      for (let c = 0; c < width; c++) {
        const x = read(start + e * stride + c * size);
        out[to * width + c] = scale ? Math.max(x / scale, -1) : x;
      }
    }
    return out;
  }

  accessor(index) {
    const a = this.doc.accessors[index];
    const width = COMPONENTS[a.type];
    const out = new Float32Array(a.count * width);
    if (a.bufferView !== undefined) this.read(a.bufferView, a.byteOffset, a.count, width, a.componentType, a.normalized, out);
    if (a.sparse) {
      const s = a.sparse;
      const at = this.read(s.indices.bufferView, s.indices.byteOffset, s.count, 1, s.indices.componentType, false, new Float32Array(s.count));
      this.read(s.values.bufferView, s.values.byteOffset, s.count, width, a.componentType, a.normalized, out, at);
    }
    return out;
  }

  indices(prim, count) {
    if (prim.indices === undefined) return Uint32Array.from({ length: count }, (_, i) => i);
    return Uint32Array.from(this.accessor(prim.indices));
  }

  skinnedMeshes() {
    const out = [];
    this.nodes.forEach((node, ni) => {
      if (node.mesh === undefined || node.skin === undefined) return;
      const mesh = this.doc.meshes[node.mesh];
      mesh.primitives.forEach((prim, pi) => {
        const at = prim.attributes;
        const positions = this.accessor(at.POSITION);
        const n = positions.length / 3;
        const sets = [];
        for (let s = 0; at[`JOINTS_${s}`] !== undefined && at[`WEIGHTS_${s}`] !== undefined; s++) {
          sets.push([this.accessor(at[`JOINTS_${s}`]), this.accessor(at[`WEIGHTS_${s}`])]);
        }
        const targets = prim.targets || [];
        let morphs = null;
        out.push({
          meshName: mesh.name, targetNames: targets.length ? ((mesh.extras && mesh.extras.targetNames) || targets.map((_, k) => `target_${k}`)) : [],
          defaults: targets.map((_, k) => (mesh.weights && mesh.weights[k]) || 0),
          morphs: () => (morphs = morphs || targets.map((t) => ({
            positions: t.POSITION !== undefined ? this.accessor(t.POSITION) : null, normals: t.NORMAL !== undefined ? this.accessor(t.NORMAL) : null }))),
          node: ni, name: `${node.name || mesh.name || "mesh"}${mesh.primitives.length > 1 ? `.${pi}` : ""}`, skin: node.skin,
          material: prim.material, positions, normals: at.NORMAL !== undefined ? this.accessor(at.NORMAL) : null,
          uvs: at.TEXCOORD_0 !== undefined ? this.accessor(at.TEXCOORD_0) : null, indices: this.indices(prim, n), sets,
        });
      });
    });
    return out;
  }

  skin(index) {
    const s = this.doc.skins[index];
    const ibm = this.accessor(s.inverseBindMatrices);
    return { joints: s.joints.slice(), ibm: s.joints.map((_, k) => colToRow(ibm.subarray(k * 16, k * 16 + 16))) };
  }
}

export function colToRow(c) {
  const m = new Float64Array(16);
  for (let r = 0; r < 4; r++) for (let k = 0; k < 4; k++) m[r * 4 + k] = c[k * 4 + r];
  return m;
}
