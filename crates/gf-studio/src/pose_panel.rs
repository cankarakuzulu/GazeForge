use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use gf_geom::clip::Clip;
use gf_geom::clip_edit::{self, Pick};
use serde_json::{Map, Value, json};

use crate::body_pose::{Character, M4, Pose, euler_q, q_euler_near, qconj, qmul, qnorm};
use crate::i18n::{tr, trf};
use crate::viewer::{self, Bounds};
use crate::world::World;

pub const EXTRA_PREFIX: &str = "body-pose-";
const BONES_OVERLAY: &str = "body-pose-bones";
const PICK_OVERLAY: &str = "body-pose-pick";
pub const SPEEDS: [f64; 4] = [0.25, 0.5, 1.0, 2.0];

#[derive(Clone)]
pub struct Snap {
    pub degrees: BTreeMap<String, [f64; 3]>,
    pub moves: BTreeMap<String, [f64; 3]>,
    pub clip: Arc<Value>,
    pub label: String,
    pub ik: Option<crate::pose_tools::Ik>,
}

pub type TrackRow = (String, String, Vec<(f64, String)>);

pub struct BodyPose {
    pub character: Option<Arc<Character>>,
    pub loading: Option<Receiver<Result<Character, String>>>,
    pub path: String,
    pub status: String,
    pub degrees: BTreeMap<String, [f64; 3]>,
    pub moves: BTreeMap<String, [f64; 3]>,
    pub bone: String,
    pub joints_shown: bool,
    pub globals: Vec<M4>,
    pub dirty: bool,
    pub rev: u64,
    pub label: String,
    pub states: BTreeMap<u64, Snap>,
    pub shown_sample: bool,
    pub clip: Arc<Value>,
    pub compiled: Option<Clip>,
    pub clip_error: String,
    pub t: f64,
    pub playing: bool,
    pub looping: bool,
    pub speed: f64,
    pub last: Option<Instant>,
    pub auto: bool,
    pub picks: Vec<Pick>,
    pub import_name: String,
    pub clip_file: String,
    pub retarget_clip: String,
    pub retarget_from: String,
    pub retarget_report: Value,
    pub capture_file: String,
    pub capture_up_z: bool,
    pub capture_report: Value,
    pub copied: Option<Value>,
    pub save_file: String,
    pub export_file: String,
    pub pose_file: String,
    pub message: String,
    pub drag: Option<(f64, f64)>,
    pub handles: Option<[f64; 4]>,
    pub reach_end: String,
    pub reach_target: String,
    pub reach_bone: String,
    pub reach_swivel: f64,
    pub reach_weight: f64,
    pub reach_keep: bool,
    pub reach_shown: Option<Pick>,
    pub morph_mesh: String,
    pub morph_target: String,
    pub morph_value: f64,
    pub value_name: String,
    pub value_number: f64,
    pub event_name: String,
    pub face_file: String,
    pub face_start: f64,
    pub face_shown: Option<f64>,
    pub value_shown: Option<Pick>,
    pub morph_weights: BTreeMap<(String, String), f64>,
    pub morph_face: BTreeMap<String, f64>,
    pub sampled: BTreeSet<String>,
    pub sampled_moves: BTreeSet<String>,
    pub show_only: bool,
    pub rings: bool,
    pub ring_r: f64,
    pub grab: Option<crate::pose_tools::Grab>,
    pub ik: Option<crate::pose_tools::Ik>,
    pub ik_arm: bool,
    pub keep_end: bool,
    pub ik_status: String,
}

