use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::clip::Clip;
use crate::humanoid;
use crate::rig::{M4, Pose, Rig, globals, inv4, mat_q, qconj, qmul, qnorm};

pub const PRESETS: [&str; 6] = ["game_engine", "game_engine_with_breast", "mixamo", "mixamo_unity", "default", "cmu_mb"];

pub struct Plan {
    pub map: BTreeMap<String, String>,
    pub presets: [Option<&'static str>; 2],
    pub legs: [Option<f64>; 2],
    pub scale: f64,
    pub space: [Option<usize>; 2],
}

pub struct Retargeted {
    pub clip: Value,
    pub skipped: Vec<String>,
}

pub fn detect(rig: &Rig) -> Option<(&'static str, BTreeMap<&'static str, String>)> {
    let mut best: Option<(&'static str, BTreeMap<&'static str, String>)> = None;
    for preset in PRESETS {
        let Some(rows) = humanoid::godot(preset) else { continue };
        let found: BTreeMap<&'static str, String> = rows.into_iter().filter(|(_, b)| rig.names.contains_key(b)).collect();
        if !humanoid::REQUIRED.iter().all(|r| found.contains_key(r)) {
            continue;
        }
        if best.as_ref().is_none_or(|(_, b)| found.len() > b.len()) {
            best = Some((preset, found));
        }
    }
    best
}

fn rest_globals(rig: &Rig) -> Vec<M4> {
    globals(&rig.nodes, &Pose::new())
}

fn position(m: &M4) -> [f64; 3] {
    [m[3], m[7], m[11]]
}

fn leg(rig: &Rig, profile: &BTreeMap<&'static str, String>) -> Option<f64> {
    let g = rest_globals(rig);
    let at = |p: &str| profile.get(p).and_then(|b| rig.names.get(b)).map(|&i| position(&g[i]));
    let mut sides = Vec::new();
    for side in ["Left", "Right"] {
        if let (Some(u), Some(l), Some(f)) = (at(&format!("{side}UpperLeg")), at(&format!("{side}LowerLeg")), at(&format!("{side}Foot"))) {
            let d = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            sides.push(d(u, l) + d(l, f));
        }
    }
    (!sides.is_empty()).then(|| sides.iter().sum::<f64>() / sides.len() as f64).filter(|x| *x > 0.0)
}

pub fn plan(from: &Rig, to: &Rig) -> Plan {
    let (a, b) = (detect(from), detect(to));
    let mut map = BTreeMap::new();
    let mut used = BTreeSet::new();
    if let (Some((_, pa)), Some((_, pb))) = (&a, &b) {
        for (profile, bone_a) in pa {
            if let Some(bone_b) = pb.get(profile)
                && used.insert(bone_b.clone())
            {
                map.insert(bone_a.clone(), bone_b.clone());
            }
        }
    }
    for name in from.names.keys() {
        if !map.contains_key(name) && to.names.contains_key(name) && used.insert(name.clone()) {
            map.insert(name.clone(), name.clone());
        }
    }
    let legs = [a.as_ref().and_then(|(_, p)| leg(from, p)), b.as_ref().and_then(|(_, p)| leg(to, p))];
    let scale = match legs {
        [Some(x), Some(y)] => y / x,
        _ => 1.0,
    };
    let space = |r: &Rig, d: &Option<(&'static str, BTreeMap<&'static str, String>)>| d.as_ref().and_then(|(_, p)| p.get("Hips")).and_then(|h| r.names.get(h)).and_then(|&i| r.nodes[i].parent);
    let space = [space(from, &a), space(to, &b)];
    Plan { map, presets: [a.map(|x| x.0), b.map(|x| x.0)], legs, scale, space }
}

fn rest_local_q(rig: &Rig, i: usize) -> [f64; 4] {
    match rig.nodes[i].matrix {
        Some(m) => mat_q(&m),
        None => qnorm(rig.nodes[i].q),
    }
}

fn linear(m: &M4) -> M4 {
    [m[0], m[1], m[2], 0.0, m[4], m[5], m[6], 0.0, m[8], m[9], m[10], 0.0, 0.0, 0.0, 0.0, 1.0]
}

fn unit(m: &M4) -> M4 {
    let mut out = linear(m);
    for c in 0..3 {
        let l = (0..3).map(|r| out[r * 4 + c] * out[r * 4 + c]).sum::<f64>().sqrt();
        if l > 0.0 {
            for r in 0..3 {
                out[r * 4 + c] /= l;
            }
        }
    }
    out
}

fn apply(m: &M4, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| m[r * 4] * v[0] + m[r * 4 + 1] * v[1] + m[r * 4 + 2] * v[2])
}

