use crate::map_range;

pub const SH_COUNT: usize = 9;

#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub voxel_m: f64,
    pub directions: usize,
    pub alpha_max: f64,
    pub opaque_tau: f64,
    pub samples_per_mm2: f64,
    pub start_voxels: f64,
    pub margin_m: f64,
}

impl Default for Params {
    fn default() -> Self {
        Params { voxel_m: 0.004, directions: 64, alpha_max: 0.95, opaque_tau: 8.0, samples_per_mm2: 2.0, start_voxels: 1.5, margin_m: 0.06 }
    }
}

pub struct Cards<'a> {
    pub positions: &'a [[f32; 3]],
    pub uvs: &'a [[f32; 2]],
    pub indices: &'a [u32],
    pub alpha: Alpha<'a>,
}

#[derive(Clone, Copy)]
pub struct Alpha<'a> {
    pub width: usize,
    pub height: usize,
    pub rgba: &'a [u8],
    pub channel: usize,
}

pub struct Solid<'a> {
    pub positions: &'a [[f32; 3]],
    pub indices: &'a [u32],
}

pub struct Grid {
    pub lo: [f64; 3],
    pub dims: [usize; 3],
    pub voxel_m: f64,
    pub sigma: Vec<f32>,
    pub hair: Vec<bool>,
    pub samples: usize,
}

