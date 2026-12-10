use std::path::{Path, PathBuf};

use gf_core::hash::sha256_hex;
use gf_geom::follow::{Follow, Follower};
use gf_geom::sculpt::Surface;
use gf_io::sculpt_file::{self, SculptLayer, Skin};
use gf_io::source_store;
use serde_json::{Value, json};

use super::{Options, count, need, only};

pub struct Source {
    pub name: String,
    pub folder: PathBuf,
    pub manifest: source_store::SourceManifest,
    pub head: Vec<u8>,
}

pub fn open_source(name: &str, sources: Option<&Path>) -> Result<Source, String> {
    let root = source_store::root(sources);
    let manifest = source_store::load(&root, name)?;
    let folder = root.join(name);
    let path = folder.join(&manifest.head.file);
    let head = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if sha256_hex(&head) != manifest.head.sha256 {
        return Err(format!("{}: its sha256 differs from the manifest of source {name}; `sources verify --name {name}` lists every changed file", path.display()));
    }
    Ok(Source { name: name.into(), folder, manifest, head })
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { v }
}

fn turned(v: [f32; 3], from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    let axis = [from[1] * to[2] - from[2] * to[1], from[2] * to[0] - from[0] * to[2], from[0] * to[1] - from[1] * to[0]];
    let sine = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let cosine = from[0] * to[0] + from[1] * to[1] + from[2] * to[2];
    if sine <= 1e-7 || sine.is_nan() {
        return v;
    }
    let k = axis.map(|x| x / sine);
    let along = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
    let side = [k[1] * v[2] - k[2] * v[1], k[2] * v[0] - k[0] * v[2], k[0] * v[1] - k[1] * v[0]];
    unit([0, 1, 2].map(|a| v[a] * cosine + side[a] * sine + k[a] * along * (1.0 - cosine)))
}

pub struct Shaper {
    pub surface: Surface,
    authored: Option<Vec<[f32; 3]>>,
    rest_normals: Vec<[f32; 3]>,
}

impl Shaper {
    pub fn new(skin: &Skin) -> Result<Shaper, String> {
        let surface = Surface::new(skin.positions.clone(), skin.triangles.clone())?;
        let rest_normals = surface.normals(&vec![[0.0; 3]; skin.positions.len()]);
        Ok(Shaper { surface, authored: skin.normals.clone(), rest_normals })
    }

    pub fn normals(&self, offsets_mm: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let now = self.surface.normals(offsets_mm);
        match &self.authored {
            Some(authored) => (0..authored.len()).map(|i| if now[i] == self.rest_normals[i] { authored[i] } else { turned(authored[i], self.rest_normals[i], now[i]) }).collect(),
            None => now,
        }
    }
}

pub fn shaped(skin: &Skin, surface: &Surface, offsets_mm: &[[f32; 3]]) -> (Vec<[f32; 3]>, Option<Vec<[f32; 3]>>) {
    let positions = surface.positions(offsets_mm);
    let normals = skin.normals.as_ref().map(|authored| {
        let rest = surface.normals(&vec![[0.0; 3]; offsets_mm.len()]);
        let now = surface.normals(offsets_mm);
        (0..authored.len()).map(|i| if now[i] == rest[i] { authored[i] } else { turned(authored[i], rest[i], now[i]) }).collect()
    });
    (positions, normals)
}

fn summary(offsets_mm: &[[f32; 3]]) -> (usize, f64) {
    let length = |o: &[f32; 3]| ((o[0] as f64).powi(2) + (o[1] as f64).powi(2) + (o[2] as f64).powi(2)).sqrt();
    (offsets_mm.iter().filter(|o| **o != [0.0; 3]).count(), offsets_mm.iter().map(length).fold(0.0, f64::max))
}

