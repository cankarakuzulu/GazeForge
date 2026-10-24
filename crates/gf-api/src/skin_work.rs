use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde_json::{Value, json};

use gf_core::skin_authored::{self as sa, Grid, Images};
use gf_core::skin_layers::{self as sl, SkinLayer, SkinPhoto, SkinSpec, Texel};
use gf_core::skin_map::{NONE, TexelMap};
use gf_core::skin_regions::Regions;
use gf_core::skin_texture::{self as st, SkinLook, SkinTextures, to_linear, to_srgb};
use gf_core::{game_mesh, skin_map, skin_regions};
use gf_geom::Uv;
use gf_geom::decimate::Decimated;
use gf_io::store::Store;

use crate::Ctx;
use crate::commands::{obj, shape, text};
use crate::error::ApiError;
use crate::skin::{GRID_MM, parse_landmarks, stamp_images};

const PAD: usize = 8;
pub const PREVIEW_SIZE: usize = 1024;

static PREVIEW: OnceLock<Mutex<Option<(String, SkinWork)>>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dirty {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

impl Dirty {
    pub fn full(size: usize) -> Dirty {
        Dirty { x0: 0, y0: 0, x1: size, y1: size }
    }

    pub fn union(self, o: Dirty) -> Dirty {
        Dirty { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
}

struct LayerCache {
    key: String,
    authored: String,
    procedural: Vec<f32>,
    values: Vec<f32>,
    bytes: Vec<u8>,
}

pub struct SkinWork {
    pub size: usize,
    pub landmarks_ref: String,
    pub map: TexelMap,
    pub positions: Vec<[f64; 3]>,
    pub normals: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    uvs: Vec<[Uv; 3]>,
    regions: Regions,
    landmarks: BTreeMap<usize, [f64; 3]>,
    texels: Vec<Option<Texel>>,
    grid: Grid,
    look: Option<SkinLook>,
    photo: Option<SkinPhoto>,
    pub photo_report: Value,
    pub follow_report: Value,
    face: Option<Vec<u32>>,
    base: SkinTextures,
    base_linear: Vec<[f32; 3]>,
    layers: Vec<LayerCache>,
    images: Images,
    pads: Vec<(u32, u32)>,
    pub albedo: Vec<u8>,
    pub roughness: Vec<u8>,
    kept: Vec<u32>,
    pub body: Option<BodyPreview>,
    pub body_failed: Option<(String, String)>,
}

pub struct BodyPreview {
    pub pack: String,
    work: crate::skin_body::BodyWork,
    look: Option<SkinLook>,
    photo: Option<SkinPhoto>,
    pub albedo: Vec<u8>,
    pub report: Value,
    pub revision: u64,
}

static BODY_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn layer_key(l: &SkinLayer) -> String {
    format!("{}/{}/{}/{}", l.kind, l.style, l.seed, l.is_procedural())
}

fn authored_key(l: &SkinLayer) -> String {
    let v = serde_json::json!({"marks": l.marks});
    gf_core::hash::sha256_hex(&serde_json::to_vec(&v).unwrap_or_default())
}

impl SkinWork {
    pub fn new(store: &Store, skin: &SkinSpec, size: usize, dense: &[[f64; 3]], mesh: &Decimated) -> Result<SkinWork, String> {
        let raw = store.get_ref(&skin.landmarks).map_err(|e| format!("skin.landmarks: {e}"))?;
        let landmarks = parse_landmarks(&raw, dense).map_err(|e| format!("skin.landmarks: {e}"))?;
        let positions: Vec<[f64; 3]> = mesh.kept.iter().map(|&k| dense[k as usize]).collect();
        let normals = game_mesh::game_normals(&positions, &mesh.triangles);
        let regions = skin_regions::build(&positions, &normals, &mesh.triangles, &landmarks)?;
        let map = skin_map::build(&mesh.triangle_uvs, size, PAD);
        let texels = {
            let surface = sl::Surface { map: &map, positions: &positions, normals: &normals, triangles: &mesh.triangles, uvs: &mesh.triangle_uvs, regions: &regions, landmarks: &landmarks };
            sl::texels(&surface)
        };
        let grid = Grid::new(&texels, GRID_MM);
        let pads = (0..size * size).filter(|&k| map.triangle[k] == NONE && map.source[k] != NONE).map(|k| (k as u32, map.source[k])).collect();
        let mut work = SkinWork {
            size,
            landmarks_ref: skin.landmarks.clone(),
            positions,
            normals,
            triangles: mesh.triangles.clone(),
            uvs: mesh.triangle_uvs.clone(),
            regions,
            landmarks,
            texels,
            grid,
            look: None,
            photo: None,
            photo_report: Value::Null,
            follow_report: Value::Null,
            face: None,
            base: SkinTextures { size, albedo: Vec::new(), normal: Vec::new(), orm: Vec::new() },
            base_linear: Vec::new(),
            layers: Vec::new(),
            images: Images::new(),
            pads,
            albedo: vec![0; size * size * 4],
            roughness: vec![0; size * size],
            kept: mesh.kept.clone(),
            body: None,
            body_failed: None,
            map,
        };
        work.sync(store, skin)?;
        Ok(work)
    }

    fn surface(&self) -> sl::Surface<'_> {
        sl::Surface { map: &self.map, positions: &self.positions, normals: &self.normals, triangles: &self.triangles, uvs: &self.uvs, regions: &self.regions, landmarks: &self.landmarks }
    }

    pub fn sync(&mut self, store: &Store, skin: &SkinSpec) -> Result<Dirty, String> {
        if self.look.as_ref() != Some(&skin.look) || self.photo != skin.photo {
            let mut base = st::generate(&self.map, &self.positions, &self.normals, &self.triangles, &self.uvs, &self.regions, &skin.look);
            let (report, followed) = match &skin.photo {
                Some(p) => {
                    let images = crate::skin::load_photo(store, p, &self.map, &self.uvs)?;
                    let look_albedo = base.albedo.clone();
                    crate::skin::apply_photo(&mut base, &images);
                    let followed = crate::skin::follow_face(&mut base, &look_albedo, Some(&images), &self.map, &self.positions, &self.triangles, &self.uvs, &self.regions, &skin.look);
                    (images.report, followed)
                }
                None => (Value::Null, crate::skin::Followed { face: None, report: Value::Null }),
            };
            self.face = followed.face;
            self.follow_report = followed.report;
            self.base_linear = base.albedo.chunks_exact(4).map(|p| [0, 1, 2].map(|j| to_linear(p[j] as f32 / 255.0))).collect();
            self.base = base;
            self.look = Some(skin.look.clone());
            self.photo = skin.photo.clone();
            self.photo_report = report;
        }
        for (key, image) in stamp_images(store, skin)? {
            self.images.entry(key).or_insert(image);
        }
        let mut layers = Vec::with_capacity(skin.layers.len());
        let mut old: Vec<Option<LayerCache>> = std::mem::take(&mut self.layers).into_iter().map(Some).collect();
        for layer in &skin.layers {
            let key = layer_key(layer);
            let authored = authored_key(layer);
            if let Some(slot) = old.iter_mut().find(|c| c.as_ref().is_some_and(|c| c.key == key && c.authored == authored)) {
                layers.push(slot.take().expect("found above"));
                continue;
            }
            let procedural = match old.iter_mut().find(|c| c.as_ref().is_some_and(|c| c.key == key)) {
                Some(slot) => slot.take().map(|c| c.procedural).unwrap_or_default(),
                None => sl::procedural(&self.surface(), &self.texels, layer)?,
            };
            let mut values = procedural.clone();
            sa::apply(&mut values, &self.texels, &self.grid, layer, &self.images, None)?;
            let bytes = sl::bytes(&self.map, &values);
            layers.push(LayerCache { key, authored, procedural, values, bytes });
        }
        self.layers = layers;
        self.composite(skin, None);
        Ok(Dirty::full(self.size))
    }

    pub fn repaint(&mut self, skin: &SkinSpec, index: usize, region: ([f32; 3], [f32; 3])) -> Result<Option<Dirty>, String> {
        let layer = skin.layers.get(index).ok_or_else(|| format!("no layer {index}"))?;
        let cache = self.layers.get_mut(index).ok_or_else(|| format!("layer {index} is not synced"))?;
        if cache.key != layer_key(layer) {
            return Err(format!("layer {index} changed since the last sync"));
        }
        let touched = sa::region_texels(&self.grid, &self.texels, region);
        let backup: Vec<f32> = touched.iter().map(|&k| cache.values[k as usize]).collect();
        for &k in &touched {
            cache.values[k as usize] = cache.procedural[k as usize];
        }
        if let Err(e) = sa::apply(&mut cache.values, &self.texels, &self.grid, layer, &self.images, Some(region)) {
            for (&k, v) in touched.iter().zip(backup) {
                cache.values[k as usize] = v;
            }
            return Err(e);
        }
        cache.authored = authored_key(layer);
        if touched.is_empty() {
            return Ok(None);
        }
        let mut set = vec![false; self.size * self.size];
        for &k in &touched {
            set[k as usize] = true;
            cache.bytes[k as usize] = (cache.values[k as usize].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
        for &(pad, src) in &self.pads {
            if set[src as usize] {
                cache.bytes[pad as usize] = cache.bytes[src as usize];
                set[pad as usize] = true;
            }
        }
        let dirty = self.composite(skin, Some(&set));
        Ok(dirty)
    }

    pub fn composite(&mut self, skin: &SkinSpec, only: Option<&[bool]>) -> Option<Dirty> {
        let responses: Vec<Option<sl::Response>> = skin.layers.iter().map(|l| l.response()).collect();
        let n = self.size * self.size;
        let mut dirty: Option<Dirty> = None;
        for k in 0..n {
            if only.is_some_and(|s| !s[k]) {
                continue;
            }
            let src = self.map.source[k];
            if src == NONE {
                self.albedo[k * 4..k * 4 + 4].copy_from_slice(&self.base.albedo[k * 4..k * 4 + 4]);
                self.roughness[k] = self.base.orm[k * 3 + 1];
                continue;
            }
            let mut c = self.base_linear[k];
            let mut r = self.base.orm[k * 3 + 1] as f32 / 255.0;
            for ((layer, response), cache) in skin.layers.iter().zip(&responses).zip(&self.layers) {
                let Some(resp) = response else { continue };
                let a = sl::coverage(cache.bytes[k], layer.amount as f32, resp.spread) * resp.opacity;
                if a <= 0.0 {
                    continue;
                }
                let v = layer.variant as f32;
                let (colour, rough) = match resp.variant {
                    Some((_, vc, vr)) => ([0, 1, 2].map(|j| resp.colour[j] + (vc[j] - resp.colour[j]) * v), resp.roughness + (vr - resp.roughness) * v),
                    None => (resp.colour, resp.roughness),
                };
                c = [0, 1, 2].map(|j| c[j] + (colour[j] - c[j]) * a);
                r += (rough - r) * a;
            }
            for (j, v) in c.iter().enumerate() {
                self.albedo[k * 4 + j] = (to_srgb(*v) * 255.0 + 0.5) as u8;
            }
            self.albedo[k * 4 + 3] = 255;
            self.roughness[k] = (r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            if only.is_some() {
                let (x, y) = (k % self.size, k / self.size);
                let d = Dirty { x0: x, y0: y, x1: x + 1, y1: y + 1 };
                dirty = Some(dirty.map_or(d, |o| o.union(d)));
            }
        }
        if only.is_none() { Some(Dirty::full(self.size)) } else { dirty }
    }

    pub fn sync_body_kept(&mut self, store: &Store, pack: Option<&str>) -> bool {
        match self.sync_body(store, pack) {
            Ok(repainted) => {
                self.body_failed = None;
                repainted
            }
            Err(e) => {
                self.body = None;
                self.body_failed = pack.map(|p| (p.to_string(), e));
                false
            }
        }
    }

    pub fn sync_body(&mut self, store: &Store, pack: Option<&str>) -> Result<bool, String> {
        let Some(reference) = pack else {
            return Ok(self.body.take().is_some());
        };
        if self.body.as_ref().is_none_or(|b| b.pack != reference) {
            let (_, neutral) = store.load_body(reference)?;
            let view = crate::skin_body::HeadView { map: &self.map, albedo: &self.base.albedo, orm: &self.base.orm, positions: &self.positions, triangles: &self.triangles, uvs: &self.uvs, kept: &self.kept };
            let work = crate::skin_body::BodyWork::new(&neutral, self.size, &view)?;
            self.body = Some(BodyPreview { pack: reference.to_string(), work, look: None, photo: None, albedo: Vec::new(), report: Value::Null, revision: 0 });
        }
        let body = self.body.as_mut().expect("set above");
        if body.look.as_ref() == self.look.as_ref() && body.look.is_some() && body.photo == self.photo {
            return Ok(false);
        }
        let look = self.look.clone().ok_or("the skin has no look yet")?;
        let made = body.work.paint(&look, &self.base.albedo, &self.base.orm, self.face.as_deref())?;
        body.albedo = crate::skin_body::flip_rows(&made.textures.albedo, made.textures.size);
        body.report = made.report;
        body.revision = BODY_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        body.look = Some(look);
        body.photo = self.photo.clone();
        Ok(true)
    }

    pub fn mask(&self, index: usize) -> Option<&[u8]> {
        self.layers.get(index).map(|c| c.bytes.as_slice())
    }

    pub fn neutral_point(&self, tri: [u32; 3], bary: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
        let p = tri.map(|i| self.positions.get(i as usize).copied());
        let n = tri.map(|i| self.normals.get(i as usize).copied());
        let (Some(a), Some(b), Some(c)) = (p[0], p[1], p[2]) else { return None };
        let (Some(na), Some(nb), Some(nc)) = (n[0], n[1], n[2]) else { return None };
        let mm = [0, 1, 2].map(|k| (bary[0] * a[k] + bary[1] * b[k] + bary[2] * c[k]) * 1000.0);
        let nn = [0, 1, 2].map(|k| bary[0] * na[k] + bary[1] * nb[k] + bary[2] * nc[k]);
        let l = (nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).sqrt().max(1e-12);
        Some((mm, nn.map(|x| x / l)))
    }

    pub fn stamp_box(&self, stamp: &gf_core::skin_authored::Stamp) -> Option<([f32; 3], [f32; 3])> {
        self.images.get(&(stamp.image.clone(), stamp.channel.clone())).map(|img| sa::stamp_box(stamp, img))
    }

    pub fn load_stamp(&mut self, store: &Store, image: &str, channel: &str) -> Result<(), String> {
        let key = (image.to_string(), channel.to_string());
        if self.images.contains_key(&key) {
            return Ok(());
        }
        let bytes = store.get_ref(image)?;
        let (w, h, rgba) = gf_io::png::decode_rgba(&bytes)?;
        self.images.insert(key, sa::Grey::from_rgba(w, h, &rgba, channel));
        Ok(())
    }
}

pub fn preview_input() -> Value {
    obj(
        json!({"store": {"type": "string", "minLength": 1},
               "game": {"type": "string", "minLength": 1, "description": "the game base whose UVs the texture follows"},
               "skin": {"type": "object", "description": "a character spec's skin (look, landmarks, size, layers, photo)"},
               "size": {"type": "integer", "minimum": 256, "maximum": 2048, "description": "preview texture edge in pixels, default 1024"},
               "body": {"type": "string", "minLength": 1, "description": "a body pack in the store (the character's body.pack): also return the body's albedo, its tone fitted to the head's at the neck seam"}}),
        &["store", "game", "skin"],
    )
}

pub fn preview_output() -> Value {
    shape(json!({"size": {"type": "integer"}, "vertices": {"type": "integer"}, "albedo_rgba_u8_b64": {"type": "string"}, "photo": {"description": "the photo base's images and how they were fitted to the preview size, or null"},
                 "follow": {"description": "with a photo base: how the skin no photo saw was turned to the face (follow.head, with a confidence map) and how many face texels the body follows, or null"},
                 "problems": {"type": "array", "items": {"type": "string"}}, "rebuilt": {"type": "boolean"}, "seconds": {"type": "number"},
                 "body": {"type": ["object", "null"], "description": "with body: size, albedo_rgba_u8_b64 (rows in the order of the stitched mesh's triangle_uvs, whose v grows upward: the glb's image flipped), delta_e2000 (head and body means at the neck seam), face (with a photo base: the face tone and texture bands the body followed, else null) and repainted; or pack and error when the body could not be skinned (the head is still returned)"}}))
}

pub fn preview(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let started = Instant::now();
    let spec: SkinSpec = serde_json::from_value(input["skin"].clone()).map_err(|e| ApiError::invalid(format!("skin: {e}")))?;
    let size = input.get("size").and_then(Value::as_f64).map_or(PREVIEW_SIZE, |s| s as usize);
    let (store_path, game) = (text(input, "store"), text(input, "game"));
    if !Path::new(store_path).join("game").is_dir() {
        return Err(ApiError::not_found(format!("{store_path}: not a store (no game folder)")));
    }
    let store = Store::open(Path::new(store_path)).map_err(ApiError::not_found)?;
    let key = format!("{store_path}|{game}|{}|{size}", spec.landmarks);
    let mut slot = PREVIEW.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|p| p.into_inner());
    let cached = slot.take().filter(|(k, _)| *k == key).map(|(_, w)| w);
    let rebuilt = cached.is_none();
    let work = match cached {
        Some(mut work) => work.sync(&store, &spec).map(|_| work),
        None => {
            let (manifest, mesh) = store.load_game(game).map_err(ApiError::not_found)?;
            let (_, dense) = store.load_pack(&manifest.pack).map_err(ApiError::not_found)?;
            SkinWork::new(&store, &spec, size, &dense.positions, &mesh)
        }
    }
    .map_err(ApiError::invalid)?;
    let mut work = work;
    let body_ref = input.get("body").and_then(Value::as_str);
    let repainted = work.sync_body_kept(&store, body_ref);
    let body = match (&work.body, &work.body_failed) {
        (Some(b), _) => Some(json!({"pack": b.pack, "size": work.size, "albedo_rgba_u8_b64": crate::designer::base64(&b.albedo), "repainted": repainted,
                                    "delta_e2000": b.report["seam"]["delta_e2000_after"], "face": b.report["face"], "seconds": b.report["seconds"]})),
        (None, Some((pack, error))) => Some(json!({"pack": pack, "error": error})),
        _ => None,
    };
    let out = json!({"size": work.size, "vertices": work.positions.len(), "albedo_rgba_u8_b64": crate::designer::base64(&work.albedo),
                     "photo": work.photo_report, "follow": work.follow_report, "problems": spec.problems(), "rebuilt": rebuilt, "seconds": started.elapsed().as_secs_f64(), "body": body});
    *slot = Some((key, work));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use crate::error::Code;
    use crate::{Ctx, call, error_code};

    #[test]
    fn preview_refuses_a_bad_skin_and_a_size_out_of_range() {
        let ctx = Ctx { jobs_dir: std::env::temp_dir(), exe: PathBuf::from("x"), job_id: None, projects: std::env::temp_dir() };
        let store = std::env::temp_dir().join("gf_skin_preview_test_store");
        let base = json!({"store": store.display().to_string(), "game": "sha256:00"});
        let mut bad = base.clone();
        bad["skin"] = json!({"look": "not a look"});
        let r = call(&ctx, "skin.preview", &bad);
        assert_eq!(error_code(&r), Some(Code::InvalidInput), "{r}");
        let mut good = base.clone();
        good["skin"] = json!({"look": gf_core::skin_texture::look("medium-warm").unwrap(), "landmarks": "sha256:00"});
        let mut big = good.clone();
        big["size"] = json!(4096);
        let r = call(&ctx, "skin.preview", &big);
        assert_eq!(error_code(&r), Some(Code::InvalidInput), "{r}");
        assert!(r.to_string().contains("maximum"), "{r}");
        let _ = std::fs::remove_dir_all(&store);
        let r = call(&ctx, "skin.preview", &good);
        assert_eq!(error_code(&r), Some(Code::NotFound), "{r}");
        assert!(!store.exists(), "a missing store was created");
    }

    #[test]
    fn every_skin_look_has_its_locale_label() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let en: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{root}/web/locales/en.json")).unwrap()).unwrap();
        let missing: Vec<String> = gf_core::skin_texture::looks().into_iter().map(|l| format!("skin.look.{}", l.id)).filter(|k| !en[k.as_str()].is_string()).collect();
        assert!(missing.is_empty(), "missing in web/locales/en.json: {missing:?}");
    }
}
