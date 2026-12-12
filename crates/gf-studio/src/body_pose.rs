use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use gf_io::gltf::{chunks, read_indices, read_plain};
use rayon::prelude::*;
use serde_json::Value;

use crate::world::ExtraMaterial;

pub type M4 = [f64; 16];

const IDENTITY: M4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
const D2R: f64 = std::f64::consts::PI / 180.0;

pub fn qmul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz]
}

pub fn qconj(q: [f64; 4]) -> [f64; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

pub fn qnorm(q: [f64; 4]) -> [f64; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let l = if l == 0.0 { 1.0 } else { l };
    q.map(|x| x / l)
}

fn axis_q(axis: usize, deg: f64) -> [f64; 4] {
    let h = deg * D2R / 2.0;
    let mut q = [0.0, 0.0, 0.0, h.cos()];
    q[axis] = h.sin();
    q
}

pub fn euler_q(d: [f64; 3]) -> [f64; 4] {
    qmul(qmul(axis_q(0, d[0]), axis_q(1, d[1])), axis_q(2, d[2]))
}

fn qmat3(q: [f64; 4]) -> [f64; 9] {
    let [x, y, z, w] = q;
    [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w), 2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w), 2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)]
}

fn wrap(a: f64) -> f64 {
    let x = ((a + 180.0) % 360.0 + 360.0) % 360.0 - 180.0;
    if x == -180.0 { 180.0 } else { x }
}

pub fn q_euler(q: [f64; 4]) -> [f64; 3] {
    let m = qmat3(qnorm(q));
    let sy = m[2].clamp(-1.0, 1.0);
    let c = m[0].hypot(m[1]);
    let y = sy.atan2(c);
    let (x, z) = if c > 1e-9 { ((-m[5]).atan2(m[8]), (-m[1]).atan2(m[0])) } else { (m[7].atan2(m[4]), 0.0) };
    [wrap(x / D2R), wrap(y / D2R), wrap(z / D2R)]
}

pub fn q_euler_near(q: [f64; 4], prev: [f64; 3]) -> [f64; 3] {
    let a = q_euler(q);
    let b = [wrap(a[0] + 180.0), wrap(180.0 - a[1]), wrap(a[2] + 180.0)];
    let gap = |d: &[f64; 3]| (0..3).map(|k| wrap(d[k] - prev[k]).abs()).sum::<f64>();
    if gap(&b) < gap(&a) { b } else { a }
}

fn mat4(q: [f64; 4], t: [f64; 3], s: [f64; 3]) -> M4 {
    let r = qmat3(q);
    let mut m = [0.0; 16];
    for i in 0..3 {
        for j in 0..3 {
            m[i * 4 + j] = r[i * 3 + j] * s[j];
        }
        m[i * 4 + 3] = t[i];
    }
    m[15] = 1.0;
    m
}

pub fn mul4(a: &M4, b: &M4) -> M4 {
    let mut m = [0.0; 16];
    for i in 0..4 {
        for j in 0..4 {
            m[i * 4 + j] = (0..4).map(|k| a[i * 4 + k] * b[k * 4 + j]).sum();
        }
    }
    m
}

fn col_to_row(c: &[f64]) -> M4 {
    std::array::from_fn(|k| c[(k % 4) * 4 + k / 4])
}

pub fn view(p: [f64; 3], turned: bool) -> [f64; 3] {
    let p = if turned { [-p[0], p[1], -p[2]] } else { p };
    [p[0], -p[2], p[1]]
}

pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub matrix: Option<M4>,
    pub q: [f64; 4],
    pub t: [f64; 3],
    pub s: [f64; 3],
}

pub struct Part {
    pub name: String,
    pub skin: usize,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
    pub corner_uvs: Vec<f32>,
    pub sets: Vec<(Vec<u16>, Vec<f32>)>,
    pub material: Option<ExtraMaterial>,
    pub colour: [f32; 3],
}

