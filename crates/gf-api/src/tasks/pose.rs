use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::Options;
use super::dress::{Glb, M4, identity, invert, mul, point};

pub const FORMAT: &str = "gazeforge-pose/1";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BonePose {
    pub rotation: Option<[f64; 4]>,
    pub translation: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
    pub bones: BTreeMap<String, BonePose>,
}

fn numbers<const N: usize>(v: &Value, what: &str) -> Result<[f64; N], String> {
    let a = v.as_array().filter(|a| a.len() == N).ok_or_else(|| format!("{what} is not {N} numbers"))?;
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{what} holds a value that is not a finite number"))?;
    }
    Ok(out)
}

impl Pose {
    pub fn from_json(v: &Value) -> Result<Pose, String> {
        if v["format"].as_str() != Some(FORMAT) {
            return Err(format!("a pose file has \"format\": \"{FORMAT}\" (found {})", v["format"]));
        }
        let bones = v["bones"].as_object().ok_or("a pose file has a \"bones\" object")?;
        let mut out = Pose::default();
        for (name, b) in bones {
            let rotation = match b.get("q_local") {
                Some(q) => {
                    let q = numbers::<4>(q, &format!("bone {name}: q_local"))?;
                    let n = q.iter().map(|x| x * x).sum::<f64>().sqrt();
                    if (n - 1.0).abs() > 1e-3 {
                        return Err(format!("bone {name}: q_local has length {n:.6}, not 1"));
                    }
                    Some(q.map(|x| x / n))
                }
                None => None,
            };
            let translation = b.get("t_local").map(|t| numbers::<3>(t, &format!("bone {name}: t_local"))).transpose()?;
            if rotation.is_none() && translation.is_none() {
                return Err(format!("bone {name} has neither q_local nor t_local"));
            }
            out.bones.insert(name.clone(), BonePose { rotation, translation });
        }
        Ok(out)
    }

    pub fn to_json(&self, glb_sha256: Option<&str>) -> Value {
        let bones: serde_json::Map<String, Value> = self.bones.iter().map(|(n, b)| {
            let mut o = serde_json::Map::new();
            if let Some(q) = b.rotation {
                o.insert("q_local".into(), json!(q));
            }
            if let Some(t) = b.translation {
                o.insert("t_local".into(), json!(t));
            }
            (n.clone(), Value::Object(o))
        }).collect();
        let mut v = json!({"format": FORMAT, "bones": bones});
        if let Some(h) = glb_sha256 {
            v["character"] = json!({"glb_sha256": h});
        }
        v
    }

    pub fn read(path: &str) -> Result<Pose, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        Pose::from_json(&v).map_err(|e| format!("{path}: {e}"))
    }
}

pub fn quat_matrix(q: [f64; 4]) -> [[f64; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

fn local(node: &Value, over: Option<&BonePose>) -> Result<M4, String> {
    if let Some(m) = node["matrix"].as_array() {
        if over.is_some() {
            return Err(format!("node {} stores a matrix; a pose sets rotation and translation, so it needs TRS", node["name"]));
        }
        let f: Vec<f64> = m.iter().filter_map(Value::as_f64).collect();
        if f.len() != 16 {
            return Err(format!("node {}: the matrix is not 16 numbers", node["name"]));
        }
        return Ok(std::array::from_fn(|i| std::array::from_fn(|j| f[j * 4 + i])));
    }
    let q = match over.and_then(|o| o.rotation) {
        Some(q) => q,
        None => node.get("rotation").map(|q| numbers::<4>(q, "a node rotation")).transpose()?.unwrap_or([0.0, 0.0, 0.0, 1.0]),
    };
    let t = match over.and_then(|o| o.translation) {
        Some(t) => t,
        None => node.get("translation").map(|t| numbers::<3>(t, "a node translation")).transpose()?.unwrap_or([0.0; 3]),
    };
    let s = node.get("scale").map(|s| numbers::<3>(s, "a node scale")).transpose()?.unwrap_or([1.0; 3]);
    let r = quat_matrix(q);
    let mut m = identity();
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * s[j];
        }
        m[i][3] = t[i];
    }
    Ok(m)
}

