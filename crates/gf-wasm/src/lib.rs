use gf_geom::placement::angle_weighted_normals;

pub struct Kernel {
    vertices: usize,
    triangles: Vec<[u32; 3]>,
    offsets: Vec<u32>,
    index: Vec<u32>,
    delta: Vec<i16>,
    scale: Vec<f32>,
    weights: Vec<f32>,
    anchor: Vec<f32>,
    extra: Vec<f32>,
    reference: Vec<f32>,
    out: Vec<f32>,
    normals: Vec<f32>,
    work: Vec<[f64; 3]>,
}

impl Kernel {
    pub fn new(vertices: usize, triangles: Vec<[u32; 3]>, offsets: Vec<u32>, index: Vec<u32>, delta: Vec<i16>, scale: Vec<f32>) -> Result<Kernel, String> {
        let targets = scale.len();
        if offsets.len() != targets + 1 || offsets[0] != 0 {
            return Err(format!("offsets must be {} values starting at 0", targets + 1));
        }
        if offsets.windows(2).any(|w| w[1] < w[0]) || offsets[targets] as usize != index.len() || delta.len() != index.len() * 3 {
            return Err("offsets, index and delta lengths disagree".into());
        }
        if index.iter().any(|&i| i as usize >= vertices) || triangles.iter().flatten().any(|&i| i as usize >= vertices) {
            return Err("an index is outside the vertex range".into());
        }
        let n = vertices * 3;
        Ok(Kernel {
            vertices,
            triangles,
            offsets,
            index,
            delta,
            scale,
            weights: vec![0.0; targets],
            anchor: vec![0.0; n],
            extra: vec![0.0; n],
            reference: vec![0.0; n],
            out: vec![0.0; n],
            normals: vec![0.0; n],
            work: vec![[0.0; 3]; vertices],
        })
    }

    pub fn weights(&mut self) -> &mut [f32] {
        &mut self.weights
    }

    pub fn anchor(&mut self) -> &mut [f32] {
        &mut self.anchor
    }

    pub fn extra(&mut self) -> &mut [f32] {
        &mut self.extra
    }

    pub fn reference(&mut self) -> &mut [f32] {
        &mut self.reference
    }

    pub fn positions(&self) -> &[f32] {
        &self.out
    }

    pub fn normals(&self) -> &[f32] {
        &self.normals
    }

    pub fn preview(&mut self, with_extra: bool) -> usize {
        self.out.copy_from_slice(&self.anchor);
        if with_extra {
            for (o, e) in self.out.iter_mut().zip(&self.extra) {
                *o += *e;
            }
        }
        let mut used = 0;
        for t in 0..self.scale.len() {
            let w = self.weights[t];
            if w == 0.0 {
                continue;
            }
            used += 1;
            let s = w * self.scale[t];
            let (a, b) = (self.offsets[t] as usize, self.offsets[t + 1] as usize);
            for e in a..b {
                let v = self.index[e] as usize * 3;
                let d = &self.delta[e * 3..e * 3 + 3];
                self.out[v] += s * d[0] as f32;
                self.out[v + 1] += s * d[1] as f32;
                self.out[v + 2] += s * d[2] as f32;
            }
        }
        for (g, w) in self.work.iter_mut().enumerate() {
            *w = [self.out[g * 3] as f64, self.out[g * 3 + 1] as f64, self.out[g * 3 + 2] as f64];
        }
        let normals = angle_weighted_normals(&self.work, &self.triangles);
        for (g, n) in normals.iter().enumerate() {
            self.normals[g * 3] = n[0] as f32;
            self.normals[g * 3 + 1] = n[1] as f32;
            self.normals[g * 3 + 2] = n[2] as f32;
        }
        used
    }

    pub fn flips_against(&self, other: &[f32]) -> usize {
        let at = |p: &[f32], i: u32| [p[i as usize * 3] as f64, p[i as usize * 3 + 1] as f64, p[i as usize * 3 + 2] as f64];
        let face = |p: &[f32], t: &[u32; 3]| {
            let (a, b, c) = (at(p, t[0]), at(p, t[1]), at(p, t[2]));
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        };
        self.triangles
            .iter()
            .filter(|t| {
                let (m, n) = (face(&self.out, t), face(other, t));
                m[0] * n[0] + m[1] * n[1] + m[2] * n[2] < 0.0
            })
            .count()
    }

