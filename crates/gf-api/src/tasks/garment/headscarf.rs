use std::f64::consts::{PI, TAU};

use gf_core::game_mesh::Point;
use serde_json::{Value, json};

use super::cloth::{Cloth, Piece, norm};
use super::figure::Figure;
use super::parts::{self, Strip, Top};
use crate::tasks::groom::{add, cross, dot, scale, sub, unit};

pub struct Scarf {
    pub chin: bool,
    pub ears_over: bool,
    pub tail: f64,
    pub ease: f64,
    pub front: f64,
    pub spacing: f64,
}

const ADULT_HEAD_M: f64 = 0.23;
const MARGIN_M: f64 = 0.012;
const EDGE_SAMPLES: usize = 720;
const LAYER_M: f64 = 0.003;
const PAIRS: [(usize, usize); 9] = [(109, 338), (67, 297), (103, 332), (54, 284), (162, 389), (127, 356), (93, 323), (132, 361), (58, 288)];

struct Ear {
    top: f64,
    bottom: f64,
    front: f64,
    back: f64,
}

const OUTSIDE_M: f64 = 0.25;
const POLE: Point = [0.0, 0.35, 0.94];
const RETRY_DZ_M: [f64; 7] = [0.0, 0.004, -0.004, 0.008, -0.008, 0.012, -0.012];
const NEAR_M: f64 = 0.04;
const ASYMMETRY_M: f64 = 0.02;
const CHIN_KNOT_SHARE: f64 = 0.5;

fn on_side(f: &Figure, centre: Point, q: Point, near: f64) -> Option<Point> {
    let h = unit([q[0] - centre[0], q[1] - centre[1], 0.0]);
    for dz in RETRY_DZ_M {
        let origin = [centre[0], centre[1], q[2] + dz];
        if let Some(p) = f.first_hit_from_outside(add(origin, scale(h, OUTSIDE_M)), scale(h, -1.0), 0.0, OUTSIDE_M)
            && norm(sub(p, q)) <= near
        {
            return Some(p);
        }
    }
    None
}

pub fn follow_shares(cloth: &Cloth) -> Vec<f32> {
    let chin = cloth.pieces.iter().any(|p| p.name.ends_with("strap"));
    let knot = if chin { CHIN_KNOT_SHARE } else { 1.0 };
    let mut out = Vec::with_capacity(cloth.vertices());
    for piece in &cloth.pieces {
        let name = piece.name.as_str();
        let (top_share, bottom_share) = if name == "point" || name.ends_with("tail") {
            (1.0, 0.0)
        } else if name.ends_with(" end") {
            (knot, 0.0)
        } else if name.ends_with("strap") {
            (1.0, knot)
        } else if name == "knot" {
            (knot, knot)
        } else {
            (1.0, 1.0)
        };
        let top = piece.positions.iter().map(|q| q[2]).fold(f64::NEG_INFINITY, f64::max);
        let bottom = piece.positions.iter().map(|q| q[2]).fold(f64::INFINITY, f64::min);
        out.extend(piece.positions.iter().map(|q| {
            let t = ((top - q[2]) / (top - bottom).max(1e-6)).clamp(0.0, 1.0);
            (bottom_share + (top_share - bottom_share) * (1.0 - t * t * (3.0 - 2.0 * t))) as f32
        }));
    }
    out
}

fn mirror(p: Point, x: f64) -> Point {
    [2.0 * x - p[0], p[1], p[2]]
}

struct Anchor {
    role: String,
    label: String,
    q: Point,
    hit: Option<Point>,
    strap: bool,
}

fn from_outside(f: &Figure, centre: Point, d: Point, reach: f64, ease: f64) -> Option<Point> {
    let mut r = reach;
    while r > 0.04 && f.signed(add(centre, scale(d, r)), 0.1).is_some_and(|s| s < ease) {
        r -= 0.005;
    }
    f.first_hit_from_outside(add(centre, scale(d, r)), scale(d, -1.0), ease, r)
}

fn blade_z(f: &Figure) -> Result<f64, String> {
    Ok(0.5 * (f.joint("neck_01")?[2] + f.joint("spine_03")?[2]))
}

