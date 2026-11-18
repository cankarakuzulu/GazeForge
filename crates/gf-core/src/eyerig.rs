use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use gf_geom::lids::Eye;

use crate::fit::{self, Point, Similarity, add, dot, norm, scale, sub};
use crate::head::HeadOnly;

pub const FORMAT: &str = "gazeforge.eyerig/3";
pub const FORMAT_V2: &str = "gazeforge.eyerig/2";
pub const SEAT_FITTED: &str = "front-rim/1";
pub const SEAT_GIVEN: &str = "given/1";
pub const INTERIOR_METHOD: &str = "socket-flood/1";
pub const INTERIOR_ENCODING: &str = "u32le-ascending";
pub const SEAT_GAP_MM: f64 = 0.6;
pub const LID_CLEARANCE_MM: f64 = 0.3;
pub const LID_CLEARANCE_RANGE_MM: [f64; 2] = [0.0, 2.0];
pub const FOLLOW_HELPER: &str = "makehuman-helper/1";
pub const FOLLOW_NONE: &str = "none";
pub const OFFSET_MM_RANGE: f64 = 15.0;
pub const ROTATION_DEG_RANGE: f64 = 45.0;
pub const SCALE_RANGE: [f64; 2] = [0.5, 1.5];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sides<T> {
    pub left: T,
    pub right: T,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub shift_m: Point,
    pub skin_vertices: usize,
    pub skin_p50_mm: f64,
    pub skin_p95_mm: f64,
    pub macro_mode: Option<String>,
    pub macro_files_applied: usize,
    pub macro_files_missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EyeRigManifest {
    pub format: String,
    pub catalog: String,
    pub source: String,
    pub axes: String,
    pub registration: Registration,
    pub helpers: Sides<Vec<Point>>,
    pub targets: BTreeMap<String, Sides<Option<Vec<Point>>>>,
    pub missing: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<Seat>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GapStats {
    pub median: f64,
    pub p10: f64,
    pub p90: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InteriorRef {
    pub blob: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeatSide {
    pub offset_mm: Point,
    pub rim: Vec<Point>,
    pub rim_vertices: usize,
    pub opening_px: usize,
    pub gap_mm: GapStats,
    pub interior: InteriorRef,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seat {
    pub method: String,
    pub radius_mm: f64,
    pub gap_mm: f64,
    pub rim_settings: gf_geom::eye_seat::RimSettings,
    pub interior_method: String,
    pub interior_encoding: String,
    pub interior_settings: gf_geom::eye_seat::InteriorSettings,
    pub vertices: usize,
    pub definition: String,
    pub left: SeatSide,
    pub right: SeatSide,
}

pub fn helper_centre(helper: &[Point]) -> Point {
    let n = helper.len().max(1) as f64;
    [0, 1, 2].map(|k| helper.iter().map(|p| p[k]).sum::<f64>() / n)
}

pub fn helper_radius(helper: &[Point]) -> f64 {
    let c = helper_centre(helper);
    helper.iter().map(|p| norm(sub(*p, c))).sum::<f64>() / helper.len().max(1) as f64
}

fn to_frame(frame: &EyeFrame, v: Point) -> Point {
    [dot(v, frame.out), dot(v, frame.up), dot(v, frame.forward)]
}

fn from_frame(frame: &EyeFrame, mm: Point) -> Point {
    [0, 1, 2].map(|k| (mm[0] * frame.out[k] + mm[1] * frame.up[k] + mm[2] * frame.forward[k]) / 1000.0)
}

impl Seat {
    pub fn side(&self, left: bool) -> &SeatSide {
        if left { &self.left } else { &self.right }
    }

    pub fn offset_mm(&self, rig: &EyeRigManifest, left: bool, gaze: Point, radius_mm: f64) -> Point {
        let side = self.side(left);
        if (radius_mm - self.radius_mm).abs() < 1e-9 {
            return side.offset_mm;
        }
        let helper = helper_centre(if left { &rig.helpers.left } else { &rig.helpers.right });
        let frame = eye_frame(helper, gaze);
        let start = add(helper, from_frame(&frame, side.offset_mm));
        let gap = self.gap_mm / 1000.0;
        let at = |r_mm: f64| to_frame(&frame, scale(sub(gf_geom::eye_seat::fit_centre(&side.rim, start, r_mm / 1000.0, gap), helper), 1000.0));
        let (here, there) = (at(self.radius_mm), at(radius_mm));
        [0, 1, 2].map(|k| side.offset_mm[k] + there[k] - here[k])
    }
}

pub struct SeatOptions {
    pub radius_mm: f64,
    pub gap_mm: f64,
    pub rim: gf_geom::eye_seat::RimSettings,
    pub interior: gf_geom::eye_seat::InteriorSettings,
    pub given: Option<Sides<Point>>,
}

impl Default for SeatOptions {
    fn default() -> SeatOptions {
        SeatOptions { radius_mm: MODEL_RADIUS_MM, gap_mm: SEAT_GAP_MM, rim: Default::default(), interior: Default::default(), given: None }
    }
}

pub fn fit_seat(
    positions: &[Point],
    triangles: &[[u32; 3]],
    helpers: &Sides<Vec<Point>>,
    gaze: Point,
    options: &SeatOptions,
    put: &mut dyn FnMut(&[u8]) -> Result<String, String>,
) -> Result<Seat, String> {
    use gf_geom::eye_seat as es;
    let (r, gap) = (options.radius_mm / 1000.0, options.gap_mm / 1000.0);
    if !(MODEL_RADIUS_RANGE_MM[0]..=MODEL_RADIUS_RANGE_MM[1]).contains(&options.radius_mm) || !(0.0..=3.0).contains(&options.gap_mm) {
        return Err(format!("seat radius {} mm must be within [{}, {}] and the gap {} mm within [0, 3]", options.radius_mm, MODEL_RADIUS_RANGE_MM[0], MODEL_RADIUS_RANGE_MM[1], options.gap_mm));
    }
    let centres = [helper_centre(&helpers.left), helper_centre(&helpers.right)];
    let reach = options.interior.reach_mm / 1000.0;
    let near: Vec<bool> = positions.iter().map(|&p| centres.iter().any(|&c| norm(sub(p, c)) < reach + 0.002)).collect();
    let adjacency = es::Adjacency::new(positions.len(), triangles, |v| near[v as usize]);
    let normals = gf_geom::placement::angle_weighted_normals(positions, triangles);
    let mut sides = Vec::new();
    for (k, helper) in [&helpers.left, &helpers.right].into_iter().enumerate() {
        let name = if k == 0 { "left" } else { "right" };
        let c0 = centres[k];
        let frame = eye_frame(c0, gaze);
        let rim = es::front_rim(positions, c0, gaze, &options.rim).map_err(|e| format!("{name} eye: {e}"))?;
        let central: Vec<Point> = rim.central.iter().map(|&i| positions[i as usize]).collect();
        let start = add(c0, scale(frame.forward, helper_radius(helper) - r));
        let centre = match &options.given {
            Some(g) => add(c0, from_frame(&frame, if k == 0 { g.left } else { g.right })),
            None => es::fit_centre(&central, start, r, gap),
        };
        let gaps: Vec<f64> = central.iter().map(|p| (norm(sub(*p, centre)) - r) * 1000.0).collect();
        let inside = es::interior(positions, &normals, &adjacency, c0, gaze, &options.interior).map_err(|e| format!("{name} eye: {e}"))?;
        let bytes: Vec<u8> = inside.iter().flat_map(|i| i.to_le_bytes()).collect();
        let blob = crate::hash::reference(&put(&bytes)?);
        let round = |x: f64| (x * 1e4).round() / 1e4;
        sides.push(SeatSide {
            offset_mm: to_frame(&frame, scale(sub(centre, c0), 1000.0)).map(round),
            rim: central,
            rim_vertices: rim.rim.len(),
            opening_px: rim.opening_px,
            gap_mm: GapStats { median: es::percentile(&gaps, 0.5), p10: es::percentile(&gaps, 0.1), p90: es::percentile(&gaps, 0.9) },
            interior: InteriorRef { blob, count: inside.len() },
        });
    }
    let right = sides.pop().expect("two sides");
    let left = sides.pop().expect("two sides");
    Ok(Seat {
        method: if options.given.is_some() { SEAT_GIVEN.into() } else { SEAT_FITTED.into() },
        radius_mm: options.radius_mm,
        gap_mm: options.gap_mm,
        rim_settings: options.rim.clone(),
        interior_method: INTERIOR_METHOD.into(),
        interior_encoding: INTERIOR_ENCODING.into(),
        interior_settings: options.interior.clone(),
        vertices: positions.len(),
        definition: "offset_mm: the eye model's centre from the helper eyeball's centre in the eye frame (out from the midline, up, forward along the gaze), for a model of radius_mm; front-rim/1 fits it so the lid rim's central part (within rim_settings.central_mm of the eye's vertical line), seen from the front, lies at radius + gap_mm (Gauss-Newton), given/1 takes it as given; rim: those central rim points on the base; other radii refit from them. interior: the dense vertices of the eye socket and the inner lids (the lining), flooded from the socket's back over vertices whose normal faces the helper centre (dot(normal, unit(p - centre)) <= facing) within reach_mm; the lid tests skip them and test every other vertex in front of the eye whatever its normal".into(),
        left,
        right,
    })
}

pub fn decode_interior(bytes: &[u8], vertices: usize) -> Result<Vec<bool>, String> {
    if !bytes.len().is_multiple_of(4) {
        return Err(format!("an eye interior blob of {} bytes is not a list of u32", bytes.len()));
    }
    let mut mask = vec![false; vertices];
    for chunk in bytes.chunks_exact(4) {
        let i = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
        *mask.get_mut(i).ok_or_else(|| format!("an eye interior index {i} is outside the {vertices} dense vertices"))? = true;
    }
    Ok(mask)
}

fn one() -> f64 {
    1.0
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EyeAdjust {
    #[serde(default)]
    pub offset_mm: [f64; 3],
    #[serde(default)]
    pub rotation_deg: [f64; 3],
    #[serde(default = "one")]
    pub scale: f64,
}

impl Default for EyeAdjust {
    fn default() -> EyeAdjust {
        EyeAdjust { offset_mm: [0.0; 3], rotation_deg: [0.0; 3], scale: 1.0 }
    }
}

fn round_to(x: f64, step: f64) -> f64 {
    let r = (x / step).round() * step;
    if r == 0.0 { 0.0 } else { r }
}

impl EyeAdjust {
    pub fn canonical(&self) -> EyeAdjust {
        EyeAdjust { offset_mm: self.offset_mm.map(|x| round_to(x, 1e-4)), rotation_deg: self.rotation_deg.map(|x| round_to(x, 1e-4)), scale: round_to(self.scale, 1e-6) }
    }

    pub fn is_identity(&self) -> bool {
        self.offset_mm == [0.0; 3] && self.rotation_deg == [0.0; 3] && self.scale == 1.0
    }

    fn problems(&self, side: &str) -> Vec<String> {
        let mut out = Vec::new();
        if self.offset_mm.iter().any(|x| !x.is_finite() || x.abs() > OFFSET_MM_RANGE) {
            out.push(format!("eyeballs.{side}.offset_mm {:?} must be finite and within +-{OFFSET_MM_RANGE} mm", self.offset_mm));
        }
        if self.rotation_deg.iter().any(|x| !x.is_finite() || x.abs() > ROTATION_DEG_RANGE) {
            out.push(format!("eyeballs.{side}.rotation_deg {:?} must be finite and within +-{ROTATION_DEG_RANGE} degrees", self.rotation_deg));
        }
        if !(self.scale.is_finite() && (SCALE_RANGE[0]..=SCALE_RANGE[1]).contains(&self.scale)) {
            out.push(format!("eyeballs.{side}.scale {} is outside [{}, {}]", self.scale, SCALE_RANGE[0], SCALE_RANGE[1]));
        }
        out
    }
}

pub const MODEL_RADIUS_MM: f64 = 12.0;
pub const MODEL_RADIUS_RANGE_MM: [f64; 2] = [5.0, 20.0];

fn model_radius() -> f64 {
    MODEL_RADIUS_MM
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EyeModelChoice {
    pub id: String,
    #[serde(default = "model_radius")]
    pub radius_mm: f64,
}

fn yes() -> bool {
    true
}

fn is_yes(b: &bool) -> bool {
    *b
}

fn lid_clearance() -> f64 {
    LID_CLEARANCE_MM
}

fn is_lid_clearance(x: &f64) -> bool {
    *x == LID_CLEARANCE_MM
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EyeballSpec {
    pub follow: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<EyeModelChoice>,
    #[serde(default)]
    pub left: EyeAdjust,
    #[serde(default)]
    pub right: EyeAdjust,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub seat: bool,
    #[serde(default = "lid_clearance", skip_serializing_if = "is_lid_clearance")]
    pub lid_clearance_mm: f64,
}

impl EyeballSpec {
    pub fn new(follow: &str, rig: Option<String>, model: Option<EyeModelChoice>) -> EyeballSpec {
        EyeballSpec { follow: follow.into(), rig, model, left: EyeAdjust::default(), right: EyeAdjust::default(), seat: true, lid_clearance_mm: LID_CLEARANCE_MM }
    }

    pub fn canonical(&self) -> EyeballSpec {
        let model = self.model.as_ref().map(|m| EyeModelChoice { id: m.id.clone(), radius_mm: round_to(m.radius_mm, 1e-4) });
        EyeballSpec { left: self.left.canonical(), right: self.right.canonical(), model, lid_clearance_mm: round_to(self.lid_clearance_mm, 1e-4), ..self.clone() }
    }

    pub fn follows(&self) -> bool {
        self.follow == FOLLOW_HELPER
    }

    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        match self.follow.as_str() {
            FOLLOW_HELPER if self.rig.is_none() => out.push(format!("eyeballs.follow {FOLLOW_HELPER} needs eyeballs.rig, the eye rig of the catalog")),
            FOLLOW_HELPER | FOLLOW_NONE => {}
            other => out.push(format!("eyeballs.follow {other:?} is not one of {FOLLOW_HELPER}, {FOLLOW_NONE}")),
        }
        if let Some(Err(e)) = self.rig.as_deref().map(crate::hash::parse_reference) {
            out.push(format!("eyeballs.rig: {e}"));
        }
        if let Some(m) = &self.model {
            if crate::eye_inventory::model(&m.id).is_none() {
                out.push(format!("eyeballs.model.id {:?} is not in the eye inventory (eyes.inventory lists it)", m.id));
            }
            if !(m.radius_mm.is_finite() && (MODEL_RADIUS_RANGE_MM[0]..=MODEL_RADIUS_RANGE_MM[1]).contains(&m.radius_mm)) {
                out.push(format!("eyeballs.model.radius_mm {} is outside [{}, {}]", m.radius_mm, MODEL_RADIUS_RANGE_MM[0], MODEL_RADIUS_RANGE_MM[1]));
            }
            if self.rig.is_none() {
                out.push("eyeballs.model needs eyeballs.rig: the catalog's eye rig places the model's eyes on the base".into());
            }
        }
        if !(self.lid_clearance_mm.is_finite() && (LID_CLEARANCE_RANGE_MM[0]..=LID_CLEARANCE_RANGE_MM[1]).contains(&self.lid_clearance_mm)) {
            out.push(format!("eyeballs.lid_clearance_mm {} is outside [{}, {}]", self.lid_clearance_mm, LID_CLEARANCE_RANGE_MM[0], LID_CLEARANCE_RANGE_MM[1]));
        }
        out.extend(self.left.problems("left"));
        out.extend(self.right.problems("right"));
        out
    }
}

pub fn helper_sum(rig: &EyeRigManifest, terms: &[(&str, f64)]) -> Sides<Vec<Point>> {
    let n = |s: &Vec<Point>| vec![[0.0; 3]; s.len()];
    let mut out = Sides { left: n(&rig.helpers.left), right: n(&rig.helpers.right) };
    for &(id, w) in terms {
        let Some(t) = rig.targets.get(id) else { continue };
        for (acc, d) in [(&mut out.left, &t.left), (&mut out.right, &t.right)] {
            if let Some(d) = d {
                for (a, v) in acc.iter_mut().zip(d) {
                    *a = add(*a, scale(*v, w));
                }
            }
        }
    }
    out
}

pub struct EyeFrame {
    pub centre: Point,
    pub out: Point,
    pub up: Point,
    pub forward: Point,
}

fn unit(v: Point) -> Point {
    scale(v, 1.0 / norm(v).max(1e-300))
}

fn cross(a: Point, b: Point) -> Point {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn eye_frame(centre: Point, gaze: Point) -> EyeFrame {
    let forward = unit(gaze);
    let world_up = [0.0, 0.0, 1.0];
    let up = unit(sub(world_up, scale(forward, dot(world_up, forward))));
    let mut out = cross(up, forward);
    if out[0] * centre[0] < 0.0 {
        out = scale(out, -1.0);
    }
    EyeFrame { centre, out, up, forward }
}

fn axis_angle(axis: Point, deg: f64) -> [[f64; 3]; 3] {
    let a = unit(axis);
    let (s, c) = deg.to_radians().sin_cos();
    let t = 1.0 - c;
    [
        [t * a[0] * a[0] + c, t * a[0] * a[1] - s * a[2], t * a[0] * a[2] + s * a[1]],
        [t * a[0] * a[1] + s * a[2], t * a[1] * a[1] + c, t * a[1] * a[2] - s * a[0]],
        [t * a[0] * a[2] - s * a[1], t * a[1] * a[2] + s * a[0], t * a[2] * a[2] + c],
    ]
}

fn rotation_only(r: [[f64; 3]; 3]) -> Similarity {
    Similarity { scale: 1.0, rotation: r, translation: [0.0; 3] }
}

pub fn adjustment(frame: &EyeFrame, adjust: &EyeAdjust) -> Similarity {
    if adjust.is_identity() {
        return Similarity::identity();
    }
    let [pitch, yaw, roll] = adjust.rotation_deg;
    let rotation = rotation_only(axis_angle(cross(frame.forward, frame.up), pitch))
        .then(&rotation_only(axis_angle(cross(frame.forward, frame.out), yaw)))
        .then(&rotation_only(axis_angle(cross(frame.up, frame.out), roll)));
    let about = Similarity { scale: adjust.scale, rotation: rotation.rotation, translation: [0.0; 3] };
    let offset = [0, 1, 2].map(|k| (adjust.offset_mm[0] * frame.out[k] + adjust.offset_mm[1] * frame.up[k] + adjust.offset_mm[2] * frame.forward[k]) / 1000.0);
    let c = frame.centre;
    Similarity { translation: sub(add(c, offset), about.apply(c)), ..about }
}

pub fn eye_transform(helper_base: &[Point], helper_delta: &[Point], frame: &EyeFrame, adjust: &EyeAdjust) -> Result<Option<Similarity>, String> {
    let moved = helper_delta.iter().any(|d| *d != [0.0; 3]);
    if !moved && adjust.is_identity() {
        return Ok(None);
    }
    let follow = if moved {
        let target: Vec<Point> = helper_base.iter().zip(helper_delta).map(|(p, d)| add(*p, *d)).collect();
        fit::similarity(helper_base, &target, &vec![1.0; helper_base.len()], true)?
    } else {
        Similarity::identity()
    };
    Ok(Some(adjustment(frame, adjust).then(&follow)))
}

pub fn helper_spheres(rig: &EyeRigManifest, delta: Option<&Sides<Vec<Point>>>) -> Result<Sides<(Point, f64)>, String> {
    let one = |base: &[Point], d: Option<&Vec<Point>>| -> Result<(Point, f64), String> {
        if base.is_empty() {
            return Err("the eye rig has a side without helper vertices".into());
        }
        let n = base.len() as f64;
        let centre = scale(base.iter().fold([0.0; 3], |a, p| add(a, *p)), 1.0 / n);
        let radius = base.iter().map(|p| norm(sub(*p, centre))).sum::<f64>() / n;
        let zero = vec![[0.0; 3]; base.len()];
        let d = d.filter(|d| d.len() == base.len()).unwrap_or(&zero);
        Ok(match eye_transform(base, d, &eye_frame(centre, [0.0, -1.0, 0.0]), &EyeAdjust::default())? {
            Some(t) => (t.apply(centre), radius * t.scale),
            None => (centre, radius),
        })
    };
    Ok(Sides { left: one(&rig.helpers.left, delta.map(|d| &d.left))?, right: one(&rig.helpers.right, delta.map(|d| &d.right))? })
}

pub struct MacroTrace {
    pub changes: Vec<(String, f64)>,
    pub coef: [f64; 7],
    pub head_scale: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct PlacedEye {
    pub side: &'static str,
    pub centre: Point,
    pub radius: f64,
    pub moved: bool,
    pub scale: f64,
    pub rotation: [[f64; 3]; 3],
    pub translation: Point,
}

pub fn place_eyes(
    spec: &EyeballSpec,
    rig: Option<&EyeRigManifest>,
    weights: &BTreeMap<String, f64>,
    pin: Option<(&MacroTrace, &HeadOnly)>,
    eyes: &[Eye],
) -> Result<(Vec<Eye>, Vec<PlacedEye>), String> {
    let sides: Vec<usize> = eyes.iter().map(|e| usize::from(e.centre[0] < 0.0)).collect();
    if !eyes.is_empty() && (sides.len() != 2 || sides[0] == sides[1]) {
        return Err(format!("eyeballs need one eye on each side of the midline; the eyes file has {} eyes", eyes.len()));
    }
    let rig = if spec.follows() { Some(rig.ok_or("eyeballs follow the sockets but no eye rig was given")?) } else { None };
    let terms: Vec<(&str, f64)> = weights.iter().map(|(k, &w)| (k.as_str(), w)).collect();
    let changes: Vec<(&str, f64)> = pin.map(|(t, _)| t.changes.iter().map(|(k, w)| (k.as_str(), *w)).collect()).unwrap_or_default();
    let mut placed = Vec::with_capacity(eyes.len());
    let mut report = Vec::with_capacity(eyes.len());
    for (eye, &side) in eyes.iter().zip(&sides) {
        let adjust = if side == 0 { &spec.left } else { &spec.right };
        let frame = eye_frame(eye.centre, eye.gaze());
        let transform = match rig {
            Some(rig) => {
                let pick = |s: Sides<Vec<Point>>| if side == 0 { s.left } else { s.right };
                let base = if side == 0 { &rig.helpers.left } else { &rig.helpers.right };
                let mut delta = pick(helper_sum(rig, &terms));
                if let Some((t, head)) = pin {
                    let pinned = head.pin_points(base, &pick(helper_sum(rig, &changes)), &t.coef, t.head_scale);
                    for (d, p) in delta.iter_mut().zip(pinned) {
                        *d = add(*d, p);
                    }
                }
                eye_transform(base, &delta, &frame, adjust)?
            }
            None => (!adjust.is_identity()).then(|| adjustment(&frame, adjust)),
        };
        let t = transform.clone().unwrap_or_else(Similarity::identity);
        let moved = transform.map_or_else(|| eye.clone(), |t| eye.transformed(t.scale, t.rotation, t.translation));
        report.push(PlacedEye { side: if side == 0 { "left" } else { "right" }, centre: moved.centre, radius: moved.radius, moved: t != Similarity::identity(),
                                scale: t.scale, rotation: t.rotation, translation: t.translation });
        placed.push(moved);
    }
    Ok((placed, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(c: Point) -> Vec<Point> {
        (0..12).map(|i| {
            let a = i as f64 * 0.5;
            add(c, [0.012 * a.cos(), 0.004 * (i % 3) as f64, 0.012 * a.sin()])
        })
        .collect()
    }

    #[test]
    fn no_motion_and_no_adjustment_leave_the_eye_alone() {
        let c = [0.03, -0.12, 1.49];
        let f = eye_frame(c, [0.0, -1.0, 0.0]);
        assert!(eye_transform(&ring(c), &vec![[0.0; 3]; 12], &f, &EyeAdjust::default()).unwrap().is_none());
    }

    #[test]
    fn a_helper_translation_moves_the_eye_by_the_same_amount() {
        let c = [0.03, -0.12, 1.49];
        let f = eye_frame(c, [0.0, -1.0, 0.0]);
        let t = eye_transform(&ring(c), &vec![[0.0, 0.0, 0.006]; 12], &f, &EyeAdjust::default()).unwrap().unwrap();
        let moved = t.apply(c);
        assert!(norm(sub(moved, add(c, [0.0, 0.0, 0.006]))) < 1e-12, "{moved:?}");
    }

    #[test]
    fn the_frame_points_out_from_the_midline_on_both_sides() {
        for (x, sign) in [(0.03, 1.0), (-0.03, -1.0)] {
            let f = eye_frame([x, -0.12, 1.49], [0.0, -1.0, 0.0]);
            assert!(f.out[0] * sign > 0.99, "{:?}", f.out);
            assert!(f.up[2] > 0.99 && f.forward[1] < -0.99);
        }
    }

    #[test]
    fn adjustments_are_relative_to_the_eye_and_mirror_between_sides() {
        let adj = EyeAdjust { offset_mm: [2.0, 1.0, -3.0], rotation_deg: [10.0, 15.0, 0.0], scale: 1.1 };
        let mut moved = Vec::new();
        for x in [0.03, -0.03] {
            let c = [x, -0.12, 1.49];
            let f = eye_frame(c, [0.0, -1.0, 0.0]);
            let t = adjustment(&f, &adj);
            let centre = t.apply(c);
            assert!(norm(sub(centre, add(c, [x.signum() * 0.002, 0.003, 0.001]))) < 1e-12, "{centre:?}");
            let tip = sub(t.apply(add(c, [0.0, -0.012, 0.0])), centre);
            assert!((norm(tip) - 0.0132).abs() < 1e-12);
            assert!(tip[2] > 0.0, "pitch +10 turns the gaze up: {tip:?}");
            assert!(tip[0] * x > 0.0, "yaw +15 turns the gaze outward: {tip:?}");
            moved.push(tip);
        }
        assert!((moved[0][0] + moved[1][0]).abs() < 1e-12 && (moved[0][1] - moved[1][1]).abs() < 1e-12 && (moved[0][2] - moved[1][2]).abs() < 1e-12);
        let rolled = EyeAdjust { rotation_deg: [10.0, 15.0, 7.0], ..adj };
        let off = |x: f64| {
            let c = [x, -0.12, 1.49];
            let t = adjustment(&eye_frame(c, [0.0, -1.0, 0.0]), &rolled);
            sub(t.apply(add(c, [x.signum() * 0.004, -0.010, 0.005])), c)
        };
        let (l, r) = (off(0.03), off(-0.03));
        assert!((l[0] + r[0]).abs() < 1e-12 && (l[1] - r[1]).abs() < 1e-12 && (l[2] - r[2]).abs() < 1e-12, "roll mirrors too: {l:?} vs {r:?}");
        let up = sub(adjustment(&eye_frame([0.03, -0.12, 1.49], [0.0, -1.0, 0.0]), &EyeAdjust { rotation_deg: [0.0, 0.0, 10.0], ..EyeAdjust::default() }).apply([0.03, -0.12, 1.50]), [0.03, -0.12, 1.49]);
        assert!(up[0] > 0.0, "roll +10 turns the eye's up toward its out side: {up:?}");
    }

    #[test]
    fn adjustments_ride_on_the_followed_socket() {
        let c = [0.03, -0.12, 1.49];
        let f = eye_frame(c, [0.0, -1.0, 0.0]);
        let adj = EyeAdjust { offset_mm: [0.0, 2.0, 0.0], ..EyeAdjust::default() };
        let t = eye_transform(&ring(c), &vec![[0.0, 0.0, 0.006]; 12], &f, &adj).unwrap().unwrap();
        assert!(norm(sub(t.apply(c), add(c, [0.0, 0.0, 0.008]))) < 1e-12);
    }

    #[test]
    fn helper_spheres_sit_on_the_helpers_and_follow_their_motion() {
        let (cl, cr) = ([0.03, -0.10, 1.50], [-0.03, -0.10, 1.50]);
        let reg = Registration { shift_m: [0.0; 3], skin_vertices: 0, skin_p50_mm: 0.0, skin_p95_mm: 0.0, macro_mode: None, macro_files_applied: 0, macro_files_missing: Vec::new() };
        let rig = EyeRigManifest { format: FORMAT.into(), catalog: "c".into(), source: String::new(), axes: String::new(), registration: reg,
                                   helpers: Sides { left: ring(cl), right: ring(cr) }, targets: BTreeMap::new(), missing: Vec::new(), seat: None };
        let still = helper_spheres(&rig, None).unwrap();
        let mean = |r: &[Point]| scale(r.iter().fold([0.0; 3], |a, p| add(a, *p)), 1.0 / r.len() as f64);
        let m = mean(&ring(cl));
        let radius = ring(cl).iter().map(|p| norm(sub(*p, m))).sum::<f64>() / 12.0;
        assert!(norm(sub(still.left.0, m)) < 1e-12 && (still.left.1 - radius).abs() < 1e-12, "{:?}", still.left);
        assert!(still.right.0[0] < 0.0 && still.left.0[0] > 0.0);
        let delta = Sides { left: ring(cl).iter().map(|p| scale(sub(*p, m), 0.1)).collect(), right: vec![[0.0, 0.0, 0.004]; 12] };
        let moved = helper_spheres(&rig, Some(&delta)).unwrap();
        assert!(norm(sub(moved.left.0, m)) < 1e-9 && (moved.left.1 - 1.1 * radius).abs() < 1e-9, "a uniform growth grows the sphere: {:?}", moved.left);
        assert!(norm(sub(moved.right.0, add(mean(&ring(cr)), [0.0, 0.0, 0.004]))) < 1e-12, "a translation moves it: {:?}", moved.right);
    }

    #[test]
    fn out_of_range_adjustments_and_a_missing_rig_are_refused() {
        let spec = EyeballSpec { left: EyeAdjust { scale: 2.0, ..EyeAdjust::default() }, ..EyeballSpec::new(FOLLOW_HELPER, None, None) };
        let p = spec.problems();
        assert_eq!(p.len(), 2, "{p:?}");
        let ok = EyeballSpec::new(FOLLOW_NONE, None, None);
        assert!(ok.problems().is_empty());
        let far = EyeballSpec { lid_clearance_mm: 2.5, ..ok.clone() };
        assert_eq!(far.problems().len(), 1);
    }

    #[test]
    fn the_seat_and_clearance_fields_stay_out_of_a_spec_that_keeps_their_defaults() {
        let plain: EyeballSpec = serde_json::from_str(r#"{"follow": "none"}"#).unwrap();
        assert!(plain.seat && plain.lid_clearance_mm == LID_CLEARANCE_MM);
        assert_eq!(serde_json::to_string(&plain).unwrap(), r#"{"follow":"none","left":{"offset_mm":[0.0,0.0,0.0],"rotation_deg":[0.0,0.0,0.0],"scale":1.0},"right":{"offset_mm":[0.0,0.0,0.0],"rotation_deg":[0.0,0.0,0.0],"scale":1.0}}"#);
        let off = EyeballSpec { seat: false, lid_clearance_mm: 0.5, ..plain };
        let text = serde_json::to_string(&off).unwrap();
        assert!(text.contains(r#""seat":false"#) && text.contains(r#""lid_clearance_mm":0.5"#), "{text}");
    }

    fn seated_rig(rim_radius: f64, forward: f64) -> EyeRigManifest {
        let ring = |c: Point| (0..24).map(|i| {
            let a = i as f64 * std::f64::consts::TAU / 24.0;
            add(c, [0.0157 * a.cos(), 0.0, 0.0157 * a.sin()])
        }).collect::<Vec<_>>();
        let (cl, cr) = ([0.03, -0.10, 1.5], [-0.03, -0.10, 1.5]);
        let side = |c: Point| {
            let centre = add(c, [0.0, -forward / 1000.0, 0.0]);
            let h = ((0.0126f64).powi(2) - rim_radius * rim_radius).sqrt();
            let rim = (0..36).map(|i| {
                let a = i as f64 * std::f64::consts::TAU / 36.0;
                add(centre, [rim_radius * a.cos(), -h, rim_radius * a.sin()])
            }).collect::<Vec<_>>();
            SeatSide { offset_mm: [0.0, 0.0, forward], rim, rim_vertices: 36, opening_px: 1000, gap_mm: GapStats { median: 0.6, p10: 0.6, p90: 0.6 },
                       interior: InteriorRef { blob: format!("sha256:{}", "0".repeat(64)), count: 0 } }
        };
        EyeRigManifest {
            format: FORMAT.into(),
            catalog: format!("sha256:{}", "1".repeat(64)),
            source: "test".into(),
            axes: "test".into(),
            registration: Registration { shift_m: [0.0; 3], skin_vertices: 0, skin_p50_mm: 0.0, skin_p95_mm: 0.0, macro_mode: None, macro_files_applied: 0, macro_files_missing: Vec::new() },
            helpers: Sides { left: ring(cl), right: ring(cr) },
            targets: BTreeMap::new(),
            missing: Vec::new(),
            seat: Some(Seat {
                method: SEAT_FITTED.into(),
                radius_mm: 12.0,
                gap_mm: 0.6,
                rim_settings: Default::default(),
                interior_method: INTERIOR_METHOD.into(),
                interior_encoding: INTERIOR_ENCODING.into(),
                interior_settings: Default::default(),
                vertices: 0,
                definition: String::new(),
                left: side(cl),
                right: side(cr),
            }),
        }
    }

    #[test]
    fn a_seat_for_another_radius_is_refitted_to_the_same_rim() {
        let rig = seated_rig(0.008, 8.0);
        let seat = rig.seat.as_ref().unwrap();
        assert_eq!(seat.offset_mm(&rig, true, [0.0, -1.0, 0.0], 12.0), [0.0, 0.0, 8.0]);
        let h = |r: f64| ((r + 0.0006f64).powi(2) - 0.008f64.powi(2)).sqrt();
        for left in [true, false] {
            let bigger = seat.offset_mm(&rig, left, [0.0, -1.0, 0.0], 14.0);
            let expect = 8.0 - (h(0.014) - h(0.012)) * 1000.0;
            assert!((bigger[2] - expect).abs() < 1e-6 && bigger[0].abs() < 1e-6 && bigger[1].abs() < 1e-6, "{left}: {bigger:?} vs forward {expect}");
        }
    }

    #[test]
    fn an_interior_blob_decodes_to_its_vertices_and_refuses_one_past_the_end() {
        let bytes: Vec<u8> = [2u32, 5].iter().flat_map(|i| i.to_le_bytes()).collect();
        assert_eq!(decode_interior(&bytes, 6).unwrap(), vec![false, false, true, false, false, true]);
        assert!(decode_interior(&bytes, 5).is_err());
        assert!(decode_interior(&bytes[..7], 6).is_err());
    }
}
