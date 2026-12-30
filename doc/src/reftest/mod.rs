use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Instant,
};

use azul_core::{
    dom::DomId,
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
    window::StringPairVec,
    xml::{get_html_node, ComponentMap, DomXml, XmlNode, XmlNodeChild},
};
use azul_css::{
    css::{Css, CssDeclaration},
    parser2::CssParseWarnMsgOwned,
    props::property::CssProperty,
    LayoutDebugMessageType,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    window_state::FullWindowState,
    xml::{domxml_from_str, parse_xml_string},
};
use base64::Engine;
use image::{self, GenericImageView};
use serde_derive::{Deserialize, Serialize};

use crate::settings::ToolSettings;

pub mod apply_midlevel;
pub mod autodebug;
pub mod autodoc;
pub mod autoreview;
pub mod comment_context;
pub mod style_guard;
pub mod debug;
mod own_builds;
pub mod pipeline;
pub mod regression;
pub mod rewrite_source;
pub mod telegram;
pub mod telegram_pairing;

/// Create a ureq Agent with pure-Rust TLS (rustls + rustls-rustcrypto).
///
/// The agent offers the hybrid key exchange groups, and a classical group too for the hosts the
/// tool names: a developer tool that calls the public APIs of other companies (Telegram, Google,
/// Anthropic), whose servers it does not choose. The allowance is named here, with its reason, for
/// every host, and is logged on every use. It is no part of an app.
pub fn make_https_agent() -> ureq::Agent {
    let tls = azlin_tls::ClientTls::strict()
        .allowing(
            "*",
            "a developer tool that calls the public APIs of other companies (Telegram, Google, Anthropic)",
            "azul-doc reftest",
            azlin_tls::unix_now(),
        )
        .unwrap_or_else(|why| {
            eprintln!("[tls] the allowance of the reftest tools was not made ({why}): hybrid groups only");
            azlin_tls::ClientTls::strict()
        });
    let agents = azlin_tls::agents::Agents::new(tls, |provider| {
        let tls_config = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls_config)
            .timeout_global(Some(std::time::Duration::from_secs(600)))
            .build()
            .new_agent()
    });
    agents.agent_for_host("api.telegram.org")
}

pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;

#[derive(Debug, Serialize, Deserialize)]
pub struct TestResults {
    pub tests: Vec<EnhancedTestResult>,
    pub total_tests: usize,
    pub passed_tests: usize,
}

// let test_dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/working"));
// let output_dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/output"));

pub struct RunRefTestsConfig {
    pub test_dir: PathBuf,
    pub output_dir: PathBuf,
    pub output_filename: &'static str,
    /// The environment the tool was started with (`CHROME`, the engine's text switches).
    pub settings: ToolSettings,
}

/// What a reftest run actually did.
///
/// `run_reftests` used to return `anyhow::Result<()>` and compute `passed` only
/// to print it, so the `reftest` CI step — which IS in `deploy_pages.needs` —
/// exited 0 whether 312 tests passed or 0 did. Every reftest rendering a blank
/// page, Chrome being absent, or `find_test_files` returning nothing were all
/// indistinguishable from success, and the release shipped on the strength of it.
///
/// Returning the counts forces each caller to decide what they mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReftestOutcome {
    /// Tests whose rendering matched the reference.
    pub passed: usize,
    /// Tests that ran and did not match.
    pub failed: usize,
    /// Tests that could not be run at all (pipeline error). Previously these were
    /// `println!`-ed and dropped, so a run where EVERY test errored looked exactly
    /// like a run where every test passed.
    pub errored: usize,
    /// Test files discovered. Zero is a failure, not a clean sweep.
    pub total: usize,
    /// False when Chrome could not be found, in which case nothing ran.
    pub chrome_available: bool,
    /// Names of the tests that passed. Compared against the recorded baseline:
    /// a pass COUNT would let a newly-fixed test silently pay for a newly-broken
    /// one, and the swap is exactly the regression worth catching.
    pub passed_names: Vec<String>,
}

impl ReftestOutcome {
    /// One line explaining a non-success, for the caller to print before exiting.
    ///
    /// This is deliberately NOT "every test must pass". azul passes 5 of 44 CSS
    /// reftests today; demanding 100% would block every deploy, and demanding
    /// nothing is what this command did before. So the conditions here are the
    /// ones that mean the run proved nothing at all — see
    /// [`ReftestOutcome::regressions_against`] for the per-test regression gate.
    #[must_use]
    pub fn failure_reason(&self) -> Option<String> {
        if !self.chrome_available {
            return Some(
                "Chrome was not found, so no reftest ran. This is a failure, not a skip: the gate \
                 exists to compare azul's rendering against Chrome's."
                    .to_string(),
            );
        }
        if self.total == 0 {
            return Some(
                "no reftest files were found. An empty suite cannot demonstrate anything."
                    .to_string(),
            );
        }
        None
    }
}

/// Names of the reftests a run is required to keep passing.
///
/// Parsed from `doc/reftest_baseline.txt`; `#` comments and blank lines ignored.
#[must_use]
pub fn parse_baseline(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(ToString::to_string)
        .collect()
}

/// Baseline tests that are no longer passing, given the names that passed.
///
/// The regression gate. An all-must-pass rule is unusable at 5/44 and a
/// pass-count comparison is not enough — it would let a fixed test silently pay
/// for a broken one. Comparing NAMES catches the swap.
#[must_use]
pub fn regressions_against(baseline: &[String], passed_names: &[String]) -> Vec<String> {
    baseline
        .iter()
        .filter(|b| !passed_names.iter().any(|p| p == *b))
        .cloned()
        .collect()
}

/// Tests passing now that the baseline does not list — a gain worth recording.
#[must_use]
pub fn gains_against(baseline: &[String], passed_names: &[String]) -> Vec<String> {
    passed_names
        .iter()
        .filter(|p| !baseline.iter().any(|b| b == *p))
        .cloned()
        .collect()
}

