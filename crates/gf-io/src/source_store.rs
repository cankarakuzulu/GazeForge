use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use gf_core::hash::Sha256Stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const FORMAT: &str = "gazeforge.store.source/1";
pub const MANIFEST: &str = "source.json";
pub const ENV: &str = "GAZEFORGE_SOURCES";
pub const DEFAULT_ROOT: &str = "data/sources";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceFile {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceManifest {
    pub format: String,
    pub name: String,
    #[serde(default)]
    pub origin: String,
    pub head: SourceFile,
    #[serde(default)]
    pub maps: BTreeMap<String, SourceFile>,
    #[serde(default)]
    pub cards: BTreeMap<String, SourceFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<SourcePart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub card_parts: Vec<CardPart>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardPart {
    pub cards: String,
    pub follow: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

pub const SKIN_ROLE: &str = "skin";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcePart {
    pub primitive: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alpha_cut: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub eyeball: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Primitive {
    pub mesh: String,
    pub material: String,
    pub vertices: u64,
    pub triangles: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HeadCounts {
    pub primitives: Vec<Primitive>,
    pub vertices: u64,
    pub triangles: u64,
    pub joints: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileState {
    pub role: String,
    pub file: String,
    pub bytes: u64,
    pub bytes_on_disk: Option<u64>,
    pub sha256_matches: Option<bool>,
}

impl FileState {
    pub fn problem(&self) -> Option<String> {
        match (self.bytes_on_disk, self.sha256_matches) {
            (None, _) => Some(format!("{} ({}) is missing", self.role, self.file)),
            (Some(n), _) if n != self.bytes => Some(format!("{} ({}) has {n} bytes, the manifest says {}", self.role, self.file, self.bytes)),
            (_, Some(false)) => Some(format!("{} ({}) has another sha256 than the manifest", self.role, self.file)),
            _ => None,
        }
    }
}

pub fn root(explicit: Option<&Path>) -> PathBuf {
    match explicit {
        Some(p) => p.to_path_buf(),
        None => std::env::var_os(ENV).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT_ROOT)),
    }
}

pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("is empty");
    }
    if name.starts_with('.') || name.ends_with('.') || name.ends_with(' ') {
        return Some("starts or ends with a dot or a space");
    }
    if name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()) {
        return Some("has a path separator or a character a file name cannot hold");
    }
    None
}

fn hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl SourceManifest {
    pub fn files(&self) -> Vec<(String, &SourceFile)> {
        let mut out = vec![("head".to_string(), &self.head)];
        out.extend(self.maps.iter().map(|(k, f)| (format!("maps.{k}"), f)));
        out.extend(self.cards.iter().map(|(k, f)| (format!("cards.{k}"), f)));
        out
    }

    pub fn check(&self) -> Result<(), String> {
        if self.format != FORMAT {
            return Err(format!("format is {:?}, this reader takes {FORMAT:?}", self.format));
        }
        if let Some(why) = name_problem(&self.name) {
            return Err(format!("name {:?} {why}", self.name));
        }
        for (role, f) in self.files() {
            if let Some(why) = name_problem(&f.file) {
                return Err(format!("{role}: file {:?} {why}", f.file));
            }
            if !hex64(&f.sha256) {
                return Err(format!("{role}: sha256 is not 64 lowercase hex digits"));
            }
        }
        for (i, p) in self.parts.iter().enumerate() {
            if self.parts[..i].iter().any(|q| q.primitive == p.primitive) {
                return Err(format!("parts: primitive {} is listed twice", p.primitive));
            }
            if p.role == SKIN_ROLE && self.parts[..i].iter().any(|q| q.role == SKIN_ROLE) {
                return Err("parts: two primitives have the role \"skin\"".into());
            }
            if p.eyeball && (p.follow.is_some() || p.primitive == self.skin()) {
                return Err(format!("parts: primitive {} is an eyeball; an eyeball is not the skin and follows nothing", p.primitive));
            }
            if let Some(follow) = &p.follow {
                if gf_geom::follow::Follow::parse(follow).is_none() {
                    return Err(format!("parts: primitive {} has follow {follow:?}; it is one of {:?}", p.primitive, gf_geom::follow::Follow::NAMES));
                }
                if p.primitive == self.skin() {
                    return Err(format!("parts: primitive {} is the skin, which follows nothing", p.primitive));
                }
            }
            if let Some(map) = p.map.as_ref().filter(|m| !self.maps.contains_key(*m)) {
                return Err(format!("parts: primitive {} names the map {map:?}, which is not in maps", p.primitive));
            }
        }
        for (i, c) in self.card_parts.iter().enumerate() {
            let Some(file) = self.cards.get(&c.cards) else { return Err(format!("card_parts: {:?} is not in cards", c.cards)) };
            if !file.file.to_ascii_lowercase().ends_with(".glb") {
                return Err(format!("card_parts: cards.{} is {:?}, which is not a glb", c.cards, file.file));
            }
            if self.card_parts[..i].iter().any(|q| q.cards == c.cards) {
                return Err(format!("card_parts: {:?} is listed twice", c.cards));
            }
            if gf_geom::follow::Follow::parse(&c.follow).is_none() {
                return Err(format!("card_parts: {:?} has follow {:?}; it is one of {:?}", c.cards, c.follow, gf_geom::follow::Follow::NAMES));
            }
            if let Some(cover) = c.cover.as_ref().filter(|k| self.cover(k).is_none()) {
                return Err(format!("card_parts: {:?} names the cover {cover:?}, which is not in cards or maps", c.cards));
            }
        }
        Ok(())
    }

    pub fn cover(&self, key: &str) -> Option<&SourceFile> {
        self.cards.get(key).or_else(|| self.maps.get(key))
    }

    pub fn part(&self, primitive: usize) -> Option<&SourcePart> {
        self.parts.iter().find(|p| p.primitive == primitive)
    }

    pub fn skin(&self) -> usize {
        self.parts.iter().find(|p| p.role == SKIN_ROLE).map_or(0, |p| p.primitive)
    }
}

pub fn load(root: &Path, name: &str) -> Result<SourceManifest, String> {
    if let Some(why) = name_problem(name) {
        return Err(format!("source name {name:?} {why}"));
    }
    let path = root.join(name).join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let manifest: SourceManifest = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    manifest.check().map_err(|e| format!("{}: {e}", path.display()))?;
    if manifest.name != name {
        return Err(format!("{}: its name is {:?}, its folder is {name:?}", path.display(), manifest.name));
    }
    Ok(manifest)
}

pub fn list(root: &Path) -> Vec<(String, Result<SourceManifest, String>)> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut out = Vec::new();
    for e in entries.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().join(MANIFEST).is_file() {
            let loaded = load(root, &name);
            out.push((name, loaded));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut stream = Sha256Stream::default();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            return Ok(stream.hex());
        }
        stream.update(&buffer[..n]);
    }
}

