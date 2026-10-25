use std::collections::HashMap;

use gf_core::game_mesh::Point;

use super::cloth::{Cloth, Piece};
use super::figure::Figure;
use crate::tasks::groom::{cross, dot, scale, unit};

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
    let last_face = text.lines().rfind(|l| l.starts_with("f ")).unwrap();
    let ids: Vec<usize> = last_face.split_whitespace().skip(1).map(|c| c.split('/').next().unwrap().parse().unwrap()).collect();
    assert!(ids.iter().all(|&i| i > gv && i <= gv + kv), "the knot's faces index its own vertices: {last_face}");
}

#[test]
fn a_ray_with_no_ease_stops_on_the_surface_it_meets_first() {
    let f = sphere(0.1, 40);
    for (o, d) in [([0.3, 0.095, 0.0], [-1.0, 0.0, 0.0]), ([0.3, 0.08, 0.03], [-1.0, 0.0, 0.0]), ([0.3, 0.013, 0.021], [-1.0, 0.0, 0.0]), ([0.02, -0.3, 0.05], [0.0, 1.0, 0.0]), ([0.21, 0.2, -0.04], unit([-1.0, -1.0, 0.1]))] {
        let hit = f.first_hit_from_outside(o, d, 0.0, 0.4).expect("the ray meets the sphere");
        let s = f.signed(hit, 0.3).unwrap();
        assert!(s.abs() < 1e-3, "on the surface: {s} at {hit:?}");
        assert!(dot(hit, d) < 0.0, "on the near side, not tunnelled through: {hit:?}");
    }
    for k in 0..40 {
        let o = [0.3, 0.02 + 0.0015 * k as f64, 0.011];
        let hit = f.first_hit_from_outside(o, [-1.0, 0.0, 0.0], 0.0, 0.4).expect("the ray meets the sphere");
        assert!(hit[0] > 0.0 && f.signed(hit, 0.3).unwrap().abs() < 1e-3, "a ray {k} at an angle stops on the near side: {hit:?}");
    }
}

#[test]
fn parity_and_the_nearest_side_agree_on_a_closed_surface() {
    let f = sphere(0.1, 24);
    assert!(f.inside_by_parity([0.0, 0.01, 0.02]));
    assert!(f.inside_by_parity([0.08, 0.0, 0.0]));
    assert!(!f.inside_by_parity([0.12, 0.0, 0.0]));
    assert!(!f.inside_by_parity([0.0, 0.3, 0.0]));
}

fn cloth_with(points: Vec<Point>) -> Cloth {
    Cloth { pieces: vec![Piece::new("p", points, Vec::new(), 0.01)] }
}

#[test]
fn a_garment_inside_the_body_is_refused_and_one_pushed_out_is_not() {
    let f = sphere(0.1, 40);
    let mut deep = cloth_with(vec![[0.12, 0.0, 0.0], [0.0, 0.0, 0.11], [0.0, 0.095, 0.0]]);
    let err = super::refuse_inside(&deep, &f).expect_err("a vertex 5 mm inside is refused");
    let depth: f64 = err.split("the deepest ").nth(1).and_then(|r| r.split(' ').next()).and_then(|x| x.parse().ok()).unwrap_or(0.0);
    assert!(err.starts_with("1 garment vertices lie more than 1 mm inside") && (4.5..=5.1).contains(&depth), "{err}");
    assert!(super::refuse_inside(&cloth_with(vec![[0.0, 0.0, 0.1005], [0.0, 0.0, 0.0995]]), &f).is_ok(), "half a millimetre inside is within the limit");
    let pushed = deep.push_out(&f, 0.002);
    assert_eq!(pushed, 1);
    assert!(super::refuse_inside(&deep, &f).is_ok());
    let s = f.signed(deep.pieces[0].positions[2], 0.3).unwrap();
    assert!((s - 0.002).abs() < 2e-4, "pushed to the clearance: {s}");
}

#[test]
fn a_scarf_s_hanging_ends_hand_over_from_the_head_to_the_body_and_the_rest_follows_the_head() {
    let grid = |name: &str| Piece::grid(name, 5, 3, 0.01, |i, j| [j as f64 * 0.01, 0.1, 1.5 - i as f64 * 0.05]);
    let nape = Cloth { pieces: vec![grid("cap"), grid("point"), grid("left tail"), grid("knot")] };
    let s = super::headscarf::follow_shares(&nape);
    assert_eq!(s.len(), nape.vertices());
    assert!(s[..15].iter().all(|&x| x == 1.0) && s[45..].iter().all(|&x| x == 1.0), "cap and a nape knot follow the head");
    for tail in [&s[15..30], &s[30..45]] {
        assert_eq!((tail[0], tail[14]), (1.0, 0.0), "the top follows the head, the bottom the body");
        assert!(tail.windows(3).step_by(3).all(|w| w[0] == w[2]), "a row shares one weight");
        assert!((0..4).all(|r| tail[3 * r] > tail[3 * (r + 1)]), "falling row by row: {tail:?}");
    }
    let chin = Cloth { pieces: vec![grid("cap"), grid("left strap"), grid("knot"), grid("right end")] };
    let s = super::headscarf::follow_shares(&chin);
    assert!(s[..15].iter().all(|&x| x == 1.0), "the cap follows the head");
    assert_eq!((s[15], s[29]), (1.0, 0.5), "a strap runs from the head at the jaw to half at the knot");
    assert!(s[30..45].iter().all(|&x| x == 0.5), "a chin knot is shared by head and neck");
    assert_eq!((s[45], s[59]), (0.5, 0.0), "its ends run on from the knot's share to the body");
}

