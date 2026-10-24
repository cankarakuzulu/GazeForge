use std::collections::BTreeMap;
use std::path::Path;

use gf_io::character as ch;
use serde_json::{Value, json};

use super::{Options, need, number, only};

pub mod apron;
pub mod cloth;
pub mod drape;
pub mod fabric;
pub mod figure;
pub mod headscarf;
pub mod parts;
pub mod shawl;
pub mod strap;
#[cfg(test)]
mod tests;

pub const KINDS: [&str; 4] = ["headscarf", "shawl", "apron", "strap"];
const AVOID_BONES: &[&str] = &["lowerarm", "hand", "thumb", "index", "middle", "ring", "pinky"];
const PUSH_OUT_M: f64 = 0.002;
pub const INSIDE_LIMIT_M: f64 = 0.001;
const STAGES: u64 = 4;

pub fn default_colour(kind: &str) -> Option<&'static str> {
    SPECS.iter().find(|k| k.name == kind).map(|k| k.colour)
}

pub fn refuse_inside(cloth: &cloth::Cloth, figure: &figure::Figure) -> Result<(), String> {
    let (count, deepest) = cloth.inside_body(figure, INSIDE_LIMIT_M);
    if count > 0 {
        return Err(format!(
            "{count} garment vertices lie more than {:.0} mm inside the body at rest after the push-out, the deepest {:.1} mm; nothing was stored",
            INSIDE_LIMIT_M * 1000.0,
            deepest * 1000.0
        ));
    }
    Ok(())
}
pub const COMMON_KEYS: &[&str] = &["store", "spec", "macro", "base", "kind", "name", "ease-mm", "spacing-mm", "colour", "tile-mm", "out-obj"];
pub const HEADSCARF_KEYS: &[&str] = &["tie", "ears", "tail", "front-mm"];
pub const SHAWL_KEYS: &[&str] = &["back", "front", "knot"];
pub const APRON_KEYS: &[&str] = &["length", "width", "flare-deg", "bib"];
pub const STRAP_KEYS: &[&str] = &["route", "width-mm", "hip"];
pub const KEYS: &[&[&str]] = &[COMMON_KEYS, HEADSCARF_KEYS, SHAWL_KEYS, APRON_KEYS, STRAP_KEYS];

struct Kind {
    name: &'static str,
    keys: &'static [&'static str],
    ease_mm: f64,
    spacing_mm: f64,
    tile_mm: f64,
    colour: &'static str,
    pattern: fabric::Pattern,
    z_depth: f64,
    hide_reach_m: f64,
}

const SPECS: [Kind; 4] = [
    Kind { name: "headscarf", keys: HEADSCARF_KEYS, ease_mm: 8.0, spacing_mm: 9.0, tile_mm: 110.0, colour: "#7a2430", pattern: fabric::Pattern::Print, z_depth: 60.0, hide_reach_m: 0.03 },
    Kind { name: "shawl", keys: SHAWL_KEYS, ease_mm: 10.0, spacing_mm: 13.0, tile_mm: 80.0, colour: "#5b4a3c", pattern: fabric::Pattern::Knit, z_depth: 70.0, hide_reach_m: 0.04 },
    Kind { name: "apron", keys: APRON_KEYS, ease_mm: 6.0, spacing_mm: 16.0, tile_mm: 120.0, colour: "#c9c2ae", pattern: fabric::Pattern::Twill, z_depth: 65.0, hide_reach_m: 0.03 },
    Kind { name: "strap", keys: STRAP_KEYS, ease_mm: 5.0, spacing_mm: 8.0, tile_mm: 60.0, colour: "#5a3a22", pattern: fabric::Pattern::Twill, z_depth: 80.0, hide_reach_m: 0.0 },
];

fn choice<'a>(opts: &'a Options, key: &str, options: &[&'a str], default: &'a str) -> Result<&'a str, String> {
    match opts.get(key) {
        None => Ok(default),
        Some(v) => options.iter().find(|o| **o == v.as_str()).copied().ok_or_else(|| format!("--{key} takes {}, got {v}", options.join(" or "))),
    }
}