pub fn states(root: &Path, manifest: &SourceManifest, with_sha256: bool) -> Vec<FileState> {
    let folder = root.join(&manifest.name);
    manifest
        .files()
        .into_iter()
        .map(|(role, f)| {
            let path = folder.join(&f.file);
            let bytes_on_disk = std::fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len());
            let sha256_matches = match (with_sha256, bytes_on_disk) {
                (true, Some(_)) => Some(file_sha256(&path).is_ok_and(|h| h == f.sha256)),
                _ => None,
            };
            FileState { role, file: f.file.clone(), bytes: f.bytes, bytes_on_disk, sha256_matches }
        })
        .collect()
}

pub fn glb_document(path: &Path) -> Result<Value, String> {
    let at = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::File::open(path).map_err(at)?;
    let mut header = [0u8; 20];
    file.read_exact(&mut header).map_err(at)?;
    let word = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    if word(0) != 0x4654_6C67 || word(4) != 2 || word(16) != 0x4E4F_534A {
        return Err(format!("{}: not a glTF 2.0 binary", path.display()));
    }
    let mut json = vec![0u8; word(12) as usize];
    file.read_exact(&mut json).map_err(at)?;
    serde_json::from_slice(&json).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn head_counts(doc: &Value) -> Result<HeadCounts, String> {
    let count = |index: &Value| -> Result<u64, String> {
        let i = index.as_u64().ok_or("a primitive names no accessor")? as usize;
        doc["accessors"][i]["count"].as_u64().ok_or_else(|| format!("accessor {i} has no count"))
    };
    let mut primitives = Vec::new();
    for mesh in doc["meshes"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let name = mesh["name"].as_str().unwrap_or("").to_string();
        for p in mesh["primitives"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let material = p["material"].as_u64().and_then(|m| doc["materials"][m as usize]["name"].as_str()).unwrap_or("").to_string();
            let vertices = count(&p["attributes"]["POSITION"])?;
            let corners = if p["indices"].is_null() { vertices } else { count(&p["indices"])? };
            let triangles = if p["mode"].as_u64().unwrap_or(4) == 4 { corners / 3 } else { 0 };
            primitives.push(Primitive { mesh: name.clone(), material, vertices, triangles });
        }
    }
    let joints = doc["skins"].as_array().map(Vec::as_slice).unwrap_or(&[]).iter().map(|s| s["joints"].as_array().map_or(0, Vec::len) as u64).max().unwrap_or(0);
    Ok(HeadCounts { vertices: primitives.iter().map(|p| p.vertices).sum(), triangles: primitives.iter().map(|p| p.triangles).sum(), primitives, joints })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gf_core::hash::sha256_hex;
    use serde_json::json;

    fn tiny_glb() -> Vec<u8> {
        let doc = json!({
            "asset": {"version": "2.0"},
            "accessors": [{"count": 4}, {"count": 6}, {"count": 3}],
            "materials": [{"name": "SkinMaterial"}],
            "meshes": [{"name": "Skin", "primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]},
                       {"name": "Teeth", "primitives": [{"attributes": {"POSITION": 2}}]}],
            "skins": [{"joints": [0, 1, 2, 3, 4]}],
        });
        let mut json = serde_json::to_vec(&doc).unwrap();
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let mut out = Vec::new();
        out.extend(0x4654_6C67u32.to_le_bytes());
        out.extend(2u32.to_le_bytes());
        out.extend((20 + json.len() as u32).to_le_bytes());
        out.extend((json.len() as u32).to_le_bytes());
        out.extend(0x4E4F_534Au32.to_le_bytes());
        out.extend(json);
        out
    }

    fn entry(folder: &Path, file: &str, bytes: &[u8]) -> SourceFile {
        std::fs::write(folder.join(file), bytes).unwrap();
        SourceFile { file: file.into(), sha256: sha256_hex(bytes), bytes: bytes.len() as u64 }
    }

    fn make(root: &Path, name: &str) -> SourceManifest {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let manifest = SourceManifest {
            format: FORMAT.into(),
            name: name.into(),
            origin: "made by a test".into(),
            head: entry(&folder, "head.glb", &tiny_glb()),
            maps: BTreeMap::from([("base_color".to_string(), entry(&folder, "base.png", b"not a real image"))]),
            cards: BTreeMap::new(),
            parts: Vec::new(),
            card_parts: Vec::new(),
        };
        std::fs::write(folder.join(MANIFEST), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        manifest
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gf-source-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_source_is_listed_loaded_and_counted() {
        let root = temp("list");
        let made = make(&root, "tester");
        std::fs::create_dir_all(root.join("no_manifest")).unwrap();
        let found = list(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "tester");
        assert_eq!(found[0].1.as_ref().unwrap(), &made);
        let counts = head_counts(&glb_document(&root.join("tester").join("head.glb")).unwrap()).unwrap();
        assert_eq!(counts.primitives, vec![
            Primitive { mesh: "Skin".into(), material: "SkinMaterial".into(), vertices: 4, triangles: 2 },
            Primitive { mesh: "Teeth".into(), material: String::new(), vertices: 3, triangles: 1 },
        ]);
        assert_eq!((counts.vertices, counts.triangles, counts.joints), (7, 3, 5));
        assert!(list(&root.join("absent")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_byte_a_changed_size_and_a_missing_file_are_found() {
        let root = temp("verify");
        let made = make(&root, "tester");
        assert!(states(&root, &made, true).iter().all(|s| s.problem().is_none() && s.sha256_matches == Some(true)));
        let base = root.join("tester").join("base.png");
        std::fs::write(&base, b"not a real imagE").unwrap();
        assert!(states(&root, &made, false).iter().all(|s| s.problem().is_none()), "the size check alone cannot see a changed byte");
        let after = states(&root, &made, true);
        assert_eq!(after.iter().filter(|s| s.problem().is_some()).map(|s| s.role.as_str()).collect::<Vec<_>>(), vec!["maps.base_color"]);
        std::fs::write(&base, b"shorter").unwrap();
        assert!(states(&root, &made, false)[1].problem().unwrap().contains("7 bytes"));
        std::fs::remove_file(&base).unwrap();
        assert!(states(&root, &made, true)[1].problem().unwrap().contains("missing"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bad_manifests_and_names_are_refused() {
        let root = temp("refuse");
        let made = make(&root, "tester");
        let write = |m: &Value| std::fs::write(root.join("tester").join(MANIFEST), serde_json::to_vec(m).unwrap()).unwrap();
        let good = serde_json::to_value(&made).unwrap();
        for (pointer, value, expect) in [
            ("/format", json!("gazeforge.store.source/2"), "format"),
            ("/name", json!("other"), "its folder"),
            ("/head/file", json!("up/../head.glb"), "path separator"),
            ("/head/file", json!("../head.glb"), "dot"),
            ("/head/sha256", json!("ABC"), "64 lowercase hex"),
            ("/maps/base_color/file", json!("sub/base.png"), "path separator"),
        ] {
            let mut bad = good.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            write(&bad);
            let e = load(&root, "tester").unwrap_err();
            assert!(e.contains(expect), "{pointer}: {e}");
        }
        let mut extra = good.clone();
        extra["surprise"] = json!(1);
        write(&extra);
        assert!(load(&root, "tester").unwrap_err().contains("surprise"));
        write(&good);
        assert_eq!(load(&root, "tester").unwrap(), made);
        assert_eq!((made.skin(), made.part(0)), (0, None));
        let with = |parts: Value| {
            let mut m = good.clone();
            m["parts"] = parts;
            write(&m);
            load(&root, "tester")
        };
        let viewed = with(json!([{"primitive": 1, "role": "skin", "map": "base_color"}, {"primitive": 0, "hidden": true}, {"primitive": 2, "map": "base_color", "alpha_cut": true}])).unwrap();
        assert_eq!((viewed.skin(), viewed.part(0).unwrap().hidden, viewed.part(2).unwrap().alpha_cut, viewed.part(1).unwrap().map.as_deref()), (1, true, true, Some("base_color")));
        assert!(with(json!([{"primitive": 0}, {"primitive": 0}])).unwrap_err().contains("twice"));
        assert!(with(json!([{"primitive": 0, "role": "skin"}, {"primitive": 1, "role": "skin"}])).unwrap_err().contains("two primitives"));
        assert!(with(json!([{"primitive": 0, "map": "absent"}])).unwrap_err().contains("not in maps"));
        assert!(with(json!([{"primitive": 0, "colour": "red"}])).unwrap_err().contains("colour"));
        let moved = with(json!([{"primitive": 1, "follow": "pieces"}, {"primitive": 2, "follow": "surface"}, {"primitive": 3, "eyeball": true}])).unwrap();
        assert_eq!((moved.part(1).unwrap().follow.as_deref(), moved.part(2).unwrap().follow.as_deref(), moved.part(3).unwrap().eyeball), (Some("pieces"), Some("surface"), true));
        assert!(with(json!([{"primitive": 1, "follow": "glue"}])).unwrap_err().contains("it is one of"));
        assert!(with(json!([{"primitive": 0, "follow": "surface"}])).unwrap_err().contains("follows nothing"));
        assert!(with(json!([{"primitive": 1, "role": "skin", "follow": "surface"}])).unwrap_err().contains("follows nothing"));
        assert!(with(json!([{"primitive": 1, "eyeball": true, "follow": "surface"}])).unwrap_err().contains("an eyeball is not the skin"));
        assert!(with(json!([{"primitive": 0, "eyeball": true}])).unwrap_err().contains("an eyeball is not the skin"));
        let carded = |cards: Value, card_parts: Value| {
            let mut m = good.clone();
            m["cards"] = cards;
            m["card_parts"] = card_parts;
            write(&m);
            load(&root, "tester")
        };
        let file = |name: &str| json!({"file": name, "sha256": "0".repeat(64), "bytes": 1});
        let both = json!({"brows": file("brows.glb"), "atlas": file("atlas.png")});
        let ok = carded(both.clone(), json!([{"cards": "brows", "follow": "surface", "cover": "atlas"}])).unwrap();
        assert_eq!((ok.card_parts[0].cards.as_str(), ok.cover("atlas").unwrap().file.as_str(), ok.cover("base_color").is_some()), ("brows", "atlas.png", true));
        assert!(carded(both.clone(), json!([{"cards": "beard", "follow": "surface"}])).unwrap_err().contains("not in cards"));
        assert!(carded(both.clone(), json!([{"cards": "atlas", "follow": "surface"}])).unwrap_err().contains("not a glb"));
        assert!(carded(both.clone(), json!([{"cards": "brows", "follow": "glue"}])).unwrap_err().contains("it is one of"));
        assert!(carded(both.clone(), json!([{"cards": "brows", "follow": "surface", "cover": "absent"}])).unwrap_err().contains("not in cards or maps"));
        assert!(carded(both, json!([{"cards": "brows", "follow": "surface"}, {"cards": "brows", "follow": "pieces"}])).unwrap_err().contains("twice"));
        write(&good);
        for name in ["", "..", "a/b", "a\\b", ".hidden", "c:x"] {
            assert!(load(&root, name).is_err(), "{name:?} accepted");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
