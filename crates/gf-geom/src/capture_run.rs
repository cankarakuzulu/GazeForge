use serde_json::{Value, json};

use crate::capture::{self, Options, Take3};
use crate::clip_reduce::{self, EndCheck, Reduced, Tolerance};
use crate::rig::Rig;

pub struct Request {
    pub opts: Options,
    pub reduce: Option<Tolerance>,
    pub up_z: bool,
}

impl Default for Request {
    fn default() -> Self {
        Request { opts: Options { smooth_frames: 2.0, ground: true, ..Options::default() }, reduce: Some(Tolerance::default()), up_z: false }
    }
}

pub fn is_bvh(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".bvh")
}

pub fn read_take(name: &str, bytes: &[u8], req: &Request) -> Result<Take3, String> {
    if is_bvh(name) {
        let text = std::str::from_utf8(bytes).map_err(|_| format!("{name}: the BVH file is not UTF-8 text"))?;
        return Ok(crate::bvh::to_take(&crate::bvh::parse(text)?, req.up_z)?.take);
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("{name}: {e}"))?;
    capture::parse_take(&v, req.opts.min_vis)
}

pub fn reduced_report(r: &Reduced, t: &Tolerance, ends: Option<&EndCheck>) -> Value {
    let mut v = json!({"deg": t.deg, "mm": t.mm, "space": if ends.is_some() { "limb_ends" } else { "local" }, "keys_before": r.before, "keys_after": r.after, "tracks": r.tracks, "not_linear": r.skipped});
    if let Some(e) = ends {
        v["limb_ends"] = json!({"ends": e.ends, "max_deg": e.max_deg, "max_mm": e.max_mm, "rounds": e.rounds, "keys_added": e.keys_added, "unresolved": e.unresolved});
    }
    v
}

pub fn run(glb: &[u8], take: &Take3, req: &Request, glb_sha256: Option<&str>) -> Result<Value, String> {
    if take.frames.is_empty() {
        return Err("capture solve: the take has no frame with 3D points (p3)".into());
    }
    let rig = Rig::from_doc(&crate::glb::chunks(glb)?.0);
    let soles = if req.opts.ground { capture::soles_from_glb(glb, &rig)? } else { Vec::new() };
    let sole_points = soles.len();
    let opts = capture::Options { soles, ..req.opts.clone() };
    let mut solved = capture::solve(&rig, take, &opts)?;
    let reduced = match &req.reduce {
        Some(t) => {
            let (r, ends) = clip_reduce::reduce_limb_ends(&solved.clip, t, &rig)?;
            let report = reduced_report(&r, t, Some(&ends));
            solved.clip = r.clip;
            report
        }
        None => Value::Null,
    };
    if let Some(sha) = glb_sha256 {
        solved.clip["character"] = json!({"glb_sha256": sha});
    }
    crate::clip::Clip::from_json(&solved.clip)?;
    Ok(json!({"clip": solved.clip, "preset": solved.preset, "smooth_frames": req.opts.smooth_frames, "frames": take.frames.len(), "solved_frames": solved.frames,
              "skipped_frames": solved.skipped_frames, "keys": solved.keys, "ground": solved.ground, "sole_points": sole_points, "reduced": reduced}))
}

pub fn request_from_json(v: &Value) -> Result<Request, String> {
    let mut r = Request::default();
    let num = |k: &str, lo: f64, hi: f64| -> Result<Option<f64>, String> {
        match &v[k] {
            Value::Null => Ok(None),
            x => x.as_f64().filter(|n| (lo..=hi).contains(n)).map(Some).ok_or(format!("capture solve: {k} is a number from {lo} to {hi}")),
        }
    };
    let flag = |k: &str| -> Result<Option<bool>, String> {
        match &v[k] {
            Value::Null => Ok(None),
            x => x.as_bool().map(Some).ok_or(format!("capture solve: {k} is true or false")),
        }
    };
    if let Some(x) = num("smooth", 0.0, 30.0)? {
        r.opts.smooth_frames = x;
    }
    if let Some(x) = num("min_vis", 0.0, 1.0)? {
        r.opts.min_vis = x;
    }
    if let Some(x) = flag("ground")? {
        r.opts.ground = x;
    }
    if let Some(x) = flag("up_z")? {
        r.up_z = x;
    }
    if flag("reduce")? == Some(false) {
        r.reduce = None;
    }
    if let Some(t) = r.reduce.as_mut() {
        if let Some(x) = num("reduce_deg", 0.0, 45.0)? {
            t.deg = x;
        }
        if let Some(x) = num("reduce_mm", 0.0, 1000.0)? {
            t.mm = x;
        }
    }
    if let Some(n) = v["name"].as_str() {
        r.opts.name = n.to_string();
    }
    Ok(r)
}
