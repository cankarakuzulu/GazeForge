use std::collections::BTreeMap;

use gf_geom::clip::{self, Clip, Ease, Key, Track};
use serde_json::{Value, json};

use super::Options;
use super::pose::{BonePose, Pose};

const FLOAT: u64 = 5126;

fn hash(bytes: &[u8]) -> String {
    gf_core::hash::sha256_hex(bytes)
}

pub fn read_clip(path: &str) -> Result<Clip, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    Clip::from_json(&v).map_err(|e| format!("{path}: {e}"))
}

pub fn sample_pose(sample: &clip::Sample) -> Pose {
    let mut pose = Pose::default();
    for (bone, q) in &sample.rotations {
        pose.bones.entry(bone.clone()).or_insert_with(BonePose::default).rotation = Some(*q);
    }
    for (bone, t) in &sample.translations {
        pose.bones.entry(bone.clone()).or_insert_with(BonePose::default).translation = Some(*t);
    }
    pose
}

fn number(opts: &Options, key: &str, command: &str) -> Result<Option<f64>, String> {
    opts.get(key).map(|s| s.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or(format!("{command}: --{key} is not a number ({s})"))).transpose()
}

pub fn sample_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-sample", &[&["clip", "t", "out", "character"]])?;
    let path = opts.get("clip").ok_or("anim-sample needs --clip CLIP.json")?;
    let t = number(opts, "t", "anim-sample")?.ok_or("anim-sample needs --t SECONDS")?;
    let clip = read_clip(path)?;
    let rig = match opts.get("character") {
        Some(c) => {
            let bytes = std::fs::read(c).map_err(|e| format!("{c}: {e}"))?;
            Some(gf_geom::rig::Rig::from_doc(&gf_geom::glb::chunks(&bytes)?.0))
        }
        None => None,
    };
    let s = clip.sample(t, rig.as_ref())?;
    let pose = sample_pose(&s).to_json(clip.character["glb_sha256"].as_str());
    if let Some(out) = opts.get("out") {
        std::fs::write(out, serde_json::to_string_pretty(&pose).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    }
    let weights: Vec<Value> = s.weights.iter().map(|((m, k), v)| json!({"mesh": m, "target": k, "v": v})).collect();
    Ok(json!({"ok": true, "command": "anim-sample", "clip": path, "t": t, "length": clip.length, "pose": pose, "weights": weights, "values": s.values, "face": s.face,
              "out": opts.get("out")}))
}

pub fn edit_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-edit", &[&["clip", "ops", "out"]])?;
    let ops_path = opts.get("ops").ok_or("anim-edit needs --ops OPS.json")?;
    let out = opts.get("out").ok_or("anim-edit needs --out CLIP.json")?;
    let ops: Value = serde_json::from_str(&std::fs::read_to_string(ops_path).map_err(|e| format!("{ops_path}: {e}"))?).map_err(|e| format!("{ops_path}: {e}"))?;
    let list = ops.as_array().ok_or("the ops file is not a JSON list")?;
    let doc = match opts.get("clip") {
        Some(p) => serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?).map_err(|e| format!("{p}: {e}"))?,
        None => gf_geom::clip_edit::empty_clip("clip", 30.0, 2.0),
    };
    edit_doc(doc, list, out)
}

pub fn edit_doc(mut doc: Value, ops: &[Value], out: &str) -> Result<Value, String> {
    for (i, op) in ops.iter().enumerate() {
        doc = gf_geom::clip_edit::apply_op(&doc, op).map_err(|e| format!("op {i}: {e}"))?;
    }
    let clip = Clip::from_json(&doc).map_err(|e| format!("the edited clip is not valid: {e}"))?;
    std::fs::write(out, serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "anim-edit", "ops": ops.len(), "tracks": clip.tracks.len(), "length": clip.length, "fps": clip.fps, "out": out}))
}


pub fn bake_clip(bytes: &[u8], clip: &Clip, name: &str) -> Result<(Vec<u8>, Value), String> {
    let (out, mut report) = gf_geom::clip_glb::bake(bytes, clip, name)?;
    let want = clip.character["glb_sha256"].as_str().map(str::to_string);
    report["character_matches_clip"] = json!(want.map(|h| h == hash(bytes)));
    Ok((out, report))
}

pub fn bake_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-bake", &[&["clip", "character", "out", "name"]])?;
    let path = opts.get("clip").ok_or("anim-bake needs --clip CLIP.json")?;
    let character = opts.get("character").ok_or("anim-bake needs --character GLB")?;
    let out = opts.get("out").ok_or("anim-bake needs --out OUT.glb")?;
    let clip = read_clip(path)?;
    let name = opts.get("name").cloned().unwrap_or_else(|| clip.name.clone());
    let bytes = std::fs::read(character).map_err(|e| format!("{character}: {e}"))?;
    let (baked, report) = bake_clip(&bytes, &clip, &name)?;
    std::fs::write(out, &baked).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "anim-bake", "clip": path, "character": character, "character_sha256": hash(&bytes), "animation": name, "out": out,
              "out_sha256": hash(&baked), "report": report}))
}

