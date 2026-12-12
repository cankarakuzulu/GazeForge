use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::clip::Clip;
use crate::rig::{Override, Pose, Rig, globals, mat_q, qconj, qmul, qnorm};

fn angle(a: [f64; 4], b: [f64; 4]) -> f64 {
    let d = qmul(qconj(qnorm(a)), qnorm(b));
    2.0 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().atan2(d[3].abs()).to_degrees()
}

fn stats(mut v: Vec<f64>) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(f64::total_cmp);
    let q = |p: f64| {
        let k = (v.len() - 1) as f64 * p;
        let (lo, hi) = (k.floor() as usize, k.ceil() as usize);
        v[lo] + (v[hi] - v[lo]) * (k - lo as f64)
    };
    json!({"median_deg": q(0.5), "p95_deg": q(0.95), "max_deg": v[v.len() - 1], "n": v.len()})
}

pub fn compare(a: &Clip, b: &Clip, rig: Option<&Rig>, only: Option<&BTreeSet<String>>) -> Result<Value, String> {
    let rest = |bone: &str| -> [f64; 4] {
        rig.and_then(|r| r.names.get(bone).map(|&i| match r.nodes[i].matrix {
            Some(m) => mat_q(&m),
            None => r.nodes[i].q,
        })).unwrap_or([0.0, 0.0, 0.0, 1.0])
    };
    let mut local: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut world: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut step: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut last_err: BTreeMap<String, [f64; 4]> = BTreeMap::new();
    let times = a.frame_times();
    for &t in &times {
        let (sa, sb) = (a.sample(t, rig)?, b.sample(t, rig)?);
        let bones: BTreeSet<&String> = sa.rotations.keys().chain(sb.rotations.keys()).filter(|n| only.is_none_or(|o| o.contains(*n))).collect();
        for bone in &bones {
            let qa = sa.rotations.get(*bone).copied().unwrap_or_else(|| rest(bone));
            let qb = sb.rotations.get(*bone).copied().unwrap_or_else(|| rest(bone));
            local.entry((*bone).clone()).or_default().push(angle(qa, qb));
            let err = qmul(qconj(qnorm(qa)), qnorm(qb));
            if let Some(prev) = last_err.insert((*bone).clone(), err) {
                step.entry((*bone).clone()).or_default().push(angle(prev, err));
            }
        }
        if let Some(r) = rig {
            let pose = |s: &crate::clip::Sample| -> Pose {
                s.rotations.iter().filter_map(|(n, q)| r.names.get(n).map(|&i| (i, Override { q: Some(*q), t: None }))).collect()
            };
            let (ga, gb) = (globals(&r.nodes, &pose(&sa)), globals(&r.nodes, &pose(&sb)));
            for bone in &bones {
                if let Some(&i) = r.names.get(*bone) {
                    world.entry((*bone).clone()).or_default().push(angle(mat_q(&ga[i]), mat_q(&gb[i])));
                }
            }
        }
    }
    let all_local: Vec<f64> = local.values().flatten().copied().collect();
    let all_world: Vec<f64> = world.values().flatten().copied().collect();
    let all_step: Vec<f64> = step.values().flatten().copied().collect();
    let bones: BTreeMap<&String, Value> = local.iter().map(|(n, v)| (n, json!({"local": stats(v.clone()), "world": world.get(n).map(|w| stats(w.clone())),
                                                                              "step": step.get(n).map(|s| stats(s.clone()))}))).collect();
    Ok(json!({"frames": times.len(), "local": stats(all_local), "world": if rig.is_some() { stats(all_world) } else { Value::Null }, "step": stats(all_step), "bones": bones}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(deg: f64) -> Clip {
        let h = deg.to_radians() / 2.0;
        Clip::from_json(&json!({"format": "gazeforge-anim/1", "name": "c", "fps": 10, "length": 1.0, "tracks": [
            {"kind": "bone", "bone": "a", "keys": [{"t": 0.0, "q_local": [0.0, 0.0, 0.0, 1.0], "ease": "linear"}, {"t": 1.0, "q_local": [h.sin(), 0.0, 0.0, h.cos()], "ease": "linear"}]}
        ], "events": []})).unwrap()
    }

    #[test]
    fn a_clip_against_itself_is_zero_and_a_turned_end_key_grows_to_its_angle() {
        let same = compare(&clip(40.0), &clip(40.0), None, None).unwrap();
        assert!(same["local"]["max_deg"].as_f64().unwrap() < 1e-9);
        let off = compare(&clip(40.0), &clip(60.0), None, None).unwrap();
        assert!((off["bones"]["a"]["local"]["max_deg"].as_f64().unwrap() - 20.0).abs() < 1e-6);
        assert_eq!(off["frames"], 11);
        assert!((off["local"]["median_deg"].as_f64().unwrap() - 10.0).abs() < 1e-6);
        assert!((off["step"]["median_deg"].as_f64().unwrap() - 2.0).abs() < 1e-6);
        assert!(same["step"]["max_deg"].as_f64().unwrap() < 1e-9);
    }
}
