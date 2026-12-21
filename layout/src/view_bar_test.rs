//! The app bar of a pushed view: which windows get one, the room it takes in the top inset and what
//! the Dom pass makes of it. What the layout does with it is the integration test
//! `a_view_pushed_over_a_window_has_its_app_bar`.

use azul_core::{
    display_features::DisplayPreset,
    window::WindowDecorations,
};
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};
use rust_fontconfig::FcFontCache;

use super::{has_back_button, shows_bar, VIEW_BAR_HEIGHT};
use crate::{window::LayoutWindow, window_state::FullWindowState};

const STATUS_BAR: f32 = 24.0;

/// A window whose status bar is `STATUS_BAR` px high, a pushed view or not, with these decorations.
fn window(pushed: bool, decorations: WindowDecorations) -> (LayoutWindow, FullWindowState) {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.transient_windows.set_pushed_view(pushed);
    lw.safe_area_insets = SafeAreaInsets {
        top: OptionPixelValue::Some(PixelValue::px(STATUS_BAR)),
        ..SafeAreaInsets::default()
    };
    let mut state = FullWindowState::default();
    state.flags.decorations = decorations;
    lw.current_window_state = state.clone();
    (lw, state)
}

fn top_inset(lw: &LayoutWindow, state: &FullWindowState) -> f32 {
    LayoutWindow::safe_area_px(&lw.effective_safe_area_insets(state))[0]
}

/// A window the OS would give a title bar shows the bar; one that draws its own header does not.
#[test]
fn a_window_with_a_title_bar_shows_the_bar_and_one_with_its_own_header_does_not() {
    assert!(shows_bar(WindowDecorations::Normal), "the default window style");
    assert!(shows_bar(WindowDecorations::NoControls), "a title bar without controls");
    for own_header in [
        WindowDecorations::NoTitle,
        WindowDecorations::NoTitleAutoInject,
        WindowDecorations::None,
    ] {
        assert!(!shows_bar(own_header), "{own_header:?}: the app draws its own header");
    }
}

/// The OS's title bar of a window without controls has no close box either.
#[test]
fn only_a_window_with_controls_has_a_back_button() {
    assert!(has_back_button(WindowDecorations::Normal));
    for no_close_box in [
        WindowDecorations::NoControls,
        WindowDecorations::NoTitle,
        WindowDecorations::NoTitleAutoInject,
        WindowDecorations::None,
    ] {
        assert!(!has_back_button(no_close_box), "{no_close_box:?}");
    }
}

/// The room of the bar is part of the top inset (under the status bar's band), so the root layout
/// of the view starts below it; the platform's own report stays as the shell wrote it.
#[test]
fn a_pushed_view_that_shows_the_bar_has_its_row_in_the_top_inset() {
    let (lw, state) = window(true, WindowDecorations::Normal);
    assert!((lw.view_bar_height(&state) - VIEW_BAR_HEIGHT).abs() < f32::EPSILON);
    assert!(
        (top_inset(&lw, &state) - (STATUS_BAR + VIEW_BAR_HEIGHT)).abs() < 0.01,
        "the status bar's band and the bar's row: {}",
        top_inset(&lw, &state)
    );
    assert!(
        (LayoutWindow::safe_area_px(&lw.safe_area_insets)[0] - STATUS_BAR).abs() < 0.01,
        "what the shell reported is not touched"
    );
}

/// A window that is not a view pushed over another, and a view that draws its own header, keep the
/// insets the platform reported.
#[test]
fn every_other_window_keeps_the_insets_the_platform_reported() {
    for (pushed, decorations) in [
        (false, WindowDecorations::Normal),
        (false, WindowDecorations::NoControls),
        (true, WindowDecorations::NoTitle),
        (true, WindowDecorations::NoTitleAutoInject),
        (true, WindowDecorations::None),
    ] {
        let (lw, state) = window(pushed, decorations);
        assert!(
            lw.view_bar_height(&state).abs() < f32::EPSILON,
            "pushed {pushed}, {decorations:?}: no bar"
        );
        assert!(
            (top_inset(&lw, &state) - STATUS_BAR).abs() < 0.01,
            "pushed {pushed}, {decorations:?}: the insets are the platform's"
        );
    }
}

/// A simulated phone (`WindowFlags::display_preset`) has the status bar of the device it simulates:
/// the bar goes under that one.
#[test]
fn a_simulated_phone_puts_the_bar_under_its_own_status_bar() {
    let (lw, mut state) = window(true, WindowDecorations::Normal);
    state.flags.display_preset = DisplayPreset::IPhoneDynamicIsland;
    state.size.dimensions = azul_core::geom::LogicalSize::new(393.0, 852.0);
    let preset_top = LayoutWindow::safe_area_px(
        &DisplayPreset::IPhoneDynamicIsland.safe_area(state.size.dimensions),
    )[0];
    assert!(preset_top > 0.0, "the device has a status bar");
    assert!(
        (top_inset(&lw, &state) - (preset_top + VIEW_BAR_HEIGHT)).abs() < 0.01,
        "the device's inset {preset_top} and the bar's row: {}",
        top_inset(&lw, &state)
    );
}

