use serde::{Deserialize, Serialize};

pub const FORMAT: &str = "gazeforge.store.fabric/1";
pub const KINDS: [&str; 8] = ["plain", "twill", "denim", "knit", "felt", "linen", "canvas", "leather"];
pub const PATTERNS: [&str; 5] = ["none", "stripes", "checks", "plaid", "camo"];
pub const MODES: [&str; 2] = ["replace", "multiply"];
const CAMO_SHARES: [f32; 3] = [0.28, 0.20, 0.08];
pub const SIZES: [usize; 6] = [64, 128, 256, 512, 1024, 2048];

fn d_colour() -> [f64; 3] {
    [0.5, 0.5, 0.5]
}
fn d_pattern() -> String {
    "none".into()
}
fn d_pattern_mm() -> f64 {
    10.0
}
fn d_seed() -> u64 {
    1
}
fn d_size() -> usize {
    512
}
fn d_tile() -> f64 {
    100.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    pub kind: String,
    #[serde(default = "d_colour")]
    pub colour: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour2: Option<[f64; 3]>,
    #[serde(default = "d_pattern")]
    pub pattern: String,
    #[serde(default = "d_pattern_mm")]
    pub pattern_mm: f64,
    #[serde(default)]
    pub patches: u32,
    #[serde(default)]
    pub wear: f64,
    #[serde(default)]
    pub dirt: f64,
    #[serde(default = "d_seed")]
    pub seed: u64,
    #[serde(default = "d_size")]
    pub size: usize,
    #[serde(default = "d_tile")]
    pub tile_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_mm: Option<f64>,
}

struct Kind {
    pitch_mm: f64,
    height_mm: f32,
    period: usize,
    colour2: Option<[f64; 3]>,
}

fn kind_of(name: &str) -> Kind {
    match name {
        "twill" => Kind { pitch_mm: 1.2, height_mm: 0.15, period: 3, colour2: None },
        "denim" => Kind { pitch_mm: 1.0, height_mm: 0.18, period: 4, colour2: Some([0.45, 0.42, 0.36]) },
        "knit" => Kind { pitch_mm: 3.0, height_mm: 0.5, period: 1, colour2: None },
        "felt" => Kind { pitch_mm: 1.0, height_mm: 0.25, period: 1, colour2: None },
        "linen" => Kind { pitch_mm: 1.0, height_mm: 0.15, period: 2, colour2: None },
        "canvas" => Kind { pitch_mm: 1.6, height_mm: 0.25, period: 4, colour2: None },
        "leather" => Kind { pitch_mm: 1.2, height_mm: 0.10, period: 1, colour2: None },
        _ => Kind { pitch_mm: 1.0, height_mm: 0.12, period: 2, colour2: None },
    }
}

fn round(x: f64, per_unit: f64) -> f64 {
    let r = (x * per_unit).round() / per_unit;
    if r == 0.0 { 0.0 } else { r }
}

fn colour_ok(c: &[f64; 3]) -> bool {
    c.iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x))
}

impl Params {
    pub fn canonical(&self) -> Params {
        let c = |c: [f64; 3]| c.map(|x| round(x, 1e4));
        Params {
            colour: c(self.colour),
            colour2: self.colour2.map(c),
            pattern_mm: round(self.pattern_mm, 1e3),
            wear: round(self.wear, 1e4),
            dirt: round(self.dirt, 1e4),
            tile_mm: round(self.tile_mm, 1e3),
            thread_mm: self.thread_mm.map(|t| round(t, 1e3)),
            ..self.clone()
        }
    }

    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !KINDS.contains(&self.kind.as_str()) {
            out.push(format!("kind {:?} is not one of {KINDS:?}", self.kind));
        }
        if !PATTERNS.contains(&self.pattern.as_str()) {
            out.push(format!("pattern {:?} is not one of {PATTERNS:?}", self.pattern));
        }
        if !colour_ok(&self.colour) {
            out.push(format!("colour {:?} is not three linear values from 0 to 1", self.colour));
        }
        if let Some(c) = &self.colour2
            && !colour_ok(c)
        {
            out.push(format!("colour2 {c:?} is not three linear values from 0 to 1"));
        }
        if !(self.tile_mm.is_finite() && (10.0..=1000.0).contains(&self.tile_mm)) {
            out.push(format!("tile_mm {} is not from 10 to 1000", self.tile_mm));
        }
        if !(self.pattern_mm.is_finite() && self.pattern_mm >= 1.0 && self.pattern_mm <= self.tile_mm.max(1.0)) {
            out.push(format!("pattern_mm {} is not from 1 to the tile ({} mm)", self.pattern_mm, self.tile_mm));
        }
        if self.patches == 1 || self.patches > 12 {
            out.push(format!("patches {} is not 0 (none) or from 2 to 12", self.patches));
        }
        for (k, v) in [("wear", self.wear), ("dirt", self.dirt)] {
            if !(v.is_finite() && (0.0..=1.0).contains(&v)) {
                out.push(format!("{k} {v} is not from 0 to 1"));
            }
        }
        if !SIZES.contains(&self.size) {
            out.push(format!("size {} is not one of {SIZES:?}", self.size));
        }
        if let Some(t) = self.thread_mm
            && !(t.is_finite() && (0.3..=20.0).contains(&t))
        {
            out.push(format!("thread_mm {t} is not from 0.3 to 20"));
        }
        out
    }

    pub fn threads(&self) -> usize {
        let k = kind_of(&self.kind);
        let pitch = self.thread_mm.unwrap_or(k.pitch_mm);
        let m = k.period.max(1);
        (((self.tile_mm / pitch) / m as f64).round() as usize * m).max(4 * m)
    }

    pub fn pitch_mm(&self) -> f64 {
        self.tile_mm / self.threads() as f64
    }

    pub fn repeats_per_m(&self) -> f64 {
        1000.0 / self.tile_mm
    }
}

pub struct Fabric {
    pub size: usize,
    pub albedo: Vec<u8>,
    pub normal: Vec<u8>,
    pub mean_linear: [f64; 3],
    pub seams: [Seam; 2],
}

