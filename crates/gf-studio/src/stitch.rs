use std::sync::mpsc::{Receiver, channel};

use serde_json::{Value, json};

use crate::browse::{self, Pick};
use crate::i18n::{tr, trf};
use crate::world::World;

pub const CONTROLS: [(&str, f64, f64, f64, f64); 6] = [
    ("blend_mm", 0.0, 300.0, 5.0, 60.0),
    ("neck_offset_mm", -60.0, 60.0, 1.0, 0.0),
    ("head_scale", 0.8, 1.25, 0.01, 1.0),
    ("body_scale", 0.8, 1.25, 0.01, 1.0),
    ("smooth", 0.0, 20.0, 1.0, 0.0),
    ("tangent", 0.0, 1.0, 0.05, 0.5),
];
const BODY: [f32; 3] = [0.78, 0.74, 0.70];
const FAIL: [f32; 3] = [0.86, 0.22, 0.18];
pub const LOOK_MAX: usize = 1024;
const WEAR: [[f32; 3]; 6] = [[0.25, 0.36, 0.62], [0.55, 0.30, 0.22], [0.30, 0.52, 0.34], [0.62, 0.52, 0.24], [0.46, 0.32, 0.56], [0.30, 0.55, 0.56]];

pub struct WearMesh {
    pub name: String,
    pub key: String,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
    pub uvs: Vec<f32>,
    pub color: Option<[f32; 3]>,
    pub asset: Option<String>,
    pub strands: bool,
    pub auto_tint: Option<Value>,
}

pub struct WearLook {
    pub asset: String,
    pub material: Option<crate::world::ExtraMaterial>,
    pub colour: Option<[f32; 3]>,
    job: Option<Receiver<Result<Value, String>>>,
    pub error: Option<String>,
}

pub struct StitchMesh {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
    pub uvs: Vec<f32>,
    pub lines: Vec<[f64; 3]>,
    pub head: Option<Vec<f32>>,
    pub wearables: Vec<WearMesh>,
    pub pass: bool,
}

pub struct Stitch {
    pub store: String,
    pub body: String,
    pub body_ref: String,
    pub targets_ref: String,
    pub values: [f64; 6],
    pub show: bool,
    pub seam: bool,
    pub auto: bool,
    pub status: String,
    pub pass: Option<bool>,
    pub last: Option<StitchMesh>,
    pub stale: bool,
    pub drawn_wear: usize,
    pub pending: bool,
    pub wanted: bool,
    pub job: Option<Receiver<Result<(Value, bool), String>>>,
    pub looks: std::collections::HashMap<String, WearLook>,
    pub stitched_shape: Option<String>,
}

pub fn shape_key(character: &Value) -> String {
    let mut c = character.clone();
    for w in c["body"]["wearables"].as_array_mut().into_iter().flatten() {
        if let Some(o) = w.as_object_mut() {
            o.remove("material");
        }
    }
    c.to_string()
}

impl Default for Stitch {
    fn default() -> Stitch {
        Stitch {
            store: String::new(),
            body: String::new(),
            body_ref: String::new(),
            targets_ref: String::new(),
            values: CONTROLS.map(|c| c.4),
            show: true,
            seam: false,
            auto: true,
            status: tr("stitch.not_stitched").into(),
            pass: None,
            last: None,
            stale: false,
            drawn_wear: 0,
            pending: false,
            wanted: false,
            job: None,
            looks: std::collections::HashMap::new(),
            stitched_shape: None,
        }
    }
}

