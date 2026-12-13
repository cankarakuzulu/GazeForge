use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

const MM: f32 = 1000.0;
const WALK_SLACK: f32 = 1.1;
const WALK_FAR: f32 = 1.3;
const KEEP_OUT_SLACK: f32 = 0.00005;

pub type Region = Vec<(u32, f32)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dab {
    Grab { delta_m: [f32; 3] },
    Inflate { amount_mm: f32 },
    Smooth { strength: f32 },
    Flatten { strength: f32 },
    Pinch { strength: f32 },
}

pub struct Surface {
    pub rest: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub weld: Vec<u32>,
    pub plane_x: f32,
    member_start: Vec<u32>,
    members: Vec<u32>,
    edge_start: Vec<u32>,
    edges: Vec<u32>,
    corner_start: Vec<u32>,
    corners: Vec<u32>,
    link_start: Vec<u32>,
    links: Vec<u32>,
}

#[derive(Default)]
pub struct Stroke {
    index: HashMap<u32, usize>,
    vertices: Vec<u32>,
    before: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub vertices: Vec<u32>,
    pub before: Vec<[f32; 3]>,
    pub after: Vec<[f32; 3]>,
}

impl Stroke {
    pub fn touch(&mut self, vertex: u32, current: [f32; 3]) {
        if !self.index.contains_key(&vertex) {
            self.index.insert(vertex, self.vertices.len());
            self.vertices.push(vertex);
            self.before.push(current);
        }
    }

    pub fn finish(self, offsets: &[[f32; 3]]) -> Step {
        let mut order: Vec<usize> = (0..self.vertices.len()).filter(|&i| offsets[self.vertices[i] as usize] != self.before[i]).collect();
        order.sort_unstable_by_key(|&i| self.vertices[i]);
        Step {
            vertices: order.iter().map(|&i| self.vertices[i]).collect(),
            before: order.iter().map(|&i| self.before[i]).collect(),
            after: order.iter().map(|&i| offsets[self.vertices[i] as usize]).collect(),
        }
    }
}

impl Step {
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    pub fn undo(&self, offsets: &mut [[f32; 3]]) {
        for (v, o) in self.vertices.iter().zip(&self.before) {
            offsets[*v as usize] = *o;
        }
    }

    pub fn redo(&self, offsets: &mut [[f32; 3]]) {
        for (v, o) in self.vertices.iter().zip(&self.after) {
            offsets[*v as usize] = *o;
        }
    }
}

#[derive(PartialEq)]
struct Reach(f32, u32);

impl Eq for Reach {}

impl Ord for Reach {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.total_cmp(&self.0).then(other.1.cmp(&self.1))
    }
}

