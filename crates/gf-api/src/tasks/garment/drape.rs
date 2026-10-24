use gf_core::game_mesh::Point;

use super::figure::Figure;

const MAX_UP: f64 = 1.75;
const REACH_M: f64 = 0.6;
const STEP_M: f64 = 0.004;

pub fn innermost(points: &[[f64; 2]], z: f64, tolerance: f64) -> Option<f64> {
    points.iter().filter(|p| (p[1] - z).abs() <= tolerance).map(|p| p[0]).min_by(f64::total_cmp)
}

pub fn outermost(points: &[[f64; 2]], z: f64, tolerance: f64) -> Option<f64> {
    points.iter().filter(|p| (p[1] - z).abs() <= tolerance).map(|p| p[0]).max_by(f64::total_cmp)
}

pub fn hang(points: &[[f64; 2]], start: [f64; 2], floor: f64) -> Vec<[f64; 2]> {
    lean(points, start, floor, 0.0)
}

pub fn lean(points: &[[f64; 2]], start: [f64; 2], floor: f64, tilt: f64) -> Vec<[f64; 2]> {
    let mut chain = vec![start];
    let mut q = start;
    for _ in 0..4000 {
        let mut best: Option<(f64, f64, [f64; 2])> = None;
        for p in points {
            let (da, dz) = (p[0] - q[0], p[1] - q[1]);
            let d = (da * da + dz * dz).sqrt();
            if !(1e-5..=REACH_M).contains(&d) || p[1] < floor {
                continue;
            }
            let theta = da.atan2(-dz) + tilt;
            if theta <= 1e-9 || theta > MAX_UP {
                continue;
            }
            let better = match best {
                None => true,
                Some((t, bd, _)) => theta > t + 1e-12 || ((theta - t).abs() <= 1e-12 && d > bd),
            };
            if better {
                best = Some((theta, d, *p));
            }
        }
        let Some((_, _, p)) = best else { break };
        chain.push(p);
        q = p;
    }
    if q[1] > floor {
        chain.push([q[0] - (q[1] - floor) * tilt.tan(), floor]);
    }
    chain
}

pub fn flare(chain: &[[f64; 2]], tilt: f64) -> Vec<[f64; 2]> {
    let Some(widest) = chain.iter().map(|p| p[0]).enumerate().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).map(|(i, _)| i) else { return Vec::new() };
    let top = chain[widest][1];
    chain.iter().enumerate().map(|(i, p)| if i > widest { [p[0] + (top - p[1]).max(0.0) * tilt.tan(), p[1]] } else { *p }).collect()
}

pub fn taut(points: &[[f64; 2]], from: [f64; 2], to: [f64; 2]) -> Vec<[f64; 2]> {
    let (lo, hi) = (from[1].min(to[1]), from[1].max(to[1]));
    let mut pts: Vec<[f64; 2]> = points.iter().copied().filter(|p| p[1] > lo && p[1] < hi).collect();
    pts.push(from);
    pts.push(to);
    let up = to[1] > from[1];
    pts.sort_by(|a, b| if up { a[1].total_cmp(&b[1]) } else { b[1].total_cmp(&a[1]) });
    let mut chain: Vec<[f64; 2]> = Vec::new();
    for p in pts {
        while chain.len() >= 2 {
            let (a, b) = (chain[chain.len() - 2], chain[chain.len() - 1]);
            let turn = (b[1] - a[1]) * (p[0] - a[0]) - (b[0] - a[0]) * (p[1] - a[1]);
            let outer = if up { turn >= 0.0 } else { turn <= 0.0 };
            if outer {
                chain.pop();
            } else {
                break;
            }
        }
        chain.push(p);
    }
    let start = chain.iter().position(|p| *p == from).unwrap_or(0);
    let end = chain.iter().rposition(|p| *p == to).unwrap_or(chain.len() - 1);
    chain[start.min(end)..=end.max(start)].to_vec()
}