pub fn run_reftests(config: RunRefTestsConfig) -> anyhow::Result<ReftestOutcome> {
    let RunRefTestsConfig {
        test_dir,
        output_dir,
        output_filename,
        settings,
    } = config;

    // Create output directory if it doesn't exist
    fs::create_dir_all(&output_dir)?;

    println!("Looking for test files in {}", test_dir.display());

    // Find all XHTML files in the test directory (returns empty vec if dir doesn't exist)
    let test_files = find_test_files(&test_dir).unwrap_or_else(|e| {
        eprintln!("Warning: Could not read test directory: {}", e);
        Vec::new()
    });
    println!("Found {} test files", test_files.len());

    // Results to be collected for JSON
    let enhanced_results = Arc::new(Mutex::new(Vec::new()));
    let mut errored = 0usize;

    // Get Chrome path
    let chrome_path = get_chrome_path(&settings);

    // Get Chrome version
    let chrome_version = get_chrome_version(&chrome_path);
    let is_chrome_installed = !chrome_version.contains("Unknown");

    // Current time
    let current_time = chrono::Local::now().format("%Y-%m-%d").to_string();

    // Git hash
    let git_hash = get_git_hash();

    if !is_chrome_installed {
        eprintln!("ERROR: Chrome not found. Tests will not be run.");
        eprintln!(
            "Please ensure Chrome is installed or set the chrome environment variable to the \
             correct path."
        );

        // Generate empty report with just header information
        generate_enhanced_html_report(
            &output_dir.join(output_filename),
            &Vec::new(),
            &chrome_version,
            &current_time,
            &git_hash,
            is_chrome_installed,
        )?;

        return Ok(ReftestOutcome {
            passed: 0,
            failed: 0,
            errored: 0,
            total: test_files.len(),
            chrome_available: false,
            passed_names: Vec::new(),
        });
    }

    let _ = std::fs::create_dir_all(output_dir.join("reftest_img"));

    // Initialize pipeline: FcFontRegistry (background threads) + Chrome CDP
    println!("Initializing reftest pipeline...");
    // Hermetic fonts for BOTH engines (see write_hermetic_fontconfig).
    let _ = pipeline::ReftestPipeline::write_hermetic_fontconfig(&output_dir);
    let mut pipeline = pipeline::ReftestPipeline::new(
        &chrome_path,
        comparison_text_aa(&settings),
        &settings,
    )
    .map_err(|e| anyhow::anyhow!("Pipeline init failed: {}", e))?;

    // Process tests via unified pipeline
    for test_file in &test_files {
        let test_name = test_file.file_stem().unwrap().to_string_lossy().to_string();
        println!("Processing: {}", test_name);

        let chrome_img = output_dir
            .join("reftest_img")
            .join(format!("{}_chrome.webp", test_name));
        let chrome_layout_json = output_dir
            .join("reftest_img")
            .join(format!("{}_chrome_layout.json", test_name));
        let azul_img = output_dir
            .join("reftest_img")
            .join(format!("{}_azul.webp", test_name));

        match pipeline.run_test(
            test_file,
            &chrome_img,
            &azul_img,
            &chrome_layout_json,
            WIDTH,
            HEIGHT,
        ) {
            Ok(result) => {
                let mut etr = EnhancedTestResult::from_debug_data(
                    result.test_name,
                    result.diff_pixels,
                    result.passed,
                    result.debug_data,
                );
                etr.set_azul_timing(&result.azul_timing);
                if let Some(ref ct) = result.chrome_timing {
                    etr.set_chrome_timing(ct);
                }
                enhanced_results.lock().unwrap().push(etr);
            }
            Err(e) => {
                // Counted, not just printed: a run where every test errors used
                // to be indistinguishable from a run where every test passed.
                errored += 1;
                println!("  ERROR: {}", e);
            }
        }
    }

    // Get enhanced results
    let final_enhanced_results = enhanced_results.lock().unwrap();
    let passed_tests = final_enhanced_results.iter().filter(|r| r.passed).count();

    // Generate enhanced HTML report with header information
    println!("Generating HTML report");
    generate_enhanced_html_report(
        &output_dir.join(output_filename),
        &final_enhanced_results,
        &chrome_version,
        &current_time,
        &git_hash,
        is_chrome_installed,
    )?;

    // Generate JSON results
    println!("Generating JSON results");
    generate_json_results(&output_dir, &final_enhanced_results, passed_tests)?;

    println!(
        "Testing complete. Results saved to {}",
        output_dir.display()
    );
    println!("Passed: {}/{}", passed_tests, final_enhanced_results.len());

    Ok(ReftestOutcome {
        passed: passed_tests,
        failed: final_enhanced_results.len().saturating_sub(passed_tests),
        errored,
        // Every discovered file, NOT just the ones that produced a result — an
        // errored test never reaches `enhanced_results`, so counting that vec
        // would let failures shrink the denominator until the ratio looked clean.
        total: test_files.len(),
        chrome_available: true,
        passed_names: final_enhanced_results
            .iter()
            .filter(|r| r.passed)
            .map(|r| r.test_name.clone())
            .collect(),
    })
}

/// Generate a reftest HTML page without running any tests.
/// If test_dir exists and contains tests, it will show "X tests found (not run)".
/// If test_dir doesn't exist or is empty, it will show "0 tests found".
///
/// This function also copies existing reftest results and images from the standard///
/// Copy a reftest report, repointing its stylesheet at the current design
/// system on the way.
///
/// The report is produced by a reftest RUN and cached under `target/reftest`,
/// so a deploy can ship an artefact generated months earlier by an older
/// template. Those older reports link `https://azul.rs/main.css`, which no
/// page serves any more - the result is an unstyled report, or worse, one
/// that pulls the previous design over the network. Rewriting at the copy
/// step means a stale artefact still lands on Flora without forcing a rerun.
pub fn copy_report_html(src: &Path, dst: &Path) -> std::io::Result<()> {
    let html = fs::read_to_string(src)?;
    // Root-relative on purpose: the copy lands under /ui/, and the same file
    // has to style correctly on azul.rs AND on a local `deploy debug`
    // preview. An absolute https:// link would pull production CSS into the
    // local server's page.
    let flora = concat!(
        "<link rel='stylesheet' type='text/css' href='/flora.css'>\n",
        "  <link rel='stylesheet' type='text/css' href='/azul-docs.css'>"
    );
    let mut out = html;
    for stale in [
        "<link rel='stylesheet' type='text/css' href='https://azul.rs/main.css'>",
        "<link rel=\"stylesheet\" type=\"text/css\" href=\"https://azul.rs/main.css\">",
        "<link rel='stylesheet' type='text/css' href='https://azul.rs/ui/main.css'>",
        "<link rel=\"stylesheet\" type=\"text/css\" href=\"https://azul.rs/ui/main.css\">",
        "<link rel='stylesheet' type='text/css' href='https://azul.rs/flora.css'>",
        "<link rel='stylesheet' type='text/css' href='https://azul.rs/azul-docs.css'>",
    ] {
        out = out.replace(stale, flora);
    }
    fs::write(dst, out)
}

/// reftest output directory (doc/target/reftest) if they exist.
pub fn generate_reftest_page(
    output_dir: &Path,
    test_dir: Option<&Path>,
    settings: &ToolSettings,
) -> anyhow::Result<()> {
    fs::create_dir_all(output_dir)?;

    // Check if we have existing reftest results to copy
    // The reftest command outputs to doc/target/reftest, so look for results there
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let existing_reftest_dir = manifest_dir.join("target").join("reftest");
    let existing_results_json = existing_reftest_dir.join("results.json");
    let existing_index_html = existing_reftest_dir.join("index.html");
    let existing_reftest_img = existing_reftest_dir.join("reftest_img");

    // If we have existing results, copy them instead of generating empty page
    if existing_results_json.exists() && existing_index_html.exists() {
        println!("  Found existing reftest results, copying...");

        // Re-RENDER the report from the cached results rather than copying
        // the cached HTML. The HTML is a build artefact of whichever
        // template was current when the reftests last ran, so copying it
        // ships an old page shape (and an old stylesheet) forever. The
        // results are data and stay valid, so rendering them through the
        // current template keeps the report in step with the site.
        let rerendered = fs::read_to_string(&existing_results_json)
            .ok()
            .and_then(|raw| serde_json::from_str::<TestResults>(&raw).ok())
            .map(|parsed| {
                generate_enhanced_html_report(
                    &output_dir.join("index.html"),
                    &parsed.tests,
                    "cached run",
                    "cached run",
                    "cached",
                    true,
                )
            });
        match rerendered {
            Some(Ok(())) => println!("    Re-rendered index.html from cached results"),
            _ => {
                // Unreadable or older results shape: fall back to the cached
                // HTML, at least repointing its stylesheet.
                copy_report_html(&existing_index_html, &output_dir.join("index.html"))?;
                println!("    Copied index.html (results.json not re-renderable)");
            }
        }

        // Copy results.json
        fs::copy(&existing_results_json, output_dir.join("results.json"))?;
        println!("    Copied results.json");

        // Copy reftest_img directory if it exists
        if existing_reftest_img.exists() && existing_reftest_img.is_dir() {
            let dest_img_dir = output_dir.join("reftest_img");
            fs::create_dir_all(&dest_img_dir)?;

            let mut img_count = 0;
            for entry in fs::read_dir(&existing_reftest_img)? {
                let entry = entry?;
                let path = entry.path();
                if path.is_file() {
                    let filename = path.file_name().unwrap();
                    fs::copy(&path, dest_img_dir.join(filename))?;
                    img_count += 1;
                }
            }
            println!("    Copied {} reftest images", img_count);
        }

        // Also copy to reftest.html in parent directory
        if output_dir
            .file_name()
            .map(|n| n == "reftest")
            .unwrap_or(false)
        {
            if let Some(parent) = output_dir.parent() {
                fs::copy(output_dir.join("index.html"), parent.join("reftest.html"))?;
            }
        }

        println!("  [OK] Reftest results copied from existing run");
        return Ok(());
    }

    // No existing results, generate placeholder page
    // Count tests if directory provided
    let test_count = test_dir
        .and_then(|dir| find_test_files(dir).ok())
        .map(|files| files.len())
        .unwrap_or(0);

    // Get Chrome version
    let chrome_path = get_chrome_path(settings);
    let chrome_version = get_chrome_version(&chrome_path);
    let is_chrome_installed = !chrome_version.contains("Unknown");

    // Current time
    let current_time = chrono::Local::now().format("%Y-%m-%d").to_string();

    // Git hash
    let git_hash = get_git_hash();

    // Generate report with empty results
    generate_enhanced_html_report(
        &output_dir.join("index.html"),
        &Vec::new(),
        &chrome_version,
        &current_time,
        &git_hash,
        is_chrome_installed,
    )?;

    // Also copy to reftest.html in parent directory if output_dir is named "reftest"
    if output_dir
        .file_name()
        .map(|n| n == "reftest")
        .unwrap_or(false)
    {
        if let Some(parent) = output_dir.parent() {
            fs::copy(output_dir.join("index.html"), parent.join("reftest.html"))?;
        }
    }

    println!(
        "Reftest page generated at {} ({} tests found, not run)",
        output_dir.join("index.html").display(),
        test_count
    );

    Ok(())
}

