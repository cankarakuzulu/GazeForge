use serde_json::{Value, json};

pub type V3 = [f64; 3];
pub type B3 = [[f64; 3]; 3];

#[derive(Clone, Debug)]
pub struct Constants {
    pub dt: f64,
    pub iterations: usize,
    pub damping: f64,
    pub point_radius: f64,
    pub fallback: V3,
    pub friction_static: f64,
    pub friction_kinetic: f64,
}

#[derive(Clone, Debug)]
pub struct Capsule {
    pub name: String,
    pub a: V3,
    pub b: V3,
    pub radius: f64,
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

impl Constants {
    pub fn read(v: &Value) -> Result<Constants, String> {
        let f = |k: &str| v[k].as_f64().ok_or_else(|| format!("solver.{k} is missing"));
        let fb = v["fallback"].as_array().filter(|a| a.len() == 3).ok_or("solver.fallback must be three numbers")?;
        Ok(Constants {
            dt: f("dt")?,
            iterations: v["iterations"].as_u64().ok_or("solver.iterations is missing")? as usize,
            damping: f("damping")?,
            point_radius: f("point_radius")?,
            fallback: std::array::from_fn(|i| fb[i].as_f64().unwrap_or(0.0)),
            friction_static: f("friction_static")?,
            friction_kinetic: f("friction_kinetic")?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({"dt": self.dt, "iterations": self.iterations, "damping": self.damping, "point_radius": self.point_radius, "fallback": self.fallback,
               "friction_static": self.friction_static, "friction_kinetic": self.friction_kinetic})
    }
}

pub fn push(mut x: V3, prev: V3, capsules: &[Capsule], c: &Constants) -> V3 {
    for cap in capsules {
        let ab = sub(cap.b, cap.a);
        let t = (dot(sub(x, cap.a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
        let k = add(cap.a, mul(ab, t));
        let e = sub(x, k);
        let l = norm(e);
        let r = cap.radius + c.point_radius;
        if l < r {
            let n = if l >= 1e-12 { mul(e, 1.0 / l) } else { c.fallback };
            let depth = r - l;
            let mut y = add(k, mul(n, r));
            let m = sub(y, prev);
            let t = sub(m, mul(n, dot(m, n)));
            let tl = norm(t);
            if tl < c.friction_static * depth {
                y = sub(y, t);
            } else if tl > 0.0 {
                y = sub(y, mul(t, (c.friction_kinetic * depth / tl).min(1.0)));
            }
            x = y;
        }
    }
    x
}

#[derive(Clone, Debug)]
pub struct Chain {
    pub p: Vec<V3>,
    pub q: Vec<V3>,
    pub lengths: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct Link {
    pub a: (usize, usize),
    pub b: (usize, usize),
    pub length: f64,
}

fn pair(x: V3, y: V3, rest: f64) -> Option<(V3, V3)> {
    let e = sub(y, x);
    let l = norm(e);
    if l < 1e-12 {
        return None;
    }
    let k = (l - rest) / l;
    Some((add(x, mul(e, k / 2.0)), sub(y, mul(e, k / 2.0))))
}

pub fn step(chains: &mut [Chain], links: &[Link], capsules: &[Capsule], acc: V3, c: &Constants) {
    let dt2 = c.dt * c.dt;
    for ch in chains.iter_mut() {
        for i in 1..ch.p.len() {
            let v = sub(ch.p[i], ch.q[i]);
            ch.q[i] = ch.p[i];
            ch.p[i] = add(add(ch.p[i], mul(v, 1.0 - c.damping)), mul(acc, dt2));
        }
    }
    for _ in 0..c.iterations {
        for ch in chains.iter_mut() {
            for s in 0..ch.p.len() - 1 {
                if s == 0 {
                    let e = sub(ch.p[1], ch.p[0]);
                    let l = norm(e);
                    if l >= 1e-12 {
                        ch.p[1] = sub(ch.p[1], mul(e, (l - ch.lengths[0]) / l));
                    }
                } else if let Some((x, y)) = pair(ch.p[s], ch.p[s + 1], ch.lengths[s]) {
                    ch.p[s] = x;
                    ch.p[s + 1] = y;
                }
            }
        }
        for ln in links {
            if let Some((x, y)) = pair(chains[ln.a.0].p[ln.a.1], chains[ln.b.0].p[ln.b.1], ln.length) {
                chains[ln.a.0].p[ln.a.1] = x;
                chains[ln.b.0].p[ln.b.1] = y;
            }
        }
        for ch in chains.iter_mut() {
            for i in 1..ch.p.len() {
                ch.p[i] = push(ch.p[i], ch.q[i], capsules, c);
            }
        }
    }
}

pub fn arc(a: V3, b: V3, rest_x: V3) -> B3 {
    let c = dot(a, b);
    let id = |i: usize, j: usize| if i == j { 1.0 } else { 0.0 };
    if c < -1.0 + 1e-9 {
        return std::array::from_fn(|i| std::array::from_fn(|j| 2.0 * rest_x[i] * rest_x[j] - id(i, j)));
    }
    let w = cross(a, b);
    let m = [[0.0, -w[2], w[1]], [w[2], 0.0, -w[0]], [-w[1], w[0], 0.0]];
    let m2: B3 = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| m[i][k] * m[k][j]).sum()));
    std::array::from_fn(|i| std::array::from_fn(|j| id(i, j) + m[i][j] + m2[i][j] / (1.0 + c)))
}

pub fn bone_bases(rest_points: &[V3], rest_bases: &[B3], points: &[V3]) -> Vec<B3> {
    (0..points.len() - 1)
        .map(|j| {
            let a = sub(rest_points[j + 1], rest_points[j]);
            let b = sub(points[j + 1], points[j]);
            let r = arc(mul(a, 1.0 / norm(a)), mul(b, 1.0 / norm(b)), [rest_bases[j][0][0], rest_bases[j][1][0], rest_bases[j][2][0]]);
            std::array::from_fn(|i| std::array::from_fn(|m| (0..3).map(|k| r[i][k] * rest_bases[j][k][m]).sum()))
        })
        .collect()
}

pub fn basis_from(d: V3, side: V3) -> B3 {
    let y = mul(d, 1.0 / norm(d));
    let x = sub(side, mul(y, dot(side, y)));
    let x = mul(x, 1.0 / norm(x));
    let z = cross(x, y);
    std::array::from_fn(|i| [x[i], y[i], z[i]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v3(v: &Value) -> V3 {
        std::array::from_fn(|i| v[i].as_f64().unwrap())
    }
    fn pts(v: &Value) -> Vec<V3> {
        v.as_array().unwrap().iter().map(v3).collect()
    }
    fn b3(v: &Value) -> B3 {
        std::array::from_fn(|i| v3(&v[i]))
    }

    fn rig(v: &Value) -> (Vec<String>, Vec<Chain>, Vec<Link>, Vec<Capsule>) {
        let caps = v["capsules"].as_array().unwrap().iter()
            .map(|x| Capsule { name: x["name"].as_str().unwrap().into(), a: v3(&x["a"]), b: v3(&x["b"]), radius: x["radius"].as_f64().unwrap() }).collect();
        let names = v["start"].as_array().unwrap().iter().map(|ch| ch["name"].as_str().unwrap().to_string()).collect();
        let chains = v["start"].as_array().unwrap().iter().map(|ch| {
            let p = pts(&ch["p"]);
            Chain { q: p.clone(), p, lengths: ch["lengths"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect() }
        }).collect();
        let at = |x: &Value| (x[0].as_u64().unwrap() as usize, x[1].as_u64().unwrap() as usize);
        let links = v["links"].as_array().unwrap().iter().map(|l| Link { a: at(&l["a"]), b: at(&l["b"]), length: l["length"].as_f64().unwrap() }).collect();
        (names, chains, links, caps)
    }

    fn run(v: &Value, c: &Constants) -> f64 {
        let (names, mut chains, links, caps) = rig(v);
        let mut worst = 0.0f64;
        let mut close = |a: V3, b: V3| {
            for i in 0..3 {
                worst = worst.max((a[i] - b[i]).abs());
            }
        };
        for p in v["pushes"].as_array().unwrap() {
            close(push(v3(&p["point"]), v3(&p["prev"]), &caps, c), v3(&p["out"]));
        }
        for s in v["steps"].as_array().unwrap() {
            for (name, ch) in names.iter().zip(chains.iter_mut()) {
                ch.p[0] = v3(&s["roots"][name.as_str()]);
            }
            step(&mut chains, &links, &caps, v3(&s["acc"]), c);
            for (name, ch) in names.iter().zip(&chains) {
                for (a, b) in ch.p.iter().zip(pts(&s["after"][name.as_str()])) {
                    close(*a, b);
                }
            }
        }
        for b in v["bones"].as_array().unwrap() {
            let rest_b: Vec<B3> = b["rest_bases"].as_array().unwrap().iter().map(b3).collect();
            let got = bone_bases(&pts(&b["rest_points"]), &rest_b, &pts(&b["points"]));
            for (g, w) in got.iter().zip(b["bases"].as_array().unwrap()) {
                let w = b3(w);
                for i in 0..3 {
                    close(g[i], w[i]);
                }
            }
        }
        worst
    }

    #[test]
    fn the_rust_port_matches_the_reference_vector() {
        let v: Value = serde_json::from_str(include_str!("flap_chain_vector.json")).unwrap();
        assert_eq!(v["steps"].as_array().unwrap().len(), 30);
        assert_eq!(v["links"].as_array().unwrap().len(), 3);
        let tol = v["tolerance_m"].as_f64().unwrap();
        let worst = run(&v, &Constants::read(&v["constants"]).unwrap());
        assert!(worst <= tol, "the port is {worst:.3e} m off the reference (tolerance {tol:.0e})");
    }

    #[test]
    fn a_changed_constant_misses_the_vector() {
        let v: Value = serde_json::from_str(include_str!("flap_chain_vector.json")).unwrap();
        let tol = v["tolerance_m"].as_f64().unwrap();
        let base = Constants::read(&v["constants"]).unwrap();
        for (what, c) in [("damping", Constants { damping: base.damping + 0.01, ..base.clone() }),
                          ("static friction", Constants { friction_static: base.friction_static * 0.5, ..base.clone() }),
                          ("iterations", Constants { iterations: base.iterations + 1, ..base.clone() })] {
            let worst = run(&v, &c);
            assert!(worst > 100.0 * tol, "a changed {what} still matches the vector ({worst:.3e})");
        }
        let mut no_links = v.clone();
        no_links["links"] = json!([]);
        assert!(run(&no_links, &base) > 100.0 * tol, "dropping the links still matches the vector");
    }
}
