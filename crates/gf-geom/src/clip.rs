use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

use serde_json::{Map, Value, json};

use crate::rig::{self, Rig};

pub const FORMAT: &str = "gazeforge-anim/1";
pub const EASES: [&str; 15] = [
    "step", "linear", "sin_in", "sin_out", "sin_in_out", "exp_in", "exp_out", "exp_in_out", "bounce_in", "bounce_out",
    "bounce_in_out", "elastic_in", "elastic_out", "elastic_in_out", "cubic",
];
pub const TAKE_FORMAT: &str = "gazeforge.clip/1";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Step,
    Linear,
    SinIn,
    SinOut,
    SinInOut,
    ExpIn,
    ExpOut,
    ExpInOut,
    BounceIn,
    BounceOut,
    BounceInOut,
    ElasticIn,
    ElasticOut,
    ElasticInOut,
    Cubic([f64; 4]),
}

fn bounce_out(u: f64) -> f64 {
    let (n, d) = (7.5625, 2.75);
    if u < 1.0 / d {
        n * u * u
    } else if u < 2.0 / d {
        let v = u - 1.5 / d;
        n * v * v + 0.75
    } else if u < 2.5 / d {
        let v = u - 2.25 / d;
        n * v * v + 0.9375
    } else {
        let v = u - 2.625 / d;
        n * v * v + 0.984375
    }
}

fn bezier(a: f64, b: f64, s: f64) -> f64 {
    let r = 1.0 - s;
    3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
}

fn bezier_slope(a: f64, b: f64, s: f64) -> f64 {
    let r = 1.0 - s;
    3.0 * r * r * a + 6.0 * r * s * (b - a) + 3.0 * s * s * (1.0 - b)
}

