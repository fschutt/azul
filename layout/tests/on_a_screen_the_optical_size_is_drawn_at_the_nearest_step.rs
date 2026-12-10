//! A window draws a variable face with an `opsz` axis at the nearest of a few optical sizes
//! (`TextSettings::quantize_optical_size`), a page at the exact one.
//!
//! `font-optical-sizing: auto` of CSS Fonts 4 sets `opsz` to the used font size in whole CSS px,
//! and every optical size is another static instance of the face: about 12 ms of CPU for the
//! system font of macOS and iOS, several times that on a phone, and up to 32 of them per face. The
//! screen moves the size to a step of `OPTICAL_SIZE_STEPS` first, so that the sizes of one step
//! share an instance. The PDF writer, a manager that was never told it draws a screen, and the
//! pages of a window keep the exact size. An explicit `"opsz"` of `font-variation-settings` and
//! `font-optical-sizing: none` are not moved.
//!
//! The fixture `azul-mock-variable.ttf` has `opsz` 8 to 144, default 14, and the glyph `O` whose
//! advance is 500 + 2 * (opsz - 14), so the advance of the face a chain draws says the optical size
//! it was drawn at.

use azul_core::{dom::Dom, styled_dom::StyledDom};
use azul_layout::{
    settings::TextSettings,
    solver3::getters::{collect_font_stacks_from_styled_dom, resolve_font_chains_with_memory_faces},
    text3::cache::{optical_size_step, OPTICAL_SIZE_STEPS},
};
use rust_fontconfig::{FcFontCache, FontId, FC_MAX_INSTANCES_PER_FACE};

use crate::variable_fonts::{
    advance_of, bytes_of, cache_with_file, chain_through, coverage_of, first_face,
    mock_variable_path, Manager,
};

/// The family the face is registered under.
const FAMILY: &str = "Azul Optical Steps";

/// A manager over a cache of its own with the fixture registered by name, as the app registers a
/// face; `quantize` is the switch of a screen.
fn manager(quantize: bool) -> (Manager, FontId) {
    let file = std::fs::read(mock_variable_path()).expect("the fixture is checked in");
    let coverage = coverage_of(&file);
    let mut manager = Manager::new(FcFontCache::default()).expect("font manager");
    manager.settings.quantize_optical_size = quantize;
    let id = manager.register_named_font(FAMILY, &file, coverage);
    (manager, id)
}

/// The advance of `O` in the face the text set with `css` in `manager` is drawn in.
fn opsz_advance(manager: &Manager, css: &str) -> u16 {
    let chain = chain_through(manager, FAMILY, css);
    advance_of(&bytes_of(&manager.fc_cache, &chain), 'O')
}

/// The advance of `O` in the fixture at the optical size `opsz` (the axis runs from 8 to 144).
fn advance_at(opsz: u16) -> u16 {
    let advance = 500 + 2 * (i32::from(opsz.clamp(8, 144)) - 14);
    u16::try_from(advance).expect("an advance of the fixture fits a u16")
}

fn size(px: u16) -> String {
    format!("font-size: {px}px")
}

#[test]
fn a_screen_draws_the_face_at_the_nearest_step() {
    let (screen, _) = manager(true);
    // Sizes of the table and between its steps, with the optical size spelled out.
    for (px, step) in [
        (8, 8),
        (13, 12),
        (14, 14),
        (16, 17),
        (17, 17),
        (18, 17),
        (19, 20),
        (22, 20),
        (23, 24),
        (26, 24),
        (27, 28),
        (40, 36),
        (144, 144),
        (200, 144),
    ] {
        assert_eq!(
            opsz_advance(&screen, &size(px)),
            advance_at(step),
            "{px}px is drawn at the optical size {step}"
        );
    }
    // Every size of text, 8 to 40 px, is drawn at its step.
    for px in 8..=40 {
        assert_eq!(
            opsz_advance(&screen, &size(px)),
            advance_at(optical_size_step(px)),
            "{px}px"
        );
    }
}

