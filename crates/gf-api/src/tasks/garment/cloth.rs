use gf_core::game_mesh::Point;
use serde_json::{Value, json};

use super::figure::Figure;
use crate::tasks::groom::{add, cross, dot, scale, sub, unit};

const FACE_LIFT_ROUNDS: usize = 4;
const FACE_LIFT_SHARE: f64 = 0.6;

pub struct Piece {
    pub name: String,
    pub positions: Vec<Point>,
    pub faces: Vec<Vec<u32>>,
    pub pinned: Vec<bool>,
    pub ease: Vec<f64>,
    pub uvs: Vec<[f64; 2]>,
    pub corner_uvs: Option<Vec<Vec<[f64; 2]>>>,
}

impl Piece {
    pub fn new(name: &str, positions: Vec<Point>, faces: Vec<Vec<u32>>, ease: f64) -> Piece {
        let n = positions.len();
        Piece { name: name.into(), positions, faces, pinned: vec![false; n], ease: vec![ease; n], uvs: Vec::new(), corner_uvs: None }
    }

    pub fn grid(name: &str, rows: usize, cols: usize, ease: f64, at: impl Fn(usize, usize) -> Point) -> Piece {
        let mut positions = Vec::with_capacity(rows * cols);
        for i in 0..rows {
            for j in 0..cols {
                positions.push(at(i, j));
            }
        }
        let mut faces = Vec::new();
        for i in 0..rows - 1 {
            for j in 0..cols - 1 {
                let v = (i * cols + j) as u32;
                faces.push(vec![v, v + 1, v + 1 + cols as u32, v + cols as u32]);
            }
        }
        let mut p = Piece::new(name, positions, faces, ease);
        p.uvs = grid_uv(&p.positions, rows, cols);
        p
    }