fn numbers<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let a = v.as_array().filter(|a| a.len() == N)?;
    let mut out = [0.0; N];
    for (k, x) in a.iter().enumerate() {
        out[k] = x.as_f64()?;
    }
    Some(out)
}

struct Frames {
    from: Vec<M4>,
    to: Vec<M4>,
}

impl Frames {
    fn change(&self, a: usize, b: usize) -> [f64; 4] {
        qmul(qconj(mat_q(&self.from[a])), mat_q(&self.to[b]))
    }

    fn point(&self, plan: &Plan, p: [f64; 3]) -> Result<[f64; 3], String> {
        let [Some(a), Some(b)] = plan.space else { return Ok(p.map(|x| x * plan.scale)) };
        let (oa, ob) = (position(&self.from[a]), position(&self.to[b]));
        let (ra, rb) = (unit(&self.from[a]), unit(&self.to[b]));
        let local: [f64; 3] = std::array::from_fn(|c| (0..3).map(|r| ra[r * 4 + c] * (p[r] - oa[r])).sum::<f64>() * plan.scale);
        let d = apply(&rb, local);
        Ok(std::array::from_fn(|i| ob[i] + d[i]))
    }

    fn vector(&self, a_frame: Option<usize>, b_frame: Option<usize>, v: [f64; 3], scale: f64) -> Result<[f64; 3], String> {
        let world = match a_frame {
            Some(p) => apply(&linear(&self.from[p]), v),
            None => v,
        };
        let world = world.map(|x| x * scale);
        Ok(match b_frame {
            Some(p) => apply(&inv4(&linear(&self.to[p])).ok_or("a target bone's rest matrix has no inverse")?, world),
            None => world,
        })
    }
}

pub fn morph_meshes(doc: &Value) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (node, names) in crate::clip_glb::morph_nodes(doc) {
        let mesh = doc["meshes"][doc["nodes"][node]["mesh"].as_u64().unwrap_or(0) as usize]["name"].as_str().unwrap_or_default().to_string();
        out.entry(mesh).or_default().extend(names);
    }
    out
}

pub fn keep_morphs(r: &mut Retargeted, meshes: &BTreeMap<String, BTreeSet<String>>) {
    let Some(tracks) = r.clip["tracks"].as_array_mut() else { return };
    let skipped = &mut r.skipped;
    tracks.retain(|t| {
        if t["kind"] != "weight" {
            return true;
        }
        let (mesh, target) = (t["mesh"].as_str().unwrap_or_default(), t["target"].as_str().unwrap_or_default());
        let ok = meshes.get(mesh).is_some_and(|n| n.contains(target));
        if !ok {
            skipped.push(format!("weight/{mesh}/{target}"));
        }
        ok
    });
}

pub fn retarget_docs(clip: &Value, from_doc: &Value, to_doc: &Value) -> Result<Value, String> {
    let (from, to) = (Rig::from_doc(from_doc), Rig::from_doc(to_doc));
    let plan = plan(&from, &to);
    let mut r = retarget(clip, &from, &to, &plan)?;
    keep_morphs(&mut r, &morph_meshes(to_doc));
    let renamed: BTreeMap<&String, &String> = plan.map.iter().filter(|(a, b)| a != b).collect();
    Ok(json!({"clip": r.clip, "presets": {"from": plan.presets[0], "to": plan.presets[1]}, "leg_m": {"from": plan.legs[0], "to": plan.legs[1]},
              "scale": plan.scale, "bones_mapped": plan.map.len(), "renamed": renamed, "skipped": r.skipped}))
}

