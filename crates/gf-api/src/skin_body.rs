use std::path::Path;
use std::time::Instant;

use gf_core::body::BodyPack;
use gf_core::skin_body as sb;
use gf_core::skin_follow as sf;
use gf_core::skin_map::{self, NONE, TexelMap};
use gf_core::skin_seam::{self as ss, Ring, Sample};
use gf_core::skin_texture::{SkinLook, SkinTextures};
use gf_core::{game_mesh, subdiv};
use gf_geom::Uv;
use gf_io::gltf;
use gf_io::store::Store;
use serde_json::{Value, json};

use crate::Ctx;
use crate::commands::{obj, shape, text};
use crate::error::ApiError;

type Point = [f64; 3];

const PAD: usize = 8;

pub struct HeadView<'a> {
    pub map: &'a TexelMap,
    pub albedo: &'a [u8],
    pub orm: &'a [u8],
    pub positions: &'a [Point],
    pub triangles: &'a [[u32; 3]],
    pub uvs: &'a [[Uv; 3]],
    pub kept: &'a [u32],
}

pub struct BodySkin {
    pub textures: SkinTextures,
    pub fit: ss::SeamFit,
    pub report: Value,
}

struct Surface {
    positions: Vec<Point>,
    triangles: Vec<[u32; 3]>,
    uvs: Vec<[Uv; 3]>,
    genital_from: usize,
}

fn gltf_v(uvs: &[[Uv; 3]]) -> Vec<[Uv; 3]> {
    uvs.iter().map(|t| t.map(|u| [u[0], 1.0 - u[1]])).collect()
}

fn surface(pack: &BodyPack) -> Result<Surface, String> {
    let (mesh, _) = pack.lod_mesh(0)?;
    let mut positions = mesh.positions;
    let mut triangles = mesh.triangles;
    let mut uvs = mesh.uvs;
    let genital_from = positions.len();
    if let Some(g) = pack.genital.as_ref().filter(|_| !pack.helpers.positions.is_empty()) {
        let base = g.positions(&pack.helpers);
        let l = subdiv::subdivide(&g.quads, &g.quad_uvs, base.len(), pack.fine.as_ref().map_or(2, |f| f.level))?;
        let points = l.stencil.apply(&base);
        let (mut tris, mut tuv) = subdiv::triangles(&l.quads, &l.uvs);
        let normals = game_mesh::game_normals(&points, &tris);
        let centre = gf_core::body::centroid(&points);
        let pelvis = pack.helpers.mean("joint-pelvis").unwrap_or([centre[0], centre[1] + 0.1, centre[2] + 0.1]);
        let out = [centre[0] - pelvis[0], centre[1] - pelvis[1], centre[2] - pelvis[2]];
        let facing: f64 = normals.iter().map(|n| n[0] * out[0] + n[1] * out[1] + n[2] * out[2]).sum();
        if facing < 0.0 {
            for (t, u) in tris.iter_mut().zip(tuv.iter_mut()) {
                t.swap(1, 2);
                u.swap(1, 2);
            }
        }
        let offset = positions.len() as u32;
        positions.extend(points);
        triangles.extend(tris.iter().map(|t| t.map(|v| v + offset)));
        uvs.extend(tuv);
    }
    Ok(Surface { positions, triangles, uvs: gltf_v(&uvs), genital_from })
}

fn body_ring(pack: &BodyPack) -> Ring {
    let (points, params): (Vec<Point>, Vec<f64>) = match &pack.fine {
        Some(f) => {
            let all = f.stencil.apply(&pack.mesh.positions);
            f.ring.iter().map(|r| (all[r.vertex as usize], r.param)).unzip()
        }
        None => pack.ring.iter().map(|r| (pack.mesh.positions[r.vertex as usize], r.param)).unzip(),
    };
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by(|&a, &b| params[a].total_cmp(&params[b]));
    Ring { points_mm: order.iter().map(|&i| points[i].map(|x| (x * 1000.0) as f32)).collect(), params: order.iter().map(|&i| params[i]).collect(), period: pack.period() }
}

fn mm(points: &[Point]) -> Vec<[f32; 3]> {
    points.iter().map(|p| p.map(|x| (x * 1000.0) as f32)).collect()
}