fn floats(v: &Value, what: &str) -> Result<Vec<f32>, String> {
    let b = gf_api::designer::from_base64(v.as_str().ok_or_else(|| format!("character.stitch returned no {what}"))?)?;
    Ok(b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

fn corner_uvs(v: &Value) -> Vec<f32> {
    if v.is_string() { floats(v, "triangle uvs").unwrap_or_default() } else { Vec::new() }
}

fn wear_key(w: &Value, before: &[WearMesh]) -> String {
    let base = w["asset"].as_str().map(str::to_string).or_else(|| w["groom"].as_str().map(|g| format!("groom:{g}"))).unwrap_or_else(|| w["name"].as_str().unwrap_or_default().to_string());
    let tagged = format!("{base}#");
    match before.iter().filter(|m| m.key == base || m.key.starts_with(&tagged)).count() {
        0 => base,
        k => format!("{base}#{k}"),
    }
}

fn mesh(r: &Value, pass: bool) -> Result<StitchMesh, String> {
    let m = &r["mesh"];
    let idx = gf_api::designer::from_base64(m["indices"].as_str().ok_or("character.stitch returned no indices")?)?;
    let lines = floats(&m["seam_lines"], "seam lines")?.chunks_exact(3).map(|c| [c[0] as f64, c[1] as f64, c[2] as f64]).collect();
    let scale = m["head_scale"].as_f64().unwrap_or(1.0);
    let mut wearables = Vec::new();
    for w in m["wearables"].as_array().into_iter().flatten() {
        let idx = gf_api::designer::from_base64(w["indices"].as_str().ok_or("a stitched wearable has no indices")?)?;
        wearables.push(WearMesh {
            name: w["name"].as_str().unwrap_or("").to_string(),
            key: wear_key(w, &wearables),
            positions: floats(&w["positions"], "wearable positions")?,
            normals: floats(&w["normals"], "wearable normals")?,
            indices: idx.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
            uvs: corner_uvs(&w["triangle_uvs"]),
            color: w["color"].as_array().filter(|c| c.len() == 3).map(|c| [0, 1, 2].map(|k| c[k].as_f64().unwrap_or(0.5) as f32)),
            asset: w["asset"].as_str().map(str::to_string),
            strands: !w["strands"].is_null(),
            auto_tint: w["material"]["tint"].as_array().map(|t| Value::Array(t.clone())),
        });
    }
    Ok(StitchMesh {
        positions: floats(&m["positions"], "positions")?,
        normals: floats(&m["normals"], "normals")?,
        indices: idx.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
        uvs: corner_uvs(&m["triangle_uvs"]),
        lines,
        head: if scale != 1.0 { Some(floats(&m["head_positions"], "head positions")?) } else { None },
        wearables,
        pass,
    })
}

pub fn report(r: &Value, pass: bool) -> String {
    let g = &r["gates"];
    let n = &g["normals"]["seam_dihedral_deg"];
    let mut lines = vec![
        format!("{} - {}", if pass { tr("stitch.pass") } else { tr("stitch.fail") },
                trf("stitch.body_line", &[("mode", &r["body"]["mode"].as_str().unwrap_or("")), ("vertices", &r["body"]["vertices"]), ("seams", &r["body"]["seam_points"])])),
        trf("stitch.gap_line", &[("mm", &format!("{:.4}", g["watertight"]["max_gap_m"].as_f64().unwrap_or(0.0) * 1000.0)), ("open", &g["topology"]["open_seam_edges"])]),
        trf("stitch.angle_line", &[("max", &format!("{:.1}", n["max"].as_f64().unwrap_or(0.0))), ("mean", &format!("{:.1}", n["mean"].as_f64().unwrap_or(0.0)))]),
        trf("stitch.band_line", &[("flips", &g["band"]["flips"]), ("folds", &g["band"]["folded_edges"]), ("body", &g["interpenetration"]["body_vertices_inside_head"]),
                                   ("head", &g["interpenetration"]["head_vertices_inside_body"])]),
    ];
    lines.extend(g["failed"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|f| format!("- {f}")));
    lines.join("\n")
}

impl crate::studio::Studio<'_> {
    pub fn stitch_panel(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        let loaded = self.world.session.is_some();
        egui::CollapsingHeader::new(tr("panel.stitch")).id_salt("stitch").default_open(false).show(ui, |ui| {
            if !loaded {
                ui.label(egui::RichText::new(tr("studio.load_first")).weak());
                return;
            }
            let st = &mut self.world.stitch;
            egui::Grid::new("stitch_paths").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(tr("stitch.store"));
                browse::field(ui, &mut self.s.browse, "stitch.store", &mut st.store, tr("stitch.store_placeholder"), Pick::Folder);
                ui.end_row();
                ui.label(tr("stitch.body_pack"));
                browse::field(ui, &mut self.s.browse, "stitch.body", &mut st.body, tr("stitch.body_placeholder"), Pick::Folder);
                ui.end_row();
            });
            let spec_body = self.world.session.as_ref().is_some_and(|s| !s.character.body.is_null());
            ui.separator();
            ui.label(egui::RichText::new(tr("stitch.character_body")).strong());
            let st = &mut self.world.stitch;
            egui::Grid::new("stitch_refs").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(tr("stitch.body_ref"));
                ui.add(egui::TextEdit::singleline(&mut st.body_ref).hint_text(tr("stitch.ref_hint")).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(tr("stitch.targets_ref"));
                ui.add(egui::TextEdit::singleline(&mut st.targets_ref).hint_text(tr("stitch.ref_hint")).desired_width(f32::INFINITY));
                ui.end_row();
            });
            let mut assign: Option<Option<Value>> = None;
            ui.horizontal(|ui| {
                let ready = !st.body_ref.trim().is_empty() && !st.targets_ref.trim().is_empty();
                if ui.add_enabled(ready, egui::Button::new(tr("stitch.set_body"))).clicked() {
                    assign = Some(Some(json!({"pack": st.body_ref.trim(), "targets": st.targets_ref.trim()})));
                }
                if ui.add_enabled(spec_body, egui::Button::new(tr("stitch.remove_body"))).clicked() {
                    assign = Some(None);
                }
            });
            if spec_body {
                ui.label(egui::RichText::new(tr("stitch.spec_body_active")).weak());
            }
            if let Some(a) = assign {
                let removing = a.is_none();
                self.world.body_assign(a);
                if removing {
                    self.undo_hint(tr("stitch.remove_body"));
                }
            }
            let look_errors = self.world.wear_look_errors();
            let st = &mut self.world.stitch;
            let mut restitch = false;
            for (i, (id, lo, hi, step, _)) in CONTROLS.iter().enumerate() {
                let r = ui.add(egui::Slider::new(&mut st.values[i], *lo..=*hi).step_by(*step).text(tr(&format!("stitch.control.{id}"))));
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    restitch = true;
                }
            }
            let mut redraw = false;
            redraw |= ui.checkbox(&mut st.show, tr("stitch.show_body")).changed();
            redraw |= ui.checkbox(&mut st.seam, tr("stitch.seam_overlay")).changed();
            ui.checkbox(&mut st.auto, tr("stitch.auto"));
            let busy = st.job.is_some();
            ui.horizontal(|ui| {
                if ui.button(tr("stitch.go")).clicked() {
                    restitch = true;
                }
                if busy {
                    ui.spinner();
                }
            });
            let colour = match st.pass {
                Some(true) => ui.visuals().text_color(),
                Some(false) => ui.visuals().error_fg_color,
                None => ui.visuals().weak_text_color(),
            };
            ui.colored_label(colour, &st.status);
            for (name, e) in &look_errors {
                ui.colored_label(ui.visuals().error_fg_color, trf("stitch.look_failed", &[("name", name), ("error", e)]));
            }
            if restitch {
                self.world.stitch_go();
            } else if redraw {
                self.world.stitch_draw();
            }
        });
    }
}

