use std::path::{Path, PathBuf};

use gf_io::source_store::{self as store, SourceManifest};
use serde_json::{Value, json};

use crate::commands::{obj, shape, text};
use crate::resources::slashed;
use crate::{ApiError, Ctx};

fn root_field() -> Value {
    json!({"type": "string", "minLength": 1, "description": format!("the folder that holds one folder per source; default: the {} environment variable, then {}", store::ENV, store::DEFAULT_ROOT)})
}

fn root_of(input: &Value) -> PathBuf {
    let given = text(input, "sources");
    store::root(if given.is_empty() { None } else { Some(Path::new(given)) })
}

fn counts(root: &Path, manifest: &SourceManifest) -> Result<Value, String> {
    let doc = store::glb_document(&root.join(&manifest.name).join(&manifest.head.file))?;
    serde_json::to_value(store::head_counts(&doc)?).map_err(|e| e.to_string())
}

fn row(root: &Path, manifest: &SourceManifest) -> Value {
    let mut problems: Vec<String> = store::states(root, manifest, false).iter().filter_map(|s| s.problem()).collect();
    let head = match counts(root, manifest) {
        Ok(c) => c,
        Err(e) => {
            problems.push(e);
            Value::Null
        }
    };
    json!({"name": manifest.name, "origin": manifest.origin, "head": head,
           "maps": manifest.maps.keys().collect::<Vec<_>>(), "cards": manifest.cards.keys().collect::<Vec<_>>(),
           "bytes": manifest.files().iter().map(|(_, f)| f.bytes).sum::<u64>(), "problems": problems})
}

pub fn list_input() -> Value {
    obj(json!({"sources": root_field()}), &[])
}

pub fn list_output() -> Value {
    shape(json!({"root": {"type": "string"},
                 "sources": {"type": "array", "description": "per source: name, origin, head (primitives with mesh, material, vertices and triangles; totals; joints), the names of its maps and cards, bytes, problems"},
                 "unreadable": {"type": "array", "description": "per folder whose manifest this reader refuses: folder, problem"}}))
}

pub fn list(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let root = root_of(input);
    let mut sources = Vec::new();
    let mut unreadable = Vec::new();
    for (folder, loaded) in store::list(&root) {
        match loaded {
            Ok(m) => sources.push(row(&root, &m)),
            Err(problem) => unreadable.push(json!({"folder": folder, "problem": problem})),
        }
    }
    Ok(json!({"root": slashed(&root), "sources": sources, "unreadable": unreadable}))
}

pub fn show_input() -> Value {
    obj(json!({"name": {"type": "string", "minLength": 1},
               "sources": root_field(),
               "verify": {"type": "boolean", "description": "also read every file and compare its sha256 with the manifest"}}),
        &["name"])
}

pub fn show_output() -> Value {
    shape(json!({"root": {"type": "string"}, "folder": {"type": "string"},
                 "manifest": {"type": "object"},
                 "head": {"type": "object", "description": "primitives (mesh, material, vertices, triangles), vertices, triangles, joints"},
                 "files": {"type": "array", "description": "per file: role, file, bytes (manifest), bytes_on_disk (null when missing), sha256_matches (null without verify)"},
                 "verified": {"type": "boolean", "description": "true when verify was asked"},
                 "intact": {"type": "boolean", "description": "true when problems is empty"},
                 "problems": {"type": "array", "items": {"type": "string"}}}))
}

pub fn show(_: &Ctx, input: &Value) -> Result<Value, ApiError> {
    let root = root_of(input);
    let name = text(input, "name");
    if let Some(why) = store::name_problem(name) {
        return Err(ApiError::invalid(format!("source name {name:?} {why}")));
    }
    if !root.join(name).join(store::MANIFEST).is_file() {
        let known: Vec<String> = store::list(&root).into_iter().map(|(n, _)| n).collect();
        return Err(ApiError::not_found(format!("no source named {name:?} in {}", slashed(&root)))
            .details(json!({"sources": known}))
            .hint("sources.list names the sources of a folder"));
    }
    let manifest = store::load(&root, name).map_err(ApiError::invalid)?;
    let verify = input.get("verify").and_then(Value::as_bool).unwrap_or(false);
    let states = store::states(&root, &manifest, verify);
    let mut problems: Vec<String> = states.iter().filter_map(|s| s.problem()).collect();
    let head = match counts(&root, &manifest) {
        Ok(c) => c,
        Err(e) => {
            problems.push(e);
            Value::Null
        }
    };
    Ok(json!({"root": slashed(&root), "folder": slashed(&root.join(name)), "manifest": manifest, "head": head,
              "files": states, "verified": verify, "intact": problems.is_empty(), "problems": problems}))
}

