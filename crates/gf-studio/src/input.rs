use std::ops::RangeInclusive;

use eframe::egui;
use gf_core::eyerig::{self as er, EyeAdjust, EyeballSpec};

use crate::i18n::{readable, tr, tr_or, trf};
use crate::shape::{Edit, ShapeEvent, ShapeModel, Slider, pair_edits};

const EYE_FIELDS: [(&str, f64, f64); 7] = [
    ("out", -er::OFFSET_MM_RANGE, er::OFFSET_MM_RANGE),
    ("up", -er::OFFSET_MM_RANGE, er::OFFSET_MM_RANGE),
    ("forward", -er::OFFSET_MM_RANGE, er::OFFSET_MM_RANGE),
    ("pitch", -er::ROTATION_DEG_RANGE, er::ROTATION_DEG_RANGE),
    ("yaw", -er::ROTATION_DEG_RANGE, er::ROTATION_DEG_RANGE),
    ("roll", -er::ROTATION_DEG_RANGE, er::ROTATION_DEG_RANGE),
    ("scale", er::SCALE_RANGE[0], er::SCALE_RANGE[1]),
];

fn eye_field(a: &EyeAdjust, f: usize) -> f64 {
    match f {
        0..=2 => a.offset_mm[f],
        3..=5 => a.rotation_deg[f - 3],
        _ => a.scale,
    }
}

fn set_eye_field(a: &mut EyeAdjust, f: usize, x: f64) {
    match f {
        0..=2 => a.offset_mm[f] = x,
        3..=5 => a.rotation_deg[f - 3] = x,
        _ => a.scale = x,
    }
}

fn no_eyeballs() -> EyeballSpec {
    EyeballSpec::new(er::FOLLOW_NONE, None, None)
}

pub trait ShapeInput {
    fn name(&self) -> &'static str;
    fn show(&mut self, ui: &mut egui::Ui, shape: &ShapeModel) -> Vec<ShapeEvent>;
}

pub const INPUTS: &[&str] = &["sliders"];

