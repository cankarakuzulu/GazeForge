use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::clip::{Clip, slerp};
use crate::rig::{Pose, Rig, globals, mat_q, position};

pub struct Tolerance {
    pub deg: f64,
    pub mm: f64,
}

impl Default for Tolerance {
    fn default() -> Self {
        Tolerance { deg: 0.5, mm: 2.0 }
    }
}

pub struct Reduced {
    pub clip: Value,
    pub before: usize,
    pub after: usize,
    pub tracks: BTreeMap<String, [usize; 2]>,
    pub skipped: Vec<String>,
}

fn angle_deg(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let d: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>().abs().min(1.0);
    2.0 * d.acos().to_degrees()
}

fn numbers<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let a = v.as_array().filter(|a| a.len() == N)?;
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64()?;
    }
    Some(out)
}

fn keep<T>(times: &[f64], values: &[T], tol: f64, lerp: impl Fn(&T, &T, f64) -> T, err: impl Fn(&T, &T) -> f64) -> Vec<bool> {
    let n = values.len();
    let mut kept = vec![false; n];
    if n == 0 {
        return kept;
    }
    kept[0] = true;
    kept[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let span = times[b] - times[a];
        let mut worst = (0.0f64, 0usize);
        for k in a + 1..b {
            let u = if span > 0.0 { (times[k] - times[a]) / span } else { 0.0 };
            let e = err(&lerp(&values[a], &values[b], u), &values[k]);
            if e > worst.0 {
                worst = (e, k);
            }
        }
        if worst.0 > tol {
            kept[worst.1] = true;
            stack.push((a, worst.1));
            stack.push((worst.1, b));
        }
    }
    kept
}

pub fn reduce(clip: &Value, tol: &Tolerance) -> Result<Reduced, String> {
    let mut out = clip.clone();
    let (mut before, mut after) = (0usize, 0usize);
    let mut tracks = BTreeMap::new();
    let mut skipped = Vec::new();
    for track in out["tracks"].as_array_mut().into_iter().flatten() {
        let id = crate::clip_edit::track_id(track);
        let Some(keys) = track["keys"].as_array() else { continue };
        let n = keys.len();
        before += n;
        let linear = keys.iter().all(|k| k["ease"].as_str().unwrap_or("linear") == "linear");
        let times: Option<Vec<f64>> = keys.iter().map(|k| k["t"].as_f64()).collect();
        let kept = match (track["kind"].as_str(), linear, times) {
            (Some("bone"), true, Some(times)) => {
                let qs: Option<Vec<[f64; 4]>> = keys.iter().map(|k| numbers::<4>(&k["q_local"])).collect();
                let qs = qs.ok_or(format!("{id}: a key has no q_local of 4 numbers"))?;
                Some(keep(&times, &qs, tol.deg, slerp, angle_deg))
            }
            (Some("move"), true, Some(times)) => {
                let ts: Option<Vec<[f64; 3]>> = keys.iter().map(|k| numbers::<3>(&k["t_local"])).collect();
                let ts = ts.ok_or(format!("{id}: a key has no t_local of 3 numbers"))?;
                let lerp = |a: &[f64; 3], b: &[f64; 3], u: f64| -> [f64; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u) };
                let err = |a: &[f64; 3], b: &[f64; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() * 1000.0;
                Some(keep(&times, &ts, tol.mm, lerp, err))
            }
            _ => None,
        };
        let Some(kept) = kept else {
            if matches!(track["kind"].as_str(), Some("bone" | "move")) {
                skipped.push(id);
            }
            after += n;
            continue;
        };
        let left: Vec<Value> = keys.iter().zip(&kept).filter(|(_, k)| **k).map(|(v, _)| v.clone()).collect();
        after += left.len();
        tracks.insert(id, [n, left.len()]);
        track["keys"] = json!(left);
    }
    Ok(Reduced { clip: out, before, after, tracks, skipped })
}

pub struct EndCheck {
    pub ends: Vec<String>,
    pub max_deg: f64,
    pub max_mm: f64,
    pub rounds: usize,
    pub keys_added: usize,
    pub unresolved: usize,
}

struct Kept {
    track: usize,
    node: usize,
    times: Vec<f64>,
    kept: Vec<bool>,
}

