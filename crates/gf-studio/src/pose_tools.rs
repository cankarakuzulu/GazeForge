use crate::body_pose::{view, Character};
use crate::i18n::{tr, trf};
use crate::pose_panel::EXTRA_PREFIX;
use crate::viewer::{dot, sub, Rect, V3};
use gf_geom::rig::{chain_to, euler_q, q_euler_near, qconj, qmul, qnorm, solve_two_bone, Override, Pose, ReachOptions};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const RING_N: usize = 48;
const GRAB_PX: f64 = 8.0;
const RING_COLOURS: [V3; 3] = [[0.95, 0.25, 0.25], [0.3, 0.9, 0.3], [0.3, 0.5, 1.0]];
const RING_GRABBED: V3 = [1.0, 0.95, 0.3];
const TARGET_COLOUR: V3 = [1.0, 0.3, 0.8];
const TARGET_OVERLAY: &str = "body-pose-target";

pub type Degrees = BTreeMap<String, [f64; 3]>;

#[derive(Clone, Debug)]
pub struct Grab {
    pub axis: usize,
    pub bone: String,
    pub node: usize,
    pub d0: [f64; 3],
    pub q0: [f64; 4],
    pub centre: (f64, f64),
    pub last: f64,
    pub total: f64,
    pub sign: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ik {
    pub chain: [usize; 3],
    pub target: V3,
    pub view: V3,
    pub start: Degrees,
    pub pole: Option<V3>,
    pub keep_end: bool,
    pub swivel: f64,
    pub degrees: Degrees,
    pub miss: f64,
    pub reachable: bool,
}

pub fn pose_from(c: &Character, degrees: &Degrees, moves: &Degrees) -> Pose {
    let mut pose = Pose::new();
    for (name, d) in degrees {
        let Some(&i) = c.by_name.get(name) else { continue };
        if d.iter().any(|x| *x != 0.0) {
            pose.entry(i).or_default().q = Some(qnorm(qmul(c.nodes[i].q, euler_q(*d))));
        }
    }
    for (name, t) in moves {
        let Some(&i) = c.by_name.get(name) else { continue };
        pose.entry(i).or_default().t = Some(*t);
    }
    pose
}

pub fn ring_radius(c: &Character) -> f64 {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in &c.parts {
        for v in p.positions.chunks_exact(3) {
            lo = lo.min(v[1] as f64);
            hi = hi.max(v[1] as f64);
        }
    }
    if hi.is_finite() && lo.is_finite() && hi > lo { 0.05 * (hi - lo) } else { 0.08 }
}

pub fn solve(c: &Character, moves: &Degrees, ik: &Ik, swivel: f64) -> Ik {
    let mut pose = pose_from(c, &ik.start, moves);
    let r = solve_two_bone(&c.nodes, &mut pose, ik.chain, ik.target, &ReachOptions { pole: ik.pole, swivel_deg: swivel, keep_end: ik.keep_end });
    let mut degrees = ik.start.clone();
    for &i in &ik.chain {
        let Some(q) = pose.get(&i).and_then(|o: &Override| o.q) else { continue };
        let name = c.nodes[i].name.clone();
        let prev = ik.start.get(&name).copied().unwrap_or([0.0; 3]);
        let d = q_euler_near(qmul(qconj(c.nodes[i].q), q), prev);
        if d.iter().all(|x| *x == 0.0) {
            degrees.remove(&name);
        } else {
            degrees.insert(name, d);
        }
    }
    Ik { swivel, pole: ik.pole.or(r.pole), degrees, miss: r.miss, reachable: r.reachable, ..ik.clone() }
}

fn axis_q(axis: usize, deg: f64) -> [f64; 4] {
    let h = deg.to_radians() / 2.0;
    let mut q = [0.0, 0.0, 0.0, h.cos()];
    q[axis] = h.sin();
    q
}

fn seg_dist(x: f64, y: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
    ((x - a.0 - t * dx).powi(2) + (y - a.1 - t * dy).powi(2)).sqrt()
}

pub struct RingFrame {
    pub node: usize,
    pub centre: V3,
    pub axes: [V3; 3],
}

impl crate::world::World {
    pub fn pose_ring_frame(&self) -> Option<RingFrame> {
        let b = &self.body;
        let c = b.character.as_ref()?;
        let &node = c.by_name.get(&b.bone)?;
        let m = b.globals.get(node).filter(|_| b.rings)?;
        let axes = std::array::from_fn(|k| {
            let a = view([m[k], m[4 + k], m[8 + k]], c.turned);
            let l = dot(a, a).sqrt().max(1e-12);
            a.map(|x| x / l)
        });
        Some(RingFrame { node, centre: view([m[3], m[7], m[11]], c.turned), axes })
    }