impl Default for BodyPose {
    fn default() -> BodyPose {
        let clip = Arc::new(clip_edit::empty_clip("clip", 30.0, 2.0));
        let mut states = BTreeMap::new();
        states.insert(0, Snap { degrees: BTreeMap::new(), moves: BTreeMap::new(), clip: clip.clone(), label: String::new(), ik: None });
        BodyPose {
            character: None,
            loading: None,
            path: String::new(),
            status: tr("pose.status_empty").to_string(),
            degrees: BTreeMap::new(),
            moves: BTreeMap::new(),
            bone: String::new(),
            joints_shown: true,
            globals: Vec::new(),
            dirty: false,
            rev: 0,
            label: String::new(),
            states,
            shown_sample: false,
            compiled: Clip::from_json(&clip).ok(),
            clip,
            clip_error: String::new(),
            t: 0.0,
            playing: false,
            looping: true,
            speed: 1.0,
            last: None,
            auto: false,
            picks: Vec::new(),
            import_name: String::new(),
            clip_file: String::new(),
            retarget_clip: String::new(),
            retarget_from: String::new(),
            retarget_report: Value::Null,
            capture_file: String::new(),
            capture_up_z: false,
            capture_report: Value::Null,
            copied: None,
            save_file: String::new(),
            export_file: String::new(),
            show_only: false,
            rings: true,
            ring_r: 0.08,
            grab: None,
            ik: None,
            ik_arm: false,
            keep_end: false,
            ik_status: String::new(),
            pose_file: String::new(),
            message: String::new(),
            drag: None,
            handles: None,
            reach_end: String::new(),
            reach_target: "point".into(),
            reach_bone: "head".into(),
            reach_swivel: 0.0,
            reach_weight: 1.0,
            reach_keep: false,
            reach_shown: None,
            morph_mesh: String::new(),
            morph_target: String::new(),
            morph_value: 0.0,
            value_name: String::new(),
            value_number: 0.0,
            event_name: String::new(),
            face_file: String::new(),
            face_start: 0.0,
            face_shown: None,
            value_shown: None,
            morph_weights: BTreeMap::new(),
            morph_face: BTreeMap::new(),
            sampled: BTreeSet::new(),
            sampled_moves: BTreeSet::new(),
        }
    }
}

impl BodyPose {
    pub fn snapshot(&self) -> Value {
        json!({"rev": self.rev, "what": self.label})
    }

    pub fn length(&self) -> f64 {
        self.clip["length"].as_f64().unwrap_or(1.0)
    }

    pub fn fps(&self) -> f64 {
        self.clip["fps"].as_f64().unwrap_or(30.0)
    }

    pub fn current(&self, bone: &str) -> [f64; 3] {
        self.degrees.get(bone).copied().unwrap_or([0.0; 3])
    }

    pub fn pose(&self) -> Pose {
        self.character.as_ref().map(|c| crate::pose_tools::pose_from(c, &self.degrees, &self.moves)).unwrap_or_default()
    }

    pub fn bone_value(&self, name: &str) -> Option<([f64; 4], Option<[f64; 3]>)> {
        let c = self.character.as_ref()?;
        let i = *c.by_name.get(name)?;
        Some((qnorm(qmul(c.nodes[i].q, euler_q(self.current(name)))), self.moves.get(name).copied()))
    }

    pub fn posed_bones(&self) -> Vec<String> {
        let mut out: Vec<String> = self.degrees.keys().cloned().collect();
        for m in self.moves.keys() {
            if !out.contains(m) {
                out.push(m.clone());
            }
        }
        out
    }

    pub fn track_rows(&self) -> Vec<TrackRow> {
        self.clip["tracks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                let label = format!("{} · {}", t["bone"].as_str().or(t["name"].as_str()).or(t["chain_end"].as_str()).or(t["clip"].as_str()).map_or_else(|| format!("{}/{}", t["mesh"].as_str().unwrap_or_default(), t["target"].as_str().unwrap_or_default()), str::to_string), tr(&format!("anim.kind.{}", t["kind"].as_str().unwrap_or_default())));
                let keys = t["keys"].as_array().into_iter().flatten().map(|k| (k["t"].as_f64().unwrap_or(0.0), k["ease"].as_str().unwrap_or("linear").to_string())).collect();
                (clip_edit::track_id(t), label, keys)
            })
            .chain({
                let events = self.clip["events"].as_array().cloned().unwrap_or_default();
                let mut names: Vec<String> = Vec::new();
                for e in &events {
                    let n = e["name"].as_str().unwrap_or_default().to_string();
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
                names.into_iter().map(move |n| {
                    let keys = events.iter().filter(|e| e["name"].as_str() == Some(n.as_str())).map(|e| (e["t"].as_f64().unwrap_or(0.0), String::new())).collect();
                    (clip_edit::event_id(&json!({"name": n})), format!("{n} · {}", tr("anim.kind.event")), keys)
                })
            })
            .collect()
    }