    pub fn vertices(&self) -> usize {
        self.vertices
    }
}

fn copy<T: Copy>(ptr: *const T, len: usize) -> Vec<T> {
    if len == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
}

/// # Safety
/// The returned buffer is freed with `gf_free` and the same length.
#[unsafe(no_mangle)]
pub extern "C" fn gf_alloc(len: usize) -> *mut u8 {
    let mut buffer = vec![0u8; len.max(1)];
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// # Safety
/// `ptr` and `len` come from one `gf_alloc` call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_free(ptr: *mut u8, len: usize) {
    drop(unsafe { Vec::from_raw_parts(ptr, len.max(1), len.max(1)) });
}

/// # Safety
/// Every pointer addresses the element count its length argument implies, as written by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_kernel_new(
    vertices: usize,
    triangles: *const u32,
    triangle_count: usize,
    targets: usize,
    offsets: *const u32,
    index: *const u32,
    entries: usize,
    delta: *const i16,
    scale: *const f32,
) -> *mut Kernel {
    let flat = copy(triangles, triangle_count * 3);
    let tris = flat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
    match Kernel::new(vertices, tris, copy(offsets, targets + 1), copy(index, entries), copy(delta, entries * 3), copy(scale, targets)) {
        Ok(k) => Box::into_raw(Box::new(k)),
        Err(_) => std::ptr::null_mut(),
    }
}

fn kernel<'a>(k: *mut Kernel) -> &'a mut Kernel {
    unsafe { &mut *k }
}

/// # Safety
/// `k` comes from `gf_kernel_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_weights(k: *mut Kernel) -> *mut f32 {
    kernel(k).weights().as_mut_ptr()
}

/// # Safety
/// `k` comes from `gf_kernel_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_anchor(k: *mut Kernel) -> *mut f32 {
    kernel(k).anchor().as_mut_ptr()
}

/// # Safety
/// `k` comes from `gf_kernel_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_extra(k: *mut Kernel) -> *mut f32 {
    kernel(k).extra().as_mut_ptr()
}

/// # Safety
/// `k` comes from `gf_kernel_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_reference(k: *mut Kernel) -> *mut f32 {
    kernel(k).reference().as_mut_ptr()
}

/// # Safety
/// `k` comes from `gf_kernel_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_positions(k: *mut Kernel) -> *const f32 {
    kernel(k).positions().as_ptr()
}

/// # Safety
/// `k` comes from `gf_kernel_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_normals(k: *mut Kernel) -> *const f32 {
    kernel(k).normals().as_ptr()
}

/// # Safety
/// `k` comes from `gf_kernel_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_preview(k: *mut Kernel, with_extra: u32) -> u32 {
    kernel(k).preview(with_extra != 0) as u32
}

/// # Safety
/// `k` comes from `gf_kernel_new`; `against` is 0 for the anchor, 1 for the reference buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_flips(k: *mut Kernel, against: u32) -> u32 {
    let k = kernel(k);
    let other = if against == 0 { k.anchor.clone() } else { k.reference.clone() };
    k.flips_against(&other) as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn gf_chart_cell(u_deg: f64, v_mm: f64) -> u32 {
    gf_geom::face_chart::pack(gf_geom::face_chart::cell_at([u_deg, v_mm]))
}

#[unsafe(no_mangle)]
pub extern "C" fn gf_chart_point_cell(u0: f64, v0: f64, u1: f64, v1: f64, u2: f64, v2: f64, b0: f64, b1: f64, b2: f64) -> u32 {
    use gf_geom::face_chart as fc;
    fc::pack(fc::point_cell([[u0, v0], [u1, v1], [u2, v2]], [b0, b1, b2]))
}

pub struct ClipHandle {
    clip: gf_geom::clip::Clip,
    rig: Option<gf_geom::rig::Rig>,
    layout: Vec<u8>,
    out: Vec<f64>,
}

static CLIP_ERROR: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