pub struct Skin {
    pub joints: Vec<usize>,
    pub ibm: Vec<M4>,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Override {
    pub q: Option<[f64; 4]>,
    pub t: Option<[f64; 3]>,
}

pub type Pose = BTreeMap<usize, Override>;

pub struct Character {
    pub name: String,
    pub sha256: String,
    pub bytes: Arc<Vec<u8>>,
    pub nodes: Vec<Node>,
    pub by_name: BTreeMap<String, usize>,
    pub parts: Vec<Part>,
    pub skins: Vec<Skin>,
    pub joints: BTreeSet<usize>,
    pub animations: Vec<String>,
    pub meshes_all: usize,
    pub turned: bool,
    pub problems: Vec<String>,
}

fn f64s(v: &Value, n: usize) -> Option<Vec<f64>> {
    let a = v.as_array().filter(|a| a.len() == n)?;
    a.iter().map(Value::as_f64).collect()
}

fn decode_image(doc: &Value, bin: &[u8], texture: u64) -> Result<(usize, usize, Vec<u8>), String> {
    let image = doc["textures"][texture as usize]["source"].as_u64().ok_or("a texture has no image source")?;
    let img = &doc["images"][image as usize];
    let view = img["bufferView"].as_u64().ok_or("an image is not embedded in the glb")?;
    let v = &doc["bufferViews"][view as usize];
    let start = v["byteOffset"].as_u64().unwrap_or(0) as usize;
    let bytes = bin.get(start..start + v["byteLength"].as_u64().unwrap_or(0) as usize).ok_or("an image runs past the binary chunk")?;
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { gf_io::png::decode_rgba(bytes) } else { gf_io::jpeg::decode_rgba(bytes) }
}

fn weights(doc: &Value, bin: &[u8], index: u64) -> Result<Vec<f32>, String> {
    let a = &doc["accessors"][index as usize];
    let raw = read_plain(doc, bin, index)?;
    let scale = match (a["componentType"].as_u64(), a["normalized"].as_bool()) {
        (Some(5121), Some(true)) => 255.0,
        (Some(5123), Some(true)) => 65535.0,
        _ => 1.0,
    };
    Ok(raw.into_iter().map(|x| x / scale).collect())
}

fn sha256_hex(bytes: &[u8]) -> String {
    gf_core::hash::sha256_hex(bytes)
}

pub fn finest_lods(names: &[&str]) -> BTreeSet<usize> {
    let mut best: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for (k, name) in names.iter().enumerate() {
        let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let rest = &name[..name.len() - digits];
        let (base, lod) = match (digits > 0 && rest.to_ascii_lowercase().ends_with("lod"), name[name.len() - digits..].parse::<u64>()) {
            (true, Ok(lod)) => {
                let b = &rest[..rest.len() - 3];
                (b.strip_suffix(['_', '.']).unwrap_or(b).to_string(), lod)
            }
            _ => (format!("#{k}"), 0),
        };
        if best.get(&base).is_none_or(|was| lod < was.1) {
            best.insert(base, (k, lod));
        }
    }
    best.values().map(|v| v.0).collect()
}

impl Character {
    pub fn load(path: &str) -> Result<Character, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let (doc, bin) = chunks(&bytes)?;
        let raw_nodes = doc["nodes"].as_array().cloned().unwrap_or_default();
        let mut parent = vec![None; raw_nodes.len()];
        for (i, n) in raw_nodes.iter().enumerate() {
            for c in n["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                if let Some(p) = parent.get_mut(c as usize) {
                    *p = Some(i);
                }
            }
        }
        let nodes: Vec<Node> = raw_nodes
            .iter()
            .enumerate()
            .map(|(i, n)| Node {
                name: n["name"].as_str().unwrap_or_default().to_string(),
                parent: parent[i],
                matrix: f64s(&n["matrix"], 16).map(|m| col_to_row(&m)),
                q: f64s(&n["rotation"], 4).map_or([0.0, 0.0, 0.0, 1.0], |v| [v[0], v[1], v[2], v[3]]),
                t: f64s(&n["translation"], 3).map_or([0.0; 3], |v| [v[0], v[1], v[2]]),
                s: f64s(&n["scale"], 3).map_or([1.0; 3], |v| [v[0], v[1], v[2]]),
            })
            .collect();
        let mut by_name = BTreeMap::new();
        let mut twice = BTreeSet::new();
        for (i, n) in nodes.iter().enumerate() {
            if !n.name.is_empty() && by_name.insert(n.name.clone(), i).is_some() {
                twice.insert(n.name.clone());
            }
        }
        for n in &twice {
            by_name.remove(n);
        }
        let mut skins = Vec::new();
        for s in doc["skins"].as_array().into_iter().flatten() {
            let joints: Vec<usize> = s["joints"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|j| j as usize).collect();
            let ibm = match s["inverseBindMatrices"].as_u64() {
                Some(a) => read_plain(&doc, bin, a)?.chunks_exact(16).map(|c| col_to_row(&c.iter().map(|&x| x as f64).collect::<Vec<_>>())).collect(),
                None => vec![IDENTITY; joints.len()],
            };
            if ibm.len() != joints.len() {
                return Err(format!("{path}: a skin has {} joints and {} inverse bind matrices", joints.len(), ibm.len()));
            }
            skins.push(Skin { joints, ibm });
        }
        let mut textures: BTreeMap<(u64, [u64; 3]), Result<ExtraMaterial, String>> = BTreeMap::new();
        let mut parts = Vec::new();
        let mut problems = Vec::new();
        let mut meshes_all = 0;
        for (ni, n) in raw_nodes.iter().enumerate() {
            let Some(mesh) = n["mesh"].as_u64() else { continue };
            let Some(skin) = n["skin"].as_u64().map(|s| s as usize).filter(|s| *s < skins.len()) else { continue };
            let prims = doc["meshes"][mesh as usize]["primitives"].as_array().map_or(0, Vec::len);
            for (pi, prim) in doc["meshes"][mesh as usize]["primitives"].as_array().into_iter().flatten().enumerate() {
                meshes_all += 1;
                if prim["mode"].as_u64().unwrap_or(4) != 4 {
                    continue;
                }
                let at = &prim["attributes"];
                let Some(pos) = at["POSITION"].as_u64() else { continue };
                let positions = read_plain(&doc, bin, pos)?;
                let count = positions.len() / 3;
                let normals = match at["NORMAL"].as_u64() {
                    Some(a) => read_plain(&doc, bin, a)?,
                    None => Vec::new(),
                };
                let indices = match prim["indices"].as_u64() {
                    Some(a) => read_indices(&doc, bin, a)?,
                    None => (0..count as u32).collect(),
                };
                let mut sets = Vec::new();
                for k in 0.. {
                    let (Some(j), Some(w)) = (at[format!("JOINTS_{k}")].as_u64(), at[format!("WEIGHTS_{k}")].as_u64()) else { break };
                    let js: Vec<u16> = read_plain(&doc, bin, j)?.into_iter().map(|x| x as u16).collect();
                    sets.push((js, weights(&doc, bin, w)?));
                }
                if sets.is_empty() {
                    continue;
                }
                let uv = match at["TEXCOORD_0"].as_u64() {
                    Some(a) => read_plain(&doc, bin, a)?,
                    None => Vec::new(),
                };
                let corner_uvs: Vec<f32> = if uv.len() == count * 2 { indices.iter().flat_map(|&i| [uv[i as usize * 2], uv[i as usize * 2 + 1]]).collect() } else { Vec::new() };
                let mat = &doc["materials"][prim["material"].as_u64().unwrap_or(u64::MAX) as usize];
                let cut = if mat["alphaMode"] == "MASK" { mat["alphaCutoff"].as_f64().unwrap_or(0.5) as f32 } else { 0.0 };
                let factor: [f64; 3] = f64s(&mat["pbrMetallicRoughness"]["baseColorFactor"], 4).map_or([0.75, 0.72, 0.7], |f| [f[0], f[1], f[2]]);
                let srgb = factor.map(|f| f.clamp(0.0, 1.0).powf(1.0 / 2.2));
                let colour = srgb.map(|c| c as f32);
                let material = match mat["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64() {
                    Some(t) if !corner_uvs.is_empty() => {
                        let tinted = f64s(&mat["pbrMetallicRoughness"]["baseColorFactor"], 4).is_some();
                        let key = (t, if tinted { srgb.map(|c| (c * 1e6) as u64) } else { [1_000_000; 3] });
                        let r = textures.entry(key).or_insert_with(|| {
                            decode_image(&doc, bin, t).map(|(w, h, mut rgba)| {
                                if tinted && srgb.iter().any(|c| (c - 1.0).abs() > 1e-9) {
                                    for px in rgba.chunks_exact_mut(4) {
                                        for c in 0..3 {
                                            px[c] = (px[c] as f64 * srgb[c]).round().clamp(0.0, 255.0) as u8;
                                        }
                                    }
                                }
                                ExtraMaterial { width: w, height: h, rgba: Arc::new(rgba), roughness: 0.7, cut: 0.0, repeat: false }
                            })
                        });
                        match r {
                            Ok(m) => Some(ExtraMaterial { cut, ..m.clone() }),
                            Err(e) => {
                                problems.push(format!("texture {t}: {e}"));
                                None
                            }
                        }
                    }
                    _ => None,
                };
                let stem = n["name"].as_str().filter(|x| !x.is_empty()).or(doc["meshes"][mesh as usize]["name"].as_str().filter(|x| !x.is_empty())).unwrap_or("mesh");
                let name = if prims > 1 { format!("{stem}.{pi}") } else { stem.to_string() };
                let _ = ni;
                parts.push(Part { name, skin, positions, normals, indices, corner_uvs, sets, material, colour });
            }
        }
        let keep = finest_lods(&parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
        let parts: Vec<Part> = parts.into_iter().enumerate().filter(|(k, _)| keep.contains(k)).map(|(_, p)| p).collect();
        if parts.is_empty() {
            return Err(crate::i18n::tr("pose.error.no_skin").to_string());
        }
        let joints: BTreeSet<usize> = skins.iter().flat_map(|s| s.joints.iter().copied()).collect();
        let animations = doc["animations"].as_array().into_iter().flatten().enumerate().map(|(i, a)| a["name"].as_str().map_or_else(|| format!("animation {i}"), str::to_string)).collect();
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |f| f.to_string_lossy().to_string());
        let mut c = Character { name, sha256: sha256_hex(&bytes), bytes: Arc::new(bytes.clone()), nodes, by_name, parts, skins, joints, animations, meshes_all, turned: false, problems };
        let g = c.globals(&Pose::new());
        if let (Some(&ball), Some(&foot)) = (c.by_name.get("ball_l"), c.by_name.get("foot_l")) {
            c.turned = g[ball][11] - g[foot][11] < 0.0;
        }
        Ok(c)
    }

    pub fn local(&self, i: usize, pose: &Pose) -> M4 {
        let n = &self.nodes[i];
        if let Some(m) = n.matrix {
            return m;
        }
        let o = pose.get(&i).copied().unwrap_or_default();
        mat4(o.q.unwrap_or(n.q), o.t.unwrap_or(n.t), n.s)
    }

    pub fn globals(&self, pose: &Pose) -> Vec<M4> {
        let mut out: Vec<Option<M4>> = vec![None; self.nodes.len()];
        for i in 0..self.nodes.len() {
            let mut chain = vec![i];
            while let Some(p) = self.nodes[*chain.last().unwrap()].parent.filter(|p| out[*p].is_none()) {
                chain.push(p);
            }
            for &k in chain.iter().rev() {
                if out[k].is_some() {
                    continue;
                }
                let l = self.local(k, pose);
                out[k] = Some(match self.nodes[k].parent {
                    Some(p) => mul4(&out[p].expect("parent before child"), &l),
                    None => l,
                });
            }
        }
        out.into_iter().map(|m| m.expect("every node")).collect()
    }

    pub fn skin(&self, g: &[M4]) -> Vec<(Vec<f32>, Vec<f32>)> {
        let turned = self.turned;
        self.parts
            .par_iter()
            .map(|p| {
                let sk = &self.skins[p.skin];
                let s: Vec<M4> = sk.joints.iter().zip(&sk.ibm).map(|(&j, ibm)| mul4(&g[j], ibm)).collect();
                let n = p.positions.len() / 3;
                let mut pos = vec![0.0f32; n * 3];
                let mut nor = vec![0.0f32; n * 3];
                pos.par_chunks_mut(3).zip(nor.par_chunks_mut(3)).enumerate().for_each(|(v, (po, no))| {
                    let mut acc = [0.0f64; 12];
                    let mut tot = 0.0;
                    for (js, ws) in &p.sets {
                        for c in 0..4 {
                            let w = ws.get(v * 4 + c).copied().unwrap_or(0.0) as f64;
                            if w <= 0.0 {
                                continue;
                            }
                            let Some(m) = s.get(js[v * 4 + c] as usize) else { continue };
                            for e in 0..12 {
                                acc[e] += w * m[e];
                            }
                            tot += w;
                        }
                    }
                    if tot <= 0.0 {
                        acc = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
                        tot = 1.0;
                    }
                    let x = [p.positions[v * 3] as f64, p.positions[v * 3 + 1] as f64, p.positions[v * 3 + 2] as f64];
                    let w: [f64; 3] = std::array::from_fn(|r| (acc[r * 4] * x[0] + acc[r * 4 + 1] * x[1] + acc[r * 4 + 2] * x[2] + acc[r * 4 + 3]) / tot);
                    let q = view(w, turned);
                    po.copy_from_slice(&[q[0] as f32, q[1] as f32, q[2] as f32]);
                    if p.normals.len() == n * 3 {
                        let a = [p.normals[v * 3] as f64, p.normals[v * 3 + 1] as f64, p.normals[v * 3 + 2] as f64];
                        let k: [f64; 3] = std::array::from_fn(|r| acc[r * 4] * a[0] + acc[r * 4 + 1] * a[1] + acc[r * 4 + 2] * a[2]);
                        let l = (k[0] * k[0] + k[1] * k[1] + k[2] * k[2]).sqrt().max(1e-12);
                        let q = view([k[0] / l, k[1] / l, k[2] / l], turned);
                        no.copy_from_slice(&[q[0] as f32, q[1] as f32, q[2] as f32]);
                    }
                });
                (pos, nor)
            })
            .collect()
    }

    pub fn bone_names(&self) -> Vec<String> {
        self.joints.iter().filter(|&&j| self.nodes[j].matrix.is_none() && self.by_name.contains_key(&self.nodes[j].name)).map(|&j| self.nodes[j].name.clone()).collect()
    }

    pub fn segments(&self, g: &[M4], only: Option<usize>) -> Vec<[f64; 3]> {
        let at = |i: usize| view([g[i][3], g[i][7], g[i][11]], self.turned);
        let mut out = Vec::new();
        for &j in &self.joints {
            if only.is_some_and(|o| o != j) {
                continue;
            }
            if let Some(p) = self.nodes[j].parent.filter(|p| self.joints.contains(p)) {
                out.push(at(p));
                out.push(at(j));
            } else if only.is_some() {
                let a = at(j);
                out.push([a[0] - 0.01, a[1], a[2]]);
                out.push([a[0] + 0.01, a[1], a[2]]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finest_lod_per_base_name_as_the_designer_picks() {
        let names = ["Body_LOD1", "Body_LOD0", "Jacket.LOD2", "Jacket.LOD1", "Hands", "BootsLOD3", "Mesh.0", "Mesh.1"];
        let keep = finest_lods(&names);
        assert_eq!(keep, [1, 3, 4, 5, 6, 7].into_iter().collect());
    }

    #[test]
    fn euler_round_trip_matches_the_designer_order() {
        let d = [30.0, -45.0, 12.5];
        let back = q_euler(euler_q(d));
        for k in 0..3 {
            assert!((back[k] - d[k]).abs() < 1e-9, "{back:?}");
        }
    }
}