pub(crate) fn globals(doc: &Value, parents: &[Option<usize>], pose: Option<&Pose>) -> Result<Vec<M4>, String> {
    let nodes = doc["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let locals: Vec<M4> = nodes.iter().map(|n| local(n, pose.and_then(|p| n["name"].as_str().and_then(|k| p.bones.get(k))))).collect::<Result<_, _>>()?;
    let mut out: Vec<Option<M4>> = vec![None; nodes.len()];
    fn walk(i: usize, locals: &[M4], parents: &[Option<usize>], out: &mut [Option<M4>], depth: usize) -> Result<M4, String> {
        if let Some(m) = out[i] {
            return Ok(m);
        }
        if depth > locals.len() {
            return Err("the node hierarchy has a cycle".into());
        }
        let m = match parents[i] {
            Some(p) => mul(&walk(p, locals, parents, out, depth + 1)?, &locals[i]),
            None => locals[i],
        };
        out[i] = Some(m);
        Ok(m)
    }
    (0..nodes.len()).map(|i| walk(i, &locals, parents, &mut out, 0)).collect()
}

fn name_index(doc: &Value, pose: &Pose) -> Result<Vec<(String, usize)>, String> {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for name in pose.bones.keys() {
        let hits: Vec<usize> = doc["nodes"].as_array().into_iter().flatten().enumerate().filter(|(_, n)| n["name"].as_str() == Some(name)).map(|(i, _)| i).collect();
        match hits.len() {
            1 => found.push((name.clone(), hits[0])),
            0 => missing.push(name.clone()),
            n => return Err(format!("{n} nodes are named {name}; a pose needs unique names")),
        }
    }
    if !missing.is_empty() {
        return Err(format!("the character has no node named {}", missing.join(", ")));
    }
    Ok(found)
}

fn float_view(doc: &Value, accessor: u64, width: usize) -> Result<(usize, usize, usize), String> {
    let a = &doc["accessors"][accessor as usize];
    if a["componentType"].as_u64() != Some(5126) || a.get("sparse").is_some() {
        return Err(format!("accessor {accessor}: a pose writes plain float accessors only"));
    }
    let view = &doc["bufferViews"][a["bufferView"].as_u64().ok_or_else(|| format!("accessor {accessor} has no buffer view"))? as usize];
    let stride = view["byteStride"].as_u64().map(|s| s as usize).unwrap_or(width * 4);
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    Ok((start, stride, a["count"].as_u64().unwrap_or(0) as usize))
}

fn bake_once(written: &mut BTreeMap<u64, Vec<f64>>, accessor: u64, values: Vec<f64>, what: &str) -> Result<bool, String> {
    match written.get(&accessor) {
        None => {
            written.insert(accessor, values);
            Ok(true)
        }
        Some(prev) if prev.len() == values.len() && prev.iter().zip(&values).all(|(a, b)| (a - b).abs() <= 1e-6) => Ok(false),
        Some(_) => Err(format!("accessor {accessor}: two skinned primitives share their {what} and the pose bakes them differently")),
    }
}

fn write_floats(bin: &mut [u8], doc: &Value, accessor: u64, width: usize, values: &[f64]) -> Result<(), String> {
    let (start, stride, count) = float_view(doc, accessor, width)?;
    if values.len() != count * width {
        return Err(format!("accessor {accessor}: {} values for {count} x {width}", values.len()));
    }
    for e in 0..count {
        for c in 0..width {
            let at = start + e * stride + c * 4;
            bin.get_mut(at..at + 4).ok_or_else(|| format!("accessor {accessor} runs past the binary chunk"))?.copy_from_slice(&(values[e * width + c] as f32).to_le_bytes());
        }
    }
    Ok(())
}

fn influences(g: &Glb, prim: &Value, n: usize) -> Result<Vec<Vec<(usize, f64)>>, String> {
    let mut out = vec![Vec::new(); n];
    for set in 0.. {
        let (Some(j), Some(w)) = (prim["attributes"][format!("JOINTS_{set}")].as_u64(), prim["attributes"][format!("WEIGHTS_{set}")].as_u64()) else { break };
        let (_, jv) = g.accessor(j)?;
        let (_, wv) = g.accessor(w)?;
        if jv.len() != 4 * n || wv.len() != 4 * n {
            return Err(format!("a skinned primitive's JOINTS_{set} / WEIGHTS_{set} do not match its vertices"));
        }
        for v in 0..n {
            for k in 0..4 {
                if wv[v * 4 + k] > 0.0 {
                    out[v].push((jv[v * 4 + k] as usize, wv[v * 4 + k]));
                }
            }
        }
    }
    Ok(out)
}

fn rotate(m: &M4, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

pub fn bake(bytes: &[u8], pose: &Pose) -> Result<(Vec<u8>, Value), String> {
    let (doc, bin) = gf_io::gltf::chunks(bytes)?;
    let mut g = Glb { doc, bin: bin.to_vec() };
    let named = name_index(&g.doc, pose)?;
    let parents = g.parents();
    let posed = globals(&g.doc, &parents, Some(pose))?;
    let mut written: BTreeMap<u64, Vec<f64>> = BTreeMap::new();
    let mut moved = 0usize;
    let mut worst_move = 0.0f64;
    let mut morphs = 0usize;
    let mut new_bin = g.bin.clone();
    let mut ibm_done: BTreeMap<u64, Vec<f64>> = BTreeMap::new();
    let mut doc = g.doc.clone();
    let nodes = g.doc["nodes"].as_array().cloned().unwrap_or_default();
    for (ni, node) in nodes.iter().enumerate() {
        let (Some(mesh), Some(skin)) = (node["mesh"].as_u64(), node["skin"].as_u64()) else { continue };
        let s = &g.doc["skins"][skin as usize];
        let joints: Vec<usize> = s["joints"].as_array().ok_or("a skin has no joints")?.iter().filter_map(Value::as_u64).map(|j| j as usize).collect();
        let ia = s["inverseBindMatrices"].as_u64().ok_or("a skin has no inverse bind matrices")?;
        let (_, iv) = g.accessor(ia)?;
        let ibm: Vec<M4> = iv.chunks_exact(16).map(|c| std::array::from_fn(|i| std::array::from_fn(|j| c[j * 4 + i]))).collect();
        if ibm.len() != joints.len() {
            return Err(format!("skin {skin}: the inverse bind matrices do not match the joints"));
        }
        let mesh_inv = invert(&posed[ni])?;
        let skin_m: Vec<M4> = joints.iter().zip(&ibm).map(|(&j, b)| mul(&mesh_inv, &mul(&posed[j], b))).collect();
        let new_ibm: Vec<f64> = joints.iter().map(|&j| invert(&posed[j]).map(|m| mul(&m, &posed[ni]))).collect::<Result<Vec<_>, _>>()?
            .iter().flat_map(|m| (0..4).flat_map(move |c| (0..4).map(move |r| m[r][c]))).collect();
        if let Some(prev) = ibm_done.get(&ia) {
            if prev.iter().zip(&new_ibm).any(|(a, b)| (a - b).abs() > 1e-6) {
                return Err(format!("accessor {ia} holds the inverse bind matrices of two skins that a pose bakes differently"));
            }
        } else {
            write_floats(&mut new_bin, &g.doc, ia, 16, &new_ibm)?;
            ibm_done.insert(ia, new_ibm);
        }
        for prim in g.doc["meshes"][mesh as usize]["primitives"].as_array().cloned().unwrap_or_default() {
            let pa = prim["attributes"]["POSITION"].as_u64().ok_or("a primitive has no POSITION")?;
            if prim["targets"].as_array().is_some_and(|t| !t.is_empty()) {
                morphs += 1;
            }
            let pos = g.vecs::<3>(pa)?;
            let inf = influences(&g, &prim, pos.len())?;
            let blend = |v: usize| -> Result<M4, String> {
                let total: f64 = inf[v].iter().map(|x| x.1).sum();
                if total <= 0.0 {
                    return Err(format!("accessor {pa}: vertex {v} has no weight"));
                }
                let mut m = [[0.0; 4]; 4];
                for &(j, w) in &inf[v] {
                    let sm = skin_m.get(j).ok_or_else(|| format!("accessor {pa}: vertex {v} names joint {j} of {}", skin_m.len()))?;
                    for r in 0..4 {
                        for c in 0..4 {
                            m[r][c] += sm[r][c] * w / total;
                        }
                    }
                }
                Ok(m)
            };
            let mats: Vec<M4> = (0..pos.len()).map(blend).collect::<Result<_, _>>()?;
            let new_pos: Vec<[f64; 3]> = pos.iter().zip(&mats).map(|(p, m)| point(m, *p)).collect();
            let first = bake_once(&mut written, pa, new_pos.iter().flatten().copied().collect(), "positions")?;
            for (a, b) in pos.iter().zip(&new_pos) {
                let d = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt();
                worst_move = worst_move.max(d);
            }
            if first {
                moved += pos.len();
                write_floats(&mut new_bin, &g.doc, pa, 3, &new_pos.iter().flatten().copied().collect::<Vec<_>>())?;
            }
            let lo: Vec<f64> = (0..3).map(|i| new_pos.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min)).collect();
            let hi: Vec<f64> = (0..3).map(|i| new_pos.iter().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max)).collect();
            doc["accessors"][pa as usize]["min"] = json!(lo.iter().map(|&x| x as f32).collect::<Vec<_>>());
            doc["accessors"][pa as usize]["max"] = json!(hi.iter().map(|&x| x as f32).collect::<Vec<_>>());
            for (key, width) in [("NORMAL", 3usize), ("TANGENT", 4usize)] {
                let Some(a) = prim["attributes"][key].as_u64() else { continue };
                let (w, v) = g.accessor(a)?;
                if w != width {
                    return Err(format!("accessor {a}: {key} has {w} components"));
                }
                let mut out = Vec::with_capacity(v.len());
                for (e, m) in mats.iter().enumerate() {
                    let n = rotate(m, [v[e * w], v[e * w + 1], v[e * w + 2]]);
                    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-20);
                    out.extend(n.iter().map(|x| x / l));
                    if w == 4 {
                        out.push(v[e * w + 3]);
                    }
                }
                if bake_once(&mut written, a, out.clone(), key)? {
                    write_floats(&mut new_bin, &g.doc, a, width, &out)?;
                }
            }
        }
    }
    for (name, i) in &named {
        let b = &pose.bones[name];
        if let Some(q) = b.rotation {
            doc["nodes"][*i]["rotation"] = json!(q);
        }
        if let Some(t) = b.translation {
            doc["nodes"][*i]["translation"] = json!(t);
        }
    }
    g.bin = new_bin;
    let out = gf_io::gltf::assemble(&doc, &g.bin)?;
    Ok((out, json!({"bones_posed": named.len(), "vertices_moved": moved, "largest_move_m": worst_move, "primitives_with_morph_targets": morphs})))
}