fn clip_error() -> std::sync::MutexGuard<'static, Vec<u8>> {
    CLIP_ERROR.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn clip_fill(s: &gf_geom::clip::Sample, out: &mut Vec<f64>) {
    out.clear();
    for q in s.rotations.values() {
        out.extend_from_slice(q);
    }
    for t in s.translations.values() {
        out.extend_from_slice(t);
    }
    out.extend(s.weights.values());
    out.extend(s.values.values());
    out.extend(s.face.values());
}

pub fn rig_open(text: &[u8]) -> Result<gf_geom::rig::Rig, String> {
    let v: serde_json::Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
    Ok(gf_geom::rig::Rig::from_doc(&v))
}

pub fn clip_open(text: &[u8], rig: Option<&gf_geom::rig::Rig>) -> Result<ClipHandle, String> {
    let v: serde_json::Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
    let clip = gf_geom::clip::Clip::from_json(&v)?;
    let s = clip.sample(0.0, rig)?;
    let layout = serde_json::json!({
        "rotations": s.rotations.keys().collect::<Vec<_>>(),
        "translations": s.translations.keys().collect::<Vec<_>>(),
        "weights": s.weights.keys().map(|(m, t)| [m, t]).collect::<Vec<_>>(),
        "values": s.values.keys().collect::<Vec<_>>(),
        "face": s.face.keys().collect::<Vec<_>>(),
        "fps": clip.fps,
        "length": clip.length,
    });
    let mut out = Vec::new();
    clip_fill(&s, &mut out);
    Ok(ClipHandle { clip, rig: rig.cloned(), layout: serde_json::to_vec(&layout).map_err(|e| e.to_string())?, out })
}

impl ClipHandle {
    pub fn sample(&mut self, t: f64) -> &[f64] {
        if let Ok(s) = self.clip.sample(t, self.rig.as_ref()) {
            clip_fill(&s, &mut self.out);
        }
        &self.out
    }
}

