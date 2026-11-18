use std::collections::BTreeMap;

use eframe::egui;
use serde_json::{Map, Value, json};

use crate::i18n::{tr, trf};
use crate::world::World;

pub struct Pair {
    pub id: String,
    pub family: String,
    pub incr: Option<String>,
    pub decr: Option<String>,
}

pub struct StoreWear {
    pub reference: String,
    pub name: String,
    pub z_depth: f64,
    pub transparent: bool,
    pub category: String,
    pub kept: bool,
    pub face_part: Option<String>,
}

pub struct StoreFabric {
    pub reference: String,
    pub name: String,
    pub repeats_per_m: f64,
}

pub enum MaterialEdit {
    Tint(Option<[f64; 3]>),
    Fabric(Option<String>),
    Mode(String),
    Scale(Option<f64>),
    Roughness(Option<f64>),
}

pub struct FabricDraft {
    pub asset: String,
    pub name: String,
    pub kind: String,
    pub colour: [u8; 3],
    pub two: bool,
    pub colour2: [u8; 3],
    pub pattern: String,
    pub pattern_mm: f64,
    pub patches: u32,
    pub wear: f64,
    pub dirt: f64,
    pub seed: u64,
    pub tile_mm: f64,
    pub thread_on: bool,
    pub thread_mm: f64,
    pub size: usize,
    pub status: Option<String>,
    pub job: Option<std::sync::mpsc::Receiver<Result<Value, String>>>,
}

impl FabricDraft {
    pub fn new(asset: &str) -> FabricDraft {
        FabricDraft {
            asset: asset.to_string(),
            name: String::new(),
            kind: "plain".into(),
            colour: [0x7a, 0x6a, 0x58],
            two: false,
            colour2: [0xd8, 0xd0, 0xc0],
            pattern: "none".into(),
            pattern_mm: 10.0,
            patches: 0,
            wear: 0.0,
            dirt: 0.0,
            seed: 1,
            tile_mm: 100.0,
            thread_on: false,
            thread_mm: 1.0,
            size: 512,
            status: None,
            job: None,
        }
    }

    pub fn input(&self, store: &str) -> Value {
        let lin = |c: [u8; 3]| c.map(|x| (gf_core::fabric::to_linear(x) as f64 * 1e4).round() / 1e4);
        let mut v = json!({"store": store, "kind": self.kind, "colour": lin(self.colour), "pattern": self.pattern, "pattern_mm": self.pattern_mm, "patches": self.patches,
                           "wear": self.wear, "dirt": self.dirt, "seed": self.seed, "tile_mm": self.tile_mm, "size": self.size});
        if self.two {
            v["colour2"] = json!(lin(self.colour2));
        }
        if self.thread_on {
            v["thread_mm"] = json!(self.thread_mm);
        }
        if !self.name.trim().is_empty() {
            v["name"] = json!(self.name.trim());
        }
        v
    }
}

pub struct GarmentDraft {
    pub kind: String,
    pub colour: [u8; 3],
    pub name: String,
    pub tie: String,
    pub ears: String,
    pub tail: f64,
    pub front_mm: f64,
    pub knot: String,
    pub back: f64,
    pub front: f64,
    pub bib: bool,
    pub length: f64,
    pub width: f64,
    pub flare_deg: f64,
    pub route: String,
    pub width_mm: f64,
    pub hip: f64,
    pub status: Option<String>,
    pub progress: Option<(f32, String)>,
    pub started: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    pub job: Option<String>,
    pub polled: Option<std::time::Instant>,
}

