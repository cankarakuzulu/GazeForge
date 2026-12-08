use std::collections::BTreeMap;
use std::time::Instant;

use gf_geom::hair_shadow::{self, Alpha, Cards, Grid, Params, Solid};
use gf_io::gltf::{Lod, Material, MaterialExtension};
use serde_json::{Value, json};

use super::Options;

pub const EXTENSION: &str = "GAZEFORGE_hair";
pub const ATTRIBUTES: [&str; 4] = ["_GF_HAIR_V0", "_GF_HAIR_V1", "_GF_HAIR_V2", "_GF_HAIR_V3"];

fn is_card_material(m: &Material) -> bool {
    m.double_sided && m.alpha_cutoff.is_some() && !m.blend && m.base_texture.is_some() && m.extension.is_none()
}

fn item_name(lod: &str) -> Option<(&str, usize)> {
    let (base, level) = lod.rsplit_once("_LOD")?;
    Some((base, level.parse().ok()?))
}

fn indices_ok(lod: &Lod) -> bool {
    lod.indices.len().is_multiple_of(3) && lod.indices.iter().all(|&i| (i as usize) < lod.positions.len()) && lod.uvs.len() == lod.positions.len() && lod.normals.len() == lod.positions.len()
}

pub fn apply(opts: &Options, head: &mut [Lod], body: &mut [Lod], materials: &mut [Material]) -> Result<Value, String> {
    match opts.get("hair-shading").map(String::as_str).unwrap_or("on") {
        "on" => {}
        "off" => return Ok(json!({"mode": "off"})),
        other => return Err(format!("--hair-shading must be on or off, got {other}")),
    }
    let t0 = Instant::now();
    let mut decoded: BTreeMap<usize, (usize, usize, Vec<u8>)> = BTreeMap::new();
    for (k, m) in materials.iter().enumerate() {
        if is_card_material(m) {
            let png = m.base_texture.as_ref().ok_or("unreachable: a card material without a texture")?;
            decoded.insert(k, gf_io::png::decode_rgba(png).map_err(|e| format!("hair shading: material {}: {e}", m.name))?);
        }
    }
    let cards_at: Vec<usize> = body.iter().enumerate().filter(|(_, l)| l.material.is_some_and(|m| decoded.contains_key(&m)) && item_name(&l.name).is_some() && indices_ok(l)).map(|(i, _)| i).collect();
    if cards_at.is_empty() {
        return Ok(json!({"mode": "on", "levels": [], "materials": [], "note": "no worn item has double-sided alpha-tested cards with a texture (or their material already carries an extension)"}));
    }
    let p = Params::default();
    let finest: Vec<usize> = cards_at.iter().copied().filter(|&i| item_name(&body[i].name).is_some_and(|(_, l)| l == 0)).collect();
    if finest.is_empty() {
        return Err("hair shading: the card items have no level 0 to build the shadow grid from".into());
    }
    let cards: Vec<Cards> = finest.iter().map(|&i| {
        let l = &body[i];
        let (w, h, rgba) = &decoded[&l.material.expect("filtered on material")];
        Cards { positions: &l.positions, uvs: &l.uvs, indices: &l.indices, alpha: Alpha { width: *w, height: *h, rgba, channel: 3 } }
    }).collect();
    let solid_lods: Vec<&Lod> = head.iter().chain(body.iter()).filter(|l| l.name == "Head_LOD0" || l.name == "Body_LOD0").filter(|l| indices_ok(l)).collect();
    let solids: Vec<Solid> = solid_lods.iter().map(|l| Solid { positions: &l.positions, indices: &l.indices }).collect();
    let solid_names: Vec<&str> = solid_lods.iter().map(|l| l.name.as_str()).collect();
    let grid = Grid::new(&cards, &solids, &p)?;
    let field = hair_shadow::Field::bake(&grid, &p);
    let grid_row = json!({"dims": grid.dims, "voxel_m": grid.voxel_m, "lo": grid.lo, "samples": grid.samples, "occluders": solid_names, "baked_cells": field.baked_cells()});
    
    drop(cards);
    let scalp: Vec<[f32; 3]> = head.iter().filter(|l| l.name == "Head_LOD0").flat_map(|l| l.positions.iter().copied()).collect();
    let mut rows = Vec::new();
    let mut marked: Vec<usize> = Vec::new();
    for &i in &cards_at {
        let l = &body[i];
        let (sh, own_walk) = field.sample(&grid, &l.positions, &p);
        let strand = hair_shadow::strand_directions(&l.positions, &l.normals, &l.uvs, &l.indices);
        let roots = hair_shadow::root_distances(&l.positions, &l.uvs, &l.indices, &scalp);
        let n = l.positions.len();
        let mut v = [Vec::with_capacity(n * 4), Vec::with_capacity(n * 4), Vec::with_capacity(n * 4), Vec::with_capacity(n * 4)];
        let mut mean = Vec::with_capacity(n);
        for k in 0..n {
            let c = sh[k];
            let nr = l.normals[k];
            let s = strand[k];
            v[0].extend_from_slice(&[c[0], c[1], c[2], c[3]]);
            v[1].extend_from_slice(&[c[4], c[5], c[6], c[7]]);
            v[2].extend_from_slice(&[c[8], nr[0], nr[1], nr[2]]);
            v[3].extend_from_slice(&[s[0], s[1], s[2], if s == [0.0; 3] { 0.0 } else { 1.0 + roots.metres[k] }]);
            mean.push(c[0] as f64 * 0.282095);
        }
        mean.sort_by(f64::total_cmp);
        let q = |f: f64| mean.get(((mean.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
        rows.push(json!({"lod": l.name, "vertices": n, "mean_transmittance_p10_p50_p90": [q(0.1), q(0.5), q(0.9)],
                         "no_strand_direction": strand.iter().filter(|s| **s == [0.0; 3]).count(),
                         "own_walk_vertices": own_walk,
                         "root_distance": {"cards": roots.cards, "root_by_scalp": roots.root_by_scalp, "root_by_v": roots.root_by_v, "flat_cards": roots.flat,
                                           "tip_m_p50_p90_max": tip_quantiles(&roots.metres)}}));
        let lod = &mut body[i];
        lod.custom.retain(|(name, _)| !ATTRIBUTES.contains(&name.as_str()));
        for (name, values) in ATTRIBUTES.iter().zip(v) {
            lod.custom.push((name.to_string(), values));
        }
        let m = lod.material.expect("filtered on material");
        if !marked.contains(&m) {
            marked.push(m);
        }
    }
    for &m in &marked {
        materials[m].extension = Some(MaterialExtension { name: EXTENSION, value: extension_value(), textures: vec![] });
    }
    Ok(json!({"mode": "on", "extension": EXTENSION, "grid": grid_row, "levels": rows, "materials": marked.iter().map(|&m| materials[m].name.clone()).collect::<Vec<_>>(),
              "seconds": t0.elapsed().as_secs_f64(), "params": {"voxel_m": p.voxel_m, "directions": p.directions, "alpha_max": p.alpha_max, "opaque_tau": p.opaque_tau,
              "samples_per_mm2": p.samples_per_mm2, "start_voxels": p.start_voxels, "margin_m": p.margin_m},
              "method": "the level 0 cards of every double-sided alpha-tested item are splatted into a voxel grid as optical depth (-ln(1 - alpha) per sheet, alpha capped), Head_LOD0 and Body_LOD0 as opaque sheets; from the centre of every grid cell at or next to a hair cell an exact voxel walk in 64 directions gives the transmittance, projected to 9 spherical harmonics (bands 1 and 2 damped against ringing), in the bind pose; each vertex of each card level takes the trilinear mix of the baked cells around it (a vertex with none walks from itself)",
              "limits": "occluders farther than the margin outside the cards' box do not shadow; the shadow is of the bind pose, carried by the skinning (a strand that moves against its neighbours keeps its rest shadow); one directional quantity per vertex, so detail finer than a card's vertex spacing is lost"}))
}

fn tip_quantiles(m: &[f32]) -> [f32; 3] {
    let mut s = m.to_vec();
    s.sort_by(f32::total_cmp);
    let q = |f: f64| s.get(((s.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
    [q(0.5), q(0.9), q(1.0)]
}

fn scene_lod(path: &str) -> Result<(Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let m = gf_io::gltf::read_glb_scene(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let positions = m.positions.iter().map(|p| [p[0] as f32, p[2] as f32, -p[1] as f32]).collect();
    let uvs = m.uvs.iter().map(|u| [u[0] as f32, (1.0 - u[1]) as f32]).collect();
    let indices = m.triangles.iter().flatten().copied().collect();
    Ok((positions, uvs, indices))
}

fn vertex_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f64; 3]; positions.len()];
    for t in indices.chunks_exact(3) {
        let p = [0, 1, 2].map(|k| positions[t[k] as usize].map(f64::from));
        let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        for &v in t {
            for k in 0..3 {
                acc[v as usize][k] += n[k];
            }
        }
    }
    acc.iter().map(|n| {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 0.0 { [(n[0] / l) as f32, (n[1] / l) as f32, (n[2] / l) as f32] } else { [0.0, 1.0, 0.0] }
    }).collect()
}

pub fn shade_cards(opts: &Options) -> Result<Value, String> {
    let t0 = Instant::now();
    let need = |k: &str| opts.get(k).cloned().ok_or_else(|| format!("hair-shade needs --{k}"));
    let cards_path = need("cards")?;
    let cover_path = need("cover")?;
    let out = need("out")?;
    let channel = match opts.get("channel").map(String::as_str).unwrap_or("a") {
        "r" => 0,
        "g" => 1,
        "b" => 2,
        "a" => 3,
        other => return Err(format!("--channel must be r, g, b or a, got {other}")),
    };
    let cutoff: f32 = opts.get("cutoff").map(|s| s.parse::<f32>().map_err(|_| format!("--cutoff {s} is not a number"))).transpose()?.unwrap_or(0.3);
    if !(0.0..1.0).contains(&cutoff) {
        return Err(format!("--cutoff {cutoff} is not in [0, 1)"));
    }
    let colour: Vec<f32> = match opts.get("colour") {
        Some(s) => s.split(',').map(|x| x.trim().parse::<f32>().map_err(|_| format!("--colour {s} is not three numbers"))).collect::<Result<_, _>>()?,
        None => vec![0.30, 0.18, 0.10],
    };
    if colour.len() != 3 || colour.iter().any(|c| !(0.0..=1.0).contains(c)) {
        return Err("--colour must be three numbers in [0, 1] (linear red, green, blue)".into());
    }
    let (positions, uvs, indices) = scene_lod(&cards_path)?;
    let cover_bytes = std::fs::read(&cover_path).map_err(|e| format!("{cover_path}: {e}"))?;
    let (w, h, rgba) = gf_io::png::decode_rgba(&cover_bytes).map_err(|e| format!("{cover_path}: {e}"))?;
    let occluder_paths: Vec<String> = opts.get("occluder").map(|s| s.split(';').filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default();
    let mut occluders = Vec::new();
    for o in &occluder_paths {
        let (p, _, i) = scene_lod(o)?;
        occluders.push((p, i));
    }
    let normals = vertex_normals(&positions, &indices);
    let p = Params::default();
    let cards = [Cards { positions: &positions, uvs: &uvs, indices: &indices, alpha: Alpha { width: w, height: h, rgba: &rgba, channel } }];
    let solids: Vec<Solid> = occluders.iter().map(|(p, i)| Solid { positions: p, indices: i }).collect();
    let grid = Grid::new(&cards, &solids, &p)?;
    let field = hair_shadow::Field::bake(&grid, &p);
    let (sh, own_walk) = field.sample(&grid, &positions, &p);
    let strand = hair_shadow::strand_directions(&positions, &normals, &uvs, &indices);
    let n = positions.len();
    let mut v = [Vec::with_capacity(n * 4), Vec::with_capacity(n * 4), Vec::with_capacity(n * 4), Vec::with_capacity(n * 4)];
    for k in 0..n {
        let (c, nr, s) = (sh[k], normals[k], strand[k]);
        v[0].extend_from_slice(&[c[0], c[1], c[2], c[3]]);
        v[1].extend_from_slice(&[c[4], c[5], c[6], c[7]]);
        v[2].extend_from_slice(&[c[8], nr[0], nr[1], nr[2]]);
        v[3].extend_from_slice(&[s[0], s[1], s[2], if s == [0.0; 3] { 0.0 } else { 1.0 }]);
    }
    let mut cover_rgba = Vec::with_capacity(w * h * 4);
    for px in rgba.chunks_exact(4) {
        cover_rgba.extend_from_slice(&[255, 255, 255, px[channel]]);
    }
    let material = Material { name: "hair_cards".into(), base_color: [colour[0], colour[1], colour[2], 1.0], base_texture: Some(gf_io::png::rgba(w, h, &cover_rgba)?),
                              roughness: 0.6, double_sided: true, alpha_cutoff: Some(cutoff),
                              extension: Some(MaterialExtension { name: EXTENSION, value: extension_value(), textures: vec![] }), repeat: true, ..Default::default() };
    let lod = Lod { name: "HairCards".into(), positions, normals, uvs, indices, morphs: vec![], skin: None, material: Some(0),
                    custom: ATTRIBUTES.iter().zip(v).map(|(a, x)| (a.to_string(), x)).collect() };
    let (bytes, _) = gf_io::gltf::glb_with_root(&[], &[lod], &[], gf_io::gltf::Sparse::Never, json!({"tool": "gazeforge hair-shade"}), "gazeforge hair-shade", None, &[], &[material], None)?;
    std::fs::write(&out, &bytes).map_err(|e| format!("{out}: {e}"))?;
    let mut mean: Vec<f64> = sh.iter().map(|c| c[0] as f64 * 0.282095).collect();
    mean.sort_by(f64::total_cmp);
    let q = |f: f64| mean.get(((mean.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
    let channel_name = ["r", "g", "b", "a"][channel];
    Ok(json!({"ok": true, "command": "hair-shade", "out": out, "bytes": bytes.len(), "vertices": n, "own_walk_vertices": own_walk,
              "no_strand_direction": strand.iter().filter(|s| **s == [0.0; 3]).count(), "cover": {"path": cover_path, "size": [w, h], "channel": channel_name, "cutoff": cutoff},
              "occluders": occluder_paths, "grid": {"dims": grid.dims, "voxel_m": grid.voxel_m, "samples": grid.samples, "baked_cells": field.baked_cells()},
              "mean_transmittance_p10_p50_p90": [q(0.1), q(0.5), q(0.9)], "seconds": t0.elapsed().as_secs_f64(),
              "frame": "the cards file's own glTF frame and vertex order (one mesh: the vertices of its scene in node order); the output's material is the cover channel as alpha on white, times --colour",
              "limits": "the cards are taken as one rigid shape (no skin is written; vertex order is kept so that weights made for the cards file still fit); occluders farther than the margin outside the cards' box do not shadow"}))
}

pub(crate) fn extension_value() -> Value {
    json!({"version": 1, "model": "karis-2016",
           "attributes": {"sh0_3": ATTRIBUTES[0], "sh4_7": ATTRIBUTES[1], "sh8_normal": ATTRIBUTES[2], "strand": ATTRIBUTES[3]},
           "basis": "real spherical harmonics, bands 0 to 2, in the order y00, y1-1(y), y10(z), y11(x), y2-2(xy), y2-1(yz), y20(3z2-1), y21(xz), y22(x2-y2), of the bind-pose mesh space",
           "frame": "the bind-pose normal and the unit strand direction (dP/dv projected off the normal) of each vertex, to rotate a light into the bind pose",
           "strand_w": "the fourth value of the strand attribute: 0 when the vertex has no strand direction; otherwise 1 plus the vertex's distance in metres from its card's root (the card end nearer Head_LOD0; 1 alone, no distance, from hair-shade)",
           "sway": {"instance_uniform": "hair_sway", "type": "vec3, mesh model space, metres of offset per square metre of root distance",
                     "cap": "sway_max_angle (shader uniform, radians): no vertex moves farther than tan(cap) times its root distance",
                     "driver": "the addon's GazeForgeHairSway node: the apparent acceleration in the head bone's frame each physics step, minus gravity in that frame at the bind pose, through a damped spring, times gain"},
           "defaults": {"roughness": 0.4, "shift": 0.05, "specular": 1.0, "scatter": 0.35}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card_lod(name: &str, material: usize, z: f32) -> Lod {
        Lod {
            name: name.into(),
            positions: vec![[-0.05, -0.05, z], [0.05, -0.05, z], [0.05, 0.05, z], [-0.05, 0.05, z]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            morphs: vec![],
            skin: None,
            material: Some(material),
            custom: vec![],
        }
    }

    fn card_material(alpha: u8) -> Material {
        Material { name: "hair".into(), base_color: [1.0; 4], base_texture: Some(gf_io::png::rgba(1, 1, &[200, 120, 60, alpha]).unwrap()), double_sided: true, alpha_cutoff: Some(0.5), ..Default::default() }
    }

    #[test]
    fn cards_get_attributes_and_the_extension() {
        let mut materials = vec![Material { name: "skin".into(), ..Default::default() }, card_material(230)];
        let mut body = vec![card_lod("Hair_LOD0", 1, 0.0), card_lod("Hair_LOD0b", 1, 0.0), card_lod("Coat_LOD0", 0, 0.0), card_lod("Hair_LOD1", 1, 0.01)];
        let report = apply(&Options::new(), &mut [], &mut body, &mut materials).unwrap();
        assert_eq!(report["levels"].as_array().unwrap().len(), 2, "{report}");
        for i in [0, 3] {
            let names: Vec<&str> = body[i].custom.iter().map(|(n, _)| n.as_str()).collect();
            assert_eq!(names, ATTRIBUTES.to_vec());
            assert!(body[i].custom.iter().all(|(_, v)| v.len() == 16));
        }
        assert!(body[1].custom.is_empty() && body[2].custom.is_empty());
        assert_eq!(materials[1].extension.as_ref().map(|e| e.name), Some(EXTENSION));
        assert!(materials[0].extension.is_none());
        let again = apply(&Options::new(), &mut [], &mut body, &mut materials).unwrap();
        assert_eq!(again["levels"].as_array().unwrap().len(), 0, "a marked material is not a plain card material any more: {again}");
    }

    #[test]
    fn hair_shade_reads_cards_and_writes_shaded_cards() {
        let dir = std::env::temp_dir().join(format!("gf_hair_shade_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cards = card_lod("Cards", 0, 0.02);
        let head = Lod { name: "Head".into(), material: None, ..card_lod("Head", 0, 0.0) };
        let mat = Material { name: "m".into(), ..Default::default() };
        let write = |l: &Lod, name: &str| {
            let (b, _) = gf_io::gltf::glb_with_root(&[], std::slice::from_ref(l), &[], gf_io::gltf::Sparse::Never, json!({}), "t", None, &[], &[Material { name: "m".into(), ..Default::default() }], None).unwrap();
            let p = dir.join(name);
            std::fs::write(&p, b).unwrap();
            p.display().to_string()
        };
        let _ = &mat;
        let cards_path = write(&cards, "cards.glb");
        let head_path = write(&Lod { material: Some(0), ..head }, "head.glb");
        let cover = dir.join("cover.png");
        std::fs::write(&cover, gf_io::png::rgba(1, 1, &[230, 0, 0, 255]).unwrap()).unwrap();
        let out = dir.join("out.glb");
        let opts: Options = [("cards", cards_path.clone()), ("cover", cover.display().to_string()), ("channel", "r".into()), ("occluder", head_path), ("out", out.display().to_string())]
            .into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let r = shade_cards(&opts).unwrap();
        assert_eq!(r["vertices"], 4);
        let (doc, _) = gf_io::gltf::chunks(&std::fs::read(&out).unwrap()).unwrap();
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        for name in ATTRIBUTES {
            assert_eq!(doc["accessors"][attrs[name].as_u64().unwrap() as usize]["type"], "VEC4");
        }
        let (p_in, _, _) = scene_lod(&cards_path).unwrap();
        let (p_out, _, _) = scene_lod(&out.display().to_string()).unwrap();
        assert_eq!(p_in, p_out, "the vertex order and frame of the cards file are kept");
        assert_eq!(p_in[0], [-0.05, -0.05, 0.02], "glTF axes come back from the reader's z-up frame");
        let bad: Options = [("cards", cards_path), ("cover", cover.display().to_string()), ("channel", "x".into()), ("out", out.display().to_string())]
            .into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        assert!(shade_cards(&bad).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn off_changes_nothing() {
        let mut materials = vec![card_material(230)];
        let mut body = vec![card_lod("Hair_LOD0", 0, 0.0)];
        let opts: Options = [("hair-shading".to_string(), "off".to_string())].into();
        apply(&opts, &mut [], &mut body, &mut materials).unwrap();
        assert!(body[0].custom.is_empty() && materials[0].extension.is_none());
        let bad: Options = [("hair-shading".to_string(), "maybe".to_string())].into();
        assert!(apply(&bad, &mut [], &mut body, &mut materials).is_err());
    }

    #[test]
    fn written_glb_carries_vec4_attributes() {
        let mut materials = vec![card_material(230)];
        let mut body = vec![card_lod("Hair_LOD0", 0, 0.0)];
        apply(&Options::new(), &mut [], &mut body, &mut materials).unwrap();
        let (bytes, _) = gf_io::gltf::glb_with_root(&[], &body, &[], gf_io::gltf::Sparse::Never, json!({}), "test", None, &[], &materials, None).unwrap();
        let (doc, _) = gf_io::gltf::chunks(&bytes).unwrap();
        let attrs = &doc["meshes"][0]["primitives"][0]["attributes"];
        for name in ATTRIBUTES {
            let a = &doc["accessors"][attrs[name].as_u64().unwrap() as usize];
            assert_eq!(a["type"], "VEC4");
            assert_eq!(a["count"], 4);
        }
        assert_eq!(doc["materials"][0]["extensions"][EXTENSION]["version"], 1);
        assert!(doc["extensionsUsed"].as_array().unwrap().contains(&json!(EXTENSION)));
    }
}
