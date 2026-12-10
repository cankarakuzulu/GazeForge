use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Instant;

use gf_core::body::closest_point_triangle;
use gf_geom::hair_shadow::{self, Alpha, Cards, Grid, Params, Solid};
use gf_io::gltf::{Lod, Material, MaterialExtension};
use serde_json::{Value, json};

use super::Options;
use super::flap_chain::{self, Capsule, Constants};
use super::hair_shading::{ATTRIBUTES, EXTENSION};

pub const ITEM_FORMAT: &str = "gazeforge-item";
const IBM_TOLERANCE: f64 = 1e-4;
const DROPPED_TOLERANCE: f64 = 1e-5;
const CALIBRATION_TOLERANCE: f64 = 1e-4;
const SCALP_EXTENSION: &str = "GAZEFORGE_scalp";
const RECORDED_MARGIN_MM: f64 = 0.05;

pub(crate) type M4 = [[f64; 4]; 4];

pub(crate) fn identity() -> M4 {
    std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 } else { 0.0 }))
}

pub(crate) fn mul(a: &M4, b: &M4) -> M4 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}

pub(crate) fn invert(m: &M4) -> Result<M4, String> {
    let mut a = *m;
    let mut inv = identity();
    for c in 0..4 {
        let p = (c..4).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs())).unwrap();
        if a[p][c].abs() < 1e-12 {
            return Err("a matrix is singular".into());
        }
        a.swap(c, p);
        inv.swap(c, p);
        let d = a[c][c];
        for j in 0..4 {
            a[c][j] /= d;
            inv[c][j] /= d;
        }
        for r in 0..4 {
            if r != c {
                let f = a[r][c];
                for j in 0..4 {
                    a[r][j] -= f * a[c][j];
                    inv[r][j] -= f * inv[c][j];
                }
            }
        }
    }
    Ok(inv)
}

fn max_diff(a: &M4, b: &M4) -> f64 {
    (0..4).flat_map(|i| (0..4).map(move |j| (i, j))).map(|(i, j)| (a[i][j] - b[i][j]).abs()).fold(0.0, f64::max)
}

pub(crate) fn point(m: &M4, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
}

fn row_major(v: &Value) -> Result<M4, String> {
    let a = v.as_array().filter(|a| a.len() == 4 || a.len() == 16).ok_or("a matrix is not 4x4")?;
    if a.len() == 16 {
        let f: Vec<f64> = a.iter().map(|x| x.as_f64().ok_or("a matrix entry is not a number")).collect::<Result<_, _>>()?;
        return Ok(std::array::from_fn(|i| std::array::from_fn(|j| f[i * 4 + j])));
    }
    let mut m = [[0.0; 4]; 4];
    for (i, row) in a.iter().enumerate() {
        let r = row.as_array().filter(|r| r.len() == 4).ok_or("a matrix row is not 4 numbers")?;
        for (j, x) in r.iter().enumerate() {
            m[i][j] = x.as_f64().ok_or("a matrix entry is not a number")?;
        }
    }
    Ok(m)
}

pub(crate) struct Glb {
    pub(crate) doc: Value,
    pub(crate) bin: Vec<u8>,
}

impl Glb {
    pub(crate) fn read(path: &str) -> Result<(Glb, Vec<u8>), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let (doc, bin) = gf_io::gltf::chunks(&bytes).map_err(|e| format!("{path}: {e}"))?;
        if doc["buffers"].as_array().is_some_and(|b| b.len() > 1 || b.iter().any(|x| x.get("uri").is_some())) {
            return Err(format!("{path}: only a glb with its one embedded buffer is read"));
        }
        Ok((Glb { doc, bin: bin.to_vec() }, bytes))
    }

    pub(crate) fn accessor(&self, index: u64) -> Result<(usize, Vec<f64>), String> {
        let a = &self.doc["accessors"][index as usize];
        if a.get("sparse").is_some() {
            return Err(format!("accessor {index} is sparse; dress reads plain accessors only"));
        }
        let width = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            other => return Err(format!("accessor {index} has type {other:?}")),
        };
        let count = a["count"].as_u64().ok_or("an accessor has no count")? as usize;
        let ct = a["componentType"].as_u64().ok_or("an accessor has no component type")?;
        let size = match ct {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(format!("accessor {index}: component type {ct}")),
        };
        let normalized = a["normalized"].as_bool().unwrap_or(false);
        let view = &self.doc["bufferViews"][a["bufferView"].as_u64().ok_or_else(|| format!("accessor {index} has no buffer view"))? as usize];
        let stride = view["byteStride"].as_u64().map(|s| s as usize).unwrap_or(width * size);
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
        let mut out = Vec::with_capacity(count * width);
        for e in 0..count {
            for c in 0..width {
                let at = start + e * stride + c * size;
                let b = self.bin.get(at..at + size).ok_or_else(|| format!("accessor {index} runs past the binary chunk"))?;
                let x = match ct {
                    5120 => { let v = b[0] as i8 as f64; if normalized { (v / 127.0).max(-1.0) } else { v } }
                    5121 => { let v = b[0] as f64; if normalized { v / 255.0 } else { v } }
                    5122 => { let v = i16::from_le_bytes([b[0], b[1]]) as f64; if normalized { (v / 32767.0).max(-1.0) } else { v } }
                    5123 => { let v = u16::from_le_bytes([b[0], b[1]]) as f64; if normalized { v / 65535.0 } else { v } }
                    5125 => u32::from_le_bytes(b.try_into().unwrap()) as f64,
                    _ => f32::from_le_bytes(b.try_into().unwrap()) as f64,
                };
                out.push(x);
            }
        }
        Ok((width, out))
    }

    pub(crate) fn vecs<const N: usize>(&self, index: u64) -> Result<Vec<[f64; N]>, String> {
        let (w, v) = self.accessor(index)?;
        if w != N {
            return Err(format!("accessor {index} has {w} components, {N} expected"));
        }
        Ok(v.chunks_exact(N).map(|c| std::array::from_fn(|i| c[i])).collect())
    }

    fn indices(&self, primitive: &Value, vertices: usize) -> Result<Vec<u32>, String> {
        match primitive["indices"].as_u64() {
            Some(i) => {
                let (_, v) = self.accessor(i)?;
                let out: Vec<u32> = v.into_iter().map(|x| x as u32).collect();
                if !out.len().is_multiple_of(3) || out.iter().any(|&i| i as usize >= vertices) {
                    return Err("a primitive's indices are not triangles over its vertices".into());
                }
                Ok(out)
            }
            None => Ok((0..vertices as u32).collect()),
        }
    }

    pub(crate) fn parents(&self) -> Vec<Option<usize>> {
        let n = self.doc["nodes"].as_array().map_or(0, Vec::len);
        let mut parent = vec![None; n];
        for (i, node) in self.doc["nodes"].as_array().into_iter().flatten().enumerate() {
            for c in node["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                if let Some(p) = parent.get_mut(c as usize) {
                    *p = Some(i);
                }
            }
        }
        parent
    }

    fn skin_count(&self) -> usize {
        self.doc["skins"].as_array().map_or(0, Vec::len)
    }
}

struct Skel {
    names: Vec<String>,
    ibm: Vec<M4>,
    bind: Vec<M4>,
    parent: Vec<Option<usize>>,
    by_name: HashMap<String, usize>,
}

impl Skel {
    fn read(g: &Glb, skin: usize, what: &str) -> Result<Skel, String> {
        let s = &g.doc["skins"][skin];
        let joints: Vec<usize> = s["joints"].as_array().ok_or_else(|| format!("{what}: skin {skin} has no joints"))?.iter().filter_map(Value::as_u64).map(|j| j as usize).collect();
        let names: Vec<String> = joints.iter().map(|&j| g.doc["nodes"][j]["name"].as_str().map(String::from).ok_or_else(|| format!("{what}: joint node {j} has no name"))).collect::<Result<_, _>>()?;
        let mut by_name = HashMap::new();
        for (k, n) in names.iter().enumerate() {
            if by_name.insert(n.clone(), k).is_some() {
                return Err(format!("{what}: two joints are named {n}"));
            }
        }
        let ibm: Vec<M4> = match s["inverseBindMatrices"].as_u64() {
            Some(a) => {
                let (w, v) = g.accessor(a)?;
                if w != 16 || v.len() != 16 * joints.len() {
                    return Err(format!("{what}: the inverse bind matrices do not match the joints"));
                }
                v.chunks_exact(16).map(|c| std::array::from_fn(|i| std::array::from_fn(|j| c[j * 4 + i]))).collect()
            }
            None => return Err(format!("{what}: skin {skin} has no inverse bind matrices")),
        };
        let bind = ibm.iter().map(invert).collect::<Result<Vec<_>, _>>().map_err(|e| format!("{what}: {e}"))?;
        let node_parent = g.parents();
        let joint_of: HashMap<usize, usize> = joints.iter().enumerate().map(|(k, &n)| (n, k)).collect();
        let parent = joints.iter().map(|&n| {
            let mut p = node_parent[n];
            while let Some(x) = p {
                if let Some(&k) = joint_of.get(&x) {
                    return Some(k);
                }
                p = node_parent[x];
            }
            None
        }).collect();
        Ok(Skel { names, ibm, bind, parent, by_name })
    }
}

struct Fit {
    kept_of_source: Vec<usize>,
    delta: Vec<M4>,
    dropped: Vec<String>,
    character_only: Vec<String>,
}

fn frames_check(source: &Skel, frames: &Skel) -> Result<Value, String> {
    let mut worst = (0.0f64, String::new());
    for (k, name) in source.names.iter().enumerate() {
        let &j = frames.by_name.get(name).ok_or_else(|| format!("--frames has no joint {name}"))?;
        let d = (0..3).map(|i| (source.bind[k][i][3] - frames.bind[j][i][3]).abs()).fold(0.0, f64::max);
        if d > worst.0 {
            worst = (d, name.clone());
        }
    }
    if worst.0 > IBM_TOLERANCE {
        return Err(format!("--frames: joint {} stands {:.2e} m from the source's (limit {IBM_TOLERANCE:.0e}): not the same rest, or not the same mesh space", worst.1, worst.0));
    }
    Ok(json!({"joints": source.names.len(), "worst_position_m": worst.0, "joint": worst.1}))
}

fn fit(source: &Skel, target: &Skel, frames: Option<&Skel>) -> Result<Fit, String> {
    let rest = frames.unwrap_or(source);
    let mut delta = Vec::with_capacity(target.names.len());
    let mut character_only = Vec::new();
    for (t, name) in target.names.iter().enumerate() {
        let mut j = Some(t);
        let mut found = None;
        while let Some(x) = j {
            if let Some(&s) = rest.by_name.get(&target.names[x]) {
                found = Some((x, s));
                break;
            }
            j = target.parent[x];
        }
        let (x, s) = found.ok_or_else(|| format!("the character's joint {name} is not in the source skeleton, and no joint above it is"))?;
        if x != t {
            character_only.push(name.clone());
        }
        delta.push(mul(&target.bind[x], &rest.ibm[s]));
    }
    let mut kept_of_source = Vec::with_capacity(source.names.len());
    let mut dropped = Vec::new();
    for (k, name) in source.names.iter().enumerate() {
        let mut j = Some(k);
        let mut found = None;
        while let Some(x) = j {
            if let Some(&t) = target.by_name.get(&source.names[x]) {
                found = Some(t);
                break;
            }
            j = source.parent[x];
        }
        let t = found.ok_or_else(|| format!("the source joint {name} has no ancestor in the character's skeleton"))?;
        if !target.by_name.contains_key(name) {
            dropped.push(name.clone());
        }
        kept_of_source.push(t);
    }
    Ok(Fit { kept_of_source, delta, dropped, character_only })
}