pub fn by_name(name: &str) -> Option<Box<dyn ShapeInput>> {
    match name {
        "sliders" => Some(Box::new(SliderPanel::default())),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Tab {
    #[default]
    Macros,
    Eyes,
    All,
    Category(String),
}

#[derive(Default)]
pub struct SliderPanel {
    search: String,
    pub tab: Tab,
    pub unlink_eyes: bool,
}

enum Row {
    Header(usize),
    Slider(usize),
}

struct RowSpec<'a> {
    label: &'a str,
    shown: Option<String>,
    value: f64,
    start: f64,
    range: RangeInclusive<f64>,
    ends: Option<(&'static str, &'static str)>,
    hover: String,
}

fn slider_row(ui: &mut egui::Ui, r: RowSpec, edits: impl Fn(f64) -> Vec<Edit>, reset: Vec<Edit>, out: &mut Vec<ShapeEvent>) {
    let (key, value) = (r.label, r.value);
    let label = r.shown.unwrap_or_else(|| key.to_string());
    let mut v = value;
    let text = if value != r.start { egui::RichText::new(&label).strong() } else { egui::RichText::new(&label) };
    let ends = r.ends.map(|(neg, pos)| (tr_or(&format!("target.frag.{neg}"), neg), tr_or(&format!("target.frag.{pos}"), pos)));
    let slider = egui::Slider::new(&mut v, r.range).text(text).custom_formatter(move |x, _| match ends {
        Some((neg, _)) if x < 0.0 => format!("{neg} {:.3}", -x),
        Some((_, pos)) if x > 0.0 => format!("{pos} {x:.3}"),
        _ => format!("{x:.3}"),
    });
    let resp = ui.add(slider).on_hover_text(r.hover);
    if resp.drag_started() {
        out.push(ShapeEvent::Begin(vec![key.to_string()]));
    }
    if resp.secondary_clicked() {
        out.push(ShapeEvent::Preview(reset));
        out.push(ShapeEvent::Commit(format!("{label} back to {:.3}", r.start)));
        return;
    }
    if v != value {
        out.push(ShapeEvent::Preview(edits(v)));
        if !resp.dragged() {
            out.push(ShapeEvent::Commit(format!("{label} {value:.3} to {v:.3}")));
        }
    }
    if resp.drag_stopped() {
        out.push(ShapeEvent::Commit(format!("{label} to {v:.3}")));
    }
}

fn target_row(ui: &mut egui::Ui, shape: &ShapeModel, s: &Slider, out: &mut Vec<ShapeEvent>) {
    let (live, start) = (&shape.live, &shape.start);
    match s {
        Slider::One(i) => {
            let t = &shape.targets[*i];
            let id = t.id.clone();
            let spec = RowSpec { label: &t.label, shown: Some(readable(&t.label)), value: live.weight(&t.id), start: start.weight(&t.id), range: 0.0..=1.0, ends: None, hover: format!("{}\n{}", t.id, tr("studio.shape.reset_one")) };
            let reset = vec![Edit::Weight(t.id.clone(), start.weight(&t.id))];
            slider_row(ui, spec, |x| vec![Edit::Weight(id.clone(), x)], reset, out);
        }
        Slider::Pair { label, neg, pos, ends } => {
            let (n, p) = (&shape.targets[*neg].id, &shape.targets[*pos].id);
            let (wn, wp) = (live.weight(n), live.weight(p));
            let mut hover = trf("studio.shape.pair_hover", &[("left", n), ("right", p)]);
            if wn > 0.0 && wp > 0.0 {
                hover.push_str(&format!("\n{}", trf("studio.shape.both_set", &[("left", &ends.0), ("wl", &format!("{wn:.3}")), ("right", &ends.1), ("wr", &format!("{wp:.3}"))])));
            }
            let spec = RowSpec { label, shown: Some(readable(label)), value: wp - wn, start: start.weight(p) - start.weight(n), range: -1.0..=1.0, ends: Some(*ends), hover };
            let reset = vec![Edit::Weight(n.clone(), start.weight(n)), Edit::Weight(p.clone(), start.weight(p))];
            slider_row(ui, spec, |x| pair_edits(n, p, x), reset, out);
        }
    }
}

impl SliderPanel {
    fn tabs(&mut self, ui: &mut egui::Ui, shape: &ShapeModel) {
        ui.horizontal_wrapped(|ui| {
            let mut pick = |ui: &mut egui::Ui, tab: Tab, text: String| {
                if ui.selectable_label(self.tab == tab, text).clicked() {
                    self.tab = tab;
                }
            };
            pick(ui, Tab::Macros, trf("studio.shape.macros", &[("n", &shape.macros.len())]));
            pick(ui, Tab::Eyes, tr("panel.eyes").into());
            pick(ui, Tab::All, trf("studio.shape.all", &[("n", &shape.sliders.len())]));
            for (c, _) in &shape.categories {
                let n = shape.sliders.iter().filter(|s| shape.targets[s.first()].category == *c).count();
                pick(ui, Tab::Category(c.clone()), format!("{} ({n})", tr_or(&format!("category.{c}"), c)));
            }
        });
    }

    fn macros(&self, ui: &mut egui::Ui, shape: &ShapeModel, out: &mut Vec<ShapeEvent>) {
        if !shape.macros_available {
            ui.label(trf("designer.macros_unavailable", &[("reason", &shape.macros_reason.as_deref().unwrap_or(tr("studio.shape.no_macro")))]));
            return;
        }
        for m in &shape.macros {
            let value = shape.live.macros.get(&m.name).copied().unwrap_or(m.start);
            let name = m.name.clone();
            let spec = RowSpec { label: &m.name, shown: Some(readable(&m.name)), value, start: m.start, range: 0.0..=1.0, ends: None, hover: format!("{}\n{}", m.name, tr("studio.shape.reset_one")) };
            slider_row(ui, spec, |x| vec![Edit::Macro(name.clone(), x)], vec![Edit::Macro(m.name.clone(), m.start)], out);
        }
    }

    fn eyes(&mut self, ui: &mut egui::Ui, shape: &ShapeModel, out: &mut Vec<ShapeEvent>) {
        let live = shape.live.eyeballs.clone().unwrap_or_else(no_eyeballs);
        let start = shape.start.eyeballs.clone().unwrap_or_else(no_eyeballs);
        let rig = live.rig.clone().or_else(|| shape.eyerig.clone());
        if let Some(rig) = &rig {
            let models = gf_core::eye_inventory::models();
            let current = live.model.as_ref().map(|m| m.id.clone());
            let shown = current.as_ref().and_then(|id| models.iter().find(|m| &m.id == id)).map_or(tr("studio.eyes.file_or_none").to_string(), |m| tr_or(&format!("eyes.model.{}", m.id), &m.name).to_string());
            let mut picked = current.clone();
            egui::ComboBox::from_label(tr("eyes.model")).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut picked, None, tr("studio.eyes.file_or_none"));
                let mut family = String::new();
                for m in &models {
                    if m.family != family {
                        family = m.family.clone();
                        ui.label(egui::RichText::new(tr_or(&format!("eyes.family.{family}"), &family)).weak());
                    }
                    ui.selectable_value(&mut picked, Some(m.id.clone()), tr_or(&format!("eyes.model.{}", m.id), &m.name));
                }
            });
            if picked != current {
                let radius_mm = live.model.as_ref().map_or(gf_api::eyes::DEFAULT_RADIUS_MM, |m| m.radius_mm);
                let s = EyeballSpec { model: picked.clone().map(|id| er::EyeModelChoice { id, radius_mm }), rig: Some(rig.clone()), ..live.clone() };
                out.push(ShapeEvent::Preview(vec![Edit::Eyes(Some(s))]));
                out.push(ShapeEvent::Commit(picked.map_or(tr("eyes.undo_no_model").into(), |id| trf("eyes.undo_model", &[("name", &tr_or(&format!("eyes.model.{id}"), &id))]))));
            }
            if let Some(m) = &live.model {
                let start_r = start.model.as_ref().map_or(gf_api::eyes::DEFAULT_RADIUS_MM, |m| m.radius_mm);
                let with = |x: f64| vec![Edit::Eyes(Some(EyeballSpec { model: Some(er::EyeModelChoice { id: m.id.clone(), radius_mm: x }), ..live.clone() }))];
                let spec = RowSpec { label: tr("eyes.radius"), shown: None, value: m.radius_mm, start: start_r, range: 5.0..=20.0, ends: None, hover: format!("{}\n{}", tr("studio.eyes.radius_title"), tr("studio.shape.reset_one")) };
                slider_row(ui, spec, with, with(start_r), out);
                if shape.eyerig_seats.get(rig).copied().unwrap_or(false) {
                    let mut seat = live.seat;
                    if ui.checkbox(&mut seat, tr("eyes.seat")).on_hover_text(tr("eyes.seat_title")).changed() {
                        out.push(ShapeEvent::Preview(vec![Edit::Eyes(Some(EyeballSpec { seat, ..live.clone() }))]));
                        out.push(ShapeEvent::Commit(if seat { tr("eyes.undo_seat") } else { tr("eyes.undo_no_seat") }.into()));
                    }
                    let gap = |x: f64| vec![Edit::Eyes(Some(EyeballSpec { lid_clearance_mm: x, ..live.clone() }))];
                    let spec = RowSpec {
                        label: tr("eyes.lid_clearance"),
                        shown: None,
                        value: live.lid_clearance_mm,
                        start: start.lid_clearance_mm,
                        range: er::LID_CLEARANCE_RANGE_MM[0]..=er::LID_CLEARANCE_RANGE_MM[1],
                        ends: None,
                        hover: format!("{}\n{}", tr("eyes.lid_clearance_title"), tr("studio.shape.reset_one")),
                    };
                    slider_row(ui, spec, gap, gap(start.lid_clearance_mm), out);
                }
            }
            ui.separator();
        }
        let mut follow = live.follows();
        let toggle = ui
            .add_enabled(rig.is_some() || follow, egui::Checkbox::new(&mut follow, tr("eyes.follow")))
            .on_hover_text(tr("eyes.follow_title"));
        if toggle.changed() {
            let s = EyeballSpec { follow: if follow { er::FOLLOW_HELPER } else { er::FOLLOW_NONE }.into(), rig: if follow { rig.clone() } else { live.rig.clone() }, ..live.clone() };
            out.push(ShapeEvent::Preview(vec![Edit::Eyes(Some(s))]));
            out.push(ShapeEvent::Commit(if follow { tr("eyes.undo_follow") } else { tr("eyes.undo_stay") }.into()));
        }
        if rig.is_none() {
            ui.label(tr("eyes.no_rig"));
        }
        let mut linked = !self.unlink_eyes;
        ui.checkbox(&mut linked, tr("eyes.link")).on_hover_text(tr("eyes.link_title"));
        self.unlink_eyes = !linked;
        ui.separator();
        let sides: &[(&str, &[usize])] = if linked { &[("both", &[0, 1])] } else { &[("left", &[0]), ("right", &[1])] };
        for &(title, which) in sides {
            ui.label(egui::RichText::new(tr(&format!("eyes.side.{title}"))).strong());
            let adjust = |s: &EyeballSpec| if which[0] == 0 { s.left } else { s.right };
            for (f, &(name, lo, hi)) in EYE_FIELDS.iter().enumerate() {
                let label = tr(&format!("eyes.field.{name}")).to_string();
                let value = eye_field(&adjust(&live), f);
                let first = eye_field(&adjust(&start), f);
                let with = |x: f64| {
                    let mut s = live.clone();
                    for &side in which {
                        set_eye_field(if side == 0 { &mut s.left } else { &mut s.right }, f, x);
                    }
                    vec![Edit::Eyes(Some(s))]
                };
                let reset = with(first);
                let spec = RowSpec { label: &label, shown: None, value, start: first, range: lo..=hi, ends: None, hover: format!("{}\n{}", trf("studio.eyes.field_title", &[("field", &label)]), tr("studio.shape.reset_one")) };
                slider_row(ui, spec, with, reset, out);
            }
        }
    }
}

