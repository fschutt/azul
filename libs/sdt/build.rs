//! The table of the starter projects: every file under `starters/`, by the folder it lies in. `src/starters.rs` says which of them are offered.

use std::{env, fmt::Write as _, fs, io, path::Path};

/// The files below `dir`, as paths from `top`, in order.
fn files(top: &Path, dir: &Path, found: &mut Vec<String>) -> io::Result<()> {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries = fs::read_dir(dir)?.map(|entry| Ok(entry?.path())).collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files(top, &path, found)?;
        } else if path.file_name().is_some_and(|name| name != ".DS_Store") {
            println!("cargo:rerun-if-changed={}", path.display());
            let inside = path.strip_prefix(top).map_err(io::Error::other)?;
            found.push(inside.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let top = Path::new(&env::var("CARGO_MANIFEST_DIR").map_err(io::Error::other)?).join("starters");
    let mut found = Vec::new();
    files(&top, &top, &mut found)?;
    let mut text = String::from("static FILES: &[(&str, &str, &str)] = &[\n");
    for path in &found {
        let (starter, inside) = path.split_once('/').ok_or_else(|| io::Error::other(format!("starters/{path} lies in no folder")))?;
        writeln!(text, "    ({starter:?}, {inside:?}, include_str!({:?})),", top.join(path)).map_err(io::Error::other)?;
    }
    text.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").map_err(io::Error::other)?).join("starters.rs"), text)
}