fn posed_check(path: &str, source: &Skel, target: &Skel, f: &Fit) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    if v["skinning"]["preserve_volume"].as_bool() != Some(false) {
        return Err(format!("{path}: skinning.preserve_volume must be false (dual-quaternion skinning is not what dress reproduces)"));
    }
    let bones = v["bones"].as_object().ok_or_else(|| format!("{path}: no bones"))?;
    let mut d: BTreeMap<&str, M4> = BTreeMap::new();
    for (name, b) in bones {
        let p = row_major(&b["posed_global"]).map_err(|e| format!("{path}: {name}: {e}"))?;
        let r = row_major(&b["rest_global"]).map_err(|e| format!("{path}: {name}: {e}"))?;
        d.insert(name.as_str(), mul(&p, &invert(&r).map_err(|e| format!("{path}: {name}: {e}"))?));
    }
    let missing: Vec<&String> = source.names.iter().filter(|n| !d.contains_key(n.as_str())).collect();
    if !missing.is_empty() {
        return Err(format!("{path}: {} source joints are not in the file, first {}", missing.len(), missing[0]));
    }
    let mut worst = (0.0f64, String::new());
    for name in &f.dropped {
        let kept = &target.names[f.kept_of_source[source.by_name[name]]];
        let e = max_diff(&d[name.as_str()], &d[kept.as_str()]);
        if e > worst.0 {
            worst = (e, name.clone());
        }
    }
    if worst.0 > DROPPED_TOLERANCE {
        return Err(format!("{path}: the dropped joint {} moves {:.2e} away from its kept ancestor's delta (limit {DROPPED_TOLERANCE:.0e}): the build posed a bone the character does not keep, so folding its weights is wrong", worst.1, worst.0));
    }
    let g = row_major(&v["to_gltf"]).map_err(|e| format!("{path}: to_gltf: {e}"))?;
    let gi = invert(&g)?;
    let mut frames: Vec<M4> = Vec::new();
    let mut checked: Vec<&String> = Vec::new();
    for (t, name) in target.names.iter().enumerate() {
        if f.character_only.contains(name) {
            continue;
        }
        let dg = mul(&mul(&g, &d[name.as_str()]), &gi);
        frames.push(mul(&invert(&dg)?, &f.delta[t]));
        checked.push(name);
    }
    let spread = frames.iter().map(|a| max_diff(a, &frames[0])).fold(0.0, f64::max);
    let mut by_joint: Vec<(f64, &String)> = frames.iter().zip(&checked).map(|(a, &n)| (max_diff(a, &frames[0]), n)).collect();
    by_joint.sort_by(|a, b| b.0.total_cmp(&a.0));
    let worst_joints: Vec<Value> = by_joint.iter().take(12).map(|(e, n)| json!([n, e])).collect();
    let over = by_joint.iter().filter(|(e, _)| *e > CALIBRATION_TOLERANCE).count();
    if over > 0 {
        return Err(format!("{path}: for {over} kept joints the move from the inverse bind matrices is not the build's own bone move times one constant (worst {} {:.3}, limit {CALIBRATION_TOLERANCE:.0e}): the --frames file does not carry the frames of the armature that skinned the character (compare its bone rolls with rest_global)", by_joint[0].1, by_joint[0].0));
    }
    Ok(json!({"calibration_worst_joints": worst_joints, "calibration_joints_over_1e-4": over,"file": path, "dropped_joints": f.dropped.len(), "dropped_worst": {"joint": worst.1, "max_abs": worst.0, "limit": DROPPED_TOLERANCE},
              "preserve_volume": false,
              "calibration": {"what": "for every kept joint, the inverse of (to_gltf . their delta . inverse to_gltf) times our delta from the inverse bind matrices; one constant matrix (the placement of the source in the build) is required", "spread_max_abs": spread, "matrix": frames[0]}}))
}

struct Moved {
    positions: Vec<[f64; 3]>,
    normals: Option<Vec<[f64; 3]>>,
    uvs: Option<Vec<[f64; 2]>>,
    joints: Vec<[u16; 8]>,
    weights: Vec<[f32; 8]>,
    influences: usize,
    indices: Vec<u32>,
    material: Option<u64>,
}

fn move_primitive(g: &Glb, primitive: &Value, item_to_target: &[usize], delta: &[M4]) -> Result<Moved, String> {
    let at = &primitive["attributes"];
    if primitive["mode"].as_u64().unwrap_or(4) != 4 {
        return Err("only triangle primitives are dressed".into());
    }
    let positions = g.vecs::<3>(at["POSITION"].as_u64().ok_or("a primitive has no POSITION")?)?;
    let n = positions.len();
    let normals = at["NORMAL"].as_u64().map(|i| g.vecs::<3>(i)).transpose()?;
    let uvs = at["TEXCOORD_0"].as_u64().map(|i| g.vecs::<2>(i)).transpose()?;
    let mut sets = Vec::new();
    for s in 0.. {
        let (Some(j), Some(w)) = (at[format!("JOINTS_{s}")].as_u64(), at[format!("WEIGHTS_{s}")].as_u64()) else { break };
        sets.push((g.vecs::<4>(j)?, g.vecs::<4>(w)?));
    }
    if sets.is_empty() {
        return Err("a primitive of the item has no JOINTS_0/WEIGHTS_0".into());
    }
    let mut out = Moved { positions: Vec::with_capacity(n), normals: normals.as_ref().map(|_| Vec::with_capacity(n)), uvs, joints: Vec::with_capacity(n), weights: Vec::with_capacity(n),
                          influences: 4 * sets.len().min(2), indices: g.indices(primitive, n)?, material: primitive["material"].as_u64() };
    for v in 0..n {
        let mut folded: BTreeMap<usize, f64> = BTreeMap::new();
        for (js, ws) in &sets {
            for c in 0..4 {
                let w = ws[v][c];
                if w > 0.0 {
                    let j = js[v][c] as usize;
                    let &t = item_to_target.get(j).ok_or_else(|| format!("vertex {v} names joint {j}, past the item's skin"))?;
                    *folded.entry(t).or_default() += w;
                }
            }
        }
        let total: f64 = folded.values().sum();
        if total <= 1e-9 {
            return Err(format!("vertex {v} of the item has no weight"));
        }
        let mut m = [[0.0; 4]; 4];
        for (&t, &w) in &folded {
            for i in 0..4 {
                for k in 0..4 {
                    m[i][k] += w / total * delta[t][i][k];
                }
            }
        }
        out.positions.push(point(&m, positions[v]));
        if let (Some(src), Some(dst)) = (&normals, out.normals.as_mut()) {
            let a = [[m[0][0], m[0][1], m[0][2]], [m[1][0], m[1][1], m[1][2]], [m[2][0], m[2][1], m[2][2]]];
            let cof = [
                [a[1][1] * a[2][2] - a[1][2] * a[2][1], a[1][2] * a[2][0] - a[1][0] * a[2][2], a[1][0] * a[2][1] - a[1][1] * a[2][0]],
                [a[0][2] * a[2][1] - a[0][1] * a[2][2], a[0][0] * a[2][2] - a[0][2] * a[2][0], a[0][1] * a[2][0] - a[0][0] * a[2][1]],
                [a[0][1] * a[1][2] - a[0][2] * a[1][1], a[0][2] * a[1][0] - a[0][0] * a[1][2], a[0][0] * a[1][1] - a[0][1] * a[1][0]],
            ];
            let s = src[v];
            let r: [f64; 3] = std::array::from_fn(|i| cof[i][0] * s[0] + cof[i][1] * s[1] + cof[i][2] * s[2]);
            let l = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
            dst.push(if l > 0.0 { r.map(|x| x / l) } else { s });
        }
        let mut ranked: Vec<(usize, f64)> = folded.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.truncate(out.influences);
        let kept: f64 = ranked.iter().map(|x| x.1).sum();
        let mut j = [0u16; 8];
        let mut w = [0f32; 8];
        for (c, (t, x)) in ranked.iter().enumerate() {
            j[c] = *t as u16;
            w[c] = (x / kept) as f32;
        }
        out.joints.push(j);
        out.weights.push(w);
    }
    Ok(out)
}

struct Appender<'a> {
    doc: &'a mut Value,
    bin: &'a mut Vec<u8>,
}

impl Appender<'_> {
    fn view(&mut self, bytes: &[u8], target: Option<u64>) -> u64 {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut v = json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.bin.extend_from_slice(bytes);
        push(&mut self.doc["bufferViews"], v)
    }

    fn floats(&mut self, data: &[f32], width: usize, bounds: bool) -> u64 {
        let ty = ["", "SCALAR", "VEC2", "VEC3", "VEC4"][width];
        let bytes: Vec<u8> = data.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34962));
        let mut a = json!({"bufferView": view, "componentType": 5126, "count": data.len() / width, "type": ty});
        if bounds {
            let lo: Vec<f32> = (0..width).map(|c| data.iter().skip(c).step_by(width).copied().fold(f32::INFINITY, f32::min)).collect();
            let hi: Vec<f32> = (0..width).map(|c| data.iter().skip(c).step_by(width).copied().fold(f32::NEG_INFINITY, f32::max)).collect();
            a["min"] = json!(lo);
            a["max"] = json!(hi);
        }
        push(&mut self.doc["accessors"], a)
    }

    fn mat4s(&mut self, data: &[f32]) -> u64 {
        let bytes: Vec<u8> = data.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes, None);
        push(&mut self.doc["accessors"], json!({"bufferView": view, "componentType": 5126, "count": data.len() / 16, "type": "MAT4"}))
    }

    fn joints(&mut self, data: &[[u16; 4]], wide: bool) -> u64 {
        let bytes: Vec<u8> = if wide { data.iter().flatten().flat_map(|x| x.to_le_bytes()).collect() } else { data.iter().flatten().map(|&x| x as u8).collect() };
        let view = self.view(&bytes, Some(34962));
        push(&mut self.doc["accessors"], json!({"bufferView": view, "componentType": if wide { 5123 } else { 5121 }, "count": data.len(), "type": "VEC4"}))
    }

    fn indices(&mut self, data: &[u32]) -> u64 {
        let bytes: Vec<u8> = data.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34963));
        push(&mut self.doc["accessors"], json!({"bufferView": view, "componentType": 5125, "count": data.len(), "type": "SCALAR"}))
    }
}

fn push(list: &mut Value, v: Value) -> u64 {
    if !list.is_array() {
        *list = json!([]);
    }
    let a = list.as_array_mut().unwrap();
    a.push(v);
    (a.len() - 1) as u64
}

fn copy_material(from: &Glb, material: u64, out: &mut Appender) -> Result<u64, String> {
    let mut m = from.doc["materials"][material as usize].clone();
    let mut textures: BTreeMap<u64, u64> = BTreeMap::new();
    let mut err = None;
    remap_textures(&mut m, false, &mut |t| match copy_texture(from, t, out) {
        Ok(n) => *textures.entry(t).or_insert(n),
        Err(e) => {
            err = Some(e);
            t
        }
    });
    if let Some(e) = err {
        return Err(e);
    }
    for name in m["extensions"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
        let used = out.doc["extensionsUsed"].as_array().cloned().unwrap_or_default();
        if !used.iter().any(|u| u == &json!(name)) {
            push(&mut out.doc["extensionsUsed"], json!(name));
        }
    }
    Ok(push(&mut out.doc["materials"], m))
}

fn remap_textures(v: &mut Value, in_texture: bool, f: &mut impl FnMut(u64) -> u64) {
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if in_texture && k == "index" {
                    if let Some(t) = x.as_u64() {
                        *x = json!(f(t));
                    }
                } else {
                    let lower = k.to_ascii_lowercase();
                    remap_textures(x, lower.ends_with("texture") || lower.ends_with("textures"), f);
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                remap_textures(x, in_texture, f);
            }
        }
        _ => {}
    }
}

fn copy_texture(from: &Glb, texture: u64, out: &mut Appender) -> Result<u64, String> {
    let t = &from.doc["textures"][texture as usize];
    let mut nt = json!({});
    if let Some(s) = t["sampler"].as_u64() {
        nt["sampler"] = json!(push(&mut out.doc["samplers"], from.doc["samplers"][s as usize].clone()));
    }
    let img = t["source"].as_u64().ok_or("an item texture has no source image")?;
    let image = &from.doc["images"][img as usize];
    let view = image["bufferView"].as_u64().ok_or("an item image is not embedded in the glb")?;
    let bv = &from.doc["bufferViews"][view as usize];
    let start = bv["byteOffset"].as_u64().unwrap_or(0) as usize;
    let len = bv["byteLength"].as_u64().unwrap_or(0) as usize;
    let bytes = from.bin.get(start..start + len).ok_or("an item image runs past the binary chunk")?.to_vec();
    let nv = out.view(&bytes, None);
    let mut ni = json!({"bufferView": nv, "mimeType": image["mimeType"].as_str().unwrap_or("image/png")});
    if let Some(name) = image["name"].as_str() {
        ni["name"] = json!(name);
    }
    nt["source"] = json!(push(&mut out.doc["images"], ni));
    Ok(push(&mut out.doc["textures"], nt))
}

struct Item {
    dir: String,
    spec: Value,
    glb: Glb,
    glb_bytes: Vec<u8>,
}

fn read_item(dir: &str) -> Result<Item, String> {
    let spec_path = Path::new(dir).join("item.json");
    let text = std::fs::read_to_string(&spec_path).map_err(|e| format!("{}: {e}", spec_path.display()))?;
    let spec: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", spec_path.display()))?;
    if spec["format"] != ITEM_FORMAT || spec["version"] != 1 {
        return Err(format!("{}: format must be \"{ITEM_FORMAT}\" version 1", spec_path.display()));
    }
    let glb_path = Path::new(dir).join(spec["glb"].as_str().unwrap_or("item.glb"));
    let (glb, glb_bytes) = Glb::read(&glb_path.display().to_string())?;
    Ok(Item { dir: dir.to_string(), spec, glb, glb_bytes })
}

fn skinned_primitives(g: &Glb, skin: usize) -> Vec<(usize, String, usize, Value)> {
    let mut out = Vec::new();
    for (i, node) in g.doc["nodes"].as_array().into_iter().flatten().enumerate() {
        if node["skin"].as_u64() == Some(skin as u64)
            && let Some(m) = node["mesh"].as_u64()
        {
            for (p, prim) in g.doc["meshes"][m as usize]["primitives"].as_array().into_iter().flatten().enumerate() {
                out.push((i, node["name"].as_str().unwrap_or("").to_string(), p, prim.clone()));
            }
        }
    }
    out
}

fn item_joint_map(item: &Glb, skin: usize, source: &Skel, extra: &[String]) -> Result<(Vec<usize>, Vec<M4>), String> {
    let s = Skel::read(item, skin, "item")?;
    let mut map = Vec::with_capacity(s.names.len());
    let mut extra_ibm = vec![identity(); extra.len()];
    let mut found = vec![false; extra.len()];
    let mut worst = 0.0f64;
    for (k, name) in s.names.iter().enumerate() {
        if let Some(e) = extra.iter().position(|x| x == name) {
            if source.by_name.contains_key(name) {
                return Err(format!("the item's chain bone {name} is also a source joint: chain bones need names of their own"));
            }
            extra_ibm[e] = s.ibm[k];
            found[e] = true;
            map.push(source.names.len() + e);
            continue;
        }
        let &j = source.by_name.get(name).ok_or_else(|| format!("the item's joint {name} is not in the source skeleton"))?;
        worst = worst.max(max_diff(&s.ibm[k], &source.ibm[j]));
        map.push(j);
    }
    if let Some(e) = found.iter().position(|x| !x) {
        return Err(format!("item.json names the chain bone {}, but the item's skin has no such joint", extra[e]));
    }
    if worst > IBM_TOLERANCE {
        return Err(format!("the item's inverse bind matrices differ from the source's by {worst:.2e} (limit {IBM_TOLERANCE:.0e}): the item was not made on the source's rest pose"));
    }
    Ok((map, extra_ibm))
}

