use gf_core::game_mesh::Point;
use serde_json::{Value, json};

use super::cloth::{Cloth, Piece};
use super::drape;
use super::figure::Figure;
use super::parts::{self, Strip, Top};
use std::f64::consts::PI;

use crate::tasks::groom::{add, scale};

pub struct Apron {
    pub length: f64,
    pub width: f64,
    pub flare_deg: f64,
    pub bib: bool,
    pub ease: f64,
    pub spacing: f64,
}

const ADULT_TORSO_M: f64 = 0.5;
const PANEL_HALF: f64 = 0.95;
const BIB_PLANES: usize = 9;
const BIB_HALF: f64 = 0.62;
const BAND_GAP_DEG: f64 = 7.0;
const LAYER_M: f64 = 0.003;
const WAIST_UP: f64 = 0.35;
const SKIRT_PLANES: usize = 61;
const SKIRT_REACH_DEG: f64 = 165.0;
const STAND_OFF: f64 = 0.5;

fn on_axis(origin: Point, angle: f64, a: f64, z: f64) -> Point {
    let h = drape::horizontal(angle);
    [origin[0] + h[0] * a, origin[1] + h[1] * a, z]
}

struct Front {
    drape: drape::Drape,
}

impl Front {
    fn new(f: &Figure, origin: Point, half: f64, band: (f64, f64), planes: usize, chain: drape::Chain, ease: f64) -> Result<Front, String> {
        let ahead = [0.0, -1.0, 0.0];
        let mut qs = Vec::with_capacity(planes);
        let mut curves = Vec::with_capacity(planes);
        for k in 0..planes {
            let x = -half + 2.0 * half * k as f64 / (planes - 1) as f64;
            let o = [origin[0] + x, origin[1], 0.0];
            let pts = f.section(o, ahead, band);
            let c = chain(&pts).ok_or_else(|| format!("no body surface in front at {:.0} mm across", x * 1000.0))?;
            qs.push(x);
            curves.push(drape::Curve::new(o, ahead, &drape::offset(&c, ease)));
        }
        Ok(Front { drape: drape::Drape { qs, curves, period: None } })
    }

    fn clamp(&self, x: f64) -> f64 {
        x.clamp(self.drape.qs[0], *self.drape.qs.last().unwrap())
    }

    fn at(&self, x: f64, s: f64) -> Point {
        let q = self.clamp(x);
        let p = self.drape.at(q, s);
        [p[0] + x - q, p[1], p[2]]
    }

    fn total(&self, x: f64) -> f64 {
        self.drape.total(self.clamp(x))
    }
}

pub struct Skirt {
    angles: Vec<f64>,
    curves: Vec<drape::Curve>,
    front: usize,
}

impl Skirt {
    pub fn new(f: &Figure, origin: Point, waist: f64, floor: f64, tolerance: f64, ease: f64, tilt: f64) -> Result<Skirt, String> {
        let reach = SKIRT_REACH_DEG.to_radians();
        let (mut angles, mut curves) = (Vec::new(), Vec::new());
        let mut front = None;
        for k in 0..SKIRT_PLANES {
            let a = PI - reach + 2.0 * reach * k as f64 / (SKIRT_PLANES - 1) as f64;
            let h = drape::horizontal(a);
            let pts = f.section(origin, h, (floor, waist + 0.05));
            let Some(start) = drape::outermost(&pts, waist, tolerance) else { continue };
            if k == SKIRT_PLANES / 2 {
                front = Some(angles.len());
            }
            angles.push(a);
            curves.push(drape::Curve::new(origin, h, &drape::offset(&drape::flare(&drape::hang(&pts, [start, waist], floor), tilt), ease)));
        }
        let front = front.ok_or("no body surface at the front of the waist")?;
        Ok(Skirt { angles, curves, front })
    }

    pub fn length(&self, hem_z: f64) -> f64 {
        self.curves[self.front].arc_to(hem_z)
    }

    pub fn row(&self, t: f64, hem_z: f64) -> (Vec<Point>, Vec<f64>) {
        let points: Vec<Point> = self.curves.iter().map(|c| c.at(t * c.arc_to(hem_z))).collect();
        let mut along = vec![0.0; points.len()];
        for k in self.front + 1..points.len() {
            along[k] = along[k - 1] + horizontal_gap(points[k], points[k - 1]);
        }
        for k in (0..self.front).rev() {
            along[k] = along[k + 1] - horizontal_gap(points[k], points[k + 1]);
        }
        (points, along)
    }

    pub fn reach(&self) -> (f64, f64) {
        (self.angles[0], *self.angles.last().unwrap())
    }
}

fn horizontal_gap(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

pub fn along(row: &(Vec<Point>, Vec<f64>), w: f64) -> Point {
    let (points, cum) = row;
    let n = cum.len();
    let j = cum.partition_point(|&c| c < w).clamp(1, n - 1);
    let span = cum[j] - cum[j - 1];
    let f = if span > 1e-12 { (w - cum[j - 1]) / span } else { 0.0 };
    let (a, b) = (points[j - 1], points[j]);
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f]
}

