use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use gf_api::tasks::sculpt::{Shaper, Source, apply_cards, apply_layer, cards_path, open_cards, open_source};
use gf_core::hash::sha256_hex;
use gf_geom::follow::{Follow, Follower};
use gf_geom::sculpt::{Dab, Region, Step, Stroke, stretch};
use gf_io::sculpt_file::{self, SculptLayer};
use serde_json::{Value, json};

use crate::history::{Domain, LIMIT};
use crate::i18n::{tr, tr_or, trf};
use crate::viewer::{self, Bounds, Rect, V3, add, cross, dot, mul, sub};
use crate::world::{ExtraMaterial, World};

const MAP_EDGE: usize = 2048;
const SPACING: f64 = 0.25;
const INFLATE_STEP: f32 = 0.04;
const FLATTEN_STEP: f32 = 0.25;
const PINCH_STEP: f32 = 0.1;
const SKIN_COLOUR: [f32; 3] = [0.74, 0.60, 0.52];
const PART_COLOUR: [f32; 3] = [0.70, 0.70, 0.72];
const CARD_COLOUR: [u8; 3] = [38, 28, 22];
const HAIR_CUT: f32 = 0.25;

type SkinMesh = (String, Vec<[f32; 3]>, Vec<f32>, Vec<f32>);
const LID_MM: f32 = 4.0;
const LID_EDGE_MM: f32 = 3.0;
const EYE_ZONE_MM: f32 = 40.0;
const NOSE_KEEP: f32 = 0.29;
const NOSE_FULL: f32 = 0.49;
const EYE_REACH_MM: f64 = 25.0;
const RIM_BAND_MM: f32 = 10.0;
const MASK_PART: usize = usize::MAX;
pub const STRETCH_NOTE: f32 = 1.5;
const RAMP_WIDTH: usize = 256;
const LOCK_RAMP: [(f32, [u8; 3]); 2] = [(0.0, [184, 184, 188]), (1.0, [40, 96, 214])];
const STRETCH_RAMP: [(f32, [u8; 3]); 5] = [(0.0, [38, 84, 204]), (0.25, [120, 160, 220]), (0.5, [184, 184, 188]), (0.75, [232, 150, 70]), (1.0, [214, 40, 40])];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brush {
    Grab,
    Inflate,
    Smooth,
    Flatten,
    Pinch,
    Eye,
    Mask,
}

impl Brush {
    pub const ALL: [Brush; 7] = [Brush::Grab, Brush::Inflate, Brush::Smooth, Brush::Flatten, Brush::Pinch, Brush::Eye, Brush::Mask];

    pub fn name(self) -> &'static str {
        match self {
            Brush::Grab => "grab",
            Brush::Inflate => "inflate",
            Brush::Smooth => "smooth",
            Brush::Flatten => "flatten",
            Brush::Pinch => "pinch",
            Brush::Eye => "eye",
            Brush::Mask => "mask",
        }
    }

    pub fn parse(name: &str) -> Option<Brush> {
        Brush::ALL.into_iter().find(|b| b.name() == name)
    }
}

pub struct Part {
    pub primitive: usize,
    pub id: String,
    pub role: String,
    pub hidden: bool,
    pub cards: Option<String>,
    follower: Option<Follower>,
    shaper: Shaper,
    indices: Vec<u32>,
    corner_uvs: Vec<f32>,
    material: Option<ExtraMaterial>,
}

type MapResult = (usize, Result<ExtraMaterial, String>);

