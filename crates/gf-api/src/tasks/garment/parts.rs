use gf_core::game_mesh::Point;

use super::cloth::{self, Piece};
use super::drape;
use super::figure::Figure;
use crate::tasks::groom::{add, cross, dot, scale, sub, unit};

pub fn knot(f: &Figure, name: &str, anchor: Point, side: Point, radii: [f64; 3], ease: f64, m: usize) -> Piece {
    let near = f.closest(anchor, 0.2);
    let n = near.as_ref().map_or([0.0, 0.0, 1.0], |x| x.normal);
    let base = near.as_ref().map_or(anchor, |x| x.point);
    let centre = f.keep_out(add(base, scale(n, ease + radii[2])), ease + radii[2] * 0.85);
    let x = unit(sub(side, scale(n, dot(side, n))));
    let y = cross(n, x);
    let mut p = Piece::knot(name, centre, [x, y, n], radii, m);
    p.ease = vec![ease * 0.5; p.positions.len()];
    p.keep_out(f);
    p
}

pub enum Top {
    Surface(f64),
    Point(Point),
}

pub struct Strip {
    pub top: Top,
    pub centre_x: f64,
    pub h: Point,
    pub bottom_z: f64,
    pub width: (f64, f64),
    pub splay: f64,
    pub cols: usize,
    pub spacing: f64,
    pub ease: f64,
    pub tilt: f64,
}

pub fn hanging(f: &Figure, name: &str, s: &Strip, y_ref: f64) -> Result<Piece, String> {
    let reach = s.width.0.max(s.width.1) / 2.0 + s.splay.abs() + 0.002;
    let planes: Vec<f64> = (0..=8).map(|k| -reach + 2.0 * reach * k as f64 / 8.0).collect();
    let back = 0.25;
    let origin = [s.centre_x, y_ref - s.h[1] * back, 0.0];
    let top_z = match s.top {
        Top::Surface(z) => z,
        Top::Point(p) => p[2],
    };
    let mut curves = Vec::new();
    for &q in &planes {
        let o = [origin[0] + q, origin[1], 0.0];
        let points = f.section(o, s.h, (s.bottom_z - 0.1, top_z + 0.02));
        let start = match s.top {
            Top::Surface(z) => [drape::outermost(&points, z, 0.006).ok_or("no body surface under a hanging strip")?, z],
            Top::Point(p) => [(p[1] - o[1]) * s.h[1], p[2]],
        };
        curves.push(drape::Curve::new(o, s.h, &drape::offset(&drape::lean(&points, start, s.bottom_z - 0.1, s.tilt), s.ease)));
    }
    let d = drape::Drape { qs: planes, curves, period: None };
    let length = d.arc_to(0.0, s.bottom_z).max(s.spacing * 2.0);
    let rows = ((length / s.spacing).round() as usize).max(2) + 1;
    let cols = s.cols.max(2);
    let mut p = Piece::grid(name, rows, cols, s.ease, |i, j| {
        let t = i as f64 / (rows - 1) as f64;
        let half = (s.width.0 + (s.width.1 - s.width.0) * t) / 2.0;
        let q = s.splay * t + (j as f64 / (cols - 1) as f64 - 0.5) * 2.0 * half;
        d.at(q, t * length)
    });
    for j in 0..cols {
        p.pinned[j] = true;
    }
    Ok(p)
}

pub struct Band {
    pub width: (f64, f64),
    pub across: usize,
}

pub fn strap(f: &Figure, name: &str, keys: &[Point], pin_keys: bool, band: Band, ease: f64, spacing: f64) -> Piece {
    let Band { width, across } = band;
    let mut path = Vec::new();
    let mut pinned = Vec::new();
    for w in keys.windows(2) {
        let steps = ((cloth::norm(sub(w[1], w[0])) / 0.004).ceil() as usize).max(1);
        for k in 0..steps {
            path.push(add(w[0], scale(sub(w[1], w[0]), k as f64 / steps as f64)));
            pinned.push(k == 0 && (pin_keys || path.len() == 1));
        }
    }
    path.push(*keys.last().unwrap());
    pinned.push(true);
    let path = cloth::taut(f, path, &pinned, ease, 60);
    let count = ((cloth::length(&path) / spacing).round() as usize).max(2) + 1;
    let centre = cloth::resample(&path, count);
    let normal = |p: Point| f.closest(p, 0.2).map_or([0.0, 0.0, 1.0], |n| n.normal);
    let mut p = cloth::ribbon(name, &centre, &normal, &|t| width.0 + (width.1 - width.0) * t, across, ease);
    p.keep_out(f);
    p
}