impl Alpha<'_> {
    fn at(&self, uv: [f64; 2]) -> f64 {
        let x = ((uv[0].rem_euclid(1.0) * self.width as f64) as usize).min(self.width - 1);
        let y = ((uv[1].rem_euclid(1.0) * self.height as f64) as usize).min(self.height - 1);
        self.rgba[(y * self.width + x) * 4 + self.channel.min(3)] as f64 / 255.0
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn f64x3(p: [f32; 3]) -> [f64; 3] {
    p.map(f64::from)
}

fn sub_centroids(k: usize) -> Vec<[f64; 2]> {
    let kf = k as f64;
    let mut out = Vec::with_capacity(k * k);
    for i in 0..k {
        for j in 0..k - i {
            out.push([(i as f64 + 1.0 / 3.0) / kf, (j as f64 + 1.0 / 3.0) / kf]);
            if i + j + 1 < k {
                out.push([(i as f64 + 2.0 / 3.0) / kf, (j as f64 + 2.0 / 3.0) / kf]);
            }
        }
    }
    out
}

impl Grid {
    pub fn new(cards: &[Cards], solids: &[Solid], p: &Params) -> Result<Grid, String> {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for c in cards {
            for &v in c.positions {
                for a in 0..3 {
                    lo[a] = lo[a].min(v[a] as f64);
                    hi[a] = hi[a].max(v[a] as f64);
                }
            }
        }
        if !lo.iter().chain(&hi).all(|x| x.is_finite()) {
            return Err("the hair cards have no finite vertex".into());
        }
        let lo = lo.map(|x| x - p.margin_m);
        let hi = hi.map(|x| x + p.margin_m);
        let dims = [0, 1, 2].map(|a| ((hi[a] - lo[a]) / p.voxel_m).ceil().max(1.0) as usize);
        if dims.iter().product::<usize>() > 64_000_000 {
            return Err(format!("the hair needs a {}x{}x{} grid at {} m voxels; that is too large", dims[0], dims[1], dims[2], p.voxel_m));
        }
        let mut g = Grid { lo, dims, voxel_m: p.voxel_m, sigma: vec![0.0; dims.iter().product()], hair: vec![false; dims.iter().product()], samples: 0 };
        let vol = p.voxel_m.powi(3);
        for c in cards {
            if c.alpha.width == 0 || c.alpha.height == 0 || c.alpha.rgba.len() < c.alpha.width * c.alpha.height * 4 {
                return Err("a hair card texture is empty or shorter than its size".into());
            }
            for t in c.indices.chunks_exact(3) {
                let v = [0, 1, 2].map(|k| f64x3(c.positions[t[k] as usize]));
                let uv = [0, 1, 2].map(|k| c.uvs[t[k] as usize].map(f64::from));
                g.splat(v, |b| {
                    let u = [0, 1].map(|a| uv[0][a] * b[0] + uv[1][a] * b[1] + uv[2][a] * b[2]);
                    -(1.0 - c.alpha.at(u).min(p.alpha_max)).ln()
                }, p, vol, true);
            }
        }
        for s in solids {
            for t in s.indices.chunks_exact(3) {
                let v = [0, 1, 2].map(|k| f64x3(s.positions[t[k] as usize]));
                g.splat(v, |_| p.opaque_tau, p, vol, false);
            }
        }
        Ok(g)
    }

    fn splat(&mut self, v: [[f64; 3]; 3], tau: impl Fn([f64; 3]) -> f64, p: &Params, vol: f64, hair: bool) {
        let area = 0.5 * norm(cross(sub(v[1], v[0]), sub(v[2], v[0])));
        if !(area > 0.0) {
            return;
        }
        let k = ((area * 1e6 * p.samples_per_mm2).sqrt().ceil() as usize).max(1);
        let each = area / (k * k) as f64;
        for [s, t] in sub_centroids(k) {
            let b = [1.0 - s - t, s, t];
            let q = [0, 1, 2].map(|a| v[0][a] * b[0] + v[1][a] * b[1] + v[2][a] * b[2]);
            if let Some(i) = self.cell(q) {
                self.sigma[i] += (each * tau(b) / vol) as f32;
                self.hair[i] |= hair;
                self.samples += 1;
            }
        }
    }

    fn cell(&self, q: [f64; 3]) -> Option<usize> {
        let mut idx = [0usize; 3];
        for a in 0..3 {
            let f = ((q[a] - self.lo[a]) / self.voxel_m).floor();
            if f < 0.0 || f >= self.dims[a] as f64 {
                return None;
            }
            idx[a] = f as usize;
        }
        Some((idx[2] * self.dims[1] + idx[1]) * self.dims[0] + idx[0])
    }

    fn optical_depth(&self, from: [f64; 3], dir: [f64; 3], start_voxels: f64) -> f64 {
        let vs = self.voxel_m;
        let start = [0, 1, 2].map(|a| (from[a] - self.lo[a]) / vs + dir[a] * start_voxels);
        let mut cell = [0i64; 3];
        let mut step = [0i64; 3];
        let mut next = [f64::INFINITY; 3];
        let mut delta = [f64::INFINITY; 3];
        for a in 0..3 {
            cell[a] = start[a].floor() as i64;
            if dir[a] > 0.0 {
                step[a] = 1;
                delta[a] = 1.0 / dir[a];
                next[a] = (cell[a] as f64 + 1.0 - start[a]) / dir[a];
            } else if dir[a] < 0.0 {
                step[a] = -1;
                delta[a] = -1.0 / dir[a];
                next[a] = (start[a] - cell[a] as f64) / -dir[a];
            }
        }
        let mut tau = 0.0;
        let mut t = 0.0;
        loop {
            if (0..3).any(|a| cell[a] < 0 || cell[a] >= self.dims[a] as i64) {
                return tau;
            }
            let a = if next[0] < next[1] { if next[0] < next[2] { 0 } else { 2 } } else if next[1] < next[2] { 1 } else { 2 };
            let i = (cell[2] as usize * self.dims[1] + cell[1] as usize) * self.dims[0] + cell[0] as usize;
            tau += self.sigma[i] as f64 * (next[a] - t) * vs;
            t = next[a];
            next[a] += delta[a];
            cell[a] += step[a];
        }
    }
}

pub fn directions(count: usize) -> Vec<[f64; 3]> {
    let golden = std::f64::consts::PI * (1.0 + 5f64.sqrt());
    (0..count)
        .map(|i| {
            let k = i as f64 + 0.5;
            let phi = (1.0 - 2.0 * k / count as f64).acos();
            let theta = golden * k;
            [theta.cos() * phi.sin(), theta.sin() * phi.sin(), phi.cos()]
        })
        .collect()
}

pub fn sh_basis(d: [f64; 3]) -> [f64; SH_COUNT] {
    let [x, y, z] = d;
    [0.282095, 0.488603 * y, 0.488603 * z, 0.488603 * x, 1.092548 * x * y, 1.092548 * y * z, 0.315392 * (3.0 * z * z - 1.0), 1.092548 * x * z, 0.546274 * (x * x - y * y)]
}

const WINDOW: [f64; SH_COUNT] = [1.0, 0.88, 0.88, 0.88, 0.55, 0.55, 0.55, 0.55, 0.55];

pub fn transmittance(grid: &Grid, points: &[[f32; 3]], p: &Params) -> Vec<[f32; SH_COUNT]> {
    let dirs = directions(p.directions);
    let basis: Vec<[f64; SH_COUNT]> = dirs.iter().map(|&d| sh_basis(d)).collect();
    let w = 4.0 * std::f64::consts::PI / dirs.len() as f64;
    map_range(points.len(), |i| {
        let from = f64x3(points[i]);
        let mut c = [0.0f64; SH_COUNT];
        for (d, y) in dirs.iter().zip(&basis) {
            let t = (-grid.optical_depth(from, *d, p.start_voxels)).exp();
            for k in 0..SH_COUNT {
                c[k] += t * y[k];
            }
        }
        let mut out = [0.0f32; SH_COUNT];
        for k in 0..SH_COUNT {
            out[k] = (c[k] * w * WINDOW[k]) as f32;
        }
        out
    })
}

pub struct FieldStats {
    pub baked_cells: usize,
    pub fallback_points: usize,
}

pub struct Field {
    dirs: Vec<[f64; 3]>,
    basis: Vec<[f64; SH_COUNT]>,
    slot: Vec<u32>,
    baked: Vec<[f32; SH_COUNT]>,
}

fn project(grid: &Grid, from: [f64; 3], dirs: &[[f64; 3]], basis: &[[f64; SH_COUNT]], p: &Params) -> [f32; SH_COUNT] {
    let w = 4.0 * std::f64::consts::PI / dirs.len() as f64;
    let mut c = [0.0f64; SH_COUNT];
    for (d, y) in dirs.iter().zip(basis) {
        let t = (-grid.optical_depth(from, *d, p.start_voxels)).exp();
        for k in 0..SH_COUNT {
            c[k] += t * y[k];
        }
    }
    let mut out = [0.0f32; SH_COUNT];
    for k in 0..SH_COUNT {
        out[k] = (c[k] * w * WINDOW[k]) as f32;
    }
    out
}

impl Field {
    pub fn bake(grid: &Grid, p: &Params) -> Field {
        let dirs = directions(p.directions);
        let basis: Vec<[f64; SH_COUNT]> = dirs.iter().map(|&d| sh_basis(d)).collect();
        let [nx, ny, nz] = grid.dims;
        let at = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;
        let mut near = vec![false; grid.hair.len()];
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    if !grid.hair[at(x, y, z)] {
                        continue;
                    }
                    for dz in z.saturating_sub(1)..=(z + 1).min(nz - 1) {
                        for dy in y.saturating_sub(1)..=(y + 1).min(ny - 1) {
                            for dx in x.saturating_sub(1)..=(x + 1).min(nx - 1) {
                                near[at(dx, dy, dz)] = true;
                            }
                        }
                    }
                }
            }
        }
        let cells: Vec<usize> = (0..near.len()).filter(|&i| near[i]).collect();
        let centre = |i: usize| {
            let (x, y, z) = (i % nx, (i / nx) % ny, i / (nx * ny));
            [grid.lo[0] + (x as f64 + 0.5) * grid.voxel_m, grid.lo[1] + (y as f64 + 0.5) * grid.voxel_m, grid.lo[2] + (z as f64 + 0.5) * grid.voxel_m]
        };
        let baked = map_range(cells.len(), |k| project(grid, centre(cells[k]), &dirs, &basis, p));
        let mut slot = vec![u32::MAX; near.len()];
        for (k, &i) in cells.iter().enumerate() {
            slot[i] = k as u32;
        }
        Field { dirs, basis, slot, baked }
    }

    pub fn baked_cells(&self) -> usize {
        self.baked.len()
    }

    pub fn sample(&self, grid: &Grid, points: &[[f32; 3]], p: &Params) -> (Vec<[f32; SH_COUNT]>, usize) {
        let [nx, ny, _] = grid.dims;
        let out = map_range(points.len(), |i| {
            let q = f64x3(points[i]);
            let f = [0, 1, 2].map(|a| (q[a] - grid.lo[a]) / grid.voxel_m - 0.5);
            let base = f.map(|x| x.floor());
            let mut acc = [0.0f64; SH_COUNT];
            let mut wsum = 0.0;
            for corner in 0..8 {
                let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
                let idx = [0, 1, 2].map(|a| base[a] + o[a] as f64);
                if (0..3).any(|a| idx[a] < 0.0 || idx[a] >= grid.dims[a] as f64) {
                    continue;
                }
                let s = self.slot[(idx[2] as usize * ny + idx[1] as usize) * nx + idx[0] as usize];
                if s == u32::MAX {
                    continue;
                }
                let w: f64 = (0..3).map(|a| if o[a] == 1 { f[a] - base[a] } else { 1.0 - (f[a] - base[a]) }).product();
                for k in 0..SH_COUNT {
                    acc[k] += w * self.baked[s as usize][k] as f64;
                }
                wsum += w;
            }
            if wsum < 1e-6 {
                return (project(grid, q, &self.dirs, &self.basis, p), true);
            }
            let mut c = [0.0f32; SH_COUNT];
            for k in 0..SH_COUNT {
                c[k] = (acc[k] / wsum) as f32;
            }
            (c, false)
        });
        let fallback = out.iter().filter(|x| x.1).count();
        (out.into_iter().map(|x| x.0).collect(), fallback)
    }
}