pub struct Eye {
    pub part: usize,
    pub centre: [f32; 3],
    pub radius: f32,
    zone: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkinView {
    Map,
    Stretch,
    Locks,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretched {
    pub largest: f32,
    pub smallest: f32,
    pub over: usize,
}

fn ramp(stops: &[(f32, [u8; 3])]) -> ExtraMaterial {
    let mut rgba = Vec::with_capacity(RAMP_WIDTH * 16);
    for _ in 0..4 {
        for x in 0..RAMP_WIDTH {
            let t = x as f32 / (RAMP_WIDTH - 1) as f32;
            let next = stops.iter().position(|s| s.0 >= t).unwrap_or(stops.len() - 1).max(1);
            let (a, b) = (stops[next - 1], stops[next]);
            let k = ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
            rgba.extend([0, 1, 2].map(|c| (a.1[c] as f32 + (b.1[c] as f32 - a.1[c] as f32) * k).round() as u8));
            rgba.push(255);
        }
    }
    ExtraMaterial { width: RAMP_WIDTH, height: 4, rgba: Arc::new(rgba), roughness: 0.6, cut: 0.0, repeat: false }
}

fn eye_now(eye: &Eye, offsets_mm: &[[f32; 3]]) -> [f32; 3] {
    let n = offsets_mm.len().max(1) as f64;
    let mean = [0, 1, 2].map(|a| offsets_mm.iter().map(|o| o[a] as f64).sum::<f64>() / n);
    [0, 1, 2].map(|a| eye.centre[a] + (mean[a] / 1000.0) as f32)
}

fn stroke_of(list: &mut Vec<(usize, Stroke)>, part: usize) -> &mut Stroke {
    let at = match list.iter().position(|s| s.0 == part) {
        Some(at) => at,
        None => {
            list.push((part, Stroke::default()));
            list.len() - 1
        }
    };
    &mut list[at].1
}

pub struct Open {
    pub name: String,
    pub head_sha256: String,
    source: Source,
    pub skin: usize,
    pub parts: Vec<Part>,
    pub eyes: Vec<Eye>,
    pub offsets: Vec<Vec<[f32; 3]>>,
    now: Vec<[f32; 3]>,
    rim: Vec<u32>,
    rim_free: Vec<f32>,
    mask: Vec<[f32; 3]>,
    shown: (SkinView, bool),
    revision: u64,
    stretch: Option<(u64, Stretched)>,
    maps: Option<Receiver<MapResult>>,
    pub maps_waiting: usize,
    pub map_problems: Vec<String>,
}

impl Open {
    pub fn layer(&self) -> SculptLayer {
        let all = || self.parts.iter().zip(&self.offsets);
        SculptLayer {
            skin: self.parts[self.skin].primitive,
            parts: all().filter(|(p, _)| p.cards.is_none()).map(|(p, o)| (p.primitive, o.clone())).collect(),
            cards: all().filter_map(|(p, o)| p.cards.clone().map(|key| (key, o.clone()))).collect(),
            mask: if self.mask.iter().any(|m| m[0] > 0.0) { self.parts[self.skin].shaper.surface.weld.iter().map(|&id| self.mask[id as usize][0]).collect() } else { Vec::new() },
        }
    }

    pub fn digest(&self) -> String {
        let bytes: Vec<u8> = self.offsets.iter().flatten().flatten().chain(self.mask.iter().map(|m| &m[0])).flat_map(|x| (x + 0.0).to_le_bytes()).collect();
        sha256_hex(&bytes)
    }

    fn free(&self, lock_rim: bool, id: u32) -> f32 {
        (1.0 - self.mask[id as usize][0]) * if lock_rim { self.rim_free[id as usize] } else { 1.0 }
    }

    pub fn stretched(&self) -> Stretched {
        let surface = &self.parts[self.skin].shaper.surface;
        let mut out = Stretched { largest: 1.0, smallest: 1.0, over: 0 };
        for t in &surface.triangles {
            let (low, high) = stretch(t.map(|v| surface.rest[v as usize]), t.map(|v| self.now[v as usize]));
            out.largest = out.largest.max(high);
            out.smallest = out.smallest.min(low);
            out.over += usize::from(high > STRETCH_NOTE);
        }
        out
    }

    fn view_uvs(&self, view: SkinView, lock_rim: bool) -> Vec<f32> {
        let surface = &self.parts[self.skin].shaper.surface;
        let at = |t: f32| [(0.5 + t.clamp(0.0, 1.0) * (RAMP_WIDTH - 1) as f32) / RAMP_WIDTH as f32, 0.5];
        match view {
            SkinView::Map => self.parts[self.skin].corner_uvs.clone(),
            SkinView::Locks => surface.triangles.iter().flatten().flat_map(|&v| at(1.0 - self.free(lock_rim, surface.weld[v as usize]))).collect(),
            SkinView::Stretch => surface
                .triangles
                .iter()
                .flat_map(|t| {
                    let (low, high) = stretch(t.map(|v| surface.rest[v as usize]), t.map(|v| self.now[v as usize]));
                    let worst = if high * low >= 1.0 { high } else { low };
                    let uv = at(0.5 + 0.5 * worst.max(1e-6).log2());
                    [uv, uv, uv].into_iter().flatten()
                })
                .collect(),
        }
    }

    pub fn skin_vertices(&self) -> usize {
        self.offsets[self.skin].len()
    }

    pub fn plane_x(&self) -> f32 {
        self.parts[self.skin].shaper.surface.plane_x
    }

    pub fn eye_rings(&self) -> Vec<(V3, f64)> {
        self.eyes.iter().map(|e| (into_view(wide(eye_now(e, &self.offsets[e.part]))), (e.radius + LID_MM / 1000.0) as f64)).collect()
    }
}

struct Grab {
    region: Region,
    mirrored: Option<Region>,
    anchor: V3,
    normal: V3,
    last: V3,
}

struct Active {
    stroke: Stroke,
    mask: Stroke,
    followers: Vec<(usize, Stroke)>,
    eyes: Vec<(usize, bool)>,
    brush: Brush,
    invert: bool,
    grab: Option<Grab>,
    last: V3,
}

pub struct SculptStep {
    parts: Vec<(usize, Step)>,
    label: String,
}

pub struct SculptUi {
    pub open: Option<Open>,
    pub on: bool,
    pub brush: Brush,
    pub radius_mm: f32,
    pub strength: f32,
    pub mirror: bool,
    pub lock_rim: bool,
    pub stretch_view: bool,
    pub source_name: String,
    pub sources_dir: String,
    pub layer_path: String,
    pub export_path: String,
    pub status: String,
    pub hover: Option<V3>,
    stroke: Option<Active>,
    pub done: Vec<SculptStep>,
    pub undone: Vec<SculptStep>,
    pub dabs: u64,
    pub last_dab_ms: f64,
    pub worst_dab_ms: f64,
}

impl Default for SculptUi {
    fn default() -> SculptUi {
        SculptUi {
            open: None,
            on: false,
            brush: Brush::Grab,
            radius_mm: 15.0,
            strength: 0.5,
            mirror: true,
            lock_rim: true,
            stretch_view: false,
            source_name: String::new(),
            sources_dir: String::new(),
            layer_path: String::new(),
            export_path: String::new(),
            status: String::new(),
            hover: None,
            stroke: None,
            done: Vec::new(),
            undone: Vec::new(),
            dabs: 0,
            last_dab_ms: 0.0,
            worst_dab_ms: 0.0,
        }
    }
}

fn shrink(width: usize, height: usize, rgba: Vec<u8>) -> (usize, usize, Vec<u8>) {
    let (mut w, mut h, mut px) = (width, height, rgba);
    while w.max(h) > MAP_EDGE && w % 2 == 0 && h % 2 == 0 {
        let (nw, nh) = (w / 2, h / 2);
        let mut out = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| px[((y * 2 + dy) * w + x * 2 + dx) * 4 + c] as u32;
                    out[(y * nw + x) * 4 + c] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
                }
            }
        }
        (w, h, px) = (nw, nh, out);
    }
    (w, h, px)
}

fn read_map(path: &Path, alpha_cut: bool) -> Result<ExtraMaterial, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (w, h, rgba) = gf_io::png::decode_rgba(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let (width, height, rgba) = shrink(w, h, rgba);
    Ok(ExtraMaterial { width, height, rgba: Arc::new(rgba), roughness: 0.6, cut: if alpha_cut { HAIR_CUT } else { 0.0 }, repeat: false })
}

fn read_cover(path: &Path) -> Result<ExtraMaterial, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (w, h, rgba) = gf_io::png::decode_rgba(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let (width, height, mut rgba) = shrink(w, h, rgba);
    for px in rgba.chunks_exact_mut(4) {
        let cover = px[0];
        px.copy_from_slice(&[CARD_COLOUR[0], CARD_COLOUR[1], CARD_COLOUR[2], cover]);
    }
    Ok(ExtraMaterial { width, height, rgba: Arc::new(rgba), roughness: 0.6, cut: HAIR_CUT, repeat: false })
}

fn step_between(before: &[[f32; 3]], after: &[[f32; 3]]) -> Step {
    let mut stroke = Stroke::default();
    for (i, (b, a)) in before.iter().zip(after).enumerate() {
        if b != a {
            stroke.touch(i as u32, *b);
        }
    }
    stroke.finish(after)
}

fn to_view(p: [f32; 3]) -> [f32; 3] {
    [p[0], -p[2], p[1]]
}

pub fn into_view(p: V3) -> V3 {
    [p[0], -p[2], p[1]]
}

fn from_view(p: V3) -> V3 {
    [p[0], p[2], -p[1]]
}

fn ray(st: &viewer::ViewerState, r: &Rect, px: f64, py: f64) -> (V3, V3) {
    let nx = (px / r.w as f64) * 2.0 - 1.0;
    let ny = 1.0 - (py / r.h as f64) * 2.0;
    let (o, d) = st.cams[r.cam].ray(nx, ny, r.w as f64 / r.h as f64);
    (from_view(o), from_view(d))
}

fn wide(p: [f32; 3]) -> V3 {
    p.map(|x| x as f64)
}

fn narrow(p: V3) -> [f32; 3] {
    p.map(|x| x as f32)
}

impl World {
    pub fn sculpt_part_label(&self, id: &str) -> Option<String> {
        let part = self.sculpt.open.as_ref()?.parts.iter().find(|p| p.id == id)?;
        Some(if part.role.is_empty() { trf("sculpt.part_n", &[("n", &part.primitive)]) } else { tr_or(&format!("sculpt.role.{}", part.role), &part.role).to_string() })
    }

    pub fn sculpt_digest(&self) -> Value {
        self.sculpt.open.as_ref().map_or(Value::Null, |o| json!(o.digest()))
    }

    pub fn sculpt_stroking(&self) -> bool {
        self.sculpt.stroke.is_some()
    }

    pub fn sculpt_busy(&self) -> bool {
        self.sculpt.open.as_ref().is_some_and(|o| o.maps_waiting > 0)
    }

    pub fn sculpt_close(&mut self) {
        if let Some(open) = self.sculpt.open.take() {
            for p in &open.parts {
                self.set_extra(&p.id, None);
            }
        }
        self.sculpt.stroke = None;
        self.sculpt.hover = None;
        self.sculpt.done.clear();
        self.sculpt.undone.clear();
    }

