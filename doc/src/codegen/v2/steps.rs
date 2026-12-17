//! The steps of `codegen`: one per language binding, each a function of the IR that writes its files, and the scheduler that runs them on
//! all cores.
//!
//! A step reads only the IR, so the steps are independent of each other; the two values that more than one step needs (the
//! C header text, which Swift copies into its package, and the C# text, which PowerShell embeds) are made once, by whichever step needs
//! them first, in the [`StepCtx`]. A step writes through its own [`StepWriter`]; the scheduler prints the log of each step as one block,
//! in the order of the table, as soon as every step before it is done, followed by one timing line.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::config::{CodegenConfig, CppStandard, PythonConfig};
use super::generator::CodeGenerator;
use super::ir::CodegenIR;
use super::outputs::{OutputFile, StepWriter};

/// The stack of a scheduler thread: the generators recurse over the type graph, and a thread other than the main one has less than the
/// main thread of the process by default.
const WORKER_STACK_BYTES: usize = 64 << 20;

/// What every step can use: the IR, and the text of the two files that two steps need.
pub struct StepCtx<'a> {
    pub ir: &'a CodegenIR,
    c_header: OnceLock<Result<String, String>>,
    csharp: OnceLock<Result<String, String>>,
}

impl<'a> StepCtx<'a> {
    #[must_use]
    pub fn new(ir: &'a CodegenIR) -> Self {
        Self { ir, c_header: OnceLock::new(), csharp: OnceLock::new() }
    }

    /// The text of `azul.h`, made on the first call and the same for every later call.
    ///
    /// # Errors
    ///
    /// The error of the C generator.
    pub fn c_header(&self) -> Result<&str> {
        let made = self.c_header.get_or_init(|| {
            CodeGenerator::generate(self.ir, &CodegenConfig::c_header()).map_err(|e| format!("{e:#}"))
        });
        made.as_deref().map_err(|e| anyhow::anyhow!("{e}"))
    }

    /// The text of `Azul.cs`, made on the first call and the same for every later call.
    ///
    /// # Errors
    ///
    /// The error of the C# generator.
    pub fn csharp(&self) -> Result<&str> {
        let made = self.csharp.get_or_init(|| {
            super::lang_csharp::generate(self.ir, &CodegenConfig::c_header()).map_err(|e| format!("{e:#}"))
        });
        made.as_deref().map_err(|e| anyhow::anyhow!("{e}"))
    }
}

