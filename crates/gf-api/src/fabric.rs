use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use gf_core::body_shape::WearMaterial;
use gf_core::fabric::{self as fb, Params};
use gf_io::store::Store;
use gf_io::wearable_store::Wearable;
use serde_json::{Value, json};

use crate::Ctx;
use crate::commands::{obj, shape, text};
use crate::error::ApiError;

pub const WEARABLE_ROUGHNESS: f32 = 0.85;
pub const PREVIEW_MAX: usize = 1024;
pub const EXPORT_MAX: usize = 2048;
const CACHED: usize = 12;

fn colour_schema(what: &str) -> Value {
    json!({"type": "array", "minItems": 3, "maxItems": 3, "items": {"type": "number", "minimum": 0, "maximum": 1}, "description": format!("{what}: linear RGB, each 0 to 1")})
}

pub fn make_input() -> Value {
    obj(json!({"store": {"type": "string", "minLength": 1, "description": "path of the store directory"},
               "name": {"type": "string", "description": "a name to list the fabric by (default: the kind)"},
               "kind": {"enum": fb::KINDS, "description": "plain weave, twill, denim (3/1 twill, the weft a second colour), knit (stockinette), felt (coarse wool), linen (plain weave with slubs), canvas (basket weave), leather (pebbled grain)"},
               "colour": colour_schema("the main colour (the warp of a weave)"),
               "colour2": colour_schema("a second colour: the weft, the stripes, checks and plaid bands, some patches and the stitching"),
               "pattern": {"enum": fb::PATTERNS, "description": "none, stripes (along the warp; on knit along the rows), checks (gingham: both ways), plaid (a six-band sett both ways), camo (blotches in four colours: colour, colour2, a darker colour2 and near-black flecks; pattern_mm is the blotch size)"},
               "pattern_mm": {"type": "number", "minimum": 1, "maximum": 1000, "description": "a stripe or check width in mm (a plaid repeat is six of them); rounded so a whole number of repeats fills the tile (default 10)"},
               "patches": {"type": "integer", "minimum": 0, "maximum": 12, "description": "0 none, or 2 to 12 patches: a patchwork of related tones (some in colour2) joined by stitched seams"},
               "wear": {"type": "number", "minimum": 0, "maximum": 1, "description": "fading in patches and pale thread tops"},
               "dirt": {"type": "number", "minimum": 0, "maximum": 1, "description": "grime in patches and in the grooves"},
               "seed": {"type": "integer", "minimum": 0, "description": "the same parameters and seed give the same texture (default 1)"},
               "size": {"enum": fb::SIZES, "description": "texture size in texels (default 512)"},
               "tile_mm": {"type": "number", "minimum": 10, "maximum": 1000, "description": "the tile's real size in mm (default 100: 10 repeats per metre)"},
               "thread_mm": {"type": "number", "minimum": 0.3, "maximum": 20, "description": "thread pitch (weaves), stitch width (knit) or grain cell (leather) in mm; rounded so whole threads fill the tile (default by kind: plain 1, twill 1.2, denim 1, knit 3, linen 1, canvas 1.6, leather 1.2)"},
               "out": {"type": "string", "minLength": 1, "description": "also write <name>.albedo.png and <name>.normal.png into this folder, for inspection"}}),
        &["store", "kind"])
}

pub fn make_output() -> Value {
    shape(json!({"fabric": {"type": "string", "description": "the reference to put in body.wearables[].material.fabric.asset"},
                 "albedo": {"type": "string"}, "normal": {"type": "string"}, "size": {"type": "integer"},
                 "repeats_per_m": {"type": "number", "description": "the default material.fabric.scale: the tile's real size"},
                 "thread_mm": {"type": "number", "description": "the thread pitch after rounding to whole threads per tile"},
                 "seams": {"type": "object", "description": "the tile's wrap-around step (albedo luminance, 8-bit levels, averaged along the edge) against its inner steps: rank is the share of inner steps smaller than the wrap; a seam would rank 1 and stand far above the 95th percentile"}}))
}

