use azlin_page_approval::request::Request;
use azworkspace_core::{networks_sample::sample_with_networks, pages_backend::Delivery};

use super::*;
use crate::screen::Stage;

pub(crate) fn signed(version: u64) -> SignedRequest {
    let request = Request { id: [1; 16], to: "ab".repeat(16), host: "new.example.org".to_string(), version, build: [2; 32], file: [3; 32], size: 9, statements: None, name: "Sam Sender".to_string(), note: String::new(), issued: Stage::NOW, until: Stage::NOW + 60 };
    SignedRequest { request, publisher: [4; 32] }
}

fn admin(model: &Workspace) -> String {
    model.people.iter().find(|person| person.role == azworkspace_core::admin_model::Role::Owner).map(|person| person.address()).unwrap_or_default()
}

fn did() -> Did {
    Did { host: "new.example.org".to_string(), hosts: vec!["new.example.org".to_string()], site: "New".to_string(), version: 1, approved: true, delivery: Some(Delivery::default()), network: Some("main".to_string()), sender: None, unsaid: false, ended: false, trouble: None }
}

#[test]
fn a_new_sender_is_approved_only_after_the_code_was_compared() {
    let model = sample_with_networks();
    let stage = Stage::new(&admin(&model));
    let mut st = RequestsUi { items: vec![Item { signed: signed(1), standing: Standing::Open, who: Who::New }], ..RequestsUi::default() };
    let cmds = update(&mut st, &model, &stage.facts(), RequestsAct::Open(0));
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Out(Out::Job { work: Work::Read { .. }, .. }))));
    assert_eq!(st.open.as_ref().unwrap().why_not(), Some("azworkspace-requests-checking"));
    st.open.as_mut().unwrap().check = Check::Failed(Words::new("x"));
    assert_eq!(st.open.as_ref().unwrap().why_not(), Some("azworkspace-requests-not-checked"));
    // Approve does nothing while it is not checked, whatever the button looked like
    assert!(!update(&mut st, &model, &stage.facts(), RequestsAct::Approve).iter().any(|cmd| matches!(cmd, Cmd::Out(_))));
    update(&mut st, &model, &stage.facts(), RequestsAct::Compared(true));
    assert!(st.open.as_ref().unwrap().why_not().is_some());
    // a refusal needs a reason
    assert!(!update(&mut st, &model, &stage.facts(), RequestsAct::Refuse).iter().any(|cmd| matches!(cmd, Cmd::Out(_))));
    st.drafts.set(RequestField::Reason, "Old prices");
    assert!(update(&mut st, &model, &stage.facts(), RequestsAct::Refuse).iter().any(|cmd| matches!(cmd, Cmd::Out(Out::Job { work: Work::Answer { .. }, .. }))));
}

#[test]
fn a_person_who_may_not_change_the_pages_starts_nothing() {
    let model = sample_with_networks();
    let stage = Stage::new("nobody@example.org");
    let mut st = RequestsUi { items: vec![Item { signed: signed(1), standing: Standing::Open, who: Who::New }], ..RequestsUi::default() };
    for act in [RequestsAct::Take, RequestsAct::Look, RequestsAct::Open(0), RequestsAct::Approve, RequestsAct::Refuse, RequestsAct::Place(0)] {
        assert!(!update(&mut st, &model, &stage.facts(), act).iter().any(|cmd| matches!(cmd, Cmd::Out(_))));
    }
    assert_eq!(due(&st, &model, &stage.facts()), None);
}

#[test]
fn an_approved_page_is_in_the_list_of_the_pages_once() {
    let mut model = sample_with_networks();
    let stage = Stage::new(&admin(&model));
    let before = model.pages.list.len();
    let mut st = RequestsUi::default();
    for _ in 0..2 {
        apply(&mut st, &mut model, &stage.facts(), Answer::Did { id: None, result: Ok(Box::new(did())) });
    }
    assert_eq!(model.pages.list.len(), before + 1);
    let page = model.pages.list.last().unwrap();
    assert_eq!((page.address.as_str(), page.mode, page.networks.len()), ("new.example.org", PageMode::Proxy, 1));
}

#[test]
fn the_words_say_what_happened() {
    let key = |did: &Did| said(did).key;
    assert_eq!(key(&did()), "azworkspace-requests-did-approve");
    assert_eq!(key(&Did { delivery: None, ..did() }), "azworkspace-requests-did-no-server");
    assert_eq!(key(&Did { delivery: Some(Delivery { missed: vec!["b".to_string()], ..Delivery::default() }), ..did() }), "azworkspace-requests-did-missed");
    let both = said(&Did { delivery: Some(Delivery { missed: vec!["b".to_string()], unsure: vec!["c".to_string()], ..Delivery::default() }), ..did() });
    assert_eq!((both.key.as_str(), both.get("missed"), both.get("unsure")), ("azworkspace-requests-did-missed-and-unsure", Some("b"), Some("c")));
    assert_eq!(key(&Did { approved: false, delivery: None, ..did() }), "azworkspace-requests-did-refuse");
    assert_eq!(key(&Did { unsaid: true, ..did() }), "azworkspace-requests-did-unsaid");
    assert_eq!(key(&Did { ended: true, ..did() }), "azworkspace-requests-did-ask-again");
}

