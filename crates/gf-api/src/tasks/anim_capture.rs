use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::Options;
use super::anim_clip::read_clip;
use gf_geom::capture;
use gf_geom::rig::Rig;

fn read_json(path: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn read_rig(path: &str) -> Result<(Rig, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    Ok((Rig::from_doc(&gf_geom::glb::chunks(&bytes)?.0), bytes))
}

pub fn solve_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-capture-solve", &[&["take", "character", "out", "name", "min-vis", "smooth", "ground", "reduce", "reduce-deg", "reduce-mm"]])?;
    let take_path = opts.get("take").ok_or("anim-capture-solve needs --take TAKE.json (gazeforge-take/1 with 3D points)")?;
    let character = opts.get("character").ok_or("anim-capture-solve needs --character CHARACTER.glb")?;
    let out = opts.get("out").ok_or("anim-capture-solve needs --out CLIP.json")?;
    let mut o = capture::Options { smooth_frames: 2.0, ground: true, ..capture::Options::default() };
    if let Some(v) = opts.get("min-vis") {
        o.min_vis = v.parse::<f64>().ok().filter(|x| (0.0..=1.0).contains(x)).ok_or(format!("anim-capture-solve: --min-vis is a number from 0 to 1 ({v})"))?;
    }
    if let Some(v) = opts.get("smooth") {
        o.smooth_frames = v.parse::<f64>().ok().filter(|x| (0.0..=30.0).contains(x)).ok_or(format!("anim-capture-solve: --smooth is a number of frames from 0 to 30 ({v})"))?;
    }
    if let Some(v) = opts.get("ground") {
        o.ground = match v.as_str() {
            "on" => true,
            "off" => false,
            _ => return Err(format!("anim-capture-solve: --ground is on or off ({v})")),
        };
    }
    if let Some(n) = opts.get("name") {
        o.name = n.clone();
    }
    let take = capture::parse_take(&read_json(take_path)?, o.min_vis)?;
    if take.frames.is_empty() {
        return Err(format!("anim-capture-solve: {take_path} has no frame with 3D points (p3)"));
    }
    let (rig, bytes) = read_rig(character)?;
    let reduce = match opts.get("reduce").map(String::as_str) {
        None | Some("on") => true,
        Some("off") => false,
        Some(v) => return Err(format!("anim-capture-solve: --reduce is on or off ({v})")),
    };
    let tol = tolerance(opts, "anim-capture-solve", "reduce-deg", "reduce-mm")?;
    let mut solved = capture::solve(&rig, &take, &o)?;
    let mut reduced = Value::Null;
    if reduce {
        let r = gf_geom::clip_reduce::reduce(&solved.clip, &tol)?;
        reduced = reduced_report(&r, &tol);
        solved.clip = r.clip;
    }
    solved.clip["character"] = json!({"glb_sha256": gf_core::hash::sha256_hex(&bytes)});
    gf_geom::clip::Clip::from_json(&solved.clip)?;
    std::fs::write(out, serde_json::to_string_pretty(&solved.clip).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "anim-capture-solve", "take": take_path, "character": character, "out": out, "preset": solved.preset, "smooth_frames": o.smooth_frames,
              "frames": take.frames.len(), "solved_frames": solved.frames, "skipped_frames": solved.skipped_frames, "keys": solved.keys, "ground": solved.ground, "reduced": reduced}))
}

fn tolerance(opts: &Options, cmd: &str, deg: &str, mm: &str) -> Result<gf_geom::clip_reduce::Tolerance, String> {
    let mut t = gf_geom::clip_reduce::Tolerance::default();
    if let Some(v) = opts.get(deg) {
        t.deg = v.parse::<f64>().ok().filter(|x| *x >= 0.0 && *x <= 45.0).ok_or(format!("{cmd}: --{deg} is degrees from 0 to 45 ({v})"))?;
    }
    if let Some(v) = opts.get(mm) {
        t.mm = v.parse::<f64>().ok().filter(|x| *x >= 0.0 && *x <= 1000.0).ok_or(format!("{cmd}: --{mm} is millimetres from 0 to 1000 ({v})"))?;
    }
    Ok(t)
}

fn reduced_report(r: &gf_geom::clip_reduce::Reduced, t: &gf_geom::clip_reduce::Tolerance) -> Value {
    json!({"deg": t.deg, "mm": t.mm, "keys_before": r.before, "keys_after": r.after, "tracks": r.tracks, "not_linear": r.skipped})
}

pub fn reduce_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-reduce", &[&["clip", "out", "deg", "mm"]])?;
    let path = opts.get("clip").ok_or("anim-reduce needs --clip CLIP.json")?;
    let out = opts.get("out").ok_or("anim-reduce needs --out CLIP.json")?;
    let clip = read_json(path)?;
    gf_geom::clip::Clip::from_json(&clip)?;
    let t = tolerance(opts, "anim-reduce", "deg", "mm")?;
    let r = gf_geom::clip_reduce::reduce(&clip, &t)?;
    gf_geom::clip::Clip::from_json(&r.clip)?;
    std::fs::write(out, serde_json::to_string_pretty(&r.clip).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "anim-reduce", "clip": path, "out": out, "reduced": reduced_report(&r, &t)}))
}

pub fn bvh_take_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-bvh-take", &[&["bvh", "out", "up"]])?;
    let path = opts.get("bvh").ok_or("anim-bvh-take needs --bvh FILE.bvh")?;
    let out = opts.get("out").ok_or("anim-bvh-take needs --out TAKE.json")?;
    let up_z = match opts.get("up").map(String::as_str) {
        None | Some("y") => false,
        Some("z") => true,
        Some(v) => return Err(format!("anim-bvh-take: --up is y or z ({v})")),
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let b = gf_geom::bvh::parse(&text)?;
    let i = gf_geom::bvh::to_take(&b, up_z)?;
    let frames: Vec<Value> = i.take.frames.iter().map(|(f, pts)| json!({"f": f, "p3": pts.iter().map(|p| p.map(|q| json!([q[0], q[1], q[2], 1.0])).unwrap_or(Value::Null)).collect::<Vec<_>>()})).collect();
    let take = json!({"format": capture::TAKE_FORMAT, "fps": i.take.fps, "points": i.take.names, "space": "world", "source": {"bvh": path, "preset": i.preset}, "frames": frames});
    std::fs::write(out, serde_json::to_string(&take).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    Ok(json!({"ok": true, "command": "anim-bvh-take", "bvh": path, "out": out, "preset": i.preset, "joints": i.joints, "frames": i.frames, "fps": i.take.fps, "missing": i.missing}))
}

pub fn compare_command(opts: &Options) -> Result<Value, String> {
    super::only(opts, "anim-compare", &[&["a", "b", "character", "bones", "out"]])?;
    let a = read_clip(opts.get("a").ok_or("anim-compare needs --a CLIP.json")?)?;
    let b = read_clip(opts.get("b").ok_or("anim-compare needs --b CLIP.json")?)?;
    let rig = opts.get("character").map(|c| read_rig(c).map(|r| r.0)).transpose()?;
    let only: Option<BTreeSet<String>> = opts.get("bones").map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect());
    let mut report = gf_geom::clip_compare::compare(&a, &b, rig.as_ref(), only.as_ref())?;
    if let Some(out) = opts.get("out") {
        std::fs::write(out, serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?).map_err(|e| format!("{out}: {e}"))?;
    }
    report["ok"] = json!(true);
    report["command"] = json!("anim-compare");
    report["a"] = json!(opts.get("a"));
    report["b"] = json!(opts.get("b"));
    Ok(report)
}