pub fn retarget(clip: &Value, from: &Rig, to: &Rig, plan: &Plan) -> Result<Retargeted, String> {
    Clip::from_json(clip)?;
    let frames = Frames { from: rest_globals(from), to: rest_globals(to) };
    let pair = |name: &str| -> Option<(usize, usize, String)> {
        let b = plan.map.get(name)?;
        Some((*from.names.get(name)?, *to.names.get(b)?, b.clone()))
    };
    let mut out = clip.clone();
    if let Some(o) = out.as_object_mut() {
        o.remove("character");
    }
    let mut skipped = Vec::new();
    let mut tracks = Vec::new();
    for t in clip["tracks"].as_array().into_iter().flatten() {
        let mut t = t.clone();
        match t["kind"].as_str().unwrap_or_default() {
            "bone" => {
                let name = t["bone"].as_str().unwrap_or_default().to_string();
                let Some((a, b, nb)) = pair(&name) else {
                    skipped.push(format!("bone/{name}"));
                    continue;
                };
                let (ra, rb, c) = (rest_local_q(from, a), rest_local_q(to, b), frames.change(a, b));
                let left = qmul(rb, qconj(c));
                for k in t["keys"].as_array_mut().into_iter().flatten() {
                    let q = numbers::<4>(&k["q_local"]).ok_or("a bone key has no q_local")?;
                    k["q_local"] = json!(qnorm(qmul(qmul(left, qmul(qconj(ra), q)), c)));
                }
                t["bone"] = json!(nb);
            }
            "move" => {
                let name = t["bone"].as_str().unwrap_or_default().to_string();
                let Some((a, b, nb)) = pair(&name) else {
                    skipped.push(format!("move/{name}"));
                    continue;
                };
                let (rest_a, rest_b) = (from.nodes[a].t, to.nodes[b].t);
                for k in t["keys"].as_array_mut().into_iter().flatten() {
                    let p = numbers::<3>(&k["t_local"]).ok_or("a move key has no t_local")?;
                    let d = frames.vector(from.nodes[a].parent, to.nodes[b].parent, std::array::from_fn(|i| p[i] - rest_a[i]), plan.scale)?;
                    k["t_local"] = json!([rest_b[0] + d[0], rest_b[1] + d[1], rest_b[2] + d[2]]);
                }
                t["bone"] = json!(nb);
            }
            "reach" => {
                let end = t["chain_end"].as_str().unwrap_or_default().to_string();
                let Some((_, _, nb)) = pair(&end) else {
                    skipped.push(format!("reach/{end}"));
                    continue;
                };
                let mut lost = None;
                for k in t["keys"].as_array_mut().into_iter().flatten() {
                    let target = &mut k["target"];
                    if let Some(p) = numbers::<3>(&target["point"]) {
                        target["point"] = json!(frames.point(plan, p)?);
                    } else if let Some(bone) = target["bone"].as_str().map(str::to_string) {
                        let Some((a, b, name_b)) = pair(&bone) else {
                            lost = Some(bone);
                            break;
                        };
                        let off = numbers::<3>(&target["offset"]).unwrap_or([0.0; 3]);
                        target["bone"] = json!(name_b);
                        target["offset"] = json!(frames.vector(Some(a), Some(b), off, plan.scale)?);
                    }
                }
                if let Some(bone) = lost {
                    skipped.push(format!("reach/{end} (target bone {bone})"));
                    continue;
                }
                t["chain_end"] = json!(nb);
            }
            _ => {}
        }
        tracks.push(t);
    }
    out["tracks"] = json!(tracks);
    Clip::from_json(&out)?;
    Ok(Retargeted { clip: out, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::Clip;
    use crate::rig::Node;

    fn axis(ax: usize, deg: f64) -> [f64; 4] {
        let h = deg.to_radians() / 2.0;
        let mut q = [0.0, 0.0, 0.0, h.cos()];
        q[ax] = h.sin();
        q
    }

    fn rig(bones: &[(&str, Option<usize>, [f64; 4], [f64; 3])]) -> Rig {
        let nodes: Vec<Node> = bones.iter().map(|&(n, p, q, t)| Node { name: n.into(), parent: p, matrix: None, q, t, s: [1.0; 3] }).collect();
        let names = nodes.iter().enumerate().map(|(i, n)| (n.name.clone(), i)).collect();
        Rig { joints: (0..nodes.len()).collect(), nodes, names }
    }

    const NAMES_UE: [&str; 18] = ["root", "pelvis", "spine_01", "head", "clavicle_l", "upperarm_l", "lowerarm_l", "hand_l", "clavicle_r", "upperarm_r", "lowerarm_r", "hand_r",
                                  "thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r"];
    const NAMES_MIXAMO: [&str; 18] = ["Armature", "mixamorig:Hips", "mixamorig:Spine", "mixamorig:Head", "mixamorig:LeftShoulder", "mixamorig:LeftArm", "mixamorig:LeftForeArm",
                                      "mixamorig:LeftHand", "mixamorig:RightShoulder", "mixamorig:RightArm", "mixamorig:RightForeArm", "mixamorig:RightHand",
                                      "mixamorig:LeftUpLeg", "mixamorig:LeftLeg", "mixamorig:LeftFoot", "mixamorig:RightUpLeg", "mixamorig:RightLeg", "mixamorig:RightFoot"];
    const PARENT: [Option<usize>; 18] = [None, Some(0), Some(1), Some(2), Some(2), Some(4), Some(5), Some(6), Some(2), Some(8), Some(9), Some(10), Some(1), Some(12), Some(13), Some(1), Some(15), Some(16)];

    fn body(names: &[&'static str; 18], roll: f64, size: f64) -> Rig {
        let t = |k: usize| -> [f64; 3] {
            let x = [0.0, 0.0, 0.0, 0.1, 0.05, 0.12, 0.25, 0.22, -0.05, -0.12, -0.25, -0.22, 0.09, 0.0, 0.0, -0.09, 0.0, 0.0][k];
            let y = [0.0, 0.95, 0.15, 0.45, 0.35, 0.02, 0.0, 0.0, 0.35, 0.02, 0.0, 0.0, -0.05, -0.43, -0.42, -0.05, -0.43, -0.42][k];
            [x * size, y * size, 0.01 * k as f64 * size]
        };
        let bones: Vec<(&str, Option<usize>, [f64; 4], [f64; 3])> = (0..18)
            .map(|k| (names[k], PARENT[k], if k == 0 { [0.0, 0.0, 0.0, 1.0] } else { qnorm(qmul(axis(k % 3, roll * k as f64), axis((k + 1) % 3, 7.0))) }, t(k)))
            .collect();
        rig(&bones)
    }

    fn clip_for(r: &Rig) -> Value {
        let n = |k: usize| r.nodes[k].name.clone();
        json!({"format": "gazeforge-anim/1", "name": "c", "fps": 30, "length": 1.0, "tracks": [
            {"kind": "bone", "bone": n(2), "keys": [{"t": 0.0, "q_local": r.nodes[2].q}, {"t": 1.0, "q_local": qnorm(qmul(r.nodes[2].q, axis(0, 25.0))), "ease": "cubic", "handles": [0.2, 0.0, 0.7, 1.0]}]},
            {"kind": "bone", "bone": n(5), "keys": [{"t": 0.0, "q_local": qnorm(qmul(r.nodes[5].q, axis(2, -40.0)))}, {"t": 1.0, "q_local": qnorm(qmul(r.nodes[5].q, axis(1, 30.0)))}]},
            {"kind": "bone", "bone": n(6), "keys": [{"t": 0.5, "q_local": qnorm(qmul(r.nodes[6].q, axis(0, 60.0)))}]},
            {"kind": "move", "bone": n(1), "keys": [{"t": 0.0, "t_local": r.nodes[1].t}, {"t": 1.0, "t_local": [r.nodes[1].t[0] + 0.1, r.nodes[1].t[1] - 0.2, r.nodes[1].t[2]]}]},
            {"kind": "reach", "chain_end": n(11), "keys": [{"t": 0.0, "target": {"bone": n(3), "offset": [0.05, 0.1, 0.02]}, "swivel": 10}, {"t": 1.0, "target": {"point": [0.3, 1.2, 0.2]}}]},
            {"kind": "value", "name": "stow", "keys": [{"t": 0.0, "v": 0.0}, {"t": 1.0, "v": 1.0}]}
        ], "events": [{"t": 0.5, "name": "step"}]})
    }

    fn close(a: &Value, b: &Value, tol: f64) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() <= tol,
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| close(p, q, tol)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w, tol))),
            _ => a == b,
        }
    }

    fn world_rotations(r: &Rig, clip: &Value, t: f64) -> Vec<[f64; 4]> {
        let mut body = clip.clone();
        body["tracks"].as_array_mut().unwrap().retain(|t| t["kind"] != "reach");
        let s = Clip::from_json(&body).unwrap().sample(t, None).unwrap();
        let mut pose = Pose::new();
        for (name, q) in &s.rotations {
            pose.entry(r.names[name]).or_default().q = Some(*q);
        }
        globals(&r.nodes, &pose).iter().map(mat_q).collect()
    }

    fn qdist(a: [f64; 4], b: [f64; 4]) -> f64 {
        let d = a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>().abs();
        (1.0 - d.min(1.0)).max(0.0)
    }

    #[test]
    fn a_clip_on_its_own_character_comes_back_the_same() {
        let a = body(&NAMES_UE, 11.0, 1.0);
        let clip = clip_for(&a);
        let p = plan(&a, &a);
        assert_eq!(p.presets, [Some("game_engine"), Some("game_engine")]);
        assert!((p.scale - 1.0).abs() < 1e-15);
        let r = retarget(&clip, &a, &a, &p).unwrap();
        assert!(r.skipped.is_empty(), "{:?}", r.skipped);
        assert!(close(&r.clip, &clip, 1e-12), "{}\n{}", r.clip, clip);
    }

    #[test]
    fn every_mapped_bone_gets_the_same_world_rotation_change_on_another_rig() {
        let a = body(&NAMES_UE, 11.0, 1.0);
        let b = body(&NAMES_MIXAMO, -23.0, 1.3);
        let clip = clip_for(&a);
        let p = plan(&a, &b);
        assert_eq!(p.presets, [Some("game_engine"), Some("mixamo")]);
        assert!((p.scale - 1.3).abs() < 1e-12, "scale {}", p.scale);
        let r = retarget(&clip, &a, &b, &p).unwrap();
        assert!(r.skipped.is_empty(), "{:?}", r.skipped);
        let (ra, rb) = (rest_globals(&a).iter().map(mat_q).collect::<Vec<_>>(), rest_globals(&b).iter().map(mat_q).collect::<Vec<_>>());
        for t in [0.0, 0.3, 0.5, 0.77, 1.0] {
            let (ga, gb) = (world_rotations(&a, &clip, t), world_rotations(&b, &r.clip, t));
            for (na, nb) in &p.map {
                let (i, j) = (a.names[na], b.names[nb]);
                let (da, db) = (qmul(ga[i], qconj(ra[i])), qmul(gb[j], qconj(rb[j])));
                assert!(qdist(da, db) < 1e-12, "{na} -> {nb} at {t}: {da:?} vs {db:?}");
            }
        }
        let mv = r.clip["tracks"].as_array().unwrap().iter().find(|t| t["kind"] == "move").unwrap();
        let k = numbers::<3>(&mv["keys"][1]["t_local"]).unwrap();
        let rest = b.nodes[1].t;
        assert!((k[0] - rest[0] - 0.13).abs() < 1e-12 && (k[1] - rest[1] + 0.26).abs() < 1e-12, "{k:?}");
        let reach = r.clip["tracks"].as_array().unwrap().iter().find(|t| t["kind"] == "reach").unwrap();
        assert_eq!(reach["chain_end"], "mixamorig:RightHand");
        assert_eq!(reach["keys"][0]["target"]["bone"], "mixamorig:Head");
        let ga = rest_globals(&a);
        let gb = rest_globals(&b);
        let wa = apply(&linear(&ga[3]), [0.05, 0.1, 0.02]);
        let wb = apply(&linear(&gb[b.names["mixamorig:Head"]]), numbers::<3>(&reach["keys"][0]["target"]["offset"]).unwrap());
        for c in 0..3 {
            assert!((wb[c] - 1.3 * wa[c]).abs() < 1e-12, "{wa:?} {wb:?}");
        }
        assert!(close(&reach["keys"][1]["target"]["point"], &json!([0.39, 1.56, 0.26]), 1e-12));
        assert_eq!(r.clip["events"], clip["events"]);
    }

    #[test]
    fn a_scene_point_moves_with_the_space_the_hips_move_in() {
        let a = body(&NAMES_UE, 11.0, 1.0);
        let mut b = body(&NAMES_MIXAMO, -23.0, 1.3);
        b.nodes[0].q = axis(1, 180.0);
        b.nodes[0].t = [1.0, 0.0, 2.0];
        let p = plan(&a, &b);
        assert_eq!(p.space, [Some(0), Some(0)]);
        let r = retarget(&clip_for(&a), &a, &b, &p).unwrap();
        let reach = r.clip["tracks"].as_array().unwrap().iter().find(|t| t["kind"] == "reach").unwrap();
        assert!(close(&reach["keys"][1]["target"]["point"], &json!([0.61, 1.56, 1.74]), 1e-12), "{}", reach["keys"][1]["target"]["point"]);
    }

    #[test]
    fn bones_the_other_rig_lacks_are_reported_not_guessed() {
        let a = body(&NAMES_UE, 11.0, 1.0);
        let mut few = body(&NAMES_UE, 0.0, 1.0);
        let gone = few.names.remove("lowerarm_l").unwrap();
        few.nodes[gone].name = "forearm_left".into();
        let p = plan(&a, &few);
        let r = retarget(&clip_for(&a), &a, &few, &p).unwrap();
        assert_eq!(r.skipped, vec!["bone/lowerarm_l".to_string()]);
    }

    #[test]
    fn the_rest_change_uses_rotation_only_under_a_scaled_armature() {
        let mut scaled = body(&NAMES_UE, 11.0, 1.0);
        scaled.nodes[0].s = [0.01; 3];
        scaled.nodes[0].q = axis(0, 90.0);
        for n in scaled.nodes.iter_mut().skip(1) {
            n.t = n.t.map(|x| x * 100.0);
        }
        let mut turned = body(&NAMES_UE, 11.0, 1.0);
        turned.nodes[0].q = axis(0, 90.0);
        let b = body(&NAMES_MIXAMO, -23.0, 1.3);
        let bones = |v: &Value| -> Vec<Value> { v["tracks"].as_array().unwrap().iter().filter(|t| t["kind"] == "bone").cloned().collect() };
        let plain = retarget(&clip_for(&turned), &turned, &b, &plan(&turned, &b)).unwrap();
        let p = plan(&scaled, &b);
        assert!((p.scale - 1.3).abs() < 1e-12, "the leg is measured in world units: {}", p.scale);
        let r = retarget(&clip_for(&scaled), &scaled, &b, &p).unwrap();
        assert!(close(&json!(bones(&r.clip)), &json!(bones(&plain.clip)), 1e-12));
    }
}
