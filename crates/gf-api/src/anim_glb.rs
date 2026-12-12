use serde_json::Value;

pub use gf_geom::clip_glb::{Animation as Clip, Channel, append, morph_nodes, node_index};

pub struct Rest {
    pub node: usize,
    pub path: String,
    pub rest: Vec<f32>,
    pub poses: Vec<(usize, Vec<f32>)>,
}

pub fn shape_poses(doc: &Value, bin: &[u8], shapes: &[String]) -> Result<Vec<Rest>, String> {
    let mut rests: Vec<Rest> = Vec::new();
    for anim in doc["animations"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let Some(name) = anim["name"].as_str() else { continue };
        let Some(shape) = shapes.iter().position(|s| s == name) else { continue };
        for ch in anim["channels"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let path = ch["target"]["path"].as_str().unwrap_or("");
            if path != "rotation" && path != "translation" {
                continue;
            }
            let node = ch["target"]["node"].as_u64().ok_or("a channel has no node")? as usize;
            let sampler = &anim["samplers"][ch["sampler"].as_u64().ok_or("a channel has no sampler")? as usize];
            let values = gf_io::gltf::read_plain(doc, bin, sampler["output"].as_u64().ok_or("a sampler has no output")?)?;
            let width = if path == "rotation" { 4 } else { 3 };
            if values.len() < 2 * width {
                return Err(format!("animation {name}: a {path} channel has fewer than two keys"));
            }
            let (rest, pose) = (values[..width].to_vec(), values[values.len() - width..].to_vec());
            match rests.iter_mut().find(|r| r.node == node && r.path == path) {
                Some(r) => r.poses.push((shape, pose)),
                None => rests.push(Rest { node, path: path.to_string(), rest, poses: vec![(shape, pose)] }),
            }
        }
    }
    Ok(rests)
}
