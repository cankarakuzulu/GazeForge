use std::collections::HashMap;
use std::path::Path;

use gf_core::game_mesh::{self as gm, Point};
use gf_core::gates::{self, DenseSurface, ShellLimits};
use gf_core::hash;
use gf_core::placement::{DenseMesh, Placed, Placement, PlacementVersion};
use gf_geom::Uv;
use gf_geom::decimate::Decimated;
use gf_geom::lids;
use gf_io::character as ch;
use gf_io::dense::{self, Dense};
use gf_io::gltf::{self, Lod, MorphData, Sparse};
use gf_io::store::Store;
use gf_io::{game_base, obj};
use serde_json::{Value, json};

use super::{Options, count, need, number, only, placement_keys, placer, placer_with};

pub const SHELL_KEYS: &[&str] = &["dense", "before", "after", "fold-tolerance", "inner-tolerance", "rough-mm", "rough-rel", "rough-tolerance"];
pub const GAME_KEYS: &[&str] = &["dense", "base", "face", "obj", "tip-vertex", "gates", "seam-limit-mm", "triangles", "cells"];
pub const LIDS_GATE_KEYS: &[&str] = &["glb", "eyes", "states", "front-deg", "tolerance-mm", "cells", "dense", "base"];

fn cells_flag(opts: &Options) -> Result<bool, String> {
    match opts.get("cells").map(String::as_str) {
        None | Some("off") => Ok(false),
        Some("on") => Ok(true),
        Some(other) => Err(format!("--cells takes on or off, got {other}")),
    }
}
pub const PATH_KEYS: &[&str] = &["dense", "base", "start", "delta", "steps", "placement", "pop-limit", "plant"];
pub const GLB_KEYS: &[&str] = &[
    "store",
    "spec",
    "eye-pairs",
    "macro",
    "out",
    "morphs",
    "sparse",
    "lod-screen",
    "lod-pixels",
    "lod-height",
    "facing",
    "rig",
    "rig-jaw",
    "rig-rounds",
    "rig-correctives",
    "morph-dir",
    "morph-floor",
    "lids",
    "lod0-out",
];
pub const LID_EXPORT_KEYS: &[&str] = &["lids-step-mm", "lids-max-mm", "lids-front-deg", "lids-tolerance-mm", "lids-smooth"];
pub const EYES_KEY: &[&str] = &["eyes"];
pub const BODY_KEYS: &[&str] = &["body", "body-blend-mm", "body-neck-offset-mm", "head-scale", "body-scale", "body-smooth", "body-tangent", "wear-texture-max"];
pub const BODY_RIG_KEYS: &[&str] = &["body-rig", "body-weights", "body-gates", "body-influences"];
pub const VRM_KEYS: &[&str] = &["format", "vrm-author", "vrm-license", "vrm-name"];
const GENITAL_SINK_M: f64 = 0.002;
const GENITAL_MIN_BODY_VERTICES: usize = 2500;

fn face_normals(positions: &[Point], triangles: &[[u32; 3]]) -> Vec<Point> {
    let mut n = vec![[0.0; 3]; positions.len()];
    for t in triangles {
        let (a, b, c) = (positions[t[0] as usize], positions[t[1] as usize], positions[t[2] as usize]);
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let f = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        for &k in t {
            for d in 0..3 {
                n[k as usize][d] += f[d];
            }
        }
    }
    n.into_iter().map(|p| {
        let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-30);
        p.map(|x| x / l)
    }).collect()
}

pub struct GenitalMesh {
    pub level: gf_core::subdiv::Level,
    pub positions: Vec<Point>,
    pub normals: Vec<Point>,
    pub triangles: Vec<[u32; 3]>,
    pub uvs: Vec<[Uv; 3]>,
    pub rim: usize,
    pub gap_mm: f64,
    pub flipped: bool,
}

fn preset_bone(br: &crate::body::BodyRig, profile: &str) -> Option<usize> {
    let fallback = match profile {
        "Jaw" => "jaw",
        "LeftEye" => "eye.L",
        "RightEye" => "eye.R",
        "Neck" => "neck",
        _ => return None,
    };
    let mapped = br.meta["source"]["preset"].as_str().and_then(gf_core::humanoid::godot).and_then(|m| m.iter().find(|r| r.0 == profile).map(|r| r.1.clone()));
    let name = mapped.unwrap_or_else(|| fallback.to_string());
    br.rig.bones.iter().position(|b| b.name == name)
}

fn gltf_v(uvs: &[[gf_geom::Uv; 3]]) -> Vec<[gf_geom::Uv; 3]> {
    uvs.iter().map(|t| t.map(|u| [u[0], 1.0 - u[1]])).collect()
}

pub fn genital_mesh(pack: &gf_core::body::BodyPack, controls: &gf_core::body::Controls, level: usize, body_positions: &[Point], body_normals: &[Point]) -> Result<GenitalMesh, String> {
    let g = pack.genital.as_ref().ok_or("the spec asks for genitals but the body has no helper-genital patch: re-import it (body.import)")?;
    if pack.helpers.positions.is_empty() {
        return Err("the body carries no helper vertices: re-import it (body.import, then body.targets)".into());
    }
    let control = pack.control_joint(controls);
    let base = g.positions(&pack.helpers);
    let l = gf_core::subdiv::subdivide(&g.quads, &g.quad_uvs, base.len(), level)?;
    let mut positions: Vec<Point> = l.stencil.apply(&base).into_iter().map(&control).collect();
    let (mut triangles, mut uvs) = gf_core::subdiv::triangles(&l.quads, &l.uvs);
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for q in &l.quads {
        for k in 0..4 {
            *count.entry((q[k].min(q[(k + 1) % 4]), q[k].max(q[(k + 1) % 4]))).or_default() += 1;
        }
    }
    let mut rim: Vec<u32> = count.into_iter().filter(|e| e.1 == 1).flat_map(|e| [e.0.0, e.0.1]).collect();
    rim.sort_unstable();
    rim.dedup();
    let nearest = |p: Point| -> usize {
        let d = |q: &Point| (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2);
        (0..body_positions.len()).min_by(|&a, &b| d(&body_positions[a]).total_cmp(&d(&body_positions[b]))).unwrap_or(0)
    };
    let before = face_normals(&positions, &triangles);
    let mut facing = 0.0;
    let mut gap_mm: f64 = 0.0;
    for &v in &rim {
        let j = nearest(positions[v as usize]);
        let (q, n) = (body_positions[j], body_normals[j]);
        facing += before[v as usize][0] * n[0] + before[v as usize][1] * n[1] + before[v as usize][2] * n[2];
        let p = positions[v as usize];
        gap_mm = gap_mm.max(((p[0] - q[0]) * n[0] + (p[1] - q[1]) * n[1] + (p[2] - q[2]) * n[2]).abs() * 1000.0);
        positions[v as usize] = [q[0] - GENITAL_SINK_M * n[0], q[1] - GENITAL_SINK_M * n[1], q[2] - GENITAL_SINK_M * n[2]];
    }
    let flipped = facing < 0.0;
    if flipped {
        for (t, u) in triangles.iter_mut().zip(uvs.iter_mut()) {
            t.swap(1, 2);
            u.swap(1, 2);
        }
    }
    let normals = face_normals(&positions, &triangles);
    Ok(GenitalMesh { level: l, positions, normals, triangles, uvs, rim: rim.len(), gap_mm, flipped })
}

#[allow(clippy::too_many_arguments)]
fn genital_lod(
    pack: &gf_core::body::BodyPack,
    controls: &gf_core::body::Controls,
    level: usize,
    body_positions: &[Point],
    body_normals: &[Point],
    by_obj: Option<&HashMap<u32, gf_core::body_rig::Influences>>,
    name: String,
    cap: usize,
) -> Result<(Lod, Value), String> {
    let GenitalMesh { level: l, positions, normals, triangles, uvs, rim, gap_mm, flipped } = genital_mesh(pack, controls, level, body_positions, body_normals)?;
    let g = pack.genital.as_ref().ok_or("the body has no helper-genital patch")?;
    let surface = gm::split_seams(&triangles, &gltf_v(&uvs));
    let skin = match by_obj {
        Some(w) => {
            let none: Vec<(usize, f64)> = Vec::new();
            let infl: Vec<gf_core::body_rig::Influences> = surface
                .source
                .iter()
                .map(|&v| {
                    let parts: Vec<(f64, &[(usize, f64)])> = l.stencil.rows[v as usize]
                        .iter()
                        .map(|&(c, k)| (k, w.get(&pack.helpers.source[g.helpers[c as usize] as usize]).map(Vec::as_slice).unwrap_or(&none)))
                        .collect();
                    let x = gf_core::body_rig::strongest(&gf_core::body_rig::mix(&parts), cap);
                    if x.is_empty() { vec![(0, 1.0)] } else { x }
                })
                .collect();
            Some(skin_data(&infl.iter().map(Vec::as_slice).collect::<Vec<_>>()))
        }
        None => None,
    };
    let report = json!({"node": name, "subdivision_level": level, "vertices": surface.source.len(), "triangles": triangles.len(), "rim_vertices": rim,
                        "rim_off_body_before_mm": gap_mm, "winding_flipped": flipped});
    let lod = Lod {
        name,
        positions: surface.source.iter().map(|&v| gm::to_gltf(positions[v as usize])).collect(),
        normals: surface.source.iter().map(|&v| gm::to_gltf(normals[v as usize])).collect(),
        uvs: surface.uvs.clone(),
        indices: surface.indices,
        morphs: Vec::new(),
        skin,
        material: None,
        custom: Vec::new(),
    };
    Ok((lod, report))
}

const WEARABLE_ROUGHNESS: f32 = 0.85;

fn occlusion_orm(ao_png: &[u8]) -> Result<Vec<u8>, String> {
    let (w, h, px) = gf_io::png::decode_rgba(ao_png)?;
    let rough = (WEARABLE_ROUGHNESS * 255.0).round() as u8;
    let orm: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[0], rough, 0, 255]).collect();
    gf_io::png::rgba(w, h, &orm)
}

fn wearable_material(store: &Store, item: &gf_io::wearable_store::Wearable) -> Result<gltf::Material, String> {
    let texture = |slot: &str| item.manifest.material.get(slot).map(|r| store.get_ref(r)).transpose();
    let orm = texture("occlusion")?.map(|ao| occlusion_orm(&ao)).transpose()?;
    Ok(gltf::Material {
        name: item.manifest.name.clone(),
        base_color: [1.0, 1.0, 1.0, 1.0],
        base_texture: texture("diffuse")?,
        normal_texture: texture("normal")?,
        roughness: if orm.is_some() { 1.0 } else { WEARABLE_ROUGHNESS },
        orm_texture: orm,
        metallic: 0.0,
        transmission: None,
        ior: None,
        blend: false,
        alpha_cutoff: item.manifest.transparent.then_some(0.5),
        double_sided: item.manifest.double_sided,
        extension: None,
        repeat: item.manifest.fabric.is_some(),
    })
}

const WEARABLE_MIN_VERTICES: usize = 32;

type GarmentLevel = (Vec<u32>, Vec<[u32; 3]>, Vec<[gf_geom::Uv; 3]>);
type Worn = (gf_io::wearable_store::Wearable, Vec<Point>, usize, Vec<GarmentLevel>, Value);

pub const GENTLE_LEVELS: usize = 3;
const NEUTRAL_COLOUR: [f32; 4] = [0.8, 0.8, 0.8, 1.0];
const NEUTRAL_ROUGHNESS: f32 = 0.7;
const CAP_SIZE: usize = 512;
const CAP_PAD: usize = 8;
const CAP_FACE: [&str; 10] = ["lips", "mouth_inner", "nose", "cheeks", "forehead", "chin", "upper_lip", "under_eye", "eyelids", "t_zone"];

fn level_target(n: usize, body: usize, body0: usize, level: usize, power: f64) -> usize {
    let ratio = body as f64 / body0.max(1) as f64;
    let p = if level <= GENTLE_LEVELS { power } else { 1.0 };
    (n as f64 * ratio.powf(p)).round() as usize
}

pub fn garment_triangles(item: &gf_io::wearable_store::Wearable, garment: &[Point]) -> (Vec<[u32; 3]>, Vec<[gf_geom::Uv; 3]>) {
    faces_triangles(item, garment, &item.faces)
}

type Faces = [Vec<(u32, Option<u32>)>];