fn mix(a: u64) -> u64 {
    let mut z = a.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn hash(seed: u64, a: i64, b: i64, c: i64) -> u64 {
    mix(mix(mix(mix(seed) ^ a as u64) ^ b as u64) ^ c as u64)
}

fn unit(h: u64) -> f32 {
    (h >> 40) as f32 / (1u64 << 24) as f32
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn wrap(i: i64, n: i64) -> i64 {
    i.rem_euclid(n)
}

fn vnoise(s: f32, t: f32, px: u32, py: u32, seed: u64) -> f32 {
    let (x, y) = (s * px as f32, t * py as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(x - x0), smooth(y - y0));
    let (i, j) = (x0 as i64, y0 as i64);
    let v = |a: i64, b: i64| unit(hash(seed, wrap(a, px as i64), wrap(b, py as i64), 7));
    let top = v(i, j) + (v(i + 1, j) - v(i, j)) * fx;
    let bottom = v(i, j + 1) + (v(i + 1, j + 1) - v(i, j + 1)) * fx;
    top + (bottom - top) * fy
}

fn fbm(s: f32, t: f32, base: u32, octaves: u32, seed: u64) -> f32 {
    let (mut sum, mut amp, mut norm, mut p) = (0.0, 1.0, 0.0, base.max(1));
    for o in 0..octaves {
        sum += amp * vnoise(s, t, p, p, seed.wrapping_add(o as u64 * 977));
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / norm
}

fn camo_fields(s: f32, t: f32, cells: u32, seed: u64) -> [f32; 3] {
    [fbm(s, t, cells, 4, seed ^ 0xC1), fbm(s, t, cells, 4, seed ^ 0xC2), fbm(s, t, cells * 3, 4, seed ^ 0xC3)]
}

fn camo_levels(cells: u32, seed: u64) -> [f32; 3] {
    const N: usize = 96;
    let mut f: [Vec<f32>; 3] = [Vec::with_capacity(N * N), Vec::with_capacity(N * N), Vec::with_capacity(N * N)];
    for y in 0..N {
        for x in 0..N {
            let v = camo_fields((x as f32 + 0.5) / N as f32, (y as f32 + 0.5) / N as f32, cells, seed);
            for k in 0..3 {
                f[k].push(v[k]);
            }
        }
    }
    let quantile = |v: &mut Vec<f32>, q: f32| {
        v.sort_by(f32::total_cmp);
        v[((v.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize]
    };
    let [s1, s2, s3] = CAMO_SHARES;
    let l3 = quantile(&mut f[2], 1.0 - s3);
    let l2 = quantile(&mut f[1], 1.0 - s2 / (1.0 - s3));
    let l1 = quantile(&mut f[0], 1.0 - s1 / (1.0 - s3 - s2));
    [l1, l2, l3]
}

fn camo_class(s: f32, t: f32, cells: u32, seed: u64, levels: [f32; 3]) -> usize {
    let f = camo_fields(s, t, cells, seed);
    if f[2] > levels[2] {
        3
    } else if f[1] > levels[1] {
        2
    } else if f[0] > levels[0] {
        1
    } else {
        0
    }
}

fn profile(x: f32) -> f32 {
    if x.abs() < 1.0 { (1.0 - x * x).sqrt() } else { 0.0 }
}

type Rgb = [f32; 3];

fn mul(a: Rgb, k: f32) -> Rgb {
    a.map(|x| x * k)
}

fn lerp(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

struct Patch {
    rows: Vec<f32>,
    cols: Vec<Vec<f32>>,
    shift: Vec<f32>,
    offset: f32,
}

fn bounds(n: usize, seed: u64, salt: i64) -> Vec<f32> {
    let w: Vec<f32> = (0..n).map(|k| 0.7 + 0.6 * unit(hash(seed, salt, k as i64, 31))).collect();
    let total: f32 = w.iter().sum();
    let mut acc = 0.0;
    let mut out = vec![0.0];
    for x in &w {
        acc += x / total;
        out.push(acc);
    }
    *out.last_mut().unwrap() = 1.0;
    out
}

impl Patch {
    fn new(count: u32, seed: u64) -> Option<Patch> {
        if count < 2 {
            return None;
        }
        let rows = ((count as f32).sqrt().round() as usize).max(1);
        let per = (count as usize).div_ceil(rows);
        let mut cols = Vec::new();
        let mut left = count as usize;
        for r in 0..rows {
            let here = if r + 1 == rows { left.max(1) } else { per.min(left).max(1) };
            left = left.saturating_sub(here);
            cols.push(bounds(here, seed, 100 + r as i64));
        }
        let shift = (0..rows).map(|r| unit(hash(seed, 200, r as i64, 5))).collect();
        Some(Patch { rows: bounds(rows, seed, 99), cols, shift, offset: unit(hash(seed, 300, 0, 0)) })
    }

    fn locate(&self, s: f32, t: f32, tile_mm: f32) -> (usize, usize, f32, bool, f32) {
        let y = (t + self.offset).fract();
        let r = self.rows.windows(2).position(|w| y < w[1]).unwrap_or(self.rows.len() - 2);
        let x = (s + self.shift[r]).fract();
        let cb = &self.cols[r];
        let c = cb.windows(2).position(|w| x < w[1]).unwrap_or(cb.len() - 2);
        let dy = (y - self.rows[r]).min(self.rows[r + 1] - y) * tile_mm;
        let dx = if cb.len() > 2 { (x - cb[c]).min(cb[c + 1] - x) * tile_mm } else { f32::INFINITY };
        if dx < dy { (r, c, dx, true, t) } else { (r, c, dy, false, s) }
    }
}

struct Ctx {
    kind: String,
    threads: usize,
    tile_mm: f32,
    colour: Rgb,
    colour2: Rgb,
    has2: bool,
    pattern: String,
    pattern_repeats: f32,
    seed: u64,
    patch: Option<Patch>,
    stitch: Rgb,
    camo_levels: [f32; 3],
}

impl Ctx {
    fn sett(&self, pos: f32) -> Rgb {
        const BANDS: [(f32, usize); 6] = [(4.0, 0), (1.0, 1), (1.0, 0), (3.0, 2), (1.0, 3), (2.0, 2)];
        let x = (pos * self.pattern_repeats).fract() * 12.0;
        let mut acc = 0.0;
        let mut which = 0;
        for (w, k) in BANDS {
            acc += w;
            if x < acc {
                which = k;
                break;
            }
        }
        match which {
            0 => self.colour,
            1 => self.colour2,
            2 => mul(self.colour, 0.3),
            _ => lerp(self.colour2, [1.0; 3], 0.5),
        }
    }

    fn camo(&self, s: f32, t: f32) -> Rgb {
        match camo_class(s, t, self.pattern_repeats.max(1.0) as u32, self.seed, self.camo_levels) {
            3 => mul(self.colour, 0.22),
            2 => lerp(self.colour2, [0.0; 3], 0.55),
            1 => self.colour2,
            _ => self.colour,
        }
    }

    fn band(&self, pos: f32) -> bool {
        (pos * self.pattern_repeats * 2.0).floor() as i64 % 2 == 1
    }

    fn thread_colour(&self, along_warp: bool, pos: f32) -> Rgb {
        match self.pattern.as_str() {
            "stripes" if along_warp => if self.band(pos) { self.colour2 } else { self.colour },
            "stripes" => self.colour,
            "checks" => if self.band(pos) { self.colour2 } else { self.colour },
            "plaid" => self.sett(pos),
            _ if along_warp || !self.has2 => self.colour,
            _ => self.colour2,
        }
    }

    fn print_colour(&self, s: f32, t: f32) -> Rgb {
        match self.pattern.as_str() {
            "stripes" => if self.band(t) { self.colour2 } else { self.colour },
            "checks" => match (self.band(s), self.band(t)) {
                (true, true) => self.colour2,
                (false, false) => self.colour,
                _ => lerp(self.colour, self.colour2, 0.5),
            },
            "plaid" => lerp(self.sett(s), self.sett(t), 0.5),
            "camo" => self.camo(s, t),
            _ => self.colour,
        }
    }

    fn woven(&self, s: f32, t: f32) -> (Rgb, f32) {
        let n = self.threads as i64;
        let (u, v) = (s * n as f32, t * n as f32);
        let (i, j) = (wrap(u.floor() as i64, n), wrap(v.floor() as i64, n));
        let (fu, fv) = (u - u.floor(), v - v.floor());
        let up = match self.kind.as_str() {
            "twill" => wrap(i - j, 3) < 2,
            "denim" => wrap(i - j, 4) < 3,
            "canvas" => (i / 2 + j / 2) % 2 == 0,
            _ => (i + j) % 2 == 0,
        };
        let (wide, slub) = match self.kind.as_str() {
            "canvas" => (0.94, 0.0),
            "linen" => (0.80, 0.45),
            "denim" => (0.92, 0.12),
            _ => (0.86, 0.06),
        };
        let thick = |k: i64, along: f32, salt: u64| 1.0 + slub * (vnoise(along, 0.0, 7, 1, self.seed ^ hash(salt, k, 0, 1)) - 0.5) * 2.0;
        let ww = wide * thick(i, t, 11);
        let wf = if self.kind == "denim" { 0.62 } else { wide } * thick(j, s, 13);
        let hw = profile((2.0 * fu - 1.0) / ww) * (0.82 + 0.18 * (std::f32::consts::PI * fv).sin());
        let hf = profile((2.0 * fv - 1.0) / wf) * (0.82 + 0.18 * (std::f32::consts::PI * fu).sin());
        let tone = |k: i64, salt: i64| if self.kind == "linen" { 0.93 + 0.14 * unit(hash(self.seed, k, salt, 3)) } else { 1.0 };
        let (warp_c, weft_c) = if self.pattern == "camo" {
            let c = self.camo(s, t);
            (c, c)
        } else {
            (self.thread_colour(true, (i as f32 + 0.5) / n as f32), self.thread_colour(false, (j as f32 + 0.5) / n as f32))
        };
        let warp = mul(warp_c, tone(i, 1));
        let weft = mul(weft_c, tone(j, 2));
        let fib_warp = vnoise(s, t, (n * 2) as u32, (n * 8) as u32, self.seed ^ 0x51);
        let fib_weft = vnoise(s, t, (n * 8) as u32, (n * 2) as u32, self.seed ^ 0x52);
        let (h, c, f) = match (up, hw > 0.0, hf > 0.0) {
            (true, true, _) => (0.45 + 0.55 * hw, warp, fib_warp),
            (true, false, _) => (0.4 * hf, weft, fib_weft),
            (false, _, true) => (0.45 + 0.55 * hf, weft, fib_weft),
            (false, _, false) => (0.4 * hw, warp, fib_warp),
        };
        (mul(c, (0.62 + 0.38 * h) * (0.93 + 0.14 * f)), h)
    }

    fn knit(&self, s: f32, t: f32) -> (Rgb, f32) {
        let cx = self.threads.max(4);
        let cy = ((cx as f32 * 1.25).round() as usize).max(4);
        let (x, y) = (s * cx as f32, t * cy as f32);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let dx = (fx - 0.5).abs();
        let c = 0.08 + 0.26 * (1.0 - fy);
        let leg = profile((dx - c) / 0.16);
        let ply = 0.84 + 0.16 * ((fy * 3.0 + dx * 2.0) * std::f32::consts::TAU).sin();
        let h = 0.15 + 0.85 * leg * ply;
        let row = (y.floor() + 0.5) / cy as f32;
        let col = (x.floor() + 0.5) / cx as f32;
        let base = match self.pattern.as_str() {
            "stripes" => if self.band(row) { self.colour2 } else { self.colour },
            _ => self.print_colour(col, row),
        };
        let heather = vnoise(s, t, (cx * 6) as u32, (cy * 6) as u32, self.seed ^ 0x61);
        (mul(base, (0.55 + 0.45 * h) * (0.9 + 0.2 * heather)), h)
    }

    fn felt(&self, s: f32, t: f32) -> (Rgb, f32) {
        let base = (self.tile_mm / 2.0).round().max(4.0) as u32;
        let h = fbm(s, t, base, 4, self.seed ^ 0x71);
        let fleck = vnoise(s, t, base * 8, base * 8, self.seed ^ 0x72);
        (mul(self.print_colour(s, t), 0.8 + 0.3 * h + 0.1 * (fleck - 0.5)), h)
    }

    fn leather(&self, s: f32, t: f32) -> (Rgb, f32) {
        let g = self.threads as i64;
        let (x, y) = (s * g as f32, t * g as f32);
        let (ci, cj) = (x.floor() as i64, y.floor() as i64);
        let (mut f1, mut f2) = (f32::MAX, f32::MAX);
        for dj in -1..=1 {
            for di in -1..=1 {
                let (a, b) = (ci + di, cj + dj);
                let h = hash(self.seed, wrap(a, g), wrap(b, g), 41);
                let px = a as f32 + 0.15 + 0.7 * unit(h);
                let py = b as f32 + 0.15 + 0.7 * unit(mix(h));
                let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
                if d < f1 {
                    f2 = f1;
                    f1 = d;
                } else if d < f2 {
                    f2 = d;
                }
            }
        }
        let crease = 1.0 - smooth(((f2 - f1) / 0.22).clamp(0.0, 1.0));
        let pores = vnoise(s, t, (g * 5) as u32, (g * 5) as u32, self.seed ^ 0x81);
        let h = (1.0 - 0.85 * crease) * (0.92 + 0.08 * pores);
        let mottle = fbm(s, t, 3, 3, self.seed ^ 0x82);
        (mul(self.print_colour(s, t), (0.78 + 0.22 * h) * (0.88 + 0.24 * mottle)), h)
    }

    fn pixel(&self, s: f32, t: f32, wear: f32, dirt: f32) -> (Rgb, f32) {
        let mut tone = [1.0f32; 3];
        let mut seam: Option<(f32, f32)> = None;
        let (mut ss, mut tt) = (s, t);
        if let Some(p) = &self.patch {
            let (r, c, d, _, along) = p.locate(s, t, self.tile_mm);
            let h = hash(self.seed, r as i64, c as i64, 57);
            if self.has2 && h.is_multiple_of(3) {
                tone = [0, 1, 2].map(|k| (self.colour2[k] / self.colour[k].max(0.02)).min(8.0));
            } else {
                let v = 0.72 + 0.5 * unit(h);
                let a = 0.24 * (unit(mix(h)) - 0.5);
                tone = [v * (1.0 + a), v, v * (1.0 - a)];
            }
            if (h >> 8) % 2 == 1 && matches!(self.kind.as_str(), "plain" | "twill" | "denim" | "linen" | "canvas") {
                (ss, tt) = (t, s);
            }
            seam = Some((d, along));
        }
        let (mut c, mut h) = match self.kind.as_str() {
            "knit" => self.knit(ss, tt),
            "felt" => self.felt(ss, tt),
            "leather" => self.leather(ss, tt),
            _ => self.woven(ss, tt),
        };
        c = [0, 1, 2].map(|k| (c[k] * tone[k]).min(1.0));
        if let Some((d, along)) = seam {
            h = h * (1.0 - 0.7 * (-(d / 0.5).powi(2)).exp()) + 0.3 * (-((d - 1.4) / 0.7).powi(2)).exp();
            c = mul(c, 1.0 - 0.45 * (-(d / 0.45).powi(2)).exp());
            if (2.0..3.0).contains(&d) && (along * (self.tile_mm / 4.0).round().max(1.0)).fract() < 0.6 {
                let k = 1.0 - ((d - 2.5) / 0.5).abs();
                c = lerp(c, self.stitch, k.clamp(0.0, 1.0));
                h = h.max(0.7 + 0.3 * k);
            }
        }
        if wear > 0.0 {
            let n = fbm(s, t, 4, 3, self.seed ^ 0x91);
            let f = wear * smooth(((n - 0.35) / 0.4).clamp(0.0, 1.0));
            let grey = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
            let faded = lerp(c, [grey * 1.4 + 0.08; 3], 0.55);
            c = lerp(c, faded.map(|x| x.min(1.0)), f);
            if h > 0.75 {
                c = lerp(c, [0.82, 0.80, 0.76], (wear * 0.4 * (h - 0.75) / 0.25 * n).clamp(0.0, 1.0));
            }
            h *= 1.0 - 0.3 * f;
        }
        if dirt > 0.0 {
            let n = fbm(s, t, 3, 4, self.seed ^ 0xA1);
            let d = (dirt * smooth(((n - 0.3) / 0.5).clamp(0.0, 1.0)) + dirt * 0.35 * (1.0 - h)).clamp(0.0, 1.0);
            c = lerp(c, [c[0] * 0.45, c[1] * 0.37, c[2] * 0.28], d);
        }
        (c, h.clamp(0.0, 1.0))
    }

    fn fibres(&self, size: usize, shift: (f32, f32), heights: &mut [f32], colours: &mut [Rgb]) {
        let count = size * size / 24;
        let texel_mm = self.tile_mm / size as f32;
        for k in 0..count {
            let h = hash(self.seed, k as i64, 0, 0xF1);
            let (x0, y0) = ((unit(h) - shift.0) * size as f32, (unit(mix(h)) - shift.1) * size as f32);
            let angle = unit(mix(mix(h))) * std::f32::consts::TAU;
            let len = (1.0 + 2.0 * unit(hash(self.seed, k as i64, 1, 0xF2))) / texel_mm;
            let tint = if self.has2 && unit(hash(self.seed, k as i64, 2, 0xF3)) < 0.2 { Some(self.colour2) } else { None };
            let shade = 0.85 + 0.3 * unit(hash(self.seed, k as i64, 3, 0xF4));
            let steps = len.ceil().max(1.0) as usize;
            for st in 0..steps {
                let f = st as f32 / steps as f32;
                let (x, y) = (x0 + angle.cos() * len * f, y0 + angle.sin() * len * f);
                let at = wrap(y.floor() as i64, size as i64) as usize * size + wrap(x.floor() as i64, size as i64) as usize;
                heights[at] = (heights[at] + 0.25).min(1.0);
                colours[at] = match tint {
                    Some(c) => lerp(colours[at], c, 0.6),
                    None => mul(colours[at], shade).map(|x| x.min(1.0)),
                };
            }
        }
    }
}

pub fn to_srgb_u8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

pub fn to_linear(u: u8) -> f32 {
    let c = u as f32 / 255.0;
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn rows_parallel<T: Send>(size: usize, row: impl Fn(usize) -> Vec<T> + Sync + Send) -> Vec<T> {
    gf_geom::map_range(size, row).into_iter().flatten().collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Seam {
    pub wrap_step: f64,
    pub inner_mean: f64,
    pub inner_p95: f64,
    pub rank: f64,
}

pub fn seams(size: usize, values: &[f32]) -> [Seam; 2] {
    let at = |x: usize, y: usize| values[y * size + x] as f64;
    let axis = |step: &dyn Fn(usize) -> f64| {
        let wrap = step(size - 1);
        let mut inner: Vec<f64> = (0..size - 1).map(step).collect();
        inner.sort_by(f64::total_cmp);
        let below = inner.iter().filter(|s| **s < wrap).count();
        let mean = inner.iter().sum::<f64>() / inner.len() as f64;
        Seam { wrap_step: wrap, inner_mean: mean, inner_p95: inner[(inner.len() * 95 / 100).min(inner.len() - 1)], rank: below as f64 / inner.len() as f64 }
    };
    let across = |m: usize| (0..size).map(|k| (at((m + 1) % size, k) - at(m, k)).abs()).sum::<f64>() / size as f64;
    let down = |m: usize| (0..size).map(|k| (at(k, (m + 1) % size) - at(k, m)).abs()).sum::<f64>() / size as f64;
    [axis(&across), axis(&down)]
}

pub fn generate(p: &Params) -> Result<Fabric, String> {
    generate_at(p, (0.0, 0.0))
}

fn generate_at(p: &Params, shift: (f32, f32)) -> Result<Fabric, String> {
    let problems = p.problems();
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let kind = kind_of(&p.kind);
    let colour = p.colour.map(|x| x as f32);
    let second = p.colour2.or(kind.colour2);
    let colour2 = second.map_or_else(|| lerp(colour, [1.0; 3], 0.6), |c| c.map(|x| x as f32));
    let repeats = |period_mm: f64| (p.tile_mm / period_mm).round().max(1.0) as f32;
    let ctx = Ctx {
        kind: p.kind.clone(),
        threads: p.threads(),
        tile_mm: p.tile_mm as f32,
        colour,
        colour2,
        has2: second.is_some(),
        pattern: p.pattern.clone(),
        pattern_repeats: match p.pattern.as_str() {
            "plaid" => repeats(6.0 * p.pattern_mm),
            "camo" => repeats(p.pattern_mm),
            _ => repeats(2.0 * p.pattern_mm),
        },
        seed: p.seed,
        patch: Patch::new(p.patches, p.seed ^ 0xB1),
        stitch: second.map_or([0.82, 0.78, 0.68], |_| lerp(colour2, [1.0; 3], 0.3)),
        camo_levels: if p.pattern == "camo" { camo_levels(repeats(p.pattern_mm) as u32, p.seed) } else { [0.0; 3] },
    };
    let n = p.size;
    let (wear, dirt) = (p.wear as f32, p.dirt as f32);
    let (ox, oy) = (unit(hash(p.seed, 1, 2, 3)) + shift.0, unit(hash(p.seed, 4, 5, 6)) + shift.1);
    let px: Vec<(Rgb, f32)> = rows_parallel(n, |y| (0..n).map(|x| ctx.pixel((x as f32 + 0.5) / n as f32 + ox, (y as f32 + 0.5) / n as f32 + oy, wear, dirt)).collect());
    let (mut colours, mut heights): (Vec<Rgb>, Vec<f32>) = px.into_iter().unzip();
    if p.kind == "felt" {
        ctx.fibres(n, shift, &mut heights, &mut colours);
    }
    let texel_mm = (p.tile_mm / n as f64) as f32;
    let amp = kind.height_mm;
    let h = |x: i64, y: i64| heights[wrap(y, n as i64) as usize * n + wrap(x, n as i64) as usize];
    let mut normal = vec![0u8; n * n * 4];
    for y in 0..n as i64 {
        for x in 0..n as i64 {
            let gx = (h(x + 1, y) - h(x - 1, y)) * amp / (2.0 * texel_mm);
            let gy = (h(x, y + 1) - h(x, y - 1)) * amp / (2.0 * texel_mm);
            let v = [-gx, gy, 1.0];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let at = (y as usize * n + x as usize) * 4;
            for k in 0..3 {
                normal[at + k] = ((v[k] / l * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            normal[at + 3] = 255;
        }
    }
    let mut albedo = vec![0u8; n * n * 4];
    let mut mean = [0.0f64; 3];
    for (k, c) in colours.iter().enumerate() {
        for ch in 0..3 {
            albedo[k * 4 + ch] = to_srgb_u8(c[ch]);
            mean[ch] += c[ch].clamp(0.0, 1.0) as f64;
        }
        albedo[k * 4 + 3] = 255;
    }
    let luminance: Vec<f32> = albedo.chunks_exact(4).map(|q| 0.3 * q[0] as f32 + 0.59 * q[1] as f32 + 0.11 * q[2] as f32).collect();
    Ok(Fabric { size: n, albedo, normal, mean_linear: mean.map(|m| m / (n * n) as f64), seams: seams(n, &luminance) })
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UvDensity {
    pub per_m: f64,
    pub p10: f64,
    pub p90: f64,
}

pub fn uv_density(positions_m: &[[f64; 3]], triangles: &[[u32; 3]], uvs: &[[[f32; 2]; 3]]) -> Option<UvDensity> {
    let mut rows: Vec<(f64, f64)> = Vec::new();
    let (mut uv_sum, mut m_sum) = (0.0, 0.0);
    for (t, c) in triangles.iter().zip(uvs) {
        let [a, b, d] = t.map(|v| positions_m[v as usize]);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
        let cr = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let area = 0.5 * (cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]).sqrt();
        let uv = 0.5 * (((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[2][0] - c[0][0]) * (c[1][1] - c[0][1])) as f64).abs();
        if area > 1e-12 && uv > 1e-14 {
            uv_sum += uv;
            m_sum += area;
            rows.push(((uv / area).sqrt(), area));
        }
    }
    if rows.is_empty() || m_sum <= 0.0 {
        return None;
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let quantile = |q: f64| {
        let mut acc = 0.0;
        for (d, a) in &rows {
            acc += a;
            if acc >= q * m_sum {
                return *d;
            }
        }
        rows.last().map_or(0.0, |r| r.0)
    };
    let r = |x: f64| (x * 1e4).round() / 1e4;
    Some(UvDensity { per_m: r((uv_sum / m_sum).sqrt()), p10: r(quantile(0.1)), p90: r(quantile(0.9)) })
}

pub struct Islands {
    pub of_triangle: Vec<u32>,
    pub per_m: Vec<f64>,
}

pub fn islands(positions_m: &[[f64; 3]], triangles: &[[u32; 3]], uv_index: &[[u32; 3]], uvs: &[[[f32; 2]; 3]]) -> Islands {
    let n = uv_index.iter().flatten().map(|&i| i as usize + 1).max().unwrap_or(0);
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for t in uv_index {
        let a = find(&mut parent, t[0] as usize);
        for &v in &t[1..] {
            let b = find(&mut parent, v as usize);
            parent[b] = a;
        }
    }
    let mut id = vec![u32::MAX; n];
    let mut of_triangle = Vec::with_capacity(uv_index.len());
    let mut sums: Vec<(f64, f64)> = Vec::new();
    for (k, t) in uv_index.iter().enumerate() {
        let root = find(&mut parent, t[0] as usize);
        if id[root] == u32::MAX {
            id[root] = sums.len() as u32;
            sums.push((0.0, 0.0));
        }
        of_triangle.push(id[root]);
        let [a, b, d] = triangles[k].map(|v| positions_m[v as usize]);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
        let cr = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let c = uvs[k];
        let s = &mut sums[id[root] as usize];
        s.0 += 0.5 * (((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[2][0] - c[0][0]) * (c[1][1] - c[0][1])) as f64).abs();
        s.1 += 0.5 * (cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]).sqrt();
    }
    Islands { of_triangle, per_m: sums.iter().map(|(uv, m)| if *uv > 0.0 && *m > 0.0 { (uv / m).sqrt() } else { 0.0 }).collect() }
}

pub fn scale_map(size: usize, uvs: &[[[f32; 2]; 3]], value_of_triangle: &[f32], fallback: f32) -> Vec<f32> {
    let mut map = vec![f32::NAN; size * size];
    let s = size as f32;
    for (c, &value) in uvs.iter().zip(value_of_triangle) {
        if !(value.is_finite() && value > 0.0) {
            continue;
        }
        let p = c.map(|q| [q[0] * s, q[1] * s]);
        let lo = |k: usize| (p[0][k].min(p[1][k]).min(p[2][k]).floor() as i64 - 1).max(0);
        let hi = |k: usize| (p[0][k].max(p[1][k]).max(p[2][k]).ceil() as i64 + 1).min(size as i64 - 1);
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-12 {
            continue;
        }
        for y in lo(1)..=hi(1) {
            for x in lo(0)..=hi(0) {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w1 = ((px - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (py - p[0][1])) / area;
                let w2 = ((p[1][0] - p[0][0]) * (py - p[0][1]) - (px - p[0][0]) * (p[1][1] - p[0][1])) / area;
                let tol = 0.5 / area.abs().sqrt();
                if w1 >= -tol && w2 >= -tol && w1 + w2 <= 1.0 + tol {
                    map[y as usize * size + x as usize] = value;
                }
            }
        }
    }
    for _ in 0..8 {
        let before = map.clone();
        for y in 0..size {
            for x in 0..size {
                if !before[y * size + x].is_nan() {
                    continue;
                }
                let near = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)].into_iter().filter(|&(a, b)| a < size && b < size).map(|(a, b)| before[b * size + a]).find(|v| !v.is_nan());
                if let Some(v) = near {
                    map[y * size + x] = v;
                }
            }
        }
    }
    for v in &mut map {
        if v.is_nan() {
            *v = fallback;
        }
    }
    map
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Replace,
    Multiply,
}

pub struct Tile<'a> {
    pub size: usize,
    pub albedo: &'a [u8],
    pub normal: Option<&'a [u8]>,
}

pub struct Image<'a> {
    pub width: usize,
    pub height: usize,
    pub rgba: &'a [u8],
}

pub struct BakeInput<'a> {
    pub size: usize,
    pub garment: Option<Image<'a>>,
    pub garment_normal: Option<Image<'a>>,
    pub tint: [f32; 3],
    pub fabric: Option<(Tile<'a>, f64, Mode)>,
    pub scale_map: Option<&'a [f32]>,
}

pub struct Baked {
    pub size: usize,
    pub albedo: Vec<u8>,
    pub normal: Option<Vec<u8>>,
}

struct Pyramid {
    levels: Vec<(usize, Vec<[f32; 3]>)>,
}

impl Pyramid {
    fn new(size: usize, data: Vec<[f32; 3]>) -> Pyramid {
        let mut levels = vec![(size, data)];
        while levels.last().unwrap().0 > 1 {
            let (s, d) = levels.last().unwrap();
            let h = s / 2;
            let mut next = vec![[0.0; 3]; h * h];
            for y in 0..h {
                for x in 0..h {
                    let at = |xx: usize, yy: usize| d[yy * s + xx];
                    let q = [at(2 * x, 2 * y), at(2 * x + 1, 2 * y), at(2 * x, 2 * y + 1), at(2 * x + 1, 2 * y + 1)];
                    next[y * h + x] = [0, 1, 2].map(|k| (q[0][k] + q[1][k] + q[2][k] + q[3][k]) * 0.25);
                }
            }
            levels.push((h, next));
        }
        Pyramid { levels }
    }

    fn bilinear(&self, level: usize, u: f64, v: f64) -> [f32; 3] {
        let (s, d) = &self.levels[level];
        let n = *s as i64;
        let (x, y) = (u * n as f64 - 0.5, v * n as f64 - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = ((x - x0) as f32, (y - y0) as f32);
        let at = |a: i64, b: i64| d[wrap(b, n) as usize * *s + wrap(a, n) as usize];
        let (i, j) = (x0 as i64, y0 as i64);
        let top = lerp(at(i, j), at(i + 1, j), fx);
        let bottom = lerp(at(i, j + 1), at(i + 1, j + 1), fx);
        lerp(top, bottom, fy)
    }

    fn sample(&self, u: f64, v: f64, footprint: f64) -> [f32; 3] {
        let lod = footprint.max(1.0).log2().min((self.levels.len() - 1) as f64);
        let l0 = lod.floor() as usize;
        let l1 = (l0 + 1).min(self.levels.len() - 1);
        let a = self.bilinear(l0, u, v);
        if l1 == l0 {
            return a;
        }
        lerp(a, self.bilinear(l1, u, v), (lod - l0 as f64) as f32)
    }
}

fn sample_image(img: &Image, u: f64, v: f64, linear: bool) -> [f32; 4] {
    let (w, h) = (img.width as i64, img.height as i64);
    let (x, y) = (u * w as f64 - 0.5, v * h as f64 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = ((x - x0) as f32, (y - y0) as f32);
    let px = |a: i64, b: i64| {
        let at = (wrap(b, h) * w + wrap(a, w)) as usize * 4;
        let q = &img.rgba[at..at + 4];
        let c = |k: usize| if linear { to_linear(q[k]) } else { q[k] as f32 / 255.0 };
        [c(0), c(1), c(2), q[3] as f32 / 255.0]
    };
    let (i, j) = (x0 as i64, y0 as i64);
    let l4 = |a: [f32; 4], b: [f32; 4], t: f32| [0, 1, 2, 3].map(|k| a[k] + (b[k] - a[k]) * t);
    l4(l4(px(i, j), px(i + 1, j), fx), l4(px(i, j + 1), px(i + 1, j + 1), fx), fy)
}

fn decode_normal(c: [f32; 3]) -> [f32; 3] {
    c.map(|x| x * 2.0 - 1.0)
}

fn encode_normal(n: [f32; 3]) -> [u8; 3] {
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
    n.map(|x| ((x / l * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8)
}

pub fn bake(b: &BakeInput) -> Baked {
    let s = b.size;
    let fabric = b.fabric.as_ref().map(|(tile, k, mode)| {
        let lin: Vec<[f32; 3]> = tile.albedo.chunks_exact(4).map(|q| [to_linear(q[0]), to_linear(q[1]), to_linear(q[2])]).collect();
        let nrm = tile.normal.map(|n| Pyramid::new(tile.size, n.chunks_exact(4).map(|q| decode_normal([q[0], q[1], q[2]].map(|x| x as f32 / 255.0))).collect()));
        (Pyramid::new(tile.size, lin), nrm, *k, *mode, tile.size)
    });
    let repeats = |x: usize, y: usize, k: f64| b.scale_map.map_or(k, |m| m[y * s + x] as f64);
    let want_normal = b.garment_normal.is_some() || fabric.as_ref().is_some_and(|f| f.1.is_some());
    let texels: Vec<([u8; 4], [u8; 3])> = rows_parallel(s, |y| {
        (0..s)
            .map(|x| {
                let (u, v) = ((x as f64 + 0.5) / s as f64, (y as f64 + 0.5) / s as f64);
                let g = b.garment.as_ref().map(|img| sample_image(img, u, v, true));
                let mut c = match (&fabric, g) {
                    (Some(f), g) => {
                        let k = repeats(x, y, f.2);
                        let fc = f.0.sample(u * k, v * k, k * f.4 as f64 / s as f64);
                        match (f.3, g) {
                            (Mode::Multiply, Some(g)) => [fc[0] * g[0], fc[1] * g[1], fc[2] * g[2]],
                            _ => fc,
                        }
                    }
                    (None, Some(g)) => [g[0], g[1], g[2]],
                    (None, None) => [1.0; 3],
                };
                c = [0, 1, 2].map(|k| c[k] * b.tint[k]);
                let alpha = g.map_or(255, |g| (g[3] * 255.0).round() as u8);
                let normal = if want_normal {
                    let base = b.garment_normal.as_ref().map(|img| {
                        let q = sample_image(img, u, v, false);
                        decode_normal([q[0], q[1], q[2]])
                    });
                    let detail = fabric.as_ref().and_then(|f| f.1.as_ref().map(|p| {
                        let k = repeats(x, y, f.2);
                        p.sample(u * k, v * k, k * f.4 as f64 / s as f64)
                    }));
                    let n = match (base, detail) {
                        (Some(a), Some(d)) => [a[0] + d[0], a[1] + d[1], a[2] * d[2]],
                        (Some(a), None) => a,
                        (None, Some(d)) => d,
                        (None, None) => [0.0, 0.0, 1.0],
                    };
                    encode_normal(n)
                } else {
                    [128, 128, 255]
                };
                ([to_srgb_u8(c[0]), to_srgb_u8(c[1]), to_srgb_u8(c[2]), alpha], normal)
            })
            .collect()
    });
    let albedo = texels.iter().flat_map(|t| t.0).collect();
    let normal = want_normal.then(|| texels.iter().flat_map(|t| [t.1[0], t.1[1], t.1[2], 255]).collect());
    Baked { size: s, albedo, normal }
}

pub fn bake_size(garment: Option<usize>, fabric: Option<(usize, f64)>, max: usize) -> usize {
    let need = fabric.map_or(0.0, |(tile, k)| tile as f64 * k);
    let want = (garment.unwrap_or(0) as f64).max(need).max(512.0);
    (want.min(max as f64) as usize).next_power_of_two().min(max).max(64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(kind: &str) -> Params {
        serde_json::from_value(serde_json::json!({"kind": kind, "size": 128, "tile_mm": 50})).unwrap()
    }

    #[test]
    fn every_kind_tiles_seamlessly_and_is_deterministic() {
        for kind in KINDS {
            for pattern in PATTERNS {
                let p = Params { pattern: pattern.into(), patches: if kind == "linen" { 4 } else { 0 }, wear: 0.4, dirt: 0.3, colour2: Some([0.8, 0.1, 0.1]), ..params(kind) };
                let a = generate(&p).unwrap();
                let b = generate(&p).unwrap();
                assert!(a.albedo == b.albedo && a.normal == b.normal, "{kind} {pattern} is not deterministic");
                let half = generate_at(&p, (0.5, 0.5)).unwrap();
                let n = p.size;
                let mut worst = 0u8;
                for y in 0..n {
                    for x in 0..n {
                        let (a0, b0) = ((y * n + x) * 4, (((y + n / 2) % n) * n + (x + n / 2) % n) * 4);
                        for k in 0..3 {
                            worst = worst.max(a.albedo[b0 + k].abs_diff(half.albedo[a0 + k]));
                        }
                    }
                }
                assert!(worst <= 2, "{kind} {pattern}: the tile shifted by half its size differs from itself rolled by half by {worst} levels");
                let other = generate(&Params { seed: 2, ..p.clone() }).unwrap();
                assert!(other.albedo != a.albedo || kind == "plain" && pattern == "none", "{kind} {pattern}: the seed changes nothing");
            }
        }
    }

    #[test]
    fn camo_covers_the_cloth_in_four_colours_in_blotches_and_tiles() {
        for seed in 1..=6u64 {
            let n = 256;
            let levels = camo_levels(3, seed);
            let mut count = [0usize; 4];
            let mut runs = 0usize;
            for y in 0..n {
                let mut last = usize::MAX;
                for x in 0..n {
                    let (s, t) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
                    let c = camo_class(s, t, 3, seed, levels);
                    count[c] += 1;
                    if c != last {
                        runs += 1;
                        last = c;
                    }
                    assert_eq!(c, camo_class(s + 1.0, t - 1.0, 3, seed, levels), "seed {seed}: camo does not tile at ({s}, {t})");
                }
            }
            let share = count.map(|k| k as f64 / (n * n) as f64);
            eprintln!("camo seed {seed}: shares {share:?}, runs per row {:.1}", runs as f64 / n as f64);
            assert!((0.30..=0.65).contains(&share[0]), "seed {seed}: base {share:?}");
            for (k, lo, hi) in [(1, 0.12, 0.40), (2, 0.08, 0.35), (3, 0.02, 0.14)] {
                assert!((lo..=hi).contains(&share[k]), "seed {seed}: colour {k} covers {} ({share:?})", share[k]);
            }
            assert!(runs as f64 / (n as f64) < 40.0, "seed {seed}: {} colour changes per row is speckle, not blotches", runs as f64 / n as f64);
        }
    }

    #[test]
    fn a_seam_in_the_tile_shows_in_the_seam_rank() {
        let ramp: Vec<f32> = (0..64 * 64).map(|k| (k % 64) as f32).collect();
        let s = seams(64, &ramp);
        assert_eq!(s[0].rank, 1.0, "a ramp's wrap is its largest step: {:?}", s[0]);
        assert!(s[0].wrap_step > 10.0 * s[0].inner_p95);
        let wave: Vec<f32> = (0..64 * 64).map(|k| ((k % 64) as f32 / 64.0 * std::f32::consts::TAU).sin()).collect();
        let s = seams(64, &wave);
        assert!(s[0].rank < 1.0, "a sine's wrap is no larger than its steepest inner step: {:?}", s[0]);
    }

    #[test]
    fn threads_round_to_the_weave_period_and_the_pitch_follows() {
        let p = Params { thread_mm: Some(1.3), ..params("denim") };
        assert_eq!(p.threads() % 4, 0);
        assert!((p.pitch_mm() - 1.3).abs() < 0.1);
        assert_eq!(params("canvas").threads() % 4, 0);
        assert_eq!(params("twill").threads() % 3, 0);
        assert!((params("plain").repeats_per_m() - 20.0).abs() < 1e-12);
    }

    #[test]
    fn bad_parameters_are_named() {
        let p = Params { kind: "silk".into(), pattern: "dots".into(), size: 300, patches: 1, wear: 2.0, colour: [1.5, 0.0, 0.0], ..params("plain") };
        let e = p.problems().join(" | ");
        for needle in ["kind", "pattern", "size", "patches", "wear", "colour"] {
            assert!(e.contains(needle), "{needle} not in {e}");
        }
        assert!(generate(&p).is_err());
    }

    #[test]
    fn uv_density_is_uv_units_per_metre() {
        let pos = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let d = uv_density(&pos, &[[0, 1, 2]], &[[[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]]]).unwrap();
        assert!((d.per_m - 0.25).abs() < 1e-9 && d.p10 == d.p90);
        assert!(uv_density(&pos, &[[0, 1, 2]], &[[[0.0, 0.0]; 3]]).is_none());
    }

    #[test]
    fn islands_get_their_own_density_and_fill_their_texels() {
        let pos = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [5.0, 0.0, 0.0], [7.0, 0.0, 0.0], [5.0, 2.0, 0.0]];
        let tris = [[0, 1, 2], [3, 4, 5]];
        let uvs = [[[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]], [[0.5, 0.5], [1.0, 0.5], [0.5, 1.0]]];
        let isl = islands(&pos, &tris, &[[0, 1, 2], [3, 4, 5]], &uvs);
        assert_eq!(isl.of_triangle, vec![0, 1]);
        assert!((isl.per_m[0] - 0.5).abs() < 1e-9 && (isl.per_m[1] - 0.25).abs() < 1e-9, "{:?}", isl.per_m);
        let joined = islands(&pos, &tris, &[[0, 1, 2], [2, 4, 5]], &uvs);
        assert_eq!(joined.of_triangle, vec![0, 0], "a shared UV corner joins two triangles into one island");
        let map = scale_map(64, &uvs, &[2.0, 4.0], 9.0);
        assert_eq!(map[64 + 1], 2.0);
        assert_eq!(map[40 * 64 + 36], 4.0);
        assert_eq!(map[63 * 64 + 63], 9.0, "beyond the dilation the fallback holds");
    }

    #[test]
    fn a_bake_tints_replaces_or_multiplies() {
        let garment = [to_srgb_u8(0.5), to_srgb_u8(0.25), to_srgb_u8(1.0), 128].repeat(16);
        let img = || Image { width: 4, height: 4, rgba: &garment };
        let white = vec![255u8; 8 * 8 * 4];
        let tile = || Tile { size: 8, albedo: &white, normal: None };
        let tinted = bake(&BakeInput { size: 4, garment: Some(img()), garment_normal: None, tint: [1.0, 2.0, 0.5], fabric: None, scale_map: None });
        assert_eq!(&tinted.albedo[..4], &[to_srgb_u8(0.5), to_srgb_u8(0.5), to_srgb_u8(0.5), 128]);
        assert!(tinted.normal.is_none());
        let replaced = bake(&BakeInput { size: 4, garment: Some(img()), garment_normal: None, tint: [1.0; 3], fabric: Some((tile(), 3.0, Mode::Replace)), scale_map: None });
        assert_eq!(&replaced.albedo[..4], &[255, 255, 255, 128], "replace keeps the garment's alpha");
        let multiplied = bake(&BakeInput { size: 4, garment: Some(img()), garment_normal: None, tint: [1.0; 3], fabric: Some((tile(), 3.0, Mode::Multiply)), scale_map: None });
        assert_eq!(&multiplied.albedo[..4], &garment[..4]);
        assert_eq!(bake_size(Some(1024), Some((512, 10.0)), 2048), 2048);
        assert_eq!(bake_size(None, None, 2048), 512);
        assert_eq!(bake_size(Some(4096), None, 2048), 2048);
    }
}
