use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use gf_core::catalog::{
    BlobStore, CATALOG_FORMAT, CatalogEntry, CatalogManifest, GAME_FORMAT, GameLod, GameManifest, HeadOnlySettings, PACK_FORMAT,
    PackManifest, SparseTarget,
};
use gf_core::eyerig::{EyeRigManifest, FORMAT as EYERIG_FORMAT, FORMAT_V2 as EYERIG_FORMAT_V2, Registration, SeatOptions, Sides};
use gf_core::hash;
use gf_geom::decimate::{Decimated, Stats};
use ndarray::{Array1, Array2};
use ndarray_npy::{NpzReader, ReadNpyExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::dense::{self, Dense, Manifest};

pub struct Store {
    pub root: PathBuf,
}

pub const KINDS: [&str; 6] = ["packs", "catalogs", "game", "eyerigs", "bodies", "bodytargets"];
const HELPER_GROUPS: [&str; 3] = ["helper-l-eye", "helper-r-eye", "body"];
const REGISTRATION_CELL: f64 = 0.004;
const REGISTRATION_LIMIT_MM: f64 = 2.0;

fn makehuman_axes(x: f64, y: f64, z: f64) -> [f64; 3] {
    [x * 0.1 + 0.0, -z * 0.1 + 0.0, y * 0.1 + 0.0]
}

type Helpers = ([Vec<usize>; 3], Vec<[f64; 3]>);

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn percentile(mut v: Vec<f64>, q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len().max(1) - 1) as f64 * q).round() as usize).copied().unwrap_or(0.0)
}

fn register_skin(skin: &[[f64; 3]], dense: &[[f64; 3]]) -> Result<([f64; 3], usize, f64, f64), String> {
    let cell = |p: [f64; 3]| p.map(|x| (x / REGISTRATION_CELL).floor() as i64);
    let mut grid: std::collections::HashMap<[i64; 3], Vec<u32>> = std::collections::HashMap::new();
    for (i, &p) in dense.iter().enumerate() {
        grid.entry(cell(p)).or_default().push(i as u32);
    }
    let top = |pts: &[[f64; 3]]| pts.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max);
    let bottom = dense.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let mut shift = [0.0, 0.0, top(dense) - top(skin)];
    let nearest = |q: [f64; 3]| -> Option<[f64; 3]> {
        let c = cell(q);
        let mut best: Option<(f64, [f64; 3])> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]).map(Vec::as_slice).unwrap_or(&[]) {
                        let p = dense[i as usize];
                        let d = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>();
                        if best.is_none_or(|(b, _)| d < b) {
                            best = Some((d, p));
                        }
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    };
    let mut used = 0;
    let mut gaps = Vec::new();
    for _ in 0..8 {
        let mut residual: [Vec<f64>; 3] = Default::default();
        gaps.clear();
        for &s in skin {
            let q = [s[0] + shift[0], s[1] + shift[1], s[2] + shift[2]];
            if q[2] < bottom + 0.02 {
                continue;
            }
            if let Some(p) = nearest(q) {
                for k in 0..3 {
                    residual[k].push(p[k] - q[k]);
                }
                gaps.push((0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt());
            }
        }
        used = gaps.len();
        if used < 1000 {
            return Err(format!("only {used} MakeHuman skin vertices landed near the dense base; the registration has nothing to hold on to"));
        }
        let step = residual.map(median);
        shift = [0, 1, 2].map(|k| shift[k] + step[k]);
    }
    let (p50, p95) = (percentile(gaps.clone(), 0.5) * 1000.0, percentile(gaps, 0.95) * 1000.0);
    if p50 > REGISTRATION_LIMIT_MM {
        return Err(format!("MakeHuman's skin registers to the dense base with p50 {p50:.2} mm (limit {REGISTRATION_LIMIT_MM} mm): is the catalog's pack MakeHuman at its macro_base, and is the macro definition the pack's?"));
    }
    Ok((shift, used, p50, p95))
}

