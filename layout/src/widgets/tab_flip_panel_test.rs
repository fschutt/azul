//! The flip of a tab panel as a widget: when the panel flips at all, what it carries (the five
//! callbacks, the dataset, the two hint chips) and what a rebuild keeps.
//!
//! The rules of the gestures themselves are `tab_flip_test.rs`.
//!
//! Not compiled by the author (house rule).

use azul_core::{
    callbacks::Update,
    dom::{Dom, IdOrClass, IdOrClass::Class, NodeType},
    refany::RefAny,
};
use azul_css::{AzString, StringVec};

use super::*;
use crate::widgets::tab_flip::TabFlip;

fn labels(n: usize) -> StringVec {
    StringVec::from_vec((0..n).map(|i| AzString::from(format!("tab {i}"))).collect())
}

extern "C" fn on_click(_: RefAny, _: CallbackInfo, _: TabHeaderState) -> Update {
    Update::DoNothing
}

fn header(n: usize, active: usize) -> TabHeader {
    TabHeader::create(labels(n))
        .with_active_tab(active)
        .with_on_click(RefAny::new(0usize), on_click as TabOnClickCallbackType)
}

fn classes_of(node: &Dom) -> Vec<String> {
    node.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .filter_map(|c| match c {
            Class(s) => Some(s.as_str().to_string()),
            IdOrClass::Id(_) => None,
        })
        .collect()
}

/// The parts of a chip's label (the arrow, then the name): whether each is a paragraph, the text it
/// holds (the arrow is an icon: `icon(<name>)`) and whether the text is a translation key.
fn chip_paragraphs(chip: &Dom) -> Vec<(bool, String, bool)> {
    chip.children.as_ref()[0]
        .children
        .as_ref()
        .iter()
        .map(|paragraph| {
            if let NodeType::Icon(name) = paragraph.root.get_node_type() {
                return (false, format!("icon({})", name.as_str()), false);
            }
            let is_p = matches!(paragraph.root.get_node_type(), NodeType::P);
            match paragraph.children.as_ref()[0].root.get_node_type() {
                NodeType::Text(text) => (
                    is_p,
                    text.as_ref().as_str().to_string(),
                    text.as_ref().is_localizable(),
                ),
                other => panic!("a chip's paragraph holds a text, got {other:?}"),
            }
        })
        .collect()
}