pub struct BodyWork {
    pub size: usize,
    pub map: TexelMap,
    surface: Surface,
    normals: Vec<Point>,
    regions: sb::BodyRegions,
    head_near: Vec<Option<ss::Near>>,
    body_near: Vec<Option<ss::Near>>,
    head_covered: Vec<bool>,
    head_mm: Vec<f32>,
    texel_mm: Vec<f32>,
    period: f64,
}

impl BodyWork {
    pub fn new(pack: &BodyPack, size: usize, head: &HeadView) -> Result<BodyWork, String> {
        let surface = surface(pack)?;
        let normals = game_mesh::game_normals(&surface.positions, &surface.triangles);
        let ring_b = body_ring(pack);
        let ring_m: Vec<Point> = ring_b.points_mm.iter().map(|p| p.map(|x| x as f64 / 1000.0)).collect();
        let regions = sb::regions(&surface.positions, &normals, &surface.triangles, &pack.helpers, surface.genital_from, &ring_m);
        let map = skin_map::build(&surface.uvs, size, PAD);
        let seam = gf_core::body::head_seam(pack, head.positions, head.triangles, head.kept)?;
        let ring_h = Ring { points_mm: seam.iter().map(|p| head.positions[p.vertex as usize].map(|x| (x * 1000.0) as f32)).collect(), params: seam.iter().map(|p| p.param).collect(), period: pack.period() };
        let head_near = ss::near(head.map, head.triangles, &mm(head.positions), &ring_h, ss::BAND_MM);
        let body_near = ss::near(&map, &surface.triangles, &mm(&surface.positions), &ring_b, ss::FADE_MM);
        let head_covered = head.map.triangle.iter().map(|&t| t != NONE).collect();
        let head_mm = sf::texel_mm(head.map, head.positions, head.triangles, head.uvs);
        let texel_mm = sf::texel_mm(&map, &surface.positions, &surface.triangles, &surface.uvs);
        Ok(BodyWork { size, map, surface, normals, regions, head_near, body_near, head_covered, head_mm, texel_mm, period: pack.period() })
    }

    pub fn region_picture(&self) -> Vec<u8> {
        sb::region_map(&self.map, &self.surface.triangles, &self.regions)
    }

    fn follow_face(&self, base: &mut sb::BodyBase, look: &SkinLook, head_albedo: &[u8], face: &[u32]) -> Option<sb::BodyFollow> {
        let (map, s) = (&self.map, &self.surface);
        let plain = sb::plain_texels(map, &s.triangles, &self.regions, s.genital_from);
        let body_mm = sf::median_mm(&self.texel_mm, &plain);
        let head_size = self.head_near.len().isqrt();
        let skin = sf::measure_face(head_albedo, &self.head_covered, &self.head_mm, head_size, face, Some(body_mm))?;
        let band: Vec<u32> = self.head_near.iter().enumerate().filter(|(k, n)| n.is_some() && self.head_covered[*k]).map(|(k, _)| k as u32).collect();
        let ring = sf::luminance_bands(head_albedo, &self.head_covered, head_size, &band, sf::median_mm(&self.head_mm, &band), Some(body_mm));
        let fade = |k: usize| ss::below_ring(self.body_near[k]);
        Some(sb::follow(base, map, &s.positions, &s.triangles, &self.texel_mm, look, &plain, &skin, ring, fade))
    }

