use std::path::Path;

use eframe::egui;

use crate::browse::{self, Pick};
use crate::i18n::{tr, trf};
use crate::sculpt::Brush;
use crate::studio::Studio;
use crate::viewer;

impl Studio<'_> {
    pub fn sculpt_panel(&mut self, ui: &mut egui::Ui) {
        let open = self.world.sculpt.open.is_some();
        egui::CollapsingHeader::new(tr("panel.sculpt")).id_salt("sculpt").default_open(open).show(ui, |ui| {
            egui::Grid::new("sculpt_source").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(tr("sculpt.source"));
                ui.add(egui::TextEdit::singleline(&mut self.world.sculpt.source_name).hint_text(tr("sculpt.source_hint")).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(tr("sculpt.sources"));
                browse::field(ui, &mut self.s.browse, "sculpt.sources", &mut self.world.sculpt.sources_dir, tr("sculpt.sources_hint"), Pick::Folder);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if ui.button(tr("sculpt.open")).on_hover_text(tr("sculpt.open_tip")).clicked() {
                    let (name, dir) = (self.world.sculpt.source_name.trim().to_string(), self.world.sculpt.sources_dir.trim().to_string());
                    let result = self.world.sculpt_open(&name, Some(Path::new(&dir)).filter(|_| !dir.is_empty()));
                    self.world.sculpt.status = match result {
                        Ok(()) => {
                            self.world.sculpt.on = true;
                            self.world.skin.tool = crate::skin::Tool::None;
                            trf("sculpt.opened", &[("name", &name)])
                        }
                        Err(e) => trf("sculpt.failed", &[("error", &e)]),
                    };
                }
                if open && ui.button(tr("sculpt.close")).clicked() {
                    self.world.sculpt_close();
                    self.world.sculpt.on = false;
                    self.world.sculpt.status = tr("sculpt.closed").into();
                }
                if self.world.sculpt_busy() {
                    ui.spinner();
                }
            });
            if !self.world.sculpt.status.is_empty() {
                ui.label(egui::RichText::new(&self.world.sculpt.status).weak());
            }
            let Some(o) = &self.world.sculpt.open else { return };
            let moved = o.offsets[o.skin].iter().filter(|x| **x != [0.0; 3]).count();
            ui.label(trf("sculpt.counts", &[("vertices", &o.skin_vertices()), ("moved", &moved)]));
            for p in &o.map_problems {
                ui.colored_label(egui::Color32::from_rgb(230, 120, 60), p);
            }
            ui.separator();
            if ui.checkbox(&mut self.world.sculpt.on, tr("sculpt.on")).on_hover_text(tr("sculpt.on_tip")).changed() && self.world.sculpt.on {
                self.world.skin.tool = crate::skin::Tool::None;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("sculpt.brush"));
                for b in Brush::ALL {
                    ui.selectable_value(&mut self.world.sculpt.brush, b, tr(&format!("sculpt.brush.{}", b.name()))).on_hover_text(tr(&format!("sculpt.brush.{}_tip", b.name())));
                }
            });
            ui.add(egui::Slider::new(&mut self.world.sculpt.radius_mm, 1.0..=80.0).text(tr("sculpt.radius")).logarithmic(true));
            ui.add(egui::Slider::new(&mut self.world.sculpt.strength, 0.0..=1.0).text(tr("sculpt.strength")));
            ui.checkbox(&mut self.world.sculpt.mirror, tr("sculpt.mirror")).on_hover_text(tr("sculpt.mirror_tip"));
            ui.checkbox(&mut self.world.sculpt.lock_rim, tr("sculpt.lock_rim")).on_hover_text(tr("sculpt.lock_rim_tip"));
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.world.sculpt.stretch_view, tr("sculpt.stretch_view")).on_hover_text(tr("sculpt.stretch_view_tip"));
                if ui.button(tr("sculpt.mask_clear")).on_hover_text(tr("sculpt.mask_clear_tip")).clicked() {
                    let n = self.world.sculpt_mask_clear();
                    self.world.sculpt.status = trf("sculpt.mask_cleared", &[("changed", &n)]);
                }
            });
            if let Some(s) = self.world.sculpt_stretch() {
                ui.label(trf("sculpt.stretch", &[("largest", &format!("{:.2}", s.largest)), ("smallest", &format!("{:.2}", s.smallest)), ("over", &s.over)]));
                if s.largest > crate::sculpt::STRETCH_NOTE {
                    ui.colored_label(egui::Color32::from_rgb(230, 120, 60), tr("sculpt.stretch_note"));
                }
            }
            ui.separator();
            egui::Grid::new("sculpt_files").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(tr("sculpt.layer"));
                browse::field(ui, &mut self.s.browse, "sculpt.layer", &mut self.world.sculpt.layer_path, tr("sculpt.layer_hint"), Pick::Save(".gfsculpt.json".into()));
                ui.end_row();
                ui.label(tr("sculpt.export"));
                browse::field(ui, &mut self.s.browse, "sculpt.export", &mut self.world.sculpt.export_path, tr("sculpt.export_hint"), Pick::Save(".glb".into()));
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                let path = self.world.sculpt.layer_path.trim().to_string();
                if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("sculpt.load"))).on_hover_text(tr("sculpt.load_tip")).clicked() {
                    self.world.sculpt.status = match self.world.sculpt_load(&path) {
                        Ok(n) => trf("sculpt.loaded", &[("moved", &n)]),
                        Err(e) => trf("sculpt.failed", &[("error", &e)]),
                    };
                }
                if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("sculpt.save"))).on_hover_text(tr("sculpt.save_tip")).clicked() {
                    self.world.sculpt.status = match self.world.sculpt_save(&path) {
                        Ok(_) => trf("sculpt.saved", &[("path", &path)]),
                        Err(e) => trf("sculpt.failed", &[("error", &e)]),
                    };
                }
                if ui.button(tr("sculpt.clear")).on_hover_text(tr("sculpt.clear_tip")).clicked() {
                    let n = self.world.sculpt_clear();
                    self.world.sculpt.status = trf("sculpt.cleared", &[("moved", &n)]);
                }
                let path = self.world.sculpt.export_path.trim().to_string();
                if ui.add_enabled(!path.is_empty(), egui::Button::new(tr("sculpt.export_run"))).on_hover_text(tr("sculpt.export_tip")).clicked() {
                    self.world.sculpt.status = match self.world.sculpt_export(&path) {
                        Ok(_) => trf("sculpt.exported", &[("path", &path)]),
                        Err(e) => trf("sculpt.failed", &[("error", &e)]),
                    };
                }
            });
        });
    }

    pub fn sculpt_overlay(&self, painter: &egui::Painter, rect: egui::Rect, ppp: f32, w: u32, h: u32) {
        let s = &self.world.sculpt;
        let (true, Some(open)) = (s.on, &s.open) else { return };
        let (bright, dim) = (egui::Color32::from_rgb(255, 200, 70), egui::Color32::from_rgba_unmultiplied(255, 200, 70, 110));
        let marks: Vec<([f64; 3], f64, egui::Color32)> = if s.brush == Brush::Eye {
            open.eye_rings().into_iter().map(|(centre, radius)| (centre, radius, dim)).collect()
        } else {
            let Some(at) = s.hover else { return };
            let (hit, radius_m) = (crate::sculpt::into_view(at), s.radius_mm as f64 / 1000.0);
            let across = [2.0 * open.plane_x() as f64 - hit[0], hit[1], hit[2]];
            std::iter::once((hit, radius_m, bright)).chain(s.mirror.then_some((across, radius_m, dim))).collect()
        };
        for r in viewer::rects(self.world.state.layout, w, h) {
            let cam = &self.world.state.cams[r.cam];
            let m = cam.matrices(r.w as f64 / r.h.max(1) as f64);
            let mvp = m.mvp;
            let to = |p: [f64; 3]| {
                let c = |row: usize| mvp[row] as f64 * p[0] + mvp[4 + row] as f64 * p[1] + mvp[8 + row] as f64 * p[2] + mvp[12 + row] as f64;
                let wc = c(3);
                if wc.abs() < 1e-9 {
                    return None;
                }
                Some(egui::pos2(rect.min.x + (r.x as f64 + (c(0) / wc + 1.0) / 2.0 * r.w as f64) as f32 / ppp, rect.min.y + (r.y as f64 + (1.0 - c(1) / wc) / 2.0 * r.h as f64) as f32 / ppp))
            };
            let side = m.s;
            let clip = egui::Rect::from_min_size(rect.min + egui::vec2(r.x as f32 / ppp, r.y as f32 / ppp), egui::vec2(r.w as f32 / ppp, r.h as f32 / ppp));
            for &(centre, radius_m, colour) in &marks {
                let edge = [centre[0] + side[0] * radius_m, centre[1] + side[1] * radius_m, centre[2] + side[2] * radius_m];
                if let (Some(c), Some(e)) = (to(centre), to(edge)) {
                    painter.with_clip_rect(clip).circle_stroke(c, (e - c).length().max(2.0), egui::Stroke::new(1.5, colour));
                }
            }
        }
    }
}