/// # Safety
/// `ptr` addresses `len` bytes of UTF-8 JSON (the character's glTF JSON chunk) written by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_rig_open(ptr: *const u8, len: usize) -> *mut gf_geom::rig::Rig {
    match rig_open(&copy(ptr, len)) {
        Ok(r) => {
            clip_error().clear();
            Box::into_raw(Box::new(r))
        }
        Err(msg) => {
            *clip_error() = msg.into_bytes();
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `h` comes from `gf_rig_open` and is not used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_rig_close(h: *mut gf_geom::rig::Rig) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}

/// # Safety
/// `ptr` addresses `len` bytes of UTF-8 JSON (a gazeforge-anim/1 clip) written by the caller; `rig` is null or
/// comes from `gf_rig_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_open_rig(ptr: *const u8, len: usize, rig: *const gf_geom::rig::Rig) -> *mut ClipHandle {
    match clip_open(&copy(ptr, len), unsafe { rig.as_ref() }) {
        Ok(h) => {
            clip_error().clear();
            Box::into_raw(Box::new(h))
        }
        Err(msg) => {
            *clip_error() = msg.into_bytes();
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `ptr` addresses `len` bytes of UTF-8 JSON (a gazeforge-anim/1 clip) written by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_open(ptr: *const u8, len: usize) -> *mut ClipHandle {
    match clip_open(&copy(ptr, len), None) {
        Ok(h) => {
            clip_error().clear();
            Box::into_raw(Box::new(h))
        }
        Err(msg) => {
            *clip_error() = msg.into_bytes();
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gf_clip_error_ptr() -> *const u8 {
    clip_error().as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn gf_clip_error_len() -> usize {
    clip_error().len()
}

/// # Safety
/// `h` comes from `gf_clip_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_layout_ptr(h: *mut ClipHandle) -> *const u8 {
    unsafe { &*h }.layout.as_ptr()
}

/// # Safety
/// `h` comes from `gf_clip_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_layout_len(h: *mut ClipHandle) -> usize {
    unsafe { &*h }.layout.len()
}

/// # Safety
/// `h` comes from `gf_clip_open`. The returned values stay valid until the next call with `h`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_sample(h: *mut ClipHandle, t: f64) -> *const f64 {
    unsafe { &mut *h }.sample(t).as_ptr()
}

/// # Safety
/// `h` comes from `gf_clip_open` and is not used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_close(h: *mut ClipHandle) {
    if !h.is_null() {
        drop(unsafe { Box::from_raw(h) });
    }
}

static BAKE_OUT: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

fn bake_out() -> std::sync::MutexGuard<'static, Vec<u8>> {
    BAKE_OUT.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn clip_bake(clip_text: &[u8], glb: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let v: serde_json::Value = serde_json::from_slice(clip_text).map_err(|e| e.to_string())?;
    let clip = gf_geom::clip::Clip::from_json(&v)?;
    gf_geom::clip_glb::bake(glb, &clip, name).map(|(bytes, _)| bytes)
}

/// # Safety
/// Each pointer addresses the byte count of its length argument, as written by the caller. The result stays in
/// `gf_clip_bake_ptr` until the next bake, retarget or capture solve.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_bake(clip: *const u8, clip_len: usize, glb: *const u8, glb_len: usize, name: *const u8, name_len: usize) -> usize {
    let name = String::from_utf8_lossy(&copy(name, name_len)).to_string();
    match clip_bake(&copy(clip, clip_len), &copy(glb, glb_len), &name) {
        Ok(bytes) => {
            clip_error().clear();
            let n = bytes.len();
            *bake_out() = bytes;
            n
        }
        Err(msg) => {
            *clip_error() = msg.into_bytes();
            bake_out().clear();
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gf_clip_bake_ptr() -> *const u8 {
    bake_out().as_ptr()
}

pub fn clip_retarget(clip_text: &[u8], from_doc: &[u8], to_doc: &[u8]) -> Result<Vec<u8>, String> {
    let parse = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).map_err(|e| e.to_string());
    let r = gf_geom::clip_retarget::retarget_docs(&parse(clip_text)?, &parse(from_doc)?, &parse(to_doc)?)?;
    serde_json::to_vec(&r).map_err(|e| e.to_string())
}

/// # Safety
/// Each pointer addresses the byte count of its length argument, as written by the caller. The JSON result stays in
/// `gf_clip_bake_ptr` until the next bake, retarget or capture solve.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_clip_retarget(clip: *const u8, clip_len: usize, from: *const u8, from_len: usize, to: *const u8, to_len: usize) -> usize {
    match clip_retarget(&copy(clip, clip_len), &copy(from, from_len), &copy(to, to_len)) {
        Ok(bytes) => {
            clip_error().clear();
            let n = bytes.len();
            *bake_out() = bytes;
            n
        }
        Err(msg) => {
            *clip_error() = msg.into_bytes();
            bake_out().clear();
            0
        }
    }
}

pub fn capture_solve(name: &[u8], take: &[u8], doc: &[u8], request: &[u8]) -> Result<Vec<u8>, String> {
    let name = String::from_utf8(name.to_vec()).map_err(|e| e.to_string())?;
    let doc: serde_json::Value = serde_json::from_slice(doc).map_err(|e| e.to_string())?;
    let req = gf_geom::capture_run::request_from_json(&serde_json::from_slice(request).map_err(|e| e.to_string())?)?;
    let take = gf_geom::capture_run::read_take(&name, take, &req)?;
    let r = gf_geom::capture_run::run(&gf_geom::rig::Rig::from_doc(&doc), &take, &req, None)?;
    serde_json::to_vec(&r).map_err(|e| e.to_string())
}

/// # Safety
/// Each pointer addresses the byte count of its length argument, as written by the caller. The JSON result stays in
/// `gf_clip_bake_ptr` until the next bake, retarget or capture solve.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gf_capture_solve(name: *const u8, name_len: usize, take: *const u8, take_len: usize, doc: *const u8, doc_len: usize, req: *const u8, req_len: usize) -> usize {
    match capture_solve(&copy(name, name_len), &copy(take, take_len), &copy(doc, doc_len), &copy(req, req_len)) {
        Ok(bytes) => {
            clip_error().clear();
            let n = bytes.len();
            *bake_out() = bytes;
            n
        }
        Err(msg) => {
            *clip_error() = msg.into_bytes();
            bake_out().clear();
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gf_ease(kind: u32, u: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let Some(name) = gf_geom::clip::EASES.get(kind as usize) else { return f64::NAN };
    let key = serde_json::json!({"ease": name, "handles": [x1, y1, x2, y2]});
    gf_geom::clip::Ease::parse(&key, "ease").map_or(f64::NAN, |e| e.apply(u))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_samples_in_layout_order() {
        let text = br#"{"format":"gazeforge-anim/1","name":"c","fps":30,"length":1,"tracks":[
            {"kind":"value","name":"b","keys":[{"t":0,"v":0},{"t":1,"v":2}]},
            {"kind":"value","name":"a","keys":[{"t":0,"v":5}]},
            {"kind":"bone","bone":"arm","keys":[{"t":0,"q_local":[0,0,0,1]}]}]}"#;
        let mut h = clip_open(text, None).unwrap();
        let layout: serde_json::Value = serde_json::from_slice(&h.layout).unwrap();
        assert_eq!(layout["values"], serde_json::json!(["a", "b"]));
        let s = h.sample(0.5).to_vec();
        assert_eq!(s, vec![0.0, 0.0, 0.0, 1.0, 5.0, 1.0]);
        assert!(clip_open(b"{}", None).is_err());
        let reach = br#"{"format":"gazeforge-anim/1","name":"r","fps":30,"length":1,"tracks":[
            {"kind":"reach","chain_end":"hand","keys":[{"t":0,"target":{"point":[0.3,1.35,0.1]}}]}]}"#;
        assert!(clip_open(reach, None).is_err());
        let rig = rig_open(br#"{"nodes":[{"name":"upper","translation":[0,1,0],"children":[1]},{"name":"lower","translation":[0.3,0,0],"children":[2]},
            {"name":"hand","translation":[0.3,0,0]},{"name":"body","mesh":0,"skin":0}],"skins":[{"joints":[0,1,2]}]}"#).unwrap();
        let mut r = clip_open(reach, Some(&rig)).unwrap();
        let layout: serde_json::Value = serde_json::from_slice(&r.layout).unwrap();
        assert_eq!(layout["rotations"], serde_json::json!(["lower", "upper"]));
        assert_eq!(r.sample(0.5).len(), 8);
        assert!((gf_ease(3, 0.5, 0.0, 0.0, 1.0, 1.0) - (std::f64::consts::PI / 4.0).sin()).abs() < 1e-15);
        assert!(gf_ease(99, 0.5, 0.0, 0.0, 1.0, 1.0).is_nan());
    }

    fn square() -> Kernel {
        let tris = vec![[0, 1, 2], [0, 2, 3]];
        Kernel::new(4, tris, vec![0, 2, 3], vec![1, 2, 3], vec![100, 0, 0, 0, 200, 0, 0, 0, -50], vec![1e-3, 2e-3]).unwrap()
    }

    #[test]
    fn preview_is_anchor_plus_weighted_deltas() {
        let mut k = square();
        k.anchor().copy_from_slice(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
        k.weights().copy_from_slice(&[0.5, 0.0]);
        assert_eq!(k.preview(false), 1);
        assert!((k.positions()[3] - 1.05).abs() < 1e-6);
        assert!((k.positions()[7] - 1.1).abs() < 1e-6);
        k.weights().copy_from_slice(&[0.0, 1.0]);
        k.preview(false);
        assert!((k.positions()[11] + 0.1).abs() < 1e-6);
        assert!((k.normals()[2].abs() - 1.0).abs() < 1e-3 || k.normals()[2].abs() > 0.9);
    }

    #[test]
    fn a_folded_preview_counts_a_flip() {
        let mut k = square();
        let flat = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0];
        k.anchor().copy_from_slice(&flat);
        k.preview(false);
        assert_eq!(k.flips_against(&flat), 0);
        k.anchor()[9] = 2.0;
        k.anchor()[10] = 0.5;
        k.preview(false);
        assert_eq!(k.flips_against(&flat), 1);
    }

    #[test]
    fn bad_tables_are_refused() {
        assert!(Kernel::new(2, vec![], vec![0, 1], vec![5], vec![0, 0, 0], vec![1.0]).is_err());
        assert!(Kernel::new(2, vec![], vec![1, 1], vec![0], vec![0, 0, 0], vec![1.0]).is_err());
    }
}