#[test]
fn the_folder_is_looked_at_once_and_then_once_a_minute() {
    let model = sample_with_networks();
    let stage = Stage::new(&admin(&model));
    let mut st = RequestsUi::default();
    assert_eq!(due(&st, &model, &stage.facts()), Some(RequestsAct::LookAgain));
    st.looked_at = Stage::NOW;
    assert_eq!(due(&st, &model, &stage.facts()), None, "no requests are taken");
    st.me = Some(Me { name: "Ada".to_string(), folder: "/x".to_string(), code: String::new() });
    assert_eq!(due(&st, &model, &stage.facts()), None);
    st.looked_at = Stage::NOW - LOOK_EVERY_SECS;
    assert_eq!(due(&st, &model, &stage.facts()), Some(RequestsAct::LookAgain));
    st.busy = true;
    assert_eq!(due(&st, &model, &stage.facts()), None);
}

#[test]
fn a_computer_that_lost_the_requests_shows_none_of_them() {
    let mut model = sample_with_networks();
    let stage = Stage::new(&admin(&model));
    let me = Me { name: "Ada Admin".to_string(), folder: "/team".to_string(), code: "1".to_string() };
    let mut st = RequestsUi { me: Some(me), items: vec![Item { signed: signed(1), standing: Standing::Open, who: Who::New }], ..RequestsUi::default() };
    apply(&mut st, &mut model, &stage.facts(), Answer::Seen(Err(Words::new("azworkspace-requests-err-drive"))));
    assert!(st.me.is_some() && st.items.len() == 1, "a drive that is away changes nothing");
    apply(&mut st, &mut model, &stage.facts(), Answer::Seen(Err(Words::new(ELSEWHERE))));
    assert!(st.me.is_none() && st.items.is_empty() && st.trouble.is_some());
}

#[test]
fn whose_key_it_is_is_noted_and_the_key_is_out_when_the_person_goes() {
    let mut model = sample_with_networks();
    let actor = admin(&model);
    let stage = Stage::new(&actor);
    let person = model.people.iter().find(|person| person.address() != actor && person.role != azworkspace_core::admin_model::Role::Guest).unwrap().clone();
    let key = "04".repeat(32);
    let approved = |name: &str| Did { sender: Some((key.clone(), name.to_string())), ..did() };
    let mut st = RequestsUi::default();
    apply(&mut st, &mut model, &stage.facts(), Answer::Did { id: None, result: Ok(Box::new(approved("Nobody Here"))) });
    assert!(model.access.holdings.is_empty(), "a name that no person has stays with nobody");
    apply(&mut st, &mut model, &stage.facts(), Answer::Did { id: None, result: Ok(Box::new(approved(&format!(" {} ", person.name.to_uppercase())))) });
    assert_eq!(model.access.holdings.iter().map(|held| (held.person.clone(), held.item.id.clone())).collect::<Vec<_>>(), [(person.address(), key.clone())]);
    let today = 20_833;
    assert!(senders_out(&model, today).is_empty());
    // a guest sends no pages, and somebody who is gone does not either
    let mut guest = model.clone();
    guest.set_role(&person.address(), azworkspace_core::admin_model::Role::Guest).unwrap();
    assert_eq!(senders_out(&guest, today).len(), 1);
    let mut gone = model.clone();
    gone.people.retain(|one| one.address() != person.address());
    assert_eq!(senders_out(&gone, today), [OutSender { key: key.clone(), name: person.name.to_uppercase(), lost: false }]);
    // the device with the key is lost: from the press on, and for good, although the person is here
    model.access.holdings[0].device = "Laptop".to_string();
    let limits = azworkspace_core::limits::Limits::default();
    model.lose_device(&azworkspace_core::groups::GroupCtx { actor: &actor, today, limits: &limits }, &person.address(), "Laptop", 5).unwrap();
    assert!(senders_out(&model, today).iter().all(|out| out.lost && out.key == key) && !senders_out(&model, today).is_empty());
}

#[test]
fn a_sender_who_is_out_needs_a_second_word() {
    let model = sample_with_networks();
    let stage = Stage::new(&admin(&model));
    let who = Who::Out { name: "Sam Sender".to_string(), lost: false };
    let mut st = RequestsUi { items: vec![Item { signed: signed(2), standing: Standing::Open, who }], ..RequestsUi::default() };
    update(&mut st, &model, &stage.facts(), RequestsAct::Open(0));
    let mut ws = crate::ws::Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
    crate::ws_e2e::scene(&mut ws, "sheet-request-update").unwrap();
    let open = st.open.as_mut().unwrap();
    open.check = ws.requests_ui.open.take().unwrap().check;
    assert_eq!(open.why_not(), Some("azworkspace-requests-err-compare"));
    open.compared = true;
    open.later = true;
    assert_eq!(open.why_not(), Some("azworkspace-requests-err-out"));
    update(&mut st, &model, &stage.facts(), RequestsAct::Despite(true));
    let cmds = update(&mut st, &model, &stage.facts(), RequestsAct::Approve);
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Out(Out::Job { work: Work::Answer { say: Say::Approve { later: false, compared: true, despite: true }, .. }, .. }))), "the ones after it never follow");
}