/// Threshold for passing: 0.5% of total pixels (1920 * 1080 = 2,073,600)
pub const PASS_THRESHOLD_PIXELS: usize = (1920 * 1080) / 200;

/// Run a single reftest and generate HTML report
pub fn run_single_reftest(test_name: &str, config: RunRefTestsConfig) -> anyhow::Result<()> {
    let RunRefTestsConfig {
        test_dir,
        output_dir,
        output_filename,
        settings,
    } = config;

    fs::create_dir_all(&output_dir)?;
    let _ = fs::create_dir_all(output_dir.join("reftest_img"));

    let test_file = find_test_file_by_name(test_name, &test_dir)?;
    let chrome_path = get_chrome_path(&settings);
    let chrome_version = get_chrome_version(&chrome_path);
    let current_time = chrono::Local::now().format("%Y-%m-%d").to_string();
    let git_hash = get_git_hash();

    if chrome_version.contains("Unknown") {
        return Err(anyhow::anyhow!("Chrome not found"));
    }

    // Use unified pipeline
    let _ = pipeline::ReftestPipeline::write_hermetic_fontconfig(&output_dir);
    let mut pipe = pipeline::ReftestPipeline::new(
        &chrome_path,
        comparison_text_aa(&settings),
        &settings,
    )
    .map_err(|e| anyhow::anyhow!("Pipeline: {}", e))?;

    let chrome_img = output_dir
        .join("reftest_img")
        .join(format!("{}_chrome.webp", test_name));
    let azul_img = output_dir
        .join("reftest_img")
        .join(format!("{}_azul.webp", test_name));
    let chrome_layout_json = output_dir
        .join("reftest_img")
        .join(format!("{}_chrome_layout.json", test_name));

    let result = pipe
        .run_test(
            &test_file,
            &chrome_img,
            &azul_img,
            &chrome_layout_json,
            WIDTH,
            HEIGHT,
        )
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    let mut etr = EnhancedTestResult::from_debug_data(
        result.test_name,
        result.diff_pixels,
        result.passed,
        result.debug_data,
    );
    etr.set_azul_timing(&result.azul_timing);
    if let Some(ref ct) = result.chrome_timing {
        etr.set_chrome_timing(ct);
    }

    generate_enhanced_html_report(
        &output_dir.join(output_filename),
        &vec![etr],
        &chrome_version,
        &current_time,
        &git_hash,
        true,
    )?;

    Ok(())
}

/// Find a test file by name (tries .xht, .xhtml, .html extensions)
fn find_test_file_by_name(test_name: &str, test_dir: &Path) -> anyhow::Result<PathBuf> {
    for ext in &["xht", "xhtml", "html"] {
        for entry in walkdir::WalkDir::new(test_dir)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if path.is_file() {
                let file_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let file_ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
                if file_stem == test_name && file_ext == *ext {
                    return Ok(path.to_path_buf());
                }
            }
        }
    }
    Err(anyhow::anyhow!("Test file not found for: {}", test_name))
}

/// Runs a single reftest and prints all debug information to stdout.
/// Designed for headless inspection by an LLM.
pub fn run_single_reftest_headless(
    test_name: &str,
    test_dir: &Path,
    output_dir: &Path,
    settings: &ToolSettings,
) -> anyhow::Result<()> {
    fs::create_dir_all(output_dir)?;

    let test_file = test_dir.join(format!("{}.xht", test_name));
    if !test_file.exists() {
        let html_file = test_dir.join(format!("{}.html", test_name));
        if !html_file.exists() {
            return Err(anyhow::anyhow!(
                "Test file not found: {}",
                test_file.display()
            ));
        }
        // Use .html file
        return run_single_reftest_headless(test_name, test_dir, output_dir, settings);
    }

    let chrome_path = get_chrome_path(settings);
    if get_chrome_version(&chrome_path).contains("Unknown") {
        return Err(anyhow::anyhow!("Chrome not found. Set chrome env var."));
    }

    // Use unified pipeline (shared font cache + persistent CDP)
    let mut pipe =
        pipeline::ReftestPipeline::new(&chrome_path, settings.text_aa.into(), settings)
            .map_err(|e| anyhow::anyhow!("Pipeline init: {}", e))?;

    let chrome_img = output_dir.join(format!("{}_chrome.webp", test_name));
    let azul_img = output_dir.join(format!("{}_azul.webp", test_name));
    let chrome_layout_json = output_dir.join(format!("{}_chrome_layout.json", test_name));

    let result = pipe
        .run_test(
            &test_file,
            &chrome_img,
            &azul_img,
            &chrome_layout_json,
            WIDTH,
            HEIGHT,
        )
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    println!("\nHeadless reftest for '{}' complete.", test_name);
    println!("   Debug information has been printed to the console.");
    println!(
        "   Generated images can be found in: {}",
        output_dir.display()
    );

    Ok(())
}

pub fn find_test_files(dir: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    let mut test_files = Vec::new();

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();

        if path.is_file() && path.extension().is_some_and(|ext| ext == "xht") {
            test_files.push(path);
        }
    }

    Ok(test_files)
}