fn faces_triangles(item: &gf_io::wearable_store::Wearable, garment: &[Point], faces: &Faces) -> (Vec<[u32; 3]>, Vec<[gf_geom::Uv; 3]>) {
    let mut triangles = Vec::new();
    let mut uvs: Vec<[gf_geom::Uv; 3]> = Vec::new();
    let uv = |c: Option<u32>| c.and_then(|t| item.uvs.get(t as usize)).map_or([0.0f32, 0.0], |u| [u[0] as f32, 1.0 - u[1] as f32]);
    let centre = garment.iter().fold([0.0; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]).map(|x| x / garment.len().max(1) as f64);
    let stand_in = |v: u32| {
        let p = garment[v as usize];
        [((p[1] - centre[1]).atan2(p[0] - centre[0]) / std::f64::consts::TAU + 0.5) as f32, p[2] as f32]
    };
    let textured = faces.iter().all(|f| f.iter().all(|c| c.1.is_some())) && !item.uvs.is_empty();
    for f in faces {
        for k in 1..f.len().saturating_sub(1) {
            triangles.push([f[0].0, f[k].0, f[k + 1].0]);
            uvs.push(if textured { [uv(f[0].1), uv(f[k].1), uv(f[k + 1].1)] } else { [stand_in(f[0].0), stand_in(f[k].0), stand_in(f[k + 1].0)] });
        }
    }
    (triangles, uvs)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Ladder {
    Auto,
    Whole,
    Decimate,
}

fn inflated_m(row: &Value) -> f64 {
    if row["inflated"]["applied"] == false { 0.0 } else { row["inflate_mm"].as_f64().unwrap_or(0.0) / 1000.0 }
}

fn wearable_ladder(item: &gf_io::wearable_store::Wearable, garment: &[Point], body_counts: &[usize], power: f64, mode: Ladder) -> Vec<GarmentLevel> {
    let (triangles, uvs) = garment_triangles(item, garment);
    let textured = item.faces.iter().all(|f| f.iter().all(|c| c.1.is_some())) && !item.uvs.is_empty();
    let n = garment.len();
    if !item.levels.is_empty() {
        return set_ladder(item, garment, (triangles, uvs), body_counts, power);
    }
    let mut out: Vec<GarmentLevel> = vec![((0..n as u32).collect(), triangles.clone(), uvs.clone())];
    let cards = match mode {
        Ladder::Whole => card_levels_unchecked(garment, &triangles, &uvs, body_counts, power),
        Ladder::Auto if item.manifest.transparent => card_levels(garment, &triangles, &uvs, body_counts, power),
        _ => None,
    };
    if let Some(levels) = cards {
        out.extend(levels);
    } else if body_counts.len() > 1 && body_counts[0] > 0 {
        let mut targets = Vec::new();
        let mut above = n;
        for (level, &b) in body_counts.iter().enumerate().skip(1) {
            let t = level_target(n, b, body_counts[0], level, power).max(WEARABLE_MIN_VERTICES).min(above.saturating_sub(1));
            if t < WEARABLE_MIN_VERTICES {
                break;
            }
            targets.push(t);
            above = t;
        }
        if !targets.is_empty() {
            let settings = gf_geom::decimate::Settings {
                target_vertices: targets[0],
                min_angle_deg: 4.0,
                max_angle_deg: 170.0,
                max_normal_turn_deg: 45.0,
                boundary_weight: 100.0,
                improve_below_deg: 20.0,
                flip_flat_deg: 15.0,
            };
            for level in gf_geom::decimate::decimate_levels(vec![garment.to_vec()], &triangles, &uvs, &settings, None, &targets[1..], None) {
                out.push((level.kept, level.triangles, level.triangle_uvs));
            }
        }
    }
    if !textured {
        for level in &mut out {
            level.2 = vec![[[0.0f32, 0.0]; 3]; level.1.len()];
        }
    }
    out
}

const CARD_LARGEST_SHARE: f64 = 0.25;

type Card = (f64, Vec<usize>, std::collections::BTreeSet<u32>);

type LevelSet = (usize, Vec<[u32; 3]>, Vec<[gf_geom::Uv; 3]>);

fn set_ladder(item: &gf_io::wearable_store::Wearable, garment: &[Point], first: (Vec<[u32; 3]>, Vec<[gf_geom::Uv; 3]>), body_counts: &[usize], power: f64) -> Vec<GarmentLevel> {
    let mut sets: Vec<LevelSet> = vec![(0, first.0, first.1)];
    for (from, faces) in &item.levels {
        let (t, u) = faces_triangles(item, garment, faces);
        sets.push((*from, t, u));
    }
    let used = |t: &[[u32; 3]]| t.iter().flatten().copied().collect::<std::collections::BTreeSet<u32>>().len();
    let n0 = used(&sets[0].1);
    let orders: Vec<Vec<Card>> = sets.iter().map(|s| card_order(garment, &s.1, false).unwrap_or_default()).collect();
    let mut out: Vec<GarmentLevel> = vec![((0..garment.len() as u32).collect(), sets[0].1.clone(), sets[0].2.clone())];
    let mut above = n0;
    for (level, &b) in body_counts.iter().enumerate().skip(1) {
        let k = sets.iter().rposition(|s| s.0 <= level).unwrap_or(0);
        let target = level_target(n0, b, body_counts[0], level, power).max(WEARABLE_MIN_VERTICES).min(above);
        let next = card_prefix(&orders[k], &sets[k].1, &sets[k].2, target);
        above = next.0.len();
        out.push(next);
    }
    out
}

fn card_order(garment: &[Point], triangles: &[[u32; 3]], check_share: bool) -> Option<Vec<Card>> {
    let n = garment.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn root(parent: &mut [u32], mut v: u32) -> u32 {
        while parent[v as usize] != v {
            parent[v as usize] = parent[parent[v as usize] as usize];
            v = parent[v as usize];
        }
        v
    }
    for t in triangles {
        for k in 1..3 {
            let (a, b) = (root(&mut parent, t[0]), root(&mut parent, t[k]));
            if a != b {
                parent[a as usize] = b;
            }
        }
    }
    let mut cards: HashMap<u32, (f64, Vec<usize>, std::collections::BTreeSet<u32>)> = HashMap::new();
    for (i, t) in triangles.iter().enumerate() {
        let c = cards.entry(root(&mut parent, t[0])).or_insert_with(|| (0.0, Vec::new(), Default::default()));
        let [a, b, d] = t.map(|v| garment[v as usize]);
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let w = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
        c.0 += 0.5 * ((u[1] * w[2] - u[2] * w[1]).powi(2) + (u[2] * w[0] - u[0] * w[2]).powi(2) + (u[0] * w[1] - u[1] * w[0]).powi(2)).sqrt();
        c.1.push(i);
        c.2.extend(t.iter().copied());
    }
    let mut order: Vec<Card> = cards.into_values().collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    if check_share && order.iter().map(|c| c.2.len()).max().unwrap_or(n) as f64 > CARD_LARGEST_SHARE * n as f64 {
        return None;
    }
    let centre = |c: &(f64, Vec<usize>, std::collections::BTreeSet<u32>)| -> Point {
        let k = c.2.len().max(1) as f64;
        c.2.iter().fold([0.0; 3], |a, &v| [a[0] + garment[v as usize][0] / k, a[1] + garment[v as usize][1] / k, a[2] + garment[v as usize][2] / k])
    };
    let centres: Vec<Point> = order.iter().map(centre).collect();
    let mut spread: Vec<usize> = vec![0];
    let mut gap: Vec<f64> = centres.iter().map(|c| (0..3).map(|k| (c[k] - centres[0][k]).powi(2)).sum::<f64>()).collect();
    while spread.len() < order.len() {
        let next = (0..order.len()).filter(|i| !spread.contains(i)).max_by(|&a, &b| gap[a].total_cmp(&gap[b])).unwrap_or(0);
        spread.push(next);
        for (i, g) in gap.iter_mut().enumerate() {
            *g = g.min((0..3).map(|k| (centres[i][k] - centres[next][k]).powi(2)).sum::<f64>());
        }
    }
    Some(spread.into_iter().map(|i| order[i].clone()).collect())
}

fn card_prefix(order: &[Card], triangles: &[[u32; 3]], uvs: &[[gf_geom::Uv; 3]], target: usize) -> GarmentLevel {
    let mut keep: std::collections::BTreeSet<u32> = Default::default();
    let mut tris: Vec<usize> = Vec::new();
    for card in order {
        if !keep.is_empty() && keep.len() + card.2.len() > target {
            break;
        }
        keep.extend(card.2.iter().copied());
        tris.extend(card.1.iter().copied());
    }
    let kept: Vec<u32> = keep.into_iter().collect();
    let local: HashMap<u32, u32> = kept.iter().enumerate().map(|(i, &v)| (v, i as u32)).collect();
    tris.sort_unstable();
    (kept, tris.iter().map(|&i| triangles[i].map(|v| local[&v])).collect(), tris.iter().map(|&i| uvs[i]).collect())
}

fn card_levels(garment: &[Point], triangles: &[[u32; 3]], uvs: &[[gf_geom::Uv; 3]], body_counts: &[usize], power: f64) -> Option<Vec<GarmentLevel>> {
    card_levels_with(garment, triangles, uvs, body_counts, power, true)
}

fn card_levels_unchecked(garment: &[Point], triangles: &[[u32; 3]], uvs: &[[gf_geom::Uv; 3]], body_counts: &[usize], power: f64) -> Option<Vec<GarmentLevel>> {
    card_levels_with(garment, triangles, uvs, body_counts, power, false)
}

fn card_levels_with(garment: &[Point], triangles: &[[u32; 3]], uvs: &[[gf_geom::Uv; 3]], body_counts: &[usize], power: f64, check_share: bool) -> Option<Vec<GarmentLevel>> {
    let n = garment.len();
    let order = card_order(garment, triangles, check_share)?;
    let mut out = Vec::new();
    let mut above = n;
    for (level, &b) in body_counts.iter().enumerate().skip(1) {
        let target = level_target(n, b, body_counts[0], level, power).max(WEARABLE_MIN_VERTICES).min(above);
        let next = card_prefix(&order, triangles, uvs, target);
        above = next.0.len();
        out.push(next);
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn binding_influences(item: &gf_io::wearable_store::Wearable, by_obj: &HashMap<u32, gf_core::body_rig::Influences>, cap: usize) -> Vec<gf_core::body_rig::Influences> {
    let none: Vec<(usize, f64)> = Vec::new();
    item.binding
        .bound
        .iter()
        .map(|b| {
            let parts: Vec<(f64, &[(usize, f64)])> = (0..3).map(|k| (b.weights[k], by_obj.get(&b.vertices[k]).map(Vec::as_slice).unwrap_or(&none))).collect();
            let x = gf_core::body_rig::strongest(&gf_core::body_rig::mix(&parts), cap);
            if x.is_empty() { vec![(0, 1.0)] } else { x }
        })
        .collect()
}

fn node_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

const LOD_PART_NAMES: [&str; 3] = ["Head", "Body", "Genitals"];

pub fn worn_node_names(names: &[&str]) -> Vec<(String, String)> {
    let bases: std::collections::HashSet<String> = names.iter().map(|n| node_safe(n)).collect();
    let mut taken: std::collections::HashSet<String> = LOD_PART_NAMES.iter().map(|s| s.to_string()).collect();
    names
        .iter()
        .map(|name| {
            let base = node_safe(name);
            if taken.insert(base.clone()) {
                return (name.to_string(), base);
            }
            let mut k = 2;
            while bases.contains(&format!("{base}_{k}")) || taken.contains(&format!("{base}_{k}")) {
                k += 1;
            }
            taken.insert(format!("{base}_{k}"));
            (format!("{name}_{k}"), format!("{base}_{k}"))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn garment_lod(item: &gf_io::wearable_store::Wearable, positions: &[Point], kept: &[u32], triangles: &[[u32; 3]], uvs: &[[gf_geom::Uv; 3]], by_obj: Option<&HashMap<u32, gf_core::body_rig::Influences>>, joint: Option<usize>, material: usize, pin: Option<&[f32]>, override_skin: Option<&[gf_core::body_rig::Influences]>, cap: usize, shapes: Option<(&[Vec<Point>], usize)>) -> Lod {
    let normals = super::wearable::vertex_normals(positions, triangles);
    let surface = gm::split_seams(triangles, uvs);
    let morphs: Vec<MorphData> = match shapes {
        Some((deltas, total)) => (0..total)
            .map(|k| match deltas.get(k) {
                Some(d) => {
                    let moved: Vec<Point> = positions.iter().zip(kept).map(|(p, &o)| [p[0] + d[o as usize][0], p[1] + d[o as usize][1], p[2] + d[o as usize][2]]).collect();
                    let n = super::wearable::vertex_normals(&moved, triangles);
                    MorphData {
                        positions: surface.source.iter().map(|&v| gm::to_gltf(d[kept[v as usize] as usize])).collect(),
                        normals: surface.source.iter().map(|&v| delta(normals[v as usize], n[v as usize])).collect(),
                    }
                }
                None => MorphData { positions: vec![[0.0; 3]; surface.source.len()], normals: vec![[0.0; 3]; surface.source.len()] },
            })
            .collect(),
        None => Vec::new(),
    };
    let skin = by_obj.map(|w| {
        if let Some(j) = joint {
            return skin_data(&vec![[(j, 1.0)].as_slice(); surface.source.len()]);
        }
        if let Some(o) = override_skin {
            let infl: Vec<&[(usize, f64)]> = surface.source.iter().map(|&v| o[kept[v as usize] as usize].as_slice()).collect();
            return skin_data(&infl);
        }
        let none: Vec<(usize, f64)> = Vec::new();
        let infl: Vec<gf_core::body_rig::Influences> = surface
            .source
            .iter()
            .map(|&v| {
                let b = &item.binding.bound[kept[v as usize] as usize];
                let parts: Vec<(f64, &[(usize, f64)])> = (0..3).map(|k| (b.weights[k], w.get(&b.vertices[k]).map(Vec::as_slice).unwrap_or(&none))).collect();
                let x = gf_core::body_rig::strongest(&gf_core::body_rig::mix(&parts), cap);
                if x.is_empty() { vec![(0, 1.0)] } else { x }
            })
            .collect();
        skin_data(&infl.iter().map(Vec::as_slice).collect::<Vec<_>>())
    });
    let name = node_safe(&item.manifest.name);
    Lod {
        name,
        positions: surface.source.iter().map(|&v| gm::to_gltf(positions[v as usize])).collect(),
        normals: surface.source.iter().map(|&v| gm::to_gltf(normals[v as usize])).collect(),
        uvs: surface.uvs.clone(),
        indices: surface.indices,
        morphs,
        skin,
        material: Some(material),
        custom: pin.map(|w| vec![("_PIN".to_string(), surface.source.iter().map(|&v| w[v as usize]).collect())]).unwrap_or_default(),
    }
}

fn skin_data(influences: &[&[(usize, f64)]]) -> gltf::SkinData {
    let mut joints = Vec::with_capacity(influences.len());
    let mut weights = Vec::with_capacity(influences.len());
    let wide = influences.iter().any(|i| i.len() > 4);
    let (mut joints_1, mut weights_1) = (Vec::new(), Vec::new());
    for inf in influences {
        let (mut j, mut w) = ([0u8; 8], [0.0f32; 8]);
        for (k, &(joint, weight)) in inf.iter().take(8).enumerate() {
            j[k] = joint as u8;
            w[k] = weight as f32;
        }
        joints.push([j[0], j[1], j[2], j[3]]);
        weights.push([w[0], w[1], w[2], w[3]]);
        if wide {
            joints_1.push([j[4], j[5], j[6], j[7]]);
            weights_1.push([w[4], w[5], w[6], w[7]]);
        }
    }
    gltf::SkinData { joints, weights, joints_1, weights_1 }
}

fn body_options(opts: &Options) -> Result<Option<(gf_core::body::BodyPack, Value, gf_core::body::Controls)>, String> {
    let Some(dir) = opts.get("body") else {
        if let Some(k) = BODY_KEYS.iter().find(|k| opts.contains_key(**k)) {
            return Err(format!("--{k} needs --body PACK"));
        }
        return Ok(None);
    };
    let (manifest, pack) = gf_io::body::load(Path::new(dir))?;
    let controls = gf_core::body::Controls {
        blend_m: number(opts, "body-blend-mm", 60.0)? / 1000.0,
        neck_offset_m: number(opts, "body-neck-offset-mm", 0.0)? / 1000.0,
        head_scale: number(opts, "head-scale", 1.0)?,
        body_scale: number(opts, "body-scale", 1.0)?,
        smooth: number(opts, "body-smooth", 0.0)?.round().max(0.0) as usize,
        tangent: number(opts, "body-tangent", 0.5)?,
    };
    controls.check()?;
    Ok(Some((pack, manifest, controls)))
}
const LID_FRONT_DEG: f64 = 75.0;
const FACING_ROUNDS: usize = 8;
const UNTANGLE_ITERATIONS: usize = 200;
const UNTANGLE_MAX_MM: f64 = 2.0;
const STATE_UNTANGLE_ITERATIONS: usize = 400;
const STATE_UNTANGLE_MAX_MM: f64 = 4.0;
const TOUCH_ROUNDS: usize = 4;
const SETTLE_ROUNDS: usize = 4;
const TOUCH_MARGIN: f64 = 1e-5;
const WEIGHT_STEPS: f64 = 65536.0;
const EYE_RINGS: u32 = 16;
const EYE_SEGMENTS: u32 = 24;
const NORMAL_FLOOR: f32 = 1e-3;
pub const GAME_GATES: &[&str] = &["triq", "uv", "census", "seams"];

pub fn verdict(command: &str, gates: Value, failed: Vec<String>, extra: Value) -> Value {
    let pass = failed.is_empty();
    let mut out = json!({"ok": pass, "command": command, "pass": pass, "gates": gates, "failed": failed});
    if !pass {
        out["error"] = json!(format!("gates failed: {}", out["failed"].as_array().unwrap().iter().map(|v| v.as_str().unwrap_or("")).collect::<Vec<_>>().join(", ")));
    }
    if let Value::Object(map) = extra {
        for (k, v) in map {
            out[k] = v;
        }
    }
    out
}

pub fn gates_shell(opts: &Options) -> Result<Value, String> {
    only(opts, "gates shell", &[SHELL_KEYS])?;
    let limits = ShellLimits {
        fold_tolerance: count(opts, "fold-tolerance", 10)?,
        inner_tolerance: count(opts, "inner-tolerance", 15)?,
        rough_mm: number(opts, "rough-mm", 0.02)?,
        rough_relative: number(opts, "rough-rel", 0.05)?,
        rough_tolerance: count(opts, "rough-tolerance", 200)?,
    };
    let dense = Dense::load(Path::new(need(opts, "dense")?))?;
    let quads = dense.quads()?;
    let before = dense.positions_from(need(opts, "before")?)?;
    let after = dense.positions_from(need(opts, "after")?)?;
    let report = gates::shell(&before, &after, &quads, &limits)?;
    gates::check_frame(&before, report.tip)?;
    let failed = if report.pass { Vec::new() } else { vec!["shell".to_string()] };
    let failures = report.failures.clone();
    Ok(verdict("gates shell", json!({"shell": report}), failed, json!({"failures": failures})))
}

pub fn gates_game(opts: &Options) -> Result<Value, String> {
    only(opts, "gates game", &[GAME_KEYS])?;
    let chosen: Vec<String> = match opts.get("gates") {
        Some(list) => list.split(',').map(str::to_string).collect(),
        None => GAME_GATES.iter().map(|s| s.to_string()).collect(),
    };
    if let Some(bad) = chosen.iter().find(|g| !GAME_GATES.contains(&g.as_str())) {
        return Err(format!("--gates takes a list of {}, got {bad}", GAME_GATES.join(",")));
    }
    let seam_limit = number(opts, "seam-limit-mm", 0.05)?;
    let dense = Dense::load(Path::new(need(opts, "dense")?))?;
    let base = game_base::load(Path::new(need(opts, "base")?))?;
    let face = dense.positions_from(need(opts, "face")?)?;
    let tip = dense.nose_tip(&face, count(opts, "tip-vertex", dense::NOSE_TIP_VERTEX)?)?;
    gates::check_frame(&face, tip)?;
    let path = Path::new(need(opts, "obj")?);
    let mesh = obj::read(path)?;
    if mesh.positions.len() != base.kept.len() {
        return Err(format!("{} has {} vertices, the game base keeps {}", path.display(), mesh.positions.len(), base.kept.len()));
    }
    let own_triangles = match opts.get("triangles").map(String::as_str).unwrap_or("base") {
        "base" => false,
        "obj" => true,
        other => return Err(format!("--triangles must be base or obj, got {other}")),
    };
    let triangles = if own_triangles {
        let own = mesh.triangles();
        if own.iter().flatten().any(|&i| i as usize >= mesh.positions.len()) {
            return Err(format!("a triangle of {} indexes past its vertices", path.display()));
        }
        own
    } else {
        if mesh.triangles() != base.triangles {
            return Err(format!("the triangles of {} differ from the game base's (--triangles obj reads a re-triangulated mesh)", path.display()));
        }
        base.triangles.clone()
    };
    let uvs = mesh.corner_uvs();
    let game = &mesh.positions;
    let mut out = serde_json::Map::new();
    let mut failed = Vec::new();
    for name in &chosen {
        let (value, pass) = match name.as_str() {
            "triq" => {
                let r = gates::triangle_quality(game, &triangles, tip);
                (json!(r), r.pass)
            }
            "uv" => {
                let r = gates::uv_health(game, &triangles, &uvs);
                (json!(r), r.pass)
            }
            "census" => {
                let r = gates::census_on(&face, &dense.triangles, &base, &triangles, game, tip);
                (json!(r), r.pass)
            }
            _ => {
                let surface = DenseSurface { positions: &face, triangles: &dense.triangles, triangle_uvs: &dense.triangle_uvs };
                let r = gates::seams(game, &triangles, &uvs, (&base.triangles, &base.triangle_uvs), &surface, tip, seam_limit);
                (json!(r), r.pass)
            }
        };
        if !pass {
            failed.push(name.clone());
        }
        out.insert(name.clone(), value);
    }
    let mut extra = json!({"tip_m": tip, "obj": path.display().to_string()});
    if own_triangles {
        extra["triangles"] = json!({"source": "obj", "count": triangles.len(), "differ_from_base": triangles != base.triangles});
    }
    let mut report = verdict("gates game", Value::Object(out), failed, extra);
    if cells_flag(opts)? {
        let cells = crate::grid::Cells::new(&dense.positions, &base.kept, &triangles)?;
        let n = cells.annotate(&mut report["gates"]);
        report["cells"] = json!({"chart": cells.chart.definition(), "annotated": n, "triangles": if own_triangles { "obj" } else { "base" }});
    }
    Ok(report)
}

fn glb_game_vertices(indices: &[u32], vertices: usize, triangles: &[[u32; 3]]) -> Result<Vec<u32>, String> {
    if indices.len() != triangles.len() * 3 {
        return Err(format!("{} triangles, the game base has {}", indices.len() / 3, triangles.len()));
    }
    let mut out = vec![u32::MAX; vertices];
    for (k, &i) in indices.iter().enumerate() {
        let g = triangles[k / 3][k % 3];
        let slot = out.get_mut(i as usize).ok_or("an index runs past the vertices")?;
        if *slot != u32::MAX && *slot != g {
            return Err(format!("vertex {i} sits on game vertices {} and {g}: the triangles do not follow the game base's order", *slot));
        }
        *slot = g;
    }
    Ok(out)
}

pub fn gates_path(opts: &Options) -> Result<Value, String> {
    let default = gf_core::placement::DEFAULT.to_string();
    let given = opts.get("placement").map(String::as_str).unwrap_or(&default);
    let version = PlacementVersion::parse(given)?;
    let mut allowed: Vec<&[&str]> = vec![PATH_KEYS];
    allowed.extend_from_slice(placement_keys(version.name));
    only(opts, &format!("gates path --placement {given}"), &allowed)?;
    let placement = placer(opts, version)?;
    let steps = count(opts, "steps", 20)?;
    if steps == 0 {
        return Err("--steps must be at least 1".into());
    }
    let limit = count(opts, "pop-limit", 10)?;
    let dense = Dense::load(Path::new(need(opts, "dense")?))?;
    let base = game_base::load(Path::new(need(opts, "base")?))?;
    let start = dense.positions_from(need(opts, "start")?)?;
    let delta = dense::read_points(Path::new(need(opts, "delta")?))?;
    if delta.len() != start.len() {
        return Err(format!("--delta has {} vertices, the dense base {}", delta.len(), start.len()));
    }
    let plant = match opts.get("plant") {
        Some(text) => {
            let parts: Vec<&str> = text.split(',').map(str::trim).collect();
            let parsed = match parts.as_slice() {
                [s, v, mm] => s.parse::<usize>().ok().zip(v.parse::<usize>().ok()).zip(mm.parse::<f64>().ok().filter(|x| x.is_finite())),
                _ => None,
            };
            let ((s, v), mm) = parsed.ok_or_else(|| format!("--plant takes STEP,GAME_VERTEX,MM, got {text}"))?;
            if s > steps || v >= base.kept.len() {
                return Err(format!("--plant {text}: the step must be at most {steps} and the vertex below {}", base.kept.len()));
            }
            Some((s, v, mm))
        }
        None => None,
    };
    let mesh = DenseMesh { triangles: &dense.triangles, triangle_uvs: &dense.triangle_uvs };
    let mut placed = Vec::new();
    let mut subset = Vec::new();
    for k in 0..=steps {
        crate::jobs::progress("place", k as u64, steps as u64 + 1, "path step");
        let t = k as f64 / steps as f64;
        let shape: Vec<Point> = start.iter().zip(&delta).map(|(s, d)| [0, 1, 2].map(|i| (s[i] + t * d[i]) as f32 as f64)).collect();
        let mut game = placement.place(&shape, &mesh, &base).game;
        if let Some((_, v, mm)) = plant.filter(|p| p.0 == k) {
            game[v][1] -= mm / 1000.0;
        }
        placed.push(game);
        subset.push(base.kept.iter().map(|&i| shape[i as usize]).collect::<Vec<_>>());
    }
    crate::jobs::progress("place", steps as u64 + 1, steps as u64 + 1, "path step");
    let report = gates::path_pops(&placed, &subset, limit)?;
    let failed = if report.pass { Vec::new() } else { vec!["path".to_string()] };
    let planted = plant.map(|(s, v, mm)| json!({"step": s, "game_vertex": v, "mm_forward": mm}));
    Ok(verdict("gates path", json!({"path": report}), failed, json!({"placement_version": placement.version().to_string(), "plant": planted})))
}

fn list_arg(text: &str) -> Result<Vec<String>, String> {
    if let Some(path) = text.strip_prefix('@') {
        let body = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        return serde_json::from_str(&body).map_err(|e| format!("{path}: expected a JSON list of target ids: {e}"));
    }
    Ok(text.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
}

struct Level<'a> {
    name: String,
    mesh: &'a Decimated,
    map: Vec<u32>,
    uvs: Vec<[Uv; 3]>,
    triangles: Vec<[u32; 3]>,
}

fn lod_state(level: &Level, game0: &[Point]) -> (Vec<Point>, Vec<Point>) {
    let game: Vec<Point> = level.map.iter().map(|&j| game0[j as usize]).collect();
    let normals = gm::game_normals(&game, &level.triangles);
    (game, normals)
}

fn uv_slip(neutral: &[[Uv; 3]], moved: &[[Uv; 3]]) -> Value {
    let mut d: Vec<f64> = neutral
        .iter()
        .zip(moved)
        .flat_map(|(a, b)| (0..3).map(move |c| (((a[c][0] - b[c][0]) as f64).powi(2) + ((a[c][1] - b[c][1]) as f64).powi(2)).sqrt()))
        .collect();
    d.sort_by(f64::total_cmp);
    let n = d.len().max(1);
    json!({"corners": d.len(), "over_1e-4": d.iter().filter(|x| **x > 1e-4).count(), "max_uv": d.last().copied().unwrap_or(0.0),
           "p99_uv": d.get(((n - 1) as f64 * 0.99) as usize).copied().unwrap_or(0.0),
           "max_texels_2048": d.last().copied().unwrap_or(0.0) * 2048.0})
}

fn eye_pairs(given: &str, names: &[String]) -> Result<Vec<Vec<usize>>, String> {
    match given {
        "default" => Ok(ch::default_eye_groups(names)),
        "none" => Ok(Vec::new()),
        list => list
            .split(',')
            .map(|group| {
                let members: Vec<&str> = group.trim().split('+').collect();
                if members.len() < 2 {
                    return Err(format!("--eye-pairs takes default, none or NAME+NAME[+NAME],...; got {group}"));
                }
                let mut ids = Vec::new();
                for n in members {
                    let k = names.iter().position(|m| m == n.trim()).ok_or_else(|| format!("--eye-pairs names {n}, which is not one of the exported morphs"))?;
                    if ids.contains(&k) {
                        return Err(format!("--eye-pairs names {n} twice in {group}"));
                    }
                    ids.push(k);
                }
                Ok(ids)
            })
            .collect(),
    }
}

fn neck_loop(triangles: &[[u32; 3]], game: &[Point]) -> Result<Vec<u32>, String> {
    let loops = gf_core::rig::boundary_loops(triangles);
    let mean_up = |l: &Vec<u32>| l.iter().map(|&v| game[v as usize][2]).sum::<f64>() / l.len() as f64;
    loops.into_iter().min_by(|a, b| mean_up(a).total_cmp(&mean_up(b))).ok_or_else(|| "the game base has no open boundary for the neck".to_string())
}

fn mean_point(points: impl Iterator<Item = Point>) -> Point {
    let mut sum = [0.0; 3];
    let mut n = 0.0;
    for p in points {
        for k in 0..3 {
            sum[k] += p[k];
        }
        n += 1.0;
    }
    sum.map(|s| s / n)
}

pub fn gates_facing(opts: &Options) -> Result<Value, String> {
    only(opts, "gates facing", &[&["glb", "states"]])?;
    let path = need(opts, "glb")?;
    let states = opts.get("states").map(String::as_str).unwrap_or("neutral");
    if !matches!(states, "neutral" | "all") {
        return Err(format!("--states must be neutral or all, got {states}"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (_, meshes) = gltf::read_glb(&bytes)?;
    let mut failed = Vec::new();
    let mut rows = Vec::new();
    for mesh in &meshes {
        if mesh.normals.is_empty() {
            continue;
        }
        let tris: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        let to64 = |v: &[[f32; 3]]| -> Vec<Point> { v.iter().map(|p| p.map(f64::from)).collect() };
        let count = |p: &[Point], n: &[Point]| tris.iter().filter(|t| gm::facing_dot(p, n, t) < 0.0).count();
        let (p0, n0) = (to64(&mesh.positions), to64(&mesh.normals));
        let neutral = count(&p0, &n0);
        let mut morph_counts = serde_json::Map::new();
        let mut worst = 0usize;
        for (k, m) in mesh.morphs.iter().enumerate() {
            let p: Vec<Point> = p0.iter().zip(&m.positions).map(|(a, d)| [0, 1, 2].map(|i| a[i] + d[i] as f64)).collect();
            let n: Vec<Point> = n0.iter().zip(&m.normals).map(|(a, d)| [0, 1, 2].map(|i| a[i] + d[i] as f64)).collect();
            let c = count(&p, &n);
            worst = worst.max(c);
            morph_counts.insert(mesh.morph_names.get(k).cloned().unwrap_or_else(|| k.to_string()), json!(c));
        }
        if neutral > 0 || (states == "all" && worst > 0) {
            failed.push(mesh.name.clone());
        }
        rows.push(json!({"mesh": mesh.name, "triangles": tris.len(), "against_vertex_normals": neutral,
                         "morph_states_worst": worst, "morph_states": morph_counts}));
    }
    if rows.is_empty() {
        return Err(format!("{path}: no mesh with normals to check"));
    }
    Ok(verdict("gates facing", json!({"facing": rows}), failed, json!({"glb": path, "states": states})))
}

pub fn from_gltf(p: [f32; 3]) -> Point {
    [f64::from(p[0]), -f64::from(p[2]), f64::from(p[1])]
}

pub fn lid_settings(opts: &Options) -> Result<(f64, f64), String> {
    let front = number(opts, "front-deg", LID_FRONT_DEG)?;
    if front > 90.0 {
        return Err(format!("--front-deg must be at most 90, got {front}"));
    }
    Ok((front, number(opts, "tolerance-mm", 0.0)? / 1000.0))
}

pub fn gates_lids(opts: &Options) -> Result<Value, String> {
    only(opts, "gates lids", &[LIDS_GATE_KEYS])?;
    let path = need(opts, "glb")?;
    let eyes = gf_io::load_eyes(Path::new(need(opts, "eyes")?))?;
    let states = opts.get("states").map(String::as_str).unwrap_or("all");
    if !matches!(states, "neutral" | "all") {
        return Err(format!("--states must be neutral or all, got {states}"));
    }
    let (front, tolerance) = lid_settings(opts)?;
    let cells = if cells_flag(opts)? {
        let dense = Dense::load(Path::new(need(opts, "dense").map_err(|e| format!("--cells on {e}"))?))?;
        let base = game_base::load(Path::new(need(opts, "base").map_err(|e| format!("--cells on {e}"))?))?;
        Some(crate::grid::Cells::new(&dense.positions, &base.kept, &base.triangles)?)
    } else {
        if let Some(k) = ["dense", "base"].iter().find(|k| opts.contains_key(**k)) {
            return Err(format!("--{k} is read only with --cells on"));
        }
        None
    };
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (_, meshes) = gltf::read_glb(&bytes)?;
    let mut failed = Vec::new();
    let mut rows = Vec::new();
    let mut annotated = 0usize;
    for mesh in meshes.iter().filter(|m| !m.normals.is_empty() && !m.name.starts_with("Eye_")) {
        let mut seen: HashMap<[u32; 3], ()> = HashMap::new();
        let unique: Vec<usize> = (0..mesh.positions.len()).filter(|&i| seen.insert(mesh.positions[i].map(f32::to_bits), ()).is_none()).collect();
        let check = |dp: Option<&MorphData>| {
            let p: Vec<Point> = unique.iter().map(|&i| {
                let d = dp.map_or([0.0; 3], |m| m.positions[i]);
                from_gltf([0, 1, 2].map(|k| mesh.positions[i][k] + d[k]))
            }).collect();
            let n: Vec<Point> = unique.iter().map(|&i| {
                let d = dp.map_or([0.0; 3], |m| m.normals[i]);
                from_gltf([0, 1, 2].map(|k| mesh.normals[i][k] + d[k]))
            }).collect();
            lids::lid_check(&p, &n, lids::Ids::Unknown, &eyes, front, tolerance)
        };
        let neutral = check(None);
        let mut morph_counts = serde_json::Map::new();
        let (mut worst, mut failing, mut deepest) = (0usize, 0usize, 0.0f64);
        let mut morph_inside: Vec<usize> = Vec::new();
        if states == "all" {
            for (k, m) in mesh.morphs.iter().enumerate() {
                let c = check(Some(m));
                worst = worst.max(c.inside);
                failing += (c.inside > 0) as usize;
                deepest = deepest.max(c.deepest_mm);
                morph_counts.insert(mesh.morph_names.get(k).cloned().unwrap_or_else(|| k.to_string()), json!(c.inside));
                if cells.is_some() {
                    morph_inside.extend(&c.inside_vertices);
                }
            }
        }
        if neutral.inside > 0 || worst > 0 {
            failed.push(mesh.name.clone());
        }
        let mut row = json!({"mesh": mesh.name, "vertices": unique.len(), "neutral_inside": neutral.inside, "neutral_deepest_mm": neutral.deepest_mm,
                         "candidates": neutral.candidates, "morph_states_worst": worst, "morph_states_failing": failing,
                         "morph_states_deepest_mm": deepest, "morph_states": morph_counts});
        if let Some(cells) = &cells {
            match glb_game_vertices(&mesh.indices, mesh.positions.len(), &cells.triangles) {
                Ok(game_of) => {
                    let tally = |list: &[usize]| -> Value {
                        let mut m: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
                        for &i in list {
                            let g = game_of[unique[i]];
                            let name = cells.game_cell(g as usize).map_or("none".to_string(), gf_geom::face_chart::cell_name);
                            *m.entry(name).or_default() += 1;
                        }
                        json!(m)
                    };
                    let mut games: Vec<u32> = neutral.inside_vertices.iter().map(|&i| game_of[unique[i]]).collect();
                    games.sort_unstable();
                    games.dedup();
                    annotated += neutral.inside_vertices.len() + morph_inside.len();
                    row["cells"] = json!({"neutral_inside_game_vertices": games, "neutral_inside_cells": tally(&neutral.inside_vertices),
                                          "morph_inside_cells": tally(&morph_inside)});
                }
                Err(why) => row["cells"] = json!({"error": format!("{}: {why}; cells are read for the finest level only", mesh.name)}),
            }
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err(format!("{path}: no mesh with normals to check"));
    }
    let rule = "a vertex fails when it lies within 0.5..1.3 eye radii of an eye centre, within front-deg of its gaze, its normal points away from the centre, and it is closer to the centre than the larger of the eye radius and the eye mesh's outermost surface along that direction, by more than tolerance-mm";
    let mut report = verdict("gates lids", json!({"lids": rows}), failed, json!({"glb": path, "states": states, "front_deg": front, "tolerance_mm": tolerance * 1000.0, "rule": rule}));
    if let Some(cells) = &cells {
        report["cells"] = json!({"chart": cells.chart.definition(), "annotated": annotated,
                                 "rule": "a glTF vertex is the game vertex at the same triangle corner (the finest level's triangles follow the game base's order); a level that does not is reported with an error"});
    }
    Ok(report)
}

struct LidRun {
    eyes: Vec<lids::Eye>,
    step: f64,
    max: f64,
    front: f64,
    tolerance: f64,
    smooth: usize,
    kept: Vec<u32>,
    cleared: f64,
}

fn lid_check_game(run: &LidRun, game: &[Point], map: &[u32], triangles: &[[u32; 3]]) -> lids::LidCheck {
    let normals = gm::game_normals(game, triangles);
    let ids: Vec<u32> = map.iter().map(|&j| run.kept.get(j as usize).copied().unwrap_or(u32::MAX)).collect();
    lids::lid_check(game, &normals, lids::Ids::Of(&ids), &run.eyes, run.front, run.tolerance)
}

fn lid_check_lods(run: &LidRun, game: &[Point], lods: &[(&[u32], &[[u32; 3]])]) -> lids::LidCheck {
    let mut total = lids::LidCheck { front_deg: run.front, tolerance_mm: run.tolerance * 1000.0, ..Default::default() };
    for (map, triangles) in lods {
        let local: Vec<Point> = map.iter().map(|&j| game[j as usize]).collect();
        let c = lid_check_game(run, &local, map, triangles);
        total.vertices += c.vertices;
        total.candidates += c.candidates;
        total.inside += c.inside;
        total.deepest_mm = total.deepest_mm.max(c.deepest_mm);
        total.inside_vertices.extend(c.inside_vertices.iter().map(|&i| map[i] as usize));
    }
    total.pass = total.inside == 0;
    total
}

fn lid_touch_up(run: &LidRun, game: &mut [Point], lods: &[(&[u32], &[[u32; 3]])]) -> Value {
    let (mut moved, mut largest, mut rounds) = (0usize, 0.0f64, 0usize);
    for _ in 0..TOUCH_ROUNDS {
        let c = lid_check_lods(run, game, lods);
        if c.pass {
            break;
        }
        rounds += 1;
        let mut vertices = c.inside_vertices;
        vertices.sort_unstable();
        vertices.dedup();
        for g in vertices {
            if let Some(q) = lids::push_out(&run.eyes, game[g], run.kept.get(g).map(|&d| d as usize), run.front, run.tolerance + TOUCH_MARGIN) {
                let p = game[g];
                largest = largest.max(((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2)).sqrt());
                game[g] = q;
                moved += 1;
            }
        }
    }
    let after = lid_check_lods(run, game, lods);
    json!({"rounds": rounds, "moved": moved, "largest_mm": largest * 1000.0, "inside_after": after.inside, "pass": after.pass})
}

fn settle(run: &LidRun, game: &mut [Point], lods: &[(&[u32], &[[u32; 3]])], untangle: Option<(usize, f64)>) -> Value {
    let mut rounds = Vec::new();
    for _ in 0..SETTLE_ROUNDS {
        let touch = lid_touch_up(run, game, lods);
        let mut changed = touch["moved"].as_u64().unwrap_or(0) > 0;
        let mut row = json!({"lids": touch});
        if let Some((iterations, cap)) = untangle {
            let project = |g: u32, p: Point| lids::push_out(&run.eyes, p, run.kept.get(g as usize).map(|&d| d as usize), run.front, run.tolerance + TOUCH_MARGIN).unwrap_or(p);
            let (shift, report) = gm::untangle_projected(game, lods, iterations, cap, &project);
            if report.moved_vertices > 0 {
                changed = true;
                for (p, d) in game.iter_mut().zip(&shift) {
                    for k in 0..3 {
                        p[k] += d[k];
                    }
                }
            }
            row["untangle"] = json!(report);
        }
        rounds.push(row);
        if !changed {
            break;
        }
    }
    let last = lid_check_lods(run, game, lods);
    rounds.push(json!({"final_inside": last.inside}));
    json!(rounds)
}

fn place_clear(
    placement: &dyn Placement,
    run: Option<&LidRun>,
    positions: &[Point],
    dmesh: &DenseMesh,
    base: &Decimated,
    lods: &[(&[u32], &[[u32; 3]])],
) -> (Option<Vec<Point>>, Placed, Value) {
    let placed = placement.place(positions, dmesh, base);
    let Some(run) = run else {
        return (None, placed, Value::Null);
    };
    let first = lid_check_lods(run, &placed.game, lods);
    if first.pass {
        return (None, placed, json!({"inside_before": 0, "collided": false, "pass": true}));
    }
    let mut tried = Vec::new();
    let mut forced: Vec<u32> = first.inside_vertices.iter().map(|&g| base.kept[g]).collect();
    let first_k = if run.cleared > 0.0 { (run.cleared / run.step + 1e-6).floor() as usize + 1 } else { 0 };
    for k in first_k.. {
        let clearance = k as f64 * run.step;
        if clearance > run.max + 1e-12 {
            break;
        }
        let settings = lids::CollideSettings { clearance, front_deg: run.front, smooth_iterations: run.smooth };
        let (moved, stats) = lids::collide_dense_forced(positions, dmesh.triangles, &run.eyes, &settings, &forced);
        let p = placement.place(&moved, dmesh, base);
        let c = lid_check_lods(run, &p.game, lods);
        let mut row = json!({"clearance_mm": clearance * 1000.0, "inside": c.inside, "deepest_mm": c.deepest_mm, "forced": forced.len()});
        if run.eyes.iter().any(|e| e.interior.is_some()) {
            let masked = |d: u32| run.eyes.iter().any(|e| e.rule(Some(d as usize)) == lids::Rule::Skip);
            let gap = |d: u32| run.eyes.iter().map(|e| ((0..3).map(|k| (moved[d as usize][k] - e.centre[k]).powi(2)).sum::<f64>().sqrt() - e.radius) * 1000.0).fold(f64::INFINITY, f64::min);
            row["forced_interior"] = json!(forced.iter().filter(|&&d| masked(d)).count());
            row["inside_interior"] = json!(c.inside_vertices.iter().filter(|&&g| masked(base.kept[g])).count());
            row["inside_dense_gap_mm"] = json!(c.inside_vertices.iter().map(|&g| gap(base.kept[g])).fold(f64::INFINITY, f64::min));
        }
        tried.push(row);
        if c.pass {
            return (
                Some(moved),
                p,
                json!({"inside_before": first.inside, "deepest_before_mm": first.deepest_mm, "collided": true, "clearance_mm": clearance * 1000.0,
                       "dense_pushed": stats.pushed, "dense_deepest_mm": stats.deepest_mm, "dense_smoothed": stats.smoothed, "tried": tried, "pass": true}),
            );
        }
        for &g in &c.inside_vertices {
            let d = base.kept[g];
            if !forced.contains(&d) {
                forced.push(d);
            }
        }
    }
    let report = json!({"inside_before": first.inside, "deepest_before_mm": first.deepest_mm, "collided": false, "tried": tried, "pass": false,
                        "note": "no clearance up to lids-max-mm passed; the dense shape is left untouched"});
    (None, placed, report)
}

fn lid_final(run: &LidRun, levels: &[Level], neutral: &[Point], states: &[Vec<Point>], names: &[String]) -> (Value, bool) {
    let mut rows = Vec::new();
    let mut pass = true;
    for level in levels {
        let pick = |g: &[Point]| -> Vec<Point> { level.map.iter().map(|&j| g[j as usize]).collect() };
        let n = lid_check_game(run, &pick(neutral), &level.map, &level.triangles);
        let checks: Vec<lids::LidCheck> = states.iter().map(|g| lid_check_game(run, &pick(g), &level.map, &level.triangles)).collect();
        let worst = checks.iter().map(|c| c.inside).max().unwrap_or(0);
        let failing: Vec<Value> =
            checks.iter().zip(names).filter(|(c, _)| c.inside > 0).map(|(c, name)| json!({"morph": name, "inside": c.inside, "deepest_mm": c.deepest_mm})).collect();
        pass &= n.inside == 0 && worst == 0;
        rows.push(json!({"node": level.name, "neutral_inside": n.inside, "neutral_deepest_mm": n.deepest_mm, "morph_states_worst": worst,
                         "morph_states_failing": failing}));
    }
    (json!({"lods": rows, "pass": pass}), pass)
}

fn delta(a: Point, b: Point) -> [f32; 3] {
    gm::to_gltf([b[0] - a[0], b[1] - a[1], b[2] - a[2]])
}

fn eye_materials(m: &gf_core::eye_inventory::EyeModel) -> Result<Vec<gltf::Material>, String> {
    crate::eyes::look(m)?
        .into_iter()
        .map(|p| {
            Ok(gltf::Material {
                name: format!("{}_{}", m.id, p.part),
                base_color: p.colour,
                base_texture: p.texture.map(|t| gf_io::png::rgba(t.width, t.height, &t.rgba)).transpose()?,
                normal_texture: None,
                orm_texture: None,
                metallic: 0.0,
                roughness: p.roughness,
                transmission: p.transmission,
                ior: p.ior,
                blend: p.blend,
                alpha_cutoff: None,
                double_sided: false,
                extension: None,
                ..Default::default()
            })
        })
        .collect()
}

fn eye_part_mesh(eye: &lids::Eye, name: &str, joint: Option<usize>, origin: Point, vertices: &[Point]) -> gltf::PartMesh {
    let parts = eye
        .parts
        .iter()
        .filter_map(|p| {
            let material = gf_geom::eyeball::PARTS.iter().position(|n| *n == p.name)?;
            let indices: Vec<u32> = eye.triangles.iter().skip(p.first_triangle).take(p.triangles).flatten().copied().collect();
            Some((indices, material))
        })
        .collect();
    gltf::PartMesh {
        name: name.into(),
        positions: vertices.iter().map(|p| gm::to_gltf([p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]])).collect(),
        normals: eye.vertex_normals().iter().map(|n| gm::to_gltf(*n)).collect(),
        uvs: if eye.uvs.len() == vertices.len() { eye.uvs.iter().map(|u| [u[0] as f32, u[1] as f32]).collect() } else { vec![[0.0, 0.0]; vertices.len()] },
        parts,
        joint,
        translation: [0.0; 3],
    }
}

pub fn export_glb(opts: &Options) -> Result<Value, String> {
    let store = Store::open(Path::new(need(opts, "store")?))?;
    let spec = ch::read_spec(Path::new(need(opts, "spec")?))?;
    let version = PlacementVersion::parse(&spec.base.placement)?;
    let mut allowed: Vec<&[&str]> = vec![GLB_KEYS];
    allowed.extend_from_slice(placement_keys(version.name));
    allowed.push(BODY_KEYS);
    allowed.push(BODY_RIG_KEYS);
    allowed.push(VRM_KEYS);
    allowed.push(super::bake::KEYS);
    allowed.push(super::strands::KEYS);
    if opts.get("lids").map(String::as_str) == Some("auto") {
        allowed.push(LID_EXPORT_KEYS);
        if !placement_keys(version.name).iter().any(|keys| keys.contains(&"eyes")) {
            allowed.push(EYES_KEY);
        }
    }
    only(opts, &format!("export-glb (spec placement {version})"), &allowed)?;
    let mode = Sparse::parse(opts.get("sparse").map(String::as_str).unwrap_or("auto"))?;
    let out = Path::new(need(opts, "out")?);
    let started = std::time::Instant::now();
    let source = match opts.get("macro") {
        Some(p) => Some(ch::read_macro_definition(Path::new(p))?),
        None => None,
    };
    crate::jobs::progress("evaluate", 0, 1, "spec to dense");
    let (mut positions, _, evaluation, pin) = ch::evaluate_traced(&store, &spec, source.as_ref())?;
    let base_eyes = match ch::model_eyes(&store, &spec)? {
        Some(eyes) => Some(eyes),
        None if spec.eyeballs.is_some() => opts.get("eyes").map(|p| gf_io::load_eyes(Path::new(p))).transpose()?,
        None => None,
    };
    let placed_eyes = match base_eyes {
        Some(eyes) => Some(ch::place_eyes(&store, &spec, pin.as_ref(), eyes)?),
        None => None,
    };
    let moved_eyes = placed_eyes.as_ref().map(|(e, _)| e.clone());
    let eyes_report = placed_eyes.and_then(|(_, r)| r);
    let eye_model = spec.eyeballs.as_ref().and_then(|e| e.model.as_ref()).and_then(|m| gf_core::eye_inventory::model(&m.id));
    let mut eye_parts: Vec<gltf::PartMesh> = Vec::new();
    let placement = placer_with(opts, version, moved_eyes.clone())?;
    let (_, dense) = store.load_pack(&spec.base.pack)?;
    let lid_clear_started = std::time::Instant::now();
    let lash_seated = spec.body.as_ref().is_some_and(|b| !b.wearables.is_empty()) && moved_eyes.as_ref().and_then(|eyes| ch::lid_settings(&spec, eyes)).is_some();
    let uncleared = lash_seated.then(|| positions.clone());
    let neutral_clear = moved_eyes.as_ref().and_then(|eyes| ch::clear_lids(&spec, &mut positions, &dense.triangles, eyes));
    let mut lid_clear_seconds = lid_clear_started.elapsed().as_secs_f64();
    let catalog = store.load_catalog(&spec.base.catalog)?;
    let game_ref = spec.base.game_base.clone().ok_or("export-glb needs a spec with base.game_base")?;
    let (manifest, base) = store.load_game(&game_ref)?;
    let mut world: Option<gf_core::body_shape::Similarity> = None;
    let mut shaped_report = Value::Null;
    let mut body_from_spec = false;
    let body = match body_options(opts)? {
        Some(b) => Some(b),
        None => match &spec.body {
            Some(_) => {
                let s = crate::body::spec_body(&store, &spec, source.as_ref(), pin.as_ref())?;
                world = Some(s.similarity);
                shaped_report = s.report;
                body_from_spec = true;
                Some((s.pack, s.manifest, s.controls))
            }
            None => None,
        },
    };
    let head_scale = body.as_ref().map(|(p, _, c)| (p.pivot(), c.head_scale)).filter(|(_, s)| *s != 1.0);
    let facing = opts.get("facing").map(String::as_str).unwrap_or("keep");
    if !matches!(facing, "keep" | "repair" | "repair-states") {
        return Err(format!("--facing must be keep, repair or repair-states, got {facing}"));
    }
    let lid_run = match opts.get("lids").map(String::as_str).unwrap_or("off") {
        "off" => None,
        "auto" => {
            let eyes = match &moved_eyes {
                Some(e) => e.clone(),
                None => gf_io::load_eyes(Path::new(opts.get("eyes").ok_or("--lids auto needs --eyes EYES.json")?))?,
            };
            let step = number(opts, "lids-step-mm", 0.05)? / 1000.0;
            if step <= 0.0 {
                return Err("--lids-step-mm must be positive".into());
            }
            let front = number(opts, "lids-front-deg", LID_FRONT_DEG)?;
            if front > 90.0 {
                return Err(format!("--lids-front-deg must be at most 90, got {front}"));
            }
            Some(LidRun {
                eyes,
                step,
                max: number(opts, "lids-max-mm", 1.0)? / 1000.0,
                front,
                tolerance: number(opts, "lids-tolerance-mm", 0.0)? / 1000.0,
                smooth: count(opts, "lids-smooth", 4)?,
                kept: base.kept.clone(),
                cleared: neutral_clear.as_ref().and(spec.eyeballs.as_ref()).map_or(0.0, |e| e.canonical().lid_clearance_mm / 1000.0),
            })
        }
        other => return Err(format!("--lids must be off or auto, got {other}")),
    };
    let lod0_out = opts.get("lod0-out").map(Path::new);
    let (rigged, face_mode) = match opts.get("rig").map(String::as_str).unwrap_or("none") {
        "none" => (false, false),
        "head" => (true, false),
        "face" | "face2" => (true, true),
        other => return Err(format!("--rig must be none, head, face or face2, got {other}")),
    };
    let face_version = if opts.get("rig").map(String::as_str) == Some("face2") { 2 } else { 1 };
    let bake_settings = super::bake::settings(opts)?;
    let strand_settings = super::strands::settings(opts)?;
    if strand_settings.is_some() && opts.get("format").map(String::as_str) == Some("vrm") {
        return Err("--strands goes with --format glb: the strands are written in the glb's frame, and a .vrm folds the root's scale into its meshes".into());
    }
    if strand_settings.is_some() && !opts.contains_key("body") && spec.body.is_none() {
        return Err("--strands traces the hair a character wears, and this one wears none (no body)".into());
    }
    let groom = match opts.get("groom") {
        Some(path) => {
            if strand_settings.is_none() {
                return Err("--groom grows strands into the --strands file; give --strands OUT.usda too".into());
            }
            Some(super::groom::read(Path::new(path))?)
        }
        None => match spec.body.as_ref().and_then(|b| b.groom.as_ref()) {
            Some(v) if strand_settings.is_some() => Some(super::groom::parse(v).map_err(|e| format!("body.groom: {e}"))?),
            _ => None,
        },
    };
    if groom.is_some()
        && let Some(k) = ["strands-count", "strands-seed", "strands-points"].iter().find(|k| opts.contains_key(**k))
    {
        return Err(format!("--{k} shapes hair traced from cards; a groom grows its own strands (set strands, seed and points in the groom)"));
    }
    let groom_not_grown = groom.is_none() && spec.body.as_ref().is_some_and(|b| b.groom.is_some());
    let mut strand_groups: Vec<(String, Vec<super::strands::Strand>)> = Vec::new();
    let mut strand_rows: Vec<Value> = Vec::new();
    if bake_settings.is_some() && opts.get("format").map(String::as_str) == Some("vrm") {
        return Err("--bake goes with --format glb: a .vrm carries its spring chains as VRMC_springBone for the reader to simulate".into());
    }
    let vrm_meta: Option<Value> = match opts.get("format").map(String::as_str).unwrap_or("glb") {
        "glb" => {
            if let Some(k) = VRM_KEYS[1..].iter().find(|k| opts.contains_key(**k)) {
                return Err(format!("--{k} goes with --format vrm"));
            }
            None
        }
        "vrm" => {
            let author = opts.get("vrm-author").ok_or("--format vrm needs --vrm-author: VRM's meta requires an author, and the avatar is its owner's, not the tool's")?;
            if !opts.contains_key("body-rig") {
                return Err("--format vrm needs --body-rig with a humanoid map (a rig preset other than openpose)".into());
            }
            Some(json!({"name": opts.get("vrm-name").cloned().unwrap_or_else(|| spec.name.clone()), "authors": [author],
                        "licenseUrl": opts.get("vrm-license").map_or(super::vrm::LICENSE, String::as_str)}))
        }
        other => return Err(format!("--format must be glb or vrm, got {other}")),
    };
    let body_cap: usize = match opts.get("body-influences").map(String::as_str) {
        None | Some("8") => 8,
        Some("4") => 4,
        Some(other) => return Err(format!("--body-influences must be 8 or 4, got {other}")),
    };
    let mut body_rig = match (opts.get("body-rig"), opts.get("body-weights")) {
        (None, None) => None,
        (None, Some(_)) => return Err("--body-weights goes with --body-rig".into()),
        (Some(r), w) => {
            let (pack, _, controls) = body.as_ref().filter(|_| world.is_some()).ok_or("--body-rig needs the spec's own body (a makehuman-mode body in the spec), not --body")?;
            let fit = crate::body::head_fit(&store, &spec, source.as_ref(), pack, controls, &positions)?;
            let (rig_json, weights_json, source) = crate::body::rig_source(r, w.map(String::as_str))?;
            let mut br = crate::body::body_rig(pack, controls, &rig_json, &weights_json, source, Some(&fit))?;
            if rigged {
                let keep: Vec<usize> = ["Jaw", "LeftEye", "RightEye"].iter().filter_map(|p| preset_bone(&br, p)).collect();
                let report = crate::body::drop_face_bones(&mut br, &keep);
                br.meta["bones"] = json!(br.rig.bones.len());
                br.meta["face_bones"] = report;
            }
            Some(br)
        }
    };
    let mut eye_bones: [Option<usize>; 2] = [None, None];
    if let (Some(br), Some(eyes), true) = (body_rig.as_mut(), &moved_eyes, spec.eyeballs.is_some()) {
        let map = br.meta["source"]["preset"].as_str().and_then(gf_core::humanoid::godot);
        let find = |profile: &str, fallback: &str| -> Option<usize> {
            let name = map.as_ref().and_then(|m| m.iter().find(|r| r.0 == profile).map(|r| r.1.clone())).unwrap_or_else(|| fallback.to_string());
            br.rig.bones.iter().position(|b| b.name == name)
        };
        let sides = [find("LeftEye", "eye.L"), find("RightEye", "eye.R")];
        let mut placed = Vec::new();
        for eye in eyes {
            let side = if eye.centre[0] >= 0.0 { 0 } else { 1 };
            let Some(j) = sides[side] else { continue };
            let mut centre = [eye.centre];
            if let Some((pivot, s)) = head_scale {
                gf_core::body::scale_about(&mut centre, pivot, s);
            }
            let before = br.heads[j];
            br.heads[j] = centre[0];
            eye_bones[side] = Some(j);
            let moved = ((before[0] - centre[0][0]).powi(2) + (before[1] - centre[0][1]).powi(2) + (before[2] - centre[0][2]).powi(2)).sqrt();
            placed.push(json!({"eye": if side == 0 { "Eye_L" } else { "Eye_R" }, "bone": br.rig.bones[j].name, "joint_moved_mm": moved * 1000.0}));
        }
        if !placed.is_empty() {
            br.meta["eyes"] = json!({"bones": placed, "method": "each eyeball rides its eye bone, whose joint is placed at the eyeball's centre (head scale included)"});
        }
    }
    let mut head_influences: Option<Vec<gf_core::body_rig::Influences>> = match (&body_rig, &body) {
        (Some(br), Some((pack, _, _))) => {
            let quads = store.load_pack_quads(&spec.base.pack)?;
            let points = gf_core::cage::cage_points(&quads, dense.positions.len(), 256)?;
            let none: Vec<(usize, f64)> = Vec::new();
            let mut out = Vec::with_capacity(base.kept.len());
            for &d in &base.kept {
                let terms = points.get(d as usize).ok_or_else(|| format!("game vertex on dense vertex {d}, outside the dense base"))?.terms();
                let mut parts: Vec<(f64, &[(usize, f64)])> = Vec::with_capacity(4);
                for (c, k) in terms {
                    let o = pack.cage_source.get(c as usize).ok_or_else(|| format!("cage corner {c} is outside the body's cage map"))?;
                    parts.push((k, br.by_obj.get(o).map(Vec::as_slice).unwrap_or(&none)));
                }
                out.push(gf_core::body_rig::strongest(&gf_core::body_rig::mix(&parts), body_cap));
            }
            Some(out)
        }
        _ => None,
    };
    let mut body_gltf_rig = body_rig.as_ref().map(|br| gltf::Rig {
        names: br.rig.bones.iter().map(|b| b.name.clone()).collect(),
        parents: br.rig.bones.iter().map(|b| b.parent.as_ref().and_then(|p| br.rig.bones.iter().position(|q| &q.name == p))).collect(),
        global: br.heads.iter().map(|h| gm::to_gltf(*h)).collect(),
        attachments: Vec::new(),
        animations: Vec::new(),
    });
    let correctives = match opts.get("rig-correctives").map(String::as_str) {
        None | Some("off") => false,
        Some("on") if face_version == 2 => true,
        Some("on") => return Err("--rig-correctives goes with --rig face2".into()),
        Some(other) => return Err(format!("--rig-correctives must be on or off, got {other}")),
    };
    if !face_mode && opts.contains_key("rig-rounds") {
        return Err("--rig-rounds goes with --rig face".into());
    }
    let rig_rounds = count(opts, "rig-rounds", 2)?;
    let morph_dir = opts.get("morph-dir").map(Path::new);
    let floor_m = if opts.contains_key("morph-floor") { Some(number(opts, "morph-floor", 0.0)? / 1000.0) } else { None };
    let measured = opts.get("lod-screen").map(String::as_str) == Some("measured");
    let lod_pixels = number(opts, "lod-pixels", 1.0)?;
    let lod_height = number(opts, "lod-height", 1080.0)?;
    if !measured && (opts.contains_key("lod-pixels") || opts.contains_key("lod-height")) {
        return Err("--lod-pixels and --lod-height go with --lod-screen measured".into());
    }
    if measured && (lod_pixels <= 0.0 || lod_height <= 0.0) {
        return Err("--lod-pixels and --lod-height must be positive".into());
    }
    let extended = facing != "keep" || rigged || measured || morph_dir.is_some() || floor_m.is_some() || lid_run.is_some();
    let load = |id: &str| -> Result<gf_core::catalog::SparseTarget, String> {
        if let Some(dir) = morph_dir {
            let path = dir.join(format!("{id}.npz"));
            if path.exists() {
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let target = gf_io::store::sparse_from_npz(&bytes).map_err(|e| format!("{id}: {e}"))?;
                target.check(positions.len()).map_err(|e| format!("{id}: {e}"))?;
                return Ok(target);
            }
        }
        store.load_target(&catalog, id)
    };
    let screens: Vec<f64> = match opts.get("lod-screen") {
        _ if measured => Vec::new(),
        Some(text) => text.split(',').map(|s| s.trim().parse::<f64>().map_err(|_| format!("--lod-screen takes numbers, got {text}"))).collect::<Result<_, _>>()?,
        None => (0..manifest.lods.len()).map(|i| [0.25, 0.1, 0.04].get(i).copied().unwrap_or_else(|| 0.04 * 0.4f64.powi(i as i32 - 2))).collect(),
    };
    if !measured && (screens.len() != manifest.lods.len() || screens.iter().any(|s| !s.is_finite() || *s <= 0.0 || *s >= 1.0)) {
        return Err(format!("--lod-screen needs {} numbers in (0, 1), one per LOD below the finest", manifest.lods.len()));
    }
    let ids = match opts.get("morphs") {
        Some(text) => list_arg(text)?,
        None => Vec::new(),
    };
    let mut names: Vec<String> = Vec::new();
    for id in &ids {
        let name = id.rsplit('/').next().unwrap_or(id).to_string();
        if names.contains(&name) {
            return Err(format!("two morphs would both be named {name}; give targets with distinct last path parts"));
        }
        names.push(name);
    }
    let dmesh = DenseMesh { triangles: &dense.triangles, triangle_uvs: &dense.triangle_uvs };
    let mut coarse = Vec::new();
    for lod in &manifest.lods {
        coarse.push(store.load_game(&lod.game)?.1);
    }
    let mut lid_lods: Vec<(Vec<u32>, Vec<[u32; 3]>)> = vec![((0..base.kept.len() as u32).collect(), base.triangles.clone())];
    for mesh in &coarse {
        lid_lods.push((gm::lod_map(&base, mesh)?, mesh.triangles.clone()));
    }
    let lid_refs: Vec<(&[u32], &[[u32; 3]])> = lid_lods.iter().map(|(m, t)| (m.as_slice(), t.as_slice())).collect();
    crate::jobs::progress("place", 0, ids.len() as u64 + 1, "neutral");
    let mut lid_seconds = 0.0f64;
    let mut lid_tries = 0usize;
    let timed = std::time::Instant::now();
    let (collided, mut neutral, neutral_lids) = place_clear(placement.as_ref(), lid_run.as_ref(), &positions, &dmesh, &base, &lid_refs);
    lid_tries += neutral_lids["tried"].as_array().map_or(0, Vec::len);
    lid_seconds += timed.elapsed().as_secs_f64();
    let mut morph_clear: Vec<Value> = Vec::new();
    let neutral_dense = collided.unwrap_or_else(|| positions.clone());
    let lid_skin_started = std::time::Instant::now();
    let lid_skin = match (&uncleared, &moved_eyes, &body) {
        (Some(u), Some(eyes), Some(_)) => Some(super::face::LidSkin::new(u, eyes, super::face::LASH_SKIN_REACH_M)),
        _ => None,
    };
    let neutral_skin_moves = match (&lid_skin, &uncleared) {
        (Some(s), Some(u)) => s.moves(u, None, &neutral_dense),
        _ => Vec::new(),
    };
    let mut state_skin_moves: Vec<Vec<(u32, Point)>> = Vec::new();
    let mut lid_skin_seconds = lid_skin_started.elapsed().as_secs_f64();
    let uvs0 = neutral.triangle_uvs.clone().unwrap_or_else(|| base.triangle_uvs.clone());
    let mut morph_games = Vec::new();
    let mut slips = Vec::new();
    let mut morph_lids = Vec::new();
    let mut folded: std::collections::BTreeMap<usize, Vec<Point>> = std::collections::BTreeMap::new();
    let mut pair_report = Value::Null;
    let pair_spec = opts.get("eye-pairs").map(String::as_str).unwrap_or("default");
    match moved_eyes.as_ref().and_then(|eyes| ch::lid_settings(&spec, eyes).map(|s| (eyes, s))) {
        Some((eyes, settings)) => {
            let pairs = eye_pairs(pair_spec, &names)?;
            if !pairs.is_empty() {
                let started = std::time::Instant::now();
                let mut involved: Vec<usize> = pairs.iter().flatten().copied().collect();
                involved.sort_unstable();
                involved.dedup();
                let mut states = Vec::with_capacity(involved.len());
                for &k in &involved {
                    let mut s = neutral_dense.clone();
                    load(&ids[k])?.add_scaled(1.0, &mut s);
                    ch::clear_lids(&spec, &mut s, &dense.triangles, eyes);
                    states.push(s);
                }
                let local = |k: usize| involved.iter().position(|&x| x == k).expect("involved");
                let local_groups: Vec<Vec<usize>> = pairs.iter().map(|g| g.iter().map(|&k| local(k)).collect()).collect();
                let rows = ch::fold_groups(&neutral_dense, &mut states, &local_groups, &dense.triangles, eyes, &settings);
                pair_report = json!({"pairs": pairs.iter().zip(&rows).map(|(g, r)| json!({"group": g.iter().map(|&k| names[k].clone()).collect::<Vec<_>>(), "inside_before": r.inside_before,
                                         "deepest_before_mm": r.deepest_before_mm, "inside_after": r.inside_after, "deepest_after_mm": r.deepest_after_mm,
                                         "folded_vertices": r.folded_vertices, "rounds": r.rounds})).collect::<Vec<_>>(),
                                     "seconds": started.elapsed().as_secs_f64(),
                                     "method": "each group's shapes (pairs, and the smile's three) are cleared alone, summed on the neutral, and the sum cleared; an equal share of that correction is folded into each shape (the largest where a vertex is corrected by several groups), up to 4 rounds, so each shape stays out of the eyes and so does the group; inside counts are dense vertices more than 1 um inside an eye"});
                for (k, s) in involved.into_iter().zip(states) {
                    folded.insert(k, s);
                }
            }
        }
        None if pair_spec != "default" && pair_spec != "none" => return Err("--eye-pairs needs a character whose eye rig is seated (its lids are cleared per state)".into()),
        None => {}
    }
    for (k, id) in ids.iter().enumerate() {
        crate::jobs::progress("place", k as u64 + 1, ids.len() as u64 + 1, id);
        let cleared_at = std::time::Instant::now();
        let moved = match folded.remove(&k) {
            Some(state) => state,
            None => {
                let target = load(id)?;
                let mut moved = neutral_dense.clone();
                target.add_scaled(1.0, &mut moved);
                if let Some(stats) = moved_eyes.as_ref().and_then(|eyes| ch::clear_lids(&spec, &mut moved, &dense.triangles, eyes))
                    && stats.pushed > 0
                {
                    morph_clear.push(json!({"morph": names[k], "pushed": stats.pushed, "deepest_mm": stats.deepest_mm, "inside_after": stats.inside_after}));
                }
                moved
            }
        };
        lid_clear_seconds += cleared_at.elapsed().as_secs_f64();
        let timed = std::time::Instant::now();
        let (collided_state, placed, lid_report) = place_clear(placement.as_ref(), lid_run.as_ref(), &moved, &dmesh, &base, &lid_refs);
        lid_tries += lid_report["tried"].as_array().map_or(0, Vec::len);
        lid_seconds += timed.elapsed().as_secs_f64();
        if let (Some(s), Some(u)) = (&lid_skin, &uncleared) {
            let timed = std::time::Instant::now();
            state_skin_moves.push(s.moves(u, Some(&load(id)?), collided_state.as_ref().unwrap_or(&moved)));
            lid_skin_seconds += timed.elapsed().as_secs_f64();
        }
        morph_lids.push(lid_report);
        if extended {
            slips.push(match (&neutral.triangle_uvs, &placed.triangle_uvs) {
                (Some(a), Some(b)) => uv_slip(a, b),
                _ => json!({"corners": 0, "note": "the placement keeps the base UVs: no slip"}),
            });
        }
        morph_games.push(placed.game);
    }
    let mut placed_dense = neutral_dense.clone();
    if let Some((pivot, s)) = head_scale {
        gf_core::body::scale_about(&mut neutral.game, pivot, s);
        gf_core::body::scale_about(&mut placed_dense, pivot, s);
        for mg in morph_games.iter_mut() {
            gf_core::body::scale_about(mg, pivot, s);
        }
    }
    let mut levels = vec![Level {
        name: "Head_LOD0".into(),
        map: (0..base.kept.len() as u32).collect(),
        uvs: uvs0.clone(),
        mesh: &base,
        triangles: base.triangles.clone(),
    }];
    let mut lod_uv_report = Vec::new();
    for (i, mesh) in coarse.iter().enumerate() {
        let map = gm::lod_map(&base, mesh)?;
        let (uvs, unmatched, worst) = gm::lod_uvs(&base, &uvs0, mesh, &map);
        lod_uv_report.push(json!({"lod": i + 1, "corners_without_a_matching_chart": unmatched, "worst_chart_distance": worst}));
        levels.push(Level { name: format!("Head_LOD{}", i + 1), mesh, map, uvs, triangles: mesh.triangles.clone() });
    }
    let mut facing_report = Vec::new();
    if facing != "keep" {
        crate::jobs::progress("facing", 0, 1, facing);
        for level in levels.iter_mut() {
            let pick = |g: &[Point]| -> Vec<Point> { level.map.iter().map(|&j| g[j as usize]).collect() };
            let states: Vec<Vec<Point>> = std::iter::once(&neutral.game).chain(&morph_games).map(|g| pick(g)).collect();
            let refs: Vec<&[Point]> = states.iter().map(Vec::as_slice).collect();
            let repair = gm::repair_facing(&refs, &mut level.triangles, &mut level.uvs, FACING_ROUNDS);
            facing_report.push(json!({"node": level.name, "against_neutral_before": repair.against_before[0],
                                      "against_neutral_after": repair.against_after[0],
                                      "against_morph_states_before_worst": repair.against_before[1..].iter().max().copied().unwrap_or(0),
                                      "against_morph_states_after_worst": repair.against_after[1..].iter().max().copied().unwrap_or(0),
                                      "flips": repair.flips, "flips_relaxed": repair.flips_relaxed, "rounds": repair.rounds,
                                      "refused_seam": repair.refused_seam, "refused_check": repair.refused_check,
                                      "refused_neutral": repair.refused_neutral, "refused_states": repair.refused_states,
                                      "refused_angle": repair.refused_angle}));
        }
        let lod_refs: Vec<(&[u32], &[[u32; 3]])> = levels.iter().map(|l| (l.map.as_slice(), l.triangles.as_slice())).collect();
        let (shift, untangled) = gm::untangle(&neutral.game, &lod_refs, UNTANGLE_ITERATIONS, UNTANGLE_MAX_MM / 1000.0);
        for game in std::iter::once(&mut neutral.game).chain(morph_games.iter_mut()) {
            for (p, d) in game.iter_mut().zip(&shift) {
                for k in 0..3 {
                    p[k] += d[k];
                }
            }
        }
        facing_report.push(json!({"untangle": untangled, "note": "positions of the vertices of triangles still facing against their vertex normals after the flips move toward their one-ring centroids in every LOD that has them; every morph state moves by the same amount, so morph deltas are unchanged"}));
        if facing == "repair-states" {
            let mut rows = Vec::new();
            let mut moved_states = 0usize;
            for (game, name) in morph_games.iter_mut().zip(&names) {
                let (shift, report) = gm::untangle(game, &lod_refs, STATE_UNTANGLE_ITERATIONS, STATE_UNTANGLE_MAX_MM / 1000.0);
                if report.moved_vertices == 0 {
                    continue;
                }
                moved_states += 1;
                for (p, d) in game.iter_mut().zip(&shift) {
                    for k in 0..3 {
                        p[k] += d[k];
                    }
                }
                rows.push(json!({"morph": name, "against_before": report.against_before, "against_after": report.against_after,
                                 "moved_vertices": report.moved_vertices, "max_move_mm": report.max_move_mm, "capped_vertices": report.capped_vertices,
                                 "iterations": report.iterations}));
            }
            facing_report.push(json!({"morph_states_untangle": rows, "morph_states_moved": moved_states,
                                      "note": "each morph state at weight 1 whose triangles still face against its own vertex normals is untangled alone (same step, cap 4 mm); the neutral is not touched, so that morph's delta is no longer exactly F(c + e) - F(c) at the moved vertices"}));
        }
    }
    let mut lid_touch = Value::Null;
    let touch_started = std::time::Instant::now();
    if let Some(run) = &lid_run {
        crate::jobs::progress("lids", 0, 1, "");
        let lods: Vec<(&[u32], &[[u32; 3]])> = levels.iter().map(|l| (l.map.as_slice(), l.triangles.as_slice())).collect();
        let neutral_untangle = (facing != "keep").then_some((UNTANGLE_ITERATIONS, UNTANGLE_MAX_MM / 1000.0));
        let state_untangle = (facing == "repair-states").then_some((STATE_UNTANGLE_ITERATIONS, STATE_UNTANGLE_MAX_MM / 1000.0));
        let before = neutral.game.clone();
        let neutral_touch = settle(run, &mut neutral.game, &lods, neutral_untangle);
        let shift: Vec<(usize, Point)> = before
            .iter()
            .zip(&neutral.game)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(g, (a, b))| (g, [b[0] - a[0], b[1] - a[1], b[2] - a[2]]))
            .collect();
        let mut rows = Vec::new();
        for (game, name) in morph_games.iter_mut().zip(&names) {
            for &(g, d) in &shift {
                for k in 0..3 {
                    game[g][k] += d[k];
                }
            }
            let touch = settle(run, game, &lods, state_untangle);
            if touch.as_array().is_some_and(|r| r.iter().any(|x| x["lids"]["moved"].as_u64().unwrap_or(0) > 0 || x["lids"]["pass"] != json!(true))) {
                rows.push(json!({"morph": name, "rounds": touch}));
            }
        }
        lid_touch = json!({"neutral": neutral_touch, "morph_states": rows,
                           "note": "after the facing repair, a vertex the check still finds inside an eye on any LOD is moved along the eye's radius to its surface plus tolerance + 0.01 mm (game level, up to 4 passes); with a facing repair the untangle runs again after it, alternating up to 4 rounds until neither moves a vertex; the neutral's moves are applied to every morph state too"});
    }
    let touch_seconds = touch_started.elapsed().as_secs_f64();
    let final_started = std::time::Instant::now();
    let lid_gate = lid_run.as_ref().map(|run| lid_final(run, &levels, &neutral.game, &morph_games, &names));
    let final_seconds = final_started.elapsed().as_secs_f64();
    let mut screens = screens;
    let mut lod_selection = Value::Null;
    if measured {
        let fine = &neutral.game;
        let lo = (0..3).map(|k| fine.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min)).collect::<Vec<_>>();
        let hi = (0..3).map(|k| fine.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max)).collect::<Vec<_>>();
        let centre = [0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k]));
        let radius = fine.iter().map(|p| (0..3).map(|k| (p[k] - centre[k]).powi(2)).sum::<f64>().sqrt()).fold(0.0, f64::max);
        let mut rows = Vec::new();
        let mut previous = 1.0f64;
        for level in levels.iter().skip(1) {
            let coarse_points: Vec<Point> = level.map.iter().map(|&j| fine[j as usize]).collect();
            let owner: Vec<u32> = base.kept.iter().map(|&d| level.mesh.owner[d as usize]).collect();
            let error = gm::lod_error(fine, &owner, &coarse_points, &level.triangles);
            let raw = gm::screen_size(error.max_mm / 1000.0, radius, lod_pixels, lod_height);
            let chosen = raw.min(previous * 0.999).clamp(1e-4, 0.999);
            previous = chosen;
            screens.push(chosen);
            rows.push(json!({"node": level.name, "error_to_lod0": error, "screen_size_raw": raw, "screen_size": chosen}));
        }
        lod_selection = json!({
            "method": "switch to a coarser LOD when its largest distance to the finest LOD's vertices projects to at most `pixels` on a screen `screen_height_px` tall",
            "screen_size": "the bounding sphere's diameter as a fraction of the screen height: s = 2 * pixels * radius / (error * screen_height_px); distance d = radius / (s * tan(vfov / 2))",
            "pixels": lod_pixels, "screen_height_px": lod_height, "bounding_radius_m": radius,
            "bounding_centre_gltf_m": gm::to_gltf(centre), "lods": rows});
    }
    let mut rig_meta = Value::Null;
    let mut rig_data: Option<(gltf::Rig, Vec<[f64; 3]>)> = None;
    let mut face_meta = Value::Null;
    let mut face_skin: Option<gf_core::face_rig::Influences> = None;
    let mut face2_correctives: Option<(Vec<Vec<gf_core::face_rig::JointPose>>, Vec<Point>)> = None;
    let mut jaw_poses: Option<(Vec<gf_core::face_rig::JointPose>, Point)> = None;
    if rigged {
        crate::jobs::progress("rig", 0, 1, "");
        use gf_core::rig;
        let mut eyes = match &moved_eyes {
            Some(e) => e.clone(),
            None => gf_io::load_eyes(Path::new(opts.get("eyes").ok_or("--rig head needs --eyes EYES.json")?))?,
        };
        if let Some((pivot, s)) = head_scale {
            for e in eyes.iter_mut() {
                let mut c = [e.centre];
                gf_core::body::scale_about(&mut c, pivot, s);
                e.centre = c[0];
                e.radius *= s;
                if spec.eyeballs.is_some() {
                    gf_core::body::scale_about(&mut e.vertices, pivot, s);
                }
            }
        }
        if eyes.len() != 2 {
            return Err(format!("--rig head needs two eyes, the eyes file has {}", eyes.len()));
        }
        let jaw = load(opts.get("rig-jaw").ok_or("--rig head needs --rig-jaw TARGET (a jaw-open target)")?)?;
        let hinge = rig::fit_hinge(&dense.positions, &jaw)?;
        let share = rig::jaw_share(&dense.positions, &jaw, &hinge);
        let seam = neck_loop(&base.triangles, &neutral.game)?;
        let (weights, skin_report) = rig::game_weights(&dense.positions, &base.kept, &seam, &share, &hinge);
        let neck = mean_point(seam.iter().map(|&g| neutral.game[g as usize]));
        let mut hinge_now = [rig::character_hinge(&dense.positions, &positions, &hinge)];
        if let Some((pivot, s)) = head_scale {
            gf_core::body::scale_about(&mut hinge_now, pivot, s);
        }
        let hinge_now = hinge_now[0];
        let (left, right) = if eyes[0].centre[0] >= eyes[1].centre[0] { (&eyes[0], &eyes[1]) } else { (&eyes[1], &eyes[0]) };
        let joints = rig::joints(neck, hinge_now, left.centre, right.centre);
        if eye_model.is_some() {
            for (name, joint, eye) in [("Eye_L", 3usize, left), ("Eye_R", 4usize, right)] {
                eye_parts.push(eye_part_mesh(eye, name, Some(joint), eye.centre, &eye.vertices));
            }
        }
        let attachments = [("Eye_L", 3usize, left), ("Eye_R", 4usize, right)]
            .iter()
            .filter(|_| eye_model.is_none())
            .map(|&(name, joint, eye)| {
                if spec.eyeballs.is_some() {
                    let c = eye.centre;
                    return gltf::Attachment {
                        name: name.into(),
                        joint,
                        positions: eye.vertices.iter().map(|p| gm::to_gltf([p[0] - c[0], p[1] - c[1], p[2] - c[2]])).collect(),
                        normals: eye.vertex_normals().iter().map(|n| gm::to_gltf(*n)).collect(),
                        indices: eye.triangles.iter().flatten().copied().collect(),
                    };
                }
                let s = rig::sphere(eye.radius, EYE_RINGS, EYE_SEGMENTS);
                gltf::Attachment {
                    name: name.into(),
                    joint,
                    positions: s.positions.iter().map(|p| gm::to_gltf(*p)).collect(),
                    normals: s.normals.iter().map(|p| gm::to_gltf(*p)).collect(),
                    indices: s.indices,
                }
            })
            .collect();
        let mut rig_value = gltf::Rig {
            names: rig::JOINTS.iter().map(|s| s.to_string()).collect(),
            parents: rig::PARENTS.to_vec(),
            global: joints.iter().map(|p| gm::to_gltf(*p)).collect(),
            attachments,
            animations: Vec::new(),
        };
        if face_mode && face_version == 2 {
            use gf_core::face_rig as fr;
            use gf_core::face_rig2 as fr2;
            if ids.is_empty() {
                return Err("--rig face2 needs --morphs (the shapes the joint poses are fitted to)".into());
            }
            let fit_started = std::time::Instant::now();
            let targets: Vec<gf_core::catalog::SparseTarget> = ids.iter().map(|id| load(id)).collect::<Result<_, _>>()?;
            let base_rig = fr2::base_rig(&dense.positions, &base.kept, &base.triangles, &jaw, &targets, rig_rounds)?;
            let pivots = fr2::character_pivots([neck, hinge_now, left.centre, right.centre], &base_rig.regions, &positions);
            let deltas: Vec<Vec<Point>> = morph_games.iter().map(|mg| mg.iter().zip(&neutral.game).map(|(a, b)| [0, 1, 2].map(|k| a[k] - b[k])).collect()).collect();
            let emphasis = fr::lid_emphasis(&neutral.game, &[(left.centre, left.radius), (right.centre, right.radius)]);
            let problem = fr::Problem { rest: &neutral.game, influences: &base_rig.influences, pivots: &pivots, emphasis: Some(&emphasis) };
            let bounds = fr2::bounds();
            let bar = fr2::barrier(&neutral.game, &eyes, LID_FRONT_DEG);
            let fits = fr2::fit_shapes(&problem, &deltas, &bounds, Some(&bar));
            jaw_poses = Some((fits.iter().map(|f| f.0[rig::JAW]).collect(), pivots[rig::JAW]));
            rig_value.names = fr2::names();
            rig_value.parents = fr2::parents();
            rig_value.global = pivots.iter().map(|p| gm::to_gltf(*p)).collect();
            rig_value.animations = super::rig::face2_animations(&names, &fits, &pivots);
            let parents = fr2::parents();
            let all_names = fr2::names();
            let spec = fr2::joints();
            let joint_rows: Vec<Value> = (0..fr2::count())
                .map(|j| {
                    let mut row = json!({"name": all_names[j], "parent": parents[j].map(|p| all_names[p].clone()), "position_gltf_m": rig_value.global[j],
                                         "posed": fr::is_free(j), "bound_deg_mm": [bounds[j].0.to_degrees(), bounds[j].1 * 1000.0]});
                    if let Some(f) = j.checked_sub(rig::JOINTS.len()).and_then(|f| spec.get(f)) {
                        row["kind"] = json!(f.kind);
                        if let fr2::Kind::Seed(s) = f.kind {
                            row["seed_dense_vertex"] = json!(fr::FACE[s].seed);
                            row["seed_rule"] = json!(fr::FACE[s].rule);
                            row["falloff_mm"] = json!(fr::FACE[s].radius_mm);
                        }
                    }
                    row
                })
                .collect();
            face_meta = json!({
                "version": fr2::VERSION, "joints": joint_rows, "weights": base_rig.report, "lid_frames": base_rig.lids, "lid_vertices": base_rig.lid_vertices,
                "fit": super::rig::fit_report(&names, &fits), 
                "correctives": if correctives { json!(format!("one corrective morph target per shape, named <shape>.corrective, on every LOD: per vertex the rest-space delta c with sum_j w_j (R_j (x + c - p_j) + p_j + t_j) = the blend shape position at weight 1 (and the normal likewise); each animation also drives its corrective weight 0 -> 1 through a glTF weights channel on every head LOD node, so joints plus corrective reproduce the blend shape; vertices whose blended rotation has |det| < {} take the plain difference", fr2::SINGULAR_DET)) } else { Value::Null },
                "seconds": fit_started.elapsed().as_secs_f64(),
                "pivots": format!("each seeded facial joint sits at the mean of the character's dense positions over the base vertices within {} mm of its seed vertex; the 12 lid joints (3 along each lid margin) sit at the eye centres; every joint position is rounded to 1/{} m", fr::REGION_MM, fr::PIVOT_GRID),
                "poses": format!("per shape, every posed joint gets a rotation about its rest position and a translation, solved by Gauss-Newton on the game LOD0 against F(c + e) - F(c) with the exported weights, bounded per joint (bound_deg_mm); vertices within {} eye radii of an eye centre count {} times, and every vertex outside an eye at rest within {} eye radii of its centre is pushed out of the eye surface (+{} mm) by a barrier term", fr::LID_EMPHASIS_REACH, fr::LID_EMPHASIS, fr2::BARRIER_REACH, fr2::BARRIER_MARGIN_MM),
                "influences": format!("up to {} per vertex: JOINTS_0 / WEIGHTS_0 hold the first 4, JOINTS_1 / WEIGHTS_1 the rest", fr2::MAX_INFLUENCES),
                "animations": "one glTF animation per shape, named as the morph, with LINEAR keys at t = 0 (rest) and t = 1 (the fitted pose) for the posed joints' rotation and translation; neck, head and the eyes are not animated"});
            if correctives {
                face2_correctives = Some((fits.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), pivots.clone()));
                for (k, a) in rig_value.animations.iter_mut().enumerate() {
                    a.morph = Some(names.len() + k);
                }
            }
            face_skin = Some(base_rig.influences);
        } else if face_mode {
            use gf_core::face_rig as fr;
            if ids.is_empty() {
                return Err("--rig face needs --morphs (the shapes the joint poses are fitted to)".into());
            }
            let fit_started = std::time::Instant::now();
            let targets: Vec<gf_core::catalog::SparseTarget> = ids.iter().map(|id| load(id)).collect::<Result<_, _>>()?;
            let base_rig = fr::base_rig(&dense.positions, &base.kept, &base.triangles, &jaw, &targets, rig_rounds)?;
            let pivots = fr::character_pivots([neck, hinge_now, left.centre, right.centre], &base_rig.regions, &positions);
            let deltas: Vec<Vec<Point>> = morph_games.iter().map(|mg| mg.iter().zip(&neutral.game).map(|(a, b)| [0, 1, 2].map(|k| a[k] - b[k])).collect()).collect();
            let emphasis = fr::lid_emphasis(&neutral.game, &[(left.centre, left.radius), (right.centre, right.radius)]);
            let problem = fr::Problem { rest: &neutral.game, influences: &base_rig.influences, pivots: &pivots, emphasis: Some(&emphasis) };
            let fits = fr::fit_shapes(&problem, &deltas);
            jaw_poses = Some((fits.iter().map(|f| f.0[rig::JAW]).collect(), pivots[rig::JAW]));
            rig_value.names = fr::names();
            rig_value.parents = fr::parents();
            rig_value.global = pivots.iter().map(|p| gm::to_gltf(*p)).collect();
            rig_value.animations = super::rig::face_animations(&names, &fits, &pivots);
            let parents = fr::parents();
            let all_names = fr::names();
            let joint_rows: Vec<Value> = (0..fr::count())
                .map(|j| {
                    let mut row = json!({"name": all_names[j], "parent": parents[j].map(|p| all_names[p].clone()), "position_gltf_m": rig_value.global[j],
                                         "posed": fr::is_free(j)});
                    if let Some(f) = j.checked_sub(rig::JOINTS.len()).and_then(|f| fr::FACE.get(f)) {
                        row["seed_dense_vertex"] = json!(f.seed);
                        row["seed_rule"] = json!(f.rule);
                        row["falloff_mm"] = json!(f.radius_mm);
                        row["region_vertices"] = json!(base_rig.regions[j - rig::JOINTS.len()].len());
                    }
                    row
                })
                .collect();
            face_meta = json!({
                "joints": joint_rows, "weights": base_rig.report, "fit": super::rig::fit_report(&names, &fits),
                "seconds": fit_started.elapsed().as_secs_f64(),
                "pivots": format!("each facial joint sits at the mean of the character's dense positions over the base vertices within {} mm of its seed vertex; every joint position is rounded to 1/{} m so that the f32 joint chain and the inverse bind matrices cancel exactly", fr::REGION_MM, fr::PIVOT_GRID),
                "poses": "per shape, every posed joint (jaw and the facial joints) gets a rotation about its rest position and a translation, solved by Gauss-Newton on the game LOD0 against F(c + e) - F(c) with the exported weights, bounded to 35 deg / 15 mm (jaw), 60 deg / 6 mm (lids, which turn about the eye centre) and 30 deg / 12 mm (other facial joints); vertices within 1.4 eye radii of an eye centre count 30 times in the fit",
                "animations": "one glTF animation per shape, named as the morph, with LINEAR keys at t = 0 (rest) and t = 1 (the fitted pose) for the posed joints' rotation and translation; neck, head and the eyes are not animated"});
            face_skin = Some(base_rig.influences);
        }
        rig_meta = json!({
            "joints": rig::JOINTS.iter().zip(rig::PARENTS).zip(&rig_value.global)
                .map(|((n, p), g)| json!({"name": n, "parent": p.map(|i| rig::JOINTS[i]), "position_gltf_m": g})).collect::<Vec<_>>(),
            "jaw_target": opts.get("rig-jaw"), "hinge_fit_on_base": hinge, "skin": skin_report,
            "weights": "per game vertex from the dense base: jaw = the jaw target's displacement projected on the fitted hinge rotation (clamped 0..1), neck = 1 on the neck seam falling (smoothstep) to 0 at half the chin-to-seam distance, head = the rest",
            "eyes": "Eye_L / Eye_R spheres (radius from the eyes file) are children of eye_L / eye_R",
            "bind": "joints are translation-only; each inverse bind matrix is the negated sum of the joint chain's local translations"});
        if face_mode {
            rig_meta["mode"] = json!(if face_version == 2 { "face2" } else { "face" });
            rig_meta["weights"] = json!("face: see face.weights.method; the neck / head / jaw split the facial weights start from is the head rig's");
            rig_meta["face"] = face_meta.clone();
        }
        rig_data = Some((rig_value, weights));
    }
    let mut corrective_skin: Option<gf_core::face_rig::Influences> = None;
    let mut jaw_joint: Option<usize> = body_rig.as_ref().and_then(|br| preset_bone(br, "Jaw"));
    if let (Some(br), Some(body_rig_out), Some(hi)) = (&body_rig, body_gltf_rig.as_mut(), head_influences.as_mut())
        && let Some((head_rig, weights)) = rig_data.take()
    {
        let neck = br.rig.bones[br.head_joint].parent.as_deref().and_then(|p| br.rig.bones.iter().position(|b| b.name == p)).ok_or("the body rig's head bone has no parent to take the head rig's neck")?;
        let on = super::rig::OnBody { neck, head: br.head_joint, jaw: preset_bone(br, "Jaw"), eyes: [preset_bone(br, "LeftEye"), preset_bone(br, "RightEye")] };
        let (map, report) = super::rig::merge_head_rig(body_rig_out, head_rig, &on);
        jaw_joint = map.get(gf_core::rig::JAW).copied();
        if body_rig_out.names.len() > 256 {
            return Err(format!("the body and face rigs together have {} joints; a glTF skin here holds at most 256", body_rig_out.names.len()));
        }
        for part in eye_parts.iter_mut() {
            part.joint = part.joint.map(|j| map[j]);
        }
        let face: Vec<Vec<(usize, f64)>> = match &face_skin {
            Some(f) => f.clone(),
            None => weights.iter().map(|x| vec![(gf_core::rig::NECK, x[0]), (gf_core::rig::HEAD, x[1]), (2, x[2])]).collect(),
        };
        let taken: Vec<usize> = std::iter::once(br.head_joint).chain([on.jaw, on.eyes[0], on.eyes[1]].into_iter().flatten()).collect();
        let (merged, corrective) = super::rig::merge_influences(hi, &face, &map, &taken, body_cap);
        let changed = merged.iter().zip(hi.iter()).filter(|(a, b)| a != b).count();
        *hi = merged.clone();
        face_skin = Some(merged);
        corrective_skin = Some(corrective);
        rig_meta["on_body"] = report;
        rig_meta["on_body"]["head_vertices_reweighted"] = json!(changed);
        rig_meta["on_body"]["method"] = json!("one skeleton: the body rig's joints first (indices unchanged), then the head rig's joints without its neck and head, which become the body's neck and head bones; the jaw and eyes become the preset's own where it has them (moved to the head rig's hinge and eye centres); per head vertex the body's head-bone share is split by the head rig's weights over its head, jaw and face joints, the rest (neck, spine) kept, so a vertex the head rig gives wholly to its neck keeps the body's weights; face animations drop their neck and head channels");
    }
    let mut body_lods = Vec::new();
    let mut seam_normals: Vec<HashMap<u32, Point>> = Vec::new();
    let mut body_meta = Value::Null;
    let genitals = spec.body.as_ref().is_some_and(|b| b.canonical().genitals == "male");
    let mut genital_rows: Vec<Value> = Vec::new();
    let mut wear_slots: Vec<(usize, usize)> = Vec::new();
    let mut skin_slots: Vec<usize> = Vec::new();
    let mut physics_ext: Option<Value> = None;
    let mut wear_materials: Vec<gltf::Material> = Vec::new();
    let mut cap_parts: Vec<(String, Vec<f32>, [f32; 3])> = Vec::new();
    let mut worn_brows: Vec<(Vec<Point>, Vec<[u32; 3]>)> = Vec::new();
    if let Some((pack, pack_manifest, controls)) = &body {
        crate::jobs::progress("body", 0, 1, "");
        use gf_core::body as gb;
        let limits = if pack.mode == "makehuman" { gb::Limits::exact() } else { gb::Limits::any_body() };
        let worn_refs = spec.body.as_ref().map(|b| b.wearables.clone()).unwrap_or_default();
        if !worn_refs.is_empty() && world.is_none() {
            return Err("body.wearables need the spec's own body (a makehuman-mode body in the spec), not --body".into());
        }
        let frame = super::wearable::BaseFrame::new(pack, controls, pack_manifest, &positions);
        let (head_s, head_pivot) = (controls.head_scale, pack.pivot());
        let lash_eyes: Option<(Vec<lids::Eye>, lids::CollideSettings)> = lid_skin.as_ref().and(moved_eyes.as_ref()).and_then(|eyes| {
            let settings = ch::lid_settings(&spec, eyes)?;
            let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let scaled = eyes.iter().map(|e| if head_s == 1.0 { e.clone() } else { e.transformed(head_s, identity, [0, 1, 2].map(|k| head_pivot[k] * (1.0 - head_s))) }).collect();
            Some((scaled, lids::CollideSettings { clearance: settings.clearance * super::face::LASH_CLEARANCE_SHARE, ..settings }))
        });
        let mut lash_weights: Vec<Option<super::face::SkinWeights>> = Vec::new();
        let mut lash_rest_rides: Vec<Option<Vec<Point>>> = Vec::new();
        let wear_max = count(opts, "wear-texture-max", crate::fabric::EXPORT_MAX)?;
        if !(64..=8192).contains(&wear_max) {
            return Err(format!("--wear-texture-max {wear_max} is not from 64 to 8192"));
        }
        let mut pending: Vec<(gf_io::wearable_store::Wearable, Vec<Point>, usize, Value)> = Vec::new();
        let mut worn: Vec<Worn> = Vec::new();
        let mut cloth_nodes: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
        let mut spring_skin: Vec<Option<Vec<gf_core::body_rig::Influences>>> = Vec::new();
        let mut opening_rows: Vec<Value> = Vec::new();
        let cap_size = spec.skin.as_ref().map_or(CAP_SIZE, |s| s.size);
        let mut clear0: Vec<Vec<Option<f64>>> = Vec::new();
        let mut springs: Vec<Value> = Vec::new();
        let body_counts: Vec<usize> = (0..levels.len()).map(|i| pack.lod_mesh(i.min(pack.lod_count() - 1)).map(|m| m.1.len())).collect::<Result<_, _>>()?;
        let mut covered: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let known = super::face::known(&store);
        let loaded: Vec<gf_io::wearable_store::Wearable> = worn_refs.iter().map(|w| store.load_wearable(&w.asset)).collect::<Result<_, _>>()?;
        let parts: Vec<Option<super::face::Part>> = worn_refs.iter().zip(&loaded).map(|(w, item)| super::face::part(&store, &w.asset, item, &known)).collect();
        let (hair, hair_source) = if parts.iter().any(|p| p.is_some_and(super::face::Part::hair)) {
            let pairs: Vec<(&gf_core::body_shape::WearableRef, &gf_io::wearable_store::Wearable)> = worn_refs.iter().zip(&loaded).collect();
            super::face::hair_colour(&spec, super::face::card_hair_colour(&store, &pairs, &known))
        } else {
            ([0.0; 3], "")
        };
        let head_fit = if parts.iter().any(|p| p.is_some_and(super::face::Part::mouth)) { Some(crate::body::head_fit(&store, &spec, source.as_ref(), pack, controls, &positions)?) } else { None };
        let mut faces: Vec<Option<super::face::Worn>> = Vec::new();
        let mut head_faces: Option<Vec<[u32; 3]>> = None;
        for ((w, mut item), part) in worn_refs.iter().zip(loaded).zip(&parts) {
            let mut rebound = Value::Null;
            if part.is_some_and(super::face::Part::hair) && item.binding.bound.iter().flat_map(|b| b.vertices).any(|v| !frame.on_head(v)) {
                if head_faces.is_none() {
                    head_faces = Some(super::face::cage_faces(&store.load_pack_quads(&spec.base.pack)?, &dense.positions, &pack.cage_source));
                }
                rebound = super::face::rebind_to_head(&mut item.binding, &frame, head_faces.as_deref().unwrap_or_default()).map_err(|e| format!("wearable {}: {e}", w.asset))?.unwrap_or(Value::Null);
            }
            let mut garment = super::wearable::place(&item, &frame, pack, controls).map_err(|e| format!("wearable {}: {e}", w.asset))?;
            let mut lid_row = Value::Null;
            let mut weights = None;
            let mut rest_ride = None;
            if let (Some(super::face::Part::Lashes), Some((_, settings)), Some(skin)) = (part, &lash_eyes, &lid_skin) {
                let started = std::time::Instant::now();
                let unscaled: Vec<Point> = garment.iter().map(|p| [0, 1, 2].map(|k| head_pivot[k] + (p[k] - head_pivot[k]) / head_s)).collect();
                let w = skin.weights(&unscaled, super::face::LASH_SKIN_REACH_M);
                rest_ride = Some(super::face::ride(&w, &neutral_skin_moves, head_s));
                lid_row = json!({"lid_skin_vertices": skin.ids.len(), "lid_skin_moved": neutral_skin_moves.len(), "unbound": w.iter().filter(|x| x.is_empty()).count(),
                                 "clearance_mm": settings.clearance * 1000.0, "seconds": started.elapsed().as_secs_f64() + lid_skin_seconds,
                                 "method": "with a seated eye rig the lashes ride the lid skin's own clearing: each lash vertex is tied to the nearest outer-skin vertices of the uncleared head (up to 16 within 5 mm, by inverse square distance; the eyes' interior, which the clearing never moves, is left out) and moves as they moved from the uncleared head to the exported one (lid clearing, pair folding, lids-auto collide), so the whole card, the part tucked into the lid included, follows the lid margin; then a vertex inside an eye (within 90 degrees of its gaze) where the eye shows, no skin of the exported head within 3 mm outside the eye on the eye's radius through it, is pushed out along that radius to the eye's surface plus half the lid clearance; one a lid covers (closed or lowered lids) is left where it is, hidden, rather than drawn up against the lid's skin (covered_inside counts them); per shape the same, on that shape's exported head"});
                weights = Some(w);
            }
            lash_weights.push(weights);
            lash_rest_rides.push(rest_ride);
            let mut face_row = Value::Null;
            match part {
                Some(p) => {
                    if let (true, Some(fit)) = (p.mouth(), &head_fit) {
                        face_row = super::face::follow_head(&mut garment, &super::face::mouth_groups(*p, &item.binding), &|q| fit.shift(q));
                    }
                    let roots = if p.hair() { frame.evaluate(&super::face::rootless(&item.binding)).map_err(|e| format!("wearable {}: {e}", w.asset))? } else { Vec::new() };
                    faces.push(Some((*p, garment.clone(), roots)));
                }
                None => faces.push(None),
            }
            if w.hide_body {
                covered.extend(item.binding.hidden.iter().copied());
            }
            let slot = wear_materials.len();
            let effective = match part {
                Some(p) => super::face::material(*p, w.material.as_ref(), hair),
                None => w.material.clone(),
            };
            let over = effective.as_ref().and_then(gf_core::body_shape::WearMaterial::canonical);
            let material_row = match &over {
                Some(m) => {
                    let started = std::time::Instant::now();
                    let l = crate::fabric::look(&store, &w.asset, &item, Some(m), wear_max).map_err(|e| format!("wearable {}: material: {e}", item.manifest.name))?;
                    wear_materials.push(crate::fabric::gltf_material(&item.manifest.name, &l)?);
                    json!({"override": m, "bake": l.report, "texture_size": l.width, "seconds_with_png": started.elapsed().as_secs_f64(),
                           "method": "baked: the fabric tiled in the garment's UV space at scale / uv_density repeats per UV unit, sampled from its mip chain at the texel's footprint, replacing or multiplying the garment's colour texture, times the tint; its normal joined to the garment's (whiteout); one texture for every level of detail (they share the UV layout, and engines mip-map it)"})
                }
                None => {
                    wear_materials.push(wearable_material(&store, &item)?);
                    Value::Null
                }
            };
            if !w.physics.is_empty() && w.physics != "none" && body_rig.is_none() {
                return Err(format!("wearable {} asks for {} physics: export it with --body-rig (the colliders, pins and chains ride the skeleton)", item.manifest.name, w.physics));
            }
            if w.physics == "springbone" && item.manifest.attach.is_some() {
                return Err(format!("wearable {} is a rigid item: it cannot hang in spring-bone chains", item.manifest.name));
            }
            let hair_part = part.is_some_and(super::face::Part::hair);
            let coarse_power = w.coarse_power.unwrap_or(if item.manifest.transparent || hair_part { gf_core::body_shape::COARSE_POWER_CARDS } else { 1.0 });
            let scalp_cap = item.manifest.transparent && item.manifest.attach.is_none() && part.is_none() && w.scalp_cap.unwrap_or(true);
            let mut row = json!({"asset": w.asset, "name": item.manifest.name, "hide_body": w.hide_body, "physics": w.physics, "layer": w.layer, "opening_m": w.opening_m, "coarse_power": coarse_power, "scalp_cap": scalp_cap, "strands": w.strands, "hair": if w.hair == "hide" { "hide" } else { "tuck" },
                             "depth": super::wearable::layer_depth(&item.binding, w.layer), "vertices": garment.len(), "hides_base_vertices": item.binding.hidden.len(), "material": item.manifest.material.keys().collect::<Vec<_>>(),
                             "uv_density": item.uv_density(), "material_override": material_row});
            if w.inflate_mm != 0.0 {
                row["inflate_mm"] = json!(w.inflate_mm);
            }
            if let Some(p) = part {
                row["face_part"] = json!(p.name());
                if p.hair() {
                    let c = super::face::colour(*p, w.material.as_ref().and_then(|m| m.tint), hair);
                    row["colour_srgb"] = json!(c.map(super::face::to_srgb));
                    row["colour_from"] = json!(if w.material.as_ref().and_then(|m| m.tint).is_some() { "tint" } else { hair_source });
                }
                if !face_row.is_null() {
                    row["follow_head"] = face_row;
                }
                if !rebound.is_null() {
                    row["bound_to_head"] = rebound;
                }
                if !lid_row.is_null() {
                    row["on_lids"] = lid_row;
                }
            }
            pending.push((item, garment, slot, row));
        }
        let head_z = gf_core::base_landmarks::on(&placed_dense).ok().and_then(|l| Some((l.get(&234)?[2] + l.get(&454)?[2]) / 2.0));
        let mut rows = Vec::new();
        let mut failures = Vec::new();
        let mut face_shapes: Vec<Option<Vec<Vec<Point>>>> = Vec::new();
        let mut inflations: Vec<Vec<Point>> = Vec::new();
        let mut face_rows_seconds = 0.0f64;
        let morph_total = if face2_correctives.is_some() { names.len() * 2 } else { names.len() };
        for (i, level) in levels.iter().enumerate() {
            let (game, _) = lod_state(level, &neutral.game);
            let dense_of: Vec<u32> = level.map.iter().map(|&g| base.kept[g as usize]).collect();
            let seam = gb::head_seam(pack, &game, &level.triangles, &dense_of)?;
            let body_lod = i.min(pack.lod_count() - 1);
            let st = gb::stitch_lod(pack, body_lod, &seam, controls)?;
            let (report, failed) = gb::gates(&game, &level.triangles, &seam, &st, &gb::Limits { relative_dihedral: i > 0, ..limits });
            failures.extend(failed.into_iter().map(|f| format!("{}: {f}", level.name)));
            let (shared, normals) = gb::two_sided_normals(&game, &level.triangles, &st);
            seam_normals.push(shared.into_iter().collect());
            if i == 0
                && let Some(g) = &groom
            {
                let mut points = game.clone();
                points.extend_from_slice(&st.positions);
                let h = game.len() as u32;
                let tris: Vec<[u32; 3]> = level.triangles.iter().copied().chain(st.triangles.iter().map(|t| t.map(|v| v + h))).collect();
                let skin_surface = super::wearable::Surface::new(points, &tris);
                let (strands, row) = super::groom::grow(g, &game, &level.triangles, &placed_dense, &skin_surface)?;
                strand_rows.push(row);
                strand_groups.push((g.name.clone(), strands));
            }
            if i == 0 && !pending.is_empty() {
                let mut points = game.clone();
                points.extend_from_slice(&st.positions);
                let h = game.len() as u32;
                let tris: Vec<[u32; 3]> = level.triangles.iter().copied().chain(st.triangles.iter().map(|t| t.map(|v| v + h))).collect();
                let surface = super::wearable::Surface::new(points, &tris);
                let mut dressed = std::mem::take(&mut pending);
                let face_skin0 = super::face::Skin::new(&game, &level.triangles);
                for (((item, garment, _, row), face), rest_ride) in dressed.iter_mut().zip(&faces).zip(&lash_rest_rides) {
                    if let (Some(rode), Some((eyes, settings))) = (rest_ride, &lash_eyes) {
                        let (at, fit) = super::face::on_lids(garment, rode, eyes, settings, Some(&face_skin0));
                        *garment = at;
                        row["on_lids"]["neutral"] = json!(fit);
                    }
                    let tris = super::wearable::triangles_of(&item.faces);
                    let out = super::wearable::faces_out(garment, &tris, &surface);
                    row["faces_out"] = json!(out);
                    if let Some((p, _, roots)) = face {
                        if *p == super::face::Part::Brows {
                            row["resurfaced"] = super::face::place_brows(garment, &tris, roots, &face_skin0);
                        }
                        if p.mouth() {
                            row["fit_inside"] = super::face::fit_inside(garment, &super::face::mouth_groups(*p, &item.binding), &face_skin0);
                        }
                    }
                    let (moved, inflated) = super::wearable::inflate_worn(garment, &super::wearable::wound_out(&tris, out), &surface, row["inflate_mm"].as_f64().unwrap_or(0.0), face.as_ref().map(|f| f.0));
                    if !inflated.is_null() {
                        row["inflated"] = inflated;
                    }
                    inflations.push(moved);
                    row["pushed"] = if face.is_some() {
                        json!("no: a face part is placed on the skin, not pushed out of it")
                    } else if item.manifest.attach.is_some() {
                        json!("no: a rigid item rides its bone")
                    } else if item.manifest.transparent {
                        json!("no: alpha cards cross the skin on purpose")
                    } else {
                        super::wearable::push_out(garment, &super::wearable::wound_out(&tris, out), &surface, super::wearable::CLEARANCE_M)
                    };
                }
                let mut cuts: Vec<Vec<bool>> = dressed.iter().map(|d| vec![false; d.1.len()]).collect();
                let reports = {
                    let mut layers: Vec<super::wearable::Layered> = dressed
                        .iter_mut()
                        .zip(cuts.iter_mut())
                        .zip(&faces)
                        .map(|(((item, garment, _, row), cut), face)| super::wearable::Layered {
                            triangles: super::wearable::triangles_of(&item.faces),
                            depth: row["depth"].as_f64().unwrap_or(50.0),
                            opaque: !item.manifest.transparent && item.manifest.attach.is_none() && face.is_none(),
                            transparent: item.manifest.transparent && face.is_none(),
                            rigid: item.manifest.attach.is_some() || face.is_some(),
                            hide_hair: row["hair"] == "hide",
                            cut: Some(cut),
                            faces_out: row["faces_out"] != false,
                            positions: garment,
                        })
                        .collect();
                    super::wearable::layer(&mut layers, head_z)
                };
                for ((((item, garment, slot, mut row), layered), cut), face) in dressed.into_iter().zip(reports).zip(&cuts).zip(&faces) {
                    row["layered"] = layered;
                    let mode = match face {
                        Some((p, ..)) if p.mouth() => Ladder::Decimate,
                        Some((p, ..)) if p.hair() && super::face::hairs(garment.len(), &super::wearable::triangles_of(&item.faces)).is_some() => Ladder::Whole,
                        _ => Ladder::Auto,
                    };
                    if mode == Ladder::Whole {
                        row["strand_hairs"] = json!(super::face::hairs(garment.len(), &super::wearable::triangles_of(&item.faces)));
                    }
                    let mut ladder = wearable_ladder(&item, &garment, &body_counts, row["coarse_power"].as_f64().unwrap_or(1.0), mode);
                    if cut.iter().any(|c| *c) {
                        let mut dropped = Vec::new();
                        for (kept, tris, uvs) in ladder.iter_mut() {
                            let before = tris.len();
                            let keep: Vec<bool> = tris.iter().map(|t| !t.iter().all(|&v| cut[kept[v as usize] as usize])).collect();
                            let mut flags = keep.iter();
                            tris.retain(|_| *flags.next().unwrap_or(&true));
                            let mut flags = keep.iter();
                            uvs.retain(|_| *flags.next().unwrap_or(&true));
                            dropped.push(before - tris.len());
                        }
                        row["hair_hidden_triangles"] = json!(dropped);
                    }
                    row["lod_vertices"] = json!(ladder.iter().map(|l| l.0.len()).collect::<Vec<_>>());
                    row["lod_pushed"] = json!([]);
                    worn.push((item, garment, slot, ladder, row));
                }
                worn_brows = worn.iter().zip(&faces).filter(|(_, f)| matches!(f, Some((super::face::Part::Brows, ..)))).map(|(w, _)| (w.1.clone(), super::wearable::triangles_of(&w.0.faces))).collect();
                face_shapes = vec![None; worn.len()];
                if !morph_games.is_empty() && faces.iter().any(Option::is_some) {
                    let started = std::time::Instant::now();
                    let hair_any = faces.iter().any(|f| f.as_ref().is_some_and(|(p, ..)| p.hair()));
                    let mut out: Vec<Option<Vec<Vec<Point>>>> = faces.iter().map(|f| f.as_ref().map(|_| Vec::with_capacity(ids.len()))).collect();
                    let jaws: Vec<Vec<bool>> = worn.iter().zip(&faces).map(|(w, f)| f.as_ref().map_or_else(Vec::new, |(p, ..)| super::face::on_jaw(*p, &w.0.binding))).collect();
                    let rootless: Vec<Option<gf_core::wearable::Binding>> = worn.iter().zip(&faces).map(|(w, f)| f.as_ref().filter(|(p, ..)| p.hair()).map(|_| super::face::rootless(&w.0.binding))).collect();
                    let mut lash_fits: Vec<Vec<(usize, super::face::LidFit)>> = vec![Vec::new(); worn.len()];
                    for (k, id) in ids.iter().enumerate() {
                        let moved = if hair_any { Some(frame.with_target(pack, controls, &positions, &load(id)?)) } else { None };
                        let skin_k = super::face::Skin::new(&morph_games[k], &levels[0].triangles);
                        for (w, face) in faces.iter().enumerate() {
                            let (Some((p, ..)), Some(list)) = (face, out[w].as_mut()) else { continue };
                            let neutral_at = &worn[w].1;
                            let mut d: Vec<Point> = match (&moved, &rootless[w], &jaw_poses) {
                                (Some(mf), Some(bare), _) if p.hair() => {
                                    let mut at = mf.evaluate(&worn[w].0.binding)?;
                                    if let (Some((eyes, settings)), Some(moves), Some(Some(weights))) = (&lash_eyes, state_skin_moves.get(k), lash_weights.get(w)) {
                                        let rode = super::face::ride(weights, moves, head_s);
                                        let (cleared, fit) = super::face::on_lids(&at, &rode, eyes, settings, Some(&skin_k));
                                        at = cleared;
                                        lash_fits[w].push((k, fit));
                                    }
                                    if *p == super::face::Part::Brows {
                                        let roots = mf.evaluate(bare)?;
                                        super::face::place_brows(&mut at, &super::wearable::triangles_of(&worn[w].0.faces), &roots, &skin_k);
                                    }
                                    super::wearable::add_offsets(&mut at, &inflations[w], None);
                                    at.iter().zip(neutral_at).map(|(a, b)| [a[0] - b[0], a[1] - b[1], a[2] - b[2]]).collect()
                                }
                                (_, _, Some((poses, pivot))) if p.mouth() => neutral_at.iter().zip(&jaws[w]).map(|(q, &j)| if j { super::face::rigid_delta(&poses[k], *pivot, *q) } else { [0.0; 3] }).collect(),
                                _ => vec![[0.0; 3]; neutral_at.len()],
                            };
                            super::face::floor(&mut d);
                            list.push(d);
                        }
                    }
                    for (((w, face), shapes), fits) in worn.iter_mut().zip(&faces).zip(&out).zip(&lash_fits) {
                        if !fits.is_empty() {
                            let worst = fits.iter().max_by(|a, b| a.1.deepest_mm.total_cmp(&b.1.deepest_mm));
                            w.4["on_lids"]["morph_states"] = json!({"states": fits.len(), "rode": fits.iter().filter(|f| f.1.rode > 0).count(), "pushed": fits.iter().filter(|f| f.1.pushed > 0).count(),
                                                                    "ride_max_mm": fits.iter().map(|f| f.1.ride_max_mm).fold(0.0, f64::max), "push_max_mm": fits.iter().map(|f| f.1.push_max_mm).fold(0.0, f64::max),
                                                                    "covered_inside_max": fits.iter().map(|f| f.1.covered_inside).max(), "covered_deepest_mm": fits.iter().map(|f| f.1.covered_deepest_mm).fold(0.0, f64::max),
                                                                    "deepest": worst.map(|(k, f)| json!({"morph": names[*k], "inside": f.inside, "deepest_mm": f.deepest_mm}))});
                        }
                        let (Some((p, ..)), Some(shapes)) = (face, shapes) else { continue };
                        let moves: Vec<(String, f64)> = names.iter().zip(shapes).map(|(n, d)| (n.clone(), d.iter().map(|x| (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt()).fold(0.0, f64::max) * 1000.0)).filter(|(_, mm)| *mm > 0.01).collect();
                        w.4["shapes"] = json!({"morphs": names.len(), "moving": moves.len(), "floor_mm": super::face::SHAPE_FLOOR_M * 1000.0, "largest": moves.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(n, mm)| json!({"morph": n, "max_mm": mm})),
                                               "method": if p.hair() { "per shape, the binding evaluated on the shaped head (its cage moved by the shape's target; eyebrows set on that shape's exported head surface again, eyelashes left on their lid vertices); the delta to the neutral is the item's morph target of the same name" } else if jaw_poses.is_some() { "per shape, the lower teeth and the tongue take the jaw joint's fitted pose for that shape (the face rig's), the upper teeth none" } else { "no face rig: the mouth parts get zero morph targets (export with --rig face or face2 for the jaw's pose per shape)" }});
                    }
                    face_rows_seconds = started.elapsed().as_secs_f64();
                    face_shapes = out;
                }
                if let Some(head) = head_z
                    && groom.is_some()
                    && let Some((_, strands)) = strand_groups.last_mut()
                {
                    let triangles: Vec<Vec<[u32; 3]>> = worn.iter().map(|(item, ..)| super::wearable::triangles_of(&item.faces)).collect();
                    let covers: Vec<super::wearable::HairCover> = worn
                        .iter()
                        .zip(&triangles)
                        .zip(&faces)
                        .filter(|(((item, ..), _), face)| !item.manifest.transparent && face.is_none())
                        .map(|((w, t), _)| (w, t))
                        .map(|((_, garment, _, _, row), t)| super::wearable::HairCover { positions: garment, triangles: t, hide: row["hair"] == "hide" })
                        .collect();
                    if !covers.is_empty() {
                        let top = placed_dense.iter().copied().max_by(|a, b| a[2].total_cmp(&b[2])).unwrap_or([0.0, 0.0, head]);
                        let under = super::wearable::HairUnder::new(&covers, head, top);
                        let (mut tucked, mut trimmed, before) = (0usize, 0usize, strands.len());
                        for s in strands.iter_mut() {
                            let (cut, t) = under.apply(&mut s.points);
                            tucked += t;
                            let from = cut.iter().position(|c| !c).unwrap_or(cut.len());
                            if from > 0 {
                                trimmed += from;
                                s.points.drain(..from);
                                s.colours.drain(..from.min(s.colours.len()));
                            }
                        }
                        strands.retain(|s| s.points.len() >= 2);
                        let lines: Vec<&[Point]> = strands.iter().map(|s| s.points.as_slice()).collect();
                        let (showing, middles) = under.showing(&lines);
                        if let Some(row) = strand_rows.last_mut() {
                            row["under_worn_items"] = json!({"points_lowered": tucked, "points_hidden_from_the_root": trimmed, "strands_hidden": before - strands.len(), "strands_kept": strands.len(), "points_still_showing": showing, "segment_middles_still_showing": middles,
                                                             "meaning": "strand points above the ears and above the lowest point of a worn solid item that covers the top of the head (a hat; a beard or glasses never count) are kept 2 mm under the lowest of its surfaces straight above or below them, segment middles too (the higher end comes down first), never below 2 mm under the item's lowest point; where the item sits inside the head, hair held under it can end inside the skin, hidden by the item; with that item's hair setting hide, each strand's points under its crown (not its brim), from the root, are left out"});
                        }
                    }
                }
            }
            let (body_triangles, body_uvs): (Vec<[u32; 3]>, Vec<[gf_geom::Uv; 3]>) = if covered.is_empty() {
                (st.triangles.clone(), st.uvs.clone())
            } else {
                let hidden = super::wearable::hidden_body(pack, body_lod, &st, &covered)?;
                st.triangles.iter().zip(&st.uvs).filter(|(t, _)| !t.iter().all(|&v| hidden[v as usize])).map(|(t, u)| (*t, *u)).unzip()
            };
            let surface = gm::split_seams(&body_triangles, &gltf_v(&body_uvs));
            let name = format!("Body_LOD{i}");
            let body_skin = match (&body_rig, &head_influences) {
                (Some(br), Some(hi)) => {
                    let (_, kept) = pack.lod_mesh(body_lod)?;
                    let copies: HashMap<u32, u32> = st.seam_copies.iter().copied().collect();
                    let mut infl: Vec<gf_core::body_rig::Influences> = Vec::with_capacity(surface.source.len());
                    for &v in &surface.source {
                        let x = match (st.source[v as usize], copies.get(&v)) {
                            (Some(u), _) => {
                                let k = *kept.get(u as usize).ok_or_else(|| format!("{name}: body vertex {u} is outside its LOD"))?;
                                let none: Vec<(usize, f64)> = Vec::new();
                                let of_cage = |c: u32| br.by_obj.get(&pack.source[c as usize]).map(Vec::as_slice).unwrap_or(&none);
                                match &pack.fine {
                                    Some(f) => {
                                        let parts: Vec<(f64, &[(usize, f64)])> = f.stencil.rows[k as usize].iter().map(|&(c, w)| (w, of_cage(c))).collect();
                                        gf_core::body_rig::strongest(&gf_core::body_rig::mix(&parts), body_cap)
                                    }
                                    None => gf_core::body_rig::strongest(of_cage(k), body_cap),
                                }
                            }
                            (None, Some(&h)) => hi[level.map[h as usize] as usize].clone(),
                            (None, None) => return Err(format!("{name}: body vertex {v} is neither the body's nor a seam copy")),
                        };
                        infl.push(if x.is_empty() { vec![(0, 1.0)] } else { x });
                    }
                    Some(skin_data(&infl.iter().map(Vec::as_slice).collect::<Vec<_>>()))
                }
                _ => None,
            };
            rows.push(json!({"node": name, "body_lod": body_lod, "head_node": level.name, "vertices": surface.source.len(),
                             "triangles": st.triangles.len(), "seam_points": seam.len(), "gates": report}));
            skin_slots.push(body_lods.len());
            body_lods.push(Lod {
                name,
                positions: surface.source.iter().map(|&v| gm::to_gltf(st.positions[v as usize])).collect(),
                normals: surface.source.iter().map(|&v| gm::to_gltf(normals[v as usize])).collect(),
                uvs: surface.uvs.clone(),
                indices: surface.indices,
                morphs: Vec::new(),
                skin: body_skin.or_else(|| rig_data.as_ref().map(|_| gltf::SkinData {
                    joints: vec![[0, 1, 2, 0]; surface.source.len()],
                    weights: vec![[1.0, 0.0, 0.0, 0.0]; surface.source.len()],
                    joints_1: Vec::new(),
                    weights_1: Vec::new(),
                })),
                material: None,
                custom: Vec::new(),
            });
            if genitals && st.positions.len() >= GENITAL_MIN_BODY_VERTICES {
                let level = pack.fine.as_ref().map_or(2, |f| f.level).saturating_sub(i);
                let (lod, report) = genital_lod(pack, controls, level, &st.positions, &normals, body_rig.as_ref().map(|br| &br.by_obj), format!("Genitals_LOD{i}"), body_cap)?;
                genital_rows.push(report);
                skin_slots.push(body_lods.len());
                body_lods.push(lod);
            }
            if !worn.is_empty() {
                let node_names = worn_node_names(&worn.iter().map(|w| w.0.manifest.name.as_str()).collect::<Vec<_>>());
                let mut points = game.clone();
                points.extend_from_slice(&st.positions);
                let h = game.len() as u32;
                let tris: Vec<[u32; 3]> = level.triangles.iter().copied().chain(st.triangles.iter().map(|t| t.map(|v| v + h))).collect();
                let surface = super::wearable::Surface::new(points, &tris);
                let mut placed: Vec<Vec<Point>> = Vec::with_capacity(worn.len());
                if i == 0 {
                    clear0 = worn.iter().map(|(item, garment, ..)| if item.manifest.transparent && item.manifest.attach.is_none() { super::wearable::clearances(garment, &surface) } else { Vec::new() }).collect();
                }
                for (w, (item, garment, _, ladder, row)) in worn.iter_mut().enumerate() {
                    if i == 0 && node_names[w].1 != node_safe(&item.manifest.name) {
                        row["node_name"] = json!(node_names[w].1);
                    }
                    let (kept, tris, _) = &ladder[i.min(ladder.len() - 1)];
                    let mut positions: Vec<Point> = kept.iter().map(|&k| garment[k as usize]).collect();
                    if let (true, Some((p, raw, roots))) = (i > 0, &faces[w]) {
                        if *p == super::face::Part::Brows {
                            let skin_i = super::face::Skin::new(&game, &level.triangles);
                            positions = kept.iter().map(|&k| raw[k as usize]).collect();
                            let r: Vec<Point> = kept.iter().map(|&k| roots[k as usize]).collect();
                            let moved = super::face::place_brows(&mut positions, tris, &r, &skin_i);
                            super::wearable::add_offsets(&mut positions, &inflations[w], Some(kept));
                            if !row["lod_resurfaced"].is_array() {
                                row["lod_resurfaced"] = json!([]);
                            }
                            if let Some(list) = row["lod_resurfaced"].as_array_mut() {
                                list.push(moved["shift_mm"]["max"].clone());
                            }
                        }
                    } else if i > 0 && item.manifest.attach.is_none() {
                        let pushed = if item.manifest.transparent {
                            super::wearable::keep_outside(&mut positions, kept, tris, &surface, &clear0[w])
                        } else {
                            super::wearable::push_out(&mut positions, tris, &surface, super::wearable::CLEARANCE_M)
                        };
                        if let Some(list) = row["lod_pushed"].as_array_mut() {
                            list.push(pushed["moved"].clone());
                        }
                        if pushed.get("lifted").is_some() {
                            if !row["lod_lifted"].is_array() {
                                row["lod_lifted"] = json!([]);
                            }
                            if let Some(list) = row["lod_lifted"].as_array_mut() {
                                list.push(pushed["lifted"].clone());
                            }
                        }
                    }
                    placed.push(positions);
                }
                if i > 0 {
                    let mut layers: Vec<super::wearable::Layered> = worn
                        .iter()
                        .zip(placed.iter_mut())
                        .zip(&faces)
                        .map(|(((item, _, _, ladder, row), positions), face)| super::wearable::Layered {
                            triangles: ladder[i.min(ladder.len() - 1)].1.clone(),
                            depth: row["depth"].as_f64().unwrap_or(50.0),
                            opaque: !item.manifest.transparent && item.manifest.attach.is_none() && face.is_none(),
                            transparent: item.manifest.transparent && face.is_none(),
                            rigid: item.manifest.attach.is_some() || face.is_some(),
                            hide_hair: row["hair"] == "hide",
                            cut: None,
                            faces_out: row["faces_out"] != false,
                            positions,
                        })
                        .collect();
                    super::wearable::layer(&mut layers, head_z);
                }
                if i == 0 && levels.len() > GENTLE_LEVELS + 1 && worn.iter().any(|w| w.4["scalp_cap"] == true) {
                    let cap_map = gf_core::skin_map::build(&base.triangle_uvs, cap_size, CAP_PAD);
                    let regions = gf_core::skin_regions::build(&game, &gf_core::game_mesh::game_normals(&game, &base.triangles), &base.triangles, &gf_core::base_landmarks::on(&placed_dense)?)?;
                    let face: Vec<usize> = gf_core::skin_regions::NAMES.iter().enumerate().filter(|(_, n)| CAP_FACE.contains(n)).map(|(k, _)| k).collect();
                    if face.len() != CAP_FACE.len() {
                        return Err(format!("the scalp cap keeps off {CAP_FACE:?}, and the skin regions are {:?}", gf_core::skin_regions::NAMES));
                    }
                    let scalp: Vec<f64> = regions.weights.iter().map(|w| (1.0 - face.iter().map(|&k| w[k] as f64).sum::<f64>()).clamp(0.0, 1.0)).collect();
                    for (((item, _, _, ladder, row), positions), w) in worn.iter().zip(&placed).zip(&worn_refs) {
                        if row["scalp_cap"] != true {
                            continue;
                        }
                        let decoded = crate::fabric::card_colour_texture(&store, &w.asset, item, w.material.as_ref(), wear_max).ok().flatten();
                        let Some((colour, (w, h, rgba))) = decoded.and_then(|d| super::wearable::hair_colour(&d.2).map(|c| (c, d))) else {
                            cap_parts.push((item.manifest.name.clone(), Vec::new(), [0.0; 3]));
                            continue;
                        };
                        let samples = super::wearable::hair_samples(positions, &ladder[0].1, &ladder[0].2, (w, h, &rgba), super::wearable::CAP_SAMPLE_M);
                        let hair = super::wearable::Surface::new(samples, &[]);
                        let mask = super::wearable::cap_mask(&cap_map, &game, &base.triangles, &scalp, &hair, super::wearable::CAP_REACH_M + inflated_m(row).max(0.0));
                        cap_parts.push((item.manifest.name.clone(), mask, colour));
                    }
                }
                if i == 0
                    && groom.is_none()
                    && let Some(st) = &strand_settings
                {
                    let mut hairs = Vec::new();
                    let chosen = worn.iter().any(|w| w.4["strands"] == true);
                    for (((item, _, _, ladder, row), positions), worn_ref) in worn.iter().zip(&placed).zip(&worn_refs) {
                        if !item.manifest.transparent || item.manifest.attach.is_some() || (chosen && row["strands"] != true) {
                            continue;
                        }
                        let Some((w, h, rgba)) = crate::fabric::card_colour_texture(&store, &worn_ref.asset, item, worn_ref.material.as_ref(), wear_max).ok().flatten() else {
                            strand_rows.push(json!({"wearable": item.manifest.name, "strands": 0, "reason": "no colour texture to trace"}));
                            continue;
                        };
                        let area = super::strands::opaque_area(positions, &ladder[0].1, &ladder[0].2, &super::strands::Texture { width: w, height: h, rgba: &rgba });
                        hairs.push((item.manifest.name.clone(), positions, &ladder[0], (w, h, rgba), area, inflated_m(row)));
                    }
                    let total: f64 = hairs.iter().map(|x| x.4).sum();
                    for (k, (name, positions, lod, (w, h, rgba), area, lift)) in hairs.iter().enumerate() {
                        let count = if total > 0.0 { ((area / total) * st.count as f64).round().max(1.0) as usize } else { 0 };
                        let tex = super::strands::Texture { width: *w, height: *h, rgba };
                        let (rank, roots) = super::strands::rank_on(&surface, positions, &lod.1, *lift);
                        let (strands, mut row) = super::strands::from_cards(positions, &lod.1, &lod.2, &tex, count, st.points, st.seed.wrapping_add(k as u64), &rank);
                        row["wearable"] = json!(name);
                        row["root_vertices"] = json!(roots);
                        strand_rows.push(row);
                        strand_groups.push((name.clone(), strands));
                    }
                }
                if i == 0
                    && let (Some(br), Some(rig)) = (&body_rig, body_gltf_rig.as_mut())
                {
                    let mut skin_points: Vec<(u32, Point)> = frame.skin_points().filter(|(o, _)| br.by_obj.contains_key(o)).collect();
                    skin_points.sort_by_key(|x| x.0);
                    let skin: Vec<(Point, &[(usize, f64)])> = skin_points.iter().map(|(o, p)| (*p, br.by_obj[o].as_slice())).collect();
                    let face_skin0 = super::face::Skin::new(&game, &level.triangles);
                    for (w, (((item, _, _, ladder, row), positions), (label, stem))) in worn.iter().zip(&placed).zip(&node_names).enumerate() {
                        if let Some((p, _, roots)) = &faces[w] {
                            opening_rows.push(Value::Null);
                            if p.hair() {
                                spring_skin.push(head_influences.as_ref().map(|hi| super::face::follow_skin(roots, &face_skin0, hi, body_cap).0));
                            } else {
                                let jaw = super::face::on_jaw(*p, &item.binding);
                                let joint = |on: bool| if on { jaw_joint.unwrap_or(br.head_joint) } else { br.head_joint };
                                spring_skin.push(Some(jaw.iter().map(|&j| vec![(joint(j), 1.0)]).collect()));
                            }
                            continue;
                        }
                        if row["physics"] != "springbone" {
                            let reach = row["opening_m"].as_f64().unwrap_or(0.0);
                            let applies = row["physics"] != "cloth" && !item.manifest.transparent && item.manifest.attach.is_none() && reach > 0.0;
                            if !applies && item.manifest.follow.is_none() {
                                opening_rows.push(Value::Null);
                                spring_skin.push(None);
                                continue;
                            }
                            let bound = binding_influences(item, &br.by_obj, body_cap);
                            let (blended, mut opening) = if applies {
                                let (b, n) = super::wearable::opening_influences(positions, &ladder[0].1, &bound, &skin, reach);
                                (b, json!({"reach_m": reach, "vertices_blended": n}))
                            } else {
                                (bound, json!({}))
                            };
                            let blended = match &item.manifest.follow {
                                Some(f) => {
                                    let (followed, n, bone) = super::wearable::follow_influences(f, &blended, &br.rig, br.head_joint, body_cap)?;
                                    opening["follows"] = json!({"bone": bone, "vertices": n});
                                    followed
                                }
                                None => blended,
                            };
                            opening_rows.push(opening);
                            spring_skin.push(Some(blended));
                            continue;
                        }
                        opening_rows.push(Value::Null);
                        let tris = &ladder[0].1;
                        let lift = inflated_m(row);
                        let pin: Vec<f32> = positions.iter().map(|&p| surface.nearest(p, 0.1).map_or(0.0, |j| super::wearable::pin_weight(surface.signed(p, j) - lift))).collect();
                        let body = binding_influences(item, &br.by_obj, body_cap);
                        let dominant: Vec<usize> = body.iter().map(|b| b.iter().copied().max_by(|x, y| x.1.total_cmp(&y.1)).map_or(0, |x| x.0)).collect();
                        let (seed, anchor) = super::wearable::spring_seeds(positions, &pin, &dominant);
                        let chains = super::wearable::build_chains(positions, tris, &seed);
                        let mut first = Vec::new();
                        for (c, chain) in chains.chains.iter().enumerate() {
                            let mut score = vec![0.0; rig.names.len()];
                            for &v in &chain.root_vertices {
                                for &(j, w) in &body[v as usize] {
                                    score[j] += w;
                                }
                            }
                            let parent = (0..score.len()).max_by(|&a, &b| score[a].total_cmp(&score[b])).unwrap_or(br.head_joint);
                            let start = rig.names.len();
                            first.push(start);
                            let mut joints = Vec::new();
                            for (s_, p) in chain.joints.iter().enumerate() {
                                rig.names.push(format!("{stem}_chain{c}_{s_}"));
                                rig.parents.push(Some(if s_ == 0 { parent } else { start + s_ - 1 }));
                                rig.global.push(gm::to_gltf(*p));
                                joints.push(start + s_);
                            }
                            springs.push(json!({"wearable": label, "chain": c, "joints": joints, "parent_bone": rig.names[parent], "root_vertices": chain.root_vertices.len()}));
                        }
                        if rig.names.len() > 256 {
                            return Err(format!("{} chain joints take the skin past 256 joints", item.manifest.name));
                        }
                        let blended: Vec<gf_core::body_rig::Influences> = (0..positions.len())
                            .map(|v| match chains.along[v] {
                                Some((c, t)) => {
                                    let lo = (t.floor() as usize).min(super::wearable::CHAIN_SEGMENTS);
                                    let hi = (lo + 1).min(super::wearable::CHAIN_SEGMENTS);
                                    let f = (t - lo as f64).clamp(0.0, 1.0);
                                    let chain_w = vec![(first[c] + lo, 1.0 - f), (first[c] + hi, f)];
                                    let p = if Some(dominant[v]) == anchor { pin[v] as f64 } else { 0.0 };
                                    let x = gf_core::body_rig::strongest(&gf_core::body_rig::mix(&[(p, body[v].as_slice()), (1.0 - p, chain_w.as_slice())]), body_cap);
                                    if x.is_empty() { vec![(0, 1.0)] } else { x }
                                }
                                None => body[v].clone(),
                            })
                            .collect();
                        spring_skin.push(Some(blended));
                    }
                }
                let order = |k: usize| (worn[k].4["depth"].as_f64().unwrap_or(50.0), k);
                let clothes_under = |cloth: usize| {
                    let (mut points, mut tris) = (Vec::new(), Vec::new());
                    for (k, ((item, _, _, ladder, row), positions)) in worn.iter().zip(&placed).enumerate() {
                        if row["physics"] == "cloth" || item.manifest.transparent || item.manifest.attach.is_some() || faces[k].is_some() || order(k).0.total_cmp(&order(cloth).0).then(k.cmp(&cloth)).is_ge() {
                            continue;
                        }
                        let offset = points.len() as u32;
                        points.extend_from_slice(positions);
                        tris.extend(super::wearable::wound_out(&ladder[i.min(ladder.len() - 1)].1, row["faces_out"] != false).iter().map(|t| t.map(|v| v + offset)));
                    }
                    (!points.is_empty()).then(|| super::wearable::Surface::new(points, &tris))
                };
                for (w, (((item, _, slot, ladder, row), positions), override_skin)) in worn.iter().zip(&placed).zip(spring_skin.iter().chain(std::iter::repeat(&None))).enumerate() {
                    let (kept, tris, uvs) = &ladder[i.min(ladder.len() - 1)];
                    let joint = item.manifest.attach.as_ref().and_then(|a| body_rig.as_ref().and_then(|br| br.rig.bones.iter().position(|b| b.name == a.bone)));
                    let pin: Option<Vec<f32>> = (row["physics"] == "cloth").then(|| {
                        let lift = inflated_m(row);
                        let on = |s: &super::wearable::Surface, p: Point| s.nearest(p, 0.1).map_or(0.0, |j| super::wearable::pin_weight(s.signed(p, j) - lift));
                        let under = clothes_under(w);
                        positions.iter().map(|&p| on(&surface, p).max(under.as_ref().map_or(0.0, |s| on(s, p)))).collect()
                    });
                    let lod = garment_lod(item, positions, kept, tris, uvs, body_rig.as_ref().map(|br| &br.by_obj), joint, *slot, pin.as_deref(), override_skin.as_deref(), body_cap, face_shapes.get(w).and_then(|s| s.as_deref()).map(|d| (d, morph_total)));
                    wear_slots.push((body_lods.len(), *slot));
                    if pin.is_some() {
                        cloth_nodes.entry(node_names[w].0.clone()).or_default().push(format!("{}_LOD{i}", node_names[w].1));
                    }
                    body_lods.push(Lod { name: format!("{}_LOD{i}", node_names[w].1), ..lod });
                }
            }
        }
        let report_only = match opts.get("body-gates").map(String::as_str).unwrap_or("refuse") {
            "refuse" => false,
            "report" => true,
            other => return Err(format!("--body-gates must be refuse or report, got {other}")),
        };
        if !failures.is_empty() && !report_only {
            return Err(format!("body stitch gates failed: {}", failures.join("; ")));
        }
        body_meta = json!({"mode": pack.mode, "pack": opts.get("body"), "source": pack_manifest["source"], "controls": controls, "lods": rows,
                           "mesh": "one mesh node per body LOD (Body_LODn beside Head_LODn), its own material slot and the body's UV layout; the seam vertices are copies of the head's with the same position, normal and skin weights",
                           "skin": if let Some(br) = &body_rig { br.meta.clone() } else if rig_data.is_some() { json!("every body vertex weighted 1.0 to the neck joint, like the head's seam vertices") } else { Value::Null }});
        if !failures.is_empty() {
            body_meta["gates_failed"] = json!({"exported_anyway": "--body-gates report", "failures": failures});
        }
        if (!cloth_nodes.is_empty() || !springs.is_empty())
            && let Some(br) = &body_rig
        {
            let caps = super::wearable::capsules(pack, controls, &br.rig, &br.by_obj, &frame)?;
            let colliders: Vec<Value> = caps
                .iter()
                .map(|c| json!({"joint": c.joint, "bone": c.name, "head": gm::to_gltf(c.head), "tail": gm::to_gltf(c.tail), "radius": c.radius as f32, "from_vertices": c.vertices}))
                .collect();
            let cloth: Vec<Value> = cloth_nodes.iter().map(|(name, nodes)| json!({"wearable": name, "nodes": nodes, "pin": "_PIN"})).collect();
            physics_ext = Some(json!({"version": 1, "colliders": colliders, "cloth": cloth, "springs": springs,
                                      "spring_defaults": {"stiffness": 1.0, "drag": 0.4, "gravity": 0.1, "hit_radius_m": 0.02},
                                      "pin": {"near_m": super::wearable::PIN_NEAR_M, "far_m": super::wearable::PIN_FAR_M},
                                      "frame": "glTF: metres, y up, in the Character root's space (the root's transform applies, like the meshes')"}));
            body_meta["physics"] = json!({"colliders": colliders.len(), "cloth": cloth_nodes.len(), "springs": springs.len(), "extension": "GAZEFORGE_physics"});
        }
        if !worn.is_empty() {
            let items: Vec<Value> = worn
                .iter()
                .enumerate()
                .map(|(k, w)| {
                    let mut row = w.4.clone();
                    row["opening"] = opening_rows.get(k).cloned().unwrap_or(Value::Null);
                    row
                })
                .collect();
            body_meta["wearables"] = json!({"items": items, "hidden_base_vertices": covered.len(),
                                            "method": "MakeHuman clothes bindings evaluated on the character (head cage on the dense head, body and helpers on the shaped body with its controls), outward-facing vertices of opaque wearables inside or within 2 mm of the stitched LOD0 character pushed out along its normal (alpha cards are left as they are), then each opaque wearable pushed out of the opaque ones with a lower z_depth (shoes 5 under trousers 50); one node per wearable per LOD (<name>_LODn): LOD0 the full garment, each coarser level a nested decimation sized by the body level's vertex ratio (at least 32 vertices), every kept vertex an original one so the binding and skin carry over (a wearable made of many alpha cards keeps whole cards, spread over it farthest-first from the largest, instead of collapsing them), each coarser level pushed out of its own body level (lod_pushed: vertices moved per level; an alpha-card item only where it lay outside the character at full detail, and its triangles that sag up to 1 cm under the coarse body lifted clear: lod_lifted) and layered again by z_depth (or the item's layer); body triangles whose corners are all covered by a hide_body wearable are left out of every body LOD; skinned through the binding's base vertices when a rig is asked, an opaque bound item's vertices within opening_m of its open edges blending toward the nearest body vertex's weights (fully at the edge) so cuffs and collars follow the hand and head"});
            if faces.iter().any(Option::is_some) {
                body_meta["wearables"]["face_parts"] = json!({
                    "hair_colour_srgb": hair.map(super::face::to_srgb), "hair_colour_from": hair_source, "shapes_seconds": face_rows_seconds,
                    "method": "worn items whose category is eyebrows, eyelashes, teeth or tongue (or whose name and MakeHuman folder say so under a generic facial_hair or other) are face parts: never pushed out of the skin or layered; eyelashes sit where their binding puts them (on the lid margin's vertices), eyebrows too, each vertex then moved by the gap between its bound cage point and the exported head surface of that level of detail and kept 0.2 mm above it (resurfaced), both coloured by their tint, which replaces the colour and keeps the texture's alpha, or else by the character's hair (the groom's colour, else the worn hair cards' colour, else the skin look's hair, else dark brown; eyelashes at 0.45 of it), a strand item keeps whole hairs on its coarser levels, skinned by the head's own (face rig) weights at its bound points, and given every head morph target by name; teeth and the tongue follow the head fit around the mouth as rigid groups, the lower teeth and the tongue skinned to the jaw and moved by the jaw joint's pose per shape when the face rig is exported"});
            }
        }
        if genitals {
            body_meta["genitals"] = json!({"kind": "male", "lods": genital_rows,
                                           "method": "MakeHuman's helper-genital patch, shaped with the body's helpers (macros and the genital targets), refined by Catmull-Clark (one level less per LOD), its rim set on that LOD's body surface 2 mm inside along the body normal; one mesh per LOD (Genitals_LODn) on every LOD whose body keeps at least 2500 vertices (coarser LODs carry none), skinned like the body when a rig is asked"});
        }
    }
    let mut lods = Vec::new();
    let mut lod_meta = Vec::new();
    for (i, level) in levels.iter().enumerate() {
        let surface = gm::split_seams(&level.triangles, &level.uvs);
        let (game, mut normals) = lod_state(level, &neutral.game);
        let shared = seam_normals.get(i);
        if let Some(over) = shared {
            for (&v, n) in over {
                normals[v as usize] = *n;
            }
        }
        let pick = |v: &[Point]| -> Vec<Point> { surface.source.iter().map(|&g| v[g as usize]).collect() };
        let (gp, gn) = (pick(&game), pick(&normals));
        let mut morphs = Vec::new();
        let mut corrective_morphs = Vec::new();
        for mg in &morph_games {
            let (eg, mut en) = lod_state(level, mg);
            if let Some(over) = shared {
                for (&v, n) in over {
                    en[v as usize] = *n;
                }
            }
            let (ep, enn) = (pick(&eg), pick(&en));
            let mut positions_delta: Vec<[f32; 3]> = gp.iter().zip(&ep).map(|(a, b)| delta(*a, *b)).collect();
            let mut normals_delta: Vec<[f32; 3]> = gn.iter().zip(&enn).map(|(a, b)| delta(*a, *b)).collect();
            if let Some(floor) = floor_m {
                let length = |v: &[f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                for (p, q) in positions_delta.iter_mut().zip(normals_delta.iter_mut()) {
                    if (length(p) as f64) < floor {
                        *p = [0.0; 3];
                    }
                    if length(q) < NORMAL_FLOOR {
                        *q = [0.0; 3];
                    }
                }
            }
            morphs.push(MorphData { positions: positions_delta, normals: normals_delta });
            if let (Some((poses, pivots)), Some(influences)) = (&face2_correctives, corrective_skin.as_ref().or(face_skin.as_ref())) {
                let inf: Vec<&[(usize, f64)]> = surface.source.iter().map(|&g| influences[level.map[g as usize] as usize].as_slice()).collect();
                let c = gf_core::face_rig2::corrective(&gp, &gn, &inf, pivots, &poses[corrective_morphs.len()], &ep, &enn);
                let mut positions: Vec<[f32; 3]> = c.positions.iter().map(|d| gm::to_gltf(*d)).collect();
                let mut normals: Vec<[f32; 3]> = c.normals.iter().map(|d| gm::to_gltf(*d)).collect();
                if let Some(floor) = floor_m {
                    let length = |v: &[f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    for (p, q) in positions.iter_mut().zip(normals.iter_mut()) {
                        if (length(p) as f64) < floor {
                            *p = [0.0; 3];
                        }
                        if length(q) < NORMAL_FLOOR {
                            *q = [0.0; 3];
                        }
                    }
                }
                corrective_morphs.push(MorphData { positions, normals });
            }
        }
        morphs.extend(corrective_morphs);
        lod_meta.push(json!({"node": level.name, "game_vertices": level.mesh.kept.len(), "vertices": surface.source.len(),
                             "triangles": level.triangles.len(),
                             "screen_size": if i == 0 { 1.0 } else { screens[i - 1] }}));
        let face_lod_skin = face_skin.as_ref().map(|influences| {
            let wide = influences.iter().any(|i| i.len() > 4);
            let mut joints = Vec::with_capacity(surface.source.len());
            let mut weights = Vec::with_capacity(surface.source.len());
            let mut joints_1 = Vec::new();
            let mut weights_1 = Vec::new();
            for &g in &surface.source {
                let (mut j, mut w) = ([0u8; 8], [0.0f32; 8]);
                for (k, &(joint, weight)) in influences[level.map[g as usize] as usize].iter().enumerate() {
                    j[k] = joint as u8;
                    w[k] = weight as f32;
                }
                joints.push([j[0], j[1], j[2], j[3]]);
                weights.push([w[0], w[1], w[2], w[3]]);
                if wide {
                    joints_1.push([j[4], j[5], j[6], j[7]]);
                    weights_1.push([w[4], w[5], w[6], w[7]]);
                }
            }
            gltf::SkinData { joints, weights, joints_1, weights_1 }
        });
        let body_rig_skin = head_influences.as_ref().map(|hi| skin_data(&surface.source.iter().map(|&g| hi[level.map[g as usize] as usize].as_slice()).collect::<Vec<_>>()));
        let skin = if face_lod_skin.is_some() { face_lod_skin } else if body_rig_skin.is_some() { body_rig_skin } else { rig_data.as_ref().map(|(_, weights)| {
            let w: Vec<[f32; 4]> = surface
                .source
                .iter()
                .map(|&g| {
                    let x = weights[level.map[g as usize] as usize];
                    let q = |v: f64| ((v * WEIGHT_STEPS).round() / WEIGHT_STEPS) as f32;
                    let neck = q(x[0]);
                    let jaw = q(x[2]).min(1.0 - neck);
                    [neck, 1.0 - neck - jaw, jaw, 0.0]
                })
                .collect();
            gltf::SkinData { joints: vec![[0, 1, 2, 0]; w.len()], weights: w, joints_1: Vec::new(), weights_1: Vec::new() }
        }) };
        lods.push(Lod {
            name: level.name.clone(),
            positions: gp.iter().map(|p| gm::to_gltf(*p)).collect(),
            normals: gn.iter().map(|p| gm::to_gltf(*p)).collect(),
            uvs: surface.uvs.clone(),
            indices: surface.indices,
            morphs,
            skin,
            material: None,
            custom: Vec::new(),
        });
    }
    let morph_meta: Vec<Value> = ids
        .iter()
        .zip(&names)
        .zip(&morph_games)
        .map(|((id, name), mg)| {
            let d = gm::displacement(&neutral.game, mg);
            json!({"name": name, "target": id, "game_vertices_moved": d.entries, "max_mm": d.max_mm,
                   "over_0p01_mm": d.over_0p01_mm, "over_0p1_mm": d.over_0p1_mm})
        })
        .collect();
    let tool = format!("gazeforge {}", env!("CARGO_PKG_VERSION"));
    let extras = json!({"spec": spec.revision(), "pack": spec.base.pack, "game_base": game_ref,
                        "placement": placement.version().to_string(), "tool": tool});
    let glb_names: Vec<String> = if face2_correctives.is_some() { names.iter().cloned().chain(names.iter().map(|n| format!("{n}.corrective"))).collect() } else { names.clone() };
    if let (false, true, Some(eyes)) = (rigged, spec.eyeballs.is_some(), &moved_eyes) {
        for eye in eyes {
            let mut vertices = eye.vertices.clone();
            if let Some((pivot, s)) = head_scale {
                gf_core::body::scale_about(&mut vertices, pivot, s);
            }
            if eye_model.is_some() {
                let (joint, origin) = match &body_rig {
                    Some(br) => {
                        let j = eye_bones[if eye.centre[0] >= 0.0 { 0 } else { 1 }].unwrap_or(br.head_joint);
                        (Some(j), br.heads[j])
                    }
                    None => (None, [0.0; 3]),
                };
                eye_parts.push(eye_part_mesh(eye, if eye.centre[0] < 0.0 { "Eye_R" } else { "Eye_L" }, joint, origin, &vertices));
                continue;
            }
            body_lods.push(Lod {
                name: if eye.centre[0] < 0.0 { "Eye_R" } else { "Eye_L" }.into(),
                positions: vertices.iter().map(|p| gm::to_gltf(*p)).collect(),
                normals: eye.vertex_normals().iter().map(|n| gm::to_gltf(*n)).collect(),
                uvs: vec![[0.0, 0.0]; vertices.len()],
                indices: eye.triangles.iter().flatten().copied().collect(),
                morphs: Vec::new(),
                skin: body_rig.as_ref().map(|br| skin_data(&vec![[(br.head_joint, 1.0)].as_slice(); vertices.len()])),
                material: None,
                custom: Vec::new(),
            });
        }
    }
    let mut materials = match &eye_model {
        Some(m) if !eye_parts.is_empty() => eye_materials(m)?,
        _ => Vec::new(),
    };
    let first_wear = materials.len();
    for (index, slot) in wear_slots {
        body_lods[index].material = Some(first_wear + slot);
    }
    materials.extend(wear_materials);
    let skin_report = match &spec.skin {
        Some(skin) => {
            crate::jobs::progress("skin", 0, 1, "textures and layers");
            let (material, mut report, head) = crate::skin::head_material(&store, skin, &dense.positions, &base)?;
            if !worn_brows.is_empty() {
                report["worn_eyebrows"] = super::face::painted_brows(&head.map, &head.albedo, &neutral.game, &base.triangles, &worn_brows);
            }
            for lod in lods.iter_mut() {
                lod.material = Some(materials.len());
            }
            materials.push(material);
            if let (Some((pack, _, _)), false) = (&body, skin_slots.is_empty()) {
                crate::jobs::progress("skin", 0, 1, "body textures");
                let reloaded = match (body_from_spec, &spec.body) {
                    (true, Some(b)) => Some(store.load_body(&b.canonical().pack)?.1),
                    _ => None,
                };
                let neutral = reloaded.as_ref().unwrap_or(pack);
                let view = crate::skin_body::HeadView { map: &head.map, albedo: &head.albedo, orm: &head.orm, positions: &head.positions, triangles: &base.triangles, uvs: &base.triangle_uvs, kept: &base.kept };
                let made = crate::skin_body::body_skin(neutral, &skin.look, skin.size, &view, head.face.as_deref())?;
                let slot = materials.len();
                materials.push(crate::skin_body::material(&made)?);
                for &i in &skin_slots {
                    body_lods[i].material = Some(slot);
                }
                report["body"] = made.report;
                report["body"]["nodes"] = json!(skin_slots.iter().map(|&i| body_lods[i].name.clone()).collect::<Vec<_>>());
            }
            Some(report)
        }
        None => None,
    };
    if cap_parts.iter().any(|p| !p.1.is_empty()) && lods.len() > GENTLE_LEVELS + 1 {
        let size = spec.skin.as_ref().map_or(CAP_SIZE, |s| s.size);
        let skin_index = lods[0].material;
        let mut rgba = match skin_index.and_then(|k| materials[k].base_texture.as_ref()) {
            Some(png) => gf_io::png::decode_rgba(png)?.2,
            None => vec![255u8; size * size * 4],
        };
        let from = skin_index.map(|k| &materials[k]);
        let decode = |png: &Option<Vec<u8>>| png.as_ref().and_then(|p| gf_io::png::decode_rgba(p).ok()).filter(|d| d.0 == size && d.1 == size).map(|d| d.2);
        let mut normal = decode(&from.and_then(|m| m.normal_texture.clone()));
        let mut orm = decode(&from.and_then(|m| m.orm_texture.clone()));
        let mix = |v: &mut u8, to: f32, m: f32| *v = (*v as f32 * (1.0 - m) + to * m).round().clamp(0.0, 255.0) as u8;
        let mut texels = vec![0usize; cap_parts.len()];
        for k in 0..size * size {
            let (best, m) = cap_parts.iter().enumerate().filter(|p| !p.1.1.is_empty()).map(|(i, p)| (i, p.1[k])).fold((0, 0.0f32), |a, b| if b.1 > a.1 { b } else { a });
            if m <= 0.0 {
                continue;
            }
            if m >= 0.5 {
                texels[best] += 1;
            }
            let c = cap_parts[best].2;
            for ch in 0..3 {
                mix(&mut rgba[k * 4 + ch], c[ch], m);
            }
            if let Some(n) = normal.as_mut() {
                for (ch, flat) in [128.0, 128.0, 255.0].into_iter().enumerate() {
                    mix(&mut n[k * 4 + ch], flat, m);
                }
            }
            if let Some(o) = orm.as_mut() {
                mix(&mut o[k * 4 + 1], 255.0, m);
            }
        }
        let dropped = from.is_some_and(|m| m.extension.is_some());
        let far = gltf::Material {
            name: "head_far".into(),
            base_color: [1.0; 4],
            base_texture: Some(gf_io::png::rgba(size, size, &rgba)?),
            normal_texture: normal.map(|n| gf_io::png::rgba(size, size, &n)).transpose()?,
            orm_texture: orm.map(|o| gf_io::png::rgba(size, size, &o)).transpose()?,
            metallic: 0.0,
            roughness: from.map_or(1.0, |m| m.roughness),
            transmission: None,
            ior: None,
            blend: false,
            alpha_cutoff: None,
            double_sided: false,
            extension: None,
            ..Default::default()
        };
        let index = materials.len();
        materials.push(far);
        for lod in lods.iter_mut().skip(GENTLE_LEVELS + 1) {
            lod.material = Some(index);
        }
        if body_meta["wearables"].is_object() {
            body_meta["wearables"]["scalp_cap"] = json!({
                "head_levels": (GENTLE_LEVELS + 1..lods.len()).collect::<Vec<_>>(), "texture_size": size, "reach_mm": super::wearable::CAP_REACH_M * 1000.0, "never_on": CAP_FACE,
                "on_skin": skin_index.is_some(), "live_skin_layers_dropped": dropped,
                "items": cap_parts.iter().zip(&texels).map(|(p, &t)| if p.1.is_empty() { json!({"name": p.0, "skipped": "no colour texture"}) } else { json!({"name": p.0, "colour": p.2, "texels": t}) }).collect::<Vec<_>>(),
            });
        }
    }
    crate::jobs::progress("write", 0, 1, "glb");
    let mut root = world.map(|w| {
        let t = w.translation_for_origin();
        let q = w.quaternion();
        gltf::Root { name: "Character".into(), translation: [t[0], t[2], -t[1]], rotation: [q[0], q[2], -q[1], q[3]], scale: w.scale }
    });
    if lods.iter().chain(&body_lods).any(|l| l.material.is_none()) {
        let neutral = materials.len();
        materials.push(gltf::Material {
            name: "neutral".into(),
            base_color: NEUTRAL_COLOUR,
            base_texture: None,
            normal_texture: None,
            orm_texture: None,
            metallic: 0.0,
            roughness: NEUTRAL_ROUGHNESS,
            transmission: None,
            ior: None,
            blend: false,
            alpha_cutoff: None,
            double_sided: false,
            extension: None,
            ..Default::default()
        });
        for l in lods.iter_mut().chain(body_lods.iter_mut()).filter(|l| l.material.is_none()) {
            l.material = Some(neutral);
        }
    }
    let mut vrm_bones: Vec<(String, String)> = Vec::new();
    let mut vrm_report = Value::Null;
    if vrm_meta.is_some() {
        let br = body_rig.as_ref().ok_or("--format vrm needs --body-rig")?;
        let map = br.meta["source"]["preset"].as_str().and_then(gf_core::humanoid::godot).ok_or("--format vrm needs a humanoid map: a rig preset other than openpose")?;
        let rig = body_gltf_rig.as_mut().ok_or("--format vrm needs --body-rig")?;
        let index = |profile: &str| map.iter().find(|r| r.0 == profile).and_then(|r| rig.names.iter().position(|n| *n == r.1));
        let q = root.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |r| r.rotation);
        let unturn = |v: [f64; 3]| {
            let (u, w) = ([-q[0], -q[1], -q[2]], q[3]);
            let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let cc = [u[1] * c[2] - u[2] * c[1], u[2] * c[0] - u[0] * c[2], u[0] * c[1] - u[1] * c[0]];
            [0, 1, 2].map(|k| v[k] + 2.0 * (w * c[k] + cc[k]))
        };
        let mut turns = Vec::new();
        for (side, sign) in [("Left", 1.0), ("Right", -1.0)] {
            let chain = [format!("{side}UpperArm"), format!("{side}LowerArm"), format!("{side}Hand"), format!("{side}MiddleProximal")];
            for pair in chain.windows(2) {
                if let (Some(joint), Some(toward)) = (index(&pair[0]), index(&pair[1])) {
                    turns.push(super::vrm::Turn { joint, toward, target: unturn([sign, 0.0, 0.0]) });
                }
            }
        }
        lods.truncate(1);
        body_lods.retain(|l| l.name.ends_with("_LOD0") || !l.name.contains("_LOD"));
        let mut meshes: Vec<&mut Lod> = lods.iter_mut().chain(body_lods.iter_mut()).collect();
        let mut ends: Vec<(usize, [f64; 3])> = Vec::new();
        if let Some(ext) = &physics_ext {
            for c in ext["colliders"].as_array().into_iter().flatten() {
                let j = c["joint"].as_u64().unwrap_or(0) as usize;
                for key in ["head", "tail"] {
                    ends.push((j, c[key].as_array().map(|a| [0, 1, 2].map(|k| a[k].as_f64().unwrap_or(0.0))).unwrap_or([0.0; 3])));
                }
            }
        }
        vrm_report = super::vrm::tpose(rig, &turns, &mut meshes, &mut ends);
        vrm_bones = map.iter().filter_map(|(p, b)| super::vrm::vrm_bone(p).map(|v| (v, b.clone()))).collect();
        let s = root.as_ref().map_or(1.0, |r| r.scale);
        if let Some(ext) = physics_ext.as_mut() {
            for (k, c) in ext["colliders"].as_array_mut().into_iter().flatten().enumerate() {
                c["head"] = json!(ends[2 * k].1.map(|x| (x * s) as f32));
                c["tail"] = json!(ends[2 * k + 1].1.map(|x| (x * s) as f32));
                c["radius"] = json!((c["radius"].as_f64().unwrap_or(0.0) * s) as f32);
            }
            let hit = ext["spring_defaults"]["hit_radius_m"].as_f64().unwrap_or(0.02);
            ext["spring_defaults"]["hit_radius_m"] = json!(hit * s);
        }
        if s != 1.0 {
            for m in meshes.iter_mut() {
                m.scale(s as f32);
            }
            rig.scale(s as f32);
            for p in eye_parts.iter_mut() {
                p.scale(s as f32);
            }
            if let Some(r) = root.as_mut() {
                r.scale = 1.0;
            }
            vrm_report["scale_folded"] = json!({"root_scale_was": s, "meaning": "the Character root's scale is folded into the meshes, morphs, joints, eyes, animation translations and physics lengths, so the .vrm has scale 1 everywhere: VRM readers differ on whether collider and joint radii follow node scale (three-vrm 3.3.3 does not, Godot's does)"});
        }
    }
    let hair_shading = if vrm_meta.is_some() { json!({"mode": "off", "why": "a .vrm carries no GazeForge shading data"}) } else { super::hair_shading::apply(opts, &mut lods, &mut body_lods, &mut materials)? };
    let (bytes, report) = gltf::glb_with_root(&lods, &body_lods, &glb_names, mode, extras.clone(), &tool, rig_data.as_ref().map(|(r, _)| r).or(body_gltf_rig.as_ref()), &eye_parts, &materials, root.as_ref())?;
    let bytes = match physics_ext.take() {
        Some(ext) => gltf::with_extension(&bytes, "GAZEFORGE_physics", ext)?,
        None => bytes,
    };
    let (bytes, spring_fit) = super::bake::fit_colliders(&bytes)?;
    if !spring_fit.is_null() {
        body_meta["physics"]["spring_colliders"] = spring_fit;
    }
    let strand_report = match &strand_settings {
        Some(st) => {
            if strand_groups.iter().all(|g| g.1.is_empty()) {
                return Err(format!("--strands found no hair to trace: {}", json!(strand_rows)));
            }
            let text = super::strands::usda(&strand_groups, root.as_ref(), &tool, if groom.is_some() { "strand hair grown from a groom" } else { "strand hair traced from hair cards" });
            std::fs::write(&st.out, &text).map_err(|e| format!("{}: {e}", st.out))?;
            if groom.is_some() {
                json!({"out": st.out, "bytes": text.len(), "frame": "the glb's: the same Character root transform over glTF axes (y up)", "items": strand_rows,
                       "grown": "a groom (gazeforge.groom/1) grown on the character's scalp; each item row gives its method"})
            } else {
                json!({"out": st.out, "bytes": text.len(), "frame": "the glb's: the same Character root transform over glTF axes (y up)", "items": strand_rows,
                       "traced": "the worn items with strands on, or every alpha-card item when none is", "method": "per hair card piece, lines of the colour texture traced along the piece (along V, or along U where that axis gives longer opaque runs) through the card UVs, kept where the texture is opaque; every opaque run of 1 cm or more a strand, resampled by arc length; the root is the end nearer, over the card mesh, the vertices resting on the body or head (the measure the spring chains use); strands shared out by opaque card area in 3D, seeded"})
            }
        }
        None if groom_not_grown => json!({"groom": "the character has a groom (body.groom) and none was grown: strands go to a .usda, give --strands OUT.usda"}),
        None => Value::Null,
    };
    let (bytes, bake_report) = match &bake_settings {
        Some(b) => super::bake::bake(&bytes, b)?,
        None => (bytes, Value::Null),
    };
    let humanoid = body_rig.as_ref().filter(|_| rig_data.is_none()).and_then(|br| br.meta["source"]["preset"].as_str()).and_then(|preset| {
        let table = |rows: Vec<(String, String)>| rows.into_iter().map(|(p, b)| (p, Value::String(b))).collect::<serde_json::Map<String, Value>>();
        let godot = gf_core::humanoid::godot(preset)?.into_iter().map(|(p, b)| (p.to_string(), b)).collect();
        Some(json!({"version": 1, "preset": preset, "godot": table(godot), "unity": table(gf_core::humanoid::unity(preset)?)}))
    });
    let bytes = match &humanoid {
        Some(ext) => gltf::with_extension(&bytes, "GAZEFORGE_humanoid", ext.clone())?,
        None => bytes,
    };
    let mut lod_ext = Value::Null;
    let bytes = if vrm_meta.is_some() {
        bytes
    } else {
        let ladder: Vec<f64> = lod_meta.iter().skip(1).filter_map(|l| l["screen_size"].as_f64()).collect();
        let screen_radius = lod_selection["bounding_radius_m"].as_f64().map(|r| r * root.as_ref().map_or(1.0, |r| r.scale));
        let (doc, _) = gltf::chunks(&bytes)?;
        match gltf::lod_extension(&doc, &ladder, screen_radius)? {
            Some(ext) => {
                lod_ext = ext.clone();
                gltf::with_extension(&bytes, gltf::LOD_EXTENSION, ext)?
            }
            None => bytes,
        }
    };
    let bytes = match &vrm_meta {
        Some(meta) => {
            let mut made = Value::Null;
            let out_bytes = gltf::with_document(&bytes, |doc| {
                let (ext, mut report) = super::vrm::extension(doc, &vrm_bones, meta.clone(), "Head_LOD0", &glb_names)?;
                doc["extensions"]["VRMC_vrm"] = ext;
                let mut used = doc["extensionsUsed"].as_array().cloned().unwrap_or_default();
                used.push(json!("VRMC_vrm"));
                if let Some((springs, spring_report)) = super::vrm::spring_bone(doc)? {
                    doc["extensions"]["VRMC_springBone"] = springs;
                    used.push(json!("VRMC_springBone"));
                    report["spring_bone"] = spring_report;
                }
                if let Some(e) = doc["extensions"].as_object_mut() {
                    e.remove("GAZEFORGE_physics");
                }
                used.retain(|u| u != "GAZEFORGE_physics");
                doc["extensionsUsed"] = json!(used);
                made = report;
                Ok(())
            })?;
            vrm_report["extension"] = made;
            out_bytes
        }
        None => bytes,
    };
    std::fs::write(out, &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    let digest = hash::sha256_hex(&bytes);
    let file_name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let stem = file_name.strip_suffix(".glb").or_else(|| file_name.strip_suffix(".vrm")).unwrap_or(&file_name).to_string();
    let sidecar_path = out.with_file_name(format!("{stem}.gazeforge.json"));
    let mut sidecar = json!({
        "format": "gazeforge.sidecar/1",
        "glb": file_name,
        "glb_sha256": digest,
        "spec": extras["spec"], "pack": extras["pack"], "game_base": extras["game_base"], "placement": extras["placement"], "tool": extras["tool"],
        "frame": {"glb": "metres, +Y up, the face looks along +Z", "from_world": "(x, y, z) -> (x, z, -y)"},
        "uv_layer": "head",
        "lods": lod_meta,
        "morphs": morph_meta,
        "morph_definition": "F(c + e) - F(c): the placed game positions of the character with the target at weight 1, minus without",
    });
    if !lod_ext.is_null() {
        sidecar["lod_ranges"] = json!({"extension": gltf::LOD_EXTENSION, "screen_sizes": lod_ext["screen_sizes"], "bounds": lod_ext["bounds"], "reference": lod_ext["reference"],
                                       "meaning": "level k is drawn from switch_m[k-1] to switch_m[k] (level 0 from 0, the last level without an end), the camera's distance measured from bounds.centre; switch distance = radius / (screen_size * tan(fov_y / 2))"});
    }
    if extended {
        for (m, slip) in sidecar["morphs"].as_array_mut().into_iter().flatten().zip(&slips) {
            m["uv_slip_lod0"] = slip.clone();
        }
        sidecar["uv_policy"] = json!("neutral: every LOD carries the neutral character's UVs and glTF morphs carry no UVs, so under a morph the texture rides with the vertices; uv_slip_lod0 is how far F's own re-derived UVs for that morph at weight 1 sit from the neutral ones");
        sidecar["morph_floor_mm"] = json!(floor_m.map(|f| f * 1000.0));
        sidecar["morph_normal_floor"] = json!(floor_m.map(|_| NORMAL_FLOOR));
        sidecar["facing"] = json!({"mode": facing, "lods": facing_report});
        sidecar["lod_selection"] = lod_selection.clone();
        sidecar["rig"] = rig_meta.clone();
    }
    if let Some(run) = &lid_run {
        let morphs: Vec<Value> = names.iter().zip(&morph_lids).map(|(n, r)| json!({"morph": n, "placement": r})).collect();
        let collided: Vec<&String> = names.iter().zip(&morph_lids).filter(|(_, r)| r["collided"] == json!(true)).map(|(n, _)| n).collect();
        sidecar["lids"] = json!({
            "mode": "auto", "step_mm": run.step * 1000.0, "max_mm": run.max * 1000.0, "front_deg": run.front, "tolerance_mm": run.tolerance * 1000.0,
            "smooth": run.smooth,
            "method": "after F, the finest LOD is checked against the eyes; a state that fails is collided at dense level (collide-lids) with clearance 0, step, 2 x step, ... up to max_mm, F re-run each time, and the first clearance that passes is kept; a state that passes is left untouched; morph states start from the neutral's dense shape as exported; with a seated eye rig every state is cleared first (eye_lids), the check skips the rig's socket and inner lids and tests the rest whatever way it faces, and the search starts one step above the lid clearance",
            "neutral": neutral_lids, "morph_states_collided": collided, "morphs": morphs, "touch_up": lid_touch,
            "final": lid_gate.as_ref().map(|g| g.0.clone()),
            "seconds": {"place_and_collide": lid_seconds, "collide_tries": lid_tries, "touch_up": touch_seconds, "final_check": final_seconds}});
    }
    if let Some(stats) = &neutral_clear {
        let eb = spec.eyeballs.as_ref().map(|e| e.canonical());
        sidecar["eye_lids"] = json!({"clearance_mm": eb.as_ref().map(|e| e.lid_clearance_mm), "seat": eb.as_ref().map(|e| e.seat), "neutral": stats,
                                     "morph_states_pushed": morph_clear, "seconds": lid_clear_seconds, "pairs": pair_report,
                                     "rule": "the eye rig's interior (socket and inner lids) is skipped; every other dense vertex within 0.5..1.3 eye radii of an eye centre and 90 degrees of its gaze (the whole front half) is pushed along the eye's radius to the eye surface plus lid_clearance_mm, whatever way it faces, the push spread over its neighbours; the neutral before F, and each morph state (the neutral's cleared shape plus the target) before F, so a morph's delta includes the clearing"});
    }
    if let Some(stem) = lod0_out {
        let obj_path = stem.with_extension("obj");
        let npy_path = stem.with_extension("dense.npy");
        obj::write_triangles(&obj_path, &neutral.game, &levels[0].triangles, &levels[0].uvs)?;
        dense::write_points(&npy_path, &neutral_dense)?;
        sidecar["lod0_out"] = json!({"obj": obj_path.display().to_string(), "dense": npy_path.display().to_string()});
    }
    if !vrm_report.is_null() {
        vrm_report["method"] = json!("VRM 1.0: the finest level of every mesh only; the arms re-posed by linear skinning with the exported weights so the upper arm, forearm and hand each point along +-X in the world (the rest of the body as exported), the joints moved with them and kept translation-only so the rest stays the bind; VRMC_vrm carries the meta, the humanoid bones from the rig's humanoid map and expression presets built from the face morphs it finds");
        sidecar["vrm"] = vrm_report.clone();
    }
    if !body_meta.is_null() {
        sidecar["body"] = body_meta.clone();
        if let Some(h) = &humanoid {
            sidecar["body"]["humanoid"] = json!({"extension": "GAZEFORGE_humanoid", "preset": h["preset"], "godot_bones": h["godot"].as_object().map_or(0, |m| m.len()),
                                                "unity_bones": h["unity"].as_object().map_or(0, |m| m.len())});
        }
        if !shaped_report.is_null() {
            sidecar["body"]["shaped"] = shaped_report.clone();
            sidecar["body"]["root"] = json!(root.as_ref().map(|r| json!({"node": r.name, "translation_gltf": r.translation, "rotation_gltf": r.rotation, "scale": r.scale})));
        }
    }
    if let Some(skin) = &skin_report {
        sidecar["skin"] = skin.clone();
    }
    if !bake_report.is_null() {
        sidecar["bake"] = bake_report.clone();
    }
    sidecar["hair_shading"] = hair_shading.clone();
    if !strand_report.is_null() {
        sidecar["strands"] = strand_report.clone();
    }
    let text = serde_json::to_string_pretty(&sidecar).map_err(|e| e.to_string())?;
    std::fs::write(&sidecar_path, text).map_err(|e| format!("{}: {e}", sidecar_path.display()))?;
    let mut result = json!({"ok": true, "command": "export-glb", "out": out.display().to_string(), "sidecar": sidecar_path.display().to_string(),
              "glb_sha256": digest, "bytes": bytes.len(), "placement_version": placement.version().to_string(),
              "spec_revision": extras["spec"], "evaluation": evaluation, "lods": report, "lod_uvs": lod_uv_report,
              "morphs": sidecar["morphs"], "seconds": started.elapsed().as_secs_f64()});
    if extended {
        result["facing"] = sidecar["facing"].clone();
        result["lod_selection"] = lod_selection;
        result["rig"] = rig_meta;
    }
    if lid_run.is_some() {
        result["lids"] = sidecar["lids"].clone();
    }
    if neutral_clear.is_some() {
        result["eye_lids"] = sidecar["eye_lids"].clone();
    }
    if !bake_report.is_null() {
        result["bake"] = bake_report;
    }
    result["hair_shading"] = json!({"mode": hair_shading["mode"], "levels": hair_shading["levels"].as_array().map_or(0, Vec::len),
                                    "seconds": hair_shading["seconds"], "materials": hair_shading["materials"]});
    if !strand_report.is_null() {
        result["strands"] = strand_report;
    }
    if !body_meta.is_null() {
        result["body"] = body_meta;
    }
    if lod0_out.is_some() {
        result["lod0_out"] = sidecar["lod0_out"].clone();
    }
    if let Some(eyes) = eyes_report {
        result["eyes"] = json!(eyes);
    }
    if let Some(skin) = skin_report {
        result["skin"] = skin;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lod_lid_check_never_reports_a_vertex_the_eye_calls_interior() {
        let mesh = gf_geom::eyeball::EyeballShape::default().mesh().unwrap().placed([0.0; 3], [0.0, -1.0, 0.0]).unwrap();
        let eye = lids::eye_from_mesh([0.0; 3], 0.012, [0.0, -1.0, 0.0], &mesh).unwrap();
        let game = vec![[-0.002, -0.011, -0.002], [0.002, -0.011, -0.002], [0.0, -0.011, 0.003], [0.004, -0.0105, 0.003]];
        let triangles: Vec<[u32; 3]> = vec![[0, 2, 1], [1, 2, 3]];
        let coarse: (Vec<u32>, Vec<[u32; 3]>) = (vec![1, 2, 3], vec![[0, 1, 2]]);
        let kept = vec![40, 41, 42, 43];
        let mut interior = vec![false; 50];
        interior[42] = true;
        interior[43] = true;
        let run = LidRun { eyes: vec![eye.with_interior(Some(std::sync::Arc::new(interior)))], step: 5e-5, max: 1e-3, front: 75.0, tolerance: 0.0, smooth: 0, kept, cleared: 0.0 };
        let all: Vec<u32> = (0..4).collect();
        let lods: Vec<(&[u32], &[[u32; 3]])> = vec![(&all, &triangles), (&coarse.0, &coarse.1)];
        let c = lid_check_lods(&run, &game, &lods);
        let mut reported = c.inside_vertices.clone();
        reported.sort_unstable();
        reported.dedup();
        assert_eq!(reported, vec![0, 1], "game 2 and 3 sit inside the eye but map to interior dense vertices, on every level");
        assert!(reported.iter().all(|&g| run.eyes[0].rule(Some(run.kept[g] as usize)) != lids::Rule::Skip));
    }

    #[test]
    fn coarse_power_keeps_more_only_on_the_gentle_levels() {
        let (n, b0) = (3718, 25075);
        assert_eq!(level_target(n, 6498, b0, 2, 1.0), (n as f64 * 6498.0 / b0 as f64).round() as usize);
        let gentle = level_target(n, 3309, b0, 3, 0.5);
        assert_eq!(gentle, (n as f64 * (3309.0 / b0 as f64).sqrt()).round() as usize);
        assert!(gentle > level_target(n, 3309, b0, 3, 1.0));
        assert_eq!(level_target(n, 1735, b0, GENTLE_LEVELS + 1, 0.5), level_target(n, 1735, b0, GENTLE_LEVELS + 1, 1.0), "past LOD3 the body ratio again");
    }

    #[test]
    fn worn_items_sharing_a_name_get_their_own_node_names_and_lod_parts() {
        let names = ["cape", "sword", "sword", "sword_2", "Body", "my sword", "my_sword"];
        let got = worn_node_names(&names);
        let want = [("cape", "cape"), ("sword", "sword"), ("sword_3", "sword_3"), ("sword_2", "sword_2"), ("Body_2", "Body_2"), ("my sword", "my_sword"), ("my_sword_2", "my_sword_2")];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b.to_string())), "the first of a name keeps it; a later one takes the first free suffix that no other item is named");
        let unique: std::collections::HashSet<&String> = got.iter().map(|g| &g.1).collect();
        assert_eq!(unique.len(), names.len());
        assert_eq!(worn_node_names(&["cape", "long01"]), [("cape", "cape"), ("long01", "long01")].map(|(a, b)| (a.to_string(), b.to_string())), "distinct names keep their nodes");
        let acc = json!({"min": [0.0, 0.0, 0.0], "max": [0.1, 1.0, 0.1], "count": 8, "type": "VEC3", "componentType": 5126});
        let swords = worn_node_names(&["sword", "sword"]);
        let mut nodes = vec![json!({"name": "Body_LOD0", "mesh": 0}), json!({"name": "Body_LOD1", "mesh": 0})];
        for k in 0..2 {
            for (_, stem) in &swords {
                nodes.push(json!({"name": format!("{stem}_LOD{k}"), "mesh": 0}));
            }
        }
        nodes.push(json!({"name": "Character", "children": (0..nodes.len()).collect::<Vec<_>>()}));
        let doc = json!({"scene": 0, "scenes": [{"nodes": [nodes.len() - 1]}], "nodes": nodes, "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}], "accessors": [acc]});
        let ext = gltf::lod_extension(&doc, &[0.25], None).unwrap().unwrap();
        assert_eq!(ext["parts"], json!([{"name": "Body", "nodes": [0, 1]}, {"name": "sword", "nodes": [2, 4]}, {"name": "sword_2", "nodes": [3, 5]}]));
    }
}
