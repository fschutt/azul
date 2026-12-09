//! The layout waits for the font registry's scan of the system only where it needs a face from it.
//!
//! On a font cache MISS (the first start after an install, an OS update or a changed font) that scan takes hundreds of
//! milliseconds on a desktop and seconds on a phone. The host gives the font manager a gate (`SystemFontsGate`); the layout
//! asks it - where its chains are resolved - for the stacks the faces registered in MEMORY (azul's own, the app's) do not
//! draw: a stack must open with faces in memory that draw every character of the text. Each way the rule could say "no
//! need" wrongly is a test here (a character no face draws, a stack that opens with a system family, a stack with no memory
//! family at all, a second stack, a DOM without text, a child DOM, text that comes later), next to the cases it must say
//! "no need" to (the text covered by one face, by two faces of one stack together, names after the memory families that do
//! not change the answer, line breaks that are no glyph, a face of the fallback tier - the tier azul's own and the app's
//! faces are registered in).
//!
//! The gate here waits for nothing and writes down what it was asked for.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

use azul_core::{dom::Dom, styled_dom::StyledDom};
use azul_css::props::basic::PhysicalSize;
use azul_layout::{
    cpurender::{render_component_preview, ComponentPreviewOptions},
    solver3::getters::collect_and_resolve_font_chains_covering,
    text3::cache::{
        missing_coverage_faces, FontChainKey, FontChainKeyOrRef, FontSelector, FontStack, InlineContent,
        MemoryFontTier, StyleProperties, StyledRun, SystemFontsGate, SystemFontsWait,
    },
};
use rust_fontconfig::{FcFontCache, UnicodeRange};

use crate::variable_fonts::{page, static_face_path, Manager};

/// What a gate was asked: the family lists and the reason.
type Asked = Vec<(Vec<Vec<String>>, String)>;

/// A gate that waits for nothing and writes down what it was asked for.
#[derive(Debug)]
struct Recorder {
    pending: bool,
    asked: Mutex<Asked>,
}

