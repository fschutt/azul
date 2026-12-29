//! Main code generator
//!
//! This module provides the unified code generator that takes an IR
//! and a configuration to produce output code.

use anyhow::Result;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::config::*;
use super::ir::*;
use super::lang_c::CGenerator;
use super::lang_cpp; // Use new dialect-based module
use super::lang_python::PythonGenerator;
use super::lang_rust::RustGenerator;
use super::outputs::{remove_stale, OUTPUTS_FILE};
use super::steps::{all_steps, run_steps, rust_steps, StepCtx};

// ============================================================================
// Code Generator Trait
// ============================================================================

/// Trait for language-specific code generators
pub trait LanguageGenerator {
    /// Generate all code for the given IR and config
    fn generate(&self, ir: &CodegenIR, config: &CodegenConfig) -> Result<String>;

    /// Generate type definitions (structs, enums)
    fn generate_types(&self, ir: &CodegenIR, config: &CodegenConfig) -> Result<String>;

    /// Generate function declarations/definitions
    fn generate_functions(&self, ir: &CodegenIR, config: &CodegenConfig) -> Result<String>;

    /// Generate trait implementations
    fn generate_trait_impls(&self, ir: &CodegenIR, config: &CodegenConfig) -> Result<String>;
}

// ============================================================================
// Main Generator
// ============================================================================

/// Main code generator that dispatches to language-specific generators
pub struct CodeGenerator;

impl CodeGenerator {
    /// Generate code from IR using the specified configuration
    pub fn generate(ir: &CodegenIR, config: &CodegenConfig) -> Result<String> {
        match config.target_lang {
            TargetLang::Rust => RustGenerator.generate(ir, config),
            TargetLang::CHeader => CGenerator.generate(ir, config),
            TargetLang::CppHeader { standard } => {
                // Use new dialect-based C++ generators
                lang_cpp::generate_cpp_header(ir, config, standard)
            }
            TargetLang::Python => {
                // Python needs its own config, use default PythonConfig
                let python_config = PythonConfig::python_extension();
                PythonGenerator.generate_python(ir, &python_config)
            }
        }
    }

    /// Generate and write to file
    pub fn generate_to_file(
        ir: &CodegenIR,
        config: &CodegenConfig,
        output_path: &Path,
    ) -> Result<()> {
        let code = Self::generate(ir, config)?;

        // Create parent directory if needed
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent)?;
        }

        fs::write(output_path, &code)?;

        println!(
            "[OK] Generated {} ({} bytes)",
            output_path.display(),
            code.len()
        );

        Ok(())
    }
}

// ============================================================================
// Predefined Generation Targets
// ============================================================================

/// What `azul-doc codegen` writes and where: `codegen [all] [--only rust] [--out <dir>] [--force] [--jobs <n>]`.
///
/// The default is every language binding into `<repo>/target/codegen` (about 800 MB). A file is written only when its content differs
/// from the file that is there, and the files an earlier run left that this one does not write are removed, so the folder holds exactly
/// the files of the run. `--only rust` writes the three files the `azul-dll` crate includes and every Rust app compiles against
/// (`dll_api_internal.rs`, `dll_api_external.rs`, `reexports.rs`: about 38 MB, of which the last two, 11 MB, are what a type-check of an
/// app reads) with `inputs.json`, by which a build sees whether they fit its api.json, and nothing else, and replaces nothing (the compressed `api.json` and the icon font a build of the dll embeds belong to
/// the full run). `--out <dir>` says where: one shared folder for several checkouts instead of 800 MB in each. A full run takes the
/// default folder, a `--out` folder that is missing or empty, or a `--out` folder that holds the `outputs.json` of an earlier full run,
/// and refuses any other: a mistyped path must not be a folder of the user's.
///
/// A full run records the files it read in `inputs.json` and the files it wrote in `outputs.json`, and ends in `.key`, the SHA-256 over
/// the binary and the inputs. A run that finds its folder holding the output of the same key ends at once; `--force` runs it anyway.
/// `--jobs <n>` is the number of threads that run the steps (the number of cores by default).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodegenOptions {
    /// The folder the files go into; `None` is `<project root>/target/codegen`.
    pub out: Option<PathBuf>,
    /// Only the Rust group (`--only rust`).
    pub rust_only: bool,
    /// Run even when the folder holds the output of the same key (`--force`).
    pub force: bool,
    /// The number of threads that run the steps; `None` is one per core.
    pub jobs: Option<usize>,
}

