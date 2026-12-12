use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::clip::{self, Clip, Track};

pub struct Channel {
    pub node: usize,
    pub path: &'static str,
    pub values: Vec<f32>,
}

pub struct Animation {
    pub name: String,
    pub times: Vec<f32>,
    pub channels: Vec<Channel>,
    pub extras: Value,
}

fn pad(buf: &mut Vec<u8>, byte: u8) {
    while !buf.len().is_multiple_of(4) {
        buf.push(byte);
    }
}

fn push_accessor(doc: &mut Value, bin: &mut Vec<u8>, values: &[f32], kind: &str, bounds: bool) -> usize {
    pad(bin, 0);
    let offset = bin.len();
    for v in values {
        bin.extend(v.to_le_bytes());
    }
    let views = doc["bufferViews"].as_array_mut().expect("bufferViews checked");
    views.push(json!({"buffer": 0, "byteOffset": offset, "byteLength": values.len() * 4}));
    let view = views.len() - 1;
    let width = match kind {
        "VEC4" => 4,
        "VEC3" => 3,
        _ => 1,
    };
    let mut accessor = json!({"bufferView": view, "componentType": 5126, "count": values.len() / width, "type": kind});
    if bounds {
        let lo = values.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        accessor["min"] = json!([lo]);
        accessor["max"] = json!([hi]);
    }
    let accessors = doc["accessors"].as_array_mut().expect("accessors checked");
    accessors.push(accessor);
    accessors.len() - 1
}

pub fn node_index(doc: &Value, name: &str) -> Option<usize> {
    doc["nodes"].as_array()?.iter().position(|n| n["name"].as_str() == Some(name))
}

