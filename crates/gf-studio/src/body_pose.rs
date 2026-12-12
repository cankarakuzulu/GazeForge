use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use gf_io::gltf::{chunks, read_indices, read_plain, read_vec3};
use rayon::prelude::*;
use serde_json::Value;

use crate::world::ExtraMaterial;

pub use gf_geom::rig::{IDENTITY, M4, Node, Pose, col_to_row, euler_q, mul4, q_euler, q_euler_near, qconj, qmul, qnorm};

pub fn view(p: [f64; 3], turned: bool) -> [f64; 3] {
    let p = if turned { [-p[0], p[1], -p[2]] } else { p };
    [p[0], -p[2], p[1]]
}

pub type Morph = (Vec<[f32; 3]>, Vec<[f32; 3]>);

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
    pub mesh_name: String,
    pub target_names: Vec<String>,
    pub defaults: Vec<f64>,
    pub morphs: Vec<Morph>,
    morph_src: Vec<(Option<u64>, Option<u64>)>,
}

pub struct Skin {
    pub joints: Vec<usize>,
    pub ibm: Vec<M4>,
}

pub struct Character {
    pub name: String,
    pub sha256: String,
    pub bytes: Arc<Vec<u8>>,
    pub nodes: Vec<Node>,
    pub by_name: BTreeMap<String, usize>,
    pub rig: gf_geom::rig::Rig,
    pub reach_ends: Vec<String>,
    pub joint_names: Vec<String>,
    pub parts: Vec<Part>,
    pub skins: Vec<Skin>,
    pub joints: BTreeSet<usize>,
    pub animations: Vec<String>,
    pub meshes_all: usize,
    pub turned: bool,
    pub problems: Vec<String>,
    pub morph_all: BTreeMap<String, Vec<String>>,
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

impl Part {
    pub fn morphed(&self, weights: &[f64]) -> (Vec<f32>, Vec<f32>) {
        let mut pos: Vec<f64> = self.positions.iter().map(|&x| x as f64).collect();
        let mut nor: Vec<f64> = self.normals.iter().map(|&x| x as f64).collect();
        for ((dp, dn), &w) in self.morphs.iter().zip(weights) {
            if w == 0.0 {
                continue;
            }
            for (v, d) in dp.iter().enumerate() {
                for c in 0..3 {
                    pos[v * 3 + c] += w * d[c] as f64;
                }
            }
            if nor.len() == dn.len() * 3 {
                for (v, d) in dn.iter().enumerate() {
                    for c in 0..3 {
                        nor[v * 3 + c] += w * d[c] as f64;
                    }
                }
            }
        }
        (pos.into_iter().map(|x| x as f32).collect(), nor.into_iter().map(|x| x as f32).collect())
    }
}

impl Character {
    pub fn load(path: &str) -> Result<Character, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let (doc, bin) = chunks(&bytes)?;
        let rig = gf_geom::rig::Rig::from_doc(&doc);
        let nodes = rig.nodes.clone();
        let by_name = rig.names.clone();
        let raw_nodes = doc["nodes"].as_array().cloned().unwrap_or_default();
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
                let m = &doc["meshes"][mesh as usize];
                let morph_src: Vec<(Option<u64>, Option<u64>)> = prim["targets"].as_array().into_iter().flatten().map(|t| (t["POSITION"].as_u64(), t["NORMAL"].as_u64())).collect();
                let names: Vec<String> = m["extras"]["targetNames"].as_array().map(|a| a.iter().map(|v| v.as_str().unwrap_or_default().to_string()).collect()).unwrap_or_default();
                let target_names = if names.len() == morph_src.len() { names } else { (0..morph_src.len()).map(|k| format!("target_{k}")).collect() };
                let defaults = (0..morph_src.len()).map(|k| m["weights"][k].as_f64().unwrap_or(0.0)).collect();
                let mesh_name = m["name"].as_str().unwrap_or_default().to_string();
                parts.push(Part { name, skin, positions, normals, indices, corner_uvs, sets, material, colour, mesh_name, target_names, defaults, morphs: Vec::new(), morph_src });
            }
        }
        let keep = finest_lods(&parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>());
        let mut parts: Vec<Part> = parts.into_iter().enumerate().filter(|(k, _)| keep.contains(k)).map(|(_, p)| p).collect();
        for p in &mut parts {
            let n = p.positions.len() / 3;
            for (pos, nor) in std::mem::take(&mut p.morph_src) {
                let dp = match pos {
                    Some(a) => read_vec3(&doc, bin, a)?,
                    None => vec![[0.0; 3]; n],
                };
                let dn = match nor {
                    Some(a) => read_vec3(&doc, bin, a)?,
                    None => Vec::new(),
                };
                if dp.len() != n || (!dn.is_empty() && dn.len() != n) {
                    return Err(format!("{path}: a morph target of {} has {} positions for {n} vertices", p.name, dp.len()));
                }
                p.morphs.push((dp, dn));
            }
        }
        if parts.is_empty() {
            return Err(crate::i18n::tr("pose.error.no_skin").to_string());
        }
        let joints: BTreeSet<usize> = skins.iter().flat_map(|s| s.joints.iter().copied()).collect();
        let animations = doc["animations"].as_array().into_iter().flatten().enumerate().map(|(i, a)| a["name"].as_str().map_or_else(|| format!("animation {i}"), str::to_string)).collect();
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |f| f.to_string_lossy().to_string());
        let joint_names: Vec<String> = rig.names.iter().filter(|(_, i)| rig.joints.contains(i)).map(|(n, _)| n.clone()).collect();
        let ends: Vec<String> = joint_names.iter().filter(|n| gf_geom::rig::chain_to(&rig.nodes, &rig.joints, rig.names[*n]).is_some()).cloned().collect();
        let first: Vec<String> = ["hand_l", "hand_r", "foot_l", "foot_r"].iter().map(|s| s.to_string()).filter(|n| ends.contains(n)).collect();
        let reach_ends = [first.clone(), ends.into_iter().filter(|n| !first.contains(n)).collect()].concat();
        let morph_all = gf_geom::clip_glb::morph_nodes(&doc)
            .into_iter()
            .filter_map(|(n, names)| {
                let mesh = &doc["meshes"][doc["nodes"][n]["mesh"].as_u64()? as usize];
                let count = mesh["primitives"][0]["targets"].as_array()?.len();
                let names = if names.len() == count { names } else { (0..count).map(|k| format!("target_{k}")).collect() };
                Some((mesh["name"].as_str().filter(|x| !x.is_empty())?.to_string(), names))
            })
            .collect();
        let mut c = Character { name, sha256: sha256_hex(&bytes), bytes: Arc::new(bytes.clone()), nodes, by_name, rig, reach_ends, joint_names, parts, skins, joints, animations, meshes_all, turned: false, problems, morph_all };
        let g = c.globals(&Pose::new());
        if let (Some(&ball), Some(&foot)) = (c.by_name.get("ball_l"), c.by_name.get("foot_l")) {
            c.turned = g[ball][11] - g[foot][11] < 0.0;
        }
        Ok(c)
    }

    pub fn globals(&self, pose: &Pose) -> Vec<M4> {
        gf_geom::rig::globals(&self.nodes, pose)
    }

    pub fn morph_meshes(&self) -> BTreeMap<String, Vec<String>> {
        self.morph_all.clone()
    }

    pub fn skin(&self, g: &[M4], weights: &[Vec<f64>]) -> Vec<(Vec<f32>, Vec<f32>)> {
        let turned = self.turned;
        self.parts
            .par_iter()
            .enumerate()
            .map(|(k, p)| {
                let morphed = weights.get(k).filter(|w| w.iter().any(|x| *x != 0.0)).map(|w| p.morphed(w));
                let (positions, normals) = morphed.as_ref().map_or((&p.positions, &p.normals), |(a, b)| (a, b));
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
                    let x = [positions[v * 3] as f64, positions[v * 3 + 1] as f64, positions[v * 3 + 2] as f64];
                    let w: [f64; 3] = std::array::from_fn(|r| (acc[r * 4] * x[0] + acc[r * 4 + 1] * x[1] + acc[r * 4 + 2] * x[2] + acc[r * 4 + 3]) / tot);
                    let q = view(w, turned);
                    po.copy_from_slice(&[q[0] as f32, q[1] as f32, q[2] as f32]);
                    if normals.len() == n * 3 {
                        let a = [normals[v * 3] as f64, normals[v * 3 + 1] as f64, normals[v * 3 + 2] as f64];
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