fn params_from(input: &Value) -> Result<Params, ApiError> {
    let mut p = input.clone();
    if let Some(o) = p.as_object_mut() {
        for k in ["store", "name", "out"] {
            o.remove(k);
        }
    }
    serde_json::from_value(p).map_err(|e| ApiError::invalid(format!("fabric: {e}")))
}

pub fn make(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let store = Store::open(Path::new(text(input, "store"))).map_err(ApiError::not_found)?;
    let p = params_from(input)?;
    let problems = p.problems();
    if !problems.is_empty() {
        return Err(ApiError::invalid(problems.join("; ")));
    }
    let started = std::time::Instant::now();
    let made = fb::generate(&p).map_err(ApiError::invalid)?;
    let made_s = started.elapsed().as_secs_f64();
    let name = match text(input, "name").trim() {
        "" => p.kind.clone(),
        n => n.to_string(),
    };
    let (reference, m) = store.put_fabric(&name, &p, &made).map_err(ApiError::internal)?;
    let mut files = Value::Null;
    if let Some(dir) = input.get("out").and_then(Value::as_str) {
        let dir = Path::new(dir);
        std::fs::create_dir_all(dir).map_err(|e| ApiError::invalid(format!("{}: {e}", dir.display())))?;
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        let mut written = Vec::new();
        for (what, rgba) in [("albedo", &made.albedo), ("normal", &made.normal)] {
            let path = dir.join(format!("{safe}.{what}.png"));
            std::fs::write(&path, gf_io::png::rgba(made.size, made.size, rgba).map_err(ApiError::internal)?).map_err(|e| ApiError::invalid(format!("{}: {e}", path.display())))?;
            written.push(path.to_string_lossy().into_owned());
        }
        files = json!(written);
    }
    Ok(json!({"fabric": reference, "name": m.name, "kind": p.kind, "albedo": m.albedo, "normal": m.normal, "size": m.size, "tile_mm": p.tile_mm, "repeats_per_m": m.repeats_per_m,
              "thread_mm": m.thread_mm, "threads_per_tile": p.threads(), "mean_linear": m.mean_linear, "params": m.params,
              "seams": {"across": made.seams[0], "down": made.seams[1]}, "seconds": made_s, "files": files,
              "method": "procedural and periodic: every term (threads, weave, pattern bands, noise lattices, patch rows, stitch dashes) repeats a whole number of times over the tile, and the tile is sampled at a seeded offset so no structure lines up with its edges; the normal map is the height's wrapped gradient (tangent space, +Y up as glTF reads it)"}))
}

pub fn make_argv(opts: &std::collections::HashMap<String, String>) -> Result<Value, String> {
    let schema = make_input();
    let props = schema["properties"].as_object().ok_or("fabric.make has no schema")?;
    let mut input = serde_json::Map::new();
    for (k, v) in opts {
        let field = k.replace('-', "_");
        let p = props.get(&field).ok_or_else(|| format!("fabric make: unknown option --{k} (known: {})", props.keys().map(|n| format!("--{}", n.replace('_', "-"))).collect::<Vec<_>>().join(" ")))?;
        let value = match p["type"].as_str() {
            Some("array") => {
                let parts: Vec<f64> = v.trim_matches(|c| c == '[' || c == ']').split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| format!("--{k} takes three numbers R,G,B (linear 0 to 1), got {v}"))?;
                json!(parts)
            }
            Some("integer") => json!(v.parse::<u64>().map_err(|_| format!("--{k} takes a whole number, got {v}"))?),
            Some("number") => json!(v.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(|| format!("--{k} takes a number, got {v}"))?),
            _ if p["enum"].as_array().is_some_and(|e| e.iter().any(Value::is_number)) => json!(v.parse::<u64>().map_err(|_| format!("--{k} takes one of {}, got {v}", p["enum"]))?),
            _ => json!(v),
        };
        input.insert(field, value);
    }
    let input = Value::Object(input);
    let problems = crate::schema::validate(&schema, &input);
    if !problems.is_empty() {
        return Err(format!("fabric make: {}", problems.join("; ")));
    }
    let mut out = make(&Ctx::from_env(), &input).map_err(|e| e.message)?;
    out["ok"] = json!(true);
    out["command"] = json!("fabric make");
    Ok(out)
}

