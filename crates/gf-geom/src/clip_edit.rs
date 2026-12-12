use serde_json::{Map, Value, json};

use crate::clip::FORMAT;

pub const DEFAULT_HANDLES: [f64; 4] = [0.42, 0.0, 0.58, 1.0];
pub const REACH_FIELDS: [&str; 3] = ["target", "swivel", "weight"];

#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub id: String,
    pub t: f64,
}

pub fn track_id(t: &Value) -> String {
    let s = |k: &str| t[k].as_str().unwrap_or_default().to_string();
    match t["kind"].as_str().unwrap_or_default() {
        "bone" => format!("bone/{}", s("bone")),
        "move" => format!("move/{}", s("bone")),
        "weight" => format!("weight/{}/{}", s("mesh"), s("target")),
        "reach" => format!("reach/{}", s("chain_end")),
        "face" => "face".to_string(),
        kind => format!("{kind}/{}", s("name")),
    }
}

pub fn empty_clip(name: &str, fps: f64, length: f64) -> Value {
    json!({"format": FORMAT, "name": name, "fps": fps, "length": length, "tracks": [], "events": []})
}

fn field(kind: &str) -> &'static str {
    match kind {
        "bone" => "q_local",
        "move" => "t_local",
        _ => "v",
    }
}

fn fps(clip: &Value) -> f64 {
    clip["fps"].as_f64().unwrap_or(30.0)
}

fn tracks(clip: &mut Value) -> &mut Vec<Value> {
    if !clip["tracks"].is_array() {
        clip["tracks"] = json!([]);
    }
    clip["tracks"].as_array_mut().expect("tracks is an array")
}

fn keys(track: &mut Value) -> &mut Vec<Value> {
    if !track["keys"].is_array() {
        track["keys"] = json!([]);
    }
    track["keys"].as_array_mut().expect("keys is an array")
}

fn keyed(track: &Value) -> bool {
    track["kind"].as_str() != Some("face")
}

fn events(clip: &mut Value) -> &mut Vec<Value> {
    if !clip["events"].is_array() {
        clip["events"] = json!([]);
    }
    clip["events"].as_array_mut().expect("events is an array")
}

pub fn event_id(e: &Value) -> String {
    format!("event/{}", e["name"].as_str().unwrap_or_default())
}

fn time(k: &Value) -> f64 {
    k["t"].as_f64().unwrap_or(f64::NAN)
}

pub fn has_pick(clip: &Value, p: &Pick) -> bool {
    if p.id.starts_with("event/") {
        return clip["events"].as_array().is_some_and(|e| e.iter().any(|e| event_id(e) == p.id && time(e) == p.t));
    }
    clip["tracks"].as_array().is_some_and(|t| t.iter().any(|t| track_id(t) == p.id && t["keys"].as_array().is_some_and(|k| k.iter().any(|k| time(k) == p.t))))
}

fn picked(picks: &[Pick], id: &str, k: &Value) -> bool {
    picks.iter().any(|p| p.id == id && p.t == time(k))
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_value(p, q)),
        (Value::Number(_), Value::Number(_)) => a.as_f64() == b.as_f64(),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w))),
        _ => a == b,
    }
}

fn sort_keys(list: &mut [Value]) {
    list.sort_by(|a, b| time(a).total_cmp(&time(b)));
}

