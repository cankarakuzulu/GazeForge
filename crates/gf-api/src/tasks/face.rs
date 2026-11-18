use std::collections::{BTreeMap, HashMap};

use gf_core::body_rig::Influences;
use gf_core::game_mesh::Point;
use gf_core::wearable::{Binding, closest_on_triangle};
use gf_io::store::Store;
use gf_io::wearable_store::Wearable;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Brows,
    Lashes,
    Teeth,
    Tongue,
}

impl Part {
    pub fn of(category: &str) -> Option<Part> {
        match category {
            "eyebrows" => Some(Part::Brows),
            "eyelashes" => Some(Part::Lashes),
            "teeth" => Some(Part::Teeth),
            "tongue" => Some(Part::Tongue),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Part::Brows => "eyebrows",
            Part::Lashes => "eyelashes",
            Part::Teeth => "teeth",
            Part::Tongue => "tongue",
        }
    }

    pub fn hair(self) -> bool {
        matches!(self, Part::Brows | Part::Lashes)
    }

    pub fn mouth(self) -> bool {
        matches!(self, Part::Teeth | Part::Tongue)
    }
}

pub type Worn = (Part, Vec<Point>, Vec<Point>);

pub fn part(store: &Store, reference: &str, item: &Wearable, known: &BTreeMap<String, String>) -> Option<Part> {
    if item.manifest.attach.is_some() {
        return None;
    }
    store.face_part_of(reference, &item.manifest, known).and_then(Part::of)
}

pub fn known(store: &Store) -> BTreeMap<String, String> {
    store.wearable_categories().unwrap_or_default()
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Point, b: Point) -> Point {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub struct Hit {
    pub point: Point,
    pub triangle: usize,
    pub weights: [f64; 3],
    pub distance: f64,
}

pub struct Skin<'a> {
    pub points: &'a [Point],
    pub triangles: &'a [[u32; 3]],
    cell: f64,
    grid: HashMap<(i64, i64, i64), Vec<u32>>,
}

const SKIN_CELL_M: f64 = 0.004;

impl<'a> Skin<'a> {
    pub fn new(points: &'a [Point], triangles: &'a [[u32; 3]]) -> Skin<'a> {
        let cell = SKIN_CELL_M;
        let key = |p: Point| [0, 1, 2].map(|k| (p[k] / cell).floor() as i64);
        let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
        for (t, tri) in triangles.iter().enumerate() {
            let p = tri.map(|v| points[v as usize]);
            let lo = key([0, 1, 2].map(|k| p[0][k].min(p[1][k]).min(p[2][k])));
            let hi = key([0, 1, 2].map(|k| p[0][k].max(p[1][k]).max(p[2][k])));
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        grid.entry((x, y, z)).or_default().push(t as u32);
                    }
                }
            }
        }
        Skin { points, triangles, cell, grid }
    }

    pub fn closest(&self, p: Point, reach: f64) -> Option<Hit> {
        let c = [0, 1, 2].map(|k| (p[k] / self.cell).floor() as i64);
        let r = (reach / self.cell).ceil() as i64;
        let mut best: Option<Hit> = None;
        for x in c[0] - r..=c[0] + r {
            for y in c[1] - r..=c[1] + r {
                for z in c[2] - r..=c[2] + r {
                    for &t in self.grid.get(&(x, y, z)).into_iter().flatten() {
                        let [a, b, d] = self.triangles[t as usize].map(|v| self.points[v as usize]);
                        let w = closest_on_triangle(p, a, b, d);
                        let q = [0, 1, 2].map(|k| w[0] * a[k] + w[1] * b[k] + w[2] * d[k]);
                        let dist = dot(sub(p, q), sub(p, q)).sqrt();
                        if dist <= reach && best.as_ref().is_none_or(|h| dist < h.distance) {
                            best = Some(Hit { point: q, triangle: t as usize, weights: w, distance: dist });
                        }
                    }
                }
            }
        }
        best
    }

    pub fn normal(&self, triangle: usize) -> Point {
        let [a, b, c] = self.triangles[triangle].map(|v| self.points[v as usize]);
        let n = cross(sub(b, a), sub(c, a));
        let l = dot(n, n).sqrt().max(1e-30);
        n.map(|x| x / l)
    }

    pub fn signed(&self, p: Point, reach: f64) -> Option<f64> {
        self.closest(p, reach).map(|h| dot(sub(p, h.point), self.normal(h.triangle)))
    }

    pub fn ray_hit(&self, origin: Point, dir: Point, t0: f64, t1: f64) -> Option<f64> {
        let a = add(origin, dir.map(|x| x * t0));
        let b = add(origin, dir.map(|x| x * t1));
        let lo = [0, 1, 2].map(|k| (a[k].min(b[k]) / self.cell).floor() as i64);
        let hi = [0, 1, 2].map(|k| (a[k].max(b[k]) / self.cell).floor() as i64);
        let mut best: Option<f64> = None;
        let mut seen = std::collections::HashSet::new();
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    for &t in self.grid.get(&(x, y, z)).into_iter().flatten() {
                        if !seen.insert(t) {
                            continue;
                        }
                        let [p, q, r] = self.triangles[t as usize].map(|v| self.points[v as usize]);
                        let (e1, e2) = (sub(q, p), sub(r, p));
                        let pv = cross(dir, e2);
                        let det = dot(e1, pv);
                        if det.abs() < 1e-18 {
                            continue;
                        }
                        let s = sub(origin, p);
                        let u = dot(s, pv) / det;
                        let qv = cross(s, e1);
                        let v = dot(dir, qv) / det;
                        let hit = dot(e2, qv) / det;
                        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && hit >= t0 && hit <= t1 && best.is_none_or(|h| hit < h) {
                            best = Some(hit);
                        }
                    }
                }
            }
        }
        best
    }
}

pub fn rootless(binding: &Binding) -> Binding {
    let mut b = binding.clone();
    for x in b.bound.iter_mut() {
        x.offset = [0.0; 3];
    }
    b
}

pub const RESURFACE_REACH_M: f64 = 0.006;

