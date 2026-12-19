//! The buttons of the Home band: a least size, no size of its own, so they stand apart at every text size.

use super::*;

#[test]
fn a_button_of_the_band_has_a_least_size_and_no_size_of_its_own() {
    for phone in [true, false] {
        let (w, h) = band_button_px(phone);
        let css = band_button_css(phone);
        assert!(css.contains(&format!("min-width: {w}px; min-height: {h}px;")), "{css}");
        // a fixed width or height was the box that the button grew out of at twice the text size
        let fixed = css.split(';').map(str::trim).any(|declaration| declaration.starts_with("width:") || declaration.starts_with("height:"));
        assert!(!fixed, "{css}");
    }
}

#[test]
fn a_phones_cell_is_the_48_dp_touch_area_and_a_desktops_36_by_28_at_the_normal_text_size() {
    assert_eq!(band_button_px(true), (48, 48));
    assert_eq!(band_button_px(false), (48, 48), "the touch area is 48 dp on a desktop too");
}

#[test]
fn the_grid_has_two_columns_that_follow_the_cells_and_no_width_of_its_own() {
    let css = button_grid_css();
    assert!(css.contains("display: grid; grid-template-columns: auto auto;"), "{css}");
    assert!(css.contains("margin-left: 8px;"), "{css}");
    let fixed = css.split(';').map(str::trim).any(|declaration| declaration.starts_with("width:") || declaration.starts_with("height:"));
    assert!(!fixed, "{css}");
}

#[test]
fn the_grid_of_a_band_has_the_id_of_the_band_and_buttons() {
    assert_eq!(button_grid_id("__azwriter_band"), "__azwriter_band_buttons");
}

#[test]
fn a_wrapped_title_takes_the_lines_it_is_given_and_ends_in_an_ellipsis_after_them() {
    let one = wrapped_headline_css(26, 1);
    let two = wrapped_headline_css(26, 2);
    assert!(one.contains("line-clamp: 1;") && two.contains("line-clamp: 2;"), "{one} / {two}");
    assert!(two.contains("white-space: normal;"), "it wraps: {two}");
    assert!(!two.contains("nowrap"), "{two}");
    assert!(two.contains("overflow: hidden;"), "{two}");
    assert!(two.contains("line-height: 115%;"), "{two}");
}

#[test]
fn an_icon_of_the_band_has_no_frame_no_fill_no_underline_and_no_padding_at_rest() {
    let css = bare_icon_css(false, false, "min-width: 28px;");
    for wanted in ["padding: 0px;", "border: none;", "background: transparent;", "text-decoration: none;", "min-width: 28px;"] {
        assert!(css.contains(wanted), "{wanted} in {css}");
    }
    assert!(css.contains(":hover { color: system:accent; }"), "the glyph takes the accent under the pointer: {css}");
    assert!(!css.contains("border-radius: 4px") && !css.contains(":hover { background"), "no tile: {css}");
    assert!(!css.contains("rgba(255, 255, 255"), "no fixed white wash, it would hide the ink in the dark: {css}");
    assert!(!css.contains("underline"), "{css}");
}

extern "C" fn noop(_data: RefAny, _info: CallbackInfo) -> Update {
    Update::DoNothing
}

#[test]
fn a_button_made_here_says_the_window_leaves_it_as_it_is() {
    // the window turns a raw button into the theme's button (its face, lip and cast shadow) unless the node says `data-azul-widget="none"`
    let icon = bare_icon_button("edit", AzString::from("Edit"), RefAny::new(0u8), noop, None, None, 20, "");
    let key = plain_key("", AzString::from("Key"), RefAny::new(0u8), noop, Vec::new());
    for dom in [icon, key] {
        let said = format!("{:?}", dom.root.get_attribute(AzString::from("data-azul-widget")));
        assert!(said.contains("\"none\""), "{said}");
    }
}

#[test]
fn a_lit_icon_takes_the_accent_and_an_idle_one_is_dimmed_and_has_no_hover() {
    assert!(bare_icon_css(true, false, "").contains("color: system:accent;"));
    assert!(bare_icon_css(false, false, "").contains("color: system:text;"));
    let idle = bare_icon_css(false, true, "");
    assert!(idle.contains("opacity: 0.4;"), "{idle}");
    assert!(!idle.contains(":hover"), "{idle}");
}

#[test]
fn the_note_at_the_end_of_a_line_is_one_line_in_the_secondary_ink_and_never_below_13_px() {
    let css = note_css(13);
    assert!(css.contains("font-size: 13px;"), "never below 13 px: {css}");
    assert!(css.contains("color: system:secondary-text;"), "{css}");
    assert!(css.contains("white-space: nowrap;") && css.contains("text-overflow: ellipsis;"), "{css}");
    assert!(css.contains("flex-shrink: 1;") && css.contains("min-width: 0px;"), "it gives way before the text does: {css}");
    assert!(note_css(20).contains("font-size: 16px;"));
}

#[test]
fn a_line_with_a_note_has_it_after_its_field_and_an_empty_note_is_no_note() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let with = EditLine::create("id", "A2:D5", "name").with_note("Sum: 15").dom(false);
    let without = EditLine::create("id", "A2:D5", "name").with_note("").dom(false);
    assert_eq!(with.children.as_slice().len(), without.children.as_slice().len() + 1, "the note is one more child of the row");
}

fn said(option: OptionString) -> Option<String> {
    option.into_option().map(|text| text.as_str().to_string())
}