fn hex_colour(hex: &str) -> [u8; 3] {
    let h = hex.trim_start_matches('#');
    [0, 1, 2].map(|i| h.get(2 * i..2 * i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(128))
}

impl GarmentDraft {
    pub fn new(kind: &str) -> GarmentDraft {
        GarmentDraft {
            kind: kind.to_string(),
            colour: hex_colour(gf_api::tasks::garment::default_colour(kind).unwrap_or("#808080")),
            name: String::new(),
            tie: "chin".into(),
            ears: "over".into(),
            tail: 1.0,
            front_mm: 10.0,
            knot: "knot".into(),
            back: 1.0,
            front: 1.0,
            bib: false,
            length: 1.0,
            width: 1.0,
            flare_deg: 6.0,
            route: "left".into(),
            width_mm: 30.0,
            hip: 1.0,
            status: None,
            progress: None,
            started: None,
            job: None,
            polled: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.started.is_some() || self.job.is_some()
    }

    pub fn set_kind(&mut self, kind: &str) {
        if self.kind == kind {
            return;
        }
        let own = gf_api::tasks::garment::default_colour(&self.kind).map(hex_colour);
        if own == Some(self.colour) {
            self.colour = hex_colour(gf_api::tasks::garment::default_colour(kind).unwrap_or("#808080"));
        }
        self.kind = kind.to_string();
    }

    pub fn input(&self) -> Value {
        let mut v = json!({"kind": self.kind, "colour": format!("#{:02x}{:02x}{:02x}", self.colour[0], self.colour[1], self.colour[2])});
        match self.kind.as_str() {
            "headscarf" => {
                v["tie"] = json!(self.tie);
                v["ears"] = json!(self.ears);
                v["tail"] = json!(self.tail);
                v["front_mm"] = json!(self.front_mm);
            }
            "shawl" => {
                v["knot"] = json!(self.knot);
                v["back"] = json!(self.back);
                v["front"] = json!(self.front);
            }
            "strap" => {
                v["route"] = json!(self.route);
                v["width_mm"] = json!(self.width_mm);
                v["hip"] = json!(self.hip);
            }
            _ => {
                v["bib"] = json!(if self.bib { "on" } else { "off" });
                v["length"] = json!(self.length);
                v["width"] = json!(self.width);
                v["flare_deg"] = json!(self.flare_deg);
            }
        }
        if !self.name.trim().is_empty() {
            v["name"] = json!(self.name.trim());
        }
        v
    }
}

pub fn srgb_of(lin: [f64; 3]) -> [u8; 3] {
    lin.map(|c| gf_core::fabric::to_srgb_u8(c as f32))
}

#[derive(Default)]
pub struct BodyUi {
    pub fabrics: Vec<StoreFabric>,
    pub fabric_key: String,
    pub fabric_job: Option<std::sync::mpsc::Receiver<(String, Vec<StoreFabric>)>>,
    pub fabric_draft: Option<FabricDraft>,
    pub garment_draft: Option<GarmentDraft>,
    pub key: String,
    pub pairs: Vec<Pair>,
    pub compounds: Vec<String>,
    pub genitals: Vec<String>,
    pub physics: Vec<String>,
    pub wear_key: String,
    pub store_wear: Vec<StoreWear>,
    pub wear_job: Option<std::sync::mpsc::Receiver<(String, Vec<StoreWear>)>>,
    pub error: Option<String>,
    pub edit_error: Option<String>,
    pub last_groom: Option<Value>,
    pub wear_filter: String,
    pub filter: String,
    live: BTreeMap<String, f64>,
    colour_live: BTreeMap<String, [u8; 3]>,
    groom_colour: Option<(&'static str, [u8; 3])>,
    retry_at: Option<std::time::Instant>,
}

const GROOM_SHOWN: &[(&str, f64, f64, usize)] = &[
    ("strands", 1.0, 100.0, 0),
    ("length_m", 100.0, 0.5, 1),
    ("sides_m", 100.0, 0.1, 1),
    ("fade_m", 100.0, 0.1, 1),
    ("lift", 1.0, 0.01, 2),
    ("forehead", 1.0, 0.01, 2),
    ("fringe_m", 100.0, 0.5, 1),
    ("frame_m", 100.0, 0.5, 1),
    ("highlights", 1.0, 0.01, 2),
    ("droop", 1.0, 0.01, 2),
    ("clumps", 1.0, 5.0, 0),
    ("clump", 1.0, 0.01, 2),
    ("curl_radius_m", 1000.0, 0.1, 1),
    ("curl_turns_per_m", 1.0, 0.5, 1),
    ("frizz_m", 1000.0, 0.1, 1),
    ("seed", 1.0, 1.0, 0),
];


fn weight(body: &Value, id: &Option<String>) -> f64 {
    id.as_ref().and_then(|t| body["weights"][t].as_f64()).unwrap_or(0.0)
}

pub fn pair_value(body: &Value, p: &Pair) -> f64 {
    weight(body, &p.incr) - weight(body, &p.decr)
}

fn put(map: &mut Map<String, Value>, key: &str, v: f64) {
    if v == 0.0 {
        map.remove(key);
    } else {
        map.insert(key.to_string(), json!(v));
    }
}

impl World {
    pub fn body_sliders_load(&mut self) {
        let Some(s) = &self.session else { return };
        let Some(targets) = s.character.body["targets"].as_str() else { return };
        let key = format!("{}|{targets}|{}", s.store, s.catalog);
        if self.body_ui.key == key && self.body_ui.retry_at.is_none_or(|t| std::time::Instant::now() < t) {
            return;
        }
        self.body_ui.key = key;
        let env = gf_api::call(&gf_api::Ctx::from_env(), "body.sliders", &json!({"store": s.store, "targets": targets, "catalog": s.catalog}));
        if env["ok"] != true {
            self.body_ui.pairs.clear();
            self.body_ui.compounds.clear();
            self.body_ui.error = Some(env["error"]["message"].as_str().unwrap_or("").to_string());
            self.body_ui.retry_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
            return;
        }
        self.body_ui.retry_at = None;
        let r = &env["result"];
        let text = |v: &Value| v.as_str().map(str::to_string);
        self.body_ui.pairs = r["pairs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| Pair { id: text(&p["id"]).unwrap_or_default(), family: text(&p["family"]).unwrap_or_default(), incr: text(&p["incr"]), decr: text(&p["decr"]) })
            .collect();
        self.body_ui.compounds = r["compounds"].as_array().into_iter().flatten().filter(|c| c["missing"].as_array().is_none_or(Vec::is_empty)).filter_map(|c| text(&c["name"])).collect();
        self.body_ui.genitals = r["genitals"].as_array().into_iter().flatten().filter_map(text).collect();
        self.body_ui.physics = r["physics"].as_array().into_iter().flatten().filter_map(text).collect();
        self.body_ui.error = None;
        self.body_ui.edit_error = None;
    }

    pub fn body_edit(&mut self, edit: impl FnOnce(&mut Map<String, Value>)) -> bool {
        let Some(s) = self.session.as_mut() else { return false };
        let Some(body) = s.character.body.as_object() else { return false };
        let mut next = body.clone();
        edit(&mut next);
        for field in ["weights", "compounds"] {
            if next.get(field).and_then(Value::as_object).is_some_and(Map::is_empty) {
                next.remove(field);
            }
        }
        if next.get("wearables").and_then(Value::as_array).is_some_and(Vec::is_empty) {
            next.remove("wearables");
        }
        let next = Value::Object(next);
        if next == s.character.body {
            return false;
        }
        s.character.body = next;
        self.stitch.wanted = true;
        self.request_settle();
        true
    }

    pub fn body_set_pair(&mut self, id: &str, v: f64) -> Result<bool, String> {
        let p = self.body_ui.pairs.iter().find(|p| p.id == id).ok_or_else(|| format!("{id} is not a body slider"))?;
        let (incr, decr) = (p.incr.clone(), p.decr.clone());
        let lo = if decr.is_some() { -1.0 } else { 0.0 };
        let v = v.clamp(lo, if incr.is_some() { 1.0 } else { 0.0 });
        Ok(self.body_edit(|b| {
            let w = b.entry("weights").or_insert_with(|| json!({}));
            let Some(w) = w.as_object_mut() else { return };
            if let Some(t) = &incr {
                put(w, t, v.max(0.0));
            }
            if let Some(t) = &decr {
                put(w, t, (-v).max(0.0));
            }
        }))
    }

    pub fn body_set_compound(&mut self, name: &str, v: f64) -> Result<bool, String> {
        if !self.body_ui.compounds.iter().any(|c| c == name) {
            return Err(format!("{name} is not a compound parameter of this body"));
        }
        let v = v.clamp(-1.0, 1.0);
        Ok(self.body_edit(|b| {
            let c = b.entry("compounds").or_insert_with(|| json!({}));
            if let Some(c) = c.as_object_mut() {
                put(c, name, v);
            }
        }))
    }

    pub fn wearables_load(&mut self) {
        let Some(s) = &self.session else { return };
        if self.body_ui.wear_key == s.store {
            return;
        }
        self.body_ui.wear_key = s.store.clone();
        let store = s.store.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let env = gf_api::call(&gf_api::Ctx::from_env(), "wearable.list", &json!({"store": store}));
            let rows = env["result"]["wearables"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| {
                    Some(StoreWear {
                        reference: w["wearable"].as_str()?.to_string(),
                        name: w["name"].as_str().unwrap_or("").to_string(),
                        z_depth: w["z_depth"].as_f64().unwrap_or(50.0),
                        transparent: w["transparent"].as_bool().unwrap_or(false),
                        category: w["category"].as_str().unwrap_or("other").to_string(),
                        kept: w["category_source"] == "store",
                        face_part: w["face_part"].as_str().map(str::to_string),
                    })
                })
                .collect();
            let _ = tx.send((store, rows));
        });
        self.body_ui.wear_job = Some(rx);
    }

    pub fn wear_categorize(&mut self, asset: &str, category: &str) -> Result<(), String> {
        let store = self.session.as_ref().map(|s| s.store.clone()).ok_or("nothing is loaded")?;
        let w = self.body_ui.store_wear.iter().find(|w| w.reference == asset).ok_or_else(|| format!("{asset} is not in the store's wearables"))?;
        if (category.is_empty() && !w.kept) || (w.kept && w.category == category) {
            return Ok(());
        }
        let r = self.wear_category_set(&store, asset, category)?;
        let before = r["before"].as_str().unwrap_or_default().to_string();
        if before == category {
            return Ok(());
        }
        let shown = r["category"].as_str().unwrap_or(category).to_string();
        self.journal.store_done.push((store, asset.to_string(), before, category.to_string(), shown));
        self.journal_push(crate::history::Domain::Store);
        Ok(())
    }

    pub fn wear_category_set(&mut self, store: &str, asset: &str, category: &str) -> Result<Value, String> {
        let env = gf_api::call(&gf_api::Ctx::from_env(), "wearable.categorize", &json!({"store": store, "wearable": asset, "category": category}));
        if env["ok"] != true {
            return Err(env["error"]["message"].as_str().unwrap_or("wearable.categorize failed").to_string());
        }
        if let Some(w) = self.body_ui.store_wear.iter_mut().find(|w| w.reference == asset) {
            w.category = env["result"]["category"].as_str().unwrap_or(category).to_string();
            w.kept = env["result"]["category_source"] == "store";
        }
        Ok(env["result"].clone())
    }

    pub fn wear_category_label(&self, asset: &str) -> String {
        self.body_ui.store_wear.iter().find(|w| w.reference == asset).map_or_else(|| asset.trim_start_matches("sha256:").get(..8).unwrap_or(asset).to_string(), |w| w.name.clone())
    }

    pub fn fabrics_load(&mut self) {
        let Some(s) = &self.session else { return };
        if self.body_ui.fabric_key == s.store {
            return;
        }
        self.body_ui.fabric_key = s.store.clone();
        let store = s.store.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let env = gf_api::call(&gf_api::Ctx::from_env(), "fabric.list", &json!({"store": store}));
            let rows = env["result"]["fabrics"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| Some(StoreFabric { reference: f["fabric"].as_str()?.to_string(), name: f["name"].as_str().unwrap_or("").to_string(), repeats_per_m: f["repeats_per_m"].as_f64().unwrap_or(10.0) }))
                .collect();
            let _ = tx.send((store, rows));
        });
        self.body_ui.fabric_job = Some(rx);
    }

    pub fn body_wear_material(&mut self, asset: &str, edit: MaterialEdit) -> Result<bool, String> {
        match &edit {
            MaterialEdit::Tint(Some(t)) if !t.iter().all(|x| x.is_finite() && (0.0..=gf_core::body_shape::TINT_MAX).contains(x)) => return Err(format!("tint {t:?} is not three factors from 0 to {}", gf_core::body_shape::TINT_MAX)),
            MaterialEdit::Fabric(Some(f)) if !f.starts_with("sha256:") => return Err(format!("{f} is not a fabric reference (sha256:...)")),
            MaterialEdit::Mode(m) if !gf_core::fabric::MODES.contains(&m.as_str()) => return Err(format!("fabric mode {m} is not one of {:?}", gf_core::fabric::MODES)),
            MaterialEdit::Scale(Some(s)) if !(s.is_finite() && *s > 0.0 && *s <= 1000.0) => return Err(format!("fabric scale {s} is not above 0 and up to 1000 repeats per metre")),
            MaterialEdit::Roughness(Some(r)) if !(r.is_finite() && (0.0..=1.0).contains(r)) => return Err(format!("roughness {r} is not from 0 to 1")),
            _ => {}
        }
        Ok(self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] != asset {
                    continue;
                }
                let Some(o) = w.as_object_mut() else { continue };
                let mut m = o.get("material").and_then(Value::as_object).cloned().unwrap_or_default();
                match &edit {
                    MaterialEdit::Tint(Some(t)) if *t != [1.0; 3] => {
                        m.insert("tint".into(), json!(t.map(|x| (x * 1e4).round() / 1e4)));
                    }
                    MaterialEdit::Tint(_) => {
                        m.remove("tint");
                    }
                    MaterialEdit::Fabric(Some(f)) => {
                        let mut fabric = m.get("fabric").and_then(Value::as_object).cloned().unwrap_or_default();
                        fabric.insert("asset".into(), json!(f));
                        m.insert("fabric".into(), Value::Object(fabric));
                    }
                    MaterialEdit::Fabric(None) => {
                        m.remove("fabric");
                    }
                    MaterialEdit::Mode(mode) => {
                        if let Some(f) = m.get_mut("fabric").and_then(Value::as_object_mut) {
                            if mode == "replace" {
                                f.remove("mode");
                            } else {
                                f.insert("mode".into(), json!(mode));
                            }
                        }
                    }
                    MaterialEdit::Scale(s) => {
                        if let Some(f) = m.get_mut("fabric").and_then(Value::as_object_mut) {
                            match s {
                                Some(s) => f.insert("scale".into(), json!(s)),
                                None => f.remove("scale"),
                            };
                        }
                    }
                    MaterialEdit::Roughness(Some(r)) => {
                        m.insert("roughness".into(), json!(r));
                    }
                    MaterialEdit::Roughness(None) => {
                        m.remove("roughness");
                    }
                }
                if m.is_empty() {
                    o.remove("material");
                } else {
                    o.insert("material".into(), Value::Object(m));
                }
            }
        }))
    }

    pub fn fabric_make_start(&mut self) {
        let Some(store) = self.session.as_ref().map(|s| s.store.clone()) else { return };
        let Some(d) = self.body_ui.fabric_draft.as_mut() else { return };
        if d.job.is_some() {
            return;
        }
        let input = d.input(&store);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let env = gf_api::call(&gf_api::Ctx::from_env(), "fabric.make", &input);
            let _ = tx.send(if env["ok"] == true { Ok(env["result"].clone()) } else { Err(env["error"]["message"].as_str().unwrap_or("fabric.make failed").to_string()) });
        });
        d.status = Some(tr("fabric.making").into());
        d.job = Some(rx);
    }

    pub fn fabric_make_poll(&mut self) {
        let Some(d) = self.body_ui.fabric_draft.as_mut() else { return };
        let Some(rx) = &d.job else { return };
        let Ok(out) = rx.try_recv() else { return };
        d.job = None;
        match out {
            Ok(r) => {
                let asset = d.asset.clone();
                let fabric = r["fabric"].as_str().unwrap_or_default().to_string();
                self.body_ui.fabric_draft = None;
                self.body_ui.fabric_key.clear();
                self.fabrics_load();
                match self.body_wear_material(&asset, MaterialEdit::Fabric(Some(fabric))) {
                    Ok(_) => self.note(trf("fabric.made", &[("name", &r["name"].as_str().unwrap_or("")), ("mm", &r["thread_mm"])])),
                    Err(e) => self.body_ui.edit_error = Some(e),
                }
            }
            Err(e) => d.status = Some(trf("fabric.failed", &[("error", &e)])),
        }
    }

    pub fn garment_make_start(&mut self, project: &str) {
        let Some(values) = self.session.as_ref().map(|_| crate::wizard::run_values(self)) else { return };
        let Some(character) = self.settle_input() else { return };
        let Some(d) = self.body_ui.garment_draft.as_mut() else { return };
        if d.busy() {
            return;
        }
        let input = d.input();
        let project = project.to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let out = (|| -> Result<String, String> {
                let ctx = crate::wizard::ctx()?;
                let call = |name: &str, input: Value| -> Result<Value, String> {
                    let env = gf_api::call(&ctx, name, &input);
                    if env["ok"] == true { Ok(env["result"].clone()) } else { Err(env["error"]["message"].as_str().unwrap_or("the command failed").to_string()) }
                };
                let state = call("wizards.start", json!({"wizard": "make_garment", "project": project, "values": values}))?;
                let spec = std::path::Path::new(state["dir"].as_str().unwrap_or_default()).join(gf_api::wizards::SAVED_CHARACTER).display().to_string();
                let mut save = character;
                save["out"] = json!(spec);
                if let Some(o) = save.as_object_mut() {
                    o.remove("uvs");
                }
                call("designer.save", save)?;
                let state = call("wizards.step", json!({"run": state["run"], "step": "make", "input": input}))?;
                let step = &state["steps"][0];
                match step["job"].as_str() {
                    Some(job) => Ok(job.to_string()),
                    None => Err(step["error"]["message"].as_str().unwrap_or("wearable.make did not start").to_string()),
                }
            })();
            let _ = tx.send(out);
        });
        d.status = Some(tr("garment.starting").into());
        d.progress = None;
        d.started = Some(rx);
    }

    pub fn garment_make_poll(&mut self) {
        let Some(d) = self.body_ui.garment_draft.as_mut() else { return };
        if let Some(rx) = &d.started
            && let Ok(out) = rx.try_recv()
        {
            d.started = None;
            match out {
                Ok(job) => {
                    d.job = Some(job);
                    d.status = Some(tr("garment.making").into());
                }
                Err(e) => d.status = Some(trf("garment.failed", &[("error", &e)])),
            }
        }
        let Some(job) = d.job.clone() else { return };
        if d.polled.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(250)) {
            return;
        }
        d.polled = Some(std::time::Instant::now());
        let env = gf_api::call(&crate::wizard::ctx().unwrap_or_else(|_| gf_api::Ctx::from_env()), "jobs.status", &json!({"id": job}));
        if env["ok"] != true {
            d.job = None;
            d.status = Some(trf("garment.failed", &[("error", &env["error"]["message"].as_str().unwrap_or(""))]));
            return;
        }
        let record = &env["result"];
        if let Some(p) = record.get("progress").filter(|p| p["total"].as_f64().is_some_and(|t| t > 0.0)) {
            let done = p["done"].as_u64().unwrap_or(0);
            let message = if p["stage"] == "garment" { tr(&format!("garment.stage.{done}")).to_string() } else { String::new() };
            d.progress = Some(((done as f64 / p["total"].as_f64().unwrap_or(1.0)) as f32, message));
        }
        match record["state"].as_str() {
            Some("done") if record["result"]["ok"] == true => {
                let asset = record["result"]["result"]["wearable"].as_str().unwrap_or_default().to_string();
                let name = record["result"]["result"]["name"].as_str().unwrap_or_default().to_string();
                self.body_ui.garment_draft = None;
                self.body_ui.wear_key.clear();
                self.wearables_load();
                match self.body_wear(&asset) {
                    Ok(_) => self.note(trf("garment.made", &[("name", &name)])),
                    Err(e) => self.body_ui.edit_error = Some(e),
                }
            }
            Some("done") | Some("failed") | Some("cancelled") => {
                d.job = None;
                d.progress = None;
                let message = record.pointer("/result/error/message").or(record.pointer("/error/message")).and_then(Value::as_str).unwrap_or("").to_string();
                d.status = Some(trf("garment.failed", &[("error", &message)]));
            }
            _ => {}
        }
    }

    pub fn wearables_poll(&mut self) {
        self.fabric_make_poll();
        self.garment_make_poll();
        if let Some(rx) = &self.body_ui.fabric_job
            && let Ok((store, rows)) = rx.try_recv()
        {
            self.body_ui.fabric_job = None;
            if store == self.body_ui.fabric_key {
                self.body_ui.fabrics = rows;
                self.wear_looks_retry(true);
            }
        }
        let Some(rx) = &self.body_ui.wear_job else { return };
        match rx.try_recv() {
            Ok((store, rows)) => {
                self.body_ui.wear_job = None;
                if store == self.body_ui.wear_key {
                    self.body_ui.store_wear = rows;
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.body_ui.wear_job = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    pub fn body_wear(&mut self, asset: &str) -> Result<bool, String> {
        if !asset.starts_with("sha256:") {
            return Err(format!("{asset} is not a wearable reference (sha256:...)"));
        }
        Ok(self.body_edit(|b| {
            let list = b.entry("wearables").or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut()
                && !list.iter().any(|w| w["asset"] == asset)
            {
                list.push(json!({"asset": asset, "hide_body": true}));
            }
        }))
    }

    pub fn body_unwear(&mut self, asset: &str) -> bool {
        self.body_edit(|b| {
            if let Some(list) = b.get_mut("wearables").and_then(Value::as_array_mut) {
                list.retain(|w| w["asset"] != asset);
            }
        })
    }

    pub fn body_wear_physics(&mut self, asset: &str, kind: &str) -> Result<bool, String> {
        if !(kind == "none" || gf_core::body_shape::WEARABLE_PHYSICS.contains(&kind)) {
            return Err(format!("{kind} is not none or one of {:?}", gf_core::body_shape::WEARABLE_PHYSICS));
        }
        Ok(self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    if kind == "none" {
                        o.remove("physics");
                    } else {
                        o.insert("physics".into(), json!(kind));
                    }
                }
            }
        }))
    }

    pub fn body_wear_layer(&mut self, asset: &str, layer: Option<f64>) -> Result<bool, String> {
        if let Some(l) = layer
            && !(l.is_finite() && (0.0..=1000.0).contains(&l))
        {
            return Err(format!("layer {l} is not a number from 0 to 1000"));
        }
        Ok(self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    match layer {
                        Some(l) => o.insert("layer".into(), json!(l)),
                        None => o.remove("layer"),
                    };
                }
            }
        }))
    }

    pub fn body_wear_opening(&mut self, asset: &str, metres: f64) -> Result<bool, String> {
        if !(metres.is_finite() && (0.0..=0.2).contains(&metres)) {
            return Err(format!("opening reach {metres} m is not a distance from 0 to 0.2 m"));
        }
        Ok(self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    if metres == gf_core::body_shape::OPENING_DEFAULT_M {
                        o.remove("opening_m");
                    } else {
                        o.insert("opening_m".into(), json!(metres));
                    }
                }
            }
        }))
    }

    pub fn body_wear_coarse(&mut self, asset: &str, power: Option<f64>) -> Result<bool, String> {
        if let Some(p) = power
            && !(p.is_finite() && (0.25..=1.0).contains(&p))
        {
            return Err(format!("coarse detail {p} is not from 0.25 to 1"));
        }
        Ok(self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    match power {
                        Some(p) => o.insert("coarse_power".into(), json!(p)),
                        None => o.remove("coarse_power"),
                    };
                }
            }
        }))
    }

    pub fn body_wear_inflate(&mut self, asset: &str, mm: f64) -> Result<bool, String> {
        let (lo, hi) = (gf_core::body_shape::INFLATE_MIN_MM, gf_core::body_shape::INFLATE_MAX_MM);
        if !(mm.is_finite() && (lo..=hi).contains(&mm)) {
            return Err(format!("inflate {mm} mm is not from {lo} to {hi} mm"));
        }
        let mm = (mm * 10.0).round() / 10.0;
        Ok(self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    if mm == 0.0 {
                        o.remove("inflate_mm");
                    } else {
                        o.insert("inflate_mm".into(), json!(mm));
                    }
                }
            }
        }))
    }

    pub fn body_wear_cap(&mut self, asset: &str, on: bool) -> bool {
        self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    if on {
                        o.remove("scalp_cap");
                    } else {
                        o.insert("scalp_cap".into(), json!(false));
                    }
                }
            }
        })
    }

    pub fn body_wear_strands(&mut self, asset: &str, on: bool) -> bool {
        self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    if on {
                        o.insert("strands".into(), json!(true));
                    } else {
                        o.remove("strands");
                    }
                }
            }
        })
    }

    pub fn body_wear_hair(&mut self, asset: &str, mode: &str) -> Result<bool, String> {
        if !gf_core::body_shape::WEARABLE_HAIR.contains(&mode) {
            return Err(format!("{mode} is not one of {:?}", gf_core::body_shape::WEARABLE_HAIR));
        }
        Ok(self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset
                    && let Some(o) = w.as_object_mut()
                {
                    if mode == "hide" {
                        o.insert("hair".into(), json!("hide"));
                    } else {
                        o.remove("hair");
                    }
                }
            }
        }))
    }

    pub fn body_wear_hide(&mut self, asset: &str, hide: bool) -> bool {
        self.body_edit(|b| {
            for w in b.get_mut("wearables").and_then(Value::as_array_mut).into_iter().flatten() {
                if w["asset"] == asset {
                    w["hide_body"] = json!(hide);
                }
            }
        })
    }

    pub fn body_set_genitals(&mut self, kind: &str) -> Result<bool, String> {
        if !(kind.is_empty() || kind == "none" || self.body_ui.genitals.iter().any(|g| g == kind)) {
            return Err(format!("{kind} is not a genitals kind this body can wear"));
        }
        Ok(self.body_edit(|b| {
            if kind.is_empty() || kind == "none" {
                b.remove("genitals");
            } else {
                b.insert("genitals".into(), json!(kind));
            }
        }))
    }

    pub fn body_groom(&mut self, on: bool) -> bool {
        if !on && let Some(g) = self.session.as_ref().and_then(|s| s.character.body.get("groom").cloned()) {
            self.body_ui.last_groom = Some(g);
        }
        let back = self.body_ui.last_groom.clone();
        self.body_edit(|b| {
            if !on {
                b.remove("groom");
            } else if !b.contains_key("groom") {
                b.insert("groom".into(), back.unwrap_or_else(gf_core::groom::starter));
            }
        })
    }

    pub fn body_groom_set(&mut self, key: &str, value: Value) -> Result<bool, String> {
        let Some(s) = &self.session else { return Ok(false) };
        let mut next = s.character.body.get("groom").and_then(Value::as_object).cloned().ok_or("the character has no groom: turn it on first")?;
        next.insert(key.into(), value);
        let next = Value::Object(next);
        gf_core::groom::parse(&next)?;
        Ok(self.body_edit(|b| {
            b.insert("groom".into(), next);
        }))
    }

    pub fn body_groom_style(&mut self, name: &str) -> Result<bool, String> {
        let Some(s) = &self.session else { return Ok(false) };
        let groom = s.character.body.get("groom").ok_or("the character has no groom: turn it on first")?;
        let next = gf_core::groom::with_style(groom, name).ok_or_else(|| format!("{name} is not a groom style"))?;
        Ok(self.body_edit(|b| {
            b.insert("groom".into(), next);
        }))
    }

    pub fn body_reset(&mut self) -> bool {
        self.body_edit(|b| {
            b.remove("weights");
            b.remove("compounds");
        })
    }
}