pub fn get_chrome_path(settings: &ToolSettings) -> String {
    // Check for environment variable override first
    if let Some(chrome_path) = &settings.chrome {
        if !chrome_path.is_empty() {
            return chrome_path.clone();
        }
    }

    // Check platform-specific default locations
    #[cfg(target_os = "macos")]
    {
        let default_path = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
        if Path::new(default_path).exists() {
            return default_path.to_string();
        }
    }

    #[cfg(target_os = "linux")]
    {
        // Common Linux Chrome paths
        for path in &[
            "/usr/bin/google-chrome",
            "/usr/bin/chromium-browser",
            "/usr/bin/chromium",
        ] {
            if Path::new(path).exists() {
                return path.to_string();
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        // Check Program Files locations
        let program_files = settings
            .program_files
            .clone()
            .unwrap_or_else(|| "C:\\Program Files".to_string());
        let x86_program_files = settings
            .program_files_x86
            .clone()
            .unwrap_or_else(|| "C:\\Program Files (x86)".to_string());

        let chrome_paths = [
            format!("{}\\Google\\Chrome\\Application\\chrome.exe", program_files),
            format!(
                "{}\\Google\\Chrome\\Application\\chrome.exe",
                x86_program_files
            ),
        ];

        for path in &chrome_paths {
            if Path::new(path).exists() {
                return path.to_string();
            }
        }
    }

    // Default to just "chrome" and let the system resolve it
    "chrome".to_string()
}

fn get_chrome_version(chrome_path: &str) -> String {
    match Command::new(chrome_path).arg("--version").output() {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }
        _ => "Unknown".to_string(),
    }
}

fn get_git_hash() -> String {
    // Try using git command first
    let git_result = Command::new("git").args(["rev-parse", "HEAD"]).output();
    if let Ok(output) = git_result {
        if output.status.success() {
            return String::from_utf8_lossy(&output.stdout)
                .trim()
                .to_string()
                .chars()
                .take(8)
                .collect();
        }
    }

    // Fall back to reading .git/HEAD
    if let Ok(head) = std::fs::read_to_string(".git/HEAD") {
        if head.starts_with("ref: ") {
            let ref_path = head.trim_start_matches("ref: ").trim();
            if let Ok(hash) = std::fs::read_to_string(format!(".git/{}", ref_path)) {
                return hash.trim().to_string().chars().take(8).collect();
            }
        }
    }

    "Unknown".to_string()
}

/// JavaScript to extract layout information from Chrome
const CHROME_LAYOUT_EXTRACTOR_JS: &str = include_str!("./chrome_layout_extractor.js");

pub fn generate_chrome_screenshot(
    chrome_path: &str,
    test_file: &Path,
    output_file: &Path,
    width: u32,
    height: u32,
) -> anyhow::Result<()> {
    let canonical_path = test_file.canonicalize()?;

    let status = Command::new(chrome_path)
        .arg("--headless")
        // A page taller than the window grows a scrollbar in the shot
        // otherwise — a 15px x full-height strip azul never paints
        // (16,200 diff px on grid-alignment-001, the whole margin).
        .arg("--hide-scrollbars")
        // Pin the RASTERISER, not just the engine version and the fonts.
        // Left to itself Chrome picks a text backend from what the machine
        // offers, so a box with a GPU draws LCD-subpixel glyphs while a bare
        // CI runner draws grayscale ones. Measured on cascade-specificity-001:
        // these two flags alone move 11,201 px — against a 10,368 px (0.5%)
        // threshold, with the CI-only failures landing at 10,439-14,613. That
        // is the whole "regression": the oracle rendered differently, and the
        // marginal text tests tipped over. Both flags must stay for the
        // recorded baseline to mean anything on another machine.
        .arg("--disable-gpu")
        .arg("--disable-lcd-text")
        .arg(format!("--screenshot={}", output_file.display()))
        .arg(format!("--window-size={},{}", width, height))
        .arg(format!("file://{}", canonical_path.display()))
        .status()?;

    if !status.success() {
        return Err(anyhow::anyhow!("Chrome exited with status {}", status));
    }

    Ok(())
}

/// Generate Chrome screenshot and extract layout debug information
pub fn generate_chrome_screenshot_with_debug(
    chrome_path: &str,
    test_file: &Path,
    output_file: &Path,
    layout_output_file: &Path,
    width: u32,
    height: u32,
    temp_dir: &Path,
) -> anyhow::Result<String> {
    let canonical_path = test_file.canonicalize()?;

    // First, take the screenshot
    let status = Command::new(chrome_path)
        .arg("--headless")
        .arg("--no-sandbox")
        .arg("--disable-dev-shm-usage")
        .arg("--disable-dbus")
        .arg("--disable-features=dbus")
        // A page taller than the window grows a scrollbar in the shot
        // otherwise — a 15px x full-height strip azul never paints
        // (16,200 diff px on grid-alignment-001, the whole margin).
        .arg("--hide-scrollbars")
        // Pin the RASTERISER, not just the engine version and the fonts.
        // Left to itself Chrome picks a text backend from what the machine
        // offers, so a box with a GPU draws LCD-subpixel glyphs while a bare
        // CI runner draws grayscale ones. Measured on cascade-specificity-001:
        // these two flags alone move 11,201 px — against a 10,368 px (0.5%)
        // threshold, with the CI-only failures landing at 10,439-14,613. That
        // is the whole "regression": the oracle rendered differently, and the
        // marginal text tests tipped over. Both flags must stay for the
        // recorded baseline to mean anything on another machine.
        .arg("--disable-gpu")
        .arg("--disable-lcd-text")
        .arg(format!("--screenshot={}", output_file.display()))
        .arg(format!("--window-size={},{}", width, height))
        .arg(format!("file://{}", canonical_path.display()))
        .status()?;

    if !status.success() {
        return Err(anyhow::anyhow!(
            "Chrome screenshot exited with status {}",
            status
        ));
    }

    // Extract layout information using dump-dom with inline script
    // The script must execute synchronously during HTML parsing
    let layout_json = generate_simple_layout_info(chrome_path, test_file, width, height, temp_dir)
        .unwrap_or_else(|e| format!("{{\"error\": \"Layout extraction failed: {}\"}}", e));

    // Save layout JSON to file
    fs::write(layout_output_file, &layout_json)?;

    Ok(layout_json)
}

/// A page for Chrome in the folder for temporary files, which is removed when the value is dropped.
///
/// The folder can be that of all accounts of the computer (`/tmp`). So the name is a random one that was not there before: with a known
/// name another account could put its own page there, or a link to a file of ours that is then overwritten.
pub(crate) fn scratch_page(folder: &Path, html: &str) -> std::io::Result<tempfile::NamedTempFile> {
    let page = tempfile::Builder::new().prefix("azul-doc-").suffix(".html").tempfile_in(folder)?;
    fs::write(page.path(), html)?;
    Ok(page)
}

/// Layout extraction using Chrome's dump-dom with inline script
fn generate_simple_layout_info(
    chrome_path: &str,
    test_file: &Path,
    width: u32,
    height: u32,
    temp_dir: &Path,
) -> anyhow::Result<String> {
    // Use a script that runs synchronously and stores result in DOM
    // The key is to NOT use any async operations
    let simple_script = r#"(function() {
    var result = { 
        timestamp: new Date().toISOString(),
        viewport: { width: window.innerWidth, height: window.innerHeight },
        elements: [] 
    };
    var els = document.querySelectorAll('body, body *');
    for (var i = 0; i < els.length; i++) {
        var el = els[i];
        if (el.tagName === 'SCRIPT' || el.tagName === 'STYLE' || el.tagName === 'PRE' && el.id === 'azul-layout-data') continue;
        var rect = el.getBoundingClientRect();
        var cs = window.getComputedStyle(el);
        result.elements.push({
            i: i,
            tag: el.tagName.toLowerCase(),
            id: el.id || null,
            cls: el.className || null,
            bounds: { x: Math.round(rect.x), y: Math.round(rect.y), w: Math.round(rect.width), h: Math.round(rect.height) },
            margin: { t: parseFloat(cs.marginTop)||0, r: parseFloat(cs.marginRight)||0, b: parseFloat(cs.marginBottom)||0, l: parseFloat(cs.marginLeft)||0 },
            padding: { t: parseFloat(cs.paddingTop)||0, r: parseFloat(cs.paddingRight)||0, b: parseFloat(cs.paddingBottom)||0, l: parseFloat(cs.paddingLeft)||0 },
            border: { t: parseFloat(cs.borderTopWidth)||0, r: parseFloat(cs.borderRightWidth)||0, b: parseFloat(cs.borderBottomWidth)||0, l: parseFloat(cs.borderLeftWidth)||0 },
            display: cs.display,
            position: cs.position,
            float: cs.cssFloat || cs.float || 'none',
            clear: cs.clear
        });
    }
    return JSON.stringify(result, null, 2);
})()"#;

    // Create temp HTML with the script embedded
    let original_content = fs::read_to_string(test_file)?;

    // Inject script that writes to a pre element SYNCHRONOUSLY
    let extraction_html = if original_content.contains("</body>") {
        original_content.replace(
            "</body>",
            &format!(
                r#"<pre id="azul-layout-data" style="display:none"></pre>
<script>document.getElementById('azul-layout-data').textContent = {};</script>
</body>"#,
                simple_script
            ),
        )
    } else {
        format!(
            r#"<!DOCTYPE html><html><head></head><body>
{}
<pre id="azul-layout-data" style="display:none"></pre>
<script>document.getElementById('azul-layout-data').textContent = {};</script>
</body></html>"#,
            original_content, simple_script
        )
    };

    // removed at the end of this function
    let temp_html = scratch_page(temp_dir, &extraction_html)?;

    // Use dump-dom - the script runs synchronously during parsing
    let output = Command::new(chrome_path)
        .arg("--headless")
        .arg("--no-sandbox")
        .arg("--disable-dev-shm-usage")
        .arg("--disable-dbus")
        .arg("--disable-features=dbus")
        .arg("--hide-scrollbars")
        .arg("--disable-gpu")
        .arg("--dump-dom")
        .arg(format!("--window-size={},{}", width, height))
        .arg(format!("file://{}", temp_html.path().display()))
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow::anyhow!("Chrome dump-dom failed: {}", stderr));
    }

    let dom_output = String::from_utf8_lossy(&output.stdout);

    // Extract from pre element
    if let Some(start) = dom_output.find("<pre id=\"azul-layout-data\"") {
        if let Some(content_start) = dom_output[start..].find('>') {
            let after_tag = &dom_output[start + content_start + 1..];
            if let Some(end) = after_tag.find("</pre>") {
                let json_content = &after_tag[..end];
                let decoded = html_decode(json_content);
                if decoded.starts_with('{') && decoded.ends_with('}') {
                    return Ok(decoded);
                } else {
                    return Ok(format!(
                        "{{\"error\": \"Invalid JSON\", \"content\": {:?}}}",
                        decoded.chars().take(200).collect::<String>()
                    ));
                }
            }
        }
    }

    Ok(format!(
        "{{\"error\": \"Could not find layout data element\", \"dom_len\": {}}}",
        dom_output.len()
    ))
}

