use std::sync::Arc;

use eframe::egui;
use gf_geom::clip::{Clip, EASES, Ease};
use gf_geom::clip_edit::{self, Pick};
use serde_json::{Value, json};

use crate::browse::{self, Pick as FilePick};
use crate::i18n::{tr, trf};
use crate::pose_panel::SPEEDS;
use crate::studio::Studio;
use crate::world::World;

const ROW_H: f32 = 14.0;
const LABEL_W: f32 = 150.0;
const RULER_H: f32 = 16.0;
const CURVE: egui::Vec2 = egui::vec2(200.0, 130.0);
const REACH_TARGETS: [&str; 3] = ["point", "bone", "lock"];

impl World {
    pub fn anim_compiled(&mut self) {
        match Clip::from_json(&self.body.clip) {
            Ok(c) => {
                self.body.compiled = Some(c);
                self.body.clip_error.clear();
            }
            Err(e) => {
                self.body.compiled = None;
                self.body.clip_error = e;
            }
        }
    }

    pub fn anim_edit(&mut self, next: Value, label: String, keep_picks: bool) -> Result<(), String> {
        if next == *self.body.clip {
            return Ok(());
        }
        Clip::from_json(&next).map_err(|e| trf("anim.error.clip", &[("reason", &e)]))?;
        self.journal_flush();
        self.pose_edit(label, |_| {});
        self.body.clip = Arc::new(next);
        self.anim_compiled();
        let b = &mut self.body;
        if !keep_picks {
            b.picks.clear();
        }
        let clip = b.clip.clone();
        b.picks.retain(|p| clip_edit::has_pick(&clip, p));
        b.t = b.t.min(b.length());
        let label = b.label.clone();
        self.pose_show_sample();
        self.body.label = label;
        self.pose_resnap();
        Ok(())
    }

    fn pose_resnap(&mut self) {
        let b = &mut self.body;
        b.shown_sample = false;
        if let Some(s) = b.states.get_mut(&b.rev) {
            s.degrees = b.degrees.clone();
            s.moves = b.moves.clone();
            s.clip = b.clip.clone();
        }
    }

    pub fn anim_key_bones(&mut self, names: &[String], label: String) {
        let mut next = (*self.body.clip).clone();
        let t = self.body.t;
        for n in names {
            let Some((q, mv)) = self.body.bone_value(n) else { continue };
            if let Some(c) = clip_edit::key_at(&next, &json!({"kind": "bone", "bone": n}), t, json!(q), "linear", None) {
                next = c;
            }
            if let Some(m) = mv
                && let Some(c) = clip_edit::key_at(&next, &json!({"kind": "move", "bone": n}), t, json!(m), "linear", None)
            {
                next = c;
            }
        }
        if let Err(e) = self.anim_edit(next, label, true) {
            self.body.message = e;
        }
    }

    pub fn anim_key_bone(&mut self) {
        let bone = self.body.bone.clone();
        if bone.is_empty() {
            return;
        }
        let label = trf("anim.undo_key", &[("bone", &bone), ("t", &format!("{:.3}", self.body.t))]);
        self.anim_key_bones(&[bone], label);
    }

    pub fn anim_key_all(&mut self) {
        let names = self.body.posed_bones();
        let label = trf("anim.undo_key_all", &[("t", &format!("{:.3}", self.body.t))]);
        self.anim_key_bones(&names, label);
    }

    pub fn anim_key_reach(&mut self) -> Result<(), String> {
        let c = self.body.character.clone().ok_or("no character is loaded")?;
        let b = &self.body;
        let node = |n: &str| c.by_name.get(n).copied().ok_or_else(|| format!("the character has no single node named {n}"));
        let e = node(&b.reach_end)?;
        let g = c.globals(&b.pose());
        let p = [g[e][3], g[e][7], g[e][11]];
        let target = match b.reach_target.as_str() {
            "lock" => json!({"lock": true}),
            "bone" => {
                let m = gf_geom::rig::inv4(&g[node(&b.reach_bone)?]).ok_or_else(|| format!("bone {} has a matrix with no inverse", b.reach_bone))?;
                let offset: [f64; 3] = std::array::from_fn(|r| m[r * 4] * p[0] + m[r * 4 + 1] * p[1] + m[r * 4 + 2] * p[2] + m[r * 4 + 3]);
                json!({"bone": b.reach_bone, "offset": offset})
            }
            _ => json!({"point": p}),
        };
        let value = json!({"target": target, "swivel": b.reach_swivel, "weight": b.reach_weight.clamp(0.0, 1.0)});
        let mut spec = json!({"kind": "reach", "chain_end": b.reach_end});
        if b.reach_keep {
            spec["keep_end"] = json!(true);
        }
        let label = trf("anim.undo_key_reach", &[("bone", &b.reach_end), ("t", &format!("{:.3}", b.t))]);
        match clip_edit::key_at(&b.clip, &spec, b.t, value, "linear", None) {
            Some(next) => self.anim_edit(next, label, true),
            None => Ok(()),
        }
    }

    pub fn anim_key_weight(&mut self) -> Result<(), String> {
        let b = &self.body;
        if b.morph_mesh.is_empty() || b.morph_target.is_empty() {
            return Ok(());
        }
        let spec = json!({"kind": "weight", "mesh": b.morph_mesh, "target": b.morph_target});
        let label = trf("anim.undo_key_weight", &[("target", &b.morph_target), ("mesh", &b.morph_mesh), ("t", &format!("{:.3}", b.t))]);
        match clip_edit::key_at(&b.clip, &spec, b.t, json!(b.morph_value), "linear", None) {
            Some(next) => self.anim_edit(next, label, true),
            None => Ok(()),
        }
    }

    pub fn anim_preview_weight(&mut self) {
        let b = &mut self.body;
        if b.morph_mesh.is_empty() || b.morph_target.is_empty() {
            return;
        }
        b.morph_weights.insert((b.morph_mesh.clone(), b.morph_target.clone()), b.morph_value);
        b.dirty = true;
    }

    pub fn anim_key_value(&mut self) -> Result<(), String> {
        let b = &self.body;
        let name = b.value_name.trim().to_string();
        if name.is_empty() {
            return Ok(());
        }
        let label = trf("anim.undo_key_value", &[("name", &name), ("t", &format!("{:.3}", b.t))]);
        match clip_edit::key_at(&b.clip, &json!({"kind": "value", "name": name}), b.t, json!(b.value_number), "linear", None) {
            Some(next) => self.anim_edit(next, label, true),
            None => Ok(()),
        }
    }