impl PartialOrd for Reach {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(a: [f32; 3]) -> f32 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn groups(count: usize, pairs: &mut Vec<(u32, u32)>) -> (Vec<u32>, Vec<u32>) {
    pairs.sort_unstable();
    pairs.dedup();
    let mut start = vec![0u32; count + 1];
    for (a, _) in pairs.iter() {
        start[*a as usize + 1] += 1;
    }
    for i in 0..count {
        start[i + 1] += start[i];
    }
    (start, pairs.iter().map(|p| p.1).collect())
}

pub fn stretch(rest: [[f32; 3]; 3], now: [[f32; 3]; 3]) -> (f32, f32) {
    let metric = |t: [[f32; 3]; 3]| {
        let (a, b) = (sub(t[1], t[0]).map(f64::from), sub(t[2], t[0]).map(f64::from));
        let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
        (dot(a, a), dot(a, b), dot(b, b))
    };
    let ((e, f, g), (p, q, r)) = (metric(rest), metric(now));
    let det = e * g - f * f;
    if !(det > 0.0) {
        return (1.0, 1.0);
    }
    let trace = (g * p - 2.0 * f * q + e * r) / det;
    let ratio = ((p * r - q * q) / det).max(0.0);
    let root = (trace * trace - 4.0 * ratio).max(0.0).sqrt();
    ((((trace - root) * 0.5).max(0.0)).sqrt() as f32, (((trace + root) * 0.5).max(0.0)).sqrt() as f32)
}

pub fn falloff(distance: f32, radius: f32) -> f32 {
    if !(radius > 0.0) || distance >= radius {
        return 0.0;
    }
    let t = distance / radius;
    (1.0 - t * t) * (1.0 - t * t)
}

impl Surface {
    pub fn new(rest: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>) -> Result<Surface, String> {
        if rest.is_empty() {
            return Err("the surface has no vertex".into());
        }
        if let Some(i) = rest.iter().position(|p| p.iter().any(|x| !x.is_finite())) {
            return Err(format!("vertex {i} has a NaN or infinite coordinate"));
        }
        if let Some(i) = triangles.iter().position(|t| t.iter().any(|&v| v as usize >= rest.len())) {
            return Err(format!("triangle {i} names a vertex past the {} the surface has", rest.len()));
        }
        let mut first: HashMap<[u32; 3], u32> = HashMap::with_capacity(rest.len());
        let mut weld = Vec::with_capacity(rest.len());
        for p in &rest {
            let key = p.map(|x| (x + 0.0).to_bits());
            let next = first.len() as u32;
            weld.push(*first.entry(key).or_insert(next));
        }
        let welded = first.len();
        let mut pairs: Vec<(u32, u32)> = weld.iter().enumerate().map(|(v, &w)| (w, v as u32)).collect();
        let (member_start, members) = groups(welded, &mut pairs);
        let mut pairs = Vec::with_capacity(triangles.len() * 6);
        let mut at = Vec::with_capacity(triangles.len() * 3);
        for (t, tri) in triangles.iter().enumerate() {
            let w = tri.map(|v| weld[v as usize]);
            for k in 0..3 {
                at.push((w[k], t as u32));
                if w[k] != w[(k + 1) % 3] {
                    pairs.push((w[k], w[(k + 1) % 3]));
                    pairs.push((w[(k + 1) % 3], w[k]));
                }
            }
        }
        let (edge_start, edges) = groups(welded, &mut pairs);
        let mut across: HashMap<(u32, u32), [u32; 2]> = HashMap::with_capacity(triangles.len() * 2);
        for tri in &triangles {
            let w = tri.map(|v| weld[v as usize]);
            for k in 0..3 {
                let (a, b, far) = (w[k], w[(k + 1) % 3], w[(k + 2) % 3]);
                let slot = across.entry((a.min(b), a.max(b))).or_insert([u32::MAX; 2]);
                if slot[0] == u32::MAX {
                    slot[0] = far;
                } else if slot[1] == u32::MAX {
                    slot[1] = far;
                }
            }
        }
        for &[c, d] in across.values() {
            if d != u32::MAX && c != d {
                pairs.push((c, d));
                pairs.push((d, c));
            }
        }
        let (link_start, links) = groups(welded, &mut pairs);
        let (corner_start, corners) = groups(welded, &mut at);
        let (lo, hi) = rest.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        Ok(Surface { rest, triangles, weld, plane_x: 0.5 * (lo + hi), member_start, members, edge_start, edges, corner_start, corners, link_start, links })
    }

    pub fn welded(&self) -> usize {
        self.member_start.len() - 1
    }

    pub fn members(&self, id: u32) -> &[u32] {
        &self.members[self.member_start[id as usize] as usize..self.member_start[id as usize + 1] as usize]
    }

    pub fn neighbours(&self, id: u32) -> &[u32] {
        &self.edges[self.edge_start[id as usize] as usize..self.edge_start[id as usize + 1] as usize]
    }

    fn linked(&self, id: u32) -> &[u32] {
        &self.links[self.link_start[id as usize] as usize..self.link_start[id as usize + 1] as usize]
    }

    fn around(&self, id: u32) -> &[u32] {
        &self.corners[self.corner_start[id as usize] as usize..self.corner_start[id as usize + 1] as usize]
    }

    pub fn positions(&self, offsets_mm: &[[f32; 3]]) -> Vec<[f32; 3]> {
        self.rest.iter().zip(offsets_mm).map(|(p, o)| [p[0] + o[0] / MM, p[1] + o[1] / MM, p[2] + o[2] / MM]).collect()
    }

    fn at(&self, offsets_mm: &[[f32; 3]], id: u32) -> [f32; 3] {
        let v = self.members(id)[0] as usize;
        let (p, o) = (self.rest[v], offsets_mm[v]);
        [p[0] + o[0] / MM, p[1] + o[1] / MM, p[2] + o[2] / MM]
    }

    pub fn normal(&self, offsets_mm: &[[f32; 3]], id: u32) -> [f32; 3] {
        let mut sum = [0.0f32; 3];
        for &t in self.around(id) {
            let [a, b, c] = self.triangles[t as usize].map(|v| self.at(offsets_mm, self.weld[v as usize]));
            let n = cross(sub(b, a), sub(c, a));
            sum = [sum[0] + n[0], sum[1] + n[1], sum[2] + n[2]];
        }
        let l = length(sum);
        if l > 0.0 { [sum[0] / l, sum[1] / l, sum[2] / l] } else { [0.0; 3] }
    }