pub fn key_at(clip: &Value, spec: &Value, t: f64, value: Value, ease: &str, handles: Option<[f64; 4]>) -> Option<Value> {
    let mut out = clip.clone();
    let id = track_id(spec);
    let eps = 0.5 / fps(&out);
    let list = tracks(&mut out);
    let at = match list.iter().position(|x| track_id(x) == id) {
        Some(i) => i,
        None => {
            let mut fresh = spec.clone();
            fresh["keys"] = json!([]);
            list.push(fresh);
            list.len() - 1
        }
    };
    let track = &mut list[at];
    let kind = track["kind"].as_str().unwrap_or_default().to_string();
    let mut header_changed = false;
    if kind == "reach" {
        let want = spec.get("keep_end") == Some(&json!(true));
        if want != (track.get("keep_end") == Some(&json!(true))) {
            header_changed = true;
            match track.as_object_mut() {
                Some(o) if want => {
                    o.insert("keep_end".into(), json!(true));
                }
                Some(o) => {
                    o.remove("keep_end");
                }
                None => {}
            }
        }
    }
    let fields: Vec<&str> = if kind == "reach" { REACH_FIELDS.to_vec() } else { vec![field(&kind)] };
    let mut key = Map::new();
    key.insert("t".into(), json!(t));
    if kind == "reach" {
        for f in REACH_FIELDS {
            if let Some(v) = value.get(f) {
                key.insert(f.into(), v.clone());
            }
        }
    } else {
        key.insert(fields[0].into(), value);
    }
    key.insert("ease".into(), json!(ease));
    if ease == "cubic" {
        key.insert("handles".into(), json!(handles.unwrap_or(DEFAULT_HANDLES)));
    }
    let ks = keys(track);
    match ks.iter().position(|k| (time(k) - t).abs() < eps) {
        Some(i) => {
            let old = &ks[i];
            key.insert("t".into(), old["t"].clone());
            if let Some(e) = old.get("ease").filter(|e| !e.is_null()) {
                key.insert("ease".into(), e.clone());
                match old.get("handles") {
                    Some(h) => key.insert("handles".into(), h.clone()),
                    None => key.remove("handles"),
                };
            }
            let same = fields.iter().all(|f| match (old.get(*f), key.get(*f)) {
                (Some(a), Some(b)) => same_value(a, b),
                (a, b) => a.is_none() && b.is_none(),
            });
            if same && old.get("ease") == key.get("ease") && !header_changed {
                return None;
            }
            ks[i] = Value::Object(key);
        }
        None => {
            ks.push(Value::Object(key));
            sort_keys(ks);
        }
    }
    Some(out)
}

fn drop_empty(clip: &mut Value) {
    tracks(clip).retain(|tr| !keyed(tr) || tr["keys"].as_array().is_some_and(|k| !k.is_empty()));
}

pub fn remove_keys(clip: &Value, picks: &[Pick]) -> Value {
    let mut out = clip.clone();
    for tr in tracks(&mut out).iter_mut().filter(|tr| keyed(tr)) {
        let id = track_id(tr);
        keys(tr).retain(|k| !picked(picks, &id, k));
    }
    drop_empty(&mut out);
    events(&mut out).retain(|e| !picked(picks, &event_id(e), e));
    out
}

pub fn move_keys(clip: &Value, picks: &[Pick], dt: f64) -> Value {
    let mut out = clip.clone();
    let (rate, length) = (fps(&out), out["length"].as_f64().unwrap_or(0.0));
    let snap = |t: f64| (t * rate).round() / rate;
    for e in events(&mut out).iter_mut() {
        if picked(picks, &event_id(e), e) {
            e["t"] = json!(snap(time(e) + dt).clamp(0.0, length));
        }
    }
    let mut seen = std::collections::HashSet::new();
    events(&mut out).retain(|e| seen.insert(format!("{}@{:.9}", event_id(e), time(e))));
    sort_keys(events(&mut out));
    for tr in tracks(&mut out).iter_mut().filter(|tr| keyed(tr)) {
        let id = track_id(tr);
        let all = std::mem::take(keys(tr));
        let (mut moving, mut staying): (Vec<Value>, Vec<Value>) = all.into_iter().partition(|k| picked(picks, &id, k));
        if moving.is_empty() {
            *keys(tr) = staying;
            continue;
        }
        for k in &mut moving {
            k["t"] = json!(snap(time(k) + dt).clamp(0.0, length));
        }
        for k in &moving {
            if let Some(clash) = staying.iter().position(|s| (time(s) - time(k)).abs() < 0.5 / rate) {
                staying.remove(clash);
            }
        }
        let mut merged: Vec<Value> = staying.into_iter().chain(moving).collect();
        sort_keys(&mut merged);
        let mut seen = std::collections::HashSet::new();
        merged.retain(|k| seen.insert(format!("{:.9}", time(k))));
        *keys(tr) = merged;
    }
    out
}

