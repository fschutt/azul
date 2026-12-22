//! The controls that stand in one row of a desktop window are one height.
//!
//! The flat push button was 30 px tall (14 px text, 6 px over and under it) beside a text field of 22 px with
//! 11 px text, a drop-down of 24 px, a segment and a page number of 28 px and a time picker of 38 px. They are
//! one step of one scale now (`themes::control_size`): 24 px, in both themes, by day and by night, at every
//! pixel density. A phone keeps its finger-sized targets.

use std::sync::Arc;

use azul_core::{
    dom::{Dom, DomId, NodeId, OptionDom},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::{
    system::{defaults, SystemStyle},
    AzString, StringVec,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::{
        button::{Button, ButtonType},
        check_box::CheckBox,
        combobox::ComboBox,
        date_picker::DatePicker,
        drop_down::DropDown,
        number_input::NumberInput,
        pagination::Pagination,
        segmented::Segmented,
        switch::Switch,
        text_input::TextInput,
        themes::UiTheme,
        time_picker::TimePicker,
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const THEMES: [UiTheme; 2] = [UiTheme::Flat, UiTheme::Flora];

/// The size of `control` in a row of a 900 x 600 window of `style`, its items at the top of the row.
fn size_of(style: SystemStyle, dpi: u32, control: Dom) -> (f32, f32) {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.set_system_style(Arc::new(style));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(900.0, 600.0);
    ws.size.dpi = dpi;
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body()
        .with_css("margin: 0; display: flex; flex-direction: row; align-items: flex-start;")
        .with_child(control.with_id("control".into()));
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("layout");
    let lr = &lw.layout_results[&DomId::ROOT_ID];
    let node = (0..lr.styled_dom.node_data.as_ref().len())
        .map(NodeId::new)
        .find(|n| {
            lr.styled_dom.node_data.as_container()[*n]
                .get_ids_and_classes()
                .iter()
                .any(|c| matches!(c.as_id(), Some(s) if s == "control"))
        })
        .expect("the control's node");
    let idx = *lr.layout_tree.dom_to_layout[&node].first().expect("laid out");
    let size = lr.layout_tree.get(idx).expect("layout node").used_size.expect("sized");
    (size.width, size.height)
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

fn choices() -> StringVec {
    StringVec::from_vec(vec![s("Day"), s("Week"), s("Month")])
}

/// A button with a leading icon as big as the icon font's: this window has no icon font, so a box stands for it.
fn with_icon(label: &str, theme: UiTheme) -> Dom {
    let mut button = Button::create(s(label)).with_icon(s("add")).with_theme(theme);
    button.icon_dom = OptionDom::Some(Dom::create_div().with_css("width: 16px; height: 16px;"));
    button.dom()
}

/// Every control of a row, by name.
fn controls(t: UiTheme) -> Vec<(&'static str, Dom)> {
    vec![
        ("button", Button::create(s("Save")).with_theme(t).dom()),
        ("primary button", Button::with_type(s("Save"), ButtonType::Primary).with_theme(t).dom()),
        ("icon and words", with_icon("Add", t)),
        ("icon alone", with_icon("", t)),
        ("toggle", Button::create(s("Bold")).with_toggled(true).with_theme(t).dom()),
        ("text field", TextInput::create().with_text(s("hello")).with_theme(t).dom()),
        ("empty text field", TextInput::create().with_placeholder(s("Name")).with_theme(t).dom()),
        ("number field", NumberInput::create(3.0).with_theme(t).dom()),
        ("drop-down", DropDown::new(choices()).with_theme(t).dom()),
        ("combobox", ComboBox::new(choices()).with_theme(t).dom()),
        ("segmented", Segmented::create(choices()).with_theme(t).dom()),
        ("pages", Pagination::create(1, 5).with_theme(t).dom()),
        ("date", DatePicker::create(2026, 12, 21).with_theme(t).dom()),
        ("time", TimePicker::create(9, 30).with_theme(t).dom()),
    ]
}

#[test]
fn the_controls_of_a_desktop_row_are_24_px_tall() {
    let desktops: [(&str, fn() -> SystemStyle); 6] = [
        ("macOS", defaults::macos_modern_light),
        ("macOS dark", defaults::macos_modern_dark),
        ("Windows", defaults::windows_11_light),
        ("Windows dark", defaults::windows_11_dark),
        ("GNOME", defaults::gnome_adwaita_light),
        ("GNOME dark", defaults::gnome_adwaita_dark),
    ];
    let mut wrong = Vec::new();
    for (desktop, style) in desktops {
        for dpi in [96, 192] {
            for theme in THEMES {
                for (what, control) in controls(theme) {
                    let (w, h) = size_of(style(), dpi, control);
                    if (h - 24.0).abs() > 0.5 {
                        wrong.push(format!("{desktop} {dpi} dpi {theme:?} {what}: {w} x {h}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "not 24 px tall:\n{}", wrong.join("\n"));
}

#[test]
fn an_icon_alone_is_nearly_square_on_a_desktop() {
    for theme in THEMES {
        let (w, h) = size_of(defaults::macos_modern_light(), 96, with_icon("", theme));
        assert!((w - 26.0).abs() < 0.1 && (h - 24.0).abs() < 0.1, "{theme:?}: {w} x {h}");
    }
}

#[test]
fn a_phone_keeps_every_control_a_finger_tall() {
    let mut small = Vec::new();
    for (phone, style, floor) in [
        ("Android", defaults::android_material_light as fn() -> SystemStyle, 48.0),
        ("iOS", defaults::ios_light, 44.0),
    ] {
        for theme in THEMES {
            for (what, control) in controls(theme) {
                let (w, h) = size_of(style(), 96, control);
                if h < floor - 0.1 {
                    small.push(format!("{phone} {theme:?} {what}: {w} x {h}"));
                }
            }
        }
    }
    assert!(small.is_empty(), "smaller than a finger:\n{}", small.join("\n"));
}

#[test]
fn a_check_box_and_a_switch_are_the_size_they_declare() {
    for theme in THEMES {
        let check = CheckBox::create(true).with_theme(theme).dom();
        let (w, h) = size_of(defaults::macos_modern_light(), 96, check);
        assert!((14.0..=15.0).contains(&w) && (w - h).abs() < 0.1, "{theme:?} check box: {w} x {h}");
        let switch = Switch::create(true).with_theme(theme).dom();
        let (w, h) = size_of(defaults::macos_modern_light(), 96, switch);
        assert!((w - 36.0).abs() < 0.1 && (h - 20.0).abs() < 0.1, "{theme:?} switch: {w} x {h}");
    }
}