fn cubic(h: [f64; 4], u: f64) -> f64 {
    let [x1, y1, x2, y2] = h;
    let mut s = u;
    for _ in 0..8 {
        let err = bezier(x1, x2, s) - u;
        if err.abs() < 1e-12 {
            return bezier(y1, y2, s);
        }
        let d = bezier_slope(x1, x2, s);
        if d.abs() < 1e-9 {
            break;
        }
        s = (s - err / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    s = u;
    for _ in 0..80 {
        let x = bezier(x1, x2, s);
        if (x - u).abs() < 1e-13 {
            break;
        }
        if x < u {
            lo = s;
        } else {
            hi = s;
        }
        s = 0.5 * (lo + hi);
    }
    bezier(y1, y2, s)
}

impl Ease {
    pub fn parse(key: &Value, what: &str) -> Result<Ease, String> {
        let name = match &key["ease"] {
            Value::Null => "linear",
            Value::String(s) => s.as_str(),
            other => return Err(format!("{what}: ease is not a name ({other})")),
        };
        Ok(match name {
            "step" => Ease::Step,
            "linear" => Ease::Linear,
            "sin_in" => Ease::SinIn,
            "sin_out" => Ease::SinOut,
            "sin_in_out" => Ease::SinInOut,
            "exp_in" => Ease::ExpIn,
            "exp_out" => Ease::ExpOut,
            "exp_in_out" => Ease::ExpInOut,
            "bounce_in" => Ease::BounceIn,
            "bounce_out" => Ease::BounceOut,
            "bounce_in_out" => Ease::BounceInOut,
            "elastic_in" => Ease::ElasticIn,
            "elastic_out" => Ease::ElasticOut,
            "elastic_in_out" => Ease::ElasticInOut,
            "cubic" => {
                let h = numbers::<4>(&key["handles"], &format!("{what}: handles of a cubic ease"))?;
                if !(0.0..=1.0).contains(&h[0]) || !(0.0..=1.0).contains(&h[2]) {
                    return Err(format!("{what}: the time values of the cubic handles (first and third) must lie in 0..1"));
                }
                Ease::Cubic(h)
            }
            other => return Err(format!("{what}: unknown ease {other} (known: {})", EASES.join(", "))),
        })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Ease::Step => "step",
            Ease::Linear => "linear",
            Ease::SinIn => "sin_in",
            Ease::SinOut => "sin_out",
            Ease::SinInOut => "sin_in_out",
            Ease::ExpIn => "exp_in",
            Ease::ExpOut => "exp_out",
            Ease::ExpInOut => "exp_in_out",
            Ease::BounceIn => "bounce_in",
            Ease::BounceOut => "bounce_out",
            Ease::BounceInOut => "bounce_in_out",
            Ease::ElasticIn => "elastic_in",
            Ease::ElasticOut => "elastic_out",
            Ease::ElasticInOut => "elastic_in_out",
            Ease::Cubic(_) => "cubic",
        }
    }

    pub fn apply(&self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        let (c4, c5) = (2.0 * PI / 3.0, 2.0 * PI / 4.5);
        match *self {
            Ease::Step => {
                if u >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Ease::Linear => u,
            Ease::SinIn => 1.0 - (u * PI / 2.0).cos(),
            Ease::SinOut => (u * PI / 2.0).sin(),
            Ease::SinInOut => -((PI * u).cos() - 1.0) / 2.0,
            Ease::ExpIn => {
                if u == 0.0 {
                    0.0
                } else {
                    2f64.powf(10.0 * u - 10.0)
                }
            }
            Ease::ExpOut => {
                if u == 1.0 {
                    1.0
                } else {
                    1.0 - 2f64.powf(-10.0 * u)
                }
            }
            Ease::ExpInOut => {
                if u == 0.0 || u == 1.0 {
                    u
                } else if u < 0.5 {
                    2f64.powf(20.0 * u - 10.0) / 2.0
                } else {
                    (2.0 - 2f64.powf(-20.0 * u + 10.0)) / 2.0
                }
            }
            Ease::BounceIn => 1.0 - bounce_out(1.0 - u),
            Ease::BounceOut => bounce_out(u),
            Ease::BounceInOut => {
                if u < 0.5 {
                    (1.0 - bounce_out(1.0 - 2.0 * u)) / 2.0
                } else {
                    (1.0 + bounce_out(2.0 * u - 1.0)) / 2.0
                }
            }
            Ease::ElasticIn => {
                if u == 0.0 || u == 1.0 {
                    u
                } else {
                    -(2f64.powf(10.0 * u - 10.0)) * ((u * 10.0 - 10.75) * c4).sin()
                }
            }
            Ease::ElasticOut => {
                if u == 0.0 || u == 1.0 {
                    u
                } else {
                    2f64.powf(-10.0 * u) * ((u * 10.0 - 0.75) * c4).sin() + 1.0
                }
            }
            Ease::ElasticInOut => {
                if u == 0.0 || u == 1.0 {
                    u
                } else if u < 0.5 {
                    -(2f64.powf(20.0 * u - 10.0) * ((20.0 * u - 11.125) * c5).sin()) / 2.0
                } else {
                    2f64.powf(-20.0 * u + 10.0) * ((20.0 * u - 11.125) * c5).sin() / 2.0 + 1.0
                }
            }
            Ease::Cubic(h) => {
                if u == 0.0 || u == 1.0 {
                    u
                } else {
                    cubic(h, u)
                }
            }
        }
    }

    fn to_json(self, key: &mut Map<String, Value>) {
        key.insert("ease".into(), json!(self.name()));
        if let Ease::Cubic(h) = self {
            key.insert("handles".into(), json!(h));
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Key<T> {
    pub t: f64,
    pub v: T,
    pub ease: Ease,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Track {
    Rotate { bone: String, keys: Vec<Key<[f64; 4]>> },
    Move { bone: String, keys: Vec<Key<[f64; 3]>> },
    Weight { mesh: String, target: String, keys: Vec<Key<f64>> },
    Number { name: String, keys: Vec<Key<f64>> },
    Reach { end: String, keep_end: bool, keys: Vec<Key<ReachKey>> },
    Face { clip: String, start: f64, take: Take },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    pub times: Vec<f64>,
    pub names: Vec<String>,
    pub weights: Vec<Vec<f64>>,
    pub head: Option<Vec<[f64; 4]>>,
    pub neck_share: f64,
    pub source: Value,
}

impl Take {
    pub fn from_json(v: &Value, what: &str) -> Result<Take, String> {
        if v["format"].as_str() != Some(TAKE_FORMAT) {
            return Err(format!("{what}: the take has \"format\": \"{TAKE_FORMAT}\" (found {})", v["format"]));
        }
        let times: Vec<f64> = v["times"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().map(Value::as_f64).collect::<Option<_>>()
            .filter(|t: &Vec<f64>| !t.is_empty() && t.iter().all(|x| x.is_finite()) && t.windows(2).all(|w| w[1] > w[0]))
            .ok_or_else(|| format!("{what}: the take's times are not increasing finite numbers"))?;
        let names: Vec<String> = v["names"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().map(|n| n.as_str().filter(|s| !s.is_empty()).map(str::to_string))
            .collect::<Option<_>>().filter(|n: &Vec<String>| !n.is_empty()).ok_or_else(|| format!("{what}: the take's names are not a list of names"))?;
        if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
            return Err(format!("{what}: the take names a target twice"));
        }
        let rows = v["weights"].as_array().filter(|r| r.len() == times.len()).ok_or_else(|| format!("{what}: the take has not one weight row per time"))?;
        let mut weights = Vec::with_capacity(rows.len());
        for (f, row) in rows.iter().enumerate() {
            let r: Vec<f64> = row.as_array().filter(|r| r.len() == names.len()).and_then(|r| r.iter().map(|x| x.as_f64().filter(|x| x.is_finite())).collect())
                .ok_or_else(|| format!("{what}: weight row {f} is not one finite number per name"))?;
            weights.push(r);
        }
        let (head, neck_share) = match &v["head"] {
            Value::Null => (None, 0.0),
            h => {
                let qs = h["rotation_xyzw"].as_array().filter(|r| r.len() == times.len()).ok_or_else(|| format!("{what}: the take's head has not one rotation per time"))?;
                let qs = qs.iter().enumerate().map(|(f, q)| unit_quat(numbers::<4>(q, &format!("{what}: head rotation {f}"))?, what)).collect::<Result<Vec<_>, _>>()?;
                let share = h["neck_share"].as_f64().unwrap_or(0.0);
                if !(0.0..=1.0).contains(&share) {
                    return Err(format!("{what}: the take's neck_share is not in [0, 1]"));
                }
                (Some(qs), share)
            }
        };
        Ok(Take { times, names, weights, head, neck_share, source: v.clone() })
    }

    pub fn duration(&self) -> f64 {
        self.times[self.times.len() - 1] - self.times[0]
    }

    fn frame(&self, u: f64) -> Option<(usize, usize, f64)> {
        let n = self.times.len();
        if u < self.times[0] - 1e-9 || u > self.times[n - 1] + 1e-9 {
            return None;
        }
        if n == 1 {
            return Some((0, 0, 0.0));
        }
        let j = self.times.partition_point(|x| *x <= u).clamp(1, n - 1);
        let i = j - 1;
        Some((i, j, ((u - self.times[i]) / (self.times[j] - self.times[i])).clamp(0.0, 1.0)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Point([f64; 3]),
    Bone { bone: String, offset: [f64; 3] },
    Lock,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReachKey {
    pub target: Target,
    pub swivel: f64,
    pub weight: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub t: f64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub fps: f64,
    pub length: f64,
    pub tracks: Vec<Track>,
    pub events: Vec<Event>,
    pub character: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub rotations: BTreeMap<String, [f64; 4]>,
    pub translations: BTreeMap<String, [f64; 3]>,
    pub weights: BTreeMap<(String, String), f64>,
    pub values: BTreeMap<String, f64>,
    pub face: BTreeMap<String, f64>,
}

fn numbers<const N: usize>(v: &Value, what: &str) -> Result<[f64; N], String> {
    let a = v.as_array().filter(|a| a.len() == N).ok_or_else(|| format!("{what} is not {N} numbers"))?;
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{what} holds a value that is not a finite number"))?;
    }
    Ok(out)
}

fn text(v: &Value, key: &str, what: &str) -> Result<String, String> {
    v[key].as_str().filter(|s| !s.is_empty()).map(str::to_string).ok_or_else(|| format!("{what} has no \"{key}\" name"))
}

fn unit_quat(q: [f64; 4], what: &str) -> Result<[f64; 4], String> {
    let n = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    if (n - 1.0).abs() > 1e-3 {
        return Err(format!("{what}: q_local has length {n:.6}, not 1"));
    }
    if (n - 1.0).abs() < 1e-12 {
        return Ok(q);
    }
    Ok(q.map(|x| x / n))
}

fn reach_key(k: &Value, w: &str) -> Result<ReachKey, String> {
    let tv = &k["target"];
    let fields = tv.as_object().map_or(0, Map::len);
    let target = if tv.get("lock").is_some() {
        if tv["lock"] != json!(true) || fields != 1 {
            return Err(format!("{w}: a lock target is {{\"lock\": true}} and nothing else"));
        }
        Target::Lock
    } else if let Some(p) = tv.get("point") {
        Target::Point(numbers::<3>(p, &format!("{w}: target point"))?)
    } else if tv.get("bone").is_some() {
        let offset = match tv.get("offset") {
            Some(o) => numbers::<3>(o, &format!("{w}: target offset"))?,
            None => [0.0; 3],
        };
        Target::Bone { bone: text(tv, "bone", &format!("{w}: target"))?, offset }
    } else {
        return Err(format!("{w}: target is {{\"point\": [x, y, z]}}, {{\"bone\": NAME, \"offset\": [x, y, z]}} or {{\"lock\": true}}"));
    };
    let number = |key: &str, default: f64| match k.get(key) {
        None => Ok(default),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{w}: {key} is not a finite number")),
    };
    let swivel = number("swivel", 0.0)?;
    let weight = number("weight", 1.0)?;
    if !(0.0..=1.0).contains(&weight) {
        return Err(format!("{w}: weight {weight} lies outside 0..1"));
    }
    Ok(ReachKey { target, swivel, weight })
}

fn keys<T>(track: &Value, what: &str, length: f64, read: impl Fn(&Value, &str) -> Result<T, String>) -> Result<Vec<Key<T>>, String> {
    let list = track["keys"].as_array().filter(|k| !k.is_empty()).ok_or_else(|| format!("{what} has no keys"))?;
    let mut out: Vec<Key<T>> = Vec::with_capacity(list.len());
    for (i, k) in list.iter().enumerate() {
        let kw = format!("{what}, key {i}");
        let t = k["t"].as_f64().filter(|t| t.is_finite()).ok_or_else(|| format!("{kw} has no time t"))?;
        if t < 0.0 || t > length + 1e-9 {
            return Err(format!("{kw}: t {t} lies outside the clip (0..{length})"));
        }
        if let Some(prev) = out.last()
            && t <= prev.t
        {
            return Err(format!("{kw}: t {t} is not later than the key before it ({})", prev.t));
        }
        out.push(Key { t, v: read(k, &kw)?, ease: Ease::parse(k, &kw)? });
    }
    Ok(out)
}

impl Clip {
    pub fn from_json(v: &Value) -> Result<Clip, String> {
        if v["format"].as_str() != Some(FORMAT) {
            return Err(format!("a clip file has \"format\": \"{FORMAT}\" (found {})", v["format"]));
        }
        let name = text(v, "name", "the clip")?;
        let fps = v["fps"].as_f64().filter(|f| f.is_finite() && *f > 0.0 && *f <= 1000.0).ok_or("the clip's fps is not a number in (0, 1000]")?;
        let length = v["length"].as_f64().filter(|l| l.is_finite() && *l > 0.0).ok_or("the clip's length (seconds) is not a positive number")?;
        let mut tracks = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (i, t) in v["tracks"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
            let kind = t["kind"].as_str().unwrap_or_default();
            let what = format!("track {i} ({kind})");
            let track = match kind {
                "bone" => {
                    let bone = text(t, "bone", &what)?;
                    Track::Rotate { keys: keys(t, &what, length, |k, w| unit_quat(numbers::<4>(&k["q_local"], &format!("{w}: q_local"))?, w))?, bone }
                }
                "move" => {
                    let bone = text(t, "bone", &what)?;
                    Track::Move { keys: keys(t, &what, length, |k, w| numbers::<3>(&k["t_local"], &format!("{w}: t_local")))?, bone }
                }
                "weight" => {
                    let (mesh, target) = (text(t, "mesh", &what)?, text(t, "target", &what)?);
                    Track::Weight { keys: keys(t, &what, length, |k, w| k["v"].as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{w} has no value v")))?, mesh, target }
                }
                "value" => {
                    let name = text(t, "name", &what)?;
                    Track::Number { keys: keys(t, &what, length, |k, w| k["v"].as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{w} has no value v")))?, name }
                }
                "reach" => {
                    let end = text(t, "chain_end", &what)?;
                    let keep_end = match t.get("keep_end") {
                        None => false,
                        Some(v) => v.as_bool().ok_or_else(|| format!("{what}: keep_end is true or false"))?,
                    };
                    Track::Reach { keys: keys(t, &what, length, reach_key)?, end, keep_end }
                }
                "face" => {
                    let clip = text(t, "clip", &what)?;
                    let start = t["start"].as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{what}: start (seconds) is not a number"))?;
                    Track::Face { take: Take::from_json(&t["take"], &what)?, clip, start }
                }
                other => return Err(format!("track {i}: unknown kind {other:?} (known: bone, move, weight, value, reach, face)")),
            };
            let id = match &track {
                Track::Rotate { bone, .. } => format!("bone/{bone}"),
                Track::Move { bone, .. } => format!("move/{bone}"),
                Track::Weight { mesh, target, .. } => format!("weight/{mesh}/{target}"),
                Track::Number { name, .. } => format!("value/{name}"),
                Track::Reach { end, .. } => format!("reach/{end}"),
                Track::Face { .. } => "face".to_string(),
            };
            if !seen.insert(id.clone()) {
                return Err(format!("{what}: a second track for {id}"));
            }
            tracks.push(track);
        }
        let mut events = Vec::new();
        for (i, e) in v["events"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
            let t = e["t"].as_f64().filter(|t| t.is_finite() && *t >= 0.0 && *t <= length + 1e-9).ok_or_else(|| format!("event {i} has no time t inside the clip"))?;
            events.push(Event { t, name: text(e, "name", &format!("event {i}"))? });
        }
        Ok(Clip { name, fps, length, tracks, events, character: v["character"].clone() })
    }

    pub fn to_json(&self) -> Value {
        fn kf<T>(keys: &[Key<T>], fill: impl Fn(&T, &mut Map<String, Value>)) -> Value {
            Value::Array(keys.iter().map(|k| {
                let mut m = Map::new();
                m.insert("t".into(), json!(k.t));
                fill(&k.v, &mut m);
                k.ease.to_json(&mut m);
                Value::Object(m)
            }).collect())
        }
        fn ks<T>(keys: &[Key<T>], field: &str, val: impl Fn(&T) -> Value) -> Value {
            kf(keys, |v, m| {
                m.insert(field.into(), val(v));
            })
        }
        fn reach(r: &ReachKey, m: &mut Map<String, Value>) {
            let target = match &r.target {
                Target::Point(p) => json!({"point": p}),
                Target::Bone { bone, offset } => json!({"bone": bone, "offset": offset}),
                Target::Lock => json!({"lock": true}),
            };
            m.insert("target".into(), target);
            m.insert("swivel".into(), json!(r.swivel));
            m.insert("weight".into(), json!(r.weight));
        }
        let tracks: Vec<Value> = self.tracks.iter().map(|t| match t {
            Track::Rotate { bone, keys } => json!({"kind": "bone", "bone": bone, "keys": ks(keys, "q_local", |q| json!(q))}),
            Track::Move { bone, keys } => json!({"kind": "move", "bone": bone, "keys": ks(keys, "t_local", |p| json!(p))}),
            Track::Weight { mesh, target, keys } => json!({"kind": "weight", "mesh": mesh, "target": target, "keys": ks(keys, "v", |x| json!(x))}),
            Track::Number { name, keys } => json!({"kind": "value", "name": name, "keys": ks(keys, "v", |x| json!(x))}),
            Track::Reach { end, keep_end, keys } => {
                let mut v = json!({"kind": "reach", "chain_end": end, "keys": kf(keys, reach)});
                if *keep_end {
                    v["keep_end"] = json!(true);
                }
                v
            }
            Track::Face { clip, start, take } => json!({"kind": "face", "clip": clip, "start": start, "take": take.source}),
        }).collect();
        let mut v = json!({"format": FORMAT, "name": self.name, "fps": self.fps, "length": self.length, "tracks": tracks,
                           "events": self.events.iter().map(|e| json!({"t": e.t, "name": e.name})).collect::<Vec<_>>()});
        if !self.character.is_null() {
            v["character"] = self.character.clone();
        }
        v
    }

    pub fn frame_times(&self) -> Vec<f64> {
        let n = (self.length * self.fps + 1e-6).floor() as usize;
        let mut times: Vec<f64> = (0..=n).map(|i| i as f64 / self.fps).collect();
        if self.length - times[n] > 1e-6 {
            times.push(self.length);
        } else {
            times[n] = self.length;
        }
        times
    }

    pub fn has_reach(&self) -> bool {
        self.tracks.iter().any(|t| matches!(t, Track::Reach { .. }))
    }

    pub fn needs_rig(&self) -> bool {
        self.has_reach() || self.tracks.iter().any(|t| matches!(t, Track::Face { take, .. } if take.head.is_some()))
    }

    pub fn sample(&self, t: f64, rig: Option<&Rig>) -> Result<Sample, String> {
        let mut s = self.layered(t, rig)?;
        if !self.has_reach() {
            return Ok(s);
        }
        let rig = rig.ok_or("the clip has reach tracks; sampling them needs the character's rig")?;
        let chains = self.check_rig(rig)?;
        let pose = self.posed(rig, t, usize::MAX)?;
        for i in chains {
            let q = pose.get(&i).and_then(|o| o.q).unwrap_or(rig.nodes[i].q);
            s.rotations.insert(rig.nodes[i].name.clone(), q);
        }
        Ok(s)
    }

    fn check_rig(&self, rig: &Rig) -> Result<BTreeSet<usize>, String> {
        let mut chains = BTreeSet::new();
        for track in &self.tracks {
            if let Track::Reach { end, keep_end, keys } = track {
                let chain = reach_chain(rig, end)?;
                chains.extend(&chain[..if *keep_end { 3 } else { 2 }]);
                for k in keys {
                    if let Target::Bone { bone, .. } = &k.v.target {
                        node(rig, bone)?;
                    }
                }
            }
        }
        Ok(chains)
    }

    fn layered(&self, t: f64, rig: Option<&Rig>) -> Result<Sample, String> {
        let mut s = self.fk(t);
        for track in &self.tracks {
            let Track::Face { start, take, .. } = track else { continue };
            let frame = take.frame(t - start);
            for (k, n) in take.names.iter().enumerate() {
                s.face.insert(n.clone(), frame.map_or(0.0, |(i, j, e)| take.weights[i][k] + (take.weights[j][k] - take.weights[i][k]) * e));
            }
            let Some(head) = &take.head else { continue };
            let rig = rig.ok_or("the clip's face track turns the head; sampling it needs the character's rig")?;
            let Some(&h) = rig.names.get("head") else { continue };
            let q = frame.map_or([0.0, 0.0, 0.0, 1.0], |(i, j, e)| slerp(&head[i], &head[j], e));
            let neck = rig.nodes[h].parent.filter(|p| rig.joints.contains(p) && take.neck_share > 0.0);
            let (qn, qh) = match neck {
                Some(_) => {
                    let n = slerp(&[0.0, 0.0, 0.0, 1.0], &q, take.neck_share);
                    (n, rig::qnorm(rig::qmul(rig::qconj(n), q)))
                }
                None => ([0.0, 0.0, 0.0, 1.0], q),
            };
            for (i, d) in [(Some(h), qh), (neck, qn)] {
                let Some(i) = i else { continue };
                let name = &rig.nodes[i].name;
                let base = s.rotations.get(name).copied().unwrap_or(rig.nodes[i].q);
                s.rotations.insert(name.clone(), rig::qnorm(rig::qmul(base, d)));
            }
        }
        Ok(s)
    }

    fn posed(&self, rig: &Rig, t: f64, upto: usize) -> Result<rig::Pose, String> {
        let s = self.layered(t, Some(rig))?;
        let mut pose = rig::Pose::new();
        for (b, q) in &s.rotations {
            if let Some(&i) = rig.names.get(b) {
                pose.entry(i).or_default().q = Some(*q);
            }
        }
        for (b, p) in &s.translations {
            if let Some(&i) = rig.names.get(b) {
                pose.entry(i).or_default().t = Some(*p);
            }
        }
        let reaches = self.tracks.iter().filter_map(|t| match t {
            Track::Reach { end, keep_end, keys } => Some((end, *keep_end, keys)),
            _ => None,
        });
        for (k, (end, keep_end, keys)) in reaches.enumerate().take(upto) {
            let chain = reach_chain(rig, end)?;
            let (i, j, e) = span(keys, t);
            let a = self.target_point(rig, &pose, k, keys, i, chain[2])?;
            let b = if i == j { a } else { self.target_point(rig, &pose, k, keys, j, chain[2])? };
            let target: [f64; 3] = std::array::from_fn(|n| a[n] + (b[n] - a[n]) * e);
            let (ki, kj) = (&keys[i].v, &keys[j].v);
            let swivel = ki.swivel + (kj.swivel - ki.swivel) * e;
            let weight = ki.weight + (kj.weight - ki.weight) * e;
            if weight <= 0.0 {
                continue;
            }
            let mut ik = pose.clone();
            rig::solve_two_bone(&rig.nodes, &mut ik, chain, target, &rig::ReachOptions { pole: None, swivel_deg: swivel, keep_end });
            for &c in &chain[..if keep_end { 3 } else { 2 }] {
                let Some(solved) = ik.get(&c).and_then(|o| o.q) else { continue };
                let fk = pose.get(&c).and_then(|o| o.q).unwrap_or(rig.nodes[c].q);
                pose.entry(c).or_default().q = Some(if weight >= 1.0 { solved } else { slerp(&fk, &solved, weight) });
            }
        }
        Ok(pose)
    }

    fn target_point(&self, rig: &Rig, pose: &rig::Pose, k: usize, keys: &[Key<ReachKey>], i: usize, end: usize) -> Result<[f64; 3], String> {
        match &keys[i].v.target {
            Target::Point(p) => Ok(*p),
            Target::Bone { bone, offset } => {
                let m = rig::globals(&rig.nodes, pose)[node(rig, bone)?];
                Ok(std::array::from_fn(|r| m[r * 4] * offset[0] + m[r * 4 + 1] * offset[1] + m[r * 4 + 2] * offset[2] + m[r * 4 + 3]))
            }
            Target::Lock => {
                let mut first = i;
                while first > 0 && keys[first - 1].v.target == Target::Lock {
                    first -= 1;
                }
                let at = self.posed(rig, keys[first].t, k)?;
                Ok(rig::position(&rig::globals(&rig.nodes, &at)[end]))
            }
        }
    }

    fn fk(&self, t: f64) -> Sample {
        let mut s = Sample::default();
        for track in &self.tracks {
            match track {
                Track::Rotate { bone, keys } => {
                    s.rotations.insert(bone.clone(), at(keys, t, slerp));
                }
                Track::Move { bone, keys } => {
                    s.translations.insert(bone.clone(), at(keys, t, |a, b, e| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * e)));
                }
                Track::Weight { mesh, target, keys } => {
                    s.weights.insert((mesh.clone(), target.clone()), at(keys, t, |a, b, e| a + (b - a) * e));
                }
                Track::Number { name, keys } => {
                    s.values.insert(name.clone(), at(keys, t, |a, b, e| a + (b - a) * e));
                }
                Track::Reach { .. } | Track::Face { .. } => {}
            }
        }
        s
    }
}

fn node(rig: &Rig, name: &str) -> Result<usize, String> {
    rig.names.get(name).copied().ok_or_else(|| format!("the clip names {name}; the character has no single node with that name"))
}

fn reach_chain(rig: &Rig, end: &str) -> Result<[usize; 3], String> {
    rig::chain_to(&rig.nodes, &rig.joints, node(rig, end)?).ok_or_else(|| format!("{end} has no two-bone chain of skinned joints above it"))
}

fn span<T>(keys: &[Key<T>], t: f64) -> (usize, usize, f64) {
    let last = keys.len() - 1;
    if t <= keys[0].t {
        return (0, 0, 0.0);
    }
    if t >= keys[last].t {
        return (last, last, 0.0);
    }
    let i = keys.partition_point(|k| k.t <= t) - 1;
    let (a, b) = (&keys[i], &keys[i + 1]);
    (i, i + 1, a.ease.apply((t - a.t) / (b.t - a.t)))
}

fn at<T: Copy>(keys: &[Key<T>], t: f64, mix: impl Fn(&T, &T, f64) -> T) -> T {
    let (i, j, e) = span(keys, t);
    if i == j { keys[i].v } else { mix(&keys[i].v, &keys[j].v, e) }
}

pub fn slerp(a: &[f64; 4], b: &[f64; 4], e: f64) -> [f64; 4] {
    let mut d: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let b = if d < 0.0 {
        d = -d;
        b.map(|x| -x)
    } else {
        *b
    };
    let (wa, wb) = if d > 0.9995 {
        (1.0 - e, e)
    } else {
        let th = d.min(1.0).acos();
        let s = th.sin();
        (((1.0 - e) * th).sin() / s, (e * th).sin() / s)
    };
    let q: [f64; 4] = std::array::from_fn(|i| wa * a[i] + wb * b[i]);
    let n = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    q.map(|x| x / n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(kind: &str, extra: Value, keys: Value) -> Value {
        let mut t = json!({"kind": kind, "keys": keys});
        for (k, v) in extra.as_object().unwrap() {
            t[k] = v.clone();
        }
        json!({"format": FORMAT, "name": "c", "fps": 30, "length": 2.0, "tracks": [t]})
    }

    #[test]
    fn every_ease_starts_at_0_and_ends_at_1() {
        for name in EASES {
            let k = if name == "cubic" { json!({"ease": name, "handles": [0.3, -0.4, 0.6, 1.5]}) } else { json!({"ease": name}) };
            let e = Ease::parse(&k, "t").unwrap();
            assert_eq!(e.name(), name);
            assert!(e.apply(0.0).abs() < 1e-12, "{name} at 0");
            assert!((e.apply(1.0) - 1.0).abs() < 1e-12, "{name} at 1");
        }
    }

    #[test]
    fn eases_match_their_closed_forms() {
        let close = |n: &str, u: f64, want: f64| {
            let got = Ease::parse(&json!({"ease": n}), "t").unwrap().apply(u);
            assert!((got - want).abs() < 1e-12, "{n}({u}) = {got}, want {want}");
        };
        close("sin_out", 0.3, (0.3 * PI / 2.0).sin());
        close("sin_in", 0.3, 1.0 - (0.3 * PI / 2.0).cos());
        close("exp_out", 0.2, 1.0 - 2f64.powf(-2.0));
        close("bounce_out", 0.5, 7.5625 * (0.5 - 1.5 / 2.75) * (0.5 - 1.5 / 2.75) + 0.75);
        close("elastic_out", 0.1, 2f64.powf(-1.0) * ((1.0 - 0.75) * 2.0 * PI / 3.0).sin() + 1.0);
        close("step", 0.999, 0.0);
    }

    #[test]
    fn cubic_matches_linear_and_the_css_ease() {
        let lin = Ease::parse(&json!({"ease": "cubic", "handles": [0.0, 0.0, 1.0, 1.0]}), "t").unwrap();
        for u in [0.1, 0.37, 0.8] {
            assert!((lin.apply(u) - u).abs() < 1e-9);
        }
        let css = Ease::parse(&json!({"ease": "cubic", "handles": [0.25, 0.1, 0.25, 1.0]}), "t").unwrap();
        assert!((css.apply(0.5) - 0.8024033877399112).abs() < 1e-6, "{}", css.apply(0.5));
    }

    #[test]
    fn sampling_holds_ends_and_eases_spans() {
        let c = Clip::from_json(&one("value", json!({"name": "stow"}), json!([{"t": 0.5, "v": 0.0, "ease": "sin_out"}, {"t": 1.5, "v": 2.0}]))).unwrap();
        assert_eq!(c.sample(0.0, None).unwrap().values["stow"], 0.0);
        assert_eq!(c.sample(2.0, None).unwrap().values["stow"], 2.0);
        assert!((c.sample(1.0, None).unwrap().values["stow"] - 2.0 * (PI / 4.0).sin()).abs() < 1e-12);
    }

    #[test]
    fn rotation_takes_the_short_way() {
        let h = (0.5f64).sqrt();
        let c = Clip::from_json(&one("bone", json!({"bone": "arm"}), json!([{"t": 0.0, "q_local": [0, 0, 0, 1]}, {"t": 1.0, "q_local": [0, 0, -h, -h]}]))).unwrap();
        let q = c.sample(0.5, None).unwrap().rotations["arm"];
        let angle = 2.0 * q[3].abs().acos().to_degrees();
        assert!((angle - 45.0).abs() < 1e-9, "{angle}");
    }

    #[test]
    fn json_round_trip_is_exact() {
        let v = one("bone", json!({"bone": "arm"}), json!([{"t": 0.0, "q_local": [0, 0, 0, 1], "ease": "cubic", "handles": [0.1, 0.2, 0.3, 0.4]}, {"t": 1.0, "q_local": [0, 1, 0, 0], "ease": "bounce_in"}]));
        let c = Clip::from_json(&v).unwrap();
        assert_eq!(Clip::from_json(&c.to_json()).unwrap(), c);
        let q = [0.12529134851679136, -0.11565747205558542, -0.6747089082916682, 0.7181178985489924];
        let c = Clip::from_json(&one("bone", json!({"bone": "arm"}), json!([{"t": 0.0, "q_local": q}]))).unwrap();
        let again = Clip::from_json(&c.to_json()).unwrap();
        assert_eq!(Clip::from_json(&again.to_json()).unwrap(), again);
        assert_eq!(again, c);
    }

    #[test]
    fn frame_times_end_at_the_length() {
        let mut c = Clip::from_json(&one("value", json!({"name": "x"}), json!([{"t": 0.0, "v": 0.0}]))).unwrap();
        assert_eq!(c.frame_times().len(), 61);
        c.length = 1.01;
        let t = c.frame_times();
        assert_eq!(*t.last().unwrap(), 1.01);
        assert!((t[t.len() - 2] - 1.0).abs() < 1e-12);
    }

    fn arm_rig() -> Rig {
        Rig::from_doc(&json!({
            "nodes": [
                {"name": "root", "children": [1, 5]},
                {"name": "upper", "translation": [0.0, 1.0, 0.0], "children": [2]},
                {"name": "lower", "translation": [0.3, 0.0, 0.0], "children": [3]},
                {"name": "hand", "translation": [0.3, 0.0, 0.0], "children": [4]},
                {"name": "finger", "translation": [0.05, 0.0, 0.0]},
                {"name": "body", "mesh": 0, "skin": 0},
                {"name": "prop", "translation": [0.2, 1.1, 0.25]}],
            "skins": [{"joints": [1, 2, 3, 4]}]}))
    }

    fn reach_clip(tracks: Value) -> Clip {
        Clip::from_json(&json!({"format": FORMAT, "name": "r", "fps": 30, "length": 1.0, "tracks": tracks})).unwrap()
    }

    fn hand_at(c: &Clip, rig: &Rig, t: f64) -> [f64; 3] {
        let s = c.sample(t, Some(rig)).unwrap();
        let mut pose = rig::Pose::new();
        for (b, q) in &s.rotations {
            if let Some(&i) = rig.names.get(b) {
                pose.entry(i).or_default().q = Some(*q);
            }
        }
        for (b, p) in &s.translations {
            if let Some(&i) = rig.names.get(b) {
                pose.entry(i).or_default().t = Some(*p);
            }
        }
        rig::position(&rig::globals(&rig.nodes, &pose)[3])
    }

    fn gap(a: [f64; 3], b: [f64; 3]) -> f64 {
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
    }

    #[test]
    fn reach_puts_the_hand_on_a_point_and_on_a_bone() {
        let rig = arm_rig();
        let c = reach_clip(json!([{"kind": "reach", "chain_end": "hand", "keys": [
            {"t": 0.0, "target": {"point": [0.3, 1.35, 0.1]}, "swivel": 10},
            {"t": 1.0, "target": {"bone": "prop", "offset": [0.0, 0.05, 0.0]}, "swivel": 40}]}]));
        assert_eq!(Clip::from_json(&c.to_json()).unwrap(), c);
        assert!(c.sample(0.0, None).is_err());
        let s = c.sample(0.0, Some(&rig)).unwrap();
        assert_eq!(s.rotations.keys().collect::<Vec<_>>(), ["lower", "upper"]);
        assert!(gap(hand_at(&c, &rig, 0.0), [0.3, 1.35, 0.1]) < 1e-9);
        assert!(gap(hand_at(&c, &rig, 1.0), [0.2, 1.15, 0.25]) < 1e-9);
        let mid = hand_at(&c, &rig, 0.5);
        assert!(gap(mid, [0.25, 1.25, 0.175]) < 1e-9, "{mid:?}");
    }

    #[test]
    fn weight_blends_to_the_keyed_pose() {
        let rig = arm_rig();
        let c = reach_clip(json!([{"kind": "reach", "chain_end": "hand", "keys": [
            {"t": 0.0, "target": {"point": [0.3, 1.35, 0.1]}, "weight": 0},
            {"t": 1.0, "target": {"point": [0.3, 1.35, 0.1]}, "weight": 1}]}]));
        assert!(gap(hand_at(&c, &rig, 0.0), [0.6, 1.0, 0.0]) < 1e-12);
        assert!(gap(hand_at(&c, &rig, 1.0), [0.3, 1.35, 0.1]) < 1e-9);
        let half = hand_at(&c, &rig, 0.5);
        assert!(gap(half, [0.3, 1.35, 0.1]) > 0.01 && gap(half, [0.6, 1.0, 0.0]) > 0.01);
    }

    #[test]
    fn a_lock_holds_the_hand_while_the_root_moves() {
        let rig = arm_rig();
        let c = reach_clip(json!([
            {"kind": "move", "bone": "root", "keys": [{"t": 0.0, "t_local": [0, 0, 0]}, {"t": 1.0, "t_local": [0.1, -0.05, 0.08]}]},
            {"kind": "bone", "bone": "lower", "keys": [{"t": 0.0, "q_local": [0, 0, 0.3826834323650898, 0.9238795325112867]}]},
            {"kind": "reach", "chain_end": "hand", "keep_end": true, "keys": [
                {"t": 0.2, "target": {"lock": true}}, {"t": 0.6, "target": {"lock": true}},
                {"t": 0.8, "target": {"lock": true}, "weight": 0}]}]));
        let planted = hand_at(&c, &rig, 0.2);
        for f in 0..=8 {
            let t = 0.2 + 0.05 * f as f64;
            assert!(gap(hand_at(&c, &rig, t), planted) < 1e-9, "t {t}");
        }
        assert!(gap(hand_at(&c, &rig, 0.8), planted) > 0.01);
        assert!(gap(hand_at(&c, &rig, 0.0), planted) < 1e-9);
        let s = c.sample(0.5, Some(&rig)).unwrap();
        assert_eq!(s.rotations.keys().collect::<Vec<_>>(), ["hand", "lower", "upper"]);
    }

    #[test]
    fn reach_refuses_a_name_the_rig_lacks() {
        let rig = arm_rig();
        let bad = [
            json!([{"kind": "reach", "chain_end": "foot", "keys": [{"t": 0.0, "target": {"point": [0, 1, 0]}}]}]),
            json!([{"kind": "reach", "chain_end": "upper", "keys": [{"t": 0.0, "target": {"point": [0, 1, 0]}}]}]),
            json!([{"kind": "reach", "chain_end": "hand", "keys": [{"t": 0.0, "target": {"point": [0, 1, 0]}}, {"t": 0.9, "target": {"bone": "nose"}}]}]),
        ];
        for b in bad {
            assert!(reach_clip(b.clone()).sample(0.0, Some(&rig)).is_err(), "{b}");
        }
        let other = reach_clip(json!([
            {"kind": "bone", "bone": "goggles", "keys": [{"t": 0.0, "q_local": [0, 0, 0, 1]}]},
            {"kind": "move", "bone": "mask", "keys": [{"t": 0.0, "t_local": [0, 1, 0]}]},
            {"kind": "reach", "chain_end": "hand", "keys": [{"t": 0.0, "target": {"point": [0.3, 1.35, 0.1]}}]}]));
        let s = other.sample(0.0, Some(&rig)).unwrap();
        assert!(s.rotations.contains_key("goggles") && s.rotations.contains_key("upper"));
        assert!(gap(hand_at(&other, &rig, 0.0), [0.3, 1.35, 0.1]) < 1e-9);
    }

    #[test]
    fn bad_clips_are_refused() {
        let bad = [
            one("value", json!({"name": "x"}), json!([{"t": 1.0, "v": 0.0}, {"t": 0.5, "v": 1.0}])),
            one("value", json!({"name": "x"}), json!([{"t": 0.0, "v": 0.0, "ease": "wobble"}])),
            one("value", json!({"name": "x"}), json!([{"t": 3.0, "v": 0.0}])),
            one("bone", json!({"bone": "a"}), json!([{"t": 0.0, "q_local": [0, 0, 0, 2]}])),
            one("reach", json!({}), json!([{"t": 0.0, "target": {"point": [0, 0, 0]}}])),
            one("reach", json!({"chain_end": "h"}), json!([{"t": 0.0}])),
            one("reach", json!({"chain_end": "h"}), json!([{"t": 0.0, "target": {"lock": true, "point": [0, 0, 0]}}])),
            one("reach", json!({"chain_end": "h"}), json!([{"t": 0.0, "target": {"point": [0, 0, 0]}, "weight": 1.5}])),
            one("face", json!({}), json!([{"t": 0.0}])),
            one("value", json!({"name": "x"}), json!([{"t": 0.0, "v": 0.0, "ease": "cubic", "handles": [1.5, 0, 0.5, 1]}])),
        ];
        for b in bad {
            assert!(Clip::from_json(&b).is_err(), "{b}");
        }
    }

    fn take(head: Option<Value>) -> Value {
        let mut t = json!({"format": TAKE_FORMAT, "times": [0.0, 0.5, 1.0], "names": ["jawOpen", "smile"],
                           "weights": [[0.2, 0.0], [1.0, 0.5], [0.0, 1.0]]});
        if let Some(h) = head {
            t["head"] = h;
        }
        t
    }

    fn face_clip(head: Option<Value>, more: Vec<Value>) -> Clip {
        let mut tracks = vec![json!({"kind": "face", "clip": "take.clip.json", "start": 0.5, "take": take(head)})];
        tracks.extend(more);
        Clip::from_json(&json!({"format": FORMAT, "name": "f", "fps": 30, "length": 2.0, "tracks": tracks})).unwrap()
    }

    fn head_rig() -> Rig {
        Rig::from_doc(&json!({
            "nodes": [
                {"name": "root", "children": [1, 3]},
                {"name": "neck_01", "translation": [0.0, 1.5, 0.0], "rotation": [0.0, 0.0, 0.0998334, 0.9950042], "children": [2]},
                {"name": "head", "translation": [0.0, 0.1, 0.0], "rotation": [0.0998334, 0.0, 0.0, 0.9950042]},
                {"name": "body", "mesh": 0, "skin": 0}],
            "skins": [{"joints": [1, 2]}]}))
    }

    fn close(a: [f64; 4], b: [f64; 4]) -> bool {
        let norm = |q: [f64; 4]| q.iter().map(|x| x * x).sum::<f64>().sqrt();
        let d = a.iter().zip(&b).map(|(x, y)| x * y).sum::<f64>().abs() / (norm(a) * norm(b));
        (1.0 - d).abs() < 1e-12
    }

    #[test]
    fn face_weights_follow_the_take_at_its_start_and_are_zero_outside() {
        let c = face_clip(None, vec![]);
        let at = |t: f64| {
            let s = c.sample(t, None).unwrap();
            (s.face["jawOpen"], s.face["smile"])
        };
        assert_eq!(at(0.25), (0.0, 0.0));
        assert_eq!(at(0.5), (0.2, 0.0));
        assert!((at(0.75).0 - 0.6).abs() < 1e-12 && (at(0.75).1 - 0.25).abs() < 1e-12);
        assert_eq!(at(1.0), (1.0, 0.5));
        assert_eq!(at(1.5), (0.0, 1.0));
        assert_eq!(at(1.75), (0.0, 0.0));
        let back = Clip::from_json(&c.to_json()).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn the_face_head_turn_layers_on_the_keyed_head_and_splits_into_the_neck() {
        let half = [0.0, 0.258819, 0.0, 0.9659258];
        let head = json!({"rotation_xyzw": [[0.0, 0.0, 0.0, 1.0], [0.0, 0.258819, 0.0, 0.9659258], [0.0, 0.258819, 0.0, 0.9659258]], "neck_share": 0.0});
        let rig = head_rig();
        assert!(face_clip(Some(head.clone()), vec![]).sample(1.0, None).is_err());
        let rest_head = rig.nodes[2].q;
        let s = face_clip(Some(head.clone()), vec![]).sample(1.0, Some(&rig)).unwrap();
        assert!(close(s.rotations["head"], rig::qnorm(rig::qmul(rest_head, half))));
        assert!(!s.rotations.contains_key("neck_01"));
        let s = face_clip(Some(head.clone()), vec![]).sample(0.25, Some(&rig)).unwrap();
        assert!(close(s.rotations["head"], rig::qnorm(rest_head)));
        let keyed = [0.0, 0.0, 0.3826834, 0.9238795];
        let s = face_clip(Some(head.clone()), vec![json!({"kind": "bone", "bone": "head", "keys": [{"t": 0.0, "q_local": keyed}]})]).sample(1.0, Some(&rig)).unwrap();
        assert!(close(s.rotations["head"], rig::qnorm(rig::qmul(keyed, half))));
        let mut shared = head;
        shared["neck_share"] = json!(0.5);
        let s = face_clip(Some(shared), vec![]).sample(1.0, Some(&rig)).unwrap();
        let (n, h) = (rig::qmul(rig::qconj(rig.nodes[1].q), s.rotations["neck_01"]), rig::qmul(rig::qconj(rest_head), s.rotations["head"]));
        assert!(close(n, slerp(&[0.0, 0.0, 0.0, 1.0], &half, 0.5)));
        assert!(close(rig::qmul(n, h), half));
    }

    #[test]
    fn bad_takes_are_refused() {
        let bad = [
            json!({"format": "x"}),
            json!({"format": TAKE_FORMAT, "times": [0.0, 0.0], "names": ["a"], "weights": [[0.0], [0.0]]}),
            json!({"format": TAKE_FORMAT, "times": [0.0, 1.0], "names": ["a", "a"], "weights": [[0.0, 0.0], [0.0, 0.0]]}),
            json!({"format": TAKE_FORMAT, "times": [0.0, 1.0], "names": ["a"], "weights": [[0.0]]}),
            json!({"format": TAKE_FORMAT, "times": [0.0, 1.0], "names": ["a"], "weights": [[0.0], [0.0, 1.0]]}),
            json!({"format": TAKE_FORMAT, "times": [0.0, 1.0], "names": ["a"], "weights": [[0.0], [0.0]], "head": {"rotation_xyzw": [[0, 0, 0, 1]]}}),
            json!({"format": TAKE_FORMAT, "times": [0.0, 1.0], "names": ["a"], "weights": [[0.0], [0.0]], "head": {"rotation_xyzw": [[0, 0, 0, 1], [0, 0, 0, 1]], "neck_share": 2}}),
        ];
        for t in bad {
            let c = json!({"format": FORMAT, "name": "f", "fps": 30, "length": 1.0, "tracks": [{"kind": "face", "clip": "x", "start": 0, "take": t}]});
            assert!(Clip::from_json(&c).is_err(), "{t}");
        }
        let two = json!({"format": FORMAT, "name": "f", "fps": 30, "length": 1.0, "tracks": [
            {"kind": "face", "clip": "a", "start": 0, "take": take(None)}, {"kind": "face", "clip": "b", "start": 0, "take": take(None)}]});
        assert!(Clip::from_json(&two).is_err());
    }
}