pub fn offset(chain: &[[f64; 2]], ease: f64) -> Vec<[f64; 2]> {
    let n = chain.len();
    if n < 2 {
        return chain.iter().map(|p| [p[0] + ease, p[1]]).collect();
    }
    (0..n)
        .map(|k| {
            let (a, b) = (chain[k.saturating_sub(1)], chain[(k + 1).min(n - 1)]);
            let (ta, tz) = (b[0] - a[0], b[1] - a[1]);
            let l = (ta * ta + tz * tz).sqrt().max(1e-12);
            let mut nrm = [-tz / l, ta / l];
            if nrm[0] < 0.0 {
                nrm = [-nrm[0], -nrm[1]];
            }
            [chain[k][0] + ease * nrm[0], chain[k][1] + ease * nrm[1]]
        })
        .collect()
}

pub type Start<'a> = &'a dyn Fn(&[[f64; 2]], f64) -> Option<[f64; 2]>;
pub type Chain<'a> = &'a dyn Fn(&[[f64; 2]]) -> Option<Vec<[f64; 2]>>;

pub struct Curve {
    origin: Point,
    h: Point,
    points: Vec<[f64; 2]>,
    cum: Vec<f64>,
}

impl Curve {
    pub fn new(origin: Point, h: Point, chain: &[[f64; 2]]) -> Curve {
        let mut points = vec![chain[0]];
        for w in chain.windows(2) {
            let (da, dz) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
            let steps = ((da * da + dz * dz).sqrt() / STEP_M).ceil().max(1.0) as usize;
            for s in 1..=steps {
                let f = s as f64 / steps as f64;
                points.push([w[0][0] + da * f, w[0][1] + dz * f]);
            }
        }
        let mut cum = vec![0.0];
        for w in points.windows(2) {
            cum.push(cum.last().unwrap() + ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt());
        }
        Curve { origin, h, points, cum }
    }

    pub fn total(&self) -> f64 {
        *self.cum.last().unwrap()
    }

    pub fn plane(&self, s: f64) -> [f64; 2] {
        let total = self.total();
        if s >= total {
            let last = *self.points.last().unwrap();
            let before = self.points[self.points.len().saturating_sub(2)];
            let (da, dz) = (last[0] - before[0], last[1] - before[1]);
            let l = (da * da + dz * dz).sqrt();
            return if l > 1e-12 { [last[0] + da / l * (s - total), last[1] + dz / l * (s - total)] } else { [last[0], last[1] - (s - total)] };
        }
        let s = s.max(0.0);
        let j = self.cum.partition_point(|&c| c < s).clamp(1, self.points.len() - 1);
        let span = self.cum[j] - self.cum[j - 1];
        let f = if span > 0.0 { (s - self.cum[j - 1]) / span } else { 0.0 };
        let (a, b) = (self.points[j - 1], self.points[j]);
        [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
    }

    pub fn at(&self, s: f64) -> Point {
        let p = self.plane(s);
        [self.origin[0] + self.h[0] * p[0], self.origin[1] + self.h[1] * p[0], p[1]]
    }

    pub fn arc_to(&self, z: f64) -> f64 {
        for k in 1..self.points.len() {
            if self.points[k][1] <= z {
                let (a, b) = (self.points[k - 1], self.points[k]);
                let f = if (a[1] - b[1]).abs() > 1e-12 { (a[1] - z) / (a[1] - b[1]) } else { 0.0 };
                return self.cum[k - 1] + (self.cum[k] - self.cum[k - 1]) * f.clamp(0.0, 1.0);
            }
        }
        self.total() + (self.points.last().unwrap()[1] - z).max(0.0)
    }
}

pub struct Drape {
    pub qs: Vec<f64>,
    pub curves: Vec<Curve>,
    pub period: Option<f64>,
}

impl Drape {
    pub fn at(&self, q: f64, s: f64) -> Point {
        let (i, j, f) = self.bracket(q);
        let (a, b) = (self.curves[i].at(s), self.curves[j].at(s));
        [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f]
    }