    pub fn anim_add_event(&mut self) -> Result<(), String> {
        let b = &self.body;
        let name = b.event_name.trim().to_string();
        if name.is_empty() {
            return Ok(());
        }
        let label = trf("anim.undo_event", &[("name", &name), ("t", &format!("{:.3}", b.t))]);
        match clip_edit::add_event(&b.clip, b.t, &name) {
            Some(next) => self.anim_edit(next, label, true),
            None => Ok(()),
        }
    }

    pub fn anim_face_load(&mut self, path: &str) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let take: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |f| f.to_string_lossy().to_string());
        let Some(next) = clip_edit::set_face(&self.body.clip, &name, self.body.face_start, Some(&take))? else { return Ok(()) };
        let clip = Clip::from_json(&next).map_err(|e| trf("anim.error.clip", &[("reason", &e)]))?;
        clip.sample(0.0, self.body.character.as_ref().map(|c| &c.rig))?;
        self.anim_edit(next, trf("anim.undo_face", &[("name", &name)]), true)
    }

    pub fn anim_face_start(&mut self, start: f64) -> Result<(), String> {
        let Some(name) = self.body.face_track().and_then(|t| t["clip"].as_str().map(str::to_string)) else {
            return Err(tr("anim.error.no_face").to_string());
        };
        match clip_edit::set_face(&self.body.clip, &name, start, None)? {
            Some(next) => self.anim_edit(next, trf("anim.undo_face_start", &[("start", &format!("{start:.3}"))]), true),
            None => Ok(()),
        }
    }

    pub fn anim_face_remove(&mut self) -> Result<(), String> {
        match clip_edit::remove_face(&self.body.clip) {
            Some(next) => self.anim_edit(next, tr("anim.undo_face_remove").to_string(), true),
            None => Ok(()),
        }
    }

    pub fn anim_delete(&mut self) {
        if self.body.picks.is_empty() {
            return;
        }
        let next = clip_edit::remove_keys(&self.body.clip, &self.body.picks);
        let label = trf("anim.undo_delete", &[("n", &self.body.picks.len())]);
        if let Err(e) = self.anim_edit(next, label, false) {
            self.body.message = e;
        }
    }

    pub fn anim_copy(&mut self) {
        if self.body.picks.is_empty() {
            return;
        }
        let copied = clip_edit::copy_keys(&self.body.clip, &self.body.picks);
        let n = copied["tracks"].as_array().into_iter().flatten().map(|t| t["keys"].as_array().map_or(0, Vec::len)).sum::<usize>()
            + copied["events"].as_array().map_or(0, Vec::len);
        self.body.message = trf("anim.copied_keys", &[("n", &n)]);
        self.body.copied = Some(copied);
    }

    pub fn anim_paste(&mut self) {
        let Some(copied) = self.body.copied.clone() else { return };
        let t = self.body.t;
        if let Some(next) = clip_edit::paste_keys(&self.body.clip, &copied, t)
            && let Err(e) = self.anim_edit(next, trf("anim.undo_paste", &[("t", &format!("{t:.3}"))]), false)
        {
            self.body.message = e;
        }
    }

    pub fn anim_set_ease(&mut self, ease: &str, handles: Option<[f64; 4]>, label: String) {
        if self.body.picks.is_empty() {
            return;
        }
        let next = clip_edit::set_ease(&self.body.clip, &self.body.picks, ease, handles);
        if let Err(e) = self.anim_edit(next, label, true) {
            self.body.message = e;
        }
    }

    pub fn anim_move(&mut self, dt: f64) {
        if self.body.picks.is_empty() || dt == 0.0 {
            return;
        }
        let next = clip_edit::move_keys(&self.body.clip, &self.body.picks, dt);
        let n = self.body.picks.len();
        let (rate, len) = (self.body.fps(), self.body.length());
        let snap = |t: f64| ((t * rate).round() / rate).clamp(0.0, len);
        self.body.picks = self.body.picks.iter().map(|p| Pick { id: p.id.clone(), t: snap(p.t + dt) }).collect();
        if let Err(e) = self.anim_edit(next, trf("anim.undo_move", &[("n", &n)]), true) {
            self.body.message = e;
        }
    }

    pub fn anim_rename(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() || Some(name) == self.body.clip["name"].as_str() {
            return;
        }
        let mut next = (*self.body.clip).clone();
        next["name"] = json!(name);
        let _ = self.anim_edit(next, tr("anim.undo_name").to_string(), true);
    }

    pub fn anim_length(&mut self, length: f64, fps: f64) {
        let fps = fps.round();
        if length.is_nan() || length <= 0.0 || !(1.0..=240.0).contains(&fps) || (length == self.body.length() && fps == self.body.fps()) {
            return;
        }
        let next = clip_edit::set_length(&self.body.clip, length, fps);
        let _ = self.anim_edit(next, tr("anim.undo_length").to_string(), false);
    }

    pub fn anim_new(&mut self) {
        let name = self.body.clip["name"].as_str().unwrap_or("clip").to_string();
        let next = clip_edit::empty_clip(&name, self.body.fps(), self.body.length());
        let _ = self.anim_edit(next, tr("anim.undo_new").to_string(), false);
    }

    pub fn anim_load_file(&mut self, path: &str) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |f| f.to_string_lossy().to_string());
        self.anim_edit(v, trf("anim.undo_load", &[("name", &name)]), false)
    }

    pub fn anim_retarget(&mut self, clip_path: &str, from_path: &str) -> Result<(), String> {
        let c = self.body.character.clone().ok_or_else(|| tr("pose.status_empty").to_string())?;
        let text = std::fs::read_to_string(clip_path).map_err(|e| format!("{clip_path}: {e}"))?;
        let clip: Value = serde_json::from_str(&text).map_err(|e| format!("{clip_path}: {e}"))?;
        let from = std::fs::read(from_path).map_err(|e| format!("{from_path}: {e}"))?;
        let file = |p: &str| std::path::Path::new(p).file_name().map_or_else(|| p.to_string(), |f| f.to_string_lossy().to_string());
        if clip["character"]["glb_sha256"].as_str().is_some_and(|made| made != gf_core::hash::sha256_hex(&from)) {
            return Err(trf("anim.error.retarget_other", &[("file", &file(from_path))]));
        }
        let mut r = gf_geom::clip_retarget::retarget_docs(&clip, &gf_geom::glb::chunks(&from)?.0, &gf_geom::glb::chunks(&c.bytes)?.0)?;
        self.anim_edit(r["clip"].take(), trf("anim.undo_retarget", &[("name", &file(clip_path))]), false)?;
        let skipped: Vec<String> = r["skipped"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        let scale = r["scale"].as_f64().unwrap_or(1.0);
        self.body.message = if skipped.is_empty() {
            trf("anim.retarget_done", &[("scale", &format!("{scale:.3}"))])
        } else {
            trf("anim.retarget_skipped", &[("n", &skipped.len()), ("list", &skipped.iter().take(6).cloned().collect::<Vec<_>>().join(", "))])
        };
        self.body.retarget_report = r;
        Ok(())
    }

    pub fn anim_capture(&mut self, take_path: &str, up_z: bool) -> Result<(), String> {
        let c = self.body.character.clone().ok_or_else(|| tr("pose.status_empty").to_string())?;
        let bytes = std::fs::read(take_path).map_err(|e| format!("{take_path}: {e}"))?;
        let file = std::path::Path::new(take_path).file_name().map_or_else(|| take_path.to_string(), |f| f.to_string_lossy().to_string());
        let stem = std::path::Path::new(take_path).file_stem().map_or_else(|| "capture".to_string(), |f| f.to_string_lossy().to_string());
        let req = gf_geom::capture_run::request_from_json(&json!({"up_z": up_z, "name": stem}))?;
        let failed = |e: String| trf("anim.error.capture", &[("reason", &e)]);
        let take = gf_geom::capture_run::read_take(take_path, &bytes, &req).map_err(failed)?;
        let rig = gf_geom::rig::Rig::from_doc(&gf_geom::glb::chunks(&c.bytes)?.0);
        let mut r = gf_geom::capture_run::run(&rig, &take, &req, None).map_err(failed)?;
        self.anim_edit(r["clip"].take(), trf("anim.undo_capture", &[("name", &file)]), false)?;
        if let Some(o) = r.as_object_mut() {
            o.remove("clip");
        }
        let skipped = r["skipped_frames"].as_array().map_or(0, Vec::len);
        let keys = r["reduced"]["keys_after"].as_u64().unwrap_or_else(|| r["keys"].as_object().map_or(0, |k| k.values().filter_map(Value::as_u64).sum()));
        let frames = r["solved_frames"].as_u64().unwrap_or(0);
        self.body.message = if skipped > 0 {
            trf("anim.capture_skipped", &[("frames", &frames), ("keys", &keys), ("skipped", &skipped)])
        } else {
            trf("anim.capture_done", &[("frames", &frames), ("keys", &keys)])
        };
        self.body.capture_report = r;
        Ok(())
    }

    pub fn anim_import(&mut self, animation: &str) -> Result<(), String> {
        let c = self.body.character.clone().ok_or_else(|| tr("pose.status_empty").to_string())?;
        let (clip, report) = gf_api::tasks::anim_clip::import_clip(&c.bytes, animation, None, false)?;
        let n = report["ignored"].as_array().map_or(0, Vec::len);
        self.anim_edit(clip.to_json(), trf("anim.undo_import", &[("name", &animation)]), false)?;
        self.body.message = if n > 0 { trf("anim.ignored_channels", &[("n", &n)]) } else { String::new() };
        Ok(())
    }

    pub fn anim_file_value(&self) -> Value {
        let mut v = (*self.body.clip).clone();
        if let Some(c) = &self.body.character {
            v["character"] = json!({"glb_sha256": c.sha256});
        }
        v
    }

    pub fn anim_save(&self, path: &str) -> Result<(), String> {
        std::fs::write(path, serde_json::to_string_pretty(&self.anim_file_value()).map_err(|e| e.to_string())?).map_err(|e| format!("{path}: {e}"))
    }

    pub fn anim_export(&self, path: &str) -> Result<usize, String> {
        let c = self.body.character.clone().ok_or_else(|| tr("pose.status_empty").to_string())?;
        let clip = gf_geom::clip::Clip::from_json(&self.anim_file_value())?;
        let (bytes, _) = gf_geom::clip_glb::bake(&c.bytes, &clip, self.body.clip["name"].as_str().unwrap_or("clip"))?;
        std::fs::write(path, &bytes).map_err(|e| format!("{path}: {e}"))?;
        Ok(bytes.len())
    }

    pub fn anim_script(&mut self, step: &Value) -> Result<Value, String> {
        let text = |k: &str| step[k].as_str();
        let num = |k: &str| step[k].as_f64();
        self.body_pose_poll();
        match text("do").unwrap_or_default() {
            "load" => self.anim_load_file(text("path").ok_or("anim load needs path")?)?,
            "import" => self.anim_import(text("name").ok_or("anim import needs name")?)?,
            "retarget" => {
                self.anim_retarget(text("clip").ok_or("anim retarget needs clip")?, text("from").ok_or("anim retarget needs from")?)?;
                let r = &self.body.retarget_report;
                return Ok(json!({"scale": r["scale"], "skipped": r["skipped"], "renamed": r["renamed"], "clip": *self.body.clip, "rev": self.body.rev}));
            }
            "capture" => {
                self.anim_capture(text("path").ok_or("anim capture needs path")?, step["up_z"].as_bool().unwrap_or(false))?;
                return Ok(json!({"report": self.body.capture_report, "clip": *self.body.clip, "rev": self.body.rev}));
            }
            "time" => {
                self.pose_play(false);
                self.pose_set_time(num("t").ok_or("anim time needs t")?);
            }
            "key_bone" => self.anim_key_bone(),
            "key_all" => self.anim_key_all(),
            "key_reach" => {
                let b = &mut self.body;
                if let Some(v) = text("end") {
                    b.reach_end = v.into();
                }
                if let Some(v) = text("target") {
                    b.reach_target = v.into();
                }
                if let Some(v) = text("bone") {
                    b.reach_bone = v.into();
                }
                if let Some(v) = num("swivel") {
                    b.reach_swivel = v;
                }
                if let Some(v) = num("weight") {
                    b.reach_weight = v;
                }
                if let Some(v) = step["keep_end"].as_bool() {
                    b.reach_keep = v;
                }
                self.anim_key_reach()?;
            }
            "weight" | "key_weight" => {
                let b = &mut self.body;
                if let Some(v) = text("mesh") {
                    b.morph_mesh = v.into();
                }
                if let Some(v) = text("target") {
                    b.morph_target = v.into();
                }
                if let Some(v) = num("v") {
                    b.morph_value = v;
                }
                if text("do") == Some("weight") {
                    self.anim_preview_weight();
                } else {
                    self.anim_key_weight()?;
                }
            }
            "key_value" => {
                if let Some(v) = text("name") {
                    self.body.value_name = v.into();
                }
                if let Some(v) = num("v") {
                    self.body.value_number = v;
                }
                self.anim_key_value()?;
            }
            "event" => {
                if let Some(v) = text("name") {
                    self.body.event_name = v.into();
                }
                self.anim_add_event()?;
            }
            "face" => {
                if let Some(v) = num("start") {
                    self.body.face_start = v;
                }
                self.anim_face_load(text("path").ok_or("anim face needs path")?)?;
            }
            "face_start" => self.anim_face_start(num("start").ok_or("anim face_start needs start")?)?,
            "face_remove" => self.anim_face_remove()?,
            "auto" => self.body.auto = step["on"] != false,
            "pick" => {
                let p = Pick { id: text("id").ok_or("anim pick needs id")?.to_string(), t: num("t").ok_or("anim pick needs t")? };
                if step["add"] == true {
                    self.body.picks.push(p);
                } else {
                    self.body.picks = vec![p];
                }
            }
            "ease" => {
                let ease = text("ease").ok_or("anim ease needs ease")?.to_string();
                let handles = step["handles"].as_array().filter(|a| a.len() == 4).map(|a| std::array::from_fn(|k| a[k].as_f64().unwrap_or(0.0)));
                let label = if handles.is_some() && ease == "cubic" { tr("anim.undo_handles").to_string() } else { trf("anim.undo_ease", &[("ease", &tr(&format!("anim.ease.{ease}")))]) };
                self.anim_set_ease(&ease, handles, label);
            }
            "move" => self.anim_move(num("dt").ok_or("anim move needs dt")?),
            "delete" => self.anim_delete(),
            "copy" => self.anim_copy(),
            "paste" => self.anim_paste(),
            "rename" => self.anim_rename(text("name").ok_or("anim rename needs name")?),
            "length" => self.anim_length(num("length").unwrap_or(self.body.length()), num("fps").unwrap_or(self.body.fps())),
            "new" => self.anim_new(),
            "save" => self.anim_save(text("path").ok_or("anim save needs path")?)?,
            "export" => {
                let n = self.anim_export(text("path").ok_or("anim export needs path")?)?;
                return Ok(json!({"bytes": n}));
            }
            "play" => {
                self.pose_play(true);
                let frames = step["frames"].as_u64().unwrap_or(30);
                let dt = num("dt").unwrap_or(1.0 / 60.0);
                for _ in 0..frames {
                    if !self.body.playing {
                        break;
                    }
                    self.pose_advance(dt);
                }
                self.pose_play(false);
            }
            "sample" => {
                let clip = self.body.compiled.as_ref().ok_or("the clip does not compile")?;
                let rig = self.body.character.as_ref().map(|c| &c.rig);
                let s = clip.sample(num("t").unwrap_or(self.body.t), rig)?;
                let weights: Vec<Value> = s.weights.iter().map(|((m, t), v)| json!({"mesh": m, "target": t, "v": v})).collect();
                return Ok(json!({"rotations": s.rotations, "translations": s.translations, "weights": weights, "values": s.values, "face": s.face}));
            }
            "state" => {}
            other => return Err(format!("unknown anim step {other:?} (load, import, time, key_bone, key_all, key_reach, weight, key_weight, key_value, event, face, face_start, face_remove, auto, pick, ease, move, delete, rename, length, new, save, play, sample, state)")),
        }
        self.body_pose_poll();
        let picks: Vec<Value> = self.body.picks.iter().map(|p| json!({"id": p.id, "t": p.t})).collect();
        Ok(json!({"t": self.body.t, "playing": self.body.playing, "picks": picks, "clip": *self.body.clip, "message": self.body.message, "rev": self.body.rev}))
    }
}

