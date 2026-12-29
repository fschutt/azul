//! The `codegen` command from the arguments to the finished folder.
//!
//! A full run (`codegen [all]`) reads `api.json` through the [`InputLog`], hashes the binary, and computes the key of the run. When the
//! folder already holds the finished output of that key it says so in one line and ends; `--force` runs it anyway. Otherwise it builds
//! the IR, runs every step of the table on all cores (the compressed `api.json` and the icon font are made on a thread of their own while
//! the IR is built), writes only the files whose content changed, removes the files an earlier run left, and writes `outputs.json`,
//! `inputs.json` and, last, `.key` into the folder.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};

use super::generator::CodegenOptions;
use super::inputs::{InputFile, InputLog, INPUTS_FILE, KEY_FILE};
use super::ir::CodegenIR;
use super::outputs::{
    is_up_to_date, outputs_json, remove_stale, write_if_changed, OutputFile, StepWriter, OUTPUTS_FILE,
};
use super::steps::{all_steps, run_plain_step, run_steps, rust_steps, Step, StepCtx, StepReport, Totals};
use crate::api::ApiData;

/// The most threads a run starts: by then the run takes as long as its longest step, and every further thread holds one more step's text
/// in memory.
const MAX_JOBS: usize = 64;

/// What a run did.
#[derive(Debug, Default)]
pub struct Outcome {
    /// The key of the run (a full run only).
    pub key: Option<String>,
    /// The folder held the finished output of the key and the run ended at once.
    pub up_to_date: bool,
    /// Every file of the output tree, in the order of the paths.
    pub files: Vec<OutputFile>,
    /// How many files were written because they differed from the file that was there.
    pub changed: usize,
    /// The files the run read.
    pub inputs: Vec<InputFile>,
}

/// The files of the finished output in `dir` when the folder holds the output of `key` and `--force` is absent, so the run ends at once.
#[must_use]
pub fn finds_its_output(options: &CodegenOptions, dir: &Path, key: &str) -> Option<Vec<OutputFile>> {
    if options.force {
        return None;
    }
    is_up_to_date(dir, key)
}

/// `codegen [all] [--only rust] [--out <dir>] [--force] [--jobs <n>]` with the project at `project_root`.
///
/// # Errors
///
/// The sentence that says what is wrong with the arguments, the folder, `api.json` or one of the steps.
pub fn run_command(project_root: &Path, api_path: &Path, args: &[&str]) -> Result<Outcome> {
    let exe = std::env::current_exe().context("the path of the running binary is unknown")?;
    run_command_as(project_root, api_path, args, &exe)
}

/// [`run_command`] with the binary whose hash goes into the key named by the caller.
///
/// # Errors
///
/// As [`run_command`].
pub fn run_command_as(project_root: &Path, api_path: &Path, args: &[&str], exe: &Path) -> Result<Outcome> {
    // the arguments and the folder are checked before api.json is read
    let options = CodegenOptions::parse(args).map_err(anyhow::Error::msg)?;
    let dir = options.dir(project_root);
    options.check_folder(&dir).map_err(anyhow::Error::msg)?;

    let wall = Instant::now();
    let mut inputs = InputLog::new(project_root);
    let started = Instant::now();
    let api_raw = inputs.read(api_path).with_context(|| format!("Failed to read api.json from {}", api_path.display()))?;
    println!("[timing] read api.json and hash it: {} ms", started.elapsed().as_millis());

    let started = Instant::now();
    let threads = options.jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let binary = inputs.fingerprint_binary_with(exe, threads)?;
    println!("[timing] hash the {} binary ({} bytes): {} ms", binary.name, binary.bytes, started.elapsed().as_millis());
    if !options.rust_only {
        let key = inputs.key("all")?;
        if let Some(files) = finds_its_output(&options, &dir, &key) {
            println!(
                "[codegen] up to date: {} holds the output of key {} ({} files, {} bytes); --force runs it anyway",
                dir.display(),
                &key[..12],
                files.len(),
                files.iter().map(|f| f.bytes).sum::<u64>()
            );
            return Ok(Outcome { key: Some(key), up_to_date: true, files, changed: 0, inputs: inputs.files() });
        }
    }

    if options.rust_only {
        println!("[codegen] Generating the Rust bindings using v2...\n");
    } else {
        println!("[codegen] Generating all language bindings using v2...\n");
    }

    let started = Instant::now();
    let api_text = String::from_utf8(api_raw).with_context(|| format!("{} is not UTF-8 text", api_path.display()))?;
    let api_data = ApiData::from_str(&api_text).context("Failed to parse API definition")?;
    println!("[timing] parse api.json: {} ms", started.elapsed().as_millis());

    let outcome = generate(&api_data, Some(api_text.as_bytes()), project_root, &options, &inputs, wall)?;
    if !options.rust_only {
        println!("\nAll language bindings generated successfully.");
    }
    Ok(outcome)
}

