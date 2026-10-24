use std::f64::consts::PI;

use serde_json::{Value, json};

use super::cloth::{Cloth, Piece};
use super::drape;
use super::figure::Figure;
use super::parts::{self, Strip, Top};
use crate::tasks::groom::{add, scale, sub};

pub struct Shawl {
    pub back: f64,
    pub front: f64,
    pub knot: bool,
    pub ease: f64,
    pub spacing: f64,
}

const ADULT_TORSO_M: f64 = 0.5;
const NECKLINE_DEG: f64 = 150.0;
const CROSS_DEG: f64 = 215.0;
const CROSS_GAP_M: f64 = 0.004;
const PLANE_STEP_DEG: f64 = 3.0;

pub fn make(f: &Figure, p: &Shawl) -> Result<(Cloth, Value), String> {
    let neck = f.joint("neck_01")?;
    let pelvis = f.joint("pelvis")?;
    let chest = f.joint("spine_03")?;
    let mid_back = f.joint("spine_02")?;
    let (arm_l, arm_r) = (f.joint("upperarm_l")?, f.joint("upperarm_r")?);
    let (elbow_l, elbow_r) = (f.joint("lowerarm_l")?, f.joint("lowerarm_r")?);
    let k = (neck[2] - pelvis[2]) / ADULT_TORSO_M;
    let origin = [neck[0], neck[1], 0.0];
    let z0 = neck[2];
    let angles: Vec<f64> = (0..(360.0 / PLANE_STEP_DEG) as usize).map(|i| (-180.0 + i as f64 * PLANE_STEP_DEG).to_radians()).collect();
    let start = |pts: &[[f64; 2]], _a: f64| drape::innermost(pts, z0, 0.006 * k.max(0.5)).map(|a| [a, z0]);
    let d = drape::around(f, origin, &angles, (pelvis[2] - 0.2, z0 + 0.3), &start, p.ease, Some(2.0 * PI))?;
    let deg = |x: f64| x.to_radians();
    let back_len = d.arc_to(0.0, mid_back[2] + (1.0 - p.back) * (z0 - mid_back[2])).max(0.05 * k) * if p.back > 1.0 { p.back } else { 1.0 };
    let arm_z = (arm_l[2] + elbow_l[2] + arm_r[2] + elbow_r[2]) / 4.0;
    let side_len = 0.5 * (d.arc_to(deg(90.0), arm_z) + d.arc_to(deg(-90.0), arm_z));
    let knot_z = chest[2];
    let knot_len = d.arc_to(deg(180.0), knot_z);
    let tip = if p.knot { 180.0 } else { CROSS_DEG };
    let tip_len = if p.knot { knot_len } else { knot_len + 0.08 * k * p.front.max(0.2) };
    let top = |psi: f64| -> f64 {
        let a = psi.abs();
        if a <= NECKLINE_DEG { 0.0 } else { tip_len * (a - NECKLINE_DEG) / (tip - NECKLINE_DEG) }
    };
    let bottom = |psi: f64| -> f64 {
        let a = psi.abs();
        if a <= 90.0 { back_len + (side_len - back_len) * a / 90.0 } else { side_len + (tip_len - side_len) * ((a - 90.0) / (tip - 90.0)) }
    };
    let cut = 1.2 * PLANE_STEP_DEG.min(8.0);
    let span = tip - cut;
    let neck_r = d.curves[angles.len() / 2].at(0.0);
    let neck_r = super::cloth::norm(sub([neck_r[0], neck_r[1], 0.0], origin));
    let cols = ((2.0 * span.to_radians() * (neck_r + 0.05 * k) / p.spacing).round() as usize).clamp(24, 200);
    let rows = ((back_len.max(side_len).max(tip_len) / p.spacing).round() as usize).clamp(8, 120) + 1;
    let gap = |psi: f64| if p.knot { 0.0 } else { CROSS_GAP_M * ((psi - 120.0) / 20.0).clamp(0.0, 1.0) };
    let mut shawl = Piece::grid("shawl", rows, cols, p.ease, |i, j| {
        let psi = -span + 2.0 * span * j as f64 / (cols - 1) as f64;
        let t = i as f64 / (rows - 1) as f64;
        let s = top(psi) + (bottom(psi) - top(psi)) * t;
        let q = d.at(deg(psi), s);
        let extra = gap(psi);
        if extra > 0.0 { f.keep_out(q, p.ease + extra) } else { q }
    });
    for (v, e) in shawl.ease.iter_mut().enumerate() {
        let psi = -span + 2.0 * span * (v % cols) as f64 / (cols - 1) as f64;
        *e = p.ease + gap(psi);
    }
    shawl.relax(f, 6, 0.35);
    let mut pieces = vec![shawl];
    let mut tie = json!({"tie": if p.knot { "knot" } else { "crossed" }, "tip_degrees": tip});
    if p.knot {
        let r = [0.04 * k, 0.03 * k, 0.017 * k];
        let at = d.at(deg(180.0), knot_len);
        let knot = parts::knot(f, "knot", at, [1.0, 0.0, 0.0], r, p.ease + CROSS_GAP_M, 4);
        let c = scale(knot.positions.iter().fold([0.0; 3], |a, &q| add(a, q)), 1.0 / knot.positions.len() as f64);
        let low = c[2] - r[1] * 0.6;
        let waist = f.joint("spine_01")?[2];
        let bottom_z = low - p.front * (low - waist).max(0.05 * k);
        for (i, x) in [-0.03 * k, 0.03 * k].iter().enumerate() {
            let strip = Strip { top: Top::Point([c[0] + x, c[1] - r[2] * 0.3, low]), centre_x: c[0] + x, h: [0.0, -1.0, 0.0], bottom_z, width: (0.05 * k, 0.03 * k), splay: x * 0.8, cols: 4, spacing: p.spacing, ease: p.ease + CROSS_GAP_M, tilt: 0.15 };
            pieces.push(parts::hanging(f, if i == 0 { "right end" } else { "left end" }, &strip, c[1])?);
        }
        pieces.push(knot);
        tie["knot_height_m"] = json!(c[2]);
        tie["ends_bottom_m"] = json!(bottom_z);
    }
    for piece in pieces.iter_mut() {
        if piece.corner_uvs.is_none() {
            if piece.name != "shawl" {
                piece.relax(f, 3, 0.3);
            }
            piece.face_out(f);
            piece.flatten(500);
        }
    }
    let report = json!({"torso_scale_to_adult": (k * 1000.0).round() / 1000.0, "neckline_z_m": z0, "back_depth_m": back_len, "side_depth_m": side_len, "front_to_knot_m": knot_len,
                        "grid": {"rows": rows, "columns": cols}, "tie": tie,
                        "placed_by": {"neckline": "neck_01", "back_point": "spine_02 (mid-back)", "sides": "half way from upperarm to lowerarm", "knot": "spine_03 (chest)", "ends": "spine_01"},
                        "method": "a triangle folded over the shoulders, laid out around the neck: every 3 degrees around the neck bone a vertical half-plane cuts the body, and in it the cloth hangs from the neck's surface at the neckline like a string (over the shoulder, along the upper arm, over the chest or the back, then straight down where nothing holds it), eased off the body; the cloth's outline in that space is the folded edge round the neck, the point at mid-back, the depth over the upper arms and the two front ends meeting at the chest (a knot with two hanging ends, or crossed over each other with one end a layer above), then smoothed and kept at the ease"});
    Ok((Cloth { pieces }, report))
}
