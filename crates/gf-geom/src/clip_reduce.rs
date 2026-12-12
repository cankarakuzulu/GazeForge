use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::clip::slerp;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::Clip;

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