impl Recorder {
    fn new(pending: bool) -> Arc<Self> {
        Arc::new(Self {
            pending,
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Asked {
        self.asked.lock().expect("the record").clone()
    }
}

impl SystemFontsGate for Recorder {
    fn pending(&self) -> bool {
        self.pending
    }

    fn wait_for(&self, stacks: &[Vec<String>], why: &str) {
        self.asked
            .lock()
            .expect("the record")
            .push((stacks.to_vec(), why.to_string()));
    }

    fn take_waits(&self) -> Vec<SystemFontsWait> {
        Vec::new()
    }
}

fn range(start: u32, end: u32) -> UnicodeRange {
    UnicodeRange { start, end }
}

/// Basic Latin, as a face would register it.
fn latin() -> Vec<UnicodeRange> {
    vec![range(0x20, 0x7e)]
}

/// A manager with each `(family, coverage)` registered from memory in `tier` with exactly that coverage, asking `gate`.
/// The face is a static one (a variable face would be drawn as an instance made on the way).
fn manager_with(
    faces: &[(&str, Vec<UnicodeRange>)],
    tier: MemoryFontTier,
    gate: &Arc<Recorder>,
) -> Manager {
    let file = std::fs::read(static_face_path()).expect("the face is checked in");
    let mut manager = Manager::new(FcFontCache::default()).expect("font manager");
    for (family, coverage) in faces {
        let _ = manager.register_named_font_in_tier(family, &file, coverage.clone(), tier);
    }
    let gate: Arc<dyn SystemFontsGate> = gate.clone();
    manager.system_fonts_gate = Some(gate);
    manager
}

/// Resolves the chains of `styled` as the layout does, with the characters `also` kept covered.
fn lay_out(manager: &Manager, styled: &StyledDom, also: &BTreeSet<char>) {
    let _ = collect_and_resolve_font_chains_covering(
        styled,
        &manager.fc_cache,
        manager,
        &azul_css::system::Platform::current(),
        PhysicalSize::new(800.0, 600.0),
        also,
    );
}

fn asks(faces: &[(&str, Vec<UnicodeRange>)], tier: MemoryFontTier, styled: &StyledDom) -> Asked {
    let gate = Recorder::new(true);
    let manager = manager_with(faces, tier, &gate);
    lay_out(&manager, styled, &BTreeSet::new());
    gate.asked()
}

fn primary_asks(faces: &[(&str, Vec<UnicodeRange>)], styled: &StyledDom) -> Asked {
    asks(faces, MemoryFontTier::Primary, styled)
}

#[test]
fn text_set_in_a_registered_family_that_covers_it_needs_no_system_font() {
    let asked = primary_asks(&[("Mem", latin())], &page("Mem", "", "", "Hello, world 123"));
    assert!(asked.is_empty(), "asked {asked:?}");
}

#[test]
fn line_breaks_are_no_glyph_and_are_not_asked_for() {
    let asked = primary_asks(&[("Mem", latin())], &page("Mem", "", "", "two\nlines\tand a tab"));
    assert!(asked.is_empty(), "asked {asked:?}");
}

#[test]
fn one_character_no_registered_face_draws_makes_the_dom_ask_and_the_reason_names_it() {
    for (text, code) in [("Hello 漢", "U+6F22"), ("Hello \u{1f600}", "U+1F600"), ("caf\u{e9}", "U+00E9")] {
        let asked = primary_asks(&[("Mem", latin())], &page("Mem", "", "", text));
        assert_eq!(asked.len(), 1, "{text:?}: asked {asked:?}");
        assert!(asked[0].1.contains(code), "{text:?}: the reason is {:?}", asked[0].1);
        assert!(asked[0].1.contains("\"Mem\""), "{text:?}: the reason is {:?}", asked[0].1);
    }
}

#[test]
fn a_stack_that_names_no_registered_family_asks_for_its_families() {
    let asked = primary_asks(&[("Mem", latin())], &page("Some Installed Family", "", "", "Hello"));
    assert_eq!(asked.len(), 1, "asked {asked:?}");
    assert!(
        asked[0].0.iter().any(|stack| stack.first().map(String::as_str) == Some("Some Installed Family")),
        "asked for {:?}",
        asked[0].0
    );
    assert!(
        asked[0].1.contains("opens with a system family"),
        "the reason is {:?}",
        asked[0].1
    );
}

#[test]
fn a_stack_that_opens_with_a_system_family_asks_whatever_follows() {
    // The system face would draw the characters it has before the memory face after it.
    let styled = page("Mem", "", "font-family: \"Some System Font\", \"Mem\"", "Hello");
    assert_eq!(primary_asks(&[("Mem", latin())], &styled).len(), 1);
    let generic = page("Mem", "", "font-family: system-ui, \"Mem\"", "Hello");
    assert_eq!(primary_asks(&[("Mem", latin())], &generic).len(), 1, "a generic family is the system's too");
}

#[test]
fn names_after_the_registered_families_do_not_change_the_answer() {
    // The design's own stack: its faces, then the serifs a desktop has.
    let styled = page(
        "Mem",
        "",
        "font-family: \"Mem\", \"Hoefler Text\", Georgia, serif",
        "Hello",
    );
    let asked = primary_asks(&[("Mem", latin())], &styled);
    assert!(asked.is_empty(), "asked {asked:?}");
}

#[test]
fn a_face_of_the_fallback_tier_counts_like_one_of_the_primary_tier() {
    // azul's bundled faces and the app's own are registered in the fallback tier.
    let faces = [("Mem", latin())];
    let tier = MemoryFontTier::Fallback;
    assert!(asks(&faces, tier, &page("Mem", "", "", "Hello, world 123")).is_empty());
    assert_eq!(asks(&faces, tier, &page("Mem", "", "", "Hello 漢")).len(), 1);
    let stack = page("Mem", "", "font-family: \"Mem\", Georgia, \"Times New Roman\", serif", "Hello");
    assert!(asks(&faces, tier, &stack).is_empty(), "the names after the face are the system's and are not asked");
}

#[test]
fn the_registered_faces_of_one_stack_cover_the_text_together() {
    let faces = [("Latin", latin()), ("Greek", vec![range(0x370, 0x3ff)])];
    let both = "font-family: \"Latin\", \"Greek\"";
    assert!(primary_asks(&faces, &page("Latin", "", both, "a \u{3b1}")).is_empty());
    assert_eq!(primary_asks(&faces, &page("Latin", "", both, "a 漢")).len(), 1);
    // The second face is not in the stack: its characters are not drawn.
    assert_eq!(primary_asks(&faces, &page("Latin", "", "", "a \u{3b1}")).len(), 1);
}

#[test]
fn every_stack_of_the_dom_must_be_drawn_by_registered_faces() {
    let text = |s: &str| Dom::create_text_do_not_use_without_block_level_wrapper(s);
    let mut covered_only = Dom::create_body().with_child(
        Dom::create_div()
            .with_css("font-family: \"Mem\"; font-size: 16px;")
            .with_child(text("one")),
    );
    let styled = StyledDom::create(&mut covered_only, azul_css::css::Css::empty());
    assert!(primary_asks(&[("Mem", latin())], &styled).is_empty());

    let mut with_a_system_stack = Dom::create_body()
        .with_child(
            Dom::create_div()
                .with_css("font-family: \"Mem\"; font-size: 16px;")
                .with_child(text("one")),
        )
        .with_child(
            Dom::create_div()
                .with_css("font-family: \"Some Installed Family\"; font-size: 16px;")
                .with_child(text("two")),
        );
    let styled = StyledDom::create(&mut with_a_system_stack, azul_css::css::Css::empty());
    let asked = primary_asks(&[("Mem", latin())], &styled);
    assert_eq!(asked.len(), 1, "one wait for the DOM: {asked:?}");
    let names: Vec<_> = asked[0].0.iter().filter_map(|stack| stack.first().cloned()).collect();
    assert!(names.iter().any(|n| n == "Some Installed Family"), "the second stack is asked for: {names:?}");
    assert!(!names.iter().any(|n| n == "Mem"), "the first is not: {names:?}");
}

#[test]
fn a_dom_without_a_stack_has_nothing_to_ask_for_and_a_text_of_spaces_asks_as_a_line_still_takes_a_face() {
    let mut empty = Dom::create_body();
    let styled = StyledDom::create(&mut empty, azul_css::css::Css::empty());
    let asked = primary_asks(&[("Mem", latin())], &styled);
    // No text, no stack: nothing the layout resolves names a family, so nothing is asked of the system either.
    assert!(asked.is_empty(), "asked {asked:?}");
    let spaces = page("Mem", "", "", "   ");
    let asked = primary_asks(&[("Mem", latin())], &spaces);
    assert_eq!(asked.len(), 1, "a text of spaces: {asked:?}");
    assert!(asked[0].1.contains("no text a face has to draw"), "the reason is {:?}", asked[0].1);
}

#[test]
fn without_registered_faces_everything_asks() {
    assert_eq!(primary_asks(&[], &page("Mem", "", "", "Hello")).len(), 1);
}

#[test]
fn a_gate_that_is_not_pending_is_never_asked() {
    // A hit, or a scan that is over: the registry has what the layout needs.
    let gate = Recorder::new(false);
    let manager = manager_with(&[("Mem", latin())], MemoryFontTier::Primary, &gate);
    lay_out(&manager, &page("Some Installed Family", "", "", "Hello 漢"), &BTreeSet::new());
    assert!(gate.asked().is_empty());
}

#[test]
fn a_private_use_character_is_the_icon_fonts_and_is_not_asked_of_the_faces_in_memory() {
    // An icon is a glyph of an embedded face at U+E145 or the like, in a DOM whose text is drawn by the faces in memory:
    // no face in memory has it and no system face draws it, so the stacks of the text are not made to wait for it.
    let asked = primary_asks(&[("Mem", latin())], &page("Mem", "", "", "Add \u{e145} item"));
    assert!(asked.is_empty(), "asked {asked:?}");
    // The same character does not hide a character that IS owed to the system.
    let asked = primary_asks(&[("Mem", latin())], &page("Mem", "", "", "Add \u{e145} 漢"));
    assert_eq!(asked.len(), 1, "asked {asked:?}");
    assert!(asked[0].1.contains("U+6F22"), "the reason is {:?}", asked[0].1);
}

#[test]
fn a_picture_for_the_tray_asks_the_gate_of_the_manager_it_is_made_for() {
    // The picture of a tray icon or an app icon is made by `render_component_preview` on a font manager of its own:
    // it takes the gate of the manager it is made for, so that an icon set in faces in memory (an icon font) does not
    // wait for the scan of the system's fonts and one set in a system family does.
    let gate = Recorder::new(true);
    let manager = manager_with(&[("Mem", latin())], MemoryFontTier::Primary, &gate);
    let render = |family: &str| {
        let options = ComponentPreviewOptions {
            width: Some(64.0),
            height: Some(64.0),
            dpi_factor: 1.0,
            ..ComponentPreviewOptions::default()
        };
        render_component_preview(&page(family, "", "", "Hi"), &manager, options, None).expect("a picture")
    };
    let _ = render("Mem");
    assert!(gate.asked().is_empty(), "set in a face in memory: asked {:?}", gate.asked());
    let _ = render("Some Installed Family");
    assert_eq!(gate.asked().len(), 1, "set in a system family: {:?}", gate.asked());
}

#[test]
fn a_manager_without_a_gate_never_waits() {
    let file = std::fs::read(static_face_path()).expect("the face is checked in");
    let mut manager = Manager::new(FcFontCache::default()).expect("font manager");
    let _ = manager.register_named_font("Mem", &file, latin());
    assert!(manager.system_fonts_gate.is_none());
    lay_out(&manager, &page("Some Installed Family", "", "", "Hello"), &BTreeSet::new());
}

#[test]
fn a_child_dom_that_the_first_did_not_hold_asks_for_its_own_stacks() {
    // The window lays the root out, then the child DOM of a virtual view: each resolves its chains, and each asks.
    let gate = Recorder::new(true);
    let manager = manager_with(&[("Mem", latin())], MemoryFontTier::Primary, &gate);
    lay_out(&manager, &page("Mem", "", "", "the root"), &BTreeSet::new());
    assert!(gate.asked().is_empty(), "the root is drawn by the faces in memory");
    lay_out(&manager, &page("Some Installed Family", "", "", "the child"), &BTreeSet::new());
    assert_eq!(gate.asked().len(), 1, "the child names a system family");
}

#[test]
fn text_the_window_keeps_covered_is_asked_for_with_the_dom() {
    // `also`: the characters of text typed into a field and not yet in the DOM.
    let gate = Recorder::new(true);
    let manager = manager_with(&[("Mem", latin())], MemoryFontTier::Primary, &gate);
    let also: BTreeSet<char> = std::iter::once('漢').collect();
    lay_out(&manager, &page("Mem", "", "", "Hello"), &also);
    let asked = gate.asked();
    assert_eq!(asked.len(), 1, "asked {asked:?}");
    assert!(asked[0].1.contains("U+6F22"), "the reason is {:?}", asked[0].1);
}

#[test]
fn a_run_of_typed_text_no_face_of_its_chain_draws_asks_before_its_face_is_looked_up() {
    let gate = Recorder::new(true);
    let manager = manager_with(&[("Mem", latin())], MemoryFontTier::Primary, &gate);
    // The chain the layout resolved for the stack of the page: the face in memory draws Basic Latin.
    let resolved = collect_and_resolve_font_chains_covering(
        &page("Mem", "", "", "Hello"),
        &manager.fc_cache,
        &manager,
        &azul_css::system::Platform::current(),
        PhysicalSize::new(800.0, 600.0),
        &BTreeSet::new(),
    );
    let (key, chain) = resolved
        .chains
        .iter()
        .find_map(|(key, chain)| match key {
            FontChainKeyOrRef::Chain(key) => Some((key.clone(), chain.clone())),
            FontChainKeyOrRef::Ref(_) => None,
        })
        .expect("a chain for the stack of the page");
    let selectors: Vec<FontSelector> = key
        .font_families
        .iter()
        .map(|family| FontSelector {
            family: family.clone(),
            request: key.request.clone(),
            unicode_ranges: Vec::new(),
        })
        .collect();
    assert_eq!(FontChainKey::from_selectors(&selectors), key, "premise: the run's stack is the page's");
    let run = |text: &str| {
        InlineContent::Text(StyledRun {
            text: Arc::from(text),
            style: Arc::new(StyleProperties {
                font_stack: FontStack::Stack(selectors.clone()),
                ..StyleProperties::default()
            }),
            logical_start_byte: 0,
            source_node_id: None,
        })
    };
    let loaded = manager.get_loaded_fonts();
    let lookup = |content: &[InlineContent]| {
        missing_coverage_faces(
            content,
            &mut |k| (k == &key).then(|| chain.clone()),
            &manager.fc_cache,
            &*loaded,
            manager.system_fonts_gate.as_deref(),
        )
    };
    let _ = lookup(&[run("Hello")]);
    assert!(gate.asked().is_empty(), "the chain draws the text: nothing to look up, nothing to wait for");
    let _ = lookup(&[run("Hello 漢")]);
    assert_eq!(gate.asked().len(), 1, "the character no face draws is looked up in the system: {:?}", gate.asked());
}

/// A page of the widget `widget`, set in the registered family "Mem" as an app with its own faces
/// sets it.
fn page_of_widget(widget: Dom) -> StyledDom {
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_css("font-family: \"Mem\"; font-size: 16px;")
            .with_child(widget),
    );
    StyledDom::create(&mut dom, azul_css::css::Css::empty())
}

#[test]
fn a_time_pickers_arrows_are_icons_and_name_no_character_to_wait_for() {
    // The arrows were the characters U+25B2 and U+25BC: no face an app bundles draws them, so a
    // time picker made the layout wait for the whole listing of the system's fonts.
    use azul_layout::widgets::time_picker::TimePicker;
    for is_24h in [false, true] {
        let styled = page_of_widget(TimePicker::create(7, 8).with_24h(is_24h).dom());
        let asked = primary_asks(&[("Mem", latin())], &styled);
        assert!(asked.is_empty(), "24h {is_24h}: the layout waits for the system fonts: {asked:?}");
    }
    // The check does see such a character: the old arrows, as text, name themselves.
    let arrows = Dom::create_div().with_child(Dom::create_text_do_not_use_without_block_level_wrapper("\u{25B2}"));
    let asked = primary_asks(&[("Mem", latin())], &page_of_widget(arrows));
    assert_eq!(asked.len(), 1, "premise: the triangle waits: {asked:?}");
    assert!(asked[0].1.contains("U+25B2"), "the reason names the character: {:?}", asked[0].1);
}

/// Latin-1 as a text face registers it: the letters of the widgets and the spaces and dots of their hints.
fn latin1() -> Vec<UnicodeRange> {
    vec![range(0x20, 0x7e), range(0xa0, 0xff)]
}

/// What the layout asks of the system for `widget`, set in a registered family that draws Latin-1.
fn widget_asks(widget: Dom) -> Asked {
    primary_asks(&[("Mem", latin1())], &page_of_widget(widget))
}

/// The check sees `ch`: set as a text of a node, it makes the layout wait, and the reason names it.
fn the_character_as_text_waits_and_is_named(ch: char) {
    let text = Dom::create_div().with_child(Dom::create_text_do_not_use_without_block_level_wrapper(ch.to_string()));
    let asked = widget_asks(text);
    let code = format!("U+{:04X}", u32::from(ch));
    assert_eq!(asked.len(), 1, "premise: {code} waits: {asked:?}");
    assert!(asked[0].1.contains(&code), "the reason names the character: {:?}", asked[0].1);
}

#[test]
fn a_tab_overviews_control_key_is_an_icon_and_names_no_character_to_wait_for() {
    // The keys of the rows and of the footer were set in the system font for the character U+2303 (control),
    // which no face an app bundles draws: a tab overview made the layout wait for the system's fonts.
    use azul_css::AzString;
    use azul_layout::widgets::{
        tab_overview::{TabOverview, TabOverviewItem, TabOverviewItemVec},
        themes::UiTheme,
    };
    let items = TabOverviewItemVec::from_vec(
        (1..=2)
            .map(|i| {
                TabOverviewItem::create(
                    AzString::from("folder"),
                    AzString::from(format!("Folder {i}")),
                    AzString::from(format!("Home / Folder {i}")),
                    AzString::from(format!("\u{2303}{i}")),
                )
            })
            .collect(),
    );
    let overview = TabOverview::create(items, 0).with_theme(UiTheme::Flat).with_words(
        AzString::from("Tabs"),
        AzString::from("New tab"),
        AzString::from("\u{2303}T"),
        AzString::from("\u{2303}T new tab \u{00B7} \u{2303}W close"),
    );
    let asked = widget_asks(overview.dom());
    assert!(asked.is_empty(), "the layout waits for the system fonts: {asked:?}");
    the_character_as_text_waits_and_is_named('\u{2303}');
}

#[test]
fn the_arrows_of_the_tab_flip_chips_are_icons_and_name_no_character_to_wait_for() {
    // The chips said "\u{2191} name" and "\u{2193} name": the characters U+2191 and U+2193 are in no face an app bundles.
    use azul_core::{callbacks::Update, refany::RefAny};
    use azul_css::{AzString, StringVec};
    use azul_layout::{
        callbacks::CallbackInfo,
        widgets::tabs::{TabContent, TabHeader, TabHeaderState, TabOnClickCallbackType},
    };
    extern "C" fn on_click(_: RefAny, _: CallbackInfo, _: TabHeaderState) -> Update {
        Update::DoNothing
    }
    let labels = StringVec::from_vec(["tab 0", "tab 1", "tab 2"].iter().map(|l| AzString::from(*l)).collect());
    let header = TabHeader::create(labels)
        .with_active_tab(1)
        .with_on_click(RefAny::new(0usize), on_click as TabOnClickCallbackType);
    let panel = TabContent::new(Dom::create_div()).with_flip_of(&header).dom();
    let asked = widget_asks(panel);
    assert!(asked.is_empty(), "the layout waits for the system fonts: {asked:?}");
    the_character_as_text_waits_and_is_named('\u{2191}');
    the_character_as_text_waits_and_is_named('\u{2193}');
}

#[test]
fn the_command_key_of_an_address_bars_search_hint_is_an_icon_and_names_no_character_to_wait_for() {
    // The hint said "\u{2318}F": the character U+2318 is in no face an app bundles. The bar's two text
    // fields are set in the system UI font by design, so the whole bar waits for that: the test takes
    // the node of the hint out of the bar and asks about it alone.
    use azul_core::dom::IdOrClass;
    use azul_css::{AzString, StringVec};
    use azul_layout::widgets::{
        address_bar::{AddressBar, SEARCH_HINT_CLASS},
        themes::UiTheme,
    };
    fn find_class<'a>(dom: &'a Dom, class: &str) -> Option<&'a Dom> {
        let has = dom
            .root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, IdOrClass::Class(name) if name.as_str() == class));
        if has {
            return Some(dom);
        }
        dom.children.as_ref().iter().find_map(|child| find_class(child, class))
    }
    let crumbs = StringVec::from_vec(["This PC", "Home", "Documents"].iter().map(|c| AzString::from(*c)).collect());
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let bar = AddressBar::create(crumbs.clone())
            .with_path(AzString::from("/Users/me/Documents"))
            .with_search_shortcut(AzString::from("\u{2318}F"))
            .with_theme(theme);
        let dom = bar.dom();
        let hint = find_class(&dom, SEARCH_HINT_CLASS).expect("the search hint is in the bar");
        let asked = widget_asks(hint.clone());
        assert!(asked.is_empty(), "{theme:?}: the layout waits for the system fonts: {asked:?}");
    }
    the_character_as_text_waits_and_is_named('\u{2318}');
}