    pub fn face_track(&self) -> Option<&Value> {
        self.clip["tracks"].as_array()?.iter().find(|t| t["kind"] == "face")
    }

    pub fn face_span(&self) -> Option<(f64, f64)> {
        let t = self.face_track()?;
        let start = t["start"].as_f64()?;
        let times = t["take"]["times"].as_array()?;
        let d = times.last()?.as_f64()? - times.first()?.as_f64()?;
        Some((start, start + d))
    }

    pub fn weight_of(&self, mesh: &str, target: &str, default: f64) -> f64 {
        self.morph_weights.get(&(mesh.to_string(), target.to_string())).or_else(|| self.morph_face.get(target)).copied().unwrap_or(default)
    }

    pub fn part_weights(&self, c: &Character) -> Vec<Vec<f64>> {
        c.parts.iter().map(|p| p.target_names.iter().zip(&p.defaults).map(|(n, d)| self.weight_of(&p.mesh_name, n, *d)).collect()).collect()
    }

    pub fn first_pick(&self) -> Option<Value> {
        let p = self.picks.first()?;
        let tr = self.clip["tracks"].as_array()?.iter().find(|t| clip_edit::track_id(t) == p.id)?;
        tr["keys"].as_array()?.iter().find(|k| k["t"].as_f64() == Some(p.t)).cloned()
    }
}

impl World {
    pub fn pose_load(&mut self, path: &str) {
        let path = path.trim().to_string();
        if path.is_empty() {
            return;
        }
        self.body.path = path.clone();
        self.body.status = trf("pose.loading", &[("name", &path)]);
        let (tx, rx) = channel();
        let wake = self.jobs_wake();
        std::thread::spawn(move || {
            let _ = tx.send(Character::load(&path));
            wake();
        });
        self.body.loading = Some(rx);
    }