fn read_helpers(obj: &Path) -> Result<Helpers, String> {
    let text = std::fs::read_to_string(obj).map_err(io(obj))?;
    let mut vertices = Vec::new();
    let mut members: [std::collections::BTreeSet<usize>; 3] = Default::default();
    let mut group: Option<usize> = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("v") => {
                let p: Vec<f64> = parts.take(3).map(|t| t.parse::<f64>().map_err(|e| format!("{}: {e}", obj.display()))).collect::<Result<_, _>>()?;
                vertices.push([p[0], p[1], p[2]]);
            }
            Some("g") => group = parts.next().and_then(|g| HELPER_GROUPS.iter().position(|h| *h == g)),
            Some("f") => {
                if let Some(side) = group {
                    for t in parts {
                        let i: usize = t.split('/').next().unwrap_or("").parse().map_err(|e| format!("{}: face index {t}: {e}", obj.display()))?;
                        members[side].insert(i - 1);
                    }
                }
            }
            _ => {}
        }
    }
    let [l, r, b] = members.map(|m| m.into_iter().collect::<Vec<_>>());
    if l.is_empty() || r.is_empty() || b.is_empty() {
        return Err(format!("{} lacks one of the groups {}", obj.display(), HELPER_GROUPS.join(", ")));
    }
    if l.iter().chain(&r).chain(&b).any(|&i| i >= vertices.len()) {
        return Err(format!("{}: a face indexes past the vertices", obj.display()));
    }
    Ok(([l, r, b], vertices))
}

fn read_gz_target(path: &Path) -> Result<Vec<(usize, [f64; 3])>, String> {
    use std::io::Read;
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).map_err(io(path))?).read_to_string(&mut text).map_err(io(path))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 4 || line.starts_with('#') {
            continue;
        }
        let i: usize = parts[0].parse().map_err(|e| format!("{}: {line:?}: {e}", path.display()))?;
        let d: Vec<f64> = parts[1..].iter().map(|t| t.parse::<f64>().map_err(|e| format!("{}: {line:?}: {e}", path.display()))).collect::<Result<_, _>>()?;
        out.push((i, [d[0], d[1], d[2]]));
    }
    Ok(out)
}
const PACK_ARRAYS: [&str; 4] = ["positions", "face_sizes", "corner_vertices", "corner_uvs"];
const GAME_ARRAYS: [&str; 4] = ["kept", "owner", "triangles", "triangle_uvs"];

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io(dir))?;
    }
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let partial = path.with_extension(format!("partial.{}.{}", std::process::id(), WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&partial, bytes).map_err(io(&partial))?;
    std::fs::rename(&partial, path).map_err(io(path))
}

impl BlobStore for Store {
    fn get(&self, hex: &str) -> Result<Vec<u8>, String> {
        let path = self.blob_path(hex);
        let bytes = std::fs::read(&path).map_err(io(&path))?;
        let found = hash::sha256_hex(&bytes);
        if found != hex {
            return Err(format!("blob {hex} is corrupt: its bytes hash to {found}"));
        }
        Ok(bytes)
    }

    fn put(&self, bytes: &[u8]) -> Result<String, String> {
        let hex = hash::sha256_hex(bytes);
        let path = self.blob_path(&hex);
        if !path.exists() {
            write_atomic(&path, bytes)?;
        }
        Ok(hex)
    }
}

impl Store {
    pub fn open(root: &Path) -> Result<Store, String> {
        for kind in KINDS.iter().chain(["blobs"].iter()) {
            let dir = root.join(kind);
            std::fs::create_dir_all(&dir).map_err(io(&dir))?;
        }
        Ok(Store { root: root.to_path_buf() })
    }

    pub fn blob_path(&self, hex: &str) -> PathBuf {
        self.root.join("blobs").join(&hex[..2.min(hex.len())]).join(hex)
    }

    pub fn put_file(&self, path: &Path) -> Result<String, String> {
        let bytes = std::fs::read(path).map_err(io(path))?;
        self.put(&bytes)
    }

    pub fn put_bytes(&self, bytes: &[u8]) -> Result<String, String> {
        self.put(bytes)
    }

    pub fn get_ref(&self, reference: &str) -> Result<Vec<u8>, String> {
        self.get(&hash::parse_reference(reference)?)
    }