pub fn spread_mm(values: &mut [f64]) -> Value {
    if values.is_empty() {
        return json!({"p50": 0.0, "p95": 0.0, "max": 0.0});
    }
    values.sort_by(f64::total_cmp);
    let at = |q: f64| values[((values.len() - 1) as f64 * q).round() as usize] * 1000.0;
    json!({"p50": at(0.5), "p95": at(0.95), "max": at(1.0)})
}

pub fn resurface(garment: &mut [Point], roots: &[Point], skin: &Skin) -> Value {
    let mut shifts = Vec::with_capacity(garment.len());
    let mut unreached = 0usize;
    for (p, &q) in garment.iter_mut().zip(roots) {
        match skin.closest(q, RESURFACE_REACH_M) {
            Some(h) => {
                let d = sub(h.point, q);
                *p = add(*p, d);
                shifts.push(dot(d, d).sqrt());
            }
            None => unreached += 1,
        }
    }
    json!({"moved": shifts.len(), "unreached": unreached, "shift_mm": spread_mm(&mut shifts),
           "meaning": "each vertex moved by the gap between its bound point on the MakeHuman cage triangle and the nearest point of the exported head surface (the dense detail the cage does not carry), so the hairs sit on the skin they are drawn on without being pushed apart"})
}

pub const BROW_CLEAR_M: f64 = 0.0002;
pub const HAIR_ROOT_DEPTH_M: f64 = 0.0005;
const LIFT_REACH_M: f64 = 0.002;

pub fn lift(garment: &mut [Point], triangles: &[[u32; 3]], skin: &Skin, clear: f64) -> Value {
    let need: Vec<Option<(f64, Point)>> = garment
        .iter()
        .map(|&p| {
            let h = skin.closest(p, LIFT_REACH_M)?;
            let n = skin.normal(h.triangle);
            let s = dot(sub(p, h.point), n);
            (s < clear).then_some((clear - s, n))
        })
        .collect();
    let whole = hairs(garment.len(), triangles).is_some();
    let mut lifted = Vec::new();
    if whole {
        let group = components(garment.len(), triangles);
        let mut deepest: HashMap<u32, (f64, Point)> = HashMap::new();
        for (v, n) in need.iter().enumerate() {
            if let Some((by, dir)) = n
                && deepest.get(&group[v]).is_none_or(|d| *by > d.0)
            {
                deepest.insert(group[v], (*by, *dir));
            }
        }
        for (v, p) in garment.iter_mut().enumerate() {
            if let Some(&(by, dir)) = deepest.get(&group[v]) {
                *p = add(*p, dir.map(|x| x * by));
            }
        }
        lifted.extend(deepest.values().map(|d| d.0));
    } else {
        for (p, n) in garment.iter_mut().zip(&need) {
            if let Some((by, dir)) = n {
                *p = add(*p, dir.map(|x| x * by));
                lifted.push(*by);
            }
        }
    }
    json!({"lifted": lifted.len(), "unit": if whole { "hair" } else { "vertex" }, "clear_mm": clear * 1000.0, "by_mm": spread_mm(&mut lifted),
           "meaning": "what lies within 2 mm of the head surface is lifted along its normal to at least the clearance above it (negative: below it): a card item vertex by vertex, 0.2 mm above the skin so it does not fight it for depth; a strand item whole hairs at a time, each by its deepest vertex's need (so no hair is bent or torn), its root at most 0.5 mm under the skin so the hair grows out of it"})
}

fn components(n: usize, triangles: &[[u32; 3]]) -> Vec<u32> {
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn root(parent: &mut [u32], mut v: u32) -> u32 {
        while parent[v as usize] != v {
            parent[v as usize] = parent[parent[v as usize] as usize];
            v = parent[v as usize];
        }
        v
    }
    for t in triangles {
        for k in 1..3 {
            let (a, b) = (root(&mut parent, t[0]), root(&mut parent, t[k]));
            if a != b {
                parent[a as usize] = b;
            }
        }
    }
    (0..n as u32).map(|v| root(&mut parent, v)).collect()
}

pub fn place_brows(garment: &mut [Point], triangles: &[[u32; 3]], roots: &[Point], skin: &Skin) -> Value {
    let mut report = resurface(garment, roots, skin);
    let clear = if hairs(garment.len(), triangles).is_some() { -HAIR_ROOT_DEPTH_M } else { BROW_CLEAR_M };
    report["lift"] = lift(garment, triangles, skin, clear);
    report
}

pub fn follow_skin(roots: &[Point], skin: &Skin, influences: &[Influences], cap: usize) -> (Vec<Influences>, usize) {
    let mut missed = 0usize;
    let out = roots
        .iter()
        .map(|&q| match skin.closest(q, RESURFACE_REACH_M * 4.0) {
            Some(h) => {
                let parts: Vec<(f64, &[(usize, f64)])> = (0..3).map(|k| (h.weights[k], influences[skin.triangles[h.triangle][k] as usize].as_slice())).collect();
                let x = gf_core::body_rig::strongest(&gf_core::body_rig::mix(&parts), cap);
                if x.is_empty() { vec![(0, 1.0)] } else { x }
            }
            None => {
                missed += 1;
                vec![(0, 1.0)]
            }
        })
        .collect();
    (out, missed)
}

pub const STRAND_MIN_HAIRS: usize = 50;
const STRAND_LARGEST_SHARE: f64 = 0.02;

pub fn hairs(vertices: usize, triangles: &[[u32; 3]]) -> Option<usize> {
    let mut parent: Vec<u32> = (0..vertices as u32).collect();
    fn root(parent: &mut [u32], mut v: u32) -> u32 {
        while parent[v as usize] != v {
            parent[v as usize] = parent[parent[v as usize] as usize];
            v = parent[v as usize];
        }
        v
    }
    for t in triangles {
        for k in 1..3 {
            let (a, b) = (root(&mut parent, t[0]), root(&mut parent, t[k]));
            if a != b {
                parent[a as usize] = b;
            }
        }
    }
    let mut size: HashMap<u32, usize> = HashMap::new();
    let used: std::collections::BTreeSet<u32> = triangles.iter().flatten().copied().collect();
    for v in used {
        *size.entry(root(&mut parent, v)).or_insert(0) += 1;
    }
    let largest = size.values().copied().max().unwrap_or(0);
    (size.len() >= STRAND_MIN_HAIRS && (largest as f64) <= STRAND_LARGEST_SHARE * vertices as f64).then_some(size.len())
}