#[test]
fn a_key_hint_made_for_an_app_is_icons_and_words_and_names_no_character_to_wait_for() {
    // `Dom::create_key_hint`: the apps' command bars, shortcut pages, tab chords and chip counts. The symbols
    // of the modifier keys, the arrows and the caps of named keys have an icon in the icon font; no face an
    // app bundles draws them.
    use azul_layout::widgets::key_hint::key_hint_dom;
    // A hint is part of a window that has words: beside one, as in an app (a DOM of icons and spaces alone has no
    // text a face has to draw, and the layout asks for that by design).
    let beside_a_word = |hint: &str| {
        Dom::create_div()
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Keys"))
            .with_child(key_hint_dom(hint))
    };
    for hint in [
        "\u{2318}K",
        "\u{2303}\u{2325}T",
        "\u{2191}2 \u{2193}10",
        "\u{2190} \u{2192}",
        "\u{21A9} \u{21E5} \u{232B}",
        "\u{21DE} \u{21DF} \u{2196} \u{2198}",
        "ICE 597 \u{2192} M\u{fc}nchen",
        "Ctrl+Shift+S",
    ] {
        let asked = widget_asks(beside_a_word(hint));
        assert!(asked.is_empty(), "{hint:?}: the layout waits for the system fonts: {asked:?}");
    }
    for ch in [
        '\u{2191}', '\u{2193}', '\u{2190}', '\u{2192}', '\u{21A9}', '\u{21E5}', '\u{232B}', '\u{21DE}',
        '\u{21DF}', '\u{2196}', '\u{2198}', '\u{2318}', '\u{2303}', '\u{2325}',
    ] {
        the_character_as_text_waits_and_is_named(ch);
    }
    // Shift has no icon in the font: it stays text, and the layout rightly waits for a face that has it.
    let asked = widget_asks(beside_a_word("\u{21E7}S"));
    assert_eq!(asked.len(), 1, "shift stays text: {asked:?}");
    assert!(asked[0].1.contains("U+21E7"), "the reason names the character: {:?}", asked[0].1);
}