    pub fn put_manifest<T: Serialize>(&self, kind: &str, value: &T) -> Result<String, String> {
        let bytes = hash::canonical_bytes(&serde_json::to_value(value).map_err(|e| e.to_string())?);
        let hex = hash::sha256_hex(&bytes);
        let path = self.root.join(kind).join(format!("{hex}.json"));
        if !path.exists() {
            write_atomic(&path, &bytes)?;
        }
        Ok(hash::reference(&hex))
    }

    pub fn get_manifest<T: DeserializeOwned>(&self, kind: &str, reference: &str) -> Result<T, String> {
        let hex = hash::parse_reference(reference)?;
        let path = self.root.join(kind).join(format!("{hex}.json"));
        let bytes = std::fs::read(&path).map_err(|e| format!("{kind} {reference} is not in the store ({}: {e})", path.display()))?;
        let found = hash::sha256_hex(&bytes);
        if found != hex {
            return Err(format!("{kind} manifest {hex} is corrupt: its bytes hash to {found}"));
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("{kind} {reference}: {e}"))
    }

    pub fn import_pack(&self, dir: &Path, macro_base: Option<BTreeMap<String, f64>>, pin_top: Option<f64>) -> Result<(String, PackManifest), String> {
        let loaded = Dense::load(dir)?;
        if let Some(sliders) = &macro_base {
            gf_core::macros::check_sliders(sliders).map_err(|e| format!("macro base: {e}"))?;
        }
        let head_only = match pin_top {
            Some(top) => {
                let boundary = gf_geom::open_boundary(&loaded.triangles);
                gf_core::head::HeadOnly::new(&loaded.positions, &boundary, top)?;
                Some(HeadOnlySettings { pin_top_m: top })
            }
            None => None,
        };
        let mut arrays = BTreeMap::new();
        for name in PACK_ARRAYS {
            arrays.insert(name.to_string(), hash::reference(&self.put_file(&dir.join(format!("{name}.npy")))?));
        }
        let source: Value = serde_json::from_str::<Value>(&std::fs::read_to_string(dir.join("manifest.json")).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?
            .get("source")
            .cloned()
            .unwrap_or(Value::Null);
        let manifest = PackManifest {
            format: PACK_FORMAT.into(),
            vertices: loaded.positions.len(),
            faces: loaded.manifest.faces,
            uv_layer: "head".into(),
            arrays,
            frame: json!({"axes": "x right, -y forward, z up", "units": "m", "nose_tip_vertex": dense::NOSE_TIP_VERTEX}),
            boundary_vertices: gf_geom::open_boundary(&loaded.triangles).len(),
            macro_base,
            head_only,
            source,
        };
        Ok((self.put_manifest("packs", &manifest)?, manifest))
    }

    pub fn load_pack_quads(&self, reference: &str) -> Result<Vec<[u32; 4]>, String> {
        let manifest: PackManifest = self.get_manifest("packs", reference)?;
        let blob = |name: &str| -> Result<Vec<u8>, String> {
            self.get_ref(manifest.arrays.get(name).ok_or_else(|| format!("pack {reference} has no array {name}"))?)
        };
        let npy = |e: ndarray_npy::ReadNpyError| e.to_string();
        let sizes: Array1<u32> = Array1::read_npy(Cursor::new(blob("face_sizes")?)).map_err(npy)?;
        let corners: Array1<u32> = Array1::read_npy(Cursor::new(blob("corner_vertices")?)).map_err(npy)?;
        if sizes.iter().any(|&s| s != 4) || corners.len() != sizes.len() * 4 {
            return Err(format!("pack {reference} is not all quads"));
        }
        Ok(corners.iter().copied().collect::<Vec<u32>>().chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect())
    }

    pub fn load_pack(&self, reference: &str) -> Result<(PackManifest, Dense), String> {
        let manifest: PackManifest = self.get_manifest("packs", reference)?;
        if manifest.format != PACK_FORMAT {
            return Err(format!("pack {reference} has format {:?}", manifest.format));
        }
        let blob = |name: &str| -> Result<Vec<u8>, String> {
            self.get_ref(manifest.arrays.get(name).ok_or_else(|| format!("pack {reference} has no array {name}"))?)
        };
        let npy = |e: ndarray_npy::ReadNpyError| e.to_string();
        let positions: Array2<f32> = Array2::read_npy(Cursor::new(blob("positions")?)).map_err(npy)?;
        let sizes: Array1<u32> = Array1::read_npy(Cursor::new(blob("face_sizes")?)).map_err(npy)?;
        let corners: Array1<u32> = Array1::read_npy(Cursor::new(blob("corner_vertices")?)).map_err(npy)?;
        let uvs: Array2<f32> = Array2::read_npy(Cursor::new(blob("corner_uvs")?)).map_err(npy)?;
        let (positions, triangles, triangle_uvs) = dense::assemble(dense::points_from(&positions)?, &sizes, &corners, &uvs)?;
        if positions.len() != manifest.vertices || sizes.len() != manifest.faces {
            return Err(format!("pack {reference}: the arrays disagree with the manifest"));
        }
        let shell = Manifest { vertices: manifest.vertices, faces: manifest.faces, shapes: Vec::new() };
        Ok((manifest, Dense { dir: self.root.clone(), positions, triangles, triangle_uvs, manifest: shell }))
    }

    pub fn import_catalog(&self, dir: &Path, pack: &str) -> Result<(String, CatalogManifest, u64), String> {
        let (pack_manifest, _) = self.load_pack(pack)?;
        let path = dir.join("catalog.json");
        let source: Value = serde_json::from_str(&std::fs::read_to_string(&path).map_err(io(&path))?).map_err(|e| e.to_string())?;
        let listed = source.get("targets").and_then(Value::as_object).ok_or("catalog.json has no targets object")?;
        let mut targets = BTreeMap::new();
        let mut bytes_in = 0u64;
        for (id, entry) in listed {
            let text = |k: &str| entry.get(k).and_then(Value::as_str).map(str::to_string);
            let file = text("file").ok_or_else(|| format!("{id}: no file"))?;
            let bytes = std::fs::read(dir.join(&file)).map_err(|e| format!("{file}: {e}"))?;
            bytes_in += bytes.len() as u64;
            let target = sparse_from_npz(&bytes).map_err(|e| format!("{file}: {e}"))?;
            target.check(pack_manifest.vertices).map_err(|e| format!("{file}: {e}"))?;
            let blob = hash::reference(&self.put(&bytes)?);
            targets.insert(
                id.clone(),
                CatalogEntry {
                    blob,
                    category: text("category").unwrap_or_default(),
                    name: text("name").unwrap_or_else(|| id.clone()),
                    moved: target.indices.len() as u64,
                    max_mm: entry.get("max_mm").and_then(Value::as_f64).unwrap_or(f64::NAN),
                    units: "mm".into(),
                    license: "CC0".into(),
                    slider: text("slider"),
                    side: text("side"),
                    opposite: text("opposite"),
                    mirror: text("mirror"),
                    macro_family: entry.get("macro").cloned(),
                },
            );
        }
        let not_on_head = source.get("not_on_head").and_then(Value::as_object).map(|m| m.clone().into_iter().collect()).unwrap_or_default();
        let manifest = CatalogManifest {
            format: CATALOG_FORMAT.into(),
            pack: pack.to_string(),
            vertices: pack_manifest.vertices,
            targets,
            not_on_head,
            source_meta: source.get("meta").cloned().unwrap_or(Value::Null),
        };
        Ok((self.put_manifest("catalogs", &manifest)?, manifest, bytes_in))
    }

    pub fn load_catalog(&self, reference: &str) -> Result<CatalogManifest, String> {
        let manifest: CatalogManifest = self.get_manifest("catalogs", reference)?;
        if manifest.format != CATALOG_FORMAT {
            return Err(format!("catalog {reference} has format {:?}", manifest.format));
        }
        Ok(manifest)
    }

    pub fn import_eyerig(&self, makehuman: &Path, catalog: &str, macro_definition: Option<&gf_core::macros::MacroDefinition>, seat: &SeatOptions) -> Result<(String, EyeRigManifest), String> {
        let catalog_manifest = self.load_catalog(catalog)?;
        let (pack_manifest, dense) = self.load_pack(&catalog_manifest.pack)?;
        let ([left, right, body], mut vertices) = read_helpers(&makehuman.join("3dobjs").join("base.obj"))?;
        let mut macro_files_applied = 0;
        let mut macro_files_missing = Vec::new();
        let macro_mode = match &pack_manifest.macro_base {
            Some(sliders) => {
                let def = macro_definition.ok_or("the catalog's pack was baked at a macro_base: pass the macro definition (--macro) so the helpers can be put in that state")?;
                let mode = gf_core::macros::Mode::parse("gf")?;
                for (name, w) in gf_core::macros::target_weights(def, sliders, None, mode)? {
                    let path = makehuman.join("targets").join(format!("{name}.target.gz"));
                    if !path.is_file() {
                        macro_files_missing.push(name);
                        continue;
                    }
                    for (i, d) in read_gz_target(&path)? {
                        if let Some(v) = vertices.get_mut(i) {
                            *v = [0, 1, 2].map(|k| v[k] + w * d[k]);
                        }
                    }
                    macro_files_applied += 1;
                }
                Some(mode.name().to_string())
            }
            None => None,
        };
        let skin: Vec<[f64; 3]> = body.iter().map(|&i| makehuman_axes(vertices[i][0], vertices[i][1], vertices[i][2])).collect();
        let (shift, skin_vertices, skin_p50_mm, skin_p95_mm) = register_skin(&skin, &dense.positions)?;
        let slot: BTreeMap<usize, (usize, usize)> = left.iter().enumerate().map(|(k, &i)| (i, (0, k))).chain(right.iter().enumerate().map(|(k, &i)| (i, (1, k)))).collect();
        let base = |ids: &[usize]| {
            ids.iter()
                .map(|&i| {
                    let p = makehuman_axes(vertices[i][0], vertices[i][1], vertices[i][2]);
                    [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]]
                })
                .collect::<Vec<_>>()
        };
        let mut targets = BTreeMap::new();
        let mut missing = Vec::new();
        for id in catalog_manifest.targets.keys() {
            let path = makehuman.join("targets").join(format!("{id}.target.gz"));
            if !path.is_file() {
                missing.push(id.clone());
                continue;
            }
            let mut sides = [vec![[0.0; 3]; left.len()], vec![[0.0; 3]; right.len()]];
            for (i, d) in read_gz_target(&path)? {
                if let Some(&(side, k)) = slot.get(&i) {
                    sides[side][k] = makehuman_axes(d[0], d[1], d[2]);
                }
            }
            let [l, r] = sides.map(|s| s.iter().any(|d| *d != [0.0; 3]).then_some(s));
            if l.is_some() || r.is_some() {
                targets.insert(id.clone(), Sides { left: l, right: r });
            }
        }
        let helpers = Sides { left: base(&left), right: base(&right) };
        let seat = gf_core::eyerig::fit_seat(&dense.positions, &dense.triangles, &helpers, crate::character::MODEL_GAZE, seat, &mut |b| self.put(b))?;
        let manifest = EyeRigManifest {
            format: EYERIG_FORMAT.into(),
            catalog: catalog.to_string(),
            source: format!("MakeHuman base.obj groups {} and {} (CC0) at the pack's macro_base, moved by each catalog target's MakeHuman file", HELPER_GROUPS[0], HELPER_GROUPS[1]),
            axes: "metres, MakeHuman (x, -z, y) times 0.1, helpers translated by registration.shift_m into the dense base's frame".into(),
            registration: Registration { shift_m: shift, skin_vertices, skin_p50_mm, skin_p95_mm, macro_mode, macro_files_applied, macro_files_missing },
            helpers,
            targets,
            missing,
            seat: Some(seat),
        };
        Ok((self.put_manifest("eyerigs", &manifest)?, manifest))
    }