pub fn transmittance_smooth(grid: &Grid, points: &[[f32; 3]], p: &Params) -> (Vec<[f32; SH_COUNT]>, FieldStats) {
    let field = Field::bake(grid, p);
    let (sh, fallback) = field.sample(grid, points, p);
    (sh, FieldStats { baked_cells: field.baked_cells(), fallback_points: fallback })
}

pub fn evaluate(c: &[f32; SH_COUNT], d: [f64; 3]) -> f64 {
    sh_basis(d).iter().zip(c).map(|(y, c)| y * *c as f64).sum()
}

pub fn strand_directions(positions: &[[f32; 3]], normals: &[[f32; 3]], uvs: &[[f32; 2]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f64; 3]; positions.len()];
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| t[k] as usize);
        let (p0, p1, p2) = (f64x3(positions[a]), f64x3(positions[b]), f64x3(positions[c]));
        let (e1, e2) = (sub(p1, p0), sub(p2, p0));
        let (du1, dv1) = ((uvs[b][0] - uvs[a][0]) as f64, (uvs[b][1] - uvs[a][1]) as f64);
        let (du2, dv2) = ((uvs[c][0] - uvs[a][0]) as f64, (uvs[c][1] - uvs[a][1]) as f64);
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() < 1e-12 {
            continue;
        }
        let dpdv = [0, 1, 2].map(|k| (e2[k] * du1 - e1[k] * du2) / det);
        let weight = norm(cross(e1, e2));
        let l = norm(dpdv);
        if l > 0.0 {
            for &v in &[a, b, c] {
                for k in 0..3 {
                    acc[v][k] += dpdv[k] / l * weight;
                }
            }
        }
    }
    acc.iter()
        .zip(normals)
        .map(|(b, n)| {
            let n = f64x3(*n);
            let along = sub(*b, n.map(|x| x * dot(*b, n)));
            let l = norm(along);
            if l > 1e-12 { along.map(|x| (x / l) as f32) } else { [0.0, 0.0, 0.0] }
        })
        .collect()
}