/// Decode basic HTML entities
fn html_decode(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

#[derive(Debug, Copy, Clone)]
pub struct Options {
    /// matching threshold (0 to 1); smaller is more sensitive
    pub threshold: f64,
    /// whether to skip anti-aliasing detection
    pub include_aa: bool,
    /// opacity of original image in diff output
    pub alpha: f64,
    /// color of anti-aliased pixels in diff output
    pub aa_color: [u8; 4],
    /// color of different pixels in diff output
    pub diff_color: [u8; 4],
    /// whether to detect dark on light differences between img1 and img2 and set an alternative
    /// color to differentiate between the two
    pub diff_color_alt: Option<[u8; 4]>,
    /// draw the diff over a transparent background (a mask)
    pub diff_mask: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            threshold: 0.1,
            include_aa: false,
            alpha: 0.1,
            aa_color: [255, 255, 0, 255],
            diff_color: [255, 0, 0, 255],
            diff_color_alt: None,
            diff_mask: false,
        }
    }
}

/// Helper function to determine if two pixels are similar enough (for anti-aliasing)
/// Pin the azul renders of the COMPARISON pipeline to the legacy
/// sRGB-space LCD blend. Chrome headless rasterizes grayscale with a
/// ClearType-era tone curve; azul's production default is colorimetric
/// (linear-light per-stripe, agg `PixfmtRgba32LcdLinear`), which is
/// deliberately NOT the same tone — dark-on-light sits lighter and
/// stripe colors are physical rather than code-space. Comparing that
/// against Chrome burns the entire pixel budget of text-dense pages on
/// a rendering-philosophy difference and hides real layout signal, so
/// the reftest pipeline compares like with like (same rationale as the
/// hermetic font pinning). The colorimetric path is verified by unit
/// tests in agg-rust-azul.
///
/// The pin is a VALUE now: it used to be `set_var("AZ_TEXT_AA", "legacy")` on the tool's own
/// process, which the engine's glyph cache then read back. The mode is the legacy blend and the
/// rest (`AZ_LCD_*`) is whatever the tool was started with (`ToolSettings::text_aa`); the
/// reftest pipeline hands the result to the glyph cache it renders with.
fn comparison_text_aa(settings: &ToolSettings) -> azul_layout::cpurender::TextAaSettings {
    // Aliased, to match the `antialias=false` pinned onto Chrome in
    // `write_hermetic_fontconfig`. Comparing ANTIALIASED text across two
    // rasterisers is not possible at this threshold — the two disagree about AA
    // mode, coverage curve and hinting to the tune of ~11,200 px on a text-heavy
    // page, against a 10,368 px budget, while looking identical. Thresholded
    // coverage is a question both engines answer the same way, so the diff that
    // survives is layout.
    //
    // This is a TEST-ONLY setting. Shipping aliased text would be a visible
    // regression; see `TextAa::None`.
    // Grayscale on BOTH sides. The fontconfig pins Chrome to `rgba=none`
    // (grayscale AA), so azul must not be on the LCD subpixel path or every
    // glyph edge is compared colour-fringed against un-fringed.
    //
    // This pairing had never actually been tested before: the hermetic
    // fontconfig was exported under a RELATIVE path, which fontconfig resolves
    // against /etc/fonts rather than the cwd, so Chrome silently used each
    // machine's system settings and no pin here reached it (see
    // `write_hermetic_fontconfig`).
    azul_core::resources::TextAntialiasing {
        mode: azul_core::resources::TextAntialiasMode::LcdLegacy,
        ..settings.text_aa
    }
    .into()
}

pub fn pixels_similar(p1: &image::Rgba<u8>, p2: &image::Rgba<u8>, threshold: f64) -> bool {
    // Skip fully transparent pixels
    if p1[3] == 0 && p2[3] == 0 {
        return true;
    }

    // Calculate color distance, accounting for alpha
    let delta_squared = (0..3)
        .map(|i| {
            let d = (p1[i] as f64 / 255.0) - (p2[i] as f64 / 255.0);
            d * d
        })
        .sum::<f64>();

    // Calculate alpha distance
    let alpha_delta = ((p1[3] as f64 / 255.0) - (p2[3] as f64 / 255.0)).abs();

    // Return true if both color and alpha differences are within threshold
    delta_squared < threshold * threshold && alpha_delta < threshold
}

pub fn compare_images(chrome_img_path: &Path, azul_img_path: &Path) -> anyhow::Result<usize> {
    println!(
        "  Comparing images: {} vs {}",
        chrome_img_path.display(),
        azul_img_path.display()
    );

    // Load images
    let chrome_img = image::open(chrome_img_path)?;
    let azul_img = image::open(azul_img_path)?;

    // Convert images to RGBA8 for pixel-by-pixel comparison
    let chrome_rgba = chrome_img.to_rgba8();
    let azul_rgba = azul_img.to_rgba8();

    // Check dimensions
    if chrome_rgba.dimensions() != azul_rgba.dimensions() {
        return Err(anyhow::anyhow!(
            "Image dimensions don't match: {:?} vs {:?}",
            chrome_rgba.dimensions(),
            azul_rgba.dimensions()
        ));
    }

    let (width, height) = chrome_rgba.dimensions();
    let mut diff_count = 0;

    // Per-pixel comparison with a 1px-neighborhood allowance (the standard
    // cross-engine reftest "fuzzy" match, cf. WPT fuzzy annotations): two
    // different rasterizers (azul's agg vs Chrome's skia) place glyph edge
    // coverage up to half a pixel apart, so a strict per-pixel comparison
    // has a diff FLOOR of tens of thousands of pixels on text-heavy pages
    // no matter how correct the layout is. A pixel only counts as different
    // if, IN BOTH DIRECTIONS, no pixel within a 1px radius of the same
    // position in the other image is within tolerance — sub-pixel AA noise
    // vanishes while >1px layout shifts, missing borders and wrong colors
    // still count in full.
    let neighborhood_match = |img: &image::RgbaImage, x: u32, y: u32, pixel: &image::Rgba<u8>| {
        let x0 = x.saturating_sub(1);
        let y0 = y.saturating_sub(1);
        for ny in y0..=(y + 1).min(height - 1) {
            for nx in x0..=(x + 1).min(width - 1) {
                if pixels_similar(pixel, img.get_pixel(nx, ny), 0.1) {
                    return true;
                }
            }
        }
        false
    };

    for y in 0..height {
        for x in 0..width {
            let chrome_pixel = chrome_rgba.get_pixel(x, y);
            let azul_pixel = azul_rgba.get_pixel(x, y);

            if pixels_similar(chrome_pixel, azul_pixel, 0.1) {
                continue;
            }
            if !neighborhood_match(&azul_rgba, x, y, chrome_pixel)
                || !neighborhood_match(&chrome_rgba, x, y, azul_pixel)
            {
                diff_count += 1;
            }
        }
    }

    Ok(diff_count)
}

fn generate_json_results(
    output_dir: &Path,
    results: &[EnhancedTestResult],
    passed_tests: usize,
) -> anyhow::Result<()> {
    let json_path = output_dir.join("results.json");
    let mut file = File::create(&json_path)?;

    let test_results = TestResults {
        tests: results.to_vec(),
        total_tests: results.len(),
        passed_tests,
    };

    let json = serde_json::to_string_pretty(&test_results)?;
    file.write_all(json.as_bytes())?;

    println!("JSON results saved to {}", json_path.display());

    Ok(())
}

