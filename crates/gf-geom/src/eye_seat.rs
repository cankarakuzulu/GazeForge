use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::quadric::{cross, dot, length, sub};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InteriorSettings {
    pub facing: f64,
    pub reach_mm: f64,
    pub seed_radius_mm: f64,
}

impl Default for InteriorSettings {
    fn default() -> InteriorSettings {
        InteriorSettings { facing: 0.2, reach_mm: 25.0, seed_radius_mm: 3.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RimSettings {
    pub pixel_mm: f64,
    pub half_width_mm: f64,
    pub half_height_mm: f64,
    pub near_mm: f64,
    pub behind_mm: f64,
    pub fill_rounds: usize,
    pub ring_sigma_px: f64,
    pub deep_mm: f64,
    pub min_opening_px: usize,
    pub band_px: usize,
    pub central_mm: f64,
}

impl Default for RimSettings {
    fn default() -> RimSettings {
        RimSettings {
            pixel_mm: 0.25,
            half_width_mm: 20.0,
            half_height_mm: 14.0,
            near_mm: 24.0,
            behind_mm: 2.0,
            fill_rounds: 3,
            ring_sigma_px: 12.0,
            deep_mm: 3.0,
            min_opening_px: 200,
            band_px: 5,
            central_mm: 7.0,
        }
    }
}

pub struct Frame {
    pub forward: [f64; 3],
    pub up: [f64; 3],
    pub right: [f64; 3],
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = length(v).max(1e-300);
    v.map(|x| x / l)
}

pub fn frame(gaze: [f64; 3]) -> Frame {
    let forward = unit(gaze);
    let world_up = if forward[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let up = unit(sub(world_up, forward.map(|x| x * dot(world_up, forward))));
    Frame { forward, up, right: cross(up, forward) }
}

pub struct Adjacency {
    start: Vec<u32>,
    list: Vec<u32>,
}

impl Adjacency {
    pub fn new(count: usize, triangles: &[[u32; 3]], keep: impl Fn(u32) -> bool) -> Adjacency {
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        for t in triangles {
            if !t.iter().any(|&v| keep(v)) {
                continue;
            }
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                pairs.push((a, b));
                pairs.push((b, a));
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut start = vec![0u32; count + 1];
        for &(a, _) in &pairs {
            start[a as usize + 1] += 1;
        }
        for i in 0..count {
            start[i + 1] += start[i];
        }
        Adjacency { start, list: pairs.into_iter().map(|p| p.1).collect() }
    }

    pub fn of(&self, v: u32) -> &[u32] {
        &self.list[self.start[v as usize] as usize..self.start[v as usize + 1] as usize]
    }
}

pub fn interior(positions: &[[f64; 3]], normals: &[[f64; 3]], adjacency: &Adjacency, centre: [f64; 3], gaze: [f64; 3], s: &InteriorSettings) -> Result<Vec<u32>, String> {
    let reach = s.reach_mm / 1000.0;
    let f = frame(gaze);
    let facing = |i: usize| {
        let d = sub(positions[i], centre);
        dot(normals[i], d) / length(d).max(1e-300) <= s.facing
    };
    let seed = (0..positions.len())
        .filter(|&i| {
            let d = sub(positions[i], centre);
            let back = -dot(d, f.forward);
            let lateral = length(sub(d, f.forward.map(|x| x * dot(d, f.forward))));
            back > 0.0 && lateral < s.seed_radius_mm / 1000.0 && length(d) < reach && facing(i)
        })
        .max_by(|&a, &b| (-dot(sub(positions[a], centre), f.forward)).total_cmp(&-dot(sub(positions[b], centre), f.forward)))
        .ok_or("no socket surface faces the eye centre behind it, within the reach: the base has no eye socket here")?;
    let mut inside = vec![false; positions.len()];
    inside[seed] = true;
    let mut queue = VecDeque::from([seed as u32]);
    let mut farthest = 0.0f64;
    while let Some(v) = queue.pop_front() {
        farthest = farthest.max(length(sub(positions[v as usize], centre)));
        for &w in adjacency.of(v) {
            let wi = w as usize;
            if !inside[wi] && facing(wi) && length(sub(positions[wi], centre)) < reach {
                inside[wi] = true;
                queue.push_back(w);
            }
        }
    }
    if farthest > reach - 0.0005 {
        return Err(format!(
            "the socket flood reached {:.1} mm from the eye centre, the reach is {} mm: the lining does not close inside the reach, or the facing threshold {} lets the flood onto the skin",
            farthest * 1000.0,
            s.reach_mm,
            s.facing
        ));
    }
    Ok((0..positions.len() as u32).filter(|&i| inside[i as usize]).collect())
}

pub struct Rim {
    pub rim: Vec<u32>,
    pub central: Vec<u32>,
    pub opening_px: usize,
}

fn gaussian_kernel(sigma: f64) -> Vec<f64> {
    let n = ((sigma * 4.0 * 2.0 + 1.0).round() as usize) | 1;
    let half = (n as f64 - 1.0) * 0.5;
    let k: Vec<f64> = (0..n).map(|i| (-0.5 / (sigma * sigma) * (i as f64 - half).powi(2)).exp()).collect();
    let sum: f64 = k.iter().sum();
    k.into_iter().map(|x| x / sum).collect()
}

fn reflect(i: isize, n: usize) -> usize {
    let n = n as isize;
    let mut i = i;
    loop {
        if i < 0 {
            i = -i;
        } else if i >= n {
            i = 2 * n - 2 - i;
        } else {
            return i as usize;
        }
    }
}

fn blur_separable(img: &[f64], w: usize, h: usize, kernel: &[f64]) -> Vec<f64> {
    let half = (kernel.len() / 2) as isize;
    let mut rows = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            rows[y * w + x] = kernel.iter().enumerate().map(|(k, c)| c * img[y * w + reflect(x as isize + k as isize - half, w)]).sum();
        }
    }
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = kernel.iter().enumerate().map(|(k, c)| c * rows[reflect(y as isize + k as isize - half, h) * w + x]).sum();
        }
    }
    out
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 { v[n / 2] } else { 0.5 * (v[n / 2 - 1] + v[n / 2]) }
}

pub fn front_rim(positions: &[[f64; 3]], centre: [f64; 3], gaze: [f64; 3], s: &RimSettings) -> Result<Rim, String> {
    let f = frame(gaze);
    let px = s.pixel_mm / 1000.0;
    let (hx, hz) = (s.half_width_mm / 1000.0, s.half_height_mm / 1000.0);
    let (w, h) = ((2.0 * hx / px) as usize, (2.0 * hz / px) as usize);
    let mut near: Vec<(f64, usize, usize, u32)> = Vec::new();
    for (i, p) in positions.iter().enumerate() {
        let d = sub(*p, centre);
        if length(d) >= s.near_mm / 1000.0 || -dot(d, f.forward) >= s.behind_mm / 1000.0 {
            continue;
        }
        let (a, b) = (dot(d, f.right), dot(d, f.up));
        let ix = ((a + hx) / px).floor();
        let iz = ((hz - b) / px).floor();
        if ix < 0.0 || iz < 0.0 || ix >= w as f64 || iz >= h as f64 {
            continue;
        }
        near.push((-dot(d, f.forward), ix as usize, iz as usize, i as u32));
    }
    near.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut depth = vec![f64::INFINITY; w * h];
    let mut owner = vec![-1i64; w * h];
    for &(back, ix, iz, i) in &near {
        depth[iz * w + ix] = back;
        owner[iz * w + ix] = i as i64;
    }
    let mut filled = depth.clone();
    for _ in 0..s.fill_rounds {
        if filled.iter().all(|x| x.is_finite()) {
            break;
        }
        let next = filled.clone();
        let mut changed = next.clone();
        for y in 0..h {
            for x in 0..w {
                if filled[y * w + x].is_finite() {
                    continue;
                }
                let (mut sum, mut count) = (0.0, 0.0);
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let v = next[reflect(y as isize + dy, h) * w + reflect(x as isize + dx, w)];
                        if v.is_finite() {
                            sum += v;
                            count += 1.0;
                        }
                    }
                }
                if count > 0.0 {
                    changed[y * w + x] = sum / count;
                }
            }
        }
        filled = changed;
    }
    let finite: Vec<f64> = filled.iter().copied().filter(|x| x.is_finite()).collect();
    if finite.is_empty() {
        return Err("no surface in front of the eye centre: nothing to seat the eye in".into());
    }
    let fill = median(finite);
    let ring = blur_separable(&filled.iter().map(|&x| if x.is_finite() { x } else { fill }).collect::<Vec<_>>(), w, h, &gaussian_kernel(s.ring_sigma_px));
    let deep: Vec<bool> = (0..w * h).map(|i| !filled[i].is_finite() || filled[i] - ring[i] > s.deep_mm / 1000.0).collect();
    let mut label = vec![0usize; w * h];
    let mut best: Option<(f64, usize)> = None;
    let mut next_label = 0;
    for start in 0..w * h {
        if !deep[start] || label[start] != 0 {
            continue;
        }
        next_label += 1;
        let mut stack = vec![start];
        label[start] = next_label;
        let (mut sx, mut sy, mut n, mut touches) = (0.0, 0.0, 0usize, false);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            sx += x as f64;
            sy += y as f64;
            n += 1;
            touches |= x == 0 || y == 0 || x == w - 1 || y == h - 1;
            let mut visit = |j: usize| {
                if deep[j] && label[j] == 0 {
                    label[j] = next_label;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        if touches || n <= s.min_opening_px {
            continue;
        }
        let (cx, cz) = ((hx / px) as usize as f64, (hz / px) as usize as f64);
        let d = (sx / n as f64 - cx).hypot(sy / n as f64 - cz);
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, next_label));
        }
    }
    let (_, chosen) = best.ok_or("no lid opening was found in front of the eye: no deep region around the centre that stays inside the view")?;
    let opening: Vec<bool> = label.iter().map(|&l| l == chosen).collect();
    let at = |x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && opening[y as usize * w + x as usize];
    let edge: Vec<bool> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            opening[i] && !(-1..=1).all(|dy| (-1..=1).all(|dx| at(x + dx, y + dy) || x + dx < 0 || y + dy < 0 || x + dx >= w as isize || y + dy >= h as isize))
        })
        .collect();
    let band = s.band_px as isize;
    let mut rim: Vec<u32> = Vec::new();
    for i in 0..w * h {
        if opening[i] || owner[i] < 0 {
            continue;
        }
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        let close = (-band..=band).any(|dy| (-band..=band).any(|dx| {
            let (xx, yy) = (x + dx, y + dy);
            xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h && edge[yy as usize * w + xx as usize]
        }));
        if close {
            rim.push(owner[i] as u32);
        }
    }
    rim.sort_unstable();
    rim.dedup();
    let central: Vec<u32> = rim.iter().copied().filter(|&i| dot(sub(positions[i as usize], centre), f.right).abs() < s.central_mm / 1000.0).collect();
    if central.len() < 12 {
        return Err(format!("the lid rim has {} central vertices (within {} mm of the eye's vertical line); too few to seat the eye", central.len(), s.central_mm));
    }
    Ok(Rim { rim, central, opening_px: opening.iter().filter(|&&o| o).count() })
}

fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d = det(a);
    if d.abs() < 1e-30 {
        return None;
    }
    Some([0, 1, 2].map(|k| {
        let mut m = a;
        for r in 0..3 {
            m[r][k] = b[r];
        }
        det(m) / d
    }))
}

pub fn fit_centre(points: &[[f64; 3]], start: [f64; 3], radius: f64, gap: f64) -> [f64; 3] {
    let mut c = start;
    for _ in 0..30 {
        let mut jtj = [[0.0f64; 3]; 3];
        let mut jtr = [0.0f64; 3];
        for p in points {
            let d = sub(*p, c);
            let dist = length(d).max(1e-300);
            let res = dist - (radius + gap);
            let j = d.map(|x| -x / dist);
            for a in 0..3 {
                jtr[a] += j[a] * res;
                for b in 0..3 {
                    jtj[a][b] += j[a] * j[b];
                }
            }
        }
        let Some(step) = solve3(jtj, jtr.map(|x| -x)) else { break };
        c = [0, 1, 2].map(|k| c[k] + step[k]);
        if length(step) < 1e-8 {
            break;
        }
    }
    c
}

pub fn percentile(values: &[f64], q: f64) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return 0.0;
    }
    let pos = q * (v.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    v[lo] + (v[hi] - v[lo]) * (pos - lo as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid_sphere(c: [f64; 3], r: f64, n: usize, inward: bool) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let mut p = Vec::new();
        for i in 0..=n {
            let th = std::f64::consts::PI * i as f64 / n as f64;
            for j in 0..2 * n {
                let ph = std::f64::consts::PI * j as f64 / n as f64;
                p.push([c[0] + r * th.sin() * ph.cos(), c[1] + r * th.sin() * ph.sin(), c[2] + r * th.cos()]);
            }
        }
        let id = |i: usize, j: usize| (i * 2 * n + j % (2 * n)) as u32;
        let mut t = Vec::new();
        for i in 0..n {
            for j in 0..2 * n {
                let q = [id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)];
                if inward {
                    t.push([q[0], q[2], q[1]]);
                    t.push([q[0], q[3], q[2]]);
                } else {
                    t.push([q[0], q[1], q[2]]);
                    t.push([q[0], q[2], q[3]]);
                }
            }
        }
        (p, t)
    }

    #[test]
    fn a_fitted_centre_puts_the_points_at_radius_plus_gap() {
        let truth = [0.01, -0.02, 1.5];
        let pts: Vec<[f64; 3]> = (0..40)
            .map(|i| {
                let a = i as f64 * 0.157;
                let dir = unit([0.4 * a.cos(), -1.0, 0.3 * a.sin()]);
                [0, 1, 2].map(|k| truth[k] + dir[k] * 0.0126)
            })
            .collect();
        let c = fit_centre(&pts, [0.01, -0.01, 1.5], 0.012, 0.0006);
        assert!(length(sub(c, truth)) < 1e-7, "{c:?}");
    }

    #[test]
    fn the_socket_flood_takes_the_lining_and_stops_at_skin_that_faces_away() {
        let c = [0.0, 0.0, 0.0];
        let (mut p, mut t) = grid_sphere(c, 0.016, 24, true);
        let (q, u) = grid_sphere(c, 0.040, 24, false);
        let offset = p.len() as u32;
        p.extend(q);
        t.extend(u.iter().map(|tri| tri.map(|i| i + offset)));
        let normals = crate::placement::angle_weighted_normals(&p, &t);
        let adj = Adjacency::new(p.len(), &t, |_| true);
        let inside = interior(&p, &normals, &adj, c, [0.0, -1.0, 0.0], &InteriorSettings::default()).unwrap();
        assert_eq!(inside.len(), offset as usize, "the inner sphere and nothing else");
        assert!(inside.iter().all(|&i| i < offset));
        let flipped: Vec<[f64; 3]> = normals.iter().map(|n| n.map(|x| -x)).collect();
        assert!(interior(&p, &flipped, &adj, c, [0.0, -1.0, 0.0], &InteriorSettings::default()).is_err(), "nothing faces the centre: refused");
    }

    #[test]
    fn a_flood_that_runs_to_the_reach_is_refused() {
        let c = [0.0, 0.0, 0.0];
        let (p, t) = grid_sphere(c, 0.030, 24, true);
        let normals = crate::placement::angle_weighted_normals(&p, &t);
        let adj = Adjacency::new(p.len(), &t, |_| true);
        let s = InteriorSettings { reach_mm: 30.2, ..InteriorSettings::default() };
        assert!(interior(&p, &normals, &adj, c, [0.0, -1.0, 0.0], &s).unwrap_err().contains("reached"));
    }

    #[test]
    fn the_front_rim_is_the_edge_of_the_deep_opening() {
        let c = [0.0, 0.0, 0.0];
        let mut p = Vec::new();
        let step = 0.0002;
        for i in -100..=100 {
            for j in -70..=70 {
                let (x, z) = (i as f64 * step, j as f64 * step);
                let e = (x / 0.011).powi(2) + (z / 0.004).powi(2);
                let y = if e < 1.0 { 0.008 } else { -0.013 };
                p.push([x, y, z]);
            }
        }
        let rim = front_rim(&p, c, [0.0, -1.0, 0.0], &RimSettings::default()).unwrap();
        assert!(rim.opening_px > 1000, "{}", rim.opening_px);
        for &i in &rim.rim {
            let q = p[i as usize];
            let e = (q[0] / 0.011).powi(2) + (q[2] / 0.004).powi(2);
            assert!(q[1] < 0.0 && e > 0.95 && e < 2.0, "rim vertex {q:?} (e {e})");
        }
        assert!(rim.central.iter().all(|&i| p[i as usize][0].abs() < 0.007));
        let seat = fit_centre(&rim.central.iter().map(|&i| p[i as usize]).collect::<Vec<_>>(), [0.0, -0.004, 0.0], 0.012, 0.0006);
        assert!(seat[1] < 0.0, "the ball moves toward the lids: {seat:?}");
    }
}