#[cfg(feature = "widgets")]
mod dom_pass {
    use azul_core::{a11y::AccessibilityRole, dom::Dom};

    use super::super::{
        present_view_bar, ViewBarBand, VIEW_BAR_BACK_CLASS, VIEW_BAR_CLASS, VIEW_BAR_TITLE_CLASS,
    };

    /// A phone with a 24 px status bar: the band is that and the bar's row, over the top edge of the
    /// page's viewport.
    fn band() -> ViewBarBand {
        ViewBarBand {
            height: 72.0,
            reach_top: 72.0,
            reach_left: 0.0,
            reach_right: 0.0,
        }
    }

    fn page() -> Dom {
        Dom::create_body().with_child(Dom::create_div_with_text("The page"))
    }

    fn has_class(dom: &Dom, class: &str) -> bool {
        dom.root
            .get_ids_and_classes()
            .iter()
            .any(|c| c.as_class() == Some(class))
    }

    /// Every text node under `dom`, in tree order.
    fn texts(dom: &Dom) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        found.extend(dom.root.get_node_type().get_text().map(|t| t.as_str().to_owned()));
        for child in dom.children.as_ref() {
            found.extend(texts(child));
        }
        found
    }

    fn descendant<'a>(dom: &'a Dom, class: &str) -> Option<&'a Dom> {
        if has_class(dom, class) {
            return Some(dom);
        }
        dom.children.as_ref().iter().find_map(|child| descendant(child, class))
    }

    /// The bar is the last child of the page, a toolbar named by the title, with the back button and
    /// the title in its row.
    #[test]
    fn the_bar_is_the_last_child_of_the_page_with_a_back_button_and_the_title() {
        let mut page = page();
        assert!(present_view_bar(&mut page, "Compose", true, band()));
        assert_eq!(page.children.as_ref().len(), 2, "the page's own child, then the bar");

        let bar = page.children.as_ref().last().unwrap();
        assert!(has_class(bar, VIEW_BAR_CLASS));
        let info = bar.root.get_accessibility_info().expect("a toolbar");
        assert!(matches!(info.role, AccessibilityRole::Toolbar));
        assert_eq!(info.accessibility_name.as_option().map(crate::engine_words::in_english).as_deref(), Some("Compose"));

        let back = descendant(bar, VIEW_BAR_BACK_CLASS).expect("the back button");
        let back_info = back.root.get_accessibility_info().expect("a button");
        assert!(matches!(back_info.role, AccessibilityRole::PushButton));
        assert_eq!(back_info.accessibility_name.as_option().map(crate::engine_words::in_english).as_deref(), Some("Back"));
        assert!(!back.root.get_callbacks().as_ref().is_empty(), "a press on it closes the view");

        let title = descendant(bar, VIEW_BAR_TITLE_CLASS).expect("the title");
        assert_eq!(texts(title), vec!["Compose".to_owned()]);
    }

    /// A window without controls has the title only; one without a title has the back button only.
    #[test]
    fn the_bar_has_what_the_window_has() {
        let mut no_controls = page();
        assert!(present_view_bar(&mut no_controls, "Compose", false, band()));
        let bar = no_controls.children.as_ref().last().unwrap();
        assert!(descendant(bar, VIEW_BAR_BACK_CLASS).is_none(), "no controls: no back button");
        assert!(descendant(bar, VIEW_BAR_TITLE_CLASS).is_some());

        let mut untitled = page();
        assert!(present_view_bar(&mut untitled, "", true, band()));
        let bar = untitled.children.as_ref().last().unwrap();
        assert!(descendant(bar, VIEW_BAR_BACK_CLASS).is_some());
        assert!(descendant(bar, VIEW_BAR_TITLE_CLASS).is_none(), "no title, no empty line");
        assert!(
            bar.root.get_accessibility_info().is_some_and(|a| a.accessibility_name.as_option().is_none()),
            "a toolbar without a name"
        );
    }

    /// The shell runs the pass where the DOM is made and the styling runs it again.
    #[test]
    fn a_second_run_leaves_the_bar_as_it_is() {
        let mut page = page();
        assert!(present_view_bar(&mut page, "Compose", true, band()));
        assert!(!present_view_bar(&mut page, "Compose", true, band()), "the bar is there");
        assert_eq!(page.children.as_ref().len(), 2);
    }
}
