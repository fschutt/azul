//! `azul-doc codegen --subset <name> [--only c,rust,python] [--out <dir>]`: the bindings of one subset library, written from the IR that
//! [`super::subset::subset_ir`] cut, into `<out>/subsets/<name>/` (`target/codegen/subsets/<name>/` without `--out`).
//!
//! The C symbols keep the prefix `Az` and the same signatures as the main library's; only the name of the library differs
//! (`libazlin_sync.so` against `libazul.so`, `azlin_sync.h` against `azul.h`, `PyInit_azlin_sync` against `PyInit_azul`). A run writes its
//! own files and nothing else, and does not touch the main outputs.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use super::abi_guard::hex_literal;
use super::subset::{subset_ir, Subset};
use super::{build_ir_from_api, CodeGenerator, CodegenConfig, PythonConfig};
use crate::api::ApiData;

/// The groups of output a subset run knows, in the order they are written.
pub static GROUPS: &[&str] = &["c", "rust", "python"];

/// The imports of `dll_api_internal.rs` that name types of the GUI crates. A subset holds none of those types (the leak guard), so the
/// subset's file does not import them.
static GUI_IMPORT_MARKERS: &[&str] = &["azul_layout::", "azul_core::icon::", "azul_core::prop_cache::", "azul_core::gl::"];

/// What `codegen --subset` was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubsetRun {
    /// The name in `api.json#subsets`.
    pub name: String,
    /// The groups to write, from [`GROUPS`]: all of them when `--only` is not given.
    pub groups: Vec<String>,
    /// The folder the files go into, below which `subsets/<name>/` is made; `None` is `<project root>/target/codegen`.
    pub out: Option<PathBuf>,
}

impl SubsetRun {
    /// The run the arguments after `codegen` name.
    ///
    /// # Errors
    ///
    /// The sentence that says what is wrong with the arguments: a missing subset name, an unknown group or flag, a flag without its value.
    pub fn parse(args: &[&str]) -> Result<Self, String> {
        const USAGE: &str = "usage: codegen --subset <name> [--only c,rust,python] [--out <dir>]";
        let mut name: Option<String> = None;
        let mut groups: Vec<String> = Vec::new();
        let mut out: Option<PathBuf> = None;
        let mut rest = args.iter().copied();
        while let Some(arg) = rest.next() {
            match arg {
                "--subset" => match rest.next() {
                    Some(n) if !n.is_empty() && !n.starts_with("--") => name = Some(n.to_string()),
                    _ => return Err(format!("--subset needs the name of a subset ({USAGE})")),
                },
                "--only" => match rest.next() {
                    Some(list) if !list.is_empty() && !list.starts_with("--") => {
                        for group in list.split(',') {
                            if !GROUPS.contains(&group) {
                                return Err(format!("--only knows the groups `c`, `rust` and `python` with --subset, not `{group}`"));
                            }
                            if !groups.iter().any(|g| g == group) {
                                groups.push(group.to_string());
                            }
                        }
                    }
                    _ => return Err(String::from("--only needs a group (`c`, `rust`, `python`, comma separated)")),
                },
                "--out" => match rest.next() {
                    Some(dir) if !dir.is_empty() && !dir.starts_with("--") => out = Some(PathBuf::from(dir)),
                    _ => return Err(String::from("--out needs a folder")),
                },
                other => return Err(format!("codegen --subset does not know `{other}` ({USAGE})")),
            }
        }
        let Some(name) = name else {
            return Err(format!("--subset needs the name of a subset ({USAGE})"));
        };
        if groups.is_empty() {
            groups = GROUPS.iter().map(|g| (*g).to_string()).collect();
        } else {
            // the order of the files does not depend on the order of the words
            groups.sort_by_key(|g| GROUPS.iter().position(|k| k == g));
        }
        Ok(Self { name, groups, out })
    }

    /// Make a relative `--out` relative to `start`, the folder the tool was started in (it changes into `doc/` before it reads its arguments).
    pub fn out_relative_to(&mut self, start: &Path) {
        self.out = self.out.take().map(|out| if out.is_relative() { start.join(out) } else { out });
    }

