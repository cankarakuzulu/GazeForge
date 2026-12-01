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
    lod.indices.len() % 3 == 0 && lod.indices.iter().all(|&i| (i as usize) < lod.positions.len()) && lod.uvs.len() == lod.positions.len() && lod.normals.len() == lod.positions.len()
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
        Cards { positions: &l.positions, uvs: &l.uvs, indices: &l.indices, alpha: Alpha { width: *w, height: *h, rgba } }
    }).collect();
    let solid_lods: Vec<&Lod> = head.iter().chain(body.iter()).filter(|l| l.name == "Head_LOD0" || l.name == "Body_LOD0").filter(|l| indices_ok(l)).collect();
    let solids: Vec<Solid> = solid_lods.iter().map(|l| Solid { positions: &l.positions, indices: &l.indices }).collect();
    let solid_names: Vec<&str> = solid_lods.iter().map(|l| l.name.as_str()).collect();
    let grid = Grid::new(&cards, &solids, &p)?;
    let field = hair_shadow::Field::bake(&grid, &p);
    let grid_row = json!({"dims": grid.dims, "voxel_m": grid.voxel_m, "lo": grid.lo, "samples": grid.samples, "occluders": solid_names, "baked_cells": field.baked_cells()});
    
    drop(cards);
    let mut rows = Vec::new();
    let mut marked: Vec<usize> = Vec::new();
    for &i in &cards_at {
        let l = &body[i];
        let (sh, own_walk) = field.sample(&grid, &l.positions, &p);
        let strand = hair_shadow::strand_directions(&l.positions, &l.normals, &l.uvs, &l.indices);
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
            v[3].extend_from_slice(&[s[0], s[1], s[2], if s == [0.0; 3] { 0.0 } else { 1.0 }]);
            mean.push(c[0] as f64 * 0.282095);
        }
        mean.sort_by(f64::total_cmp);
        let q = |f: f64| mean.get(((mean.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
        rows.push(json!({"lod": l.name, "vertices": n, "mean_transmittance_p10_p50_p90": [q(0.1), q(0.5), q(0.9)],
                         "no_strand_direction": strand.iter().filter(|s| **s == [0.0; 3]).count(),
                         "own_walk_vertices": own_walk}));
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

fn extension_value() -> Value {
    json!({"version": 1, "model": "karis-2016",
           "attributes": {"sh0_3": ATTRIBUTES[0], "sh4_7": ATTRIBUTES[1], "sh8_normal": ATTRIBUTES[2], "strand": ATTRIBUTES[3]},
           "basis": "real spherical harmonics, bands 0 to 2, in the order y00, y1-1(y), y10(z), y11(x), y2-2(xy), y2-1(yz), y20(3z2-1), y21(xz), y22(x2-y2), of the bind-pose mesh space",
           "frame": "the bind-pose normal and the unit strand direction (dP/dv projected off the normal) of each vertex, to rotate a light into the bind pose",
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
