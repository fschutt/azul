//! The shell's rules that need no window: where the sidebar starts, what the frame keeps clear of, where the status band's lanes stand
//! once the frame is padded, and that a desktop build leaves the system's bars to the engine.

use azul::{option::OptionSystemBar, widgets::SidebarState, window::SystemBar};

use super::*;

fn lane(x: f32, width: f32) -> LogicalRect {
    LogicalRect {
        origin: LogicalPosition { x, y: 0.0 },
        size: LogicalSize { width, height: 48.0 },
    }
}

fn band() -> StatusBarBand {
    StatusBarBand {
        lanes: vec![lane(10.0, 100.0), lane(200.0, 200.0)].into(),
        height: 48.0,
        width: 411.0,
    }
}

#[test]
fn a_phone_starts_with_the_drawer_shut_and_a_desktop_with_the_sidebar_open() {
    assert_eq!(initial_sidebar(true), SidebarState::Rail);
    assert_eq!(initial_sidebar(false), SidebarState::Expanded);
}

#[test]
fn a_writing_apps_band_starts_folded_on_a_phone_and_never_on_a_desktop() {
    assert!(folds_at_start(true));
    assert!(!folds_at_start(false));
}

#[test]
fn a_page_of_its_own_rises_with_the_keyboard_whoever_keeps_clear_of_the_bars() {
    let up = Insets::new(24.0, 0.0, 34.0, 0.0, 336.0);
    assert_eq!(page_insets(&up, true).lift(), 336.0);
    assert_eq!(page_insets(&up, true).top, 24.0);
    assert_eq!(page_insets(&up, false).lift(), 302.0, "the root of the window ends above the bottom bar already");
    assert_eq!(page_insets(&up, false).top, 0.0);
    assert!(page_insets(&Insets::default(), false).is_none());
    assert_eq!(origin(&up, true), (0.0, 0.0), "the page begins where the window does");
    assert_eq!(origin(&up, false), (0.0, -24.0), "the bar at the top is above the page");
    assert_eq!(origin(&Insets::default(), false), (0.0, 0.0));
}

#[test]
fn a_build_for_a_desktop_leaves_the_bars_to_the_engine() {
    assert_eq!(draws_under_the_bars(), cfg!(any(target_os = "android", target_os = "ios")));
}

#[test]
fn a_window_the_engine_insets_keeps_clear_of_nothing_but_the_keyboard() {
    let none = Insets::new(0.0, 0.0, 0.0, 0.0, 0.0);
    assert_eq!(pads(&none, false), (0.0, 0.0, 0.0));
    // the engine already insets the root by the bars: only what the keyboard covers beyond the bar is left
    let bars = Insets::new(24.0, 0.0, 24.0, 0.0, 0.0);
    assert_eq!(pads(&bars, false), (0.0, 0.0, 0.0), "the four sides are the engine's");
    let keyboard = Insets::new(24.0, 0.0, 24.0, 0.0, 324.0);
    assert_eq!(pads(&keyboard, false), (0.0, 0.0, 300.0), "less the bar the root already excludes");
}

#[test]
fn a_phone_that_draws_under_its_bars_runs_under_the_gesture_bar_and_rises_by_the_keyboard() {
    // a Pixel 8 held upright: the status bar is the tab strip's (top: not padded), the content runs under the gesture bar
    let portrait = Insets::new(48.0, 0.0, 24.0, 0.0, 0.0);
    assert_eq!(pads(&portrait, true), (0.0, 0.0, 0.0));
    // the keyboard stands on the gesture bar's place: nothing of the bar, all of the keyboard
    let typing = Insets::new(48.0, 0.0, 24.0, 0.0, 324.0);
    assert_eq!(pads(&typing, true), (0.0, 0.0, 324.0));
    // an iPhone on its side: the notch at the left, the home indicator at the bottom
    let landscape = Insets::new(0.0, 0.0, 21.0, 47.0, 0.0);
    assert_eq!(pads(&landscape, true), (47.0, 0.0, 0.0));
}

#[test]
fn a_band_is_left_as_it_is_where_nothing_pads_the_frame_at_the_sides() {
    assert_eq!(band_in_box(band(), 0.0, 0.0), band());
    assert_eq!(band_in_box(band(), -3.0, f32::NAN.min(0.0)), band(), "an inset that is none is none");
}

#[test]
fn a_band_moves_its_lanes_by_the_padding_so_the_strip_is_not_moved_twice() {
    let shifted = band_in_box(band(), 10.0, 5.0);
    let xs: Vec<f32> = shifted.lanes.as_slice().iter().map(|l| l.origin.x).collect();
    assert_eq!(xs, vec![0.0, 190.0]);
    assert_eq!(shifted.height, 48.0, "the band's height is the window's");
    assert_eq!(shifted.width, 396.0, "the box is narrower by both paddings");
    let widths: Vec<f32> = shifted.lanes.as_slice().iter().map(|l| l.size.width).collect();
    assert_eq!(widths, vec![100.0, 200.0], "a lane keeps its width");
}

