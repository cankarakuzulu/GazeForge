use std::collections::HashMap;

use gf_core::game_mesh::Point;

use super::cloth::Piece;
use super::figure::Figure;
use crate::tasks::groom::{cross, dot, scale};

fn directed_edges(p: &Piece) -> HashMap<(u32, u32), usize> {
    let mut e = HashMap::new();
    for f in &p.faces {
        for k in 0..f.len() {
            *e.entry((f[k], f[(k + 1) % f.len()])).or_insert(0) += 1;
        }
    }
    e
}

fn consistent(p: &Piece) -> bool {
    directed_edges(p).values().all(|&c| c == 1)
}

fn sphere(r: f64, n: usize) -> Figure {
    let mut points = Vec::new();
    let mut tris = Vec::new();
    for i in 0..=n {
        let th = std::f64::consts::PI * i as f64 / n as f64;
        for j in 0..2 * n {
            let ph = std::f64::consts::PI * j as f64 / n as f64;
            points.push([r * th.sin() * ph.cos(), r * th.sin() * ph.sin(), r * th.cos()]);
        }
    }
    let m = 2 * n as u32;
    for i in 0..n as u32 {
        for j in 0..m {
            let (a, b) = (i * m + j, i * m + (j + 1) % m);
            let (c, d) = (a + m, b + m);
            tris.push([a, c, d]);
            tris.push([a, d, b]);
        }
    }
    Figure::new(points, tris, 0)
}

#[test]
fn builders_wind_every_face_the_same_way() {
    let g = Piece::grid("g", 5, 7, 0.01, |i, j| [j as f64, i as f64, 0.0]);
    assert!(consistent(&g));
    assert_eq!(g.faces.len(), 4 * 6);
    let p = Piece::polar("p", 4, 3, 0.35, 0.01, |rho, b| [rho * b.cos(), rho * b.sin(), 0.0]);
    assert!(consistent(&p), "the inner grid and the rings agree");
    assert_eq!(p.pinned.iter().filter(|x| **x).count(), 16, "only the outer ring is pinned");
    assert_eq!(p.uv_flips(), 0);
    let k = Piece::knot("k", [0.0; 3], [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.03, 0.02, 0.01], 3);
    let e = directed_edges(&k);
    assert!(e.values().all(|&c| c == 1) && e.keys().all(|&(a, b)| e.contains_key(&(b, a))), "the knot is closed and consistent");
    assert_eq!(k.uv_flips(), 0, "every face of the knot maps to the texture the same way round");
    let volume: f64 = k
        .triangles()
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|v| k.positions[v as usize]);
            dot(a, cross(b, c)) / 6.0
        })
        .sum();
    assert!(volume > 0.0, "the knot's faces point out: {volume}");
}

#[test]
fn a_cap_on_a_sphere_keeps_its_ease_and_flattens_without_folds() {
    let f = sphere(0.1, 40);
    let n = f.closest([0.0, 0.0, 0.15], 0.2).unwrap();
    assert!((n.signed - 0.05).abs() < 1e-3 && n.normal[2] > 0.99, "outside: {} {:?}", n.signed, n.normal);
    assert!(f.closest([0.0, 0.0, 0.05], 0.2).unwrap().signed < 0.0, "inside reads negative");
    let t = f.outermost_exit([0.0; 3], [0.0, 0.0, 1.0], 0.01, 0.3).unwrap();
    assert!((t - 0.1).abs() < 2e-3, "a ray from the centre leaves at the radius: {t}");
    let hit = f.first_hit_from_outside([0.3, 0.0, 0.0], [-1.0, 0.0, 0.0], 0.008, 0.3).unwrap();
    assert!((hit[0] - 0.108).abs() < 1e-3, "and one from outside stops at the ease: {hit:?}");
    let mut cap = Piece::polar("cap", 6, 6, 0.35, 0.008, |rho, b| {
        let a = rho * 1.9;
        [0.108 * a.sin() * b.cos(), 0.108 * a.sin() * b.sin(), 0.108 * a.cos()]
    });
    for q in cap.positions.iter_mut() {
        *q = scale(*q, 0.95);
    }
    cap.relax(&f, 5, 0.5);
    let worst = cap.positions.iter().map(|&q| f.signed(q, 0.3).unwrap()).fold(f64::INFINITY, f64::min);
    assert!(worst > 0.008 - 1e-4, "kept at the ease after smoothing: {worst}");
    cap.flatten(300);
    assert_eq!(cap.uv_flips(), 0);
    let ratios = cap.texel_ratios();
    let total: f64 = ratios.iter().map(|r| r.1).sum();
    let mean = ratios.iter().map(|r| r.0 * r.1).sum::<f64>() / total;
    assert!((mean - 1.0).abs() < 1e-6, "UVs in metres on average: {mean}");
    let (lo, hi) = ratios.iter().fold((f64::INFINITY, 0.0f64), |(l, h), r| (l.min(r.0), h.max(r.0)));
    assert!(lo > 0.4 && hi < 2.0, "a cap past the hemisphere cannot lie flat, but it stays within a factor of two: {lo} {hi}");
}

#[test]
fn the_obj_keeps_the_knot_s_own_uvs_and_tiles_the_rest() {
    let g = Piece::grid("g", 2, 2, 0.01, |i, j| [j as f64 * 0.1, i as f64 * 0.1, 0.0]);
    let k = Piece::knot("k", [0.0; 3], [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.03, 0.02, 0.01], 2);
    let (gv, kv, kf) = (g.positions.len(), k.positions.len(), k.faces.len());
    let text = super::cloth::Cloth { pieces: vec![g, k] }.obj_text("t", 0.1);
    let count = |p: &str| text.lines().filter(|l| l.starts_with(p)).count();
    assert_eq!(count("v "), gv + kv);
    assert_eq!(count("vt "), gv + 4 * kf, "the knot has a UV per face corner");
    let first_vt: Vec<f64> = text.lines().filter(|l| l.starts_with("vt ")).nth(1).unwrap().split_whitespace().skip(1).map(|x| x.parse().unwrap()).collect();
    assert!((first_vt[0].abs() - 1.0).abs() < 1e-6, "UVs are in tiles: 0.1 m with a 0.1 m tile is 1: {first_vt:?}");
    let last_face = text.lines().filter(|l| l.starts_with("f ")).last().unwrap();
    let ids: Vec<usize> = last_face.split_whitespace().skip(1).map(|c| c.split('/').next().unwrap().parse().unwrap()).collect();
    assert!(ids.iter().all(|&i| i > gv && i <= gv + kv), "the knot's faces index its own vertices: {last_face}");
}

#[test]
fn a_point_on_the_surface_is_never_inside() {
    let f = sphere(0.1, 24);
    let p: Point = f.keep_out([0.0, 0.05, 0.0], 0.01);
    assert!((f.signed(p, 0.3).unwrap() - 0.01).abs() < 1e-3, "pushed out to the ease: {p:?}");
}
