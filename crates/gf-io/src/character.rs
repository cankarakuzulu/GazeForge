use std::collections::BTreeMap;
use std::path::Path;

use gf_core::catalog::{BlobStore, CatalogManifest, PackManifest};
use gf_core::character::{MacroSpec, ResidualRef, Spec};
use gf_core::eyerig::{self, MacroTrace, PlacedEye};
use gf_core::hash;
use gf_geom::lids::Eye;
use gf_core::head::{self, HeadOnly};
use gf_core::macros::{MacroDefinition, Mode};
use gf_core::residual;
use serde_json::{Value, json};

use crate::dense::Dense;
use crate::store::Store;

pub struct MacroSource {
    pub definition: MacroDefinition,
    pub reference: String,
}

pub fn read_macro_definition(path: &Path) -> Result<MacroSource, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let definition = MacroDefinition::from_json(&value).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(MacroSource { definition, reference: hash::reference(&hash::sha256_hex(&bytes)) })
}

pub fn read_spec(path: &Path) -> Result<Spec, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_spec(path: &Path, spec: &Spec) -> Result<String, String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, spec.canonical_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(spec.revision())
}

pub struct Resolved {
    pub pack: PackManifest,
    pub dense: Dense,
    pub catalog: CatalogManifest,
}

pub fn problems(store: &Store, spec: &Spec, macro_source: Option<&MacroSource>) -> (Vec<String>, Option<Resolved>) {
    let mut out = spec.problems();
    if !out.is_empty() {
        return (out, None);
    }
    let (pack, dense) = match store.load_pack(&spec.base.pack) {
        Ok(p) => p,
        Err(e) => return (vec![format!("base.pack: {e}")], None),
    };
    let catalog = match store.load_catalog(&spec.base.catalog) {
        Ok(c) => c,
        Err(e) => return (vec![format!("base.catalog: {e}")], None),
    };
    if catalog.pack != spec.base.pack {
        out.push(format!("base.catalog was imported for pack {}, the spec names {}", catalog.pack, spec.base.pack));
    }
    if let Some(game) = &spec.base.game_base {
        match store.load_game(game) {
            Ok((g, _)) if g.pack != spec.base.pack => out.push(format!("base.game_base belongs to pack {}", g.pack)),
            Ok(_) => {}
            Err(e) => out.push(format!("base.game_base: {e}")),
        }
    }
    for id in spec.weights.keys() {
        if !catalog.targets.contains_key(id) {
            out.push(format!("weight {id} is not a target of the catalog"));
        }
    }
    if let Some(m) = &spec.macros {
        if pack.macro_base.is_none() || pack.head_only.is_none() {
            out.push("macros need a pack with a macro_base and head_only settings".into());
        }
        match macro_source {
            None => out.push("the spec has macros: pass the macro definition file (--macro)".into()),
            Some(source) if source.reference != m.definition => {
                out.push(format!("macros.definition is {}, the file given hashes to {}", m.definition, source.reference))
            }
            Some(_) => {}
        }
    }
    if let Some(r) = spec.eyeballs.as_ref().filter(|e| e.follows()).and_then(|e| e.rig.as_ref()) {
        match store.load_eyerig(r) {
            Ok(rig) if rig.catalog != spec.base.catalog => out.push(format!("eyeballs.rig {r} belongs to catalog {}, not to base.catalog", rig.catalog)),
            Ok(_) => {}
            Err(e) => out.push(format!("eyeballs.rig: {e}")),
        }
    }
    if let Some(r) = &spec.residual {
        if r.vertices != pack.vertices {
            out.push(format!("residual has {} vertices, the pack {}", r.vertices, pack.vertices));
        }
        match hash::parse_reference(&r.blob).and_then(|hex| store.get(&hex)) {
            Ok(bytes) if bytes.len() != r.bytes => out.push(format!("residual blob is {} bytes, the spec says {}", bytes.len(), r.bytes)),
            Ok(_) => {}
            Err(e) => out.push(format!("residual.blob: {e}")),
        }
    }
    (out, Some(Resolved { pack, dense, catalog }))
}

pub type Pin = (MacroTrace, HeadOnly);
pub type Traced = (Vec<[f64; 3]>, Value, Option<Pin>);
pub type TracedWithBase = (Vec<[f64; 3]>, Vec<[f64; 3]>, Value, Option<Pin>);

