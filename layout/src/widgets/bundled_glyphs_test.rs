//! The text a built-in widget writes itself is drawn by the faces azul bundles.
//!
//! A DOM whose text a face in memory draws needs no system font: the first layout of an app that bundles its faces does not wait for
//! the scan of every font of the machine (`text3::cache::missing_coverage_faces`). One character in a widget that no bundled face has
//! (a black triangle, a dot, a check mark written as text) makes every DOM that holds the widget wait on a start without a font cache:
//! the iOS Simulator waited 20 to 265 ms, and every wait was the U+25B2 of a time picker or a sorted table. A symbol is drawn from the
//! icon font (`Dom::create_icon`: its code points are private-use ones, the icon font's) or with a character the UI face has
//! (`text3::ui_fonts::eb_garamond_ranges`: Latin-1, the typographic punctuation, `↑` `↓` `−`).
//!
//! The sweep covers the text of the DOM of every widget with its defaults (`all_widget_doms_for_lint`) and the variants that write a
//! symbol: the sorted header of a table, the side panel of a wizard.

use azul_core::dom::{Dom, NodeType};

use crate::text3::ui_fonts::eb_garamond_ranges;

/// Whether a face azul bundles draws `c`, or no face is asked for it (whitespace, controls and default-ignorable characters).
fn drawn_by_bundled_faces(c: char, ranges: &[rust_fontconfig::UnicodeRange]) -> bool {
    let code = u32::from(c);
    let icon_font = (0xE000..=0xF8FF).contains(&code);
    icon_font || !crate::text3::cache::needs_own_glyph(c) || ranges.iter().any(|r| (r.start..=r.end).contains(&code))
}

/// The characters of the text nodes of `dom` (and its descendants) that no bundled face draws.
fn undrawn_characters(dom: &Dom, ranges: &[rust_fontconfig::UnicodeRange], out: &mut Vec<char>) {
    if let NodeType::Text(text) = dom.root.get_node_type() {
        for c in text.as_ref().as_str().chars() {
            if !drawn_by_bundled_faces(c, ranges) && !out.contains(&c) {
                out.push(c);
            }
        }
    }
    for child in dom.children.as_ref() {
        undrawn_characters(child, ranges, out);
    }
}

/// The names of the icons of `dom` (and its descendants).
fn icons(dom: &Dom, out: &mut Vec<String>) {
    if let NodeType::Icon(name) = dom.root.get_node_type() {
        out.push(name.as_ref().as_str().to_string());
    }
    for child in dom.children.as_ref() {
        icons(child, out);
    }
}

/// What a widget writes on purpose in a face of the system: `(widget, character, why)`.
const IN_THE_SYSTEM_FONT: &[(&str, char, &str)] = &[(
    "tab_overview",
    '\u{2303}',
    "the shortcut keys of the overview are set in `system:ui` on purpose: the UI hand has no control, command or shift key symbols",
)];

#[test]
fn every_widget_writes_only_characters_the_bundled_faces_draw() {
    let ranges = eb_garamond_ranges();
    let mut found: Vec<String> = Vec::new();
    for (name, dom) in super::all_widget_doms_for_lint() {
        let mut undrawn = Vec::new();
        undrawn_characters(&dom, &ranges, &mut undrawn);
        for c in undrawn {
            if IN_THE_SYSTEM_FONT.iter().any(|(widget, allowed, _)| *widget == name && *allowed == c) {
                continue;
            }
            found.push(format!("{name}: U+{:04X} {c:?}", u32::from(c)));
        }
    }
    assert!(
        found.is_empty(),
        "text no bundled face draws, in the DOM a widget builds (draw a symbol from the icon font with `Dom::create_icon`, or with a \
         character `eb_garamond_ranges` has): {found:#?}"
    );
}

#[test]
fn the_exceptions_are_widgets_the_sweep_knows() {
    let names: Vec<&str> = super::all_widget_doms_for_lint().into_iter().map(|(name, _)| name).collect();
    for (widget, _, why) in IN_THE_SYSTEM_FONT {
        assert!(names.contains(widget), "{widget} is not a widget of the sweep ({why})");
    }
}

#[test]
fn the_side_panel_of_a_wizard_marks_its_steps_with_icons() {
    use crate::widgets::wizard_layout::{WizardLayout, WizardLayoutStyle};
    use azul_css::{AzString, StringVec};

    let steps = StringVec::from_vec(vec![AzString::from("Address"), AzString::from("Server"), AzString::from("Done")]);
    let dom = WizardLayout::create(AzString::from("Add account"), steps)
        .with_style(WizardLayoutStyle::SidePanel)
        .with_current_step(1)
        .dom();
    let mut undrawn = Vec::new();
    undrawn_characters(&dom, &eb_garamond_ranges(), &mut undrawn);
    assert!(undrawn.is_empty(), "the done, current and coming steps are marked with characters no bundled face draws: {undrawn:?}");

    // One icon for each step, none of them text.
    let mut marks = Vec::new();
    icons(&dom, &mut marks);
    for wanted in ["check", "circle", "radio_button_unchecked"] {
        assert!(marks.iter().any(|m| m == wanted), "no `{wanted}` mark among {marks:?}");
    }
}

#[test]
fn the_sort_arrows_of_a_table_header_are_characters_the_ui_face_has() {
    use crate::widgets::data_table::{header_label, DataTableSortDirection};

    let ranges = eb_garamond_ranges();
    for direction in [DataTableSortDirection::Ascending, DataTableSortDirection::Descending] {
        for keys in [1, 3] {
            let label = header_label("Amount", Some((0, direction)), keys);
            let undrawn: Vec<char> = label.chars().filter(|c| !drawn_by_bundled_faces(*c, &ranges)).collect();
            assert!(undrawn.is_empty(), "{label:?} holds characters no bundled face draws: {undrawn:?}");
        }
    }
}

#[test]
fn the_arrows_of_the_time_picker_are_characters_the_ui_face_has() {
    // The spinner's arrows are the first and last text of its three cells.
    let ranges = eb_garamond_ranges();
    for arrow in ['\u{2191}', '\u{2193}'] {
        assert!(drawn_by_bundled_faces(arrow, &ranges), "U+{:04X}", u32::from(arrow));
    }
}
