//! A page of a few kilobytes that would keep the window busy for minutes, or fill the memory, is
//! laid out and drawn within the limits of `azul_css::limits`.

#[path = "../../core/tests/measured/mod.rs"]
mod measured;

use std::time::Duration;

use azul_core::{
    dom::DomId, geom::LogicalSize, resources::RendererResources, styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    cpurender::{self, RenderOptions},
    glyph_cache::GlyphCache,
    window::LayoutWindow,
    window_state::FullWindowState,
    xml::{dom_from_parsed_xml, parse_html},
};
use measured::{within, MB};
use rust_fontconfig::FcFontCache;

/// Minutes or hours without the limits, a second or two with them in an unoptimised build.
const SOON: Duration = Duration::from_secs(60);

/// The window: a square of so many pixels.
const SIDE: f32 = 400.0;

/// The page as a picture: red, green, blue and alpha of each pixel.
fn picture(html: &str) -> Vec<u8> {
    let styled = StyledDom::create_from_dom(dom_from_parsed_xml(parse_html(html)));
    let mut window = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(SIDE, SIDE);
    window.current_window_state = state.clone();
    window
        .layout_and_generate_display_list(
            styled,
            &state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page is laid out");
    let list = window
        .get_layout_result(&DomId::ROOT_ID)
        .expect("the page has a layout")
        .display_list
        .as_ref()
        .clone();
    cpurender::render_with_font_manager(
        &list,
        &RendererResources::default(),
        &window.font_manager,
        RenderOptions {
            width: SIDE,
            height: SIDE,
            dpi_factor: 1.0,
        },
        &mut GlyphCache::new(),
    )
    .expect("the page is drawn")
    .data()
    .to_vec()
}

/// How many pixels of the picture are not white.
fn drawn(picture: &[u8]) -> usize {
    picture
        .chunks_exact(4)
        .filter(|pixel| pixel[..3] != [255, 255, 255])
        .count()
}

/// How often the colour changes down the column of pixels at `x`.
fn changes_down(picture: &[u8], x: usize) -> usize {
    let side = SIDE as usize;
    let pixel = |y: usize| &picture[(y * side + x) * 4..][..4];
    (1..side).filter(|&y| pixel(y) != pixel(y - 1)).count()
}

/// Dots a thousandth of a pixel wide around a box of thirty million pixels: 30 billion of them.
#[test]
fn a_border_of_thirty_billion_dots_is_a_line() {
    let page = "<body style=\"margin:0\"><div style=\"border:0.001px dotted #ff0000;\
                height:30000000px\"></div>";
    let picture = within(SOON, 400 * MB, move || picture(page));
    assert_eq!(changes_down(&picture, 0), 0, "one line, without gaps");
}

/// Dots that can be seen, on a box that ends far below the window: those in the window are drawn.
#[test]
fn a_border_of_fifteen_million_dots_shows_those_in_the_window() {
    let page = "<body style=\"margin:0\"><div style=\"border:2px dotted #ff0000;\
                height:30000000px\"></div>";
    let picture = within(SOON, 400 * MB, move || picture(page));
    assert!(
        changes_down(&picture, 0) > 150,
        "a dot of two pixels, then a gap of two"
    );
}

/// 1,000 cells of 1,000 columns each, and 10,000 rows below them: ten billion places, each with an
/// owner and four edges.
#[test]
fn a_table_of_ten_billion_places_is_drawn_as_far_as_the_limit_goes() {
    let mut page = String::from(
        "<body style=\"margin:0\"><table style=\"border-collapse:collapse;border:1px solid #000\"><tr>",
    );
    page.push_str(&"<td colspan=1000 style=\"background:#ff0000\">x</td>".repeat(1_000));
    page.push_str("</tr>");
    page.push_str(&"<tr></tr>".repeat(10_000));
    page.push_str("</table>");
    let picture = within(SOON, 1_500 * MB, move || picture(&page));
    assert!(drawn(&picture) > 0, "the first cells are there");
}

/// The same places with cells in the last columns, so that the columns are needed.
#[test]
fn a_table_with_a_cell_in_the_last_column_loses_its_last_rows() {
    let mut page = String::from("<body style=\"margin:0\"><table style=\"border-collapse:collapse;border:1px solid #000\"><tr>");
    page.push_str("<td style=\"background:#ff0000\">x</td><td colspan=998></td><td></td></tr>");
    page.push_str(&"<tr><td>x</td></tr>".repeat(10_000));
    page.push_str("</table>");
    let picture = within(SOON, 1_500 * MB, move || picture(&page));
    assert!(drawn(&picture) > 0, "the first cells are there");
}

/// `colspan=1000` is how pages write "across the whole table": none of its rows is lost to it. 1,500
/// rows of a thousand columns are more places than the limit, 1,500 rows of two are not.
#[test]
fn a_heading_over_a_thousand_columns_costs_a_table_no_row() {
    // Two pixels each: the last one, 200 pixels high, begins about 100 pixels down the window. (Not
    // by a margin: the layout tree holds none over 3,276 pixels, `PackedBoxProps`.)
    let rows = 1_500;
    let mut page = String::from(
        "<body style=\"margin:0\"><div style=\"position:relative;top:-2900px\">\
         <table style=\"border-spacing:0;font-size:1px;line-height:1px\">\
         <tr><td colspan=1000 style=\"padding:0\">x</td></tr>",
    );
    page.push_str(
        &"<tr style=\"height:2px\"><td style=\"padding:0\">x</td><td style=\"padding:0\">y</td></tr>"
            .repeat(rows),
    );
    page.push_str(
        "<tr><td style=\"background:#ff0000;height:200px;width:50px\">z</td></tr></table></div>",
    );
    let picture = within(SOON, 1_500 * MB, move || picture(&page));
    let red = picture
        .chunks_exact(4)
        .filter(|pixel| pixel[..3] == [255, 0, 0])
        .count();
    assert!(red > 0, "the last row is drawn");
}

/// Fifty tables, each in the only cell of the one around it. Every table laid its cell out three
/// times, so the innermost one was laid out three to the power of fifty times.
#[test]
fn fifty_tables_inside_each_other_are_not_laid_out_for_ever() {
    for cell in ["<table><tr><td>", "<table><tr><td rowspan=2>"] {
        let page = format!(
            "<body style=\"margin:0\">{}<b style=\"background:#ff0000\">x</b>",
            cell.repeat(50)
        );
        let picture = within(SOON, 400 * MB, move || picture(&page));
        assert!(drawn(&picture) > 0, "the innermost cell is drawn");
    }
}

/// The text in the engine's own font, ten pixels a letter: a line of the window holds 40, and there
/// are 13 lines.
fn page_of(css: &str, text: &str) -> String {
    format!(
        "<body style=\"margin:0\"><p lang=\"en\" style=\"margin:0;font-family:'Azul Mock Mono';\
         font-size:20px;line-height:30px;{css}\">{text}</p>"
    )
}

/// How many pixels are drawn in the lower half of the window: a text broken into lines gets there,
/// one that runs out of the window on its first line does not.
fn drawn_below(picture: &[u8]) -> usize {
    drawn(&picture[picture.len() / 2..])
}

/// `letters` letters with a soft hyphen between any two of them: one word, that may be broken
/// anywhere.
fn hyphenated(letters: usize) -> String {
    let mut word = "a\u{ad}".repeat(letters - 1);
    word.push('a');
    word
}

/// 100,000 letters with a soft hyphen between them, 300 KB of text. For each hyphen all letters
/// before it and all letters after it were copied, and that again for each line of the word.
#[test]
fn a_word_with_a_hundred_thousand_soft_hyphens_fills_its_lines() {
    for css in ["", "text-align:justify"] {
        let page = page_of(css, &hyphenated(100_000));
        let picture = within(SOON, 1_000 * MB, move || picture(&page));
        assert!(drawn_below(&picture) > 0, "{css}: broken into lines");
    }
}

/// The breaks of a balanced paragraph are looked at together, up to 3,000 letters and hyphens and
/// ten lines.
#[test]
fn a_balanced_word_with_soft_hyphens_fills_its_lines() {
    let page = page_of("text-wrap:balance;width:1600px", &hyphenated(1_499));
    let picture = within(SOON, 400 * MB, move || picture(&page));
    assert!(drawn_below(&picture) > 0, "broken into lines");
}

/// Columns too narrow for a letter and its hyphen: as many lines as letters, and the whole rest of
/// the word was looked at for each.
#[test]
fn a_long_word_in_a_column_of_one_letter_is_broken_after_each() {
    for css in [
        "width:1px;overflow-wrap:anywhere",
        "width:12px;overflow-wrap:anywhere;hyphens:auto",
    ] {
        let page = page_of(css, &hyphenated(20_000));
        let picture = within(SOON, 1_000 * MB, move || picture(&page));
        assert!(drawn_below(&picture) > 0, "{css}: broken into lines");
    }
}