pub fn copy_keys(clip: &Value, picks: &[Pick]) -> Value {
    let mut out_tracks = Vec::new();
    let mut t0 = f64::INFINITY;
    for tr in clip["tracks"].as_array().into_iter().flatten().filter(|tr| keyed(tr)) {
        let id = track_id(tr);
        let ks: Vec<Value> = tr["keys"].as_array().into_iter().flatten().filter(|k| picked(picks, &id, k)).cloned().collect();
        if ks.is_empty() {
            continue;
        }
        t0 = ks.iter().map(time).fold(t0, f64::min);
        let mut header = tr.clone();
        header["keys"] = json!(ks);
        out_tracks.push(header);
    }
    let evs: Vec<Value> = clip["events"].as_array().into_iter().flatten().filter(|e| picked(picks, &event_id(e), e)).cloned().collect();
    t0 = evs.iter().map(time).fold(t0, f64::min);
    json!({"t0": if t0.is_finite() { t0 } else { 0.0 }, "tracks": out_tracks, "events": evs})
}

pub fn paste_keys(clip: &Value, copied: &Value, at: f64) -> Option<Value> {
    let mut out = clip.clone();
    let (rate, length) = (fps(&out), out["length"].as_f64().unwrap_or(0.0));
    let t0 = copied["t0"].as_f64().unwrap_or(0.0);
    let place = |t: f64| Some((((at + t - t0) * rate).round() / rate).max(0.0)).filter(|x| *x <= length + 1e-9);
    for src in copied["tracks"].as_array().into_iter().flatten() {
        let id = track_id(src);
        let list = tracks(&mut out);
        let i = match list.iter().position(|x| track_id(x) == id) {
            Some(i) => i,
            None => {
                let mut fresh = src.clone();
                fresh["keys"] = json!([]);
                list.push(fresh);
                list.len() - 1
            }
        };
        let ks = keys(&mut list[i]);
        for k in src["keys"].as_array().into_iter().flatten() {
            let Some(t) = place(time(k)) else { continue };
            let mut k = k.clone();
            k["t"] = json!(t);
            ks.retain(|o| (time(o) - t).abs() >= 0.5 / rate);
            ks.push(k);
        }
        sort_keys(ks);
    }
    for e in copied["events"].as_array().into_iter().flatten() {
        let Some(t) = place(time(e)) else { continue };
        let name = e["name"].as_str().unwrap_or_default();
        let evs = events(&mut out);
        if !evs.iter().any(|x| x["name"].as_str() == Some(name) && (time(x) - t).abs() < 0.5 / rate) {
            evs.push(json!({"t": t, "name": name}));
        }
        sort_keys(evs);
    }
    drop_empty(&mut out);
    (out != *clip).then_some(out)
}

pub fn set_ease(clip: &Value, picks: &[Pick], ease: &str, handles: Option<[f64; 4]>) -> Value {
    let mut out = clip.clone();
    for tr in tracks(&mut out).iter_mut().filter(|tr| keyed(tr)) {
        let id = track_id(tr);
        for k in keys(tr).iter_mut() {
            if !picked(picks, &id, k) {
                continue;
            }
            k["ease"] = json!(ease);
            if ease == "cubic" {
                let h = handles.map(|h| json!(h)).or_else(|| k.get("handles").cloned()).unwrap_or_else(|| json!(DEFAULT_HANDLES));
                k["handles"] = h;
            } else if let Some(o) = k.as_object_mut() {
                o.remove("handles");
            }
        }
    }
    out
}

pub fn set_length(clip: &Value, length: f64, rate: f64) -> Value {
    let mut out = clip.clone();
    out["length"] = json!(length);
    out["fps"] = json!(rate);
    for tr in tracks(&mut out).iter_mut().filter(|tr| keyed(tr)) {
        keys(tr).retain(|k| time(k) <= length + 1e-9);
    }
    drop_empty(&mut out);
    if let Some(events) = out["events"].as_array_mut() {
        events.retain(|e| time(e) <= length + 1e-9);
    } else {
        out["events"] = json!([]);
    }
    out
}

