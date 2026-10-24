use std::f64::consts::TAU;

pub const SIZE: usize = 512;
const KNIT_MEDIAN: f64 = 0.6;

#[derive(Clone, Copy, PartialEq)]
pub enum Pattern {
    Print,
    Knit,
    Twill,
}

fn hash(x: i64, y: i64, seed: u64) -> f64 {
    let mut z = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

fn noise(u: f64, v: f64, cells: i64, seed: u64) -> f64 {
    stretched(u, v, cells, cells, seed)
}

fn stretched(u: f64, v: f64, cu: i64, cv: i64, seed: u64) -> f64 {
    let (x, y) = (u * cu as f64, v * cv as f64);
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = (x - x0 as f64, y - y0 as f64);
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let at = |i: i64, j: i64| hash(i.rem_euclid(cu), j.rem_euclid(cv), seed);
    let a = at(x0, y0) + (at(x0 + 1, y0) - at(x0, y0)) * s(fx);
    let b = at(x0, y0 + 1) + (at(x0 + 1, y0 + 1) - at(x0, y0 + 1)) * s(fx);
    a + (b - a) * s(fy)
}

pub fn parse_colour(text: &str) -> Result<[f64; 3], String> {
    let t = text.trim_start_matches('#');
    if t.len() != 6 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("--colour takes #rrggbb, got {text}"));
    }
    let byte = |k: usize| u8::from_str_radix(&t[k..k + 2], 16).map(|b| linear(b as f64 / 255.0)).map_err(|e| e.to_string());
    Ok([byte(0)?, byte(2)?, byte(4)?])
}