/// What the PDF writer, a tool and a manager of no screen do: each size is its own optical size.
#[test]
fn without_the_switch_every_size_is_drawn_at_its_own_optical_size() {
    let (exact, _) = manager(false);
    assert!(!exact.settings.quantize_optical_size, "premise: the default is the exact size");
    for px in [8, 13, 17, 18, 19, 22, 23, 26, 40, 100] {
        assert_eq!(opsz_advance(&exact, &size(px)), advance_at(px), "{px}px is drawn at {px}");
    }
    // the default settings are the same as the switch off
    let by_default = {
        let file = std::fs::read(mock_variable_path()).expect("the fixture is checked in");
        let mut manager = Manager::new(FcFontCache::default()).expect("font manager");
        let _ = manager.register_named_font(FAMILY, &file, coverage_of(&file));
        manager
    };
    assert_eq!(by_default.settings, TextSettings::default());
    assert_eq!(opsz_advance(&by_default, &size(18)), advance_at(18));
}

#[test]
fn an_explicit_optical_size_and_none_are_not_moved_on_a_screen() {
    let (screen, _) = manager(true);
    assert_eq!(
        opsz_advance(&screen, "font-size: 30px; font-variation-settings: \"opsz\" 18"),
        advance_at(18),
        "the author's \"opsz\" 18 is drawn at 18, not at the step 17"
    );
    assert_eq!(
        opsz_advance(&screen, "font-size: 30px; font-variation-settings: \"opsz\" 19"),
        advance_at(19)
    );
    assert_eq!(
        opsz_advance(&screen, "font-optical-sizing: none; font-size: 30px"),
        advance_at(14),
        "`none` draws the default optical size of the axis, at every size"
    );
    assert_eq!(
        opsz_advance(&screen, "font-optical-sizing: none; font-size: 18px"),
        advance_at(14)
    );
}

/// The sizes of one step are ONE face, and a size outside the steps of an earlier one is another.
#[test]
fn the_sizes_of_one_step_share_one_instance() {
    let (screen, _) = manager(true);
    let face = |px| first_face(&chain_through(&screen, FAMILY, &size(px)));
    assert_eq!(face(16), face(17));
    assert_eq!(face(17), face(18), "16, 17 and 18 px are the step 17");
    assert_eq!(face(19), face(20));
    assert_eq!(face(20), face(22), "19, 20, 21 and 22 px are the step 20");
    assert_ne!(face(18), face(19), "the next step is another face");
    assert_ne!(face(22), face(23));

    let (exact, _) = manager(false);
    let face = |px| first_face(&chain_through(&exact, FAMILY, &size(px)));
    assert_ne!(face(17), face(18), "without the switch 17 and 18 px are two faces");
    assert_ne!(face(19), face(20));
}

/// A window that lays out a PDF from its own font manager: the copy for pages keeps the exact
/// size, whatever the screen draws, and the window keeps its steps.
#[test]
fn the_pages_of_a_window_are_set_at_the_exact_optical_size() {
    let (window, _) = manager(true);
    assert_eq!(opsz_advance(&window, &size(18)), advance_at(17), "premise: the window draws 18px at 17");

    let pages = window.clone_shared_for_pages();
    assert_eq!(opsz_advance(&pages, &size(18)), advance_at(18), "the pages draw 18px at 18");
    assert_eq!(opsz_advance(&pages, &size(22)), advance_at(22));
    assert_eq!(opsz_advance(&window, &size(18)), advance_at(17), "and the window still draws at its step");
}

/// A gallery of one block of text in each of `sizes` px, in `FAMILY`.
fn gallery(sizes: impl IntoIterator<Item = u16>) -> StyledDom {
    let mut body = Dom::create_body();
    for px in sizes {
        body = body.with_child(
            Dom::create_div()
                .with_css(&format!("font-family: \"{FAMILY}\"; font-size: {px}px;"))
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("W")),
        );
    }
    StyledDom::create(&mut body, azul_css::css::Css::empty())
}

/// Resolves the chains of a gallery in `manager`, as the first layout of a window does, and says
/// how many instances of the face the cache made and how long the resolution took.
fn resolve_gallery(
    manager: &Manager,
    face: &FontId,
    sizes: impl IntoIterator<Item = u16>,
) -> (usize, std::time::Duration) {
    let styled = gallery(sizes);
    let collected =
        collect_font_stacks_from_styled_dom(&styled, &azul_css::system::Platform::current());
    let started = std::time::Instant::now();
    let _ = resolve_font_chains_with_memory_faces(
        &collected,
        &manager.fc_cache,
        Some(&[]),
        &manager.memory_families,
        &manager.settings,
    );
    let took = started.elapsed();
    (manager.fc_cache.variable_instance_count(face), took)
}