fn slider(ui: &mut egui::Ui, live: &mut BTreeMap<String, f64>, key: String, value: f64, lo: f64, hi: f64, text: String) -> Option<f64> {
    let mut v = live.get(&key).copied().unwrap_or(value);
    let r = ui.add(egui::Slider::new(&mut v, lo..=hi).step_by(0.01).text(text));
    if r.changed() {
        live.insert(key.clone(), v);
    }
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        live.remove(&key);
        return Some(v);
    }
    None
}

impl crate::studio::Studio<'_> {
    pub fn body_panel(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(tr("panel.body")).id_salt("body").default_open(false).show(ui, |ui| {
            let Some(s) = &self.world.session else {
                ui.label(egui::RichText::new(tr("studio.load_first")).weak());
                return;
            };
            if s.character.body.is_null() {
                ui.label(egui::RichText::new(tr("body.no_body")).weak());
                return;
            }
            self.world.body_sliders_load();
            self.world.wearables_load();
            self.world.fabrics_load();
            if let Some(e) = &self.world.body_ui.error {
                ui.colored_label(ui.visuals().error_fg_color, trf("body.sliders_failed", &[("error", e)]));
                return;
            }
            if let Some(e) = self.world.body_ui.edit_error.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ui.visuals().error_fg_color, trf("body.edit_failed", &[("error", &e)]));
                    if ui.small_button(tr("body.dismiss")).clicked() {
                        self.world.body_ui.edit_error = None;
                    }
                });
            }
            let body = self.world.session.as_ref().map_or(Value::Null, |s| s.character.body.clone());
            let look_errors: BTreeMap<String, String> =
                body["wearables"].as_array().into_iter().flatten().filter_map(|w| w["asset"].as_str()).filter_map(|a| Some((a.to_string(), self.world.wear_look_error(a)?))).collect();
            let auto_colours: BTreeMap<String, [f64; 3]> = self.world.stitch.last.as_ref().map(|m| m.wearables.iter().filter_map(|w| {
                let t = w.auto_tint.as_ref()?.as_array()?;
                Some((w.asset.clone()?, [0, 1, 2].map(|k| t.get(k).and_then(Value::as_f64).unwrap_or(1.0))))
            }).collect()).unwrap_or_default();
            let ui_state = &mut self.world.body_ui;
            let mut pair_commit = None;
            let mut compound_commit = None;
            let mut genitals_commit = None;
            let mut wear_commit: Option<(String, Option<bool>)> = None;
            let mut removed: Option<String> = None;
            let mut physics_commit: Option<(String, String)> = None;
            if !ui_state.genitals.is_empty() {
                let current = body["genitals"].as_str().unwrap_or("none").to_string();
                let label = |k: &str| tr(&format!("body.genitals.{k}")).to_string();
                egui::ComboBox::from_label(tr("body.genitals")).selected_text(label(&current)).show_ui(ui, |ui| {
                    for kind in std::iter::once("none").chain(ui_state.genitals.iter().map(String::as_str)) {
                        if ui.selectable_label(current == kind, label(kind)).clicked() && current != kind {
                            genitals_commit = Some(kind.to_string());
                        }
                    }
                });
                ui.separator();
            }
            ui.label(egui::RichText::new(tr("body.compounds")).strong());
            for name in &ui_state.compounds {
                let value = body["compounds"][name].as_f64().unwrap_or(0.0);
                if let Some(v) = slider(ui, &mut ui_state.live, format!("c:{name}"), value, -1.0, 1.0, tr(&format!("body.compound.{name}")).to_string()) {
                    compound_commit = Some((name.clone(), v));
                }
            }
            ui.separator();
            ui.label(egui::RichText::new(tr("body.regional")).strong());
            ui.add(egui::TextEdit::singleline(&mut ui_state.filter).hint_text(tr("body.filter")).desired_width(f32::INFINITY));
            let needle = ui_state.filter.trim().to_lowercase();
            let mut families: Vec<&str> = ui_state.pairs.iter().map(|p| p.family.as_str()).collect();
            families.dedup();
            for family in families {
                let rows: Vec<(&Pair, String)> = ui_state
                    .pairs
                    .iter()
                    .filter(|p| p.family == family)
                    .map(|p| (p, tr(&format!("body.slider.{}", p.id)).to_string()))
                    .filter(|(p, label)| needle.is_empty() || label.to_lowercase().contains(&needle) || p.id.contains(&needle))
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                let set = rows.iter().filter(|(p, _)| pair_value(&body, p) != 0.0).count();
                let title = trf("body.family_line", &[("family", &tr(&format!("body.family.{family}"))), ("set", &set), ("count", &rows.len())]);
                egui::CollapsingHeader::new(title).id_salt(("body_family", family)).open((!needle.is_empty()).then_some(true)).show(ui, |ui| {
                    for (p, label) in rows {
                        let lo = if p.decr.is_some() { -1.0 } else { 0.0 };
                        if let Some(v) = slider(ui, &mut ui_state.live, format!("p:{}", p.id), pair_value(&body, p), lo, if p.incr.is_some() { 1.0 } else { 0.0 }, label) {
                            pair_commit = Some((p.id.clone(), v));
                        }
                    }
                });
            }
            ui.separator();
            ui.label(egui::RichText::new(tr("body.wearables")).strong());
            let worn: Vec<(String, bool)> = body["wearables"].as_array().into_iter().flatten().filter_map(|w| Some((w["asset"].as_str()?.to_string(), w["hide_body"].as_bool().unwrap_or(true)))).collect();
            let physics_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["physics"].as_str()).unwrap_or("none").to_string();
            let layer_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["layer"].as_f64());
            let mut layer_commit: Option<(String, Option<f64>)> = None;
            let opening_of = |asset: &str| {
                body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["opening_m"].as_f64()).unwrap_or(gf_core::body_shape::OPENING_DEFAULT_M)
            };
            let mut opening_commit: Option<(String, f64)> = None;
            let coarse_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["coarse_power"].as_f64());
            let mut coarse_commit: Option<(String, Option<f64>)> = None;
            let inflate_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["inflate_mm"].as_f64()).unwrap_or(0.0);
            let mut inflate_commit: Option<(String, f64)> = None;
            let cap_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["scalp_cap"].as_bool()).unwrap_or(true);
            let mut cap_commit: Option<(String, bool)> = None;
            let strands_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["strands"].as_bool()).unwrap_or(false);
            let mut strands_commit: Option<(String, bool)> = None;
            let hair_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).and_then(|w| w["hair"].as_str()).unwrap_or("tuck").to_string();
            let mut hair_commit: Option<(String, String)> = None;
            let material_of = |asset: &str| body["wearables"].as_array().into_iter().flatten().find(|w| w["asset"] == asset).map_or(Value::Null, |w| w["material"].clone());
            let mut material_commit: Option<(String, MaterialEdit)> = None;
            let mut fabric_new: Option<String> = None;
            let mut category_commit: Option<(String, String)> = None;
            let category_label = |c: &str| tr(&format!("wearable.category.{c}")).to_string();
            let label = |asset: &str| {
                let short = asset.trim_start_matches("sha256:").get(..8).unwrap_or(asset);
                match ui_state.store_wear.iter().find(|w| w.reference == asset) {
                    Some(w) if ui_state.store_wear.iter().any(|x| x.name == w.name && x.reference != asset) => format!("{} ({short})", w.name),
                    Some(w) => w.name.clone(),
                    None => short.to_string(),
                }
            };
            if worn.is_empty() {
                ui.label(egui::RichText::new(tr("body.wear_none")).weak());
            }
            for (asset, hide) in &worn {
                ui.label(label(asset));
                if let Some(e) = look_errors.get(asset) {
                    ui.colored_label(ui.visuals().error_fg_color, trf("body.wear_look_failed", &[("error", e)]));
                }
                let cards = ui_state.store_wear.iter().find(|w| w.reference == *asset).is_some_and(|w| w.transparent);
                let category = ui_state.store_wear.iter().find(|w| w.reference == *asset).map_or_else(|| "other".to_string(), |w| w.category.clone());
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("body.wear_category")).on_hover_text(tr("body.wear_category_tip"));
                    egui::ComboBox::from_id_salt(("body_wear_category", asset.as_str()))
                        .selected_text(category_label(&category))
                        .show_ui(ui, |ui| {
                            for c in gf_io::wearable_store::CATEGORIES {
                                if ui.selectable_label(category == c, category_label(c)).clicked() && category != c {
                                    category_commit = Some((asset.clone(), c.to_string()));
                                }
                            }
                        })
                        .response
                        .on_hover_text(tr("body.wear_category_tip"));
                });
                ui.horizontal_wrapped(|ui| {
                    let mut h = *hide;
                    if ui.checkbox(&mut h, tr("body.wear_hide")).on_hover_text(tr("body.wear_hide_tip")).changed() {
                        wear_commit = Some((asset.clone(), Some(h)));
                    }
                    if cards {
                        let mut cap = cap_of(asset);
                        if ui.checkbox(&mut cap, tr("body.wear_cap")).on_hover_text(tr("body.wear_cap_tip")).changed() {
                            cap_commit = Some((asset.clone(), cap));
                        }
                        let mut strands = strands_of(asset);
                        if ui.checkbox(&mut strands, tr("body.wear_strands")).on_hover_text(tr("body.wear_strands_tip")).changed() {
                            strands_commit = Some((asset.clone(), strands));
                        }
                    }
                    let mouth = ui_state.store_wear.iter().find(|w| w.reference == *asset).and_then(|w| w.face_part.as_deref()).is_some_and(|p| p == "teeth" || p == "tongue");
                    if !mouth {
                        let key = format!("i:{asset}");
                        let mut mm = ui_state.live.get(&key).copied().unwrap_or(inflate_of(asset));
                        ui.label(tr("body.wear_inflate")).on_hover_text(tr("body.wear_inflate_tip"));
                        let r = ui
                            .add(egui::DragValue::new(&mut mm).range(gf_core::body_shape::INFLATE_MIN_MM..=gf_core::body_shape::INFLATE_MAX_MM).speed(0.1).max_decimals(1))
                            .on_hover_text(tr("body.wear_inflate_tip"));
                        if r.changed() {
                            ui_state.live.insert(key.clone(), mm);
                        }
                        if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && ui_state.live.remove(&key).is_some() {
                            inflate_commit = Some((asset.clone(), mm));
                        }
                    }
                    if ui.small_button(tr("body.wear_remove")).clicked() {
                        wear_commit = Some((asset.clone(), None));
                        removed = Some(label(asset));
                    }
                });
                egui::CollapsingHeader::new(egui::RichText::new(tr("body.wear_more")).weak()).id_salt(("wear_more", asset.as_str())).default_open(false).show(ui, |ui| ui.horizontal_wrapped(|ui| {
                    let current = physics_of(asset);
                    ui.label(tr("body.wear_physics")).on_hover_text(tr("body.wear_physics_tip"));
                    let kind_label = |k: &str| tr(&format!("body.physics.{k}")).to_string();
                    egui::ComboBox::from_id_salt(("body_wear_physics", asset.as_str()))
                        .selected_text(kind_label(&current))
                        .show_ui(ui, |ui| {
                            for kind in std::iter::once("none").chain(ui_state.physics.iter().map(String::as_str)) {
                                if ui.selectable_label(current == kind, kind_label(kind)).clicked() && current != kind {
                                    physics_commit = Some((asset.clone(), kind.to_string()));
                                }
                            }
                        })
                        .response
                        .on_hover_text(tr("body.wear_physics_tip"));
                    let own = layer_of(asset);
                    let z = ui_state.store_wear.iter().find(|w| w.reference == *asset).map_or(50.0, |w| w.z_depth);
                    let mut on = own.is_some();
                    if ui.checkbox(&mut on, tr("body.wear_layer")).on_hover_text(tr("body.wear_layer_tip")).changed() {
                        layer_commit = Some((asset.clone(), on.then_some(z)));
                    }
                    match own {
                        Some(l) => {
                            let key = format!("l:{asset}");
                            let mut v = ui_state.live.get(&key).copied().unwrap_or(l);
                            let r = ui.add(egui::DragValue::new(&mut v).range(0.0..=1000.0).speed(0.5)).on_hover_text(tr("body.wear_layer_value_tip"));
                            if r.changed() {
                                ui_state.live.insert(key.clone(), v);
                            }
                            if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && ui_state.live.remove(&key).is_some() {
                                layer_commit = Some((asset.clone(), Some(v)));
                            }
                        }
                        None => {
                            ui.add(egui::Label::new(egui::RichText::new(trf("body.wear_layer_auto", &[("z", &z)])).weak()).wrap_mode(egui::TextWrapMode::Extend))
                                .on_hover_text(tr("body.wear_layer_value_tip"));
                        }
                    }
                    let key = format!("o:{asset}");
                    let mut cm = ui_state.live.get(&key).copied().unwrap_or(opening_of(asset) * 100.0);
                    ui.label(tr("body.wear_opening")).on_hover_text(tr("body.wear_opening_tip"));
                    let r = ui.add(egui::DragValue::new(&mut cm).range(0.0..=20.0).speed(0.1).max_decimals(1)).on_hover_text(tr("body.wear_opening_tip"));
                    if r.changed() {
                        ui_state.live.insert(key.clone(), cm);
                    }
                    if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && ui_state.live.remove(&key).is_some() {
                        opening_commit = Some((asset.clone(), (cm * 10.0).round() / 1000.0));
                    }
                    let kind_default = if ui_state.store_wear.iter().find(|w| w.reference == *asset).is_some_and(|w| w.transparent) { gf_core::body_shape::COARSE_POWER_CARDS } else { 1.0 };
                    let key = format!("k:{asset}");
                    let mut p = ui_state.live.get(&key).copied().unwrap_or(coarse_of(asset).unwrap_or(kind_default));
                    ui.label(tr("body.wear_coarse")).on_hover_text(tr("body.wear_coarse_tip"));
                    let r = ui.add(egui::DragValue::new(&mut p).range(0.25..=1.0).speed(0.01).max_decimals(2)).on_hover_text(tr("body.wear_coarse_tip"));
                    if r.changed() {
                        ui_state.live.insert(key.clone(), p);
                    }
                    if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && ui_state.live.remove(&key).is_some() {
                        let p = (p * 100.0).round() / 100.0;
                        coarse_commit = Some((asset.clone(), (p != kind_default).then_some(p)));
                    }
                    if !cards {
                        let current = hair_of(asset);
                        let mode_label = |m: &str| tr(&format!("body.wear_hair.{m}")).to_string();
                        ui.label(tr("body.wear_hair")).on_hover_text(tr("body.wear_hair_tip"));
                        egui::ComboBox::from_id_salt(("body_wear_hair", asset.as_str()))
                            .selected_text(mode_label(&current))
                            .show_ui(ui, |ui| {
                                for &mode in gf_core::body_shape::WEARABLE_HAIR {
                                    if ui.selectable_label(current == mode, mode_label(mode)).clicked() && current != mode {
                                        hair_commit = Some((asset.clone(), mode.to_string()));
                                    }
                                }
                            })
                            .response
                            .on_hover_text(tr("body.wear_hair_tip"));
                    }
                }));
                let m = material_of(asset);
                let title = if m.is_object() { tr("body.wear_material_set") } else { tr("body.wear_material") };
                egui::CollapsingHeader::new(egui::RichText::new(title).weak()).id_salt(("wear_look", asset.as_str())).default_open(false).show(ui, |ui| ui.horizontal_wrapped(|ui| {
                    let tint = m["tint"].as_array().filter(|t| t.len() == 3).map(|t| [0, 1, 2].map(|k| t[k].as_f64().unwrap_or(1.0)));
                    let hair_part = ui_state.store_wear.iter().find(|w| w.reference == *asset).and_then(|w| w.face_part.as_deref()).is_some_and(|p| p == "eyebrows" || p == "eyelashes");
                    let (label, tip, reset) = if hair_part { ("body.wear_colour", "body.wear_colour_tip", "body.wear_colour_auto") } else { ("body.wear_tint", "body.wear_tint_tip", "body.wear_tint_reset") };
                    let key = format!("t:{asset}");
                    let shown = tint.or_else(|| auto_colours.get(asset.as_str()).copied().filter(|_| hair_part)).unwrap_or([1.0; 3]);
                    let mut c = ui_state.colour_live.get(&key).copied().unwrap_or_else(|| srgb_of(shown));
                    ui.label(tr(label)).on_hover_text(tr(tip));
                    if ui.color_edit_button_srgb(&mut c).on_hover_text(tr(tip)).changed() {
                        ui_state.colour_live.insert(key.clone(), c);
                    }
                    if ui_state.colour_live.contains_key(&key) && !egui::Popup::is_any_open(ui.ctx()) {
                        ui_state.colour_live.remove(&key);
                        material_commit = Some((asset.clone(), MaterialEdit::Tint(Some(c.map(|x| (gf_core::fabric::to_linear(x) as f64 * 1e4).round() / 1e4)))));
                    }
                    if ui.add_enabled(tint.is_some(), egui::Button::new(tr(reset)).small()).clicked() {
                        material_commit = Some((asset.clone(), MaterialEdit::Tint(None)));
                    }
                    if hair_part {
                        return;
                    }
                    let fabric = m["fabric"]["asset"].as_str().map(str::to_string);
                    let fabric_text = |r: &str| {
                        let short = r.trim_start_matches("sha256:").get(..8).unwrap_or(r).to_string();
                        match ui_state.fabrics.iter().find(|f| f.reference == r) {
                            Some(f) if ui_state.fabrics.iter().any(|x| x.name == f.name && x.reference != r) => format!("{} ({short})", f.name),
                            Some(f) => f.name.clone(),
                            None => short,
                        }
                    };
                    ui.label(tr("body.wear_fabric")).on_hover_text(tr("body.wear_fabric_tip"));
                    egui::ComboBox::from_id_salt(("wear_fabric", asset.as_str()))
                        .selected_text(fabric.as_deref().map_or_else(|| tr("body.wear_fabric_none").to_string(), fabric_text))
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(fabric.is_none(), tr("body.wear_fabric_none")).clicked() && fabric.is_some() {
                                material_commit = Some((asset.clone(), MaterialEdit::Fabric(None)));
                            }
                            for f in &ui_state.fabrics {
                                let on = fabric.as_deref() == Some(f.reference.as_str());
                                if ui.selectable_label(on, fabric_text(&f.reference)).clicked() && !on {
                                    material_commit = Some((asset.clone(), MaterialEdit::Fabric(Some(f.reference.clone()))));
                                }
                            }
                        })
                        .response
                        .on_hover_text(tr("body.wear_fabric_tip"));
                    if ui.small_button(tr("body.wear_fabric_new")).clicked() {
                        fabric_new = Some(asset.clone());
                    }
                    ui.add_enabled_ui(fabric.is_some(), |ui| {
                        let mode = m["fabric"]["mode"].as_str().unwrap_or("replace").to_string();
                        let mode_label = |k: &str| tr(&format!("body.wear_fabric_mode.{k}")).to_string();
                        ui.label(tr("body.wear_fabric_mode")).on_hover_text(tr("body.wear_fabric_mode_tip"));
                        egui::ComboBox::from_id_salt(("wear_fabric_mode", asset.as_str())).selected_text(mode_label(&mode)).show_ui(ui, |ui| {
                            for k in gf_core::fabric::MODES {
                                if ui.selectable_label(mode == k, mode_label(k)).clicked() && mode != k {
                                    material_commit = Some((asset.clone(), MaterialEdit::Mode(k.to_string())));
                                }
                            }
                        });
                        let own = fabric.as_deref().and_then(|r| ui_state.fabrics.iter().find(|f| f.reference == r)).map_or(10.0, |f| f.repeats_per_m);
                        let set = m["fabric"]["scale"].as_f64();
                        let key = format!("s:{asset}");
                        let mut v = ui_state.live.get(&key).copied().unwrap_or(set.unwrap_or(own));
                        ui.label(tr("body.wear_fabric_scale")).on_hover_text(tr("body.wear_fabric_scale_tip"));
                        let r = ui.add(egui::DragValue::new(&mut v).range(0.01..=1000.0).speed(0.1).max_decimals(2)).on_hover_text(tr("body.wear_fabric_scale_tip"));
                        if r.changed() {
                            ui_state.live.insert(key.clone(), v);
                        }
                        if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && ui_state.live.remove(&key).is_some() {
                            material_commit = Some((asset.clone(), MaterialEdit::Scale(Some((v * 100.0).round() / 100.0))));
                        }
                        if ui.add_enabled(set.is_some(), egui::Button::new(tr("body.wear_fabric_scale_own")).small()).clicked() {
                            material_commit = Some((asset.clone(), MaterialEdit::Scale(None)));
                        }
                    });
                    let set = m["roughness"].as_f64();
                    let key = format!("r:{asset}");
                    let mut v = ui_state.live.get(&key).copied().unwrap_or(set.unwrap_or(gf_api::fabric::WEARABLE_ROUGHNESS as f64));
                    ui.label(tr("body.wear_roughness")).on_hover_text(tr("body.wear_roughness_tip"));
                    let r = ui.add(egui::DragValue::new(&mut v).range(0.0..=1.0).speed(0.01).max_decimals(2)).on_hover_text(tr("body.wear_roughness_tip"));
                    if r.changed() {
                        ui_state.live.insert(key.clone(), v);
                    }
                    if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && ui_state.live.remove(&key).is_some() {
                        material_commit = Some((asset.clone(), MaterialEdit::Roughness(Some((v * 100.0).round() / 100.0))));
                    }
                    if ui.add_enabled(set.is_some(), egui::Button::new(tr("body.wear_roughness_default")).small()).clicked() {
                        material_commit = Some((asset.clone(), MaterialEdit::Roughness(None)));
                    }
                }));
            }
            let mut make_garment = false;
            if ui.button(tr("garment.open")).on_hover_text(tr("garment.open_tip")).clicked() && ui_state.garment_draft.is_none() {
                ui_state.garment_draft = Some(GarmentDraft::new("headscarf"));
            }
            if let Some(d) = ui_state.garment_draft.as_mut() {
                let mut open = true;
                egui::Window::new(tr("garment.title")).id(egui::Id::new("garment_dialog")).collapsible(false).resizable(false).open(&mut open).show(ui.ctx(), |ui| {
                    ui.add_enabled_ui(!d.busy(), |ui| {
                        egui::Grid::new("garment_fields").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            let kind_label = |k: &str| tr(&format!("garment.kind.{k}")).to_string();
                            ui.label(tr("garment.kind")).on_hover_text(tr("garment.kind_tip"));
                            let mut kind = d.kind.clone();
                            egui::ComboBox::from_id_salt("garment_kind").selected_text(kind_label(&kind)).show_ui(ui, |ui| {
                                for k in gf_api::tasks::garment::KINDS {
                                    ui.selectable_value(&mut kind, k.to_string(), kind_label(k));
                                }
                            });
                            d.set_kind(&kind);
                            ui.end_row();
                            let choice = |ui: &mut egui::Ui, id: &str, value: &mut String, options: &[&str]| {
                                ui.label(tr(&format!("garment.{id}"))).on_hover_text(tr(&format!("garment.{id}_tip")));
                                egui::ComboBox::from_id_salt(("garment", id)).selected_text(tr(&format!("garment.{id}.{value}"))).show_ui(ui, |ui| {
                                    for o in options {
                                        ui.selectable_value(value, o.to_string(), tr(&format!("garment.{id}.{o}")));
                                    }
                                });
                                ui.end_row();
                            };
                            let number = |ui: &mut egui::Ui, id: &str, value: &mut f64, lo: f64, hi: f64, speed: f64| {
                                ui.label(tr(&format!("garment.{id}"))).on_hover_text(tr(&format!("garment.{id}_tip")));
                                ui.add(egui::DragValue::new(value).range(lo..=hi).speed(speed).max_decimals(2));
                                ui.end_row();
                            };
                            match d.kind.as_str() {
                                "headscarf" => {
                                    choice(ui, "tie", &mut d.tie, &["chin", "nape"]);
                                    choice(ui, "ears", &mut d.ears, &["over", "behind"]);
                                    number(ui, "tail", &mut d.tail, 0.0, 2.5, 0.01);
                                    number(ui, "front_mm", &mut d.front_mm, 0.0, 40.0, 0.5);
                                }
                                "shawl" => {
                                    choice(ui, "knot", &mut d.knot, &["knot", "cross"]);
                                    number(ui, "back", &mut d.back, 0.3, 2.0, 0.01);
                                    number(ui, "front", &mut d.front, 0.2, 2.5, 0.01);
                                }
                                "strap" => {
                                    choice(ui, "route", &mut d.route, &["left", "right", "both", "belt"]);
                                    number(ui, "width_mm", &mut d.width_mm, 10.0, 80.0, 0.5);
                                    number(ui, "hip", &mut d.hip, 0.5, 1.6, 0.01);
                                }
                                _ => {
                                    ui.label(tr("garment.bib")).on_hover_text(tr("garment.bib_tip"));
                                    ui.checkbox(&mut d.bib, "");
                                    ui.end_row();
                                    number(ui, "length", &mut d.length, 0.3, 1.6, 0.01);
                                    number(ui, "width", &mut d.width, 0.4, 2.0, 0.01);
                                    number(ui, "flare_deg", &mut d.flare_deg, 0.0, 25.0, 0.2);
                                }
                            }
                            ui.label(tr("garment.colour"));
                            ui.color_edit_button_srgb(&mut d.colour);
                            ui.end_row();
                            ui.label(tr("garment.name"));
                            ui.add(egui::TextEdit::singleline(&mut d.name).hint_text(tr(&format!("garment.kind.{}", d.kind))));
                            ui.end_row();
                        });
                    });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!d.busy(), egui::Button::new(tr("garment.make"))).on_hover_text(tr("garment.make_tip")).clicked() {
                            make_garment = true;
                        }
                        if d.busy() {
                            ui.spinner();
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                        }
                    });
                    if let Some((f, message)) = &d.progress {
                        ui.add(egui::ProgressBar::new(*f).show_percentage());
                        if !message.is_empty() {
                            ui.label(egui::RichText::new(message).weak().small());
                        }
                    }
                    if let Some(s) = &d.status {
                        ui.label(s);
                    }
                });
                if !open && !d.busy() {
                    ui_state.garment_draft = None;
                }
            }
            let mut make_fabric = false;
            if let Some(d) = ui_state.fabric_draft.as_mut() {
                let mut open = true;
                egui::Window::new(tr("fabric.title")).id(egui::Id::new("fabric_dialog")).collapsible(false).resizable(false).open(&mut open).show(ui.ctx(), |ui| {
                    egui::Grid::new("fabric_fields").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                        ui.label(tr("fabric.name"));
                        ui.add(egui::TextEdit::singleline(&mut d.name).hint_text(tr("fabric.name_placeholder")));
                        ui.end_row();
                        let kind_label = |k: &str| tr(&format!("fabric.kind.{k}")).to_string();
                        ui.label(tr("fabric.kind")).on_hover_text(tr("fabric.kind_tip"));
                        egui::ComboBox::from_id_salt("fabric_kind").selected_text(kind_label(&d.kind)).show_ui(ui, |ui| {
                            for k in gf_core::fabric::KINDS {
                                ui.selectable_value(&mut d.kind, k.to_string(), kind_label(k));
                            }
                        });
                        ui.end_row();
                        ui.label(tr("fabric.colour"));
                        ui.color_edit_button_srgb(&mut d.colour);
                        ui.end_row();
                        ui.checkbox(&mut d.two, tr("fabric.colour2_on")).on_hover_text(tr("fabric.colour2_tip"));
                        ui.add_enabled_ui(d.two, |ui| ui.color_edit_button_srgb(&mut d.colour2));
                        ui.end_row();
                        let pattern_label = |k: &str| tr(&format!("fabric.pattern.{k}")).to_string();
                        ui.label(tr("fabric.pattern")).on_hover_text(tr("fabric.pattern_tip"));
                        egui::ComboBox::from_id_salt("fabric_pattern").selected_text(pattern_label(&d.pattern)).show_ui(ui, |ui| {
                            for k in gf_core::fabric::PATTERNS {
                                ui.selectable_value(&mut d.pattern, k.to_string(), pattern_label(k));
                            }
                        });
                        ui.end_row();
                        ui.label(tr("fabric.pattern_mm")).on_hover_text(tr("fabric.pattern_mm_tip"));
                        ui.add(egui::DragValue::new(&mut d.pattern_mm).range(1.0..=1000.0).speed(0.5));
                        ui.end_row();
                        ui.label(tr("fabric.patches")).on_hover_text(tr("fabric.patches_tip"));
                        ui.add(egui::DragValue::new(&mut d.patches).range(0..=12));
                        ui.end_row();
                        ui.label(tr("fabric.wear"));
                        ui.add(egui::Slider::new(&mut d.wear, 0.0..=1.0));
                        ui.end_row();
                        ui.label(tr("fabric.dirt"));
                        ui.add(egui::Slider::new(&mut d.dirt, 0.0..=1.0));
                        ui.end_row();
                        ui.label(tr("fabric.tile_mm")).on_hover_text(tr("fabric.tile_mm_tip"));
                        ui.add(egui::DragValue::new(&mut d.tile_mm).range(10.0..=1000.0).speed(1.0));
                        ui.end_row();
                        ui.checkbox(&mut d.thread_on, tr("fabric.thread_mm")).on_hover_text(tr("fabric.thread_mm_tip"));
                        ui.add_enabled(d.thread_on, egui::DragValue::new(&mut d.thread_mm).range(0.3..=20.0).speed(0.05));
                        ui.end_row();
                        ui.label(tr("fabric.seed"));
                        ui.add(egui::DragValue::new(&mut d.seed));
                        ui.end_row();
                        ui.label(tr("fabric.size")).on_hover_text(tr("fabric.size_tip"));
                        egui::ComboBox::from_id_salt("fabric_size").selected_text(d.size.to_string()).show_ui(ui, |ui| {
                            for s in [256usize, 512, 1024, 2048] {
                                ui.selectable_value(&mut d.size, s, s.to_string());
                            }
                        });
                        ui.end_row();
                    });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(d.job.is_none(), egui::Button::new(tr("fabric.make"))).clicked() {
                            make_fabric = true;
                        }
                        if d.job.is_some() {
                            ui.spinner();
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                        }
                    });
                    if let Some(s) = &d.status {
                        ui.label(s);
                    }
                });
                if !open && d.job.is_none() {
                    ui_state.fabric_draft = None;
                }
            }
            let mut free: Vec<&StoreWear> = ui_state.store_wear.iter().filter(|w| !worn.iter().any(|x| x.0 == w.reference)).collect();
            let rank = |w: &StoreWear| gf_io::wearable_store::CATEGORIES.iter().position(|c| *c == w.category).unwrap_or(gf_io::wearable_store::CATEGORIES.len());
            free.sort_by_key(|w| (rank(w), label(&w.reference).to_lowercase()));
            if ui_state.wear_job.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(tr("body.wear_loading")).weak());
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            } else if free.is_empty() {
                ui.label(egui::RichText::new(tr("body.wear_store_empty")).weak());
            } else {
                ui.add(egui::TextEdit::singleline(&mut ui_state.wear_filter).hint_text(tr("body.wear_find")).desired_width(f32::INFINITY));
                let want = ui_state.wear_filter.trim().to_lowercase();
                let all = free.len();
                free.retain(|w| want.is_empty() || label(&w.reference).to_lowercase().contains(&want));
                let head = if want.is_empty() { tr("body.wear_add").to_string() } else { trf("body.wear_found", &[("n", &free.len()), ("all", &all)]) };
                egui::ComboBox::from_id_salt("body_wear_add").selected_text(head).height(360.0).show_ui(ui, |ui| {
                    let mut group: Option<&str> = None;
                    for w in free {
                        if group != Some(w.category.as_str()) {
                            group = Some(w.category.as_str());
                            ui.label(egui::RichText::new(category_label(&w.category)).weak().small());
                        }
                        if ui.selectable_label(false, label(&w.reference)).clicked() {
                            wear_commit = Some((w.reference.clone(), Some(true)));
                        }
                    }
                });
            }
            ui.separator();
            ui.label(egui::RichText::new(tr("body.groom")).strong());
            let groom = body.get("groom").filter(|g| g.is_object()).cloned();
            let mut groom_on = groom.is_some();
            let mut groom_toggle = None;
            let mut groom_commit: Option<(String, Value)> = None;
            let mut groom_cards = false;
            let mut groom_style: Option<String> = None;
            if ui.checkbox(&mut groom_on, tr("body.groom_on")).on_hover_text(tr("body.groom_on_tip")).changed() {
                groom_toggle = Some(groom_on);
            }
            if let Some(g) = &groom {
                let style = gf_core::groom::style_of(g).unwrap_or("custom");
                let style_label = |s: &str| tr(&format!("body.groom_style.{s}")).to_string();
                egui::ComboBox::from_label(tr("body.groom_style"))
                    .selected_text(style_label(style))
                    .show_ui(ui, |ui| {
                        for name in gf_core::groom::STYLES.iter().map(|s| s.name) {
                            if ui.selectable_label(style == name, style_label(name)).clicked() && style != name {
                                groom_style = Some(name.to_string());
                            }
                        }
                    })
                    .response
                    .on_hover_text(tr("body.groom_style_tip"));
                let part = g["part"].as_str().unwrap_or("centre").to_string();
                let part_label = |p: &str| tr(&format!("body.groom_part.{p}")).to_string();
                egui::ComboBox::from_label(tr("body.groom_part")).selected_text(part_label(&part)).show_ui(ui, |ui| {
                    for &p in gf_core::groom::PARTS {
                        if ui.selectable_label(part == p, part_label(p)).clicked() && part != p {
                            groom_commit = Some(("part".into(), json!(p)));
                        }
                    }
                });
                let tie = g["tie"].as_str().unwrap_or("none").to_string();
                let tie_label = |t: &str| tr(&format!("body.groom_tie.{t}")).to_string();
                egui::ComboBox::from_label(tr("body.groom_tie"))
                    .selected_text(tie_label(&tie))
                    .show_ui(ui, |ui| {
                        for &t in gf_core::groom::TIES {
                            if ui.selectable_label(tie == t, tie_label(t)).clicked() && tie != t {
                                groom_commit = Some(("tie".into(), json!(t)));
                            }
                        }
                    })
                    .response
                    .on_hover_text(tr("body.groom_tie_tip"));
                let fringe = g["fringe"].as_str().unwrap_or("none").to_string();
                let fringe_label = |f: &str| tr(&format!("body.groom_fringe.{f}")).to_string();
                egui::ComboBox::from_label(tr("body.groom_fringe"))
                    .selected_text(fringe_label(&fringe))
                    .show_ui(ui, |ui| {
                        for &f in gf_core::groom::FRINGES {
                            if ui.selectable_label(fringe == f, fringe_label(f)).clicked() && fringe != f {
                                groom_commit = Some(("fringe".into(), json!(f)));
                            }
                        }
                    })
                    .response
                    .on_hover_text(tr("body.groom_fringe_tip"));
                let direction = g["direction"].as_str().unwrap_or("part").to_string();
                let direction_label = |d: &str| tr(&format!("body.groom_direction.{d}")).to_string();
                egui::ComboBox::from_label(tr("body.groom_direction"))
                    .selected_text(direction_label(&direction))
                    .show_ui(ui, |ui| {
                        for &d in gf_core::groom::DIRECTIONS {
                            if ui.selectable_label(direction == d, direction_label(d)).clicked() && direction != d {
                                groom_commit = Some(("direction".into(), json!(d)));
                            }
                        }
                    })
                    .response
                    .on_hover_text(tr("body.groom_direction_tip"));
                egui::Grid::new("body_groom").num_columns(2).show(ui, |ui| {
                    for &(key, unit, speed, decimals) in GROOM_SHOWN {
                        let Some(f) = gf_core::groom::FIELDS.iter().find(|f| f.key == key) else { continue };
                        ui.label(tr(&format!("body.groom.{key}"))).on_hover_text(tr(&format!("body.groom.{key}_tip")));
                        let live_key = format!("g:{key}");
                        let mut v = ui_state.live.get(&live_key).copied().unwrap_or(g[key].as_f64().unwrap_or(f.default) * unit);
                        let r = ui.add(egui::DragValue::new(&mut v).range(f.lo * unit..=f.hi * unit).speed(speed).max_decimals(decimals)).on_hover_text(tr(&format!("body.groom.{key}_tip")));
                        if r.changed() {
                            ui_state.live.insert(live_key.clone(), v);
                        }
                        if (r.drag_stopped() || r.lost_focus() || (r.changed() && !r.dragged() && !r.has_focus())) && ui_state.live.remove(&live_key).is_some() {
                            let x = v / unit;
                            groom_commit = Some((key.into(), if f.integer { json!(x.round() as u64) } else { json!((x * 1e6).round() / 1e6) }));
                        }
                        ui.end_row();
                    }
                    let root_hex = g["colour"].as_str().unwrap_or("#3b2416").to_string();
                    for (key, label, tip, fallback) in [
                        ("colour", tr("body.groom_colour"), tr("body.groom_colour_tip"), root_hex.as_str()),
                        ("tip_colour", tr("body.groom_tip_colour"), tr("body.groom_tip_colour_tip"), root_hex.as_str()),
                        ("highlight_colour", tr("body.groom_highlight_colour"), tr("body.groom_highlight_colour_tip"), gf_core::groom::HIGHLIGHT_DEFAULT),
                    ] {
                        ui.label(label).on_hover_text(tip);
                        let hex = g[key].as_str().unwrap_or(fallback);
                        let mut c = ui_state.groom_colour.filter(|(k, _)| *k == key).map(|(_, c)| c).unwrap_or_else(|| {
                            let h = hex.trim_start_matches('#');
                            [0, 1, 2].map(|i| h.get(2 * i..2 * i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0))
                        });
                        if egui::color_picker::color_edit_button_srgb(ui, &mut c).on_hover_text(tip).changed() {
                            ui_state.groom_colour = Some((key, c));
                        }
                        ui.end_row();
                    }
                });
                if let Some((key, c)) = ui_state.groom_colour
                    && !egui::Popup::is_any_open(ui.ctx())
                {
                    ui_state.groom_colour = None;
                    groom_commit = Some((key.into(), json!(format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]))));
                }
                if ui.button(tr("body.groom_cards")).on_hover_text(tr("body.groom_cards_tip")).clicked() {
                    groom_cards = true;
                }
            }
            ui.separator();
            let shaped = body.get("weights").is_some() || body.get("compounds").is_some();
            let reset = ui.add_enabled(shaped, egui::Button::new(tr("body.reset"))).clicked();
            if let Some((id, v)) = pair_commit {
                let _ = self.world.body_set_pair(&id, v);
            }
            if let Some((name, v)) = compound_commit {
                let _ = self.world.body_set_compound(&name, v);
            }
            if let Some((asset, kind)) = physics_commit
                && let Err(e) = self.world.body_wear_physics(&asset, &kind)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some((asset, layer)) = layer_commit
                && let Err(e) = self.world.body_wear_layer(&asset, layer)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some((asset, metres)) = opening_commit
                && let Err(e) = self.world.body_wear_opening(&asset, metres)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some((asset, power)) = coarse_commit
                && let Err(e) = self.world.body_wear_coarse(&asset, power)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some((asset, mm)) = inflate_commit
                && let Err(e) = self.world.body_wear_inflate(&asset, mm)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some((asset, on)) = cap_commit {
                self.world.body_wear_cap(&asset, on);
            }
            if let Some((asset, c)) = category_commit
                && let Err(e) = self.world.wear_categorize(&asset, &c)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some((asset, on)) = strands_commit {
                self.world.body_wear_strands(&asset, on);
            }
            if let Some((asset, mode)) = hair_commit
                && let Err(e) = self.world.body_wear_hair(&asset, &mode)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some((asset, edit)) = material_commit
                && let Err(e) = self.world.body_wear_material(&asset, edit)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some(asset) = fabric_new {
                self.world.body_ui.fabric_draft = Some(FabricDraft::new(&asset));
            }
            if make_fabric {
                self.world.fabric_make_start();
            }
            if make_garment {
                let slot = self.world.project.slot();
                self.world.garment_make_start(&slot);
            }
            if let Some((asset, hide)) = wear_commit {
                let worn_now = worn.iter().any(|w| w.0 == asset);
                match (worn_now, hide) {
                    (true, Some(h)) => {
                        self.world.body_wear_hide(&asset, h);
                    }
                    (true, None) => {
                        if self.world.body_unwear(&asset)
                            && let Some(name) = removed
                        {
                            self.undo_hint(&trf("body.wear_remove_line", &[("name", &name)]));
                        }
                    }
                    (false, _) => {
                        let _ = self.world.body_wear(&asset);
                    }
                }
            }
            if let Some(kind) = genitals_commit {
                let _ = self.world.body_set_genitals(&kind);
            }
            if let Some(on) = groom_toggle {
                self.world.body_groom(on);
            }
            if let Some((key, value)) = groom_commit
                && let Err(e) = self.world.body_groom_set(&key, value)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if let Some(name) = groom_style
                && let Err(e) = self.world.body_groom_style(&name)
            {
                self.world.body_ui.edit_error = Some(e);
            }
            if groom_cards {
                let slot = self.world.project.slot();
                self.s.wizards.sync_epoch(self.world.epoch);
                match self.s.wizards.start("groom_cards", crate::wizard::run_values(self.world), self.world.settle_input(), &slot) {
                    Ok(()) => self.s.wizards.open = true,
                    Err(e) => self.world.body_ui.edit_error = Some(e),
                }
            }
            if reset && self.world.body_reset() {
                self.undo_hint(tr("body.reset"));
            }
        });
    }
}
