use std::path::{Path, PathBuf};

use gf_core::hash::sha256_hex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::gltf;

pub const FORMAT: &str = "gazeforge.sculpt/1";
pub const SUFFIX: &str = ".gfsculpt.json";
const FLOAT: u64 = 5126;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartHeader {
    pub primitive: usize,
    pub vertices: usize,
}

fn none(count: &usize) -> bool {
    *count == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardHeader {
    pub cards: String,
    pub vertices: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SculptHeader {
    pub format: String,
    pub source: String,
    pub head_sha256: String,
    pub skin: usize,
    pub parts: Vec<PartHeader>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<CardHeader>,
    #[serde(default, skip_serializing_if = "none")]
    pub mask_vertices: usize,
    pub unit: String,
    pub blob: String,
    pub blob_sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SculptLayer {
    pub skin: usize,
    pub parts: Vec<(usize, Vec<[f32; 3]>)>,
    pub cards: Vec<(String, Vec<[f32; 3]>)>,
    pub mask: Vec<f32>,
}

impl SculptLayer {
    pub fn part(&self, primitive: usize) -> Option<&Vec<[f32; 3]>> {
        self.parts.iter().find(|p| p.0 == primitive).map(|p| &p.1)
    }

    pub fn card(&self, key: &str) -> Option<&Vec<[f32; 3]>> {
        self.cards.iter().find(|c| c.0 == key).map(|c| &c.1)
    }

    fn check(&self) -> Result<(), String> {
        let mut seen: Vec<usize> = self.parts.iter().map(|p| p.0).collect();
        seen.sort_unstable();
        if seen.windows(2).any(|w| w[0] == w[1]) {
            return Err("a primitive is listed twice".into());
        }
        if self.part(self.skin).is_none() {
            return Err(format!("the skin, primitive {}, is not among the parts", self.skin));
        }
        for (primitive, offsets) in &self.parts {
            if let Some(i) = offsets.iter().position(|o| o.iter().any(|x| !x.is_finite())) {
                return Err(format!("primitive {primitive}: the offset of vertex {i} has a NaN or infinite coordinate"));
            }
        }
        for (i, (key, offsets)) in self.cards.iter().enumerate() {
            if key.is_empty() || self.cards[..i].iter().any(|c| c.0 == *key) {
                return Err(format!("cards {key:?}: a cards key is not empty and is listed once"));
            }
            if let Some(v) = offsets.iter().position(|o| o.iter().any(|x| !x.is_finite())) {
                return Err(format!("cards {key:?}: the offset of vertex {v} has a NaN or infinite coordinate"));
            }
        }
        if !self.mask.is_empty() {
            if let Some(skin) = self.part(self.skin).filter(|p| p.len() != self.mask.len()) {
                return Err(format!("the mask has {} values, the skin has {} vertices", self.mask.len(), skin.len()));
            }
            if let Some(v) = self.mask.iter().position(|m| !(0.0..=1.0).contains(m)) {
                return Err(format!("the mask of vertex {v} is not a number from 0 to 1"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Skin {
    pub uvs: Option<Vec<[f32; 2]>>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub triangles: Vec<[u32; 3]>,
}

struct Span {
    start: usize,
    stride: usize,
    count: usize,
}

fn blob_path(path: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let stem = name.strip_suffix(SUFFIX).filter(|s| !s.is_empty()).ok_or_else(|| format!("{}: a sculpt layer file is named NAME{SUFFIX}", path.display()))?;
    Ok(path.with_file_name(format!("{stem}.gfsculpt.bin")))
}

fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let temp = path.with_file_name(format!("{name}.tmp"));
    std::fs::write(&temp, bytes).map_err(|e| format!("{}: {e}", temp.display()))?;
    std::fs::rename(&temp, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn save_layer(path: &Path, source: &str, head_sha256: &str, layer: &SculptLayer) -> Result<SculptHeader, String> {
    let blob = blob_path(path)?;
    layer.check()?;
    let bytes: Vec<u8> = layer.parts.iter().map(|p| &p.1).chain(layer.cards.iter().map(|c| &c.1)).flat_map(|o| o.iter().flatten()).chain(&layer.mask).flat_map(|x| (x + 0.0).to_le_bytes()).collect();
    let header = SculptHeader {
        format: FORMAT.into(),
        source: source.into(),
        head_sha256: head_sha256.into(),
        skin: layer.skin,
        parts: layer.parts.iter().map(|p| PartHeader { primitive: p.0, vertices: p.1.len() }).collect(),
        cards: layer.cards.iter().map(|c| CardHeader { cards: c.0.clone(), vertices: c.1.len() }).collect(),
        mask_vertices: layer.mask.len(),
        unit: "mm".into(),
        blob: blob.file_name().unwrap().to_string_lossy().to_string(),
        blob_sha256: sha256_hex(&bytes),
    };
    replace(&blob, &bytes)?;
    let mut text = serde_json::to_vec_pretty(&header).map_err(|e| e.to_string())?;
    text.push(b'\n');
    replace(path, &text)?;
    Ok(header)
}

pub fn load_layer(path: &Path) -> Result<(SculptHeader, SculptLayer), String> {
    let blob = blob_path(path)?;
    let at = |e: String| format!("{}: {e}", path.display());
    let header: SculptHeader = serde_json::from_slice(&std::fs::read(path).map_err(|e| at(e.to_string()))?).map_err(|e| at(e.to_string()))?;
    if header.format != FORMAT {
        return Err(at(format!("format is {:?}, this reader takes {FORMAT:?}", header.format)));
    }
    if header.unit != "mm" {
        return Err(at(format!("unit is {:?}, this reader takes \"mm\"", header.unit)));
    }
    if Some(header.blob.as_str()) != blob.file_name().and_then(|n| n.to_str()) {
        return Err(at(format!("its blob is named {:?}, the file beside it is {:?}", header.blob, blob.file_name().unwrap_or_default())));
    }
    let bytes = std::fs::read(&blob).map_err(|e| format!("{}: {e}", blob.display()))?;
    let vertices: usize = header.parts.iter().map(|p| p.vertices).chain(header.cards.iter().map(|c| c.vertices)).sum();
    let size = vertices * 12 + header.mask_vertices * 4;
    if bytes.len() != size {
        return Err(format!("{}: {} bytes, {vertices} vertices need {size}", blob.display(), bytes.len()));
    }
    if sha256_hex(&bytes) != header.blob_sha256 {
        return Err(format!("{}: its sha256 differs from the one in {}", blob.display(), path.display()));
    }
    let mask = bytes[vertices * 12..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    let mut all = bytes[..vertices * 12].chunks_exact(12).map(|c| [0, 4, 8].map(|o| f32::from_le_bytes(c[o..o + 4].try_into().unwrap())));
    let parts = header.parts.iter().map(|p| (p.primitive, all.by_ref().take(p.vertices).collect())).collect();
    let cards = header.cards.iter().map(|c| (c.cards.clone(), all.by_ref().take(c.vertices).collect())).collect();
    let layer = SculptLayer { skin: header.skin, parts, cards, mask };
    layer.check().map_err(at)?;
    Ok((header, layer))
}

pub fn primitive_count(glb: &[u8]) -> Result<usize, String> {
    let (doc, _) = gltf::chunks(glb)?;
    Ok(doc["meshes"].as_array().into_iter().flatten().map(|m| m["primitives"].as_array().map_or(0, Vec::len)).sum())
}

fn primitive(doc: &Value, index: usize) -> Result<&Value, String> {
    doc["meshes"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|m| m["primitives"].as_array().into_iter().flatten())
        .nth(index)
        .ok_or_else(|| format!("the glb has no primitive {index}"))
}

fn span(doc: &Value, bin: &[u8], accessor: u64) -> Result<Span, String> {
    let a = &doc["accessors"][accessor as usize];
    if a["componentType"].as_u64() != Some(FLOAT) || a["type"] != "VEC3" {
        return Err(format!("accessor {accessor} is not a float VEC3"));
    }
    if !a["sparse"].is_null() {
        return Err(format!("accessor {accessor} is sparse; a sculpt needs plain vertex data"));
    }
    let view = &doc["bufferViews"][a["bufferView"].as_u64().ok_or_else(|| format!("accessor {accessor} has no buffer view"))? as usize];
    let count = a["count"].as_u64().ok_or("an accessor has no count")? as usize;
    let stride = view["byteStride"].as_u64().unwrap_or(12) as usize;
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    if stride < 12 || (count > 0 && start + (count - 1) * stride + 12 > bin.len()) {
        return Err(format!("accessor {accessor} runs past the binary chunk"));
    }
    Ok(Span { start, stride, count })
}

fn read_uvs(doc: &Value, bin: &[u8], accessor: u64, vertices: usize) -> Result<Vec<[f32; 2]>, String> {
    let a = &doc["accessors"][accessor as usize];
    if a["componentType"].as_u64() != Some(FLOAT) || a["type"] != "VEC2" || !a["sparse"].is_null() {
        return Err(format!("accessor {accessor} is not a plain float VEC2"));
    }
    let view = &doc["bufferViews"][a["bufferView"].as_u64().ok_or_else(|| format!("accessor {accessor} has no buffer view"))? as usize];
    let count = a["count"].as_u64().ok_or("an accessor has no count")? as usize;
    let stride = view["byteStride"].as_u64().unwrap_or(8) as usize;
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    if count != vertices || stride < 8 || (count > 0 && start + (count - 1) * stride + 8 > bin.len()) {
        return Err(format!("accessor {accessor} does not hold one texture coordinate per vertex inside the binary chunk"));
    }
    Ok((0..count).map(|i| [0, 4].map(|o| f32::from_le_bytes(bin[start + i * stride + o..start + i * stride + o + 4].try_into().unwrap()))).collect())
}

fn read_span(bin: &[u8], s: &Span) -> Vec<[f32; 3]> {
    (0..s.count).map(|i| [0, 4, 8].map(|o| f32::from_le_bytes(bin[s.start + i * s.stride + o..s.start + i * s.stride + o + 4].try_into().unwrap()))).collect()
}

fn write_span(bin: &mut [u8], s: &Span, values: &[[f32; 3]]) {
    for (i, v) in values.iter().enumerate() {
        for (k, x) in v.iter().enumerate() {
            let at = s.start + i * s.stride + 4 * k;
            bin[at..at + 4].copy_from_slice(&x.to_le_bytes());
        }
    }
}

pub fn read_skin(glb: &[u8], index: usize) -> Result<Skin, String> {
    let (doc, bin) = gltf::chunks(glb)?;
    let p = primitive(&doc, index)?;
    if p["mode"].as_u64().unwrap_or(4) != 4 {
        return Err(format!("primitive {index} is not a triangle list"));
    }
    let position = p["attributes"]["POSITION"].as_u64().ok_or_else(|| format!("primitive {index} has no POSITION"))?;
    let positions = read_span(bin, &span(&doc, bin, position)?);
    let normals = match p["attributes"]["NORMAL"].as_u64() {
        Some(n) => Some(read_span(bin, &span(&doc, bin, n)?)),
        None => None,
    };
    let flat = match p["indices"].as_u64() {
        Some(i) => gltf::read_indices(&doc, bin, i)?,
        None => (0..positions.len() as u32).collect(),
    };
    if flat.len() % 3 != 0 || flat.iter().any(|&v| v as usize >= positions.len()) {
        return Err(format!("primitive {index}: its index list is not whole triangles of its own vertices"));
    }
    let uvs = match p["attributes"]["TEXCOORD_0"].as_u64() {
        Some(t) => Some(read_uvs(&doc, bin, t, positions.len())?),
        None => None,
    };
    Ok(Skin { uvs, positions, normals, triangles: flat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect() })
}

pub fn write_skin(glb: &[u8], index: usize, positions: &[[f32; 3]], normals: Option<&[[f32; 3]]>) -> Result<Vec<u8>, String> {
    let (mut doc, bin) = gltf::chunks(glb)?;
    let mut bin = bin.to_vec();
    let p = primitive(&doc, index)?.clone();
    let position = p["attributes"]["POSITION"].as_u64().ok_or_else(|| format!("primitive {index} has no POSITION"))?;
    let normal = p["attributes"]["NORMAL"].as_u64();
    let users = |accessor: u64| {
        doc["meshes"].as_array().into_iter().flatten().flat_map(|m| m["primitives"].as_array().into_iter().flatten()).filter(|q| q["attributes"].as_object().is_some_and(|a| a.values().any(|v| v.as_u64() == Some(accessor)))).count()
    };
    if users(position) != 1 || normal.is_some_and(|n| users(n) != 1) {
        return Err(format!("primitive {index} shares its vertex data with another primitive"));
    }
    let at = span(&doc, &bin, position)?;
    if at.count != positions.len() {
        return Err(format!("primitive {index} has {} vertices, {} positions were given", at.count, positions.len()));
    }
    write_span(&mut bin, &at, positions);
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in positions {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    doc["accessors"][position as usize]["min"] = json!(lo);
    doc["accessors"][position as usize]["max"] = json!(hi);
    if let (Some(n), Some(values)) = (normal, normals) {
        let at = span(&doc, &bin, n)?;
        if at.count != values.len() {
            return Err(format!("primitive {index} has {} normals, {} were given", at.count, values.len()));
        }
        write_span(&mut bin, &at, values);
    }
    gltf::assemble(&doc, &bin)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glb(positions: &[[f32; 3]], normals: &[[f32; 3]], triangles: &[[u16; 3]], stride: usize) -> Vec<u8> {
        let mut bin = Vec::new();
        for (p, n) in positions.iter().zip(normals) {
            let before = bin.len();
            bin.extend(p.iter().flat_map(|x| x.to_le_bytes()));
            bin.extend(n.iter().flat_map(|x| x.to_le_bytes()));
            bin.resize(before + stride, 0);
        }
        let vertex_bytes = bin.len();
        bin.extend(triangles.iter().flatten().flat_map(|i| i.to_le_bytes()));
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let doc = json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": vertex_bytes, "byteStride": stride},
                            {"buffer": 0, "byteOffset": vertex_bytes, "byteLength": triangles.len() * 6}],
            "accessors": [{"bufferView": 0, "byteOffset": 0, "componentType": 5126, "count": positions.len(), "type": "VEC3", "min": [0, 0, 0], "max": [0, 0, 0]},
                          {"bufferView": 0, "byteOffset": 12, "componentType": 5126, "count": positions.len(), "type": "VEC3"},
                          {"bufferView": 1, "componentType": 5123, "count": triangles.len() * 3, "type": "SCALAR"}],
            "meshes": [{"name": "Head", "primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2}]}],
        });
        gltf::assemble(&doc, &bin).unwrap()
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gf-sculpt-file-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_layer_round_trips_bit_for_bit_and_a_changed_blob_is_refused() {
        let dir = temp("layer");
        let path = dir.join("brow.gfsculpt.json");
        let layer = SculptLayer { skin: 0, parts: vec![(0, vec![[0.25f32, -1.5, 0.001], [0.0, -0.0, 3.0e-7], [12.0, 0.1, -0.1]]), (3, vec![[0.0, 2.0, 0.0]; 2])], cards: Vec::new(), mask: Vec::new() };
        let header = save_layer(&path, "tester", &"a".repeat(64), &layer).unwrap();
        assert_eq!((header.parts.len(), header.blob.as_str(), header.unit.as_str(), header.skin), (2, "brow.gfsculpt.bin", "mm", 0));
        let (back, read) = load_layer(&path).unwrap();
        assert_eq!(back, header);
        assert_eq!(read.parts.len(), 2);
        assert_eq!(read.part(3), Some(&vec![[0.0, 2.0, 0.0]; 2]));
        assert!(read.part(0).unwrap().iter().zip(&layer.parts[0].1).all(|(a, b)| a.map(|x| (x + 0.0).to_bits()) == b.map(|x| (x + 0.0).to_bits())));
        assert!(!std::fs::read_to_string(&path).unwrap().contains("cards"), "a layer without cards keeps the first form of the file");
        let carded = dir.join("carded.gfsculpt.json");
        let with = SculptLayer { cards: vec![("brows".to_string(), vec![[1.0, -2.0, 0.5]; 4])], ..layer.clone() };
        let header = save_layer(&carded, "tester", &"a".repeat(64), &with).unwrap();
        assert_eq!(header.cards, vec![CardHeader { cards: "brows".into(), vertices: 4 }]);
        let read_with = load_layer(&carded).unwrap().1;
        assert_eq!((read_with.card("brows"), read_with.card("beard"), read_with.part(3)), (Some(&vec![[1.0, -2.0, 0.5]; 4]), None, Some(&vec![[0.0, 2.0, 0.0]; 2])));
        let twice = SculptLayer { cards: vec![("brows".to_string(), Vec::new()), ("brows".to_string(), Vec::new())], ..layer.clone() };
        assert!(save_layer(&carded, "tester", "x", &twice).unwrap_err().contains("listed once"));
        let masked = SculptLayer { mask: vec![0.0, 0.25, 1.0], ..with.clone() };
        let header = save_layer(&carded, "tester", &"a".repeat(64), &masked).unwrap();
        assert_eq!((header.mask_vertices, std::fs::read(dir.join("carded.gfsculpt.bin")).unwrap().len()), (3, 9 * 12 + 3 * 4));
        assert_eq!(load_layer(&carded).unwrap().1, masked);
        assert!(save_layer(&carded, "tester", "x", &SculptLayer { mask: vec![0.0; 2], ..with.clone() }).unwrap_err().contains("the skin has 3 vertices"));
        assert!(save_layer(&carded, "tester", "x", &SculptLayer { mask: vec![0.0, 1.5, 0.0], ..with.clone() }).unwrap_err().contains("from 0 to 1"));
        let blob = dir.join("brow.gfsculpt.bin");
        let mut bytes = std::fs::read(&blob).unwrap();
        bytes[5] ^= 1;
        std::fs::write(&blob, &bytes).unwrap();
        assert!(load_layer(&path).unwrap_err().contains("sha256"));
        std::fs::write(&blob, &bytes[..24]).unwrap();
        assert!(load_layer(&path).unwrap_err().contains("need 60"));
        assert!(save_layer(&dir.join("brow.json"), "tester", "x", &layer).unwrap_err().contains(SUFFIX));
        let bad = |parts| save_layer(&path, "tester", "x", &SculptLayer { skin: 0, parts, cards: Vec::new(), mask: Vec::new() }).unwrap_err();
        assert!(bad(vec![(0, vec![[f32::NAN, 0.0, 0.0]])]).contains("NaN"));
        assert!(bad(vec![(1, vec![[0.0; 3]])]).contains("skin"));
        assert!(bad(vec![(0, vec![[0.0; 3]]), (0, vec![[0.0; 3]])]).contains("twice"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_skin_is_read_and_written_in_place_also_when_interleaved() {
        let positions = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.5]];
        let normals = [[0.0f32, 0.0, 1.0]; 4];
        for stride in [24, 32] {
            let source = glb(&positions, &normals, &[[0, 1, 2], [1, 3, 2]], stride);
            let skin = read_skin(&source, 0).unwrap();
            assert_eq!(skin.positions, positions);
            assert_eq!(skin.normals.as_deref(), Some(&normals[..]));
            assert_eq!(skin.triangles, vec![[0, 1, 2], [1, 3, 2]]);
            let same = write_skin(&source, 0, &positions, Some(&normals)).unwrap();
            let again = read_skin(&same, 0).unwrap();
            assert_eq!((again.positions, again.triangles), (skin.positions.clone(), skin.triangles.clone()));
            let mut moved = positions;
            moved[3] = [1.5, 1.0, -2.0];
            let turned = [[0.0f32, 1.0, 0.0]; 4];
            let out = read_skin(&write_skin(&source, 0, &moved, Some(&turned)).unwrap(), 0).unwrap();
            assert_eq!(out.positions, moved);
            assert_eq!(out.normals.as_deref(), Some(&turned[..]));
            let (doc, _) = gltf::chunks(&write_skin(&source, 0, &moved, None).unwrap()).unwrap();
            assert_eq!(doc["accessors"][0]["max"], json!([1.5, 1.0, 0.0]));
            assert_eq!(doc["accessors"][0]["min"], json!([0.0, 0.0, -2.0]));
            assert!(write_skin(&source, 0, &positions[..3], None).unwrap_err().contains("4 vertices"));
            assert!(read_skin(&source, 1).unwrap_err().contains("no primitive 1"));
        }
    }
}
