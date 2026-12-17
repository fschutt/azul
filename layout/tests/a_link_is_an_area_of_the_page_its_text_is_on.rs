//! `<a href>` on paged media: the display list says where a link is.
//!
//! A PDF writer makes a clickable link out of the area an `<a href>` covers on
//! its page. The paged display list had nothing for it: the `href` was in the
//! DOM and nowhere after, so printpdf's HTML export wrote the text of every
//! link and no link at all. The list now has a `Hyperlink` item for every area
//! of a link - one per line of a link that is an inline box, the border box of
//! one that is a box of its own - which the slicer cuts at a page break like
//! the text under it, and a `LinkTarget` where an element begins that a
//! `#id` link points at, on the page it begins on. A screen's list has neither.
//!
//! The text is set in `Azul Mock Mono` at 20 px: every glyph is 10 px wide,
//! every line 20 px tall, the baseline 16 px under its top. Each link is red,
//! so its glyphs are found on the page by their colour.

use azul_core::dom::Dom;
use azul_css::{props::basic::ColorU, AzString, OptionString};
use azul_layout::solver3::display_list::{DisplayList, DisplayListItem};

use crate::text_rig::{export, lay_out, window, MONO};

const RED: ColorU = ColorU {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};

/// The rounding the layout may leave in a coordinate.
const EPS: f32 = 0.5;

/// `body` on 800 x 600 pages, in a block set in the mock face (no margins).
fn pages(body: &str) -> Vec<DisplayList> {
    export(&format!(
        "<html><head><style>* {{ margin: 0; padding: 0; }} \
         body {{ font-family: \"{MONO}\"; font-size: 20px; line-height: 20px; color: #000000; }} \
         a {{ color: #ff0000; }}</style></head><body>{body}</body></html>"
    ))
    .pages
}

/// The areas of the links to `href` on a page: `(x, y, width, height)`.
fn areas(page: &DisplayList, href: &str) -> Vec<(f32, f32, f32, f32)> {
    page.items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Hyperlink { bounds, href: h } if h.as_str() == href => {
                let b = bounds.inner();
                Some((b.origin.x, b.origin.y, b.size.width, b.size.height))
            }
            _ => None,
        })
        .collect()
}

