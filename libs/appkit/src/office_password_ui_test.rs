use std::sync::Arc;

use azoffice::package::Refusal;

use super::*;

/// An app that asks and remembers what it was told.
#[derive(Default)]
struct Fake {
    ask: Option<PasswordAsk>,
    said: Vec<String>,
}

impl PasswordHost for Fake {
    fn password_ask(&mut self) -> &mut Option<PasswordAsk> {
        &mut self.ask
    }

    fn open_with(&mut self, _: &mut CallbackInfo, _: &RefAny, answer: Answer) -> Update {
        self.said.push(format!("open {} with {}", answer.name, answer.password));
        Update::RefreshDom
    }

    fn cancelled(&mut self, name: &str) -> Update {
        self.said.push(format!("cancelled {name}"));
        Update::RefreshDom
    }
}

/// Whether a node of the tree has the id.
fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(AzString::from(id))
        || dom.children.as_ref().iter().any(|child| has_id(child, id))
}

/// All the text the tree shows.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn ask_for(refusal: &Refusal) -> PasswordAsk {
    PasswordAsk::from_refusal(refusal, "plan.pptx", Arc::new(vec![0; 8])).expect("a question")
}

#[test]
fn the_dialog_has_a_field_and_the_two_buttons_that_scenarios_can_name() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let _language = crate::l10n::set_locale("en-US");
    let app = RefAny::new(Fake::default());
    let dom = dialog::<Fake>(&ask_for(&Refusal::Encrypted), &app);
    for id in [FIELD_ID, OK_ID, CANCEL_ID] {
        assert!(has_id(&dom, id), "{id}");
    }
    let mut said = Vec::new();
    texts(&dom, &mut said);
    assert!(said.iter().any(|t| t.contains("plan.pptx is protected with a password")), "{said:?}");
    assert!(!said.iter().any(|t| t.contains("does not open the file")), "no note before a password was tried: {said:?}");
}

#[test]
fn a_dialog_after_a_wrong_password_says_so() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let _language = crate::l10n::set_locale("en-US");
    let app = RefAny::new(Fake::default());
    let dom = dialog::<Fake>(&ask_for(&Refusal::WrongPassword), &app);
    let mut said = Vec::new();
    texts(&dom, &mut said);
    assert!(said.iter().any(|t| t == "That password does not open the file."), "{said:?}");
}

#[test]
fn cancel_ends_the_question_and_tells_the_app_which_file() {
    let mut app = Fake { ask: Some(ask_for(&Refusal::Encrypted)), said: Vec::new() };
    assert!(matches!(dismiss(&mut app), Update::RefreshDom));
    assert!(app.ask.is_none());
    assert_eq!(app.said, vec!["cancelled plan.pptx"]);
    assert!(matches!(dismiss(&mut app), Update::DoNothing), "a second Cancel (the modal closes as well) tells nobody twice");
    assert_eq!(app.said.len(), 1);
}