/// Metadata extracted from a test file
#[derive(Debug, Clone, Default)]
pub struct TestMetadata {
    pub title: String,
    pub assert_content: String,
    pub help_link: String,
    pub flags: String,
    pub author: String,
}

/// Enhanced XML parser that extracts metadata from test files
pub struct EnhancedXmlParser;

impl EnhancedXmlParser {
    /// Parse an XHTML file and extract both the DOM and metadata
    pub fn parse_test_file(
        file_path: &Path,
    ) -> Result<(DomXml, TestMetadata, Vec<XmlNodeChild>), String> {
        // Read file content
        let xml_content = match fs::read_to_string(file_path) {
            Ok(content) => content,
            Err(e) => return Err(format!("Error reading file: {}", e)),
        };

        // Parse XML
        let parsed_xml = match parse_xml_string(&xml_content) {
            Ok(nodes) => nodes,
            Err(e) => return Err(format!("XML parse error: {}", e)),
        };

        // Extract metadata
        let metadata = Self::extract_metadata(&parsed_xml);

        // Parse to DOM
        let dom = domxml_from_str(&xml_content, &ComponentMap::with_builtin());

        Ok((dom, metadata, parsed_xml))
    }

    /// Extract metadata from parsed XML nodes
    pub fn extract_metadata(nodes: &[XmlNodeChild]) -> TestMetadata {
        let mut metadata = TestMetadata::default();

        // Find the <html> node
        if let Ok(html_node) = get_html_node(nodes) {
            // Look for <head> node
            for child in html_node.children.as_ref() {
                let elem = match child {
                    XmlNodeChild::Element(e) => e,
                    XmlNodeChild::Text(_) => continue,
                };
                if elem.node_type.as_str().to_lowercase() == "head" {
                    Self::extract_head_metadata(elem, &mut metadata);
                }
            }
        }

        metadata
    }

    /// Extract metadata from the <head> node
    fn extract_head_metadata(head_node: &XmlNode, metadata: &mut TestMetadata) {
        for child in head_node.children.as_ref() {
            let elem = match child {
                XmlNodeChild::Element(e) => e,
                XmlNodeChild::Text(_) => continue, // Skip text nodes
            };

            match elem.node_type.as_str().to_lowercase().as_str() {
                "title" => {
                    // Get text from children
                    for title_child in elem.children.as_ref() {
                        if let XmlNodeChild::Text(text) = title_child {
                            metadata.title = text.as_str().to_string();
                            break;
                        }
                    }
                }
                "meta" => {
                    // Handle meta tags
                    let name = Self::get_attribute_value(&elem.attributes, "name");
                    let content = Self::get_attribute_value(&elem.attributes, "content");

                    if let (Some(name), Some(content)) = (name, content) {
                        match name.as_str() {
                            "assert" => metadata.assert_content = content,
                            "flags" => metadata.flags = content,
                            _ => {} // Ignore other meta tags
                        }
                    }
                }
                "link" => {
                    // Handle link tags
                    let rel = Self::get_attribute_value(&elem.attributes, "rel");

                    if let Some(rel) = rel {
                        match rel.as_str() {
                            "help" => {
                                if let Some(href) =
                                    Self::get_attribute_value(&elem.attributes, "href")
                                {
                                    metadata.help_link = href;
                                }
                            }
                            "author" => {
                                if let Some(title) =
                                    Self::get_attribute_value(&elem.attributes, "title")
                                {
                                    metadata.author = title;
                                }
                            }
                            _ => {} // Ignore other link types
                        }
                    }
                }
                _ => {} // Ignore other head elements
            }
        }
    }

    /// Get attribute value by name from attributes list
    fn get_attribute_value(attributes: &StringPairVec, name: &str) -> Option<String> {
        for attr in attributes.as_ref() {
            if attr.key.as_str() == name {
                return Some(attr.value.as_str().to_string());
            }
        }
        None
    }

    /// Format XML node for debugging display
    pub fn format_xml_for_display(node: &XmlNode, indent: usize) -> String {
        let indent_str = " ".repeat(indent);
        let mut output = format!("{}{}:\n", indent_str, node.node_type.as_str());

        // Add attributes
        if !node.attributes.is_empty() {
            output.push_str(&format!("{}  Attributes:\n", indent_str));
            for attr in node.attributes.as_ref() {
                output.push_str(&format!(
                    "{}    {} = \"{}\"\n",
                    indent_str,
                    attr.key.as_str(),
                    attr.value.as_str()
                ));
            }
        }

        // Add children (can be text or element nodes)
        if !node.children.is_empty() {
            output.push_str(&format!("{}  Children:\n", indent_str));
            for child in node.children.as_ref() {
                match child {
                    XmlNodeChild::Text(text) => {
                        let trimmed = text.as_str().trim();
                        if !trimmed.is_empty() {
                            output.push_str(&format!("{}    Text: \"{}\"\n", indent_str, trimmed));
                        }
                    }
                    XmlNodeChild::Element(elem) => {
                        output.push_str(&Self::format_xml_for_display(elem, indent + 4));
                    }
                }
            }
        }

        output
    }
}

/// CSS Warning types
#[derive(Debug, Clone)]
pub enum CssWarningType {
    /// Parse error
    ParseError(CssParseWarnMsgOwned),
    /// Property not supported
    UnsupportedProperty(String),
    /// Value out of range
    ValueOutOfRange(String, String),
    /// Unknown selector
    UnknownSelector(String),
    /// Potentially invalid rule
    InvalidRule(String),
}

impl std::fmt::Display for CssWarningType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CssWarningType::ParseError(err) => write!(
                f,
                "Parse error at {:?}..{:?}: {}",
                err.location.start,
                err.location.end,
                err.warning.to_shared()
            ),
            CssWarningType::UnsupportedProperty(prop) => {
                write!(f, "Unsupported property: {}", prop)
            }
            CssWarningType::ValueOutOfRange(prop, val) => {
                write!(f, "Value out of range for {}: {}", prop, val)
            }
            CssWarningType::UnknownSelector(sel) => write!(f, "Unknown selector: {}", sel),
            CssWarningType::InvalidRule(rule) => write!(f, "Potentially invalid rule: {}", rule),
        }
    }
}

/// Collects CSS warnings during parsing and validation
pub struct CssWarningCollector {
    pub warnings: Vec<CssWarningType>,
}

impl Default for CssWarningCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl CssWarningCollector {
    /// Create a new CSS warning collector
    pub fn new() -> Self {
        Self {
            warnings: Vec::new(),
        }
    }

    /// Parse CSS and collect warnings
    pub fn parse_css(&mut self, css_text: &str) -> Css {
        // Parse CSS and get warnings
        let (css, warnings) = Css::from_string_with_warnings(css_text.to_string().into());

        // Check for parse errors
        for w in warnings {
            self.warnings.push(CssWarningType::ParseError(w));
        }

        // Validate the CSS properties
        self.validate_css(&css);

        // Get the parsed CSS
        css
    }

    /// Validate CSS properties and collect warnings
    fn validate_css(&mut self, css: &Css) {
        for rule in css.rules.as_ref() {
            // Check selector validity
            self.validate_selector(&rule.path.to_string());

            // Check property validity
            for decl in rule.declarations.as_ref() {
                match decl {
                    CssDeclaration::Static(prop) => {
                        self.validate_property(prop);
                    }
                    CssDeclaration::Dynamic(dynamic) => {
                        self.validate_property(&dynamic.default_value);
                    }
                    // A definition is typed only where a `var()` reads it.
                    CssDeclaration::CustomProperty(_) => {}
                }
            }
        }
    }

    /// Validate a CSS selector
    fn validate_selector(&mut self, selector: &str) {
        // Check for potential selector issues
        if selector.contains(">>") {
            self.warnings.push(CssWarningType::UnknownSelector(format!(
                "Non-standard selector syntax: {}",
                selector
            )));
        }

        // Check for potentially unsupported pseudo-selectors
        let problematic_pseudos = [":has(", ":is(", ":where(", "::part(", "::slotted("];
        for pseudo in problematic_pseudos {
            if selector.contains(pseudo) {
                self.warnings.push(CssWarningType::UnknownSelector(format!(
                    "Potentially unsupported pseudo-selector: {}",
                    pseudo
                )));
            }
        }
    }

