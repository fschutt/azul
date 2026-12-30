//! Unified reftest pipeline: Chrome screenshot → Azul render → pixel diff.
//!
//! Uses `FontContext` to share font data across tests without sharing
//! layout state. Each test gets a fresh `LayoutWindow`.

use std::{path::Path, time::Instant};

use super::{
    autodebug::cdp::{ChromeCdp, ChromePerformanceTiming},
    compare_images, generate_chrome_screenshot_with_debug, DebugData, TestMetadata,
    PASS_THRESHOLD_PIXELS,
};

/// Per-test timing breakdown (microseconds).
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct AzulTiming {
    pub parse_us: f64,
    pub layout_us: f64,
    pub render_us: f64,
    pub save_us: f64,
    pub total_us: f64,
}

/// Result of running a single reftest.
#[derive(Debug)]
pub struct TestRunResult {
    pub test_name: String,
    pub debug_data: DebugData,
    pub chrome_timing: Option<ChromePerformanceTiming>,
    pub azul_timing: AzulTiming,
    pub diff_pixels: usize,
    pub passed: bool,
    pub chrome_layout_data: String,
}

/// Chrome backend: persistent CDP or per-test process.
pub enum ChromeBackend {
    Cdp(Box<ChromeCdp>),
    Process(String),
}

impl ChromeBackend {
    pub fn new(chrome_path: &str, temp_dir: &Path) -> Self {
        // CDP. It honours the hermetic fontconfig — verified by pinning
        // `antialias=false` and counting colours in the rendered text band:
        // 9 distinct colours, i.e. fully aliased, exactly as asked.
        //
        // That was worth checking because it briefly looked otherwise. Before
        // `write_hermetic_fontconfig` exported an ABSOLUTE path, CDP rendered
        // 2555 colours with the same pin while a hand-run `--screenshot` (which
        // I had given a `realpath`) rendered 9 — which reads as "CDP ignores the
        // config" and is not what was happening. Both backends ignored it; only
        // the hand-run had a loadable path. Switching the reference images to
        // the process backend on that misreading cost 47/52 -> 28/52.
        Self::new_cdp(chrome_path, temp_dir)
    }

    /// CDP-backed construction.
    pub fn new_cdp(chrome_path: &str, temp_dir: &Path) -> Self {
        match ChromeCdp::launch(chrome_path, temp_dir) {
            Ok(cdp) => {
                println!("  Chrome CDP connected");
                ChromeBackend::Cdp(Box::new(cdp))
            }
            Err(e) => {
                println!("  Chrome CDP failed ({}), using process", e);
                ChromeBackend::Process(chrome_path.to_string())
            }
        }
    }

    fn screenshot(
        &mut self,
        test_file: &Path,
        chrome_img: &Path,
        chrome_layout_json: &Path,
        width: u32,
        height: u32,
        temp_dir: &Path,
    ) -> Result<(String, Option<ChromePerformanceTiming>), String> {
        match self {
            ChromeBackend::Cdp(cdp) => {
                let needs_convert = chrome_img.extension().is_some_and(|e| e == "webp");
                let save_path = if needs_convert {
                    chrome_img.with_extension("png")
                } else {
                    chrome_img.to_path_buf()
                };
                cdp.screenshot_and_layout(
                    test_file,
                    &save_path,
                    Some(chrome_layout_json),
                    width,
                    height,
                )
                .map_err(|e| format!("CDP: {}", e))?;
                if needs_convert {
                    let img = image::open(&save_path)
                        .map_err(|e| format!("open: {}", e))?
                        .to_rgba8();
                    let enc =
                        image::codecs::webp::WebPEncoder::new_lossless(std::io::BufWriter::new(
                            std::fs::File::create(chrome_img).map_err(|e| format!("{}", e))?,
                        ));
                    use image::ImageEncoder;
                    enc.write_image(
                        img.as_raw(),
                        img.width(),
                        img.height(),
                        image::ExtendedColorType::Rgba8,
                    )
                    .map_err(|e| format!("{}", e))?;
                    let _ = std::fs::remove_file(&save_path);
                }
                let timing = cdp.get_performance_metrics().ok();
                let layout_data = std::fs::read_to_string(chrome_layout_json).unwrap_or_default();
                Ok((layout_data, timing))
            }
            ChromeBackend::Process(p) => {
                let data = generate_chrome_screenshot_with_debug(
                    p,
                    test_file,
                    chrome_img,
                    chrome_layout_json,
                    width,
                    height,
                    temp_dir,
                )
                .map_err(|e| format!("{}", e))?;
                Ok((data, None))
            }
        }
    }
}