pub fn world(bytes: &[u8], pose: &Pose) -> Result<BTreeMap<String, M4>, String> {
    let (doc, bin) = gf_io::gltf::chunks(bytes)?;
    let g = Glb { doc, bin: bin.to_vec() };
    name_index(&g.doc, pose)?;
    let posed = globals(&g.doc, &g.parents(), Some(pose))?;
    let mut out = BTreeMap::new();
    for (i, n) in g.doc["nodes"].as_array().into_iter().flatten().enumerate() {
        if let Some(name) = n["name"].as_str() {
            out.insert(name.to_string(), posed[i]);
        }
    }
    Ok(out)
}

fn hash(bytes: &[u8]) -> String {
    gf_core::hash::sha256_hex(bytes)
}

pub fn apply(opts: &Options) -> Result<Value, String> {
    super::only(opts, "pose-apply", &[&["character", "pose", "out"]])?;
    let character = opts.get("character").ok_or("pose-apply needs --character GLB")?;
    let pose_path = opts.get("pose").ok_or("pose-apply needs --pose POSE.json")?;
    let out = opts.get("out").ok_or("pose-apply needs --out OUT.glb")?;
    let bytes = std::fs::read(character).map_err(|e| format!("{character}: {e}"))?;
    let pose = Pose::read(pose_path)?;
    let (baked, report) = bake(&bytes, &pose)?;
    std::fs::write(out, &baked).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "pose-apply", "character": character, "character_sha256": hash(&bytes), "pose": pose_path, "out": out, "out_sha256": hash(&baked), "report": report}))
}