    /// Validate a CSS property
    fn validate_property(&mut self, property: &CssProperty) {
        // Example validations - add more as needed
        match property {
            CssProperty::Display(val) => {
                // Check for display values
                if val.is_none() {
                    self.warnings.push(CssWarningType::ValueOutOfRange(
                        "display".to_string(),
                        format!("{:?}", val),
                    ));
                }
            }
            CssProperty::MarginLeft(val) => {
                // Check for negative margins that might cause issues
                if let Some(margin) = val.get_property() {
                    if margin.inner.number.get().is_sign_negative() {
                        self.warnings.push(CssWarningType::ValueOutOfRange(
                            format!("{:?}", property),
                            format!("{:?}", margin),
                        ));
                    }
                }
            }
            CssProperty::MarginRight(val) => {
                // Check for negative margins that might cause issues
                if let Some(margin) = val.get_property() {
                    if margin.inner.number.get().is_sign_negative() {
                        self.warnings.push(CssWarningType::ValueOutOfRange(
                            format!("{:?}", property),
                            format!("{:?}", margin),
                        ));
                    }
                }
            }
            CssProperty::MarginTop(val) => {
                // Check for negative margins that might cause issues
                if let Some(margin) = val.get_property() {
                    if margin.inner.number.get().is_sign_negative() {
                        self.warnings.push(CssWarningType::ValueOutOfRange(
                            format!("{:?}", property),
                            format!("{:?}", margin),
                        ));
                    }
                }
            }
            CssProperty::MarginBottom(val) => {
                // Check for negative margins that might cause issues
                if let Some(margin) = val.get_property() {
                    if margin.inner.number.get().is_sign_negative() {
                        self.warnings.push(CssWarningType::ValueOutOfRange(
                            format!("{:?}", property),
                            format!("{:?}", margin),
                        ));
                    }
                }
            }
            // Add more property validations as needed
            _ => {}
        }
    }

    /// Format the warnings as a string for display
    pub fn format_warnings(&self) -> String {
        use std::fmt::Write;
        if self.warnings.is_empty() {
            return "No CSS warnings detected.".to_string();
        }

        let mut output = String::new();
        writeln!(output, "CSS Warnings ({})", self.warnings.len()).unwrap();
        writeln!(output, "===================").unwrap();

        for (i, warning) in self.warnings.iter().enumerate() {
            writeln!(output, "{}. {}", i + 1, warning).unwrap();
        }

        output
    }

    /// Check if there are any warnings
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    /// Return the number of warnings
    pub fn warning_count(&self) -> usize {
        self.warnings.len()
    }
}

/// Simple struct for capturing CSS statistics
pub struct CssStats {
    pub rule_count: usize,
    pub declaration_count: usize,
    pub selectors: Vec<String>,
    pub properties: Vec<String>,
}

impl CssStats {
    /// Analyze CSS and return statistics
    pub fn analyze(css: &Css) -> Self {
        let mut stats = Self {
            rule_count: 0,
            declaration_count: 0,
            selectors: Vec::new(),
            properties: Vec::new(),
        };

        for rule in css.rules.as_ref() {
            stats.rule_count += 1;
            stats.selectors.push(rule.path.to_string());

            for decl in rule.declarations.as_ref() {
                stats.declaration_count += 1;
                match decl {
                    CssDeclaration::Static(prop) => {
                        stats.properties.push(format!("{:?}", prop));
                    }
                    CssDeclaration::Dynamic(dynamic) => {
                        stats
                            .properties
                            .push(format!("{:?}", dynamic.default_value));
                    }
                    CssDeclaration::CustomProperty(custom) => {
                        stats
                            .properties
                            .push(format!("--{}: {}", custom.name, custom.value));
                    }
                }
            }
        }

        stats
    }

    /// Format CSS statistics as a string
    pub fn format(&self) -> String {
        use std::fmt::Write;
        let mut output = String::new();

        writeln!(output, "CSS Statistics").unwrap();
        writeln!(output, "==============").unwrap();
        writeln!(output, "Rules: {}", self.rule_count).unwrap();
        writeln!(output, "Declarations: {}", self.declaration_count).unwrap();

        if !self.selectors.is_empty() {
            writeln!(output, "\nSelectors:").unwrap();
            for (i, sel) in self.selectors.iter().enumerate() {
                if i < 10 {
                    // Limit number of selectors shown
                    writeln!(output, "- {}", sel).unwrap();
                }
            }

            if self.selectors.len() > 10 {
                writeln!(output, "... ({} more)", self.selectors.len() - 10).unwrap();
            }
        }

        // Count property types
        let mut property_types = std::collections::BTreeMap::new();
        for prop in &self.properties {
            let property_type = if let Some(idx) = prop.find('(') {
                &prop[0..idx]
            } else {
                prop
            };

            *property_types.entry(property_type.to_string()).or_insert(0) += 1;
        }

        writeln!(output, "\nProperty Types:").unwrap();
        let mut sorted_types: Vec<_> = property_types.iter().collect();
        sorted_types.sort_by(|a, b| b.1.cmp(a.1));

        for (prop_type, count) in sorted_types {
            writeln!(output, "- {}: {}", prop_type, count).unwrap();
        }

        output
    }
}

/// Contains all debug information for a test
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct DebugData {
    // Metadata extracted from the test file
    pub title: String,
    pub assert_content: String,
    pub help_link: String,
    pub flags: String,
    pub author: String,

    pub xhtml_source: String,

    // CSS parsing
    pub css_warnings: String,
    pub css_stats: String,

    // XML and DOM structure
    pub parsed_xml: String,
    pub styled_dom: String,

    // Layout information
    pub solved_layout: String,
    pub layout_stats: String,

    // Display list information
    pub display_list: String,

    // Chrome computed layout (via CDP, if available)
    pub chrome_layout: String,

    // Rendering information
    pub xml_formatting_time_us: u64,
    pub layout_time_us: u64,
    pub render_time_us: u64,
    pub render_warnings: Vec<String>,
}

impl DebugData {
    /// Create a new debug data collector
    pub fn new(xhtml_source: String) -> DebugData {
        let mut m = DebugData::default();
        m.xhtml_source = xhtml_source;
        m
    }

    /// Format the entire debug data as a string
    pub fn format(&self) -> String {
        use std::fmt::Write;

        let mut output = String::new();

        // Metadata section
        writeln!(output, "# Test Metadata").unwrap();
        writeln!(output, "Title: {}", self.title).unwrap();
        if !self.assert_content.is_empty() {
            writeln!(output, "Assert: {}", self.assert_content).unwrap();
        }
        if !self.help_link.is_empty() {
            writeln!(output, "Spec Link: {}", self.help_link).unwrap();
        }
        if !self.author.is_empty() {
            writeln!(output, "Author: {}", self.author).unwrap();
        }
        if !self.flags.is_empty() {
            writeln!(output, "Flags: {}", self.flags).unwrap();
        }

        // Add all other sections with appropriate headers
        self.add_section(&mut output, "CSS Warnings", &self.css_warnings);
        self.add_section(&mut output, "CSS Statistics", &self.css_stats);
        self.add_section(&mut output, "Parsed XML", &self.parsed_xml);
        self.add_section(&mut output, "Styled DOM", &self.styled_dom);
        self.add_section(&mut output, "Solved Layout (Azul)", &self.solved_layout);
        self.add_section(&mut output, "Layout Statistics", &self.layout_stats);
        self.add_section(&mut output, "Display List (Azul)", &self.display_list);

        // Rendering information
        writeln!(output, "\n# Rendering Information").unwrap();
        writeln!(
            output,
            "XML formatting time: {} ms",
            self.xml_formatting_time_us
        )
        .unwrap();
        writeln!(output, "Layout time: {} µs", self.layout_time_us).unwrap();
        writeln!(output, "Render time: {} µs", self.render_time_us).unwrap();

        if !self.render_warnings.is_empty() {
            writeln!(output, "\n## Layout Debug Trace").unwrap();
            writeln!(
                output,
                "The following trace shows the code path taken during layout calculation:"
            )
            .unwrap();
            for (i, warning) in self.render_warnings.iter().enumerate() {
                writeln!(output, "{}. {}", i + 1, warning).unwrap();
            }
        }

        // Chrome layout data (if available)
        if !self.chrome_layout.is_empty() && self.chrome_layout != "{}" {
            writeln!(output, "\n# Chrome Layout Data").unwrap();
            writeln!(
                output,
                "The following JSON contains Chrome's computed layout for comparison:"
            )
            .unwrap();
            // Try to pretty-print if it's valid JSON
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&self.chrome_layout) {
                if let Ok(pretty) = serde_json::to_string_pretty(&parsed) {
                    writeln!(output, "{}", pretty).unwrap();
                } else {
                    writeln!(output, "{}", self.chrome_layout).unwrap();
                }
            } else {
                writeln!(output, "{}", self.chrome_layout).unwrap();
            }
        }