fn ends_world(rig: &Rig, clip: &Value, times: &[f64], ends: &[usize]) -> Result<Vec<Vec<([f64; 4], [f64; 3])>>, String> {
    let c = Clip::from_json(clip)?;
    times.iter().map(|&t| {
        let s = c.sample(t, Some(rig))?;
        let mut pose = Pose::new();
        for (name, q) in &s.rotations {
            if let Some(&i) = rig.names.get(name) {
                pose.entry(i).or_default().q = Some(*q);
            }
        }
        for (name, p) in &s.translations {
            if let Some(&i) = rig.names.get(name) {
                pose.entry(i).or_default().t = Some(*p);
            }
        }
        let g = globals(&rig.nodes, &pose);
        Ok(ends.iter().map(|&e| (mat_q(&g[e]), position(&g[e]))).collect())
    }).collect()
}

fn with_kept(clip: &Value, base: &Value, kept: &[Kept]) -> Value {
    let mut out = base.clone();
    let tracks = out["tracks"].as_array_mut().expect("tracks checked before");
    for k in kept {
        let keys = clip["tracks"][k.track]["keys"].as_array().expect("keys checked before");
        let left: Vec<Value> = keys.iter().zip(&k.kept).filter(|(_, x)| **x).map(|(v, _)| v.clone()).collect();
        tracks[k.track]["keys"] = json!(left);
    }
    out
}

fn add_near(k: &mut Kept, t: f64) -> bool {
    let n = k.times.len();
    let a = (0..n).rev().find(|&i| k.kept[i] && k.times[i] <= t + 1e-9);
    let b = (0..n).find(|&i| k.kept[i] && k.times[i] >= t - 1e-9);
    let (Some(a), Some(b)) = (a, b) else { return false };
    let best = (a + 1..b).filter(|&i| !k.kept[i]).min_by(|&i, &j| (k.times[i] - t).abs().total_cmp(&(k.times[j] - t).abs()));
    match best {
        Some(i) => {
            k.kept[i] = true;
            true
        }
        None => false,
    }
}