#[test]
fn a_band_wider_than_a_box_never_has_a_negative_width() {
    let tiny = StatusBarBand { lanes: vec![lane(0.0, 5.0)].into(), height: 48.0, width: 20.0 };
    assert_eq!(band_in_box(tiny, 30.0, 30.0).width, 0.0);
}

#[test]
fn a_strip_is_what_it_was_built_from() {
    let strip = Strip { left: 12.0, right: 0.0, width: 600.0, phone: false, content_inset: 0.0, band: None };
    assert_eq!(strip.clone(), strip);
    let phone = Strip { phone: true, band: Some(band()), ..strip.clone() };
    assert_ne!(phone, strip);
}

#[test]
fn the_sidebar_goes_back_to_its_start_when_the_window_crosses_between_a_desktop_and_a_phone() {
    let mut seen = None;
    let mut sidebar = SidebarState::Rail;
    // the first layout of a desktop opens it, whatever the state was built with
    assert!(follow_form_factor(&mut seen, &mut sidebar, false));
    assert_eq!(sidebar, SidebarState::Expanded);
    // the person folds it to the rail: that stays while the window is a desktop's
    sidebar = SidebarState::Rail;
    assert!(!follow_form_factor(&mut seen, &mut sidebar, false));
    assert_eq!(sidebar, SidebarState::Rail);
    // opened again, and the window becomes a phone's (a resize across 600 dp, a window simulating a phone): the drawer is shut, it must not
    // push the document off the screen
    sidebar = SidebarState::Expanded;
    assert!(follow_form_factor(&mut seen, &mut sidebar, true));
    assert_eq!(sidebar, SidebarState::Rail);
    // the drawer opened on the phone stays while it is a phone
    sidebar = SidebarState::Expanded;
    assert!(!follow_form_factor(&mut seen, &mut sidebar, true));
    assert_eq!(sidebar, SidebarState::Expanded);
    // widened again: a desktop's open sidebar
    sidebar = SidebarState::Rail;
    assert!(follow_form_factor(&mut seen, &mut sidebar, false));
    assert_eq!(sidebar, SidebarState::Expanded);
}

#[test]
fn a_phone_that_starts_a_phone_starts_with_the_drawer_shut() {
    let mut seen = None;
    let mut sidebar = SidebarState::Expanded;
    assert!(follow_form_factor(&mut seen, &mut sidebar, true));
    assert_eq!(sidebar, SidebarState::Rail);
    assert_eq!(seen, Some(true));
}

/// The display features of a window whose status bar is `visible` or not.
fn with_status_bar(visible: bool) -> DisplayFeatures {
    let mut features = DisplayFeatures::default();
    features.bars.status = OptionSystemBar::Some(SystemBar { rect: lane(0.0, 412.0), visible });
    features
}

#[test]
fn a_window_with_no_bars_leaves_them_to_the_engine() {
    assert!(!draws_under(false, &DisplayFeatures::default()), "a desktop window has none");
}

#[test]
fn a_simulated_phone_that_shows_its_status_bar_leaves_the_bars_to_the_engine() {
    assert!(!draws_under(false, &with_status_bar(true)));
}

#[test]
fn a_simulated_phone_that_hides_its_status_bar_draws_under_the_bars() {
    assert!(draws_under(false, &with_status_bar(false)));
}

#[test]
fn a_phone_build_draws_under_the_bars_whatever_the_features_say() {
    assert!(draws_under(true, &DisplayFeatures::default()));
    assert!(draws_under(true, &with_status_bar(true)));
}

#[test]
fn the_flags_of_a_phone_hide_the_status_bar_and_draw_under_it_and_a_desktop_has_the_defaults() {
    let mut flags = WindowFlags::default();
    phone_flags(&mut flags, true);
    assert!(flags.extend_into_safe_area);
    assert_eq!(flags.system_bars.status, SystemBarMode::HiddenTransient);
    assert!(flags.system_bars.draw_into_cutout);
    phone_flags(&mut flags, false);
    assert_eq!(flags, WindowFlags::default(), "off is what the window started as");
}

#[test]
fn a_window_that_starts_on_a_simulated_phone_is_a_phones_and_any_other_is_left_as_it_is() {
    let plain = for_the_phone(WindowCreateOptions::default());
    assert_eq!(plain.window_state.flags.extend_into_safe_area, draws_under_the_bars());
    let mut on_a_phone = WindowCreateOptions::default();
    on_a_phone.window_state.flags.display_preset = DisplayPreset::Pixel8;
    let on_a_phone = for_the_phone(on_a_phone);
    assert!(on_a_phone.window_state.flags.extend_into_safe_area);
    assert_eq!(on_a_phone.window_state.flags.system_bars.status, SystemBarMode::HiddenTransient);
    assert_eq!(on_a_phone.window_state.flags.display_preset, DisplayPreset::Pixel8, "the preset is the window's own");
}

#[test]
fn the_padding_round_a_frame_is_on_the_ground_of_the_body() {
    let css = padding_css((0.0, 0.0, 24.0));
    assert!(css.contains("padding: 0px 0px 24px 0px;"), "{css}");
    assert!(css.contains("background: system:window-background;"), "{css}");
}