    pub fn normals(&self, offsets_mm: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let welded: Vec<[f32; 3]> = (0..self.welded() as u32).map(|id| self.normal(offsets_mm, id)).collect();
        self.weld.iter().map(|&w| welded[w as usize]).collect()
    }

    fn walk(&self, offsets_mm: &[[f32; 3]], seeds: &[u32], point: [f32; 3], radius_m: f32) -> Region {
        let limit = radius_m * WALK_SLACK;
        let mut reach: HashMap<u32, f32> = HashMap::new();
        let mut heap = BinaryHeap::new();
        for &id in seeds {
            let d = length(sub(self.at(offsets_mm, id), point));
            if d < limit && reach.get(&id).is_none_or(|&known| d < known) {
                reach.insert(id, d);
                heap.push(Reach(d, id));
            }
        }
        while let Some(Reach(d, id)) = heap.pop() {
            if reach.get(&id).is_some_and(|&known| d > known) {
                continue;
            }
            let here = self.at(offsets_mm, id);
            for &next in self.linked(id) {
                let far = d + length(sub(self.at(offsets_mm, next), here));
                if far < limit && reach.get(&next).is_none_or(|&known| far < known) {
                    reach.insert(next, far);
                    heap.push(Reach(far, next));
                }
            }
        }
        let weight = |(id, walked): (u32, f32)| {
            let straight = length(sub(self.at(offsets_mm, id), point));
            let detour = ((walked / straight.max(f32::MIN_POSITIVE) - WALK_SLACK) / (WALK_FAR - WALK_SLACK)).clamp(0.0, 1.0);
            (id, falloff(straight + (walked - straight).max(0.0) * detour, radius_m))
        };
        let mut out: Region = reach.into_iter().map(weight).filter(|r| r.1 > 0.0).collect();
        out.sort_unstable_by_key(|r| r.0);
        out
    }

    pub fn region(&self, offsets_mm: &[[f32; 3]], triangle: usize, point: [f32; 3], radius_m: f32) -> Region {
        let Some(tri) = self.triangles.get(triangle) else { return Vec::new() };
        self.walk(offsets_mm, &tri.map(|v| self.weld[v as usize]), point, radius_m)
    }

    pub fn mirror_point(&self, point: [f32; 3]) -> [f32; 3] {
        [2.0 * self.plane_x - point[0], point[1], point[2]]
    }

    pub fn nearest(&self, offsets_mm: &[[f32; 3]], point: [f32; 3]) -> (u32, f32) {
        let mut best = (0u32, f32::MAX);
        for id in 0..self.welded() as u32 {
            let d = length(sub(self.at(offsets_mm, id), point));
            if d < best.1 {
                best = (id, d);
            }
        }
        best
    }

    pub fn mirrored_region(&self, offsets_mm: &[[f32; 3]], point: [f32; 3], radius_m: f32) -> Region {
        let across = self.mirror_point(point);
        let (id, _) = self.nearest(offsets_mm, across);
        let mut seeds = vec![id];
        seeds.extend_from_slice(self.neighbours(id));
        self.walk(offsets_mm, &seeds, across, radius_m)
    }

    pub fn rims(&self) -> Vec<Vec<u32>> {
        fn find(root: &mut HashMap<u32, u32>, mut x: u32) -> u32 {
            loop {
                let up = *root.entry(x).or_insert(x);
                if up == x {
                    return x;
                }
                let over = root[&up];
                root.insert(x, over);
                x = up;
            }
        }
        let mut uses: HashMap<(u32, u32), u32> = HashMap::with_capacity(self.triangles.len() * 2);
        for tri in &self.triangles {
            let w = tri.map(|v| self.weld[v as usize]);
            for k in 0..3 {
                let (a, b) = (w[k], w[(k + 1) % 3]);
                if a != b {
                    *uses.entry((a.min(b), a.max(b))).or_insert(0) += 1;
                }
            }
        }
        let mut open: Vec<(u32, u32)> = uses.into_iter().filter(|u| u.1 == 1).map(|u| u.0).collect();
        open.sort_unstable();
        let mut root: HashMap<u32, u32> = HashMap::new();
        for &(a, b) in &open {
            let (ra, rb) = (find(&mut root, a), find(&mut root, b));
            if ra != rb {
                root.insert(ra.max(rb), ra.min(rb));
            }
        }
        let mut ids: Vec<u32> = root.keys().copied().collect();
        ids.sort_unstable();
        let mut loops: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
        for id in ids {
            let r = find(&mut root, id);
            loops.entry(r).or_default().push(id);
        }
        loops.into_values().collect()
    }