    pub fn polar(name: &str, n: usize, rings: usize, inner: f64, ease: f64, mut at: impl FnMut(f64, f64) -> Point) -> Piece {
        let side = n + 1;
        let mut disk: Vec<[f64; 2]> = Vec::with_capacity(side * side);
        for i in 0..side {
            for j in 0..side {
                let (x, y) = (-1.0 + 2.0 * j as f64 / n as f64, -1.0 + 2.0 * i as f64 / n as f64);
                disk.push([x * (1.0 - y * y / 2.0).sqrt(), y * (1.0 - x * x / 2.0).sqrt()]);
            }
        }
        let mut faces = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let v = (i * side + j) as u32;
                faces.push(vec![v, v + 1, v + 1 + side as u32, v + side as u32]);
            }
        }
        let mut boundary: Vec<u32> = Vec::with_capacity(4 * n);
        for j in 0..n {
            boundary.push(j as u32);
        }
        for i in 0..n {
            boundary.push((i * side + n) as u32);
        }
        for j in (1..=n).rev() {
            boundary.push((n * side + j) as u32);
        }
        for i in (1..=n).rev() {
            boundary.push((i * side) as u32);
        }
        let angles: Vec<f64> = boundary.iter().map(|&v| disk[v as usize][1].atan2(disk[v as usize][0])).collect();
        let mut positions: Vec<Point> = disk.iter().map(|d| at(inner * (d[0] * d[0] + d[1] * d[1]).sqrt(), d[1].atan2(d[0]))).collect();
        let mut previous = boundary.clone();
        let m = boundary.len();
        let mut pinned = vec![false; positions.len()];
        for k in 1..=rings {
            let rho = inner + (1.0 - inner) * k as f64 / rings as f64;
            let first = positions.len() as u32;
            for &b in &angles {
                positions.push(at(rho, b));
                pinned.push(k == rings);
            }
            let ring: Vec<u32> = (0..m as u32).map(|q| first + q).collect();
            for q in 0..m {
                let r = (q + 1) % m;
                faces.push(vec![previous[q], ring[q], ring[r], previous[r]]);
            }
            previous = ring;
        }
        let mut p = Piece::new(name, positions, faces, ease);
        p.pinned = pinned;
        let mut uv: Vec<[f64; 2]> = disk.iter().map(|d| [d[0] * inner, d[1] * inner]).collect();
        for k in 1..=rings {
            let rho = inner + (1.0 - inner) * k as f64 / rings as f64;
            uv.extend(angles.iter().map(|b| [rho * b.cos(), rho * b.sin()]));
        }
        p.uvs = uv;
        p
    }

    pub fn knot(name: &str, centre: Point, axes: [Point; 3], radii: [f64; 3], m: usize) -> Piece {
        let mut positions: Vec<Point> = Vec::new();
        let mut faces = Vec::new();
        let mut corner_uvs = Vec::new();
        let mut index = std::collections::HashMap::new();
        let mut vertex = |c: [i64; 3], positions: &mut Vec<Point>| -> u32 {
            *index.entry(c).or_insert_with(|| {
                let f = c.map(|x| x as f64 / m as f64 * 2.0 - 1.0);
                let s = [f[0] * (1.0 - f[1] * f[1] / 2.0 - f[2] * f[2] / 2.0 + f[1] * f[1] * f[2] * f[2] / 3.0).sqrt(),
                         f[1] * (1.0 - f[2] * f[2] / 2.0 - f[0] * f[0] / 2.0 + f[2] * f[2] * f[0] * f[0] / 3.0).sqrt(),
                         f[2] * (1.0 - f[0] * f[0] / 2.0 - f[1] * f[1] / 2.0 + f[0] * f[0] * f[1] * f[1] / 3.0).sqrt()];
                positions.push((0..3).fold(centre, |p, k| add(p, scale(axes[k], s[k] * radii[k]))));
                positions.len() as u32 - 1
            })
        };
        let mi = m as i64;
        for axis in 0..3 {
            for sign in [0i64, mi] {
                let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                for i in 0..mi {
                    for j in 0..mi {
                        let corner = |di: i64, dj: i64| {
                            let mut c = [0i64; 3];
                            c[axis] = sign;
                            c[a] = i + di;
                            c[b] = j + dj;
                            c
                        };
                        let mut q = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
                        if sign == 0 {
                            q.reverse();
                        }
                        let ids: Vec<u32> = q.iter().map(|&c| vertex(c, &mut positions)).collect();
                        let ra = radii[a] * std::f64::consts::FRAC_PI_2;
                        let rb = radii[b] * std::f64::consts::FRAC_PI_2;
                        let mirror = if sign == 0 { -1.0 } else { 1.0 };
                        corner_uvs.push(q.iter().map(|c| [mirror * c[a] as f64 / m as f64 * ra, c[b] as f64 / m as f64 * rb]).collect());
                        faces.push(ids);
                    }
                }
            }
        }
        let n = positions.len();
        Piece { name: name.into(), positions, faces, pinned: vec![true; n], ease: vec![0.0; n], uvs: Vec::new(), corner_uvs: Some(corner_uvs) }
    }

    pub fn neighbours(&self) -> Vec<Vec<u32>> {
        let mut nb: Vec<Vec<u32>> = vec![Vec::new(); self.positions.len()];
        for f in &self.faces {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                if !nb[a as usize].contains(&b) {
                    nb[a as usize].push(b);
                }
                if !nb[b as usize].contains(&a) {
                    nb[b as usize].push(a);
                }
            }
        }
        nb
    }

    pub fn boundary(&self) -> Vec<bool> {
        let mut count: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
        for f in &self.faces {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                *count.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        let mut out = vec![false; self.positions.len()];
        for ((a, b), c) in count {
            if c == 1 {
                out[a as usize] = true;
                out[b as usize] = true;
            }
        }
        out
    }

    pub fn triangles(&self) -> Vec<[u32; 3]> {
        self.faces.iter().flat_map(|f| (1..f.len() - 1).map(move |k| [f[0], f[k], f[k + 1]])).collect()
    }

    pub fn relax(&mut self, figure: &Figure, rounds: usize, weight: f64) {
        let nb = self.neighbours();
        let edge = self.boundary();
        for _ in 0..rounds {
            let before = self.positions.clone();
            for (v, n) in nb.iter().enumerate() {
                if self.pinned[v] || n.is_empty() {
                    continue;
                }
                let along: Vec<u32> = if edge[v] { n.iter().copied().filter(|&k| edge[k as usize]).collect() } else { n.clone() };
                if along.is_empty() {
                    continue;
                }
                let mean = scale(along.iter().fold([0.0; 3], |a, &k| add(a, before[k as usize])), 1.0 / along.len() as f64);
                self.positions[v] = add(before[v], scale(sub(mean, before[v]), weight));
            }
            self.keep_out(figure);
            self.lift_faces(figure);
        }
    }

    pub fn lift_faces(&mut self, figure: &Figure) -> usize {
        let mut lifted = 0;
        for _ in 0..FACE_LIFT_ROUNDS {
            let mut lift: Vec<Option<Point>> = vec![None; self.positions.len()];
            for f in &self.faces {
                let want = f.iter().map(|&v| self.ease[v as usize]).fold(f64::INFINITY, f64::min);
                if want <= 0.0 {
                    continue;
                }
                let n = f.len();
                let centre = scale(f.iter().fold([0.0; 3], |a, &v| add(a, self.positions[v as usize])), 1.0 / n as f64);
                let samples = std::iter::once(centre).chain((0..n).map(|k| scale(add(self.positions[f[k] as usize], self.positions[f[(k + 1) % n] as usize]), 0.5)));
                for q in samples {
                    let Some(near) = figure.closest(q, want + 0.05) else { continue };
                    let short = want * FACE_LIFT_SHARE - near.signed;
                    if short > 0.0 {
                        for &v in f {
                            let push = scale(near.normal, short);
                            let slot = &mut lift[v as usize];
                            if slot.is_none_or(|s| dot(s, s) < dot(push, push)) {
                                *slot = Some(push);
                            }
                        }
                    }
                }
            }
            let moved: Vec<usize> = (0..lift.len()).filter(|&v| lift[v].is_some() && self.ease[v] > 0.0).collect();
            if moved.is_empty() {
                break;
            }
            lifted += moved.len();
            for v in moved {
                self.positions[v] = add(self.positions[v], lift[v].unwrap());
            }
        }
        lifted
    }

    pub fn keep_out(&mut self, figure: &Figure) {
        for (p, &e) in self.positions.iter_mut().zip(&self.ease) {
            if e > 0.0 {
                *p = figure.keep_out(*p, e);
            }
        }
    }

    pub fn face_out(&mut self, figure: &Figure) -> bool {
        let normals = crate::tasks::wearable::vertex_normals(&self.positions, &self.triangles());
        let (mut toward, mut measured) = (0usize, 0usize);
        for (p, n) in self.positions.iter().zip(&normals) {
            if let Some(near) = figure.closest(*p, 0.3) {
                measured += 1;
                if dot(*n, near.normal) < 0.0 {
                    toward += 1;
                }
            }
        }
        let flip = 2 * toward > measured;
        if flip {
            for f in &mut self.faces {
                f.reverse();
            }
            if let Some(c) = self.corner_uvs.as_mut() {
                for f in c {
                    f.reverse();
                }
            }
        }
        flip
    }

    pub fn flatten(&mut self, rounds: usize) {
        if self.corner_uvs.is_some() || self.uvs.len() != self.positions.len() {
            return;
        }
        let mut springs: Vec<(usize, usize, f64)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for f in &self.faces {
            for a in 0..f.len() {
                for b in a + 1..f.len() {
                    let (i, j) = (f[a].min(f[b]) as usize, f[a].max(f[b]) as usize);
                    if seen.insert((i, j)) {
                        let d = sub(self.positions[i], self.positions[j]);
                        springs.push((i, j, dot(d, d).sqrt()));
                    }
                }
            }
        }
        let (area3, area2): (f64, f64) = self.texel_ratios().iter().fold((0.0, 0.0), |(a3, a2), &(r, a)| (a3 + a, a2 + r * r * a));
        if area2 > 0.0 {
            let k = (area3 / area2).sqrt();
            for u in &mut self.uvs {
                *u = [u[0] * k, u[1] * k];
            }
        }
        let n = self.uvs.len();
        let mut by_vertex: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
        for &(i, j, rest) in &springs {
            by_vertex[i].push((j, rest));
            by_vertex[j].push((i, rest));
        }
        let mut faces_of: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (fi, f) in self.faces.iter().enumerate() {
            for &v in f {
                faces_of[v as usize].push(fi);
            }
        }
        let signed = |uv: &[[f64; 2]], f: &[u32]| -> f64 {
            (0..f.len()).map(|k| {
                let (a, b) = (uv[f[k] as usize], uv[f[(k + 1) % f.len()] as usize]);
                a[0] * b[1] - b[0] * a[1]
            }).sum::<f64>()
        };
        let positive = self.faces.iter().filter(|f| signed(&self.uvs, f) > 0.0).count();
        let sign = if 2 * positive >= self.faces.len() { 1.0 } else { -1.0 };
        let faces = &self.faces;
        let uv = &mut self.uvs;
        for _ in 0..rounds {
            for v in 0..n {
                if by_vertex[v].is_empty() {
                    continue;
                }
                let mut target = [0.0, 0.0];
                for &(j, rest) in &by_vertex[v] {
                    let d = [uv[v][0] - uv[j][0], uv[v][1] - uv[j][1]];
                    let len = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-12);
                    target[0] += uv[j][0] + d[0] * rest / len;
                    target[1] += uv[j][1] + d[1] * rest / len;
                }
                let m = by_vertex[v].len() as f64;
                let old = uv[v];
                let wrong = |uv: &[[f64; 2]]| faces_of[v].iter().filter(|&&fi| signed(uv, &faces[fi]) * sign <= 0.0).count();
                let before = wrong(uv);
                uv[v] = [old[0] + 0.6 * (target[0] / m - old[0]), old[1] + 0.6 * (target[1] / m - old[1])];
                if wrong(uv) > before {
                    uv[v] = old;
                }
            }
        }
        let rows = self.texel_ratios();
        let total: f64 = rows.iter().map(|r| r.1).sum();
        let mean = rows.iter().map(|r| r.0 * r.1).sum::<f64>() / total.max(1e-12);
        if mean > 0.0 {
            for u in &mut self.uvs {
                *u = [u[0] / mean, u[1] / mean];
            }
        }
    }

    pub fn uv_flips(&self) -> usize {
        let signs: Vec<f64> = self
            .faces
            .iter()
            .enumerate()
            .map(|(fi, f)| {
                let uv = |k: usize| match &self.corner_uvs {
                    Some(c) => c[fi][k],
                    None => self.uvs[f[k] as usize],
                };
                (0..f.len()).map(|k| {
                    let (a, b) = (uv(k), uv((k + 1) % f.len()));
                    a[0] * b[1] - b[0] * a[1]
                }).sum::<f64>()
            })
            .collect();
        let positive = signs.iter().filter(|s| **s > 0.0).count();
        positive.min(signs.len() - positive)
    }

    pub fn texel_ratios(&self) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        for (fi, f) in self.faces.iter().enumerate() {
            for k in 1..f.len() - 1 {
                let (a, b, c) = (f[0] as usize, f[k] as usize, f[k + 1] as usize);
                let area3 = 0.5 * norm(cross(sub(self.positions[b], self.positions[a]), sub(self.positions[c], self.positions[a])));
                let (ua, ub, uc) = match &self.corner_uvs {
                    Some(cu) => (cu[fi][0], cu[fi][k], cu[fi][k + 1]),
                    None => (self.uvs[a], self.uvs[b], self.uvs[c]),
                };
                let area2 = 0.5 * ((ub[0] - ua[0]) * (uc[1] - ua[1]) - (uc[0] - ua[0]) * (ub[1] - ua[1])).abs();
                if area3 > 1e-12 {
                    out.push(((area2 / area3).sqrt(), area3));
                }
            }
        }
        out
    }
}