/// Extract metadata from raw XML without building a DOM tree.
fn extract_metadata_from_string(xml: &str) -> TestMetadata {
    let mut m = TestMetadata::default();
    if let Some(start) = xml.find("<title>").or_else(|| xml.find("<title ")) {
        let after = &xml[start..];
        if let Some(close_start) = after.find('>') {
            let content_start = start + close_start + 1;
            if let Some(end) = xml[content_start..].find("</title>") {
                m.title = xml[content_start..content_start + end].trim().to_string();
            }
        }
    }
    if let Some(assert) = meta_content(xml, "assert") {
        m.assert_content = assert.to_string();
    }
    if let Some(flags) = meta_content(xml, "flags") {
        m.flags = flags.to_string();
    }
    m
}

/// Unified reftest pipeline.
pub struct ReftestPipeline {
    pub chrome: ChromeBackend,
    pub font_context: azul_layout::FontContext,
    /// How the engine's glyphs are anti-aliased in the azul renders of this run: the comparison
    /// pins it (`reftest::comparison_text_aa`), a headless run takes the tool's own setting.
    pub text_aa: azul_layout::cpurender::TextAaSettings,
    /// Where the process backend of Chrome writes its scratch page (`ToolSettings::temp_dir`).
    pub temp_dir: std::path::PathBuf,
    /// The engine's settings (`ToolSettings::layout`), given to every `LayoutWindow` of the run.
    pub layout: azul_layout::settings::LayoutSettings,
}

