//! The room a top strip keeps for the window's controls, checked against the engine's own
//! title bar: the strip must agree with what azul's `TabsInTitlebar` and `Titlebar` compute
//! from the same metrics, or an app's buttons end up under the controls.

use azul::{
    css::{SystemStyle, TitlebarMetrics},
    widgets::{TabsInTitlebar, Titlebar},
};

use crate::ui::{title_insets_of, title_insets_on, TitleInsets};

fn style_with(metrics: TitlebarMetrics) -> SystemStyle {
    let mut style = SystemStyle::create_default();
    style.metrics.titlebar = metrics;
    style
}

#[test]
fn a_top_strip_keeps_the_room_the_engine_gives_the_window_controls() {
    let style = style_with(TitlebarMetrics::macos());
    let tabs = TabsInTitlebar::from_system_style(style.clone());
    let bar = Titlebar::from_system_style("", style.clone());
    let insets = title_insets_of(style);
    assert_eq!(
        insets,
        TitleInsets {
            left: tabs.left,
            right: tabs.right,
            height: bar.height,
        }
    );
    assert_eq!(insets.height, 28.0);
}

#[test]
fn the_traffic_lights_and_their_padding_are_kept_free_at_the_left_on_macos() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let insets = title_insets_of(style_with(TitlebarMetrics::macos()));
    assert_eq!(insets.left, 78.0 + 8.0);
    assert_eq!(insets.right, 0.0);
}

#[test]
fn a_title_bar_with_no_reported_height_takes_the_platforms_own() {
    let insets = title_insets_of(SystemStyle::create_default());
    let bar = Titlebar::from_system_style("", SystemStyle::create_default());
    assert!(insets.height > 0.0);
    assert_eq!(insets.height, bar.height);
}

#[test]
fn a_phone_keeps_no_room_for_the_controls_the_engine_does_not_draw_there() {
    let desktop = TitleInsets { left: 86.0, right: 135.0, height: 28.0 };
    assert_eq!(title_insets_on(desktop, false), desktop, "a desktop keeps what the system says");
    let phone = title_insets_on(desktop, true);
    assert_eq!(phone.height, 28.0, "the height is the title bar's, not the controls'");
    if cfg!(target_os = "linux") {
        // the software controls the engine overlays on Linux are not drawn on a phone's window
        assert_eq!((phone.left, phone.right), (0.0, 0.0));
    } else {
        // the traffic lights and the native caption are the OS's: they stay
        assert_eq!(phone, desktop);
    }
}