fn bounded(opts: &Options, key: &str, default: f64, lo: f64, hi: f64) -> Result<f64, String> {
    let v = number(opts, key, default)?;
    if (lo..=hi).contains(&v) { Ok(v) } else { Err(format!("--{key} must be from {lo} to {hi}, got {v}")) }
}

pub fn run(opts: &Options) -> Result<Value, String> {
    let started = std::time::Instant::now();
    only(opts, "wearable make", KEYS)?;
    let kind_name = need(opts, "kind")?;
    let kind = SPECS.iter().find(|k| k.name == kind_name).ok_or_else(|| format!("--kind takes {}, got {kind_name}", KINDS.join(", ")))?;
    for key in opts.keys() {
        let common = COMMON_KEYS.contains(&key.as_str());
        if !common && !kind.keys.contains(&key.as_str()) {
            return Err(format!("--{key} is not an option of the {}; it takes {}", kind.name, kind.keys.iter().map(|k| format!("--{k}")).collect::<Vec<_>>().join(" ")));
        }
    }
    let store = gf_io::store::Store::open(Path::new(need(opts, "store")?))?;
    let spec = ch::read_spec(Path::new(need(opts, "spec")?))?;
    need(opts, "base")?;
    let source = opts.get("macro").map(|p| ch::read_macro_definition(Path::new(p))).transpose()?;
    let ease = bounded(opts, "ease-mm", kind.ease_mm, 2.0, 40.0)? / 1000.0;
    let spacing = bounded(opts, "spacing-mm", kind.spacing_mm, 4.0, 40.0)? / 1000.0;
    let tile_m = bounded(opts, "tile-mm", kind.tile_mm, 10.0, 1000.0)? / 1000.0;
    let colour = fabric::parse_colour(opts.get("colour").map_or(kind.colour, String::as_str))?;
    let mut parameters: BTreeMap<String, String> = BTreeMap::new();
    parameters.insert("ease_mm".into(), format!("{}", ease * 1000.0));
    parameters.insert("spacing_mm".into(), format!("{}", spacing * 1000.0));
    parameters.insert("colour".into(), opts.get("colour").cloned().unwrap_or_else(|| kind.colour.into()));
    crate::jobs::progress("garment", 0, STAGES, "evaluating the character");
    let loaded = std::time::Instant::now();
    let mut figure = figure::load(&store, &spec, source.as_ref())?;
    let load_ms = loaded.elapsed().as_millis();
    crate::jobs::progress("garment", 1, STAGES, "shaping the cloth on the body");
    let built = std::time::Instant::now();
    let (cloth, shape) = match kind.name {
        "headscarf" => {
            let tie = choice(opts, "tie", &["chin", "nape"], "chin")?;
            let ears = choice(opts, "ears", &["over", "behind"], "over")?;
            let p = headscarf::Scarf { chin: tie == "chin", ears_over: ears == "over", tail: bounded(opts, "tail", 1.0, 0.0, 2.5)?, ease, front: bounded(opts, "front-mm", 10.0, 0.0, 40.0)? / 1000.0, spacing };
            parameters.insert("tie".into(), tie.into());
            parameters.insert("ears".into(), ears.into());
            parameters.insert("tail".into(), format!("{}", p.tail));
            parameters.insert("front_mm".into(), format!("{}", p.front * 1000.0));
            headscarf::make(&figure, &p)?
        }
        "shawl" => {
            let knot = choice(opts, "knot", &["knot", "cross"], "knot")?;
            let p = shawl::Shawl { back: bounded(opts, "back", 1.0, 0.3, 2.0)?, front: bounded(opts, "front", 1.0, 0.2, 2.5)?, knot: knot == "knot", ease, spacing };
            parameters.insert("back".into(), format!("{}", p.back));
            parameters.insert("front".into(), format!("{}", p.front));
            parameters.insert("knot".into(), knot.into());
            shawl::make(&figure, &p)?
        }
        "strap" => {
            let route = choice(opts, "route", &["left", "right", "both", "belt"], "left")?;
            let p = strap::Strap {
                route: match route {
                    "right" => strap::Route::Right,
                    "both" => strap::Route::Both,
                    "belt" => strap::Route::Belt,
                    _ => strap::Route::Left,
                },
                width: bounded(opts, "width-mm", 30.0, 10.0, 80.0)? / 1000.0,
                hip: bounded(opts, "hip", 1.0, 0.5, 1.6)?,
                ease,
                spacing,
            };
            parameters.insert("route".into(), route.into());
            parameters.insert("width_mm".into(), format!("{}", p.width * 1000.0));
            parameters.insert("hip".into(), format!("{}", p.hip));
            strap::make(&figure, &p)?
        }
        _ => {
            let bib = choice(opts, "bib", &["on", "off"], "off")?;
            let p = apron::Apron { length: bounded(opts, "length", 1.0, 0.3, 1.6)?, width: bounded(opts, "width", 1.0, 0.4, 2.0)?, flare_deg: bounded(opts, "flare-deg", 6.0, 0.0, 25.0)?, bib: bib == "on", ease, spacing };
            parameters.insert("length".into(), format!("{}", p.length));
            parameters.insert("width".into(), format!("{}", p.width));
            parameters.insert("flare_deg".into(), format!("{}", p.flare_deg));
            parameters.insert("bib".into(), bib.into());
            apron::make(&mut figure, &p)?
        }
    };
    let build_ms = built.elapsed().as_millis();
    let joint_heights: BTreeMap<String, f64> = ["pelvis", "spine_01", "spine_02", "spine_03", "neck_01", "head", "clavicle_l", "upperarm_l", "lowerarm_l", "thigh_l", "calf_l"]
        .iter()
        .filter_map(|n| figure.joints.get(*n).map(|p| (n.to_string(), (p[2] * 1000.0).round() / 1000.0)))
        .collect();
    let mut cloth = cloth;
    let mut lifted = 0;
    for piece in cloth.pieces.iter_mut().filter(|p| p.corner_uvs.is_none()) {
        piece.keep_out(&figure);
        lifted += piece.lift_faces(&figure);
    }
    figure.leave_out(&[]);
    crate::jobs::progress("garment", 2, STAGES, "keeping the cloth out of the body");
    let pushed = cloth.push_out(&figure, PUSH_OUT_M);
    refuse_inside(&cloth, &figure)?;
    let (inside, deepest, close) = cloth.inside(&figure, 0.0);
    let faces_through = cloth.faces_through(&figure);
    let (quads, faces) = cloth.faces();
    let density = cloth.density(tile_m);
    let fabric_record = gf_io::wearable_store::Fabric {
        garment: kind.name.into(),
        tile_m,
        uv_per_m: 1.0 / tile_m,
        density_p5: density["ratio_p5"].as_f64().unwrap_or(0.0),
        density_p50: density["ratio_p50"].as_f64().unwrap_or(0.0),
        density_p95: density["ratio_p95"].as_f64().unwrap_or(0.0),
        parameters: parameters.clone(),
    };
    let name = opts.get("name").cloned().unwrap_or_else(|| kind.name.to_string());
    let obj = cloth.obj_text(&name, tile_m);
    let (colour_px, normal_px) = fabric::paint(kind.pattern, colour);
    let png = gf_io::png::rgba(fabric::SIZE, fabric::SIZE, &colour_px)?;
    let normal_png = gf_io::png::rgba(fabric::SIZE, fabric::SIZE, &normal_px)?;
    let dir = store.root.join("cache").join("garments").join(gf_core::hash::sha256_hex(&[obj.as_bytes(), &png, &normal_png].concat()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect::<String>();
    let (obj_path, png_path, normal_path) = (dir.join(format!("{file}.obj")), dir.join(format!("{file}.png")), dir.join(format!("{file}_normal.png")));
    std::fs::write(&obj_path, &obj).map_err(|e| format!("{}: {e}", obj_path.display()))?;
    std::fs::write(&png_path, &png).map_err(|e| format!("{}: {e}", png_path.display()))?;
    std::fs::write(&normal_path, &normal_png).map_err(|e| format!("{}: {e}", normal_path.display()))?;
    if let Some(out) = opts.get("out-obj") {
        std::fs::write(out, &obj).map_err(|e| format!("{out}: {e}"))?;
    }
    let mut bind = Options::new();
    for key in ["store", "spec", "macro", "base"] {
        if let Some(v) = opts.get(key) {
            bind.insert(key.into(), v.clone());
        }
    }
    bind.insert("obj".into(), obj_path.to_string_lossy().into_owned());
    bind.insert("diffuse".into(), png_path.to_string_lossy().into_owned());
    bind.insert("name".into(), name.clone());
    bind.insert("frame".into(), "canonical".into());
    bind.insert("hide-under".into(), "on".into());
    bind.insert("double-sided".into(), "on".into());
    crate::jobs::progress("garment", 3, STAGES, "binding it to the body");
    let bound_at = std::time::Instant::now();
    let made = super::wearable::Made {
        levels: Vec::new(),
        hide_reach_m: kind.hide_reach_m,
        keys: vec![("z_depth".into(), format!("{}", kind.z_depth)), ("garment".into(), kind.name.into())],
        normal: Some(normal_path.clone()),
        fabric: Some(fabric_record),
        follow: (kind.name == "headscarf").then(|| gf_io::wearable_store::Follow { bone: "head".into(), share: headscarf::follow_shares(&cloth) }),
        avoid_bones: AVOID_BONES,
    };
    let bound = super::wearable::bind_made(&bind, made)?;
    let bind_ms = bound_at.elapsed().as_millis();
    crate::jobs::progress("garment", STAGES, STAGES, "stored");
    let pieces: Vec<Value> = cloth.pieces.iter().map(|p| json!({"name": p.name, "vertices": p.positions.len(), "faces": p.faces.len(), "uv_flipped_faces": p.uv_flips()})).collect();
    Ok(json!({"ok": true, "command": "wearable make", "wearable": bound["wearable"], "name": name, "kind": kind.name, "category": gf_io::wearable_store::made_category(kind.name),
              "vertices": cloth.vertices(), "faces": faces, "quads": quads, "quad_share": (quads as f64 / faces.max(1) as f64 * 1000.0).round() / 1000.0, "pieces": pieces,
              "inside_body": {"vertices": inside, "deepest_mm": (deepest * 1e4).round() / 10.0, "closer_than_ease": close, "faces_through": faces_through, "vertices_lifted_for_faces": lifted, "vertices_pushed_out": pushed,
                              "meaning": "on the character it was made on, after the cloth was finished: vertices is the garment vertices on the inner side of the body and head surface (the nearest point's side, by its interpolated normal) and deepest_mm the deepest of them; closer_than_ease counts vertices nearer the surface than their own ease less 1 mm (a knot's ease is half the garment's, so knots are counted against that, not left out); faces_through counts faces whose centre or an edge's middle lies inside; vertices_lifted_for_faces were lifted along the body's normal because their face dipped under 60 % of its ease; vertices_pushed_out were nearer than 2 mm (or inside) and were pushed out to 2 mm. A garment with any vertex more than 1 mm inside after that (by the nearest side and by ray parity) is refused, not stored"},
              "uv": density, "ease_mm": ease * 1000.0, "spacing_mm": spacing * 1000.0, "z_depth": kind.z_depth, "hide_reach_mm": kind.hide_reach_m * 1000.0,
              "parameters": parameters, "shape": shape, "joint_heights_m": joint_heights, "bind": bound, "obj": obj_path.to_string_lossy(), "texture": png_path.to_string_lossy(), "normal_texture": normal_path.to_string_lossy(),
              "time_ms": {"character": load_ms, "garment": build_ms, "bind": bind_ms, "total": started.elapsed().as_millis()},
              "meaning": "a procedural garment made on this character from its own body, head, landmarks and rig joints, stored as a wearable bound to the character like wearable bind does (so it fits other bodies and is skinned from the body's weights); its UVs are in units of one fabric tile (uv_per_m tiles a metre), drawn on both sides, layered by z_depth"}))
}
