use std::collections::HashMap;

use serde::Serialize;

use crate::skin_map::{NONE, TexelMap};
use crate::skin_texture::{smoothstep, to_linear, to_srgb};

pub const BAND_MM: f32 = 5.0;
pub const FADE_MM: f32 = 60.0;
pub const SECTORS: usize = 16;
const MIN_SECTOR_SAMPLES: usize = 30;

pub struct Ring {
    pub points_mm: Vec<[f32; 3]>,
    pub params: Vec<f64>,
    pub period: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Near {
    pub param: f64,
    pub mm: f32,
}

fn cyclic(from: f64, to: f64, period: f64) -> f64 {
    let d = (to - from).rem_euclid(period);
    if d > period / 2.0 { d - period } else { d }
}

pub fn near(map: &TexelMap, triangles: &[[u32; 3]], positions_mm: &[[f32; 3]], ring: &Ring, reach_mm: f32) -> Vec<Option<Near>> {
    let n = ring.points_mm.len();
    let cell = reach_mm.max(1.0);
    let key = |p: [f32; 3]| [0, 1, 2].map(|k| (p[k] / cell).floor() as i32);
    let mut grid: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
    for i in 0..n {
        let (a, b) = (ring.points_mm[i], ring.points_mm[(i + 1) % n]);
        let lo = key([0, 1, 2].map(|k| a[k].min(b[k]) - reach_mm));
        let hi = key([0, 1, 2].map(|k| a[k].max(b[k]) + reach_mm));
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    grid.entry([x, y, z]).or_default().push(i as u32);
                }
            }
        }
    }
    let mut out = vec![None; map.size * map.size];
    for (k, slot) in out.iter_mut().enumerate() {
        let t = map.triangle[k];
        if t == NONE {
            continue;
        }
        let tri = triangles[t as usize];
        let [b0, b1] = map.bary[k];
        let b = [b0, b1, 1.0 - b0 - b1];
        let p: [f32; 3] = [0, 1, 2].map(|j| b[0] * positions_mm[tri[0] as usize][j] + b[1] * positions_mm[tri[1] as usize][j] + b[2] * positions_mm[tri[2] as usize][j]);
        let Some(list) = grid.get(&key(p)) else { continue };
        let mut best: Option<Near> = None;
        for &i in list {
            let i = i as usize;
            let (a, c) = (ring.points_mm[i], ring.points_mm[(i + 1) % n]);
            let e = [0, 1, 2].map(|j| c[j] - a[j]);
            let ee = e[0] * e[0] + e[1] * e[1] + e[2] * e[2];
            let s = if ee > 1e-12 { (((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1] + (p[2] - a[2]) * e[2]) / ee).clamp(0.0, 1.0) } else { 0.0 };
            let d = (0..3).map(|j| (p[j] - a[j] - s * e[j]).powi(2)).sum::<f32>().sqrt();
            if d <= reach_mm && best.is_none_or(|x| d < x.mm) {
                let pa = ring.params[i];
                let step = cyclic(pa, ring.params[(i + 1) % n], ring.period);
                best = Some(Near { param: (pa + s as f64 * step).rem_euclid(ring.period), mm: d });
            }
        }
        *slot = best;
    }
    out
}

const WHITE: [f64; 3] = [0.950_47, 1.0, 1.088_83];

fn f_lab(t: f64) -> f64 {
    if t > (6.0f64 / 29.0).powi(3) { t.cbrt() } else { t / (3.0 * (6.0f64 / 29.0).powi(2)) + 4.0 / 29.0 }
}

fn f_inv(t: f64) -> f64 {
    if t > 6.0 / 29.0 { t.powi(3) } else { 3.0 * (6.0f64 / 29.0).powi(2) * (t - 4.0 / 29.0) }
}

pub fn lab(linear: [f32; 3]) -> [f64; 3] {
    let [r, g, b] = linear.map(|x| x.max(0.0) as f64);
    let xyz = [0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b, 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175 * b, 0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b];
    let f = [0, 1, 2].map(|k| f_lab(xyz[k] / WHITE[k]));
    [116.0 * f[1] - 16.0, 500.0 * (f[0] - f[1]), 200.0 * (f[1] - f[2])]
}