pub fn argv(verb: &str, opts: &std::collections::HashMap<String, String>) -> Result<Value, String> {
    let known: &[&str] = match verb {
        "list" => &["sources"],
        "show" | "verify" => &["sources", "name"],
        _ => return Err(format!("sources: unknown verb {verb} (known: list, show, verify)")),
    };
    if let Some(bad) = opts.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(format!("sources {verb}: unknown option --{bad} (known: {})", known.iter().map(|k| format!("--{k}")).collect::<Vec<_>>().join(" ")));
    }
    let mut input = serde_json::Map::new();
    for (k, v) in opts {
        input.insert(k.clone(), json!(v));
    }
    if verb == "verify" {
        input.insert("verify".into(), json!(true));
    }
    let command = if verb == "list" { "sources.list" } else { "sources.show" };
    let mut envelope = crate::call(&Ctx::from_env(), command, &Value::Object(input));
    if verb == "verify" && envelope["ok"] == json!(true) && envelope["result"]["intact"] == json!(false) {
        let problems = envelope["result"]["problems"].clone();
        envelope = crate::envelope(command, Err(ApiError::invalid("the source's files do not match its manifest").details(json!({"problems": problems}))));
    }
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gf_core::hash::sha256_hex;

    fn glb() -> Vec<u8> {
        let mut json = serde_json::to_vec(&json!({"asset": {"version": "2.0"}, "accessors": [{"count": 3}],
            "meshes": [{"name": "Skin", "primitives": [{"attributes": {"POSITION": 0}}]}], "skins": [{"joints": [0, 1]}]})).unwrap();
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

    fn make(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("gf-api-sources-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("tester");
        std::fs::create_dir_all(&folder).unwrap();
        let head = glb();
        std::fs::write(folder.join("head.glb"), &head).unwrap();
        std::fs::write(folder.join("base.png"), b"pixels").unwrap();
        let manifest = json!({"format": store::FORMAT, "name": "tester", "origin": "made by a test",
            "head": {"file": "head.glb", "sha256": sha256_hex(&head), "bytes": head.len()},
            "maps": {"base_color": {"file": "base.png", "sha256": sha256_hex(b"pixels"), "bytes": 6}}});
        std::fs::write(folder.join(store::MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        std::fs::create_dir_all(root.join("broken")).unwrap();
        std::fs::write(root.join("broken").join(store::MANIFEST), b"{}").unwrap();
        root
    }

    fn opts(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn list_and_show_report_a_source_and_verify_fails_on_a_changed_byte() {
        let root = make("flow");
        let at = slashed(&root);
        let listed = argv("list", &opts(&[("sources", &at)])).unwrap();
        assert_eq!(listed["ok"], json!(true), "{listed}");
        let sources = listed["result"]["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["name"], "tester");
        assert_eq!(sources[0]["head"]["vertices"], 3);
        assert_eq!(sources[0]["head"]["triangles"], 1);
        assert_eq!(sources[0]["head"]["joints"], 2);
        assert_eq!(sources[0]["maps"], json!(["base_color"]));
        assert_eq!(sources[0]["problems"], json!([]));
        assert_eq!(listed["result"]["unreadable"][0]["folder"], "broken");

        let verified = argv("verify", &opts(&[("sources", &at), ("name", "tester")])).unwrap();
        assert_eq!(verified["ok"], json!(true), "{verified}");
        assert_eq!(verified["result"]["intact"], json!(true));
        assert_eq!(verified["result"]["verified"], json!(true));

        std::fs::write(root.join("tester").join("base.png"), b"pixelz").unwrap();
        let shown = argv("show", &opts(&[("sources", &at), ("name", "tester")])).unwrap();
        assert_eq!(shown["result"]["intact"], json!(true), "show without verify compares sizes only");
        let failed = argv("verify", &opts(&[("sources", &at), ("name", "tester")])).unwrap();
        assert_eq!(failed["ok"], json!(false), "{failed}");
        assert!(failed["error"]["details"]["problems"][0].as_str().unwrap().contains("maps.base_color"));

        let missing = argv("show", &opts(&[("sources", &at), ("name", "nobody")])).unwrap();
        assert_eq!(crate::error_code(&missing), Some(crate::Code::NotFound));
        assert_eq!(missing["error"]["details"]["sources"], json!(["broken", "tester"]));
        assert!(argv("show", &opts(&[("sources", &at), ("nmae", "tester")])).unwrap_err().contains("--nmae"));
        assert!(argv("drop", &opts(&[])).unwrap_err().contains("unknown verb"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