fn floats(doc: &Value, bin: &[u8], accessor: u64, what: &str) -> Result<Vec<f64>, String> {
    if doc["accessors"][accessor as usize]["componentType"].as_u64() != Some(FLOAT) {
        return Err(format!("{what}: only float accessors are read"));
    }
    Ok(gf_io::gltf::read_plain(doc, bin, accessor)?.into_iter().map(f64::from).collect())
}

pub fn import_clip(bytes: &[u8], animation: &str, fps: Option<f64>, frames: bool) -> Result<(Clip, Value), String> {
    let (doc, bin) = gf_io::gltf::chunks(bytes)?;
    let list = doc["animations"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let Some(anim) = list.iter().find(|a| a["name"].as_str() == Some(animation)) else {
        let have: Vec<&str> = list.iter().filter_map(|a| a["name"].as_str()).collect();
        return Err(format!("the glb has no animation {animation} (it has: {})", if have.is_empty() { "none".into() } else { have.join(", ") }));
    };
    if !frames && anim["extras"]["gazeforge_anim"]["clip"].is_object() {
        let c = Clip::from_json(&anim["extras"]["gazeforge_anim"]["clip"])?;
        return Ok((c, json!({"source": "keys", "ignored": []})));
    }
    let mut tracks = Vec::new();
    let mut ignored = Vec::new();
    let mut steps: Vec<f64> = Vec::new();
    let mut length: f64 = 0.0;
    let mut weight_seen: BTreeMap<String, Vec<Vec<f64>>> = BTreeMap::new();
    for (i, ch) in anim["channels"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
        let what = format!("animation {animation}, channel {i}");
        let node = ch["target"]["node"].as_u64().ok_or(format!("{what} has no node"))? as usize;
        let path = ch["target"]["path"].as_str().unwrap_or_default();
        let node_name = doc["nodes"][node]["name"].as_str().ok_or(format!("{what}: node {node} has no name, and clips name their bones"))?.to_string();
        let sampler = &anim["samplers"][ch["sampler"].as_u64().ok_or(format!("{what} has no sampler"))? as usize];
        let ease = match sampler["interpolation"].as_str().unwrap_or("LINEAR") {
            "LINEAR" => Ease::Linear,
            "STEP" => Ease::Step,
            other => return Err(format!("{what}: {other} interpolation is not read (LINEAR and STEP are)")),
        };
        let times = floats(&doc, bin, sampler["input"].as_u64().ok_or(format!("{what}: no input"))?, &what)?;
        let values = floats(&doc, bin, sampler["output"].as_u64().ok_or(format!("{what}: no output"))?, &what)?;
        if times.is_empty() || times.windows(2).any(|w| w[1] <= w[0]) || times[0] < 0.0 {
            return Err(format!("{what}: its times are empty, negative or not increasing"));
        }
        length = length.max(*times.last().unwrap());
        steps.extend(times.windows(2).map(|w| w[1] - w[0]));
        let width = values.len() / times.len();
        if width * times.len() != values.len() {
            return Err(format!("{what}: its values do not match its times"));
        }
        match path {
            "rotation" if width == 4 => {
                let keys = times.iter().zip(values.chunks_exact(4)).map(|(&t, q)| {
                    let n = q.iter().map(|x| x * x).sum::<f64>().sqrt();
                    Key { t, v: [q[0] / n, q[1] / n, q[2] / n, q[3] / n], ease }
                }).collect();
                tracks.push(Track::Rotate { bone: node_name, keys });
            }
            "translation" if width == 3 => {
                tracks.push(Track::Move { bone: node_name, keys: times.iter().zip(values.chunks_exact(3)).map(|(&t, p)| Key { t, v: [p[0], p[1], p[2]], ease }).collect() });
            }
            "weights" => {
                let m = &doc["meshes"][doc["nodes"][node]["mesh"].as_u64().ok_or(format!("{what}: a weights channel on a node with no mesh"))? as usize];
                let mesh = m["name"].as_str().ok_or(format!("{what}: the mesh has no name"))?.to_string();
                let names: Vec<String> = m["extras"]["targetNames"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
                if names.len() != width {
                    return Err(format!("{what}: mesh {mesh} names {} targets, the channel has {width}", names.len()));
                }
                let cols: Vec<Vec<f64>> = (0..width).map(|k| values.iter().skip(k).step_by(width).copied().collect()).collect();
                if let Some(prev) = weight_seen.get(&mesh) {
                    if *prev != cols {
                        return Err(format!("{what}: two nodes of mesh {mesh} carry different weights, and a clip keys a mesh by name"));
                    }
                    continue;
                }
                for (k, tn) in names.iter().enumerate() {
                    tracks.push(Track::Weight { mesh: mesh.clone(), target: tn.clone(), keys: times.iter().zip(&cols[k]).map(|(&t, &v)| Key { t, v, ease }).collect() });
                }
                weight_seen.insert(mesh, cols);
            }
            other => ignored.push(json!({"channel": i, "node": node_name, "path": other})),
        }
    }
    if tracks.is_empty() {
        return Err(format!("animation {animation} has no rotation, translation or weights channel"));
    }
    let fps = match fps {
        Some(f) => f,
        None => {
            steps.sort_by(f64::total_cmp);
            let mid = steps.get(steps.len() / 2).copied().unwrap_or(1.0 / 30.0);
            (1.0 / mid).round().clamp(1.0, 1000.0)
        }
    };
    let clip = Clip { name: animation.to_string(), fps, length: length.max(1.0 / fps), tracks, events: Vec::new(), character: json!({"glb_sha256": hash(bytes)}) };
    let checked = Clip::from_json(&clip.to_json())?;
    Ok((checked, json!({"source": "frames", "ignored": ignored})))
}

pub fn retarget_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-retarget", &[&["clip", "from", "to", "out"]])?;
    let path = opts.get("clip").ok_or("anim-retarget needs --clip CLIP.json")?;
    let from_path = opts.get("from").ok_or("anim-retarget needs --from CHARACTER.glb (the character the clip was made on)")?;
    let to_path = opts.get("to").ok_or("anim-retarget needs --to CHARACTER.glb")?;
    let out = opts.get("out").ok_or("anim-retarget needs --out CLIP.json")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let clip: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let from_bytes = std::fs::read(from_path).map_err(|e| format!("{from_path}: {e}"))?;
    let to_bytes = std::fs::read(to_path).map_err(|e| format!("{to_path}: {e}"))?;
    let from_sha = hash(&from_bytes);
    if let Some(made_on) = clip["character"]["glb_sha256"].as_str().filter(|s| *s != from_sha) {
        return Err(format!("anim-retarget: the clip was made on a character with sha256 {made_on}; --from {from_path} has {from_sha}"));
    }
    let to_doc = gf_geom::glb::chunks(&to_bytes)?.0;
    let from_rig = gf_geom::rig::Rig::from_doc(&gf_geom::glb::chunks(&from_bytes)?.0);
    let to_rig = gf_geom::rig::Rig::from_doc(&to_doc);
    let plan = gf_geom::clip_retarget::plan(&from_rig, &to_rig);
    let mut r = gf_geom::clip_retarget::retarget(&clip, &from_rig, &to_rig, &plan)?;
    gf_geom::clip_retarget::keep_morphs(&mut r, &gf_geom::clip_retarget::morph_meshes(&to_doc));
    let to_sha = hash(&to_bytes);
    r.clip["character"] = json!({"glb_sha256": to_sha});
    let checked = Clip::from_json(&r.clip)?;
    std::fs::write(out, serde_json::to_string_pretty(&r.clip).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    let renamed: BTreeMap<&String, &String> = plan.map.iter().filter(|(a, b)| a != b).collect();
    Ok(json!({"ok": true, "command": "anim-retarget", "clip": path, "from": from_path, "from_sha256": from_sha, "to": to_path, "to_sha256": to_sha, "out": out,
              "presets": {"from": plan.presets[0], "to": plan.presets[1]}, "leg_m": {"from": plan.legs[0], "to": plan.legs[1]}, "scale": plan.scale,
              "bones_mapped": plan.map.len(), "renamed": renamed, "tracks": checked.tracks.len(), "skipped": r.skipped}))
}

pub fn import_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-import", &[&["character", "animation", "out", "fps", "frames"]])?;
    let character = opts.get("character").ok_or("anim-import needs --character GLB")?;
    let animation = opts.get("animation").ok_or("anim-import needs --animation NAME")?;
    let out = opts.get("out").ok_or("anim-import needs --out CLIP.json")?;
    let frames = match opts.get("frames").map(String::as_str) {
        None | Some("off") => false,
        Some("on") => true,
        Some(other) => return Err(format!("anim-import: --frames is on or off ({other})")),
    };
    let bytes = std::fs::read(character).map_err(|e| format!("{character}: {e}"))?;
    let (clip, report) = import_clip(&bytes, animation, number(opts, "fps", "anim-import")?, frames)?;
    std::fs::write(out, serde_json::to_string_pretty(&clip.to_json()).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "anim-import", "character": character, "character_sha256": hash(&bytes), "animation": animation, "out": out,
              "tracks": clip.tracks.len(), "fps": clip.fps, "length": clip.length, "report": report}))
}