    pub fn zone(&self, centre: [f32; 3], inner_m: f32, points: &[[f32; 3]], reach_m: f32) -> Vec<f32> {
        (0..self.welded() as u32)
            .map(|id| {
                let p = self.rest[self.members(id)[0] as usize];
                let ball = length(sub(p, centre)) - inner_m;
                points.iter().map(|q| length(sub(p, *q)) - reach_m).fold(ball, f32::min)
            })
            .collect()
    }

    pub fn faded(&self, zone: &[f32], fade_m: f32, keep: impl Fn([f32; 3]) -> f32) -> Region {
        zone.iter()
            .enumerate()
            .filter_map(|(id, &d)| {
                let w = if d <= 0.0 { 1.0 } else { falloff(d, fade_m) };
                let w = if w > 0.0 { w * keep(self.rest[self.members(id as u32)[0] as usize]) } else { 0.0 };
                (w > 0.0).then_some((id as u32, w))
            })
            .collect()
    }

    pub fn keep_out(&self, offsets_mm: &mut [[f32; 3]], stroke: &mut Stroke, ids: impl IntoIterator<Item = u32>, rest_centre: [f32; 3], centre: [f32; 3], radius_m: f32) -> usize {
        let mut pushed = 0;
        for id in ids {
            let first = self.members(id)[0] as usize;
            let floor = length(sub(self.rest[first], rest_centre)).min(radius_m);
            let out = sub(self.at(offsets_mm, id), centre);
            let d = length(out);
            if d >= floor - KEEP_OUT_SLACK || !(d > 0.0) {
                continue;
            }
            let k = floor / d;
            for &v in self.members(id) {
                let (o, r) = (&mut offsets_mm[v as usize], self.rest[v as usize]);
                stroke.touch(v, *o);
                *o = [0, 1, 2].map(|a| (centre[a] + out[a] * k - r[a]) * MM);
            }
            pushed += 1;
        }
        pushed
    }

    fn frame(&self, offsets_mm: &[[f32; 3]], region: &[(u32, f32)]) -> ([f32; 3], [f32; 3]) {
        let (mut c, mut n, mut sum) = ([0.0f32; 3], [0.0f32; 3], 0.0f32);
        for &(id, w) in region {
            let (p, q) = (self.at(offsets_mm, id), self.normal(offsets_mm, id));
            c = [0, 1, 2].map(|a| c[a] + p[a] * w);
            n = [0, 1, 2].map(|a| n[a] + q[a] * w);
            sum += w;
        }
        let c = if sum > 0.0 { c.map(|x| x / sum) } else { c };
        let len = length(n);
        (c, if len > 0.0 { n.map(|x| x / len) } else { n })
    }

    fn moves(&self, offsets_mm: &[[f32; 3]], region: &[(u32, f32)], dab: &Dab) -> Vec<[f32; 3]> {
        let (centre, up) = match dab {
            Dab::Flatten { .. } | Dab::Pinch { .. } => self.frame(offsets_mm, region),
            _ => ([0.0; 3], [0.0; 3]),
        };
        region
            .iter()
            .map(|&(id, w)| match *dab {
                Dab::Grab { delta_m } => delta_m.map(|x| x * MM * w),
                Dab::Inflate { amount_mm } => self.normal(offsets_mm, id).map(|x| x * amount_mm * w),
                Dab::Smooth { strength } => {
                    let near = self.neighbours(id);
                    if near.is_empty() {
                        return [0.0; 3];
                    }
                    let mut mean = [0.0f32; 3];
                    for &n in near {
                        let p = self.at(offsets_mm, n);
                        mean = [mean[0] + p[0], mean[1] + p[1], mean[2] + p[2]];
                    }
                    let here = self.at(offsets_mm, id);
                    let k = strength.clamp(0.0, 1.0) * w * MM;
                    [0, 1, 2].map(|a| (mean[a] / near.len() as f32 - here[a]) * k)
                }
                Dab::Flatten { strength } => {
                    let p = self.at(offsets_mm, id);
                    let d: f32 = (0..3).map(|a| (p[a] - centre[a]) * up[a]).sum();
                    let k = strength.clamp(-1.0, 1.0) * w * MM;
                    up.map(|x| -x * d * k)
                }
                Dab::Pinch { strength } => {
                    let to = sub(centre, self.at(offsets_mm, id));
                    let along: f32 = (0..3).map(|a| to[a] * up[a]).sum();
                    let k = strength.clamp(-1.0, 1.0) * w * MM;
                    [0, 1, 2].map(|a| (to[a] - up[a] * along) * k)
                }
            })
            .collect()
    }