/// What a chip says, as one line: the arrow and the name.
fn chip_text(chip: &Dom) -> String {
    chip_paragraphs(chip)
        .into_iter()
        .map(|(_, text, _)| text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every `<div>` of `dom` whose only child is a text: what the engine's lint `div-as-text` reports.
fn divs_that_hold_only_a_text(dom: &Dom, found: &mut Vec<String>) {
    if matches!(dom.root.get_node_type(), NodeType::Div) {
        if let [only] = dom.children.as_ref() {
            if let NodeType::Text(text) = only.root.get_node_type() {
                found.push(text.as_ref().as_str().to_string());
            }
        }
    }
    for child in dom.children.as_ref() {
        divs_that_hold_only_a_text(child, found);
    }
}

#[test]
fn a_bar_flips_at_the_edges_unless_told_otherwise() {
    assert_eq!(TabHeader::default().flip, TabFlip::AtEdges);
    assert_eq!(TabHeader::create(labels(3)).flip, TabFlip::AtEdges);
    assert_eq!(
        TabHeader::create(labels(3)).with_flip(TabFlip::Off).flip,
        TabFlip::Off
    );
    assert_eq!(
        TabHeader::create(labels(3)).with_flip(TabFlip::Always).flip,
        TabFlip::Always
    );
}

#[test]
fn a_panel_that_was_not_told_its_bar_does_not_flip() {
    let dom = TabContent::new(Dom::create_div()).dom();
    assert_eq!(dom.children.as_ref().len(), 1, "the group, nothing else");
    assert!(dom.root.get_callbacks().as_ref().is_empty());
    assert_eq!(TabContent::default().flip, TabFlip::Off);
}

#[test]
fn a_panel_flips_only_with_a_bar_that_has_somebody_to_tell_and_a_row_to_flip_in() {
    // No on_click: nobody to tell.
    let silent = TabHeader::create(labels(3));
    assert_eq!(
        TabContent::new(Dom::create_div())
            .with_flip_of(&silent)
            .dom()
            .children
            .as_ref()
            .len(),
        1
    );
    // One tab: nothing to flip to.
    let single = header(1, 0);
    assert_eq!(
        TabContent::new(Dom::create_div())
            .with_flip_of(&single)
            .dom()
            .children
            .as_ref()
            .len(),
        1
    );
    // Off.
    let off = header(3, 1).with_flip(TabFlip::Off);
    let dom = TabContent::new(Dom::create_div()).with_flip_of(&off).dom();
    assert_eq!(dom.children.as_ref().len(), 1);
    assert!(dom.root.get_callbacks().as_ref().is_empty());
}

#[test]
fn a_flipping_panel_takes_the_touches_and_the_wheel_and_has_a_dataset() {
    let bar = header(3, 1);
    let dom = TabContent::new(Dom::create_div()).with_flip_of(&bar).dom();
    // Touch start, move, end, cancel, and the wheel.
    assert_eq!(dom.root.get_callbacks().as_ref().len(), 5);
    assert!(
        dom.root.get_dataset().is_some(),
        "the gesture's state is the panel's dataset"
    );
}

#[test]
fn the_panel_has_the_chips_of_the_neighbours_it_has() {
    let chips = |active: usize| -> Vec<(bool, String)> {
        let bar = header(3, active);
        let dom = TabContent::new(Dom::create_div()).with_flip_of(&bar).dom();
        dom.children.as_ref()[1..]
            .iter()
            .map(|chip| {
                (
                    classes_of(chip).contains(&FLIP_NEXT_CLASS.to_string()),
                    chip_text(chip),
                )
            })
            .collect()
    };
    // The arrow of the finger's way and the name: up for the next tab, down for the previous one.
    assert_eq!(chips(0), vec![(true, "icon(arrow_upward) tab 1".to_string())]);
    assert_eq!(
        chips(1),
        vec![
            (true, "icon(arrow_upward) tab 2".to_string()),
            (false, "icon(arrow_downward) tab 0".to_string())
        ]
    );
    assert_eq!(chips(2), vec![(false, "icon(arrow_downward) tab 1".to_string())]);
}

#[test]
fn a_chip_says_no_word_of_a_language_and_holds_no_div_that_is_only_a_text() {
    // The words of the chip were English literals ("Next: ", "Previous: ") in a German window, and
    // its label a `div` whose only child was a text (the engine's lint `div-as-text`, on every phone
    // run): the label is an arrow and the name, each in a paragraph.
    let bar = header(3, 1);
    let dom = TabContent::new(Dom::create_div()).with_flip_of(&bar).dom();
    for chip in &dom.children.as_ref()[1..] {
        let paragraphs = chip_paragraphs(chip);
        assert_eq!(paragraphs.len(), 2, "an arrow and a name: {paragraphs:?}");
        assert!(paragraphs[1].0, "the name is a paragraph, not a div");
        let arrow = &paragraphs[0].1;
        assert!(
            arrow.starts_with("icon(arrow_"),
            "the first part is the icon of an arrow, not a word: {arrow:?}"
        );
        let text = chip_text(chip);
        assert!(!text.contains("Next") && !text.contains("Previous"), "{text:?}");
    }
    let mut found = Vec::new();
    divs_that_hold_only_a_text(&dom, &mut found);
    assert!(found.is_empty(), "div-as-text in the flipping panel: {found:?}");
}

#[test]
fn the_chip_of_a_ribbon_band_is_built_the_same_way() {
    // The ribbon's content band flips with the same chips (`attach_flip_band`).
    let names = [AzString::from("Home"), AzString::from("Insert"), AzString::from("View")];
    let band = attach_flip_band(
        Dom::create_div(),
        TabFlip::AtEdges,
        1,
        &names,
        crate::widgets::ribbon::OptionRibbonOnTabClick::None,
    );
    let chips: Vec<(bool, String)> = band
        .children
        .as_ref()
        .iter()
        .map(|chip| (classes_of(chip).contains(&FLIP_NEXT_CLASS.to_string()), chip_text(chip)))
        .collect();
    assert_eq!(
        chips,
        vec![
            (true, "icon(arrow_upward) View".to_string()),
            (false, "icon(arrow_downward) Home".to_string())
        ]
    );
    let mut found = Vec::new();
    divs_that_hold_only_a_text(&band, &mut found);
    assert!(found.is_empty(), "div-as-text in the band: {found:?}");
}

#[test]
fn a_name_that_is_a_translation_key_stays_one_in_its_chip() {
    // The label of the pill is translated by the layout pass (a text made with `AzString::tr`); a
    // chip that turned the key into a plain text showed "tab-b" in every window.
    let keys = StringVec::from_vec(vec![
        AzString::tr("tab-a"),
        AzString::tr("tab-b"),
        AzString::tr("tab-c"),
    ]);
    let bar = TabHeader::create(keys)
        .with_active_tab(1)
        .with_on_click(RefAny::new(0usize), on_click as TabOnClickCallbackType);
    let dom = TabContent::new(Dom::create_div()).with_flip_of(&bar).dom();
    let chips = &dom.children.as_ref()[1..];
    assert_eq!(chips.len(), 2);
    for chip in chips {
        let paragraphs = chip_paragraphs(chip);
        assert!(!paragraphs[0].2, "the arrow is a sign, nothing to translate");
        assert!(paragraphs[1].2, "the name is the app's key, translated like the pill's: {paragraphs:?}");
    }
    assert_eq!(chip_text(&chips[0]), "icon(arrow_upward) tab-c");
    assert_eq!(chip_text(&chips[1]), "icon(arrow_downward) tab-a");
}

#[test]
fn the_content_group_comes_first_so_the_pull_finds_it_by_class() {
    let bar = header(3, 1);
    let dom = TabContent::new(Dom::create_div()).with_flip_of(&bar).dom();
    assert!(
        classes_of(&dom.children.as_ref()[0]).contains(&"__azul-native-tabs-content".to_string())
    );
}

#[test]
fn a_rebuild_keeps_the_gesture_and_the_epoch_and_takes_the_new_tab_and_names() {
    let make = |tab: usize, names: &[&str], epoch: u64| {
        RefAny::new(FlipPanelData {
            flip: TabFlip::AtEdges,
            tab,
            names: names.iter().map(|n| AzString::from(*n)).collect(),
            on_flip: FlipTell::Tab(OptionTabOnClick::None),
            gesture: None,
            wheel: crate::widgets::tab_flip::WheelPush::default(),
            epoch,
            origin: None,
        })
    };
    let old = make(1, &["a", "b", "c"], 7);
    let new = make(2, &["a", "b", "c", "d"], 0);
    let mut kept = merge_flip_panel(new, old);
    let data = kept
        .downcast_ref::<FlipPanelData>()
        .expect("the old allocation");
    assert_eq!(data.epoch, 7, "a fling in flight reads this");
    assert_eq!(data.tab, 2);
    assert_eq!(data.names.len(), 4);
}

#[test]
fn the_claims_class_is_the_one_the_guide_names() {
    assert_eq!(CLAIMS_GESTURE_CLASS, "__azul-claims-gesture");
}

#[test]
fn the_arrow_of_a_chip_is_an_icon_and_no_text_holds_u2191_or_u2193() {
    // U+2191 and U+2193 are in no face an app bundles: a text that holds one made the layout wait
    // for the listing of the system's fonts. The chip draws the icons of the icon font.
    use crate::widgets::tab_flip::FlipDirection;
    assert_eq!(FlipDirection::Next.icon(), "arrow_upward");
    assert_eq!(FlipDirection::Previous.icon(), "arrow_downward");
    let bar = header(3, 1);
    let dom = TabContent::new(Dom::create_div()).with_flip_of(&bar).dom();
    fn texts(dom: &Dom, out: &mut Vec<String>) {
        if let NodeType::Text(t) = dom.root.get_node_type() {
            out.push(t.as_ref().as_str().to_string());
        }
        for child in dom.children.as_ref() {
            texts(child, out);
        }
    }
    let mut all = Vec::new();
    texts(&dom, &mut all);
    for text in &all {
        assert!(
            !text.contains('\u{2191}') && !text.contains('\u{2193}'),
            "an arrow is drawn as the character {text:?}"
        );
    }
}
