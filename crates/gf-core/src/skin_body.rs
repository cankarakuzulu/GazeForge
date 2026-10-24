use crate::body::Helpers;
use crate::skin_follow as sf;
use crate::skin_map::{NONE, TexelMap};
use crate::skin_texture::{self as st, SkinLook, SkinTextures, cells, fbm3, hash3, mix3, mul3, normalize, resolved, smoothstep, tone, unit};
use gf_geom::Uv;

type Point = [f64; 3];

pub const NAMES: [&str; 7] = ["palms", "soles", "knuckles", "elbows", "knees", "genitals", "neck"];
const PALMS: usize = 0;
const SOLES: usize = 1;
const KNUCKLES: usize = 2;
const ELBOWS: usize = 3;
const KNEES: usize = 4;
const GENITALS: usize = 5;
const NECK: usize = 6;
pub const NECK_MM: f64 = 80.0;
pub const ROUGHNESS: f32 = 0.52;

pub type Weights = [f32; NAMES.len()];

pub struct BodyRegions {
    pub weights: Vec<Weights>,
    pub sides: Vec<Side>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Side {
    pub side: &'static str,
    pub hand: bool,
    pub palm_normal: Option<[f64; 3]>,
    pub elbow_out: Option<[f64; 3]>,
    pub knee_out: Option<[f64; 3]>,
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: Point, s: f64) -> Point {
    a.map(|x| x * s)
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Point, b: Point) -> Point {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn length(a: Point) -> f64 {
    dot(a, a).sqrt()
}

fn direction(a: Point) -> Point {
    scale(a, 1.0 / length(a).max(1e-12))
}

fn step(e0: f64, e1: f64, x: f64) -> f64 {
    smoothstep(e0 as f32, e1 as f32, x as f32) as f64
}

fn bend(from: Point, joint: Point, to: Point, fallback: Point) -> Point {
    let d = sub(to, from);
    let t = dot(sub(joint, from), d) / dot(d, d).max(1e-12);
    let off = sub(joint, add(from, scale(d, t)));
    if length(off) < 0.004 { fallback } else { direction(off) }
}

fn blob(p: Point, c: Point, r: f64) -> f64 {
    (-(dot(sub(p, c), sub(p, c)) / (r * r))).exp()
}

pub fn regions(positions: &[Point], normals: &[Point], triangles: &[[u32; 3]], helpers: &Helpers, genital_from: usize, ring: &[Point]) -> BodyRegions {
    let joint = |side: &str, name: &str| helpers.mean(&format!("joint-{side}-{name}"));
    let floor = positions.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let mut weights = vec![[0.0f32; NAMES.len()]; positions.len()];
    let mut sides = Vec::new();
    for side in ["l", "r"] {
        let mut row = Side { side: if side == "l" { "left" } else { "right" }, hand: false, palm_normal: None, elbow_out: None, knee_out: None };
        let (wrist, elbow, shoulder) = (joint(side, "hand"), joint(side, "elbow"), joint(side, "shoulder"));
        let knuckles: Vec<(Point, f64, f64)> = (2..=5)
            .flat_map(|f| [(1, 0.009, 1.0), (2, 0.0065, 0.8), (3, 0.005, 0.5)].map(|(j, r, s)| (format!("finger-{f}-{j}"), r, s)))
            .chain([("finger-1-2".to_string(), 0.008, 0.9), ("finger-1-3".to_string(), 0.006, 0.7)])
            .filter_map(|(n, r, s)| joint(side, &n).map(|p| (p, r, s)))
            .collect();
        let palm = match (wrist, joint(side, "finger-2-1"), joint(side, "finger-5-1"), joint(side, "finger-1-2"), joint(side, "finger-3-2"), joint(side, "finger-3-3"), joint(side, "finger-3-4")) {
            (Some(w), Some(a), Some(b), Some(thumb), Some(p2), Some(p3), Some(p4)) => {
                let n = direction(cross(sub(a, w), sub(b, w)));
                let mid = scale(add(a, b), 0.5);
                let (d3, d2) = (sub(p4, p3), sub(p3, p2));
                let curl = sub(d3, scale(d2, dot(d3, d2) / dot(d2, d2).max(1e-12)));
                let cue = dot(sub(thumb, mid), n) + 4.0 * dot(curl, n);
                Some(if cue >= 0.0 { n } else { scale(n, -1.0) })
            }
            _ => None,
        };
        row.palm_normal = palm;
        let elbow_out = match (shoulder, elbow, wrist) {
            (Some(s), Some(e), Some(w)) => Some(bend(s, e, w, [0.0, 1.0, 0.0])),
            _ => None,
        };
        row.elbow_out = elbow_out;
        let (hip, knee, ankle) = (joint(side, "upper-leg"), joint(side, "knee"), joint(side, "ankle"));
        let knee_out = match (hip, knee, ankle) {
            (Some(h), Some(k), Some(a)) => Some(bend(h, k, a, [0.0, -1.0, 0.0])),
            _ => None,
        };
        row.knee_out = knee_out;
        let forearm = match (elbow, wrist) {
            (Some(e), Some(w)) => Some((w, direction(sub(w, e)))),
            _ => None,
        };
        row.hand = forearm.is_some() && palm.is_some();
        let on_side = |p: Point| if side == "l" { p[0] > 0.0 } else { p[0] < 0.0 };
        for (v, (&p, &n)) in positions.iter().zip(normals).enumerate().take(genital_from) {
            if !on_side(p) {
                continue;
            }
            let w = &mut weights[v];
            if let (Some((wr, dir)), Some(palm)) = (forearm, palm) {
                let hand = step(-0.005, 0.015, dot(sub(p, wr), dir)) * (1.0 - step(0.22, 0.26, length(sub(p, wr))));
                if hand > 0.0 {
                    w[PALMS] = w[PALMS].max((hand * step(0.15, 0.55, dot(n, palm))) as f32);
                    let back = step(0.0, 0.4, -dot(n, palm));
                    let k = knuckles.iter().map(|&(c, r, s)| s * blob(p, c, r * 1.6)).fold(0.0, f64::max);
                    w[KNUCKLES] = w[KNUCKLES].max((hand * back * k) as f32);
                }
            }
            if let (Some(e), Some(out)) = (elbow, elbow_out) {
                w[ELBOWS] = w[ELBOWS].max((blob(p, e, 0.05) * step(0.1, 0.6, dot(n, out))) as f32);
            }
            if let (Some(k), Some(out)) = (knee, knee_out) {
                w[KNEES] = w[KNEES].max((blob(p, k, 0.06) * step(0.2, 0.7, dot(n, out))) as f32);
            }
        }
        sides.push(row);
    }
    for (v, (&p, &n)) in positions.iter().zip(normals).enumerate().take(genital_from) {
        weights[v][SOLES] = (step(0.4, 0.8, -n[2]) * (1.0 - step(0.015, 0.035, p[2] - floor))) as f32;
    }
    for w in weights.iter_mut().skip(genital_from) {
        w[GENITALS] = 1.0;
    }
    for (v, &p) in positions.iter().enumerate().take(genital_from) {
        let d = ring.iter().map(|&q| length(sub(p, q))).fold(f64::INFINITY, f64::min);
        weights[v][NECK] = (1.0 - step(0.0, NECK_MM / 1000.0, d)) as f32;
    }
    let nb = crate::skin_regions::neighbours(positions.len(), triangles);
    for _ in 0..3 {
        let prev = weights.clone();
        for (v, list) in nb.iter().enumerate() {
            if list.is_empty() || v >= genital_from {
                continue;
            }
            for r in 0..GENITALS {
                let mean = list.iter().map(|&u| prev[u as usize][r]).sum::<f32>() / list.len() as f32;
                weights[v][r] = 0.5 * prev[v][r] + 0.5 * mean;
            }
        }
    }
    BodyRegions { weights, sides }
}

pub struct BodyBase {
    pub size: usize,
    pub linear: Vec<[f32; 3]>,
    pub normal: Vec<u8>,
    pub orm: Vec<u8>,
}

fn height(mm: [f32; 3], w: &Weights, look: &SkinLook, texel_mm: f32) -> f32 {
    let light = w[PALMS].max(w[SOLES]);
    let joints = (w[KNUCKLES] + w[ELBOWS] + w[KNEES]).min(1.0);
    let (d, _) = cells(mm.map(|x| x / 0.6), look.seed.wrapping_add(41), 0.6);
    let pore = -(1.0 - smoothstep(0.0, 0.4, d)) * look.pores * 0.5 * (1.0 - 0.7 * light) * resolved(0.6, texel_mm);
    let grain = 0.25 * (fbm3(mm.map(|x| x / 0.3), look.seed.wrapping_add(42), 2) - 0.5) * resolved(0.3, texel_mm);
    let line = |scale_mm: f32, seed: u32| 1.0 - smoothstep(0.0, 0.06, (fbm3(mm.map(|x| x / scale_mm), seed, 2) - 0.5).abs());
    let creases = -0.5 * light * line(7.0, look.seed.wrapping_add(43)) * resolved(1.0, texel_mm);
    let wrinkles = -0.4 * joints * line(2.5, look.seed.wrapping_add(44)) * resolved(0.8, texel_mm);
    let bumps = 0.25 * (1.0 - w[NECK]) * (fbm3(mm.map(|x| x / 2.5), look.seed.wrapping_add(45), 2) - 0.5) * resolved(2.5, texel_mm);
    pore + grain + creases + wrinkles + bumps
}

fn coarse_sizes(size: usize, pos32: &[[f32; 3]], triangles: &[[u32; 3]], uvs: &[[Uv; 3]]) -> Vec<f32> {
    let s = size as f32;
    triangles
        .iter()
        .zip(uvs)
        .map(|(t, w)| {
            (0..3)
                .map(|k| {
                    let (a, b) = (pos32[t[k] as usize], pos32[t[(k + 1) % 3] as usize]);
                    let d3 = (0..3).map(|j| (a[j] - b[j]).powi(2)).sum::<f32>().sqrt();
                    let d2 = (((w[k][0] - w[(k + 1) % 3][0]) * s).powi(2) + ((w[k][1] - w[(k + 1) % 3][1]) * s).powi(2)).sqrt();
                    if d2 > 1e-6 { d3 / d2 } else { 0.0 }
                })
                .fold(0.0f32, f32::max)
        })
        .collect()
}

fn body_moles(look: &SkinLook, positions: &[Point], regions: &BodyRegions, genital_from: usize) -> Vec<([f32; 3], f32)> {
    let mut candidates: Vec<(u64, usize)> = (0..genital_from.min(positions.len()))
        .filter(|&v| {
            let w = &regions.weights[v];
            w[PALMS] < 0.1 && w[SOLES] < 0.1 && w[KNUCKLES] < 0.3 && w[NECK] < 0.3
        })
        .map(|v| (hash3(v as i64, 17, 29, look.seed), v))
        .collect();
    candidates.sort_unstable();
    candidates.iter().take(look.moles as usize * 3).map(|&(h, v)| (positions[v].map(|x| (x * 1000.0) as f32), 0.7 + 1.1 * unit(h, 40))).collect()
}

#[allow(clippy::too_many_arguments)]
pub fn generate(map: &TexelMap, positions: &[Point], normals: &[Point], triangles: &[[u32; 3]], uvs: &[[Uv; 3]], regions: &BodyRegions, look: &SkinLook, genital_from: usize) -> BodyBase {
    let n = map.size * map.size;
    let pos32: Vec<[f32; 3]> = positions.iter().map(|p| p.map(|x| (x * 1000.0) as f32)).collect();
    let nrm32: Vec<[f32; 3]> = normals.iter().map(|p| p.map(|x| x as f32)).collect();
    let frames = st::tangent_frames(positions, triangles, uvs);
    let texel_mm = st::texel_sizes(map.size, &pos32, triangles, uvs);
    let coarse_mm = coarse_sizes(map.size, &pos32, triangles, uvs);
    let mole_list = body_moles(look, positions, regions, genital_from);
    let shoulder_mm = pos32.iter().take(genital_from).map(|p| p[2]).fold(f32::NEG_INFINITY, f32::max) - 230.0;
    let grey = st::to_linear(128.0 / 255.0);
    let mut linear = vec![[grey; 3]; n];
    let mut normal = vec![0u8; n * 3];
    let mut orm = vec![0u8; n * 3];
    for k in 0..n {
        let s = map.source[k];
        if s == NONE {
            normal[k * 3..k * 3 + 3].copy_from_slice(&[128, 128, 255]);
            orm[k * 3..k * 3 + 3].copy_from_slice(&[255, 140, 0]);
            continue;
        }
        let s = s as usize;
        let t = map.triangle[s] as usize;
        let tri = triangles[t];
        let [b0, b1] = map.bary[s];
        let b = [b0, b1, 1.0 - b0 - b1];
        let lerp3 = |v: &[[f32; 3]]| -> [f32; 3] { [0, 1, 2].map(|j| b[0] * v[tri[0] as usize][j] + b[1] * v[tri[1] as usize][j] + b[2] * v[tri[2] as usize][j]) };
        let mm = lerp3(&pos32);
        let nn = normalize(lerp3(&nrm32));
        let mut w: Weights = [0.0; NAMES.len()];
        for (r, slot) in w.iter_mut().enumerate() {
            *slot = (0..3).map(|c| b[c] * regions.weights[tri[c] as usize][r]).sum::<f32>().clamp(0.0, 1.0);
        }
        let light = w[PALMS].max(w[SOLES]);
        let upper = smoothstep(shoulder_mm - 320.0, shoulder_mm - 60.0, mm[2]);
        let exposure = (0.25 + 0.75 * upper).min(1.0) * (1.0 - light) * (1.0 - w[GENITALS]) * (1.0 - 0.85 * w[NECK]);
        let mottle = fbm3(mm.map(|x| x / 38.0), look.seed.wrapping_add(1), 3) - 0.5;
        let flush = fbm3(mm.map(|x| x / 16.0), look.seed.wrapping_add(2), 3) - 0.5;
        let spots = smoothstep(0.7, 0.78, fbm3(mm.map(|x| x / 4.0), look.seed.wrapping_add(3), 3)) * look.age * look.age * exposure * resolved(4.0, coarse_mm[t]);
        let mut m = look.melanin + 0.06 * mottle * (0.5 + look.age) + 0.08 * spots;
        m = m * (1.0 - 0.55 * light) - 0.02 * light;
        m += (0.10 * w[KNUCKLES] + 0.06 * (w[ELBOWS] + w[KNEES])) * (0.4 + m.max(0.0)) + 0.12 * w[GENITALS] * (0.5 + m.max(0.0));
        let h = look.haemoglobin + 0.2 * flush + 0.15 * w[PALMS] + 0.25 * (w[ELBOWS] + w[KNEES]) + 0.15 * w[KNUCKLES] + 0.2 * w[GENITALS];
        let u = look.undertone + 0.25 * w[SOLES];
        let mut c = tone(m, h, u);
        let freckle_mm = look.freckle_size_mm.max(2.0);
        let (fd, fv) = cells(mm.map(|x| x / freckle_mm), look.seed.wrapping_add(4), look.freckles.clamp(0.0, 1.0) * exposure);
        let freckle = (1.0 - smoothstep(0.15, 0.45, fd)) * (0.5 + 0.5 * fv) * resolved(freckle_mm, coarse_mm[t]);
        c = mix3(c, mul3(tone(m + 0.25, h, look.undertone + 0.3), [0.9, 0.85, 0.8]), freckle * 0.75);
        for &(q, r) in &mole_list {
            let d = ((mm[0] - q[0]).powi(2) + (mm[1] - q[1]).powi(2) + (mm[2] - q[2]).powi(2)).sqrt();
            if d < r * 1.5 {
                c = mix3(c, mul3(tone(m + 0.55, h, look.undertone + 0.4), [0.7, 0.62, 0.58]), 1.0 - smoothstep(r * 0.7, r * 1.2, d));
            }
        }
        linear[k] = c;
        normal[k * 3..k * 3 + 3].copy_from_slice(&st::tangent_normal(&frames[t * 3..t * 3 + 3], b, nn, mm, |p| height(p, &w, look, texel_mm[t])));
        let joints = (w[KNUCKLES] + w[ELBOWS] + w[KNEES]).min(1.0);
        let rough = (ROUGHNESS + 0.06 * look.age + 0.08 * joints - 0.05 * w[PALMS]).clamp(0.05, 1.0);
        orm[k * 3..k * 3 + 3].copy_from_slice(&[255, (rough * 255.0 + 0.5) as u8, 0]);
    }
    BodyBase { size: map.size, linear, normal, orm }
}

pub fn plain_texels(map: &TexelMap, triangles: &[[u32; 3]], regions: &BodyRegions, genital_from: usize) -> Vec<u32> {
    (0..map.size * map.size)
        .filter(|&k| {
            let t = map.triangle[k];
            if t == NONE {
                return false;
            }
            let tri = triangles[t as usize];
            if tri.iter().any(|&v| v as usize >= genital_from) {
                return false;
            }
            let [b0, b1] = map.bary[k];
            let b = [b0, b1, 1.0 - b0 - b1];
            [PALMS, SOLES, KNUCKLES, ELBOWS, KNEES].iter().all(|&r| (0..3).map(|c| b[c] * regions.weights[tri[c] as usize][r]).sum::<f32>() < 0.1)
        })
        .map(|k| k as u32)
        .collect()
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct BodyFollow {
    pub face: sf::FaceSkin,
    pub ring: sf::Bands,
    pub existing: sf::Bands,
    pub pattern: sf::Patterns,
    pub fine_amount: f32,
    pub mid_amount: f32,
    pub plain_texels: usize,
    pub texel_mm: f32,
    pub plain_tone: [f32; 3],
    pub gain: [f32; 3],
}

#[allow(clippy::too_many_arguments)]
pub fn follow(base: &mut BodyBase, map: &TexelMap, positions: &[Point], triangles: &[[u32; 3]], texel_mm: &[f32], look: &SkinLook, plain: &[u32], face: &sf::FaceSkin, ring: sf::Bands, fade: impl Fn(usize) -> f32) -> BodyFollow {
    let n = map.size * map.size;
    let covered: Vec<bool> = map.triangle.iter().map(|&t| t != NONE).collect();
    let pos32: Vec<[f32; 3]> = positions.iter().map(|p| p.map(|x| (x * 1000.0) as f32)).collect();
    let mut fine = vec![0.0f32; n];
    let mut mid = vec![0.0f32; n];
    for k in (0..n).filter(|&k| covered[k]) {
        let tri = triangles[map.triangle[k] as usize];
        let [b0, b1] = map.bary[k];
        let b = [b0, b1, 1.0 - b0 - b1];
        let mm: [f32; 3] = [0, 1, 2].map(|j| (0..3).map(|c| b[c] * pos32[tri[c] as usize][j]).sum());
        fine[k] = sf::fine_pattern(mm, look.seed, look.age, texel_mm[k]);
        mid[k] = sf::mid_pattern(mm, look.seed);
    }
    let tm = sf::median_mm(texel_mm, plain);
    let lny: Vec<f32> = base.linear.iter().map(|&c| sf::ln_luminance(c)).collect();
    let existing = sf::bands(&lny, &covered, map.size, plain, tm, None);
    let pattern = sf::pattern_bands(&fine, &mid, &covered, map.size, plain, tm);
    let mean = |f: &[f32]| if plain.is_empty() { 0.0 } else { plain.iter().map(|&k| f[k as usize] as f64).sum::<f64>() as f32 / plain.len() as f32 };
    let (fine_mean, mid_mean) = (mean(&fine), mean(&mid));
    let far = (sf::DETAIL_SHARE * face.bands.fine, sf::MID_SHARE * face.bands.mid);
    for k in 0..n {
        let s = map.source[k];
        if s == NONE {
            continue;
        }
        let s = s as usize;
        let w = fade(s).clamp(0.0, 1.0);
        let (fa, ma) = sf::amounts(sf::Bands { fine: ring.fine + (far.0 - ring.fine) * w, mid: ring.mid + (far.1 - ring.mid) * w }, existing, pattern);
        let lift = (fa * (fine[s] - fine_mean) + ma * (mid[s] - mid_mean)).exp();
        base.linear[k] = base.linear[k].map(|c| c * lift);
    }
    let plain_tone = [0, 1, 2].map(|j| sf::median(&mut plain.iter().map(|&k| base.linear[k as usize][j]).collect::<Vec<_>>()).unwrap_or(1.0));
    let gain = [0, 1, 2].map(|j| (face.tone[j] / plain_tone[j].max(1e-5)).clamp(0.2, 5.0));
    BodyFollow {
        face: face.clone(),
        ring,
        existing,
        pattern,
        fine_amount: sf::amounts(sf::Bands { fine: far.0, mid: far.1 }, existing, pattern).0,
        mid_amount: sf::amounts(sf::Bands { fine: far.0, mid: far.1 }, existing, pattern).1,
        plain_texels: plain.len(),
        texel_mm: tm,
        plain_tone,
        gain,
    }
}

pub fn finish(base: &BodyBase, map: &TexelMap, gain: impl Fn(usize) -> [f32; 3], roughness_offset: f32) -> SkinTextures {
    let n = base.size * base.size;
    let mut albedo = vec![0u8; n * 4];
    for k in 0..n {
        let px = &mut albedo[k * 4..k * 4 + 4];
        if map.source[k] == NONE {
            px.copy_from_slice(&[128, 128, 128, 255]);
            continue;
        }
        let g = gain(k);
        for j in 0..3 {
            px[j] = (st::to_srgb(base.linear[k][j] * g[j]) * 255.0 + 0.5) as u8;
        }
        px[3] = 255;
    }
    let mut orm = base.orm.clone();
    for k in 0..n {
        if map.source[k] != NONE {
            orm[k * 3 + 1] = (orm[k * 3 + 1] as f32 + roughness_offset * 255.0).round().clamp(13.0, 255.0) as u8;
        }
    }
    SkinTextures { size: base.size, albedo, normal: base.normal.clone(), orm }
}

pub fn region_map(map: &TexelMap, triangles: &[[u32; 3]], regions: &BodyRegions) -> Vec<u8> {
    const COLOURS: [[u8; 3]; NAMES.len()] = [[250, 220, 120], [120, 200, 250], [230, 60, 60], [200, 90, 220], [60, 200, 120], [250, 140, 40], [150, 150, 210]];
    let mut out = vec![0u8; map.size * map.size * 4];
    for k in 0..map.size * map.size {
        let px = &mut out[k * 4..k * 4 + 4];
        let s = map.source[k];
        if s == NONE {
            px.copy_from_slice(&[20, 20, 20, 255]);
            continue;
        }
        let tri = triangles[map.triangle[s as usize] as usize];
        let [b0, b1] = map.bary[s as usize];
        let b = [b0, b1, 1.0 - b0 - b1];
        let mut c = [96.0f32; 3];
        for (r, colour) in COLOURS.iter().enumerate() {
            let w = (0..3).map(|j| b[j] * regions.weights[tri[j] as usize][r]).sum::<f32>().clamp(0.0, 1.0);
            c = [0, 1, 2].map(|j| c[j] + (colour[j] as f32 - c[j]) * w);
        }
        px.copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tube() -> (Vec<Point>, Vec<Point>, Vec<[u32; 3]>) {
        let (rings, around) = (40, 24);
        let mut p = Vec::new();
        let mut n = Vec::new();
        for i in 0..rings {
            for j in 0..around {
                let a = j as f64 / around as f64 * std::f64::consts::TAU;
                p.push([0.3 + 0.03 * a.cos(), 0.03 * a.sin(), 0.9 - i as f64 * 0.01]);
                n.push([a.cos(), a.sin(), 0.0]);
            }
        }
        let mut t = Vec::new();
        for i in 0..rings - 1 {
            for j in 0..around {
                let (a, b) = ((i * around + j) as u32, (i * around + (j + 1) % around) as u32);
                t.push([a, b, a + around as u32]);
                t.push([b, b + around as u32, a + around as u32]);
            }
        }
        (p, n, t)
    }

    #[test]
    fn a_bent_joint_faces_away_from_its_chord() {
        let out = bend([0.0, 0.0, 1.0], [0.0, 0.05, 0.75], [0.0, 0.0, 0.5], [9.0, 9.0, 9.0]);
        assert!((out[1] - 1.0).abs() < 1e-9, "{out:?}");
        let straight = bend([0.0, 0.0, 1.0], [0.0, 0.0, 0.75], [0.0, 0.0, 0.5], [0.0, 1.0, 0.0]);
        assert_eq!(straight, [0.0, 1.0, 0.0], "a straight limb takes the fallback");
    }

    #[test]
    fn the_elbow_weight_lies_on_the_outer_side_of_the_bend() {
        let (p, n, t) = tube();
        let mut groups = std::collections::BTreeMap::new();
        let joints = [("joint-l-shoulder", [0.3, 0.0, 1.0]), ("joint-l-elbow", [0.3, 0.02, 0.75]), ("joint-l-hand", [0.3, 0.0, 0.5])];
        let mut positions = Vec::new();
        for (k, (name, at)) in joints.iter().enumerate() {
            groups.insert(name.to_string(), vec![k as u32]);
            positions.push(*at);
        }
        let helpers = Helpers { source: vec![0; positions.len()], positions, groups };
        let r = regions(&p, &n, &t, &helpers, p.len(), &[]);
        let at = |y_sign: f64| {
            (0..p.len()).filter(|&v| (p[v][2] - 0.75).abs() < 0.006 && p[v][1] * y_sign > 0.025).map(|v| r.weights[v][ELBOWS]).fold(0.0f32, f32::max)
        };
        assert!(at(1.0) > 0.3, "outer side {}", at(1.0));
        assert!(at(-1.0) < 0.05, "inner side {}", at(-1.0));
        assert_eq!(r.sides[0].elbow_out.map(|d| d[1] > 0.99), Some(true));
        assert!(!r.sides[0].hand, "no fingers: no hand regions");
    }

    #[test]
    fn palms_come_out_lighter_and_knees_darker_than_plain_skin() {
        let (p, n, t) = tube();
        let around = 24usize;
        let uvs: Vec<[Uv; 3]> = t.iter().map(|tri| tri.map(|v| {
            let (i, j) = (v as usize / around, v as usize % around);
            [0.05 + 0.9 * j as f32 / around as f32, 0.05 + 0.9 * i as f32 / 40.0]
        })).collect();
        let mut fixed = uvs.clone();
        for (tri, uv) in t.iter().zip(fixed.iter_mut()) {
            for k in 0..3 {
                if (tri[k] as usize).is_multiple_of(around) && tri.iter().any(|&v| v as usize % around == around - 1) {
                    uv[k][0] = 0.95;
                }
            }
        }
        let band = |v: usize| v / around;
        let weights: Vec<Weights> = (0..p.len()).map(|v| {
            let mut w: Weights = [0.0; NAMES.len()];
            match band(v) {
                0..=12 => w[PALMS] = 1.0,
                27..=39 => w[KNEES] = 1.0,
                _ => {}
            }
            w
        }).collect();
        let r = BodyRegions { weights, sides: Vec::new() };
        let map = crate::skin_map::build(&fixed, 128, 2);
        let look = crate::skin_texture::look("brown-young").unwrap();
        let base = generate(&map, &p, &n, &t, &fixed, &r, &look, p.len());
        let mean = |lo: usize, hi: usize| {
            let (mut s, mut c) = (0.0f64, 0usize);
            for k in 0..map.size * map.size {
                if map.triangle[k] == NONE {
                    continue;
                }
                let tri = t[map.triangle[k] as usize];
                if tri.iter().all(|&v| (lo..=hi).contains(&band(v as usize))) {
                    s += base.linear[k].iter().map(|&x| x as f64).sum::<f64>();
                    c += 1;
                }
            }
            assert!(c > 50, "{c} texels in bands {lo}..{hi}");
            s / c as f64
        };
        let (palm, plain, knee) = (mean(1, 11), mean(15, 24), mean(28, 38));
        assert!(palm > plain * 1.3, "palm {palm} plain {plain}");
        assert!(knee < plain, "knee {knee} plain {plain}");
    }

    fn tube_uvs(t: &[[u32; 3]]) -> Vec<[Uv; 3]> {
        let around = 24usize;
        t.iter()
            .map(|tri| {
                let mut uv = tri.map(|v| [0.05 + 0.9 * (v as usize % around) as f32 / around as f32, 0.05 + 0.9 * (v as usize / around) as f32 / 40.0]);
                for k in 0..3 {
                    if (tri[k] as usize).is_multiple_of(around) && tri.iter().any(|&v| v as usize % around == around - 1) {
                        uv[k][0] = 0.95;
                    }
                }
                uv
            })
            .collect()
    }

    #[test]
    fn following_a_face_gives_the_body_its_tone_and_its_bands_and_fades_from_the_ring() {
        let (p, n, t) = tube();
        let uvs = tube_uvs(&t);
        let r = BodyRegions { weights: vec![[0.0; NAMES.len()]; p.len()], sides: Vec::new() };
        let map = crate::skin_map::build(&uvs, 384, 2);
        let look = crate::skin_texture::look("tan-mature").unwrap();
        let mm = sf::texel_mm(&map, &p, &t, &uvs);
        let plain = plain_texels(&map, &t, &r, p.len());
        assert!(plain.len() > 10_000, "{}", plain.len());
        let face = sf::FaceSkin { tone: [0.5, 0.3, 0.2], bands: sf::Bands { fine: 0.12, mid: 0.1 }, texels: 1000, texel_mm: 0.3, measured_at_mm: 1.0 };
        let tm = sf::median_mm(&mm, &plain);
        let covered: Vec<bool> = map.triangle.iter().map(|&x| x != NONE).collect();
        let measure = |b: &BodyBase| sf::bands(&b.linear.iter().map(|&c| sf::ln_luminance(c)).collect::<Vec<_>>(), &covered, map.size, &plain, tm, None);
        let target = sf::Bands { fine: sf::DETAIL_SHARE * face.bands.fine, mid: sf::MID_SHARE * face.bands.mid };
        let mut far = generate(&map, &p, &n, &t, &uvs, &r, &look, p.len());
        let before = measure(&far);
        let f = follow(&mut far, &map, &p, &t, &mm, &look, &plain, &face, target, |_| 1.0);
        let after = measure(&far);
        assert!(before.fine < 0.5 * target.fine, "the plain body already has {before:?}");
        assert!((after.fine - target.fine).abs() / target.fine < 0.3, "fine {} want {}", after.fine, target.fine);
        assert!((after.mid - target.mid).abs() / target.mid < 0.4, "mid {} want {}", after.mid, target.mid);
        for j in 0..3 {
            let mut v: Vec<f32> = plain.iter().map(|&k| far.linear[k as usize][j] * f.gain[j]).collect();
            let m = sf::median(&mut v).unwrap();
            assert!((m - face.tone[j]).abs() / face.tone[j] < 0.01, "channel {j}: {m} want {}", face.tone[j]);
        }
        let mut near = generate(&map, &p, &n, &t, &uvs, &r, &look, p.len());
        follow(&mut near, &map, &p, &t, &mm, &look, &plain, &face, before, |_| 0.0);
        let kept = measure(&near);
        assert!((kept.fine - before.fine).abs() < 1e-4 && (kept.mid - before.mid).abs() < 1e-4, "at the ring the body keeps the head's level: {kept:?} vs {before:?}");
    }
}
