use std::cmp::Ordering;
use std::collections::BinaryHeap;

use serde::Serialize;

use crate::skin_map::{NONE, TexelMap};
use crate::skin_regions::Regions;
use crate::skin_texture::{self as st, SkinLook, cells, fbm3, resolved, smoothstep, to_linear, to_srgb};
use gf_geom::Uv;

pub const DETAIL_SHARE: f32 = 0.5;
pub const MID_SHARE: f32 = 0.25;
pub const FINE_MM: f32 = 0.5;
pub const DETAIL_MM: f32 = 2.5;
pub const MID_MM: f32 = 10.0;
pub const TONE_MM: f64 = 30.0;
pub const MIN_FACE_TEXELS: usize = 200;
const GENERATED: f32 = 0.05;
const PHOTO: f32 = 0.5;
pub const HUE_DEG: f64 = 15.0;
const FACE_PARTS: [&str; 10] = ["lips", "mouth_inner", "nose", "cheeks", "forehead", "chin", "upper_lip", "beard", "under_eye", "eyelids"];

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Bands {
    pub fine: f32,
    pub mid: f32,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FaceSkin {
    pub tone: [f32; 3],
    pub bands: Bands,
    pub texels: usize,
    pub texel_mm: f32,
    pub measured_at_mm: f32,
}

pub fn median(v: &mut [f32]) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

fn weights_at(map: &TexelMap, triangles: &[[u32; 3]], regions: &Regions, k: usize) -> [f32; crate::skin_regions::NAMES.len()] {
    let tri = triangles[map.triangle[k] as usize];
    let [b0, b1] = map.bary[k];
    let b = [b0, b1, 1.0 - b0 - b1];
    std::array::from_fn(|r| (0..3).map(|c| b[c] * regions.weights[tri[c] as usize][r]).sum::<f32>())
}

pub fn face_texels(map: &TexelMap, triangles: &[[u32; 3]], regions: &Regions, confidence: Option<&[f32]>) -> Vec<u32> {
    let at = |name: &str| Regions::index(name).expect("a skin region");
    let (cheeks, forehead, beard, lips, mouth, eyelids, under_eye, ears, scalp) =
        (at("cheeks"), at("forehead"), at("beard"), at("lips"), at("mouth_inner"), at("eyelids"), at("under_eye"), at("ears"), at("scalp"));
    (0..map.size * map.size)
        .filter(|&k| map.triangle[k] != NONE && confidence.is_none_or(|q| q[k] >= 0.9))
        .filter(|&k| {
            let w = weights_at(map, triangles, regions, k);
            (w[cheeks] > 0.5 || w[forehead] > 0.5) && w[beard] < 0.3 && w[lips] + w[mouth] < 0.1 && w[eyelids] < 0.3 && w[under_eye] < 0.4 && w[ears] < 0.2 && w[scalp] < 0.2
        })
        .map(|k| k as u32)
        .collect()
}

pub fn median_mm(texel_mm: &[f32], texels: &[u32]) -> f32 {
    let mut v: Vec<f32> = texels.iter().map(|&k| texel_mm[k as usize]).filter(|x| x.is_finite() && *x > 0.0).collect();
    median(&mut v).unwrap_or(1.0)
}

pub fn texel_mm(map: &TexelMap, positions: &[[f64; 3]], triangles: &[[u32; 3]], uvs: &[[Uv; 3]]) -> Vec<f32> {
    let pos32: Vec<[f32; 3]> = positions.iter().map(|p| p.map(|x| (x * 1000.0) as f32)).collect();
    let per_triangle = st::texel_sizes(map.size, &pos32, triangles, uvs);
    map.triangle.iter().map(|&t| if t == NONE { 0.0 } else { per_triangle[t as usize] }).collect()
}

fn kernel_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, kernel: &[f32], horizontal: bool) {
    let r = (kernel.len() / 2) as isize;
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for (i, kv) in kernel.iter().enumerate() {
                let o = i as isize - r;
                let (xx, yy) = if horizontal { (x as isize + o, y as isize) } else { (x as isize, y as isize + o) };
                if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                    s += kv * src[yy as usize * w + xx as usize];
                }
            }
            dst[y * w + x] = s;
        }
    }
}

fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
    let norm = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let mut s = 0.0f64;
        for i in 0..r.min(len) {
            s += src[at(line, i)] as f64;
        }
        for i in 0..len {
            if i + r < len {
                s += src[at(line, i + r)] as f64;
            }
            dst[at(line, i)] = (s as f32) * norm;
            if i >= r {
                s -= src[at(line, i - r)] as f64;
            }
        }
    }
}

pub fn blur(img: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.3 {
        return img.to_vec();
    }
    let mut a = img.to_vec();
    let mut b = vec![0.0f32; img.len()];
    if sigma < 2.0 {
        let r = (3.0 * sigma).ceil() as i32;
        let mut k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
        let sum: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= sum);
        kernel_pass(&a, &mut b, w, h, &k, true);
        kernel_pass(&b, &mut a, w, h, &k, false);
        return a;
    }
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let m = ((12.0 * sigma * sigma - 3.0 * (wl * wl) as f32 - 12.0 * wl as f32 - 9.0) / (-4.0 * wl as f32 - 4.0)).round() as i32;
    for i in 0..3 {
        let size = if i < m { wl } else { wl + 2 };
        let r = ((size - 1) / 2).max(0) as usize;
        box_pass(&a, &mut b, w, h, r, true);
        box_pass(&b, &mut a, w, h, r, false);
    }
    a
}