    fn ring_points(&self, f: &RingFrame, k: usize) -> Vec<V3> {
        let (u, w) = (f.axes[(k + 1) % 3], f.axes[(k + 2) % 3]);
        let r = self.body.ring_r;
        (0..=RING_N)
            .map(|i| {
                let t = i as f64 / RING_N as f64 * std::f64::consts::TAU;
                std::array::from_fn(|j| f.centre[j] + r * (t.cos() * u[j] + t.sin() * w[j]))
            })
            .collect()
    }

    pub fn pose_draw_tools(&mut self) {
        let frame = self.pose_ring_frame();
        for (k, axis) in ["x", "y", "z"].iter().enumerate() {
            let id = format!("{EXTRA_PREFIX}ring-{axis}");
            let lines = frame.as_ref().map(|f| {
                let pts = self.ring_points(f, k);
                let segs: Vec<V3> = pts.windows(2).flat_map(|w| [w[0], w[1]]).collect();
                let grabbed = self.body.grab.as_ref().is_some_and(|g| g.axis == k);
                (segs, if grabbed { RING_GRABBED } else { RING_COLOURS[k] })
            });
            self.set_overlay(&id, lines);
        }
        let mark = self.body.ik.as_ref().map(|ik| {
            let s = self.body.ring_r * 0.25;
            let p = ik.view;
            let segs = (0..3)
                .flat_map(|k| {
                    let mut a = p;
                    let mut b = p;
                    a[k] -= s;
                    b[k] += s;
                    [a, b]
                })
                .collect();
            (segs, TARGET_COLOUR)
        });
        self.set_overlay(TARGET_OVERLAY, mark);
    }

    fn screen(&self, r: &Rect, p: V3) -> Option<(f64, f64)> {
        let m = self.state.cams[r.cam].matrices(r.w as f64 / r.h as f64);
        let shot = crate::grid_labels::Shot { m: &m, x: 0.0, y: 0.0, w: r.w as f64, h: r.h as f64, dist: 0.0 };
        crate::grid_labels::project(&shot, p)
    }

    pub fn pose_ring_begin(&mut self, r: &Rect, px: f64, py: f64, ppp: f64) -> bool {
        let Some(f) = self.pose_ring_frame() else { return false };
        let mut best: Option<(usize, f64)> = None;
        for k in 0..3 {
            let pts: Vec<Option<(f64, f64)>> = self.ring_points(&f, k).into_iter().map(|p| self.screen(r, p)).collect();
            for w in pts.windows(2) {
                if let (Some(a), Some(b)) = (w[0], w[1]) {
                    let d = seg_dist(px, py, a, b);
                    if d < GRAB_PX * ppp && best.is_none_or(|x| d < x.1) {
                        best = Some((k, d));
                    }
                }
            }
        }
        let Some((k, _)) = best else { return false };
        let Some(centre) = self.screen(r, f.centre) else { return false };
        let m = self.state.cams[r.cam].matrices(r.w as f64 / r.h as f64);
        let to_eye = if m.ortho { m.f.map(|x| -x) } else { sub(m.eye, f.centre) };
        let sign = if dot(f.axes[k], to_eye) >= 0.0 { 1.0 } else { -1.0 };
        let Some(c) = self.body.character.clone() else { return false };
        let bone = self.body.bone.clone();
        let d0 = self.body.current(&bone);
        let a0 = (py - centre.1).atan2(px - centre.0);
        self.journal_flush();
        self.body.grab = Some(Grab { axis: k, bone, node: f.node, d0, q0: qnorm(qmul(c.nodes[f.node].q, euler_q(d0))), centre, last: a0, total: 0.0, sign });
        self.body.dirty = true;
        true
    }

    pub fn pose_ring_to(&mut self, px: f64, py: f64) {
        let Some(mut g) = self.body.grab.clone() else { return };
        let Some(c) = self.body.character.clone() else { return };
        let a = (py - g.centre.1).atan2(px - g.centre.0);
        let mut step = a - g.last;
        if step > std::f64::consts::PI {
            step -= std::f64::consts::TAU;
        }
        if step < -std::f64::consts::PI {
            step += std::f64::consts::TAU;
        }
        g.total += step;
        g.last = a;
        let q = qnorm(qmul(g.q0, axis_q(g.axis, -g.total.to_degrees() * g.sign)));
        let d = q_euler_near(qmul(qconj(c.nodes[g.node].q), q), self.body.current(&g.bone));
        let bone = g.bone.clone();
        self.body.grab = Some(g);
        self.pose_set_bone(&bone, d);
    }