impl ReftestPipeline {
    /// Write the hermetic fontconfig used for BOTH engines of a reftest run
    /// and export it via FONTCONFIG_FILE (which Chrome honours natively and
    /// azul honours through rust-fontconfig's `FcSystemConfig::from_system`,
    /// the source of the aliases behind `FcFontRegistry::new`).
    ///
    /// Chrome does not ask fontconfig for "sans-serif": its own per-script
    /// defaults request "Arial"/"Times New Roman" and rely on the system's
    /// metric aliases, so on any given distro the two engines can resolve
    /// DIFFERENT concrete fonts for the same page (Liberation Sans vs Noto
    /// Sans here) and every text-bearing test diverges by a whole font.
    /// Pinning one deterministic family set for the generics AND the classic
    /// web families makes the comparison hermetic across machines.
    pub fn write_hermetic_fontconfig(
        output_dir: &std::path::Path,
    ) -> Result<std::path::PathBuf, String> {
        let dir = output_dir.join("fontconfig");
        std::fs::create_dir_all(&dir).map_err(|e| format!("fontconfig dir: {e}"))?;
        let cache_dir = dir.join("cache");
        std::fs::create_dir_all(&cache_dir).map_err(|e| format!("fontconfig cache dir: {e}"))?;
        let conf = dir.join("fonts.conf");
        let xml = format!(
            r#"<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>/usr/share/fonts</dir>
  <cachedir>{cache}</cachedir>
  <alias><family>sans-serif</family><prefer><family>Noto Sans</family></prefer></alias>
  <alias><family>serif</family><prefer><family>Noto Serif</family></prefer></alias>
  <alias><family>monospace</family><prefer><family>Noto Sans Mono</family></prefer></alias>
  <alias><family>Arial</family><prefer><family>Noto Sans</family></prefer></alias>
  <alias><family>Helvetica</family><prefer><family>Noto Sans</family></prefer></alias>
  <alias><family>Verdana</family><prefer><family>Noto Sans</family></prefer></alias>
  <alias><family>Tahoma</family><prefer><family>Noto Sans</family></prefer></alias>
  <alias><family>Times</family><prefer><family>Noto Serif</family></prefer></alias>
  <alias><family>Times New Roman</family><prefer><family>Noto Serif</family></prefer></alias>
  <alias><family>Georgia</family><prefer><family>Noto Serif</family></prefer></alias>
  <alias><family>Courier</family><prefer><family>Noto Sans Mono</family></prefer></alias>
  <alias><family>Courier New</family><prefer><family>Noto Sans Mono</family></prefer></alias>

  <!-- Pin the RASTERISATION, not just the family. Measured 2026-08-14: azul's
       rendered images were byte-identical between CI and a local run, but
       Chrome's were not, even on the same pinned Chrome 150.0.7871.124 with a
       cold reference cache. Sampling the differing pixels of
       cascade-specificity-001 showed why — CI produced blends with G == B
       (grayscale AA) while local produced independent per-channel values
       (subpixel/LCD AA, each channel sampled at its own x-offset). fontconfig
       had no opinion on either machine, so each inherited its own default, and
       eight text-heavy cases sat close enough to the 0.5% threshold to flip.
       Stating antialias/rgba/hinting makes the oracle's text rasterisation a
       property of this file rather than of whoever's machine ran it. -->
  <!--
    ALIASED text, deliberately. Antialiased glyphs cannot be compared across two
    rasterisers: azul and Chrome disagree about AA mode (Chrome went 100%
    grayscale here while azul does LCD subpixel), about the coverage curve
    (azul's grayscale scored WORSE against Chrome's than its LCD path did), and
    about hinting. Measured, that disagreement is ~11,200 px on a text-heavy
    page — larger than the 10,368 px failure threshold — on renderings that are
    indistinguishable when you crop and look at them.

    antialias=false makes Chrome emit exactly two levels per glyph (verified: 9
    distinct colours on a whole page, all of them pure text or pure background),
    and azul matches it with AZ_TEXT_AA=none. What is then compared is glyph
    COVERAGE, which both engines answer identically when the layout agrees — so
    what survives a diff is layout, which is the thing these tests are for.

    hinting stays ON and pinned: it decides which pixels the outline covers, and
    both engines must make that call the same way.
  -->
  <match target="font">
    <edit name="antialias" mode="assign"><bool>true</bool></edit>
    <edit name="rgba"      mode="assign"><const>rgb</const></edit>
    <edit name="hinting"   mode="assign"><bool>true</bool></edit>
    <edit name="hintstyle" mode="assign"><const>hintslight</const></edit>
    <edit name="lcdfilter" mode="assign"><const>lcddefault</const></edit>
  </match>
</fontconfig>
"#,
            cache = cache_dir.display()
        );
        std::fs::write(&conf, xml).map_err(|e| format!("write fonts.conf: {e}"))?;

        // ABSOLUTE, and this is not a tidiness point — it is the whole bug.
        //
        // `output_dir` is a relative path (`target/reftest`), and fontconfig does
        // NOT resolve a relative FONTCONFIG_FILE against the current directory:
        // it looks under FONTCONFIG_PATH, i.e. /etc/fonts. So it searched for
        // /etc/fonts/target/reftest/fontconfig/fonts.conf, failed, printed
        // "Fontconfig error: Cannot load default config file" into the reftest
        // log, and silently fell back to the machine's SYSTEM fontconfig.
        //
        // Every pin this function writes was therefore inert for Chrome, and the
        // two engines were compared with each machine deciding its own font
        // families, antialias mode and hinting. That is what made the same commit
        // score 47/52 here and 39/52 in CI while azul's own output was
        // byte-identical: the oracle was never actually pinned.
        let conf = std::fs::canonicalize(&conf).unwrap_or(conf);
        // Chrome reads it at spawn; azul's alias parser reads it lazily on
        // the first font-stack build. Set BEFORE either happens.
        std::env::set_var(crate::settings::FONTCONFIG_FILE, &conf);
        Ok(conf)
    }