    pub fn seat_eyerig(&self, reference: &str, seat: &SeatOptions) -> Result<(String, EyeRigManifest), String> {
        let rig = self.load_eyerig(reference)?;
        let catalog = self.load_catalog(&rig.catalog)?;
        let (_, dense) = self.load_pack(&catalog.pack)?;
        let seat = gf_core::eyerig::fit_seat(&dense.positions, &dense.triangles, &rig.helpers, crate::character::MODEL_GAZE, seat, &mut |b| self.put(b))?;
        let manifest = EyeRigManifest { format: EYERIG_FORMAT.into(), seat: Some(seat), ..rig };
        Ok((self.put_manifest("eyerigs", &manifest)?, manifest))
    }

    pub fn load_eyerig(&self, reference: &str) -> Result<EyeRigManifest, String> {
        let raw: Value = self.get_manifest("eyerigs", reference)?;
        if raw["format"] != EYERIG_FORMAT && raw["format"] != EYERIG_FORMAT_V2 {
            return Err(format!("eye rig {reference} has format {}, this build reads {EYERIG_FORMAT} and {EYERIG_FORMAT_V2}: import the rig again (store import-eyerig)", raw["format"]));
        }
        let rig: EyeRigManifest = serde_json::from_value(raw).map_err(|e| format!("eye rig {reference}: {e}"))?;
        match (rig.format == EYERIG_FORMAT, rig.seat.is_some()) {
            (true, false) => Err(format!("eye rig {reference} has format {EYERIG_FORMAT} but no seat")),
            (false, true) => Err(format!("eye rig {reference} has format {EYERIG_FORMAT_V2} and a seat, which that format does not have")),
            _ => Ok(rig),
        }
    }