pub fn list_input() -> Value {
    obj(json!({"store": {"type": "string", "minLength": 1},
               "swatch": {"type": "integer", "minimum": 8, "maximum": 256, "description": "also return each fabric's albedo shrunk to this size (RGBA, base64), for a picker"}}),
        &["store"])
}

pub fn list_output() -> Value {
    shape(json!({"fabrics": {"type": "array", "description": "per fabric: reference, name, kind, params, size, repeats_per_m, thread_mm, mean_linear (and swatch: {size, rgba_u8_b64})"}}))
}

fn shrink(size: usize, rgba: &[u8], to: usize) -> Vec<u8> {
    let step = (size / to.max(1)).max(1);
    let mut out = Vec::with_capacity(to * to * 4);
    for y in 0..to {
        for x in 0..to {
            let mut acc = [0u32; 4];
            for dy in 0..step {
                for dx in 0..step {
                    let at = (((y * step + dy) % size) * size + (x * step + dx) % size) * 4;
                    for k in 0..4 {
                        acc[k] += rgba[at + k] as u32;
                    }
                }
            }
            out.extend(acc.map(|a| (a / (step * step) as u32) as u8));
        }
    }
    out
}

pub fn list(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let store = Store::open(Path::new(text(input, "store"))).map_err(ApiError::not_found)?;
    let swatch = input.get("swatch").and_then(Value::as_u64).map(|s| s as usize);
    let mut rows = Vec::new();
    for (reference, m) in store.fabric_list().map_err(ApiError::internal)? {
        let mut row = json!({"fabric": reference, "name": m.name, "kind": m.params.kind, "params": m.params, "size": m.size, "repeats_per_m": m.repeats_per_m, "thread_mm": m.thread_mm, "mean_linear": m.mean_linear});
        if let Some(s) = swatch {
            let f = store.load_fabric(&reference).map_err(ApiError::internal)?;
            row["swatch"] = json!({"size": s, "rgba_u8_b64": crate::designer::base64(&shrink(m.size, &f.albedo, s))});
        }
        rows.push(row);
    }
    Ok(json!({"fabrics": rows}))
}

pub struct Look {
    pub key: String,
    pub width: usize,
    pub height: usize,
    pub albedo: Option<Vec<u8>>,
    pub normal: Option<Vec<u8>>,
    pub normal_size: (usize, usize),
    pub orm: Option<(usize, usize, Vec<u8>)>,
    pub roughness: f32,
    pub alpha_cutoff: Option<f32>,
    pub double_sided: bool,
    pub mean_srgb: Option<[f32; 3]>,
    pub report: Value,
    pub repeat: bool,
}

type Looks = Mutex<Vec<(String, Arc<Look>)>>;

fn cache() -> &'static Looks {
    static C: OnceLock<Looks> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn halve(w: usize, h: usize, rgba: &[u8]) -> (usize, usize, Vec<u8>) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            for k in 0..4 {
                let at = |xx: usize, yy: usize| rgba[(yy.min(h - 1) * w + xx.min(w - 1)) * 4 + k] as u32;
                out[(y * nw + x) * 4 + k] = ((at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1) + 2) / 4) as u8;
            }
        }
    }
    (nw, nh, out)
}

fn fit(mut img: (usize, usize, Vec<u8>), max: usize) -> (usize, usize, Vec<u8>) {
    while img.0.max(img.1) > max {
        img = halve(img.0, img.1, &img.2);
    }
    img
}