impl Studio<'_> {
    pub fn pose_panel(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(tr("panel.pose")).id_salt("body_pose").default_open(false).show(ui, |ui| {
            ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "pose.character", &mut self.world.body.path, tr("pose.load_character"), FilePick::Open(".glb".into())));
            ui.horizontal(|ui| {
                let path = self.world.body.path.clone();
                if ui.add_enabled(self.world.body.loading.is_none(), egui::Button::new(tr("pose.load"))).clicked() {
                    self.world.pose_load(&path);
                }
                if self.world.body.loading.is_some() {
                    ui.spinner();
                }
            });
            ui.label(egui::RichText::new(&self.world.body.status).weak());
            let Some(c) = self.world.body.character.clone() else { return };
            let names = c.bone_names();
            ui.horizontal(|ui| {
                ui.label(tr("pose.bone"));
                let shown = if self.world.body.bone.is_empty() { tr("pose.bone_none").to_string() } else { self.world.body.bone.clone() };
                egui::ComboBox::from_id_salt("pose_bone").width(180.0).selected_text(shown).show_ui(ui, |ui| {
                    for n in &names {
                        let posed = self.world.body.degrees.contains_key(n) || self.world.body.moves.contains_key(n);
                        let text = if posed { format!("{n} •") } else { n.clone() };
                        if ui.selectable_label(self.world.body.bone == *n, text).clicked() {
                            self.world.body.bone = n.clone();
                            self.world.body.dirty = true;
                        }
                    }
                });
                if ui.checkbox(&mut self.world.body.joints_shown, tr("pose.show_joints")).changed() {
                    self.world.body.dirty = true;
                }
            });
            let bone = self.world.body.bone.clone();
            if !bone.is_empty() {
                let mut d = self.world.body.current(&bone);
                let mut changed = false;
                let mut done = false;
                ui.horizontal(|ui| {
                    for (k, axis) in ["x", "y", "z"].iter().enumerate() {
                        ui.label(tr(&format!("pose.axis.{axis}")));
                        let r = ui.add(egui::DragValue::new(&mut d[k]).range(-180.0..=180.0).speed(0.5).max_decimals(2).suffix("°"));
                        changed |= r.changed();
                        if r.drag_started() || r.gained_focus() {
                            self.world.journal_flush();
                        }
                        done |= r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus());
                    }
                });
                if changed {
                    self.world.pose_set_bone(&bone, d);
                }
                if done {
                    self.world.pose_edited(vec![bone.clone()]);
                }
                ui.horizontal(|ui| {
                    if ui.button(tr("pose.reset_bone")).clicked() {
                        self.world.pose_reset(Some(&bone));
                        self.world.pose_edited(vec![bone.clone()]);
                    }
                    if ui.button(tr("pose.reset_all")).clicked() {
                        let all = self.world.body.posed_bones();
                        self.world.pose_reset(None);
                        self.world.pose_edited(all);
                    }
                });
            }
            self.pose_tools_ui(ui);
            ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "pose.file", &mut self.world.body.pose_file, tr("pose.load_pose"), FilePick::Open(".json".into())));
            ui.horizontal(|ui| {
                let path = self.world.body.pose_file.trim().to_string();
                if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("pose.load_pose"))).clicked()
                    && let Err(e) = self.world.pose_load_file(&path)
                {
                    self.world.body.message = e;
                }
                if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("pose.save"))).clicked()
                    && let Some(v) = self.world.pose_file_value()
                    && let Err(e) = std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap_or_default())
                {
                    self.world.body.message = e.to_string();
                }
            });
            egui::CollapsingHeader::new(tr("anim.title")).id_salt("body_anim").default_open(true).show(ui, |ui| self.anim_section(ui, &c));
            if !self.world.body.message.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, &self.world.body.message);
            }
            if self.world.body.playing {
                ui.ctx().request_repaint();
            }
        });
    }

    fn anim_section(&mut self, ui: &mut egui::Ui, c: &crate::body_pose::Character) {
        ui.label(egui::RichText::new(if c.animations.is_empty() { tr("anim.status_no_animations").to_string() } else { trf("anim.status_animations", &[("n", &c.animations.len())]) }).weak());
        if !c.animations.is_empty() {
            ui.label(tr("anim.from_character"));
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("anim_import").width(160.0).selected_text(self.world.body.import_name.clone()).show_ui(ui, |ui| {
                    for a in &c.animations {
                        ui.selectable_value(&mut self.world.body.import_name, a.clone(), a);
                    }
                });
                if ui.button(tr("anim.import")).clicked() {
                    let name = self.world.body.import_name.clone();
                    if let Err(e) = self.world.anim_import(&name) {
                        self.world.body.message = e;
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label(tr("anim.name"));
            let current = self.world.body.clip["name"].as_str().unwrap_or_default().to_string();
            let id = egui::Id::new("anim_name_edit");
            let mut buf = ui.data(|d| d.get_temp::<String>(id)).unwrap_or(current.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut buf).desired_width(120.0));
            if r.lost_focus() {
                self.world.anim_rename(&buf);
                ui.data_mut(|d| d.remove::<String>(id));
            } else if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, buf));
            }
        });
        ui.horizontal(|ui| {
            let lid = egui::Id::new("anim_length_edit");
            let (mut fps, mut len) = ui.data(|d| d.get_temp::<(f64, f64)>(lid)).unwrap_or((self.world.body.fps(), self.world.body.length()));
            ui.label(tr("anim.fps"));
            let a = ui.add(egui::DragValue::new(&mut fps).range(1.0..=240.0).speed(0.2).max_decimals(0));
            ui.label(tr("anim.length"));
            let b = ui.add(egui::DragValue::new(&mut len).range(0.05..=600.0).speed(0.01).max_decimals(3));
            let finished = a.drag_stopped() || a.lost_focus() || b.drag_stopped() || b.lost_focus() || ((a.changed() || b.changed()) && !a.dragged() && !b.dragged() && !a.has_focus() && !b.has_focus());
            if finished {
                ui.data_mut(|d| d.remove::<(f64, f64)>(lid));
                self.world.anim_length(len, fps);
            } else if a.changed() || b.changed() || a.has_focus() || b.has_focus() || a.dragged() || b.dragged() {
                ui.data_mut(|d| d.insert_temp(lid, (fps, len)));
            }
        });
        ui.horizontal(|ui| {
            let playing = self.world.body.playing;
            if ui.add_enabled(self.world.body.compiled.is_some(), egui::Button::new(if playing { tr("anim.pause") } else { tr("anim.play") })).clicked() {
                self.world.pose_play(!playing);
            }
            ui.checkbox(&mut self.world.body.looping, tr("anim.loop"));
            let b = &mut self.world.body;
            egui::ComboBox::from_id_salt("anim_speed").width(56.0).selected_text(format!("{}x", b.speed)).show_ui(ui, |ui| {
                for s in SPEEDS {
                    ui.selectable_value(&mut b.speed, s, format!("{s}x"));
                }
            }).response.on_hover_text(tr("anim.speed"));
        });
        let mut t = self.world.body.t;
        let len = self.world.body.length();
        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(80.0);
        if ui.add(egui::Slider::new(&mut t, 0.0..=len).max_decimals(3).suffix(" s")).on_hover_text(tr("anim.time")).changed() {
            self.world.pose_play(false);
            self.world.pose_set_time(t);
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.world.body.bone.is_empty(), egui::Button::new(tr("anim.key_bone"))).on_hover_text(tr("anim.key_bone_tip")).clicked() {
                self.world.anim_key_bone();
            }
            if ui.button(tr("anim.key_all")).on_hover_text(tr("anim.key_all_tip")).clicked() {
                self.world.anim_key_all();
            }
            ui.checkbox(&mut self.world.body.auto, tr("anim.auto_key")).on_hover_text(tr("anim.auto_key_tip"));
            if ui.add_enabled(!self.world.body.picks.is_empty(), egui::Button::new(tr("anim.delete_keys"))).clicked() {
                self.world.anim_delete();
            }
            if ui.add_enabled(!self.world.body.picks.is_empty(), egui::Button::new(tr("anim.copy_keys"))).on_hover_text(tr("anim.copy_keys_tip")).clicked() {
                self.world.anim_copy();
            }
            if ui.add_enabled(self.world.body.copied.is_some(), egui::Button::new(tr("anim.paste_keys"))).on_hover_text(tr("anim.paste_keys_tip")).clicked() {
                self.world.anim_paste();
            }
        });
        self.reach_rows(ui, c);
        self.morph_rows(ui, c);
        self.key_sheet(ui);
        let picks = self.world.body.picks.len();
        ui.label(egui::RichText::new(if picks > 0 { trf("anim.keys_picked", &[("n", &picks)]) } else { tr("anim.no_keys_picked").to_string() }).weak());
        let first = self.world.body.first_pick();
        ui.horizontal(|ui| {
            ui.label(tr("anim.ease"));
            let current = first.as_ref().and_then(|k| k["ease"].as_str()).unwrap_or("linear").to_string();
            ui.add_enabled_ui(picks > 0, |ui| {
                egui::ComboBox::from_id_salt("anim_ease").width(150.0).selected_text(tr(&format!("anim.ease.{current}"))).show_ui(ui, |ui| {
                    for e in EASES {
                        if ui.selectable_label(current == e, tr(&format!("anim.ease.{e}"))).clicked() && current != e {
                            let label = trf("anim.undo_ease", &[("ease", &tr(&format!("anim.ease.{e}")))]);
                            self.world.anim_set_ease(e, None, label);
                        }
                    }
                });
            });
        });
        self.curve_view(ui, first.as_ref());
        ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "anim.file", &mut self.world.body.clip_file, tr("anim.load"), FilePick::Open(".json".into())));
        ui.horizontal(|ui| {
            let path = self.world.body.clip_file.trim().to_string();
            if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("anim.load"))).clicked()
                && let Err(e) = self.world.anim_load_file(&path)
            {
                self.world.body.message = e;
            }
            if ui.button(tr("anim.new")).clicked() {
                self.world.anim_new();
            }
        });
        ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "anim.retarget_clip", &mut self.world.body.retarget_clip, tr("anim.retarget_clip"), FilePick::Open(".json".into())));
        ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "anim.retarget_from", &mut self.world.body.retarget_from, tr("anim.retarget_from"), FilePick::Open(".glb".into())));
        let (clip_path, from_path) = (self.world.body.retarget_clip.trim().to_string(), self.world.body.retarget_from.trim().to_string());
        let ready = !clip_path.is_empty() && !from_path.is_empty();
        if ui.add_enabled(ready, egui::Button::new(tr("anim.retarget"))).on_hover_text(tr("anim.retarget_tip")).on_disabled_hover_text(tr("anim.retarget_need")).clicked()
            && let Err(e) = self.world.anim_retarget(&clip_path, &from_path)
        {
            self.world.body.message = e;
        }
        ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "anim.capture_file", &mut self.world.body.capture_file, tr("anim.capture_file"), FilePick::Open(".json .bvh".into())));
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.world.body.capture_up_z, tr("anim.capture_up_z")).on_hover_text(tr("anim.capture_up_z_tip"));
            let take_path = self.world.body.capture_file.trim().to_string();
            let up_z = self.world.body.capture_up_z;
            if ui.add_enabled(!take_path.is_empty(), egui::Button::new(tr("anim.capture"))).on_hover_text(tr("anim.capture_tip")).on_disabled_hover_text(tr("anim.capture_need")).clicked()
                && let Err(e) = self.world.anim_capture(&take_path, up_z)
            {
                self.world.body.message = e;
            }
        });
        let suggested = format!("{}.anim.json", self.world.body.clip["name"].as_str().unwrap_or("clip"));
        ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "anim.save", &mut self.world.body.save_file, &suggested, FilePick::Save(".anim.json".into())));
        let path = self.world.body.save_file.trim().to_string();
        if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("anim.save"))).clicked() {
            self.world.body.message = self.world.anim_save(&path).err().unwrap_or_default();
        }
        let stem = std::path::Path::new(&self.world.body.path).file_stem().and_then(|x| x.to_str()).unwrap_or("character").to_string();
        let suggested = format!("{stem}_{}.glb", self.world.body.clip["name"].as_str().unwrap_or("clip"));
        ui.horizontal(|ui| browse::field(ui, &mut self.s.browse, "anim.export_glb", &mut self.world.body.export_file, &suggested, FilePick::Save(".glb".into())));
        let path = self.world.body.export_file.trim().to_string();
        if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("anim.export_glb"))).on_hover_text(tr("anim.export_glb_tip")).clicked() {
            self.world.body.message = self.world.anim_export(&path).err().unwrap_or_default();
        }
        if !self.world.body.clip_error.is_empty() {
            ui.colored_label(egui::Color32::LIGHT_RED, &self.world.body.clip_error);
        }
    }

    fn reach_rows(&mut self, ui: &mut egui::Ui, c: &crate::body_pose::Character) {
        let b = &mut self.world.body;
        if !c.reach_ends.contains(&b.reach_end) {
            b.reach_end = c.reach_ends.first().cloned().unwrap_or_default();
        }
        if !c.joint_names.contains(&b.reach_bone) {
            b.reach_bone = if c.joint_names.iter().any(|n| n == "head") { "head".into() } else { c.joint_names.first().cloned().unwrap_or_default() };
        }
        let pick = b.picks.first().cloned();
        if pick != b.reach_shown {
            if let Some(p) = pick.as_ref().filter(|p| p.id.starts_with("reach/"))
                && let Some(k) = b.first_pick()
            {
                if let Some(t) = b.clip["tracks"].as_array().and_then(|ts| ts.iter().find(|t| clip_edit::track_id(t) == p.id)) {
                    b.reach_end = t["chain_end"].as_str().unwrap_or_default().to_string();
                    b.reach_keep = t["keep_end"] == json!(true);
                }
                let tg = &k["target"];
                b.reach_target = if tg.get("lock").is_some() { "lock" } else if tg.get("bone").is_some() { "bone" } else { "point" }.into();
                if let Some(n) = tg["bone"].as_str() {
                    b.reach_bone = n.into();
                }
                b.reach_swivel = k["swivel"].as_f64().unwrap_or(0.0);
                b.reach_weight = k["weight"].as_f64().unwrap_or(1.0);
            }
            b.reach_shown = pick;
        }
        ui.horizontal(|ui| {
            ui.label(tr("anim.reach_end"));
            egui::ComboBox::from_id_salt("anim_reach_end").width(130.0).selected_text(b.reach_end.clone()).show_ui(ui, |ui| {
                for n in &c.reach_ends {
                    ui.selectable_value(&mut b.reach_end, n.clone(), n);
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(tr("anim.reach_target"));
            egui::ComboBox::from_id_salt("anim_reach_target").width(210.0).selected_text(tr(&format!("anim.reach_target.{}", b.reach_target))).show_ui(ui, |ui| {
                for k in REACH_TARGETS {
                    ui.selectable_value(&mut b.reach_target, k.to_string(), tr(&format!("anim.reach_target.{k}")));
                }
            });
        });
        ui.add_enabled_ui(b.reach_target == "bone", |ui| {
            ui.horizontal(|ui| {
                ui.label(tr("anim.reach_bone"));
                egui::ComboBox::from_id_salt("anim_reach_bone").width(130.0).selected_text(b.reach_bone.clone()).show_ui(ui, |ui| {
                    for n in &c.joint_names {
                        ui.selectable_value(&mut b.reach_bone, n.clone(), n);
                    }
                });
            });
        });
        ui.horizontal(|ui| {
            ui.label(tr("anim.reach_swivel"));
            ui.add(egui::DragValue::new(&mut b.reach_swivel).speed(0.5).max_decimals(1));
            ui.label(tr("anim.reach_weight"));
            ui.add(egui::DragValue::new(&mut b.reach_weight).range(0.0..=1.0).speed(0.01).max_decimals(2));
        });
        let mut key = false;
        ui.horizontal(|ui| {
            ui.checkbox(&mut b.reach_keep, tr("anim.reach_keep_end")).on_hover_text(tr("anim.reach_keep_end_tip"));
            key = ui.add_enabled(!b.reach_end.is_empty(), egui::Button::new(tr("anim.key_reach"))).on_hover_text(tr("anim.key_reach_tip")).clicked();
        });
        if key && let Err(e) = self.world.anim_key_reach() {
            self.world.body.message = e;
        }
    }

    fn morph_rows(&mut self, ui: &mut egui::Ui, c: &crate::body_pose::Character) {
        let meshes = c.morph_meshes();
        let b = &mut self.world.body;
        let pick = b.picks.first().cloned().filter(|p| p.id.starts_with("weight/") || p.id.starts_with("value/"));
        if pick != b.value_shown {
            if let (Some(p), Some(k)) = (&pick, b.first_pick())
                && let Some(t) = b.clip["tracks"].as_array().and_then(|ts| ts.iter().find(|t| clip_edit::track_id(t) == p.id)).cloned()
            {
                let v = k["v"].as_f64().unwrap_or(0.0);
                if t["kind"] == "weight" {
                    b.morph_mesh = t["mesh"].as_str().unwrap_or_default().into();
                    b.morph_target = t["target"].as_str().unwrap_or_default().into();
                    b.morph_value = v;
                } else {
                    b.value_name = t["name"].as_str().unwrap_or_default().into();
                    b.value_number = v;
                }
            }
            b.value_shown = pick;
        }
        let mut shown = false;
        ui.horizontal(|ui| {
            ui.label(tr("anim.morph_mesh"));
            egui::ComboBox::from_id_salt("anim_morph_mesh").width(130.0).selected_text(b.morph_mesh.clone()).show_ui(ui, |ui| {
                for m in meshes.keys() {
                    if ui.selectable_value(&mut b.morph_mesh, m.clone(), m).changed() {
                        shown = true;
                    }
                }
            });
            ui.label(tr("anim.morph_target"));
            let targets = meshes.get(&b.morph_mesh).cloned().unwrap_or_default();
            if !targets.contains(&b.morph_target) {
                b.morph_target = targets.first().cloned().unwrap_or_default();
                shown = true;
            }
            egui::ComboBox::from_id_salt("anim_morph_target").width(150.0).selected_text(b.morph_target.clone()).show_ui(ui, |ui| {
                for n in &targets {
                    if ui.selectable_value(&mut b.morph_target, n.clone(), n).changed() {
                        shown = true;
                    }
                }
            });
        });
        if shown {
            let d = c.parts.iter().find(|p| p.mesh_name == b.morph_mesh).and_then(|p| p.target_names.iter().position(|n| *n == b.morph_target).map(|k| p.defaults[k])).unwrap_or(0.0);
            b.morph_value = b.weight_of(&b.morph_mesh, &b.morph_target, d);
        }
        let (mut preview, mut key_w, mut key_v, mut event) = (false, false, false, false);
        ui.horizontal(|ui| {
            ui.label(tr("anim.morph_value"));
            preview = ui.add(egui::DragValue::new(&mut b.morph_value).speed(0.01).max_decimals(3)).changed();
            key_w = ui.add_enabled(!b.morph_mesh.is_empty() && !b.morph_target.is_empty(), egui::Button::new(tr("anim.key_weight"))).on_hover_text(tr("anim.key_weight_tip")).clicked();
        });
        ui.horizontal(|ui| {
            ui.label(tr("anim.value_name"));
            ui.add(egui::TextEdit::singleline(&mut b.value_name).desired_width(110.0));
            ui.label(tr("anim.value_number"));
            ui.add(egui::DragValue::new(&mut b.value_number).speed(0.01).max_decimals(3));
            key_v = ui.add_enabled(!b.value_name.trim().is_empty(), egui::Button::new(tr("anim.key_value"))).on_hover_text(tr("anim.key_value_tip")).clicked();
        });
        ui.horizontal(|ui| {
            ui.label(tr("anim.event_name"));
            ui.add(egui::TextEdit::singleline(&mut b.event_name).desired_width(110.0));
            event = ui.add_enabled(!b.event_name.trim().is_empty(), egui::Button::new(tr("anim.add_event"))).on_hover_text(tr("anim.add_event_tip")).clicked();
        });

        ui.horizontal(|ui| {
            browse::field(ui, &mut self.s.browse, "anim.face_take", &mut self.world.body.face_file, tr("anim.face_take"), FilePick::Open(".json".into()));
        });
        let b = &mut self.world.body;
        let face = b.face_track().map(|t| t["start"].as_f64().unwrap_or(0.0));
        if face != b.face_shown {
            if let Some(st) = face {
                b.face_start = st;
            }
            b.face_shown = face;
        }
        let (mut start_done, mut remove, mut load_btn) = (false, false, false);
        ui.horizontal(|ui| {
            ui.label(tr("anim.face_start"));
            let r = ui.add(egui::DragValue::new(&mut b.face_start).speed(0.01).max_decimals(3).range(0.0..=f64::MAX));
            start_done = face.is_some() && (r.drag_stopped() || r.lost_focus()) && face != Some(b.face_start);
            load_btn = ui.add_enabled(!b.face_file.trim().is_empty(), egui::Button::new(tr("anim.load"))).on_hover_text(tr("anim.face_take_tip")).clicked();
            remove = ui.add_enabled(face.is_some(), egui::Button::new(tr("anim.face_remove"))).clicked();
        });
        let start = b.face_start;
        let path = b.face_file.trim().to_string();
        let r = if preview {
            self.world.anim_preview_weight();
            Ok(())
        } else if key_w {
            self.world.anim_key_weight()
        } else if key_v {
            self.world.anim_key_value()
        } else if event {
            self.world.anim_add_event()
        } else if load_btn && !path.is_empty() {
            self.world.anim_face_load(&path)
        } else if start_done {
            self.world.anim_face_start(start)
        } else if remove {
            self.world.anim_face_remove()
        } else {
            Ok(())
        };
        if let Err(e) = r {
            self.world.body.message = e;
        }
    }

    fn key_sheet(&mut self, ui: &mut egui::Ui) {
        let rows = self.world.body.track_rows();
        let len = self.world.body.length().max(1e-6);
        let height = RULER_H + rows.len().max(1) as f32 * ROW_H + 4.0;
        egui::ScrollArea::vertical().id_salt("anim_sheet").max_height(260.0).show(ui, |ui| {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click_and_drag());
            let span = (rect.width() - LABEL_W - 8.0).max(10.0);
            let x_of = |t: f64| rect.left() + LABEL_W + (t / len) as f32 * span;
            let t_of = |x: f32| (((x - rect.left() - LABEL_W) / span) as f64 * len).clamp(0.0, len);
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 2.0, egui::Color32::from_rgb(21, 23, 27));
            let font = egui::FontId::proportional(10.0);
            let step = if len > 6.0 { 1.0 } else { 0.5 };
            let mut s = 0.0;
            while s <= len + 1e-9 {
                let x = x_of(s);
                p.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.0, egui::Color32::from_gray(45)));
                p.text(egui::pos2(x + 2.0, rect.top() + 1.0), egui::Align2::LEFT_TOP, format!("{s:.1}"), font.clone(), egui::Color32::from_gray(130));
                s += step;
            }
            let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
            let hit = |pos: egui::Pos2| -> Option<Pick> {
                let row = ((pos.y - rect.top() - RULER_H) / ROW_H).floor();
                if row < 0.0 {
                    return None;
                }
                let (id, _, keys) = rows.get(row as usize)?;
                keys.iter().find(|(t, _)| (x_of(*t) - pos.x).abs() < 5.0).map(|(t, _)| Pick { id: id.clone(), t: *t })
            };
            let drag_dt = match (self.world.body.drag, pointer) {
                (Some((x0, _)), Some(pos)) => {
                    let (rate, d) = (self.world.body.fps(), t_of(pos.x) - t_of(x0 as f32));
                    (d * rate).round() / rate
                }
                _ => 0.0,
            };
            for (r, (id, label, keys)) in rows.iter().enumerate() {
                let y = rect.top() + RULER_H + r as f32 * ROW_H + ROW_H / 2.0;
                p.text(egui::pos2(rect.left() + 4.0, y), egui::Align2::LEFT_CENTER, label, font.clone(), egui::Color32::from_gray(200));
                if id == "face"
                    && let Some((s0, s1)) = self.world.body.face_span()
                {
                    let (x0, x1) = (x_of(s0.clamp(0.0, len)), x_of(s1.clamp(0.0, len)));
                    p.rect_filled(egui::Rect::from_min_max(egui::pos2(x0, y - 3.0), egui::pos2(x1.max(x0 + 1.0), y + 3.0)), 1.0, egui::Color32::from_rgb(93, 127, 214));
                }
                let event_row = id.starts_with("event/");
                for (t, _) in keys {
                    let picked = self.world.body.picks.iter().any(|q| q.id == *id && q.t == *t);
                    let x = x_of(if picked { (t + drag_dt).clamp(0.0, len) } else { *t });
                    let c = if picked { egui::Color32::from_rgb(90, 200, 255) } else if event_row { egui::Color32::from_rgb(127, 209, 139) } else { egui::Color32::from_rgb(240, 170, 60) };
                    let d = 4.0;
                    p.add(egui::Shape::convex_polygon(vec![egui::pos2(x, y - d), egui::pos2(x + d, y), egui::pos2(x, y + d), egui::pos2(x - d, y)], c, egui::Stroke::NONE));
                }
            }
            let xh = x_of(self.world.body.t);
            p.line_segment([egui::pos2(xh, rect.top()), egui::pos2(xh, rect.bottom())], egui::Stroke::new(1.5, egui::Color32::from_rgb(80, 170, 255)));
            let shift = ui.input(|i| i.modifiers.shift);
            if resp.drag_started()
                && let Some(pos) = pointer
                && let Some(k) = hit(pos)
            {
                if !self.world.body.picks.contains(&k) {
                    if !shift {
                        self.world.body.picks.clear();
                    }
                    self.world.body.picks.push(k);
                }
                self.world.body.drag = Some((pos.x as f64, 0.0));
            }
            if resp.drag_stopped() && self.world.body.drag.take().is_some() && drag_dt != 0.0 {
                self.world.anim_move(drag_dt);
            }
            if resp.clicked()
                && let Some(pos) = pointer
            {
                match hit(pos) {
                    Some(k) => {
                        if shift {
                            if let Some(i) = self.world.body.picks.iter().position(|q| *q == k) {
                                self.world.body.picks.remove(i);
                            } else {
                                self.world.body.picks.push(k);
                            }
                        } else {
                            self.world.body.picks = vec![k];
                        }
                    }
                    None if pos.x > rect.left() + LABEL_W => {
                        self.world.pose_play(false);
                        self.world.pose_set_time(t_of(pos.x));
                        if !shift {
                            self.world.body.picks.clear();
                        }
                    }
                    None => {}
                }
            }
            resp.on_hover_text(tr("anim.sheet"));
        });
    }

    fn curve_view(&mut self, ui: &mut egui::Ui, key: Option<&Value>) {
        let (rect, resp) = ui.allocate_exact_size(CURVE, egui::Sense::drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 2.0, egui::Color32::from_rgb(21, 23, 27));
        let (lo, hi) = (-0.3f32, 1.3f32);
        let to = |u: f64, v: f64| egui::pos2(rect.left() + 8.0 + u as f32 * (rect.width() - 16.0), rect.bottom() - 8.0 - ((v as f32 - lo) / (hi - lo)) * (rect.height() - 16.0));
        let from = |pos: egui::Pos2| (((pos.x - rect.left() - 8.0) / (rect.width() - 16.0)) as f64, (lo + (rect.bottom() - 8.0 - pos.y) / (rect.height() - 16.0) * (hi - lo)) as f64);
        p.line_segment([to(0.0, 0.0), to(1.0, 0.0)], egui::Stroke::new(1.0, egui::Color32::from_gray(50)));
        p.line_segment([to(0.0, 1.0), to(1.0, 1.0)], egui::Stroke::new(1.0, egui::Color32::from_gray(50)));
        let Some(key) = key else {
            resp.on_hover_text(tr("anim.curve"));
            return;
        };
        let mut k = key.clone();
        if let Some(h) = self.world.body.handles {
            k["ease"] = json!("cubic");
            k["handles"] = json!(h);
        }
        let Ok(ease) = Ease::parse(&k, "key") else { return };
        let line: Vec<egui::Pos2> = (0..=64).map(|i| i as f64 / 64.0).map(|u| to(u, ease.apply(u))).collect();
        p.add(egui::Shape::line(line, egui::Stroke::new(1.5, egui::Color32::from_rgb(240, 170, 60))));
        let Ease::Cubic(h) = ease else {
            resp.on_hover_text(tr("anim.curve"));
            return;
        };
        let (a, b) = (to(h[0], h[1]), to(h[2], h[3]));
        for (end, hp) in [(to(0.0, 0.0), a), (to(1.0, 1.0), b)] {
            p.line_segment([end, hp], egui::Stroke::new(1.0, egui::Color32::from_rgb(80, 170, 255)));
            p.circle_filled(hp, 4.0, egui::Color32::from_rgb(80, 170, 255));
        }
        if resp.drag_started()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let which = if pos.distance(a) <= pos.distance(b) { 0 } else { 1 };
            ui.data_mut(|d| d.insert_temp(egui::Id::new("anim_handle"), which));
            self.world.body.handles = Some(h);
        }
        if resp.dragged()
            && let (Some(pos), Some(which)) = (resp.interact_pointer_pos(), ui.data(|d| d.get_temp::<usize>(egui::Id::new("anim_handle"))))
        {
            let (u, v) = from(pos);
            let mut nh = self.world.body.handles.unwrap_or(h);
            nh[which * 2] = (u.clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
            nh[which * 2 + 1] = (v * 1000.0).round() / 1000.0;
            self.world.body.handles = Some(nh);
        }
        if resp.drag_stopped()
            && let Some(nh) = self.world.body.handles.take()
            && nh != h
        {
            self.world.anim_set_ease("cubic", Some(nh), tr("anim.undo_handles").to_string());
        }
        resp.on_hover_text(tr("anim.curve"));
    }
}
