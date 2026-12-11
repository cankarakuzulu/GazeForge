use crate::sculpt::{Stroke, Surface};
use std::collections::HashMap;

const NEAR_M: f64 = 0.0005;
const WIDE_M: f64 = 0.002;
const CELL_M: f64 = 0.004;
const RINGS: i32 = 16;
const MM: f64 = 1000.0;

type P = [f64; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Follow {
    Surface,
    Pieces,
}

impl Follow {
    pub const NAMES: [&'static str; 2] = ["surface", "pieces"];

    pub fn parse(name: &str) -> Option<Follow> {
        match name {
            "surface" => Some(Follow::Surface),
            "pieces" => Some(Follow::Pieces),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Tie {
    vertex: u32,
    weight: f64,
    arm: P,
}

#[derive(Clone, Copy)]
struct Anchor {
    corners: [u32; 3],
    weights: [f64; 3],
    arm: P,
    share: f64,
}

pub struct Follower {
    anchors: Vec<Anchor>,
    start: Vec<u32>,
    ties: Vec<Tie>,
    reach_start: Vec<u32>,
    reach: Vec<u32>,
    rest_normals: Vec<[f32; 3]>,
    pub pieces: usize,
    pub farthest_m: f64,
}

fn wide(p: [f32; 3]) -> P {
    [p[0] as f64, p[1] as f64, p[2] as f64]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn mul(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: P, b: P) -> P {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn key(p: P) -> [i32; 3] {
    p.map(|x| (x / CELL_M).floor() as i32)
}

pub fn rotated(v: P, from: P, to: P) -> P {
    let axis = cross(from, to);
    let sine = dot(axis, axis).sqrt();
    if !(sine > 1e-9) {
        return v;
    }
    let cosine = dot(from, to);
    let k = mul(axis, 1.0 / sine);
    let side = cross(k, v);
    let along = dot(k, v) * (1.0 - cosine);
    [0, 1, 2].map(|a| v[a] * cosine + side[a] * sine + k[a] * along)
}

fn unit(v: P) -> Option<P> {
    let l = dot(v, v).sqrt();
    (l > 1e-12).then(|| mul(v, 1.0 / l))
}

fn frame(normal: P, edge: P) -> Option<[P; 3]> {
    let n = unit(normal)?;
    let t = unit(sub(edge, mul(n, dot(edge, n))))?;
    Some([t, cross(n, t), n])
}

fn carried(arm: P, from: Option<[P; 3]>, to: Option<[P; 3]>) -> P {
    match (from, to) {
        (Some(f), Some(t)) => add(add(mul(t[0], dot(arm, f[0])), mul(t[1], dot(arm, f[1]))), mul(t[2], dot(arm, f[2]))),
        _ => arm,
    }
}

fn closest(p: P, a: P, b: P, c: P) -> (P, [f64; 3]) {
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
        return (add(a, mul(ab, v)), [1.0 - v, v, 0.0]);
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (add(a, mul(ac, w)), [1.0 - w, 0.0, w]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (add(b, mul(sub(c, b), w)), [0.0, 1.0 - w, w]);
    }
    let sum = va + vb + vc;
    if !(sum.abs() > 0.0) {
        return (a, [1.0, 0.0, 0.0]);
    }
    let (v, w) = (vb / sum, vc / sum);
    (add(a, add(mul(ab, v), mul(ac, w))), [1.0 - v - w, v, w])
}

struct Near {
    distance: f64,
    triangle: u32,
    point: P,
    weights: [f64; 3],
}

struct Finder<'a> {
    skin: &'a Surface,
    triangles: HashMap<[i32; 3], Vec<u32>>,
    vertices: HashMap<[i32; 3], Vec<u32>>,
}

impl<'a> Finder<'a> {
    fn new(skin: &'a Surface) -> Finder<'a> {
        let mut triangles: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for (t, tri) in skin.triangles.iter().enumerate() {
            let corners = tri.map(|v| key(wide(skin.rest[v as usize])));
            let lo = [0, 1, 2].map(|a| corners.iter().map(|c| c[a]).min().unwrap_or(0));
            let hi = [0, 1, 2].map(|a| corners.iter().map(|c| c[a]).max().unwrap_or(0));
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        triangles.entry([x, y, z]).or_default().push(t as u32);
                    }
                }
            }
        }
        let mut vertices: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
        for id in 0..skin.welded() as u32 {
            let v = skin.members(id)[0];
            vertices.entry(key(wide(skin.rest[v as usize]))).or_default().push(v);
        }
        Finder { skin, triangles, vertices }
    }

    fn measure(&self, p: P, t: u32, best: &mut Option<Near>) {
        let [a, b, c] = self.skin.triangles[t as usize].map(|v| wide(self.skin.rest[v as usize]));
        let (point, weights) = closest(p, a, b, c);
        let d = sub(p, point);
        let distance = dot(d, d).sqrt();
        if best.as_ref().is_none_or(|n| distance < n.distance) {
            *best = Some(Near { distance, triangle: t, point, weights });
        }
    }

    fn nearest(&self, p: P) -> Option<Near> {
        let at = key(p);
        let mut best: Option<Near> = None;
        for ring in 0..=RINGS {
            for x in -ring..=ring {
                for y in -ring..=ring {
                    for z in -ring..=ring {
                        if x.abs().max(y.abs()).max(z.abs()) != ring {
                            continue;
                        }
                        if let Some(list) = self.triangles.get(&[at[0] + x, at[1] + y, at[2] + z]) {
                            for &t in list {
                                self.measure(p, t, &mut best);
                            }
                        }
                    }
                }
            }
            if best.as_ref().is_some_and(|n| n.distance <= ring as f64 * CELL_M) {
                return best;
            }
        }
        for t in 0..self.skin.triangles.len() as u32 {
            self.measure(p, t, &mut best);
        }
        best
    }

    fn around(&self, p: P, radius: f64) -> Vec<(u32, f64)> {
        let (at, reach) = (key(p), (radius / CELL_M).ceil() as i32);
        let mut out = Vec::new();
        for x in -reach..=reach {
            for y in -reach..=reach {
                for z in -reach..=reach {
                    if let Some(list) = self.vertices.get(&[at[0] + x, at[1] + y, at[2] + z]) {
                        for &v in list {
                            let d = sub(p, wide(self.skin.rest[v as usize]));
                            let t = dot(d, d).sqrt() / radius;
                            if t < 1.0 {
                                out.push((v, (1.0 - t * t) * (1.0 - t * t)));
                            }
                        }
                    }
                }
            }
        }
        out.sort_unstable_by_key(|e| e.0);
        out
    }
}

fn pieces(rest: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<u32> {
    let mut first: HashMap<[u32; 3], u32> = HashMap::with_capacity(rest.len());
    let mut parent: Vec<u32> = (0..rest.len() as u32).collect();
    fn root(parent: &mut [u32], mut a: u32) -> u32 {
        while parent[a as usize] != a {
            parent[a as usize] = parent[parent[a as usize] as usize];
            a = parent[a as usize];
        }
        a
    }
    for (v, p) in rest.iter().enumerate() {
        let twin = *first.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(v as u32);
        let r = root(&mut parent, twin);
        parent[v] = r;
    }
    for t in triangles {
        let r = root(&mut parent, t[0]);
        for &v in &t[1..] {
            let q = root(&mut parent, v);
            parent[q as usize] = r;
        }
    }
    (0..rest.len() as u32).map(|v| root(&mut parent, v)).collect()
}

impl Follower {
    pub fn bind(skin: &Surface, rest: &[[f32; 3]], triangles: &[[u32; 3]], kind: Follow) -> Result<Follower, String> {
        if let Some(i) = triangles.iter().position(|t| t.iter().any(|&v| v as usize >= rest.len())) {
            return Err(format!("triangle {i} names a vertex past the {} the follower has", rest.len()));
        }
        let finder = Finder::new(skin);
        let near: Vec<Near> = rest.iter().enumerate().map(|(i, p)| finder.nearest(wide(*p)).ok_or_else(|| format!("no skin triangle for follower vertex {i}"))).collect::<Result<_, _>>()?;
        let anchor = |n: &Near, p: P, share: f64| Anchor { corners: skin.triangles[n.triangle as usize], weights: n.weights, arm: sub(p, n.point), share };
        let mut anchors = Vec::with_capacity(rest.len());
        let mut start = Vec::with_capacity(rest.len() + 1);
        let mut ties: Vec<Tie> = Vec::new();
        let mut count = 0usize;
        match kind {
            Follow::Surface => {
                for (n, p) in near.iter().zip(rest) {
                    start.push(ties.len() as u32);
                    let p = wide(*p);
                    let t = ((n.distance - NEAR_M) / (WIDE_M - NEAR_M)).clamp(0.0, 1.0);
                    let mut far = t * t * (3.0 - 2.0 * t);
                    let ring = if far > 0.0 { finder.around(p, 2.0 * n.distance + 0.001) } else { Vec::new() };
                    let total: f64 = ring.iter().map(|e| e.1).sum();
                    if !(total > 0.0) {
                        far = 0.0;
                    }
                    anchors.push(anchor(n, p, 1.0 - far));
                    if far > 0.0 {
                        ties.extend(ring.iter().map(|&(vertex, w)| Tie { vertex, weight: far * w / total, arm: sub(p, wide(skin.rest[vertex as usize])) }));
                    }
                }
            }
            Follow::Pieces => {
                let piece = pieces(rest, triangles);
                let mut root: HashMap<u32, usize> = HashMap::new();
                for (v, &g) in piece.iter().enumerate() {
                    let slot = root.entry(g).or_insert(v);
                    if near[v].distance < near[*slot].distance {
                        *slot = v;
                    }
                }
                count = root.len();
                for (v, p) in rest.iter().enumerate() {
                    start.push(ties.len() as u32);
                    anchors.push(anchor(&near[root[&piece[v]]], wide(*p), 1.0));
                }
            }
        }
        start.push(ties.len() as u32);
        let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(ties.len());
        for v in 0..rest.len() {
            for t in &ties[start[v] as usize..start[v + 1] as usize] {
                pairs.push((skin.weld[t.vertex as usize], v as u32));
            }
            if anchors[v].share > 0.0 {
                pairs.extend(anchors[v].corners.iter().map(|&c| (skin.weld[c as usize], v as u32)));
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut reach_start = vec![0u32; skin.welded() + 1];
        for &(id, _) in &pairs {
            reach_start[id as usize + 1] += 1;
        }
        for i in 0..skin.welded() {
            reach_start[i + 1] += reach_start[i];
        }
        let reach = pairs.iter().map(|p| p.1).collect();
        let rest_normals = skin.normals(&vec![[0.0; 3]; skin.rest.len()]);
        let farthest_m = near.iter().map(|n| n.distance).fold(0.0, f64::max);
        Ok(Follower { anchors, start, ties, reach_start, reach, rest_normals, pieces: count, farthest_m })
    }

    pub fn vertices(&self) -> usize {
        self.anchors.len()
    }

    pub fn offsets(&self, skin: &Surface, skin_offsets_mm: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let all: Vec<u32> = (0..self.vertices() as u32).collect();
        let home = self.places(skin, &vec![[0.0; 3]; skin.rest.len()], &all);
        let now = self.places(skin, skin_offsets_mm, &all);
        home.iter().zip(&now).map(|(a, b)| [0, 1, 2].map(|k| ((b[k] - a[k]) * MM) as f32)).collect()
    }

    pub fn roots(&self, skin: &Surface) -> Vec<[f32; 3]> {
        let mut seen: HashMap<[u32; 3], ()> = HashMap::new();
        let mut out = Vec::new();
        for a in self.anchors.iter().filter(|a| a.share > 0.0) {
            let mut p = [0.0; 3];
            for k in 0..3 {
                p = add(p, mul(wide(skin.rest[a.corners[k] as usize]), a.weights[k]));
            }
            let p = p.map(|x| x as f32);
            if seen.insert(p.map(f32::to_bits), ()).is_none() {
                out.push(p);
            }
        }
        out
    }

    pub fn reach(&self, skin: &Surface, moved: impl IntoIterator<Item = u32>) -> Vec<u32> {
        let mut ids: Vec<u32> = Vec::new();
        for id in moved {
            ids.push(id);
            ids.extend_from_slice(skin.neighbours(id));
        }
        ids.sort_unstable();
        ids.dedup();
        let mut out: Vec<u32> = ids.iter().flat_map(|&id| &self.reach[self.reach_start[id as usize] as usize..self.reach_start[id as usize + 1] as usize]).copied().collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn places(&self, skin: &Surface, skin_offsets_mm: &[[f32; 3]], vertices: &[u32]) -> Vec<P> {
        let mut normals: HashMap<u32, P> = HashMap::new();
        let mut normal = |i: usize| {
            let id = skin.weld[i];
            *normals.entry(id).or_insert_with(|| wide(skin.normal(skin_offsets_mm, id)))
        };
        let here = |i: usize| add(wide(skin.rest[i]), mul(wide(skin_offsets_mm[i]), 1.0 / MM));
        let mut frames: HashMap<u32, (Option<[P; 3]>, Option<[P; 3]>)> = HashMap::new();
        vertices
            .iter()
            .map(|&v| {
                let mut sum = [0.0; 3];
                let a = &self.anchors[v as usize];
                if a.share > 0.0 {
                    let c = a.corners.map(|c| c as usize);
                    let (mut base, mut from, mut to) = ([0.0; 3], [0.0; 3], [0.0; 3]);
                    for k in 0..3 {
                        base = add(base, mul(here(c[k]), a.weights[k]));
                        from = add(from, mul(wide(self.rest_normals[c[k]]), a.weights[k]));
                        to = add(to, mul(normal(c[k]), a.weights[k]));
                    }
                    let (long, short) = if skin.rest[c[0]] != skin.rest[c[1]] { (c[1], c[0]) } else { (c[2], c[0]) };
                    let arm = carried(a.arm, frame(from, sub(wide(skin.rest[long]), wide(skin.rest[short]))), frame(to, sub(here(long), here(short))));
                    sum = mul(add(base, arm), a.share);
                }
                for t in &self.ties[self.start[v as usize] as usize..self.start[v as usize + 1] as usize] {
                    let i = t.vertex as usize;
                    let id = skin.weld[i];
                    let now = normal(i);
                    let (from, to) = *frames.entry(id).or_insert_with(|| match skin.neighbours(id).first() {
                        Some(&near) => {
                            let n = skin.members(near)[0] as usize;
                            (frame(wide(self.rest_normals[i]), sub(wide(skin.rest[n]), wide(skin.rest[i]))), frame(now, sub(here(n), here(i))))
                        }
                        None => (None, None),
                    });
                    let arm = if from.is_some() && to.is_some() { carried(t.arm, from, to) } else { rotated(t.arm, wide(self.rest_normals[i]), now) };
                    sum = add(sum, mul(add(here(i), arm), t.weight));
                }
                sum
            })
            .collect()
    }

    pub fn shift(vertices: &[u32], was: &[P], now: &[P], offsets_mm: &mut [[f32; 3]], stroke: &mut Stroke) {
        for ((&v, a), b) in vertices.iter().zip(was).zip(now) {
            let delta = mul(sub(*b, *a), MM);
            if delta == [0.0; 3] {
                continue;
            }
            let o = &mut offsets_mm[v as usize];
            stroke.touch(v, *o);
            *o = [0, 1, 2].map(|k| (o[k] as f64 + delta[k]) as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sculpt::Dab;

    const STEP: f32 = 0.002;

    fn sheet(half: i32, y: f32, rest: &mut Vec<[f32; 3]>, triangles: &mut Vec<[u32; 3]>) -> u32 {
        let (base, side) = (rest.len() as u32, (2 * half + 1) as u32);
        for z in -half..=half {
            for x in -half..=half {
                rest.push([x as f32 * STEP, y, z as f32 * STEP]);
            }
        }
        for z in 0..side - 1 {
            for x in 0..side - 1 {
                let a = base + z * side + x;
                triangles.push([a, a + side, a + 1]);
                triangles.push([a + 1, a + side, a + side + 1]);
            }
        }
        base
    }

    fn skin(half: i32) -> Surface {
        let (mut rest, mut triangles) = (Vec::new(), Vec::new());
        sheet(half, 0.0, &mut rest, &mut triangles);
        Surface::new(rest, triangles).unwrap()
    }

    fn at(half: i32, x: i32, z: i32) -> usize {
        ((z + half) * (2 * half + 1) + (x + half)) as usize
    }

    fn all(n: usize) -> Vec<u32> {
        (0..n as u32).collect()
    }

    #[test]
    fn a_rigid_move_of_the_skin_carries_every_follower_vertex_exactly() {
        let s = skin(8);
        let rest = vec![[0.0, 0.0, 0.0], [0.0007, 0.0, 0.0005], [0.0031, 0.003, -0.0012], [0.001, 0.0012, 0.0]];
        let f = Follower::bind(&s, &rest, &[[0, 1, 2]], Follow::Surface).unwrap();
        assert!((f.farthest_m - 0.003).abs() < 1e-9);
        let zero = vec![[0.0f32; 3]; s.rest.len()];
        let home = f.places(&s, &zero, &all(4));
        for (h, p) in home.iter().zip(&rest) {
            assert!(sub(*h, wide(*p)).iter().all(|x| x.abs() < 1e-9), "{h:?} {p:?}");
        }
        let (angle, lift) = (0.3f64, [0.004, 0.011, -0.002]);
        let tilt = |p: P| [p[0], p[1] * angle.cos() - p[2] * angle.sin(), p[1] * angle.sin() + p[2] * angle.cos()];
        let twist = |p: P| [p[0] * 0.8 + p[2] * 0.6, p[1], p[2] * 0.8 - p[0] * 0.6];
        let turn = |p: P| add(tilt(twist(p)), lift);
        let offsets: Vec<[f32; 3]> = s.rest.iter().map(|p| mul(sub(turn(wide(*p)), wide(*p)), MM).map(|x| x as f32)).collect();
        let moved = f.places(&s, &offsets, &all(4));
        for (m, p) in moved.iter().zip(&rest) {
            let want = turn(wide(*p));
            assert!(sub(*m, want).iter().all(|x| x.abs() < 2e-6), "{m:?} {want:?}");
        }
    }

    #[test]
    fn a_vertex_on_a_skin_vertex_stays_on_it_under_a_brush() {
        let s = skin(10);
        let centre = at(10, 0, 0);
        let rest = vec![s.rest[centre], s.rest[at(10, 1, 0)], s.rest[at(10, 0, 1)], [0.0006, 0.0, 0.0006]];
        let f = Follower::bind(&s, &rest, &[[0, 1, 2]], Follow::Surface).unwrap();
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        let mut mine = vec![[0.0f32; 3]; rest.len()];
        let (mut stroke, mut follow) = (Stroke::default(), Stroke::default());
        let triangle = s.triangles.iter().position(|t| t.contains(&(centre as u32))).unwrap();
        for _ in 0..7 {
            let region = s.region(&offsets, triangle, s.rest[centre], 0.008);
            let reach = f.reach(&s, region.iter().map(|r| r.0));
            let was = f.places(&s, &offsets, &reach);
            s.dab(&mut offsets, &mut stroke, &region, None, &Dab::Grab { delta_m: [0.0003, 0.0011, -0.0002] });
            let now = f.places(&s, &offsets, &reach);
            Follower::shift(&reach, &was, &now, &mut mine, &mut follow);
        }
        for (k, v) in [centre, at(10, 1, 0), at(10, 0, 1)].into_iter().enumerate() {
            assert!(offsets[v][1] > 1.0);
            assert!((0..3).all(|a| (mine[k][a] - offsets[v][a]).abs() < 1e-4), "{:?} {:?}", mine[k], offsets[v]);
        }
        let lifted = s.positions(&offsets);
        let [a, b, c] = [centre, at(10, 1, 0), at(10, 0, 1)].map(|v| wide(lifted[v]));
        let whole = f.offsets(&s, &offsets);
        assert!(whole.iter().zip(&mine).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)), "{whole:?} {mine:?}");
        assert!(f.offsets(&s, &vec![[0.0; 3]; s.rest.len()]).iter().all(|o| o.map(f32::to_bits) == [0.0f32; 3].map(f32::to_bits)));
        let inside = add(wide(rest[3]), mul(wide(mine[3]), 1.0 / MM));
        let (on, _) = closest(inside, a, b, c);
        assert!(sub(inside, on).iter().all(|x| x.abs() < 2e-7), "{inside:?} {on:?}");
        let step = follow.finish(&mine);
        let end = mine.clone();
        step.undo(&mut mine);
        assert!(mine.iter().all(|o| o.map(f32::to_bits) == [0.0f32; 3].map(f32::to_bits)));
        step.redo(&mut mine);
        assert_eq!(mine, end);
    }

    #[test]
    fn a_brush_far_from_the_follower_does_not_reach_it() {
        let s = skin(14);
        let rest = vec![s.rest[at(14, -12, -12)], s.rest[at(14, -11, -12)], s.rest[at(14, -12, -11)]];
        let f = Follower::bind(&s, &rest, &[[0, 1, 2]], Follow::Surface).unwrap();
        let offsets = vec![[0.0f32; 3]; s.rest.len()];
        let centre = at(14, 8, 8);
        let triangle = s.triangles.iter().position(|t| t.contains(&(centre as u32))).unwrap();
        let region = s.region(&offsets, triangle, s.rest[centre], 0.006);
        assert!(!region.is_empty());
        assert!(f.reach(&s, region.iter().map(|r| r.0)).is_empty());
        let near = s.region(&offsets, s.triangles.iter().position(|t| t.contains(&(at(14, -12, -12) as u32))).unwrap(), rest[0], 0.006);
        assert_eq!(f.reach(&s, near.iter().map(|r| r.0)), vec![0, 1, 2]);
    }

    #[test]
    fn a_piece_keeps_its_shape_and_moves_with_its_root() {
        let s = skin(10);
        let card = vec![[0.0, 0.0002, 0.0], [0.001, 0.0002, 0.0], [0.0, 0.006, 0.001], [0.001, 0.006, 0.001], [0.012, 0.0001, 0.0], [0.013, 0.0001, 0.0], [0.012, 0.005, 0.0]];
        let f = Follower::bind(&s, &card, &[[0, 1, 2], [1, 3, 2], [4, 5, 6]], Follow::Pieces).unwrap();
        assert_eq!(f.pieces, 2);
        assert_eq!(f.roots(&s), vec![[0.0, 0.0, 0.0], [0.012, 0.0, 0.0]]);
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        let mut mine = vec![[0.0f32; 3]; card.len()];
        let (mut stroke, mut follow) = (Stroke::default(), Stroke::default());
        let centre = at(10, 0, 0);
        let triangle = s.triangles.iter().position(|t| t.contains(&(centre as u32))).unwrap();
        let region = s.region(&offsets, triangle, s.rest[centre], 0.006);
        let reach = f.reach(&s, region.iter().map(|r| r.0));
        let was = f.places(&s, &offsets, &reach);
        s.dab(&mut offsets, &mut stroke, &region, None, &Dab::Grab { delta_m: [0.0, 0.002, 0.0005] });
        let now = f.places(&s, &offsets, &reach);
        Follower::shift(&reach, &was, &now, &mut mine, &mut follow);
        let moved: Vec<P> = card.iter().zip(&mine).map(|(p, o)| add(wide(*p), mul(wide(*o), 1.0 / MM))).collect();
        let span = |p: &[P], a: usize, b: usize| dot(sub(p[a], p[b]), sub(p[a], p[b])).sqrt();
        let home: Vec<P> = card.iter().map(|p| wide(*p)).collect();
        for (a, b) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            assert!((span(&moved, a, b) - span(&home, a, b)).abs() < 1e-9);
        }
        assert!(mine[0][1] > 1.5 && mine[3][1] > 1.0);
        assert!(mine[4..].iter().all(|o| *o == [0.0; 3]));
    }

    #[test]
    fn a_vertex_between_two_sheets_follows_both() {
        let (mut rest, mut triangles) = (Vec::new(), Vec::new());
        sheet(3, 0.0, &mut rest, &mut triangles);
        let upper = sheet(3, 0.006, &mut rest, &mut triangles) as usize;
        let s = Surface::new(rest, triangles).unwrap();
        let f = Follower::bind(&s, &[[0.0002, 0.0031, 0.0003]], &[], Follow::Surface).unwrap();
        let mut offsets = vec![[0.0f32; 3]; s.rest.len()];
        for o in &mut offsets[upper..] {
            *o = [0.0, 4.0, 0.0];
        }
        let lift = f.places(&s, &offsets, &[0])[0][1] - 0.0031;
        assert!(lift > 0.0008 && lift < 0.0032, "{lift}");
    }
}