    pub fn paint(&self, look: &SkinLook, head_albedo: &[u8], head_orm: &[u8], face: Option<&[u32]>) -> Result<BodySkin, String> {
        let started = Instant::now();
        if head_albedo.len() != self.head_near.len() * 4 {
            return Err(format!("the head albedo has {} texels, its texel map {}", head_albedo.len() / 4, self.head_near.len()));
        }
        let (map, s, size) = (&self.map, &self.surface, self.size);
        let mut base = sb::generate(map, &s.positions, &self.normals, &s.triangles, &s.uvs, &self.regions, look, s.genital_from);
        let followed = face.and_then(|f| self.follow_face(&mut base, look, head_albedo, f));
        let head_samples: Vec<Sample> = self.head_near.iter().enumerate().filter_map(|(k, n)| n.map(|n| (n.param, ss::srgb8_linear(&head_albedo[k * 4..k * 4 + 3])))).collect();
        let in_band = |k: usize, n: &Option<ss::Near>| n.filter(|n| n.mm <= ss::BAND_MM && map.triangle[k] != NONE);
        let body_before: Vec<Sample> = self.body_near.iter().enumerate().filter_map(|(k, n)| in_band(k, n).map(|n| (n.param, base.linear[k]))).collect();
        let fitted = match &followed {
            Some(f) => ss::fit_with_gain(&head_samples, &body_before, self.period, f.gain),
            None => ss::fit(&head_samples, &body_before, self.period),
        };
        let fit = fitted.clone().unwrap_or_else(|| ss::SeamFit::identity(self.period));
        let mean = |v: Vec<f32>| (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32);
        let head_rough = if head_orm.len() == self.head_near.len() * 3 {
            mean(self.head_near.iter().enumerate().filter(|(_, n)| n.is_some()).map(|(k, _)| head_orm[k * 3 + 1] as f32 / 255.0).collect())
        } else {
            None
        };
        let body_rough = mean(self.body_near.iter().enumerate().filter(|(k, n)| in_band(*k, n).is_some()).map(|(k, _)| base.orm[k * 3 + 1] as f32 / 255.0).collect());
        let offset = match (head_rough, body_rough) {
            (Some(h), Some(b)) => h - b,
            _ => 0.0,
        };
        let textures = sb::finish(
            &base,
            map,
            |k| {
                let src = map.source[k];
                fit.gain_at(if src == NONE { None } else { self.body_near[src as usize] })
            },
            offset,
        );
        let body_rough_after = mean(self.body_near.iter().enumerate().filter(|(k, n)| in_band(*k, n).is_some()).map(|(k, _)| textures.orm[k * 3 + 1] as f32 / 255.0).collect());
        let body_after: Vec<Sample> = self
            .body_near
            .iter()
            .enumerate()
            .filter_map(|(k, n)| in_band(k, n).map(|n| (n.param, ss::srgb8_linear(&textures.albedo[k * 4..k * 4 + 3]))))
            .collect();
        let de = |a: &[Sample], b: &[Sample]| -> Option<f64> { Some(ss::delta_e2000(ss::side_mean(a)?.lab, ss::side_mean(b)?.lab)) };
        let sectors: Vec<Option<f64>> = ss::sector_delta(&head_samples, &body_after, self.period);
        let mut known: Vec<f64> = sectors.iter().flatten().copied().collect();
        known.sort_by(f64::total_cmp);
        let genital_texels = (0..size * size).filter(|&k| map.triangle[k] != NONE && s.triangles[map.triangle[k] as usize][0] as usize >= s.genital_from).count();
        let regions = &self.regions;
        let report = json!({
            "size": size, "covered_fraction": map.covered() as f64 / (size * size) as f64, "look": look.id,
            "regions": {"names": sb::NAMES, "sides": regions.sides, "vertices_over_half": sb::NAMES.iter().enumerate().map(|(r, n)| (n.to_string(), json!(regions.weights.iter().filter(|w| w[r] > 0.5).count()))).collect::<serde_json::Map<String, Value>>()},
            "genitals": {"in_texture": s.genital_from < s.positions.len(), "texels": genital_texels},
            "seam": {"band_mm": ss::BAND_MM, "fade_mm": ss::FADE_MM, "sectors": ss::SECTORS,
                     "fitted": fitted.is_some(), "head": ss::side_mean(&head_samples), "body_before": ss::side_mean(&body_before), "body_after": ss::side_mean(&body_after),
                     "delta_e2000_before": de(&head_samples, &body_before), "delta_e2000_after": de(&head_samples, &body_after),
                     "sector_delta_e2000_after": {"max": known.last(), "median": known.get(known.len() / 2), "per_sector": sectors},
                     "gain": fit.gain, "sector_gains": fit.sectors,
                     "roughness": {"head": head_rough, "body_before": body_rough, "offset": offset, "body_after": body_rough_after,
                                   "meaning": "mean roughness (the ORM's green channel) in the same bands; the body's whole roughness map is shifted by offset, so the specular sheen does not change at the seam; no head ORM means no shift"},
                     "method": if followed.is_some() {
                         "the head's albedo (before layers) within band_mm of the neck seam on the neutral head, against the body's within band_mm of its neck ring on the neutral body, compared as mean CIELAB (D65) by CIEDE2000; the body's linear colour is multiplied by the face gain (face.gain: the face's median colour over the body's plain skin), then per sector of the ring by a gain fitted so each sector's means agree, fading to the face gain over fade_mm from the ring"
                     } else {
                         "the head's albedo (before layers) within band_mm of the neck seam on the neutral head, against the body's within band_mm of its neck ring on the neutral body, compared as mean CIELAB (D65) by CIEDE2000; the body's linear colour is multiplied by one gain fitted so the means agree, then per sector of the ring by a gain that fades to the global one over fade_mm from the ring"
                     }},
            "face": followed.as_ref().map(|f| json!({
                "tone": f.face.tone, "tone_lab": ss::lab(f.face.tone), "face_texels": f.face.texels, "face_texel_mm": f.face.texel_mm, "measured_at_mm": f.face.measured_at_mm,
                "face_bands": f.face.bands, "ring_bands": f.ring, "body_bands_before": f.existing, "pattern_bands": f.pattern,
                "fine_amount": f.fine_amount, "mid_amount": f.mid_amount, "plain_texels": f.plain_texels, "body_texel_mm": f.texel_mm,
                "plain_tone_before": f.plain_tone, "gain": f.gain,
                "detail_share": sf::DETAIL_SHARE, "mid_share": sf::MID_SHARE,
                "meaning": "the face's photo skin (cheek and forehead texels; with a confidence map only where it is at least 0.9) sets the body's tone (its median colour over the body's plain skin, palms, soles, knuckles, elbows, knees and genitals left out) and its texture: bands are the standard deviations of ln(luminance) between Gaussian blurs of 0.5 and 2.5 mm (fine) and 2.5 and 10 mm (mid), the face's measured at the body's texel size; the body gets procedural detail so its own bands reach detail_share and mid_share of the face's, from the head's level at the neck seam (ring_bands) to that over fade_mm"
            })),
            "seconds": started.elapsed().as_secs_f64(),
        });
        Ok(BodySkin { textures, fit, report })
    }
}

