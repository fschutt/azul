//! The words of the sidebar family (the sidebar and its rail, the location block, the phone's action sheet, the preview's grip): a
//! control declares a KEY as its name, and the accessibility tree says it in the language of the window - with the engine's English or
//! German word when the app registered no message of that id, never as the key (an app that wants other words defines the id: its
//! message wins, as for the title bar's controls: `the_engines_own_words_name_its_controls.rs`).
#![cfg(feature = "a11y")]

use azul_core::{
    callbacks::Update,
    dom::Dom,
    geom::LogicalSize,
    refany::RefAny,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::AzString;
use azul_layout::{
    callbacks::{CallbackInfo, ExternalSystemCallbacks},
    widgets::{
        action_sheet::{ActionSheet, ActionSheetItem},
        location_bar::{LocationBar, LocationEvent, LocationOnEventCallbackType},
        preview::Preview,
        sidebar::{Sidebar, SidebarCollab, SidebarRow, SidebarSection, SidebarState},
        sidebar_layout::FormFactor,
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

fn lay_out(lw: &mut LayoutWindow, mut dom: Dom) -> accesskit::TreeUpdate {
    let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(800.0, 600.0);
    lw.current_window_state = ws.clone();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(
        styled_dom,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut dbg,
    )
    .unwrap();
    lw.update_a11y_tree();
    lw.a11y_manager.full_tree()
}

/// Every name and description of the tree. The visible text (the labels and paragraphs of the page) is the DOM pass's: a build with
/// the `fluent` feature translates it (see [`tree_in`]), one without it has no localisation of text at all, so there it is left out.
fn said(update: &accesskit::TreeUpdate) -> Vec<String> {
    let visible_text_is_translated = cfg!(feature = "fluent");
    update
        .nodes
        .iter()
        .filter(|(_, n)| visible_text_is_translated || !matches!(n.role(), accesskit::Role::Label | accesskit::Role::Paragraph))
        .flat_map(|(_, n)| [n.label().map(str::to_string), n.description().map(str::to_string)])
        .flatten()
        .collect()
}

/// What the window says of `dom`, in `language`: the layout pass's translation of the text nodes first (a window whose app registered no
/// resources runs it with a localizer that has no message, so that only the engine's words answer), then the accessibility tree.
fn tree_in(language: &str, dom: Dom) -> Vec<String> {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let _ = lw.set_locale(language);
    #[allow(unused_mut)]
    let mut page = Dom::create_body().with_child(dom);
    #[cfg(feature = "fluent")]
    azul_layout::fluent::translate_texts_in_dom(&mut page, &azul_layout::fluent::FluentLocalizerHandle::default(), language);
    said(&lay_out(&mut lw, page))
}

fn documents() -> Sidebar {
    let section = SidebarSection::create(AzString::from("Open"))
        .with_row(
            SidebarRow::create(AzString::from("book1.xlsx"))
                .with_collab(SidebarCollab::Off)
                .with_disclosure(true),
        )
        .with_row(SidebarRow::create(AzString::from("book2.xlsx")).with_collab(SidebarCollab::On).with_disclosure(false));
    Sidebar::create().with_section(section).with_form(FormFactor::Desktop)
}

/// The words each control says in English and in German, by state: `(what is built, [(English, German)])`.
fn assert_says(build: impl Fn() -> Dom, words: &[(&str, &str)]) {
    let english = tree_in("en-US", build());
    let german = tree_in("de-DE", build());
    for (en, de) in words {
        assert!(english.iter().any(|w| w == en), "an English window says `{en}`: {english:?}");
        assert!(german.iter().any(|w| w == de), "a German window says `{de}`: {german:?}");
    }
    for window in [&english, &german] {
        assert!(!window.iter().any(|w| w.starts_with("azul-")), "no window says a key of the engine's table: {window:?}");
    }
}

#[test]
fn the_sidebar_says_its_toggle_and_its_rows_controls_in_the_language_of_the_window() {
    assert_says(
        || documents().with_state(SidebarState::Expanded).dom(),
        &[
            ("Sidebar", "Seitenleiste"),
            ("Collapse sidebar", "Seitenleiste einklappen"),
            ("Collapse", "Zuklappen"),
            ("Expand", "Aufklappen"),
            ("Activate collaboration", "Zusammenarbeit aktivieren"),
            ("Collaboration is on, turn it off", "Zusammenarbeit ist aktiv, ausschalten"),
        ],
    );
    // the foot row's words are VISIBLE text as well as the name of the button: the German window does not show the English line
    let german = tree_in("de-DE", documents().with_state(SidebarState::Expanded).dom());
    assert!(!german.iter().any(|w| w == "Collapse sidebar"), "the visible line is German too: {german:?}");
    assert_says(|| documents().with_state(SidebarState::Rail).dom(), &[("Expand the sidebar", "Seitenleiste ausklappen")]);
    assert_says(|| documents().with_state(SidebarState::Handle).dom(), &[("Show the sidebar", "Seitenleiste einblenden")]);
}

extern "C" fn listener(_: RefAny, _: CallbackInfo, _: LocationEvent) -> Update {
    Update::DoNothing
}

#[test]
fn the_location_block_says_its_pen_its_more_button_and_its_field_in_the_language_of_the_window() {
    // the pen and the "..." button are drawn for an app that listens to the block
    let block = || {
        LocationBar::create(AzString::from("Fonts"))
            .with_editable(true)
            .with_more(true)
            .with_on_event(RefAny::new(()), listener as LocationOnEventCallbackType)
    };
    assert_says(|| block().dom(), &[("Edit the location", "Ort bearbeiten"), ("More", "Mehr")]);
    assert_says(|| block().with_editing(true, AzString::from("Fonts")).dom(), &[("Location", "Ort")]);
}

#[test]
fn the_sheet_and_the_preview_grip_say_their_words_in_the_language_of_the_window() {
    let sheet = || {
        ActionSheet::create()
            .with_item(ActionSheetItem::create(AzString::from("Rename"), AzString::from("edit"), 1))
            .with_form(FormFactor::Phone)
            .with_open(true)
            .dom()
    };
    assert_says(sheet, &[("Close", "Schlie\u{00DF}en"), ("Actions", "Aktionen")]);
    // no title: the engine's word, visible in the bar and said as the pane's name; the grip says Resize and what it resizes
    assert_says(
        || Preview::create(Dom::create_div(), Dom::create_div()).with_form(FormFactor::Phone).dom(),
        &[("Resize", "Gr\u{00F6}\u{00DF}e \u{00E4}ndern"), ("Preview", "Vorschau")],
    );
    // a title the app gave is the app's
    let titled = tree_in("de-DE", Preview::create(Dom::create_div(), Dom::create_div()).with_title(AzString::from("report.pdf")).dom());
    assert!(titled.iter().any(|w| w == "report.pdf") && !titled.iter().any(|w| w == "Vorschau"), "{titled:?}");
}