fn mean_srgb(rgba: &[u8]) -> Option<[f32; 3]> {
    let mut acc = [0.0f64; 3];
    let mut n = 0.0;
    for q in rgba.chunks_exact(4).filter(|q| q[3] >= 128) {
        for k in 0..3 {
            acc[k] += fb::to_linear(q[k]) as f64;
        }
        n += 1.0;
    }
    (n > 0.0).then(|| acc.map(|a| fb::to_srgb_u8((a / n) as f32) as f32 / 255.0))
}

fn decode(store: &Store, item: &Wearable, slot: &str) -> Result<Option<(usize, usize, Vec<u8>)>, String> {
    item.manifest.material.get(slot).map(|r| store.get_ref(r).and_then(|png| gf_io::png::decode_rgba(&png))).transpose()
}

pub fn look_key(asset: &str, material: Option<&WearMaterial>, max: usize) -> String {
    let m = material.and_then(WearMaterial::canonical);
    gf_core::hash::sha256_hex(json!({"asset": asset, "material": m, "max": max}).to_string().as_bytes())
}

pub fn look(store: &Store, asset: &str, item: &Wearable, material: Option<&WearMaterial>, max: usize) -> Result<Arc<Look>, String> {
    let hair = crate::tasks::face::part(store, asset, item, &crate::tasks::face::known(store)).is_some_and(crate::tasks::face::Part::hair);
    let key = format!("{}{}", look_key(asset, material, max), if hair { "|face-hair" } else { "" });
    if let Ok(c) = cache().lock()
        && let Some((_, l)) = c.iter().find(|(k, _)| *k == key)
    {
        return Ok(l.clone());
    }
    let made = Arc::new(make_look(store, item, material.and_then(WearMaterial::canonical).as_ref(), max, key.clone(), hair)?);
    if let Ok(mut c) = cache().lock() {
        c.retain(|(k, _)| *k != key);
        c.push((key, made.clone()));
        let excess = c.len().saturating_sub(CACHED);
        c.drain(..excess);
    }
    Ok(made)
}

pub fn card_colour_texture(store: &Store, asset: &str, item: &Wearable, material: Option<&WearMaterial>, max: usize) -> Result<Option<(usize, usize, Vec<u8>)>, String> {
    if !item.manifest.material.contains_key("diffuse") {
        return Ok(None);
    }
    match material.and_then(WearMaterial::canonical) {
        None => decode(store, item, "diffuse"),
        Some(m) => {
            let l = look(store, asset, item, Some(&m), max)?;
            Ok(l.albedo.clone().map(|a| (l.width, l.height, a)))
        }
    }
}

fn orm_from(ao: &(usize, usize, Vec<u8>), roughness: f32) -> (usize, usize, Vec<u8>) {
    let rough = (roughness * 255.0).round() as u8;
    (ao.0, ao.1, ao.2.chunks_exact(4).flat_map(|p| [p[0], rough, 0, 255]).collect())
}