pub fn world_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "pose-world", &[&["character", "pose"]])?;
    let character = opts.get("character").ok_or("pose-world needs --character GLB")?;
    let pose_path = opts.get("pose").ok_or("pose-world needs --pose POSE.json")?;
    let bytes = std::fs::read(character).map_err(|e| format!("{character}: {e}"))?;
    let pose = Pose::read(pose_path)?;
    let w = world(&bytes, &pose)?;
    let rows: serde_json::Map<String, Value> = w.iter().map(|(k, m)| (k.clone(), json!(m))).collect();
    Ok(json!({"ok": true, "command": "pose-world", "character_sha256": hash(&bytes), "frame": "scene-global 4x4 per named node, row-major, translation in the last column, metres", "world": rows}))
}

fn three(opts: &Options, key: &str) -> Result<Option<[f64; 3]>, String> {
    let Some(text) = opts.get(key) else { return Ok(None) };
    let v: Vec<f64> = text.split(',').map(|x| x.trim().parse::<f64>().map_err(|_| format!("pose-reach: --{key} is x,y,z ({text})"))).collect::<Result<_, _>>()?;
    match v.as_slice() {
        [x, y, z] if v.iter().all(|a| a.is_finite()) => Ok(Some([*x, *y, *z])),
        _ => Err(format!("pose-reach: --{key} is x,y,z ({text})")),
    }
}