pub fn parametric(store: &Store, resolved: &Resolved, spec: &Spec, macro_source: Option<&MacroSource>) -> Result<(Vec<[f64; 3]>, Value), String> {
    parametric_traced(store, resolved, spec, macro_source).map(|(p, r, _)| (p, r))
}

pub fn parametric_traced(store: &Store, resolved: &Resolved, spec: &Spec, macro_source: Option<&MacroSource>) -> Result<Traced, String> {
    let spec = spec.canonical();
    let mut pin = None;
    let mut loaded = Vec::new();
    for (id, w) in spec.head_weights(|n| resolved.catalog.targets.contains_key(n)) {
        loaded.push((w, store.load_target(&resolved.catalog, &id)?));
    }
    let terms: Vec<(f64, &gf_core::catalog::SparseTarget)> = loaded.iter().map(|(w, t)| (*w, t)).collect();
    let mut layers: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut report = json!({"targets": terms.len()});
    if let Some(m) = &spec.macros {
        let source = macro_source.ok_or("the spec has macros: pass the macro definition file")?;
        let base_sliders = resolved.pack.macro_base.as_ref().ok_or("the pack has no macro_base")?;
        let settings = resolved.pack.head_only.as_ref().ok_or("the pack has no head_only settings")?;
        let mode = Mode::parse(&m.mode)?;
        let on_head = |n: &str| resolved.catalog.targets.contains_key(n);
        let changes = head::weight_changes(&source.definition, mode, &m.sliders, base_sliders, &on_head)?;
        let mut raw = vec![[0.0f64; 3]; resolved.dense.positions.len()];
        for (id, dw) in &changes {
            store.load_target(&resolved.catalog, id)?.add_scaled(*dw, &mut raw);
        }
        let boundary = gf_geom::open_boundary(&resolved.dense.triangles);
        let frame = HeadOnly::new(&resolved.dense.positions, &boundary, settings.pin_top_m)?;
        let follows_body = spec.body.is_some();
        let (mut pinned, coef) = if follows_body { frame.strip(&raw) } else { frame.strip_and_pin(&raw) };
        frame.add_head_scale(m.head_scale, &mut pinned)?;
        report["macros"] = json!({"mode": mode.name(), "targets_changed": changes.len(), "similarity_stripped": coef,
                                  "seam_top_m": frame.seam_top, "pin_top_m": frame.pin_top, "head_scale": m.head_scale,
                                  "seam": if follows_body { "follows the body: the macros' shape is kept down to the seam (similarity stripped, not pinned)" } else { "pinned: the seam keeps the base's shape" }});
        layers.push(pinned);
        pin = Some((MacroTrace { changes, coef, head_scale: m.head_scale }, frame));
    }
    let refs: Vec<&[[f64; 3]]> = layers.iter().map(|l| l.as_slice()).collect();
    Ok((gf_core::character::evaluate_dense(&resolved.dense.positions, &terms, &refs)?, report, pin))
}

pub fn evaluate(store: &Store, spec: &Spec, macro_source: Option<&MacroSource>) -> Result<(Vec<[f64; 3]>, Value), String> {
    evaluate_with_base(store, spec, macro_source).map(|(positions, _, report)| (positions, report))
}

pub type Evaluated = (Vec<[f64; 3]>, Vec<[f64; 3]>, Value);

pub fn evaluate_with_base(store: &Store, spec: &Spec, macro_source: Option<&MacroSource>) -> Result<Evaluated, String> {
    evaluate_traced(store, spec, macro_source).map(|(dense, base, report, _)| (dense, base, report))
}

pub const MODEL_GAZE: [f64; 3] = [0.0, -1.0, 0.0];

pub fn model_eyes(store: &Store, spec: &Spec) -> Result<Option<Vec<Eye>>, String> {
    match spec.eyeballs.as_ref() {
        Some(eb) => model_eyes_for(store, &spec.base.catalog, eb),
        None => Ok(None),
    }
}