/// The pens (origin on the baseline) of the glyphs a page draws in red.
fn red_glyphs(page: &DisplayList) -> Vec<(f32, f32)> {
    page.items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Text { glyphs, color, .. } if *color == RED => Some(
                glyphs
                    .iter()
                    .map(|g| (g.point.x, g.point.y))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect()
}

fn holds((x, y, w, h): (f32, f32, f32, f32), (gx, gy): (f32, f32)) -> bool {
    gx >= x - EPS && gx <= x + w + EPS && gy >= y - EPS && gy <= y + h + EPS
}

/// The link's areas on `page` cover its red glyphs one line each: every glyph is in an area,
/// and every area runs from the first glyph of its line to the end of the last one, one line
/// (20 px) tall with the baseline 16 px under its top.
fn assert_one_area_per_line(page: &DisplayList, href: &str) -> Vec<(f32, f32, f32, f32)> {
    let glyphs = red_glyphs(page);
    let mut found = areas(page, href);
    assert!(!glyphs.is_empty(), "no red glyph on the page");
    for g in &glyphs {
        assert!(
            found.iter().any(|a| holds(*a, *g)),
            "the glyph at {g:?} is in no area of {found:?}"
        );
    }
    for &(x, y, w, h) in &found {
        let line: Vec<_> = glyphs
            .iter()
            .filter(|g| (g.1 - (y + 16.0)).abs() < EPS)
            .collect();
        assert!(
            !line.is_empty(),
            "the area {:?} is on no line of the link",
            (x, y, w, h)
        );
        let first = line.iter().map(|g| g.0).fold(f32::MAX, f32::min);
        let last = line.iter().map(|g| g.0).fold(f32::MIN, f32::max);
        assert!(
            (x - first).abs() < EPS,
            "the area starts at {x}, its first glyph at {first}"
        );
        assert!(
            x + w >= last + 10.0 - EPS,
            "the area ends at {}, its last glyph at {last}",
            x + w
        );
        assert!(
            (h - 20.0).abs() < EPS,
            "the area is {h} px tall, its line 20"
        );
    }
    found.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
    found
}

#[test]
fn an_inline_link_is_an_area_over_its_text() {
    let pages = pages(r#"<p>ab <a href="https://example.com/x">link</a> cd</p>"#);
    assert_eq!(pages.len(), 1);
    let found = assert_one_area_per_line(&pages[0], "https://example.com/x");
    // "ab " before it: 30 px in; "link": 40 px wide; the first line.
    assert_eq!(found.len(), 1, "{found:?}");
    let (x, y, w, h) = found[0];
    assert!(
        (x - 30.0).abs() < EPS && (w - 40.0).abs() < EPS,
        "{:?}",
        found[0]
    );
    assert!(y.abs() < EPS && (h - 20.0).abs() < EPS, "{:?}", found[0]);
}

#[test]
fn a_link_that_wraps_has_an_area_on_every_line() {
    // Ten glyphs to a line: "go one two" fills the first, "three end" the second.
    let pages = pages(
        r#"<p style="width: 100px">go <a href="https://example.com/w">one two three</a> end</p>"#,
    );
    let found = assert_one_area_per_line(&pages[0], "https://example.com/w");
    assert_eq!(found.len(), 2, "one area per line: {found:?}");
    assert!(
        (found[0].0 - 30.0).abs() < EPS && found[0].1.abs() < EPS,
        "{:?}",
        found[0]
    );
    assert!(
        found[1].0.abs() < EPS && (found[1].1 - 20.0).abs() < EPS,
        "{:?}",
        found[1]
    );
    assert!(
        (found[1].2 - 50.0).abs() < EPS,
        "\"three\" is 50 px wide: {:?}",
        found[1]
    );
}

#[test]
fn a_link_the_page_break_cuts_has_its_lines_on_both_pages() {
    // Room for two lines under the spacer: the third line of the link starts page 2.
    let pages = pages(
        r#"<div style="height: 560px"></div>
        <p style="width: 100px">go <a href="https://example.com/p">one two three four five six</a> end</p>"#,
    );
    assert!(pages.len() >= 2, "the paragraph reaches the second page");
    let first = assert_one_area_per_line(&pages[0], "https://example.com/p");
    let second = assert_one_area_per_line(&pages[1], "https://example.com/p");
    assert_eq!(first.len(), 2, "two lines of it on page 1: {first:?}");
    assert!(
        (first[0].1 - 560.0).abs() < EPS && (first[1].1 - 580.0).abs() < EPS,
        "{first:?}"
    );
    assert!(
        !second.is_empty() && second[0].1.abs() < EPS,
        "page 2 starts with it: {second:?}"
    );
    for area in first.iter().chain(&second) {
        assert!(
            area.1 >= -EPS && area.1 + area.3 <= 600.0 + EPS,
            "{area:?} leaves its page"
        );
    }
}

#[test]
fn a_link_that_is_a_box_is_its_border_box() {
    let pages = pages(
        r#"<p>before</p><a href="https://example.com/b" style="display: block; width: 200px; height: 50px; padding: 5px">box</a>"#,
    );
    let found = areas(&pages[0], "https://example.com/b");
    // Its border box, once: not a second area for the line of its text.
    assert_eq!(found.len(), 1, "{found:?}");
    let (x, y, w, h) = found[0];
    assert!(x.abs() < EPS && (y - 20.0).abs() < EPS, "{:?}", found[0]);
    assert!(
        (w - 210.0).abs() < EPS && (h - 60.0).abs() < EPS,
        "{:?}",
        found[0]
    );
}

/// The `LinkTarget`s of `page`: `(id, x, y)`.
fn targets(page: &DisplayList) -> Vec<(String, f32, f32)> {
    page.items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::LinkTarget { bounds, id } => Some((
                id.as_str().to_string(),
                bounds.inner().origin.x,
                bounds.inner().origin.y,
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn a_link_target_is_where_its_element_begins_on_the_page_it_begins_on() {
    let pages = pages(
        r##"<p>see <a href="#tall">the tall one</a> and <a href="#word">a word</a></p>
        <div style="height: 1000px"></div>
        <div id="tall" style="height: 700px">tall</div>
        <p>in <span id="word">here</span></p>
        <div id="unlinked">not a target</div>"##,
    );
    let all: Vec<(usize, (String, f32, f32))> = pages
        .iter()
        .enumerate()
        .flat_map(|(i, page)| targets(page).into_iter().map(move |t| (i, t)))
        .collect();
    // `#tall` begins at y = 1020: page 2 (600..1200), 420 px down. It reaches page 3,
    // which does not hold it again.
    let tall: Vec<_> = all.iter().filter(|(_, t)| t.0 == "tall").collect();
    assert_eq!(tall.len(), 1, "{all:?}");
    assert_eq!(tall[0].0, 1, "{all:?}");
    assert!(
        (tall[0].1 .2 - 420.0).abs() < EPS && tall[0].1 .1.abs() < EPS,
        "{all:?}"
    );
    // The inline `#word` begins at its first glyph: "in " before it, 1720 = page 3 at 520.
    let word: Vec<_> = all.iter().filter(|(_, t)| t.0 == "word").collect();
    assert_eq!(word.len(), 1, "{all:?}");
    assert_eq!(word[0].0, 2, "{all:?}");
    assert!(
        (word[0].1 .1 - 30.0).abs() < EPS && (word[0].1 .2 - 520.0).abs() < EPS,
        "{all:?}"
    );
    // An id no link points at is no target.
    assert!(all.iter().all(|(_, t)| t.0 != "unlinked"), "{all:?}");
}

#[test]
fn a_screens_list_has_no_link_areas() {
    let mut lw = window();
    let dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_css(&format!("font-family: \"{MONO}\"; font-size: 20px;"))
            .with_child(Dom::create_a_no_a11y(
                AzString::from("https://example.com/s"),
                OptionString::Some(AzString::from("link")),
            )),
    );
    let dl = lay_out(&mut lw, dom, 400.0);
    assert!(
        dl.items
            .iter()
            .any(|i| matches!(i, DisplayListItem::Text { .. })),
        "premise: the link's text is painted"
    );
    assert!(
        !dl.items.iter().any(|i| matches!(
            i,
            DisplayListItem::Hyperlink { .. } | DisplayListItem::LinkTarget { .. }
        )),
        "a screen has no use for them"
    );
}