fn round(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

pub fn apply_layer(head: &[u8], layer: &SculptLayer) -> Result<Vec<u8>, String> {
    let mut bytes = head.to_vec();
    for (primitive, offsets) in &layer.parts {
        let skin = sculpt_file::read_skin(head, *primitive)?;
        if skin.positions.len() != offsets.len() {
            return Err(format!("the layer has {} vertices for primitive {primitive}, the head has {}", offsets.len(), skin.positions.len()));
        }
        if offsets.iter().all(|o| *o == [0.0; 3]) {
            continue;
        }
        let surface = Surface::new(skin.positions.clone(), skin.triangles.clone())?;
        let (positions, normals) = shaped(&skin, &surface, offsets);
        bytes = sculpt_file::write_skin(&bytes, *primitive, &positions, normals.as_deref())?;
    }
    Ok(bytes)
}

pub struct Cards {
    pub key: String,
    pub hidden: bool,
    pub cover: Option<PathBuf>,
    pub mesh: Skin,
    pub shaper: Shaper,
    pub follower: Follower,
}

fn read_cards(source: &Source, key: &str) -> Result<(Vec<u8>, Skin, Follow), String> {
    let part = source.manifest.card_parts.iter().find(|c| c.cards == key).ok_or_else(|| format!("source {} has no card part {key:?}; its card parts are {:?}", source.name, source.manifest.card_parts.iter().map(|c| &c.cards).collect::<Vec<_>>()))?;
    let entry = source.manifest.cards.get(key).ok_or_else(|| format!("source {}: card_parts names {key:?}, which is not in cards", source.name))?;
    let path = source.folder.join(&entry.file);
    let glb = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if sha256_hex(&glb) != entry.sha256 {
        return Err(format!("{}: its sha256 differs from the manifest of source {}", path.display(), source.name));
    }
    let mesh = sculpt_file::read_skin(&glb, 0).map_err(|e| format!("{}: {e}", path.display()))?;
    let kind = Follow::parse(&part.follow).ok_or_else(|| format!("card_parts: {key:?} has follow {:?}", part.follow))?;
    Ok((glb, mesh, kind))
}

pub fn open_cards(source: &Source, skin: &Surface) -> Result<Vec<Cards>, String> {
    source
        .manifest
        .card_parts
        .iter()
        .map(|c| {
            let (_, mesh, kind) = read_cards(source, &c.cards)?;
            let shaper = Shaper::new(&mesh)?;
            let follower = Follower::bind(skin, &mesh.positions, &mesh.triangles, kind)?;
            let cover = c.cover.as_ref().and_then(|k| source.manifest.cover(k)).map(|f| source.folder.join(&f.file));
            Ok(Cards { key: c.cards.clone(), hidden: c.hidden, cover, mesh, shaper, follower })
        })
        .collect()
}

pub fn cards_path(head_out: &Path, key: &str) -> PathBuf {
    head_out.with_extension(format!("{key}.glb"))
}

pub type CardFile = (String, Vec<u8>, Vec<[f32; 3]>);

pub fn apply_cards(source: &Source, layer: &SculptLayer) -> Result<Vec<CardFile>, String> {
    if let Some((key, _)) = layer.cards.iter().find(|c| !source.manifest.card_parts.iter().any(|p| p.cards == c.0)) {
        return Err(format!("the layer has offsets for the cards {key:?}, which source {} does not list in card_parts", source.name));
    }
    let mut surface = None;
    let mut out = Vec::new();
    for part in &source.manifest.card_parts {
        let (glb, mesh, kind) = read_cards(source, &part.cards)?;
        let moved = match layer.card(&part.cards) {
            Some(own) if own.len() == mesh.positions.len() => own.clone(),
            Some(own) => return Err(format!("the layer has {} vertices for the cards {:?}, the source's file has {}", own.len(), part.cards, mesh.positions.len())),
            None => {
                let offsets = layer.part(layer.skin).ok_or_else(|| format!("the layer has no offsets for its skin, primitive {}", layer.skin))?;
                if surface.is_none() {
                    let skin = sculpt_file::read_skin(&source.head, layer.skin)?;
                    if skin.positions.len() != offsets.len() {
                        return Err(format!("the layer has {} vertices for primitive {}, the head has {}", offsets.len(), layer.skin, skin.positions.len()));
                    }
                    surface = Some(Surface::new(skin.positions, skin.triangles)?);
                }
                let skin = surface.as_ref().unwrap();
                Follower::bind(skin, &mesh.positions, &mesh.triangles, kind)?.offsets(skin, offsets)
            }
        };
        if moved.iter().all(|o| *o == [0.0; 3]) {
            out.push((part.cards.clone(), glb, moved));
            continue;
        }
        let shaper = Shaper::new(&mesh)?;
        let positions = shaper.surface.positions(&moved);
        let normals = mesh.normals.is_some().then(|| shaper.normals(&moved));
        let bytes = sculpt_file::write_skin(&glb, 0, &positions, normals.as_deref())?;
        out.push((part.cards.clone(), bytes, moved));
    }
    Ok(out)
}

fn cards_report(layer: &SculptLayer) -> Vec<Value> {
    layer.cards.iter().map(|(key, offsets)| {
        let (moved, largest) = summary(offsets);
        json!({"cards": key, "vertices": offsets.len(), "moved_vertices": moved, "largest_offset_mm": round(largest)})
    }).collect()
}

fn parts_report(layer: &SculptLayer) -> Vec<Value> {
    layer.parts.iter().map(|(primitive, offsets)| {
        let (moved, largest) = summary(offsets);
        json!({"primitive": primitive, "vertices": offsets.len(), "moved_vertices": moved, "largest_offset_mm": round(largest)})
    }).collect()
}

pub fn apply(opts: &Options) -> Result<Value, String> {
    only(opts, "sculpt apply", &[&["source", "sources", "sculpt", "out"]])?;
    let name = need(opts, "source")?;
    let layer_path = need(opts, "sculpt")?;
    let out = need(opts, "out")?;
    let source = open_source(name, opts.get("sources").map(Path::new))?;
    let (header, layer) = sculpt_file::load_layer(Path::new(layer_path))?;
    if header.source != source.name || header.head_sha256 != source.manifest.head.sha256 {
        return Err(format!("{layer_path} was made on source {:?} with head sha256 {}; source {name:?} has {}", header.source, header.head_sha256, source.manifest.head.sha256));
    }
    let bytes = apply_layer(&source.head, &layer).map_err(|e| format!("{layer_path}: {e}"))?;
    std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
    let mut cards = Vec::new();
    for (key, glb, moved) in apply_cards(&source, &layer).map_err(|e| format!("{layer_path}: {e}"))? {
        let path = cards_path(Path::new(out), &key);
        std::fs::write(&path, &glb).map_err(|e| format!("{}: {e}", path.display()))?;
        let (count, largest) = summary(&moved);
        cards.push(json!({"cards": key, "out": path.to_string_lossy(), "out_sha256": sha256_hex(&glb), "vertices": moved.len(), "moved_vertices": count, "largest_offset_mm": round(largest),
                          "from": if layer.card(&key).is_some() { "the layer's own offsets" } else { "the skin's offsets" }}));
    }
    Ok(json!({"ok": true, "command": "sculpt apply", "source": name, "sculpt": layer_path, "out": out, "out_sha256": sha256_hex(&bytes),
              "skin": layer.skin, "parts": parts_report(&layer), "cards": cards, "mask_vertices": layer.mask.iter().filter(|m| **m > 0.0).count()}))
}

pub fn layer_from_head(source_head: &[u8], reshaped: &[u8], skin: usize) -> Result<SculptLayer, String> {
    let count = sculpt_file::primitive_count(source_head)?;
    if sculpt_file::primitive_count(reshaped)? != count {
        return Err(format!("it has {} primitives, the source's head has {count}", sculpt_file::primitive_count(reshaped)?));
    }
    let mut parts = Vec::with_capacity(count);
    for primitive in 0..count {
        let rest = sculpt_file::read_skin(source_head, primitive)?;
        let now = sculpt_file::read_skin(reshaped, primitive)?;
        if now.positions.len() != rest.positions.len() || now.triangles != rest.triangles {
            return Err(format!("primitive {primitive} has {} vertices and {} triangles, the source's has {} and {}, or the triangles differ; a sculpt layer needs the source's own vertex order",
                now.positions.len(), now.triangles.len(), rest.positions.len(), rest.triangles.len()));
        }
        parts.push((primitive, now.positions.iter().zip(&rest.positions).map(|(p, r)| [0, 1, 2].map(|k| (p[k] - r[k]) * 1000.0)).collect()));
    }
    if skin >= count {
        return Err(format!("--skin {skin}: the head has {count} primitives"));
    }
    Ok(SculptLayer { skin, parts, cards: Vec::new(), mask: Vec::new() })
}

pub fn from_head(opts: &Options) -> Result<Value, String> {
    only(opts, "sculpt from-head", &[&["source", "sources", "head", "out", "skin", "cards"]])?;
    let name = need(opts, "source")?;
    let head_path = need(opts, "head")?;
    let out = need(opts, "out")?;
    let skin = count(opts, "skin", 0)?;
    let source = open_source(name, opts.get("sources").map(Path::new))?;
    let reshaped = std::fs::read(head_path).map_err(|e| format!("{head_path}: {e}"))?;
    let mut layer = layer_from_head(&source.head, &reshaped, skin).map_err(|e| format!("{head_path}: {e}"))?;
    for item in opts.get("cards").map_or("", String::as_str).split(';').filter(|s| !s.is_empty()) {
        let (key, path) = item.split_once('=').ok_or_else(|| format!("--cards takes KEY=FILE.glb, with ';' between several; got {item:?}"))?;
        let (_, rest, _) = read_cards(&source, key)?;
        let now = sculpt_file::read_skin(&std::fs::read(path).map_err(|e| format!("{path}: {e}"))?, 0).map_err(|e| format!("{path}: {e}"))?;
        if now.positions.len() != rest.positions.len() || now.triangles != rest.triangles {
            return Err(format!("{path}: {} vertices and {} triangles, the source's cards {key:?} have {} and {}, or the triangles differ", now.positions.len(), now.triangles.len(), rest.positions.len(), rest.triangles.len()));
        }
        layer.cards.push((key.to_string(), now.positions.iter().zip(&rest.positions).map(|(p, r)| [0, 1, 2].map(|k| (p[k] - r[k]) * 1000.0)).collect()));
    }
    let rest = sculpt_file::read_skin(&source.head, skin)?;
    let surface = Surface::new(rest.positions, rest.triangles)?;
    let offsets = layer.part(skin).unwrap();
    let split = (0..surface.welded() as u32).filter(|&id| surface.members(id).windows(2).any(|w| offsets[w[0] as usize] != offsets[w[1] as usize])).count();
    let header = sculpt_file::save_layer(Path::new(out), name, &source.manifest.head.sha256, &layer)?;
    Ok(json!({"ok": true, "command": "sculpt from-head", "source": name, "head": head_path, "out": out, "blob": header.blob,
              "skin": skin, "parts": parts_report(&layer), "cards": cards_report(&layer), "skin_seam_groups_with_unequal_offsets": split}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gf_io::gltf;

    const SIDE: usize = 9;

    type Points = Vec<[f32; 3]>;

    fn grid() -> (Points, Points, Vec<[u16; 3]>) {
        let mut positions = Vec::new();
        for y in 0..SIDE {
            for x in 0..SIDE {
                positions.push([(x as f32 - 4.0) * 0.002, 1.6 + y as f32 * 0.002, 0.1]);
            }
        }
        let mut triangles = Vec::new();
        for y in 0..SIDE - 1 {
            for x in 0..SIDE - 1 {
                let a = (y * SIDE + x) as u16;
                triangles.push([a, a + 1, a + SIDE as u16]);
                triangles.push([a + 1, a + SIDE as u16 + 1, a + SIDE as u16]);
            }
        }
        let normals = vec![unit([0.1, 0.0, 1.0]); positions.len()];
        (positions, normals, triangles)
    }

    fn glb(positions: &[[f32; 3]], normals: &[[f32; 3]], triangles: &[[u16; 3]]) -> Vec<u8> {
        let mut bin: Vec<u8> = positions.iter().chain(normals).flatten().flat_map(|x| x.to_le_bytes()).collect();
        let vertex_bytes = bin.len();
        bin.extend(triangles.iter().flatten().flat_map(|i| i.to_le_bytes()));
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let n = positions.len();
        let doc = json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": vertex_bytes}, {"buffer": 0, "byteOffset": vertex_bytes, "byteLength": triangles.len() * 6}],
            "accessors": [{"bufferView": 0, "byteOffset": 0, "componentType": 5126, "count": n, "type": "VEC3"},
                          {"bufferView": 0, "byteOffset": n * 12, "componentType": 5126, "count": n, "type": "VEC3"},
                          {"bufferView": 1, "componentType": 5123, "count": triangles.len() * 3, "type": "SCALAR"}],
            "meshes": [{"name": "Head", "primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2}]}],
        });
        gltf::assemble(&doc, &bin).unwrap()
    }

    fn store(tag: &str) -> (PathBuf, Points, Points, Vec<[u16; 3]>) {
        let root = std::env::temp_dir().join(format!("gf-api-sculpt-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tester")).unwrap();
        let (positions, normals, triangles) = grid();
        let head = glb(&positions, &normals, &triangles);
        std::fs::write(root.join("tester").join("head.glb"), &head).unwrap();
        let manifest = json!({"format": source_store::FORMAT, "name": "tester", "head": {"file": "head.glb", "sha256": sha256_hex(&head), "bytes": head.len()}});
        std::fs::write(root.join("tester").join(source_store::MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        (root, positions, normals, triangles)
    }

    fn opts(pairs: &[(&str, &Path)]) -> Options {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string_lossy().to_string())).collect()
    }

    #[test]
    fn a_reshaped_head_becomes_a_layer_and_the_layer_gives_the_head_back() {
        let (root, positions, normals, triangles) = store("round");
        let mut moved = positions.clone();
        for (i, p) in moved.iter_mut().enumerate() {
            let (x, y) = ((i % SIDE) as f32 - 4.0, (i / SIDE) as f32 - 4.0);
            if x.abs() < 3.0 && y.abs() < 3.0 {
                *p = [p[0] + 0.0004 * y, p[1] - 0.0011, p[2] + 0.003 * (1.0 - x.abs() / 3.0)];
            }
        }
        let reshaped = root.join("reshaped.glb");
        std::fs::write(&reshaped, glb(&moved, &normals, &triangles)).unwrap();
        let layer = root.join("shape.gfsculpt.json");
        let made = from_head(&opts(&[("source", Path::new("tester")), ("sources", &root), ("head", &reshaped), ("out", &layer)])).unwrap();
        assert_eq!(made["parts"][0]["vertices"], 81);
        assert_eq!(made["parts"][0]["moved_vertices"], 25);
        assert_eq!(made["skin_seam_groups_with_unequal_offsets"], 0);
        let out = root.join("out.glb");
        let done = apply(&opts(&[("source", Path::new("tester")), ("sources", &root), ("sculpt", &layer), ("out", &out)])).unwrap();
        assert_eq!(done["parts"][0]["moved_vertices"], 25);
        let back = sculpt_file::read_skin(&std::fs::read(&out).unwrap(), 0).unwrap();
        let worst = back.positions.iter().zip(&moved).flat_map(|(a, b)| (0..3).map(move |k| (a[k] - b[k]).abs())).fold(0.0f32, f32::max);
        assert!(worst < 5e-7, "apply after from-head is {worst} m from the reshaped head");
        let got = back.normals.unwrap();
        assert_eq!(got[0], normals[0], "a normal far from the change is the authored one");
        assert!(got[39] != normals[39] && (got[39].iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5);
        let again = root.join("again.gfsculpt.json");
        from_head(&opts(&[("source", Path::new("tester")), ("sources", &root), ("head", &out), ("out", &again)])).unwrap();
        let (first, second) = (sculpt_file::load_layer(&layer).unwrap().1.parts.remove(0).1, sculpt_file::load_layer(&again).unwrap().1.parts.remove(0).1);
        let worst = first.iter().zip(&second).flat_map(|(a, b)| (0..3).map(move |k| (a[k] - b[k]).abs())).fold(0.0f32, f32::max);
        assert!(worst < 0.001, "from-head after apply is {worst} mm from the layer");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_zero_layer_gives_the_source_back_and_a_wrong_source_is_refused() {
        let (root, positions, normals, _) = store("zero");
        let layer = root.join("zero.gfsculpt.json");
        let head_sha = source_store::load(&root, "tester").unwrap().head.sha256;
        let zeros = |n: usize| SculptLayer { skin: 0, parts: vec![(0, vec![[0.0; 3]; n])], cards: Vec::new(), mask: Vec::new() };
        sculpt_file::save_layer(&layer, "tester", &head_sha, &zeros(81)).unwrap();
        let out = root.join("out.glb");
        let call = |layer: &Path| apply(&opts(&[("source", Path::new("tester")), ("sources", &root), ("sculpt", layer), ("out", &out)]));
        assert_eq!(call(&layer).unwrap()["parts"][0]["moved_vertices"], 0);
        let back = sculpt_file::read_skin(&std::fs::read(&out).unwrap(), 0).unwrap();
        assert!(back.positions.iter().zip(&positions).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)));
        assert!(back.normals.unwrap().iter().zip(&normals).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)));
        let other = root.join("other.gfsculpt.json");
        sculpt_file::save_layer(&other, "tester", &"0".repeat(64), &zeros(81)).unwrap();
        assert!(call(&other).unwrap_err().contains("head sha256"));
        let short = root.join("short.gfsculpt.json");
        sculpt_file::save_layer(&short, "tester", &head_sha, &zeros(80)).unwrap();
        assert!(call(&short).unwrap_err().contains("80 vertices"));
        let beyond = root.join("beyond.gfsculpt.json");
        sculpt_file::save_layer(&beyond, "tester", &head_sha, &SculptLayer { skin: 0, parts: vec![(0, vec![[0.0; 3]; 81]), (4, vec![[1.0; 3]; 2])], cards: Vec::new(), mask: Vec::new() }).unwrap();
        assert!(call(&beyond).unwrap_err().contains("no primitive 4"));
        let head = root.join("tester").join("head.glb");
        let mut bytes = std::fs::read(&head).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&head, &bytes).unwrap();
        assert!(call(&layer).unwrap_err().contains("sources verify"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_cards_of_a_source_follow_the_skin_and_are_written_beside_the_head() {
        let (root, positions, _, _) = store("cards");
        let folder = root.join("tester");
        let lift = |p: [f32; 3], up: f32| [p[0], p[1], p[2] + up];
        let card_positions = vec![lift(positions[40], 0.0004), lift(positions[41], 0.0004), lift(positions[49], 0.0004), lift(positions[0], 0.0004), lift(positions[1], 0.0004), lift(positions[9], 0.0004)];
        let card_normals = vec![[0.0, 0.0, 1.0]; 6];
        let cards = glb(&card_positions, &card_normals, &[[0, 1, 2], [3, 4, 5]]);
        std::fs::write(folder.join("brows.glb"), &cards).unwrap();
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(folder.join(source_store::MANIFEST)).unwrap()).unwrap();
        manifest["cards"] = json!({"brows": {"file": "brows.glb", "sha256": sha256_hex(&cards), "bytes": cards.len()}});
        manifest["card_parts"] = json!([{"cards": "brows", "follow": "surface"}]);
        std::fs::write(folder.join(source_store::MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        let head_sha = source_store::load(&root, "tester").unwrap().head.sha256;
        let mut offsets = vec![[0.0f32; 3]; 81];
        for (v, o) in offsets.iter_mut().enumerate() {
            if (2..=6).contains(&(v % SIDE)) && (2..=6).contains(&(v / SIDE)) {
                *o = [0.5, -1.0, 2.0];
            }
        }
        let layer = root.join("lift.gfsculpt.json");
        sculpt_file::save_layer(&layer, "tester", &head_sha, &SculptLayer { skin: 0, parts: vec![(0, offsets)], cards: Vec::new(), mask: Vec::new() }).unwrap();
        let out = root.join("lifted.glb");
        let done = apply(&opts(&[("source", Path::new("tester")), ("sources", &root), ("sculpt", &layer), ("out", &out)])).unwrap();
        assert_eq!((done["cards"][0]["cards"].as_str(), done["cards"][0]["moved_vertices"].as_u64()), (Some("brows"), Some(3)));
        let beside = root.join("lifted.brows.glb");
        assert_eq!(done["cards"][0]["out"].as_str().map(PathBuf::from), Some(beside.clone()));
        let moved = sculpt_file::read_skin(&std::fs::read(&beside).unwrap(), 0).unwrap();
        for (v, rest) in card_positions.iter().enumerate().take(3) {
            let want = [rest[0] + 0.0005, rest[1] - 0.001, rest[2] + 0.002];
            assert!((0..3).all(|k| (moved.positions[v][k] - want[k]).abs() < 2e-6), "{:?} {want:?}", moved.positions[v]);
        }
        assert!(moved.positions[3..].iter().zip(&card_positions[3..]).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)));
        let zero = root.join("zero.gfsculpt.json");
        sculpt_file::save_layer(&zero, "tester", &head_sha, &SculptLayer { skin: 0, parts: vec![(0, vec![[0.0; 3]; 81])], cards: Vec::new(), mask: Vec::new() }).unwrap();
        apply(&opts(&[("source", Path::new("tester")), ("sources", &root), ("sculpt", &zero), ("out", &out)])).unwrap();
        assert_eq!(std::fs::read(&beside).unwrap(), cards);
        let mut placed = card_positions.clone();
        placed[4] = [placed[4][0], placed[4][1] + 0.003, placed[4][2]];
        let placed_glb = root.join("placed.glb");
        std::fs::write(&placed_glb, glb(&placed, &card_normals, &[[0, 1, 2], [3, 4, 5]])).unwrap();
        let own = root.join("own.gfsculpt.json");
        let listed = format!("brows={}", placed_glb.display());
        let from = |cards: &str| from_head(&[("source", "tester".to_string()), ("sources", root.to_string_lossy().to_string()), ("head", out.to_string_lossy().to_string()), ("out", own.to_string_lossy().to_string()), ("cards", cards.to_string())].into_iter().map(|(k, v)| (k.to_string(), v)).collect());
        let made = from(&listed).unwrap();
        assert_eq!((made["cards"][0]["cards"].as_str(), made["cards"][0]["moved_vertices"].as_u64()), (Some("brows"), Some(1)));
        assert!(from("brows").unwrap_err().contains("KEY=FILE"));
        assert!(from(&listed.replace("brows", "beard")).unwrap_err().contains("no card part"));
        from(&listed).unwrap();
        let done = apply(&opts(&[("source", Path::new("tester")), ("sources", &root), ("sculpt", &own), ("out", &out)])).unwrap();
        assert_eq!(done["cards"][0]["from"], "the layer's own offsets");
        let back = sculpt_file::read_skin(&std::fs::read(&beside).unwrap(), 0).unwrap();
        let worst = back.positions.iter().zip(&placed).flat_map(|(a, b)| (0..3).map(move |k| (a[k] - b[k]).abs())).fold(0.0f32, f32::max);
        assert!(worst < 5e-7, "the cards of the layer are {worst} m from the file they came from");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_shaper_gives_the_normals_of_shaped_and_keeps_the_authored_ones_at_rest() {
        let (positions, normals, triangles) = grid();
        let skin = Skin { uvs: None, positions: positions.clone(), normals: Some(normals.clone()), triangles: triangles.iter().map(|t| t.map(|v| v as u32)).collect() };
        let shaper = Shaper::new(&skin).unwrap();
        let rest = vec![[0.0f32; 3]; positions.len()];
        let mut offsets = rest.clone();
        offsets[40] = [0.0, 0.0, 1.5];
        offsets[41] = [0.2, 0.0, 0.7];
        let (_, expected) = shaped(&skin, &shaper.surface, &offsets);
        let got = shaper.normals(&offsets);
        assert_eq!(Some(got.clone()), expected);
        assert!(got[40] != normals[40] && got[0] == normals[0]);
        assert_eq!(shaper.normals(&rest), normals);
        let bare = Shaper::new(&Skin { normals: None, ..skin.clone() }).unwrap();
        assert_eq!(bare.normals(&offsets), bare.surface.normals(&offsets));
    }
}