pub fn model_eyes_for(store: &Store, catalog: &str, eb: &gf_core::eyerig::EyeballSpec) -> Result<Option<Vec<Eye>>, String> {
    Ok(model_eyes_seated(store, catalog, eb)?.map(|(eyes, _)| eyes))
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct SeatReport {
    pub side: &'static str,
    pub offset_mm: [f64; 3],
    pub applied: bool,
    pub interior_vertices: usize,
}

type Interiors = std::collections::HashMap<String, std::sync::Arc<Vec<bool>>>;
static INTERIORS: std::sync::OnceLock<std::sync::Mutex<Interiors>> = std::sync::OnceLock::new();

fn interiors(store: &Store, rig: &gf_core::eyerig::EyeRigManifest) -> Result<Option<gf_core::eyerig::Sides<std::sync::Arc<Vec<bool>>>>, String> {
    let Some(seat) = &rig.seat else { return Ok(None) };
    let key = |s: &gf_core::eyerig::SeatSide| format!("{}|{}|{}", store.root.display(), s.interior.blob, seat.vertices);
    let cache = INTERIORS.get_or_init(Default::default);
    if let Ok(held) = cache.lock()
        && let (Some(l), Some(r)) = (held.get(&key(&seat.left)), held.get(&key(&seat.right)))
    {
        return Ok(Some(gf_core::eyerig::Sides { left: l.clone(), right: r.clone() }));
    }
    let loaded = store.load_eye_interior(rig)?.expect("a rig with a seat has interiors");
    if let Ok(mut held) = cache.lock() {
        if held.len() > 8 {
            held.clear();
        }
        held.insert(key(&seat.left), loaded.left.clone());
        held.insert(key(&seat.right), loaded.right.clone());
    }
    Ok(Some(loaded))
}

pub type SeatedEyes = (Vec<Eye>, Vec<SeatReport>);

pub fn model_eyes_seated(store: &Store, catalog: &str, eb: &gf_core::eyerig::EyeballSpec) -> Result<Option<SeatedEyes>, String> {
    let eb = eb.canonical();
    let Some(choice) = eb.model.as_ref() else { return Ok(None) };
    let rig_ref = eb.rig.as_deref().ok_or("eyeballs.model needs eyeballs.rig")?;
    let rig = store.load_eyerig(rig_ref)?;
    if rig.catalog != catalog {
        return Err(format!("eye rig {rig_ref} belongs to catalog {}, not {catalog}", rig.catalog));
    }
    let model = gf_core::eye_inventory::model(&choice.id).ok_or_else(|| format!("eye model {:?} is not in the inventory", choice.id))?;
    let shape = gf_geom::eyeball::EyeballShape { radius_mm: choice.radius_mm, ..model.shape };
    let mesh = shape.mesh()?;
    let inside = interiors(store, &rig)?;
    let mut eyes = Vec::new();
    let mut report = Vec::new();
    for (k, helper) in [&rig.helpers.left, &rig.helpers.right].into_iter().enumerate() {
        let mut centre = eyerig::helper_centre(helper);
        if let Some(seat) = &rig.seat {
            let offset_mm = seat.offset_mm(&rig, k == 0, MODEL_GAZE, choice.radius_mm);
            if eb.seat {
                let frame = eyerig::eye_frame(centre, MODEL_GAZE);
                centre = [0, 1, 2].map(|c| centre[c] + (offset_mm[0] * frame.out[c] + offset_mm[1] * frame.up[c] + offset_mm[2] * frame.forward[c]) / 1000.0);
            }
            let interior_vertices = if k == 0 { seat.left.interior.count } else { seat.right.interior.count };
            report.push(SeatReport { side: if k == 0 { "left" } else { "right" }, offset_mm, applied: eb.seat, interior_vertices });
        }
        let placed = mesh.placed(centre, MODEL_GAZE)?;
        let mask = inside.as_ref().map(|s| if k == 0 { s.left.clone() } else { s.right.clone() });
        eyes.push(gf_geom::lids::eye_from_mesh(centre, choice.radius_mm / 1000.0, MODEL_GAZE, &placed)?.with_interior(mask));
    }
    Ok(Some((eyes, report)))
}

pub const LID_FRONT_DEG: f64 = 90.0;
pub const LID_SMOOTH: usize = 8;

pub fn lid_settings(spec: &Spec, eyes: &[Eye]) -> Option<gf_geom::lids::CollideSettings> {
    let eb = spec.eyeballs.as_ref()?.canonical();
    if eyes.is_empty() || eyes.iter().any(|e| e.interior.is_none()) {
        return None;
    }
    Some(gf_geom::lids::CollideSettings { clearance: eb.lid_clearance_mm / 1000.0, front_deg: LID_FRONT_DEG, smooth_iterations: LID_SMOOTH })
}

pub fn clear_lids(spec: &Spec, dense: &mut [[f64; 3]], triangles: &[[u32; 3]], eyes: &[Eye]) -> Option<gf_geom::lids::CollideStats> {
    let settings = lid_settings(spec, eyes)?;
    let (moved, stats) = gf_geom::lids::collide_dense(dense, triangles, eyes, &settings);
    dense.copy_from_slice(&moved);
    Some(stats)
}

pub const EYE_GROUPS: [&[&str]; 5] = [&["eyeSquint", "cheekSquint"], &["cheekSquint", "mouthSmile"], &["eyeSquint", "mouthSmile"], &["eyeLookIn", "eyeLookUp"], &["eyeSquint", "cheekSquint", "mouthSmile"]];
pub const PAIR_ROUNDS: usize = 4;

pub fn default_eye_groups(names: &[String]) -> Vec<Vec<usize>> {
    let at = |n: String| names.iter().position(|m| *m == n);
    let mut out = Vec::new();
    for side in ["Left", "Right"] {
        for group in EYE_GROUPS {
            let found: Option<Vec<usize>> = group.iter().map(|g| at(format!("{g}{side}"))).collect();
            if let Some(found) = found {
                out.push(found);
            }
        }
    }
    out
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct PairFold {
    pub group: Vec<usize>,
    pub inside_before: usize,
    pub deepest_before_mm: f64,
    pub inside_after: usize,
    pub deepest_after_mm: f64,
    pub folded_vertices: usize,
    pub rounds: usize,
}

pub fn inside_eyes(points: &[[f64; 3]], eyes: &[Eye], front_deg: f64) -> (usize, f64) {
    let (mut count, mut deepest) = (0usize, 0.0f64);
    for (i, p) in points.iter().enumerate() {
        for e in eyes {
            if e.rule(Some(i)) == gf_geom::lids::Rule::Skip {
                continue;
            }
            let o = [0, 1, 2].map(|k| p[k] - e.centre[k]);
            let d = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
            if d < 0.5 * e.radius || d > 1.3 * e.radius {
                continue;
            }
            let dir = o.map(|x| x / d);
            if e.polar_deg(dir) > front_deg {
                continue;
            }
            if let Some(s) = e.surface(dir)
                && s - d > 1e-6
            {
                count += 1;
                deepest = deepest.max((s - d) * 1000.0);
            }
        }
    }
    (count, deepest)
}

fn sum_state(neutral: &[[f64; 3]], states: &[Vec<[f64; 3]>], group: &[usize]) -> Vec<[f64; 3]> {
    let mut out = neutral.to_vec();
    for &g in group {
        for ((o, s), n) in out.iter_mut().zip(&states[g]).zip(neutral) {
            for k in 0..3 {
                o[k] += s[k] - n[k];
            }
        }
    }
    out
}

pub fn fold_groups(
    neutral: &[[f64; 3]],
    states: &mut [Vec<[f64; 3]>],
    groups: &[Vec<usize>],
    triangles: &[[u32; 3]],
    eyes: &[Eye],
    settings: &gf_geom::lids::CollideSettings,
) -> Vec<PairFold> {
    let mut report: Vec<PairFold> = groups.iter().map(|g| PairFold { group: g.clone(), ..Default::default() }).collect();
    let mut touched: Vec<std::collections::BTreeSet<u32>> = vec![Default::default(); groups.len()];
    for round in 0..PAIR_ROUNDS {
        let mut fold: Vec<std::collections::HashMap<u32, [f64; 3]>> = vec![Default::default(); states.len()];
        let mut any = false;
        for (p, group) in groups.iter().enumerate() {
            let sum = sum_state(neutral, states, group);
            let (cleared, stats) = gf_geom::lids::collide_dense(&sum, triangles, eyes, settings);
            if round == 0 {
                (report[p].inside_before, report[p].deepest_before_mm) = inside_eyes(&sum, eyes, settings.front_deg);
            }
            if stats.pushed == 0 {
                continue;
            }
            report[p].rounds = round + 1;
            any = true;
            let share = 1.0 / group.len() as f64;
            for (v, (c, s)) in cleared.iter().zip(&sum).enumerate() {
                let part = [0, 1, 2].map(|k| share * (c[k] - s[k]));
                if part == [0.0; 3] {
                    continue;
                }
                touched[p].insert(v as u32);
                let size = |d: &[f64; 3]| d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                for &member in group {
                    let slot = fold[member].entry(v as u32).or_insert([0.0; 3]);
                    if size(&part) > size(slot) {
                        *slot = part;
                    }
                }
            }
        }
        if !any {
            break;
        }
        for (s, f) in fold.iter().enumerate() {
            for (&v, d) in f {
                for k in 0..3 {
                    states[s][v as usize][k] += d[k];
                }
            }
        }
    }
    for (p, group) in groups.iter().enumerate() {
        let sum = sum_state(neutral, states, group);
        (report[p].inside_after, report[p].deepest_after_mm) = inside_eyes(&sum, eyes, settings.front_deg);
        report[p].folded_vertices = touched[p].len();
    }
    report
}

pub fn place_eyes(store: &Store, spec: &Spec, pin: Option<&Pin>, eyes: Vec<Eye>) -> Result<(Vec<Eye>, Option<Vec<PlacedEye>>), String> {
    let spec = spec.canonical();
    let Some(eb) = spec.eyeballs.as_ref() else {
        return Ok((eyes, None));
    };
    let rig = match (eb.follows(), eb.rig.as_deref()) {
        (true, Some(r)) => {
            let rig = store.load_eyerig(r)?;
            if rig.catalog != spec.base.catalog {
                return Err(format!("eye rig {r} belongs to catalog {}, not {}", rig.catalog, spec.base.catalog));
            }
            Some(rig)
        }
        _ => None,
    };
    let catalog = store.load_catalog(&spec.base.catalog)?;
    let weights = spec.head_weights(|n| catalog.targets.contains_key(n));
    let (placed, report) = eyerig::place_eyes(eb, rig.as_ref(), &weights, pin.map(|(t, h)| (t, h)), &eyes)?;
    Ok((placed, Some(report)))
}

pub fn evaluate_traced(store: &Store, spec: &Spec, macro_source: Option<&MacroSource>) -> Result<TracedWithBase, String> {
    let (problems, resolved) = problems(store, spec, macro_source);
    if !problems.is_empty() {
        return Err(format!("the spec does not validate: {}", problems.join("; ")));
    }
    let resolved = resolved.expect("validated specs resolve");
    let (mut dense, mut report, pin) = parametric_traced(store, &resolved, spec, macro_source)?;
    if let Some(r) = &spec.residual {
        let (values, _) = residual::decode(&store.get_ref(&r.blob)?)?;
        if values.len() != dense.len() {
            return Err(format!("residual has {} vertices, the pack {}", values.len(), dense.len()));
        }
        for (p, d) in dense.iter_mut().zip(&values) {
            for k in 0..3 {
                p[k] += d[k];
            }
        }
        report["residual"] = json!({"vertices": values.len(), "bytes": r.bytes});
    }
    Ok((dense, resolved.dense.positions, report, pin))
}

pub fn capture_residual(store: &Store, parametric: &[[f64; 3]], target: &[[f64; 3]], quantum_m: f64) -> Result<(ResidualRef, Value), String> {
    if parametric.len() != target.len() {
        return Err(format!("the residual source has {} vertices, the pack {}", target.len(), parametric.len()));
    }
    let r: Vec<[f64; 3]> = target.iter().zip(parametric).map(|(t, p)| [t[0] - p[0], t[1] - p[1], t[2] - p[2]]).collect();
    let encoded = residual::encode(&r, quantum_m)?;
    let (back, _) = residual::decode(&encoded.bytes)?;
    let norm = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let lengths: Vec<f64> = r.iter().map(|&v| norm(v)).collect();
    let rms = (lengths.iter().map(|l| l * l).sum::<f64>() / lengths.len().max(1) as f64).sqrt();
    let max = lengths.iter().copied().fold(0.0, f64::max);
    let codec_error = r.iter().zip(&back).map(|(a, b)| norm([a[0] - b[0], a[1] - b[1], a[2] - b[2]])).fold(0.0, f64::max);
    let blob = hash::reference(&store.put(&encoded.bytes)?);
    let reference = ResidualRef {
        blob,
        encoding: residual::ENCODING.into(),
        quantum_mm: quantum_m * 1000.0,
        vertices: r.len(),
        bytes: encoded.bytes.len(),
        rms_mm: rms * 1000.0,
        max_mm: max * 1000.0,
    };
    let report = json!({"raw_bytes": encoded.raw_bytes, "bytes": encoded.bytes.len(), "max_axis_error_mm": encoded.max_error_m * 1000.0,
                        "max_error_mm": codec_error * 1000.0, "rms_mm": rms * 1000.0, "max_mm": max * 1000.0});
    Ok((reference, report))
}

pub fn macro_spec(source: &MacroSource, mode: &str, given: &BTreeMap<String, f64>, base: &BTreeMap<String, f64>, head_scale: f64) -> MacroSpec {
    let mut sliders = base.clone();
    for (k, v) in given {
        sliders.insert(k.clone(), *v);
    }
    MacroSpec { mode: mode.to_string(), sliders, head_scale, definition: source.reference.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eye() -> Eye {
        let mesh = gf_geom::eyeball::EyeballShape::default().mesh().unwrap().placed([0.0; 3], [0.0, -1.0, 0.0]).unwrap();
        gf_geom::lids::eye_from_mesh([0.0; 3], 0.012, [0.0, -1.0, 0.0], &mesh).unwrap().with_interior(Some(std::sync::Arc::new(vec![false; 4])))
    }

    #[test]
    fn folding_a_pairs_correction_into_its_shapes_keeps_the_sum_and_each_shape_out_of_the_eye() {
        let e = eye();
        let d = |p: [f64; 3]| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        let apex = e.surface([0.0, -1.0, 0.0]).unwrap();
        let neutral = vec![[0.0, -(apex + 0.0012), 0.0], [0.002, -(apex + 0.0012), 0.0], [0.0, -(apex + 0.0012), 0.002], [0.003, -(apex + 0.003), 0.003]];
        let triangles = vec![[0, 1, 2], [1, 3, 2]];
        let settings = gf_geom::lids::CollideSettings { clearance: 0.0, front_deg: 90.0, smooth_iterations: 0 };
        let back = |s: f64| neutral.iter().enumerate().map(|(k, p)| if k < 3 { [p[0], p[1] + s, p[2]] } else { *p }).collect::<Vec<_>>();
        let mut states = vec![back(0.0008), back(0.0008)];
        let surface = |p: [f64; 3]| e.surface([p[0] / d(p), p[1] / d(p), p[2] / d(p)]).unwrap();
        for s in &states {
            assert!(s[..3].iter().all(|&p| d(p) > surface(p)), "each shape alone stays out of the eye");
        }
        let sum = sum_state(&neutral, &states, &[0, 1]);
        assert!(sum[..3].iter().any(|&p| d(p) < surface(p)), "the shapes together reach into it: the case the folding is for");
        let report = fold_groups(&neutral, &mut states, &[vec![0, 1]], &triangles, std::slice::from_ref(&e), &settings);
        assert!(report[0].inside_before > 0 && report[0].inside_after == 0, "{report:?}");
        let sum = sum_state(&neutral, &states, &[0, 1]);
        assert!(sum.iter().all(|&p| d(p) >= surface(p) - 1e-9), "the sum is out after folding");
        for s in &states {
            assert!(s.iter().all(|&p| d(p) >= surface(p) - 1e-9), "and so is each shape");
        }
        assert_eq!(states[0][3], neutral[3], "a vertex no pair pushes keeps its place");
    }

    #[test]
    fn the_default_pairs_are_found_by_name_on_each_side() {
        let names: Vec<String> = ["eyeSquintLeft", "cheekSquintLeft", "mouthSmileLeft", "eyeSquintRight", "cheekSquintRight", "jawOpen"].iter().map(|s| s.to_string()).collect();
        assert_eq!(default_eye_groups(&names), vec![vec![0, 1], vec![1, 2], vec![0, 2], vec![0, 1, 2], vec![3, 4]]);
    }
}