fn make_look(store: &Store, item: &Wearable, material: Option<&WearMaterial>, max: usize, key: String, hair: bool) -> Result<Look, String> {
    let started = std::time::Instant::now();
    let diffuse = decode(store, item, "diffuse")?;
    let normal = decode(store, item, "normal")?;
    let ao = decode(store, item, "occlusion")?;
    let roughness = material.and_then(|m| m.roughness).map_or(WEARABLE_ROUGHNESS, |r| r as f32);
    let orm = ao.as_ref().map(|a| orm_from(&fit(a.clone(), max), roughness));
    let base = Look {
        key,
        width: 0,
        height: 0,
        albedo: None,
        normal: None,
        normal_size: (0, 0),
        orm,
        roughness: if ao.is_some() { 1.0 } else { roughness },
        alpha_cutoff: item.manifest.transparent.then_some(0.5),
        double_sided: item.manifest.double_sided,
        mean_srgb: None,
        report: Value::Null,
        repeat: item.manifest.fabric.is_some(),
    };
    if hair && let Some(t) = material.and_then(|m| m.tint) {
        let px = t.map(|x| fb::to_srgb_u8(x as f32));
        let (width, height, rgba) = match diffuse.map(|d| fit(d, max)) {
            Some((w, h, mut d)) => {
                for c in d.chunks_exact_mut(4) {
                    c[..3].copy_from_slice(&px);
                }
                (w, h, d)
            }
            None => (4, 4, [px[0], px[1], px[2], 255].repeat(16)),
        };
        return Ok(Look { width, height, albedo: Some(rgba), mean_srgb: Some(px.map(|x| x as f32 / 255.0)),
                         report: json!({"tint": t, "face_hair": "eyebrows and eyelashes: the tint is the colour, replacing the texture's and keeping its alpha"}), ..base });
    }
    let Some(m) = material else {
        let d = diffuse.map(|d| fit(d, max));
        let n = normal.map(|n| fit(n, max));
        return Ok(Look {
            width: d.as_ref().map_or(0, |d| d.0),
            height: d.as_ref().map_or(0, |d| d.1),
            mean_srgb: d.as_ref().and_then(|d| mean_srgb(&d.2)),
            albedo: d.map(|d| d.2),
            normal_size: n.as_ref().map_or((0, 0), |n| (n.0, n.1)),
            normal: n.map(|n| n.2),
            ..base
        });
    };
    let tint = m.tint.unwrap_or([1.0; 3]).map(|x| x as f32);
    let fabric = m.fabric.as_ref().map(|f| store.load_fabric(&f.asset).map(|l| (f, l))).transpose()?;
    let density = item.uv_density();
    let mut report = json!({"tint": m.tint, "roughness": m.roughness, "uv_density": density, "has_uvs": item.has_uvs()});
    if !item.has_uvs() || density.is_none() {
        let fabric_mean = fabric.as_ref().map(|(_, l)| l.manifest.mean_linear.map(|x| x as f32));
        let garment_mean = diffuse.as_ref().and_then(|d| mean_srgb(&d.2)).map(|c| c.map(|x| fb::to_linear((x * 255.0).round() as u8)));
        let c = fabric_mean.or(garment_mean).unwrap_or([1.0; 3]);
        let px = [fb::to_srgb_u8(c[0] * tint[0]), fb::to_srgb_u8(c[1] * tint[1]), fb::to_srgb_u8(c[2] * tint[2]), 255];
        report["flat"] = json!("the garment has no UVs: it takes the fabric's (or its texture's) mean colour times the tint, in one colour");
        return Ok(Look { width: 4, height: 4, albedo: Some(px.repeat(16)), mean_srgb: Some([px[0], px[1], px[2]].map(|x| x as f32 / 255.0)), report, ..base });
    }
    let tiling = item.manifest.fabric.as_ref().map(|f| f.uv_per_m);
    let uv_per_m = tiling.or(density.map(|d| d.per_m)).unwrap_or(1.0);
    let mode = |s: &str| if s == "multiply" { fb::Mode::Multiply } else { fb::Mode::Replace };
    let tile = fabric.as_ref().map(|(f, l)| {
        let asked = f.scale.unwrap_or(l.manifest.repeats_per_m);
        match tiling {
            Some(_) => {
                let k = (asked / uv_per_m).round().max(1.0);
                (k * uv_per_m, k, l)
            }
            None => (asked, asked / uv_per_m, l),
        }
    });
    if let (Some(per_m), Some((scale, k, _))) = (tiling, &tile) {
        report["tiling"] = json!({"uv_per_m": per_m, "repeats_per_uv": k, "repeats_per_m": scale,
                                  "meaning": "a garment made with tiling UVs repeats its texture: the fabric is baked a whole number of times per UV unit, at the repeats per metre nearest the asked ones, so the texture still tiles without a seam"});
    }
    let size = fb::bake_size(diffuse.as_ref().map(|d| d.0.max(d.1)), tile.as_ref().map(|(_, k, l)| (l.manifest.size, *k)), max);
    let map = match (&tile, item.uv_islands().filter(|_| tiling.is_none())) {
        (Some((scale, k, _)), Some((corners, isl))) => {
            let per_tri: Vec<f32> = isl.of_triangle.iter().map(|&i| isl.per_m[i as usize]).map(|d| if d > 0.0 { (scale / d) as f32 } else { *k as f32 }).collect();
            let mut spread: Vec<f64> = isl.per_m.iter().copied().filter(|d| *d > 0.0).collect();
            spread.sort_by(f64::total_cmp);
            report["islands"] = json!({"count": isl.per_m.len(), "uv_per_m_min": spread.first(), "uv_per_m_max": spread.last(),
                                       "meaning": "UV islands (triangles joined by shared UV corners) each tile the fabric at their own density, so its real size holds on every island"});
            Some(fb::scale_map(size, &corners, &per_tri, *k as f32))
        }
        _ => None,
    };
    let input = fb::BakeInput {
        scale_map: map.as_deref(),
        size,
        garment: diffuse.as_ref().filter(|_| fabric.as_ref().is_none_or(|(f, _)| f.mode == "multiply")).map(|d| fb::Image { width: d.0, height: d.1, rgba: &d.2 }),
        garment_normal: normal.as_ref().filter(|_| fabric.is_some()).map(|n| fb::Image { width: n.0, height: n.1, rgba: &n.2 }),
        tint,
        fabric: tile.as_ref().zip(fabric.as_ref()).map(|((_, k, l), (f, _))| (fb::Tile { size: l.manifest.size, albedo: &l.albedo, normal: Some(&l.normal) }, *k, mode(&f.mode))),
    };
    let baked = fb::bake(&input);
    if let (Some((scale, k, l)), Some((f, _))) = (&tile, &fabric) {
        let texels_per_thread = size as f64 / (k * l.manifest.params.threads() as f64);
        report["fabric"] = json!({"asset": f.asset, "name": l.manifest.name, "kind": l.manifest.params.kind, "mode": f.mode, "repeats_per_m": scale, "repeats_per_uv": k,
                                  "thread_mm_on_garment": l.manifest.thread_mm * l.manifest.repeats_per_m / scale, "texels_per_thread": texels_per_thread,
                                  "threads_resolved": texels_per_thread >= 2.0});
    }
    report["baked_size"] = json!(size);
    report["seconds"] = json!(started.elapsed().as_secs_f64());
    let alpha_from_garment = input.garment.is_some();
    let mut albedo = baked.albedo;
    if !alpha_from_garment && let Some(d) = diffuse.as_ref().filter(|_| item.manifest.transparent) {
        let g = fb::Image { width: d.0, height: d.1, rgba: &d.2 };
        for y in 0..size {
            for x in 0..size {
                let (u, v) = ((x as f64 + 0.5) / size as f64, (y as f64 + 0.5) / size as f64);
                let gx = ((u * g.width as f64) as usize).min(g.width - 1);
                let gy = ((v * g.height as f64) as usize).min(g.height - 1);
                albedo[(y * size + x) * 4 + 3] = g.rgba[(gy * g.width + gx) * 4 + 3];
            }
        }
    }
    let (normal_size, normal) = match baked.normal {
        Some(n) => ((size, size), Some(n)),
        None => match normal.map(|n| fit(n, max)) {
            Some(n) => ((n.0, n.1), Some(n.2)),
            None => ((0, 0), None),
        },
    };
    Ok(Look {
        width: size,
        height: size,
        mean_srgb: mean_srgb(&albedo),
        albedo: Some(albedo),
        normal_size,
        normal,
        report,
        ..base
    })
}