pub fn masked_blur(values: &[f32], mask: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.3 {
        return values.to_vec();
    }
    let weighted: Vec<f32> = values.iter().zip(mask).map(|(v, m)| v * m).collect();
    let num = blur(&weighted, w, h, sigma);
    let den = blur(mask, w, h, sigma);
    num.iter().zip(&den).map(|(n, d)| if *d > 1e-6 { n / d } else { 0.0 }).collect()
}

fn std_dev(v: impl Iterator<Item = f32>) -> f32 {
    let (mut s, mut s2, mut n) = (0.0f64, 0.0f64, 0usize);
    for x in v {
        s += x as f64;
        s2 += (x as f64) * (x as f64);
        n += 1;
    }
    if n == 0 {
        return 0.0;
    }
    let m = s / n as f64;
    ((s2 / n as f64 - m * m).max(0.0)).sqrt() as f32
}

pub fn bands(values: &[f32], covered: &[bool], size: usize, texels: &[u32], texel_mm: f32, pre_mm: Option<f32>) -> Bands {
    if texels.is_empty() {
        return Bands { fine: 0.0, mid: 0.0 };
    }
    let margin = (3.0 * MID_MM / texel_mm).ceil() as usize + 2;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for &k in texels {
        let (x, y) = (k as usize % size, k as usize / size);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let (x0, y0) = (x0.saturating_sub(margin), y0.saturating_sub(margin));
    let (x1, y1) = ((x1 + margin + 1).min(size), (y1 + margin + 1).min(size));
    let (w, h) = (x1 - x0, y1 - y0);
    let mut v = vec![0.0f32; w * h];
    let mut m = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let k = (y + y0) * size + x + x0;
            if covered[k] {
                v[y * w + x] = values[k];
                m[y * w + x] = 1.0;
            }
        }
    }
    if let Some(pre) = pre_mm.filter(|p| *p > texel_mm) {
        v = masked_blur(&v, &m, w, h, 0.5 * pre / texel_mm);
    }
    let a = masked_blur(&v, &m, w, h, FINE_MM / texel_mm);
    let b = masked_blur(&v, &m, w, h, DETAIL_MM / texel_mm);
    let c = masked_blur(&v, &m, w, h, MID_MM / texel_mm);
    let local = |k: u32| (k as usize / size - y0) * w + k as usize % size - x0;
    Bands { fine: std_dev(texels.iter().map(|&k| a[local(k)] - b[local(k)])), mid: std_dev(texels.iter().map(|&k| b[local(k)] - c[local(k)])) }
}

pub fn ln_luminance(linear: [f32; 3]) -> f32 {
    (0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]).max(1e-4).ln()
}

fn srgb8_linear(px: &[u8]) -> [f32; 3] {
    [0, 1, 2].map(|j| to_linear(px[j] as f32 / 255.0))
}

pub fn measure_face(albedo: &[u8], covered: &[bool], texel_mm: &[f32], size: usize, texels: &[u32], at_mm: Option<f32>) -> Option<FaceSkin> {
    if texels.len() < MIN_FACE_TEXELS {
        return None;
    }
    let mut ch: [Vec<f32>; 3] = std::array::from_fn(|_| Vec::with_capacity(texels.len()));
    for &k in texels {
        let c = srgb8_linear(&albedo[k as usize * 4..k as usize * 4 + 3]);
        for j in 0..3 {
            ch[j].push(c[j]);
        }
    }
    let tone = [0, 1, 2].map(|j| median(&mut ch[j]).unwrap_or(0.0));
    let tm = median_mm(texel_mm, texels);
    let at = at_mm.unwrap_or(tm).max(tm);
    Some(FaceSkin { tone, bands: luminance_bands(albedo, covered, size, texels, tm, Some(at)), texels: texels.len(), texel_mm: tm, measured_at_mm: at })
}

pub fn luminance_bands(albedo: &[u8], covered: &[bool], size: usize, texels: &[u32], texel_mm: f32, pre_mm: Option<f32>) -> Bands {
    let lny: Vec<f32> = (0..size * size).map(|k| if covered[k] { ln_luminance(srgb8_linear(&albedo[k * 4..k * 4 + 3])) } else { 0.0 }).collect();
    bands(&lny, covered, size, texels, texel_mm, pre_mm)
}

pub fn fine_pattern(mm: [f32; 3], seed: u32, age: f32, texel_mm: f32) -> f32 {
    let age = age.clamp(0.0, 1.0);
    let n = |s: f32, sd: u32| fbm3(mm.map(|x| x / s), sd, 1) - 0.5;
    let grain = 0.35 * (n(2.2, seed.wrapping_add(61)) + 0.5 * n(1.1, seed.wrapping_add(62)) * resolved(1.1, texel_mm));
    let spot_mm = 3.5;
    let (d, v) = cells(mm.map(|x| x / spot_mm), seed.wrapping_add(66), 0.08 + 0.25 * age);
    let spots = (1.0 - smoothstep(0.12, 0.42, d)) * (0.35 + 0.65 * v) * resolved(0.5 * spot_mm, texel_mm);
    grain - spots
}