pub fn reduce_limb_ends(clip: &Value, tol: &Tolerance, rig: &Rig) -> Result<(Reduced, EndCheck), String> {
    let first = reduce(clip, tol)?;
    let mut kept: Vec<Kept> = Vec::new();
    let mut times: Vec<f64> = Vec::new();
    let mut animated = BTreeSet::new();
    for (ti, track) in clip["tracks"].as_array().into_iter().flatten().enumerate() {
        let id = crate::clip_edit::track_id(track);
        let Some(&[n, _]) = first.tracks.get(&id) else { continue };
        let Some(&node) = track["bone"].as_str().and_then(|b| rig.names.get(b)) else { continue };
        let keys = track["keys"].as_array().expect("reduce read these keys");
        let ts: Vec<f64> = keys.iter().map(|k| k["t"].as_f64().expect("reduce read these times")).collect();
        let left: Vec<f64> = first.clip["tracks"][ti]["keys"].as_array().expect("reduced keys").iter().map(|k| k["t"].as_f64().expect("time")).collect();
        let mark: Vec<bool> = ts.iter().map(|t| left.iter().any(|l| (l - t).abs() < 1e-12)).collect();
        debug_assert_eq!(ts.len(), n);
        times.extend(&ts);
        if track["kind"] == "bone" {
            animated.insert(node);
        }
        kept.push(Kept { track: ti, node, times: ts, kept: mark });
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut above = BTreeSet::new();
    for &a in &animated {
        let mut p = rig.nodes[a].parent;
        while let Some(i) = p {
            above.insert(i);
            p = rig.nodes[i].parent;
        }
    }
    let ends: Vec<usize> = animated.iter().copied().filter(|a| !above.contains(a)).collect();
    let chains: Vec<Vec<usize>> = ends.iter().map(|&e| {
        let mut path = BTreeSet::from([e]);
        let mut p = rig.nodes[e].parent;
        while let Some(i) = p {
            path.insert(i);
            p = rig.nodes[i].parent;
        }
        (0..kept.len()).filter(|&k| path.contains(&kept[k].node)).collect()
    }).collect();
    let truth = ends_world(rig, clip, &times, &ends)?;
    let (mut rounds, mut keys_added) = (0usize, 0usize);
    let unresolved;
    let (mut max_deg, mut max_mm);
    loop {
        rounds += 1;
        let now = ends_world(rig, &with_kept(clip, &first.clip, &kept), &times, &ends)?;
        let err: Vec<Vec<(f64, f64)>> = (0..times.len()).map(|f| (0..ends.len()).map(|e| {
            let (qa, pa) = truth[f][e];
            let (qb, pb) = now[f][e];
            (angle_deg(&qa, &qb), (0..3).map(|i| (pa[i] - pb[i]).powi(2)).sum::<f64>().sqrt() * 1000.0)
        }).collect()).collect();
        max_deg = err.iter().flatten().map(|e| e.0).fold(0.0, f64::max);
        max_mm = err.iter().flatten().map(|e| e.1).fold(0.0, f64::max);
        let over = |d: f64, m: f64| (d - tol.deg).max(0.0) / tol.deg.max(1e-9) + (m - tol.mm).max(0.0) / tol.mm.max(1e-9);
        let mut added = 0usize;
        let mut bad = 0usize;
        for e in 0..ends.len() {
            let mut f = 0;
            while f < times.len() {
                if over(err[f][e].0, err[f][e].1) <= 1e-12 {
                    f += 1;
                    continue;
                }
                let start = f;
                while f < times.len() && over(err[f][e].0, err[f][e].1) > 1e-12 {
                    f += 1;
                }
                bad += 1;
                let worst = (start..f).max_by(|&a, &b| over(err[a][e].0, err[a][e].1).total_cmp(&over(err[b][e].0, err[b][e].1))).expect("a run is never empty");
                for &k in &chains[e] {
                    if add_near(&mut kept[k], times[worst]) {
                        added += 1;
                    }
                }
            }
        }
        if bad == 0 || added == 0 || rounds >= 10_000 {
            unresolved = bad;
            break;
        }
        keys_added += added;
    }
    let out = with_kept(clip, &first.clip, &kept);
    let mut tracks = first.tracks.clone();
    let mut after = first.after;
    for k in &kept {
        let id = crate::clip_edit::track_id(&out["tracks"][k.track]);
        let n = k.kept.iter().filter(|x| **x).count();
        if let Some(c) = tracks.get_mut(&id) {
            after = after + n - c[1];
            c[1] = n;
        }
    }
    let names = ends.iter().map(|&e| rig.nodes[e].name.clone()).collect();
    Ok((Reduced { clip: out, before: first.before, after, tracks, skipped: first.skipped },
        EndCheck { ends: names, max_deg, max_mm, rounds, keys_added, unresolved }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis_q(deg: f64) -> [f64; 4] {
        let h = deg.to_radians() / 2.0;
        [h.sin(), 0.0, 0.0, h.cos()]
    }

    fn dense(fps: f64, n: usize, f: impl Fn(f64) -> f64) -> Value {
        let keys: Vec<Value> = (0..n).map(|k| {
            let t = k as f64 / fps;
            json!({"t": t, "q_local": axis_q(f(t)), "ease": "linear"})
        }).collect();
        let moves: Vec<Value> = (0..n).map(|k| {
            let t = k as f64 / fps;
            json!({"t": t, "t_local": [0.0, 0.9 + 0.1 * (t * 3.0).sin(), 0.0], "ease": "linear"})
        }).collect();
        json!({"format": crate::clip::FORMAT, "name": "c", "fps": fps, "length": (n - 1) as f64 / fps,
               "tracks": [{"kind": "bone", "bone": "arm", "keys": keys}, {"kind": "move", "bone": "hips", "keys": moves},
                          {"kind": "bone", "bone": "eased", "keys": [{"t": 0.0, "q_local": axis_q(0.0), "ease": "sin_in_out"}, {"t": 0.5, "q_local": axis_q(1.0), "ease": "sin_in_out"}]}],
               "events": []})
    }

    fn arm() -> Rig {
        let node = |name: &str, parent: Option<usize>, y: f64| crate::rig::Node { name: name.into(), parent, matrix: None, q: [0.0, 0.0, 0.0, 1.0], t: [0.0, y, 0.0], s: [1.0; 3] };
        let nodes = vec![node("upper", None, 0.0), node("fore", Some(0), 0.3), node("hand", Some(1), 0.25)];
        Rig { names: crate::rig::unique_names(&nodes), joints: BTreeSet::from([0, 1, 2]), nodes }
    }

    fn arm_clip() -> Value {
        let track = |bone: &str, phase: f64| {
            let keys: Vec<Value> = (0..61).map(|k| {
                let t = k as f64 / 30.0;
                json!({"t": t, "q_local": axis_q(30.0 * (t * 2.0 + phase).sin()), "ease": "linear"})
            }).collect();
            json!({"kind": "bone", "bone": bone, "keys": keys})
        };
        json!({"format": crate::clip::FORMAT, "name": "c", "fps": 30.0, "length": 2.0,
               "tracks": [track("upper", 0.0), track("fore", 0.0), track("hand", 0.0)], "events": []})
    }

    fn worst_hand_deg(a: &Value, b: &Value) -> f64 {
        let (a, b) = (Clip::from_json(a).unwrap(), Clip::from_json(b).unwrap());
        let world = |c: &Clip, t: f64| {
            let s = c.sample(t, None).unwrap();
            crate::rig::qmul(crate::rig::qmul(s.rotations["upper"], s.rotations["fore"]), s.rotations["hand"])
        };
        (0..61).map(|k| angle_deg(&world(&a, k as f64 / 30.0), &world(&b, k as f64 / 30.0))).fold(0.0, f64::max)
    }

    #[test]
    fn the_limb_end_mode_holds_the_tolerance_at_the_hand_where_the_per_bone_mode_adds_up() {
        let (rig, clip) = (arm(), arm_clip());
        let tol = Tolerance::default();
        let local = reduce(&clip, &tol).unwrap();
        assert!(worst_hand_deg(&clip, &local.clip) > tol.deg, "the per-bone mode must add up past the tolerance here");
        let (r, e) = reduce_limb_ends(&clip, &tol, &rig).unwrap();
        assert_eq!(e.ends, vec!["hand".to_string()]);
        assert_eq!(e.unresolved, 0);
        assert!(e.max_deg <= tol.deg + 1e-9 && e.max_mm <= tol.mm + 1e-9, "{} deg {} mm", e.max_deg, e.max_mm);
        assert!(worst_hand_deg(&clip, &r.clip) <= tol.deg + 1e-9, "{}", worst_hand_deg(&clip, &r.clip));
        assert!(r.after > local.after && r.after < r.before / 2, "{} {} {}", local.after, r.after, r.before);
        assert_eq!(r.after, r.tracks.values().map(|c| c[1]).sum::<usize>());
    }

    #[test]
    fn a_straight_turn_keeps_its_ends_and_a_curve_stays_within_the_tolerance_at_every_frame() {
        let line = reduce(&dense(30.0, 61, |t| 40.0 * t), &Tolerance::default()).unwrap();
        assert_eq!(line.tracks["bone/arm"], [61, 2]);
        let clip = dense(30.0, 61, |t| 30.0 * (t * 2.0).sin());
        let r = reduce(&clip, &Tolerance::default()).unwrap();
        let [n, kept] = r.tracks["bone/arm"];
        assert!(kept > 2 && kept < n / 2, "{kept} of {n}");
        assert_eq!(r.skipped, vec!["bone/eased".to_string()]);
        let (a, b) = (Clip::from_json(&clip).unwrap(), Clip::from_json(&r.clip).unwrap());
        for k in 0..61 {
            let t = k as f64 / 30.0;
            let (sa, sb) = (a.sample(t, None).unwrap(), b.sample(t, None).unwrap());
            assert!(angle_deg(&sa.rotations["arm"], &sb.rotations["arm"]) <= 0.5 + 1e-9, "frame {k}");
            let (pa, pb) = (sa.translations["hips"], sb.translations["hips"]);
            assert!((0..3).map(|i| (pa[i] - pb[i]).powi(2)).sum::<f64>().sqrt() <= 0.002 + 1e-12, "frame {k}");
        }
        let tight = reduce(&clip, &Tolerance { deg: 0.05, mm: 0.2 }).unwrap();
        assert!(tight.tracks["bone/arm"][1] > kept && tight.tracks["move/hips"][1] > r.tracks["move/hips"][1]);
    }
}