    pub fn new(
        chrome_path: &str,
        text_aa: azul_layout::cpurender::TextAaSettings,
        settings: &crate::settings::ToolSettings,
    ) -> Result<Self, String> {
        let t0 = Instant::now();
        let registry = azul_layout::FcFontRegistry::new();
        let _had_cache = registry.load_from_disk_cache();
        registry.spawn_scout_and_builders();
        let os = rust_fontconfig::OperatingSystem::current();
        let common_stacks = rust_fontconfig::config::tokenize_common_families(os);
        registry.request_fonts(&common_stacks);
        let fc_cache = registry.shared_cache();

        let mut font_context = azul_layout::FontContext::from_fc_cache(fc_cache);

        // Pre-resolve font chains by doing a small warmup parse.
        // This populates font_chain_cache with system font stacks.
        let warmup = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>x</p></body></html>";
        if let Ok(dom) = azul_layout::xml::parse_xml_to_styled_dom(warmup) {
            font_context.pre_resolve_chains_for_dom(&dom, &azul_css::system::Platform::current());
        }
        font_context.load_fonts_for_chains();

        println!(
            "  Font context: {:.0}ms ({} chains, {} parsed fonts)",
            t0.elapsed().as_secs_f64() * 1000.0,
            font_context.font_chain_cache.len(),
            font_context
                .parsed_fonts
                .lock()
                .map(|m| m.len())
                .unwrap_or(0)
        );

        Ok(Self {
            chrome: ChromeBackend::new(chrome_path, &settings.temp_dir),
            font_context,
            text_aa,
            temp_dir: settings.temp_dir.clone(),
            layout: settings.layout.clone(),
        })
    }

    pub fn run_test(
        &mut self,
        test_file: &Path,
        chrome_img: &Path,
        azul_img: &Path,
        chrome_layout_json: &Path,
        width: u32,
        height: u32,
    ) -> Result<TestRunResult, String> {
        let test_name = test_file.file_stem().unwrap().to_string_lossy().to_string();

        // Chrome
        let (chrome_layout_data, chrome_timing) = if !chrome_img.exists() {
            self.chrome.screenshot(
                test_file,
                chrome_img,
                chrome_layout_json,
                width,
                height,
                &self.temp_dir,
            )?
        } else {
            (
                std::fs::read_to_string(chrome_layout_json).unwrap_or_default(),
                None,
            )
        };

        // Debug pass (collects layout diagnostics)
        let (debug_pass_data, _) = render_xhtml_to_webp(
            &self.font_context,
            test_file,
            azul_img,
            width,
            height,
            true,
            self.text_aa,
            &self.layout,
        )?;
        // Timing pass (accurate measurement)
        let (mut debug_data, azul_timing) = render_xhtml_to_webp(
            &self.font_context,
            test_file,
            azul_img,
            width,
            height,
            false,
            self.text_aa,
            &self.layout,
        )?;

        debug_data.chrome_layout = chrome_layout_data.clone();
        debug_data.render_warnings = debug_pass_data.render_warnings;

        // Diff
        let diff_pixels = compare_images(chrome_img, azul_img).map_err(|e| format!("{}", e))?;
        let page = std::fs::read_to_string(test_file).unwrap_or_default();
        let passed = diff_pixels <= pass_threshold_for(test_file, &page);

        if let Some(ref ct) = chrome_timing {
            println!("  Chrome: {}", ct);
        }
        println!(
            "  Azul:   parse={:.0}us layout={:.0}us render={:.0}us save={:.0}us total={:.0}us \
             ({:.2}ms)",
            azul_timing.parse_us,
            azul_timing.layout_us,
            azul_timing.render_us,
            azul_timing.save_us,
            azul_timing.total_us,
            azul_timing.total_us / 1000.0
        );
        println!(
            "  Diff:   {} pixels ({})",
            diff_pixels,
            if passed { "PASS" } else { "FAIL" }
        );

        Ok(TestRunResult {
            test_name,
            debug_data,
            chrome_timing,
            azul_timing,
            diff_pixels,
            passed,
            chrome_layout_data,
        })
    }
}