    pub fn pose_ring_end(&mut self) {
        let Some(g) = self.body.grab.take() else { return };
        self.body.dirty = true;
        if self.body.current(&g.bone) != g.d0 {
            self.pose_edited(vec![g.bone]);
        } else {
            self.journal_flush();
        }
    }

    pub fn pose_click(&mut self, r: &Rect, px: f64, py: f64) -> bool {
        if self.body.character.is_none() {
            return false;
        }
        if self.body.ik_arm {
            self.body.ik_arm = false;
            self.body.dirty = true;
            match self.surface_point(r, px, py) {
                Some(p) => self.pose_reach(p),
                None => self.body.ik_status = tr("designer.no_surface").to_string(),
            }
            return true;
        }
        self.pose_pick_bone(r, px, py)
    }

    fn pose_pick_bone(&mut self, r: &Rect, px: f64, py: f64) -> bool {
        let Some(c) = self.body.character.clone() else { return false };
        let mut best: Option<(f64, usize, usize, [f64; 3])> = None;
        for e in self.extras.iter().filter(|e| e.visible && e.id.starts_with(EXTRA_PREFIX)) {
            let Some(k) = e.id[EXTRA_PREFIX.len()..].parse::<usize>().ok() else { continue };
            if let Some((d, t, bary)) = crate::render::ray_triangle(&self.state, r, px, py, &e.positions, &e.indices)
                && best.is_none_or(|b| d < b.0)
            {
                best = Some((d, k, t, bary));
            }
        }
        let Some((_, k, t, bary)) = best else { return false };
        let Some(part) = c.parts.get(k) else { return false };
        let corner_k = (0..3).fold(0, |a, i| if bary[i] > bary[a] { i } else { a });
        let corner = part.indices[t * 3 + corner_k] as usize;
        let sk = &c.skins[part.skin];
        let (mut joint, mut weight) = (None, 0.0f32);
        for (js, ws) in &part.sets {
            for s in 0..4 {
                let w = ws.get(corner * 4 + s).copied().unwrap_or(0.0);
                if w > weight {
                    weight = w;
                    joint = sk.joints.get(js[corner * 4 + s] as usize).copied();
                }
            }
        }
        let Some(mut j) = joint else { return false };
        while c.nodes[j].name.to_ascii_lowercase().contains("twist")
            && let Some(p) = c.nodes[j].parent
        {
            j = p;
        }
        self.body.bone = c.nodes[j].name.clone();
        self.body.dirty = true;
        true
    }

    fn surface_point(&self, r: &Rect, px: f64, py: f64) -> Option<V3> {
        let (o, d) = crate::render::view_ray(&self.state, r, px, py);
        let mut best = self.session.as_ref().and_then(|s| crate::render::pick_triangle(&self.state, &s.head, r, px, py, None)).map(|h| h.distance);
        let st = &self.state;
        let eyes_shown = st.opts.eyes && !st.pose_only && !(st.opts.face_grid && st.opts.eyes_grid == "hide");
        if let Some(e) = self.session.as_ref().and_then(|s| s.head.eyes.as_ref()).filter(|e| eyes_shown && !e.indices.is_empty())
            && let Some(x) = crate::render::ray_distance(st, r, px, py, &e.positions, &e.indices)
            && best.is_none_or(|b| x < b)
        {
            best = Some(x);
        }
        for e in self.extras.iter().filter(|e| e.visible && (!st.pose_only || e.id.starts_with(EXTRA_PREFIX))) {
            if let Some(x) = crate::render::ray_distance(st, r, px, py, &e.positions, &e.indices)
                && best.is_none_or(|b| x < b)
            {
                best = Some(x);
            }
        }
        best.map(|t| std::array::from_fn(|k| o[k] + d[k] * t))
    }

    pub fn pose_chain(&self) -> Option<[usize; 3]> {
        let c = self.body.character.as_ref()?;
        let &end = c.by_name.get(&self.body.bone)?;
        chain_to(&c.nodes, &c.joints, end)
    }