pub const DEFAULT_HAIR_SRGB: [f64; 3] = [0.23, 0.16, 0.11];
pub const LASH_SHADE: f64 = 0.45;

pub fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn to_srgb(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

pub fn hair_colour(spec: &gf_core::character::Spec, cards: Option<[f64; 3]>) -> ([f64; 3], &'static str) {
    if let Some(g) = spec.body.as_ref().and_then(|b| b.groom.as_ref()).and_then(|v| gf_core::groom::parse(v).ok()) {
        return (g.colour.map(|x| x as f64), "groom");
    }
    if let Some(c) = cards {
        return (c, "hair cards");
    }
    if let Some(s) = &spec.skin {
        return (s.look.hair.map(|x| to_linear(x as f64)), "skin look");
    }
    (DEFAULT_HAIR_SRGB.map(to_linear), "default")
}

pub fn card_hair_colour(store: &Store, worn: &[(&gf_core::body_shape::WearableRef, &Wearable)], known: &BTreeMap<String, String>) -> Option<[f64; 3]> {
    for (w, item) in worn {
        if !item.manifest.transparent || item.manifest.attach.is_some() {
            continue;
        }
        let (category, _) = store.category_of(&w.asset, &item.manifest, known);
        if category != "hair" {
            continue;
        }
        let Ok(Some((_, _, rgba))) = crate::fabric::card_colour_texture(store, &w.asset, item, w.material.as_ref(), 256) else { continue };
        if let Some(c) = super::wearable::hair_colour(&rgba) {
            return Some(c.map(|x| to_linear(x as f64 / 255.0)));
        }
    }
    None
}

pub fn colour(part: Part, tint: Option<[f64; 3]>, hair: [f64; 3]) -> [f64; 3] {
    match (tint, part) {
        (Some(t), _) => t.map(|x| x.clamp(0.0, 1.0)),
        (None, Part::Lashes) => hair.map(|x| x * LASH_SHADE),
        (None, _) => hair,
    }
}

pub fn material(part: Part, given: Option<&gf_core::body_shape::WearMaterial>, hair: [f64; 3]) -> Option<gf_core::body_shape::WearMaterial> {
    if !part.hair() {
        return given.cloned();
    }
    let mut m = given.cloned().unwrap_or_default();
    m.tint = Some(colour(part, m.tint, hair).map(|x| (x * 1e4).round() / 1e4));
    m.fabric = None;
    Some(m)
}

pub fn cage_faces(quads: &[[u32; 4]], dense: &[Point], cage_source: &[u32]) -> Vec<[u32; 3]> {
    let n = cage_source.len() as u32;
    let mut out = Vec::new();
    for block in quads.chunks(256) {
        let mut corners: Vec<u32> = block.iter().flatten().copied().filter(|&v| v < n).collect();
        corners.sort_unstable();
        corners.dedup();
        if corners.len() != 4 || corners.iter().any(|&v| v as usize >= dense.len()) {
            continue;
        }
        let p: Vec<Point> = corners.iter().map(|&v| dense[v as usize]).collect();
        let c = [0, 1, 2].map(|k| (p[0][k] + p[1][k] + p[2][k] + p[3][k]) / 4.0);
        let normal = add(cross(sub(p[1], p[0]), sub(p[2], p[0])), cross(sub(p[2], p[0]), sub(p[3], p[0])));
        let axis = sub(p[0], c);
        let other = cross(normal, axis);
        let mut order: Vec<(f64, u32)> = corners.iter().zip(&p).map(|(&v, &q)| (dot(sub(q, c), other).atan2(dot(sub(q, c), axis)), v)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let o: Vec<u32> = order.iter().map(|x| cage_source[x.1 as usize]).collect();
        out.push([o[0], o[1], o[2]]);
        out.push([o[0], o[2], o[3]]);
    }
    out
}

pub fn rebind_to_head(binding: &mut Binding, frame: &super::wearable::BaseFrame, faces: &[[u32; 3]]) -> Result<Option<Value>, String> {
    let b = &*binding;
    let used: std::collections::BTreeSet<u32> = b.bound.iter().flat_map(|x| x.vertices).collect();
    if used.iter().all(|&v| frame.on_head(v)) {
        return Ok(None);
    }
    let [Some(x), Some(y), Some(z)] = b.scales else { return Err("a binding without its three scale lines cannot be moved onto the head".into()) };
    let top = b.highest_vertex() as usize;
    let mut flat = vec![[0.0; 3]; top + 1];
    for v in used.iter().copied().chain(b.scales.iter().flatten().flat_map(|s| [s.a, s.b])) {
        flat[v as usize] = frame.shaped_makehuman(v).ok_or_else(|| format!("base vertex {v} is not on this character"))?;
    }
    let garment = b.evaluate(&flat)?;
    let base: BTreeMap<u32, Point> = faces.iter().flatten().chain([x.a, x.b, y.a, y.b, z.a, z.b].iter()).filter_map(|&v| frame.shaped_makehuman(v).map(|p| (v, p))).collect();
    let mut moved = gf_core::wearable::bind_to_surface(&garment, &base, faces, [x, y, z])?;
    moved.keys = b.keys.clone();
    let back = moved.evaluate(&{
        let mut f = vec![[0.0; 3]; moved.highest_vertex() as usize + 1];
        for (&v, &p) in &base {
            if (v as usize) < f.len() {
                f[v as usize] = p;
            }
        }
        f
    })?;
    let worst = garment.iter().zip(&back).map(|(p, q)| dot(sub(*p, *q), sub(*p, *q)).sqrt()).fold(0.0, f64::max);
    let helpers = used.iter().filter(|&&v| !frame.on_head(v)).count();
    *binding = moved;
    Ok(Some(json!({"bound_off_head": helpers, "reprojection_max_mm": worst * 100.0,
                   "meaning": "the item was bound to MakeHuman helper or body vertices the dense head does not carry; it is bound again, on the head shaped like the body, to the nearest head cage triangle, so it sits on and moves with this character's own head (its lids, its face shapes)"})))
}

pub const HM08_LOWER_TEETH: std::ops::Range<u32> = 14992..15060;

pub fn on_jaw(part: Part, binding: &Binding) -> Vec<bool> {
    binding
        .bound
        .iter()
        .map(|b| match part {
            Part::Tongue => true,
            Part::Teeth => {
                let k = (0..3).max_by(|&x, &y| b.weights[x].total_cmp(&b.weights[y])).unwrap_or(0);
                HM08_LOWER_TEETH.contains(&b.vertices[k])
            }
            _ => false,
        })
        .collect()
}

pub fn follow_head(garment: &mut [Point], groups: &[Vec<usize>], shift: &dyn Fn(Point) -> Point) -> Value {
    let mut rows = Vec::new();
    for group in groups.iter().filter(|g| !g.is_empty()) {
        let src: Vec<Point> = group.iter().map(|&v| garment[v]).collect();
        let dst: Vec<Point> = src.iter().map(|&p| add(p, shift(p))).collect();
        let weights = vec![1.0; src.len()];
        let Ok(s) = gf_core::fit::similarity(&src, &dst, &weights, false) else { continue };
        let mut residual = 0.0f64;
        let mut moved = 0.0f64;
        for (&v, (&p, &q)) in group.iter().zip(src.iter().zip(&dst)) {
            let x = s.apply(p);
            residual = residual.max(dot(sub(x, q), sub(x, q)).sqrt());
            moved = moved.max(dot(sub(x, p), sub(x, p)).sqrt());
            garment[v] = x;
        }
        rows.push(json!({"vertices": group.len(), "moved_max_mm": moved * 1000.0, "rigid_residual_max_mm": residual * 1000.0}));
    }
    json!({"groups": rows, "meaning": "the mouth parts sit on MakeHuman's helper geometry, shaped like the body; each rigid group (upper teeth, lower teeth with the tongue) then takes the rigid motion that best follows how the character's own head moved away from that shape around it (the head fit the rig's joints follow), so it stays inside this character's mouth"})
}

pub const MOUTH_INSIDE_SHARE: f64 = 0.005;
const MOUTH_SCALE_MIN: f64 = 0.8;
const MOUTH_SCALE_STEP: f64 = 0.01;
const INSIDE_TISSUE_M: f64 = 0.0005;
const MOUTH_REACH_M: f64 = 0.01;

pub fn fit_inside(garment: &mut [Point], groups: &[Vec<usize>], skin: &Skin) -> Value {
    let mut rows = Vec::new();
    for group in groups.iter().filter(|g| !g.is_empty()) {
        let original: Vec<Point> = group.iter().map(|&v| garment[v]).collect();
        let n = original.len() as f64;
        let centre = original.iter().copied().min_by(|a, b| a[1].total_cmp(&b[1])).unwrap_or([0.0; 3]);
        let at = |s: f64| -> Vec<Point> { original.iter().map(|&p| add(centre, sub(p, centre).map(|x| x * s))).collect() };
        let inside = |pts: &[Point]| pts.iter().filter(|&&p| skin.signed(p, MOUTH_REACH_M).is_some_and(|d| d < -INSIDE_TISSUE_M)).count();
        let before = inside(&original);
        let mut scale = 1.0;
        let mut now = before;
        while now as f64 > MOUTH_INSIDE_SHARE * n && scale - MOUTH_SCALE_STEP >= MOUTH_SCALE_MIN - 1e-9 {
            scale -= MOUTH_SCALE_STEP;
            now = inside(&at(scale));
        }
        for (&v, p) in group.iter().zip(at(scale)) {
            garment[v] = p;
        }
        rows.push(json!({"vertices": group.len(), "inside_before": before, "inside_after": now, "scale": scale}));
    }
    json!({"groups": rows, "meaning": format!("each rigid group shrunk toward its most forward point (the front teeth stay behind the lips, the arch and gums draw in), 1 % at a time down to {MOUTH_SCALE_MIN}, until at most {} % of its vertices lie more than {} mm inside the head's tissue (behind the mouth cavity's wall, by the closest head triangle within {} mm)", MOUTH_INSIDE_SHARE * 100.0, INSIDE_TISSUE_M * 1000.0, MOUTH_REACH_M * 1000.0)})
}

pub fn mouth_groups(part: Part, binding: &Binding) -> Vec<Vec<usize>> {
    let jaw = on_jaw(part, binding);
    let (lower, upper): (Vec<usize>, Vec<usize>) = (0..jaw.len()).partition(|&v| jaw[v]);
    vec![upper, lower]
}

const UNDER_BROW_M: f64 = 0.0015;
const FOREHEAD_DROP_M: f64 = 0.0065;
pub const PAINTED_RATIO: f64 = 0.75;

pub fn painted_brows(map: &gf_core::skin_map::TexelMap, albedo: &[u8], head: &[Point], triangles: &[[u32; 3]], brows: &[(Vec<Point>, Vec<[u32; 3]>)]) -> Value {
    let (mut points, mut tris) = (Vec::new(), Vec::new());
    for (p, t) in brows {
        let o = points.len() as u32;
        points.extend_from_slice(p);
        tris.extend(t.iter().map(|x| x.map(|v| v + o)));
    }
    if points.is_empty() || albedo.len() != map.size * map.size * 4 {
        return Value::Null;
    }
    let skin = Skin::new(&points, &tris);
    let lo = [0, 1, 2].map(|k| points.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min) - 0.012);
    let hi = [0, 1, 2].map(|k| points.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max) + 0.012);
    let luminance = |k: usize| {
        let c = [0, 1, 2].map(|i| to_linear(albedo[k * 4 + i] as f64 / 255.0));
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    };
    let (mut under, mut forehead) = ((0.0f64, 0usize), (0.0f64, 0usize));
    for (k, &t) in map.triangle.iter().enumerate() {
        if t == gf_core::skin_map::NONE {
            continue;
        }
        let tri = triangles[t as usize];
        let [b0, b1] = map.bary[k];
        let w = [b0 as f64, b1 as f64, 1.0 - b0 as f64 - b1 as f64];
        let p = [0, 1, 2].map(|i| w[0] * head[tri[0] as usize][i] + w[1] * head[tri[1] as usize][i] + w[2] * head[tri[2] as usize][i]);
        if (0..3).any(|i| p[i] < lo[i] || p[i] > hi[i]) {
            continue;
        }
        if skin.closest(p, UNDER_BROW_M).is_some() {
            under.0 += luminance(k);
            under.1 += 1;
        } else if skin.closest([p[0], p[1], p[2] - FOREHEAD_DROP_M], 2.0 * UNDER_BROW_M).is_some() {
            forehead.0 += luminance(k);
            forehead.1 += 1;
        }
    }
    if under.1 == 0 || forehead.1 == 0 {
        return json!({"under_texels": under.1, "forehead_texels": forehead.1, "note": "no skin texels under the worn eyebrows or above them"});
    }
    let ratio = (under.0 / under.1 as f64) / (forehead.0 / forehead.1 as f64).max(1e-9);
    json!({"under_texels": under.1, "forehead_texels": forehead.1, "luminance_ratio": ratio, "painted_brows_doubled": ratio < PAINTED_RATIO,
           "meaning": format!("the skin texture's mean luminance under the worn eyebrows (texels whose surface point lies within {} mm of them) over that of the forehead {} mm above them; under {} the skin carries its own painted brows, which the worn ones double (a photo skin projected with brows keep): project it again with brows remove, the default", UNDER_BROW_M * 1000.0, FOREHEAD_DROP_M * 1000.0, PAINTED_RATIO)})
}