pub struct RootDistances {
    pub metres: Vec<f32>,
    pub cards: usize,
    pub root_by_scalp: usize,
    pub root_by_v: usize,
    pub flat: usize,
}

pub fn root_distances(positions: &[[f32; 3]], uvs: &[[f32; 2]], indices: &[u32], scalp: &[[f32; 3]]) -> RootDistances {
    let n = positions.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for t in indices.chunks_exact(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            let (ra, rb) = (find(&mut parent, a as usize), find(&mut parent, b as usize));
            if ra != rb {
                parent[ra] = rb;
            }
        }
    }
    let mut members: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for v in 0..n {
        let r = find(&mut parent, v);
        members.entry(r).or_default().push(v);
    }
    let scalp_step = (scalp.len() / 20000).max(1);
    let scalp: Vec<[f64; 3]> = scalp.iter().step_by(scalp_step).map(|p| f64x3(*p)).collect();
    let nearest = |p: [f64; 3]| scalp.iter().map(|q| norm(sub(p, *q))).fold(f64::INFINITY, f64::min);
    let mut out = RootDistances { metres: vec![0.0; n], cards: members.len(), root_by_scalp: 0, root_by_v: 0, flat: 0 };
    for vs in members.values() {
        let (lo, hi) = vs.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| (lo.min(uvs[v][1]), hi.max(uvs[v][1])));
        if !(hi - lo > 1e-6) {
            out.flat += 1;
            continue;
        }
        let end = |near: f32| {
            let pick: Vec<usize> = vs.iter().copied().filter(|&v| (uvs[v][1] - near).abs() <= 0.15 * (hi - lo)).collect();
            let mut c = [0.0f64; 3];
            for &v in &pick {
                for k in 0..3 {
                    c[k] += positions[v][k] as f64 / pick.len() as f64;
                }
            }
            c
        };
        let (low_end, high_end) = (end(lo), end(hi));
        let root = if scalp.is_empty() {
            out.root_by_v += 1;
            low_end
        } else {
            out.root_by_scalp += 1;
            if nearest(high_end) < nearest(low_end) { high_end } else { low_end }
        };
        for &v in vs {
            out.metres[v] = norm(sub(f64x3(positions[v]), root)) as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_distance_starts_at_the_card_end_nearest_the_scalp() {
        let strip = |x: f32, flip: bool| -> (Vec<[f32; 3]>, Vec<[f32; 2]>) {
            let mut p = Vec::new();
            let mut uv = Vec::new();
            for k in 0..5 {
                let y = -0.02 * k as f32;
                let v = if flip { 1.0 - 0.25 * k as f32 } else { 0.25 * k as f32 };
                p.extend([[x, y, 0.0], [x + 0.01, y, 0.0]]);
                uv.extend([[0.0, v], [0.1, v]]);
            }
            (p, uv)
        };
        let (mut p, mut uv) = strip(0.0, false);
        let (p2, uv2) = strip(0.05, true);
        p.extend(p2);
        uv.extend(uv2);
        let mut idx = Vec::new();
        for base in [0u32, 10] {
            for k in 0..4u32 {
                let a = base + 2 * k;
                idx.extend([a, a + 1, a + 2, a + 1, a + 3, a + 2]);
            }
        }
        let scalp = [[0.0, 0.01, 0.0], [0.06, 0.01, 0.0]];
        let r = root_distances(&p, &uv, &idx, &scalp);
        assert_eq!((r.cards, r.root_by_scalp, r.flat), (2, 2, 0));
        for card in [0usize, 10] {
            assert!(r.metres[card] < 0.006 && r.metres[card + 1] < 0.006, "the top row is the root: {:?}", &r.metres[card..card + 2]);
            assert!((r.metres[card + 8] - 0.08).abs() < 0.006, "the tip is 8 cm from the root: {}", r.metres[card + 8]);
            for k in 0..4 {
                assert!(r.metres[card + 2 * (k + 1)] > r.metres[card + 2 * k], "the distance grows toward the tip");
            }
        }
        let none = root_distances(&p, &uv, &idx, &[]);
        assert_eq!(none.root_by_v, 2);
        assert!(none.metres[18] < 0.006, "without a scalp the low-v end is the root, so the flipped card's root is its bottom row");
    }

    fn opaque() -> Vec<u8> {
        vec![255; 4]
    }

    fn sphere(r: f32, n: usize) -> (Vec<[f32; 3]>, Vec<u32>) {
        let mut pos = Vec::new();
        for i in 0..=n {
            let th = std::f32::consts::PI * i as f32 / n as f32;
            for j in 0..2 * n {
                let ph = std::f32::consts::PI * j as f32 / n as f32;
                pos.push([r * th.sin() * ph.cos(), r * th.cos(), r * th.sin() * ph.sin()]);
            }
        }
        let mut idx = Vec::new();
        for i in 0..n {
            for j in 0..2 * n {
                let a = (i * 2 * n + j) as u32;
                let b = (i * 2 * n + (j + 1) % (2 * n)) as u32;
                let c = a + 2 * n as u32;
                let d = b + 2 * n as u32;
                idx.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        (pos, idx)
    }

    fn quad(z: f32, half: f32) -> (Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>) {
        (vec![[-half, -half, z], [half, -half, z], [half, half, z], [-half, half, z]], vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]], vec![0, 1, 2, 0, 2, 3])
    }

    #[test]
    fn open_space_transmits_everywhere() {
        let (pos, uv, idx) = quad(0.0, 0.05);
        let rgba = [255u8, 255, 255, 0];
        let cards = [Cards { positions: &pos, uvs: &uv, indices: &idx, alpha: Alpha { width: 1, height: 1, rgba: &rgba, channel: 3 } }];
        let p = Params::default();
        let g = Grid::new(&cards, &[], &p).unwrap();
        let v = transmittance(&g, &[[0.0, 0.0, 0.02]], &p);
        for d in directions(32) {
            assert!((evaluate(&v[0], d) - 1.0).abs() < 0.05, "direction {d:?} gave {}", evaluate(&v[0], d));
        }
    }

    #[test]
    fn inside_a_closed_opaque_shell_is_dark() {
        let (sp, si) = sphere(0.05, 24);
        let (pos, uv, idx) = quad(0.0, 0.01);
        let a = opaque();
        let cards = [Cards { positions: &pos, uvs: &uv, indices: &idx, alpha: Alpha { width: 1, height: 1, rgba: &a, channel: 3 } }];
        let p = Params::default();
        let g = Grid::new(&cards, &[Solid { positions: &sp, indices: &si }], &p).unwrap();
        let v = transmittance(&g, &[[0.0, 0.0, 0.03]], &p);
        assert!(v[0][0] * 0.282095 < 0.02, "mean transmittance {}", v[0][0] * 0.282095);
    }

    #[test]
    fn a_card_above_shadows_from_above_only() {
        let (pos, uv, idx) = quad(0.02, 0.06);
        let a = [255u8, 255, 255, 230];
        let cards = [Cards { positions: &pos, uvs: &uv, indices: &idx, alpha: Alpha { width: 1, height: 1, rgba: &a, channel: 3 } }];
        let p = Params { margin_m: 0.06, ..Params::default() };
        let g = Grid::new(&cards, &[], &p).unwrap();
        let v = transmittance(&g, &[[0.0, 0.0, 0.0]], &p);
        let up = evaluate(&v[0], [0.0, 0.0, 1.0]);
        let down = evaluate(&v[0], [0.0, 0.0, -1.0]);
        assert!(down > 0.8, "below is open, got {down}");
        assert!(up < 0.5, "a 90 % opaque card above must shadow, got {up}");
        assert!(up < down - 0.4);
    }

    #[test]
    fn smooth_field_agrees_with_the_exact_walk_and_is_smoother() {
        let mut pos = Vec::new();
        let mut uv = Vec::new();
        let mut idx = Vec::new();
        for layer in 0..6 {
            let (p, u, i) = quad(0.004 * layer as f32, 0.05);
            let off = pos.len() as u32;
            pos.extend(p);
            uv.extend(u);
            idx.extend(i.iter().map(|k| k + off));
        }
        let a = [255u8, 255, 255, 150];
        let cards = [Cards { positions: &pos, uvs: &uv, indices: &idx, alpha: Alpha { width: 1, height: 1, rgba: &a, channel: 3 } }];
        let p = Params::default();
        let g = Grid::new(&cards, &[], &p).unwrap();
        let probes: Vec<[f32; 3]> = (0..21).map(|k| [0.0, 0.0, 0.001 * k as f32]).collect();
        let exact = transmittance(&g, &probes, &p);
        let (smooth, field) = transmittance_smooth(&g, &probes, &p);
        assert_eq!(field.fallback_points, 0);
        assert!(field.baked_cells > 0);
        let up = |c: &[f32; SH_COUNT]| evaluate(c, [0.0, 0.0, 1.0]);
        let jumps = |v: &[[f32; SH_COUNT]]| v.windows(2).map(|w| (up(&w[1]) - up(&w[0])).abs()).fold(0.0, f64::max);
        let mean_gap: f64 = exact.iter().zip(&smooth).map(|(e, s)| (up(e) - up(s)).abs()).sum::<f64>() / probes.len() as f64;
        assert!(mean_gap < 0.15, "the smooth field strays from the exact walk by {mean_gap}");
        assert!(jumps(&smooth) < 0.8 * jumps(&exact), "largest step between 1 mm neighbours: smooth {} exact {}", jumps(&smooth), jumps(&exact));
    }

    #[test]
    fn strand_direction_follows_v() {
        let (pos, uv, idx) = quad(0.0, 0.05);
        let normals = vec![[0.0, 0.0, 1.0]; 4];
        let d = strand_directions(&pos, &normals, &uv, &idx);
        for s in d {
            assert!((s[1] + 1.0).abs() < 1e-5, "v grows downward in this quad, so dP/dv points to -y: {s:?}");
        }
    }

    #[test]
    fn sub_centroids_cover_k_squared() {
        for k in 1..6 {
            assert_eq!(sub_centroids(k).len(), k * k);
        }
    }
}