    pub fn pose_reach(&mut self, view_point: V3) {
        let Some(c) = self.body.character.clone() else { return };
        let Some(chain) = self.pose_chain() else { return };
        let t = if c.turned { -1.0 } else { 1.0 };
        let target = [t * view_point[0], view_point[2], -t * view_point[1]];
        let start = self.body.degrees.clone();
        let ik = Ik { chain, target, view: view_point, start, pole: None, keep_end: self.body.keep_end, swivel: 0.0, degrees: Degrees::new(), miss: 0.0, reachable: false };
        let ik = solve(&c, &self.body.moves, &ik, 0.0);
        let label = trf("pose.undo_ik", &[("bone", &c.nodes[chain[2]].name)]);
        self.journal_flush();
        self.pose_set_ik(label, ik);
        self.pose_edited(chain.iter().map(|&i| c.nodes[i].name.clone()).collect());
    }

    pub fn pose_swivel(&mut self, swivel: f64, done: bool) {
        let Some(c) = self.body.character.clone() else { return };
        let Some(ik) = self.body.ik.clone() else { return };
        if ik.swivel != swivel {
            let next = solve(&c, &self.body.moves, &ik, swivel);
            self.pose_set_ik(trf("pose.undo_swivel", &[("deg", &format!("{swivel:.0}"))]), next);
        }
        if done {
            self.pose_edited(ik.chain.iter().map(|&i| c.nodes[i].name.clone()).collect());
        }
    }

    fn pose_set_ik(&mut self, label: String, ik: Ik) {
        let chain: Vec<String> = self.body.character.as_ref().map(|c| ik.chain.iter().map(|&i| c.nodes[i].name.clone()).collect()).unwrap_or_default();
        self.body.ik_status = if ik.reachable {
            trf("pose.ik_reached", &[("mm", &format!("{:.1}", ik.miss * 1000.0))])
        } else {
            trf("pose.ik_out_of_reach", &[("mm", &format!("{:.1}", ik.miss * 1000.0))])
        };
        self.pose_edit(label, move |b| {
            for name in &chain {
                b.sampled.remove(name);
            }
            b.degrees = ik.degrees.clone();
            b.ik = Some(ik);
        });
    }