pub fn body_skin(pack: &BodyPack, look: &SkinLook, size: usize, head: &HeadView, face: Option<&[u32]>) -> Result<BodySkin, String> {
    let started = Instant::now();
    let work = BodyWork::new(pack, size, head)?;
    let mut made = work.paint(look, head.albedo, head.orm, face)?;
    made.report["seconds"] = json!(started.elapsed().as_secs_f64());
    Ok(made)
}

pub fn material(skin: &BodySkin) -> Result<gltf::Material, String> {
    let t = &skin.textures;
    let png = |rgba: &[u8]| gf_io::png::rgba(t.size, t.size, rgba);
    let rgba = |rgb: &[u8]| -> Vec<u8> { rgb.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() };
    Ok(gltf::Material {
        name: "body_skin".into(),
        base_color: [1.0; 4],
        base_texture: Some(png(&t.albedo)?),
        normal_texture: Some(png(&rgba(&t.normal))?),
        orm_texture: Some(png(&rgba(&t.orm))?),
        metallic: 0.0,
        roughness: 1.0,
        transmission: None,
        ior: None,
        blend: false,
        alpha_cutoff: None,
        double_sided: false,
        extension: None,
        ..Default::default()
    })
}

pub fn flip_rows(rgba: &[u8], size: usize) -> Vec<u8> {
    rgba.chunks(size * 4).rev().flatten().copied().collect()
}

pub fn input() -> Value {
    obj(
        json!({"store": {"type": "string", "minLength": 1},
               "game": {"type": "string", "minLength": 1, "description": "the game base of the head the body meets"},
               "body": {"type": "string", "minLength": 1, "description": "a body pack in the store (a spec's body.pack)"},
               "look": {"type": "string", "minLength": 1, "description": "a preset of skin.models; default medium-warm"},
               "skin": {"type": "object", "description": "fields that override the preset's, as in skin.generate"},
               "landmarks": {"type": "string", "minLength": 1, "description": "the base's landmark table (path), to generate the head of the look when head_albedo is not given, and to find the face for follow_face"},
               "head_albedo": {"type": "string", "minLength": 1, "description": "a head albedo PNG on the game base's UVs (for example skin.project's albedo): the body's tone is fitted to it at the neck seam; default the look's own head"},
               "head_orm": {"type": "string", "minLength": 1, "description": "with head_albedo: the head's ORM PNG (roughness in green), to match the body's roughness at the seam; without it the roughness is not shifted"},
               "follow_face": {"type": "boolean", "description": "with head_albedo and landmarks: the body takes the face's tone and texture, as an export does for a skin with a photo base (default false: fitted at the neck seam only)"},
               "head_confidence": {"type": "string", "minLength": 1, "description": "with follow_face: the photo's confidence PNG on the head albedo's UVs; the face is read only where it is at least 0.9"},
               "size": {"type": "integer", "minimum": 256, "maximum": 8192, "description": "body texture edge in pixels, default 2048"},
               "regions": {"type": "boolean", "description": "also write body.regions.png: each texel coloured by its body regions (palms, soles, knuckles, elbows, knees, genitals)"},
               "out": {"type": "string", "minLength": 1, "description": "folder; writes body.albedo.png, body.normal.png and body.orm.png"}}),
        &["store", "game", "body", "out"],
    )
}