pub fn make(figure: &mut Figure, p: &Apron) -> Result<(Cloth, Value), String> {
    let pelvis = figure.joint("pelvis")?;
    let (s2, s3, neck) = (figure.joint("spine_02")?, figure.joint("spine_03")?, figure.joint("neck_01")?);
    let knee = scale(add(figure.joint("calf_l")?, figure.joint("calf_r")?), 0.5);
    let k = (neck[2] - pelvis[2]) / ADULT_TORSO_M;
    let arms = figure.arms(k)?;
    figure.leave_out(&arms);
    let f: &Figure = figure;
    let waist = s2[2] + WAIST_UP * (s3[2] - s2[2]);
    let origin = [0.5 * (pelvis[0] + s2[0]), 0.5 * (pelvis[1] + s2[1]), 0.0];
    let tolerance = 0.004 * k.max(0.5);
    let side = |x: f64| -> Result<f64, String> {
        let pts = f.section(origin, [x, 0.0, 0.0], (waist - 0.02, waist + 0.02));
        drape::innermost(&pts, waist, tolerance).ok_or_else(|| "no body surface at the side of the waist".to_string())
    };
    let half_waist = side(1.0)?.min(side(-1.0)?);
    let hem_z = waist - p.length * (waist - knee[2]);
    let tilt = STAND_OFF * p.flare_deg.to_radians();
    let skirt = Skirt::new(f, origin, waist, knee[2] - 0.3, tolerance, p.ease, tilt)?;
    let half = (PANEL_HALF * half_waist * p.width).min(0.97 * half_waist * 1.6);
    let length = skirt.length(hem_z);
    let grow = length * p.flare_deg.to_radians().tan();
    let waist_r = 1.15 * half_waist;
    let cols = ((2.0 * half / p.spacing).round() as usize).clamp(8, 200) + 1;
    let rows = ((length / p.spacing).round() as usize).clamp(4, 200) + 1;
    let row_points: Vec<(Vec<Point>, Vec<f64>)> = (0..rows).map(|i| skirt.row(i as f64 / (rows - 1) as f64, hem_z)).collect();
    let mut panel = Piece::grid("panel", rows, cols, p.ease, |i, j| {
        let t = i as f64 / (rows - 1) as f64;
        let u = j as f64 / (cols - 1) as f64 - 0.5;
        along(&row_points[i], u * 2.0 * (half + grow * t))
    });
    panel.relax(f, 6, 0.35);
    let band_w = 0.038 * k;
    let band_ease = p.ease + LAYER_M;
    let band_cols = (((360.0 - 2.0 * BAND_GAP_DEG).to_radians() * waist_r / p.spacing).round() as usize).clamp(24, 400);
    let band_rows = 3usize;
    let mut band_ring: Vec<Vec<Point>> = Vec::with_capacity(band_cols);
    let mut band_miss = 0usize;
    for j in 0..band_cols {
        let phi = (BAND_GAP_DEG + (360.0 - 2.0 * BAND_GAP_DEG) * j as f64 / (band_cols - 1) as f64).to_radians();
        let pts = f.section(origin, drape::horizontal(phi), (waist - band_w, waist + band_w));
        let mut col = Vec::with_capacity(band_rows);
        for i in 0..band_rows {
            let z = waist + band_w * (0.5 - i as f64 / (band_rows - 1) as f64);
            let a = drape::innermost(&pts, z, tolerance).unwrap_or_else(|| {
                band_miss += 1;
                waist_r
            });
            col.push(on_axis(origin, phi, a + band_ease, z));
        }
        band_ring.push(col);
    }
    let mut band = Piece::grid("waist band", band_rows, band_cols, band_ease, |i, j| band_ring[j][i]);
    band.relax(f, 4, 0.3);
    let back_pts = f.section(origin, drape::horizontal(0.0), (waist - 0.02, waist + 0.02));
    let back_a = drape::innermost(&back_pts, waist, tolerance).ok_or("no body surface at the back of the waist")?;
    let r = [0.03 * k, 0.022 * k, 0.018 * k];
    let knot = parts::knot(f, "knot", on_axis(origin, 0.0, back_a, waist), [1.0, 0.0, 0.0], r, band_ease, 4);
    let c = scale(knot.positions.iter().fold([0.0; 3], |a, &q| add(a, q)), 1.0 / knot.positions.len() as f64);
    let mut pieces = vec![panel, band];
    let low = c[2] - r[1] * 0.6;
    for (i, x) in [-0.025 * k, 0.025 * k].iter().enumerate() {
        let strip = Strip { top: Top::Point([c[0] + x, c[1] + r[2] * 0.3, low]), centre_x: c[0] + x, h: [0.0, 1.0, 0.0], bottom_z: low - 0.24 * k, width: (0.034 * k, 0.03 * k), splay: x * 1.5, cols: 3, spacing: p.spacing, ease: band_ease, tilt: 0.2 };
        pieces.push(parts::hanging(f, if i == 0 { "right tie" } else { "left tie" }, &strip, c[1])?);
    }
    pieces.push(knot);
    let mut bib_report = Value::Null;
    if p.bib {
        let top_z = s3[2] + 0.5 * (neck[2] - s3[2]);
        let bib_half = BIB_HALF * half_waist * p.width.clamp(0.5, 1.5);
        let bd = Front::new(f, origin, bib_half, (waist - 0.02, top_z + 0.02), BIB_PLANES, &|pts: &[[f64; 2]]| {
            let from = [drape::outermost(pts, waist, tolerance)?, waist];
            let to = [drape::outermost(pts, top_z, tolerance)?, top_z];
            Some(drape::taut(pts, from, to))
        }, p.ease)?;
        let bib_len = bd.total(0.0);
        let bib_cols = ((2.0 * bib_half / p.spacing).round() as usize).clamp(6, 120) + 1;
        let bib_rows = ((bib_len / p.spacing).round() as usize).clamp(4, 120) + 1;
        let mut bib = Piece::grid("bib", bib_rows, bib_cols, p.ease, |i, j| {
            let x = (j as f64 / (bib_cols - 1) as f64 - 0.5) * 2.0 * bib_half;
            bd.at(x, i as f64 / (bib_rows - 1) as f64 * bd.total(x))
        });
        bib.relax(f, 6, 0.35);
        let corner = |j: usize| bib.positions[(bib_rows - 1) * bib_cols + j];
        let (left, right) = if corner(0)[0] > corner(bib_cols - 1)[0] { (corner(0), corner(bib_cols - 1)) } else { (corner(bib_cols - 1), corner(0)) };
        let neck_origin = [neck[0], neck[1], 0.0];
        let ring = |angle: f64, z: f64| -> Result<Point, String> {
            let pts = f.section(neck_origin, drape::horizontal(angle), (z - 0.02, z + 0.02));
            let a = drape::innermost(&pts, z, tolerance).ok_or("no neck surface for the bib's strap")?;
            Ok(f.keep_out(on_axis(neck_origin, angle, a, z), p.ease))
        };
        let strap_z = neck[2] + 0.01 * k;
        let keys = [right, ring(-100f64.to_radians(), strap_z)?, ring(-45f64.to_radians(), strap_z + 0.01 * k)?, ring(0.0, strap_z + 0.015 * k)?, ring(45f64.to_radians(), strap_z + 0.01 * k)?, ring(100f64.to_radians(), strap_z)?, left];
        let strap = parts::strap(f, "neck strap", &keys, true, parts::Band { width: (0.025 * k, 0.025 * k), across: 3 }, p.ease + LAYER_M, p.spacing);
        bib_report = json!({"top_z_m": top_z, "half_width_m": bib_half, "rows": bib_rows, "columns": bib_cols});
        pieces.insert(1, bib);
        pieces.push(strap);
    }
    for piece in pieces.iter_mut() {
        if piece.corner_uvs.is_none() {
            if piece.name.ends_with("tie") {
                piece.relax(f, 3, 0.3);
            }
            piece.face_out(f);
            piece.flatten(500);
        }
    }
    let report = json!({"torso_scale_to_adult": (k * 1000.0).round() / 1000.0, "waist_z_m": waist, "hem_z_m": hem_z, "knee_z_m": knee[2], "panel": {"rows": rows, "columns": cols, "half_width_m": half, "hem_widens_m": grow, "hem_tilt_deg": tilt.to_degrees(), "planes": skirt.angles.len(), "planes_from_deg": skirt.reach().0.to_degrees(), "planes_to_deg": skirt.reach().1.to_degrees(), "length_m": length, "waist_half_width_m": half_waist},
                        "band": {"columns": band_cols, "width_m": band_w, "missed": band_miss}, "bib": bib_report,
                        "placed_by": {"waist": "spine_02, a third of the way up to spine_03", "hem": "calf_l and calf_r (the knees)", "bib_top": "half way from spine_03 to neck_01", "strap": "neck_01"},
                        "method": "a panel hung from the waist round the body: in vertical planes through the waist's centre (one every few degrees, round the front and sides) the cloth falls from the waist like a string, over the belly, hips and thighs and down below them, eased off the body and, below its widest point, leaning out by half the flare angle, so the hem stands off the legs; each row of the panel is laid along the cloth's line round the body at its height, so it spans the front from hip to hip and, as it widens by the flare towards the hem, wraps round the hips and legs like a cone rather than spreading flat; the arms are left out of the drape so an A-pose hand does not hold the cloth out; a band round the waist (a layer over the panel) ends in a knot at the back with two ties hanging; a bib, when asked, is pulled taut from the waist up over the chest and held by a strap round the back of the neck"});
    Ok((Cloth { pieces }, report))
}
