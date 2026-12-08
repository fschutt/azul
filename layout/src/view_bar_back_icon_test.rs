//! The back button of the view bar draws its arrow from the icon font. The character U+2190 is in
//! no face an app bundles, and a text that holds it makes the layout wait for the listing of the
//! system's fonts.

use azul_core::dom::{Dom, NodeType};

use super::{present_view_bar, ViewBarBand, VIEW_BAR_BACK_CLASS, VIEW_BAR_CLASS};

fn band() -> ViewBarBand {
    ViewBarBand {
        height: 72.0,
        reach_top: 72.0,
        reach_left: 0.0,
        reach_right: 0.0,
    }
}

fn has_class(dom: &Dom, class: &str) -> bool {
    dom.root.get_ids_and_classes().iter().any(|c| c.as_class() == Some(class))
}

fn descendant<'a>(dom: &'a Dom, class: &str) -> Option<&'a Dom> {
    if has_class(dom, class) {
        return Some(dom);
    }
    dom.children.as_ref().iter().find_map(|child| descendant(child, class))
}

/// Every text under `dom`.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let NodeType::Text(t) = dom.root.get_node_type() {
        out.push(t.as_ref().as_str().to_owned());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

#[test]
fn the_back_button_is_the_arrow_back_icon_and_no_text_of_the_bar_holds_u2190() {
    let mut page = Dom::create_body().with_child(Dom::create_div_with_text("The page"));
    assert!(present_view_bar(&mut page, "Compose", true, band()));
    let bar = page.children.as_ref().last().expect("the bar");
    assert!(has_class(bar, VIEW_BAR_CLASS));
    let back = descendant(bar, VIEW_BAR_BACK_CLASS).expect("the back button");
    assert!(
        matches!(back.root.get_node_type(), NodeType::Icon(name) if name.as_str() == "arrow_back"),
        "{:?}",
        back.root.get_node_type()
    );
    let mut all = Vec::new();
    texts(bar, &mut all);
    for text in &all {
        assert!(!text.contains('\u{2190}'), "U+2190 is drawn as text in {text:?}");
    }
    assert!(all.contains(&"Compose".to_owned()), "the title stays a text: {all:?}");
}