#[test]
fn the_math_symbols_of_a_calculators_keys_wait_for_the_system_until_an_app_face_draws_them() {
    // AzCalculator under flora names EB Garamond, whose bundled slice is Latin. The radical sign, the cube root, pi,
    // the superscript minus, the subscripts and the erase key are in no bundled face, so a keypad made the layout wait
    // for the system's fonts. The app registers a small face of them (`AzCalc Math`) and its stacks name it right
    // after Garamond.
    use azul_layout::text3::ui_fonts::eb_garamond_ranges;
    const MATH: &[u8] = include_bytes!("../../examples/azul-calculator/fonts/CalcMath-Regular.ttf");
    let (pattern, _) = rust_fontconfig::FcParseFontBytes(MATH, "AzCalc Math")
        .expect("the face parses")
        .into_iter()
        .next()
        .expect("one face");
    let tier = MemoryFontTier::Fallback;
    let garamond = [("EB Garamond", eb_garamond_ranges())];
    let both = [("EB Garamond", eb_garamond_ranges()), ("AzCalc Math", pattern.unicode_ranges)];
    let hand = "font-family: \"EB Garamond\", Georgia, \"Times New Roman\", serif";
    let hand_and_math = "font-family: \"EB Garamond\", \"AzCalc Math\", Georgia, \"Times New Roman\", serif";
    // What Garamond has: no wait, with the face or without.
    for key in ["7", "+/\u{2212}", "M\u{2212}", "x\u{b2}", "x\u{b3}", "\u{d7}", "\u{f7}", "sin"] {
        assert!(asks(&garamond, tier, &page("EB Garamond", "", hand, key)).is_empty(), "{key:?}");
        assert!(asks(&both, tier, &page("EB Garamond", "", hand_and_math, key)).is_empty(), "{key:?}");
    }
    // What it lacks: the layout waits and names the character, until the face draws it. (U+202F, the narrow no-break
    // space of a group separator, is no glyph to the gate: it never asks for it, so it is no premise here.)
    for (key, code) in [
        ("\u{221a}x", "U+221A"),
        ("\u{221b}x", "U+221B"),
        ("\u{3c0}", "U+03C0"),
        ("sin\u{207b}\u{b9}", "U+207B"),
        ("log\u{2082}", "U+2082"),
        ("\u{232b}", "U+232B"),
        ("\u{393}(x)", "U+0393"),
        ("1\u{66b}5", "U+066B"),
    ] {
        let asked = asks(&garamond, tier, &page("EB Garamond", "", hand, key));
        assert_eq!(asked.len(), 1, "premise {key:?}: the key waits: {asked:?}");
        assert!(asked[0].1.contains(code), "{key:?}: the reason is {:?}", asked[0].1);
        let asked = asks(&both, tier, &page("EB Garamond", "", hand_and_math, key));
        assert!(asked.is_empty(), "{key:?}: still waits with the app's face: {asked:?}");
        // The face counts only where the stack names it.
        let asked = asks(&both, tier, &page("EB Garamond", "", hand, key));
        assert_eq!(asked.len(), 1, "{key:?}: a stack that does not name the face waits: {asked:?}");
    }
}
