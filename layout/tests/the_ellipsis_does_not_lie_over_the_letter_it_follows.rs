//! The ellipsis of `text-overflow: ellipsis` follows the letters that stay; it does not lie over one of them.
//!
//! The cut was made at the end of the last kept letter's ADVANCE, and what it hides is what starts at or past
//! that edge. The line puts the next letter at that advance plus the kerning of the pair plus the
//! letter-spacing. A pair kerned (or a text spaced) closer put the next letter left of the edge: it was not
//! hidden, and the ellipsis was painted over it. AzShow's phone header, a bold title in flora's Garamond in a
//! box too narrow for it, read "Handed over by the sy" with the first two dots of the ellipsis drawn over the
//! y.
//!
//! The first two tests use the mock faces of `tests/fonts` (`azul-mock-kern.ttf`: every glyph 500 units, `A V`
//! kerned by -200; `Azul Mock Mono` with a negative `letter-spacing`), where every number is exact. The
//! sweeps use the face of the header, the Garamond that flora bundles, and its title: every box width of a
//! sweep puts the cut at another letter, so a sweep meets whatever pairs the face kerns. The check: the
//! letters that stay end (where the layout puts the letter after them) at or before the ellipsis; the glyphs
//! painted in a box wide enough for all of the title give those places.
//!
//! No system font is read: the mock faces and the bundled Garamond are in every font manager.
//!
//! Not compiled by the author (house rule).

use crate::text_rig::{self, Painted};

/// The glyph ids of the kern face (`azul-mock-kern.ttf`): `gid = code point - 0x1F`.
const X: u32 = 89;
const A: u32 = 34;
const V: u32 = 55;

/// A line that clips instead of wrapping.
const LINE: &str = "white-space: nowrap; overflow: hidden;";
/// The title of AzShow's phone header, and the style the location bar sets it in.
const TITLE: &str = "Handed over by the system";
const HEADER: &str = "font-size: 26px; font-weight: 700;";
const GARAMOND: &str = "EB Garamond";

/// The glyphs painted for `text` in a block `width` wide set in `family` at 20 px with `css` (and a line that
/// clips instead of wrapping).
fn glyphs_of(family: &str, width: f32, css: &str, text: &str) -> Vec<Painted> {
    let mut lw = text_rig::window();
    let dom = text_rig::page(family, &format!("width: {width}px; {LINE} {css}"), text);
    text_rig::painted(&text_rig::lay_out(&mut lw, dom, 1000.0))
}

/// How many glyphs the line with an ellipsis paints as the line that clips does: the ones that stay.
fn kept_of(clipped: &[Painted], ellipsed: &[Painted]) -> usize {
    clipped
        .iter()
        .zip(ellipsed)
        .take_while(|(c, e)| c == e)
        .count()
}

#[test]
fn the_letter_after_a_kerned_pair_is_hidden_and_the_ellipsis_starts_where_it_stood() {
    // `A V` is kerned by 200 units: at 20 px the letters are 10 px wide and V stands 6 px after A, not 10.
    // In a box 70 wide the ellipsis (three full stops of 10 px: the face has no U+2026) leaves room for what
    // ends by 40: x x x A, whose pen ends at 36. The cut at the end of A's ADVANCE stood at 40; V, at 36, was
    // not hidden and was painted under the first of the dots.
    let text = "xxxAVxxxx";
    let clipped = glyphs_of(text_rig::KERN, 70.0, "text-overflow: clip;", text);
    let ellipsed = glyphs_of(text_rig::KERN, 70.0, "text-overflow: ellipsis;", text);
    let ids = |gs: &[Painted]| gs.iter().map(|g| g.id).collect::<Vec<u32>>();
    assert_eq!(ids(&clipped), [X, X, X, A, V, X, X, X, X], "premise: the clipped line paints every letter");
    assert!(
        (clipped[4].x - clipped[3].x - 6.0).abs() < 0.01,
        "premise: V stands 6 px after A, the pair kerned by 4 px: {clipped:?}"
    );
    assert_eq!(&ids(&ellipsed)[..4], [X, X, X, A], "premise: the cut falls between A and V: {ellipsed:?}");
    assert!(
        ellipsed.iter().all(|g| g.id != V),
        "the V that the cut hides is not painted under the ellipsis: {ellipsed:?}"
    );
    let kept = kept_of(&clipped, &ellipsed);
    assert_eq!(kept, 4, "x x x A stay: {ellipsed:?}");
    assert!(
        (ellipsed[kept].x - clipped[kept].x).abs() < 0.01,
        "the ellipsis starts where the layout put the V ({}), not where A's advance ends: {ellipsed:?}",
        clipped[kept].x
    );
}

