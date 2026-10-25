use std::collections::{BTreeMap, HashMap};

use gf_core::body as b;
use gf_core::game_mesh::Point;
use gf_io::character as ch;
use gf_io::store::Store;

use crate::tasks::groom::{add, cross, dot, scale, sub, unit};

const CELL_M: f64 = 0.02;
const MIN_STEP_M: f64 = 0.0004;
const EARS_FROM: f32 = 0.5;
const SCALP_FROM: f32 = 0.5;
const SECTION_STEP_M: f64 = 0.003;

pub struct Near {
    pub point: Point,
    pub normal: Point,
    pub signed: f64,
}

pub struct Figure {
    pub points: Vec<Point>,
    pub triangles: Vec<[u32; 3]>,
    pub normals: Vec<Point>,
    pub head_vertices: usize,
    pub landmarks: BTreeMap<usize, Point>,
    pub joints: HashMap<String, Point>,
    pub ears: Vec<Point>,
    pub scalp: Vec<Point>,
    skipped: Vec<bool>,
    grid: HashMap<(i64, i64, i64), Vec<u32>>,
}

const PARITY_RAY_M: f64 = 2.5;
const PARITY_RAYS: [Point; 5] = [[1.0, 0.13, 0.07], [-0.11, 1.0, 0.05], [0.09, -0.06, 1.0], [-1.0, -0.12, 0.1], [0.1, 0.05, -1.0]];