/// The IR of `api_data`, with the version of the latest api.json version.
fn build_ir(api_data: &ApiData) -> Result<CodegenIR> {
    let version_str = api_data.get_latest_version_str().ok_or_else(|| anyhow::anyhow!("No versions found in api.json"))?;
    let version_data =
        api_data.get_version(version_str).ok_or_else(|| anyhow::anyhow!("Version {} not found", version_str))?;
    let mut ir = super::ir_builder::IRBuilder::new(version_data).build()?;
    ir.api_version = version_str.to_string();
    Ok(ir)
}

/// Builds the IR of `api_data` and writes the files of the run named by `options` into its folder. `api_raw` is the text of `api.json`
/// that `inputs` hashed (a full run compresses it). `wall` is the start of the command, for the last line.
///
/// # Errors
///
/// The folder that a full run must not replace, the error of a step, or the one of the file system.
pub fn generate(
    api_data: &ApiData,
    api_raw: Option<&[u8]>,
    project_root: &Path,
    options: &CodegenOptions,
    inputs: &InputLog,
    wall: Instant,
) -> Result<Outcome> {
    let dir = options.dir(project_root);
    options.check_folder(&dir).map_err(anyhow::Error::msg)?;
    let steps = if options.rust_only { rust_steps() } else { all_steps() };
    execute(api_data, &steps, api_raw, &dir, options, inputs, wall)
}

