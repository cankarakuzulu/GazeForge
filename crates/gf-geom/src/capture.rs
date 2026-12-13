use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::clip::slerp;
use crate::clip_retarget::detect;
use crate::rig::{M4, Pose, Rig, arc, globals, inv4, mat_q, qconj, qmul, qnorm};

pub const TAKE_FORMAT: &str = "gazeforge-take/1";

type V3 = [f64; 3];
type Q = [f64; 4];

pub struct Take3 {
    pub fps: f64,
    pub names: Vec<String>,
    pub frames: Vec<(u64, Vec<Option<V3>>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sole {
    pub foot: usize,
    pub influences: Vec<(usize, f64)>,
    pub rest: V3,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub min_vis: f64,
    pub twist_from_deg: f64,
    pub twist_full_deg: f64,
    pub smooth_frames: f64,
    pub ground: bool,
    pub name: String,
    pub soles: Vec<Sole>,
}

impl Default for Options {
    fn default() -> Self {
        Options { min_vis: 0.5, twist_from_deg: 5.0, twist_full_deg: 20.0, smooth_frames: 0.0, ground: false, name: "capture".into(), soles: Vec::new() }
    }
}

const SOLE_BAND_M: f64 = 0.03;

fn accessor_values(doc: &Value, bin: &[u8], index: u64, width: usize) -> Result<Vec<f64>, String> {
    let a = &doc["accessors"][index as usize];
    if a["sparse"].is_object() {
        return Err(format!("accessor {index} is sparse"));
    }
    let count = a["count"].as_u64().ok_or(format!("accessor {index} has no count"))? as usize;
    let view = &doc["bufferViews"][a["bufferView"].as_u64().ok_or(format!("accessor {index} has no buffer view"))? as usize];
    let (size, read): (usize, fn(&[u8]) -> f64) = match a["componentType"].as_u64() {
        Some(5126) => (4, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64),
        Some(5121) => (1, |b| b[0] as f64),
        Some(5123) => (2, |b| u16::from_le_bytes([b[0], b[1]]) as f64),
        other => return Err(format!("accessor {index}: component type {other:?} is not read")),
    };
    let scale = match (a["normalized"].as_bool().unwrap_or(false), size) {
        (true, 1) => 1.0 / 255.0,
        (true, 2) => 1.0 / 65535.0,
        _ => 1.0,
    };
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    let stride = view["byteStride"].as_u64().map_or(size * width, |s| s as usize);
    let mut out = Vec::with_capacity(count * width);
    for e in 0..count {
        for c in 0..width {
            let at = start + e * stride + c * size;
            out.push(read(bin.get(at..at + size).ok_or(format!("accessor {index} runs past the binary chunk"))?) * scale);
        }
    }
    Ok(out)
}

fn apply(m: &M4, p: V3) -> V3 {
    std::array::from_fn(|i| m[i * 4] * p[0] + m[i * 4 + 1] * p[1] + m[i * 4 + 2] * p[2] + m[i * 4 + 3])
}

pub fn soles_from_glb(bytes: &[u8], rig: &Rig) -> Result<Vec<Sole>, String> {
    let (doc, bin) = crate::glb::chunks(bytes)?;
    let Some((_, map)) = detect(rig) else { return Ok(Vec::new()) };
    let bone = |p: &str| map.get(p).and_then(|b| rig.names.get(b)).copied();
    let rest = globals(&rig.nodes, &Pose::new());
    let mut out = Vec::new();
    for side in ["Left", "Right"] {
        let (Some(foot), Some(_)) = (bone(&format!("{side}Foot")), bone(&format!("{side}Toes"))) else { continue };
        let under = |mut j: usize| loop {
            if j == foot {
                break true;
            }
            match rig.nodes[j].parent {
                Some(p) => j = p,
                None => break false,
            }
        };
        let mut found = Vec::new();
        for node in doc["nodes"].as_array().into_iter().flatten() {
            let (Some(mesh), Some(skin)) = (node["mesh"].as_u64(), node["skin"].as_u64()) else { continue };
            let s = &doc["skins"][skin as usize];
            let joints: Vec<usize> = s["joints"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|j| j as usize).collect();
            let Some(ia) = s["inverseBindMatrices"].as_u64() else { continue };
            let ibm: Vec<M4> = accessor_values(&doc, bin, ia, 16)?.chunks_exact(16).map(crate::rig::col_to_row).collect();
            if ibm.len() != joints.len() || joints.iter().any(|&j| j >= rest.len()) {
                return Err(format!("skin {skin}: the inverse bind matrices do not match the joints"));
            }
            let skin_m: Vec<M4> = joints.iter().zip(&ibm).map(|(&j, b)| crate::rig::mul4(&rest[j], b)).collect();
            for prim in doc["meshes"][mesh as usize]["primitives"].as_array().into_iter().flatten() {
                let at = &prim["attributes"];
                let (Some(pa), Some(ja), Some(wa)) = (at["POSITION"].as_u64(), at["JOINTS_0"].as_u64(), at["WEIGHTS_0"].as_u64()) else { continue };
                let (pos, jv, wv) = (accessor_values(&doc, bin, pa, 3)?, accessor_values(&doc, bin, ja, 4)?, accessor_values(&doc, bin, wa, 4)?);
                for v in 0..pos.len() / 3 {
                    let slots: Vec<(usize, f64)> = (0..4).map(|k| (jv[v * 4 + k] as usize, wv[v * 4 + k])).filter(|&(slot, w)| w > 0.0 && slot < joints.len()).collect();
                    let total: f64 = slots.iter().map(|x| x.1).sum();
                    if total <= 0.0 || slots.iter().filter(|x| under(joints[x.0])).map(|x| x.1).sum::<f64>() < 0.5 * total {
                        continue;
                    }
                    let p = [pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]];
                    let world = slots.iter().fold([0.0; 3], |acc, &(slot, w)| add(acc, apply(&skin_m[slot], p).map(|x| x * w / total)));
                    found.push(Sole { foot, influences: slots.iter().map(|&(slot, w)| (joints[slot], w / total)).collect(), rest: world });
                }
            }
        }
        let floor = found.iter().map(|s| s.rest[1]).fold(f64::INFINITY, f64::min);
        out.extend(found.into_iter().filter(|s| s.rest[1] <= floor + SOLE_BAND_M));
    }
    Ok(out)
}

pub fn smooth(take: &Take3, sigma_frames: f64) -> Take3 {
    if sigma_frames <= 0.0 {
        return Take3 { fps: take.fps, names: take.names.clone(), frames: take.frames.clone() };
    }
    let reach = (3.0 * sigma_frames).ceil() as i64;
    let frames = take.frames.iter().enumerate().map(|(k, (f, pts))| {
        let out = pts.iter().enumerate().map(|(i, p)| {
            p.map(|own| {
                let (mut sw, mut sd, mut sdd, mut sv, mut sdv) = (0.0, 0.0, 0.0, [0.0; 3], [0.0; 3]);
                for (g, q) in &take.frames[k.saturating_sub(reach as usize)..(k + reach as usize + 1).min(take.frames.len())] {
                    let d = *g as i64 - *f as i64;
                    if d.abs() > reach {
                        continue;
                    }
                    if let Some(v) = q[i] {
                        let (d, w) = (d as f64, (-0.5 * (d as f64 / sigma_frames).powi(2)).exp());
                        sw += w;
                        sd += w * d;
                        sdd += w * d * d;
                        for c in 0..3 {
                            sv[c] += w * v[c];
                            sdv[c] += w * d * v[c];
                        }
                    }
                }
                let det = sw * sdd - sd * sd;
                if det.abs() < 1e-9 * sw.max(1.0) {
                    return own;
                }
                std::array::from_fn(|c| (sdd * sv[c] - sd * sdv[c]) / det)
            })
        }).collect();
        (*f, out)
    }).collect();
    Take3 { fps: take.fps, names: take.names.clone(), frames }
}

pub struct Solved {
    pub clip: Value,
    pub frames: usize,
    pub skipped_frames: Vec<u64>,
    pub keys: BTreeMap<String, usize>,
    pub preset: &'static str,
    pub ground: Option<Value>,
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn mid(a: V3, b: V3) -> V3 {
    [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: V3) -> Option<V3> {
    let l = dot(a, a).sqrt();
    (l > 1e-12).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

fn rot(q: Q, v: V3) -> V3 {
    let p = qmul(qmul(q, [v[0], v[1], v[2], 0.0]), qconj(q));
    [p[0], p[1], p[2]]
}

fn position(m: &M4) -> V3 {
    [m[3], m[7], m[11]]
}

fn frame_q(a: V3, b: V3) -> Option<Q> {
    let x = norm(a)?;
    let y = norm(sub(b, x.map(|c| c * dot(b, x))))?;
    let z = cross(x, y);
    let m: M4 = [x[0], y[0], z[0], 0.0, x[1], y[1], z[1], 0.0, x[2], y[2], z[2], 0.0, 0.0, 0.0, 0.0, 1.0];
    Some(mat_q(&m))
}

fn match2(a_rest: V3, b_rest: V3, a: V3, b: V3) -> Option<Q> {
    Some(qnorm(qmul(frame_q(a, b)?, qconj(frame_q(a_rest, b_rest)?))))
}

fn swing(carried: Q, u_rest: V3, u: V3) -> Option<Q> {
    let from = norm(rot(carried, u_rest))?;
    Some(qnorm(qmul(arc(from, norm(u)?), carried)))
}

fn camera_basis(v: &Value) -> Result<[V3; 3], String> {
    let get = |k: &str| -> Result<V3, String> {
        let a = v[k].as_array().filter(|a| a.len() == 3).ok_or(format!("take camera: {k} is not 3 numbers"))?;
        Ok([a[0].as_f64().unwrap_or(f64::NAN), a[1].as_f64().unwrap_or(f64::NAN), a[2].as_f64().unwrap_or(f64::NAN)])
    };
    Ok([get("basis_x")?, get("basis_y")?, get("basis_z")?])
}

pub fn parse_take(v: &Value, min_vis: f64) -> Result<Take3, String> {
    if v["format"].as_str() != Some(TAKE_FORMAT) {
        return Err(format!("take: format is not {TAKE_FORMAT}"));
    }
    let fps = v["fps"].as_f64().filter(|f| *f > 0.0).ok_or("take: fps is missing or not above 0")?;
    let names: Vec<String> = v["points"].as_array().ok_or("take: points is not a list")?.iter().map(|n| n.as_str().map(String::from).ok_or("take: a point name is not text")).collect::<Result<_, _>>()?;
    let space = v["space"].as_str().unwrap_or("world");
    let basis = match &v["camera"] {
        Value::Null => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        c => camera_basis(c)?,
    };
    let to_world = |p: V3| -> V3 {
        let g = match space {
            "camera_cv" => [p[0], -p[1], -p[2]],
            _ => p,
        };
        std::array::from_fn(|k| basis[0][k] * g[0] + basis[1][k] * g[1] + basis[2][k] * g[2])
    };
    if !matches!(space, "world" | "camera_cv") {
        return Err(format!("take: space is world or camera_cv ({space})"));
    }
    let mut frames = Vec::new();
    for (k, fr) in v["frames"].as_array().ok_or("take: frames is not a list")?.iter().enumerate() {
        let f = fr["f"].as_u64().ok_or(format!("take: frame {k} has no f"))?;
        let Some(p3) = fr["p3"].as_array() else { continue };
        if p3.len() != names.len() {
            return Err(format!("take: frame {f} has {} 3D points for {} names", p3.len(), names.len()));
        }
        let pts = p3.iter().map(|p| {
            let a = p.as_array()?;
            let n: Vec<f64> = a.iter().map(|x| x.as_f64()).collect::<Option<_>>()?;
            let vis = n.get(3).copied().unwrap_or(1.0);
            (n.len() >= 3 && vis >= min_vis && n[..3].iter().all(|x| x.is_finite())).then(|| to_world([n[0], n[1], n[2]]))
        }).collect();
        frames.push((f, pts));
    }
    Ok(Take3 { fps, names, frames })
}

#[derive(Clone, Copy)]
enum Rule {
    Upper { child: usize, base: &'static str, mid: &'static str, end: &'static str, hinge: V3 },
    Lower { child: usize, from: &'static str, to: &'static str, hinge: V3 },
    Last { rest: V3, from: &'static str, to: &'static str, hinge: V3 },
    Frame { rest: (V3, V3), along: (&'static str, &'static str), across: (&'static str, &'static str) },
    Foot { side: usize, toes: usize, fwd: V3 },
    Toes { side: usize, fwd: V3 },
}

pub const FOOT_POINTS: [[&str; 4]; 2] = [["heel_l", "ankle_l", "toe_l", "small_toe_l"], ["heel_r", "ankle_r", "toe_r", "small_toe_r"]];
const BALL_AT: f64 = 0.73;

pub const FINGERS: [&str; 5] = ["thumb", "index", "middle", "ring", "little"];

pub const HAND_POINTS: [[[&str; 4]; 5]; 2] = [
    [["thumb1_l", "thumb2_l", "thumb3_l", "thumb4_l"], ["index1_l", "index2_l", "index3_l", "index4_l"], ["middle1_l", "middle2_l", "middle3_l", "middle4_l"],
     ["ring1_l", "ring2_l", "ring3_l", "ring4_l"], ["little1_l", "little2_l", "little3_l", "little4_l"]],
    [["thumb1_r", "thumb2_r", "thumb3_r", "thumb4_r"], ["index1_r", "index2_r", "index3_r", "index4_r"], ["middle1_r", "middle2_r", "middle3_r", "middle4_r"],
     ["ring1_r", "ring2_r", "ring3_r", "ring4_r"], ["little1_r", "little2_r", "little3_r", "little4_r"]],
];

pub fn finger_profiles(side: &str, finger: usize) -> [String; 3] {
    let f = ["Thumb", "Index", "Middle", "Ring", "Little"][finger];
    let parts = if finger == 0 { ["Metacarpal", "Proximal", "Distal"] } else { ["Proximal", "Intermediate", "Distal"] };
    parts.map(|p| format!("{side}{f}{p}"))
}

struct Bound {
    order: Vec<usize>,
    rest_world: Vec<Q>,
    rest_pos: Vec<V3>,
    profile: BTreeMap<&'static str, usize>,
    rules: BTreeMap<usize, Rule>,
    spine: Vec<usize>,
    preset: &'static str,
    body: Body,
    rest_eyes: Option<(V3, V3)>,
    soles: BTreeMap<usize, Vec<Vec<(usize, f64, V3)>>>,
    floor: f64,
}

fn upper_delta(carried: Q, (u_rest, l_rest, hinge): (V3, V3, V3), u: V3, l: V3, opts: &Options) -> Option<Q> {
    let s = swing(carried, u_rest, u)?;
    let (un, ln) = (norm(u)?, norm(l)?);
    let bend = dot(un, ln).clamp(-1.0, 1.0).acos().to_degrees();
    let w = ((bend - opts.twist_from_deg) / (opts.twist_full_deg - opts.twist_from_deg)).clamp(0.0, 1.0);
    if w <= 0.0 {
        return Some(s);
    }
    let l_rest_dot = dot(norm(l_rest)?, hinge);
    let perp = sub(ln, un.map(|x| x * dot(ln, un)));
    let (n, m) = (norm(cross(un, ln))?, norm(perp)?);
    let sin_phi = (l_rest_dot / dot(perp, perp).sqrt()).clamp(-1.0, 1.0);
    let cos_phi = (1.0 - sin_phi * sin_phi).sqrt();
    let h = [n[0] * cos_phi + m[0] * sin_phi, n[1] * cos_phi + m[1] * sin_phi, n[2] * cos_phi + m[2] * sin_phi];
    let twisted = match2(u_rest, hinge, u, h)?;
    Some(slerp(&s, &twisted, w))
}

fn lower_delta(carried: Q, l_rest: V3, hinge: V3, l: V3) -> Option<Q> {
    let axis = norm(rot(carried, hinge))?;
    let from = rot(carried, l_rest);
    let project = |v: V3| norm(sub(v, axis.map(|x| x * dot(v, axis))));
    let (a, b) = (project(from)?, project(l)?);
    let angle = dot(cross(a, b), axis).atan2(dot(a, b));
    let h = angle / 2.0;
    let hinge_q = [axis[0] * h.sin(), axis[1] * h.sin(), axis[2] * h.sin(), h.cos()];
    swing(qnorm(qmul(hinge_q, carried)), l_rest, l)
}

fn bind(rig: &Rig, given: &[Sole]) -> Result<Bound, String> {
    let (preset, map) = detect(rig).ok_or("capture solve: the rig has no humanoid map (no preset maps its bones)")?;
    let profile: BTreeMap<&'static str, usize> = map.iter().filter_map(|(p, b)| rig.names.get(b).map(|&i| (*p, i))).collect();
    let g = globals(&rig.nodes, &Pose::new());
    let rest_world: Vec<Q> = g.iter().map(mat_q).collect();
    let rest_pos: Vec<V3> = g.iter().map(position).collect();
    let mut depth = vec![0usize; rig.nodes.len()];
    for (i, d) in depth.iter_mut().enumerate() {
        let mut p = rig.nodes[i].parent;
        while let Some(x) = p {
            *d += 1;
            p = rig.nodes[x].parent;
        }
    }
    let mut order: Vec<usize> = (0..rig.nodes.len()).collect();
    order.sort_by_key(|&i| depth[i]);
    let need = |p: &str| profile.get(p).copied().ok_or(format!("capture solve: the rig maps no {p}"));
    for p in ["Hips", "LeftUpperArm", "RightUpperArm", "LeftUpperLeg", "RightUpperLeg"] {
        need(p)?;
    }
    let body = rest_body(&rest_pos, &profile)?;
    let mut rules = BTreeMap::new();
    let mut soles: BTreeMap<usize, Vec<Vec<(usize, f64, V3)>>> = BTreeMap::new();
    let mut floor = f64::INFINITY;
    for sole in given {
        let Some(local) = sole.influences.iter().map(|&(j, w)| Some((j, w, apply(&inv4(g.get(j)?)?, sole.rest)))).collect::<Option<Vec<_>>>() else {
            return Err("capture solve: a sole point names a bone the rig does not have, or one without an inverse".into());
        };
        floor = floor.min(sole.rest[1]);
        soles.entry(sole.foot).or_default().push(local);
    }
    for side in ["Left", "Right"] {
        let pick = |a: &'static str, b: &'static str| if side == "Left" { a } else { b };
        for (upper, lower, end, pts, back) in [
            ("UpperArm", "LowerArm", "Hand", [pick("shoulder_l", "shoulder_r"), pick("elbow_l", "elbow_r"), pick("wrist_l", "wrist_r")], false),
            ("UpperLeg", "LowerLeg", "Foot", [pick("hip_l", "hip_r"), pick("knee_l", "knee_r"), pick("ankle_l", "ankle_r")], true),
        ] {
            let (a, b, c) = (need(&format!("{side}{upper}"))?, need(&format!("{side}{lower}"))?, need(&format!("{side}{end}"))?);
            let toward = if back { body.forward.map(|x| -x) } else { body.forward };
            let hinge = norm(cross(sub(rest_pos[b], rest_pos[a]), toward)).ok_or(format!("capture solve: the rig's {side}{upper} points along the body's forward axis"))?;
            rules.insert(a, Rule::Upper { child: b, base: pts[0], mid: pts[1], end: pts[2], hinge });
            rules.insert(b, Rule::Lower { child: c, from: pts[1], to: pts[2], hinge });
        }
        let k = if side == "Left" { 0 } else { 1 };
        let wrist = pick("wrist_l", "wrist_r");
        let hand = need(&format!("{side}Hand"))?;
        let bones: Vec<[Option<usize>; 3]> = (0..5).map(|f| finger_profiles(side, f).map(|p| profile.get(p.as_str()).copied())).collect();
        'hand: {
            let (Some(m), Some(ix), Some(lt)) = (bones[2][0], bones[1][0], bones[4][0]) else {
                break 'hand;
            };
            let rest = (sub(rest_pos[m], rest_pos[hand]), sub(rest_pos[ix], rest_pos[lt]));
            rules.insert(hand, Rule::Frame { rest, along: (wrist, HAND_POINTS[k][2][0]), across: (HAND_POINTS[k][1][0], HAND_POINTS[k][4][0]) });
            let palm = norm(cross(rest.0, rest.1)).map(|n| if side == "Left" { n } else { n.map(|x| -x) }).ok_or(format!("capture solve: the rig's {side}Hand knuckles line up with its middle finger"))?;
            for (f, chain) in bones.iter().enumerate() {
                let p = HAND_POINTS[k][f];
                let [Some(a), Some(b), Some(c)] = *chain else { continue };
                let hinge = |i: usize, dir: V3| norm(cross(dir, palm)).ok_or(format!("capture solve: the rig's {} points out of the palm", rig.nodes[i].name));
                let last = sub(rest_pos[c], rest_pos[b]);
                rules.insert(a, Rule::Upper { child: b, base: p[0], mid: p[1], end: p[2], hinge: hinge(a, sub(rest_pos[b], rest_pos[a]))? });
                rules.insert(b, Rule::Lower { child: c, from: p[1], to: p[2], hinge: hinge(b, last)? });
                rules.insert(c, Rule::Last { rest: last, from: p[2], to: p[3], hinge: hinge(c, last)? });
            }
        }
        if let Some(&toes) = profile.get(format!("{side}Toes").as_str()) {
            let foot = need(&format!("{side}Foot"))?;
            let ahead = sub(rest_pos[toes], rest_pos[foot]);
            let fwd = norm(sub(ahead, body.up.map(|x| x * dot(ahead, body.up)))).ok_or(format!("capture solve: the rig's {side}Toes sits straight below its foot"))?;
            rules.insert(foot, Rule::Foot { side: k, toes, fwd });
            rules.insert(toes, Rule::Toes { side: k, fwd });
        }
    }
    let spine: Vec<usize> = ["Spine", "Chest", "UpperChest"].iter().filter_map(|p| profile.get(p).copied()).collect();
    let named = |names: &[&str]| names.iter().find_map(|n| rig.names.get(*n)).map(|&i| rest_pos[i]);
    let rest_eyes = match (named(&["eye_L", "eye_l", "LeftEye"]), named(&["eye_R", "eye_r", "RightEye"]), named(&["nose"])) {
        (Some(l), Some(r), Some(n)) => Some((sub(l, r), sub(n, mid(l, r)))),
        _ => None,
    };
    Ok(Bound { order, rest_world, rest_pos, profile, rules, spine, preset, body, rest_eyes, soles, floor })
}

pub(crate) struct Body {
    pub(crate) left: V3,
    pub(crate) up: V3,
    pub(crate) forward: V3,
    shoulders: V3,
}

pub(crate) fn rest_body(rest_pos: &[V3], profile: &BTreeMap<&'static str, usize>) -> Result<Body, String> {
    let p = |n: &str| rest_pos[profile[n]];
    let left = norm(sub(p("LeftUpperLeg"), p("RightUpperLeg"))).ok_or("capture solve: the rig's hips have no width")?;
    let up = norm(sub(mid(p("LeftUpperArm"), p("RightUpperArm")), mid(p("LeftUpperLeg"), p("RightUpperLeg")))).ok_or("capture solve: the rig's torso has no height")?;
    let forward = norm(cross(left, up)).ok_or("capture solve: the rig's hips line up with its torso")?;
    let shoulders = norm(sub(p("LeftUpperArm"), p("RightUpperArm"))).ok_or("capture solve: the rig's shoulders have no width")?;
    Ok(Body { left, up, forward, shoulders })
}

pub(crate) const EAR_NOSE_PITCH_DEG: f64 = 10.0;
const EYE_NOSE_PITCH_DEG: f64 = 45.0;

pub(crate) fn pitched(rest: &Body, deg: f64) -> V3 {
    let (s, c) = deg.to_radians().sin_cos();
    let down = cross(rest.left, rest.forward);
    [rest.forward[0] * c + down[0] * s, rest.forward[1] * c + down[1] * s, rest.forward[2] * c + down[2] * s]
}

fn head_delta(pt: &dyn Fn(&str) -> Option<V3>, rest: &Body, rest_eyes: Option<(V3, V3)>) -> Option<Q> {
    let nose = pt("nose")?;
    if let (Some(l), Some(r)) = (pt("ear_l"), pt("ear_r")) {
        return match2(rest.left, pitched(rest, EAR_NOSE_PITCH_DEG), sub(l, r), sub(nose, mid(l, r)));
    }
    let (l, r) = (pt("eye_l")?, pt("eye_r")?);
    let (left_rest, fwd_rest) = rest_eyes.unwrap_or((rest.left, pitched(rest, EYE_NOSE_PITCH_DEG)));
    match2(left_rest, fwd_rest, sub(l, r), sub(nose, mid(l, r)))
}

fn foot_points(pt: &dyn Fn(&str) -> Option<V3>, side: usize) -> Option<(V3, V3, V3)> {
    let [heel, ankle, toe, small] = FOOT_POINTS[side];
    let (h, a, t) = (pt(heel)?, pt(ankle)?, pt(toe)?);
    let tip = pt(small).map_or(t, |s| mid(t, s));
    Some((h, sub(a, h), sub(tip, h)))
}

fn foot_calibration(take: &Take3, index: &BTreeMap<&str, usize>, side: usize) -> Option<(f64, f64)> {
    let (mut angles, mut lengths) = (Vec::new(), Vec::new());
    for (_, pts) in &take.frames {
        let pt = |n: &str| index.get(n).and_then(|&i| pts[i]);
        if let Some((_, u, t)) = foot_points(&pt, side) {
            let (un, tn) = (norm(u)?, norm(t)?);
            angles.push(dot(un, tn).clamp(-1.0, 1.0).acos());
            lengths.push(dot(t, t).sqrt());
        }
    }
    Some((median(angles)?, median(lengths)?))
}

fn foot_rest(fwd: V3, up: V3, alpha: f64) -> (V3, V3) {
    let along = add(fwd.map(|x| x * alpha.cos()), up.map(|x| x * alpha.sin()));
    (along, cross(along, fwd))
}

pub fn solve(rig: &Rig, take: &Take3, opts: &Options) -> Result<Solved, String> {
    let smoothed = smooth(take, opts.smooth_frames);
    let take = &smoothed;
    let b = bind(rig, &opts.soles)?;
    let rest = &b.body;
    let index: BTreeMap<&str, usize> = take.names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let mut keys: BTreeMap<usize, Vec<(f64, Q)>> = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut solved_frames = 0usize;
    let feet = [foot_calibration(take, &index, 0), foot_calibration(take, &index, 1)];
    for (f, pts) in &take.frames {
        let pt = |n: &str| index.get(n).and_then(|&i| pts[i]);
        let (Some(hl), Some(hr), Some(sl), Some(sr)) = (pt("hip_l"), pt("hip_r"), pt("shoulder_l"), pt("shoulder_r")) else {
            skipped.push(*f);
            continue;
        };
        let up = sub(mid(sl, sr), mid(hl, hr));
        let (Some(d_hips), Some(d_chest)) = (match2(rest.left, rest.up, sub(hl, hr), up), match2(rest.shoulders, rest.up, sub(sl, sr), up)) else {
            skipped.push(*f);
            continue;
        };
        solved_frames += 1;
        let mut direct: BTreeMap<usize, Q> = BTreeMap::new();
        direct.insert(b.profile["Hips"], d_hips);
        let n = b.spine.len();
        for (k, &i) in b.spine.iter().enumerate() {
            direct.insert(i, slerp(&d_hips, &d_chest, (k + 1) as f64 / n as f64));
        }
        if let Some(d_head) = head_delta(&pt, rest, b.rest_eyes) {
            if let Some(&h) = b.profile.get("Head") {
                direct.insert(h, d_head);
            }
            if let Some(&nk) = b.profile.get("Neck") {
                direct.insert(nk, slerp(&d_chest, &d_head, 0.5));
            }
        }
        let mut world: Vec<Option<Q>> = vec![None; rig.nodes.len()];
        let t = *f as f64 / take.fps;
        for &i in &b.order {
            let parent = rig.nodes[i].parent;
            let pw = parent.and_then(|p| world[p]).unwrap_or([0.0, 0.0, 0.0, 1.0]);
            let carried = match parent {
                Some(p) => qnorm(qmul(pw, qconj(b.rest_world[p]))),
                None => [0.0, 0.0, 0.0, 1.0],
            };
            let delta = if let Some(d) = direct.get(&i) {
                Some(*d)
            } else {
                match b.rules.get(&i) {
                    Some(Rule::Upper { child, base, mid: m, end, hinge }) => match (pt(base), pt(m), pt(end)) {
                        (Some(a), Some(c), Some(e)) => {
                            let grand = b.rules.get(child).and_then(|r| if let Rule::Lower { child: g, .. } = r { Some(*g) } else { None });
                            grand.and_then(|g| {
                                let rest_dirs = (sub(b.rest_pos[*child], b.rest_pos[i]), sub(b.rest_pos[g], b.rest_pos[*child]), *hinge);
                                upper_delta(carried, rest_dirs, sub(c, a), sub(e, c), opts)
                            })
                        }
                        _ => None,
                    },
                    Some(Rule::Last { rest: r, from, to, hinge }) => match (pt(from), pt(to)) {
                        (Some(a), Some(c)) => lower_delta(carried, *r, *hinge, sub(c, a)),
                        _ => None,
                    },
                    Some(Rule::Frame { rest: (ra, rc), along, across }) => match (pt(along.0), pt(along.1), pt(across.0), pt(across.1)) {
                        (Some(a), Some(c), Some(x), Some(y)) => match2(*ra, *rc, sub(c, a), sub(x, y)),
                        _ => None,
                    },
                    Some(Rule::Foot { side, toes, fwd }) => match (feet[*side], foot_points(&pt, *side)) {
                        (Some((alpha, _)), Some((_, u, t))) => {
                            let (along, lateral) = foot_rest(*fwd, rest.up, alpha);
                            match2(along, lateral, u, cross(u, t))
                        }
                        _ => match (pt(FOOT_POINTS[*side][1]), pt(FOOT_POINTS[*side][2])) {
                            (Some(a), Some(c)) => swing(carried, sub(b.rest_pos[*toes], b.rest_pos[i]), sub(c, a)),
                            _ => None,
                        },
                    },
                    Some(Rule::Toes { side, fwd }) => match (feet[*side], foot_points(&pt, *side)) {
                        (Some((alpha, length)), Some((_, u, t))) => (|| {
                            let un = norm(u)?;
                            let toward = norm(cross(norm(cross(u, t))?, un))?;
                            let sole = add(un.map(|x| x * alpha.cos()), toward.map(|x| x * alpha.sin()));
                            let ball = sole.map(|x| x * BALL_AT * length);
                            lower_delta(carried, *fwd, foot_rest(*fwd, rest.up, alpha).1, sub(t, ball))
                        })(),
                        _ => None,
                    },
                    Some(Rule::Lower { child, from, to, hinge }) => match (pt(from), pt(to)) {
                        (Some(a), Some(c)) => lower_delta(carried, sub(b.rest_pos[*child], b.rest_pos[i]), *hinge, sub(c, a)),
                        _ => None,
                    },
                    None => None,
                }
            };
            let keyed = delta.is_some();
            let qw = match delta {
                Some(d) => qnorm(qmul(d, b.rest_world[i])),
                None => qnorm(qmul(carried, b.rest_world[i])),
            };
            world[i] = Some(qw);
            if keyed {
                let local = qnorm(qmul(qconj(pw), qw));
                keys.entry(i).or_default().push((t, local));
            }
        }
    }
    let mut tracks = Vec::new();
    let mut counts = BTreeMap::new();
    let mut length = 0.0f64;
    for (i, ks) in &keys {
        let mut prev: Option<Q> = None;
        let mut out = Vec::new();
        for (t, q) in ks {
            let q = match prev {
                Some(p) if dot([p[0], p[1], p[2]], [q[0], q[1], q[2]]) + p[3] * q[3] < 0.0 => q.map(|x| -x),
                _ => *q,
            };
            prev = Some(q);
            length = length.max(*t);
            out.push(json!({"t": t, "q_local": q, "ease": "linear"}));
        }
        counts.insert(rig.nodes[*i].name.clone(), out.len());
        tracks.push(json!({"kind": "bone", "bone": rig.nodes[*i].name, "keys": out}));
    }
    let length = length.max(1.0 / take.fps);
    let mut clip = json!({"format": crate::clip::FORMAT, "name": opts.name, "fps": take.fps, "length": length, "tracks": tracks, "events": []});
    let ground = if opts.ground { Some(ground(rig, &b, take, &index, &mut clip, &mut counts)?) } else { None };
    Ok(Solved { clip, frames: solved_frames, skipped_frames: skipped, keys: counts, preset: b.preset, ground })
}

const CONTACT_HEIGHT_LEGS: f64 = 0.08;
const CONTACT_SPEED_LEGS: f64 = 0.5;
const CONTACT_SPEED_WINDOW: usize = 2;
const CONTACT_GAP_FRAMES: u64 = 2;
const CONTACT_MIN_FRAMES: u64 = 3;
const CONTACT_BLEND_FRAMES: usize = 3;

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    (!v.is_empty()).then(|| v[v.len() / 2])
}

fn runs(frames: &[u64], on: &[bool]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for k in 0..frames.len() {
        if !on[k] {
            continue;
        }
        match out.last_mut() {
            Some((_, e)) if frames[k] - frames[*e] <= CONTACT_GAP_FRAMES + 1 => *e = k,
            _ => out.push((k, k)),
        }
    }
    out.retain(|(a, e)| frames[*e] - frames[*a] + 1 >= CONTACT_MIN_FRAMES);
    out
}

fn contacts(take: &Take3, index: &BTreeMap<&str, usize>, frames: &[u64]) -> (BTreeMap<&'static str, Vec<(usize, usize)>>, Value) {
    let at: BTreeMap<u64, &Vec<Option<V3>>> = take.frames.iter().map(|(f, p)| (*f, p)).collect();
    let raw = |f: u64, n: &str| index.get(n).and_then(|&i| at.get(&f).and_then(|p| p[i]));
    let mut legs = Vec::new();
    for &f in frames {
        for s in ["l", "r"] {
            if let (Some(h), Some(k), Some(a)) = (raw(f, &format!("hip_{s}")), raw(f, &format!("knee_{s}")), raw(f, &format!("ankle_{s}"))) {
                legs.push(dot(sub(k, h), sub(k, h)).sqrt() + dot(sub(a, k), sub(a, k)).sqrt());
            }
        }
    }
    let Some(leg) = median(legs) else { return (BTreeMap::new(), json!({"leg_m": null})) };
    let foot_points = ["ankle_l", "toe_l", "ankle_r", "toe_r"];
    let origin: BTreeMap<u64, V3> = frames.iter().filter_map(|&f| {
        let hips = mid(raw(f, "hip_l")?, raw(f, "hip_r")?);
        let floor = foot_points.iter().filter_map(|n| raw(f, n)).map(|p| p[1]).reduce(f64::min)?;
        Some((f, [hips[0], floor, hips[2]]))
    }).collect();
    let pt = |f: u64, n: &str| Some(sub(raw(f, n)?, *origin.get(&f)?));
    let mut out = BTreeMap::new();
    for (s, foot) in [("l", "LeftFoot"), ("r", "RightFoot")] {
        let names = [format!("ankle_{s}"), format!("toe_{s}")];
        let speed = |a: u64, b: u64| -> Option<f64> {
            let dt = (b as f64 - a as f64) / take.fps;
            names.iter().filter_map(|n| Some(dot(sub(pt(b, n)?, pt(a, n)?), sub(pt(b, n)?, pt(a, n)?)).sqrt() / dt)).reduce(f64::max)
        };
        let on: Vec<bool> = (0..frames.len()).map(|k| {
            let f = frames[k];
            let near = names.iter().filter_map(|n| pt(f, n)).map(|p| p[1]).reduce(f64::min).is_some_and(|y| y < CONTACT_HEIGHT_LEGS * leg);
            let (a, e) = (k.saturating_sub(CONTACT_SPEED_WINDOW), (k + CONTACT_SPEED_WINDOW).min(frames.len() - 1));
            near && a < e && speed(frames[a], frames[e]).is_some_and(|v| v < CONTACT_SPEED_LEGS * leg)
        }).collect();
        out.insert(foot, runs(frames, &on));
    }
    (out, json!({"leg_m": leg}))
}

fn ground(rig: &Rig, b: &Bound, take: &Take3, index: &BTreeMap<&str, usize>, clip: &mut Value, counts: &mut BTreeMap<String, usize>) -> Result<Value, String> {
    let hips = b.profile["Hips"];
    let feet: Vec<(&'static str, usize, Option<usize>)> = [("LeftFoot", "LeftToes"), ("RightFoot", "RightToes")]
        .iter()
        .filter_map(|(f, t)| b.profile.get(f).map(|&i| (*f, i, b.profile.get(t).copied())))
        .collect();
    if rig.nodes[hips].matrix.is_some() {
        return Err("capture solve: the rig's hips bone has a fixed matrix; grounding moves it".into());
    }
    let parsed = crate::clip::Clip::from_json(clip)?;
    let fps = take.fps;
    let frames: Vec<u64> = clip["tracks"].as_array().into_iter().flatten()
        .find(|t| t["bone"].as_str() == Some(rig.nodes[hips].name.as_str()))
        .and_then(|t| t["keys"].as_array())
        .map(|ks| ks.iter().filter_map(|k| k["t"].as_f64()).map(|t| (t * fps).round() as u64).collect())
        .unwrap_or_default();
    if frames.is_empty() {
        return Ok(json!({"contacts": {}, "note": "no frame was solved"}));
    }
    let (found, info) = contacts(take, index, &frames);
    let mut fk: Vec<Vec<M4>> = Vec::with_capacity(frames.len());
    for &f in &frames {
        let s = parsed.sample(f as f64 / fps, None)?;
        let pose: Pose = s.rotations.iter().filter_map(|(n, q)| rig.names.get(n).map(|&i| (i, crate::rig::Override { q: Some(*q), t: None }))).collect();
        fk.push(globals(&rig.nodes, &pose));
    }
    let n = frames.len();
    let low = |k: usize, foot: usize, toes: Option<usize>| -> f64 {
        match b.soles.get(&foot) {
            Some(points) => points.iter().map(|inf| inf.iter().map(|&(j, w, p)| w * apply(&fk[k][j], p)[1]).sum::<f64>() - b.floor).fold(f64::INFINITY, f64::min),
            None => [Some(foot), toes].into_iter().flatten().map(|i| position(&fk[k][i])[1] - b.rest_pos[i][1]).fold(f64::INFINITY, f64::min),
        }
    };
    struct Plan {
        foot: usize,
        runs: Vec<(usize, usize, V3)>,
        targets: Vec<Option<V3>>,
        floor_ankle: Vec<f64>,
        weight: Vec<f64>,
    }
    let mut plans = Vec::new();
    for (name, foot, toes) in &feet {
        let (foot, toes) = (*foot, *toes);
        let tilt = |k: usize| (position(&fk[k][foot])[1] - b.rest_pos[foot][1] - low(k, foot, toes)).max(0.0);
        let runs: Vec<(usize, usize, V3)> = found.get(name).map(Vec::as_slice).unwrap_or(&[]).iter().map(|&(a, e)| {
            let m = |c: usize| median((a..=e).map(|k| position(&fk[k][foot])[c]).collect()).unwrap_or(0.0);
            (a, e, [m(0), b.rest_pos[foot][1] + median((a..=e).map(tilt).collect()).unwrap_or(0.0), m(2)])
        }).collect();
        let at = |k: usize, p: &V3| [p[0], b.rest_pos[foot][1] + tilt(k), p[2]];
        let mut keys: Vec<(usize, Option<V3>, u8)> = Vec::new();
        let mut targets: Vec<Option<V3>> = vec![None; n];
        let mut free_from = 0usize;
        for (i, (a, e, p)) in runs.iter().enumerate() {
            let engage = a.saturating_sub(CONTACT_BLEND_FRAMES).max(free_from);
            if engage < *a {
                keys.push((engage, None, 0));
            }
            for k in *a..=*e {
                keys.push((k, Some(at(k, p)), 1));
                targets[k] = Some(at(k, p));
            }
            let room = runs.get(i + 1).map_or(n - 1, |(next, _, _)| e + (next - e) / 2);
            let release = (e + CONTACT_BLEND_FRAMES).min(room).min(n - 1);
            for t in targets.iter_mut().take(*a).skip(engage) {
                *t = Some(at(*a, p));
            }
            for t in targets.iter_mut().take(release + 1).skip(e + 1) {
                *t = Some(at(*e, p));
            }
            if release > *e {
                keys.push((release, None, 0));
                free_from = release + 1;
            }
        }
        let mut weight = vec![0.0; n];
        for pair in keys.windows(2) {
            let ((k0, _, w0), (k1, _, w1)) = (pair[0], pair[1]);
            for (k, w) in weight.iter_mut().enumerate().take(k1 + 1).skip(k0) {
                *w = w0 as f64 + (w1 as f64 - w0 as f64) * (frames[k] - frames[k0]) as f64 / (frames[k1] - frames[k0]).max(1) as f64;
            }
        }
        if let Some(&(k, _, w)) = keys.first() {
            weight[..k].fill(w as f64);
        }
        if let Some(&(k, _, w)) = keys.last() {
            weight[k..].fill(w as f64);
        }
        let floor_ankle: Vec<f64> = (0..n).map(|k| b.rest_pos[foot][1] + tilt(k)).collect();
        plans.push(Plan { foot, runs, targets, floor_ankle, weight });
    }
    let dy: Vec<f64> = (0..n).map(|k| {
        let lows: Vec<(f64, f64)> = feet.iter().zip(&plans).map(|((_, foot, toes), p)| (low(k, *foot, *toes), p.weight[k])).collect();
        let base = lows.iter().map(|l| l.0).fold(f64::INFINITY, f64::min);
        if !base.is_finite() {
            return 0.0;
        }
        let mut d = -(base + lows.iter().map(|(l, w)| w * (l - base)).fold(0.0, f64::max));
        for p in &plans {
            let (Some(calf), w) = (rig.nodes[p.foot].parent, p.weight[k]) else { continue };
            let Some(thigh) = rig.nodes[calf].parent else { continue };
            let Some(target) = p.targets[k] else { continue };
            let length = |x: usize, y: usize| dot(sub(b.rest_pos[x], b.rest_pos[y]), sub(b.rest_pos[x], b.rest_pos[y])).sqrt();
            let reach = length(calf, thigh) + length(p.foot, calf);
            let hip = position(&fk[k][thigh]);
            let flat = (hip[0] - target[0]).powi(2) + (hip[2] - target[2]).powi(2);
            if w > 0.0 && flat < reach * reach {
                let bound = target[1] + (reach * reach - flat).sqrt() - hip[1];
                if bound < d {
                    d += w * (bound - d);
                }
            }
        }
        d
    }).collect();
    let parent_inv = match rig.nodes[hips].parent {
        Some(p) => crate::rig::inv4(&globals(&rig.nodes, &Pose::new())[p]).ok_or("capture solve: the hips' parent has no inverse")?,
        None => crate::rig::IDENTITY,
    };
    let rest_t = rig.nodes[hips].t;
    let mut tracks = vec![json!({"kind": "move", "bone": rig.nodes[hips].name, "keys": frames.iter().zip(&dy).map(|(f, d)| {
        let local: V3 = std::array::from_fn(|r| rest_t[r] + parent_inv[r * 4 + 1] * d);
        json!({"t": *f as f64 / fps, "t_local": local, "ease": "linear"})
    }).collect::<Vec<_>>()})];
    counts.insert(format!("move/{}", rig.nodes[hips].name), n);
    let mut report = serde_json::Map::new();
    let mut lifts = serde_json::Map::new();
    for p in &plans {
        let name = &rig.nodes[p.foot].name;
        report.insert(name.clone(), json!(p.runs.iter().map(|(a, e, _)| [frames[*a], frames[*e]]).collect::<Vec<_>>()));
        let mut lifted = 0usize;
        let dense: Vec<(V3, f64)> = (0..n).map(|k| {
            let at = position(&fk[k][p.foot]);
            let free = [at[0], at[1] + dy[k], at[2]];
            let (mut point, mut w) = match p.targets[k] {
                Some(t) if p.weight[k] > 0.0 => (t, p.weight[k]),
                _ => (free, 0.0),
            };
            let blended: V3 = std::array::from_fn(|c| free[c] + (point[c] - free[c]) * w);
            if blended[1] < p.floor_ankle[k] - 1e-9 {
                point = [blended[0], p.floor_ankle[k], blended[2]];
                w = 1.0;
                lifted += 1;
            }
            (point, w)
        }).collect();
        if dense.iter().all(|d| d.1 == 0.0) {
            continue;
        }
        let keys: Vec<Value> = dense.iter().enumerate().map(|(k, (point, w))| {
            json!({"t": frames[k] as f64 / fps, "target": {"point": point}, "weight": w, "ease": "linear"})
        }).collect();
        counts.insert(format!("reach/{name}"), keys.len());
        lifts.insert(name.clone(), json!(lifted));
        tracks.push(json!({"kind": "reach", "chain_end": name, "keep_end": true, "keys": keys}));
    }
    if let Some(list) = clip["tracks"].as_array_mut() {
        list.extend(tracks);
    }
    let (lo, hi) = dy.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &d| (l.min(d), h.max(d)));
    Ok(json!({"contacts": report, "take": info, "hips_dy_m": [lo, hi], "floor_lifts": lifts}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::Clip;
    use crate::rig::Node;

    fn axis(ax: V3, deg: f64) -> Q {
        let a = norm(ax).unwrap();
        let h = deg.to_radians() / 2.0;
        [a[0] * h.sin(), a[1] * h.sin(), a[2] * h.sin(), h.cos()]
    }

    const BONES: [(&str, Option<usize>, V3); 22] = [
        ("Root", None, [0.0, 0.0, 0.0]),
        ("pelvis", Some(0), [0.0, 0.95, 0.0]),
        ("spine_01", Some(1), [0.0, 0.1, 0.0]),
        ("spine_02", Some(2), [0.0, 0.12, 0.0]),
        ("spine_03", Some(3), [0.0, 0.14, 0.0]),
        ("neck_01", Some(4), [0.0, 0.16, 0.0]),
        ("head", Some(5), [0.0, 0.1, 0.02]),
        ("clavicle_l", Some(4), [0.03, 0.12, 0.02]),
        ("upperarm_l", Some(7), [0.14, -0.02, -0.02]),
        ("lowerarm_l", Some(8), [0.2, -0.17, 0.0]),
        ("hand_l", Some(9), [0.19, -0.16, 0.02]),
        ("clavicle_r", Some(4), [-0.03, 0.12, 0.02]),
        ("upperarm_r", Some(11), [-0.14, -0.02, -0.02]),
        ("lowerarm_r", Some(12), [-0.2, -0.17, 0.0]),
        ("hand_r", Some(13), [-0.19, -0.16, 0.02]),
        ("thigh_l", Some(1), [0.09, -0.05, 0.0]),
        ("calf_l", Some(15), [0.0, -0.43, 0.01]),
        ("foot_l", Some(16), [0.0, -0.42, -0.03]),
        ("thigh_r", Some(1), [-0.09, -0.05, 0.0]),
        ("calf_r", Some(18), [0.0, -0.43, 0.01]),
        ("foot_r", Some(19), [0.0, -0.42, -0.03]),
        ("ball_l", Some(17), [0.0, -0.05, 0.13]),
    ];

    fn rig() -> Rig {
        let mut nodes: Vec<Node> = BONES.iter().enumerate().map(|(k, &(n, p, t))| {
            let q = if k == 0 { [0.0, 0.0, 0.0, 1.0] } else { qnorm(axis([(k % 3) as f64 + 0.3, 1.0, (k % 5) as f64 - 2.0], 4.0 * k as f64)) };
            Node { name: n.into(), parent: p, matrix: None, q, t, s: [1.0; 3] }
        }).collect();
        nodes.push(Node { name: "ball_r".into(), parent: Some(20), matrix: None, q: [0.0, 0.0, 0.0, 1.0], t: [0.0, -0.05, 0.13], s: [1.0; 3] });
        for (name, t) in [("eye_L", [0.032, 0.06, 0.08]), ("eye_R", [-0.032, 0.06, 0.08]), ("nose", [0.0, 0.02, 0.11])] {
            nodes.push(Node { name: name.into(), parent: Some(6), matrix: None, q: [0.0, 0.0, 0.0, 1.0], t, s: [1.0; 3] });
        }
        let rw: Vec<Q> = globals(&nodes, &Pose::new()).iter().map(mat_q).collect();
        let mut fixed = nodes.clone();
        for (i, n) in fixed.iter_mut().enumerate() {
            let pw = n.parent.map(|p| rw[p]).unwrap_or([0.0, 0.0, 0.0, 1.0]);
            let extra = [[0.0, -0.05, 0.13], [0.032, 0.06, 0.08], [-0.032, 0.06, 0.08], [0.0, 0.02, 0.11]];
            n.t = rot(qconj(pw), BONES.get(i).map(|b| b.2).unwrap_or_else(|| extra[i - BONES.len()]));
        }
        let names = fixed.iter().enumerate().map(|(i, n)| (n.name.clone(), i)).collect();
        Rig { joints: (0..fixed.len()).collect(), nodes: fixed, names }
    }

    fn posed(r: &Rig, pose: &BTreeMap<&str, Q>) -> (Vec<V3>, Vec<Q>) {
        let mut p = Pose::new();
        for (n, q) in pose {
            let i = r.names[*n];
            p.insert(i, crate::rig::Override { q: Some(qnorm(qmul(r.nodes[i].q, *q))), t: None });
        }
        let g = globals(&r.nodes, &p);
        (g.iter().map(position).collect(), g.iter().map(mat_q).collect())
    }

    fn take_from(r: &Rig, frames: &[Vec<V3>], swap: bool) -> Take3 {
        let pick = |n: &str| -> &str {
            match n {
                "hip_l" => "thigh_l", "hip_r" => "thigh_r", "knee_l" => "calf_l", "knee_r" => "calf_r", "ankle_l" => "foot_l", "ankle_r" => "foot_r",
                "toe_l" => "ball_l", "toe_r" => "ball_r", "shoulder_l" => "upperarm_l", "shoulder_r" => "upperarm_r", "elbow_l" => "lowerarm_l",
                "elbow_r" => "lowerarm_r", "wrist_l" => "hand_l", "eye_l" => "eye_L", "eye_r" => "eye_R", "nose" => "nose", _ => "hand_r",
            }
        };
        let names: Vec<String> = ["hip_l", "hip_r", "knee_l", "knee_r", "ankle_l", "ankle_r", "toe_l", "toe_r", "shoulder_l", "shoulder_r", "elbow_l", "elbow_r", "wrist_l", "wrist_r",
                                  "eye_l", "eye_r", "nose"]
            .iter().map(|s| s.to_string()).collect();
        let frames = frames.iter().enumerate().map(|(f, pos)| {
            (f as u64, names.iter().map(|n| {
                let n = if swap { if n.ends_with("_l") { n.replace("_l", "_r") } else { n.replace("_r", "_l") } } else { n.clone() };
                Some(pos[r.names[pick(&n)]])
            }).collect())
        }).collect();
        Take3 { fps: 30.0, names, frames }
    }

    fn angle(a: Q, b: Q) -> f64 {
        let d = qmul(qconj(a), b);
        2.0 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().atan2(d[3].abs()).to_degrees()
    }

    fn world_after(r: &Rig, clip: &Value, t: f64) -> Vec<Q> {
        let c = Clip::from_json(clip).unwrap();
        let s = c.sample(t, None).unwrap();
        let mut p = Pose::new();
        for (bone, q) in &s.rotations {
            p.insert(r.names[bone], crate::rig::Override { q: Some(*q), t: None });
        }
        globals(&r.nodes, &p).iter().map(mat_q).collect()
    }

    fn limb_pose(k: f64) -> BTreeMap<&'static str, Q> {
        let r = rig();
        let g = globals(&r.nodes, &Pose::new());
        let at = |bone: &str| position(&g[r.names[bone]]);
        let local = |bone: &str, world: V3| rot(qconj(mat_q(&g[r.names[bone]])), norm(world).unwrap());
        let elbow_l = local("lowerarm_l", cross(sub(at("lowerarm_l"), at("upperarm_l")), [0.0, 0.0, 1.0]));
        let knee_r = local("calf_r", cross(sub(at("calf_r"), at("thigh_r")), [0.0, 0.0, -1.0]));
        BTreeMap::from([
            ("pelvis", axis([0.0, 1.0, 0.0], 30.0 * k)),
            ("upperarm_l", axis([0.4, -1.0, 0.7], 50.0 * k)),
            ("lowerarm_l", axis(elbow_l, 35.0 + 40.0 * k)),
            ("thigh_r", axis([1.0, 0.2, -0.3], -45.0 * k)),
            ("calf_r", axis(knee_r, 30.0 + 50.0 * k)),
            ("head", axis([0.3, 1.0, -0.4], 35.0 * k)),
        ])
    }

    #[test]
    fn a_limb_pose_on_hinged_elbows_and_knees_comes_back_from_its_joint_points() {
        let r = rig();
        let poses: Vec<BTreeMap<&str, Q>> = (0..4).map(|k| limb_pose(k as f64 / 3.0)).collect();
        let frames: Vec<Vec<V3>> = poses.iter().map(|p| posed(&r, p).0).collect();
        let knee_only = posed(&r, &BTreeMap::from([("calf_r", limb_pose(0.0)["calf_r"])])).0;
        assert!(knee_only[r.names["foot_r"]][2] < posed(&r, &BTreeMap::new()).0[r.names["foot_r"]][2] - 0.05, "the test's knee must bend the foot backward");
        let solved = solve(&r, &take_from(&r, &frames, false), &Options::default()).unwrap();
        assert_eq!(solved.preset, "game_engine");
        assert_eq!(solved.frames, 4);
        for (k, pose) in poses.iter().enumerate() {
            let want = posed(&r, pose).1;
            let got = world_after(&r, &solved.clip, k as f64 / 30.0);
            for bone in ["pelvis", "upperarm_l", "lowerarm_l", "thigh_r", "calf_r", "head"] {
                let i = r.names[bone];
                assert!(angle(want[i], got[i]) < 1e-6, "frame {k} {bone}: {} degrees", angle(want[i], got[i]));
            }
        }
    }

    const DIGITS: [(&str, V3, V3); 5] = [
        ("thumb", [0.02, -0.03, 0.04], [0.3, -0.5, 0.6]),
        ("index", [0.07, -0.07, 0.03], [0.6, -0.6, 0.05]),
        ("middle", [0.075, -0.075, 0.0], [0.6, -0.62, 0.0]),
        ("ring", [0.07, -0.07, -0.02], [0.58, -0.6, -0.05]),
        ("pinky", [0.06, -0.06, -0.04], [0.55, -0.6, -0.1]),
    ];

    fn hand_rig() -> Rig {
        let mut nodes = rig().nodes;
        let mut add = |name: String, parent: usize, world_offset: V3, k: usize| {
            let rw: Vec<Q> = globals(&nodes, &Pose::new()).iter().map(mat_q).collect();
            let q = qnorm(axis([1.0, (k % 4) as f64 - 1.5, 0.5], 7.0 * k as f64));
            nodes.push(Node { name, parent: Some(parent), matrix: None, q, t: rot(qconj(rw[parent]), world_offset), s: [1.0; 3] });
            nodes.len() - 1
        };
        let hand = 10;
        for (f, (name, base, dir)) in DIGITS.iter().enumerate() {
            let d = norm(*dir).unwrap().map(|x| x * 0.03);
            let mut parent = add(format!("{name}_01_l"), hand, *base, 3 * f + 1);
            for j in 2..=3 {
                parent = add(format!("{name}_0{j}_l"), parent, d, 3 * f + j);
            }
            add(format!("{name}_tip_l"), parent, d, 3 * f + 4);
        }
        let names = nodes.iter().enumerate().map(|(i, n)| (n.name.clone(), i)).collect();
        Rig { joints: (0..nodes.len()).collect(), nodes, names }
    }

    fn hand_pose(r: &Rig, curl: f64) -> BTreeMap<String, Q> {
        let g = globals(&r.nodes, &Pose::new());
        let at = |b: &str| position(&g[r.names[b]]);
        let palm = norm(cross(sub(at("middle_01_l"), at("hand_l")), sub(at("index_01_l"), at("pinky_01_l")))).unwrap();
        let mut pose = BTreeMap::from([("hand_l".to_string(), axis([0.3, 1.0, -0.5], 35.0 * curl))]);
        for (f, (name, _, _)) in DIGITS.iter().enumerate() {
            let bend = if *name == "index" { 0.0 } else { curl * (40.0 + 8.0 * f as f64) };
            for j in 1..=3 {
                let bone = format!("{name}_0{j}_l");
                let next = if j < 3 { format!("{name}_0{}_l", j + 1) } else { format!("{name}_tip_l") };
                let hinge = rot(qconj(mat_q(&g[r.names[bone.as_str()]])), norm(cross(sub(at(&next), at(&bone)), palm)).unwrap());
                pose.insert(bone, axis(hinge, bend * [1.0, 1.3, 0.8][j - 1]));
            }
        }
        pose
    }

    #[test]
    fn a_curled_hand_comes_back_from_its_finger_points_and_a_hand_without_fingers_is_left_alone() {
        let r = hand_rig();
        let pose_points = |pose: &BTreeMap<String, Q>| {
            let p: BTreeMap<&str, Q> = pose.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            posed(&r, &p)
        };
        let poses: Vec<BTreeMap<String, Q>> = (0..4).map(|k| hand_pose(&r, k as f64 / 3.0)).collect();
        let frames: Vec<Vec<V3>> = poses.iter().map(|p| pose_points(p).0).collect();
        let mut take = take_from(&r, &frames, false);
        for (f, (name, _, _)) in DIGITS.iter().enumerate() {
            for j in 0..4 {
                let bone = if j < 3 { format!("{name}_0{}_l", j + 1) } else { format!("{name}_tip_l") };
                take.names.push(HAND_POINTS[0][f][j].to_string());
                for (k, fr) in take.frames.iter_mut().enumerate() {
                    fr.1.push(Some(frames[k][r.names[bone.as_str()]]));
                }
            }
        }
        let solved = solve(&r, &take, &Options::default()).unwrap();
        assert!(solved.keys.contains_key("thumb_03_l") && !solved.keys.contains_key("hand_r"), "{:?}", solved.keys.keys().collect::<Vec<_>>());
        for (k, pose) in poses.iter().enumerate() {
            let want = pose_points(pose);
            let got = world_after(&r, &solved.clip, k as f64 / 30.0);
            let mut p = Pose::new();
            let c = Clip::from_json(&solved.clip).unwrap().sample(k as f64 / 30.0, None).unwrap();
            for (bone, q) in &c.rotations {
                p.insert(r.names[bone], crate::rig::Override { q: Some(*q), t: None });
            }
            let got_pos: Vec<V3> = globals(&r.nodes, &p).iter().map(position).collect();
            for (name, _, _) in DIGITS {
                for j in ["01", "02", "03", "tip"] {
                    let bone = if j == "tip" { format!("{name}_tip_l") } else { format!("{name}_{j}_l") };
                    let i = r.names[bone.as_str()];
                    let d = dot(sub(got_pos[i], want.0[i]), sub(got_pos[i], want.0[i])).sqrt();
                    assert!(d < 1e-9, "frame {k} {bone}: {d} m");
                }
                for j in 1..=3 {
                    let i = r.names[format!("{name}_0{j}_l").as_str()];
                    assert!(angle(want.1[i], got[i]) < 1e-6, "frame {k} {name}_0{j}_l: {} degrees", angle(want.1[i], got[i]));
                }
            }
            let h = r.names["hand_l"];
            assert!(angle(want.1[h], got[h]) < 1e-6, "frame {k} hand_l: {} degrees", angle(want.1[h], got[h]));
        }
    }

    #[test]
    fn a_rolled_foot_comes_back_from_heel_and_toe_tips_and_a_foot_without_a_heel_keeps_the_old_rule() {
        let r = rig();
        let b = bind(&r, &[]).unwrap();
        let (foot, ball) = (r.names["foot_l"], r.names["ball_l"]);
        let side = b.body.left.map(|x| x * 0.02);
        let fwd = match b.rules[&foot] {
            Rule::Foot { fwd, .. } => fwd,
            _ => panic!("foot_l has no foot rule"),
        };
        let lateral = cross(fwd, b.body.up);
        let floor = b.rest_pos[ball][1].min(b.rest_pos[r.names["ball_r"]][1]) - 0.01;
        let at_floor = |p: V3| [p[0], floor, p[2]];
        let sole_points = |f: usize, t: usize| {
            let d = dot(sub(b.rest_pos[t], b.rest_pos[f]), fwd);
            [(f, at_floor(sub(b.rest_pos[f], fwd.map(|x| x * 0.3 * d)))), (t, at_floor(add(b.rest_pos[t], fwd.map(|x| x * 0.4 * d))))]
        };
        let d = dot(sub(b.rest_pos[ball], b.rest_pos[foot]), fwd);
        let on_ball_line = |p: V3| [p[0], b.rest_pos[ball][1], p[2]];
        let heel = on_ball_line(sub(b.rest_pos[foot], fwd.map(|x| x * 0.3 * d)));
        let tip = add(b.rest_pos[ball], fwd.map(|x| x * 1.3 * d * (1.0 / BALL_AT - 1.0)));
        let soles: Vec<Sole> = [("foot_l", "ball_l"), ("foot_r", "ball_r")].iter()
            .flat_map(|&(f, t)| sole_points(r.names[f], r.names[t]).map(|(bone, p)| Sole { foot: r.names[f], influences: vec![(bone, 1.0)], rest: p }))
            .collect();
        let rest_w = b.rest_world.clone();
        let rolls = [(0.0, 0.0), (0.0, 0.0), (-35.0, 40.0), (0.0, 0.0), (-20.0, 25.0), (0.0, 0.0), (15.0, -10.0), (0.0, 0.0)];
        let mut frames: Vec<Vec<V3>> = Vec::new();
        let mut wants = Vec::new();
        let mut extra: Vec<[V3; 3]> = Vec::new();
        for (k, &(pitch, bend)) in rolls.iter().enumerate() {
            let (rf, rb) = (axis(lateral, pitch), axis(lateral, bend));
            let local = |i: usize, w: Q| qnorm(qmul(qconj(rest_w[i]), qmul(w, rest_w[i])));
            let knee = axis(lateral, -60.0);
            let swing = 3.0 * k as f64;
            let pose: BTreeMap<&str, Q> = [("thigh_l", local(r.names["thigh_l"], axis(lateral, swing))), ("thigh_r", local(r.names["thigh_r"], axis(lateral, -swing))),
                                           ("calf_l", local(r.names["calf_l"], knee)), ("calf_r", local(r.names["calf_r"], knee)), ("foot_l", local(foot, rf)), ("ball_l", local(ball, rb))]
                .into_iter().collect();
            let (pos, world) = posed(&r, &pose);
            let at = |bone: usize, p: V3| add(pos[bone], rot(qnorm(qmul(world[bone], qconj(rest_w[bone]))), sub(p, b.rest_pos[bone])));
            extra.push([at(foot, heel), at(ball, add(tip, side)), at(ball, sub(tip, side))]);
            frames.push(pos);
            wants.push(world);
        }
        let mut take = take_from(&r, &frames, false);
        let plain = solve(&r, &take, &Options::default()).unwrap();
        assert!(plain.keys.contains_key("foot_l") && !plain.keys.contains_key("ball_l"), "{:?}", plain.keys);
        for (k, want) in wants.iter().enumerate() {
            let got = world_after(&r, &plain.clip, k as f64 / 30.0);
            assert!(angle(want[foot], got[foot]) < 1e-6, "no heel, frame {k} foot_l: {} degrees", angle(want[foot], got[foot]));
        }
        let toe = take.names.iter().position(|n| n == "toe_l").unwrap();
        for (k, fr) in take.frames.iter_mut().enumerate() {
            fr.1[toe] = Some(extra[k][1]);
            fr.1.push(Some(extra[k][0]));
            fr.1.push(Some(extra[k][2]));
        }
        take.names.push("heel_l".into());
        take.names.push("small_toe_l".into());
        let solved = solve(&r, &take, &Options::default()).unwrap();
        assert!(solved.keys.contains_key("ball_l") && !solved.keys.contains_key("ball_r") && solved.keys.contains_key("foot_r"), "{:?}", solved.keys);
        for (k, want) in wants.iter().enumerate() {
            let got = world_after(&r, &solved.clip, k as f64 / 30.0);
            for (name, i) in [("calf_l", r.names["calf_l"]), ("calf_r", r.names["calf_r"]), ("foot_l", foot), ("ball_l", ball)] {
                assert!(angle(want[i], got[i]) < 1e-6, "frame {k} {name}: {} degrees", angle(want[i], got[i]));
            }
        }
        let grounded = solve(&r, &take, &Options { ground: true, soles: soles.clone(), ..Options::default() }).unwrap();
        let contacts = &grounded.ground.as_ref().unwrap()["contacts"];
        assert_eq!((contacts["foot_l"].clone(), contacts["foot_r"].clone()), (json!([]), json!([])), "the swinging legs must leave no contact: {contacts}");
        let mut fk_only = grounded.clip.clone();
        if let Some(t) = fk_only["tracks"].as_array_mut() {
            t.retain(|t| t["kind"] != "reach");
        }
        let c = Clip::from_json(&fk_only).unwrap();
        let mut lifted = 0usize;
        for k in 0..rolls.len() {
            let s = c.sample(k as f64 / 30.0, None).unwrap();
            let mut p = Pose::new();
            for (bone, q) in &s.rotations {
                p.insert(r.names[bone], crate::rig::Override { q: Some(*q), t: s.translations.get(bone).copied() });
            }
            for (bone, t) in &s.translations {
                p.entry(r.names[bone]).or_insert(crate::rig::Override { q: None, t: Some(*t) });
            }
            let g = globals(&r.nodes, &p);
            let rest_g = globals(&r.nodes, &Pose::new());
            let low = soles.iter().map(|s| {
                let (j, _) = s.influences[0];
                apply(&g[j], apply(&inv4(&rest_g[j]).unwrap(), s.rest))[1] - floor
            }).fold(f64::INFINITY, f64::min);
            assert!(low.abs() < 1e-9, "frame {k}: the lowest sole point is {low} m from the floor");
            let joints_low = [foot, ball, r.names["foot_r"], r.names["ball_r"]].iter().map(|&i| position(&g[i])[1] - b.rest_pos[i][1]).fold(f64::INFINITY, f64::min);
            if joints_low > 1e-3 {
                lifted += 1;
            }
        }
        assert!(lifted > 0, "no frame lifts the body over the joints' rest heights, so the check does not reach the sole points");
    }

    #[test]
    fn sides_swapped_in_the_take_give_a_wrong_pose() {
        let r = rig();
        let pose = limb_pose(1.0);
        let frames = vec![posed(&r, &pose).0];
        let solved = solve(&r, &take_from(&r, &frames, true), &Options::default()).unwrap();
        let want = posed(&r, &pose).1;
        let got = world_after(&r, &solved.clip, 0.0);
        let i = r.names["upperarm_l"];
        assert!(angle(want[i], got[i]) > 10.0);
    }

    #[test]
    fn a_frame_without_hips_or_shoulders_is_skipped() {
        let r = rig();
        let frames = vec![posed(&r, &limb_pose(0.5)).0];
        let mut take = take_from(&r, &frames, false);
        take.frames[0].1[0] = None;
        let solved = solve(&r, &take, &Options::default()).unwrap();
        assert_eq!(solved.skipped_frames, vec![0]);
        assert_eq!(solved.frames, 0);
    }

    #[test]
    fn smoothing_keeps_a_straight_path_and_damps_a_one_frame_spike() {
        let mut frames: Vec<(u64, Vec<Option<V3>>)> = (0..9).map(|f| (f as u64, vec![Some([f as f64, 0.0, 0.0])])).collect();
        frames[4].1[0] = Some([4.0, 1.0, 0.0]);
        frames[6].1[0] = None;
        let t = Take3 { fps: 30.0, names: vec!["a".into()], frames };
        let s = smooth(&t, 1.0);
        let p = |k: usize| s.frames[k].1[0];
        assert!(p(6).is_none());
        for k in [0, 1, 5, 7, 8] {
            assert!((p(k).unwrap()[0] - k as f64).abs() < 1e-9, "frame {k}: {:?}", p(k));
        }
        assert!(p(1).unwrap()[1].abs() < 0.05);
        assert!(p(4).unwrap()[1] < 0.5 && p(4).unwrap()[1] > 0.2, "{:?}", p(4));
    }

    #[test]
    fn camera_cv_points_turn_into_world_through_the_camera_basis() {
        let v = json!({"format": TAKE_FORMAT, "fps": 30, "points": ["a"], "space": "camera_cv",
                       "camera": {"basis_x": [0.5, 0.0, -0.8660254037844386], "basis_y": [0.0, 1.0, 0.0], "basis_z": [0.8660254037844386, 0.0, 0.5]},
                       "frames": [{"f": 3, "p3": [[1.0, 2.0, 3.0, 0.9]]}, {"f": 4, "p3": [[1.0, 2.0, 3.0, 0.1]]}]});
        let t = parse_take(&v, 0.5).unwrap();
        let p = t.frames[0].1[0].unwrap();
        let expect = [0.5 * 1.0 + 0.8660254037844386 * -3.0, -2.0, -0.8660254037844386 * 1.0 + 0.5 * -3.0];
        for k in 0..3 {
            assert!((p[k] - expect[k]).abs() < 1e-12, "{p:?} {expect:?}");
        }
        assert!(t.frames[1].1[0].is_none());
    }

    const CROUCH_FRAMES: usize = 24;

    fn crouch(r: &Rig, k: usize) -> BTreeMap<&'static str, Q> {
        let g = globals(&r.nodes, &Pose::new());
        let local = |bone: &str| rot(qconj(mat_q(&g[r.names[bone]])), [1.0, 0.0, 0.0]);
        let c = k as f64 / (CROUCH_FRAMES - 1) as f64;
        let lift = if (10..=15).contains(&k) { (std::f64::consts::PI * (k - 9) as f64 / 7.0).sin() } else { 0.0 };
        let mut pose = BTreeMap::new();
        for (side, extra) in [("l", 0.0), ("r", lift)] {
            let a = 30.0 * c;
            pose.insert(if side == "l" { "thigh_l" } else { "thigh_r" }, axis(local(&format!("thigh_{side}")), -a - 60.0 * extra));
            pose.insert(if side == "l" { "calf_l" } else { "calf_r" }, axis(local(&format!("calf_{side}")), 2.0 * a + 60.0 * extra));
            pose.insert(if side == "l" { "foot_l" } else { "foot_r" }, axis(local(&format!("foot_{side}")), -a));
        }
        pose
    }

    fn grounded_take(r: &Rig, knee_jitter: f64) -> (Take3, Vec<f64>) {
        let rest = posed(r, &BTreeMap::new()).0;
        let (foot, ball) = (r.names["foot_l"], r.names["ball_l"]);
        let mut frames = Vec::new();
        let mut drops = Vec::new();
        for k in 0..CROUCH_FRAMES {
            let mut pos = posed(r, &crouch(r, k)).0;
            let drop = (pos[foot][1] - rest[foot][1]).min(pos[ball][1] - rest[ball][1]);
            for p in pos.iter_mut() {
                p[1] -= drop;
            }
            pos[r.names["calf_l"]][0] += if k % 2 == 0 { knee_jitter } else { -knee_jitter };
            frames.push(pos);
            drops.push(-drop);
        }
        (take_from(r, &frames, false), drops)
    }

    fn sampled_world(r: &Rig, clip: &Value, t: f64) -> Vec<V3> {
        let s = Clip::from_json(clip).unwrap().sample(t, Some(r)).unwrap();
        let mut p = Pose::new();
        for (bone, q) in &s.rotations {
            p.entry(r.names[bone]).or_default().q = Some(*q);
        }
        for (bone, t) in &s.translations {
            p.entry(r.names[bone]).or_default().t = Some(*t);
        }
        globals(&r.nodes, &p).iter().map(position).collect()
    }

    #[test]
    fn grounding_drops_the_hips_with_the_legs_and_finds_the_lifted_foot() {
        let r = rig();
        let (take, drops) = grounded_take(&r, 0.0);
        let solved = solve(&r, &take, &Options { ground: true, ..Options::default() }).unwrap();
        let g = solved.ground.unwrap();
        assert_eq!(g["contacts"]["foot_l"], json!([[0, 23]]), "{g}");
        let right = g["contacts"]["foot_r"].as_array().unwrap();
        assert_eq!(right.len(), 2, "{g}");
        assert_eq!(right[0][0], json!(0));
        assert_eq!(right[1][1], json!(23));
        assert!(right[0][1].as_u64().unwrap() < 11 && right[1][0].as_u64().unwrap() > 14, "{g}");
        let tracks = solved.clip["tracks"].as_array().unwrap();
        let mv = tracks.iter().find(|t| t["kind"] == "move" && t["bone"] == "pelvis").unwrap();
        let rest_t = r.nodes[r.names["pelvis"]].t;
        assert!(drops.iter().any(|d| *d < -0.05), "the test's crouch must drop the hips: {drops:?}");
        for (k, key) in mv["keys"].as_array().unwrap().iter().enumerate() {
            let t: Vec<f64> = key["t_local"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
            assert!((t[1] - rest_t[1] - drops[k]).abs() < 1e-6, "frame {k}: {} against {}", t[1] - rest_t[1], drops[k]);
            assert!((t[0] - rest_t[0]).abs() < 1e-12 && (t[2] - rest_t[2]).abs() < 1e-12);
        }
        let reach: Vec<&str> = tracks.iter().filter(|t| t["kind"] == "reach").map(|t| t["chain_end"].as_str().unwrap()).collect();
        assert_eq!(reach, vec!["foot_l", "foot_r"]);
        let mut shaken = take;
        for (f, pts) in shaken.frames.iter_mut() {
            let k = *f as f64;
            let off = [0.03 * (k * 1.7).sin(), 0.04 * (k * 2.3).cos(), 0.06 * (k * 0.9).sin()];
            for p in pts.iter_mut().flatten() {
                *p = [p[0] + off[0], p[1] + off[1], p[2] + off[2]];
            }
        }
        let again = solve(&r, &shaken, &Options { ground: true, ..Options::default() }).unwrap();
        assert_eq!(again.ground.unwrap()["contacts"], g["contacts"], "a whole-body shift per frame changed the contacts");
        let mv2 = again.clip["tracks"].as_array().unwrap().iter().find(|t| t["kind"] == "move").unwrap().clone();
        for (a, b) in mv["keys"].as_array().unwrap().iter().zip(mv2["keys"].as_array().unwrap()) {
            assert!((a["t_local"][1].as_f64().unwrap() - b["t_local"][1].as_f64().unwrap()).abs() < 1e-9);
        }
    }

    #[test]
    fn a_locked_foot_holds_still_where_the_solved_legs_would_slide_it() {
        let r = rig();
        let (take, _) = grounded_take(&r, 0.01);
        let solved = solve(&r, &take, &Options { ground: true, ..Options::default() }).unwrap();
        let foot = r.names["foot_l"];
        let mut free = solved.clip.clone();
        free["tracks"].as_array_mut().unwrap().retain(|t| t["kind"] != "reach");
        let start = sampled_world(&r, &solved.clip, 0.0)[foot];
        let (mut held, mut slid) = (0.0f64, 0.0f64);
        for k in 0..CROUCH_FRAMES {
            let t = k as f64 / 30.0;
            held = held.max(dot(sub(sampled_world(&r, &solved.clip, t)[foot], start), sub(sampled_world(&r, &solved.clip, t)[foot], start)).sqrt());
            let f = sampled_world(&r, &free, t)[foot];
            slid = slid.max(dot(sub(f, sampled_world(&r, &free, 0.0)[foot]), sub(f, sampled_world(&r, &free, 0.0)[foot])).sqrt());
        }
        assert!(slid > 0.003, "the jittered knee must move the free foot: {slid}");
        assert!(held < 1e-6, "the locked foot moved {held} m");
    }

    #[test]
    fn a_foot_that_rolls_up_on_its_toes_inside_one_contact_keeps_the_toes_on_the_floor() {
        let r = rig();
        let rest = posed(&r, &BTreeMap::new()).0;
        let (foot, ball) = (r.names["foot_l"], r.names["ball_l"]);
        let g = globals(&r.nodes, &Pose::new());
        let local = rot(qconj(mat_q(&g[foot])), [1.0, 0.0, 0.0]);
        let mut frames = Vec::new();
        for k in 0..CROUCH_FRAMES {
            let a = 35.0 * k as f64 / (CROUCH_FRAMES - 1) as f64;
            let mut pose = BTreeMap::new();
            pose.insert("foot_l", axis(local, a));
            let mut pos = posed(&r, &pose).0;
            let drop = (pos[foot][1] - rest[foot][1]).min(pos[ball][1] - rest[ball][1]);
            for p in pos.iter_mut() {
                p[1] -= drop;
            }
            frames.push(pos);
        }
        let rise = frames.last().unwrap()[foot][1] - rest[foot][1];
        assert!(rise > 0.02, "the take must lift the heel off the toes: {rise}");
        let solved = solve(&r, &take_from(&r, &frames, false), &Options { ground: true, ..Options::default() }).unwrap();
        let g = solved.ground.unwrap();
        let runs = g["contacts"]["foot_l"].as_array().unwrap();
        assert!(runs.iter().any(|run| run[0].as_u64().unwrap() <= 2 && run[1].as_u64().unwrap() >= CROUCH_FRAMES as u64 - 3), "{g}");
        let mut lowest = f64::INFINITY;
        for k in 0..CROUCH_FRAMES {
            let w = sampled_world(&r, &solved.clip, k as f64 / 30.0);
            lowest = lowest.min(w[foot][1].min(w[ball][1]) - rest[ball][1].min(rest[foot][1]));
        }
        assert!(lowest > -0.002, "the rolled foot went {lowest} m under the floor");
    }

    #[test]
    fn a_free_foot_swinging_past_the_floor_stays_on_it_when_the_planted_leg_pulls_the_hips_down() {
        let r = rig();
        let rest = posed(&r, &BTreeMap::new()).0;
        let g = globals(&r.nodes, &Pose::new());
        let local = rot(qconj(mat_q(&g[r.names["thigh_r"]])), [1.0, 0.0, 0.0]);
        let mut frames = Vec::new();
        for k in 0..CROUCH_FRAMES {
            let mut pose = BTreeMap::new();
            pose.insert("thigh_r", axis(local, 20.0 * (std::f64::consts::TAU * k as f64 / 7.0).sin()));
            let mut pos = posed(&r, &pose).0;
            pos[r.names["calf_l"]][0] += if k % 2 == 0 { 0.08 } else { -0.08 };
            frames.push(pos);
        }
        let solved = solve(&r, &take_from(&r, &frames, false), &Options { ground: true, ..Options::default() }).unwrap();
        let ground = solved.ground.unwrap();
        assert!(!ground["contacts"]["foot_l"].as_array().unwrap().is_empty(), "{ground}");
        assert!(ground["contacts"]["foot_r"].as_array().unwrap().is_empty(), "{ground}");
        assert!(ground["hips_dy_m"][0].as_f64().unwrap() < -0.001, "the planted leg must pull the hips down: {ground}");
        let (foot, ball) = (r.names["foot_r"], r.names["ball_r"]);
        let floor = rest[foot][1].min(rest[ball][1]);
        let mut lowest = f64::INFINITY;
        for k in 0..CROUCH_FRAMES {
            let w = sampled_world(&r, &solved.clip, k as f64 / 30.0);
            lowest = lowest.min(w[foot][1].min(w[ball][1]) - floor);
        }
        assert!(lowest > -0.0005, "the free foot went {lowest} m under the floor");
    }
}