    pub fn pose_wait(&mut self, seconds: f64) -> Result<(), String> {
        let start = Instant::now();
        while self.body.loading.is_some() {
            self.body_pose_poll();
            if start.elapsed().as_secs_f64() > seconds {
                return Err(format!("the character did not load in {seconds} s"));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if self.body.character.is_none() {
            return Err(self.body.status.clone());
        }
        Ok(())
    }

    fn pose_loaded(&mut self, c: Character) {
        let old: Vec<String> = self.extras.iter().filter(|e| e.id.starts_with(EXTRA_PREFIX)).map(|e| e.id.clone()).collect();
        for id in old {
            self.set_extra(&id, None);
        }
        self.journal_flush();
        let b = &mut self.body;
        b.status = trf("pose.status_loaded", &[("name", &c.name), ("meshes", &c.parts.len()), ("all", &c.meshes_all), ("joints", &c.joints.len())]);
        if !c.problems.is_empty() {
            b.status = format!("{} {}", b.status, c.problems.join("; "));
        }
        b.import_name = c.animations.first().cloned().unwrap_or_default();
        b.bone = c.bone_names().into_iter().next().unwrap_or_default();
        b.degrees.clear();
        b.moves.clear();
        b.playing = false;
        b.picks.clear();
        b.morph_weights.clear();
        b.morph_face.clear();
        b.sampled.clear();
        b.sampled_moves.clear();
        b.ik = None;
        b.ik_arm = false;
        b.grab = None;
        b.ik_status.clear();
        b.ring_r = crate::pose_tools::ring_radius(&c);
        let meshes = c.morph_meshes();
        if !meshes.contains_key(&b.morph_mesh) {
            b.morph_mesh = meshes.keys().next().cloned().unwrap_or_default();
            b.morph_target = meshes.get(&b.morph_mesh).and_then(|t| t.first().cloned()).unwrap_or_default();
        }
        b.character = Some(Arc::new(c));
        b.dirty = true;
        self.pose_present();
        let all: Vec<f32> = self.extras.iter().filter(|e| e.id.starts_with(EXTRA_PREFIX)).flat_map(|e| e.positions.iter().copied()).collect();
        if self.session.is_none() && !all.is_empty() {
            let bounds = Bounds::of(&all);
            self.state.bounds = bounds;
            for cam in &mut self.state.cams {
                viewer::frame_box(&bounds, cam, true);
            }
        }
        self.pose_show_sample();
        self.journal_rebase_now();
    }

    pub fn body_pose_poll(&mut self) {
        if let Some(rx) = &self.body.loading
            && let Ok(r) = rx.try_recv()
        {
            self.body.loading = None;
            match r {
                Ok(c) => self.pose_loaded(c),
                Err(e) => self.body.status = trf("pose.error_load", &[("error", &e)]),
            }
        }
        if self.body.playing {
            let now = Instant::now();
            let dt = self.body.last.map_or(0.0, |l| (now - l).as_secs_f64());
            self.body.last = Some(now);
            self.pose_advance(dt);
        }
        if self.body.dirty {
            self.pose_present();
        }
    }

    pub fn pose_advance(&mut self, dt: f64) {
        let len = self.body.length();
        let mut t = self.body.t + dt * self.body.speed;
        if t > len {
            if self.body.looping && len > 0.0 {
                t %= len;
            } else {
                t = len;
                self.body.playing = false;
            }
        }
        self.pose_set_time(t);
    }

    pub fn pose_play(&mut self, on: bool) {
        let b = &mut self.body;
        b.playing = on && b.character.is_some() && b.compiled.is_some();
        b.last = None;
        if b.playing && b.t >= b.length() {
            b.t = 0.0;
        }
    }

    pub fn pose_set_time(&mut self, t: f64) {
        self.body.t = t.clamp(0.0, self.body.length());
        self.pose_show_sample();
    }

    pub fn pose_show_sample(&mut self) {
        let Some(c) = self.body.character.clone() else { return };
        let Some(clip) = &self.body.compiled else { return };
        let s = match clip.sample(self.body.t, Some(&c.rig)) {
            Ok(s) => s,
            Err(e) => {
                self.body.message = e;
                return;
            }
        };
        let b = &mut self.body;
        b.morph_weights = s.weights.clone();
        b.morph_face = s.face.clone();
        let mut turned = BTreeSet::new();
        for (name, q) in &s.rotations {
            let Some(&i) = c.by_name.get(name) else { continue };
            let was = b.current(name);
            let d = q_euler_near(qmul(qconj(c.nodes[i].q), *q), was);
            if d.iter().all(|x| x.abs() < 1e-9) {
                b.degrees.remove(name);
            } else {
                b.degrees.insert(name.clone(), d);
            }
            if b.sampled.contains(name) || d.iter().zip(was).any(|(x, y)| (x - y).abs() > 1e-9) {
                turned.insert(name.clone());
            }
        }
        for name in b.sampled.difference(&turned) {
            b.degrees.remove(name);
        }
        b.sampled = turned;
        let mut moved = BTreeSet::new();
        for (name, t) in &s.translations {
            if c.by_name.contains_key(name) {
                b.moves.insert(name.clone(), *t);
                moved.insert(name.clone());
            }
        }
        for name in b.sampled_moves.difference(&moved) {
            b.moves.remove(name);
        }
        b.sampled_moves = moved;
        b.shown_sample = b.states.get(&b.rev).is_none_or(|s| s.degrees != b.degrees || s.moves != b.moves);
        b.dirty = true;
    }

    pub fn pose_present(&mut self) {
        self.body.dirty = false;
        self.state.pose_only = self.body.show_only;
        let Some(c) = self.body.character.clone() else {
            self.pose_draw_tools();
            return;
        };
        let g = c.globals(&self.body.pose());
        let skinned = c.skin(&g, &self.body.part_weights(&c));
        for (k, ((positions, normals), part)) in skinned.into_iter().zip(&c.parts).enumerate() {
            let id = format!("{EXTRA_PREFIX}{k}");
            if !self.move_extra(&id, positions.clone(), normals.clone()) {
                self.set_extra(&id, Some((positions, normals, part.indices.clone(), part.colour)));
                if !part.corner_uvs.is_empty() {
                    self.set_extra_uvs(&id, part.corner_uvs.clone());
                }
                self.set_extra_material(&id, part.material.clone());
            }
        }
        let pick = c.by_name.get(&self.body.bone).copied();
        let shown = self.body.joints_shown;
        self.set_overlay(BONES_OVERLAY, shown.then(|| (c.segments(&g, None), [1.0, 0.55, 0.1])));
        self.set_overlay(PICK_OVERLAY, pick.filter(|_| shown).map(|p| (c.segments(&g, Some(p)), [0.3, 0.9, 1.0])));
        self.body.globals = g;
        self.pose_draw_tools();
    }

    fn pose_record(&mut self, label: String) {
        let b = &mut self.body;
        b.rev = b.states.keys().next_back().copied().unwrap_or(0).max(b.rev) + 1;
        b.label = label.clone();
        b.shown_sample = false;
        b.states.insert(b.rev, Snap { degrees: b.degrees.clone(), moves: b.moves.clone(), clip: b.clip.clone(), label, ik: b.ik.clone() });
        if b.states.len() > 64 {
            let keep = self.journal_refs("pose");
            let cur = self.body.rev;
            self.body.states.retain(|k, _| *k == cur || keep.contains(k));
        }
    }

    fn pose_settle_shown(&mut self) {
        if self.body.shown_sample {
            self.journal_flush();
            self.pose_record(String::new());
            self.journal_rebase_now();
        }
    }

    pub fn pose_edit(&mut self, label: String, f: impl FnOnce(&mut BodyPose)) {
        self.pose_settle_shown();
        f(&mut self.body);
        self.body.dirty = true;
        self.pose_record(label);
    }

    pub fn pose_edited(&mut self, bones: Vec<String>) {
        self.journal_flush();
        if !self.body.auto || self.body.playing || bones.is_empty() {
            return;
        }
        self.journal_flush();
        let label = trf("anim.undo_auto", &[("t", &format!("{:.3}", self.body.t))]);
        self.anim_key_bones(&bones, label);
        self.journal_flush();
    }

    pub fn pose_set_bone(&mut self, bone: &str, d: [f64; 3]) {
        let label = trf("pose.undo_bone", &[("bone", &bone)]);
        let bone = bone.to_string();
        self.pose_edit(label, move |b| {
            b.sampled.remove(&bone);
            if d.iter().all(|x| *x == 0.0) {
                b.degrees.remove(&bone);
            } else {
                b.degrees.insert(bone, d);
            }
        });
    }

    pub fn pose_reset(&mut self, bone: Option<&str>) {
        self.journal_flush();
        match bone {
            Some(name) => {
                let name = name.to_string();
                self.pose_edit(trf("pose.undo_reset_bone", &[("bone", &name)]), move |b| {
                    b.degrees.remove(&name);
                    b.moves.remove(&name);
                    b.sampled.remove(&name);
                    b.sampled_moves.remove(&name);
                });
            }
            None => self.pose_edit(tr("pose.undo_reset_all").to_string(), |b| {
                b.degrees.clear();
                b.moves.clear();
                b.sampled.clear();
                b.sampled_moves.clear();
            }),
        }
    }

    pub fn pose_apply_snapshot(&mut self, v: &Value) {
        let Some(rev) = v["rev"].as_u64() else { return };
        if rev == self.body.rev {
            return;
        }
        let Some(s) = self.body.states.get(&rev).cloned() else { return };
        let clip_changed = !Arc::ptr_eq(&s.clip, &self.body.clip) && *s.clip != *self.body.clip;
        let b = &mut self.body;
        b.rev = rev;
        b.label = s.label.clone();
        b.degrees = s.degrees;
        b.moves = s.moves;
        b.clip = s.clip;
        b.ik = s.ik;
        b.ik_status.clear();
        b.shown_sample = false;
        b.dirty = true;
        if clip_changed {
            self.anim_compiled();
            self.pose_show_sample();
            self.body.shown_sample = false;
        }
    }

    pub fn pose_file_value(&self) -> Option<Value> {
        let c = self.body.character.as_ref()?;
        let round = |x: f64| (x * 1e9).round() / 1e9;
        let mut bones = Map::new();
        for (i, o) in self.body.pose() {
            let mut e = Map::new();
            e.insert("q_local".into(), json!(o.q.unwrap_or(c.nodes[i].q).map(round)));
            if let Some(t) = o.t {
                e.insert("t_local".into(), json!(t.map(round)));
            }
            bones.insert(c.nodes[i].name.clone(), Value::Object(e));
        }
        Some(json!({"format": "gazeforge-pose/1", "bones": bones}))
    }

    pub fn pose_load_file(&mut self, path: &str) -> Result<(), String> {
        let c = self.body.character.clone().ok_or_else(|| tr("pose.status_empty").to_string())?;
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?).map_err(|e| format!("{path}: {e}"))?;
        if v["format"] != "gazeforge-pose/1" || !v["bones"].is_object() {
            return Err(trf("pose.error.not_pose_file", &[("format", &"gazeforge-pose/1")]));
        }
        let mut degrees = BTreeMap::new();
        let mut moves = BTreeMap::new();
        for (name, b) in v["bones"].as_object().into_iter().flatten() {
            let i = *c.by_name.get(name).ok_or_else(|| trf("pose.error.no_node", &[("name", name)]))?;
            if let Some(q) = b["q_local"].as_array().filter(|a| a.len() == 4) {
                let q: [f64; 4] = std::array::from_fn(|k| q[k].as_f64().unwrap_or(0.0));
                degrees.insert(name.clone(), crate::body_pose::q_euler(qmul(qconj(c.nodes[i].q), qnorm(q))));
            }
            if let Some(t) = b["t_local"].as_array().filter(|a| a.len() == 3) {
                moves.insert(name.clone(), std::array::from_fn(|k| t[k].as_f64().unwrap_or(0.0)));
            }
        }
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |f| f.to_string_lossy().to_string());
        self.journal_flush();
        self.pose_edit(trf("pose.undo_load", &[("name", &name)]), move |b| {
            b.degrees = degrees;
            b.moves = moves;
            b.sampled.clear();
            b.sampled_moves.clear();
        });
        self.journal_flush();
        Ok(())
    }