pub const SHAPE_FLOOR_M: f64 = 0.00005;

pub fn floor(delta: &mut [Point]) {
    for d in delta.iter_mut() {
        if dot(*d, *d) < SHAPE_FLOOR_M * SHAPE_FLOOR_M {
            *d = [0.0; 3];
        }
    }
}

pub fn rigid_delta(pose: &gf_core::face_rig::JointPose, pivot: Point, p: Point) -> Point {
    sub(pose.moved(pivot, p), p)
}

pub const LID_MOVE_FLOOR_M: f64 = 1e-9;
pub const LASH_SKIN_REACH_M: f64 = 0.005;
pub const LASH_SKIN_NEAREST: usize = 16;
const LASH_SKIN_SOFT_M: f64 = 0.00025;
pub const LASH_CLEARANCE_SHARE: f64 = 0.5;

pub type SkinWeights = Vec<Vec<(u32, f64)>>;

pub struct LidSkin {
    pub ids: Vec<u32>,
    pub points: Vec<Point>,
    slot: HashMap<u32, usize>,
}

impl LidSkin {
    pub fn new(uncleared: &[Point], eyes: &[gf_geom::lids::Eye], reach: f64) -> LidSkin {
        let mut ids = Vec::new();
        let mut points = Vec::new();
        for (d, p) in uncleared.iter().enumerate() {
            let near = eyes.iter().any(|e| {
                let o = sub(*p, e.centre);
                dot(o, o).sqrt() < 1.3 * e.radius + reach
            });
            if near && eyes.iter().all(|e| e.rule(Some(d)) != gf_geom::lids::Rule::Skip) {
                ids.push(d as u32);
                points.push(*p);
            }
        }
        let slot = ids.iter().enumerate().map(|(s, &d)| (d, s)).collect();
        LidSkin { ids, points, slot }
    }

