//! An app's own css on a widget beats the widget's layout defaults: the size, the growth and the
//! place on the cross axis of its root.
//!
//! A widget declares its look in the inline style of its root, and a node's inline style beats every
//! rule matched to it, `Dom::with_css`'s included: the reader's page scrubber,
//! `Slider::create(..).dom().with_css("width: 100%")`, stayed 200 px wide whatever the app said, and
//! so did every control that declares its size or `flex-grow: 0` (the audit of the family found them
//! in sixty widget files). The size and flex declarations of a widget's root are presentational hints
//! now (`widgets::ua_layout`): the app's stylesheets and its `with_css` win over them, the paint and
//! the states stay inline.
//!
//! One table, one row per widget: the app says `width`, `height`, the least and the most of both,
//! `flex-grow`, `flex-shrink`, `flex-basis` and `align-self` on the root, and the cascade must answer
//! with the app's values, in both themes.

use azul_core::{
    app_theme::ThemeScope,
    dom::{Dom, NodeId},
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{props::basic::color::ColorU, AzString, StringVec};
use azul_layout::widgets::{
    accordion::Accordion, address_bar::AddressBar, alert::Alert, avatar::Avatar, badge::Badge,
    breadcrumb::Breadcrumb, button::Button, card::Card, cell_grid::CellGrid, check_box::CheckBox,
    chip::Chip, close_guard::CloseGuard, color_input::ColorInput, combobox::ComboBox,
    date_picker::{DatePicker, DatePickerState}, date_range_picker::{DateRangePicker, DateRangePickerView},
    details_pane::DetailsPane, dialog::Dialog, divider::Divider, drop_down::DropDown, gauge::Gauge,
    icon_grid::IconGrid, info_bar::InfoBar, label::Label, level_meter::LevelMeter,
    list_view::ListView, media_controls::MediaControls, money_input::{MoneyCurrency, MoneyInput},
    number_input::NumberInput, pagination::Pagination, path_input::PathInput, popover::Popover,
    progressbar::ProgressBar, radio_group::RadioGroup, reading_pane::ReadingPane,
    seek_bar::SeekBar, segmented::Segmented, slider::Slider, spinner::Spinner, stepper::Stepper,
    switch::Switch, terminal_view::TerminalView, text_area::TextArea, text_input::TextInput,
    tile::Tile, time_picker::TimePicker, titlebar::Titlebar, todo_bar::ToDoBar,
    token_input::TokenInput, toolbar::Toolbar, tooltip::Tooltip, wizard_layout::WizardLayout,
};

/// What the app says about the widget's root.
const APPS_CSS: &str = "width: 123px; height: 45px; min-width: 7px; min-height: 8px; \
                        max-width: 999px; max-height: 888px; flex-grow: 3; flex-shrink: 2; \
                        flex-basis: 50px; align-self: center;";

fn names(words: &[&str]) -> StringVec {
    StringVec::from_vec(words.iter().map(|w| AzString::from(*w)).collect())
}

/// One row per widget: its name and its DOM, built inside the theme the test runs in.
fn widgets() -> Vec<(&'static str, Dom)> {
    vec![
        ("Accordion", Accordion::create().dom()),
        ("AddressBar", AddressBar::create(names(&["home", "docs"])).dom()),
        ("Alert", Alert::create("An alert".into()).dom()),
        ("Avatar", Avatar::create("AB".into()).dom()),
        ("Badge", Badge::create("new".into()).dom()),
        ("Breadcrumb", Breadcrumb::create(names(&["Home", "Docs"])).dom()),
        ("Button", Button::create("OK".into()).dom()),
        ("Card", Card::create(Dom::create_div()).dom()),
        ("CellGrid", CellGrid::create(3, 3).dom()),
        ("CheckBox", CheckBox::create(false).dom()),
        ("Chip", Chip::create("tag".into()).dom()),
        ("CloseGuard", CloseGuard::create(Dom::create_div(), "a document".into()).dom()),
        ("ColorInput", ColorInput::create(ColorU::new(10, 20, 30, 255)).dom()),
        ("ComboBox", ComboBox::new(names(&["a", "b"])).dom()),
        ("DatePicker", DatePicker::create(2026, 11, 28).dom()),
        ("DateRangePicker", DateRangePicker::create(DateRangePickerView::create(2026, 11), DatePickerState { year: 2026, month: 11, day: 28 }).dom()),
        ("DetailsPane", DetailsPane::create("Details".into()).dom()),
        ("Dialog", Dialog::create(Dom::create_div()).dom()),
        ("Divider", Divider::create().dom()),
        ("DropDown", DropDown::new(names(&["a", "b"])).dom()),
        ("Gauge", Gauge::create(5.0, 0.0, 10.0).dom()),
        ("IconGrid", IconGrid::create(4, 64.0, 64.0).dom()),
        ("InfoBar", InfoBar::create("Note".into()).dom()),
        ("Label", Label::create("A label".into()).dom()),
        ("LevelMeter", LevelMeter::create(0.5).dom()),
        ("ListView", ListView::create(names(&["Name", "Size"])).dom()),
        ("MediaControls", MediaControls::create(false).dom()),
        ("MoneyInput", MoneyInput::create(1234, MoneyCurrency::create("USD".into(), "$".into(), 2)).dom()),
        ("NumberInput", NumberInput::create(1.0).dom()),
        ("Pagination", Pagination::create(1, 5).dom()),
        ("PathInput", PathInput::create("/tmp".into()).dom()),
        ("Popover", Popover::new(Dom::create_div(), Dom::create_div()).dom()),
        ("ProgressBar", ProgressBar::create(50.0).dom()),
        ("RadioGroup", RadioGroup::create(names(&["a", "b"])).dom()),
        ("ReadingPane", ReadingPane::create("Subject".into(), "Sender".into()).dom()),
        ("SeekBar", SeekBar::create(1.0, 10.0).dom()),
        ("Segmented", Segmented::create(names(&["a", "b"])).dom()),
        ("Slider", Slider::create(50.0, 0.0, 100.0).dom()),
        ("Spinner", Spinner::create().dom()),
        ("Stepper", Stepper::create(names(&["one", "two"])).dom()),
        ("Switch", Switch::create(false).dom()),
        ("TerminalView", TerminalView::create().dom()),
        ("TextArea", TextArea::create().dom()),
        ("TextInput", TextInput::create().dom()),
        ("Tile", Tile::create("Tile".into()).dom()),
        ("TimePicker", TimePicker::create(7, 0).dom()),
        ("Titlebar", Titlebar::create("Title".into()).dom()),
        ("ToDoBar", ToDoBar::create(2026, 11, 28).dom()),
        ("TokenInput", TokenInput::create(names(&["a"]), "tokens".into()).dom()),
        ("Toolbar", Toolbar::create("tools".into()).dom()),
        ("Tooltip", Tooltip::new(Dom::create_div(), "tip".into()).dom()),
        ("WizardLayout", WizardLayout::create("Wizard".into(), names(&["One", "Two"])).dom()),
    ]
}

/// The root's resolved layout properties (as the cascade answers them), by name.
fn resolved(dom: Dom) -> Vec<(&'static str, String)> {
    let styled = StyledDom::create_from_dom(Dom::create_body().with_child(dom));
    let cache = styled.get_css_property_cache();
    let id = NodeId::new(1);
    let node = &styled.node_data.as_container()[id];
    let state = StyledNodeState::new();
    macro_rules! read {
        ($($getter:ident),*) => {
            vec![$((stringify!($getter), format!("{:?}", cache.$getter(node, &id, &state)))),*]
        };
    }
    read!(
        get_width,
        get_height,
        get_min_width,
        get_min_height,
        get_max_width,
        get_max_height,
        get_flex_grow,
        get_flex_shrink,
        get_flex_basis,
        get_align_self
    )
}

#[test]
fn what_an_app_says_about_a_widgets_root_is_what_the_cascade_answers() {
    let wanted = resolved(Dom::create_div().with_css(APPS_CSS));
    let mut failures = Vec::new();
    for theme in ["flat", "flora"] {
        let _scope = ThemeScope::enter(AzString::from(theme));
        for (name, widget) in widgets() {
            for ((property, want), (_, got)) in wanted.iter().zip(resolved(widget.with_css(APPS_CSS))) {
                if *want != got {
                    failures.push(format!("{theme} {name}: {property} is {got}, the app said {want}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} property(ies) the app could not change:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn a_widget_keeps_its_own_layout_when_the_app_says_nothing() {
    // The default is what it was: a slider's track is 200 px wide.
    let width = |dom: Dom| resolved(dom).into_iter().find(|(p, _)| *p == "get_width").map(|(_, v)| v).unwrap_or_default();
    assert_eq!(width(Slider::create(50.0, 0.0, 100.0).dom()), width(Dom::create_div().with_css("width: 200px;")));
}