impl World {
    pub fn stitch_go(&mut self) {
        let Some(s) = &self.session else {
            self.stitch.status = tr("studio.load_first").into();
            return;
        };
        let store = if self.stitch.store.trim().is_empty() { s.store.clone() } else { self.stitch.store.trim().to_string() };
        if self.stitch.body.trim().is_empty() && s.character.body.is_null() {
            self.stitch.status = tr("stitch.need_body").into();
            self.stitch.pass = None;
            return;
        }
        if self.stitch.job.is_some() {
            self.stitch.pending = true;
            return;
        }
        let character = s.settle_input(&s.character, false);
        self.stitch.stitched_shape = Some(shape_key(&character));
        let mut input = json!({"store": store, "character": character, "return_mesh": true});
        if !self.stitch.body.trim().is_empty() {
            input["body"] = json!(self.stitch.body.trim());
        }
        if let Some(m) = character.get("macro") {
            input["macro"] = m.clone();
        }
        for (i, c) in CONTROLS.iter().enumerate() {
            input[c.0] = json!(self.stitch.values[i]);
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let env = gf_api::call(&gf_api::Ctx::from_env(), "character.stitch", &input);
            let out = if env["ok"] == true {
                Ok((env["result"].clone(), true))
            } else if env["error"]["code"] == "gate_failed" && env["error"]["details"]["mesh"].is_object() {
                Ok((env["error"]["details"].clone(), false))
            } else {
                Err(format!("character.stitch: {}", env["error"]["message"].as_str().unwrap_or("")))
            };
            let _ = tx.send(out);
        });
        self.stitch.job = Some(rx);
        self.stitch.wanted = true;
        self.stitch.status = tr("stitch.stitching").into();
        self.stitch.pass = None;
    }

    pub fn extra_neutral_want(&mut self) {
        if self.ref_source != "neutral" || self.extra_neutral_job.is_some() || self.stitch.last.is_none() || !self.state.vp.iter().any(|v| v.mode == crate::viewer::DISPLACEMENT) {
            return;
        }
        let Some(s) = &self.session else { return };
        if s.character.body.is_null() && self.stitch.body.trim().is_empty() {
            return;
        }
        let mut body = s.character.body.clone();
        if let Some(o) = body.as_object_mut() {
            for k in ["weights", "compounds", "groom"] {
                o.remove(k);
            }
        }
        let store = if self.stitch.store.trim().is_empty() { s.store.clone() } else { self.stitch.store.trim().to_string() };
        let key = format!("{store}|{}|{body}|{:?}", self.stitch.body.trim(), self.stitch.values);
        if self.extra_neutral_key.as_deref() == Some(key.as_str()) {
            return;
        }
        let neutral = crate::session::Character {
            name: "neutral".into(),
            weights: Default::default(),
            macros: Value::Null,
            residual: Value::Null,
            eyeballs: Value::Null,
            skin: Value::Null,
            body,
            ..s.character.clone()
        };
        let mut input = json!({"store": store, "character": s.settle_input(&neutral, false), "return_mesh": true, "enforce": false});
        if !self.stitch.body.trim().is_empty() {
            input["body"] = json!(self.stitch.body.trim());
        }
        for (i, c) in CONTROLS.iter().enumerate() {
            input[c.0] = json!(self.stitch.values[i]);
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let env = gf_api::call(&gf_api::Ctx::from_env(), "character.stitch", &input);
            let _ = tx.send(if env["ok"] == true { Ok(env["result"].clone()) } else { Err(env["error"]["message"].as_str().unwrap_or("character.stitch failed").to_string()) });
        });
        self.extra_neutral_key = Some(key);
        self.extra_neutral_job = Some(rx);
    }

    pub fn extra_neutral_poll(&mut self) {
        let Some(rx) = &self.extra_neutral_job else { return };
        let Ok(out) = rx.try_recv() else { return };
        self.extra_neutral_job = None;
        match out.and_then(|r| mesh(&r, true)) {
            Ok(m) => {
                let mut refs: std::collections::HashMap<String, Vec<f32>> = m.wearables.into_iter().map(|w| (format!("wear:{}", w.key), w.positions)).collect();
                refs.insert("stitch-body".into(), m.positions);
                self.extra_neutral = refs;
                self.refresh_extra_refs();
            }
            Err(e) => {
                self.extra_neutral_key = None;
                self.note(trf("designer.reference_failed", &[("error", &e)]));
            }
        }
    }

    pub fn stitch_poll(&mut self) {
        let Some(rx) = &self.stitch.job else { return };
        let Ok(out) = rx.try_recv() else { return };
        self.stitch.job = None;
        match out.and_then(|(r, pass)| mesh(&r, pass).map(|m| (r, m))) {
            Ok((r, m)) => {
                self.stitch.status = report(&r, m.pass);
                self.stitch.pass = Some(m.pass);
                self.stitch.last = Some(m);
                self.stitch.stale = false;
            }
            Err(e) => {
                self.stitch.last = None;
                self.stitch.status = trf("stitch.failed", &[("error", &e)]);
                self.stitch.pass = Some(false);
            }
        }
        self.stitch_draw();
        self.extra_neutral_want();
        if std::mem::take(&mut self.stitch.pending) {
            self.stitch_go();
        }
    }

    pub fn stitch_draw(&mut self) {
        let visible = self.stitch.show;
        let (body, seam, head) = match &self.stitch.last {
            Some(m) => (
                visible.then(|| (m.positions.clone(), m.normals.clone(), m.indices.clone(), if m.pass { BODY } else { FAIL })),
                ((self.stitch.seam || !m.pass) && !self.stitch.stale).then(|| (m.lines.clone(), if m.pass { [1.0, 0.35, 0.2] } else { [1.0, 0.0, 0.0] })),
                if visible && !self.stitch.stale { m.head.clone() } else { None },
            ),
            None => (None, None, None),
        };
        self.set_extra("stitch-body", body);
        let body_uvs = self.stitch.last.as_ref().map(|m| m.uvs.clone()).unwrap_or_default();
        self.set_extra_uvs("stitch-body", body_uvs);
        self.wear_slots = self.stitch.last.as_ref().map(|m| m.wearables.iter().map(|w| (w.key.clone(), w.name.clone())).collect()).unwrap_or_default();
        let wear: Vec<(Vec<f32>, Vec<f32>, Vec<u32>, [f32; 3])> = match &self.stitch.last {
            Some(m) if visible => m.wearables.iter().enumerate().map(|(i, w)| (w.positions.clone(), w.normals.clone(), w.indices.clone(), w.color.unwrap_or(WEAR[i % WEAR.len()]))).collect(),
            _ => Vec::new(),
        };
        let drawn = wear.len();
        let wear_uvs: Vec<Vec<f32>> = self.stitch.last.as_ref().map(|m| m.wearables.iter().map(|w| w.uvs.clone()).collect()).unwrap_or_default();
        let items: Vec<(Option<String>, bool)> = match &self.stitch.last {
            Some(m) if visible => m.wearables.iter().map(|w| (w.asset.clone(), w.strands)).collect(),
            _ => Vec::new(),
        };
        let looked: Vec<Option<String>> = items.iter().map(|(a, strands)| a.as_deref().filter(|_| !strands).and_then(|a| self.wear_look_key(a))).collect();
        for (i, (mut w, uvs)) in wear.into_iter().zip(wear_uvs).enumerate() {
            let look = looked.get(i).cloned().flatten().and_then(|k| self.stitch.looks.get(&k));
            if let Some(c) = look.and_then(|l| l.colour) {
                w.3 = c;
            }
            let material = look.and_then(|l| l.material.clone());
            self.set_extra(&format!("wear-{i}"), Some(w));
            self.set_extra_uvs(&format!("wear-{i}"), uvs);
            self.set_extra_material(&format!("wear-{i}"), material);
        }
        let keep: std::collections::HashSet<String> = looked.into_iter().flatten().collect();
        self.stitch.looks.retain(|k, l| keep.contains(k) || l.job.is_some());
        for i in drawn..self.stitch.drawn_wear {
            self.set_extra(&format!("wear-{i}"), None);
        }
        self.stitch.drawn_wear = drawn;
        self.set_overlay("stitch-seam", seam);
        let _ = self.set_pose("stitch-head", head);
    }

    pub fn wear_material(&self, asset: &str) -> Value {
        self.session.as_ref().and_then(|s| s.character.body["wearables"].as_array()?.iter().find(|w| w["asset"] == asset).map(|w| w["material"].clone())).unwrap_or(Value::Null)
    }

    fn wear_look_id(&self, asset: &str) -> Option<(String, Value, String)> {
        let store = self.session.as_ref()?.store.clone();
        let mut material = self.wear_material(asset);
        let auto = self.stitch.last.as_ref().and_then(|m| m.wearables.iter().find(|w| w.asset.as_deref() == Some(asset))).and_then(|w| w.auto_tint.clone());
        if let Some(t) = auto.filter(|_| material["tint"].is_null()) {
            if !material.is_object() {
                material = json!({});
            }
            material["tint"] = t;
        }
        let key = format!("{store}|{asset}|{material}");
        Some((store, material, key))
    }

    pub fn wear_look_error(&self, asset: &str) -> Option<String> {
        let (_, _, key) = self.wear_look_id(asset)?;
        self.stitch.looks.get(&key)?.error.clone()
    }

    pub fn wear_look_errors(&self) -> Vec<(String, String)> {
        let Some(m) = &self.stitch.last else { return Vec::new() };
        m.wearables.iter().filter(|w| !w.strands).filter_map(|w| Some((w.name.clone(), self.wear_look_error(w.asset.as_deref()?)?))).collect()
    }

    pub fn wear_looks_retry(&mut self, redraw: bool) {
        let before = self.stitch.looks.len();
        self.stitch.looks.retain(|_, l| l.error.is_none());
        if redraw && self.stitch.looks.len() != before && self.stitch.last.is_some() {
            self.stitch_draw();
        }
    }

    fn wear_look_key(&mut self, asset: &str) -> Option<String> {
        let (store, material, key) = self.wear_look_id(asset)?;
        if !self.stitch.looks.contains_key(&key) {
            let input = json!({"store": store, "wearable": asset, "material": material, "max_size": crate::stitch::LOOK_MAX});
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let env = gf_api::call(&gf_api::Ctx::from_env(), "wearable.texture", &input);
                let _ = tx.send(if env["ok"] == true { Ok(env["result"].clone()) } else { Err(env["error"]["message"].as_str().unwrap_or("wearable.texture failed").to_string()) });
            });
            self.stitch.looks.insert(key.clone(), WearLook { asset: asset.to_string(), material: None, colour: None, job: Some(rx), error: None });
        }
        Some(key)
    }

    pub fn wear_looks_poll(&mut self) {
        let mut arrived = false;
        let mut failed = Vec::new();
        for l in self.stitch.looks.values_mut() {
            let Some(rx) = &l.job else { continue };
            let Ok(out) = rx.try_recv() else { continue };
            l.job = None;
            arrived = true;
            match out {
                Ok(r) => {
                    l.colour = r["colour"].as_array().filter(|c| c.len() == 3).map(|c| [0, 1, 2].map(|k| c[k].as_f64().unwrap_or(0.5) as f32));
                    let (w, h) = (r["width"].as_u64().unwrap_or(0) as usize, r["height"].as_u64().unwrap_or(0) as usize);
                    l.material = r["albedo_rgba_u8_b64"].as_str().and_then(|b| gf_api::designer::from_base64(b).ok()).map(|rgba| crate::world::ExtraMaterial {
                        width: w,
                        height: h,
                        rgba: std::sync::Arc::new(rgba),
                        roughness: r["roughness"].as_f64().unwrap_or(0.85) as f32,
                        cut: r["alpha_cutoff"].as_f64().unwrap_or(0.0) as f32,
                        repeat: r["repeat"].as_bool().unwrap_or(false),
                    });
                }
                Err(e) => {
                    failed.push((l.asset.clone(), e.clone()));
                    l.error = Some(e);
                }
            }
        }
        for (asset, e) in failed {
            let name = self.stitch.last.as_ref().and_then(|m| m.wearables.iter().find(|w| w.asset.as_deref() == Some(asset.as_str()))).map_or_else(|| asset.clone(), |w| w.name.clone());
            self.note(trf("stitch.look_failed", &[("name", &name), ("error", &e)]));
        }
        if arrived && self.stitch.last.is_some() {
            self.stitch_draw();
        }
    }

    pub fn wear_looks_busy(&self) -> bool {
        self.stitch.looks.values().any(|l| l.job.is_some())
    }

    pub fn body_assign(&mut self, body: Option<Value>) {
        let Some(s) = self.session.as_mut() else { return };
        let value = body.unwrap_or(Value::Null);
        if s.character.body == value {
            return;
        }
        s.character.body = value;
        self.stitch.wanted = true;
        self.request_settle();
    }

    pub fn stitch_changed(&mut self, slider: bool) {
        if self.stitch.last.is_none() {
            return;
        }
        self.wear_looks_retry(false);
        if !slider
            && !self.stitch.stale
            && self.stitch.job.is_none()
            && let Some(s) = &self.session
            && self.stitch.stitched_shape.as_deref() == Some(shape_key(&s.settle_input(&s.character, false)).as_str())
        {
            self.stitch_draw();
            return;
        }
        if slider {
            if !self.stitch.stale {
                self.stitch.stale = true;
                self.stitch.status = if self.stitch.auto { tr("stitch.changed_auto") } else { tr("stitch.changed") }.into();
                self.stitch_draw();
            }
        } else if self.stitch.auto && self.stitch.show {
            self.stitch_go();
        } else if !self.stitch.stale {
            self.stitch.stale = true;
            self.stitch.status = tr("stitch.changed").into();
            self.stitch_draw();
        }
    }
}
