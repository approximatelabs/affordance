//! Packs what the binary carries: `views/` (the bundled library) and the default tokenizer, each
//! one compressed file with its digest (`src/bundle.rs`).
use std::path::Path;

#[allow(dead_code)] // The build script only packs, and the library only unpacks.
#[path = "src/bundle.rs"]
mod bundle;
#[path = "src/bundle/pack.rs"]
mod pack;
#[allow(dead_code)]
#[path = "src/sha256.rs"]
mod sha256;
use bundle::SHORTEST;

fn main() {
    // Cargo reruns this when a file under either changes, a new one included.
    println!("cargo:rerun-if-changed=views");
    println!("cargo:rerun-if-changed=assets");
    let mut library = vec![];
    collect(Path::new("views"), "", &mut library);
    library.sort();
    write("library.bundle", &library);
    let tokenizer = read(Path::new("assets/gpt2-tokenizer.json"));
    write("tokenizer.bundle", &[("gpt2-tokenizer.json".into(), tokenizer)]);
}

/// Every file under `dir`, by its path from the first directory.
fn collect(dir: &Path, prefix: &str, files: &mut Vec<(String, Vec<u8>)>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
        let name = path.file_name().and_then(|n| n.to_str());
        let name = name.unwrap_or_else(|| panic!("{}: a bundled file's name must be UTF-8", path.display()));
        let name = format!("{prefix}{name}");
        if path.is_dir() {
            collect(&path, &format!("{name}/"), files);
        } else {
            files.push((name, read(&path)));
        }
    }
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn write(name: &str, files: &[(String, Vec<u8>)]) {
    let out = std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR for a build script");
    let path = Path::new(&out).join(name);
    std::fs::write(&path, pack::pack(files)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}