        output
    }

    /// Add a section to the output if it's not empty
    fn add_section(&self, output: &mut String, title: &str, content: &str) {
        use std::fmt::Write;
        if !content.is_empty() {
            writeln!(output, "\n# {}", title).unwrap();
            writeln!(output, "{}", content).unwrap();
        }
    }
}

/// Debug data collector for the reftest runner
pub fn format_display_list_for_debug_solver3(display_list: &azul_layout::DisplayList3) -> String {
    use std::fmt::Write;
    let mut output = String::new();

    writeln!(output, "Display List (solver3)").unwrap();
    writeln!(output, "=============").unwrap();
    writeln!(output, "Items: {}", display_list.items.len()).unwrap();

    for (idx, item) in display_list.items.iter().enumerate() {
        writeln!(output, "  [{}] {:?}", idx, item).unwrap();
    }

    output
}

// Old solver2 display list formatting functions removed
// (CachedDisplayList, DisplayListMsg, DisplayListFrame no longer exist)

/// Enhanced test result with debug data
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnhancedTestResult {
    // Basic test info
    pub test_name: String,
    pub diff_count: usize,
    pub passed: bool,

    // Metadata from test file
    pub title: String,
    pub assert_content: String,
    pub help_link: String,
    pub flags: String,
    pub author: String,

    // Debug info
    pub xhtml_source: String,
    pub css_warnings: String,
    pub parsed_xml: String,
    pub styled_dom: String,
    pub solved_layout: String,
    pub display_list: String,

    // Chrome computed layout (via CDP, if available)
    pub chrome_layout: String,

    // Azul timing (microseconds for precision)
    pub azul_parse_us: f64,
    pub azul_layout_us: f64,
    pub azul_render_us: f64,
    pub azul_save_us: f64,
    pub azul_total_us: f64,
    pub render_warnings: Vec<String>,

    // Chrome timing (microseconds from CDP)
    pub chrome_style_us: f64,
    pub chrome_layout_us: f64,
    pub chrome_fcp_us: f64,
    pub chrome_total_us: f64,
}

impl EnhancedTestResult {
    /// Create a new enhanced test result from test name
    pub fn new(test_name: String, xhtml_source: String) -> Self {
        Self {
            test_name,
            xhtml_source,
            diff_count: 0,
            passed: false,
            title: String::new(),
            assert_content: String::new(),
            help_link: String::new(),
            flags: String::new(),
            author: String::new(),
            css_warnings: String::new(),
            parsed_xml: String::new(),
            styled_dom: String::new(),
            solved_layout: String::new(),
            display_list: String::new(),
            chrome_layout: String::new(),
            render_warnings: Vec::new(),
            azul_parse_us: 0.0,
            azul_layout_us: 0.0,
            azul_render_us: 0.0,
            azul_save_us: 0.0,
            azul_total_us: 0.0,
            chrome_style_us: 0.0,
            chrome_layout_us: 0.0,
            chrome_fcp_us: 0.0,
            chrome_total_us: 0.0,
        }
    }

    /// Create an enhanced test result from debug data
    pub fn from_debug_data(
        test_name: String,
        diff_count: usize,
        passed: bool,
        debug_data: DebugData,
    ) -> Self {
        Self {
            test_name,
            diff_count,
            passed,
            title: debug_data.title,
            assert_content: debug_data.assert_content,
            help_link: debug_data.help_link,
            flags: debug_data.flags,
            author: debug_data.author,
            render_warnings: debug_data.render_warnings,
            css_warnings: debug_data.css_warnings,
            xhtml_source: debug_data.xhtml_source,
            parsed_xml: debug_data.parsed_xml,
            styled_dom: debug_data.styled_dom,
            solved_layout: debug_data.solved_layout,
            display_list: debug_data.display_list,
            chrome_layout: debug_data.chrome_layout,
            azul_parse_us: debug_data.xml_formatting_time_us as f64,
            azul_layout_us: debug_data.layout_time_us as f64,
            azul_render_us: debug_data.render_time_us as f64,
            azul_save_us: 0.0,
            azul_total_us: 0.0,
            chrome_style_us: 0.0,
            chrome_layout_us: 0.0,
            chrome_fcp_us: 0.0,
            chrome_total_us: 0.0,
        }
    }

    /// Set Chrome timing from CDP performance metrics.
    pub fn set_chrome_timing(&mut self, timing: &autodebug::cdp::ChromePerformanceTiming) {
        self.chrome_style_us = timing.recalc_style_us;
        self.chrome_layout_us = timing.layout_us;
        self.chrome_fcp_us = timing.first_contentful_paint_us;
        self.chrome_total_us = timing.load_event_us;
    }

    /// Set Azul timing from pipeline measurement.
    pub fn set_azul_timing(&mut self, timing: &pipeline::AzulTiming) {
        self.azul_parse_us = timing.parse_us;
        self.azul_layout_us = timing.layout_us;
        self.azul_render_us = timing.render_us;
        self.azul_save_us = timing.save_us;
        self.azul_total_us = timing.total_us;
    }
}

// Generate enhanced HTML report
fn generate_enhanced_html_report(
    report_path: &Path,
    results: &[EnhancedTestResult],
    chrome_version: &str,
    current_time: &str,
    git_hash: &str,
    is_chrome_installed: bool,
) -> anyhow::Result<()> {
    let mut file = File::create(report_path)?;

    // Read the HTML template
    let html_template = include_str!("./report_template.html");

    // Add header information
    let chrome_class = if is_chrome_installed {
        "success"
    } else {
        "error"
    };

    // Replace placeholders with actual data. The strip and the footer come
    // from the generator - this template used to carry its own copy of both,
    // which is how it kept an older nav and an older footer than the rest of
    // the site.
    let html_content = html_template
        .replace("<!-- NAV -->", &crate::docgen::azlin_nav("reftests"))
        .replace("<!-- FOOTER -->", &crate::docgen::azlin_footer())
        .replace("CURRENT_TIME", current_time)
        .replace("CHROME_CLASS", chrome_class)
        .replace("CHROME_VERSION", &chrome_version.replace("Google ", ""))
        .replace("GIT_HASH", git_hash)
        .replace(
            "{TEST_DATA_BASE64}",
            &base64::prelude::BASE64_STANDARD
                .encode(serde_json::to_string(&results).unwrap_or_default()),
        );

    // Write HTML to file
    file.write_all(html_content.as_bytes())?;

    println!(
        "Enhanced HTML report generated at {}",
        report_path.display()
    );

    Ok(())
}

/// Helper function to extract CSS from an XHTML file
fn extract_css_from_xml(xml_content: &str) -> anyhow::Result<String> {
    let mut css = String::new();

    // Simple string-based extraction for efficiency
    if let Some(style_start) = xml_content.find("<style type=\"text/css\">") {
        if let Some(style_end) = xml_content[style_start..].find("</style>") {
            css = xml_content[style_start + 23..style_start + style_end]
                .trim()
                .to_string();
        }
    }

    Ok(css)
}

#[cfg(test)]
#[path = "scratch_page_test.rs"]
mod scratch_page_test;