    pub fn pose_tools_script(&mut self, step: &Value, sw: u32, sh: u32) -> Result<Value, String> {
        let num = |k: &str| step[k].as_f64();
        let at = |k: &str| -> Result<V3, String> {
            let a = step[k].as_array().filter(|a| a.len() == 3).ok_or(format!("pose {} needs {k} [x, y, z]", step["do"]))?;
            Ok(std::array::from_fn(|i| a[i].as_f64().unwrap_or(0.0)))
        };
        match step["do"].as_str().unwrap_or_default() {
            "show_only" => {
                self.body.show_only = step["on"].as_bool().ok_or("pose show_only needs on")?;
                self.body.dirty = true;
            }
            "rings" => {
                self.body.rings = step["on"].as_bool().ok_or("pose rings needs on")?;
                self.body.dirty = true;
            }
            "keep_end" => self.body.keep_end = step["on"].as_bool().ok_or("pose keep_end needs on")?,
            "reach" => {
                if self.pose_chain().is_none() {
                    return Err(tr("pose.ik_no_chain").to_string());
                }
                self.pose_reach(at("view_point")?);
            }
            "swivel" => self.pose_swivel(num("degrees").ok_or("pose swivel needs degrees")?, true),
            "ring_frame" => {
                self.body_pose_poll();
                self.pose_present();
                let f = self.pose_ring_frame().ok_or("no ring: no picked bone or the rings are off")?;
                let pts: Vec<Vec<V3>> = (0..3).map(|k| self.ring_points(&f, k)).collect();
                return Ok(json!({"node": f.node, "centre": f.centre, "axes": f.axes, "radius": self.body.ring_r, "points": pts}));
            }
            "joints" => {
                self.body_pose_poll();
                self.pose_present();
                let c = self.body.character.clone().ok_or("no character is loaded")?;
                let g = &self.body.globals;
                let out: serde_json::Map<String, Value> =
                    c.joints.iter().filter(|&&j| c.by_name.contains_key(&c.nodes[j].name)).map(|&j| (c.nodes[j].name.clone(), json!(view([g[j][3], g[j][7], g[j][11]], c.turned)))).collect();
                return Ok(json!({"joints": out, "turned": c.turned}));
            }
            "ring_begin" | "ring_to" | "ring_end" => {
                self.body_pose_poll();
                self.pose_present();
                let r = self.state.active_rect(num("w").map_or(sw, |x| x as u32), num("h").map_or(sh, |x| x as u32));
                let (px, py) = (num("px").unwrap_or(0.0), num("py").unwrap_or(0.0));
                let grabbed = match step["do"].as_str() {
                    Some("ring_begin") => self.pose_ring_begin(&r, px, py, 1.0),
                    Some("ring_to") => {
                        self.pose_ring_to(px, py);
                        self.body.grab.is_some()
                    }
                    _ => {
                        self.pose_ring_end();
                        false
                    }
                };
                self.pose_present();
                return Ok(json!({"grabbed": grabbed, "axis": self.body.grab.as_ref().map(|g| g.axis), "degrees": self.body.degrees, "rev": self.body.rev}));
            }
            "screen" => {
                let r = self.state.active_rect(num("w").map_or(sw, |x| x as u32), num("h").map_or(sh, |x| x as u32));
                let p = self.screen(&r, at("point")?).ok_or("the point is off the screen")?;
                return Ok(json!({"px": p.0, "py": p.1}));
            }
            "click" => {
                self.body_pose_poll();
                self.pose_present();
                let r = self.state.active_rect(sw, sh);
                let used = self.pose_click(&r, num("px").ok_or("pose click needs px")?, num("py").ok_or("pose click needs py")?);
                self.pose_present();
                return Ok(json!({"used": used, "bone": self.body.bone, "ik_arm": self.body.ik_arm}));
            }
            "arm" => {
                if self.pose_chain().is_none() {
                    return Err(tr("pose.ik_no_chain").to_string());
                }
                self.body.ik_arm = true;
            }
            "ik" => {
                return Ok(match &self.body.ik {
                    Some(ik) => json!({"chain": ik.chain, "target": ik.target, "view": ik.view, "swivel": ik.swivel, "miss": ik.miss, "reachable": ik.reachable, "status": self.body.ik_status}),
                    None => Value::Null,
                });
            }
            other => return Err(format!("unknown pose step {other:?} (load, bone, select, reset, save, open, world, skin, state, show_only, rings, keep_end, reach, arm, click, screen, joints, ring_begin, ring_to, ring_end, swivel, ring_frame, ik)")),
        }
        self.body_pose_poll();
        Ok(json!({"bone": self.body.bone, "degrees": self.body.degrees, "rev": self.body.rev, "show_only": self.body.show_only}))
    }
}

impl crate::studio::Studio<'_> {
    pub fn pose_tools_ui(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut self.world.body.rings, tr("pose.rings")).on_hover_text(tr("pose.rings_tip")).changed() {
                self.world.body.dirty = true;
            }
            if ui.checkbox(&mut self.world.body.show_only, tr("pose.show_only")).on_hover_text(tr("pose.show_only_tip")).changed() {
                self.world.body.dirty = true;
            }
        });
        egui::CollapsingHeader::new(tr("pose.ik")).id_salt("pose_ik").default_open(false).show(ui, |ui| {
            let chain = self.world.pose_chain();
            let names = match (chain, self.world.body.character.as_ref()) {
                (Some(ch), Some(c)) => trf("pose.ik_chain", &[("chain", &ch.map(|i| c.nodes[i].name.clone()).join(" > "))]),
                _ => tr("pose.ik_no_chain").to_string(),
            };
            ui.label(egui::RichText::new(names).weak());
            let arm = self.world.body.ik_arm;
            let text = if arm { tr("pose.ik_picking") } else { tr("pose.ik_pick") };
            if ui.add_enabled(chain.is_some(), egui::Button::new(text)).on_hover_text(tr("pose.ik_pick_tip")).clicked() {
                self.world.body.ik_arm = !arm;
            }
            ui.checkbox(&mut self.world.body.keep_end, tr("pose.ik_keep"));
            let ik = self.world.body.ik.clone();
            let mut sw = ik.as_ref().map_or(0.0, |i| i.swivel);
            let r = ui.add_enabled(ik.is_some(), egui::Slider::new(&mut sw, -180.0..=180.0).step_by(1.0).text(tr("pose.ik_swivel"))).on_hover_text(tr("pose.ik_swivel_tip"));
            if r.drag_started() {
                self.world.journal_flush();
            }
            let done = r.drag_stopped() || (r.changed() && !r.dragged());
            if r.changed() || done {
                self.world.pose_swivel(sw, done);
            }
            if !self.world.body.ik_status.is_empty() {
                ui.label(egui::RichText::new(&self.world.body.ik_status).weak());
            }
        });
    }
}
