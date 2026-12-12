//! Where AzMaps puts what floats on the map: the top, the sheet's heights, the form of the window.

use super::*;

fn frame(width: f32, height: f32, top_inset: f32, keyboard: f32) -> Frame {
    Frame {
        size: (width, height),
        insets: Insets::new(top_inset, 0.0, 0.0, 0.0, keyboard),
        title: kit::TitleInsets { left: 0.0, right: 0.0, height: 28.0 },
        text_scale: 1.0,
        wide: flow::is_wide(width),
        narrow: azul_appkit::look::narrow(width),
    }
}

fn frame_at(text_scale: f32) -> Frame {
    Frame { text_scale, ..frame(411.0, 914.0, 48.0, 0.0) }
}

#[test]
fn a_window_from_560_px_is_wide_and_a_phone_upright_is_not() {
    assert!(frame(1280.0, 800.0, 0.0, 0.0).wide());
    assert!(frame(914.0, 411.0, 0.0, 0.0).wide(), "a phone on its side has the panel");
    assert!(!frame(411.0, 914.0, 48.0, 0.0).wide());
}

#[test]
fn what_floats_stands_under_the_window_controls_on_a_desktop_and_the_status_bar_on_a_phone() {
    assert_eq!(frame(1280.0, 800.0, 0.0, 0.0).top(), 44.0, "40 px for the controls and a gap");
    let tall_controls = Frame { title: kit::TitleInsets { left: 78.0, right: 0.0, height: 46.0 }, ..frame(1280.0, 800.0, 0.0, 0.0) };
    assert_eq!(tall_controls.top(), 50.0, "a title bar taller than 40 px lifts it");
    assert_eq!(frame(411.0, 914.0, 48.0, 0.0).top(), 48.0, "under the status bar and the cutout");
    assert_eq!(frame(411.0, 914.0, 0.0, 0.0).top(), 8.0, "a phone with no inset keeps a gap");
    // a desktop window narrower than the panel's width: its controls (macOS's lights at the left) keep their strip over the bar
    let narrow_desktop = Frame { title: kit::TitleInsets { left: 78.0, right: 0.0, height: 28.0 }, ..frame(500.0, 700.0, 0.0, 0.0) };
    assert!(!narrow_desktop.wide());
    assert_eq!(narrow_desktop.top(), 44.0, "under the window's controls, as in the wide layout");
}

#[test]
fn the_notice_is_a_short_bar_beside_the_panel_and_a_full_bar_above_a_phones_sheet() {
    // a desktop: 360 px wide, centred on the map between the panel and the keys (the panel and its gap cover 362 px, the keys 84)
    let room = 1280.0 - PANEL_COVER - KEYS_COVER;
    assert_eq!(toast_place(true, PANEL_COVER, 1280.0, 0.0), format!("left: {:.0}px; width: 360px; bottom: 70px;", PANEL_COVER + (room - 360.0) / 2.0));
    // the panel folded away: centred on the map that is free (the keys at the right keep their strip)
    assert_eq!(toast_place(true, 0.0, 1280.0, 0.0), format!("left: {:.0}px; width: 360px; bottom: 70px;", (1280.0 - KEYS_COVER - 360.0) / 2.0));
    // a window with little room beside the panel: the notice is no wider than the room
    assert_eq!(
        toast_place(true, PANEL_COVER, 560.0, 0.0),
        format!("left: {:.0}px; width: {:.0}px; bottom: 70px;", PANEL_COVER, 560.0 - PANEL_COVER - KEYS_COVER)
    );
    // a phone: between the map's sides, 70 px above the sheet
    assert_eq!(toast_place(false, 0.0, 411.0, 168.0), "left: 12px; right: 84px; bottom: 238px;");
}

#[test]
fn the_sheets_heights_are_the_peek_half_the_screen_and_the_screen_less_the_bar() {
    let _words = crate::l10n::in_english();
    let f = frame(411.0, 914.0, 48.0, 0.0);
    assert_eq!(sheet_height(SheetDetent::Peek, &f), PEEK_HEIGHT);
    assert_eq!(sheet_height(SheetDetent::Half, &f), 457.0);
    let full = sheet_height(SheetDetent::Full, &f);
    assert_eq!(full, 914.0 - (48.0 + f.top_room()), "the search bar stays in sight above the full sheet");
}

#[test]
fn a_short_screen_keeps_the_sheets_heights_in_order() {
    let _words = crate::l10n::in_english();
    let f = frame(360.0, 400.0, 24.0, 0.0);
    let (peek, half, full) = (
        sheet_height(SheetDetent::Peek, &f),
        sheet_height(SheetDetent::Half, &f),
        sheet_height(SheetDetent::Full, &f),
    );
    assert!(peek <= half && half <= full && full <= 400.0, "{peek} {half} {full}");
}

#[test]
fn the_numbers_of_the_default_text_size_are_the_constants() {
    let f = frame_at(1.0);
    assert_eq!((f.scale(), f.bar_height(), f.peek_height()), (1.0, BAR_HEIGHT, PEEK_HEIGHT));
    assert_eq!(f.top_room(), BAR_HEIGHT + 2.0 * BAR_GAP);
    assert_eq!(f.chips_height(), 44.0);
}

#[test]
fn a_bigger_text_makes_the_bar_and_the_peek_taller_by_part_of_its_growth() {
    let _words = crate::l10n::in_english();
    // 1.3: 56 * (1 + 0.6 * 0.3) = 66.08, 168 * 1.18 = 198.24; 2.0: 56 * 1.6 = 89.6, 168 * 1.6 = 268.8
    assert_eq!((frame_at(1.3).bar_height(), frame_at(1.3).peek_height()), (66.0, 198.0));
    assert_eq!((frame_at(2.0).bar_height(), frame_at(2.0).peek_height()), (90.0, 269.0));
    assert_eq!(frame_at(2.0).top_room(), 90.0 + 2.0 * BAR_GAP);
    assert_eq!((frame_at(1.3).chips_height(), frame_at(2.0).chips_height()), (52.0, 70.0));
    // the keys above the sheet follow the peek: the sheet's own height at its peek is the number
    assert_eq!(sheet_height(SheetDetent::Peek, &frame_at(2.0)), 269.0);
}

#[test]
fn a_smaller_text_a_text_past_the_cap_and_no_number_are_kept_in_range() {
    // a small text size makes nothing smaller (a finger does not shrink)
    assert_eq!((frame_at(0.8).scale(), frame_at(0.8).peek_height()), (1.0, PEEK_HEIGHT));
    // the engine's range runs to 4.0: the numbers stop at the cap
    assert_eq!(frame_at(4.0).scale(), MAX_TEXT_SCALE);
    assert_eq!(frame_at(99.0).peek_height(), frame_at(MAX_TEXT_SCALE).peek_height());
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(frame_at(bad).scale(), 1.0, "{bad}");
    }
}

#[test]
fn a_peek_that_grew_leaves_room_for_the_map_on_a_short_window() {
    let _words = crate::l10n::in_english();
    // a phone on a short window at the largest text: the sheet at its peek is under half of the window
    let f = Frame { text_scale: MAX_TEXT_SCALE, ..frame(360.0, 640.0, 0.0, 0.0) };
    assert!(sheet_height(SheetDetent::Peek, &f) < 0.5 * 640.0, "{}", sheet_height(SheetDetent::Peek, &f));
}