pub fn output() -> Value {
    shape(json!({"albedo": {"type": "string"}, "normal": {"type": "string"}, "orm": {"type": "string"}, "regions": {"type": ["string", "null"]},
                 "report": {"type": "object"}, "seconds": {"type": "number"}}))
}

pub fn run(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let started = Instant::now();
    let look = crate::skin::resolve_look(input)?;
    let size = input.get("size").and_then(Value::as_u64).map_or(crate::skin::DEFAULT_SIZE, |s| s as usize);
    let root = text(input, "store");
    if !Path::new(root).join("game").is_dir() {
        return Err(ApiError::not_found(format!("{root}: not a store (no game folder)")));
    }
    let store = Store::open(Path::new(root)).map_err(ApiError::not_found)?;
    let (manifest, mesh) = store.load_game(text(input, "game")).map_err(ApiError::not_found)?;
    let (_, dense) = store.load_pack(&manifest.pack).map_err(ApiError::not_found)?;
    let (_, pack) = store.load_body(text(input, "body")).map_err(ApiError::not_found)?;
    let positions: Vec<Point> = mesh.kept.iter().map(|&k| dense.positions[k as usize]).collect();
    let (head_size, albedo, orm, source) = match input.get("head_albedo").and_then(Value::as_str) {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|e| ApiError::invalid(format!("{path}: {e}")))?;
            let (w, h, rgba) = gf_io::png::decode_rgba(&bytes).map_err(|e| ApiError::invalid(format!("{path}: {e}")))?;
            if w != h {
                return Err(ApiError::invalid(format!("{path} is {w} x {h}; a head albedo is square, on the game base's UVs")));
            }
            let orm = match input.get("head_orm").and_then(Value::as_str) {
                Some(o) => {
                    let bytes = std::fs::read(o).map_err(|e| ApiError::invalid(format!("{o}: {e}")))?;
                    let (ow, oh, px) = gf_io::png::decode_rgba(&bytes).map_err(|e| ApiError::invalid(format!("{o}: {e}")))?;
                    if (ow, oh) != (w, h) {
                        return Err(ApiError::invalid(format!("{o} is {ow} x {oh}; the head albedo is {w} x {h}")));
                    }
                    px.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
                }
                None => Vec::new(),
            };
            (w, rgba, orm, json!({"head_albedo": path, "head_orm": input.get("head_orm")}))
        }
        None => {
            let lm = input.get("landmarks").and_then(Value::as_str).ok_or_else(|| ApiError::invalid("pass landmarks (to generate the look's head) or head_albedo"))?;
            let landmarks = crate::skin::read_landmarks(Path::new(lm), &dense.positions)?;
            let normals = game_mesh::game_normals(&positions, &mesh.triangles);
            let regions = gf_core::skin_regions::build(&positions, &normals, &mesh.triangles, &landmarks).map_err(ApiError::invalid)?;
            let map = skin_map::build(&mesh.triangle_uvs, size, PAD);
            let tex = gf_core::skin_texture::generate(&map, &positions, &normals, &mesh.triangles, &mesh.triangle_uvs, &regions, &look);
            (size, tex.albedo, tex.orm, json!({"head": "the look's generated head"}))
        }
    };
    let head_map = skin_map::build(&mesh.triangle_uvs, head_size, PAD);
    let face = match input.get("follow_face").and_then(Value::as_bool) {
        Some(true) => {
            let (Some(lm), Some(_)) = (input.get("landmarks").and_then(Value::as_str), input.get("head_albedo")) else {
                return Err(ApiError::invalid("follow_face needs head_albedo and landmarks"));
            };
            let landmarks = crate::skin::read_landmarks(Path::new(lm), &dense.positions)?;
            let normals = game_mesh::game_normals(&positions, &mesh.triangles);
            let regions = gf_core::skin_regions::build(&positions, &normals, &mesh.triangles, &landmarks).map_err(ApiError::invalid)?;
            let confidence = match input.get("head_confidence").and_then(Value::as_str) {
                Some(c) => {
                    let bytes = std::fs::read(c).map_err(|e| ApiError::invalid(format!("{c}: {e}")))?;
                    let (cw, ch, px) = gf_io::png::decode_rgba(&bytes).map_err(|e| ApiError::invalid(format!("{c}: {e}")))?;
                    if (cw, ch) != (head_size, head_size) {
                        return Err(ApiError::invalid(format!("{c} is {cw} x {ch}; the head albedo is {head_size} x {head_size}")));
                    }
                    Some(px.chunks(4).map(|p| p[0] as f32 / 255.0).collect::<Vec<f32>>())
                }
                None => None,
            };
            Some(sf::face_texels(&head_map, &mesh.triangles, &regions, confidence.as_deref()))
        }
        _ => None,
    };
    let view = HeadView { map: &head_map, albedo: &albedo, orm: &orm, positions: &positions, triangles: &mesh.triangles, uvs: &mesh.triangle_uvs, kept: &mesh.kept };
    let work = BodyWork::new(&pack, size, &view).map_err(ApiError::invalid)?;
    let made = work.paint(&look, &albedo, &orm, face.as_deref()).map_err(ApiError::invalid)?;
    let out = Path::new(text(input, "out"));
    std::fs::create_dir_all(out).map_err(|e| ApiError::invalid(format!("{}: {e}", out.display())))?;
    let rgba = |rgb: &[u8]| -> Vec<u8> { rgb.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() };
    let write = |name: &str, pixels: &[u8]| -> Result<String, ApiError> {
        let path = out.join(name);
        let png = gf_io::png::rgba(size, size, pixels).map_err(ApiError::internal)?;
        std::fs::write(&path, png).map_err(|e| ApiError::invalid(format!("{}: {e}", path.display())))?;
        Ok(path.display().to_string())
    };
    let t = &made.textures;
    let albedo_path = write("body.albedo.png", &t.albedo)?;
    let normal_path = write("body.normal.png", &rgba(&t.normal))?;
    let orm_path = write("body.orm.png", &rgba(&t.orm))?;
    let regions_path = match input.get("regions").and_then(Value::as_bool) {
        Some(true) => Some(write("body.regions.png", &work.region_picture())?),
        _ => None,
    };
    let mut report = made.report;
    report["source"] = source;
    Ok(json!({"albedo": albedo_path, "normal": normal_path, "orm": orm_path, "regions": regions_path, "report": report, "seconds": started.elapsed().as_secs_f64()}))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use crate::error::Code;
    use crate::{Ctx, call, error_code};

    #[test]
    fn flipping_rows_reverses_the_image_rows_only() {
        let rgba: Vec<u8> = (0..2 * 2 * 4).map(|x| x as u8).collect();
        let flipped = super::flip_rows(&rgba, 2);
        assert_eq!(&flipped[..8], &rgba[8..]);
        assert_eq!(&flipped[8..], &rgba[..8]);
        assert_eq!(super::flip_rows(&flipped, 2), rgba);
    }

    #[test]
    fn skin_body_refuses_a_missing_store_and_a_bad_size() {
        let ctx = Ctx { jobs_dir: std::env::temp_dir(), exe: PathBuf::from("x"), job_id: None, projects: std::env::temp_dir() };
        let store = std::env::temp_dir().join("gf_skin_body_test_store");
        let _ = std::fs::remove_dir_all(&store);
        let input = json!({"store": store.display().to_string(), "game": "sha256:00", "body": "sha256:01", "out": std::env::temp_dir().join("gf_skin_body_out").display().to_string()});
        let r = call(&ctx, "skin.body", &input);
        assert_eq!(error_code(&r), Some(Code::NotFound), "{r}");
        assert!(!store.exists(), "a missing store was created");
        let mut big = input.clone();
        big["size"] = json!(16384);
        let r = call(&ctx, "skin.body", &big);
        assert_eq!(error_code(&r), Some(Code::InvalidInput), "{r}");
    }
}