pub fn morph_nodes(doc: &Value) -> Vec<(usize, Vec<String>)> {
    let mut out = Vec::new();
    for (i, node) in doc["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
        let Some(m) = node["mesh"].as_u64() else { continue };
        let mesh = &doc["meshes"][m as usize];
        let has_targets = mesh["primitives"][0]["targets"].as_array().is_some_and(|t| !t.is_empty());
        if !has_targets {
            continue;
        }
        let names = mesh["extras"]["targetNames"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        out.push((i, names));
    }
    out
}

pub fn append(bytes: &[u8], clips: &[Animation]) -> Result<Vec<u8>, String> {
    let (doc, bin) = crate::glb::chunks(bytes)?;
    let mut doc = doc;
    let mut bin = bin.to_vec();
    if doc["buffers"].as_array().is_none_or(|b| b.is_empty()) {
        return Err("the glb has no buffer".into());
    }
    for key in ["bufferViews", "accessors", "animations"] {
        if doc[key].is_null() {
            doc[key] = json!([]);
        }
    }
    for clip in clips {
        if doc["animations"].as_array().is_some_and(|a| a.iter().any(|x| x["name"].as_str() == Some(clip.name.as_str()))) {
            return Err(format!("the glb already has an animation named {}", clip.name));
        }
        let input = push_accessor(&mut doc, &mut bin, &clip.times, "SCALAR", true);
        let mut written: Vec<(usize, usize)> = Vec::new();
        let (mut samplers, mut channels) = (Vec::new(), Vec::new());
        for (k, ch) in clip.channels.iter().enumerate() {
            let same = written.iter().find(|(j, _)| clip.channels[*j].path == ch.path && clip.channels[*j].values == ch.values).map(|(_, a)| *a);
            let output = match same {
                Some(a) => a,
                None => {
                    let kind = match ch.path {
                        "rotation" => "VEC4",
                        "translation" => "VEC3",
                        _ => "SCALAR",
                    };
                    let a = push_accessor(&mut doc, &mut bin, &ch.values, kind, false);
                    written.push((k, a));
                    a
                }
            };
            channels.push(json!({"sampler": samplers.len(), "target": {"node": ch.node, "path": ch.path}}));
            samplers.push(json!({"input": input, "output": output, "interpolation": "LINEAR"}));
        }
        doc["animations"].as_array_mut().expect("animations set").push(json!({"name": clip.name, "samplers": samplers, "channels": channels, "extras": clip.extras}));
    }
    pad(&mut bin, 0);
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    let mut text = serde_json::to_vec(&doc).map_err(|e| e.to_string())?;
    pad(&mut text, b' ');
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend(0x4654_6C67u32.to_le_bytes());
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(0x4E4F_534Au32.to_le_bytes());
    out.extend(&text);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(0x004E_4942u32.to_le_bytes());
    out.extend(&bin);
    Ok(out)
}

struct MeshNode {
    node: usize,
    names: Vec<String>,
    defaults: Vec<f64>,
}

fn mesh_nodes(doc: &Value, mesh: &str) -> Vec<MeshNode> {
    let mut out = Vec::new();
    for (node, names) in morph_nodes(doc) {
        let m = &doc["meshes"][doc["nodes"][node]["mesh"].as_u64().unwrap_or(0) as usize];
        if m["name"].as_str() != Some(mesh) {
            continue;
        }
        let defaults = (0..names.len()).map(|i| m["weights"][i].as_f64().unwrap_or(0.0)).collect();
        out.push(MeshNode { node, names, defaults });
    }
    out
}

pub fn bake(bytes: &[u8], clip: &Clip, name: &str) -> Result<(Vec<u8>, Value), String> {
    let (doc, _) = crate::glb::chunks(bytes)?;
    let times = clip.frame_times();
    let rig = clip.needs_rig().then(|| crate::rig::Rig::from_doc(&doc));
    let samples: Vec<clip::Sample> = times.iter().map(|&t| clip.sample(t, rig.as_ref())).collect::<Result<_, _>>()?;
    let mut channels = Vec::new();
    let mut weight_meshes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for track in &clip.tracks {
        match track {
            Track::Rotate { bone, .. } => {
                let node = node_index(&doc, bone).ok_or(format!("the clip moves bone {bone}, which the character has no node for"))?;
                channels.push(Channel { node, path: "rotation", values: samples.iter().flat_map(|s| s.rotations[bone].map(|x| x as f32)).collect() });
            }
            Track::Move { bone, .. } => {
                let node = node_index(&doc, bone).ok_or(format!("the clip moves bone {bone}, which the character has no node for"))?;
                channels.push(Channel { node, path: "translation", values: samples.iter().flat_map(|s| s.translations[bone].map(|x| x as f32)).collect() });
            }
            Track::Weight { mesh, target, .. } => weight_meshes.entry(mesh.clone()).or_default().push(target.clone()),
            Track::Number { .. } | Track::Reach { .. } | Track::Face { .. } => {}
        }
    }
    let keyed: std::collections::BTreeSet<&String> = clip.tracks.iter().filter_map(|t| match t {
        Track::Rotate { bone, .. } => Some(bone),
        _ => None,
    }).collect();
    for bone in samples[0].rotations.keys().filter(|b| !keyed.contains(b)) {
        let node = node_index(&doc, bone).ok_or(format!("the clip's reach or face track turns bone {bone}, which the character has no node for"))?;
        channels.push(Channel { node, path: "rotation", values: samples.iter().flat_map(|s| s.rotations[bone].map(|x| x as f32)).collect() });
    }
    let mut face_nodes = Vec::new();
    if !samples[0].face.is_empty() {
        for (node, names) in morph_nodes(&doc) {
            let mesh = doc["meshes"][doc["nodes"][node]["mesh"].as_u64().unwrap_or(0) as usize]["name"].as_str().unwrap_or_default().to_string();
            if !weight_meshes.contains_key(&mesh) && names.iter().any(|n| samples[0].face.contains_key(n)) {
                face_nodes.push(mesh);
            }
        }
    }
    for mesh in face_nodes {
        weight_meshes.entry(mesh).or_default();
    }
    for (mesh, targets) in &weight_meshes {
        let nodes = mesh_nodes(&doc, mesh);
        if nodes.is_empty() {
            return Err(format!("the clip keys morph weights of mesh {mesh}, which the character has no node with morph targets for"));
        }
        for n in &nodes {
            for t in targets {
                if !n.names.contains(t) {
                    return Err(format!("the clip keys target {t} of mesh {mesh}; its targets are {}", n.names.join(", ")));
                }
            }
            let mut values = Vec::with_capacity(samples.len() * n.names.len());
            for s in &samples {
                for (k, tn) in n.names.iter().enumerate() {
                    values.push(s.weights.get(&(mesh.clone(), tn.clone())).or_else(|| s.face.get(tn)).copied().unwrap_or(n.defaults[k]) as f32);
                }
            }
            channels.push(Channel { node: n.node, path: "weights", values });
        }
    }
    let values: BTreeMap<String, Vec<f64>> = clip.tracks.iter().filter_map(|t| match t {
        Track::Number { name, .. } => Some((name.clone(), samples.iter().map(|s| s.values[name]).collect())),
        _ => None,
    }).collect();
    let extras = json!({"gazeforge_anim": {"format": clip::FORMAT, "clip": clip.to_json(), "fps": clip.fps, "values": values,
                                           "events": clip.events.iter().map(|e| json!({"t": e.t, "name": e.name})).collect::<Vec<_>>()}});
    let n_channels = channels.len();
    let out = append(bytes, &[Animation { name: name.to_string(), times: times.iter().map(|&t| t as f32).collect(), channels, extras }])?;
    let want = clip.character["glb_sha256"].as_str();
    Ok((out, json!({"frames": times.len(), "channels": n_channels, "values": values.keys().collect::<Vec<_>>(), "events": clip.events.len(),
                    "clip_character_sha256": want})))
}