impl CodegenOptions {
    /// The options the arguments after `codegen` name. `all` is the default and may be spelled out.
    ///
    /// # Errors
    ///
    /// The sentence that says what is wrong with the arguments: an unknown flag or group, a flag without its value.
    pub fn parse(args: &[&str]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut rest = args.iter().copied();
        while let Some(arg) = rest.next() {
            match arg {
                // allow-api-name: `all` is the word of the command line that names the default group (`codegen all`), not an item of the API
                "all" => {}
                "--only" => match rest.next() {
                    Some("rust") => options.rust_only = true,
                    Some(other) => return Err(format!("--only knows the group `rust`, not `{other}`")),
                    None => return Err(String::from("--only needs a group (`rust`)")),
                },
                "--out" => match rest.next() {
                    Some(dir) if !dir.is_empty() && !dir.starts_with("--") => options.out = Some(PathBuf::from(dir)),
                    _ => return Err(String::from("--out needs a folder")),
                },
                "--force" => options.force = true,
                "--jobs" => match rest.next().map(str::parse::<usize>) {
                    Some(Ok(count)) if count >= 1 => options.jobs = Some(count),
                    _ => return Err(String::from("--jobs needs a number of threads, 1 or more")),
                },
                other => {
                    return Err(format!(
                        "codegen does not know `{other}` (usage: codegen [all] [--only rust] [--out <dir>] [--force] [--jobs <n>])"
                    ))
                }
            }
        }
        Ok(options)
    }

    /// The folder the files go into.
    #[must_use]
    pub fn dir(&self, project_root: &Path) -> PathBuf {
        self.out
            .clone()
            .unwrap_or_else(|| project_root.join("target").join("codegen"))
    }

    /// Whether a run may write into `dir` as it is now: the Rust group only adds its files; a full run replaces its folder, so it
    /// takes the default folder (the one it always replaced), a `--out` folder that is missing or empty, or one that holds the
    /// `outputs.json` of an earlier full run.
    ///
    /// # Errors
    ///
    /// The sentence that refuses a `--out` folder with something in it.
    pub fn check_folder(&self, dir: &Path) -> Result<(), String> {
        if self.rust_only || self.out.is_none() {
            return Ok(());
        }
        // a folder that is missing (or is no folder) has nothing in it that a run could replace
        let Ok(mut entries) = fs::read_dir(dir) else {
            return Ok(());
        };
        if entries.next().is_some() && !dir.join(OUTPUTS_FILE).is_file() {
            return Err(format!(
                "a full codegen replaces its folder and {} is not empty: name an empty folder, or use --only rust",
                dir.display()
            ));
        }
        Ok(())
    }
}

/// Collection of all standard code generation targets
pub struct GenerationTargets;

impl GenerationTargets {
    /// Generate all standard output files
    pub fn generate_all(ir: &CodegenIR, project_root: &Path) -> Result<()> {
        Self::generate_all_with(ir, project_root, &CodegenOptions::default())
    }

    /// [`Self::generate_all`] with the options of the command line: the steps of `steps.rs` run into the folder, and a full run removes
    /// what an earlier run left in it. The command itself ([`super::run::run_command`]) adds the compressed `api.json`, the icon
    /// font and the files that describe the tree.
    pub fn generate_all_with(ir: &CodegenIR, project_root: &Path, options: &CodegenOptions) -> Result<()> {
        let codegen_dir = options.dir(project_root);
        options.check_folder(&codegen_dir).map_err(anyhow::Error::msg)?;
        fs::create_dir_all(&codegen_dir)?;

        let jobs = options.jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
        if options.rust_only {
            // the Rust group alone: it adds its files and replaces nothing
            run_steps(&StepCtx::new(ir), &rust_steps(), &codegen_dir, jobs)?;
            return Ok(());
        }
        let reports = run_steps(&StepCtx::new(ir), &all_steps(), &codegen_dir, jobs)?;
        // `codegen all` REPLACES target/codegen: every file of the steps is regenerated from api.json; anything else in there is a
        // leftover (a binding that was renamed, or the other branch's output: the directory belongs to whichever checkout ran codegen
        // last).
        let written: BTreeSet<String> = reports.iter().flat_map(|r| r.files.iter().map(|f| f.path.clone())).collect();
        remove_stale(&codegen_dir, &written)?;
        Ok(())
    }
}

// ============================================================================
// Helper: Output formatting
// ============================================================================

/// Helper struct for building formatted output
pub struct CodeBuilder {
    code: String,
    indent_level: usize,
    indent_str: String,
}

impl CodeBuilder {
    pub fn new(indent_str: &str) -> Self {
        Self {
            code: String::new(),
            indent_level: 0,
            indent_str: indent_str.to_string(),
        }
    }

    /// Add a line with current indentation
    pub fn line(&mut self, text: &str) {
        for _ in 0..self.indent_level {
            self.code.push_str(&self.indent_str);
        }
        self.code.push_str(text);
        self.code.push('\n');
    }

    /// Add an empty line
    pub fn blank(&mut self) {
        self.code.push('\n');
    }

    /// Add raw text without indentation
    pub fn raw(&mut self, text: &str) {
        self.code.push_str(text);
    }

    /// Increase indentation
    pub fn indent(&mut self) {
        self.indent_level += 1;
    }

    /// Decrease indentation
    pub fn dedent(&mut self) {
        if self.indent_level > 0 {
            self.indent_level -= 1;
        }
    }

    /// Get the built code
    pub fn finish(self) -> String {
        self.code
    }

    /// Add a block with braces
    pub fn block<F>(&mut self, header: &str, f: F)
    where
        F: FnOnce(&mut Self),
    {
        self.line(&format!("{} {{", header));
        self.indent();
        f(self);
        self.dedent();
        self.line("}");
    }
}

#[cfg(test)]
#[path = "generator_test.rs"]
mod tests;
