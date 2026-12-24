//! The bullet of a list item goes with the font of its text.

use super::*;
use crate::widgets::rich_text::petal::PETAL_CLASS;

/// What stands in front of an item.
#[derive(Debug, PartialEq, Eq)]
enum Mark {
    Petals,
    Disc { family: Option<String> },
    Nothing,
}

fn item(runs: Vec<RichRun>) -> RichTextEditor {
    let mut bullet = RichBlock::text(RichBlockKind::Bullet(0), "");
    bullet.set_runs(runs);
    let doc = RichTextDoc::from_blocks(vec![bullet]);
    RichTextEditor::create(RichTextEditorState::create(doc))
}

fn mark_of(host: &Dom) -> Mark {
    fn island(dom: &Dom) -> Option<&Dom> {
        if dom.root.has_class(rich_html::ISLAND_CLASS) {
            return Some(dom);
        }
        dom.children.as_ref().iter().find_map(island)
    }
    let Some(mark) = island(host) else { return Mark::Nothing };
    if mark.root.has_class(PETAL_CLASS) {
        return Mark::Petals;
    }
    let family = mark
        .css
        .as_ref()
        .iter()
        .flat_map(|sheet| sheet.rules.as_ref().iter())
        .flat_map(|rule| rule.declarations.as_ref().iter())
        .find_map(|declaration| match declaration {
            azul_css::css::CssDeclaration::Static(property)
                if property.get_type() == azul_css::props::property::CssPropertyType::FontFamily =>
            {
                Some(property.value())
            }
            _ => None,
        });
    Mark::Disc { family }
}

fn in_font(text: &str, family: &str) -> RichRun {
    let mut run = RichRun::plain(text);
    run.font.family = OptionString::Some(AzString::from(family));
    run
}

#[test]
fn the_petals_are_the_bullet_of_an_editor_that_says_nothing() {
    assert_eq!(mark_of(&item(vec![RichRun::plain("bread")]).content_dom()), Mark::Petals);
}

#[test]
fn an_editor_in_another_font_has_the_disc_in_the_font_it_stands_in() {
    let editor = item(vec![RichRun::plain("bread")]).with_bullet(RichBullet::Disc);
    assert_eq!(mark_of(&editor.content_dom()), Mark::Disc { family: None });
}

#[test]
fn an_item_that_starts_in_a_font_of_its_own_has_the_disc_of_that_font() {
    let host = item(vec![in_font("bread", "Arial"), RichRun::plain(" and butter")]).content_dom();
    let Mark::Disc { family: Some(family) } = mark_of(&host) else { panic!("a disc with a font: {:?}", mark_of(&host)) };
    assert!(family.contains("Arial"), "{family}");
}

#[test]
fn a_word_in_another_font_further_on_leaves_the_bullet_alone() {
    let host = item(vec![RichRun::plain("bread and "), in_font("butter", "Arial")]).content_dom();
    assert_eq!(mark_of(&host), Mark::Petals);
}

#[test]
fn the_tail_of_an_item_on_the_next_page_has_no_bullet() {
    let starts = vec![RichPageStart::create(0, 0), RichPageStart::create(0, 6)];
    for bullet in [RichBullet::Petals, RichBullet::Disc] {
        let pages = item(vec![RichRun::plain("bread and butter")])
            .with_bullet(bullet)
            .page_doms_at(RichPageStartVec::from_vec(starts.clone()), 0, 2);
        assert_ne!(mark_of(&pages.as_slice()[0]), Mark::Nothing);
        assert_eq!(mark_of(&pages.as_slice()[1]), Mark::Nothing, "{bullet:?}");
    }
}
