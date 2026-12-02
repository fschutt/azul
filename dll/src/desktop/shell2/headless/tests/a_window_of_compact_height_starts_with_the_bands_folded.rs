//! A window of COMPACT HEIGHT (a phone held sideways: 865 x 411 dp and 915 x 411 dp on a preset that simulates a phone) starts with
//! the window's tab content folded: the ribbon's band is not shown, the chevron that unfolds it stands in the tab row (the ribbon
//! draws it whether the app asked for it or not), and the page under the ribbon has more than 60 % of the window's height. A
//! desk-sized window and a phone held upright keep their band. The engine decides it before every layout
//! (`CommonWindowState::settle_tab_fold`, `azul_layout::tab_fold`): it folds where the window is compact and nobody decided, takes
//! its own fold back when the phone is upright again, and leaves what the app started with or a person chose for the session.
//!
//! The windows are the headless shell's, which runs the same layout wrapper and the same resize decision every shell does.

use azul_core::{display_features::DisplayPreset, geom::LogicalSize};

use super::*;

/// The classes the tests ask the layout about: the ribbon's band, the chevron, the page under the ribbon.
const BAND: &str = "__azul-native-ribbon-content";
const CHEVRON: &str = "__azul-tab-content-toggle";
const PAGE: &str = "compact-page";

/// A ribbon of one tab (the app did not ask for the chevron) over a page that takes the rest of the window.
extern "C" fn compact_layout(_data: RefAny, info: LayoutCallbackInfo) -> Dom {
    use azul_layout::widgets::{
        ribbon::{Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec},
        themes::UiTheme,
    };

    let group = RibbonGroup::new("Clipboard".into()).with_item(RibbonItem::LargeButton(RibbonButton::new(
        "content_paste".into(),
        "Paste".into(),
    )));
    let ribbon = Ribbon::new(RibbonTabVec::from_vec(vec![RibbonTab::new("Home".into()).with_group(group)]))
        .with_theme(UiTheme::Flora)
        .dom_desktop();
    // The body is as tall as the window: the page takes what the ribbon leaves.
    let window_height = info.get_window_height();
    Dom::create_body()
        .with_css(&format!(
            "margin: 0px; display: flex; flex-direction: column; height: {window_height}px;"
        ))
        .with_child(ribbon)
        .with_child(
            Dom::create_div()
                .with_class(PAGE.into())
                .with_css("flex-grow: 1; min-height: 0px;"),
        )
}

/// A window `width` x `height` dp on `preset` (a touch window where it simulates a phone), its tab content folded as the app made it.
fn window_of(width: f32, height: f32, preset: DisplayPreset, folded_at_start: bool) -> HeadlessWindow {
    use azul_core::icon::{IconProviderHandle, SharedIconProvider};

    let state = Arc::new(RefCell::new(RefAny::new(0usize)));
    let fc_cache = Arc::new(FcFontCache::default());
    let icon_provider = SharedIconProvider::from_handle(IconProviderHandle::default());
    let mut opts = WindowCreateOptions::default();
    opts.window_state.layout_callback = LayoutCallback {
        cb: compact_layout,
        ctx: OptionRefAny::None,
    };
    opts.window_state.size.dimensions = LogicalSize::new(width, height);
    opts.window_state.flags.display_preset = preset;
    opts.window_state.flags.tab_content_hidden = folded_at_start;
    let window = HeadlessWindow::new(
        opts,
        state,
        event::SharedUndoManager::new(),
        AppConfig::default(),
        icon_provider,
        fc_cache,
        None,
    )
    .unwrap();
    inject_harness_font(&window);
    window
}

/// The first layout of `window` and one more that settles it.
fn start(window: &mut HeadlessWindow) {
    window.regenerate_layout().expect("the first layout");
    window.regenerate_layout().expect("the layout that settles");
}

/// The window's flag: whether its tab content is folded.
fn folded(window: &HeadlessWindow) -> bool {
    window.common.current_window_state().flags.tab_content_hidden
}

/// The height of the tallest laid-out box of `class`: 0 where nothing of the class has a box (a band that is not shown has none).
fn height_of(window: &HeadlessWindow, class: &str) -> f32 {
    rects_by_class(window, class)
        .iter()
        .map(|rect| rect.size.height)
        .fold(0.0_f32, f32::max)
}

/// Turn the window to `width` x `height`, as a shell does: the resize decision, the new size, the layout. A rotation across the
/// compact height builds the DOM again.
fn turn_to(window: &mut HeadlessWindow, width: f32, height: f32) {
    let old = window.common.current_window_state().size.dimensions;
    let new = LogicalSize::new(width, height);
    let full = window.common.request_regeneration_for_resize(old, new);
    window
        .common
        .update_window_state(event::WindowStateSource::Os, |state| state.size.dimensions = new);
    assert!(full, "a rotation to {width} x {height} builds the DOM again");
    window.regenerate_layout().expect("the layout after the rotation");
}