    pub fn load_eye_interior(&self, rig: &EyeRigManifest) -> Result<Option<Sides<std::sync::Arc<Vec<bool>>>>, String> {
        let Some(seat) = &rig.seat else { return Ok(None) };
        let side = |s: &gf_core::eyerig::SeatSide| -> Result<std::sync::Arc<Vec<bool>>, String> {
            let mask = gf_core::eyerig::decode_interior(&self.get_ref(&s.interior.blob)?, seat.vertices)?;
            let count = mask.iter().filter(|&&m| m).count();
            if count != s.interior.count {
                return Err(format!("the eye interior blob {} holds {count} vertices, the rig says {}", s.interior.blob, s.interior.count));
            }
            Ok(std::sync::Arc::new(mask))
        };
        Ok(Some(Sides { left: side(&seat.left)?, right: side(&seat.right)? }))
    }

    pub fn find_eyerig(&self, catalog: &str) -> Result<Option<String>, String> {
        let dir = self.root.join("eyerigs");
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(io(&dir))? {
            let path = entry.map_err(io(&dir))?.path();
            let Some(hex) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".json")) else { continue };
            let reference = hash::reference(hex);
            if let Ok(m) = self.load_eyerig(&reference).map(|m| (m.catalog, m.format))
                && m.0 == catalog
            {
                found.push((m.1 == EYERIG_FORMAT, reference));
            }
        }
        let seated = found.iter().any(|f| f.0);
        let mut found: Vec<String> = found.into_iter().filter(|f| f.0 == seated).map(|f| f.1).collect();
        found.sort();
        if found.len() > 1 {
            let which = if seated { EYERIG_FORMAT } else { EYERIG_FORMAT_V2 };
            return Err(format!("the store holds {} eye rigs of format {which} for catalog {catalog} ({}); name one", found.len(), found.join(", ")));
        }
        Ok(found.pop())
    }

    pub fn load_target(&self, catalog: &CatalogManifest, id: &str) -> Result<SparseTarget, String> {
        let entry = catalog.targets.get(id).ok_or_else(|| format!("target {id} is not in the catalog"))?;
        let target = sparse_from_npz(&self.get_ref(&entry.blob)?).map_err(|e| format!("{id}: {e}"))?;
        target.check(catalog.vertices).map_err(|e| format!("{id}: {e}"))?;
        Ok(target)
    }

    pub fn import_game(&self, dir: &Path, pack: &str) -> Result<(String, GameManifest), String> {
        let (pack_manifest, _) = self.load_pack(pack)?;
        let mut lods = Vec::new();
        let mut entries: Vec<(usize, PathBuf)> = std::fs::read_dir(dir)
            .map_err(io(dir))?
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                name.strip_prefix("lod_").and_then(|n| n.parse::<usize>().ok()).map(|n| (n, e.path()))
            })
            .collect();
        entries.sort_by(|a, b| b.0.cmp(&a.0));
        for (target, path) in entries {
            let (game, _) = self.import_game(&path, pack)?;
            lods.push(GameLod { target, game });
        }
        let mesh = crate::game_base::load(dir)?;
        if let Some(bad) = mesh.kept.iter().find(|&&k| k as usize >= pack_manifest.vertices) {
            return Err(format!("{}: kept vertex {bad} is outside the pack's {} vertices", dir.display(), pack_manifest.vertices));
        }
        let mut arrays = BTreeMap::new();
        for name in GAME_ARRAYS {
            arrays.insert(name.to_string(), hash::reference(&self.put_file(&dir.join(format!("{name}.npy")))?));
        }
        let report = dir.join("report.json");
        let build = if report.exists() {
            serde_json::from_str(&std::fs::read_to_string(&report).map_err(io(&report))?).map_err(|e| e.to_string())?
        } else {
            Value::Null
        };
        let manifest = GameManifest {
            format: GAME_FORMAT.into(),
            pack: pack.to_string(),
            vertices: mesh.kept.len(),
            triangles: mesh.triangles.len(),
            arrays,
            lods,
            build,
        };
        Ok((self.put_manifest("game", &manifest)?, manifest))
    }

    pub fn put_game(&self, mesh: &Decimated, pack: &str, lods: Vec<GameLod>, build: Value) -> Result<(String, GameManifest), String> {
        let (pack_manifest, _) = self.load_pack(pack)?;
        if let Some(bad) = mesh.kept.iter().find(|&&k| k as usize >= pack_manifest.vertices) {
            return Err(format!("kept vertex {bad} is outside the pack's {} vertices", pack_manifest.vertices));
        }
        let mut arrays = BTreeMap::new();
        for (name, bytes) in crate::game_base::npy_arrays(mesh)? {
            arrays.insert(name.to_string(), hash::reference(&self.put(&bytes)?));
        }
        let manifest = GameManifest {
            format: GAME_FORMAT.into(),
            pack: pack.to_string(),
            vertices: mesh.kept.len(),
            triangles: mesh.triangles.len(),
            arrays,
            lods,
            build,
        };
        Ok((self.put_manifest("game", &manifest)?, manifest))
    }

    pub fn load_game(&self, reference: &str) -> Result<(GameManifest, Decimated), String> {
        let manifest: GameManifest = self.get_manifest("game", reference)?;
        let blob = |name: &str| -> Result<Cursor<Vec<u8>>, String> {
            Ok(Cursor::new(self.get_ref(manifest.arrays.get(name).ok_or_else(|| format!("game base {reference} has no {name}"))?)?))
        };
        let npy = |e: ndarray_npy::ReadNpyError| e.to_string();
        let kept: Array1<u32> = Array1::read_npy(blob("kept")?).map_err(npy)?;
        let owner: Array1<u32> = Array1::read_npy(blob("owner")?).map_err(npy)?;
        let tris: Array2<u32> = Array2::read_npy(blob("triangles")?).map_err(npy)?;
        let uvs: Array2<f32> = Array2::read_npy(blob("triangle_uvs")?).map_err(npy)?;
        let mesh = Decimated {
            kept: kept.to_vec(),
            owner: owner.to_vec(),
            triangles: tris.rows().into_iter().map(|r| [r[0], r[1], r[2]]).collect(),
            triangle_uvs: uvs.rows().into_iter().map(|r| [[r[0], r[1]], [r[2], r[3]], [r[4], r[5]]]).collect(),
            stats: Stats::default(),
        };
        Ok((manifest, mesh))
    }
}