pub fn norm(a: Point) -> f64 {
    dot(a, a).sqrt()
}

fn grid_uv(positions: &[Point], rows: usize, cols: usize) -> Vec<[f64; 2]> {
    let mut uv = vec![[0.0; 2]; positions.len()];
    let mid = rows / 2;
    let mut u_mid = vec![0.0; cols];
    for j in 1..cols {
        u_mid[j] = u_mid[j - 1] + norm(sub(positions[mid * cols + j], positions[mid * cols + j - 1]));
    }
    for j in 0..cols {
        let mut v = 0.0;
        for i in 0..rows {
            if i > 0 {
                v += norm(sub(positions[i * cols + j], positions[(i - 1) * cols + j]));
            }
            uv[i * cols + j] = [u_mid[j], -v];
        }
    }
    uv
}


pub struct Cloth {
    pub pieces: Vec<Piece>,
}

impl Cloth {
    pub fn vertices(&self) -> usize {
        self.pieces.iter().map(|p| p.positions.len()).sum()
    }

    pub fn inside(&self, figure: &Figure, tolerance: f64) -> (usize, f64, usize) {
        let (mut inside, mut deepest, mut close) = (0usize, 0.0f64, 0usize);
        for p in &self.pieces {
            for (&q, &e) in p.positions.iter().zip(&p.ease) {
                let Some(s) = figure.signed(q, 0.3) else { continue };
                if s < -tolerance {
                    inside += 1;
                    deepest = deepest.max(-s);
                }
                if e > 0.0 && s < e - 0.001 {
                    close += 1;
                }
            }
        }
        (inside, deepest, close)
    }