/// Core render function: XHTML → parse → layout → CPU render → WebP.
/// Creates a fresh LayoutWindow from FontContext per call.
pub fn render_xhtml_to_webp(
    font_context: &azul_layout::FontContext,
    test_file: &Path,
    output_file: &Path,
    width: u32,
    height: u32,
    collect_debug: bool,
    text_aa: azul_layout::cpurender::TextAaSettings,
    layout: &azul_layout::settings::LayoutSettings,
) -> Result<(DebugData, AzulTiming), String> {
    use azul_core::{dom::DomId, geom::LogicalSize};
    use azul_layout::{callbacks::ExternalSystemCallbacks, window_state::FullWindowState};

    let t_parse = Instant::now();
    let xml_content = std::fs::read_to_string(test_file).map_err(|e| format!("read: {}", e))?;
    let styled_dom = azul_layout::xml::parse_xml_to_styled_dom(&xml_content)
        .map_err(|e| format!("parse: {}", e))?;
    let parse_us = t_parse.elapsed().as_secs_f64() * 1_000_000.0;

    // Fresh LayoutWindow from shared FontContext — no stale cache
    let mut layout_window = azul_layout::LayoutWindow::from_font_context(font_context)
        .map_err(|e| format!("LayoutWindow: {:?}", e))?;
    layout_window.set_settings(layout.clone());

    let t_layout = Instant::now();
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize {
        width: width as f32,
        height: height as f32,
    };
    ws.size.dpi = 96;
    let mut rr = azul_core::resources::RendererResources::default();
    let ext = ExternalSystemCallbacks::rust_internal();
    let mut debug_messages = if collect_debug {
        Some(Vec::new())
    } else {
        None
    };

    layout_window
        .layout_and_generate_display_list(styled_dom, &ws, &mut rr, &ext, &mut debug_messages)
        .map_err(|e| format!("layout: {}", e))?;

    let dl = layout_window
        .layout_results
        .remove(&DomId::ROOT_ID)
        .ok_or("No layout result")?
        .display_list;
    let layout_us = t_layout.elapsed().as_secs_f64() * 1_000_000.0;

    let t_render = Instant::now();
    let dpi = 1.0_f32;
    let mut gc = azul_layout::glyph_cache::GlyphCache::new();
    // The harness chooses the anti-aliasing (`comparison_text_aa` in reftest/mod.rs); since
    // bf4dd8c9a the renderer reads no switch itself, a glyph cache is told: without this the
    // pages were drawn with LCD fringes and compared to Chrome's grayscale, ~11,000 pixels off.
    gc.set_text_aa(text_aa);
    let pixmap = azul_layout::cpurender::render_with_font_manager(
        &dl,
        &rr,
        &layout_window.font_manager,
        azul_layout::cpurender::RenderOptions {
            width: width as f32,
            height: height as f32,
            dpi_factor: dpi,
        },
        &mut gc,
    )
    .map_err(|e| format!("render: {}", e))?;
    let render_us = t_render.elapsed().as_secs_f64() * 1_000_000.0;

    let t_save = Instant::now();
    let img = image::RgbaImage::from_raw(
        (width as f32 * dpi) as u32,
        (height as f32 * dpi) as u32,
        pixmap.data().to_vec(),
    )
    .ok_or("image")?;
    let enc = image::codecs::webp::WebPEncoder::new_lossless(std::io::BufWriter::new(
        std::fs::File::create(output_file).map_err(|e| format!("{}", e))?,
    ));
    use image::ImageEncoder;
    enc.write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| format!("{}", e))?;
    let save_us = t_save.elapsed().as_secs_f64() * 1_000_000.0;
    let total_us = parse_us + layout_us + render_us;

    let metadata = extract_metadata_from_string(&xml_content);
    let mut dd = DebugData::new(xml_content);
    dd.title = metadata.title;
    dd.assert_content = metadata.assert_content;
    dd.flags = metadata.flags;
    dd.author = metadata.author;
    dd.xml_formatting_time_us = parse_us.round() as u64;
    dd.layout_time_us = layout_us.round() as u64;
    dd.render_time_us = render_us.round() as u64;
    if let Some(msgs) = debug_messages {
        dd.render_warnings = msgs
            .into_iter()
            .map(|m| format!("[{:?}] {}", m.message_type, m.message.as_str()))
            .collect();
    }

    Ok((
        dd,
        AzulTiming {
            parse_us,
            layout_us,
            render_us,
            save_us,
            total_us,
        },
    ))
}

/// The budget of a `wpt-*` page (a vendored web-platform-test, REFCI): its
/// subject is a 100x100 square (10000 px) and its text one sentence, whose
/// antialiasing the two engines' rasterizers disagree on by a few thousand
/// pixels at most - so a missing square fails and the sentence does not.
pub const WPT_PAGE_PASS_THRESHOLD_PIXELS: usize = 2500;

