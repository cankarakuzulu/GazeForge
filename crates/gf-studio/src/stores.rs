use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

const DEPTH: usize = 4;
const SKIP: &[&str] = &["blobs", "cache", "target", "node_modules"];

pub fn is_store(dir: &Path) -> bool {
    dir.join("blobs").is_dir() && ["packs", "catalogs", "game"].iter().any(|k| dir.join(k).is_dir())
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if is_store(dir) {
        out.push(dir.to_path_buf());
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && !SKIP.contains(&name.as_ref())
        })
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for d in dirs {
        walk(&d, depth - 1, out);
    }
}

pub fn find(roots: &[PathBuf], depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for r in roots {
        walk(r, depth, &mut out);
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())));
    out
}

pub fn roots() -> Vec<PathBuf> {
    let mut r = Vec::new();
    if let Some(v) = std::env::var_os("GAZEFORGE_STORES") {
        r.extend(std::env::split_paths(&v).filter(|p| !p.as_os_str().is_empty()));
    }
    if let Ok(cwd) = std::env::current_dir() {
        r.push(cwd);
    }
    r
}

pub fn label(p: &Path) -> String {
    let shown = std::env::current_dir().ok().and_then(|cwd| p.strip_prefix(cwd).ok().map(Path::to_path_buf)).unwrap_or_else(|| p.to_path_buf());
    shown.display().to_string().replace('\\', "/")
}

#[derive(Default)]
pub struct Found {
    pub stores: Vec<PathBuf>,
    pub scanned: bool,
    rx: Option<Receiver<Vec<PathBuf>>>,
}

impl Found {
    pub fn scan(&mut self) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(find(&roots(), DEPTH));
        });
        self.rx = Some(rx);
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(v) => {
                self.stores = v;
                self.scanned = true;
                self.rx = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.scanned = true;
                self.rx = None;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gf_stores_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn mk(p: &Path) {
        std::fs::create_dir_all(p).unwrap();
    }

    #[test]
    fn finds_stores_and_skips_the_rest() {
        let root = tmp("find");
        mk(&root.join("out/m1/store/blobs"));
        mk(&root.join("out/m1/store/packs"));
        mk(&root.join("out/town/store/blobs"));
        mk(&root.join("out/town/store/catalogs"));
        mk(&root.join("out/town/store/blobs/inner/blobs"));
        mk(&root.join("out/only_blobs/blobs"));
        mk(&root.join("target/release/store/blobs"));
        mk(&root.join("target/release/store/packs"));
        mk(&root.join("a/b/c/d/e/store/blobs"));
        mk(&root.join("a/b/c/d/e/store/packs"));
        let found = find(std::slice::from_ref(&root), DEPTH);
        let rel: Vec<String> = found.iter().map(|p| p.strip_prefix(&root).unwrap().display().to_string().replace('\\', "/")).collect();
        assert_eq!(rel, vec!["out/m1/store", "out/town/store"]);
        let twice = find(&[root.clone(), root.clone()], DEPTH);
        assert_eq!(twice.len(), 2, "one store found from two roots is listed once");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn background_scan_reports() {
        let mut f = Found::default();
        f.scan();
        assert!(f.busy());
        let start = std::time::Instant::now();
        while !f.poll() {
            assert!(start.elapsed().as_secs() < 60, "the scan never reported");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(f.scanned && !f.busy());
    }
}