#[test]
fn the_letter_after_text_spaced_closer_is_hidden_and_the_ellipsis_starts_where_it_stood() {
    // `Azul Mock Mono` at 20 px: 10 px a glyph; `letter-spacing: -2px` puts the letters 8 apart. In a box 50
    // wide the ellipsis (three full stops) leaves room for what ends by 20: two letters; the third stands at
    // 16, and a cut at the end of the second's ADVANCE (18) left it painted.
    let text = "abcdefghij";
    let css = "letter-spacing: -2px;";
    let clipped = glyphs_of(text_rig::MONO, 50.0, &format!("{css} text-overflow: clip;"), text);
    let ellipsed = glyphs_of(text_rig::MONO, 50.0, &format!("{css} text-overflow: ellipsis;"), text);
    assert!(
        (clipped[2].x - 16.0).abs() < 0.01,
        "premise: the letters stand 8 px apart: {clipped:?}"
    );
    let third = clipped[2].id;
    assert!(
        ellipsed.iter().all(|g| g.id != third),
        "the third letter, which the cut hides, is not painted under the ellipsis: {ellipsed:?}"
    );
    let kept = kept_of(&clipped, &ellipsed);
    assert_eq!(kept, 2, "two letters stay: {ellipsed:?}");
    assert!(
        (ellipsed[kept].x - clipped[kept].x).abs() < 0.01,
        "the ellipsis starts where the layout put the third letter ({}): {ellipsed:?}",
        clipped[kept].x
    );
}

/// For every box width from 40 px to `widest` in steps of 4: no glyph that stays reaches past where the
/// ellipsis starts, and the ellipsis starts where the layout would have put the next letter.
fn assert_no_letter_lies_under_the_ellipsis(family: &str, css: &str, widest: u16) {
    let whole = glyphs_of(family, 1000.0, &format!("{css} text-overflow: clip;"), TITLE);
    assert!(whole.len() >= TITLE.len() - 3, "the whole title is painted: {whole:?}");
    let mut cut_boxes = 0_u32;
    for step in 0..=(widest.saturating_sub(40) / 4) {
        let width = 40.0 + 4.0 * f32::from(step);
        let ellipsed = glyphs_of(family, width, &format!("{css} text-overflow: ellipsis;"), TITLE);
        let kept = kept_of(&whole, &ellipsed);
        if kept == whole.len() {
            continue;
        }
        cut_boxes += 1;
        let ellipsis = &ellipsed[kept..];
        assert!(kept > 0 && !ellipsis.is_empty(), "width {width}: a cut line: {ellipsed:?}");
        let starts = ellipsis[0].x;
        for i in 0..kept {
            // Where the layout puts the glyph after glyph `i` is where glyph `i` ends.
            let ends = whole[i + 1].x;
            assert!(
                ends <= starts + 0.1,
                "width {width} ({family}, {css}): glyph {i} {:?} ends at {ends} but the ellipsis starts at \
                 {starts}: a glyph the cut hides is painted under it. Stays {:?}, ellipsis {ellipsis:?}",
                whole[i],
                &ellipsed[..kept],
            );
        }
        assert!(
            (starts - whole[kept].x).abs() < 0.1,
            "width {width} ({family}, {css}): the ellipsis starts at {starts}, where the layout puts the next \
             letter is {}: {ellipsed:?}",
            whole[kept].x
        );
    }
    assert!(cut_boxes >= 15, "the sweep cuts the title in most boxes ({family}, {css}): {cut_boxes}");
}

#[test]
fn a_bold_header_in_flora_garamond_keeps_no_letter_under_its_ellipsis() {
    // AzShow's phone header: the face's own kerning, bold, at the size of the location bar's name.
    assert_no_letter_lies_under_the_ellipsis(GARAMOND, HEADER, 300);
}

#[test]
fn a_regular_line_in_flora_garamond_keeps_no_letter_under_its_ellipsis() {
    assert_no_letter_lies_under_the_ellipsis(GARAMOND, "font-size: 14px;", 160);
}