    /// The folder of this subset's files.
    #[must_use]
    pub fn dir(&self, project_root: &Path) -> PathBuf {
        self.out
            .clone()
            .unwrap_or_else(|| project_root.join("target").join("codegen"))
            .join("subsets")
            .join(&self.name)
    }

    fn wants(&self, group: &str) -> bool {
        self.groups.iter().any(|g| g == group)
    }
}

/// `dll_api_internal.rs` for a subset: the same configuration as the main library's, without the imports of the GUI crates.
fn internal_config() -> CodegenConfig {
    let mut config = CodegenConfig::dll_internal();
    config.imports.retain(|line| !GUI_IMPORT_MARKERS.iter().any(|marker| line.contains(marker)));
    config
}

/// Write the files of the run.
///
/// # Errors
///
/// The sentence that says what is wrong: an unknown subset, a leak in its closure, a file that cannot be written.
pub fn generate_subset(api_data: &ApiData, project_root: &Path, run: &SubsetRun) -> Result<()> {
    let version = api_data
        .get_latest_version_str()
        .ok_or_else(|| anyhow::anyhow!("No versions found in api.json"))?;
    let data = api_data
        .get_version(version)
        .ok_or_else(|| anyhow::anyhow!("Version {version} not found"))?;
    let Some(spec) = data.subsets.get(&run.name) else {
        bail!(
            "no subset `{}` in api.json (it has: {})",
            run.name,
            data.subsets.keys().cloned().collect::<Vec<_>>().join(", ")
        );
    };
    println!("Building IR from api.json...");
    let ir = build_ir_from_api(api_data)?;
    let subset = subset_ir(&ir, &run.name, spec)?;
    println!(
        "Subset {}: {} own + {} foreign types, {} of {} functions, ABI hash {}",
        subset.name,
        subset.own_types.len(),
        subset.foreign_types.len(),
        subset.ir.functions.len(),
        ir.functions.len(),
        hex_literal(subset.abi_hash)
    );

    let dir = run.dir(project_root);
    fs::create_dir_all(&dir)?;
    write_groups(&subset, run, &dir)?;

    // what the files were cut from, for a job that compares them with the main library
    let manifest = serde_json::json!({
        "name": subset.name,
        "library": subset.library,
        "abi_hash": hex_literal(subset.abi_hash),
        "modules": spec.modules,
        "own_types": subset.own_types.len(),
        "foreign_types": subset.foreign_types.len(),
        "functions": subset.ir.functions.len(),
        "groups": run.groups,
        "api_version": subset.ir.api_version,
    });
    fs::write(dir.join("subset.json"), serde_json::to_string_pretty(&manifest)? + "\n")?;
    println!("\n[OK] The files of the subset {} are in {}", subset.name, dir.display());
    Ok(())
}

fn write_groups(subset: &Subset, run: &SubsetRun, dir: &Path) -> Result<()> {
    let stem = subset.library.as_str();
    if run.wants("c") {
        println!("Generating {stem}.h...");
        CodeGenerator::generate_to_file(&subset.ir, &CodegenConfig::c_header().for_library(stem), &dir.join(format!("{stem}.h")))?;
    }
    if run.wants("rust") {
        println!("Generating the Rust files...");
        CodeGenerator::generate_to_file(&subset.ir, &internal_config(), &dir.join("dll_api_internal.rs"))?;
        CodeGenerator::generate_to_file(&subset.ir, &CodegenConfig::dll_dynamic().for_library(stem), &dir.join("dll_api_external.rs"))?;
        CodeGenerator::generate_to_file(&subset.ir, &CodegenConfig::rust_public_api(&subset.ir).for_library(stem), &dir.join(format!("{stem}.rs")))?;
    }
    if run.wants("python") {
        println!("Generating the Python extension (module {stem})...");
        let code = super::lang_python::PythonGenerator.generate_python(&subset.ir, &PythonConfig::python_extension().for_module(stem))?;
        fs::write(dir.join("python_api.rs"), &code)?;
        println!("[OK] Generated {} ({} bytes)", dir.join("python_api.rs").display(), code.len());
    }
    Ok(())
}

#[cfg(test)]
#[path = "subset_codegen_test.rs"]
mod tests;