    pub fn moves(&self, start: &[Point], target: Option<&gf_core::catalog::SparseTarget>, end: &[Point]) -> Vec<(u32, Point)> {
        let mut expected: Vec<Point> = self.ids.iter().map(|&d| start[d as usize]).collect();
        if let Some(t) = target {
            for (&i, d) in t.indices.iter().zip(&t.deltas) {
                if let Some(&s) = self.slot.get(&i) {
                    expected[s] = [0, 1, 2].map(|k| expected[s][k] + 1.0 * d[k] as f64);
                }
            }
        }
        self.ids
            .iter()
            .zip(&expected)
            .filter_map(|(&d, e)| {
                let m = sub(end[d as usize], *e);
                (dot(m, m) > LID_MOVE_FLOOR_M * LID_MOVE_FLOOR_M).then_some((d, m))
            })
            .collect()
    }

    pub fn weights(&self, points: &[Point], reach: f64) -> SkinWeights {
        points
            .iter()
            .map(|p| {
                let mut near: Vec<(f64, u32)> = self
                    .points
                    .iter()
                    .zip(&self.ids)
                    .filter_map(|(q, &d)| {
                        let o = sub(*q, *p);
                        let r = dot(o, o).sqrt();
                        (r < reach).then_some((r, d))
                    })
                    .collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                near.truncate(LASH_SKIN_NEAREST);
                let w: Vec<(u32, f64)> = near.iter().map(|&(r, d)| (d, 1.0 / (r + LASH_SKIN_SOFT_M).powi(2))).collect();
                let total: f64 = w.iter().map(|x| x.1).sum();
                w.into_iter().map(|(d, x)| (d, x / total)).collect()
            })
            .collect()
    }
}

