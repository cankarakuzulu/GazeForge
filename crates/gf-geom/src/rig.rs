use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

pub type M4 = [f64; 16];

pub const IDENTITY: M4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
const D2R: f64 = std::f64::consts::PI / 180.0;

pub fn qmul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz]
}

pub fn qconj(q: [f64; 4]) -> [f64; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

pub fn qnorm(q: [f64; 4]) -> [f64; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    let l = if l == 0.0 { 1.0 } else { l };
    q.map(|x| x / l)
}

fn axis_q(axis: usize, deg: f64) -> [f64; 4] {
    let h = deg * D2R / 2.0;
    let mut q = [0.0, 0.0, 0.0, h.cos()];
    q[axis] = h.sin();
    q
}

pub fn euler_q(d: [f64; 3]) -> [f64; 4] {
    qmul(qmul(axis_q(0, d[0]), axis_q(1, d[1])), axis_q(2, d[2]))
}

fn qmat3(q: [f64; 4]) -> [f64; 9] {
    let [x, y, z, w] = q;
    [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w), 2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w), 2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)]
}

fn wrap(a: f64) -> f64 {
    let x = ((a + 180.0) % 360.0 + 360.0) % 360.0 - 180.0;
    if x == -180.0 { 180.0 } else { x }
}

pub fn q_euler(q: [f64; 4]) -> [f64; 3] {
    let m = qmat3(qnorm(q));
    let sy = m[2].clamp(-1.0, 1.0);
    let c = m[0].hypot(m[1]);
    let y = sy.atan2(c);
    let (x, z) = if c > 1e-9 { ((-m[5]).atan2(m[8]), (-m[1]).atan2(m[0])) } else { (m[7].atan2(m[4]), 0.0) };
    [wrap(x / D2R), wrap(y / D2R), wrap(z / D2R)]
}

pub fn q_euler_near(q: [f64; 4], prev: [f64; 3]) -> [f64; 3] {
    let a = q_euler(q);
    let b = [wrap(a[0] + 180.0), wrap(180.0 - a[1]), wrap(a[2] + 180.0)];
    let gap = |d: &[f64; 3]| (0..3).map(|k| wrap(d[k] - prev[k]).abs()).sum::<f64>();
    if gap(&b) < gap(&a) { b } else { a }
}

pub fn mat4(q: [f64; 4], t: [f64; 3], s: [f64; 3]) -> M4 {
    let r = qmat3(q);
    let mut m = [0.0; 16];
    for i in 0..3 {
        for j in 0..3 {
            m[i * 4 + j] = r[i * 3 + j] * s[j];
        }
        m[i * 4 + 3] = t[i];
    }
    m[15] = 1.0;
    m
}

pub fn mul4(a: &M4, b: &M4) -> M4 {
    let mut m = [0.0; 16];
    for i in 0..4 {
        for j in 0..4 {
            m[i * 4 + j] = (0..4).map(|k| a[i * 4 + k] * b[k * 4 + j]).sum();
        }
    }
    m
}

