//! A check item's box keeps its size against the text beside it: in a page scaled to a phone's width, or a zoomed one, it grows and
//! shrinks with the text like the indents do.

use azul_css::{
    css::CssDeclaration,
    props::{
        layout::dimensions::{LayoutHeight, LayoutWidth},
        property::{CssProperty, CssPropertyType},
    },
};

use super::*;

fn page_of_a_check_item_at(font_px: f32) -> Dom {
    let doc = RichTextDoc::from_blocks(vec![RichBlock::text(
        RichBlockKind::Check(RichCheck { indent: 0, checked: false }),
        "Order the groceries",
    )]);
    let pages = RichTextEditor::create(RichTextEditorState::create(doc))
        .with_font_size(font_px)
        .page_doms(azul_css::corety::U32Vec::from_vec(vec![0]), 0, 1);
    pages.as_slice()[0].clone()
}

fn the_box_of(page: &Dom) -> &Dom {
    fn find<'a>(dom: &'a Dom) -> Option<&'a Dom> {
        if dom.root.has_class(rich_html::ISLAND_CLASS) {
            return Some(dom);
        }
        dom.children.as_ref().iter().find_map(find)
    }
    find(page).expect("the check item has its box")
}

fn px_of(node: &Dom, ty: CssPropertyType) -> Option<f32> {
    // `Dom::with_css` keeps the declarations in a stylesheet of the node's subtree: the last declaration of the type wins
    node.css
        .as_ref()
        .iter()
        .flat_map(|sheet| sheet.rules.as_ref().iter())
        .flat_map(|rule| rule.declarations.as_ref().iter())
        .filter_map(|declaration| match declaration {
            CssDeclaration::Static(CssProperty::Width(v)) if ty == CssPropertyType::Width => match v.get_property() {
                Some(LayoutWidth::Px(px)) => Some(px.number.get()),
                _ => None,
            },
            CssDeclaration::Static(CssProperty::Height(v)) if ty == CssPropertyType::Height => match v.get_property() {
                Some(LayoutHeight::Px(px)) => Some(px.number.get()),
                _ => None,
            },
            _ => None,
        })
        .last()
}

#[test]
fn a_check_box_is_as_big_as_the_text_asks_at_the_default_size() {
    let page = page_of_a_check_item_at(14.0);
    let check_box = the_box_of(&page);
    assert_eq!(px_of(check_box, CssPropertyType::Width), Some(CHECK_BOX_PX));
    assert_eq!(px_of(check_box, CssPropertyType::Height), Some(CHECK_BOX_PX));
}

#[test]
fn a_check_box_grows_and_shrinks_with_the_text() {
    let small = page_of_a_check_item_at(7.0);
    let large = page_of_a_check_item_at(28.0);
    let small_px = px_of(the_box_of(&small), CssPropertyType::Width).expect("a width");
    let large_px = px_of(the_box_of(&large), CssPropertyType::Width).expect("a width");
    assert!((large_px / small_px - 4.0).abs() < 0.01, "{small_px} px at 7 px text, {large_px} px at 28 px text");
    // the square stays a square
    assert_eq!(px_of(the_box_of(&large), CssPropertyType::Width), px_of(the_box_of(&large), CssPropertyType::Height));
}