/// The centre of the chevron, where a finger or the pointer unfolds the band.
fn chevron_centre(window: &HeadlessWindow) -> (f32, f32) {
    let rects = rects_by_class(window, CHEVRON);
    let rect = rects
        .iter()
        .find(|rect| rect.size.height > 0.0)
        .expect("the chevron has a box in the tab row");
    (rect.origin.x + rect.size.width / 2.0, rect.origin.y + rect.size.height / 2.0)
}

#[test]
fn a_phone_held_sideways_starts_with_the_band_folded_and_the_page_has_the_height() {
    for (width, height) in [(865.0, 411.0), (915.0, 411.0), (852.0, 393.0)] {
        let mut window = window_of(width, height, DisplayPreset::Pixel8, false);
        start(&mut window);
        assert!(folded(&window), "{width} x {height}: the engine folded the tab content before the first layout");
        assert!(
            height_of(&window, BAND) < 0.5,
            "{width} x {height}: the band shows nothing, it has a box of {} dp",
            height_of(&window, BAND)
        );
        assert!(
            height_of(&window, CHEVRON) > 0.0,
            "{width} x {height}: the chevron that unfolds it stands in the tab row (the app did not ask for it)"
        );
        let page = height_of(&window, PAGE);
        assert!(
            page > 0.6 * height,
            "{width} x {height}: the page under the ribbon has {page} dp, more than 60 % of the window's height"
        );
    }
}

#[test]
fn a_desk_sized_window_and_a_phone_held_upright_keep_their_band() {
    for (width, height, preset) in [
        (1280.0, 800.0, DisplayPreset::Off),
        (1280.0, 800.0, DisplayPreset::Pixel8),
        (411.0, 914.0, DisplayPreset::Pixel8),
        (865.0, 480.0, DisplayPreset::Pixel8),
        // A desktop window made short is the desktop's: whoever did it chose its chrome.
        (1280.0, 400.0, DisplayPreset::Off),
        (800.0, 450.0, DisplayPreset::Off),
    ] {
        let mut window = window_of(width, height, preset, false);
        start(&mut window);
        assert!(!folded(&window), "{width} x {height} on {preset:?}: nothing folded");
        assert!(height_of(&window, BAND) > 50.0, "{width} x {height} on {preset:?}: the band shows");
        assert!(
            height_of(&window, CHEVRON) < 0.5,
            "{width} x {height} on {preset:?}: no chevron the app did not ask for"
        );
    }
}

#[test]
fn the_engine_takes_its_fold_back_when_the_phone_is_upright_and_folds_again_when_it_is_turned() {
    let mut window = window_of(865.0, 411.0, DisplayPreset::Pixel8, false);
    start(&mut window);
    assert!(folded(&window));
    turn_to(&mut window, 411.0, 914.0);
    assert!(!folded(&window), "upright: the band as the app made it");
    assert!(height_of(&window, BAND) > 50.0, "upright: the band shows");
    turn_to(&mut window, 865.0, 411.0);
    assert!(folded(&window), "sideways again: folded again");
    assert!(height_of(&window, BAND) < 0.5);
    assert!(height_of(&window, PAGE) > 0.6 * 411.0);
}

#[test]
fn a_person_who_unfolds_the_band_holds_it_through_the_rotations_of_the_session() {
    let mut window = window_of(865.0, 411.0, DisplayPreset::Pixel8, false);
    start(&mut window);
    assert!(folded(&window));
    // The chevron, as a finger or the pointer presses it.
    let (x, y) = chevron_centre(&window);
    click_at(&mut window, x, y);
    window.regenerate_layout().expect("the layout after the click");
    assert!(!folded(&window), "the click at ({x}, {y}) unfolded the band");
    assert!(height_of(&window, BAND) > 50.0, "unfolded: the band shows");
    assert!(
        height_of(&window, CHEVRON) > 0.0,
        "the chevron stays, to fold it again"
    );
    // Upright and sideways again: the person's choice, not the engine's.
    turn_to(&mut window, 411.0, 914.0);
    assert!(!folded(&window));
    turn_to(&mut window, 865.0, 411.0);
    assert!(!folded(&window), "sideways again: still unfolded, the person chose it");
    assert!(height_of(&window, BAND) > 50.0);
    // And folding it again by hand holds as well.
    let (x, y) = chevron_centre(&window);
    click_at(&mut window, x, y);
    window.regenerate_layout().expect("the layout after the second click");
    assert!(folded(&window));
    turn_to(&mut window, 411.0, 914.0);
    assert!(folded(&window), "upright: the person's fold holds");
}

#[test]
fn an_app_that_starts_folded_keeps_its_value_whatever_the_window_does() {
    // A writing app on a phone (`shell::start_folded` set the flag in the window's options).
    let mut window = window_of(411.0, 914.0, DisplayPreset::Pixel8, true);
    start(&mut window);
    assert!(folded(&window));
    turn_to(&mut window, 865.0, 411.0);
    assert!(folded(&window), "sideways: still folded");
    assert!(height_of(&window, BAND) < 0.5);
    turn_to(&mut window, 411.0, 914.0);
    assert!(folded(&window), "upright again: the app's own value, the engine did not touch it");
}