pub fn col_to_row(c: &[f64]) -> M4 {
    std::array::from_fn(|k| c[(k % 4) * 4 + k / 4])
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub matrix: Option<M4>,
    pub q: [f64; 4],
    pub t: [f64; 3],
    pub s: [f64; 3],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Override {
    pub q: Option<[f64; 4]>,
    pub t: Option<[f64; 3]>,
}

pub type Pose = BTreeMap<usize, Override>;

fn f64s(v: &Value, n: usize) -> Option<Vec<f64>> {
    let a = v.as_array().filter(|a| a.len() == n)?;
    a.iter().map(Value::as_f64).collect()
}

pub fn nodes(doc: &Value) -> Vec<Node> {
    let raw = doc["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut parent = vec![None; raw.len()];
    for (i, n) in raw.iter().enumerate() {
        for c in n["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
            if let Some(slot) = parent.get_mut(c as usize) {
                *slot = Some(i);
            }
        }
    }
    raw.iter()
        .enumerate()
        .map(|(i, n)| Node {
            name: n["name"].as_str().unwrap_or_default().to_string(),
            parent: parent[i],
            matrix: f64s(&n["matrix"], 16).map(|m| col_to_row(&m)),
            q: f64s(&n["rotation"], 4).map_or([0.0, 0.0, 0.0, 1.0], |v| [v[0], v[1], v[2], v[3]]),
            t: f64s(&n["translation"], 3).map_or([0.0; 3], |v| [v[0], v[1], v[2]]),
            s: f64s(&n["scale"], 3).map_or([1.0; 3], |v| [v[0], v[1], v[2]]),
        })
        .collect()
}

pub fn unique_names(nodes: &[Node]) -> BTreeMap<String, usize> {
    let mut by_name = BTreeMap::new();
    let mut twice = BTreeSet::new();
    for (i, n) in nodes.iter().enumerate() {
        if !n.name.is_empty() && by_name.insert(n.name.clone(), i).is_some() {
            twice.insert(n.name.clone());
        }
    }
    for n in &twice {
        by_name.remove(n);
    }
    by_name
}

pub fn skinned_joints(doc: &Value) -> BTreeSet<usize> {
    let used: BTreeSet<u64> = doc["nodes"].as_array().into_iter().flatten().filter(|n| n["mesh"].is_u64()).filter_map(|n| n["skin"].as_u64()).collect();
    used.iter().flat_map(|&s| doc["skins"][s as usize]["joints"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|j| j as usize)).collect()
}

#[derive(Clone, Debug)]
pub struct Rig {
    pub nodes: Vec<Node>,
    pub names: BTreeMap<String, usize>,
    pub joints: BTreeSet<usize>,
}

impl Rig {
    pub fn from_doc(doc: &Value) -> Rig {
        let nodes = nodes(doc);
        Rig { names: unique_names(&nodes), joints: skinned_joints(doc), nodes }
    }
}

pub fn local(nodes: &[Node], i: usize, pose: &Pose) -> M4 {
    let n = &nodes[i];
    if let Some(m) = n.matrix {
        return m;
    }
    let o = pose.get(&i).copied().unwrap_or_default();
    mat4(o.q.unwrap_or(n.q), o.t.unwrap_or(n.t), n.s)
}

pub fn globals(nodes: &[Node], pose: &Pose) -> Vec<M4> {
    let mut out: Vec<Option<M4>> = vec![None; nodes.len()];
    for i in 0..nodes.len() {
        let mut chain = vec![i];
        while let Some(p) = nodes[*chain.last().expect("never empty")].parent.filter(|p| out[*p].is_none()) {
            chain.push(p);
        }
        for &k in chain.iter().rev() {
            if out[k].is_some() {
                continue;
            }
            let l = local(nodes, k, pose);
            out[k] = Some(match nodes[k].parent {
                Some(p) => mul4(&out[p].expect("parent before child"), &l),
                None => l,
            });
        }
    }
    out.into_iter().map(|m| m.expect("every node")).collect()
}

type V3 = [f64; 3];

fn vsub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vadd(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn vscale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn vdot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vcross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn vlen(a: V3) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}

fn vnorm(a: V3) -> V3 {
    let l = vlen(a);
    vscale(a, 1.0 / if l == 0.0 { 1.0 } else { l })
}

fn perpendicular(u: V3) -> V3 {
    let t = if u[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    vnorm(vcross(u, t))
}

fn rotate_about(p: V3, u: V3, deg: f64) -> V3 {
    let (s, c) = (deg * D2R).sin_cos();
    vadd(vadd(vscale(p, c), vscale(vcross(u, p), s)), vscale(u, vdot(u, p) * (1.0 - c)))
}

pub fn arc(from: V3, to: V3) -> [f64; 4] {
    let c = vdot(from, to);
    if c < -1.0 + 1e-12 {
        let ax = perpendicular(from);
        return [ax[0], ax[1], ax[2], 0.0];
    }
    let x = vcross(from, to);
    qnorm([x[0], x[1], x[2], 1.0 + c])
}

pub fn mat_q(m: &M4) -> [f64; 4] {
    let col = |k: usize| vnorm([m[k], m[4 + k], m[8 + k]]);
    let (x, y, z) = (col(0), col(1), col(2));
    let t = x[0] + y[1] + z[2];
    let q = if t > 0.0 {
        let s = (t + 1.0).sqrt() * 2.0;
        [(y[2] - z[1]) / s, (z[0] - x[2]) / s, (x[1] - y[0]) / s, s / 4.0]
    } else if x[0] > y[1] && x[0] > z[2] {
        let s = (1.0 + x[0] - y[1] - z[2]).sqrt() * 2.0;
        [s / 4.0, (y[0] + x[1]) / s, (z[0] + x[2]) / s, (y[2] - z[1]) / s]
    } else if y[1] > z[2] {
        let s = (1.0 + y[1] - x[0] - z[2]).sqrt() * 2.0;
        [(y[0] + x[1]) / s, s / 4.0, (z[1] + y[2]) / s, (z[0] - x[2]) / s]
    } else {
        let s = (1.0 + z[2] - x[0] - y[1]).sqrt() * 2.0;
        [(z[0] + x[2]) / s, (z[1] + y[2]) / s, s / 4.0, (x[1] - y[0]) / s]
    };
    qnorm(q)
}

pub fn inv4(m: &M4) -> Option<M4> {
    let mut a = *m;
    let mut inv = IDENTITY;
    for c in 0..4 {
        let mut p = c;
        for r in c + 1..4 {
            if a[r * 4 + c].abs() > a[p * 4 + c].abs() {
                p = r;
            }
        }
        if a[p * 4 + c].abs() < 1e-12 {
            return None;
        }
        for j in 0..4 {
            a.swap(c * 4 + j, p * 4 + j);
            inv.swap(c * 4 + j, p * 4 + j);
        }
        let d = a[c * 4 + c];
        for j in 0..4 {
            a[c * 4 + j] /= d;
            inv[c * 4 + j] /= d;
        }
        for r in 0..4 {
            if r == c {
                continue;
            }
            let f = a[r * 4 + c];
            for j in 0..4 {
                a[r * 4 + j] -= f * a[c * 4 + j];
                inv[r * 4 + j] -= f * inv[c * 4 + j];
            }
        }
    }
    Some(inv)
}

pub fn position(m: &M4) -> V3 {
    [m[3], m[7], m[11]]
}

pub fn chain_to(nodes: &[Node], joints: &BTreeSet<usize>, end: usize) -> Option<[usize; 3]> {
    let up = |i: usize| {
        let mut p = nodes[i].parent;
        while let Some(k) = p.filter(|&k| nodes[k].name.to_ascii_lowercase().contains("twist")) {
            p = nodes[k].parent;
        }
        p
    };
    let mid = up(end)?;
    let root = up(mid)?;
    (joints.contains(&mid) && joints.contains(&root)).then_some([root, mid, end])
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reach {
    pub miss: f64,
    pub pole: Option<V3>,
    pub reachable: bool,
}

pub struct ReachOptions {
    pub pole: Option<V3>,
    pub swivel_deg: f64,
    pub keep_end: bool,
}

fn turn(nodes: &[Node], pose: &mut Pose, g: &mut Vec<M4>, i: usize, dq: [f64; 4]) {
    let pq = nodes[i].parent.map_or([0.0, 0.0, 0.0, 1.0], |p| mat_q(&g[p]));
    let q = pose.get(&i).and_then(|o| o.q).unwrap_or(nodes[i].q);
    let next = qnorm(qmul(qmul(qconj(pq), qmul(dq, pq)), q));
    pose.entry(i).or_default().q = Some(next);
    *g = globals(nodes, pose);
}

pub fn solve_two_bone(nodes: &[Node], pose: &mut Pose, chain: [usize; 3], target: V3, opts: &ReachOptions) -> Reach {
    let mut g = globals(nodes, pose);
    let [r, m, e] = chain;
    let keep = opts.keep_end.then(|| mat_q(&g[e]));
    let (a_p, b_p, c_p) = (position(&g[r]), position(&g[m]), position(&g[e]));
    let (a, b) = (vlen(vsub(b_p, a_p)), vlen(vsub(c_p, b_p)));
    let to_t = vsub(target, a_p);
    let dist = vlen(to_t);
    if a < 1e-9 || b < 1e-9 || dist < 1e-9 {
        return Reach { miss: vlen(vsub(c_p, target)), pole: opts.pole, reachable: false };
    }
    let u = vscale(to_t, 1.0 / dist);
    let d = dist.max((a - b).abs() + 1e-6).min(a + b - 1e-6);
    let mut pole = opts.pole.unwrap_or_else(|| vsub(b_p, a_p));
    pole = vsub(pole, vscale(u, vdot(pole, u)));
    if vlen(pole) < 1e-9 {
        pole = perpendicular(u);
    }
    let v = vnorm(rotate_about(pole, u, opts.swivel_deg));
    let ca = ((a * a + d * d - b * b) / (2.0 * a * d)).clamp(-1.0, 1.0);
    let sa = (1.0 - ca * ca).sqrt();
    let bn = vadd(a_p, vadd(vscale(u, a * ca), vscale(v, a * sa)));
    turn(nodes, pose, &mut g, r, arc(vnorm(vsub(b_p, a_p)), vnorm(vsub(bn, a_p))));
    let b2 = position(&g[m]);
    let aim = vadd(a_p, vscale(u, d));
    let dq = arc(vnorm(vsub(position(&g[e]), b2)), vnorm(vsub(aim, b2)));
    turn(nodes, pose, &mut g, m, dq);
    if let Some(k) = keep {
        let now = mat_q(&g[e]);
        turn(nodes, pose, &mut g, e, qmul(k, qconj(now)));
    }
    Reach { miss: vlen(vsub(position(&g[e]), target)), pole: Some(pole), reachable: dist <= a + b && dist >= (a - b).abs() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm() -> Vec<Node> {
        let n = |name: &str, parent: Option<usize>, t: V3| Node { name: name.into(), parent, matrix: None, q: [0.0, 0.0, 0.0, 1.0], t, s: [1.0; 3] };
        vec![n("root", None, [0.0; 3]), n("upper", Some(0), [0.0, 1.0, 0.0]), n("lower", Some(1), [0.3, 0.0, 0.0]), n("twist", Some(2), [0.1, 0.0, 0.0]), n("hand", Some(3), [0.2, 0.0, 0.0])]
    }

    #[test]
    fn two_bone_reaches_a_point_inside_its_range_and_skips_twist_bones() {
        let nodes = arm();
        let joints: BTreeSet<usize> = [1, 2, 3, 4].into_iter().collect();
        let chain = chain_to(&nodes, &joints, 4).expect("a chain");
        assert_eq!(chain, [1, 2, 4]);
        let mut pose = Pose::new();
        let target = [0.25, 1.35, 0.1];
        let r = solve_two_bone(&nodes, &mut pose, chain, target, &ReachOptions { pole: None, swivel_deg: 0.0, keep_end: false });
        assert!(r.reachable);
        assert!(r.miss < 1e-9, "{r:?}");
        let g = globals(&nodes, &pose);
        assert!(vlen(vsub(position(&g[4]), target)) < 1e-9);
        let far = solve_two_bone(&nodes, &mut Pose::new(), chain, [5.0, 1.0, 0.0], &ReachOptions { pole: None, swivel_deg: 10.0, keep_end: true });
        assert!(!far.reachable && far.miss > 4.0);
    }

    #[test]
    fn inverse_undoes_a_turned_scaled_moved_matrix() {
        let m = mat4(qnorm([0.2, -0.4, 0.1, 0.9]), [0.3, -1.2, 2.0], [1.5, 0.5, 2.0]);
        let p = mul4(&m, &inv4(&m).expect("invertible"));
        for (k, x) in p.iter().enumerate() {
            assert!((x - IDENTITY[k]).abs() < 1e-12, "{k}: {x}");
        }
        assert!(inv4(&[0.0; 16]).is_none());
    }

    #[test]
    fn swivel_turns_the_elbow_about_the_reach_line() {
        let nodes = arm();
        let joints: BTreeSet<usize> = [1, 2, 4].into_iter().collect();
        let chain = [1, 2, 4];
        let target = [0.3, 1.3, 0.0];
        let mut a = Pose::new();
        let mut b = Pose::new();
        solve_two_bone(&nodes, &mut a, chain, target, &ReachOptions { pole: Some([0.0, 0.0, 1.0]), swivel_deg: 0.0, keep_end: false });
        solve_two_bone(&nodes, &mut b, chain, target, &ReachOptions { pole: Some([0.0, 0.0, 1.0]), swivel_deg: 90.0, keep_end: false });
        let (ga, gb) = (globals(&nodes, &a), globals(&nodes, &b));
        assert!(vlen(vsub(position(&ga[4]), target)) < 1e-9 && vlen(vsub(position(&gb[4]), target)) < 1e-9);
        assert!(vlen(vsub(position(&ga[2]), position(&gb[2]))) > 0.01);
        assert_eq!(chain_to(&nodes, &joints, 4), Some([1, 2, 4]));
    }
}