pub fn gltf_material(name: &str, l: &Look) -> Result<gf_io::gltf::Material, String> {
    let png = |w: usize, h: usize, rgba: &[u8]| gf_io::png::rgba(w, h, rgba);
    Ok(gf_io::gltf::Material {
        name: name.to_string(),
        base_color: [1.0, 1.0, 1.0, 1.0],
        base_texture: l.albedo.as_ref().map(|a| png(l.width, l.height, a)).transpose()?,
        normal_texture: l.normal.as_ref().map(|n| png(l.normal_size.0, l.normal_size.1, n)).transpose()?,
        orm_texture: l.orm.as_ref().map(|o| png(o.0, o.1, &o.2)).transpose()?,
        roughness: l.roughness,
        metallic: 0.0,
        transmission: None,
        ior: None,
        blend: false,
        alpha_cutoff: l.alpha_cutoff,
        double_sided: l.double_sided,
        extension: None,
        repeat: l.repeat,
    })
}

pub fn texture_input() -> Value {
    obj(json!({"store": {"type": "string", "minLength": 1},
               "wearable": {"type": "string", "minLength": 1, "description": "the worn item's reference"},
               "material": {"type": ["object", "null"], "description": "its body.wearables[].material override (tint, fabric, roughness), or null for its own look"},
               "max_size": {"type": "integer", "minimum": 16, "maximum": 4096, "description": "largest texture side returned (default 1024; export-glb bakes up to 2048)"}}),
        &["store", "wearable"])
}