/// [`generate`] with the steps named by the caller and the folder given.
///
/// The IR is built on this thread while the compressed api.json and the icon font are made on another, so the seconds of the brotli
/// quality 11 pass are not added to the run; then the steps run on `options.jobs` threads.
///
/// # Errors
///
/// The error of a step, or the one of the file system.
pub fn execute(
    api_data: &ApiData,
    steps: &[Step],
    api_raw: Option<&[u8]>,
    dir: &Path,
    options: &CodegenOptions,
    inputs: &InputLog,
    wall: Instant,
) -> Result<Outcome> {
    let full = !options.rust_only;
    let jobs = options.jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let capped = jobs.clamp(1, MAX_JOBS);
    if capped != jobs {
        println!("[codegen] --jobs {jobs} is out of range and runs with {capped}");
    }

    fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    if full {
        // the key is written last: a run that stops half way leaves none, and the next run starts over
        let _ = fs::remove_file(dir.join(KEY_FILE));
    }

    let (reports, background) = std::thread::scope(|scope| -> Result<(Vec<StepReport>, Vec<StepReport>)> {
        let background = api_raw.filter(|_| full).map(|raw| scope.spawn(move || background_steps(raw, dir)));

        println!("Building IR from api.json...");
        let started = Instant::now();
        let ir = build_ir(api_data)?;
        println!(
            "IR built: {} structs, {} enums, {} functions",
            ir.structs.len(),
            ir.enums.len(),
            ir.functions.len()
        );
        println!("[timing] build IR: {} ms", started.elapsed().as_millis());

        let reports = run_steps(&StepCtx::new(&ir), steps, dir, capped)?;
        let background = match background {
            Some(handle) => handle.join().map_err(|_| anyhow::anyhow!("the thread that compresses api.json panicked"))??,
            None => Vec::new(),
        };
        Ok((reports, background))
    })?;

    for report in &background {
        report.print();
    }

    // every file of the tree once, by path: two steps that write one path would race
    let mut files: Vec<OutputFile> = Vec::new();
    let mut paths = BTreeSet::new();
    for report in reports.iter().chain(&background) {
        for file in &report.files {
            anyhow::ensure!(paths.insert(file.path.clone()), "two steps write {}", file.path);
            files.push(file.clone());
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let mut all = reports;
    all.extend(background);
    let totals = Totals::of(&all);

    let mut outcome = Outcome { key: None, up_to_date: false, files, changed: totals.changed, inputs: inputs.files() };
    if full {
        let started = Instant::now();
        let removed = remove_stale(dir, &paths)?;
        println!("[timing] remove the files of earlier runs: {} ms ({removed} removed)", started.elapsed().as_millis());

        let key = inputs.key("all")?;
        write_if_changed(&dir.join(OUTPUTS_FILE), outputs_json(&key, &outcome.files)?.as_bytes())?;
        write_if_changed(&dir.join(INPUTS_FILE), inputs.inputs_json("all")?.as_bytes())?;
        write_if_changed(&dir.join(KEY_FILE), format!("{key}\n").as_bytes())?;
        println!("[codegen] key {key}");
        outcome.key = Some(key);
    } else if write_if_changed(&dir.join(INPUTS_FILE), inputs.inputs_json("rust")?.as_bytes())? {
        // dll/build.rs reads which api.json the Rust files are from. The folder is no longer the finished output of a full run: without the key the
        // next full run writes it all, and its own list with it
        match fs::remove_file(dir.join(KEY_FILE)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("cannot remove {}", dir.join(KEY_FILE).display())),
        }
    }
    println!("{}", totals.line(wall.elapsed()));

    if options.rust_only {
        println!("\n[OK] The Rust files are in {}", dir.display());
    } else {
        println!("\n[OK] All outputs generated successfully!");
    }
    Ok(outcome)
}

/// The two outputs that need no IR: the minified, brotli-compressed `api.json` and the compressed icon font.
fn background_steps(api_raw: &[u8], dir: &Path) -> Result<Vec<StepReport>> {
    Ok(vec![
        run_plain_step("api.json.br", dir, |writer| api_json_brotli(api_raw, writer))?,
        run_plain_step("material icons font", dir, material_icons_brotli)?,
    ])
}

/// The brotli parameters of both compressed files: the best quality.
fn brotli_params() -> brotli::enc::BrotliEncoderParams {
    brotli::enc::BrotliEncoderParams { quality: 11, ..Default::default() }
}

/// A minified, brotli-compressed `api.json` for embedding in the web backend.
///
/// The web backend needs the full API description at runtime for function classification (framework vs callback vs server-entry-point).
/// Storing it compressed reduces binary size from ~3.7 MB to ~150 KB. Output: `api.json.br`.
fn api_json_brotli(raw: &[u8], writer: &mut StepWriter) -> Result<()> {
    let parsed: serde_json::Value = serde_json::from_slice(raw)?;
    let minified = serde_json::to_string(&parsed)?;

    let mut compressed = Vec::new();
    brotli::BrotliCompress(&mut minified.as_bytes(), &mut compressed, &brotli_params())?;

    let path = writer.write_silent("api.json.br", &compressed)?;
    writer.note(format!(
        "[OK] Generated {} ({} bytes, {:.0}x compression from {} bytes raw)",
        path.display(),
        compressed.len(),
        raw.len() as f64 / compressed.len() as f64,
        raw.len(),
    ));
    Ok(())
}

/// Brotli-compress the Material Icons font for embedding: `material_icons.ttf.br`, included via include_bytes! in azul-layout's icon
/// module. This lets the linker DCE the raw 348KB `material_icons::FONT` constant since nothing references it directly.
///
/// The bytes come straight from the `material-icons` crate's `FONT` const (a build-time `include_bytes!` of
/// `MaterialIcons-Regular.ttf`). The earlier filesystem search for `material-icons-0.3.0/assets/...` in the cargo registry silently
/// skipped on CI: azul-doc does not pull `material-icons` transitively, so that crate's source was never unpacked and no `.br` was
/// written, which then broke azul-dll's `include_bytes!`.
fn material_icons_brotli(writer: &mut StepWriter) -> Result<()> {
    let raw: &[u8] = material_icons::FONT;
    let mut compressed = Vec::new();
    brotli::BrotliCompress(&mut &raw[..], &mut compressed, &brotli_params())?;

    let path = writer.write_silent("material_icons.ttf.br", &compressed)?;
    writer.note(format!(
        "[OK] Generated {} ({} bytes, {:.0}x compression from {} bytes raw)",
        path.display(),
        compressed.len(),
        raw.len() as f64 / compressed.len() as f64,
        raw.len(),
    ));
    Ok(())
}

#[cfg(test)]
#[path = "run_test.rs"]
mod tests;