fn read_picks(op: &Value) -> Result<Vec<Pick>, String> {
    op["picks"]
        .as_array()
        .ok_or("the op has no picks list")?
        .iter()
        .map(|p| Ok(Pick { id: p["id"].as_str().ok_or("a pick has no id")?.to_string(), t: p["t"].as_f64().ok_or("a pick has no time t")? }))
        .collect()
}

fn read_handles(op: &Value) -> Result<Option<[f64; 4]>, String> {
    match op.get("handles") {
        None | Some(Value::Null) => Ok(None),
        Some(h) => {
            let a = h.as_array().filter(|a| a.len() == 4).ok_or("handles are not 4 numbers")?;
            Ok(Some(std::array::from_fn(|k| a[k].as_f64().unwrap_or(f64::NAN))))
        }
    }
}

pub fn set_face(clip: &Value, name: &str, start: f64, take: Option<&Value>) -> Result<Option<Value>, String> {
    let mut out = clip.clone();
    let at = tracks(&mut out).iter().position(|tr| !keyed(tr));
    let take = match (take, at) {
        (Some(t), _) => t.clone(),
        (None, Some(i)) => out["tracks"][i]["take"].clone(),
        (None, None) => return Err("the clip has no face track to change; give its take".into()),
    };
    let track = json!({"kind": "face", "clip": name, "start": start, "take": take});
    match at {
        Some(i) if same_value(&out["tracks"][i], &track) => return Ok(None),
        Some(i) => out["tracks"][i] = track,
        None => tracks(&mut out).push(track),
    }
    Ok(Some(out))
}

pub fn remove_face(clip: &Value) -> Option<Value> {
    let mut out = clip.clone();
    let before = tracks(&mut out).len();
    tracks(&mut out).retain(keyed);
    (tracks(&mut out).len() != before).then_some(out)
}

pub fn add_event(clip: &Value, t: f64, name: &str) -> Option<Value> {
    let mut out = clip.clone();
    let rate = fps(&out);
    let t = ((t * rate).round() / rate).clamp(0.0, out["length"].as_f64().unwrap_or(0.0));
    let e = json!({"t": t, "name": name});
    if events(&mut out).iter().any(|x| event_id(x) == event_id(&e) && (time(x) - t).abs() < 0.5 / rate) {
        return None;
    }
    events(&mut out).push(e);
    sort_keys(events(&mut out));
    Some(out)
}