pub fn texture_output() -> Value {
    shape(json!({"key": {"type": "string", "description": "changes when the look changes"}, "width": {"type": "integer"}, "height": {"type": "integer"},
                 "albedo_rgba_u8_b64": {"type": ["string", "null"], "description": "the base colour texture as export-glb writes it (sRGB RGBA), at most max_size; null when the item has none and no override"},
                 "colour": {"type": ["array", "null"], "description": "its mean colour (sRGB), for a mesh drawn without UVs"},
                 "roughness": {"type": "number"}, "alpha_cutoff": {"type": ["number", "null"]}, "double_sided": {"type": "boolean"},
                 "repeat": {"type": "boolean", "description": "true: the texture tiles (a garment made by wearable.make, whose UVs run past 0..1): sample it with wrap repeat on both axes"}, "report": {"type": "object"}}))
}

pub fn texture(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let store = Store::open(Path::new(text(input, "store"))).map_err(ApiError::not_found)?;
    let asset = text(input, "wearable");
    let material: Option<WearMaterial> = match input.get("material").filter(|m| !m.is_null()) {
        Some(m) => Some(serde_json::from_value(m.clone()).map_err(|e| ApiError::invalid(format!("material: {e}")))?),
        None => None,
    };
    if let Some(m) = &material {
        let p = m.problems("material");
        if !p.is_empty() {
            return Err(ApiError::invalid(p.join("; ")));
        }
    }
    let item = store.load_wearable(asset).map_err(ApiError::not_found)?;
    let max = input.get("max_size").and_then(Value::as_u64).map_or(PREVIEW_MAX, |m| m as usize);
    let l = look(&store, asset, &item, material.as_ref(), max).map_err(ApiError::invalid)?;
    Ok(json!({"key": l.key, "width": l.width, "height": l.height, "albedo_rgba_u8_b64": l.albedo.as_ref().map(|a| crate::designer::base64(a)),
              "colour": l.mean_srgb, "roughness": if l.orm.is_some() { material.as_ref().and_then(|m| m.roughness).map_or(WEARABLE_ROUGHNESS, |r| r as f32) } else { l.roughness },
              "alpha_cutoff": l.alpha_cutoff, "double_sided": l.double_sided, "repeat": l.repeat, "report": l.report}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_key_ignores_spelling_but_not_the_override() {
        let a = look_key("sha256:x", None, 1024);
        assert_eq!(a, look_key("sha256:x", Some(&WearMaterial { tint: Some([1.0; 3]), ..Default::default() }), 1024), "a white tint is no override");
        assert_ne!(a, look_key("sha256:x", Some(&WearMaterial { tint: Some([0.5, 1.0, 1.0]), ..Default::default() }), 1024));
        assert_ne!(a, look_key("sha256:x", None, 512));
    }
}