    pub fn push_out(&mut self, figure: &Figure, clearance: f64) -> usize {
        let mut moved = 0;
        for p in &mut self.pieces {
            for q in p.positions.iter_mut() {
                if figure.signed(*q, 0.3).is_some_and(|s| s < clearance) {
                    *q = figure.keep_out(*q, clearance);
                    moved += 1;
                }
            }
        }
        moved
    }

    pub fn inside_body(&self, figure: &Figure, depth: f64) -> (usize, f64) {
        let (mut count, mut deepest) = (0usize, 0.0f64);
        for q in self.pieces.iter().flat_map(|p| &p.positions) {
            if let Some(s) = figure.signed(*q, 0.3)
                && s < -depth
                && figure.inside_by_parity(*q)
            {
                count += 1;
                deepest = deepest.max(-s);
            }
        }
        (count, deepest)
    }

    pub fn faces_through(&self, figure: &Figure) -> usize {
        let mut count = 0;
        for p in &self.pieces {
            for f in &p.faces {
                let n = f.len();
                let centre = scale(f.iter().fold([0.0; 3], |a, &v| add(a, p.positions[v as usize])), 1.0 / n as f64);
                let mut samples = vec![centre];
                samples.extend((0..n).map(|k| scale(add(p.positions[f[k] as usize], p.positions[f[(k + 1) % n] as usize]), 0.5)));
                if samples.iter().any(|&q| figure.signed(q, 0.3).is_some_and(|s| s < 0.0)) {
                    count += 1;
                }
            }
        }
        count
    }