fn linear(c: f64) -> f64 {
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn shade(c: [f64; 3], k: f64) -> [f64; 3] {
    c.map(|x| (x * k).clamp(0.0, 1.0))
}

fn accent(c: [f64; 3]) -> [f64; 3] {
    let light = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    if light < 0.45 { mix(c, [0.95, 0.9, 0.78], 0.75) } else { mix(c, [0.12, 0.1, 0.12], 0.7) }
}

fn print_at(u: f64, v: f64, base: [f64; 3]) -> ([f64; 3], f64) {
    let weave = 0.04 * ((u * TAU * 96.0).sin() * (v * TAU * 96.0).sin());
    let mut c = shade(base, 0.96 + weave + 0.06 * (noise(u, v, 32, 7) - 0.5));
    let mut height = 0.5 + weave;
    let (rows, cols) = (4.0, 4.0);
    let row = (v * rows).floor();
    let shift = if (row as i64) % 2 == 0 { 0.0 } else { 0.5 };
    let (cu, cv) = ((u * cols + shift).rem_euclid(1.0) - 0.5, (v * rows).rem_euclid(1.0) - 0.5);
    let (r, a) = ((cu * cu + cv * cv).sqrt(), cv.atan2(cu));
    let petal = 0.22 + 0.1 * (5.0 * a).cos();
    let flower = accent(base);
    if r < 0.07 {
        c = mix(flower, [0.85, 0.65, 0.2], 0.6);
        height = 0.7;
    } else if r < petal {
        c = shade(flower, 0.9 + 0.1 * (1.0 - r / petal));
        height = 0.6;
    }
    (c, height)
}

fn knit_at(u: f64, v: f64, base: [f64; 3]) -> ([f64; 3], f64) {
    let (cols, rows) = (16.0, 20.0);
    let (x, y) = ((u * cols + 0.5).rem_euclid(1.0), (v * rows + 0.5).rem_euclid(1.0));
    let leg = |cx: f64, slope: f64| {
        let d = (x - cx - slope * (y - 0.5)).abs();
        (1.0 - (d / 0.22).min(1.0)).powf(0.7)
    };
    let h = leg(0.27, -0.45).max(leg(0.73, 0.45));
    let ply = 0.85 + 0.15 * ((y * 3.0 + x * 2.0) * TAU).sin();
    let fuzz = 0.9 + 0.2 * noise(u, v, 64, 11);
    let gap = 0.45 + 0.55 * h;
    (shade(base, gap * ply * fuzz / KNIT_MEDIAN), h)
}

fn twill_at(u: f64, v: f64, base: [f64; 3]) -> ([f64; 3], f64) {
    let diag = ((u + v) * TAU * 48.0).sin() * 0.5 + 0.5;
    let stripe = if ((u * 8.0).rem_euclid(1.0) - 0.5).abs() < 0.06 { 0.82 } else { 1.0 };
    let slub = 0.94 + 0.12 * stretched(u, v, 40, 10, 5);
    (shade(base, (0.92 + 0.08 * diag) * stripe * slub), 0.4 + 0.2 * diag)
}

fn sample(pattern: Pattern, u: f64, v: f64, base: [f64; 3]) -> ([f64; 3], f64) {
    match pattern {
        Pattern::Print => print_at(u, v, base),
        Pattern::Knit => knit_at(u, v, base),
        Pattern::Twill => twill_at(u, v, base),
    }
}

pub fn paint(pattern: Pattern, base: [f64; 3]) -> (Vec<u8>, Vec<u8>) {
    let mut colour = vec![0u8; SIZE * SIZE * 4];
    let mut height = vec![0.0f64; SIZE * SIZE];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (u, v) = ((x as f64 + 0.5) / SIZE as f64, (y as f64 + 0.5) / SIZE as f64);
            let (c, h) = sample(pattern, u, v, base);
            let i = (y * SIZE + x) * 4;
            for k in 0..3 {
                colour[i + k] = (srgb(c[k]) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            colour[i + 3] = 255;
            height[y * SIZE + x] = h;
        }
    }
    let strength = match pattern {
        Pattern::Knit => 3.0,
        Pattern::Print => 0.8,
        Pattern::Twill => 1.2,
    };
    let mut normal = vec![0u8; SIZE * SIZE * 4];
    let at = |x: i64, y: i64| height[(y.rem_euclid(SIZE as i64) as usize) * SIZE + x.rem_euclid(SIZE as i64) as usize];
    for y in 0..SIZE as i64 {
        for x in 0..SIZE as i64 {
            let dx = (at(x + 1, y) - at(x - 1, y)) * strength;
            let dy = (at(x, y + 1) - at(x, y - 1)) * strength;
            let l = (dx * dx + dy * dy + 1.0).sqrt();
            let n = [-dx / l, dy / l, 1.0 / l];
            let i = ((y as usize) * SIZE + x as usize) * 4;
            for k in 0..3 {
                normal[i + k] = ((n[k] * 0.5 + 0.5) * 255.0).round() as u8;
            }
            normal[i + 3] = 255;
        }
    }
    (colour, normal)
}

fn srgb(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_tiles_without_a_seam() {
        for pattern in [Pattern::Print, Pattern::Knit, Pattern::Twill] {
            let (c, n) = paint(pattern, [0.4, 0.15, 0.1]);
            let px = |img: &[u8], x: usize, y: usize, k: usize| img[(y * SIZE + x) * 4 + k] as i32;
            for across in [true, false] {
                let at = |a: usize, b: usize, k: usize| if across { px(&c, a, b, k) } else { px(&c, b, a, k) };
                let (mut inner, mut wrap) = (0.0f64, 0.0f64);
                for b in 0..SIZE {
                    for k in 0..3 {
                        for a in 0..SIZE - 1 {
                            inner += (at(a + 1, b, k) - at(a, b, k)).abs() as f64;
                        }
                        wrap += (at(0, b, k) - at(SIZE - 1, b, k)).abs() as f64;
                    }
                }
                let (inner, wrap) = (inner / (3 * SIZE * (SIZE - 1)) as f64, wrap / (3 * SIZE) as f64);
                assert!(wrap <= 2.0 * inner + 1.0, "the wrap-around step looks like a step inside the tile ({} {}): {wrap} vs {inner}", pattern as usize, if across { "across" } else { "down" });
            }
            for k in 0..=64 {
                let t = k as f64 / 64.0;
                let base = [0.4, 0.15, 0.1];
                let same = |a: ([f64; 3], f64), b: ([f64; 3], f64)| (0..3).all(|i| (a.0[i] - b.0[i]).abs() < 1e-9) && (a.1 - b.1).abs() < 1e-9;
                assert!(same(sample(pattern, t, 0.0, base), sample(pattern, t, 1.0, base)), "pattern {} wraps top to bottom at u {t}", pattern as usize);
                assert!(same(sample(pattern, 0.0, t, base), sample(pattern, 1.0, t, base)), "pattern {} wraps side to side at v {t}", pattern as usize);
            }
            assert!(c.chunks_exact(4).all(|p| p[3] == 255), "opaque");
            assert!(n.chunks_exact(4).all(|p| p[2] >= 128), "normals face out of the cloth");
        }
        assert!(parse_colour("#7a1f2b").is_ok() && parse_colour("red").is_err());
    }

    #[test]
    fn the_cloth_comes_out_in_the_asked_colour() {
        let asked = [0x9a, 0x5a, 0x2e];
        for pattern in [Pattern::Print, Pattern::Knit, Pattern::Twill] {
            let (c, _) = paint(pattern, parse_colour("#9a5a2e").unwrap());
            let median = (0..3)
                .map(|k| {
                    let mut v: Vec<u8> = c.chunks_exact(4).map(|p| p[k]).collect();
                    v.sort_unstable();
                    v[v.len() / 2] as i32
                })
                .collect::<Vec<_>>();
            for k in 0..3 {
                assert!((median[k] - asked[k]).abs() <= 12, "pattern {}: the texture's median {median:?} is not the asked {asked:?}", pattern as usize);
            }
        }
    }
}