fn ray_hits(o: Point, d: Point, [a, b, c]: [Point; 3]) -> bool {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-14 {
        return false;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    dot(e2, q) * inv > 1e-9
}

fn cell(p: Point) -> (i64, i64, i64) {
    ((p[0] / CELL_M).floor() as i64, (p[1] / CELL_M).floor() as i64, (p[2] / CELL_M).floor() as i64)
}

pub fn closest_on_triangle(p: Point, a: Point, b: Point, c: Point) -> (Point, [f64; 3]) {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (add(a, scale(ab, v)), [1.0 - v, v, 0.0]);
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (add(a, scale(ac, w)), [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (add(b, scale(sub(c, b), w)), [0.0, 1.0 - w, w]);
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    (add(a, add(scale(ab, v), scale(ac, w))), [1.0 - v - w, v, w])
}

impl Figure {
    pub fn new(points: Vec<Point>, triangles: Vec<[u32; 3]>, head_vertices: usize) -> Figure {
        let normals = crate::tasks::wearable::vertex_normals(&points, &triangles);
        let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
        for (i, t) in triangles.iter().enumerate() {
            let [a, b, c] = t.map(|v| points[v as usize]);
            let lo = cell([a[0].min(b[0]).min(c[0]), a[1].min(b[1]).min(c[1]), a[2].min(b[2]).min(c[2])]);
            let hi = cell([a[0].max(b[0]).max(c[0]), a[1].max(b[1]).max(c[1]), a[2].max(b[2]).max(c[2])]);
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    for z in lo.2..=hi.2 {
                        grid.entry((x, y, z)).or_default().push(i as u32);
                    }
                }
            }
        }
        Figure { points, triangles, normals, head_vertices, landmarks: BTreeMap::new(), joints: HashMap::new(), ears: Vec::new(), scalp: Vec::new(), skipped: Vec::new(), grid }
    }

    pub fn closest(&self, p: Point, reach: f64) -> Option<Near> {
        self.closest_where(p, reach, &|t| !self.left_out(t))
    }

    pub fn is_head(&self, t: usize) -> bool {
        self.triangles[t].iter().all(|&v| (v as usize) < self.head_vertices)
    }

    pub fn closest_where(&self, p: Point, reach: f64, keep: &dyn Fn(usize) -> bool) -> Option<Near> {
        let c = cell(p);
        let rings = (reach / CELL_M).ceil() as i64 + 1;
        let mut best: Option<(f64, usize, Point, [f64; 3])> = None;
        for r in 0..=rings {
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                            continue;
                        }
                        for &t in self.grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)).into_iter().flatten() {
                            if !keep(t as usize) {
                                continue;
                            }
                            let [a, b, cc] = self.triangles[t as usize].map(|v| self.points[v as usize]);
                            let (q, w) = closest_on_triangle(p, a, b, cc);
                            let d = dot(sub(p, q), sub(p, q));
                            if best.as_ref().is_none_or(|x| d < x.0) {
                                best = Some((d, t as usize, q, w));
                            }
                        }
                    }
                }
            }
            if let Some(x) = &best
                && x.0.sqrt() <= r as f64 * CELL_M
            {
                break;
            }
        }
        let (d2, t, q, w) = best?;
        if d2.sqrt() > reach {
            return None;
        }
        let tri = self.triangles[t];
        let n = unit((0..3).fold([0.0; 3], |acc, k| add(acc, scale(self.normals[tri[k] as usize], w[k]))));
        let d = d2.sqrt();
        let side = dot(sub(p, q), n);
        Some(Near { point: q, normal: n, signed: if side < 0.0 { -d } else { d } })
    }

    pub fn signed(&self, p: Point, reach: f64) -> Option<f64> {
        self.closest(p, reach).map(|n| n.signed)
    }

    pub fn outermost_exit(&self, origin: Point, dir: Point, window: f64, max_len: f64) -> Option<f64> {
        let (mut t, mut first, mut last) = (0.0f64, None::<f64>, None::<f64>);
        let mut inside = self.closest(origin, 0.3).is_some_and(|n| n.signed < 0.0);
        for _ in 0..2000 {
            let p = add(origin, scale(dir, t));
            let s = self.closest(p, 0.06).map_or(if inside { -0.06 } else { 0.06 }, |n| n.signed);
            if s < 0.0 {
                inside = true;
                t += (-s).max(MIN_STEP_M);
            } else {
                if inside {
                    first.get_or_insert(t);
                    last = Some(t);
                }
                inside = false;
                t += s.max(MIN_STEP_M);
            }
            if first.is_some_and(|f| t > f + window) || t > max_len {
                break;
            }
        }
        last
    }

    pub fn first_hit_from_outside(&self, origin: Point, dir: Point, ease: f64, max_len: f64) -> Option<Point> {
        self.first_hit_where(origin, dir, ease, max_len, &|t| !self.left_out(t))
    }

    pub fn first_hit_on_body(&self, origin: Point, dir: Point, ease: f64, max_len: f64) -> Option<Point> {
        self.first_hit_where(origin, dir, ease, max_len, &|t| !self.left_out(t) && !self.is_head(t))
    }

    fn first_hit_where(&self, origin: Point, dir: Point, ease: f64, max_len: f64, keep: &dyn Fn(usize) -> bool) -> Option<Point> {
        let at = |t: f64| add(origin, scale(dir, t));
        let signed = |t: f64| self.closest_where(at(t), 0.1, keep).map_or(0.1, |n| n.signed);
        let (mut t, mut before) = (0.0f64, 0.0f64);
        for _ in 0..4000 {
            let s = signed(t);
            if s <= ease + 1e-4 {
                if t == 0.0 || s >= ease - 1e-4 {
                    return Some(at(t));
                }
                let (mut lo, mut hi) = (before, t);
                for _ in 0..40 {
                    let m = 0.5 * (lo + hi);
                    if signed(m) > ease { lo = m } else { hi = m }
                }
                return Some(at(lo));
            }
            before = t;
            t += (s - ease).max(MIN_STEP_M);
            if t > max_len {
                return None;
            }
        }
        None
    }

    pub fn crossings(&self, origin: Point, dir: Point, length: f64) -> usize {
        let mut seen = std::collections::HashSet::new();
        let mut count = 0;
        let mut t = 0.0;
        while t <= length {
            let c = cell(add(origin, scale(dir, t)));
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &tri in self.grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)).into_iter().flatten() {
                            if seen.insert(tri) && !self.left_out(tri as usize) && ray_hits(origin, dir, self.triangles[tri as usize].map(|v| self.points[v as usize])) {
                                count += 1;
                            }
                        }
                    }
                }
            }
            t += CELL_M * 0.5;
        }
        count
    }

    pub fn inside_by_parity(&self, p: Point) -> bool {
        PARITY_RAYS.iter().filter(|d| self.crossings(p, unit(**d), PARITY_RAY_M) % 2 == 1).count() * 2 > PARITY_RAYS.len()
    }

    pub fn eased(&self, origin: Point, dir: Point, t_exit: f64, ease: f64) -> Point {
        let mut t = t_exit;
        for _ in 0..80 {
            let s = self.signed(add(origin, scale(dir, t)), 0.1).unwrap_or(ease);
            if s >= ease - 1e-4 {
                break;
            }
            t += (ease - s).max(MIN_STEP_M);
        }
        add(origin, scale(dir, t))
    }

    pub fn keep_out(&self, p: Point, ease: f64) -> Point {
        let mut q = p;
        for _ in 0..4 {
            let Some(n) = self.closest(q, ease + 0.08) else { break };
            if n.signed >= ease - 1e-5 {
                break;
            }
            q = add(q, scale(n.normal, ease - n.signed));
        }
        q
    }

    pub fn section(&self, origin: Point, h: Point, z: (f64, f64)) -> Vec<[f64; 2]> {
        let m = [-h[1], h[0], 0.0];
        let side = |p: Point| (p[0] - origin[0]) * m[0] + (p[1] - origin[1]) * m[1];
        let mut out = Vec::new();
        for (ti, t) in self.triangles.iter().enumerate() {
            let ps = t.map(|v| self.points[v as usize]);
            if ps.iter().all(|p| p[2] < z.0) || ps.iter().all(|p| p[2] > z.1) {
                continue;
            }
            if self.left_out(ti) {
                continue;
            }
            let s = ps.map(side);
            let mut ends: Vec<[f64; 2]> = Vec::with_capacity(2);
            for k in 0..3 {
                let (i, j) = (k, (k + 1) % 3);
                if (s[i] < 0.0) != (s[j] < 0.0) {
                    let f = s[i] / (s[i] - s[j]);
                    let q = add(ps[i], scale(sub(ps[j], ps[i]), f));
                    ends.push([(q[0] - origin[0]) * h[0] + (q[1] - origin[1]) * h[1], q[2]]);
                }
            }
            if let [a, b] = ends[..] {
                let steps = ((((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt() / SECTION_STEP_M).ceil() as usize).max(1);
                for k in 0..=steps {
                    let t = k as f64 / steps as f64;
                    let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                    if q[0] > 0.0 && q[1] >= z.0 && q[1] <= z.1 {
                        out.push(q);
                    }
                }
            }
        }
        out
    }

    pub fn joint(&self, name: &str) -> Result<Point, String> {
        self.joints.get(name).copied().ok_or_else(|| format!("the body rig has no bone {name}"))
    }

    pub fn landmark(&self, i: usize) -> Result<Point, String> {
        self.landmarks.get(&i).copied().ok_or_else(|| format!("landmark {i} is missing"))
    }
}

pub fn load(store: &Store, spec: &gf_core::character::Spec, source: Option<&ch::MacroSource>) -> Result<Figure, String> {
    let (dense, _, _, pin) = ch::evaluate_traced(store, spec, source)?;
    let game_ref = spec.base.game_base.clone().ok_or("the spec names no game base")?;
    let (_, base) = store.load_game(&game_ref)?;
    let s = crate::body::spec_body(store, spec, source, pin.as_ref())?;
    let mut head: Vec<Point> = base.kept.iter().map(|&d| dense[d as usize]).collect();
    b::scale_about(&mut head, s.pack.pivot(), s.controls.head_scale);
    let seam = b::head_seam(&s.pack, &head, &base.triangles, &base.kept)?;
    let st = b::stitch_lod(&s.pack, 0, &seam, &s.controls)?;
    let mut points = head.clone();
    points.extend_from_slice(&st.positions);
    let h = head.len() as u32;
    let tris: Vec<[u32; 3]> = base.triangles.iter().copied().chain(st.triangles.iter().map(|t| t.map(|v| v + h))).collect();
    let mut figure = Figure::new(points, tris, head.len());
    let mut landmarks = gf_core::base_landmarks::on(&dense)?;
    let pivot = s.pack.pivot();
    for p in landmarks.values_mut() {
        *p = add(pivot, scale(sub(*p, pivot), s.controls.head_scale));
    }
    let regions = gf_core::skin_regions::build(&head, &gf_core::game_mesh::game_normals(&head, &base.triangles), &base.triangles, &landmarks)?;
    let ears = gf_core::skin_regions::Regions::index("ears").ok_or("no ears skin region")?;
    let scalp = gf_core::skin_regions::Regions::index("scalp").ok_or("no scalp skin region")?;
    figure.ears = regions.weights.iter().zip(&head).filter(|(w, _)| w[ears] >= EARS_FROM).map(|(_, &p)| p).collect();
    figure.scalp = regions.weights.iter().zip(&head).filter(|(w, _)| w[scalp] >= SCALP_FROM).map(|(_, &p)| p).collect();
    figure.landmarks = landmarks;
    let (rig_json, weights_json, rig_meta) = crate::body::rig_source("game_engine", None)?;
    let fit = crate::body::head_fit(store, spec, source, &s.pack, &s.controls, &dense)?;
    let rig = crate::body::body_rig(&s.pack, &s.controls, &rig_json, &weights_json, rig_meta, Some(&fit))?;
    figure.joints = rig.rig.bones.iter().zip(&rig.heads).map(|(bone, &p)| (bone.name.clone(), p)).collect();
    Ok(figure)
}

pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-12)).clamp(0.0, 1.0);
    let d = sub(p, add(a, scale(ab, t)));
    dot(d, d).sqrt()
}