pub fn linear_of(lab: [f64; 3]) -> [f32; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let xyz = [WHITE[0] * f_inv(fy + lab[1] / 500.0), WHITE[1] * f_inv(fy), WHITE[2] * f_inv(fy - lab[2] / 200.0)];
    [
        3.240_454_2 * xyz[0] - 1.537_138_5 * xyz[1] - 0.498_531_4 * xyz[2],
        -0.969_266 * xyz[0] + 1.876_010_8 * xyz[1] + 0.041_556 * xyz[2],
        0.055_643_4 * xyz[0] - 0.204_025_9 * xyz[1] + 1.057_225_2 * xyz[2],
    ]
    .map(|x| x as f32)
}

pub fn srgb8_linear(px: &[u8]) -> [f32; 3] {
    [0, 1, 2].map(|j| to_linear(px[j] as f32 / 255.0))
}

pub fn linear_srgb8(c: [f32; 3]) -> [u8; 3] {
    c.map(|x| (to_srgb(x) * 255.0 + 0.5) as u8)
}

pub fn delta_e2000(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (l1, a1, b1) = (a[0], a[1], a[2]);
    let (l2, a2, b2) = (b[0], b[1], b[2]);
    let c1 = (a1 * a1 + b1 * b1).sqrt();
    let c2 = (a2 * a2 + b2 * b2).sqrt();
    let cm = (c1 + c2) / 2.0;
    let g = 0.5 * (1.0 - (cm.powi(7) / (cm.powi(7) + 25f64.powi(7))).sqrt());
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1p, c2p) = ((a1p * a1p + b1 * b1).sqrt(), (a2p * a2p + b2 * b2).sqrt());
    let hue = |b: f64, a: f64| if b == 0.0 && a == 0.0 { 0.0 } else { b.atan2(a).to_degrees().rem_euclid(360.0) };
    let (h1p, h2p) = (hue(b1, a1p), hue(b2, a2p));
    let dl = l2 - l1;
    let dc = c2p - c1p;
    let dh = if c1p * c2p == 0.0 {
        0.0
    } else if (h2p - h1p).abs() <= 180.0 {
        h2p - h1p
    } else if h2p - h1p > 180.0 {
        h2p - h1p - 360.0
    } else {
        h2p - h1p + 360.0
    };
    let dhh = 2.0 * (c1p * c2p).sqrt() * (dh.to_radians() / 2.0).sin();
    let lm = (l1 + l2) / 2.0;
    let cmp = (c1p + c2p) / 2.0;
    let hm = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (hm - 30.0).to_radians().cos() + 0.24 * (2.0 * hm).to_radians().cos() + 0.32 * (3.0 * hm + 6.0).to_radians().cos() - 0.20 * (4.0 * hm - 63.0).to_radians().cos();
    let dtheta = 30.0 * (-((hm - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (cmp.powi(7) / (cmp.powi(7) + 25f64.powi(7))).sqrt();
    let sl = 1.0 + 0.015 * (lm - 50.0).powi(2) / (20.0 + (lm - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cmp;
    let sh = 1.0 + 0.015 * cmp * t;
    let rt = -(2.0 * dtheta).to_radians().sin() * rc;
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh)).sqrt()
}

pub fn mean_lab(samples: impl Iterator<Item = [f32; 3]>) -> Option<[f64; 3]> {
    let (mut s, mut n) = ([0.0; 3], 0usize);
    for c in samples {
        let l = lab(c);
        for k in 0..3 {
            s[k] += l[k];
        }
        n += 1;
    }
    (n > 0).then(|| s.map(|x| x / n as f64))
}

fn mul(c: [f32; 3], g: [f32; 3]) -> [f32; 3] {
    [c[0] * g[0], c[1] * g[1], c[2] * g[2]]
}

fn ratio_fit(head: [f64; 3], body: &[[f32; 3]], start: [f32; 3]) -> [f32; 3] {
    let target = linear_of(head);
    let mut g = start;
    for _ in 0..8 {
        let Some(now) = mean_lab(body.iter().map(|&c| mul(c, g))) else { return g };
        let at = linear_of(now);
        g = [0, 1, 2].map(|k| (g[k] * target[k].max(1e-5) / at[k].max(1e-5)).clamp(0.2, 5.0));
    }
    g
}

#[derive(Clone, Debug, Serialize)]
pub struct SeamFit {
    pub gain: [f32; 3],
    pub sectors: Vec<[f32; 3]>,
    pub period: f64,
    pub band_mm: f32,
    pub fade_mm: f32,
}

impl SeamFit {
    pub fn identity(period: f64) -> SeamFit {
        SeamFit { gain: [1.0; 3], sectors: vec![[1.0; 3]; SECTORS], period, band_mm: BAND_MM, fade_mm: FADE_MM }
    }

    fn sector_of(&self, param: f64) -> usize {
        ((param.rem_euclid(self.period) / self.period * self.sectors.len() as f64) as usize).min(self.sectors.len() - 1)
    }

    pub fn local(&self, param: f64) -> [f32; 3] {
        let s = self.sectors.len();
        let x = param.rem_euclid(self.period) / self.period * s as f64 - 0.5;
        let i = x.floor();
        let f = (x - i) as f32;
        let (a, b) = (self.sectors[(i as i64).rem_euclid(s as i64) as usize], self.sectors[((i as i64) + 1).rem_euclid(s as i64) as usize]);
        [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * f)
    }

    pub fn gain_at(&self, near: Option<Near>) -> [f32; 3] {
        match near {
            Some(n) => {
                let w = 1.0 - smoothstep(0.0, self.fade_mm, n.mm);
                let l = self.local(n.param);
                [0, 1, 2].map(|k| self.gain[k] * (1.0 + (l[k] - 1.0) * w))
            }
            None => self.gain,
        }
    }
}

pub type Sample = (f64, [f32; 3]);

pub fn below_ring(near: Option<Near>) -> f32 {
    near.map_or(1.0, |n| smoothstep(0.0, FADE_MM, n.mm))
}

pub fn fit(head: &[Sample], body: &[Sample], period: f64) -> Option<SeamFit> {
    let head_mean = mean_lab(head.iter().map(|s| s.1))?;
    let body_colours: Vec<[f32; 3]> = body.iter().map(|s| s.1).collect();
    if body_colours.is_empty() {
        return None;
    }
    let gain = ratio_fit(head_mean, &body_colours, [1.0; 3]);
    Some(fit_sectors(head, body, period, gain, 4))
}

pub fn fit_with_gain(head: &[Sample], body: &[Sample], period: f64, gain: [f32; 3]) -> Option<SeamFit> {
    (!head.is_empty() && !body.is_empty()).then(|| fit_sectors(head, body, period, gain, 16))
}

fn fit_sectors(head: &[Sample], body: &[Sample], period: f64, gain: [f32; 3], rounds: usize) -> SeamFit {
    let mut fit = SeamFit { gain, ..SeamFit::identity(period) };
    let mut raw = [[1.0f32; 3]; SECTORS];
    for (s, slot) in raw.iter_mut().enumerate() {
        let hs: Vec<[f32; 3]> = head.iter().filter(|x| fit.sector_of(x.0) == s).map(|x| x.1).collect();
        let bs: Vec<[f32; 3]> = body.iter().filter(|x| fit.sector_of(x.0) == s).map(|x| mul(x.1, gain)).collect();
        if hs.len() < MIN_SECTOR_SAMPLES || bs.len() < MIN_SECTOR_SAMPLES {
            continue;
        }
        let Some(h) = mean_lab(hs.into_iter()) else { continue };
        *slot = ratio_fit(h, &bs, [1.0; 3]).map(|x| x.clamp(0.5, 2.0));
    }
    fit.sectors = (0..SECTORS).map(|s| [0, 1, 2].map(|k| 0.25 * raw[(s + SECTORS - 1) % SECTORS][k] + 0.5 * raw[s][k] + 0.25 * raw[(s + 1) % SECTORS][k])).collect();
    for _ in 0..rounds {
        let corrected: Vec<Sample> = body.iter().map(|&(p, c)| (p, mul(c, fit.gain_at(Some(Near { param: p, mm: 0.0 }))))).collect();
        let mut next = fit.sectors.clone();
        for (s, slot) in next.iter_mut().enumerate() {
            let hs: Vec<[f32; 3]> = head.iter().filter(|x| fit.sector_of(x.0) == s).map(|x| x.1).collect();
            let bs: Vec<[f32; 3]> = corrected.iter().filter(|x| fit.sector_of(x.0) == s).map(|x| x.1).collect();
            if hs.len() < MIN_SECTOR_SAMPLES || bs.len() < MIN_SECTOR_SAMPLES {
                continue;
            }
            let (Some(h), Some(b)) = (mean_lab(hs.into_iter()), mean_lab(bs.into_iter())) else { continue };
            let (th, tb) = (linear_of(h), linear_of(b));
            *slot = [0, 1, 2].map(|k| (slot[k] * (th[k].max(1e-5) / tb[k].max(1e-5)).powf(0.5)).clamp(0.5, 2.0));
        }
        fit.sectors = next;
    }
    fit
}

#[derive(Clone, Debug, Serialize)]
pub struct SideMean {
    pub lab: [f64; 3],
    pub srgb8: [u8; 3],
    pub samples: usize,
}

pub fn side_mean(samples: &[Sample]) -> Option<SideMean> {
    let lab = mean_lab(samples.iter().map(|s| s.1))?;
    Some(SideMean { lab, srgb8: linear_srgb8(linear_of(lab)), samples: samples.len() })
}

pub fn sector_delta(head: &[Sample], body: &[Sample], period: f64) -> Vec<Option<f64>> {
    let of = |param: f64| ((param.rem_euclid(period) / period * SECTORS as f64) as usize).min(SECTORS - 1);
    (0..SECTORS)
        .map(|s| {
            let h: Vec<[f32; 3]> = head.iter().filter(|x| of(x.0) == s).map(|x| x.1).collect();
            let b: Vec<[f32; 3]> = body.iter().filter(|x| of(x.0) == s).map(|x| x.1).collect();
            if h.len() < MIN_SECTOR_SAMPLES || b.len() < MIN_SECTOR_SAMPLES {
                return None;
            }
            Some(delta_e2000(mean_lab(h.into_iter())?, mean_lab(b.into_iter())?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lab_round_trips_and_white_is_l100() {
        let w = lab([1.0, 1.0, 1.0]);
        assert!((w[0] - 100.0).abs() < 0.01 && w[1].abs() < 0.05 && w[2].abs() < 0.05, "{w:?}");
        for c in [[0.2f32, 0.1, 0.05], [0.6, 0.4, 0.3], [0.02, 0.015, 0.01]] {
            let back = linear_of(lab(c));
            assert!((0..3).all(|k| (back[k] - c[k]).abs() < 1e-4), "{c:?} -> {back:?}");
        }
    }

    #[test]
    fn delta_e2000_matches_sharma_reference_pairs() {
        let pairs = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, 3.1571, -77.2803], [50.0, 0.0, -82.7485], 2.8615),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            ([60.2574, -34.0099, 36.2677], [60.4626, -34.1751, 39.4387], 1.2644),
            ([22.7233, 20.0904, -46.6940], [23.0331, 14.9730, -42.5619], 2.0373),
        ];
        for (a, b, want) in pairs {
            let got = delta_e2000(a, b);
            assert!((got - want).abs() < 1e-3, "{a:?} {b:?}: {got} want {want}");
        }
    }

    #[test]
    fn the_fit_closes_a_global_and_a_sector_difference() {
        let period = 4.0;
        let mut head = Vec::new();
        let mut body = Vec::new();
        for i in 0..4000 {
            let p = i as f64 / 4000.0 * period;
            let tint = if p < 1.0 { [0.8, 0.75, 0.7] } else { [1.0, 1.0, 1.0] };
            let base = [0.30 + 0.02 * ((i % 7) as f32 / 7.0), 0.20, 0.15];
            head.push((p, [base[0] * 0.9 * tint[0], base[1] * 0.85 * tint[1], base[2] * 0.8 * tint[2]]));
            body.push((p, base));
        }
        let before = delta_e2000(mean_lab(head.iter().map(|s| s.1)).unwrap(), mean_lab(body.iter().map(|s| s.1)).unwrap());
        let fit = fit(&head, &body, period).unwrap();
        let after: Vec<Sample> = body.iter().map(|&(p, c)| (p, mul(c, fit.gain_at(Some(Near { param: p, mm: 1.0 }))))).collect();
        let de = delta_e2000(mean_lab(head.iter().map(|s| s.1)).unwrap(), mean_lab(after.iter().map(|s| s.1)).unwrap());
        assert!(before > 3.0 && de < 0.5, "before {before} after {de}");
        let worst = sector_delta(&head, &after, period).into_iter().flatten().fold(0.0, f64::max);
        assert!(worst < 2.5, "worst sector {worst}");
        let far = fit.gain_at(Some(Near { param: 0.5, mm: FADE_MM + 1.0 }));
        assert!((0..3).all(|k| (far[k] - fit.gain[k]).abs() < 1e-6), "beyond the fade only the global gain applies");
    }

    #[test]
    fn near_finds_the_distance_and_parameter_along_a_ring() {
        let uvs = vec![[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]], [[0.0, 0.0], [1.0, 1.0], [0.0, 1.0]]];
        let tris = vec![[0, 1, 2], [0, 2, 3]];
        let pos = vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 0.0, 100.0], [0.0, 0.0, 100.0]];
        let map = crate::skin_map::build(&uvs, 32, 0);
        let ring = Ring { points_mm: vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [100.0, 0.0, -50.0], [0.0, 0.0, -50.0]], params: vec![0.0, 1.0, 2.0, 3.0], period: 4.0 };
        let found = near(&map, &tris, &pos, &ring, 10.0);
        let mut hits = 0;
        for (k, n) in found.iter().enumerate() {
            let (i, j) = (k % 32, k / 32);
            let (x, z) = ((i as f32 + 0.5) / 32.0 * 100.0, (j as f32 + 0.5) / 32.0 * 100.0);
            match n {
                Some(n) => {
                    hits += 1;
                    assert!((n.mm - z).abs() < 0.05, "texel {k}: {} vs {z}", n.mm);
                    assert!((n.param - x as f64 / 100.0).abs() < 1e-3, "texel {k}: param {}", n.param);
                }
                None => assert!(z > 9.9 || map.triangle[k] == NONE, "texel {k} at z {z} missed"),
            }
        }
        assert!(hits > 60, "{hits}");
    }

    #[test]
    fn a_given_gain_is_kept_far_from_the_ring_and_the_sectors_close_the_seam() {
        let period = 4.0;
        let mut head = Vec::new();
        let mut body = Vec::new();
        for i in 0..4000 {
            let p = i as f64 / 4000.0 * period;
            let base = [0.30 + 0.02 * ((i % 7) as f32 / 7.0), 0.20, 0.15];
            head.push((p, [base[0] * 0.8, base[1] * 0.85, base[2] * 0.9]));
            body.push((p, base));
        }
        let gain = [1.3f32, 1.1, 0.9];
        let fit = fit_with_gain(&head, &body, period, gain).unwrap();
        assert_eq!(fit.gain, gain);
        let at_ring: Vec<Sample> = body.iter().map(|&(p, c)| (p, mul(c, fit.gain_at(Some(Near { param: p, mm: 0.0 }))))).collect();
        let worst = sector_delta(&head, &at_ring, period).into_iter().flatten().fold(0.0, f64::max);
        assert!(worst < 0.5, "worst sector at the ring {worst}");
        assert_eq!(fit.gain_at(Some(Near { param: 1.0, mm: FADE_MM + 1.0 })), gain);
        assert!(fit_with_gain(&[], &body, period, gain).is_none());
    }
}