type StepFn = Box<dyn Fn(&StepCtx<'_>, &mut StepWriter) -> Result<()> + Send + Sync>;

/// One step of the table.
pub struct Step {
    /// A line printed before the label of the step: the heading of a group of steps.
    pub heading: Option<String>,
    /// The line that says what the step does, printed before its files (`[4/35] Generating C header...`).
    pub label: Option<String>,
    /// The name of the step in its timing line.
    pub name: String,
    /// The time of the step in tenths of a second, as a serial run (`--jobs 1`) on the 8-core box took it on 2026-12-16; the scheduler
    /// starts the larger steps first, so a long step does not begin last. A step added later takes the weight of a step of its size.
    pub weight: u32,
    run: StepFn,
}

impl Step {
    pub fn new(
        label: Option<&str>,
        name: &str,
        weight: u32,
        run: impl Fn(&StepCtx<'_>, &mut StepWriter) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        Self { heading: None, label: label.map(str::to_string), name: name.to_string(), weight, run: Box::new(run) }
    }

    #[must_use]
    pub fn with_heading(mut self, heading: &str) -> Self {
        self.heading = Some(heading.to_string());
        self
    }
}

/// What a step did: its log, the files it wrote and where its time went.
#[derive(Debug)]
pub struct StepReport {
    pub name: String,
    pub heading: Option<String>,
    pub label: Option<String>,
    pub lines: Vec<String>,
    pub files: Vec<OutputFile>,
    /// How many of the files differed from the file that was there.
    pub changed: usize,
    pub elapsed: Duration,
    pub write_time: Duration,
    pub hash_time: Duration,
}

impl StepReport {
    /// The report of a step that took `elapsed` and wrote through `writer`.
    #[must_use]
    pub fn new(name: &str, heading: Option<String>, label: Option<String>, writer: StepWriter, elapsed: Duration) -> Self {
        let totals = writer.finish();
        Self {
            name: name.to_string(),
            heading,
            label,
            lines: totals.lines,
            files: totals.files,
            changed: totals.changed,
            elapsed,
            write_time: totals.write_time,
            hash_time: totals.hash_time,
        }
    }

    /// The sum of the sizes of the files.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// The time of the step that went into making the text of its files.
    #[must_use]
    pub fn generate_time(&self) -> Duration {
        self.elapsed.saturating_sub(self.write_time + self.hash_time)
    }

    /// The line that reports the time of the step.
    #[must_use]
    pub fn timing_line(&self) -> String {
        format!(
            "[timing] {}: {} ms (generate {} ms, hash {} ms, write {} ms), {} files ({} written), {} bytes",
            self.name,
            self.elapsed.as_millis(),
            self.generate_time().as_millis(),
            self.hash_time.as_millis(),
            self.write_time.as_millis(),
            self.files.len(),
            self.changed,
            self.bytes()
        )
    }

    /// Prints the block of the step: heading, label, the line of every file, timing.
    pub fn print(&self) {
        if let Some(heading) = &self.heading {
            println!("{heading}");
        }
        if let Some(label) = &self.label {
            println!("{label}");
        }
        for line in &self.lines {
            println!("{line}");
        }
        println!("{}", self.timing_line());
    }
}

/// Runs one step into the folder `dir`.
///
/// # Errors
///
/// The error of the step, with the name of the step in front of it.
pub fn run_step(ctx: &StepCtx<'_>, step: &Step, dir: &Path) -> Result<StepReport> {
    let started = Instant::now();
    let mut writer = StepWriter::new(dir);
    (step.run)(ctx, &mut writer).with_context(|| format!("the step `{}` failed", step.name))?;
    Ok(StepReport::new(&step.name, step.heading.clone(), step.label.clone(), writer, started.elapsed()))
}

/// Runs a function that needs no IR as a step of the name `name`, into the folder `dir`.
///
/// # Errors
///
/// The error of the function, with the name in front of it.
pub fn run_plain_step(name: &str, dir: &Path, run: impl FnOnce(&mut StepWriter) -> Result<()>) -> Result<StepReport> {
    let started = Instant::now();
    let mut writer = StepWriter::new(dir);
    run(&mut writer).with_context(|| format!("the step `{name}` failed"))?;
    Ok(StepReport::new(name, None, None, writer, started.elapsed()))
}

/// Runs the steps on `jobs` threads. The blocks are printed in the order of the table, each as soon as the steps before it are done;
/// the reports come back in that order. A step that fails stops the steps that have not started.
///
/// # Errors
///
/// The error of the failing step with the lowest place in the table among the steps that ran.
pub fn run_steps(ctx: &StepCtx<'_>, steps: &[Step], dir: &Path, jobs: usize) -> Result<Vec<StepReport>> {
    // the larger steps are started first (ties in the order of the table); the output order does not depend on it
    let mut order: Vec<usize> = (0..steps.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(steps[i].weight), i));

    let claimed = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let (sender, receiver) = mpsc::channel::<(usize, Result<StepReport>)>();
    let workers = jobs.clamp(1, steps.len().max(1));

    let mut reports = Vec::with_capacity(steps.len());
    let mut first_error: Option<(usize, anyhow::Error)> = None;
    std::thread::scope(|scope| -> Result<()> {
        for number in 0..workers {
            let sender = sender.clone();
            let (claimed, failed, order) = (&claimed, &failed, &order);
            std::thread::Builder::new()
                .name(format!("codegen-{number}"))
                .stack_size(WORKER_STACK_BYTES)
                .spawn_scoped(scope, move || loop {
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let slot = claimed.fetch_add(1, Ordering::Relaxed);
                    let Some(&index) = order.get(slot) else {
                        break;
                    };
                    let result = run_step(ctx, &steps[index], dir);
                    if result.is_err() {
                        failed.store(true, Ordering::Relaxed);
                    }
                    if sender.send((index, result)).is_err() {
                        break;
                    }
                })
                .context("cannot start a thread of the scheduler")?;
        }
        drop(sender);

        let mut waiting: BTreeMap<usize, StepReport> = BTreeMap::new();
        for (index, result) in receiver {
            match result {
                Ok(report) => {
                    waiting.insert(index, report);
                }
                Err(error) => {
                    if first_error.as_ref().map_or(true, |(known, _)| index < *known) {
                        first_error = Some((index, error));
                    }
                }
            }
            while let Some(report) = waiting.remove(&reports.len()) {
                report.print();
                reports.push(report);
            }
        }
        Ok(())
    })?;
    if let Some((_, error)) = first_error {
        return Err(error);
    }
    anyhow::ensure!(reports.len() == steps.len(), "the scheduler ended with {} of {} steps done", reports.len(), steps.len());
    Ok(reports)
}

/// The sums of a run, for the last line.
#[derive(Debug, Default)]
pub struct Totals {
    pub steps: usize,
    pub files: usize,
    pub changed: usize,
    pub bytes: u64,
    /// The times of the steps added up: the time a run on one thread would take.
    pub sum_elapsed: Duration,
    pub sum_write: Duration,
    pub sum_hash: Duration,
}

impl Totals {
    #[must_use]
    pub fn of(reports: &[StepReport]) -> Self {
        let mut totals = Self::default();
        for report in reports {
            totals.steps += 1;
            totals.files += report.files.len();
            totals.changed += report.changed;
            totals.bytes += report.bytes();
            totals.sum_elapsed += report.elapsed;
            totals.sum_write += report.write_time;
            totals.sum_hash += report.hash_time;
        }
        totals
    }

    /// The line that sums up the steps of a run that took `wall`.
    #[must_use]
    pub fn line(&self, wall: Duration) -> String {
        format!(
            "[timing] {} steps: {} ms on the clock, {} ms added up (write {} ms, hash {} ms), {} files ({} written), {} bytes",
            self.steps,
            wall.as_millis(),
            self.sum_elapsed.as_millis(),
            self.sum_write.as_millis(),
            self.sum_hash.as_millis(),
            self.files,
            self.changed,
            self.bytes
        )
    }
}

// ============================================================================
// The table
// ============================================================================

/// The generate-and-write step of one file of one generator config.
fn config_file(ctx: &StepCtx<'_>, w: &mut StepWriter, config: &CodegenConfig, rel: &str) -> Result<()> {
    let code = CodeGenerator::generate(ctx.ir, config)?;
    w.write_text(rel, &code)
}

/// The Rust group: the three files the `azul-dll` crate includes (steps 1-3 of a full run).
#[must_use]
pub fn rust_steps() -> Vec<Step> {
    vec![
        // 1. DLL internal API (types + C-ABI function bodies, #[no_mangle] gated via cfg_attr)
        //    Used by both build-dll (with cabi_export) and link-static (without cabi_export)
        Step::new(Some("[1/35] Generating DLL internal API..."), "DLL internal API", 19, |ctx, w| {
            config_file(ctx, w, &CodegenConfig::dll_internal(), "dll_api_internal.rs")
        }),
        // 2. DLL external API (types + extern "C" declarations for dynamic linking)
        Step::new(Some("[2/35] Generating DLL external API..."), "DLL external API", 13, |ctx, w| {
            config_file(ctx, w, &CodegenConfig::dll_dynamic(), "dll_api_external.rs")
        }),
        // 3. Re-exports (public API without Az prefix)
        Step::new(Some("[3/35] Generating re-exports..."), "re-exports", 1, |ctx, w| {
            w.write_text("reexports.rs", &super::lang_reexports::generate_reexports(ctx.ir)?)
        }),
    ]
}

/// All the steps of a full run, in the order of the numbers in the labels.
#[must_use]
pub fn all_steps() -> Vec<Step> {
    let mut steps = rust_steps();

    // 4. C header
    steps.push(Step::new(Some("[4/35] Generating C header..."), "C header", 6, |ctx, w| {
        w.write_text("azul.h", ctx.c_header()?)
    }));

    // 5-10. C++ headers for all versions
    for (position, standard) in CppStandard::all().iter().copied().enumerate() {
        let filename = standard.header_filename();
        let label = format!("  Generating {filename}...");
        let step = Step::new(Some(&label), &format!("C++ {filename}"), 4, move |ctx, w| {
            config_file(ctx, w, &CodegenConfig::cpp_header(standard), &standard.header_filename())
        });
        steps.push(if position == 0 { step.with_heading("[5-10/35] Generating C++ headers for all versions...") } else { step });
    }

    // C++20+: emit a single shared `azul.cppm` module partition for modules-aware toolchains. Re-exports the wrapper class names and
    // reflection helpers; users `import azul;` instead of #include.
    steps.push(Step::new(None, "C++ module partition", 1, |ctx, w| {
        let code = super::lang_cpp::generate_module_partition(
            ctx.ir,
            &CodegenConfig::cpp_header(CppStandard::Cpp20),
            CppStandard::Cpp20,
        );
        w.write_text("azul.cppm", &code)
    }));

    // 11. Public Rust API (legacy, may be removed)
    steps.push(Step::new(Some("[11/35] Generating public Rust API..."), "public Rust API", 13, |ctx, w| {
        config_file(ctx, w, &CodegenConfig::rust_public_api(ctx.ir), "azul.rs")
    }));

    // 12. Python extension (separate from C-API!) - goes to target/codegen/ for include!() in dll
    steps.push(Step::new(Some("[12/35] Generating Python extension..."), "Python extension", 30, |ctx, w| {
        let code = super::lang_python::PythonGenerator.generate_python(ctx.ir, &PythonConfig::python_extension())?;
        w.write_text("python_api.rs", &code)
    }));

    // 12b. PHP extension (Zend engine via ext-php-rs) - goes to target/codegen/ for include!() in dll
    steps.push(Step::new(Some("[12b/35] Generating PHP extension..."), "PHP extension", 1, |ctx, w| {
        w.write_text("php_api.rs", &super::lang_php_ext::generate(ctx.ir)?)
    }));

    // 13. Memtest (memory layout tests) - goes to target/codegen/ for include!() in dll
    steps.push(Step::new(Some("[13/35] Generating memtest..."), "memtest", 20, |ctx, w| {
        config_file(ctx, w, &CodegenConfig::memtest(), "memtest.rs")
    }));

    // 14. C# (P/Invoke) bindings
    steps.push(Step::new(Some("[14/35] Generating C# bindings..."), "C#", 11, |ctx, w| {
        w.write_text("Azul.cs", ctx.csharp()?)?;
        w.write_text("Azul.csproj", &super::lang_csharp::csproj::generate_csproj(&ctx.ir.api_version))
    }));

    // 15. Ruby (ffi gem) bindings
    steps.push(Step::new(Some("[15/35] Generating Ruby bindings..."), "Ruby", 12, |ctx, w| {
        w.write_text("azul.rb", &super::lang_ruby::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("azul.gemspec", &super::lang_ruby::gemspec::generate_gemspec(&ctx.ir.api_version))
    }));

    // 16. Lua (LuaJIT FFI) bindings
    steps.push(Step::new(Some("[16/35] Generating Lua bindings..."), "Lua", 13, |ctx, w| {
        // ONE azul.lua runs on both LuaJIT (`ffi`) and vanilla Lua + cffi-lua (`cffi`): its prologue does `pcall(require, 'ffi')` with a
        // `require('cffi')` fallback and never uses LuaJIT-only literals. `azul_cffi.lua` is the SAME file under the name the
        // vanilla-Lua install guide downloads: a plain copy, no text surgery (the old `String::replace` of the prologue silently
        // produced a no-op copy whenever the needle drifted).
        let lua_bindings = super::lang_lua::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_text("azul_cffi.lua", &lua_bindings)?;
        w.write_text("azul.lua", &lua_bindings)?;
        // LuaRocks rejects a filename/content version mismatch, so the file name must stay `azul-<version>-<rev>.rockspec` in sync
        // with the `version = "..."` inside generate_rockspec(): both derive from ir.api_version. NOTE: doc/src/dllgen/deploy.rs
        // copies this file by name and computes the same name dynamically.
        w.write_text(
            &format!("azul-{}-1.rockspec", ctx.ir.api_version),
            &super::lang_lua::rockspec::generate_rockspec(&ctx.ir.api_version),
        )
    }));

    // 17. Pascal (FPC/Lazarus) bindings
    steps.push(Step::new(Some("[17/35] Generating Pascal bindings..."), "Pascal", 12, |ctx, w| {
        w.write_text("azul.pas", &super::lang_pascal::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("azul.lpi", &super::lang_pascal::lpi::generate_lpi("azul"))
    }));

    // 18. Ada (GNAT) bindings: the generator emits spec+body in one String
    steps.push(Step::new(Some("[18/35] Generating Ada bindings..."), "Ada", 4, |ctx, w| {
        let combined = super::lang_ada::generate(ctx.ir, &CodegenConfig::c_header())?;
        let (spec, body) = combined.split_once(super::lang_ada::SPLIT_MARKER).ok_or_else(|| {
            anyhow::anyhow!("Ada generator output did not contain SPLIT_MARKER ({:?})", super::lang_ada::SPLIT_MARKER)
        })?;
        w.write_text("azul.ads", spec.trim_end())?;
        w.write_text("azul.adb", body.trim_start())?;
        w.write_text("azul.gpr", &super::lang_ada::gpr::generate_gpr())
    }));

    // 19. FreeBASIC bindings
    steps.push(Step::new(Some("[19/35] Generating FreeBASIC bindings..."), "FreeBASIC", 10, |ctx, w| {
        w.write_text("azul.bi", &super::lang_freebasic::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));

    // 20. Zig bindings: consumes the C header via @cImport, the generator only emits idiomatic wrappers + a build.zig manifest.
    steps.push(Step::new(Some("[20/35] Generating Zig bindings..."), "Zig", 5, |ctx, w| {
        w.write_text("azul.zig", &super::lang_zig::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("build.zig", &super::lang_zig::build_zig::generate_build_zig())
    }));

    // 20b. Odin bindings: explicit `package azul` FFI translation (no C-header importer); callbacks are C-direct `proc "c"`.
    //      Consumed as an `azul/` subpackage (import azul "azul").
    steps.push(Step::new(Some("[20b/35] Generating Odin bindings..."), "Odin", 3, |ctx, w| {
        w.write_text("azul.odin", &super::lang_odin::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));

    // 20c. Candidate C-ABI-direct / host-invoker bindings (nim/racket/red): off-frontpage, CI-validated. Nim: importc/dynlib direct
    //      cdecl callbacks. Racket: ffi/unsafe libffi closures. Red: Red/System #import + host-invoker.
    steps.push(Step::new(Some("[20c/35] Generating Nim bindings..."), "Nim", 4, |ctx, w| {
        w.write_text("azul.nim", &super::lang_nim::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));
    steps.push(Step::new(Some("[20d/35] Generating Racket bindings..."), "Racket", 3, |ctx, w| {
        w.write_text("azul.rkt", &super::lang_racket::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));
    steps.push(Step::new(Some("[20e/35] Generating Red bindings..."), "Red", 2, |ctx, w| {
        w.write_text("azul.reds", &super::lang_red::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));

    // 20f. More candidate archetype-A bindings (d/crystal/v/swift/julia): C-ABI-direct, off-frontpage, CI-validated. Swift also emits
    //      a static module.modulemap and reuses the generated azul.h.
    steps.push(Step::new(Some("[20f/35] Generating D bindings (azul.d + d/ dub package)..."), "D", 10, |ctx, w| {
        for (rel, content) in super::lang_d::generate_files(ctx.ir, &CodegenConfig::c_header())? {
            w.write_text(&rel, &content)?;
        }
        Ok(())
    }));
    steps.push(Step::new(Some("[20g/35] Generating Crystal bindings (azul.cr + crystal/ shard)..."), "Crystal", 10, |ctx, w| {
        for (rel, content) in super::lang_crystal::generate_files(ctx.ir, &CodegenConfig::c_header())? {
            w.write_text(&rel, &content)?;
        }
        Ok(())
    }));
    steps.push(Step::new(Some("[20h/35] Generating V bindings..."), "V", 3, |ctx, w| {
        w.write_text("azul.v", &super::lang_v::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));
    steps.push(Step::new(Some("[20i/35] Generating Swift bindings (azul.swift + swift/ package)..."), "Swift", 10, |ctx, w| {
        for (rel, content) in super::lang_swift::generate_files(ctx.ir, &CodegenConfig::c_header())? {
            w.write_text(&rel, &content)?;
        }
        // The package's system-library target carries its own azul.h, so the swift/ directory can be copied anywhere and still build.
        w.write_text("swift/Sources/CAzul/azul.h", ctx.c_header()?)
    }));
    steps.push(Step::new(Some("[20j/35] Generating Julia bindings..."), "Julia", 3, |ctx, w| {
        w.write_text("azul.jl", &super::lang_julia::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));

    // 21. PowerShell module: embeds the C# generator's output via Add-Type.
    steps.push(Step::new(Some("[21/35] Generating PowerShell bindings..."), "PowerShell", 4, |ctx, w| {
        let psm1 = super::lang_powershell::generate_with_csharp(ctx.ir, &CodegenConfig::c_header(), ctx.csharp()?)?;
        w.write_text("Azul.psm1", &psm1)?;
        w.write_text("Azul.psd1", &super::lang_powershell::manifest::generate_psd1())
    }));

    // 22. PHP bindings (FFI extension, PHP 7.4+).
    steps.push(Step::new(Some("[22/35] Generating PHP bindings..."), "PHP", 15, |ctx, w| {
        w.write_text("Azul.php", &super::lang_php::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("composer.json", &super::lang_php::composer::generate_composer_json())
    }));

    // 23. Perl bindings (FFI::Platypus).
    steps.push(Step::new(Some("[23/35] Generating Perl bindings..."), "Perl", 14, |ctx, w| {
        w.write_text("Azul.pm", &super::lang_perl::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("cpanfile", &super::lang_perl::cpanfile::generate_cpanfile())
    }));

    // 24. OCaml bindings: one unit per api.json module (and per dependency slice for the types) under ocaml/, plus dune + dune-project
    //     manifests.
    steps.push(Step::new(Some("[24/35] Generating OCaml bindings..."), "OCaml", 25, |ctx, w| {
        let combined = super::lang_ocaml::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_multifile(&combined, super::lang_ocaml::FILE_MARKER, super::lang_ocaml::END_MARKER, "ocaml")?;
        w.write_text("ocaml/dune-project", &super::lang_ocaml::dune::generate_dune_project())?;
        w.write_text("ocaml/dune", &super::lang_ocaml::dune::generate_dune())
    }));

    // 25. Haskell bindings: multi-file: src/Azul.hs + src/Azul/Internal/FFI.hs + src/Azul/Types.hs + azul.cabal.
    steps.push(Step::new(Some("[25/35] Generating Haskell bindings..."), "Haskell", 85, |ctx, w| {
        let combined = super::lang_haskell::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_multifile(&combined, super::lang_haskell::FILE_MARKER, super::lang_haskell::END_MARKER, "haskell")
    }));

    // 26. Java (JNA) bindings: multi-file: src/main/java/com/azul/*.java + pom.xml emitted separately.
    steps.push(Step::new(Some("[26/35] Generating Java bindings..."), "Java", 30, |ctx, w| {
        let combined = super::lang_java::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_multifile(&combined, super::lang_java::FILE_MARKER, super::lang_java::END_MARKER, "java")?;
        w.write_text("java/pom.xml", &super::lang_java::pom::generate_pom_xml())
    }));

    // 27. Kotlin (JNA) bindings: single Azul.kt + Gradle Kotlin DSL.
    steps.push(Step::new(Some("[27/35] Generating Kotlin bindings..."), "Kotlin", 6, |ctx, w| {
        w.write_text("kotlin/Azul.kt", &super::lang_kotlin::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("kotlin/build.gradle.kts", &super::lang_kotlin::gradle::generate_build_gradle_kts(&ctx.ir.api_version))?;
        w.write_text("kotlin/settings.gradle.kts", &super::lang_kotlin::gradle::generate_settings_gradle_kts())
    }));

    // 28. Fortran (F2003 iso_c_binding) bindings: one module per api.json module (and per dependency slice for the types) under
    //     fortran/, plus the Makefile that knows their compile order.
    steps.push(Step::new(Some("[28/35] Generating Fortran bindings..."), "Fortran", 29, |ctx, w| {
        let combined = super::lang_fortran::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_multifile(&combined, super::lang_fortran::FILE_MARKER, super::lang_fortran::END_MARKER, "fortran")
    }));

    // 29. Go (cgo) bindings: multi-file split.
    steps.push(Step::new(Some("[29/35] Generating Go bindings..."), "Go", 14, |ctx, w| {
        let combined = super::lang_go::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_multifile(&combined, super::lang_go::FILE_MARKER, super::lang_go::END_MARKER, "go")?;
        w.write_text("go/go.mod", &super::lang_go::gomod::generate_go_mod())
    }));

    // 30. Common Lisp (CFFI) bindings.
    steps.push(Step::new(Some("[30/35] Generating Common Lisp bindings..."), "Common Lisp", 4, |ctx, w| {
        w.write_text("azul.lisp", &super::lang_lisp::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("azul.asd", &super::lang_lisp::asd::generate_asd(&ctx.ir.api_version))
    }));

    // 31. Smalltalk (Pharo / UnifiedFFI) bindings.
    steps.push(Step::new(Some("[31/35] Generating Smalltalk bindings..."), "Smalltalk", 4, |ctx, w| {
        w.write_text("Azul.st", &super::lang_smalltalk::generate(ctx.ir, &CodegenConfig::c_header())?)?;
        w.write_text("BaselineOfAzul.st", &super::lang_smalltalk::baseline::generate_baseline())
    }));

    // 32. Algol 68 (a68g) bindings: universal-framework showcase.
    steps.push(Step::new(Some("[32/35] Generating Algol 68 bindings..."), "Algol 68", 2, |ctx, w| {
        w.write_text("azul.a68", &super::lang_algol68::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));

    // 33. COBOL (GnuCOBOL) bindings: universal-framework showcase.
    steps.push(Step::new(Some("[33/35] Generating cobol bindings..."), "COBOL", 5, |ctx, w| {
        w.write_text("azul.cpy", &super::lang_cobol::generate(ctx.ir, &CodegenConfig::c_header())?)
    }));

    // 34. Visual Basic 6 (32-bit, Windows) bindings: multi-file: Azul.bas plus one .cls per disposable type plus Azul.vbp project file.
    steps.push(Step::new(Some("[34/35] Generating Visual Basic 6 bindings..."), "Visual Basic 6", 30, |ctx, w| {
        let combined = super::lang_vb6::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_multifile(&combined, super::lang_vb6::FILE_MARKER, super::lang_vb6::END_MARKER, "vb6")
    }));

    // 35. Node.js / Bun / Deno bindings: multi-file (single output file with runtime detection for the FFI loader, plus package.json).
    steps.push(Step::new(Some("[35/35] Generating Node bindings..."), "Node", 6, |ctx, w| {
        let combined = super::lang_node::generate(ctx.ir, &CodegenConfig::c_header())?;
        w.write_multifile(&combined, super::lang_node::FILE_MARKER, super::lang_node::END_MARKER, "node")?;
        w.write_text("node/package.json", &super::lang_node::package_json::generate_package_json(&ctx.ir.api_version))
    }));

    // Conformance programs: the same plan (every constant, derive, variant, Vec and callback kind) rendered per binding; each doubles
    // as that binding's memtest. See `conformance`.
    steps.push(Step::new(Some("[conformance] Generating conformance programs..."), "conformance", 2, |ctx, w| {
        let plan = super::conformance::ConformancePlan::build(ctx.ir);
        w.write_text("conformance/c/conformance.c", &super::conformance::c::render(&plan))
    }));

    steps
}

#[cfg(test)]
#[path = "steps_test.rs"]
mod tests;