impl Figure {
    pub fn left_out(&self, t: usize) -> bool {
        self.skipped.get(t).copied().unwrap_or(false)
    }

    pub fn leave_out(&mut self, capsules: &[(Point, Point, f64)]) {
        self.skipped = self
            .triangles
            .iter()
            .map(|t| {
                let c = scale(add(add(self.points[t[0] as usize], self.points[t[1] as usize]), self.points[t[2] as usize]), 1.0 / 3.0);
                capsules.iter().any(|&(a, b, r)| segment_distance(c, a, b) < r)
            })
            .collect();
    }

    pub fn arms(&self, scale_k: f64) -> Result<Vec<(Point, Point, f64)>, String> {
        let mut out = Vec::new();
        for side in ["l", "r"] {
            let (shoulder, elbow, wrist) = (self.joint(&format!("upperarm_{side}"))?, self.joint(&format!("lowerarm_{side}"))?, self.joint(&format!("hand_{side}"))?);
            let fingers = add(wrist, scale(sub(wrist, elbow), 0.75));
            out.push((add(shoulder, scale(sub(elbow, shoulder), 0.35)), elbow, 0.065 * scale_k));
            out.push((elbow, wrist, 0.055 * scale_k));
            out.push((wrist, fingers, 0.07 * scale_k));
        }
        Ok(out)
    }
}