pub fn apply_op(clip: &Value, op: &Value) -> Result<Value, String> {
    let num = |k: &str| op[k].as_f64().ok_or_else(|| format!("the {} op has no number {k}", op["op"]));
    Ok(match op["op"].as_str().unwrap_or_default() {
        "new" => empty_clip(op["name"].as_str().ok_or("the new op has no name")?, num("fps")?, num("length")?),
        "key" => key_at(clip, &op["track"], num("t")?, op["value"].clone(), op["ease"].as_str().unwrap_or("linear"), read_handles(op)?).unwrap_or_else(|| clip.clone()),
        "remove" => remove_keys(clip, &read_picks(op)?),
        "move" => move_keys(clip, &read_picks(op)?, num("dt")?),
        "paste" => paste_keys(clip, &copy_keys(clip, &read_picks(op)?), num("at")?).unwrap_or_else(|| clip.clone()),
        "ease" => set_ease(clip, &read_picks(op)?, op["ease"].as_str().ok_or("the ease op has no ease")?, read_handles(op)?),
        "length" => set_length(clip, num("length")?, num("fps")?),
        "name" => {
            let mut out = clip.clone();
            out["name"] = json!(op["name"].as_str().ok_or("the name op has no name")?);
            out
        }
        "face" => set_face(clip, op["clip"].as_str().ok_or("the face op has no clip name")?, num("start")?, op.get("take").filter(|t| !t.is_null()))?
            .unwrap_or_else(|| clip.clone()),
        "face_remove" => remove_face(clip).unwrap_or_else(|| clip.clone()),
        "event" => add_event(clip, num("t")?, op["name"].as_str().filter(|n| !n.is_empty()).ok_or("the event op has no name")?).unwrap_or_else(|| clip.clone()),
        other => return Err(format!("unknown clip edit op {other:?} (known: new, key, remove, move, paste, ease, length, name, face, face_remove, event)")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arm() -> Value {
        json!({"kind": "bone", "bone": "arm"})
    }

    fn pick(id: &str, t: f64) -> Vec<Pick> {
        vec![Pick { id: id.into(), t }]
    }

    #[test]
    fn edits_follow_the_designer_rules() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let mut c = empty_clip("edit", 30.0, 2.0);
        c = key_at(&c, &arm(), 0.0, json!([0, 0, 0, 1]), "linear", None).unwrap();
        c = key_at(&c, &arm(), 1.0, json!([0, h, 0, h]), "sin_out", None).unwrap();
        c = key_at(&c, &json!({"kind": "value", "name": "stow"}), 0.5, json!(0.25), "cubic", None).unwrap();
        assert_eq!(c["tracks"].as_array().unwrap().len(), 2);
        assert!(key_at(&c, &arm(), 1.01, json!([0, h, 0, h]), "sin_out", None).is_none());
        c = key_at(&c, &arm(), 1.01, json!([h, 0, 0, h]), "linear", None).unwrap();
        assert_eq!(c["tracks"][0]["keys"][1]["t"], json!(1.0));
        assert_eq!(c["tracks"][0]["keys"][1]["ease"], "sin_out");
        c = move_keys(&c, &pick("bone/arm", 1.0), 0.29);
        assert!((c["tracks"][0]["keys"][1]["t"].as_f64().unwrap() - 1.3).abs() < 1e-12);
        let t1 = c["tracks"][0]["keys"][1]["t"].as_f64().unwrap();
        c = move_keys(&c, &pick("bone/arm", t1), -5.0);
        assert_eq!(c["tracks"][0]["keys"].as_array().unwrap().len(), 1);
        c = set_ease(&c, &pick("value/stow", 0.5), "elastic_out", None);
        assert!(c["tracks"][1]["keys"][0].get("handles").is_none());
        c = key_at(&c, &arm(), 1.9, json!([0, 1, 0, 0]), "bounce_in", None).unwrap();
        c = set_length(&c, 1.5, 60.0);
        assert!(c["tracks"][0]["keys"].as_array().unwrap().iter().all(|k| k["t"].as_f64().unwrap() <= 1.5));
        assert!(crate::clip::Clip::from_json(&c).is_ok());
        let gone = remove_keys(&c, &pick("value/stow", 0.5));
        assert_eq!(gone["tracks"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn reach_keys_carry_target_swivel_and_weight() {
        let spec = json!({"kind": "reach", "chain_end": "hand_r"});
        let c = empty_clip("c", 30.0, 1.0);
        let c = key_at(&c, &spec, 0.5, json!({"target": {"point": [0, 1, 0]}, "swivel": 20, "other": 1}), "linear", None).unwrap();
        assert_eq!(c["tracks"][0]["keys"][0], json!({"t": 0.5, "target": {"point": [0, 1, 0]}, "swivel": 20, "ease": "linear"}));
        assert_eq!(track_id(&c["tracks"][0]), "reach/hand_r");
        assert!(key_at(&c, &spec, 0.5, json!({"target": {"point": [0.0, 1.0, 0.0]}, "swivel": 20.0}), "linear", None).is_none());
        let d = key_at(&c, &spec, 0.5, json!({"target": {"point": [0, 1, 0]}, "swivel": 20, "weight": 0.5}), "linear", None).unwrap();
        assert_eq!(d["tracks"][0]["keys"][0]["weight"], json!(0.5));
        crate::clip::Clip::from_json(&d).unwrap();
        let kept = json!({"kind": "reach", "chain_end": "hand_r", "keep_end": true});
        let e = key_at(&d, &kept, 0.5, json!({"target": {"point": [0, 1, 0]}, "swivel": 20, "weight": 0.5}), "linear", None).unwrap();
        assert_eq!(e["tracks"][0]["keep_end"], json!(true));
        let f = key_at(&e, &spec, 0.5, json!({"target": {"point": [0, 1, 0]}, "swivel": 20, "weight": 0.5}), "linear", None).unwrap();
        assert!(f["tracks"][0].get("keep_end").is_none());
    }

    #[test]
    fn cubic_on_a_key_without_ease_keeps_its_handles() {
        let mut c = empty_clip("e", 30.0, 1.0);
        c["tracks"] = json!([{"kind": "value", "name": "x", "keys": [{"t": 0.5, "v": 0.0}]}]);
        let out = key_at(&c, &json!({"kind": "value", "name": "x"}), 0.5, json!(1.0), "cubic", None).unwrap();
        assert_eq!(out["tracks"][0]["keys"][0]["handles"], json!(DEFAULT_HANDLES));
        assert!(crate::clip::Clip::from_json(&out).is_ok());
    }

    #[test]
    fn copied_keys_paste_at_a_time_keeping_their_spacing() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let mut c = empty_clip("p", 30.0, 2.0);
        c = key_at(&c, &arm(), 0.2, json!([0, 0, 0, 1]), "linear", None).unwrap();
        c = key_at(&c, &arm(), 0.5, json!([0, h, 0, h]), "bounce_out", None).unwrap();
        c = key_at(&c, &json!({"kind": "value", "name": "stow"}), 0.4, json!(0.25), "cubic", None).unwrap();
        c = add_event(&c, 0.3, "step").unwrap();
        let picks = vec![Pick { id: "bone/arm".into(), t: 0.2 }, Pick { id: "bone/arm".into(), t: 0.5 }, Pick { id: "value/stow".into(), t: 0.4 },
                         Pick { id: "event/step".into(), t: 0.3 }];
        let copied = copy_keys(&c, &picks);
        assert_eq!(copied["t0"], json!(0.2));
        let out = paste_keys(&c, &copied, 1.0).unwrap();
        let arm_t: Vec<f64> = out["tracks"][0]["keys"].as_array().unwrap().iter().map(time).collect();
        assert_eq!(arm_t.len(), 4);
        assert!((arm_t[2] - 1.0).abs() < 1e-12 && (arm_t[3] - 1.3).abs() < 1e-12, "{arm_t:?}");
        assert_eq!(out["tracks"][0]["keys"][3]["ease"], "bounce_out");
        assert_eq!(out["tracks"][0]["keys"][3]["q_local"], json!([0, h, 0, h]));
        assert!((time(&out["tracks"][1]["keys"][1]) - 1.2).abs() < 1e-12);
        assert_eq!(out["tracks"][1]["keys"][1]["handles"], json!(DEFAULT_HANDLES));
        assert!(out["events"].as_array().unwrap().iter().any(|e| e["name"] == "step" && (time(e) - 1.1).abs() < 1e-12));
        assert!(crate::clip::Clip::from_json(&out).is_ok());
        let over = paste_keys(&c, &copied, 0.5).unwrap();
        assert_eq!(over["tracks"][0]["keys"].as_array().unwrap().len(), 3, "0.2 stays, 0.5 takes the copied 0.2 key, 0.8 is new");
        assert_eq!(over["tracks"][0]["keys"][1]["q_local"], json!([0, 0, 0, 1]));
        assert!(paste_keys(&c, &copied, 0.21).is_none(), "0.21 snaps to the frame at 0.2: the same keys");
        let tail = paste_keys(&c, &copied, 1.9).unwrap();
        assert_eq!(tail["tracks"][0]["keys"].as_array().unwrap().len(), 3, "a key past the end is dropped");
        assert!(paste_keys(&c, &copied, 0.2).is_none(), "pasting on the same keys changes nothing");
        let other = empty_clip("q", 30.0, 2.0);
        let fresh = paste_keys(&other, &copied, 0.0).unwrap();
        assert_eq!(fresh["tracks"].as_array().unwrap().len(), 2);
        assert_eq!(apply_op(&c, &json!({"op": "paste", "picks": [{"id": "bone/arm", "t": 0.2}], "at": 1.0})).unwrap()["tracks"][0]["keys"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn move_snaps_to_the_nearest_frame_not_down() {
        let mut c = empty_clip("m", 10.0, 2.0);
        c = key_at(&c, &arm(), 0.0, json!([0, 0, 0, 1]), "linear", None).unwrap();
        let out = move_keys(&c, &pick("bone/arm", 0.0), 0.29);
        assert!((out["tracks"][0]["keys"][0]["t"].as_f64().unwrap() - 0.3).abs() < 1e-12);
    }

    fn take() -> Value {
        json!({"format": crate::clip::TAKE_FORMAT, "times": [0.0, 0.5], "names": ["jawOpen"], "weights": [[0.0], [1.0]]})
    }

    #[test]
    fn a_face_track_is_set_moved_kept_by_key_edits_and_removed() {
        let mut c = empty_clip("f", 30.0, 2.0);
        c = key_at(&c, &arm(), 0.0, json!([0, 0, 0, 1]), "linear", None).unwrap();
        c = apply_op(&c, &json!({"op": "face", "clip": "a.clip.json", "start": 0.5, "take": take()})).unwrap();
        assert_eq!(c["tracks"][1]["kind"], "face");
        let moved = apply_op(&c, &json!({"op": "face", "clip": "a.clip.json", "start": 1.0})).unwrap();
        assert_eq!(moved["tracks"][1]["start"], 1.0);
        assert_eq!(moved["tracks"][1]["take"], take());
        assert!(set_face(&moved, "a.clip.json", 1.0, None).unwrap().is_none());
        assert!(set_face(&empty_clip("x", 30.0, 1.0), "a", 0.0, None).is_err());
        for op in [json!({"op": "remove", "picks": [{"id": "bone/arm", "t": 0.0}]}), json!({"op": "move", "picks": [], "dt": 0.1}),
                   json!({"op": "ease", "picks": [], "ease": "step"}), json!({"op": "length", "length": 1.0, "fps": 30})] {
            let out = apply_op(&moved, &op).unwrap();
            let face: Vec<&Value> = out["tracks"].as_array().unwrap().iter().filter(|t| t["kind"] == "face").collect();
            assert_eq!(face, vec![&moved["tracks"][1]], "{op}");
            assert!(crate::clip::Clip::from_json(&out).is_ok(), "{op}");
        }
        let gone = apply_op(&moved, &json!({"op": "face_remove"})).unwrap();
        assert_eq!(gone["tracks"].as_array().unwrap().len(), 1);
        assert!(remove_face(&gone).is_none());
    }

    #[test]
    fn events_are_added_on_a_frame_picked_moved_and_removed_like_keys() {
        let mut c = empty_clip("e", 10.0, 2.0);
        c = add_event(&c, 0.52, "grip").unwrap();
        assert_eq!(c["events"], json!([{"t": 0.5, "name": "grip"}]));
        assert!(add_event(&c, 0.5, "grip").is_none());
        c = add_event(&c, 0.2, "step").unwrap();
        assert_eq!(c["events"][0]["name"], "step");
        let moved = move_keys(&c, &pick("event/grip", 0.5), 0.31);
        assert_eq!(moved["events"], json!([{"t": 0.2, "name": "step"}, {"t": 0.8, "name": "grip"}]));
        let onto = move_keys(&add_event(&c, 0.8, "grip").unwrap(), &pick("event/grip", 0.5), 0.3);
        assert_eq!(onto["events"], json!([{"t": 0.2, "name": "step"}, {"t": 0.8, "name": "grip"}]));
        let removed = remove_keys(&moved, &pick("event/step", 0.2));
        assert_eq!(removed["events"], json!([{"t": 0.8, "name": "grip"}]));
        assert!(crate::clip::Clip::from_json(&removed).is_ok());
    }
}
