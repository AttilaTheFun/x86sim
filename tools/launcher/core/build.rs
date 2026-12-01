//! The hub's page (src/share/dist, built by build/web.sh): a table of every file in it, embedded with include_bytes!,
//! for share/server.rs to serve (`$OUT_DIR/web_files.rs`).
use std::path::Path;

fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).map(|r| r.flatten().collect()).unwrap_or_default();
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(base, &p, out);
        } else if let Ok(rel) = p.strip_prefix(base) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if rel.starts_with('.') {
                continue;
            }
            out.push(format!("    (\"/{rel}\", include_bytes!({:?})),\n", p.canonicalize().unwrap_or(p.clone()).to_string_lossy()));
        }
    }
}

fn main() {
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/share/dist");
    println!("cargo:rerun-if-changed={}", dist.display());
    let mut files = vec![];
    walk(&dist, &dist, &mut files);
    for f in &files {
        if let Some(p) = f.split("include_bytes!(\"").nth(1).and_then(|r| r.split("\")").next()) {
            println!("cargo:rerun-if-changed={p}");
        }
    }
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("web_files.rs");
    std::fs::write(out, format!("pub static WEB_FILES: &[(&str, &[u8])] = &[\n{}];\n", files.concat())).unwrap();
}