pub fn mid_pattern(mm: [f32; 3], seed: u32) -> f32 {
    -smoothstep(0.4, 0.8, fbm3(mm.map(|x| x / 9.0), seed.wrapping_add(65), 3))
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Patterns {
    pub fine: Bands,
    pub mid: Bands,
}

pub fn amounts(target: Bands, existing: Bands, patterns: Patterns) -> (f32, f32) {
    let need = [(target.fine.powi(2) - existing.fine.powi(2)).max(0.0), (target.mid.powi(2) - existing.mid.powi(2)).max(0.0)];
    let (ff, fm, mf, mm) = (patterns.fine.fine.powi(2), patterns.fine.mid.powi(2), patterns.mid.fine.powi(2), patterns.mid.mid.powi(2));
    let alone = |need: f32, own: f32| if own > 1e-12 { need / own } else { 0.0 };
    let det = ff * mm - mf * fm;
    let (mut x, mut y) = if det.abs() > 1e-18 { ((need[0] * mm - mf * need[1]) / det, (ff * need[1] - fm * need[0]) / det) } else { (-1.0, -1.0) };
    if x < 0.0 && y < 0.0 {
        (x, y) = (alone(need[0], ff), alone(need[1], mm));
    } else if x < 0.0 {
        (x, y) = (0.0, alone(need[1], mm));
    } else if y < 0.0 {
        (x, y) = (alone(need[0], ff), 0.0);
    }
    (x.max(0.0).sqrt(), y.max(0.0).sqrt())
}

pub fn pattern_bands(fine: &[f32], mid: &[f32], covered: &[bool], size: usize, texels: &[u32], texel_mm: f32) -> Patterns {
    Patterns { fine: bands(fine, covered, size, texels, texel_mm, None), mid: bands(mid, covered, size, texels, texel_mm, None) }
}

#[derive(Clone, Copy, PartialEq)]
struct Far(f64, u32);

impl Eq for Far {}

impl PartialOrd for Far {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Far {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.total_cmp(&self.0).then(other.1.cmp(&self.1))
    }
}

pub fn surface_distance(positions: &[[f64; 3]], neighbours: &[Vec<u32>], seeds: &[bool]) -> Vec<f64> {
    let mut d = vec![f64::INFINITY; positions.len()];
    let mut heap = BinaryHeap::new();
    for (v, &s) in seeds.iter().enumerate() {
        if s {
            d[v] = 0.0;
            heap.push(Far(0.0, v as u32));
        }
    }
    while let Some(Far(dv, v)) = heap.pop() {
        if dv > d[v as usize] {
            continue;
        }
        let p = positions[v as usize];
        for &u in &neighbours[v as usize] {
            let q = positions[u as usize];
            let nd = dv + ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt() * 1000.0;
            if nd < d[u as usize] {
                d[u as usize] = nd;
                heap.push(Far(nd, u));
            }
        }
    }
    d
}

fn hue_and_saturation(linear: [f32; 3]) -> (f64, f64) {
    let l = crate::skin_seam::lab(linear);
    (l[2].atan2(l[1]).to_degrees(), l[1].hypot(l[2]) / l[0].max(1.0))
}

fn off_skin(colour: [f32; 3], face_tone: [f32; 3]) -> f64 {
    let ((h, s), (hf, sf)) = (hue_and_saturation(colour), hue_and_saturation(face_tone));
    let dh = (h - hf + 540.0).rem_euclid(360.0) - 180.0;
    ((dh / HUE_DEG).powi(2) + ((sf - s).max(0.0) / (0.3 * sf)).powi(2)).sqrt()
}

pub fn photo_trust(colour: &[[f32; 3]], confidence: &[f32], map: &TexelMap, triangles: &[[u32; 3]], regions: &Regions, neighbours: &[Vec<u32>], face_tone: [f32; 3]) -> Vec<f64> {
    let v = regions.weights.len();
    let parts: Vec<usize> = FACE_PARTS.iter().map(|n| Regions::index(n).expect("a skin region")).collect();
    let mut sum = vec![[0.0f64; 3]; v];
    let mut w = vec![0.0f64; v];
    for k in (0..map.size * map.size).filter(|&k| map.triangle[k] != NONE && confidence[k] >= PHOTO) {
        let t = triangles[map.triangle[k] as usize];
        let [b0, b1] = map.bary[k];
        for (c, b) in t.iter().zip([b0, b1, 1.0 - b0 - b1]) {
            for j in 0..3 {
                sum[*c as usize][j] += b as f64 * colour[k][j] as f64;
            }
            w[*c as usize] += b as f64;
        }
    }
    let mut trust: Vec<f64> = (0..v)
        .map(|i| {
            let face_share: f32 = parts.iter().map(|&r| regions.weights[i][r]).sum();
            if face_share > 0.3 || w[i] < 1e-9 {
                return 1.0;
            }
            1.0 - smoothstep(1.0, 2.0, off_skin(sum[i].map(|x| (x / w[i]) as f32), face_tone) as f32) as f64
        })
        .collect();
    for _ in 0..3 {
        let prev = trust.clone();
        for (i, nb) in neighbours.iter().enumerate().filter(|(_, nb)| !nb.is_empty()) {
            trust[i] = 0.5 * prev[i] + 0.5 * nb.iter().map(|&u| prev[u as usize]).sum::<f64>() / nb.len() as f64;
        }
    }
    trust
}

#[derive(Clone, Debug, Serialize)]
pub struct HeadFollow {
    pub face: FaceSkin,
    pub gain: [f32; 3],
    pub not_skin_texels: usize,
    pub generated_texels: usize,
    pub photo_vertices: usize,
    pub gain_vertices_known: usize,
    pub existing: Bands,
    pub pattern: Patterns,
    pub fine_amount: f32,
    pub mid_amount: f32,
    pub generated_tone_before: [f32; 3],
    pub generated_tone_after: [f32; 3],
}

#[allow(clippy::too_many_arguments)]
pub fn follow_head(albedo: &mut [u8], look_albedo: &[u8], confidence: &[f32], map: &TexelMap, positions: &[[f64; 3]], triangles: &[[u32; 3]], uvs: &[[Uv; 3]], regions: &Regions, look: &SkinLook) -> Option<HeadFollow> {
    let size = map.size;
    let n = size * size;
    let face_list = face_texels(map, triangles, regions, Some(confidence));
    if face_list.len() < MIN_FACE_TEXELS {
        return None;
    }
    let covered: Vec<bool> = map.triangle.iter().map(|&t| t != NONE).collect();
    let c_lin: Vec<[f32; 3]> = (0..n).map(|k| srgb8_linear(&albedo[k * 4..k * 4 + 3])).collect();
    let p_lin: Vec<[f32; 3]> = (0..n).map(|k| srgb8_linear(&look_albedo[k * 4..k * 4 + 3])).collect();
    let ratio = |k: usize, j: usize| (c_lin[k][j] / p_lin[k][j].max(1e-4)).clamp(0.2, 5.0);
    let gain = [0, 1, 2].map(|j| median(&mut face_list.iter().map(|&k| ratio(k as usize, j)).collect::<Vec<_>>()).unwrap_or(1.0));
    let v = positions.len();
    let mut gsum = vec![[0.0f64; 3]; v];
    let mut csum = vec![[0.0f64; 3]; v];
    let mut wsum = vec![0.0f64; v];
    let mut qsum = vec![0.0f64; v];
    let mut qw = vec![0.0f64; v];
    for k in (0..n).filter(|&k| covered[k]) {
        let t = triangles[map.triangle[k] as usize];
        let [b0, b1] = map.bary[k];
        for (c, b) in t.iter().zip([b0, b1, 1.0 - b0 - b1]) {
            let (c, b) = (*c as usize, b as f64);
            qsum[c] += b * confidence[k] as f64;
            qw[c] += b;
            if confidence[k] < GENERATED {
                for (j, g) in gsum[c].iter_mut().enumerate() {
                    *g += b * ratio(k, j) as f64;
                    csum[c][j] += b * c_lin[k][j] as f64;
                }
                wsum[c] += b;
            }
        }
    }
    let known: Vec<bool> = wsum.iter().map(|&w| w > 1e-6).collect();
    let n_known = known.iter().filter(|&&x| x).count();
    let mean_known: [f64; 3] = [0, 1, 2].map(|j| (0..v).filter(|&i| known[i]).map(|i| gsum[i][j] / wsum[i]).sum::<f64>() / n_known.max(1) as f64);
    let mut level: Vec<[f64; 3]> = (0..v).map(|i| if known[i] { gsum[i].map(|x| x / wsum[i]) } else { mean_known }).collect();
    let nb = crate::skin_regions::neighbours(v, triangles);
    for _ in 0..300 {
        let prev = level.clone();
        for i in (0..v).filter(|&i| !known[i] && !nb[i].is_empty()) {
            let mut s = [0.0; 3];
            for &u in &nb[i] {
                for j in 0..3 {
                    s[j] += prev[u as usize][j];
                }
            }
            level[i] = s.map(|x| x / nb[i].len() as f64);
        }
    }
    let tex_mm = texel_mm(map, positions, triangles, uvs);
    let face = measure_face(albedo, &covered, &tex_mm, size, &face_list, None)?;
    let trust = photo_trust(&c_lin, confidence, map, triangles, regions, &nb, face.tone);
    let seeds: Vec<bool> = (0..v).map(|i| qw[i] > 1e-9 && trust[i] * qsum[i] / qw[i] > PHOTO as f64).collect();
    let dist = surface_distance(positions, &nb, &seeds);
    let turn: Vec<[f32; 3]> = (0..v)
        .map(|i| {
            let near = if dist[i].is_finite() { 1.0 - smoothstep(0.0, TONE_MM as f32, dist[i] as f32) } else { 0.0 };
            let skin_like = if known[i] { 1.0 - smoothstep(0.5, 1.0, off_skin(csum[i].map(|x| (x / wsum[i]) as f32), face.tone) as f32) } else { 1.0 };
            let s = 1.0 - near * skin_like;
            [0, 1, 2].map(|j| (gain[j] / level[i][j].max(1e-4) as f32).clamp(0.25, 4.0).powf(s))
        })
        .collect();
    let generated: Vec<u32> = (0..n).filter(|&k| covered[k] && confidence[k] < GENERATED).map(|k| k as u32).collect();
    let pos32: Vec<[f32; 3]> = positions.iter().map(|p| p.map(|x| (x * 1000.0) as f32)).collect();
    let mut fine = vec![0.0f32; n];
    let mut mid = vec![0.0f32; n];
    for k in (0..n).filter(|&k| covered[k]) {
        let t = map.triangle[k] as usize;
        let tri = triangles[t];
        let [b0, b1] = map.bary[k];
        let b = [b0, b1, 1.0 - b0 - b1];
        let mm: [f32; 3] = [0, 1, 2].map(|j| (0..3).map(|c| b[c] * pos32[tri[c] as usize][j]).sum());
        fine[k] = fine_pattern(mm, look.seed, look.age, tex_mm[k]);
        mid[k] = mid_pattern(mm, look.seed);
    }
    let (existing, pattern, fine_amount, mid_amount, fine_mean, mid_mean) = if generated.len() >= MIN_FACE_TEXELS {
        let tm = median_mm(&tex_mm, &generated);
        let lny: Vec<f32> = (0..n).map(|k| if covered[k] { ln_luminance(c_lin[k]) } else { 0.0 }).collect();
        let existing = bands(&lny, &covered, size, &generated, tm, None);
        let pattern = pattern_bands(&fine, &mid, &covered, size, &generated, tm);
        let (fa, ma) = amounts(Bands { fine: DETAIL_SHARE * face.bands.fine, mid: MID_SHARE * face.bands.mid }, existing, pattern);
        let mean = |f: &[f32]| generated.iter().map(|&k| f[k as usize] as f64).sum::<f64>() as f32 / generated.len() as f32;
        (existing, pattern, fa, ma, mean(&fine), mean(&mid))
    } else {
        let none = Bands { fine: 0.0, mid: 0.0 };
        (none, Patterns { fine: none, mid: none }, 0.0, 0.0, 0.0, 0.0)
    };
    let tone_of = |img: &[u8]| -> [f32; 3] { [0, 1, 2].map(|j| median(&mut generated.iter().map(|&k| to_linear(img[k as usize * 4 + j] as f32 / 255.0)).collect::<Vec<_>>()).unwrap_or(0.0)) };
    let before = tone_of(albedo);
    let mut not_skin = 0usize;
    for k in (0..n).filter(|&k| covered[k]) {
        let tri = triangles[map.triangle[k] as usize];
        let [b0, b1] = map.bary[k];
        let b = [b0, b1, 1.0 - b0 - b1];
        let share = 1.0 - confidence[k].clamp(0.0, 1.0);
        let detail = fine_amount * (fine[k] - fine_mean) + mid_amount * (mid[k] - mid_mean);
        let replace = (1.0 - share) * (1.0 - (0..3).map(|c| b[c] as f64 * trust[tri[c] as usize]).sum::<f64>() as f32).clamp(0.0, 1.0);
        let unchanged_share = share == 0.0 || (detail == 0.0 && tri.iter().all(|&c| turn[c as usize] == [1.0; 3]));
        if replace == 0.0 && unchanged_share {
            continue;
        }
        if replace > 0.5 {
            not_skin += 1;
        }
        let lift = detail.exp();
        for j in 0..3 {
            let g: f32 = (0..3).map(|c| b[c] * turn[tri[c] as usize][j]).sum();
            let generated = p_lin[k][j] * (0..3).map(|c| b[c] * level[tri[c] as usize][j] as f32).sum::<f32>();
            let kept = (c_lin[k][j] + share * generated * (g * lift - 1.0)).max(0.0);
            let made = p_lin[k][j] * gain[j] * lift;
            albedo[k * 4 + j] = (to_srgb(kept + (made - kept) * replace) * 255.0 + 0.5) as u8;
        }
    }
    for (k, &s) in map.source.iter().enumerate() {
        if !covered[k] && s != NONE {
            let s = s as usize;
            albedo.copy_within(s * 4..s * 4 + 3, k * 4);
        }
    }
    Some(HeadFollow {
        face,
        gain,
        not_skin_texels: not_skin,
        generated_texels: generated.len(),
        photo_vertices: seeds.iter().filter(|&&s| s).count(),
        gain_vertices_known: n_known,
        existing,
        pattern,
        fine_amount,
        mid_amount,
        generated_tone_before: before,
        generated_tone_after: tone_of(albedo),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_band_measure_reads_a_sinusoid_at_its_analytic_response() {
        let size = 320;
        let texel_mm = 0.5f32;
        let covered = vec![true; size * size];
        let texels: Vec<u32> = (0..size * size).filter(|&k| (80..240).contains(&(k % size)) && (80..240).contains(&(k / size))).map(|k| k as u32).collect();
        let response = |lam: f32, lo: f32, hi: f32| {
            let k = 2.0 * std::f32::consts::PI.powi(2) / (lam * lam);
            (-k * lo * lo).exp() - (-k * hi * hi).exp()
        };
        for (lam, amp) in [(4.0f32, 0.1f32), (20.0, 0.1)] {
            let values: Vec<f32> = (0..size * size).map(|k| amp * (2.0 * std::f32::consts::PI * (k % size) as f32 * texel_mm / lam).sin()).collect();
            let got = bands(&values, &covered, size, &texels, texel_mm, None);
            let want = Bands { fine: amp / 2f32.sqrt() * response(lam, FINE_MM, DETAIL_MM), mid: amp / 2f32.sqrt() * response(lam, DETAIL_MM, MID_MM) };
            assert!((got.fine - want.fine).abs() / want.fine < 0.1, "{lam} mm: fine {} want {}", got.fine, want.fine);
            if want.mid > 0.01 {
                assert!((got.mid - want.mid).abs() / want.mid < 0.1, "{lam} mm: mid {} want {}", got.mid, want.mid);
            }
        }
        let flat = bands(&vec![0.3; size * size], &covered, size, &texels, texel_mm, None);
        assert!(flat.fine < 1e-5 && flat.mid < 1e-5, "{flat:?}");
    }

    #[test]
    fn the_masked_blur_ignores_what_is_not_covered() {
        let (w, h) = (40, 10);
        let values: Vec<f32> = (0..w * h).map(|k| if k % w < 20 { 1.0 } else { 9.0 }).collect();
        let mask: Vec<f32> = (0..w * h).map(|k| if k % w < 20 { 1.0 } else { 0.0 }).collect();
        for sigma in [0.8, 4.0] {
            let out = masked_blur(&values, &mask, w, h, sigma);
            assert!((0..w * h).filter(|k| k % w < 20).all(|k| (out[k] - 1.0).abs() < 1e-4), "sigma {sigma}");
        }
    }

    #[test]
    fn surface_distance_runs_along_the_edges() {
        let positions = vec![[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.02, 0.0, 0.0], [0.5, 0.0, 0.0]];
        let nb = vec![vec![1], vec![0, 2], vec![1], vec![]];
        let d = surface_distance(&positions, &nb, &[true, false, false, false]);
        assert!((d[2] - 20.0).abs() < 1e-9 && d[3].is_infinite(), "{d:?}");
    }

    #[test]
    fn the_amounts_add_in_quadrature_across_both_bands() {
        let b = |fine, mid| Bands { fine, mid };
        let separate = Patterns { fine: b(0.5, 0.0), mid: b(0.0, 0.4) };
        let (f, m) = amounts(b(0.05, 0.05), b(0.03, 0.0), separate);
        assert!((f - 0.08).abs() < 1e-5 && (m - 0.125).abs() < 1e-5, "{f} {m}");
        let crossed = Patterns { fine: b(0.5, 0.3), mid: b(0.1, 0.4) };
        let (f, m) = amounts(b(0.06, 0.05), b(0.0, 0.0), crossed);
        let got = (((f * 0.5).powi(2) + (m * 0.1).powi(2)).sqrt(), ((f * 0.3).powi(2) + (m * 0.4).powi(2)).sqrt());
        assert!((got.0 - 0.06).abs() < 1e-5 && (got.1 - 0.05).abs() < 1e-5, "{got:?}");
        let (f, m) = amounts(b(0.06, 0.01), b(0.0, 0.0), crossed);
        assert!(m == 0.0 && (f * 0.5 - 0.06).abs() < 1e-5, "a band already over its target takes nothing: {f} {m}");
        assert_eq!(amounts(b(0.02, 0.02), b(0.03, 0.03), crossed), (0.0, 0.0));
    }

    type Plane = (Vec<[f64; 3]>, Vec<[u32; 3]>, Vec<[Uv; 3]>);

    fn plane(n: usize, size_mm: f64) -> Plane {
        let mut p = Vec::new();
        for i in 0..n {
            for j in 0..n {
                p.push([j as f64 / (n - 1) as f64 * size_mm / 1000.0, 0.0, i as f64 / (n - 1) as f64 * size_mm / 1000.0]);
            }
        }
        let uv = |v: u32| {
            let (i, j) = (v as usize / n, v as usize % n);
            [0.02 + 0.96 * j as f32 / (n - 1) as f32, 0.02 + 0.96 * i as f32 / (n - 1) as f32]
        };
        let mut t = Vec::new();
        let mut w = Vec::new();
        for i in 0..n - 1 {
            for j in 0..n - 1 {
                let a = (i * n + j) as u32;
                for tri in [[a, a + 1, a + n as u32 + 1], [a, a + n as u32 + 1, a + n as u32]] {
                    w.push(tri.map(uv));
                    t.push(tri);
                }
            }
        }
        (p, t, w)
    }

    #[test]
    fn the_generated_head_skin_turns_to_the_face_and_the_photo_is_left_alone() {
        let (n, size_mm) = (41, 200.0);
        let (p, t, uvs) = plane(n, size_mm);
        let cheeks = Regions::index("cheeks").unwrap();
        let weights = p.iter().map(|q| { let mut w = [0.0f32; crate::skin_regions::NAMES.len()]; if q[0] * 1000.0 < 70.0 { w[cheeks] = 1.0; } w }).collect();
        let regions = Regions { weights };
        let size = 512;
        let map = crate::skin_map::build(&uvs, size, 2);
        let x_mm = |k: usize| ((k % size) as f32 + 0.5) / size as f32;
        let x_of = |k: usize| (x_mm(k) - 0.02) / 0.96 * size_mm as f32;
        let q: Vec<f32> = (0..size * size).map(|k| 1.0 - smoothstep(60.0, 70.0, x_of(k))).collect();
        let look_px = [180u8, 130, 110];
        let p_lin = look_px.map(|c| to_linear(c as f32 / 255.0));
        let photo = |k: usize| { let wave = 1.0 + 0.12 * (2.0 * std::f32::consts::PI * x_of(k) / 4.0).sin(); [0.62 * wave, 0.27 * wave, 0.13 * wave] };
        let dull = [0.62f32 * 0.7, 0.27 * 0.7, 0.13 * 0.7];
        let mut look_albedo = vec![0u8; size * size * 4];
        let mut albedo = vec![0u8; size * size * 4];
        for k in 0..size * size {
            look_albedo[k * 4..k * 4 + 4].copy_from_slice(&[look_px[0], look_px[1], look_px[2], 255]);
            let c = photo(k);
            for j in 0..3 {
                let v = q[k] * c[j] + (1.0 - q[k]) * dull[j];
                albedo[k * 4 + j] = (to_srgb(v) * 255.0 + 0.5) as u8;
            }
            albedo[k * 4 + 3] = 255;
        }
        let original = albedo.clone();
        let look = crate::skin_texture::look("tan-mature").unwrap();
        let h = follow_head(&mut albedo, &look_albedo, &q, &map, &p, &t, &uvs, &regions, &look).expect("enough face texels");
        let covered = |k: usize| map.triangle[k] != NONE;
        let photo_texels: Vec<usize> = (0..size * size).filter(|&k| covered(k) && x_of(k) < 50.0).collect();
        assert!(photo_texels.iter().all(|&k| albedo[k * 4..k * 4 + 3] == original[k * 4..k * 4 + 3]), "the photo changed");
        let ratio = |k: usize, j: usize| to_linear(albedo[k * 4 + j] as f32 / 255.0) / p_lin[j];
        let far: Vec<usize> = (0..size * size).filter(|&k| covered(k) && x_of(k) > 70.0 + TONE_MM as f32 + 15.0).collect();
        for j in 0..3 {
            let m = median(&mut far.iter().map(|&k| ratio(k, j)).collect::<Vec<_>>()).unwrap();
            assert!((m - h.gain[j]).abs() / h.gain[j] < 0.04, "channel {j}: far ratio {m}, face gain {}", h.gain[j]);
        }
        let edge: Vec<usize> = (0..size * size).filter(|&k| covered(k) && (71.0..74.0).contains(&x_of(k))).collect();
        let m = median(&mut edge.iter().map(|&k| ratio(k, 1)).collect::<Vec<_>>()).unwrap();
        let old = dull[1] / p_lin[1];
        assert!((m - old).abs() / old < 0.15, "next to the photo the skin keeps its colour there: {m} vs {old}");
        let far_u: Vec<u32> = far.iter().map(|&k| k as u32).collect();
        let cov: Vec<bool> = (0..size * size).map(covered).collect();
        let mm = texel_mm(&map, &p, &t, &uvs);
        let got = luminance_bands(&albedo, &cov, size, &far_u, median_mm(&mm, &far_u), None);
        let want = DETAIL_SHARE * h.face.bands.fine;
        assert!(h.face.bands.fine > 0.02, "{:?}", h.face);
        assert!((got.fine - want).abs() / want < 0.35, "generated fine band {} want {want}", got.fine);
    }

    #[test]
    fn photo_outside_the_face_that_is_not_skin_coloured_is_replaced_and_skin_coloured_photo_stays() {
        let (n, size_mm) = (41, 200.0);
        let (p, t, uvs) = plane(n, size_mm);
        let cheeks = Regions::index("cheeks").unwrap();
        let weights = p.iter().map(|q| { let mut w = [0.0f32; crate::skin_regions::NAMES.len()]; if q[0] * 1000.0 < 70.0 { w[cheeks] = 1.0; } w }).collect();
        let regions = Regions { weights };
        let size = 512;
        let map = crate::skin_map::build(&uvs, size, 2);
        let x_of = |k: usize| (((k % size) as f32 + 0.5) / size as f32 - 0.02) / 0.96 * size_mm as f32;
        let collar = |k: usize| (150.0..190.0).contains(&x_of(k));
        let skin_patch = |k: usize| (110.0..135.0).contains(&x_of(k));
        let q: Vec<f32> = (0..size * size).map(|k| if x_of(k) < 70.0 || collar(k) || skin_patch(k) { 1.0 } else { 0.0 }).collect();
        let look_px = [180u8, 130, 110];
        let p_lin = look_px.map(|c| to_linear(c as f32 / 255.0));
        let face_colour = [0.62f32, 0.27, 0.13];
        let khaki = [0.30f32, 0.30, 0.17];
        let mut look_albedo = vec![0u8; size * size * 4];
        let mut albedo = vec![0u8; size * size * 4];
        for k in 0..size * size {
            look_albedo[k * 4..k * 4 + 4].copy_from_slice(&[look_px[0], look_px[1], look_px[2], 255]);
            let wave = 1.0 + 0.12 * (2.0 * std::f32::consts::PI * x_of(k) / 4.0).sin();
            let c = if collar(k) { khaki } else if q[k] > 0.5 { face_colour.map(|x| x * wave) } else { p_lin.map(|x| x * 0.7) };
            for j in 0..3 {
                albedo[k * 4 + j] = (to_srgb(c[j]) * 255.0 + 0.5) as u8;
            }
            albedo[k * 4 + 3] = 255;
        }
        let original = albedo.clone();
        let look = crate::skin_texture::look("tan-mature").unwrap();
        let h = follow_head(&mut albedo, &look_albedo, &q, &map, &p, &t, &uvs, &regions, &look).expect("enough face texels");
        let covered = |k: usize| map.triangle[k] != NONE;
        let inner = |k: usize, lo: f32, hi: f32| covered(k) && (lo..hi).contains(&x_of(k));
        let ratio = |k: usize, j: usize| to_linear(albedo[k * 4 + j] as f32 / 255.0) / p_lin[j];
        let replaced: Vec<usize> = (0..size * size).filter(|&k| inner(k, 160.0, 180.0)).collect();
        for j in 0..3 {
            let m = median(&mut replaced.iter().map(|&k| ratio(k, j)).collect::<Vec<_>>()).unwrap();
            assert!((m - h.gain[j]).abs() / h.gain[j] < 0.05, "channel {j}: the collar became {m}, the face gain is {}", h.gain[j]);
        }
        assert!(h.not_skin_texels >= replaced.len(), "{} not-skin texels for a {}-texel collar core", h.not_skin_texels, replaced.len());
        let kept: Vec<usize> = (0..size * size).filter(|&k| inner(k, 116.0, 129.0)).collect();
        assert!(kept.iter().all(|&k| albedo[k * 4..k * 4 + 3] == original[k * 4..k * 4 + 3]), "skin-coloured photo outside the face changed");
    }

    #[test]
    fn generated_skin_that_is_not_skin_coloured_turns_to_the_face_even_next_to_the_photo() {
        let (n, size_mm) = (41, 200.0);
        let (p, t, uvs) = plane(n, size_mm);
        let cheeks = Regions::index("cheeks").unwrap();
        let weights = p.iter().map(|q| { let mut w = [0.0f32; crate::skin_regions::NAMES.len()]; if q[0] * 1000.0 < 70.0 { w[cheeks] = 1.0; } w }).collect();
        let regions = Regions { weights };
        let size = 512;
        let map = crate::skin_map::build(&uvs, size, 2);
        let x_of = |k: usize| (((k % size) as f32 + 0.5) / size as f32 - 0.02) / 0.96 * size_mm as f32;
        let q: Vec<f32> = (0..size * size).map(|k| 1.0 - smoothstep(60.0, 70.0, x_of(k))).collect();
        let look_px = [180u8, 130, 110];
        let p_lin = look_px.map(|c| to_linear(c as f32 / 255.0));
        let grey = [0.20f32, 0.20, 0.13];
        let mut look_albedo = vec![0u8; size * size * 4];
        let mut albedo = vec![0u8; size * size * 4];
        for k in 0..size * size {
            look_albedo[k * 4..k * 4 + 4].copy_from_slice(&[look_px[0], look_px[1], look_px[2], 255]);
            let wave = 1.0 + 0.12 * (2.0 * std::f32::consts::PI * x_of(k) / 4.0).sin();
            let c = [0.62 * wave, 0.27 * wave, 0.13 * wave];
            for j in 0..3 {
                albedo[k * 4 + j] = (to_srgb(q[k] * c[j] + (1.0 - q[k]) * grey[j]) * 255.0 + 0.5) as u8;
            }
            albedo[k * 4 + 3] = 255;
        }
        let look = crate::skin_texture::look("tan-mature").unwrap();
        let h = follow_head(&mut albedo, &look_albedo, &q, &map, &p, &t, &uvs, &regions, &look).expect("enough face texels");
        let edge: Vec<usize> = (0..size * size).filter(|&k| map.triangle[k] != NONE && (76.0..80.0).contains(&x_of(k))).collect();
        for j in 0..3 {
            let m = median(&mut edge.iter().map(|&k| to_linear(albedo[k * 4 + j] as f32 / 255.0) / p_lin[j]).collect::<Vec<_>>()).unwrap();
            assert!((m - h.gain[j]).abs() / h.gain[j] < 0.08, "channel {j}: grey skin beside the photo became {m}, the face gain is {}", h.gain[j]);
        }
        let feather: Vec<usize> = (0..size * size).filter(|&k| map.triangle[k] != NONE && (62.0..68.0).contains(&x_of(k))).collect();
        let ceiling = (0.62f32 * 1.12).max(p_lin[0] * h.gain[0] * 1.3);
        let red = feather.iter().map(|&k| to_linear(albedo[k * 4] as f32 / 255.0)).fold(0.0f32, f32::max);
        assert!(red <= ceiling, "the photo's share of the feather was turned too: red {red} over {ceiling}");
    }
}