    pub fn arc_to(&self, q: f64, z: f64) -> f64 {
        let (i, j, f) = self.bracket(q);
        self.curves[i].arc_to(z) * (1.0 - f) + self.curves[j].arc_to(z) * f
    }

    pub fn total(&self, q: f64) -> f64 {
        let (i, j, f) = self.bracket(q);
        self.curves[i].total() * (1.0 - f) + self.curves[j].total() * f
    }

    fn bracket(&self, q: f64) -> (usize, usize, f64) {
        let n = self.qs.len();
        let q = match self.period {
            Some(p) => {
                let lo = self.qs[0];
                lo + (q - lo).rem_euclid(p)
            }
            None => q.clamp(self.qs[0], self.qs[n - 1]),
        };
        let k = self.qs.partition_point(|&x| x <= q);
        if k == 0 {
            return (0, 0, 0.0);
        }
        if k >= n {
            return match self.period {
                Some(p) => {
                    let span = self.qs[0] + p - self.qs[n - 1];
                    (n - 1, 0, if span > 0.0 { (q - self.qs[n - 1]) / span } else { 0.0 })
                }
                None => (n - 1, n - 1, 0.0),
            };
        }
        let span = self.qs[k] - self.qs[k - 1];
        (k - 1, k, if span > 0.0 { (q - self.qs[k - 1]) / span } else { 0.0 })
    }
}

pub fn horizontal(angle: f64) -> Point {
    [angle.sin(), angle.cos(), 0.0]
}

pub fn around(figure: &Figure, origin: Point, angles: &[f64], band: (f64, f64), start: Start, ease: f64, period: Option<f64>) -> Result<Drape, String> {
    let mut curves = Vec::with_capacity(angles.len());
    for &a in angles {
        let h = horizontal(a);
        let points = figure.section(origin, h, band);
        let s = start(&points, a).ok_or_else(|| format!("no body surface at angle {:.0} degrees to drape from", a.to_degrees()))?;
        curves.push(Curve::new(origin, h, &offset(&hang(&points, s, band.0), ease)));
    }
    Ok(Drape { qs: angles.to_vec(), curves, period })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_hangs_over_a_bulge_and_falls_straight_below_it() {
        let mut pts = Vec::new();
        for k in 0..=100 {
            let z = 1.0 - k as f64 * 0.01;
            let bulge = if (0.4..=0.7).contains(&z) { 0.05 * (1.0 - ((z - 0.55) / 0.15).powi(2)) } else { 0.0 };
            pts.push([0.1 + bulge, z]);
        }
        let chain = hang(&pts, [0.1, 1.0], 0.0);
        let below = chain.iter().filter(|p| p[1] < 0.5).map(|p| p[0]).fold(f64::INFINITY, f64::min);
        assert!(below >= 0.149, "the string stays out at the bulge's depth below it: {below}");
        assert!(chain.windows(2).all(|w| w[1][1] <= w[0][1] + 1e-12), "it only goes down");
        assert!((chain.last().unwrap()[1]).abs() < 1e-12, "it ends at the floor");
        let cone = flare(&chain, 0.2);
        let lowest = cone.last().unwrap();
        assert!((lowest[0] - (0.15 + 0.55 * 0.2f64.tan())).abs() < 2e-3, "below the widest point the string leans out by the angle: {lowest:?}");
        assert!(cone.iter().zip(&chain).all(|(c, h)| c[1] == h[1] && c[0] >= h[0]), "it only moves out, at the same heights");
        let t = taut(&pts, [0.1, 0.3], [0.1, 0.9]);
        assert!(t.iter().any(|p| (p[0] - 0.15).abs() < 1e-3), "a taut string rests on the bulge's peak: {t:?}");
        assert!(t[0] == [0.1, 0.3] && *t.last().unwrap() == [0.1, 0.9], "it runs between its ends");
        assert!(t[1..t.len() - 1].iter().all(|p| p[0] > 0.1), "and rests only on the bulge, bridging the straight parts: {t:?}");
    }
}