/// What the switch saves, in instances and in time: a window that sets text in every size from 8 to
/// 40 px (33 sizes) makes 33 instances of the face, at most 32 of them, or nine. Printed for the
/// record (`-- --nocapture`); the bounds are loose, a slow runner must not fail it.
#[test]
fn a_window_with_text_in_every_size_makes_a_few_instances_not_one_per_size() {
    let sizes = 8..=40_u16;
    let (exact, exact_face) = manager(false);
    let (exact_made, exact_took) = resolve_gallery(&exact, &exact_face, sizes.clone());
    let (screen, screen_face) = manager(true);
    let (screen_made, screen_took) = resolve_gallery(&screen, &screen_face, sizes.clone());
    eprintln!(
        "[opsz] mock face, {} sizes (8 to 40 px): exact {exact_made} instances in {exact_took:?}, \
         steps {screen_made} instances in {screen_took:?}",
        sizes.len()
    );

    let steps_in_range = (8..=40).map(optical_size_step).collect::<std::collections::BTreeSet<_>>().len();
    assert_eq!(steps_in_range, 9, "premise: 33 sizes are nine steps");
    assert_eq!(
        exact_made, FC_MAX_INSTANCES_PER_FACE,
        "33 sizes, one face: the instances stop at the bound of the cache"
    );
    assert_eq!(screen_made, steps_in_range, "the steps make one instance each, the default one too");
    assert!(screen_made < exact_made);

    // An app on the type scale of Apple: 17, 20, 22 and 28 px.
    let scale = [17_u16, 20, 22, 28];
    let (exact, face) = manager(false);
    let (made_exact, _) = resolve_gallery(&exact, &face, scale);
    let (screen, face) = manager(true);
    let (made_screen, _) = resolve_gallery(&screen, &face, scale);
    eprintln!("[opsz] mock face, the type scale 17, 20, 22, 28: exact {made_exact} instances, steps {made_screen}");
    assert_eq!((made_exact, made_screen), (4, 3));
}

/// The system font of macOS and iOS (`SFNS.ttf`, `opsz` 17 to 96, default 28) is where the
/// instances cost what the ledger says. Where the file exists the same gallery is resolved
/// through the file as the system scan registers it. Skipped on the other hosts.
#[test]
fn the_system_font_of_apple_makes_a_few_instances_not_one_per_size() {
    let path = std::path::Path::new("/System/Library/Fonts/SFNS.ttf");
    if !path.exists() {
        eprintln!("SKIP: no /System/Library/Fonts/SFNS.ttf on this host (macOS only)");
        return;
    }
    let sizes = 8..=40_u16;
    let mut report = Vec::new();
    for quantize in [false, true] {
        let (cache, family, source, _file) = cache_with_file(path);
        let settings = TextSettings { quantize_optical_size: quantize, ..TextSettings::default() };
        let styled = {
            let mut body = Dom::create_body();
            for px in sizes.clone() {
                body = body.with_child(
                    Dom::create_div()
                        .with_css(&format!("font-family: \"{family}\"; font-size: {px}px;"))
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("W")),
                );
            }
            StyledDom::create(&mut body, azul_css::css::Css::empty())
        };
        let collected =
            collect_font_stacks_from_styled_dom(&styled, &azul_css::system::Platform::current());
        let started = std::time::Instant::now();
        let _ = resolve_font_chains_with_memory_faces(
            &collected,
            &cache,
            None,
            &std::collections::HashMap::new(),
            &settings,
        );
        let took = started.elapsed();
        let made = cache.variable_instance_count(&source);
        report.push((quantize, made, took));
        eprintln!(
            "[opsz] SFNS.ttf, {} sizes (8 to 40 px), {}: {made} instances in {took:?}",
            sizes.len(),
            if quantize { "steps" } else { "exact" }
        );
    }
    let (exact, steps) = (&report[0], &report[1]);
    assert!(steps.1 < exact.1, "the steps make fewer instances: {} vs {}", steps.1, exact.1);
    assert!(steps.1 <= OPTICAL_SIZE_STEPS.len(), "at most one instance per step");
}