fn character_skin(g: &Glb, opts: &Options) -> Result<usize, String> {
    match opts.get("skin") {
        Some(s) => s.parse().map_err(|_| format!("--skin {s} is not a number")),
        None if g.skin_count() == 1 => Ok(0),
        None => Err(format!("the character has {} skins; name one with --skin", g.skin_count())),
    }
}

fn occluders(g: &Glb, skin: usize) -> Result<Occluders, String> {
    let mut ps = Vec::new();
    let mut is = Vec::new();
    let mut names = Vec::new();
    for (_, name, p, prim) in skinned_primitives(g, skin) {
        let pos = g.vecs::<3>(prim["attributes"]["POSITION"].as_u64().ok_or("a character primitive has no POSITION")?)?;
        is.push(g.indices(&prim, pos.len())?);
        ps.push(pos.iter().map(|q| q.map(|x| x as f32)).collect());
        names.push(format!("{name}#{p}"));
    }
    Ok(Occluders { positions: ps, indices: is, names })
}

struct Occluders {
    positions: Vec<Vec<[f32; 3]>>,
    indices: Vec<Vec<u32>>,
    names: Vec<String>,
}

type Cover = (usize, usize, Vec<u8>);
type Attributes = Vec<(String, Vec<f32>)>;

fn hair_attributes(moved: &Moved, cover: &Cover, channel: usize, occ: &Occluders) -> Result<(Attributes, Value), String> {
    let positions: Vec<[f32; 3]> = moved.positions.iter().map(|p| p.map(|x| x as f32)).collect();
    let uvs: Vec<[f32; 2]> = moved.uvs.as_ref().ok_or("a hair item needs TEXCOORD_0")?.iter().map(|u| u.map(|x| x as f32)).collect();
    let normals: Vec<[f32; 3]> = moved.normals.as_ref().ok_or("a hair item needs NORMAL")?.iter().map(|n| n.map(|x| x as f32)).collect();
    let p = Params::default();
    let cards = [Cards { positions: &positions, uvs: &uvs, indices: &moved.indices, alpha: Alpha { width: cover.0, height: cover.1, rgba: &cover.2, channel } }];
    let solids: Vec<Solid> = occ.positions.iter().zip(&occ.indices).map(|(p, i)| Solid { positions: p, indices: i }).collect();
    let grid = Grid::new(&cards, &solids, &p)?;
    let field = hair_shadow::Field::bake(&grid, &p);
    let (sh, own_walk) = field.sample(&grid, &positions, &p);
    let strand = hair_shadow::strand_directions(&positions, &normals, &uvs, &moved.indices);
    let scalp: Vec<[f32; 3]> = occ.names.iter().zip(&occ.positions).filter(|(name, _)| name.starts_with("Head#")).flat_map(|(_, p)| p.iter().copied()).collect();
    let roots = hair_shadow::root_distances(&positions, &uvs, &moved.indices, &scalp);
    let n = positions.len();
    let mut v = [Vec::with_capacity(n * 4), Vec::with_capacity(n * 4), Vec::with_capacity(n * 4), Vec::with_capacity(n * 4)];
    for k in 0..n {
        let (c, nr, s) = (sh[k], normals[k], strand[k]);
        v[0].extend_from_slice(&[c[0], c[1], c[2], c[3]]);
        v[1].extend_from_slice(&[c[4], c[5], c[6], c[7]]);
        v[2].extend_from_slice(&[c[8], nr[0], nr[1], nr[2]]);
        v[3].extend_from_slice(&[s[0], s[1], s[2], if s == [0.0; 3] { 0.0 } else { 1.0 + roots.metres[k] }]);
    }
    let mut tips = roots.metres.clone();
    tips.sort_by(f32::total_cmp);
    let tq = |f: f64| tips.get(((tips.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
    let mut mean: Vec<f64> = sh.iter().map(|c| c[0] as f64 * 0.282095).collect();
    mean.sort_by(f64::total_cmp);
    let q = |f: f64| mean.get(((mean.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
    let report = json!({"occluders": occ.names, "grid": {"dims": grid.dims, "voxel_m": grid.voxel_m, "samples": grid.samples, "baked_cells": field.baked_cells()},
                        "own_walk_vertices": own_walk, "no_strand_direction": strand.iter().filter(|s| **s == [0.0; 3]).count(),
                        "mean_transmittance_p10_p50_p90": [q(0.1), q(0.5), q(0.9)],
                        "root_distance": {"cards": roots.cards, "root_by_scalp": roots.root_by_scalp, "root_by_v": roots.root_by_v, "flat_cards": roots.flat,
                                          "scalp_vertices": scalp.len(), "m_p50_p90_max": [tq(0.5), tq(0.9), tq(1.0)]}});
    Ok((ATTRIBUTES.iter().zip(v).map(|(a, x)| (a.to_string(), x)).collect(), report))
}

fn hair_material(spec: &Value, cover: &(usize, usize, Vec<u8>), channel: usize) -> Result<Glb, String> {
    let colour: Vec<f32> = match spec["hair"]["colour"].as_array() {
        Some(a) => a.iter().map(|x| x.as_f64().map(|f| f as f32).ok_or("hair.colour must be numbers")).collect::<Result<_, _>>()?,
        None => vec![0.30, 0.18, 0.10],
    };
    if colour.len() != 3 || colour.iter().any(|c| !(0.0..=1.0).contains(c)) {
        return Err("hair.colour must be three numbers in [0, 1] (linear red, green, blue)".into());
    }
    let cutoff = spec["hair"]["cutoff"].as_f64().unwrap_or(0.3) as f32;
    if !(0.0..1.0).contains(&cutoff) {
        return Err(format!("hair.cutoff {cutoff} is not in [0, 1)"));
    }
    let mut cover_rgba = Vec::with_capacity(cover.0 * cover.1 * 4);
    for px in cover.2.chunks_exact(4) {
        cover_rgba.extend_from_slice(&[255, 255, 255, px[channel]]);
    }
    let material = Material { name: spec["name"].as_str().unwrap_or("Hair").to_string() + "_cards", base_color: [colour[0], colour[1], colour[2], 1.0],
                              base_texture: Some(gf_io::png::rgba(cover.0, cover.1, &cover_rgba)?), roughness: 0.6, double_sided: true, alpha_cutoff: Some(cutoff),
                              extension: Some(MaterialExtension { name: EXTENSION, value: super::hair_shading::extension_value(), textures: vec![] }), repeat: true, ..Default::default() };
    let lod = Lod { name: "m".into(), positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], normals: vec![[0.0, 0.0, 1.0]; 3], uvs: vec![[0.0; 2]; 3], indices: vec![0, 1, 2],
                    morphs: vec![], skin: None, material: Some(0), custom: vec![] };
    let (bytes, _) = gf_io::gltf::glb_with_root(&[], &[lod], &[], gf_io::gltf::Sparse::Never, json!({}), "gazeforge dress", None, &[], &[material], None)?;
    let (doc, bin) = gf_io::gltf::chunks(&bytes)?;
    Ok(Glb { doc, bin: bin.to_vec() })
}

struct HairCards {
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    cover: usize,
}

#[allow(clippy::too_many_arguments)]
fn scalp(doc: &mut Value, bin: &mut Vec<u8>, skin: usize, node_name: &str, material_name: &str, hair: &[HairCards], covers: &[(Cover, usize)], hair_colour: [f64; 3]) -> Result<Value, String> {
    let p = Params::default();
    let cards: Vec<Cards> = hair.iter().map(|h| {
        let ((w, ht, rgba), channel) = &covers[h.cover];
        Cards { positions: &h.positions, uvs: &h.uvs, indices: &h.indices, alpha: Alpha { width: *w, height: *ht, rgba, channel: *channel } }
    }).collect();
    let grid = Grid::new(&cards, &[], &p)?;
    let tau_at = |q: [f64; 3]| -> f64 {
        let mut idx = [0usize; 3];
        for a in 0..3 {
            let f = ((q[a] - grid.lo[a]) / grid.voxel_m).floor();
            if f < 0.0 || f >= grid.dims[a] as f64 {
                return 0.0;
            }
            idx[a] = f as usize;
        }
        grid.sigma[(idx[2] * grid.dims[1] + idx[1]) * grid.dims[0] + idx[0]] as f64
    };
    let g = Glb { doc: doc.clone(), bin: bin.clone() };
    let nodes: Vec<usize> = g.doc["nodes"].as_array().into_iter().flatten().enumerate()
        .filter(|(_, n)| n["name"] == json!(node_name) && n["skin"].as_u64() == Some(skin as u64) && n["mesh"].is_u64()).map(|(i, _)| i).collect();
    if nodes.len() != 1 {
        return Err(format!("--scalp {node_name}: {} skinned nodes have that name; one is expected", nodes.len()));
    }
    let mesh = g.doc["nodes"][nodes[0]]["mesh"].as_u64().unwrap() as usize;
    let skin_colour = |m: Option<u64>| -> [f64; 3] {
        let f = m.and_then(|m| g.doc["materials"][m as usize]["pbrMetallicRoughness"]["baseColorFactor"].as_array().cloned());
        let f = f.unwrap_or_default();
        std::array::from_fn(|i| f.get(i).and_then(Value::as_f64).unwrap_or(1.0))
    };
    let step = grid.voxel_m * 0.5;
    let mut rows = Vec::new();
    let mut new_materials: BTreeMap<u64, u64> = BTreeMap::new();
    let prims = g.doc["meshes"][mesh]["primitives"].as_array().cloned().unwrap_or_default();
    for (pi, prim) in prims.iter().enumerate() {
        let at = &prim["attributes"];
        if at.get("COLOR_0").is_some() {
            return Err(format!("--scalp {node_name}: primitive {pi} already has COLOR_0"));
        }
        let pos_acc = at["POSITION"].as_u64().ok_or("a scalp primitive has no POSITION")?;
        let nrm_acc = at["NORMAL"].as_u64().ok_or_else(|| format!("--scalp {node_name}: primitive {pi} has no NORMAL"))?;
        let pos = g.vecs::<3>(pos_acc)?;
        let nrm = g.vecs::<3>(nrm_acc)?;
        let idx = g.indices(prim, pos.len())?;
        let mut w: Vec<f64> = pos.iter().zip(&nrm).map(|(q, n)| {
            let mut tau = 0.0;
            let mut t = 0.001;
            while t <= 0.03 {
                tau += tau_at([q[0] + n[0] * t, q[1] + n[1] * t, q[2] + n[2] * t]) * step;
                t += step;
            }
            1.0 - (-tau).exp()
        }).collect();
        let mut nbrs: Vec<Vec<u32>> = vec![Vec::new(); pos.len()];
        for t in idx.chunks_exact(3) {
            for k in 0..3 {
                nbrs[t[k] as usize].push(t[(k + 1) % 3]);
                nbrs[t[k] as usize].push(t[(k + 2) % 3]);
            }
        }
        for _ in 0..2 {
            w = (0..pos.len()).map(|v| {
                if nbrs[v].is_empty() {
                    w[v]
                } else {
                    0.5 * w[v] + 0.5 * nbrs[v].iter().map(|&u| w[u as usize]).sum::<f64>() / nbrs[v].len() as f64
                }
            }).collect();
        }
        let skin_rgb = skin_colour(prim["material"].as_u64());
        let target: [f64; 3] = std::array::from_fn(|i| if skin_rgb[i] > 0.0 { (hair_colour[i] / skin_rgb[i]).clamp(0.0, 1.0) } else { 1.0 });
        let colours: Vec<f32> = w.iter().flat_map(|&x| {
            let x = x.clamp(0.0, 1.0);
            [0, 1, 2].map(|i| (1.0 + (target[i] - 1.0) * x) as f32).into_iter().chain([1.0f32])
        }).collect();
        let before = (doc["accessors"][pos_acc as usize].clone(), doc["accessors"][nrm_acc as usize].clone());
        let mut app = Appender { doc, bin };
        let c = app.floats(&colours, 4, false);
        let old_material = prim["material"].as_u64();
        let material = match old_material {
            Some(m) => match new_materials.get(&m) {
                Some(&x) => Some(x),
                None => {
                    let mut mat = app.doc["materials"][m as usize].clone();
                    mat["name"] = json!(material_name);
                    mat["extensions"][SCALP_EXTENSION] = json!({"version": 1, "vertex_colour": "multiplies the base colour (COLOR_0, linear)"});
                    let used = app.doc["extensionsUsed"].as_array().cloned().unwrap_or_default();
                    if !used.contains(&json!(SCALP_EXTENSION)) {
                        push(&mut app.doc["extensionsUsed"], json!(SCALP_EXTENSION));
                    }
                    let x = push(&mut app.doc["materials"], mat);
                    new_materials.insert(m, x);
                    Some(x)
                }
            },
            None => None,
        };
        let target_prim = &mut doc["meshes"][mesh]["primitives"][pi];
        target_prim["attributes"]["COLOR_0"] = json!(c);
        if let Some(m) = material {
            target_prim["material"] = json!(m);
        }
        let after = (doc["accessors"][pos_acc as usize].clone(), doc["accessors"][nrm_acc as usize].clone());
        let unchanged = before == after && doc["meshes"][mesh]["primitives"][pi]["attributes"]["POSITION"] == json!(pos_acc) && doc["meshes"][mesh]["primitives"][pi]["attributes"]["NORMAL"] == json!(nrm_acc);
        if !unchanged {
            return Err(format!("--scalp {node_name}: primitive {pi}'s POSITION or NORMAL changed; nothing is written"));
        }
        let mut sorted = w.clone();
        sorted.sort_by(f64::total_cmp);
        let q = |f: f64| sorted.get(((sorted.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
        rows.push(json!({"primitive": pi, "vertices": pos.len(), "covered_over_half": w.iter().filter(|&&x| x > 0.5).count(),
                         "coverage_p50_p90_max": [q(0.5), q(0.9), q(1.0)], "skin_colour": skin_rgb, "multiplier_at_full_cover": target,
                         "material": material_name, "position_and_normal_accessors_unchanged": true}));
    }
    Ok(json!({"node": node_name, "hair_colour": hair_colour, "primitives": rows,
              "method": "per vertex, the hair's optical depth (cards only, alpha-weighted) summed along the normal from 1 to 30 mm; coverage 1 - exp(-depth), two neighbour-mean passes; COLOR_0 = lerp(1, hair / skin per channel, coverage), clamped to [0, 1], linear (glTF); the primitive gets its own copy of its material"}))
}

fn repaint(doc: &mut Value, skin: usize, spec: &str) -> Result<Value, String> {
    let (from, to) = spec.split_once('=').ok_or_else(|| format!("--repaint {spec}: FROM[,FROM]=TO expected"))?;
    let from: Vec<&str> = from.split(',').filter(|x| !x.is_empty()).collect();
    fn named(doc: &Value, name: &str) -> Vec<usize> {
        doc["materials"].as_array().into_iter().flatten().enumerate().filter(|(_, m)| m["name"] == json!(name)).map(|(i, _)| i).collect()
    }
    let target = match named(doc, to)[..] {
        [one] => one,
        ref many => return Err(format!("--repaint: {} materials are named {to}; one is expected", many.len())),
    };
    let mut rows = Vec::new();
    for name in &from {
        let ids = named(doc, name);
        if ids.is_empty() {
            return Err(format!("--repaint: no material is named {name}"));
        }
        let meshes: Vec<usize> = doc["nodes"].as_array().into_iter().flatten()
            .filter(|n| n["skin"].as_u64() == Some(skin as u64)).filter_map(|n| n["mesh"].as_u64().map(|m| m as usize)).collect();
        let mut count = 0usize;
        for m in meshes {
            for prim in doc["meshes"][m]["primitives"].as_array_mut().into_iter().flatten() {
                if prim["material"].as_u64().is_some_and(|x| ids.contains(&(x as usize))) {
                    prim["material"] = json!(target);
                    count += 1;
                }
            }
        }
        if count == 0 {
            return Err(format!("--repaint: no primitive of the character's skin uses {name}"));
        }
        rows.push(json!({"from": name, "to": to, "primitives": count}));
    }
    Ok(json!(rows))
}

fn frames_from_posed(path: &str, src: &Skel) -> Result<(Skel, Value), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let g = row_major(&v["to_gltf"]).map_err(|e| format!("{path}: to_gltf: {e}"))?;
    let rest = |name: &str| -> Result<M4, String> {
        let r = row_major(&v["bones"][name]["rest_global"]).map_err(|e| format!("{path}: {name}: rest_global: {e}"))?;
        Ok(mul(&g, &r))
    };
    let roots: Vec<usize> = (0..src.names.len()).filter(|&k| src.parent[k].is_none()).collect();
    if roots.len() != 1 {
        return Err(format!("the source skin has {} root joints; deriving frames needs one", roots.len()));
    }
    let root = roots[0];
    let r0 = mul(&rest(&src.names[root])?, &src.ibm[root]);
    let r0i = invert(&r0)?;
    let mut bind = Vec::with_capacity(src.names.len());
    let mut ibm = Vec::with_capacity(src.names.len());
    for name in &src.names {
        let b = mul(&r0i, &rest(name)?);
        ibm.push(invert(&b)?);
        bind.push(b);
    }
    let s = Skel { names: src.names.clone(), ibm, bind, parent: src.parent.clone(), by_name: src.by_name.clone() };
    let check = frames_check(src, &s)?;
    Ok((s, json!({"from": path, "derived": "B = inverse(R0) . to_gltf . rest_global per source joint; R0 = to_gltf . rest_global(root) . inverse bind(root) of the source", "r0": r0, "root": src.names[root], "hash": hash(text.as_bytes()), "check": check})))
}

fn read_frames(opts: &Options, src: &Skel) -> Result<(Option<Skel>, Value), String> {
    let Some(path) = opts.get("frames") else {
        if let Some(posed) = opts.get("posed") {
            let (s, row) = frames_from_posed(posed, src)?;
            return Ok((Some(s), row));
        }
        return Ok((None, json!({"from": "the source's own inverse bind matrices"})));
    };
    let (g, bytes) = Glb::read(path)?;
    if g.skin_count() != 1 {
        return Err(format!("--frames {path}: one skin is expected"));
    }
    let s = Skel::read(&g, 0, "frames")?;
    let check = frames_check(src, &s)?;
    Ok((Some(s), json!({"from": path, "hash": hash(&bytes), "check": check})))
}

fn hash(bytes: &[u8]) -> String {
    gf_core::hash::reference(&gf_core::hash::sha256_hex(bytes))
}

fn read_capsule(g: &Glb, skin: usize, target: &Skel, spec: &Value, layers: &[(String, Vec<[f64; 3]>)], roots: &[[f64; 3]]) -> Result<(Capsule, Value), String> {
    let name = spec["name"].as_str().ok_or("a collider has no name")?.to_string();
    let joint = |k: &str| -> Result<usize, String> {
        let n = spec[k].as_str().ok_or_else(|| format!("collider {name} has no {k}"))?;
        target.by_name.get(n).copied().ok_or_else(|| format!("collider {name}: the character has no joint {n}"))
    };
    let (ja, jb) = (joint("from")?, joint("to")?);
    let a: [f64; 3] = std::array::from_fn(|i| target.bind[ja][i][3]);
    let b: [f64; 3] = std::array::from_fn(|i| target.bind[jb][i][3]);
    let ab: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let ab2: f64 = ab.iter().map(|x| x * x).sum();
    const BINS: usize = 6;
    let standing = ab[1].abs() / ab2.sqrt() > 0.7;
    let side: [f64; 3] = if standing {
        if roots.is_empty() {
            return Err(format!("collider {name}: its segment stands (more than 45 degrees from level), and no chain root says which side the chains hang on"));
        }
        let c: [f64; 3] = std::array::from_fn(|i| roots.iter().map(|r| r[i]).sum::<f64>() / roots.len() as f64 - a[i]);
        let t = (0..3).map(|i| c[i] * ab[i]).sum::<f64>() / ab2;
        let e: [f64; 3] = std::array::from_fn(|i| c[i] - ab[i] * t);
        let l = e.iter().map(|x| x * x).sum::<f64>().sqrt();
        if l < 1e-6 {
            return Err(format!("collider {name}: the chain roots lie on its axis, so they give no side"));
        }
        e.map(|x| x / l)
    } else {
        [0.0, 1.0, 0.0]
    };
    let bins_of = |points: &mut dyn Iterator<Item = [f64; 3]>| {
        let mut best = [f64::INFINITY; BINS];
        for p in points {
            let t = (0..3).map(|i| (p[i] - a[i]) * ab[i]).sum::<f64>() / ab2;
            if !(0.2..0.8).contains(&t) {
                continue;
            }
            let e: [f64; 3] = std::array::from_fn(|i| p[i] - a[i] - ab[i] * t);
            let l = e.iter().map(|x| x * x).sum::<f64>().sqrt();
            if l > 1e-9 && l < 0.2 && (0..3).map(|i| e[i] * side[i]).sum::<f64>() / l > 0.7 {
                let bin = (((t - 0.2) / 0.6) * BINS as f64) as usize;
                best[bin.min(BINS - 1)] = best[bin.min(BINS - 1)].min(l);
            }
        }
        best
    };
    let mut body_points = Vec::new();
    for (_, _, _, prim) in skinned_primitives(g, skin) {
        let Some(pa) = prim["attributes"]["POSITION"].as_u64() else { continue };
        body_points.extend(g.vecs::<3>(pa)?);
    }
    let body = bins_of(&mut body_points.into_iter());
    if body.iter().any(|x| !x.is_finite()) {
        return Err(format!("collider {name}: no body surface on the measured side {side:?} of the segment in some of its bins: {body:?}"));
    }
    let mut best = body;
    let mut layer_rows = Vec::new();
    for (layer, points) in layers {
        let bins = bins_of(&mut points.iter().copied());
        if bins.iter().any(|x| x.is_finite()) {
            for k in 0..BINS {
                if bins[k].is_finite() {
                    best[k] = best[k].max(bins[k]);
                }
            }
            layer_rows.push(json!({"item": layer, "bins_m": bins.map(|x| if x.is_finite() { json!(x) } else { Value::Null })}));
        }
    }
    let mut sorted = best;
    sorted.sort_by(f64::total_cmp);
    let radius = (sorted[BINS / 2 - 1] + sorted[BINS / 2]) / 2.0;
    let row = json!({"name": name, "from": spec["from"], "to": spec["to"], "a": a, "b": b, "radius": radius, "length": ab2.sqrt(),
                     "radius_from": "the median over 6 bins (20-80 % along the segment) of the outermost layer above the segment (within 45 degrees of +Y): in each bin the larger of the body's nearest surface and each chainless garment's nearest surface",
                     "side": {"direction": side, "rule": if standing { "the segment stands (more than 45 degrees from level): the side of the chain roots nearest it, square to the segment" } else { "the segment lies (45 degrees from level or less): +Y, as radius_from says" }},
                     "bins_m": best, "body_bins_m": body, "layers": layer_rows});
    Ok((Capsule { name, a, b, radius }, row))
}

struct NewJoint {
    name: String,
    parent: Result<usize, usize>,
    bind: M4,
    extras: Value,
}

type Fold = (std::ops::Range<usize>, [f64; 3], [f64; 3], f64);

fn rotate(rv: [f64; 3], x: [f64; 3]) -> [f64; 3] {
    let theta = rv.iter().map(|a| a * a).sum::<f64>().sqrt();
    if theta < 1e-12 {
        return x;
    }
    let k = rv.map(|a| a / theta);
    let (s, c) = theta.sin_cos();
    let kx = [k[1] * x[2] - k[2] * x[1], k[2] * x[0] - k[0] * x[2], k[0] * x[1] - k[1] * x[0]];
    let kd: f64 = (0..3).map(|i| k[i] * x[i]).sum();
    std::array::from_fn(|i| x[i] * c + kx[i] * s + k[i] * kd * (1.0 - c))
}

fn chain_weight(m: &Moved, v: usize, range: &std::ops::Range<usize>) -> f64 {
    (0..8).filter(|&c| range.contains(&(m.joints[v][c] as usize))).map(|c| m.weights[v][c] as f64).sum()
}

fn fold_vertices(m: &mut Moved, folds: &[Fold]) {
    for v in 0..m.positions.len() {
        let mut rv = [0.0; 3];
        let mut o = [0.0; 3];
        let mut wsum = 0.0;
        for (range, root, axis, theta) in folds {
            let w = chain_weight(m, v, range);
            if w > 0.0 {
                for i in 0..3 {
                    rv[i] += w * axis[i] * theta;
                    o[i] += w * root[i];
                }
                wsum += w;
            }
        }
        if wsum <= 0.0 {
            continue;
        }
        let o: [f64; 3] = o.map(|x| x / wsum);
        let p = m.positions[v];
        let r = rotate(rv, std::array::from_fn(|i| p[i] - o[i]));
        m.positions[v] = std::array::from_fn(|i| o[i] + r[i]);
        if let Some(nr) = m.normals.as_mut() {
            nr[v] = rotate(rv, nr[v]);
        }
    }
}

struct Prepared {
    name: String,
    pts: Vec<[f64; 3]>,
    binds: Vec<M4>,
    dp: M4,
    lifted: usize,
    start: Vec<[f64; 3]>,
}

fn seg(cap: &Capsule, x: [f64; 3]) -> ([f64; 3], f64) {
    let ab: [f64; 3] = std::array::from_fn(|i| cap.b[i] - cap.a[i]);
    let t = ((0..3).map(|i| (x[i] - cap.a[i]) * ab[i]).sum::<f64>() / (0..3).map(|i| ab[i] * ab[i]).sum::<f64>()).clamp(0.0, 1.0);
    let k: [f64; 3] = std::array::from_fn(|i| cap.a[i] + ab[i] * t);
    (k, (0..3).map(|i| (x[i] - k[i]).powi(2)).sum::<f64>().sqrt())
}

fn prepare_chain(chain: &Value, src: &Skel, f: &Fit, extra_ibm: &[M4], first: usize, capsules: &[Capsule], c: &Constants) -> Result<(Prepared, flap_chain::Chain), String> {
    let name = chain["name"].as_str().ok_or("a chain has no name")?.to_string();
    let parent = chain["parent"].as_str().ok_or_else(|| format!("chain {name} has no parent"))?;
    let &ps = src.by_name.get(parent).ok_or_else(|| format!("chain {name}: the source has no joint {parent}"))?;
    let tp = f.kept_of_source[ps];
    let pts: Vec<[f64; 3]> = chain["points"].as_array().ok_or_else(|| format!("chain {name} has no points"))?.iter()
        .map(|v| std::array::from_fn(|i| v[i].as_f64().unwrap_or(f64::NAN))).collect();
    let lengths: Vec<f64> = chain["lengths"].as_array().ok_or_else(|| format!("chain {name} has no lengths"))?.iter().filter_map(Value::as_f64).collect();
    let n = lengths.len();
    if pts.len() != n + 1 || n < 1 {
        return Err(format!("chain {name}: {} points for {n} lengths", pts.len()));
    }
    let binds: Vec<M4> = (0..n).map(|k| invert(&extra_ibm[first + k])).collect::<Result<_, _>>()?;
    for k in 0..n {
        let d = (0..3).map(|i| (binds[k][i][3] - pts[k][i]).abs()).fold(0.0, f64::max);
        if d > IBM_TOLERANCE {
            return Err(format!("chain {name}: bone {k} stands {d:.2e} m from its point in item.json"));
        }
    }
    let dp = f.delta[tp];
    let mut p: Vec<[f64; 3]> = pts.iter().map(|x| point(&dp, *x)).collect();
    let near = capsules.iter().min_by(|a, b| seg(a, p[0]).1.total_cmp(&seg(b, p[0]).1)).ok_or("no capsule")?;
    let ax: [f64; 3] = std::array::from_fn(|i| near.b[i] - near.a[i]);
    let axl = (0..3).map(|i| ax[i] * ax[i]).sum::<f64>().sqrt();
    let mut along = 0.0;
    let mut lifted = 0;
    for k in 1..=n {
        along += lengths[k - 1];
        let mut x: [f64; 3] = std::array::from_fn(|i| p[0][i] + ax[i] / axl * along);
        for cap in capsules {
            let (kp, l) = seg(cap, x);
            let r = cap.radius + c.point_radius;
            if l < r {
                x = if l >= 1e-12 { std::array::from_fn(|i| kp[i] + (x[i] - kp[i]) / l * r) } else { [kp[0], kp[1] + r, kp[2]] };
                lifted += 1;
            }
        }
        p[k] = x;
    }
    let ch = flap_chain::Chain { q: p.clone(), p: p.clone(), lengths };
    Ok((Prepared { name, pts, binds, dp, lifted, start: p }, ch))
}

fn finish_chain(pr: &Prepared, ch: &flap_chain::Chain, capsules: &[Capsule], c: &Constants, steps: usize) -> (Vec<(M4, M4)>, Value) {
    let n = ch.lengths.len();
    let p = &ch.p;
    let speed = p.iter().zip(&ch.q).map(|(a, b)| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() / c.dt).fold(0.0, f64::max);
    let hung: Vec<[f64; 3]> = pr.pts.iter().map(|x| point(&pr.dp, *x)).collect();
    let rigid: Vec<M4> = pr.binds.iter().map(|b| mul(&pr.dp, b)).collect();
    let rest_bases: Vec<[[f64; 3]; 3]> = rigid.iter().map(|m| std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]])).collect();
    let bases = flap_chain::bone_bases(&hung, &rest_bases, p);
    let mut out = Vec::with_capacity(n);
    let mut turned = Vec::with_capacity(n);
    for k in 0..n {
        let mut b = identity();
        for i in 0..3 {
            for j in 0..3 {
                b[i][j] = bases[k][i][j];
            }
            b[i][3] = p[k][i];
        }
        let cosang = (0..3).map(|i| rest_bases[k][i][1] * bases[k][i][1]).sum::<f64>().clamp(-1.0, 1.0);
        turned.push(cosang.acos().to_degrees());
        out.push((b, pr.dp));
    }
    let clear = |x: [f64; 3]| capsules.iter().map(|cap| seg(cap, x).1 - cap.radius).fold(f64::INFINITY, f64::min);
    let len_err = (0..n).map(|k| ((0..3).map(|i| (p[k + 1][i] - p[k][i]).powi(2)).sum::<f64>().sqrt() - ch.lengths[k]).abs()).fold(0.0, f64::max);
    let dp = &pr.dp;
    let det = dp[0][0] * (dp[1][1] * dp[2][2] - dp[1][2] * dp[2][1]) - dp[0][1] * (dp[1][0] * dp[2][2] - dp[1][2] * dp[2][0]) + dp[0][2] * (dp[1][0] * dp[2][1] - dp[1][1] * dp[2][0]);
    let h: [f64; 3] = std::array::from_fn(|i| hung[n][i] - hung[0][i]);
    let d: [f64; 3] = std::array::from_fn(|i| p[n][i] - p[0][i]);
    let ax = [h[1] * d[2] - h[2] * d[1], h[2] * d[0] - h[0] * d[2], h[0] * d[1] - h[1] * d[0]];
    let axl = ax.iter().map(|x| x * x).sum::<f64>().sqrt();
    let axis: [f64; 3] = if axl > 1e-12 { ax.map(|x| x / axl) } else { [1.0, 0.0, 0.0] };
    let (hl, dl) = (h.iter().map(|x| x * x).sum::<f64>().sqrt(), d.iter().map(|x| x * x).sum::<f64>().sqrt());
    let angle = ((0..3).map(|i| h[i] * d[i]).sum::<f64>() / (hl * dl)).clamp(-1.0, 1.0).acos();
    let row = json!({"name": pr.name, "steps": steps, "start_points_lifted": pr.lifted,
                     "fold": {"root": p[0], "axis": axis, "angle_deg": angle.to_degrees(),
                              "what": "the mesh rest: the hung panel turns about the chain root by the shortest turn from the hung root-to-tail direction to the settled one; a vertex turns by that turn times its chain weight, about the weighted mean of its chains' roots"},
                     "start": "the root hung from its parent joint as made; the other points laid out from it along the axis of the capsule nearest the root, a point inside a capsule pushed out from its axis",
                     "final_speed_m_s": speed, "start_points": pr.start, "settled": p, "bone_turn_deg": turned,
                     "root_clearance_m": clear(p[0]), "point_clearance_m": p.iter().skip(1).map(|x| clear(*x)).collect::<Vec<_>>(),
                     "length_error_max_m": len_err, "parent_move_det": det});
    (out, row)
}

type Settled = (Vec<(Vec<(M4, M4)>, Value)>, Value);

#[allow(clippy::too_many_arguments)]
fn settle_item(chains: &[Value], links: &Value, spec: &Value, src: &Skel, f: &Fit, extra_ibm: &[M4], capsules: &[Capsule], c: &Constants) -> Result<Settled, String> {
    let mut preps = Vec::new();
    let mut rig = Vec::new();
    let mut first = 0;
    for ch in chains {
        let (pr, r) = prepare_chain(ch, src, f, extra_ibm, first, capsules, c)?;
        first += r.lengths.len();
        preps.push(pr);
        rig.push(r);
    }
    let mut ln = Vec::new();
    for l in links.as_array().into_iter().flatten() {
        let end = |k: &str| -> Result<(usize, usize), String> {
            let name = l[k][0].as_str().ok_or_else(|| format!("a link's {k} has no chain name"))?;
            let ci = preps.iter().position(|p| p.name == name).ok_or_else(|| format!("a link names the chain {name}, which the item does not have"))?;
            let pi = l[k][1].as_u64().ok_or_else(|| format!("a link's {k} has no point index"))? as usize;
            if pi < 1 || pi >= rig[ci].p.len() {
                return Err(format!("a link joins point {pi} of {name}: links join moving points (1..{})", rig[ci].p.len() - 1));
            }
            Ok((ci, pi))
        };
        ln.push(flap_chain::Link { a: end("a")?, b: end("b")?, length: l["length"].as_f64().ok_or("a link has no length")? });
    }
    let acc: [f64; 3] = std::array::from_fn(|i| spec["settle_acc"][i].as_f64().unwrap_or(0.0));
    let steps = spec["settle_steps"].as_u64().ok_or("solver.settle_steps is missing")? as usize;
    for _ in 0..steps {
        flap_chain::step(&mut rig, &ln, capsules, acc, c);
    }
    let link_err = ln.iter().map(|l| {
        let (a, b) = (rig[l.a.0].p[l.a.1], rig[l.b.0].p[l.b.1]);
        (((0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() - l.length) / l.length).abs()
    }).fold(0.0, f64::max);
    let out = preps.iter().zip(&rig).map(|(pr, r)| finish_chain(pr, r, capsules, c, steps)).collect();
    Ok((out, json!({"links": ln.len(), "link_length_error_max_fraction": link_err})))
}

pub fn dress(opts: &Options) -> Result<Value, String> {
    let t0 = Instant::now();
    let need = |k: &str| opts.get(k).cloned().ok_or_else(|| format!("dress needs --{k}"));
    let character_path = need("character")?;
    let source_path = need("source")?;
    let out_path = need("out")?;
    let items: Vec<String> = need("items")?.split(';').filter(|x| !x.is_empty()).map(String::from).collect();
    if items.is_empty() {
        return Err("--items names no item folder".into());
    }
    let (mut character, character_bytes) = Glb::read(&character_path)?;
    let (source, source_bytes) = Glb::read(&source_path)?;
    let skin = character_skin(&character, opts)?;
    let mut target = Skel::read(&character, skin, "character")?;
    if source.skin_count() != 1 {
        return Err(format!("the source has {} skins; one is expected", source.skin_count()));
    }
    let src = Skel::read(&source, 0, "source")?;
    let (frames, frames_row) = read_frames(opts, &src)?;
    let mut f = fit(&src, &target, frames.as_ref())?;
    let posed = match (opts.get("posed").map(String::as_str), opts.get("posed-check").map(String::as_str)) {
        (Some(p), None) => posed_check(p, &src, &target, &f)?,
        (None, Some("skip")) => json!({"skipped": "--posed-check skip: no posed bones were given, so the dropped joints were NOT checked against their kept ancestors"}),
        (Some(_), Some(_)) => return Err("give --posed or --posed-check skip, not both".into()),
        _ => return Err("dress needs --posed FILE (the build's posed bones), or --posed-check skip to run without that check".into()),
    };
    let pose_row = match opts.get("pose") {
        Some(pose_path) => {
            let pose = super::pose::Pose::read(pose_path)?;
            let (baked, report) = super::pose::bake(&character_bytes, &pose).map_err(|e| format!("--pose {pose_path}: {e}"))?;
            let (doc, bin) = gf_io::gltf::chunks(&baked)?;
            character = Glb { doc, bin: bin.to_vec() };
            target = Skel::read(&character, skin, "posed character")?;
            f = fit(&src, &target, frames.as_ref())?;
            json!({"from": pose_path, "hash": hash(&std::fs::read(pose_path).map_err(|e| format!("{pose_path}: {e}"))?), "baked": report,
                   "order": "the dropped-joint check above ran on the character as read; the pose then moved kept joints only, so a dropped joint still follows its kept ancestor"})
        }
        None => Value::Null,
    };
    let body_parent = {
        let parents = character.parents();
        skinned_primitives(&character, skin).first().and_then(|(node, ..)| parents[*node])
    };
    let occ = occluders(&character, skin)?;
    let source_hash = hash(&source_bytes);
    let mut capsules: Vec<Capsule> = Vec::new();
    let mut capsule_rows: Vec<Value> = Vec::new();
    let chain_fold = match opts.get("chain-fold").map(String::as_str) {
        None | Some("on") => true,
        Some("off") => false,
        Some(x) => return Err(format!("--chain-fold is on or off, got {x}")),
    };
    let mut chain_bones_total = 0usize;
    let mut layers: Vec<(String, Vec<[f64; 3]>)> = Vec::new();
    for dir in &items {
        let item = read_item(dir)?;
        if item.spec["kind"] != json!("garment") || item.spec["chains"].as_array().is_some_and(|c| !c.is_empty()) || item.glb.skin_count() != 1 {
            continue;
        }
        let (src_map, _) = item_joint_map(&item.glb, 0, &src, &[])?;
        let joint_map: Vec<usize> = src_map.iter().map(|&s| f.kept_of_source[s]).collect();
        let mut points = Vec::new();
        for (_, _, _, prim) in skinned_primitives(&item.glb, 0) {
            points.extend(move_primitive(&item.glb, &prim, &joint_map, &f.delta).map_err(|e| format!("{dir}: {e}"))?.positions);
        }
        layers.push((item.spec["name"].as_str().unwrap_or(dir).to_string(), points));
    }
    for dir in &items {
        let sp = Path::new(dir).join("item.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&sp).map_err(|e| format!("{}: {e}", sp.display()))?).map_err(|e| format!("{}: {e}", sp.display()))?;
        for ch in v["chains"].as_array().into_iter().flatten() {
            chain_bones_total += ch["bones"].as_array().map_or(0, Vec::len);
        }
        let mut roots: Vec<[f64; 3]> = Vec::new();
        for ch in v["chains"].as_array().into_iter().flatten() {
            let parent = ch["parent"].as_str().unwrap_or("");
            let &ps = src.by_name.get(parent).ok_or_else(|| format!("{dir}: a chain's parent {parent} is not a source joint"))?;
            let r: [f64; 3] = std::array::from_fn(|i| ch["points"][0][i].as_f64().unwrap_or(f64::NAN));
            roots.push(point(&f.delta[f.kept_of_source[ps]], r));
        }
        for col in v["colliders"].as_array().into_iter().flatten() {
            let a_name = col["from"].as_str().unwrap_or("");
            let near: Vec<[f64; 3]> = match target.by_name.get(a_name) {
                Some(&ja) if !roots.is_empty() => {
                    let a: [f64; 3] = std::array::from_fn(|i| target.bind[ja][i][3]);
                    let d = |r: &[f64; 3]| (0..3).map(|i| (r[i] - a[i]).powi(2)).sum::<f64>();
                    let mut sorted = roots.clone();
                    sorted.sort_by(|x, y| d(x).total_cmp(&d(y)));
                    sorted.truncate(roots.len().div_ceil(2));
                    sorted
                }
                _ => Vec::new(),
            };
            let (cap, row) = read_capsule(&character, skin, &target, col, &layers, &near).map_err(|e| format!("{dir}: {e}"))?;
            match capsules.iter().position(|c| c.name == cap.name) {
                Some(k) if capsule_rows[k]["from"] != row["from"] || capsule_rows[k]["to"] != row["to"] => {
                    return Err(format!("{dir}: the collider {} is already defined on other joints", cap.name));
                }
                Some(_) => {}
                None => {
                    if character.doc["nodes"].as_array().into_iter().flatten().any(|n| n["name"] == json!(cap.name)) {
                        return Err(format!("the character already has a node named {}", cap.name));
                    }
                    capsules.push(cap);
                    capsule_rows.push(row);
                }
            }
        }
    }
    let mut delta_ext = f.delta.clone();
    let mut new_joints: Vec<NewJoint> = Vec::new();
    let mut rows = Vec::new();
    let mut new_nodes = Vec::new();
    let mut doc = character.doc.clone();
    let mut bin = std::mem::take(&mut character.bin);
    let wide = target.names.len() + chain_bones_total > 256;
    let mut scalp_cards: Vec<HairCards> = Vec::new();
    let mut scalp_covers: Vec<(Cover, usize)> = Vec::new();
    let mut hair_colour: Option<[f64; 3]> = None;
    for dir in &items {
        let item = read_item(dir)?;
        let name = item.spec["name"].as_str().ok_or_else(|| format!("{dir}: item.json has no name"))?.to_string();
        if doc["nodes"].as_array().into_iter().flatten().any(|n| n["name"] == json!(name)) {
            return Err(format!("the character already has a node named {name}: dress a file once, from the build's output"));
        }
        if let Some(h) = item.spec["source_hash"].as_str()
            && h != source_hash
        {
            return Err(format!("{dir}: made on source {h}, but --source is {source_hash}"));
        }
        let kind = item.spec["kind"].as_str().unwrap_or("");
        if kind != "hair" && kind != "garment" {
            return Err(format!("{dir}: kind must be hair or garment, got {kind:?}"));
        }
        if kind == "garment" && item.spec["covers"].as_array().is_some_and(|c| !c.is_empty()) {
            return Err(format!("{dir}: cutting covered body triangles is not built yet; give the garment without \"covers\""));
        }
        if item.glb.skin_count() != 1 {
            return Err(format!("{dir}: the item glb has {} skins; one is expected", item.glb.skin_count()));
        }
        let chains: Vec<Value> = item.spec["chains"].as_array().cloned().unwrap_or_default();
        let extra: Vec<String> = chains.iter().flat_map(|c| c["bones"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from)).collect();
        for b in &extra {
            if target.by_name.contains_key(b) || doc["nodes"].as_array().into_iter().flatten().any(|n| n["name"] == json!(b)) {
                return Err(format!("{dir}: the character already has a node named {b}"));
            }
        }
        let (src_map, extra_ibm) = item_joint_map(&item.glb, 0, &src, &extra)?;
        let base = delta_ext.len();
        let mut chain_rows = Vec::new();
        let mut item_links = Value::Null;
        let mut folds: Vec<Fold> = Vec::new();
        if !chains.is_empty() {
            let c = Constants::read(&item.spec["solver"]).map_err(|e| format!("{dir}: {e}"))?;
            if capsules.is_empty() {
                return Err(format!("{dir}: chains need colliders"));
            }
            let (settled, links_row) = settle_item(&chains, &item.spec["links"], &item.spec["solver"], &src, &f, &extra_ibm, &capsules, &c).map_err(|e| format!("{dir}: {e}"))?;
            item_links = links_row;
            for (ch, (bones, mut row)) in chains.iter().zip(settled) {
                let v3 = |v: &Value| -> [f64; 3] { std::array::from_fn(|i| v[i].as_f64().unwrap_or(0.0)) };
                if chain_fold {
                    let fold = &row["fold"];
                    folds.push((delta_ext.len()..delta_ext.len() + bones.len(), v3(&fold["root"]), v3(&fold["axis"]), fold["angle_deg"].as_f64().unwrap_or(0.0).to_radians()));
                } else {
                    row["fold"]["applied"] = json!(false);
                    row["fold"]["why"] = json!("--chain-fold off: the mesh rest is the panel as made; the bones are bound at the settled points, so the settled chain shows the made shape");
                }
                let names: Vec<String> = ch["bones"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
                let parent_t = f.kept_of_source[src.by_name[ch["parent"].as_str().unwrap_or("")]];
                let last = bones[bones.len() - 1].0;
                let tail: [f64; 3] = std::array::from_fn(|i| row["settled"][bones.len()][i].as_f64().unwrap_or(f64::NAN));
                let tail_local = point(&invert(&last)?, tail);
                let mut solver = c.to_json();
                solver["settle_steps"] = item.spec["solver"]["settle_steps"].clone();
                solver["settle_acc"] = item.spec["solver"]["settle_acc"].clone();
                let extras = json!({"gazeforge_chain": {"chain": ch["name"], "bones": names, "lengths": ch["lengths"], "tail_local": tail_local,
                                    "links": item.spec["links"], "chains_in_order": chains.iter().map(|x| x["name"].clone()).collect::<Vec<_>>(),
                                    "colliders": capsules.iter().map(|x| x.name.clone()).collect::<Vec<_>>(), "solver": solver,
                                    "rest": "the bones' rest is the settled rest: dress settled the chain once with settle_acc for settle_steps steps",
                                    "spec": "tools/flap_chain_reference.py (GazeForge)"}});
                for (k, (b, d)) in bones.iter().enumerate() {
                    delta_ext.push(*d);
                    let parent = if k == 0 { Ok(parent_t) } else { Err(new_joints.len() - 1) };
                    new_joints.push(NewJoint { name: names[k].clone(), parent, bind: *b, extras: if k == 0 { extras.clone() } else { Value::Null } });
                }
                chain_rows.push(row);
            }
        }
        let joint_map: Vec<usize> = src_map.iter().map(|&s| if s < src.names.len() { f.kept_of_source[s] } else { base + (s - src.names.len()) }).collect();
        let prims = skinned_primitives(&item.glb, 0);
        if prims.is_empty() {
            return Err(format!("{dir}: no mesh uses the item's skin"));
        }
        let hair = if kind == "hair" {
            let h = &item.spec["hair"];
            let cover_path = Path::new(dir).join(h["cover"].as_str().ok_or_else(|| format!("{dir}: hair.cover is missing"))?);
            let bytes = std::fs::read(&cover_path).map_err(|e| format!("{}: {e}", cover_path.display()))?;
            let cover = gf_io::png::decode_rgba(&bytes).map_err(|e| format!("{}: {e}", cover_path.display()))?;
            let channel = match h["channel"].as_str().unwrap_or("a") { "r" => 0, "g" => 1, "b" => 2, "a" => 3, c => return Err(format!("{dir}: hair.channel {c}")) };
            let mat = hair_material(&item.spec, &cover, channel)?;
            if hair_colour.is_none() {
                let c = &mat.doc["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"];
                hair_colour = Some(std::array::from_fn(|i| c[i].as_f64().unwrap_or(1.0)));
            }
            scalp_covers.push((cover.clone(), channel));
            Some((cover, channel, hash(&bytes), mat))
        } else {
            None
        };
        let mut primitives = Vec::new();
        let mut item_rows = Vec::new();
        let mut triangles = 0usize;
        let mut materials: BTreeMap<u64, u64> = BTreeMap::new();
        let mut hair_material_index = None;
        for (_, _, _, prim) in &prims {
            let mut moved = move_primitive(&item.glb, prim, &joint_map, &delta_ext).map_err(|e| format!("{dir}: {e}"))?;
            if !folds.is_empty() {
                fold_vertices(&mut moved, &folds);
            }
            triangles += moved.indices.len() / 3;
            let shading = match &hair {
                Some((cover, channel, ..)) => {
                    scalp_cards.push(HairCards {
                        positions: moved.positions.iter().map(|p| p.map(|x| x as f32)).collect(),
                        uvs: moved.uvs.as_ref().map(|u| u.iter().map(|x| x.map(|y| y as f32)).collect()).unwrap_or_default(),
                        indices: moved.indices.clone(),
                        cover: scalp_covers.len() - 1,
                    });
                    Some(hair_attributes(&moved, cover, *channel, &occ).map_err(|e| format!("{dir}: {e}"))?)
                }
                None => None,
            };
            let mut app = Appender { doc: &mut doc, bin: &mut bin };
            let pos: Vec<f32> = moved.positions.iter().flatten().map(|&x| x as f32).collect();
            let mut attributes = json!({"POSITION": app.floats(&pos, 3, true)});
            if let Some(nr) = &moved.normals {
                attributes["NORMAL"] = json!(app.floats(&nr.iter().flatten().map(|&x| x as f32).collect::<Vec<_>>(), 3, false));
            }
            if let Some(uv) = &moved.uvs {
                attributes["TEXCOORD_0"] = json!(app.floats(&uv.iter().flatten().map(|&x| x as f32).collect::<Vec<_>>(), 2, false));
            }
            for set in 0..moved.influences / 4 {
                let js: Vec<[u16; 4]> = moved.joints.iter().map(|x| std::array::from_fn(|c| x[4 * set + c])).collect();
                let ws: Vec<f32> = moved.weights.iter().flat_map(|x| x[4 * set..4 * set + 4].to_vec()).collect();
                attributes[format!("JOINTS_{set}")] = json!(app.joints(&js, wide));
                attributes[format!("WEIGHTS_{set}")] = json!(app.floats(&ws, 4, false));
            }
            let mut report = json!({"vertices": moved.positions.len(), "triangles": moved.indices.len() / 3});
            if let Some((custom, r)) = shading {
                for (name, values) in custom {
                    attributes[name] = json!(app.floats(&values, 4, false));
                }
                report["hair_shading"] = r;
            }
            let mut p = json!({"attributes": attributes, "indices": app.indices(&moved.indices), "mode": 4});
            match &hair {
                Some((_, _, _, mat)) => {
                    let m = match hair_material_index {
                        Some(m) => m,
                        None => *hair_material_index.insert(copy_material(mat, 0, &mut app)?),
                    };
                    p["material"] = json!(m);
                }
                None => {
                    if let Some(m) = moved.material {
                        let nm = match materials.get(&m) {
                            Some(&x) => x,
                            None => {
                                let x = copy_material(&item.glb, m, &mut app).map_err(|e| format!("{dir}: {e}"))?;
                                materials.insert(m, x);
                                x
                            }
                        };
                        p["material"] = json!(nm);
                    }
                }
            }
            primitives.push(p);
            item_rows.push(report);
        }
        let mesh = push(&mut doc["meshes"], json!({"name": name, "primitives": primitives}));
        let node = push(&mut doc["nodes"], json!({"name": name, "mesh": mesh, "skin": skin}));
        new_nodes.push(node);
        let mut row = json!({"dir": item.dir, "name": name, "kind": kind, "item_glb": hash(&item.glb_bytes), "triangles": triangles, "primitives": item_rows});
        if let Some((_, _, h, _)) = &hair {
            row["cover"] = json!(h);
        }
        if !chain_rows.is_empty() {
            row["chains"] = json!(chain_rows);
            row["chain_links"] = item_links;
        }
        rows.push(row);
    }
    match body_parent {
        Some(p) => {
            for n in &new_nodes {
                push(&mut doc["nodes"][p]["children"], json!(n));
            }
        }
        None => {
            let scene = doc["scene"].as_u64().unwrap_or(0) as usize;
            for n in &new_nodes {
                push(&mut doc["scenes"][scene]["nodes"], json!(n));
            }
        }
    }
    if !new_joints.is_empty() {
        let col_major = |m: &M4| -> Vec<f64> { (0..4).flat_map(|j| (0..4).map(move |i| m[i][j])).collect() };
        let skin_joints: Vec<usize> = doc["skins"][skin]["joints"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|x| x as usize).collect();
        let mut node_of_new: Vec<usize> = Vec::new();
        for nj in &new_joints {
            let (parent_node, local) = match nj.parent {
                Ok(t) => (skin_joints[t], mul(&target.ibm[t], &nj.bind)),
                Err(k) => (node_of_new[k], mul(&invert(&new_joints[k].bind)?, &nj.bind)),
            };
            let mut node = json!({"name": nj.name, "matrix": col_major(&local)});
            if !nj.extras.is_null() {
                node["extras"] = nj.extras.clone();
            }
            let id = push(&mut doc["nodes"], node);
            push(&mut doc["nodes"][parent_node]["children"], json!(id));
            node_of_new.push(id as usize);
            push(&mut doc["skins"][skin]["joints"], json!(id));
        }
        let mut all: Vec<M4> = target.ibm.clone();
        for nj in &new_joints {
            all.push(invert(&nj.bind)?);
        }
        let ibm_f: Vec<f32> = all.iter().flat_map(col_major).map(|x| x as f32).collect();
        let acc = Appender { doc: &mut doc, bin: &mut bin }.mat4s(&ibm_f);
        doc["skins"][skin]["inverseBindMatrices"] = json!(acc);
        for (cap, row) in capsules.iter().zip(&capsule_rows) {
            let t = target.by_name[row["from"].as_str().unwrap_or("")];
            let ab: [f64; 3] = std::array::from_fn(|i| cap.b[i] - cap.a[i]);
            let len = ab.iter().map(|x| x * x).sum::<f64>().sqrt();
            let basis = flap_chain::basis_from(ab, [1.0, 0.0, 0.0]);
            let mut m = identity();
            for i in 0..3 {
                for j in 0..3 {
                    m[i][j] = basis[i][j];
                }
                m[i][3] = cap.a[i];
            }
            let node = json!({"name": cap.name, "matrix": col_major(&mul(&target.ibm[t], &m)),
                              "extras": {"gazeforge_capsule": {"radius": cap.radius, "length": len, "end_local": [0.0, len, 0.0], "from": row["from"], "to": row["to"],
                                                                "axis": "the node's +Y runs from the capsule's start (the node) to its end"}}});
            let id = push(&mut doc["nodes"], node);
            push(&mut doc["nodes"][skin_joints[t]]["children"], json!(id));
        }
    }
    let scalp_row = match opts.get("scalp") {
        Some(node) => {
            let colour = hair_colour.ok_or("--scalp needs a hair item")?;
            let material = opts.get("scalp-material").map(String::as_str).unwrap_or("HeadSkin");
            scalp(&mut doc, &mut bin, skin, node, material, &scalp_cards, &scalp_covers, colour)?
        }
        None => Value::Null,
    };
    let repaint_row = match opts.get("repaint") {
        Some(spec) => repaint(&mut doc, skin, spec)?,
        None => Value::Null,
    };
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    let mut command: Vec<(String, String)> = opts.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    command.sort();
    let provenance = json!({
        "tool": "gazeforge dress", "version": env!("CARGO_PKG_VERSION"),
        "command": command.iter().map(|(k, v)| format!("--{k} {v}")).collect::<Vec<_>>().join(" "),
        "inputs": {"character": {"path": character_path, "hash": hash(&character_bytes)}, "source": {"path": source_path, "hash": source_hash}},
        "skin": skin, "joints": {"character": target.names.len(), "source": src.names.len(), "folded": f.dropped.len(),
                           "character_only": {"names": f.character_only, "rule": "a character joint that the source lacks takes the move of its nearest ancestor that the source has; no item weight can reach it, and the posed check skips it"}},
        "posed_check": posed, "pose": pose_row, "frames": frames_row, "items": rows, "scalp": scalp_row, "repaint": repaint_row, "colliders": capsule_rows, "chain_joints": new_joints.iter().map(|j| j.name.clone()).collect::<Vec<_>>(),
        "method": "each item vertex's weights move from every source joint to its nearest ancestor that the character keeps; the vertex moves by the weighted sum of B_character * inverse(B_source) of those joints, both from the inverse bind matrices; the four largest weights (eight when the item has two weight sets) are kept and made to sum to 1; hair is shaded after the move, with every primitive of the character's skin as an occluder"});
    doc["asset"]["extras"]["gazeforge_dress"] = provenance.clone();
    let bytes = gf_io::gltf::assemble(&doc, &bin)?;
    std::fs::write(&out_path, &bytes).map_err(|e| format!("{out_path}: {e}"))?;
    let out_hash = hash(&bytes);
    let mut sidecar = provenance.clone();
    sidecar["out"] = json!({"path": out_path, "hash": out_hash, "bytes": bytes.len()});
    let sidecar_path = format!("{out_path}.dress.json");
    std::fs::write(&sidecar_path, serde_json::to_vec_pretty(&sidecar).map_err(|e| e.to_string())?).map_err(|e| format!("{sidecar_path}: {e}"))?;
    Ok(json!({"ok": true, "command": "dress", "out": out_path, "hash": out_hash, "bytes": bytes.len(), "record": sidecar_path, "items": provenance["items"],
              "posed_check": provenance["posed_check"], "seconds": t0.elapsed().as_secs_f64()}))
}

struct TriGrid {
    cell: f64,
    cells: HashMap<(i64, i64, i64), Vec<u32>>,
}

impl TriGrid {
    fn key(&self, p: [f64; 3]) -> (i64, i64, i64) {
        ((p[0] / self.cell).floor() as i64, (p[1] / self.cell).floor() as i64, (p[2] / self.cell).floor() as i64)
    }

    fn new(positions: &[[f64; 3]], tris: &[[u32; 3]], cell: f64) -> TriGrid {
        let mut g = TriGrid { cell, cells: HashMap::new() };
        for (i, t) in tris.iter().enumerate() {
            let pts = t.map(|v| positions[v as usize]);
            let lo = g.key(std::array::from_fn(|k| pts.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min)));
            let hi = g.key(std::array::from_fn(|k| pts.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max)));
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    for z in lo.2..=hi.2 {
                        g.cells.entry((x, y, z)).or_default().push(i as u32);
                    }
                }
            }
        }
        g
    }

    fn distance(&self, p: [f64; 3], positions: &[[f64; 3]], tris: &[[u32; 3]], rings: i64) -> Option<f64> {
        let k = self.key(p);
        let mut best: Option<f64> = None;
        for r in 0..=rings {
            for x in -r..=r {
                for y in -r..=r {
                    for z in -r..=r {
                        if x.abs().max(y.abs()).max(z.abs()) != r {
                            continue;
                        }
                        for &t in self.cells.get(&(k.0 + x, k.1 + y, k.2 + z)).into_iter().flatten() {
                            let tri = tris[t as usize].map(|v| positions[v as usize]);
                            let (q, _) = closest_point_triangle(p, tri[0], tri[1], tri[2]);
                            let d = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
                            if best.is_none_or(|b| d < b) {
                                best = Some(d);
                            }
                        }
                    }
                }
            }
            if best.is_some_and(|b| b <= r as f64 * self.cell) {
                return best;
            }
        }
        best.filter(|&b| b <= rings as f64 * self.cell)
    }
}

fn segment_distance(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let l2 = ab.iter().map(|x| x * x).sum::<f64>();
    let t = if l2 > 0.0 { ((0..3).map(|i| ap[i] * ab[i]).sum::<f64>() / l2).clamp(0.0, 1.0) } else { 0.0 };
    ((0..3).map(|i| (ap[i] - t * ab[i]).powi(2)).sum::<f64>()).sqrt()
}

fn recorded_moves(path: &str) -> Result<HashMap<String, (f64, String)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let rows = v["moves_without_bones"].as_array().ok_or_else(|| format!("{path}: no moves_without_bones"))?;
    let mut out: HashMap<String, (f64, String)> = HashMap::new();
    let mut with_field = 0;
    for row in rows {
        let Some(by) = row["max_mm_by_surface"].as_object() else { continue };
        with_field += 1;
        let stage = row["stage"].as_str().unwrap_or("").to_string();
        for (key, mm) in by {
            let mm = mm.as_f64().ok_or_else(|| format!("{path}: {stage}: {key} is not a number"))?;
            if out.get(key).is_none_or(|(m, _)| mm > *m) {
                out.insert(key.clone(), (mm, stage.clone()));
            }
        }
    }
    if with_field == 0 {
        return Err(format!("{path}: no moves_without_bones row has max_mm_by_surface (\"<node>/<material>\": mm, the build's new cap vertices left out); the recorded limits cannot be read"));
    }
    Ok(out)
}

pub fn gate(opts: &Options) -> Result<Value, String> {
    let t0 = Instant::now();
    let need = |k: &str| opts.get(k).cloned().ok_or_else(|| format!("dress-gate needs --{k}"));
    let character_path = need("character")?;
    let source_path = need("source")?;
    let band_m: f64 = opts.get("neck-band-m").map(|s| s.parse().map_err(|_| format!("--neck-band-m {s} is not a number"))).transpose()?.unwrap_or(0.06);
    let limit_mm: f64 = opts.get("limit-mm").map(|s| s.parse().map_err(|_| format!("--limit-mm {s} is not a number"))).transpose()?.unwrap_or(1.0);
    let recorded = opts.get("build-info").map(|p| recorded_moves(p)).transpose()?;
    let neck: Vec<String> = opts.get("neck-joints").cloned().unwrap_or_else(|| "neck_01,head".into()).split(',').map(String::from).collect();
    if neck.len() != 2 {
        return Err("--neck-joints must be two joint names, the band's segment".into());
    }
    let (character, character_bytes) = Glb::read(&character_path)?;
    let (source, source_bytes) = Glb::read(&source_path)?;
    let skin = character_skin(&character, opts)?;
    let target = Skel::read(&character, skin, "character")?;
    let src = Skel::read(&source, 0, "source")?;
    let (frames, frames_row) = read_frames(opts, &src)?;
    let f = fit(&src, &target, frames.as_ref())?;
    let ident: Vec<usize> = f.kept_of_source.clone();
    let mut moved_p = Vec::new();
    let mut moved_t: Vec<[u32; 3]> = Vec::new();
    for (_, _, _, prim) in skinned_primitives(&source, 0) {
        let m = move_primitive(&source, &prim, &ident, &f.delta)?;
        let o = moved_p.len() as u32;
        moved_t.extend(m.indices.chunks_exact(3).map(|t| [t[0] + o, t[1] + o, t[2] + o]));
        moved_p.extend(m.positions);
    }
    let rings = 3;
    let grid = TriGrid::new(&moved_p, &moved_t, 0.02);
    let joint_at = |name: &str| -> Result<[f64; 3], String> {
        let &k = target.by_name.get(name).ok_or_else(|| format!("--neck-joints: the character has no joint {name}"))?;
        Ok([target.bind[k][0][3], target.bind[k][1][3], target.bind[k][2][3]])
    };
    let (na, nb) = (joint_at(&neck[0])?, joint_at(&neck[1])?);
    let mut surfaces = Vec::new();
    let mut pass = true;
    for (_, name, p, prim) in skinned_primitives(&character, skin) {
        let pos = character.vecs::<3>(prim["attributes"]["POSITION"].as_u64().ok_or("a character primitive has no POSITION")?)?;
        let material = prim["material"].as_u64().and_then(|m| character.doc["materials"][m as usize]["name"].as_str()).unwrap_or("").to_string();
        let mut all = Vec::with_capacity(pos.len());
        let mut outside_max = 0.0f64;
        let mut far = 0usize;
        let mut in_band = 0usize;
        for q in &pos {
            let d = grid.distance(*q, &moved_p, &moved_t, rings).unwrap_or_else(|| {
                far += 1;
                f64::INFINITY
            }) * 1000.0;
            all.push(d);
            if segment_distance(*q, na, nb) <= band_m {
                in_band += 1;
            } else {
                outside_max = outside_max.max(d);
            }
        }
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by(|&a, &b| all[b].total_cmp(&all[a]).then(a.cmp(&b)));
        let worst: Vec<Value> = order.iter().take(12).map(|&v| {
            let q = pos[v];
            let joint = (0..target.names.len()).min_by(|&a, &b| {
                let d = |k: usize| (0..3).map(|i| (target.bind[k][i][3] - q[i]).powi(2)).sum::<f64>();
                d(a).total_cmp(&d(b))
            }).map(|k| target.names[k].clone());
            json!({"vertex": v, "mm": all[v], "nearest_joint": joint, "position": q})
        }).collect();
        all.sort_by(f64::total_cmp);
        let q = |x: f64| all.get(((all.len() as f64 - 1.0) * x).round() as usize).copied().unwrap_or(0.0);
        let key = format!("{name}/{material}");
        let (surface_limit, limit_from) = match &recorded {
            Some(r) => {
                let (mm, stage) = r.get(&key).cloned().unwrap_or((0.0, "not in the record: 0".into()));
                (limit_mm.max(mm) + RECORDED_MARGIN_MM, json!({"rule": format!("max({limit_mm}, recorded) + {RECORDED_MARGIN_MM} mm"), "recorded_mm": mm, "stage": stage, "key": key}))
            }
            None => (limit_mm, json!({"rule": "--limit-mm"})),
        };
        let ok = q(0.99) <= surface_limit && outside_max <= surface_limit;
        pass &= ok;
        surfaces.push(json!({"node": name, "primitive": p, "material": material, "vertices": pos.len(), "neck_band_vertices": in_band,
                             "limit_mm": surface_limit, "limit_from": limit_from,
                             "mm": {"p50": q(0.5), "p99": q(0.99), "max": q(1.0), "max_outside_neck_band": outside_max},
                             "farther_than_search_mm": far, "pass": ok, "worst": worst}));
    }
    let report = json!({"ok": true, "command": "dress-gate", "pass": pass,
                        "inputs": {"character": {"path": character_path, "hash": hash(&character_bytes)}, "source": {"path": source_path, "hash": hash(&source_bytes)}},
                        "rule": format!("per surface: p99 <= limit and max outside the neck band <= limit; limit = {limit_mm} mm, or with --build-info max({limit_mm}, the largest move the build recorded for that surface) + {RECORDED_MARGIN_MM} mm"),
                        "frames": frames_row, "neck_band": {"joints": neck, "radius_m": band_m}, "search_mm": rings as f64 * 20.0,
                        "source_triangles_moved": moved_t.len(), "folded_joints": f.dropped.len(), "surfaces": surfaces,
                        "method": "the source's own skinned meshes go through the same move as an item; each vertex of the character's skinned meshes is measured to the nearest point of the moved source surface (the character is decimated from the source, so vertex to surface, not vertex to vertex)",
                        "seconds": t0.elapsed().as_secs_f64()});
    if let Some(out) = opts.get("out") {
        std::fs::write(out, serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translate(t: [f64; 3]) -> M4 {
        let mut m = identity();
        for i in 0..3 {
            m[i][3] = t[i];
        }
        m
    }

    fn turn_z(deg: f64) -> M4 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut m = identity();
        m[0][0] = c;
        m[0][1] = -s;
        m[1][0] = s;
        m[1][1] = c;
        m
    }

    type MeshParts<'a> = (&'a [[f32; 3]], &'a [[u16; 4]], &'a [[f32; 4]]);

    fn skinned(names: &[&str], binds: &[M4], mesh: Option<MeshParts>) -> Glb {
        let mut doc = json!({"asset": {"version": "2.0"}, "nodes": [], "buffers": [{"byteLength": 0}]});
        let mut bin = Vec::new();
        for (k, n) in names.iter().enumerate() {
            let children: Vec<usize> = if k + 1 < names.len() { vec![k + 1] } else { vec![] };
            push(&mut doc["nodes"], json!({"name": n, "children": children}));
        }
        let mut app = Appender { doc: &mut doc, bin: &mut bin };
        let ibm: Vec<f32> = binds.iter().flat_map(|b| {
            let m = invert(b).unwrap();
            (0..16).map(move |k| m[k % 4][k / 4] as f32)
        }).collect();
        let inv = app.floats(&ibm, 4, false);
        app.doc["accessors"][inv as usize]["type"] = json!("MAT4");
        app.doc["accessors"][inv as usize]["count"] = json!(names.len());
        push(&mut app.doc["skins"], json!({"joints": (0..names.len()).collect::<Vec<_>>(), "inverseBindMatrices": inv}));
        if let Some((p, j, w)) = mesh {
            let pos = app.floats(&p.iter().flatten().copied().collect::<Vec<_>>(), 3, true);
            let jo = app.joints(j, true);
            let we = app.floats(&w.iter().flatten().copied().collect::<Vec<_>>(), 4, false);
            let idx = app.indices(&[0, 1, 2]);
            let mesh = push(&mut app.doc["meshes"], json!({"primitives": [{"attributes": {"POSITION": pos, "JOINTS_0": jo, "WEIGHTS_0": we}, "indices": idx}]}));
            push(&mut app.doc["nodes"], json!({"name": "Item", "mesh": mesh, "skin": 0}));
        }
        Glb { doc, bin }
    }

    #[test]
    fn a_dropped_joint_folds_to_its_kept_ancestor_and_moves_with_it() {
        let src_binds = [translate([0.0, 0.0, 0.0]), translate([0.0, 1.0, 0.0]), translate([0.0, 1.5, 0.0])];
        let source = skinned(&["root", "a", "b"], &src_binds, None);
        let posed_a = mul(&translate([0.0, 1.0, 0.0]), &turn_z(90.0));
        let target = skinned(&["root", "a"], &[translate([0.2, 0.0, 0.0]), mul(&translate([0.2, 0.0, 0.0]), &posed_a)], None);
        let (src, tgt) = (Skel::read(&source, 0, "source").unwrap(), Skel::read(&target, 0, "target").unwrap());
        let f = fit(&src, &tgt, None).unwrap();
        assert_eq!(f.dropped, vec!["b".to_string()]);
        assert_eq!(f.kept_of_source, vec![0, 1, 1]);
        let p = [[0.0f32, 1.6, 0.0], [0.1, 1.6, 0.0], [0.0, 1.2, 0.0]];
        let j = [[2u16, 0, 0, 0], [2, 0, 0, 0], [0, 2, 0, 0]];
        let w = [[1.0f32, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0]];
        let item = skinned(&["root", "a", "b"], &src_binds, Some((&p, &j, &w)));
        let map: Vec<usize> = item_joint_map(&item, 0, &src, &[]).unwrap().0.iter().map(|&s| f.kept_of_source[s]).collect();
        let prim = skinned_primitives(&item, 0)[0].3.clone();
        let m = move_primitive(&item, &prim, &map, &f.delta).unwrap();
        let close = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6);
        assert!(close(m.positions[0], [-0.4, 1.0, 0.0]), "{:?}", m.positions[0]);
        assert!(close(m.positions[1], [-0.4, 1.1, 0.0]), "{:?}", m.positions[1]);
        assert!(close(m.positions[2], [0.1, 1.1, 0.0]), "{:?}", m.positions[2]);
        assert_eq!(m.joints[0][0], 1, "the weight of b moves to a, the character's joint 1");
        assert!((m.weights[2][0] - 0.5).abs() < 1e-6 && (m.weights[2][1] - 0.5).abs() < 1e-6);
        assert_eq!(m.influences, 4, "an item with one weight set stays at 4 influences");
    }

    #[test]
    fn a_character_joint_the_source_lacks_takes_its_ancestors_move() {
        let source = skinned(&["root", "a"], &[translate([0.0, 0.0, 0.0]), translate([0.0, 1.0, 0.0])], None);
        let posed_a = mul(&translate([0.3, 1.0, 0.0]), &turn_z(90.0));
        let mut target = skinned(&["root", "a", "leaf"], &[translate([0.0, 0.0, 0.0]), posed_a, translate([0.3, 1.7, 0.0])], None);
        let (src, tgt) = (Skel::read(&source, 0, "source").unwrap(), Skel::read(&target, 0, "target").unwrap());
        let f = fit(&src, &tgt, None).unwrap();
        assert_eq!(f.character_only, vec!["leaf".to_string()]);
        assert!(max_diff(&f.delta[2], &f.delta[1]) < 1e-12, "the leaf moves as its parent a");
        assert_eq!(f.kept_of_source, vec![0, 1], "no source joint folds onto the leaf");
        target.doc["nodes"][0]["name"] = json!("other_root");
        let orphan = Skel::read(&target, 0, "target").unwrap();
        assert!(fit(&src, &orphan, None).is_err(), "a character with no joint of the source above a joint is refused");
    }

    #[test]
    fn a_standing_collider_measures_the_side_of_the_chain_roots() {
        let heights = [0.85f32, 0.79, 0.73, 0.67, 0.61, 0.55];
        let mut p: Vec<[f32; 3]> = heights.iter().map(|&y| [0.0, y, 0.1]).collect();
        p.extend(heights.iter().map(|&y| [0.05, y, 0.0]));
        let j = vec![[0u16, 0, 0, 0]; p.len()];
        let w = vec![[1.0f32, 0.0, 0.0, 0.0]; p.len()];
        let body = skinned(&["thigh", "calf"], &[translate([0.0, 1.0, 0.0]), translate([0.0, 0.4, 0.0])], Some((&p, &j, &w)));
        let skel = Skel::read(&body, 0, "body").unwrap();
        let spec = json!({"name": "C", "from": "thigh", "to": "calf"});
        let front = read_capsule(&body, 0, &skel, &spec, &[], &[[0.0, 1.1, 0.2]]).unwrap().0;
        assert!((front.radius - 0.1).abs() < 1e-6, "roots in front: the front surface, got {}", front.radius);
        let side = read_capsule(&body, 0, &skel, &spec, &[], &[[0.2, 1.1, 0.0]]).unwrap().0;
        assert!((side.radius - 0.05).abs() < 1e-6, "roots at the side: the side surface, got {}", side.radius);
        assert!(read_capsule(&body, 0, &skel, &spec, &[], &[]).is_err(), "a standing segment with no chain root has no side");
        assert!(read_capsule(&body, 0, &skel, &spec, &[], &[[0.0, 1.2, 0.0]]).is_err(), "roots on the axis give no side");
    }

    #[test]
    fn an_item_with_two_weight_sets_keeps_eight_influences() {
        let names = ["root", "a", "b", "c", "d", "e", "f"];
        let binds: Vec<M4> = (0..names.len()).map(|k| translate([0.0, k as f64 * 0.1, 0.0])).collect();
        let skel = skinned(&names, &binds, None);
        let s = Skel::read(&skel, 0, "s").unwrap();
        let f = fit(&s, &s, None).unwrap();
        let p = [[0.0f32, 0.3, 0.0], [0.1, 0.3, 0.0], [0.0, 0.4, 0.0]];
        let j0 = [[1u16, 2, 3, 4]; 3];
        let w0 = [[0.2f32, 0.2, 0.2, 0.1]; 3];
        let mut item = skinned(&names, &binds, Some((&p, &j0, &w0)));
        let mut app = Appender { doc: &mut item.doc, bin: &mut item.bin };
        let j1 = app.joints(&[[5u16, 6, 0, 0]; 3], true);
        let w1 = app.floats(&[0.2f32, 0.1, 0.0, 0.0].repeat(3), 4, false);
        item.doc["meshes"][0]["primitives"][0]["attributes"]["JOINTS_1"] = json!(j1);
        item.doc["meshes"][0]["primitives"][0]["attributes"]["WEIGHTS_1"] = json!(w1);
        let map: Vec<usize> = item_joint_map(&item, 0, &s, &[]).unwrap().0.iter().map(|&k| f.kept_of_source[k]).collect();
        let prim = skinned_primitives(&item, 0)[0].3.clone();
        let m = move_primitive(&item, &prim, &map, &f.delta).unwrap();
        assert_eq!(m.influences, 8);
        let kept = m.weights[0].iter().filter(|&&w| w > 0.0).count();
        assert_eq!(kept, 6, "six joints carry weight: none is cut");
        assert!((m.weights[0].iter().sum::<f32>() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn frames_replace_the_source_rotation_and_must_stand_on_the_same_joints() {
        let src_binds = [translate([0.0, 0.0, 0.0]), translate([0.0, 1.0, 0.0])];
        let source = skinned(&["root", "a"], &src_binds, None);
        let rolled_binds = [translate([0.0, 0.0, 0.0]), mul(&translate([0.0, 1.0, 0.0]), &turn_z(30.0))];
        let rolled = skinned(&["root", "a"], &rolled_binds, None);
        let target = skinned(&["root", "a"], &rolled_binds, None);
        let (src, frames, tgt) = (Skel::read(&source, 0, "s").unwrap(), Skel::read(&rolled, 0, "f").unwrap(), Skel::read(&target, 0, "t").unwrap());
        frames_check(&src, &frames).unwrap();
        let with = fit(&src, &tgt, Some(&frames)).unwrap();
        assert!(max_diff(&with.delta[1], &identity()) < 1e-6, "the target only carries the roll of its import: no move");
        let without = fit(&src, &tgt, None).unwrap();
        assert!(max_diff(&without.delta[1], &identity()) > 0.1, "without the frames the roll reads as a pose");
        let moved = skinned(&["root", "a"], &[translate([0.0, 0.0, 0.0]), translate([0.0, 1.01, 0.0])], None);
        assert!(frames_check(&src, &Skel::read(&moved, 0, "m").unwrap()).is_err());
    }

    #[test]
    fn the_character_json_numbers_survive_the_round_trip() {
        let text = r#"{"baseColorFactor":[0.2792120575904846,0.14435914158821106,0.09291389584541321,1]}"#;
        let v: Value = serde_json::from_str(text).unwrap();
        let back: Value = serde_json::from_str(&serde_json::to_string(&v).unwrap()).unwrap();
        assert_eq!(v["baseColorFactor"][2].as_f64().unwrap(), "0.09291389584541321".parse::<f64>().unwrap());
        assert_eq!(v, back);
    }

    #[test]
    fn an_item_made_on_another_rest_is_refused() {
        let src_binds = [translate([0.0, 0.0, 0.0]), translate([0.0, 1.0, 0.0])];
        let source = skinned(&["root", "a"], &src_binds, None);
        let src = Skel::read(&source, 0, "s").unwrap();
        let p = [[0.0f32, 1.0, 0.0], [0.1, 1.0, 0.0], [0.0, 1.1, 0.0]];
        let j = [[1u16, 0, 0, 0]; 3];
        let w = [[1.0f32, 0.0, 0.0, 0.0]; 3];
        let other = skinned(&["root", "a"], &[translate([0.0, 0.0, 0.0]), translate([0.0, 1.05, 0.0])], Some((&p, &j, &w)));
        assert!(item_joint_map(&other, 0, &src, &[]).unwrap_err().contains("not made on the source's rest"));
    }

    #[test]
    fn repaint_changes_only_the_skins_primitives_and_refuses_an_unknown_name() {
        let mut doc = json!({
            "materials": [{"name": "Skin"}, {"name": "Shirt"}, {"name": "Boots"}],
            "meshes": [{"primitives": [{"material": 1}, {"material": 2}]}, {"primitives": [{"material": 1}]}],
            "nodes": [{"mesh": 0, "skin": 0}, {"mesh": 1}]
        });
        let row = repaint(&mut doc, 0, "Shirt=Skin").unwrap();
        assert_eq!(row, json!([{"from": "Shirt", "to": "Skin", "primitives": 1}]));
        assert_eq!(doc["meshes"][0]["primitives"][0]["material"], json!(0));
        assert_eq!(doc["meshes"][0]["primitives"][1]["material"], json!(2));
        assert_eq!(doc["meshes"][1]["primitives"][0]["material"], json!(1));
        assert!(repaint(&mut doc, 0, "Gloves=Skin").is_err());
        assert!(repaint(&mut doc, 0, "Boots=Nothing").is_err());
        assert!(repaint(&mut doc, 0, "Shirt=Skin").is_err());
    }
}