    pub fn faces(&self) -> (usize, usize) {
        let quads = self.pieces.iter().flat_map(|p| &p.faces).filter(|f| f.len() == 4).count();
        let all = self.pieces.iter().map(|p| p.faces.len()).sum();
        (quads, all)
    }

    pub fn density(&self, tile_m: f64) -> Value {
        let mut rows: Vec<(f64, f64)> = self.pieces.iter().flat_map(|p| p.texel_ratios()).collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let total: f64 = rows.iter().map(|r| r.1).sum();
        let at = |q: f64| -> f64 {
            let mut acc = 0.0;
            for r in &rows {
                acc += r.1;
                if acc >= q * total {
                    return r.0;
                }
            }
            rows.last().map_or(0.0, |r| r.0)
        };
        let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
        let flipped: usize = self.pieces.iter().map(Piece::uv_flips).sum();
        json!({"flipped_faces": flipped, "uv_per_m": r3(1.0 / tile_m), "tile_m": tile_m, "ratio_p5": r3(at(0.05)), "ratio_p50": r3(at(0.5)), "ratio_p95": r3(at(0.95)),
               "meaning": "UV units per metre of cloth is uv_per_m (one texture tile every tile_m metres); ratio is each triangle's sqrt(UV area / 3D area) in metres per metre, weighted by area: 1 is the intended density, the percentiles show how far the cloth's stretch strays from it"})
    }

