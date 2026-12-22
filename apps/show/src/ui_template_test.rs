use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{
    app::OpenDeck,
    args::Args,
    model::{SlideSize, Theme},
};

/// Every text node under `dom`, in document order.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn shown(st: &AppState) -> Vec<String> {
    let mut all = Vec::new();
    texts(&page(&RefAny::new(()), st), &mut all);
    all
}

#[test]
fn the_page_lists_the_built_in_templates_and_the_added_ones_before_them() {
    let _words = crate::l10n::in_english();
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    assert!(shown(&st).iter().any(|t| t == "No presentation is open."));
    st.open.push(OpenDeck::new(Deck::new("a", "Alpha", Theme::office(), SlideSize::Wide), HashMap::new(), true));
    let all = shown(&st);
    assert!(!all.iter().any(|t| t == "Added"), "no heading over nothing: {all:?}");
    for template in builtins(SlideSize::Wide) {
        assert!(all.iter().any(|t| *t == template.name), "{}", template.name);
    }
    st.templates = vec![TemplateSummary { id: "brand".into(), name: "Our Brand".into() }];
    let all = shown(&st);
    let at = |word: &str| all.iter().position(|t| t == word).unwrap_or_else(|| panic!("{word}: {all:?}"));
    assert!(at("Added") < at("Our Brand") && at("Our Brand") < at("Built-in"));
}

#[test]
fn a_deck_takes_a_built_in_template_in_one_step() {
    let mut st = AppState::new(Args::default(), PathBuf::from("data"));
    st.open.push(OpenDeck::new(crate::flow::flow_test::deck(), HashMap::new(), true));
    let ed = st.editor_mut().expect("a deck");
    let before = ed.deck.clone();
    let template = builtins(SlideSize::Wide).pop().expect("a template");
    ed.take_template(&template);
    assert_eq!(ed.deck.template.as_ref().map(|t| t.id.as_str()), Some(template.id.as_str()));
    assert_eq!(ed.deck.theme, template.theme);
    assert_eq!(ed.deck.slides[1].title(), "Alpha", "the text stays");
    assert!(ed.undo());
    assert_eq!(ed.deck, before);
}