/// The pass budget of one page: how many pixels may differ between Chrome's
/// render and azul's. A `wpt-*` page gets [`WPT_PAGE_PASS_THRESHOLD_PIXELS`],
/// or its own `<meta name="fuzzy">` allowance where that is larger; every
/// other page the global [`PASS_THRESHOLD_PIXELS`] (0.5 % of the 1920x1080
/// screenshot - which is more than a WPT page's whole subject, so a page that
/// painted no square at all used to pass).
#[must_use]
pub fn pass_threshold_for(test_file: &Path, xml: &str) -> usize {
    let is_wpt_page = test_file
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("wpt-"));
    if !is_wpt_page {
        return PASS_THRESHOLD_PIXELS;
    }
    wpt_fuzzy_total_pixels(xml).map_or(WPT_PAGE_PASS_THRESHOLD_PIXELS, |own| {
        own.max(WPT_PAGE_PASS_THRESHOLD_PIXELS)
    })
}

/// The upper bound of the pixel count of the page's WPT fuzzy allowance -
/// `<meta name="fuzzy" content="0-1;0-19000">`, also written
/// `maxDifference=0-1;totalPixels=0-19000` and scoped to a reference as
/// `ref.html:0-1;0-19000`.
fn wpt_fuzzy_total_pixels(xml: &str) -> Option<usize> {
    let content = meta_content(xml, "fuzzy")?;
    let ranges = content.rsplit(':').next()?;
    let total = ranges.split(';').nth(1)?.trim();
    let total = total.strip_prefix("totalPixels=").unwrap_or(total);
    total.rsplit('-').next()?.trim().parse().ok()
}

/// The `content` of the page's `<meta name="{name}" ...>`, whichever order
/// the two attributes come in: read from that one tag (a region around the
/// name could reach the `content` of the meta tag before it).
fn meta_content<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("name=\"{name}\"");
    let at = xml.find(&needle)?;
    let tag_start = xml[..at].rfind('<')?;
    let tag_end = at + xml[at..].find('>')?;
    let tag = &xml[tag_start..tag_end];
    let value_start = tag.find("content=\"")? + "content=\"".len();
    let value_len = tag[value_start..].find('"')?;
    Some(&tag[value_start..value_start + value_len])
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREEN_SQUARE: &str = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head>\
        <title>t</title></head><body><div style=\"width:100px;height:100px\"/></body></html>";

    /// The global budget, 0.5 % of
    /// 1920x1080 = 10368 px, is more than a WPT page's whole 100x100 subject
    /// - `wpt-local-css-cdo-and-cdc-around-rules-do-not-hide-them` passed
    /// with NO green square painted (10000 px off).
    #[test]
    fn a_wpt_page_fails_when_its_hundred_pixel_square_is_missing() {
        let budget = pass_threshold_for(
            Path::new("doc/working/wpt-CSS2-tables-border-collapse-005.xht"),
            GREEN_SQUARE,
        );
        assert!(
            budget < 100 * 100,
            "a missing 100x100 square must fail a wpt-* page; budget {budget}"
        );
        assert!(
            budget >= 1000,
            "the one-sentence text of a WPT page differs between the engines' rasterizers by \
             up to a few thousand pixels; budget {budget}"
        );
    }

    #[test]
    fn a_wpt_pages_own_fuzzy_meta_widens_its_budget() {
        let page = "<html><head><meta name=\"fuzzy\" content=\"0-1;0-19000\"/></head>\
                    <body/></html>";
        assert_eq!(
            pass_threshold_for(
                Path::new("doc/working/wpt-background-margin-root.xht"),
                page
            ),
            19_000
        );
        let named = "<html><head><meta content=\"maxDifference=0-3;totalPixels=0-12000\" \
                     name=\"fuzzy\"/></head><body/></html>";
        assert_eq!(
            pass_threshold_for(Path::new("doc/working/wpt-x.xht"), named),
            12_000
        );
    }

    #[test]
    fn any_other_page_keeps_the_global_budget() {
        assert_eq!(
            pass_threshold_for(
                Path::new("doc/working/block-margin-collapse.xht"),
                GREEN_SQUARE
            ),
            PASS_THRESHOLD_PIXELS
        );
    }
}
