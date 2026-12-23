use crate::model::{
    box_scale, clamped_preview_size, grown, grown_by, Density, PaneWhen, Settings, SidebarMode, MAX_BOX_SCALE, PREVIEW_SIZE_MAX,
    TOUCH_ROW_PX,
};

/// Every app starts as the rail: a settings file that says nothing about the sidebar (the files of
/// the builds before it, which kept a yes or no for the navigation pane) opens the rail.
#[test]
fn a_settings_file_without_the_sidebar_starts_as_the_rail() {
    let old: Settings = serde_json::from_str(r#"{"navigation_pane": true, "preview_pane": false}"#)
        .expect("an old file still reads");
    assert_eq!(old.sidebar, SidebarMode::Rail);
    assert_eq!(old.pane_when, PaneWhen::Auto, "an old switch for the preview says nothing any more");
    assert_eq!(Settings::default().sidebar, SidebarMode::Rail);
}

/// The three states round trip by their names, so a file written by one window reads in another.
#[test]
fn the_sidebar_states_round_trip_by_name() {
    for (mode, name) in [
        (SidebarMode::Expanded, "expanded"),
        (SidebarMode::Rail, "rail"),
        (SidebarMode::Handle, "handle"),
    ] {
        let settings = Settings {
            sidebar: mode,
            ..Settings::default()
        };
        let text = serde_json::to_string(&settings).expect("settings write");
        assert!(text.contains(&format!("\"sidebar\":\"{name}\"")), "{text}");
        let back: Settings = serde_json::from_str(&text).expect("settings read");
        assert_eq!(back.sidebar, mode);
    }
}

/// The View tab's Navigation pane opens the sidebar and closes it to the rail (never to the
/// handle, which only the sidebar's own control asks for).
#[test]
fn the_navigation_pane_toggle_swaps_expanded_and_rail() {
    let mut settings = Settings::default();
    assert!(!settings.navigation_pane());
    settings.toggle_navigation_pane();
    assert_eq!(settings.sidebar, SidebarMode::Expanded);
    assert!(settings.navigation_pane());
    settings.toggle_navigation_pane();
    assert_eq!(settings.sidebar, SidebarMode::Rail);
    settings.sidebar = SidebarMode::Handle;
    settings.toggle_navigation_pane();
    assert_eq!(settings.sidebar, SidebarMode::Expanded, "from the handle it opens");
}

/// A pane size from the settings file is capped, never trusted: a number that is no size is the
/// widget's default (0), a size beyond the limit is the limit.
#[test]
fn a_preview_size_from_the_file_is_capped() {
    assert_eq!(clamped_preview_size(0.0), 0.0);
    assert_eq!(clamped_preview_size(320.0), 320.0);
    assert_eq!(clamped_preview_size(-5.0), 0.0);
    assert_eq!(clamped_preview_size(f32::NAN), 0.0);
    assert_eq!(clamped_preview_size(f32::INFINITY), 0.0);
    assert_eq!(clamped_preview_size(1.0e9), PREVIEW_SIZE_MAX);
}

/// Where a finger points (a phone) the rows of the folder view are 48 px, whatever density the user chose for the
/// pointer of a desktop; a desktop keeps the density's own.
#[test]
fn a_touch_screens_rows_are_a_fingers_size_whatever_the_density() {
    assert_eq!(TOUCH_ROW_PX, 48.0);
    for density in [Density::Compact, Density::Normal, Density::Comfortable] {
        assert_eq!(density.row_px_for(true, 1.0), 48.0);
        assert_eq!(density.row_px_for(false, 1.0), density.row_px());
    }
}

/// At the default text size a box keeps its height; every step above it grows a box by the lines of text it holds
/// (a text of 1.3 times the size is 5.25 px taller a line, 2.0 times 17.5 px), and a smaller text, a number that is no
/// scale and a scale beyond the cap leave the lines where they were or stop at the cap.
#[test]
fn a_box_grows_with_the_text_it_holds() {
    assert_eq!(grown(25.0, 1.0, 1.0), 25.0);
    assert!((grown(25.0, 1.0, 1.3) - 30.25).abs() < 1.0e-3, "{}", grown(25.0, 1.0, 1.3));
    assert_eq!(grown(25.0, 1.0, 2.0), 42.5);
    assert_eq!(grown(56.0, 2.0, 2.0), 56.0 + 35.0, "two lines of text grow twice as much");
    assert_eq!(grown(25.0, 1.0, 0.8), 25.0, "a smaller text keeps its lines");
    assert_eq!(grown(25.0, 1.0, f32::NAN), 25.0);
    assert_eq!(grown(25.0, 1.0, f32::INFINITY), 25.0);
    assert_eq!(grown(25.0, 1.0, 4.0), grown(25.0, 1.0, MAX_BOX_SCALE));
    assert_eq!(box_scale(0.5), 1.0);
    assert_eq!(box_scale(1.3), 1.3);
    assert_eq!(box_scale(4.0), MAX_BOX_SCALE);
}

/// A desktop's row follows its density and the text; a touch row is at least a finger's size and the text outgrows it
/// only past that (a 48 px row holds a text of twice the size).
#[test]
fn a_row_grows_with_the_text_and_a_touch_row_is_never_smaller_than_a_finger() {
    assert_eq!(Density::Normal.row_px_for(false, 2.0), 42.5);
    assert_eq!(Density::Compact.row_px_for(false, 2.0), 38.5);
    assert!((Density::Comfortable.row_px_for(false, 1.3) - 36.25).abs() < 1.0e-3);
    for scale in [1.0, 1.3, 2.0] {
        assert_eq!(Density::Normal.row_px_for(true, scale), 48.0, "at {scale}");
    }
    assert_eq!(Density::Comfortable.row_px_for(true, 3.0), 31.0 + 35.0, "past a finger's size the text decides");
    assert_eq!(Density::Normal.row_px_for(false, 0.5), Density::Normal.row_px());
}

/// A row that stacks a glyph and a line of text of fixed px sizes (the Content layout's icon and kind line, an icon cell's
/// icon over its name) grows by what both add for every step of the text scale: the engine scales an icon glyph's
/// font size as it scales a text's, the box in px stays. At the default text size nothing grows, and the cap holds.
#[test]
fn a_box_that_stacks_a_glyph_and_a_line_grows_by_both() {
    assert_eq!(grown_by(56.0, 48.8, 1.0), 56.0);
    assert!((grown_by(56.0, 48.8, 2.0) - 104.8).abs() < 1.0e-3, "{}", grown_by(56.0, 48.8, 2.0));
    assert!((grown_by(56.0, 48.8, 1.3) - 70.64).abs() < 1.0e-3);
    assert_eq!(grown_by(56.0, 48.8, 0.5), 56.0, "a smaller text keeps the box");
    assert_eq!(grown_by(56.0, 48.8, 9.0), grown_by(56.0, 48.8, MAX_BOX_SCALE));
    assert_eq!(grown(25.0, 2.0, 2.0), grown_by(25.0, 2.0 * 17.5, 2.0), "a line count is a step of lines of text");
}