    pub fn obj_text(&self, name: &str, tile_m: f64) -> String {
        let mut s = format!("o {}\n", name.replace(char::is_whitespace, "_"));
        for p in &self.pieces {
            for q in &p.positions {
                s.push_str(&format!("v {:.6} {:.6} {:.6}\n", q[0], q[1], q[2]));
            }
        }
        for p in &self.pieces {
            match &p.corner_uvs {
                Some(c) => {
                    for uv in c.iter().flatten() {
                        s.push_str(&format!("vt {:.6} {:.6}\n", uv[0] / tile_m, uv[1] / tile_m));
                    }
                }
                None => {
                    for uv in &p.uvs {
                        s.push_str(&format!("vt {:.6} {:.6}\n", uv[0] / tile_m, uv[1] / tile_m));
                    }
                }
            }
        }
        let (mut vbase, mut tbase) = (1usize, 1usize);
        for p in &self.pieces {
            s.push_str(&format!("g {}\n", p.name));
            let mut corner = 0usize;
            for f in &p.faces {
                s.push('f');
                for &v in f {
                    let t = if p.corner_uvs.is_some() {
                        corner += 1;
                        tbase + corner - 1
                    } else {
                        tbase + v as usize
                    };
                    s.push_str(&format!(" {}/{}", vbase + v as usize, t));
                }
                s.push('\n');
            }
            vbase += p.positions.len();
            tbase += p.corner_uvs.as_ref().map_or(p.uvs.len(), |c| c.iter().map(Vec::len).sum());
        }
        s
    }
}

pub fn resample(points: &[Point], count: usize) -> Vec<Point> {
    let mut cum = vec![0.0];
    for w in points.windows(2) {
        cum.push(cum.last().unwrap() + norm(sub(w[1], w[0])));
    }
    let total = *cum.last().unwrap();
    (0..count)
        .map(|i| {
            let want = total * i as f64 / (count - 1).max(1) as f64;
            let j = cum.partition_point(|&c| c < want).clamp(1, points.len() - 1);
            let span = cum[j] - cum[j - 1];
            let f = if span > 0.0 { (want - cum[j - 1]) / span } else { 0.0 };
            add(points[j - 1], scale(sub(points[j], points[j - 1]), f.clamp(0.0, 1.0)))
        })
        .collect()
}

pub fn length(points: &[Point]) -> f64 {
    points.windows(2).map(|w| norm(sub(w[1], w[0]))).sum()
}

pub fn taut(figure: &Figure, points: Vec<Point>, pinned: &[bool], ease: f64, rounds: usize) -> Vec<Point> {
    let mut p = points;
    for _ in 0..rounds {
        let before = p.clone();
        for k in 1..p.len() - 1 {
            if pinned[k] {
                continue;
            }
            p[k] = scale(add(before[k - 1], before[k + 1]), 0.5);
        }
        for k in 0..p.len() {
            if !pinned[k] {
                p[k] = figure.keep_out(p[k], ease);
            }
        }
    }
    p
}

pub fn ribbon(name: &str, centre: &[Point], normal_of: &dyn Fn(Point) -> Point, width: &dyn Fn(f64) -> f64, across: usize, ease: f64) -> Piece {
    let n = centre.len();
    let mut sides = Vec::with_capacity(n);
    for k in 0..n {
        let t = unit(sub(centre[(k + 1).min(n - 1)], centre[k.saturating_sub(1)]));
        sides.push(unit(cross(t, normal_of(centre[k]))));
    }
    let total = length(centre);
    let mut along = vec![0.0];
    for w in centre.windows(2) {
        along.push(along.last().unwrap() + norm(sub(w[1], w[0])));
    }
    Piece::grid(name, n, across, ease, |i, j| {
        let f = j as f64 / (across - 1) as f64 - 0.5;
        add(centre[i], scale(sides[i], f * width(if total > 0.0 { along[i] / total } else { 0.0 })))
    })
}