pub fn reach_command(opts: &Options) -> Result<Value, String> {
    use gf_geom::rig;
    super::only(opts, "pose-reach", &[&["character", "end", "target", "swivel", "pole", "keep-end", "pose", "out"]])?;
    let character = opts.get("character").ok_or("pose-reach needs --character GLB")?;
    let end = opts.get("end").ok_or("pose-reach needs --end BONE (the hand or foot)")?;
    let target = three(opts, "target")?.ok_or("pose-reach needs --target x,y,z (scene metres)")?;
    let swivel = match opts.get("swivel") {
        Some(s) => s.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or(format!("pose-reach: --swivel is degrees ({s})"))?,
        None => 0.0,
    };
    let keep_end = match opts.get("keep-end").map(String::as_str) {
        None | Some("off") => false,
        Some("on") => true,
        Some(other) => return Err(format!("pose-reach: --keep-end is on or off ({other})")),
    };
    let out = opts.get("out").ok_or("pose-reach needs --out POSE.json")?;
    let bytes = std::fs::read(character).map_err(|e| format!("{character}: {e}"))?;
    let (doc, _) = gf_io::gltf::chunks(&bytes)?;
    let nodes = rig::nodes(&doc);
    let names = rig::unique_names(&nodes);
    let joints = rig::skinned_joints(&doc);
    let start = match opts.get("pose") {
        Some(p) => Pose::read(p)?,
        None => Pose::default(),
    };
    let mut pose = rig::Pose::new();
    for (name, b) in &start.bones {
        let i = *names.get(name).ok_or_else(|| format!("the pose moves {name}, which the character has no single node for"))?;
        pose.insert(i, rig::Override { q: b.rotation, t: b.translation });
    }
    let e = *names.get(end.as_str()).ok_or_else(|| format!("the character has no single node named {end}"))?;
    let chain = rig::chain_to(&nodes, &joints, e).ok_or_else(|| format!("{end} has no two-bone chain of skinned joints above it"))?;
    let reach = rig::solve_two_bone(&nodes, &mut pose, chain, target, &rig::ReachOptions { pole: three(opts, "pole")?, swivel_deg: swivel, keep_end });
    let mut result = start.clone();
    for &i in &chain {
        if let Some(q) = pose.get(&i).and_then(|o| o.q) {
            result.bones.entry(nodes[i].name.clone()).or_default().rotation = Some(q);
        }
    }
    std::fs::write(out, serde_json::to_string_pretty(&result.to_json(Some(&hash(&bytes)))).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "pose-reach", "chain": chain.map(|i| nodes[i].name.clone()), "target": target, "miss_mm": reach.miss * 1000.0,
              "reachable": reach.reachable, "pole": reach.pole, "out": out}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_bone_glb() -> Vec<u8> {
        let pos: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 2.0, 0.0]];
        let joints: [[u8; 4]; 3] = [[0, 0, 0, 0], [0, 1, 0, 0], [1, 0, 0, 0]];
        let weights: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]];
        let ibm: [[f32; 16]; 2] = [
            [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.],
            [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., -1., 0., 1.],
        ];
        let mut bin = Vec::new();
        let mut views = Vec::new();
        let mut push = |bytes: Vec<u8>| {
            views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()}));
            bin.extend(bytes);
        };
        push(pos.iter().flatten().flat_map(|x| x.to_le_bytes()).collect());
        push(joints.iter().flatten().copied().collect());
        push(weights.iter().flatten().flat_map(|x| x.to_le_bytes()).collect());
        push(ibm.iter().flatten().flat_map(|x| x.to_le_bytes()).collect());
        let doc = json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": views,
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [0, 2, 0]},
                {"bufferView": 1, "componentType": 5121, "count": 3, "type": "VEC4"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC4"},
                {"bufferView": 3, "componentType": 5126, "count": 2, "type": "MAT4"}
            ],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2}}]}],
            "skins": [{"joints": [1, 2], "inverseBindMatrices": 3}],
            "nodes": [
                {"name": "body", "mesh": 0, "skin": 0},
                {"name": "a", "children": [2]},
                {"name": "b", "translation": [0, 1, 0]}
            ],
            "scenes": [{"nodes": [0, 1]}]
        });
        gf_io::gltf::assemble(&doc, &bin).unwrap()
    }

    fn quarter_z() -> Pose {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let mut p = Pose::default();
        p.bones.insert("b".into(), BonePose { rotation: Some([0.0, 0.0, h, h]), translation: None });
        p
    }

    #[test]
    fn bake_moves_the_child_bone_and_rebinds_to_the_pose() {
        let glb = two_bone_glb();
        let (out, report) = bake(&glb, &quarter_z()).unwrap();
        assert_eq!(report["vertices_moved"], 3);
        let (doc, bin) = gf_io::gltf::chunks(&out).unwrap();
        let g = Glb { doc: doc.clone(), bin: bin.to_vec() };
        let p = g.vecs::<3>(0).unwrap();
        assert!(p[0].iter().zip([0.0, 0.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{:?}", p[0]);
        assert!(p[2].iter().zip([-1.0, 1.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{:?}", p[2]);
        assert!(p[1].iter().zip([0.0, 1.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{:?}", p[1]);
        let rebaked = bake(&out, &Pose::default()).unwrap().0;
        let (_, bin2) = gf_io::gltf::chunks(&rebaked).unwrap();
        assert_eq!(bin2, bin, "with the pose baked in its nodes and bind, skinning at the stored pose moves nothing");
        assert_eq!(doc["nodes"][2]["rotation"], json!([0.0, 0.0, std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2]));
    }

    fn shared_positions_glb(second_joints: u64) -> Vec<u8> {
        let glb = two_bone_glb();
        let (doc, bin) = gf_io::gltf::chunks(&glb).unwrap();
        let mut doc = doc.clone();
        let mut bin = bin.to_vec();
        let alt: [[u8; 4]; 3] = [[1, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]];
        doc["bufferViews"].as_array_mut().unwrap().push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": 12}));
        bin.extend(alt.iter().flatten().copied());
        doc["buffers"][0]["byteLength"] = json!(bin.len());
        doc["accessors"].as_array_mut().unwrap().push(json!({"bufferView": 4, "componentType": 5121, "count": 3, "type": "VEC4"}));
        let second = json!({"attributes": {"POSITION": 0, "JOINTS_0": second_joints, "WEIGHTS_0": 2}});
        doc["meshes"][0]["primitives"].as_array_mut().unwrap().push(second);
        gf_io::gltf::assemble(&doc, &bin).unwrap()
    }

    #[test]
    fn primitives_sharing_positions_bake_once_and_refuse_a_different_skin() {
        let (_, report) = bake(&shared_positions_glb(1), &quarter_z()).unwrap();
        assert_eq!(report["vertices_moved"], 3);
        let err = bake(&shared_positions_glb(4), &quarter_z()).unwrap_err();
        assert!(err.contains("share their positions"), "{err}");
    }

    #[test]
    fn world_matches_the_parent_chain() {
        let w = world(&two_bone_glb(), &quarter_z()).unwrap();
        let b = w["b"];
        assert!((b[1][3] - 1.0).abs() < 1e-12 && (b[0][0]).abs() < 1e-12 && (b[1][0] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_pose_names_only_nodes_that_exist_and_unit_rotations() {
        let mut p = quarter_z();
        p.bones.insert("nope".into(), BonePose { rotation: Some([0.0, 0.0, 0.0, 1.0]), translation: None });
        assert!(bake(&two_bone_glb(), &p).unwrap_err().contains("no node named nope"));
        let bad = json!({"format": FORMAT, "bones": {"b": {"q_local": [0, 0, 0, 2]}}});
        assert!(Pose::from_json(&bad).unwrap_err().contains("length"));
        let round = quarter_z();
        assert_eq!(Pose::from_json(&round.to_json(None)).unwrap(), round);
    }
}