#[test]
fn a_skirt_row_is_laid_by_its_length_round_the_body() {
    let row = (vec![[-0.1, 0.0, 1.0], [0.0, -0.1, 1.0], [0.1, 0.0, 1.0]], vec![-0.1f64.hypot(0.1), 0.0, 0.1f64.hypot(0.1)]);
    let p = super::apron::along(&row, 0.5 * 0.1f64.hypot(0.1));
    assert!((p[0] - 0.05).abs() < 1e-12 && (p[1] + 0.05).abs() < 1e-12, "{p:?}");
    assert_eq!(super::apron::along(&row, 0.0), [0.0, -0.1, 1.0]);
}

#[test]
fn a_point_on_the_surface_is_never_inside() {
    let f = sphere(0.1, 24);
    let p: Point = f.keep_out([0.0, 0.05, 0.0], 0.01);
    assert!((f.signed(p, 0.3).unwrap() - 0.01).abs() < 1e-3, "pushed out to the ease: {p:?}");
}

fn torso() -> Figure {
    let unit_ball = sphere(1.0, 32);
    let points: Vec<Point> = unit_ball.points.iter().map(|p| [0.18 * p[0], 0.12 * p[1], 1.2 + 0.38 * p[2]]).collect();
    let mut f = Figure::new(points, unit_ball.triangles.clone(), 0);
    for (name, p) in [("pelvis", [0.0, 0.0, 0.95]), ("spine_01", [0.0, 0.0, 1.05]), ("neck_01", [0.0, 0.0, 1.47]), ("clavicle_l", [0.03, 0.0, 1.42]),
                      ("upperarm_l", [0.15, 0.0, 1.40]), ("clavicle_r", [-0.03, 0.0, 1.42]), ("upperarm_r", [-0.15, 0.0, 1.40])] {
        f.joints.insert(name.to_string(), p);
    }
    f
}

#[test]
fn crossed_straps_run_over_each_shoulder_to_the_other_hip_outside_the_body() {
    use super::strap::{Route, Strap, make};
    let f = torso();
    let (cloth, report) = make(&f, &Strap { route: Route::Both, width: 0.03, hip: 1.0, ease: 0.005, spacing: 0.008 }).unwrap();
    assert_eq!(cloth.pieces.len(), 2, "{report}");
    let (inside, deepest, _) = cloth.inside(&f, 0.001);
    assert_eq!(inside, 0, "strap vertices inside the body, deepest {deepest}");
    for (piece, side) in cloth.pieces.iter().zip([1.0, -1.0]) {
        assert!(consistent(piece), "{}: faces wound both ways", piece.name);
        let top = piece.positions.iter().cloned().fold([0.0, 0.0, f64::MIN], |a: Point, p| if p[2] > a[2] { p } else { a });
        let low = piece.positions.iter().cloned().fold([0.0, 0.0, f64::MAX], |a: Point, p| if p[2] < a[2] { p } else { a });
        assert!(top[0] * side > 0.04 && top[2] > 1.45, "{}: the top {top:?} is not over its own shoulder", piece.name);
        assert!(low[0] * side < -0.08 && low[2] < 1.08, "{}: the low end {low:?} is not at the other hip", piece.name);
    }
}

#[test]
fn a_strap_finds_the_shoulder_under_a_head_wider_than_the_shoulder_line() {
    use super::strap::{Route, Strap, make};
    let body = torso();
    let ball = sphere(0.13, 24);
    let h = ball.points.len();
    let mut points: Vec<Point> = ball.points.iter().map(|p| [p[0], p[1], 1.72 + p[2]]).collect();
    points.extend_from_slice(&body.points);
    let mut tris = ball.triangles.clone();
    tris.extend(body.triangles.iter().map(|t| t.map(|v| v + h as u32)));
    let mut f = Figure::new(points, tris, h);
    f.joints = body.joints.clone();
    let (cloth, report) = make(&f, &Strap { route: Route::Both, width: 0.03, hip: 1.0, ease: 0.005, spacing: 0.008 }).unwrap();
    for (piece, side) in cloth.pieces.iter().zip([1.0, -1.0]) {
        let top = piece.positions.iter().cloned().fold([0.0, 0.0, f64::MIN], |a: Point, p| if p[2] > a[2] { p } else { a });
        assert!(top[0] * side > 0.04 && top[2] < 1.55, "{}: the top {top:?} is on the head, not the shoulder: {report}", piece.name);
    }
}

#[test]
fn a_belt_goes_round_the_waist_at_its_height() {
    use super::strap::{Route, Strap, make};
    let f = torso();
    let (cloth, _) = make(&f, &Strap { route: Route::Belt, width: 0.04, hip: 1.0, ease: 0.005, spacing: 0.008 }).unwrap();
    assert_eq!(cloth.pieces.len(), 1);
    let z = 0.95 + 0.5 * (1.05 - 0.95);
    let p = &cloth.pieces[0].positions;
    assert!(p.iter().all(|q| (q[2] - z).abs() < 0.04), "the belt leaves its band round z {z}");
    let mut quadrants = [false; 4];
    for q in p {
        quadrants[(if q[0] >= 0.0 { 0 } else { 1 }) + (if q[1] >= 0.0 { 0 } else { 2 })] = true;
    }
    assert!(quadrants.iter().all(|&b| b), "the belt does not go all the way round: {quadrants:?}");
    assert_eq!(cloth.inside(&f, 0.001).0, 0, "belt vertices inside the body");
}