    pub fn dab(&self, offsets_mm: &mut [[f32; 3]], stroke: &mut Stroke, region: &[(u32, f32)], mirrored: Option<&[(u32, f32)]>, dab: &Dab) {
        let mut total: HashMap<u32, ([f32; 3], f32, f32)> = HashMap::new();
        let mut add = |region: &[(u32, f32)], moves: Vec<[f32; 3]>| {
            for (&(id, w), m) in region.iter().zip(moves) {
                let slot = total.entry(id).or_insert(([0.0; 3], 0.0, 0.0));
                slot.0 = [slot.0[0] + m[0], slot.0[1] + m[1], slot.0[2] + m[2]];
                slot.1 += w;
                slot.2 = slot.2.max(w);
            }
        };
        add(region, self.moves(offsets_mm, region, dab));
        if let Some(other) = mirrored {
            let turned = match *dab {
                Dab::Grab { delta_m } => Dab::Grab { delta_m: [-delta_m[0], delta_m[1], delta_m[2]] },
                same => same,
            };
            add(other, self.moves(offsets_mm, other, &turned));
        }
        let mut ids: Vec<u32> = total.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let (sum, weights, largest) = total[&id];
            if !(weights > 0.0) {
                continue;
            }
            let k = largest / weights;
            for &v in self.members(id) {
                let o = &mut offsets_mm[v as usize];
                stroke.touch(v, *o);
                *o = [o[0] + sum[0] * k, o[1] + sum[1] * k, o[2] + sum[2] * k];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f32 = 0.001;

    fn sheet(half: i32, z: f32, rest: &mut Vec<[f32; 3]>, triangles: &mut Vec<[u32; 3]>) -> u32 {
        let base = rest.len() as u32;
        let side = (2 * half + 1) as u32;
        for y in -half..=half {
            for x in -half..=half {
                rest.push([x as f32 * STEP, y as f32 * STEP, z]);
            }
        }
        for y in 0..side - 1 {
            for x in 0..side - 1 {
                let a = base + y * side + x;
                triangles.push([a, a + 1, a + side]);
                triangles.push([a + 1, a + side + 1, a + side]);
            }
        }
        base
    }

    fn plane(half: i32) -> Surface {
        let (mut rest, mut triangles) = (Vec::new(), Vec::new());
        sheet(half, 0.0, &mut rest, &mut triangles);
        Surface::new(rest, triangles).unwrap()
    }

    fn vertex(half: i32, x: i32, y: i32) -> usize {
        ((y + half) * (2 * half + 1) + x + half) as usize
    }

    fn triangle_at(s: &Surface, v: usize) -> usize {
        s.triangles.iter().position(|t| t[0] as usize == v).unwrap()
    }

    #[test]
    fn a_brush_walks_the_surface_and_does_not_reach_through_space() {
        let (mut rest, mut triangles) = (Vec::new(), Vec::new());
        sheet(6, 0.0, &mut rest, &mut triangles);
        let upper = sheet(6, 0.0005, &mut rest, &mut triangles) as usize;
        let s = Surface::new(rest, triangles).unwrap();
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        let centre = vertex(6, 0, 0);
        let region = s.region(&offsets, triangle_at(&s, centre), s.rest[centre], 0.004);
        assert!(region.len() > 20, "{}", region.len());
        let mut stroke = Stroke::default();
        s.dab(&mut offsets, &mut stroke, &region, None, &Dab::Grab { delta_m: [0.0, 0.0, 0.002] });
        assert_eq!(offsets[centre], [0.0, 0.0, 2.0]);
        assert!(offsets[upper..].iter().all(|o| *o == [0.0; 3]), "the sheet 0.5 mm above moved");
        let ring = offsets[vertex(6, 2, 0)][2];
        assert!((ring - 2.0 * falloff(0.002, 0.004)).abs() < 1e-4, "{ring}");
        assert_eq!(offsets[vertex(6, 5, 0)], [0.0; 3]);
    }

    #[test]
    fn seam_twins_move_as_one_vertex_and_the_walk_crosses_the_seam() {
        let (mut rest, mut triangles) = (Vec::new(), Vec::new());
        sheet(5, 0.0, &mut rest, &mut triangles);
        let side = 11u32;
        let mut twins = Vec::new();
        for y in 0..side {
            let old = y * side + 5;
            let new = rest.len() as u32;
            rest.push(rest[old as usize]);
            twins.push((old, new));
            for t in triangles.iter_mut() {
                if t.iter().any(|&v| v % side > 5 && v < side * side) {
                    for v in t.iter_mut() {
                        if *v == old {
                            *v = new;
                        }
                    }
                }
            }
        }
        let s = Surface::new(rest, triangles).unwrap();
        assert_eq!(s.welded(), 121);
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        let start = vertex(5, -1, 0);
        let region = s.region(&offsets, triangle_at(&s, start), s.rest[start], 0.0035);
        s.dab(&mut offsets, &mut Stroke::default(), &region, None, &Dab::Grab { delta_m: [0.0, 0.001, 0.0] });
        for (old, new) in twins {
            assert_eq!(offsets[old as usize], offsets[new as usize]);
        }
        assert!(offsets[vertex(5, 1, 0)][1] > 0.0, "the far side of the seam did not move");
    }

    #[test]
    fn a_mirrored_grab_is_symmetric_and_meets_itself_on_the_middle_plane() {
        let s = plane(10);
        assert!(s.plane_x.abs() < 1e-9);
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        let start = vertex(10, 2, 0);
        let region = s.region(&offsets, triangle_at(&s, start), s.rest[start], 0.005);
        let across = s.mirrored_region(&offsets, s.rest[start], 0.005);
        assert_eq!(across.len(), region.len());
        s.dab(&mut offsets, &mut Stroke::default(), &region, Some(&across), &Dab::Grab { delta_m: [0.001, 0.002, 0.0] });
        for y in -10..=10 {
            for x in 0..=10 {
                let (r, l) = (offsets[vertex(10, x, y)], offsets[vertex(10, -x, y)]);
                assert!((r[0] + l[0]).abs() < 1e-4 && (r[1] - l[1]).abs() < 1e-4, "{x} {y}: {r:?} {l:?}");
            }
            assert!(offsets[vertex(10, 0, y)][0].abs() < 1e-4);
        }
        assert!((offsets[start][1] - 2.0).abs() < 1e-5 && offsets[start][0] > 0.7 && offsets[start][0] < 0.9, "{:?}", offsets[start]);
        let (near, on) = (offsets[vertex(10, 1, 0)][1], offsets[vertex(10, 0, 0)][1]);
        assert!(on > 0.0 && (near - on).abs() < 0.6, "a step at the middle plane: {near} {on}");
        let mut one = vec![[0.0f32; 3]; s.rest.len()];
        s.dab(&mut one, &mut Stroke::default(), &region, None, &Dab::Grab { delta_m: [0.001, 0.002, 0.0] });
        assert_eq!(one[vertex(10, -3, 0)], [0.0; 3]);
    }

    #[test]
    fn undo_and_redo_return_every_offset_bit_for_bit() {
        let s = plane(8);
        let mut offsets: Vec<[f32; 3]> = (0..s.rest.len()).map(|i| [i as f32 * 0.013, 0.1 / (i as f32 + 3.0), -0.7]).collect();
        let before = offsets.clone();
        let mut stroke = Stroke::default();
        let start = vertex(8, 1, -2);
        for (k, dab) in [Dab::Grab { delta_m: [0.0003, -0.0002, 0.0011] }, Dab::Inflate { amount_mm: 0.37 }, Dab::Smooth { strength: 0.5 }, Dab::Grab { delta_m: [0.0001, 0.0, 0.0] }].iter().enumerate() {
            let radius = 0.003 + k as f32 * 0.001;
            let region = s.region(&offsets, triangle_at(&s, start), s.rest[start], radius);
            let across = s.mirrored_region(&offsets, s.rest[start], radius);
            s.dab(&mut offsets, &mut stroke, &region, if k % 2 == 0 { Some(&across) } else { None }, dab);
        }
        let step = stroke.finish(&offsets);
        let after = offsets.clone();
        assert!(!step.is_empty() && step.vertices.len() < s.rest.len());
        assert!(step.vertices.windows(2).all(|w| w[0] < w[1]));
        step.undo(&mut offsets);
        assert!(offsets.iter().zip(&before).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)));
        step.redo(&mut offsets);
        assert!(offsets.iter().zip(&after).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)));
        assert!(Stroke::default().finish(&offsets).is_empty());
    }

    #[test]
    fn the_open_edges_form_one_loop_per_sheet_and_a_stretch_is_read_per_triangle() {
        let rims = plane(3).rims();
        assert_eq!((rims.len(), rims[0].len()), (1, 24));
        let (mut rest, mut triangles) = (Vec::new(), Vec::new());
        sheet(2, 0.0, &mut rest, &mut triangles);
        sheet(1, 0.01, &mut rest, &mut triangles);
        let two = Surface::new(rest, triangles).unwrap();
        let mut sizes: Vec<usize> = two.rims().iter().map(Vec::len).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, vec![8, 16]);
        let rest = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5;
        assert!(near(stretch(rest, [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]]), (1.0, 2.0)));
        assert!(near(stretch(rest, [[5.0, 1.0, 0.0], [5.0, 1.0, 0.5], [5.0, 4.0, 0.0]]), (0.5, 3.0)));
        assert!(near(stretch(rest, [[0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [-1.0, 0.0, 1.0]]), (1.0, 1.0)));
        assert_eq!(stretch([[0.0; 3]; 3], rest), (1.0, 1.0));
    }

    #[test]
    fn a_zone_is_full_inside_and_fades_out_and_keep_out_holds_the_skin_off_the_ball() {
        let s = plane(12);
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        let centre = [0.0, 0.0, -0.010];
        let zone = s.zone(centre, 0.012, &[[-0.011, 0.0, 0.0]], 0.002);
        let region = s.faded(&zone, 0.003, |p| if p[1] > 0.0045 { 0.0 } else { 1.0 });
        let weight = |v: usize| region.iter().find(|r| r.0 == s.weld[v]).map_or(0.0, |r| r.1);
        assert_eq!(weight(vertex(12, 0, 0)), 1.0);
        assert_eq!(weight(vertex(12, 3, 0)), 1.0);
        let fade = weight(vertex(12, 10, 0));
        assert!(fade > 0.0 && fade < 1.0, "{fade}");
        assert_eq!(weight(vertex(12, 12, 0)), 0.0);
        assert_eq!(weight(vertex(12, -12, 0)), 1.0);
        assert_eq!(weight(vertex(12, -12, 6)), 0.0);
        assert_eq!(weight(vertex(12, 0, 5)), 0.0);
        assert!((zone[s.weld[vertex(12, 12, 0)] as usize] - (0.000244f32.sqrt() - 0.012)).abs() < 1e-6);
        let mut stroke = Stroke::default();
        let middle = vertex(12, 0, 0);
        offsets[middle] = [0.0, 0.0, -4.0];
        offsets[vertex(12, 12, 0)] = [0.0, 0.0, -4.0];
        let all: Vec<u32> = (0..s.welded() as u32).collect();
        assert_eq!(s.keep_out(&mut offsets, &mut stroke, all.iter().copied(), centre, centre, 0.0125), 1);
        assert!((offsets[middle][2] + 0.0).abs() < 1e-3, "{:?}", offsets[middle]);
        assert_eq!(offsets[vertex(12, 12, 0)], [0.0, 0.0, -4.0]);
        let step = stroke.finish(&offsets);
        assert_eq!(step.vertices, vec![middle as u32]);
        let raised = [0.0, 0.0, -0.007];
        assert!(s.keep_out(&mut offsets, &mut Stroke::default(), all.iter().copied(), centre, raised, 0.0125) >= 1);
        assert!((offsets[middle][2] - 3.0).abs() < 1e-3, "{:?}", offsets[middle]);
    }

    #[test]
    fn inflate_follows_the_normal_and_smooth_lowers_a_spike() {
        let s = plane(6);
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        let centre = vertex(6, 0, 0);
        let region = s.region(&offsets, triangle_at(&s, centre), s.rest[centre], 0.003);
        s.dab(&mut offsets, &mut Stroke::default(), &region, None, &Dab::Inflate { amount_mm: 0.5 });
        assert!((offsets[centre][2] - 0.5).abs() < 1e-5 && offsets[centre][0].abs() < 1e-6, "{:?}", offsets[centre]);
        let mut spike = vec![[0.0f32; 3]; s.rest.len()];
        spike[centre] = [0.0, 0.0, 1.0];
        let region = s.region(&spike, triangle_at(&s, centre), s.positions(&spike)[centre], 0.003);
        s.dab(&mut spike, &mut Stroke::default(), &region, None, &Dab::Smooth { strength: 1.0 });
        assert!(spike[centre][2] < 0.05 && spike[centre][2] > -0.05, "{:?}", spike[centre]);
        let normals = s.normals(&vec![[0.0f32; 3]; s.rest.len()]);
        assert!(normals.iter().all(|n| (n[2] - 1.0).abs() < 1e-6));
    }

    #[test]
    fn flatten_levels_bumps_to_the_mean_plane_and_pinch_pulls_along_the_surface() {
        let s = plane(6);
        let centre = vertex(6, 0, 0);
        let mut bumpy = vec![[0.0f32; 3]; s.rest.len()];
        for i in -2..=2 {
            for j in -2..=2 {
                bumpy[vertex(6, i, j)] = [0.0, 0.0, if (i + j) % 2 == 0 { 0.4 } else { -0.4 }];
            }
        }
        let flat_rest = vec![[0.0f32; 3]; s.rest.len()];
        let region = s.region(&flat_rest, triangle_at(&s, centre), s.rest[centre], 0.003);
        let full: Vec<u32> = region.iter().filter(|r| r.1 >= 0.5).map(|r| r.0).collect();
        assert!(full.len() >= 5, "{}", full.len());
        let spread = |o: &[[f32; 3]]| full.iter().map(|&id| o[s.members(id)[0] as usize][2]).fold((f32::MAX, f32::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)));
        let before = spread(&bumpy);
        let mut flat = bumpy.clone();
        s.dab(&mut flat, &mut Stroke::default(), &region, None, &Dab::Flatten { strength: 1.0 });
        let after = spread(&flat);
        assert!(after.1 - after.0 < 0.6 * (before.1 - before.0), "{before:?} -> {after:?}");
        let mut rough = bumpy.clone();
        s.dab(&mut rough, &mut Stroke::default(), &region, None, &Dab::Flatten { strength: -1.0 });
        let away = spread(&rough);
        assert!(away.1 - away.0 > before.1 - before.0, "{before:?} -> {away:?}");

        let side = vertex(6, 1, 0);
        let mut pinched = vec![[0.0f32; 3]; s.rest.len()];
        s.dab(&mut pinched, &mut Stroke::default(), &region, None, &Dab::Pinch { strength: 0.5 });
        let dx = s.rest[centre][0] - s.rest[side][0];
        assert!(pinched[side][0] * dx > 0.0 && pinched[side][2].abs() < 1e-5, "{:?}", pinched[side]);
        let mut spread_out = vec![[0.0f32; 3]; s.rest.len()];
        s.dab(&mut spread_out, &mut Stroke::default(), &region, None, &Dab::Pinch { strength: -0.5 });
        assert!(spread_out[side][0] * dx < 0.0, "{:?}", spread_out[side]);
    }

    #[test]
    fn the_mirrored_brush_lands_on_a_surface_that_is_not_symmetric() {
        let (mut rest, mut triangles) = (Vec::new(), Vec::new());
        sheet(8, 0.0, &mut rest, &mut triangles);
        for p in rest.iter_mut().filter(|p| p[0] < -0.0005) {
            *p = [p[0] * 1.07 + 0.0002, p[1] + 0.0003, p[2] + 0.0004];
        }
        let s = Surface::new(rest, triangles).unwrap();
        let offsets = vec![[0.0f32; 3]; s.rest.len()];
        let start = vertex(8, 3, 1);
        let across = s.mirrored_region(&offsets, s.rest[start], 0.006);
        let (near, d) = s.nearest(&offsets, s.mirror_point(s.rest[start]));
        assert!(d < 0.0008 && s.rest[s.members(near)[0] as usize][0] < 0.0);
        let heaviest = across.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert_eq!(heaviest.0, near);
        assert!(across.len() > 60, "{}", across.len());
        let mut covered: Vec<u32> = across.iter().map(|r| r.0).collect();
        covered.sort_unstable();
        for &(id, w) in &across {
            assert!(w < 0.5 || s.neighbours(id).iter().all(|n| covered.binary_search(n).is_ok()), "a hole beside vertex {id}");
        }
        assert!(Surface::new(vec![[0.0; 3]], vec![[0, 1, 2]]).is_err());
        assert!(Surface::new(vec![[f32::NAN, 0.0, 0.0]], vec![]).is_err());
    }
}