pub fn ride(weights: &[Vec<(u32, f64)>], moves: &[(u32, Point)], scale: f64) -> Vec<Point> {
    weights
        .iter()
        .map(|w| {
            let mut out = [0.0; 3];
            for &(d, x) in w {
                if let Ok(i) = moves.binary_search_by_key(&d, |m| m.0) {
                    for (k, o) in out.iter_mut().enumerate() {
                        *o += x * moves[i].1[k] * scale;
                    }
                }
            }
            out
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct LidFit {
    pub rode: usize,
    pub ride_max_mm: f64,
    pub pushed: usize,
    pub inside: usize,
    pub deepest_mm: f64,
    pub push_max_mm: f64,
    pub covered_inside: usize,
    pub covered_deepest_mm: f64,
    pub covered_near: usize,
}

const COVER_FROM_M: f64 = 0.00005;
pub const COVER_REACH_M: f64 = 0.003;

pub fn clear_eyes(points: &mut [Point], eyes: &[gf_geom::lids::Eye], settings: &gf_geom::lids::CollideSettings, skin: Option<&Skin>, fit: &mut LidFit) {
    for p in points.iter_mut() {
        let Some(push) = gf_geom::lids::push_ray(eyes, *p, None, settings.front_deg, settings.clearance) else { continue };
        let centre = eyes[push.eye].centre;
        let inside = push.distance < push.surface;
        if skin.and_then(|s| s.ray_hit(centre, push.dir, push.surface - COVER_FROM_M, push.surface + COVER_REACH_M)).is_some() {
            if inside {
                fit.covered_inside += 1;
                fit.covered_deepest_mm = fit.covered_deepest_mm.max((push.surface - push.distance) * 1000.0);
            } else {
                fit.covered_near += 1;
            }
            continue;
        }
        let moved = push.reach - push.distance;
        fit.pushed += 1;
        fit.push_max_mm = fit.push_max_mm.max(moved * 1000.0);
        if inside {
            fit.inside += 1;
            fit.deepest_mm = fit.deepest_mm.max((push.surface - push.distance) * 1000.0);
        }
        *p = [0, 1, 2].map(|k| centre[k] + push.dir[k] * push.reach);
    }
}

pub fn on_lids(rest: &[Point], ride: &[Point], eyes: &[gf_geom::lids::Eye], settings: &gf_geom::lids::CollideSettings, skin: Option<&Skin>) -> (Vec<Point>, LidFit) {
    let mut fit = LidFit::default();
    let mut at: Vec<Point> = rest.iter().zip(ride).map(|(p, r)| add(*p, *r)).collect();
    for r in ride {
        let m = dot(*r, *r).sqrt();
        if m > LID_MOVE_FLOOR_M {
            fit.rode += 1;
            fit.ride_max_mm = fit.ride_max_mm.max(m * 1000.0);
        }
    }
    clear_eyes(&mut at, eyes, settings, skin, &mut fit);
    (at, fit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(z: f64, size: f64) -> (Vec<Point>, Vec<[u32; 3]>) {
        (vec![[0.0, 0.0, z], [size, 0.0, z], [size, size, z], [0.0, size, z]], vec![[0, 1, 2], [0, 2, 3]])
    }

    #[test]
    fn the_skin_finds_the_closest_point_and_its_side() {
        let (p, t) = plane(0.0, 0.1);
        let skin = Skin::new(&p, &t);
        let h = skin.closest([0.03, 0.04, 0.002], 0.01).unwrap();
        assert!((h.point[0] - 0.03).abs() < 1e-12 && (h.point[1] - 0.04).abs() < 1e-12 && h.point[2].abs() < 1e-12);
        assert!((h.distance - 0.002).abs() < 1e-12);
        assert!((skin.signed([0.03, 0.04, 0.002], 0.01).unwrap() - 0.002).abs() < 1e-12);
        assert!((skin.signed([0.03, 0.04, -0.001], 0.01).unwrap() + 0.001).abs() < 1e-12);
        assert!(skin.closest([0.03, 0.04, 0.02], 0.01).is_none(), "nothing past the reach");
    }

    #[test]
    fn resurfacing_moves_a_hair_by_its_roots_gap_without_tearing_it() {
        let (p, t) = plane(0.001, 0.1);
        let skin = Skin::new(&p, &t);
        let roots = vec![[0.05, 0.05, 0.0]; 4];
        let mut hair = vec![[0.05, 0.05, 0.0001], [0.05003, 0.05, 0.0001], [0.05, 0.05003, 0.0001], [0.052, 0.05, 0.0004]];
        let before = hair.clone();
        let r = resurface(&mut hair, &roots, &skin);
        assert_eq!(r["moved"], 4);
        for (a, b) in hair.iter().zip(&before) {
            assert!((a[2] - b[2] - 0.001).abs() < 1e-12 && a[0] == b[0] && a[1] == b[1], "{a:?} {b:?}");
        }
        let lifted = lift(&mut hair, &[], &skin, BROW_CLEAR_M);
        assert_eq!(lifted["lifted"], 3, "the three vertices 0.1 mm over the skin rise to 0.2 mm, the one at 0.4 mm stays");
        assert!(hair.iter().all(|q| q[2] >= 0.001 + BROW_CLEAR_M - 1e-12));
        assert!((hair[3][2] - 0.0014).abs() < 1e-12);
    }

    #[test]
    fn a_strand_item_is_lifted_a_whole_hair_at_a_time() {
        let (p, t) = plane(0.0, 0.1);
        let skin = Skin::new(&p, &t);
        let mut hair = Vec::new();
        let mut tris = Vec::new();
        for k in 0..60u32 {
            let x = 0.01 + 0.001 * k as f64;
            let dip = if k == 7 { -0.0009 } else { 0.001 };
            hair.extend([[x, 0.05, dip], [x + 0.0003, 0.05, 0.003], [x, 0.0503, 0.003]]);
            tris.push([3 * k, 3 * k + 1, 3 * k + 2]);
        }
        let before = hair.clone();
        let r = lift(&mut hair, &tris, &skin, -HAIR_ROOT_DEPTH_M);
        assert_eq!(r["unit"], "hair");
        assert_eq!(r["lifted"], 1);
        for (v, (a, b)) in hair.iter().zip(&before).enumerate() {
            let want = if v / 3 == 7 { 0.0004 } else { 0.0 };
            assert!((a[2] - b[2] - want).abs() < 1e-12, "vertex {v}: {a:?} {b:?}");
        }
    }

    #[test]
    fn strands_are_many_small_parts_and_a_garment_is_not() {
        let mut tris = Vec::new();
        for k in 0..60u32 {
            tris.push([3 * k, 3 * k + 1, 3 * k + 2]);
        }
        assert_eq!(hairs(180, &tris), Some(60));
        assert_eq!(hairs(180, &tris[..10]), None, "ten parts are not strands");
        let one: Vec<[u32; 3]> = (0..60u32).map(|k| [0, k + 1, k + 2]).collect();
        assert_eq!(hairs(62, &one), None, "one connected garment");
    }

    #[test]
    fn the_tint_is_the_colour_else_the_hair_and_lashes_are_darker() {
        let hair = [0.2, 0.1, 0.05];
        assert_eq!(colour(Part::Brows, None, hair), hair);
        assert_eq!(colour(Part::Lashes, None, hair), hair.map(|x| x * LASH_SHADE));
        assert_eq!(colour(Part::Lashes, Some([2.0, 0.5, -1.0]), hair), [1.0, 0.5, 0.0], "a tint is the colour, clamped to 0..1");
        let given = gf_core::body_shape::WearMaterial { tint: None, fabric: Some(gf_core::body_shape::FabricRef { asset: "sha256:x".into(), scale: None, mode: "replace".into() }), roughness: Some(0.4) };
        let m = material(Part::Brows, Some(&given), hair).unwrap();
        assert_eq!(m.tint, Some(hair));
        assert!(m.fabric.is_none(), "a fabric means nothing on a brow");
        assert_eq!(m.roughness, Some(0.4));
        assert_eq!(material(Part::Teeth, Some(&given), hair), Some(given.clone()), "the mouth keeps its own material");
        assert_eq!(material(Part::Teeth, None, hair), None);
    }

    #[test]
    fn the_lower_teeth_and_the_tongue_ride_the_jaw() {
        let b = Binding::parse("verts 0\n15000 15001 15100 0.8 0.1 0.1 0 0 0\n15100 15101 15000 0.8 0.1 0.1 0 0 0\n").unwrap();
        assert_eq!(on_jaw(Part::Teeth, &b), vec![true, false]);
        assert_eq!(on_jaw(Part::Tongue, &b), vec![true, true]);
        assert_eq!(on_jaw(Part::Brows, &b), vec![false, false]);
        assert_eq!(mouth_groups(Part::Teeth, &b), vec![vec![1], vec![0]]);
    }

    #[test]
    fn a_cage_patch_becomes_two_triangles_over_its_corners_in_order() {
        let mut quads: Vec<[u32; 4]> = (0..256u32).map(|k| [10 + k, 300 + k, 600 + k, 900 + k]).collect();
        quads[0][0] = 0;
        quads[15][1] = 2;
        quads[240][2] = 1;
        quads[255][3] = 3;
        let mut dense = vec![[0.5, 0.5, 0.0]; 1200];
        dense[0] = [0.0, 0.0, 0.0];
        dense[1] = [1.0, 0.0, 0.0];
        dense[2] = [0.0, 1.0, 0.0];
        dense[3] = [1.0, 1.0, 0.0];
        let faces = cage_faces(&quads, &dense, &[100, 101, 102, 103]);
        assert_eq!(faces.len(), 2);
        let at = |o: u32| dense[(o - 100) as usize];
        let area: f64 = faces.iter().map(|f| {
            let [a, b, c] = f.map(at);
            0.5 * dot(cross(sub(b, a), sub(c, a)), cross(sub(b, a), sub(c, a))).sqrt()
        }).sum();
        assert!((area - 1.0).abs() < 1e-12, "the two triangles tile the patch without crossing: {area}");
    }

    #[test]
    fn painted_brows_under_worn_ones_show_as_a_dark_band() {
        let size = 0.1;
        let pts = vec![[0.0, 0.0, 0.0], [size, 0.0, 0.0], [size, 0.0, size], [0.0, 0.0, size]];
        let tris = vec![[0u32, 1, 2], [0, 2, 3]];
        let uv = |p: Point| [(p[0] / size) as f32, (1.0 - p[2] / size) as f32];
        let uvs: Vec<[gf_geom::Uv; 3]> = tris.iter().map(|t| t.map(|v| uv(pts[v as usize]))).collect();
        let map = gf_core::skin_map::build(&uvs, 128, 0);
        let brow = (vec![[0.02, -0.0002, 0.04], [0.08, -0.0002, 0.04], [0.08, -0.0002, 0.05], [0.02, -0.0002, 0.05]], vec![[0u32, 1, 2], [0, 2, 3]]);
        let paint = |dark: bool| -> Vec<u8> {
            (0..128 * 128).flat_map(|k| {
                let z = (1.0 - ((k / 128) as f64 + 0.5) / 128.0) * size;
                let v = if dark && (0.04..=0.05).contains(&z) { 40 } else { 200 };
                [v, v, v, 255]
            }).collect()
        };
        let doubled = painted_brows(&map, &paint(true), &pts, &tris, std::slice::from_ref(&brow));
        assert_eq!(doubled["painted_brows_doubled"], true, "{doubled}");
        let clean = painted_brows(&map, &paint(false), &pts, &tris, &[brow]);
        assert_eq!(clean["painted_brows_doubled"], false, "{clean}");
        assert!((clean["luminance_ratio"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn mouth_parts_shrink_until_they_leave_the_tissue() {
        let (p, t) = plane(0.0, 0.1);
        let skin = Skin::new(&p, &t);
        let mut teeth: Vec<Point> = (0..100).map(|k| if k < 10 { [0.04 + 0.001 * k as f64, 0.06, -0.001] } else { [0.04 + 0.0002 * k as f64, 0.04 + 0.0001 * k as f64, 0.021] }).collect();
        let front = teeth[10];
        let r = fit_inside(&mut teeth, &[(0..100).collect()], &skin);
        let g = &r["groups"][0];
        assert_eq!(g["inside_before"], 10);
        assert_eq!(g["inside_after"], 0);
        let scale = g["scale"].as_f64().unwrap();
        assert!((0.8..1.0).contains(&scale), "{r}");
        assert!(teeth.iter().all(|q| q[2] >= -INSIDE_TISSUE_M - 1e-12));
        assert_eq!(teeth[10], front, "the most forward point stays where it was");
        let mut clear: Vec<Point> = (0..50).map(|k| [0.04 + 0.0002 * k as f64, 0.05, 0.005]).collect();
        let before = clear.clone();
        let r = fit_inside(&mut clear, &[(0..50).collect()], &skin);
        assert_eq!(r["groups"][0]["scale"], 1.0);
        assert_eq!(clear, before, "a group already in the cavity is left as it is");
    }

    #[test]
    fn deltas_under_the_floor_are_dropped() {
        let mut d = vec![[0.00001, 0.0, 0.0], [0.0, 0.0001, 0.0]];
        floor(&mut d);
        assert_eq!(d, vec![[0.0; 3], [0.0, 0.0001, 0.0]]);
    }

    #[test]
    fn lashes_ride_the_lid_skins_clearing_and_only_what_is_still_inside_the_eye_is_pushed_out() {
        let mesh = gf_geom::eyeball::EyeballShape::default().mesh().unwrap().placed([0.0; 3], [0.0, -1.0, 0.0]).unwrap();
        let mut mask = vec![false; 26];
        mask[25] = true;
        let eye = gf_geom::lids::eye_from_mesh([0.0; 3], 0.012, [0.0, -1.0, 0.0], &mesh).unwrap().with_interior(Some(std::sync::Arc::new(mask)));
        let lash_settings = gf_geom::lids::CollideSettings { clearance: 0.0003 * LASH_CLEARANCE_SHARE, front_deg: 90.0, smooth_iterations: 0 };
        let polar = 40f64.to_radians();
        let radial = [0.0, -polar.cos(), -polar.sin()];
        let tangent = [0.0, polar.sin(), -polar.cos()];
        let surface = eye.surface(radial).unwrap().max(eye.radius);
        let outside = |p: Point, c: f64| {
            let r = dot(p, p).sqrt();
            r >= eye.surface(p.map(|x| x / r)).unwrap().max(eye.radius) + c - 1e-9
        };
        let at = |depth: f64, x: f64, t: f64| add(add(radial.map(|k| k * (surface + depth)), [x, 0.0, 0.0]), tangent.map(|k| k * t));
        let mut uncleared: Vec<Point> = Vec::new();
        for i in -2..=2 {
            for j in -2..=2 {
                uncleared.push(at(-0.001, 0.001 * i as f64, 0.001 * j as f64));
            }
        }
        uncleared.push(at(-0.003, 0.0, 0.0));
        let shift = radial.map(|k| k * 0.0013);
        let end: Vec<Point> = uncleared.iter().enumerate().map(|(d, &p)| if d < 25 { add(p, shift) } else { p }).collect();
        let skin = LidSkin::new(&uncleared, std::slice::from_ref(&eye), LASH_SKIN_REACH_M);
        assert_eq!(skin.ids, (0..25).collect::<Vec<u32>>(), "the interior lining is not lid skin");
        let moves = skin.moves(&uncleared, None, &end);
        assert_eq!(moves.len(), 25);

        let root = at(-0.0008, 0.0, 0.0);
        let lash = vec![root, add(root, [0.0, -0.001, -0.001]), add(root, [0.0, -0.002, -0.003]), at(-0.0025, 0.0005, 0.0)];
        let weights = skin.weights(&lash, LASH_SKIN_REACH_M);
        let rode = ride(&weights, &moves, 1.0);
        for r in &rode {
            assert!((0..3).all(|k| (r[k] - shift[k]).abs() < 1e-12), "every lash vertex rides the lid skin's own move, the lining's stillness does not dilute it: {r:?}");
        }
        let doubled = ride(&weights, &moves, 2.0);
        assert!((0..3).all(|k| (doubled[0][k] - 2.0 * shift[k]).abs() < 1e-12), "the ride takes the head scale");

        let (out, fit) = on_lids(&lash, &rode, std::slice::from_ref(&eye), &lash_settings, None);
        assert!(out.iter().all(|&p| outside(p, lash_settings.clearance)), "{out:?}");
        for k in 0..3 {
            let want = add(lash[k], shift);
            assert!((0..3).all(|a| (out[k][a] - want[a]).abs() < 1e-12), "the card rides whole where the ride clears it: {k}");
        }
        assert_eq!((fit.rode, fit.pushed, fit.inside), (4, 1, 1), "only the vertex still inside after the ride is pushed: {fit:?}");

        let (pushed_only, _) = on_lids(&lash, &[[0.0; 3]; 4], std::slice::from_ref(&eye), &lash_settings, None);
        let edge = |p: &[Point]| dot(sub(p[1], p[0]), sub(p[1], p[0])).sqrt();
        assert!((edge(&pushed_only) - edge(&lash)).abs() > 1e-4, "without the ride the push bends the card at its root");
        let (none, fit) = on_lids(&lash, &rode, &[], &lash_settings, None);
        assert_eq!((none[0], fit.pushed), (add(lash[0], rode[0]), 0));

        let deep = add(lash[3], rode[3]);
        let dir = deep.map(|x| x / dot(deep, deep).sqrt());
        let s3 = eye.surface(dir).unwrap().max(eye.radius);
        let u = cross(dir, [1.0, 0.0, 0.0]);
        let u = u.map(|x| x / dot(u, u).sqrt());
        let v = cross(dir, u);
        let centre = dir.map(|x| x * (s3 + 0.0001));
        let corner = |a: f64, b: f64| add(centre, add(u.map(|x| x * a), v.map(|x| x * b)));
        let lid_points = vec![corner(-0.003, -0.003), corner(0.003, -0.003), corner(0.003, 0.003), corner(-0.003, 0.003)];
        let lid_triangles = vec![[0, 1, 2], [0, 2, 3]];
        let closed = Skin::new(&lid_points, &lid_triangles);
        let (under, fit) = on_lids(&lash, &rode, std::slice::from_ref(&eye), &lash_settings, Some(&closed));
        assert_eq!(under[3], deep, "a vertex a lid covers stays hidden where it is instead of being drawn up against the lid's skin");
        assert_eq!((fit.covered_inside, fit.inside, fit.pushed), (1, 0, 0));
        let skimming = [dir.map(|x| x * (s3 + 0.00002))];
        let (kept, fit) = on_lids(&skimming, &[[0.0; 3]], std::slice::from_ref(&eye), &lash_settings, Some(&closed));
        assert_eq!((kept[0], fit.covered_near, fit.pushed), (skimming[0], 1, 0), "a vertex already out of the eye and under the lid is left there");
        let (open, _) = on_lids(&skimming, &[[0.0; 3]], std::slice::from_ref(&eye), &lash_settings, None);
        assert!((dot(open[0], open[0]).sqrt() - (s3 + lash_settings.clearance)).abs() < 1e-9, "with no lid over it, it goes to the clearance");

        let target = gf_core::catalog::SparseTarget { indices: vec![3, 25], deltas: vec![[0.001, 0.0, 0.0], [1.0, 1.0, 1.0]] };
        let mut shaped = uncleared.clone();
        shaped[3][0] += 1.0 * 0.001f32 as f64;
        assert!(skin.moves(&uncleared, Some(&target), &shaped).is_empty(), "a target alone is not a lid move");
    }
}