fn smooth_periodic(values: &mut [f64], rounds: usize) {
    let n = values.len();
    for _ in 0..rounds {
        let before = values.to_vec();
        for k in 0..n {
            values[k] = 0.25 * before[(k + n - 1) % n] + 0.5 * before[k] + 0.25 * before[(k + 1) % n];
        }
    }
}

pub fn make(f: &Figure, p: &Scarf) -> Result<(Cloth, Value), String> {
    let (r234, r454) = (f.landmark(234)?, f.landmark(454)?);
    let chin = f.landmark(152)?;
    let crown = f.points[..f.head_vertices].iter().map(|q| q[2]).fold(f64::NEG_INFINITY, f64::max);
    let k = (crown - chin[2]) / ADULT_HEAD_M;
    let mid = scale(add(r234, r454), 0.5);
    let ear_mean = |side: f64| -> Option<Point> {
        let pts: Vec<&Point> = f.ears.iter().filter(|q| (q[0] - mid[0]) * side > 0.0).collect();
        (pts.len() >= 8).then(|| scale(pts.iter().fold([0.0; 3], |a, &&q| add(a, q)), 1.0 / pts.len() as f64))
    };
    let centre = match (ear_mean(1.0), ear_mean(-1.0)) {
        (Some(a), Some(b)) => {
            let c = scale(add(a, b), 0.5);
            [c[0], c[1], c[2] + 0.01 * k]
        }
        _ => add(mid, [0.0, 0.02 * k, 0.01 * k]),
    };
    let face = crate::tasks::groom::Face::on(&f.landmarks)?;
    let hairline = crate::tasks::groom::Hairline::on(&f.landmarks, &face, 1.0)?;
    let margin = MARGIN_M * k;
    let ear = |side: f64| -> Option<Ear> {
        let pts: Vec<&Point> = f.ears.iter().filter(|q| (q[0] - centre[0]) * side > 0.0).collect();
        if pts.len() < 8 {
            return None;
        }
        Some(Ear {
            top: pts.iter().map(|q| q[2]).fold(f64::NEG_INFINITY, f64::max),
            bottom: pts.iter().map(|q| q[2]).fold(f64::INFINITY, f64::min),
            front: pts.iter().map(|q| q[1]).fold(f64::INFINITY, f64::min),
            back: pts.iter().map(|q| q[1]).fold(f64::NEG_INFINITY, f64::max),
        })
    };
    let nape_z = f.scalp.iter().filter(|q| (q[0] - centre[0]).abs() < 0.03 * k && q[1] > centre[1]).map(|q| q[2]).fold(f64::INFINITY, f64::min);
    let nape_z = if nape_z.is_finite() { nape_z - 0.006 * k } else { r234[2] - 0.05 * k };
    let near = NEAR_M * k;
    let nape = on_side(f, centre, [centre[0], centre[1] + 0.1, nape_z], 0.1).ok_or("no head surface behind the head for the scarf's nape")?;
    let front_z = |q: Point| hairline.low(q) - p.front;
    let mut controls: Vec<(String, Point)> = Vec::new();
    let forehead = f.landmark(10)?;
    controls.push(("forehead".into(), on_side(f, centre, [forehead[0], forehead[1], front_z(forehead)], near).ok_or("no head surface at the forehead for the scarf's front edge")?));
    let mut ears_found = 0;
    let mut sides: Vec<Vec<Anchor>> = Vec::new();
    for side in [1.0f64, -1.0] {
        let pick = |pair: (usize, usize)| -> Result<(usize, Point), String> {
            let (a, b) = (f.landmark(pair.0)?, f.landmark(pair.1)?);
            Ok(if (a[0] - centre[0]) * side > 0.0 { (pair.0, a) } else { (pair.1, b) })
        };
        let mut side_points: Vec<(String, String, Point, bool)> = Vec::new();
        for (n, pair) in PAIRS[..4].iter().enumerate() {
            let (id, q) = pick(*pair)?;
            side_points.push((format!("hairline {n}"), format!("hairline at landmark {id}"), [q[0], q[1] + margin * 0.5, front_z(q)], false));
        }
        let e = ear(side);
        ears_found += usize::from(e.is_some());
        let back = |q: Point| [q[0], q[1] + margin, q[2]];
        let ear_x = centre[0] + side * 0.07 * k;
        match (p.ears_over, &e) {
            (true, _) | (false, None) => {
                for (n, pair) in PAIRS[4..8].iter().enumerate() {
                    let (id, q) = pick(*pair)?;
                    side_points.push((format!("face side {n}"), format!("face side at landmark {id}"), back(q), false));
                }
                if p.chin {
                    let (id, q) = pick(PAIRS[8])?;
                    side_points.push(("jaw corner".into(), format!("jaw corner at landmark {id}"), back(q), true));
                }
                if let Some(e) = &e {
                    let mid_y = (e.front + e.back) / 2.0;
                    side_points.push(("under the ear lobe".into(), "under the ear lobe".into(), [ear_x, mid_y, e.bottom - 0.01 * k], false));
                    side_points.push(("behind the ear".into(), "behind the ear".into(), [ear_x, e.back + 0.012 * k, e.bottom], false));
                }
            }
            (false, Some(e)) => {
                let (id, q) = pick(PAIRS[4])?;
                side_points.push(("face side 0".into(), format!("face side at landmark {id}"), back(q), false));
                let mid_y = (e.front + e.back) / 2.0;
                side_points.push(("in front of the ear top".into(), "in front of the ear top".into(), [ear_x, e.front + 0.004 * k, e.top + 0.004 * k], false));
                side_points.push(("over the ear".into(), "over the ear".into(), [ear_x, mid_y, e.top + 0.01 * k], false));
                side_points.push(("behind the ear".into(), "behind the ear".into(), [ear_x, e.back + 0.01 * k, (e.top + e.bottom) / 2.0], false));
                side_points.push(("behind the ear lobe".into(), "behind the ear lobe".into(), [ear_x, e.back + 0.006 * k, e.bottom - 0.004 * k], p.chin));
            }
        }
        let tag = if side > 0.0 { "left" } else { "right" };
        sides.push(side_points.into_iter().map(|(role, label, q, strap)| Anchor { role, label: format!("{tag} {label}"), hit: on_side(f, centre, q, near), q, strap }).collect());
    }
    let mut mirrored: Vec<String> = Vec::new();
    for s in 0..2 {
        let o = 1 - s;
        for i in 0..sides[s].len() {
            let other = sides[o].iter().find(|a| a.role == sides[s][i].role).map(|a| (a.hit, a.q));
            let a = &sides[s][i];
            let replace = match (a.hit, other) {
                (None, Some((Some(h), _))) => Some(h),
                (Some(mine), Some((Some(h), q_other)))
                    if norm(sub(mine, mirror(h, centre[0]))) > ASYMMETRY_M * k && norm(sub(mine, a.q)) > norm(sub(h, q_other)) =>
                {
                    Some(h)
                }
                _ => None,
            };
            if let Some(h) = replace {
                let m = mirror(h, centre[0]);
                let hit = on_side(f, centre, m, near).unwrap_or_else(|| f.keep_out(m, 0.0));
                mirrored.push(sides[s][i].label.clone());
                sides[s][i].hit = Some(hit);
            }
        }
    }
    let mut strap_start: Vec<Point> = Vec::new();
    for a in sides.iter().flatten() {
        let hit = a.hit.ok_or_else(|| format!("no head surface for the scarf's edge at the {} on either side", a.role))?;
        if a.strap {
            strap_start.push(hit);
        }
        controls.push((a.label.clone(), hit));
    }
    controls.push(("nape".into(), nape));
    let pole = unit(POLE);
    let ahead = [0.0, -1.0, 0.0];
    let up = unit(sub(ahead, scale(pole, dot(pole, ahead))));
    let right = cross(pole, up);
    let polar = |d: Point| -> (f64, f64) { (dot(d, right).atan2(dot(d, up)), dot(d, pole).clamp(-1.0, 1.0).acos()) };
    let mut marks: Vec<(f64, f64)> = controls.iter().map(|(_, q)| polar(unit(sub(*q, centre)))).collect();
    marks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (first, last) = (marks[0], marks[marks.len() - 1]);
    let mut ring = vec![(last.0 - TAU, last.1)];
    ring.extend_from_slice(&marks);
    ring.push((first.0 + TAU, first.1));
    let mut edge = vec![0.0f64; EDGE_SAMPLES];
    for (i, e) in edge.iter_mut().enumerate() {
        let b = -PI + TAU * i as f64 / EDGE_SAMPLES as f64;
        let j = ring.partition_point(|m| m.0 <= b).clamp(1, ring.len() - 1);
        let (lo, hi) = (ring[j - 1], ring[j]);
        let t = if hi.0 > lo.0 { (b - lo.0) / (hi.0 - lo.0) } else { 0.0 };
        *e = lo.1 + (hi.1 - lo.1) * t.clamp(0.0, 1.0);
    }
    smooth_periodic(&mut edge, 12);
    let edge_at = |b: f64| -> f64 {
        let x = (b + PI).rem_euclid(TAU) / TAU * EDGE_SAMPLES as f64;
        let i = x.floor() as usize % EDGE_SAMPLES;
        let j = (i + 1) % EDGE_SAMPLES;
        edge[i] + (edge[j] - edge[i]) * (x - x.floor())
    };
    let perimeter: f64 = (0..controls.len()).map(|i| {
        let (a, b) = (controls[i].1, controls[(i + 1) % controls.len()].1);
        norm(sub(b, a))
    }).sum::<f64>();
    let radius = controls.iter().map(|(_, q)| norm(sub(*q, centre))).sum::<f64>() / controls.len() as f64;
    let n = ((perimeter / (4.0 * p.spacing)).round() as usize).clamp(6, 48);
    let mean_edge = edge.iter().sum::<f64>() / edge.len() as f64;
    let inner = 0.35;
    let rings = ((mean_edge * radius * (1.0 - inner) / p.spacing).round() as usize).clamp(4, 60);
    let reach = controls.iter().map(|(_, q)| norm(sub(*q, centre))).fold(0.0, f64::max) + 0.04 * k;
    let mut misses = 0usize;
    let mut cap = {
        let misses = &mut misses;
        let mut at = |rho: f64, b: f64| -> Point {
            let a = rho * edge_at(b);
            let d = add(scale(pole, a.cos()), scale(add(scale(up, b.cos()), scale(right, b.sin())), a.sin()));
            match from_outside(f, centre, d, reach, p.ease) {
                Some(q) => q,
                None => {
                    *misses += 1;
                    add(centre, scale(d, radius + p.ease))
                }
            }
        };
        Piece::polar("cap", n, rings, inner, p.ease, &mut at)
    };
    cap.relax(f, 10, 0.5);
    let mut pieces = vec![cap];
    let size = |r: [f64; 3]| r.map(|x| x * k);
    let mut tie = json!({});
    if p.chin {
        let knot_r = size([0.022, 0.018, 0.016]);
        let under = add(chin, [0.0, 0.01 * k, -0.015 * k]);
        let knot = parts::knot(f, "knot", under, [1.0, 0.0, 0.0], knot_r, p.ease, 4);
        let centre_k = knot.positions.iter().fold([0.0; 3], |a, &q| add(a, q));
        let centre_k = scale(centre_k, 1.0 / knot.positions.len() as f64);
        for (i, s) in strap_start.iter().enumerate() {
            let mid = f.keep_out(scale(add(add(*s, centre_k), [0.0, 0.0, -0.01 * k]), 0.5), p.ease + LAYER_M);
            let piece = parts::strap(f, if i == 0 { "left strap" } else { "right strap" }, &[*s, mid, centre_k], false, parts::Band { width: (0.045 * k, 0.03 * k), across: 4 }, p.ease + LAYER_M, p.spacing);
            pieces.push(piece);
        }
        let low = centre_k[2] - knot_r[1] * 0.6;
        for (i, x) in [-0.012 * k, 0.012 * k].iter().enumerate() {
            let strip = Strip { top: Top::Point([centre_k[0] + x, centre_k[1] - knot_r[2] * 0.2, low]), centre_x: centre_k[0] + x, h: [0.0, -1.0, 0.0], bottom_z: low - 0.08 * k, width: (0.026 * k, 0.018 * k), splay: x * 0.8, cols: 3, spacing: p.spacing, ease: p.ease + LAYER_M, tilt: 0.15 };
            pieces.push(parts::hanging(f, if i == 0 { "right end" } else { "left end" }, &strip, centre_k[1])?);
        }
        let blade = blade_z(f)?;
        let bottom = nape[2] - p.tail * (nape[2] - blade).max(0.05 * k);
        let strip = Strip { top: Top::Surface(nape[2] + 0.015 * k), centre_x: centre[0], h: [0.0, 1.0, 0.0], bottom_z: bottom, width: (0.14 * k, 0.012 * k), splay: 0.0, cols: 9, spacing: p.spacing, ease: p.ease + LAYER_M, tilt: 0.3 };
        pieces.push(parts::hanging(f, "point", &strip, nape[1])?);
        pieces.push(knot);
        tie = json!({"tie": "chin", "knot_radii_mm": knot_r.map(|x| (x * 1e4).round() / 10.0), "point_bottom_z_m": bottom, "shoulder_blades": "half way from neck_01 to spine_03"});
    } else {
        let knot_r = size([0.028, 0.02, 0.012]);
        let knot = parts::knot(f, "knot", nape, [1.0, 0.0, 0.0], knot_r, p.ease, 4);
        let centre_k = scale(knot.positions.iter().fold([0.0; 3], |a, &q| add(a, q)), 1.0 / knot.positions.len() as f64);
        let blade = blade_z(f)?;
        let low = centre_k[2] - knot_r[1] * 0.5;
        let bottom = low - p.tail * (nape[2] - blade).max(0.05 * k);
        for (i, x) in [-0.016 * k, 0.016 * k].iter().enumerate() {
            let strip = Strip { top: Top::Point([centre_k[0] + x, centre_k[1] + knot_r[2] * 0.3, low]), centre_x: centre_k[0] + x, h: [0.0, 1.0, 0.0], bottom_z: bottom, width: (0.05 * k, 0.034 * k), splay: x * 1.2, cols: 4, spacing: p.spacing, ease: p.ease, tilt: 0.3 };
            pieces.push(parts::hanging(f, if i == 0 { "right tail" } else { "left tail" }, &strip, centre_k[1])?);
        }
        pieces.push(knot);
        tie = json!({"tie": "nape", "knot_radii_mm": knot_r.map(|x| (x * 1e4).round() / 10.0), "tail_bottom_z_m": bottom, "shoulder_blades": "half way from neck_01 to spine_03"});
    }
    for piece in pieces.iter_mut() {
        if piece.corner_uvs.is_none() {
            if piece.name != "cap" {
                piece.relax(f, 3, 0.3);
            }
            piece.face_out(f);
            piece.flatten(400);
        }
    }
    let report = json!({"head_scale_to_adult": (k * 1000.0).round() / 1000.0, "ears": if p.ears_over { "over" } else { "behind" }, "ears_found": ears_found,
                        "anchors_mirrored": mirrored, "cap": {"columns": 4 * n, "rings": rings, "inner_grid": n, "rays_missed": misses, "pole": pole},
                        "edge": controls.iter().map(|(name, q)| {
                            let (b, a) = polar(unit(sub(*q, centre)));
                            json!({"at": name, "point_m": q.map(|x| (x * 1e4).round() / 1e4), "around_deg": (b.to_degrees() * 10.0).round() / 10.0, "from_pole_deg": (a.to_degrees() * 10.0).round() / 10.0})
                        }).collect::<Vec<_>>(),
                        "centre_m": centre,
                        "front_below_hairline_mm": p.front * 1000.0, "tie": tie,
                        "method": "a cap over the skull: a quad disk (an inner grid and rings out to the edge) around a pole opposite the edge's mean direction from the head's centre (the ears' mid point); each vertex is the outermost exit of a ray from that centre (over the ears when they are covered, the skull alone when they are not), moved out to the ease, then smoothed and kept at the ease; the edge runs through the hairline lowered by front_mm on the forehead, the face's side landmarks moved back, the ears (from the ears skin region) and the nape (the scalp region's lowest point at the back); a knot is an ellipsoid of quads at the tie point; straps, tails and ends hang or lie taut on the body, a layer over the cap"});
    Ok((Cloth { pieces }, report))
}