pub fn sparse_from_npz(bytes: &[u8]) -> Result<SparseTarget, String> {
    let mut npz = NpzReader::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let indices: Array1<u32> = npz.by_name("indices.npy").map_err(|e| format!("indices: {e}"))?;
    let deltas: Array2<f32> = npz.by_name("deltas.npy").map_err(|e| format!("deltas: {e}"))?;
    if deltas.ncols() != 3 {
        return Err(format!("deltas are {:?}, expected N x 3", deltas.shape()));
    }
    Ok(SparseTarget { indices: indices.to_vec(), deltas: deltas.rows().into_iter().map(|r| [r[0], r[1], r[2]]).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(format: &str, seat: Option<gf_core::eyerig::Seat>, catalog: &str, source: &str) -> EyeRigManifest {
        EyeRigManifest {
            format: format.into(),
            catalog: catalog.into(),
            source: source.into(),
            axes: "test".into(),
            registration: Registration { shift_m: [0.0; 3], skin_vertices: 0, skin_p50_mm: 0.0, skin_p95_mm: 0.0, macro_mode: None, macro_files_applied: 0, macro_files_missing: Vec::new() },
            helpers: Sides { left: vec![[0.03, -0.1, 1.5]], right: vec![[-0.03, -0.1, 1.5]] },
            targets: BTreeMap::new(),
            missing: Vec::new(),
            seat,
        }
    }

    fn seat(store: &Store, vertices: usize, left: &[u32], right: &[u32]) -> gf_core::eyerig::Seat {
        let side = |ids: &[u32]| {
            let bytes: Vec<u8> = ids.iter().flat_map(|i| i.to_le_bytes()).collect();
            gf_core::eyerig::SeatSide {
                offset_mm: [0.0, 0.0, 8.0],
                rim: vec![[0.0; 3]],
                rim_vertices: 1,
                opening_px: 1,
                gap_mm: gf_core::eyerig::GapStats { median: 0.6, p10: 0.6, p90: 0.6 },
                interior: gf_core::eyerig::InteriorRef { blob: hash::reference(&store.put(&bytes).unwrap()), count: ids.len() },
            }
        };
        gf_core::eyerig::Seat {
            method: gf_core::eyerig::SEAT_FITTED.into(),
            radius_mm: 12.0,
            gap_mm: 0.6,
            rim_settings: Default::default(),
            interior_method: gf_core::eyerig::INTERIOR_METHOD.into(),
            interior_encoding: gf_core::eyerig::INTERIOR_ENCODING.into(),
            interior_settings: Default::default(),
            vertices,
            definition: String::new(),
            left: side(left),
            right: side(right),
        }
    }

    #[test]
    fn a_seated_rig_is_the_catalogs_rig_beside_an_old_one_and_two_seated_ones_need_naming() {
        let dir = std::env::temp_dir().join(format!("gf-eyerig-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir).unwrap();
        let catalog = format!("sha256:{}", "a".repeat(64));
        let old = store.put_manifest("eyerigs", &rig(EYERIG_FORMAT_V2, None, &catalog, "old")).unwrap();
        assert_eq!(store.find_eyerig(&catalog).unwrap(), Some(old.clone()));
        assert!(store.load_eye_interior(&store.load_eyerig(&old).unwrap()).unwrap().is_none());
        let s = seat(&store, 6, &[1, 2], &[4]);
        let new = store.put_manifest("eyerigs", &rig(EYERIG_FORMAT, Some(s.clone()), &catalog, "new")).unwrap();
        assert_eq!(store.find_eyerig(&catalog).unwrap(), Some(new.clone()), "the seated rig wins over the old format");
        let inside = store.load_eye_interior(&store.load_eyerig(&new).unwrap()).unwrap().unwrap();
        assert_eq!(*inside.left, vec![false, true, true, false, false, false]);
        assert_eq!(*inside.right, vec![false, false, false, false, true, false]);
        store.put_manifest("eyerigs", &rig(EYERIG_FORMAT, Some(s.clone()), &catalog, "another")).unwrap();
        assert!(store.find_eyerig(&catalog).unwrap_err().contains("name one"));
        let bad = store.put_manifest("eyerigs", &rig(EYERIG_FORMAT, None, &catalog, "unseated")).unwrap();
        assert!(store.load_eyerig(&bad).unwrap_err().contains("no seat"));
        let odd = store.put_manifest("eyerigs", &rig(EYERIG_FORMAT_V2, Some(s.clone()), &catalog, "odd")).unwrap();
        assert!(store.load_eyerig(&odd).is_err());
        let wrong = gf_core::eyerig::Seat { left: gf_core::eyerig::SeatSide { interior: gf_core::eyerig::InteriorRef { count: 3, ..s.left.interior.clone() }, ..s.left.clone() }, ..s };
        let miscounted = store.put_manifest("eyerigs", &rig(EYERIG_FORMAT, Some(wrong), &catalog, "miscounted")).unwrap();
        assert!(store.load_eye_interior(&store.load_eyerig(&miscounted).unwrap()).unwrap_err().contains("holds 2"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
