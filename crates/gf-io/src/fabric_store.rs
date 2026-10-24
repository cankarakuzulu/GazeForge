use gf_core::catalog::BlobStore;
use gf_core::fabric::{self, Fabric, Params};
use gf_core::hash;
use serde::{Deserialize, Serialize};

use crate::store::Store;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FabricManifest {
    pub format: String,
    pub name: String,
    pub params: Params,
    pub albedo: String,
    pub normal: String,
    pub size: usize,
    pub tile_m: f64,
    pub repeats_per_m: f64,
    pub thread_mm: f64,
    pub mean_linear: [f64; 3],
}

pub struct LoadedFabric {
    pub manifest: FabricManifest,
    pub albedo: Vec<u8>,
    pub normal: Vec<u8>,
}

impl Store {
    pub fn put_fabric(&self, name: &str, params: &Params, made: &Fabric) -> Result<(String, FabricManifest), String> {
        let p = params.canonical();
        let albedo = hash::reference(&self.put(&crate::png::rgba(made.size, made.size, &made.albedo)?)?);
        let normal = hash::reference(&self.put(&crate::png::rgba(made.size, made.size, &made.normal)?)?);
        let r = |x: f64| (x * 1e4).round() / 1e4;
        let manifest = FabricManifest {
            format: fabric::FORMAT.into(),
            name: name.into(),
            albedo,
            normal,
            size: made.size,
            tile_m: p.tile_mm / 1000.0,
            repeats_per_m: r(p.repeats_per_m()),
            thread_mm: r(p.pitch_mm()),
            mean_linear: made.mean_linear.map(r),
            params: p,
        };
        Ok((self.put_manifest("fabrics", &manifest)?, manifest))
    }

    pub fn fabric_manifest(&self, reference: &str) -> Result<FabricManifest, String> {
        let m: FabricManifest = self.get_manifest("fabrics", reference)?;
        if m.format != fabric::FORMAT {
            return Err(format!("fabric {reference} has format {:?}", m.format));
        }
        Ok(m)
    }

    pub fn load_fabric(&self, reference: &str) -> Result<LoadedFabric, String> {
        let manifest = self.fabric_manifest(reference)?;
        let decode = |r: &str, what: &str| -> Result<Vec<u8>, String> {
            let (w, h, rgba) = crate::png::decode_rgba(&self.get_ref(r)?)?;
            if w != manifest.size || h != manifest.size {
                return Err(format!("fabric {reference}: its {what} is {w}x{h}, the manifest says {}", manifest.size));
            }
            Ok(rgba)
        };
        let albedo = decode(&manifest.albedo, "albedo")?;
        let normal = decode(&manifest.normal, "normal")?;
        Ok(LoadedFabric { manifest, albedo, normal })
    }

    pub fn fabric_list(&self) -> Result<Vec<(String, FabricManifest)>, String> {
        let dir = self.root.join("fabrics");
        let Ok(entries) = std::fs::read_dir(&dir) else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for e in entries.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(hex) = name.strip_suffix(".json") else { continue };
            let reference = hash::reference(hex);
            if let Ok(m) = self.fabric_manifest(&reference) {
                out.push((reference, m));
            }
        }
        out.sort_by(|a, b| a.1.name.cmp(&b.1.name).then(a.0.cmp(&b.0)));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fabric_round_trips_through_the_store_and_is_content_addressed() {
        let dir = std::env::temp_dir().join(format!("gf-fabric-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir).unwrap();
        let p: Params = serde_json::from_value(serde_json::json!({"kind": "twill", "size": 64, "colour": [0.2, 0.3, 0.6]})).unwrap();
        let made = fabric::generate(&p).unwrap();
        let (a, m) = store.put_fabric("blue twill", &p, &made).unwrap();
        let (b, _) = store.put_fabric("blue twill", &p, &fabric::generate(&p).unwrap()).unwrap();
        assert_eq!(a, b, "the same parameters give the same reference");
        let back = store.load_fabric(&a).unwrap();
        assert_eq!(back.albedo, made.albedo);
        assert_eq!(back.normal, made.normal);
        assert_eq!(m.repeats_per_m, 10.0);
        assert_eq!(store.fabric_list().unwrap().len(), 1);
        assert!(store.load_fabric(&hash::reference(&"0".repeat(64))).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