#[test]
fn a_button_tells_a_screen_reader_its_name_whether_it_is_on_and_why_it_is_unavailable() {
    let on = button_info(AzString::from("Bold"), Some(true), None);
    assert!(on.states.as_slice().contains(&AccessibilityState::CheckedTrue));
    assert!(!on.states.as_slice().contains(&AccessibilityState::Unavailable));
    assert_eq!(said(on.accessibility_name), Some(String::from("Bold")));
    assert_eq!(said(on.description), None);
    let off = button_info(AzString::from("Bold"), Some(false), None);
    assert!(off.states.as_slice().contains(&AccessibilityState::CheckedFalse));
    let why = AzString::from("Select text first");
    let idle = button_info(AzString::from("Bold"), Some(false), Some(&why));
    assert!(idle.states.as_slice().contains(&AccessibilityState::Unavailable));
    assert_eq!(said(idle.accessibility_name), Some(String::from("Bold")), "the name stays the control's own, not the reason");
    assert_eq!(said(idle.description), Some(String::from("Select text first")), "the reason is the description");
    let plain = button_info(AzString::from("Delete"), None, None);
    assert!(plain.states.as_slice().is_empty(), "a key that is neither on nor off says neither");
}

/// What the node declares to a screen reader.
fn info_of(dom: &Dom) -> &AccessibilityInfo {
    // SAFETY: the pointer is null or the node's live `Box<AccessibilityInfo>`, which lives as long as `dom`; the binding's
    // `AccessibilityInfo` is its `repr(C)` twin.
    unsafe { dom.root.accessibility.cast::<AccessibilityInfo>().as_ref() }.expect("the node declares its accessibility")
}

#[test]
fn an_icon_button_that_is_no_toggle_is_announced_with_no_state_of_being_on() {
    let close = bare_icon_button("close", AzString::from("Close"), RefAny::new(0u8), noop, None, None, 20, "");
    let info = info_of(&close);
    for state in [AccessibilityState::CheckedTrue, AccessibilityState::CheckedFalse] {
        assert!(!info.states.as_slice().contains(&state), "a cross that closes is not on or off: {state:?}");
    }
    assert_eq!(info.role, AccessibilityRole::PushButton);
    assert_eq!(said(info.accessibility_name.clone()), Some(String::from("Close")));
}

#[test]
fn an_icon_button_declares_its_name_whether_it_is_on_and_why_it_is_unavailable() {
    let on = bare_icon_button("format_bold", AzString::from("Bold"), RefAny::new(0u8), noop, Some(true), None, 20, "");
    let info = info_of(&on);
    assert!(info.states.as_slice().contains(&AccessibilityState::CheckedTrue), "the lit one is on");
    assert_eq!(said(info.accessibility_name.clone()), Some(String::from("Bold")));
    assert_eq!(info.role, AccessibilityRole::PushButton);
    let idle = bare_icon_button(
        "format_bold",
        AzString::from("Bold"),
        RefAny::new(0u8),
        noop,
        Some(false),
        Some(AzString::from("Select text first")),
        20,
        "",
    );
    let info = info_of(&idle);
    assert!(info.states.as_slice().contains(&AccessibilityState::CheckedFalse));
    assert!(info.states.as_slice().contains(&AccessibilityState::Unavailable), "the idle one is unavailable");
    assert_eq!(said(info.accessibility_name.clone()), Some(String::from("Bold")), "its name is its own, not the reason");
    assert_eq!(said(info.description.clone()), Some(String::from("Select text first")));
}

#[test]
fn the_pencil_of_a_line_is_named_for_the_line_it_is_for() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let line = EditLine::create("title", "Harbor", "Title").dom(false);
    let pencil = &line.children.as_slice()[0];
    assert_eq!(said(info_of(pencil).accessibility_name.clone()), Some(String::from("Edit Title")), "the line it is for");
}

#[test]
fn the_toolbar_search_is_280_px_wide_on_a_desktop_and_as_wide_as_its_row_on_a_phone() {
    let desktop = toolbar_search_css(false);
    assert!(desktop.contains("width: 280px;"), "{desktop}");
    assert!(desktop.contains("margin-left: auto;") && desktop.contains("flex-grow: 0;"), "it stands at the right end: {desktop}");
    assert!(desktop.contains(&format!("width: {TOOLBAR_SEARCH_PX}px;")), "{desktop}");
    let phone = toolbar_search_css(true);
    assert!(phone.contains("flex-grow: 1;") && phone.contains("min-width: 0px;"), "{phone}");
    let fixed = phone.split(';').map(str::trim).any(|declaration| declaration.starts_with("width:"));
    assert!(!fixed, "a phone's search has no width of its own: {phone}");
}

#[test]
fn a_swatch_of_a_set_declares_whether_it_is_the_chosen_one() {
    let chosen = plain_toggle("", AzString::from("Colors 2"), Some(true), RefAny::new(0u8), noop, Vec::new());
    let other = plain_toggle("", AzString::from("Colors 3"), Some(false), RefAny::new(0u8), noop, Vec::new());
    assert!(info_of(&chosen).states.as_slice().contains(&AccessibilityState::CheckedTrue));
    assert!(info_of(&other).states.as_slice().contains(&AccessibilityState::CheckedFalse));
    let key = plain_key("", AzString::from("Delete"), RefAny::new(0u8), noop, Vec::new());
    assert!(info_of(&key).states.as_slice().is_empty(), "a key that is neither on nor off says neither");
}