    pub fn pose_world(&self) -> Value {
        let Some(c) = &self.body.character else { return Value::Null };
        let g = c.globals(&self.body.pose());
        let mut out = Map::new();
        for &j in &c.joints {
            let n = &c.nodes[j].name;
            if c.by_name.contains_key(n) {
                out.insert(n.clone(), json!(g[j]));
            }
        }
        Value::Object(out)
    }

    pub fn pose_script(&mut self, step: &Value, sw: u32, sh: u32) -> Result<Value, String> {
        let text = |k: &str| step[k].as_str();
        match text("do").unwrap_or_default() {
            "load" => {
                self.pose_load(text("path").ok_or("pose load needs path")?);
                self.pose_wait(step["seconds"].as_f64().unwrap_or(120.0))?;
            }
            "bone" => {
                let bone = text("bone").ok_or("pose bone needs bone")?.to_string();
                let d = step["degrees"].as_array().filter(|a| a.len() == 3).ok_or("pose bone needs degrees [x, y, z]")?;
                self.body.bone = bone.clone();
                self.pose_set_bone(&bone, std::array::from_fn(|k| d[k].as_f64().unwrap_or(0.0)));
                self.pose_edited(vec![bone]);
            }
            "select" => {
                self.body.bone = text("bone").ok_or("pose select needs bone")?.to_string();
                self.body.dirty = true;
            }
            "reset" => self.pose_reset(text("bone")),
            "save" => {
                let path = text("path").ok_or("pose save needs path")?;
                let v = self.pose_file_value().ok_or("no character is loaded")?;
                std::fs::write(path, serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?).map_err(|e| format!("{path}: {e}"))?;
            }
            "open" => self.pose_load_file(text("path").ok_or("pose open needs path")?)?,
            "world" => {
                self.body_pose_poll();
                return Ok(json!({"world": self.pose_world()}));
            }
            "skin" => {
                self.body_pose_poll();
                let c = self.body.character.clone().ok_or("no character is loaded")?;
                let g = c.globals(&self.body.pose());
                let weights = self.body.part_weights(&c);
                let parts: Vec<Value> = c.skin(&g, &weights).into_iter().zip(&c.parts).zip(&weights).map(|(((p, _), part), w)| json!({"name": part.name, "mesh": part.mesh_name, "vertices": p.len() / 3, "positions": p, "weights": w})).collect();
                return Ok(json!({"parts": parts, "turned": c.turned}));
            }
            "state" => {}
            _ => return self.pose_tools_script(step, sw, sh),
        }
        self.body_pose_poll();
        Ok(json!({"status": self.body.status, "bone": self.body.bone, "degrees": self.body.degrees, "moves": self.body.moves, "rev": self.body.rev}))
    }
}