impl ShapeInput for SliderPanel {
    fn name(&self) -> &'static str {
        "sliders"
    }

    fn show(&mut self, ui: &mut egui::Ui, shape: &ShapeModel) -> Vec<ShapeEvent> {
        let mut out = Vec::new();
        self.tabs(ui, shape);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(tr("studio.shape.search")).desired_width(150.0));
            if ui.button(tr("studio.shape.reset")).on_hover_text(tr("action.reset_shape")).clicked() {
                out.push(ShapeEvent::Reset);
            }
        });
        ui.separator();
        let q = self.search.trim().to_lowercase();
        if q.is_empty() && self.tab == Tab::Macros {
            self.macros(ui, shape, &mut out);
            return out;
        }
        if q.is_empty() && self.tab == Tab::Eyes {
            self.eyes(ui, shape, &mut out);
            return out;
        }
        let only = match (&self.tab, q.is_empty()) {
            (Tab::Category(c), true) => Some(c.as_str()),
            _ => None,
        };
        let mut rows = Vec::new();
        let mut current: Option<&str> = None;
        for (k, s) in shape.sliders.iter().enumerate() {
            let category = shape.targets[s.first()].category.as_str();
            if only.is_some_and(|c| c != category) || (!q.is_empty() && !s.matches(&shape.targets, &q)) {
                continue;
            }
            if only.is_none() && current != Some(category) {
                current = Some(category);
                rows.push(Row::Header(shape.categories.iter().position(|(c, _)| c == category).unwrap_or(0)));
            }
            rows.push(Row::Slider(k));
        }
        let h = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
        egui::ScrollArea::vertical().id_salt("targets").auto_shrink([false, false]).show_rows(ui, h, rows.len(), |ui, range| {
            for r in &rows[range] {
                match *r {
                    Row::Header(c) => {
                        let name = &shape.categories[c].0;
                        ui.add_sized([ui.available_width(), h - ui.spacing().item_spacing.y], egui::Label::new(egui::RichText::new(name.as_str()).strong()));
                    }
                    Row::Slider(k) => target_row(ui, shape, &shape.sliders[k], &mut out),
                }
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn showing_values_off_any_grid_emits_no_event() {
        let Some(font) = crate::studio::system_font() else { return };
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::empty();
        fonts.font_data.insert("ui".into(), std::sync::Arc::new(egui::FontData::from_owned(font)));
        fonts.families.insert(egui::FontFamily::Proportional, vec!["ui".into()]);
        fonts.families.insert(egui::FontFamily::Monospace, vec!["ui".into()]);
        ctx.set_fonts(fonts);
        let shape = ShapeModel::from_sliders(&json!({
            "targets": [{"id": "nose/a", "category": "nose"}, {"id": "chin/b", "category": "chin"},
                        {"id": "chin/w-decr", "category": "chin"}, {"id": "chin/w-incr", "category": "chin"}],
            "macros": {"available": true, "sliders": [{"name": "age", "base": 0.5, "value": 0.123456789}]},
            "start": {"weights": {"nose/a": 0.987654321, "chin/b": 0.0000123, "chin/w-decr": 0.3141592653, "chin/w-incr": 0.0271828}, "macros": null}
        }));
        let mut panel = SliderPanel::default();
        let mut events = Vec::new();
        for tab in [Tab::Macros, Tab::Eyes, Tab::All, Tab::Category("chin".into())] {
            panel.tab = tab;
            for _ in 0..3 {
                let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                    events.extend(panel.show(ui, &shape));
                });
            }
        }
        assert!(events.is_empty(), "{events:?}");
    }
}