    pub fn sculpt_open(&mut self, name: &str, sources: Option<&Path>) -> Result<(), String> {
        let source = open_source(name, sources)?;
        let count = sculpt_file::primitive_count(&source.head)?;
        let skin = source.manifest.skin();
        if skin >= count {
            return Err(format!("source {name}: its skin is primitive {skin}, the head has {count} primitives"));
        }
        let mut parts = Vec::with_capacity(count);
        let mut wanted = Vec::new();
        for primitive in 0..count {
            let mesh = sculpt_file::read_skin(&source.head, primitive)?;
            let shaper = Shaper::new(&mesh)?;
            let indices: Vec<u32> = mesh.triangles.iter().flatten().copied().collect();
            let corner_uvs = mesh.uvs.as_ref().map_or_else(Vec::new, |uv| indices.iter().flat_map(|&v| uv[v as usize]).collect());
            let view = source.manifest.part(primitive);
            if let Some(map) = view.and_then(|v| v.map.as_ref()).filter(|_| !corner_uvs.is_empty()) {
                wanted.push((primitive, source.folder.join(&source.manifest.maps[map].file), view.is_some_and(|v| v.alpha_cut)));
            }
            let role = view.map_or_else(|| if primitive == skin { gf_io::source_store::SKIN_ROLE.to_string() } else { String::new() }, |v| v.role.clone());
            parts.push(Part { primitive, id: format!("sculpt-{primitive}"), role, hidden: view.is_some_and(|v| v.hidden), cards: None, follower: None, shaper, indices, corner_uvs, material: None });
        }
        for primitive in 0..count {
            let Some(kind) = source.manifest.part(primitive).and_then(|v| v.follow.as_deref()).and_then(Follow::parse) else { continue };
            let follower = Follower::bind(&parts[skin].shaper.surface, &parts[primitive].shaper.surface.rest, &parts[primitive].shaper.surface.triangles, kind)?;
            parts[primitive].follower = Some(follower);
        }
        let mut eyes: Vec<Eye> = (0..count)
            .filter(|&p| source.manifest.part(p).is_some_and(|v| v.eyeball))
            .map(|part| {
                let rest = &parts[part].shaper.surface.rest;
                let (lo, hi) = rest.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| ([0, 1, 2].map(|a| lo[a].min(p[a])), [0, 1, 2].map(|a| hi[a].max(p[a]))));
                Eye { part, centre: [0, 1, 2].map(|a| 0.5 * (lo[a] + hi[a])), radius: (0..3).map(|a| 0.5 * (hi[a] - lo[a])).sum::<f32>() / 3.0, zone: Vec::new() }
            })
            .collect();
        let surface = &parts[skin].shaper.surface;
        let roots: Vec<[f32; 3]> = parts.iter().filter_map(|p| p.follower.as_ref()).flat_map(|f| f.roots(surface)).collect();
        let gap = |c: [f32; 3], p: &[f32; 3]| (0..3).map(|a| (c[a] - p[a]).powi(2)).sum::<f32>().sqrt();
        let centres: Vec<[f32; 3]> = eyes.iter().map(|e| e.centre).collect();
        for (i, eye) in eyes.iter_mut().enumerate() {
            let mine: Vec<[f32; 3]> = roots.iter().filter(|p| gap(eye.centre, p) <= EYE_ZONE_MM / 1000.0 && centres.iter().enumerate().all(|(j, c)| j == i || gap(*c, p) >= gap(eye.centre, p))).copied().collect();
            eye.zone = surface.zone(eye.centre, eye.radius + LID_MM / 1000.0, &mine, LID_EDGE_MM / 1000.0);
        }
        let mut covers = Vec::new();
        for c in open_cards(&source, &parts[skin].shaper.surface)? {
            let indices: Vec<u32> = c.mesh.triangles.iter().flatten().copied().collect();
            let corner_uvs = c.mesh.uvs.as_ref().map_or_else(Vec::new, |uv| indices.iter().flat_map(|&v| uv[v as usize]).collect::<Vec<f32>>());
            if let Some(path) = c.cover.filter(|_| !corner_uvs.is_empty()) {
                covers.push((parts.len(), path));
            }
            parts.push(Part { primitive: 0, id: format!("sculpt-cards-{}", c.key), role: c.key.clone(), hidden: c.hidden, cards: Some(c.key), follower: Some(c.follower), shaper: c.shaper, indices, corner_uvs, material: None });
        }
        let total = parts.len();
        self.sculpt_close();
        let offsets: Vec<Vec<[f32; 3]>> = parts.iter().map(|p| vec![[0.0; 3]; p.shaper.surface.rest.len()]).collect();
        let now = parts[skin].shaper.surface.rest.clone();
        let (rim, rim_free) = {
            let surface = &parts[skin].shaper.surface;
            let height = |ids: &Vec<u32>| ids.iter().map(|&id| surface.rest[surface.members(id)[0] as usize][1] as f64).sum::<f64>() / ids.len().max(1) as f64;
            let rim = surface.rims().into_iter().min_by(|a, b| height(a).total_cmp(&height(b))).unwrap_or_default();
            let points: Vec<[f32; 3]> = rim.iter().map(|&id| surface.rest[surface.members(id)[0] as usize]).collect();
            let free: Vec<f32> = surface
                .zone([0.0; 3], -1.0e6, &points, 0.0)
                .into_iter()
                .map(|d| {
                    let t = (d * 1000.0 / RIM_BAND_MM).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                })
                .collect();
            (rim, free)
        };
        let mask = vec![[0.0f32; 3]; rim_free.len()];
        let (tx, rx) = channel::<MapResult>();
        let maps_waiting = wanted.len() + covers.len();
        let wake = self.jobs_wake();
        std::thread::spawn(move || {
            let maps = wanted.into_iter().map(|(part, path, cut)| (part, path, Some(cut)));
            for (part, path, cut) in maps.chain(covers.into_iter().map(|(part, path)| (part, path, None))) {
                let read = match cut {
                    Some(cut) => read_map(&path, cut),
                    None => read_cover(&path),
                };
                if tx.send((part, read)).is_err() {
                    break;
                }
                wake();
            }
        });
        self.sculpt.open = Some(Open { name: name.to_string(), head_sha256: source.manifest.head.sha256.clone(), source, skin, parts, eyes, offsets, now, maps: Some(rx), maps_waiting, map_problems: Vec::new(), rim, rim_free, mask, shown: (SkinView::Map, true), revision: 0, stretch: None });
        self.sculpt.source_name = name.to_string();
        self.journal_flush();
        let hidden: Vec<String> = self.sculpt.open.as_ref().map_or_else(Vec::new, |o| o.parts.iter().filter(|p| p.hidden).map(|p| p.id.clone()).collect());
        for id in hidden {
            let name = self.extra_name(&id);
            self.hidden_extras.insert(name);
        }
        self.journal.rebase_panels();
        for part in 0..total {
            self.sculpt_show(part);
        }
        if self.session.is_none() {
            let all: Vec<f32> = self.extras.iter().filter(|e| e.visible && e.id.starts_with("sculpt-")).flat_map(|e| e.positions.iter().copied()).collect();
            let b = Bounds::of(&all);
            self.state.bounds = b;
            for cam in &mut self.state.cams {
                viewer::frame_box(&b, cam, true);
            }
        }
        Ok(())
    }

    fn sculpt_mesh(&self, part: usize) -> Option<SkinMesh> {
        let open = self.sculpt.open.as_ref()?;
        let p = open.parts.get(part)?;
        let offsets = &open.offsets[part];
        let positions = p.shaper.surface.positions(offsets);
        let shown = positions.iter().flat_map(|q| to_view(*q)).collect();
        let normals = p.shaper.normals(offsets).into_iter().flat_map(to_view).collect();
        Some((p.id.clone(), positions, shown, normals))
    }

    fn sculpt_show(&mut self, part: usize) {
        let Some((id, positions, shown, normals)) = self.sculpt_mesh(part) else { return };
        let view = (self.sculpt_view_wanted(), self.sculpt.lock_rim);
        let Some(open) = self.sculpt.open.as_mut() else { return };
        let p = &open.parts[part];
        let (indices, mut uvs, mut material) = (p.indices.clone(), p.corner_uvs.clone(), p.material.clone());
        if part == open.skin {
            open.now = positions;
            open.revision += 1;
            open.shown = view;
            if view.0 != SkinView::Map {
                uvs = open.view_uvs(view.0, view.1);
                material = Some(ramp(if view.0 == SkinView::Locks { &LOCK_RAMP[..] } else { &STRETCH_RAMP[..] }));
            }
        }
        let colour = if part == open.skin { SKIN_COLOUR } else { PART_COLOUR };
        self.set_extra(&id, Some((shown, normals, indices, colour)));
        if !uvs.is_empty() {
            self.set_extra_uvs(&id, uvs);
        }
        self.set_extra_material(&id, material);
    }

    fn sculpt_move(&mut self, part: usize) {
        if self.sculpt.open.as_ref().is_some_and(|o| o.skin == part && o.shown.0 == SkinView::Stretch) {
            self.sculpt_show(part);
            return;
        }
        let Some((id, positions, shown, normals)) = self.sculpt_mesh(part) else { return };
        if let Some(open) = self.sculpt.open.as_mut().filter(|o| o.skin == part) {
            open.now = positions;
            open.revision += 1;
        }
        if !self.move_extra(&id, shown, normals) {
            self.sculpt_show(part);
        }
    }

    pub fn sculpt_poll(&mut self) {
        let mut arrived = Vec::new();
        if let Some(open) = self.sculpt.open.as_mut() {
            while let Some(Ok((primitive, result))) = open.maps.as_ref().map(|rx| rx.try_recv()) {
                open.maps_waiting = open.maps_waiting.saturating_sub(1);
                match result {
                    Ok(material) => {
                        if let Some(p) = open.parts.get_mut(primitive) {
                            p.material = Some(material.clone());
                            arrived.push((p.id.clone(), material));
                        }
                    }
                    Err(e) => open.map_problems.push(e),
                }
            }
            if open.maps_waiting == 0 {
                open.maps = None;
            }
        }
        for (id, material) in arrived {
            self.set_extra_material(&id, Some(material));
        }
        let missing: Vec<usize> = self.sculpt.open.as_ref().map_or_else(Vec::new, |o| (0..o.parts.len()).filter(|&i| !self.extras.iter().any(|e| e.id == o.parts[i].id)).collect());
        for part in missing {
            self.sculpt_show(part);
        }
        self.sculpt_sync_view();
    }

    fn sculpt_view_wanted(&self) -> SkinView {
        if self.sculpt.on && self.sculpt.brush == Brush::Mask {
            SkinView::Locks
        } else if self.sculpt.stretch_view {
            SkinView::Stretch
        } else {
            SkinView::Map
        }
    }

    pub fn sculpt_sync_view(&mut self) {
        let want = (self.sculpt_view_wanted(), self.sculpt.lock_rim);
        let Some(open) = self.sculpt.open.as_ref() else { return };
        if open.shown.0 != want.0 || (want.0 == SkinView::Locks && open.shown.1 != want.1) {
            let skin = open.skin;
            self.sculpt_show(skin);
        }
    }

    fn sculpt_remask(&mut self) {
        if let Some(skin) = self.sculpt.open.as_ref().filter(|o| o.shown.0 == SkinView::Locks).map(|o| o.skin) {
            self.sculpt_show(skin);
        }
    }

    pub fn sculpt_stretch(&mut self) -> Option<Stretched> {
        let open = self.sculpt.open.as_mut()?;
        if open.stretch.is_none_or(|s| s.0 != open.revision) {
            open.stretch = Some((open.revision, open.stretched()));
        }
        open.stretch.map(|s| s.1)
    }

    fn sculpt_mask(&mut self, active: &mut Active, region: &[(u32, f32)], mirrored: Option<&[(u32, f32)]>, by: f32) {
        let t = Instant::now();
        let Some(open) = self.sculpt.open.as_mut() else { return };
        let mut all: Vec<(u32, f32)> = region.iter().chain(mirrored.unwrap_or_default()).copied().collect();
        all.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
        all.dedup_by_key(|r| r.0);
        for (id, w) in all {
            let m = &mut open.mask[id as usize];
            let next = (m[0] + by * w).clamp(0.0, 1.0);
            if next != m[0] {
                active.mask.touch(id, *m);
                m[0] = next;
            }
        }
        let skin = open.skin;
        self.sculpt_show(skin);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        self.sculpt.dabs += 1;
        self.sculpt.last_dab_ms = ms;
        self.sculpt.worst_dab_ms = self.sculpt.worst_dab_ms.max(ms);
    }

    pub fn sculpt_mask_clear(&mut self) -> usize {
        let Some(open) = self.sculpt.open.as_mut() else { return 0 };
        let zero = vec![[0.0f32; 3]; open.mask.len()];
        let step = step_between(&open.mask, &zero);
        let changed = step.vertices.len();
        if changed == 0 {
            return 0;
        }
        open.mask = zero;
        self.sculpt.stroke = None;
        self.sculpt_push(SculptStep { parts: vec![(MASK_PART, step)], label: tr("sculpt.undo.mask_clear").to_string() });
        self.sculpt_remask();
        changed
    }

    pub fn sculpt_wait_maps(&mut self, seconds: f64) -> Result<(), String> {
        let t = Instant::now();
        while self.sculpt_busy() {
            self.sculpt_poll();
            if t.elapsed().as_secs_f64() > seconds {
                return Err(format!("the maps of the source did not arrive in {seconds} s"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.sculpt_poll();
        Ok(())
    }

    pub fn sculpt_pick(&self, r: &Rect, px: f64, py: f64) -> Option<(usize, V3)> {
        let open = self.sculpt.open.as_ref()?;
        let skin = &open.parts[open.skin];
        if !self.extras.iter().any(|e| e.id == skin.id && e.visible) {
            return None;
        }
        let (o, d) = ray(&self.state, r, px, py);
        let planes = viewer::planes(&self.state.opts, &self.state.bounds);
        let (lo, hi) = viewer::box_world(&self.state.opts, &self.state.bounds);
        let cut = |glb: V3| {
            let p = into_view(glb);
            planes.iter().any(|q| dot(q.n, p) > q.d) || (self.state.opts.clip_box.on && (0..3).all(|k| p[k] > lo[k] && p[k] < hi[k]))
        };
        let mut best: Option<(f64, usize)> = None;
        for (index, t) in skin.shaper.surface.triangles.iter().enumerate() {
            let (a, b, c) = (wide(open.now[t[0] as usize]), wide(open.now[t[1] as usize]), wide(open.now[t[2] as usize]));
            let (e1, e2) = (sub(b, a), sub(c, a));
            let pv = cross(d, e2);
            let det = dot(e1, pv);
            if det.abs() < 1e-14 {
                continue;
            }
            let inv = 1.0 / det;
            let tv = sub(o, a);
            let uu = dot(tv, pv) * inv;
            if !(0.0..=1.0).contains(&uu) {
                continue;
            }
            let qv = cross(tv, e1);
            let vv = dot(d, qv) * inv;
            if vv < 0.0 || uu + vv > 1.0 {
                continue;
            }
            let dist = dot(e2, qv) * inv;
            if dist <= 0.0 || best.is_some_and(|b| dist >= b.0) || cut(add(o, mul(d, dist))) {
                continue;
            }
            best = Some((dist, index));
        }
        best.map(|(dist, index)| (index, add(o, mul(d, dist))))
    }

    fn sculpt_apply(&mut self, active: &mut Active, region: &[(u32, f32)], mirrored: Option<&[(u32, f32)]>, dab: Dab) {
        let t = Instant::now();
        let lock_rim = self.sculpt.lock_rim;
        let Some(open) = self.sculpt.open.as_mut() else { return };
        let freed = |r: &[(u32, f32)]| -> Region { r.iter().map(|&(id, w)| (id, w * open.free(lock_rim, id))).filter(|r| r.1 > 0.0).collect() };
        let (region, mirrored) = (freed(region), mirrored.map(&freed));
        let (region, mirrored) = (region.as_slice(), mirrored.as_deref());
        let skin = open.skin;
        let surface = &open.parts[skin].shaper.surface;
        let ids = || region.iter().chain(mirrored.unwrap_or_default()).map(|r| r.0);
        let held: Vec<(usize, Vec<u32>, Vec<[f64; 3]>)> = open
            .parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let reach = p.follower.as_ref()?.reach(surface, ids());
                (!reach.is_empty()).then(|| (i, p.follower.as_ref().map_or_else(Vec::new, |f| f.places(surface, &open.offsets[skin], &reach)), reach))
            })
            .map(|(i, was, reach)| (i, reach, was))
            .collect();
        surface.dab(&mut open.offsets[skin], &mut active.stroke, region, mirrored, &dab);
        let mut carried = Vec::new();
        if let Dab::Grab { delta_m } = dab {
            for &(eye, flipped) in &active.eyes {
                let part = open.eyes[eye].part;
                let by = [if flipped { -delta_m[0] } else { delta_m[0] }, delta_m[1], delta_m[2]].map(|x| x * 1000.0);
                let stroke = stroke_of(&mut active.followers, part);
                for (v, o) in open.offsets[part].iter_mut().enumerate() {
                    stroke.touch(v as u32, *o);
                    *o = [o[0] + by[0], o[1] + by[1], o[2] + by[2]];
                }
                carried.push(part);
            }
        }
        for eye in &open.eyes {
            let centre = eye_now(eye, &open.offsets[eye.part]);
            surface.keep_out(&mut open.offsets[skin], &mut active.stroke, ids(), eye.centre, centre, eye.radius);
        }
        for (part, reach, was) in &held {
            let Some(f) = &open.parts[*part].follower else { continue };
            let now = f.places(surface, &open.offsets[skin], reach);
            Follower::shift(reach, was, &now, &mut open.offsets[*part], stroke_of(&mut active.followers, *part));
        }
        self.sculpt_move(skin);
        for part in held.into_iter().map(|h| h.0).chain(carried) {
            self.sculpt_move(part);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        self.sculpt.dabs += 1;
        self.sculpt.last_dab_ms = ms;
        self.sculpt.worst_dab_ms = self.sculpt.worst_dab_ms.max(ms);
    }

    fn sculpt_dab_at(&mut self, active: &mut Active, triangle: usize, point: V3) {
        let (radius_mm, strength, mirror) = (self.sculpt.radius_mm, self.sculpt.strength, self.sculpt.mirror);
        let radius_m = radius_mm / 1000.0;
        let Some(open) = self.sculpt.open.as_ref() else { return };
        let surface = &open.parts[open.skin].shaper.surface;
        let offsets = &open.offsets[open.skin];
        let region = surface.region(offsets, triangle, narrow(point), radius_m);
        let mirrored = mirror.then(|| surface.mirrored_region(offsets, narrow(point), radius_m));
        if active.brush == Brush::Mask {
            self.sculpt_mask(active, &region, mirrored.as_deref(), if active.invert { -strength } else { strength });
            active.last = point;
            return;
        }
        let sign = if active.invert { -1.0 } else { 1.0 };
        let dab = match active.brush {
            Brush::Inflate => Dab::Inflate { amount_mm: sign * strength * radius_mm * INFLATE_STEP },
            Brush::Flatten => Dab::Flatten { strength: sign * strength * FLATTEN_STEP },
            Brush::Pinch => Dab::Pinch { strength: sign * strength * PINCH_STEP },
            _ => Dab::Smooth { strength },
        };
        self.sculpt_apply(active, &region, mirrored.as_deref(), dab);
        active.last = point;
    }

    pub fn sculpt_begin(&mut self, r: &Rect, px: f64, py: f64, invert: bool) -> bool {
        if !self.sculpt.on || self.sculpt.stroke.is_some() {
            return false;
        }
        let normal = from_view(self.state.cams[r.cam].matrices(r.w as f64 / r.h as f64).f);
        if self.sculpt.brush == Brush::Eye {
            let (o, d) = ray(&self.state, r, px, py);
            let Some(open) = self.sculpt.open.as_ref() else { return false };
            let off = |e: &Eye| {
                let to = sub(wide(eye_now(e, &open.offsets[e.part])), o);
                let across = sub(to, mul(d, dot(to, d) / dot(d, d)));
                dot(across, across).sqrt()
            };
            let Some((eye, _)) = open.eyes.iter().enumerate().map(|(i, e)| (i, off(e))).filter(|e| e.1 <= EYE_REACH_MM / 1000.0).min_by(|a, b| a.1.total_cmp(&b.1)) else { return false };
            let centre = wide(eye_now(&open.eyes[eye], &open.offsets[open.eyes[eye].part]));
            let denom = dot(d, normal);
            let press = if denom.abs() > 1e-9 { add(o, mul(d, dot(sub(centre, o), normal) / denom)) } else { centre };
            return self.sculpt_start_eye(eye, normal, press, invert);
        }
        let Some((triangle, point)) = self.sculpt_pick(r, px, py) else { return false };
        self.sculpt_start(triangle, point, normal, invert)
    }

    fn sculpt_start_eye(&mut self, eye: usize, normal: V3, press: V3, invert: bool) -> bool {
        let (fade_m, mirror) = (self.sculpt.radius_mm / 1000.0, self.sculpt.mirror);
        let Some(open) = self.sculpt.open.as_ref() else { return false };
        let Some(e) = open.eyes.get(eye) else { return false };
        let surface = &open.parts[open.skin].shaper.surface;
        let plane = surface.plane_x;
        let ball = |e: &Eye| {
            let side = (e.centre[0] - plane).abs();
            surface.faded(&e.zone, fade_m, |p| {
                let t = (((p[0] - plane).abs() - NOSE_KEEP * side) / ((NOSE_FULL - NOSE_KEEP) * side).max(1e-6)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            })
        };
        let across = surface.mirror_point(e.centre);
        let gap = |o: &Eye| (0..3).map(|a| (o.centre[a] - across[a]).powi(2)).sum::<f32>();
        let other = open.eyes.iter().enumerate().filter(|o| o.0 != eye).min_by(|a, b| gap(a.1).total_cmp(&gap(b.1))).map(|o| o.0).filter(|_| mirror);
        let anchor = wide(eye_now(e, &open.offsets[e.part]));
        let grab = Grab { region: ball(e), mirrored: other.map(|o| ball(&open.eyes[o])), anchor, normal, last: press };
        let eyes = std::iter::once((eye, false)).chain(other.map(|o| (o, true))).collect();
        self.sculpt.stroke = Some(Active { stroke: Stroke::default(), mask: Stroke::default(), followers: Vec::new(), eyes, brush: Brush::Eye, invert, grab: Some(grab), last: press });
        true
    }

    fn sculpt_start(&mut self, triangle: usize, point: V3, normal: V3, invert: bool) -> bool {
        let brush = self.sculpt.brush;
        let mut active = Active { stroke: Stroke::default(), mask: Stroke::default(), followers: Vec::new(), eyes: Vec::new(), brush, invert, grab: None, last: point };
        if brush == Brush::Grab {
            let radius_m = self.sculpt.radius_mm / 1000.0;
            let Some(open) = self.sculpt.open.as_ref() else { return false };
            let surface = &open.parts[open.skin].shaper.surface;
            let offsets = &open.offsets[open.skin];
            let region = surface.region(offsets, triangle, narrow(point), radius_m);
            let mirrored = self.sculpt.mirror.then(|| surface.mirrored_region(offsets, narrow(point), radius_m));
            active.grab = Some(Grab { region, mirrored, anchor: point, normal, last: point });
        } else {
            self.sculpt_dab_at(&mut active, triangle, point);
        }
        self.sculpt.stroke = Some(active);
        true
    }

    fn sculpt_grab_to(&mut self, active: &mut Active, at: V3) {
        let Some(mut g) = active.grab.take() else { return };
        let sign = if active.invert { -1.0 } else { 1.0 };
        let delta = mul(sub(at, g.last), sign * self.sculpt.strength as f64);
        if delta != [0.0; 3] {
            self.sculpt_apply(active, &g.region, g.mirrored.as_deref(), Dab::Grab { delta_m: narrow(delta) });
        }
        g.last = at;
        active.grab = Some(g);
    }

    fn sculpt_stroke_at(&mut self, vertex: usize, move_mm: V3, steps: u64, invert: bool) -> Result<bool, String> {
        let open = self.sculpt.open.as_ref().ok_or_else(|| tr("sculpt.no_source").to_string())?;
        let point = wide(*open.now.get(vertex).ok_or_else(|| format!("the skin has no vertex {vertex}"))?);
        let triangle = open.parts[open.skin].shaper.surface.triangles.iter().position(|t| t.contains(&(vertex as u32))).ok_or_else(|| format!("vertex {vertex} is in no triangle"))?;
        let started = if self.sculpt.brush == Brush::Eye {
            let gap = |e: &Eye| {
                let d = sub(wide(eye_now(e, &open.offsets[e.part])), point);
                dot(d, d)
            };
            let Some((eye, e)) = open.eyes.iter().enumerate().min_by(|a, b| gap(a.1).total_cmp(&gap(b.1))) else { return Err(tr("sculpt.no_eyeball").to_string()) };
            let centre = wide(eye_now(e, &open.offsets[e.part]));
            self.sculpt_start_eye(eye, [0.0, 0.0, 1.0], centre, invert)
        } else {
            self.sculpt_start(triangle, point, [0.0, 0.0, 1.0], invert)
        };
        if !started {
            return Ok(false);
        }
        for k in 1..=steps {
            let Some(mut active) = self.sculpt.stroke.take() else { break };
            if let Some(from) = active.grab.as_ref().map(|g| if active.eyes.is_empty() { point } else { g.anchor }) {
                self.sculpt_grab_to(&mut active, add(from, mul(move_mm, k as f64 / steps as f64 / 1000.0)));
            } else if k < steps {
                self.sculpt_dab_at(&mut active, triangle, point);
            }
            self.sculpt.stroke = Some(active);
        }
        Ok(true)
    }

    pub fn sculpt_to(&mut self, r: &Rect, px: f64, py: f64) {
        let Some(mut active) = self.sculpt.stroke.take() else { return };
        if let Some((anchor, normal)) = active.grab.as_ref().map(|g| (g.anchor, g.normal)) {
            let (o, d) = ray(&self.state, r, px, py);
            let denom = dot(d, normal);
            if denom.abs() > 1e-9 {
                self.sculpt_grab_to(&mut active, add(o, mul(d, dot(sub(anchor, o), normal) / denom)));
            }
        } else if let Some((triangle, point)) = self.sculpt_pick(r, px, py) {
            let moved = sub(point, active.last);
            if dot(moved, moved).sqrt() >= SPACING * self.sculpt.radius_mm as f64 / 1000.0 {
                self.sculpt_dab_at(&mut active, triangle, point);
            }
        }
        self.sculpt.stroke = Some(active);
    }

    pub fn sculpt_end(&mut self) -> usize {
        let Some(active) = self.sculpt.stroke.take() else { return 0 };
        let Some(open) = self.sculpt.open.as_ref() else { return 0 };
        let skin = open.skin;
        let step = active.stroke.finish(&open.offsets[skin]);
        let mask = active.mask.finish(&open.mask);
        let moved = step.vertices.len().max(mask.vertices.len());
        let mut steps = vec![(skin, step), (MASK_PART, mask)];
        steps.extend(active.followers.into_iter().map(|(part, s)| (part, s.finish(&open.offsets[part]))));
        steps.retain(|s| !s.1.is_empty());
        if !steps.is_empty() {
            let label = match active.brush {
                Brush::Grab => tr("sculpt.undo.grab"),
                Brush::Inflate => tr("sculpt.undo.inflate"),
                Brush::Smooth => tr("sculpt.undo.smooth"),
                Brush::Flatten => tr("sculpt.undo.flatten"),
                Brush::Pinch => tr("sculpt.undo.pinch"),
                Brush::Eye => tr("sculpt.undo.eye"),
                Brush::Mask => tr("sculpt.undo.mask"),
            }
            .to_string();
            self.sculpt_push(SculptStep { parts: steps, label });
        }
        moved
    }

    fn sculpt_push(&mut self, step: SculptStep) {
        self.sculpt.done.push(step);
        let over = self.sculpt.done.len().saturating_sub(LIMIT);
        self.sculpt.done.drain(..over);
        self.journal_push(Domain::Sculpt);
    }

    pub fn sculpt_step(&mut self, redo: bool) -> Option<String> {
        self.sculpt.stroke = None;
        let step = if redo { self.sculpt.undone.pop()? } else { self.sculpt.done.pop()? };
        let open = self.sculpt.open.as_mut()?;
        for (part, s) in &step.parts {
            let offsets = if *part == MASK_PART { &mut open.mask } else { open.offsets.get_mut(*part)? };
            if redo { s.redo(offsets) } else { s.undo(offsets) }
        }
        let touched: Vec<usize> = step.parts.iter().map(|p| p.0).collect();
        let label = step.label.clone();
        if redo { self.sculpt.done.push(step) } else { self.sculpt.undone.push(step) }
        for part in touched {
            if part == MASK_PART { self.sculpt_remask() } else { self.sculpt_move(part) }
        }
        Some(label)
    }

    fn sculpt_replace(&mut self, offsets: Vec<Vec<[f32; 3]>>, mask: Option<Vec<[f32; 3]>>, label: &str) -> usize {
        let Some(open) = self.sculpt.open.as_mut() else { return 0 };
        let mut steps: Vec<(usize, Step)> = open.offsets.iter().zip(&offsets).enumerate().map(|(i, (b, a))| (i, step_between(b, a))).filter(|s| !s.1.is_empty()).collect();
        let moved = steps.iter().map(|s| s.1.vertices.len()).sum();
        if let Some(step) = mask.as_ref().map(|m| step_between(&open.mask, m)).filter(|s| !s.is_empty()) {
            steps.push((MASK_PART, step));
        }
        if steps.is_empty() {
            return 0;
        }
        open.offsets = offsets;
        if let Some(m) = mask {
            open.mask = m;
        }
        let touched: Vec<usize> = steps.iter().map(|s| s.0).collect();
        self.sculpt.stroke = None;
        self.sculpt_push(SculptStep { parts: steps, label: label.to_string() });
        for part in touched {
            if part == MASK_PART { self.sculpt_remask() } else { self.sculpt_move(part) }
        }
        moved
    }

    pub fn sculpt_clear(&mut self) -> usize {
        let zero = self.sculpt.open.as_ref().map_or_else(Vec::new, |o| o.offsets.iter().map(|p| vec![[0.0; 3]; p.len()]).collect());
        self.sculpt_replace(zero, None, tr("sculpt.undo.clear"))
    }

    pub fn sculpt_load(&mut self, path: &str) -> Result<usize, String> {
        let open = self.sculpt.open.as_ref().ok_or_else(|| tr("sculpt.no_source").to_string())?;
        let (header, layer) = sculpt_file::load_layer(Path::new(path))?;
        if header.source != open.name || header.head_sha256 != open.head_sha256 {
            return Err(format!("{path} was made on source {:?} with head sha256 {}; the open source {:?} has {}", header.source, header.head_sha256, open.name, open.head_sha256));
        }
        if let Some((primitive, _)) = layer.parts.iter().find(|p| !open.parts.iter().any(|q| q.cards.is_none() && q.primitive == p.0)) {
            return Err(format!("{path}: the open source has no primitive {primitive}"));
        }
        let mut offsets = Vec::with_capacity(open.parts.len());
        for (p, current) in open.parts.iter().zip(&open.offsets) {
            if p.cards.is_some() {
                offsets.push(Vec::new());
                continue;
            }
            match layer.part(p.primitive) {
                Some(o) if o.len() == current.len() => offsets.push(o.clone()),
                Some(o) => return Err(format!("{path}: {} vertices for primitive {}, the source has {}", o.len(), p.primitive, current.len())),
                None => offsets.push(vec![[0.0; 3]; current.len()]),
            }
        }
        if let Some((key, _)) = layer.cards.iter().find(|c| !open.parts.iter().any(|q| q.cards.as_deref() == Some(c.0.as_str()))) {
            return Err(format!("{path}: the open source has no cards {key:?}"));
        }
        let surface = &open.parts[open.skin].shaper.surface;
        for (i, p) in open.parts.iter().enumerate() {
            if let (Some(key), Some(f)) = (&p.cards, &p.follower) {
                let carried = match layer.card(key) {
                    Some(own) if own.len() == f.vertices() => own.clone(),
                    Some(own) => return Err(format!("{path}: {} vertices for the cards {key:?}, the source has {}", own.len(), f.vertices())),
                    None => f.offsets(surface, &offsets[open.skin]),
                };
                offsets[i] = carried;
            }
        }
        let weld = &open.parts[open.skin].shaper.surface;
        if !layer.mask.is_empty() && layer.mask.len() != weld.rest.len() {
            return Err(format!("{path}: the mask has {} values, the skin has {} vertices", layer.mask.len(), weld.rest.len()));
        }
        let mask = (0..weld.welded() as u32).map(|id| [if layer.mask.is_empty() { 0.0 } else { layer.mask[weld.members(id)[0] as usize] }, 0.0, 0.0]).collect();
        Ok(self.sculpt_replace(offsets, Some(mask), tr("sculpt.undo.load")))
    }

    pub fn sculpt_save(&self, path: &str) -> Result<Value, String> {
        let open = self.sculpt.open.as_ref().ok_or_else(|| tr("sculpt.no_source").to_string())?;
        let header = sculpt_file::save_layer(Path::new(path), &open.name, &open.head_sha256, &open.layer())?;
        Ok(json!({"saved": path, "blob": header.blob, "blob_sha256": header.blob_sha256}))
    }

    pub fn sculpt_export(&self, path: &str) -> Result<Value, String> {
        let open = self.sculpt.open.as_ref().ok_or_else(|| tr("sculpt.no_source").to_string())?;
        let layer = open.layer();
        let bytes = apply_layer(&open.source.head, &layer)?;
        std::fs::write(path, &bytes).map_err(|e| format!("{path}: {e}"))?;
        let mut cards = Vec::new();
        for (key, glb, _) in apply_cards(&open.source, &layer)? {
            let beside = cards_path(Path::new(path), &key);
            std::fs::write(&beside, &glb).map_err(|e| format!("{}: {e}", beside.display()))?;
            cards.push(json!({"cards": key, "exported": beside.to_string_lossy(), "sha256": sha256_hex(&glb)}));
        }
        Ok(json!({"exported": path, "sha256": sha256_hex(&bytes), "bytes": bytes.len(), "cards": cards}))
    }

    pub fn sculpt_summary(&self) -> Value {
        let s = &self.sculpt;
        let Some(open) = &s.open else { return json!({"open": false}) };
        let length = |o: &[f32; 3]| ((o[0] as f64).powi(2) + (o[1] as f64).powi(2) + (o[2] as f64).powi(2)).sqrt();
        let parts: Vec<Value> = open
            .parts
            .iter()
            .zip(&open.offsets)
            .map(|(p, o)| {
                json!({"primitive": p.primitive, "role": p.role, "cards": p.cards, "vertices": o.len(), "moved_vertices": o.iter().filter(|x| **x != [0.0; 3]).count(),
                       "largest_offset_mm": o.iter().map(length).fold(0.0, f64::max), "textured": p.material.is_some(), "hidden": p.hidden,
                       "follows": p.follower.as_ref().map(|f| json!({"pieces": f.pieces, "farthest_mm": f.farthest_m * 1000.0})),
                       "shown": self.extras.iter().any(|e| e.id == p.id && e.visible)})
            })
            .collect();
        let stretched = open.stretched();
        json!({"open": true, "source": open.name, "head_sha256": open.head_sha256, "skin": open.parts[open.skin].primitive, "parts": parts, "digest": open.digest(),
               "eyes": open.eyes.iter().map(|e| json!({"primitive": open.parts[e.part].primitive, "radius_mm": e.radius as f64 * 1000.0, "centre": eye_now(e, &open.offsets[e.part])})).collect::<Vec<_>>(),
               "maps_waiting": open.maps_waiting, "map_problems": open.map_problems, "plane_x_mm": open.plane_x() as f64 * 1000.0,
               "mask": {"locked_vertices": open.mask.iter().filter(|m| m[0] > 0.0).count(), "sum": open.mask.iter().map(|m| m[0] as f64).sum::<f64>()},
               "rim": {"vertices": open.rim.len(), "locked": s.lock_rim, "held_vertices": open.rim_free.iter().filter(|f| **f < 1.0).count()},
               "stretch": {"largest": stretched.largest, "smallest": stretched.smallest, "over": stretched.over, "note_from": STRETCH_NOTE},
               "view": format!("{:?}", open.shown.0).to_lowercase(), "stretch_view": s.stretch_view,
               "on": s.on, "brush": s.brush.name(), "radius_mm": s.radius_mm, "strength": s.strength, "mirror": s.mirror,
               "undo": s.done.len(), "redo": s.undone.len(), "dabs": s.dabs, "last_dab_ms": s.last_dab_ms, "worst_dab_ms": s.worst_dab_ms})
    }

    pub fn sculpt_script(&mut self, step: &Value, width: u32, height: u32) -> Result<Value, String> {
        let text = |k: &str| step.get(k).and_then(Value::as_str).map(str::to_string);
        let num = |k: &str| step.get(k).and_then(Value::as_f64);
        let flag = |k: &str| step.get(k).and_then(Value::as_bool);
        let pair = |k: &str| step.get(k).and_then(Value::as_array).filter(|a| a.len() == 2).map(|a| (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)));
        let rect = viewer::rects(self.state.layout, width, height).into_iter().find(|r| r.slot == self.state.active).ok_or("no viewport rect")?;
        let mut out = json!({});
        match text("do").as_deref().unwrap_or("summary") {
            "open" => {
                let name = text("source").ok_or("sculpt open needs source")?;
                self.sculpt_open(&name, text("sources").as_deref().map(Path::new))?;
                if flag("maps") != Some(false) {
                    self.sculpt_wait_maps(num("seconds").unwrap_or(120.0))?;
                }
            }
            "close" => self.sculpt_close(),
            "brush" => {
                if let Some(k) = text("kind") {
                    self.sculpt.brush = Brush::parse(&k).ok_or_else(|| format!("no brush {k}; brushes: grab, inflate, smooth, flatten, pinch, eye, mask"))?;
                }
                if let Some(r) = num("radius_mm") {
                    self.sculpt.radius_mm = (r as f32).clamp(0.5, 200.0);
                }
                if let Some(s) = num("strength") {
                    self.sculpt.strength = (s as f32).clamp(0.0, 1.0);
                }
                if let Some(m) = flag("mirror") {
                    self.sculpt.mirror = m;
                }
                if let Some(l) = flag("lock_rim") {
                    self.sculpt.lock_rim = l;
                }
                if let Some(v) = flag("stretch_view") {
                    self.sculpt.stretch_view = v;
                }
                if let Some(on) = flag("on") {
                    self.sculpt.on = on;
                }
            }
            "pick" => {
                let (x, y) = pair("at").ok_or("sculpt pick needs at: [x, y]")?;
                out = match self.sculpt_pick(&rect, x, y) {
                    Some((triangle, point)) => json!({"hit": true, "triangle": triangle, "point_mm": point.map(|c| c * 1000.0)}),
                    None => json!({"hit": false}),
                };
            }
            "stroke" => {
                let steps = step.get("steps").and_then(Value::as_u64).unwrap_or(8).max(1);
                let invert = flag("invert") == Some(true);
                let was_on = std::mem::replace(&mut self.sculpt.on, true);
                let (dabs, worst) = (self.sculpt.dabs, std::mem::replace(&mut self.sculpt.worst_dab_ms, 0.0));
                let t = Instant::now();
                let began = match step.get("vertex").and_then(Value::as_u64) {
                    Some(vertex) => {
                        let m = step.get("move_mm").and_then(Value::as_array).filter(|a| a.len() == 3).map_or([0.0; 3], |a| [0, 1, 2].map(|k| a[k].as_f64().unwrap_or(0.0)));
                        let began = self.sculpt_stroke_at(vertex as usize, m, steps, invert);
                        if began.is_err() {
                            self.sculpt.on = was_on;
                        }
                        began?
                    }
                    None => {
                        let (from, to) = (pair("from").ok_or("sculpt stroke needs vertex, or from: [x, y] and to: [x, y]")?, pair("to").ok_or("sculpt stroke needs to: [x, y]")?);
                        let began = self.sculpt_begin(&rect, from.0, from.1, invert);
                        if began {
                            for k in 1..=steps {
                                let f = k as f64 / steps as f64;
                                self.sculpt_to(&rect, from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
                            }
                        }
                        began
                    }
                };
                let moved = self.sculpt_end();
                self.sculpt.on = was_on;
                out = json!({"began": began, "moved_vertices": moved, "dabs": self.sculpt.dabs - dabs, "worst_dab_ms": self.sculpt.worst_dab_ms, "stroke_ms": t.elapsed().as_secs_f64() * 1000.0});
                self.sculpt.worst_dab_ms = self.sculpt.worst_dab_ms.max(worst);
            }
            "clear" => out = json!({"moved_vertices": self.sculpt_clear()}),
            "mask_clear" => out = json!({"changed_vertices": self.sculpt_mask_clear()}),
            "load" => out = json!({"moved_vertices": self.sculpt_load(&text("path").ok_or("sculpt load needs path")?)?}),
            "save" => out = self.sculpt_save(&text("path").ok_or("sculpt save needs path")?)?,
            "export" => out = self.sculpt_export(&text("path").ok_or("sculpt export needs path")?)?,
            "summary" => {}
            other => return Err(format!("unknown sculpt step {other}; steps: open, close, brush, pick, stroke, clear, mask_clear, load, save, export, summary")),
        }
        self.sculpt_sync_view();
        out["sculpt"] = self.sculpt_summary();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_is_halved_until_it_fits_and_a_step_between_two_states_undoes() {
        let rgba: Vec<u8> = (0..8192 * 2 * 4).map(|i| (i % 251) as u8).collect();
        let (w, h, px) = shrink(8192, 2, rgba);
        assert_eq!((w, h, px.len()), (4096, 1, 4096 * 4));
        let (w, h, _) = shrink(4096, 4096, vec![7; 4096 * 4096 * 4]);
        assert_eq!((w, h), (2048, 2048));
        let (before, after) = (vec![[0.0f32; 3], [1.0, 0.0, 0.0], [0.0; 3]], vec![[0.0f32; 3], [1.0, 2.0, 0.0], [0.5, 0.0, 0.0]]);
        let step = step_between(&before, &after);
        assert_eq!(step.vertices, vec![1, 2]);
        let mut now = after.clone();
        step.undo(&mut now);
        assert_eq!(now, before);
        step.redo(&mut now);
        assert_eq!(now, after);
        assert_eq!(Brush::parse("smooth"), Some(Brush::Smooth));
        assert_eq!(Brush::parse("pinch"), Some(Brush::Pinch));
        assert_eq!(Brush::parse("flatten"), Some(Brush::Flatten));
        assert_eq!(Brush::parse("twist"), None);
        assert_eq!(Brush::parse("mask"), Some(Brush::Mask));
        let r = ramp(&STRETCH_RAMP);
        assert_eq!((r.width, r.height, r.rgba.len()), (256, 4, 4096));
        assert_eq!((&r.rgba[..4], &r.rgba[255 * 4..256 * 4]), (&[38u8, 84, 204, 255][..], &[214u8, 40, 40, 255][..]));
    }
}
