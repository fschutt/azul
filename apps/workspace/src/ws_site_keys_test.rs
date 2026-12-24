use azworkspace_core::{
    networks_sample::sample_world,
    secret_stores::StoreError,
    secret_stores_fake::FakeStores,
};
use serde_json::json;

use super::*;
use crate::{screen::Stage, ws_site_backend::SampleSite};

const HOST: &str = "shop.example.net";

fn world() -> (Workspace, Stage) {
    let model = sample_world().0;
    let owner = model.people.iter().find(|person| person.role == azworkspace_core::admin_model::Role::Owner).unwrap().id.clone();
    (model, Stage::new(&owner))
}

fn servers() -> SampleSite {
    SampleSite::new(Stage::NOW, false)
}

fn wish(name: &str) -> Wish {
    Wish { name: name.to_string(), may: May::Preview, days: 90, by: String::new() }
}

fn kept(secret: &str, repository: &str) -> Option<Kept> {
    Some(Kept { secret: secret.to_string(), repository: repository.to_string() })
}

fn yes(build: &str) -> Yes {
    Yes { build: build.to_string(), version: 43, asks: "5d".repeat(32), sure: true }
}

fn names(backend: &SampleSite) -> Vec<String> {
    backend.deploy_keys("main", HOST).unwrap().keys.into_iter().map(|key| key.name).collect()
}

#[test]
fn what_azproxy_prints_is_read_and_something_else_is_none() {
    let value = json!({
        "site": HOST,
        "keys": [{"id": "3c", "name": "GitHub", "may": "preview", "until": 90, "last": {"at": 5, "version": 7, "commit": "1f2e", "from": "203.0.113.24", "proxy": "web1"}}, {"id": "4d", "name": "Old", "may": "live", "until": 1, "last": null}, {"id": "5e", "name": "Later", "may": "fly"}],
        "waiting": [{"version": 8, "build": "9b", "commit": "", "key": "GitHub", "at": 6, "new": ["a"], "all": ["a", "b"], "asks": "5d5d", "unsure": null}, {"version": 9, "build": "9c", "key": "GitHub", "at": 7, "new": null, "all": [], "unsure": "they differ"}],
        "servers": [{"proxy": "web1", "serial": 4}, {"proxy": "web2", "error": "off"}, {"proxy": "web3", "serial": 3}, {"proxy": "web4", "serial": 0}],
        "unknown": ["0a1b2c3d4e5f60718293"],
    });
    let seen = Seen::of_json(&value).unwrap();
    assert_eq!(seen.keys.iter().map(|key| (key.name.as_str(), key.may, key.last.as_ref().map(|last| last.version))).collect::<Vec<_>>(), [("GitHub", May::Preview, Some(7)), ("Old", May::Live, None)], "a right that this program does not know is no row that says something wrong");
    assert_eq!((seen.waiting[0].new.clone(), seen.waiting[0].all.as_ref().unwrap().len(), seen.waiting[1].new.clone()), (Ok(vec!["a".to_string()]), 2, Err("they differ".to_string())));
    assert_eq!((seen.missed, seen.waiting[0].asks.as_str()), (vec!["web2".to_string(), "web3".to_string(), "0a1b2c3d4e5f".to_string()], "5d5d"), "one is off, one has an older list, one is not known here");
    assert!(Seen::of_json(&json!({"error": "no"})).is_none() && Made::of_json(&json!({"id": "3c", "key": null}), Vec::new()).is_none());
    // The words that go to azproxy are the ones that come back.
    assert!(May::ALL.into_iter().all(|may| May::of(may.word()) == Some(may)));
}

#[test]
fn a_new_key_goes_into_the_store_in_use_and_is_shown_nowhere() {
    let (backend, stores) = (servers(), FakeStores::sample());
    let answer = run(&backend, Some(&stores), "main", HOST, KeysCall::Make { wish: wish("GitHub"), into: kept("AZPAGES_KEY", "azlin/site") });
    let Some(Ok(Done::Made { name, shown: None, stored: Some(stored), missed })) = &answer.done else { panic!("{:?}", answer.done) };
    assert_eq!((name.as_str(), missed.len(), stored.store.as_str(), stored.secret.as_str(), stored.repository.as_str()), ("GitHub", 0, "local", "AZPAGES_KEY", "azlin/site"));
    assert!(answer.seen.unwrap().keys.iter().any(|key| key.name == "GitHub"));
    let overview = secrets_flow::overview(&stores);
    let saved = overview.secrets.iter().find(|secret| secret.name == "AZPAGES_KEY").unwrap();
    assert_eq!((overview.active.as_str(), saved.scope.kind, saved.scope.target.as_str()), ("local", ScopeKind::Repo, "azlin/site"));
}

#[test]
fn a_key_that_could_not_be_stored_is_stopped_again() {
    let (backend, stores) = (servers(), FakeStores::sample());
    let before = names(&backend);
    // A name that is no name of a variable; a store that refuses; no keyring; no store at all.
    let make = |stores: Option<&dyn SecretStores>, secret: &str| run(&backend, stores, "main", HOST, KeysCall::Make { wish: wish("GitHub"), into: kept(secret, "") }).done.unwrap().is_err();
    assert!(make(Some(&stores), "two words"));
    stores.fail_once("put", StoreError::Unreachable);
    assert!(make(Some(&stores), "AZPAGES_KEY"));
    // The name holds something already, of another site perhaps.
    let taken = PutInput { name: "azpages_other".to_uppercase(), kind: ScopeKind::Org, target: String::new(), value: "x".to_string().into() };
    secrets_flow::put(&stores, "local", &taken).unwrap();
    assert!(make(Some(&stores), "AZPAGES_OTHER"));
    stores.set_keyring(false);
    assert!(make(Some(&stores), "AZPAGES_KEY") && make(None, "AZPAGES_KEY"));
    assert_eq!(names(&backend), before);
}

#[test]
fn a_key_to_show_is_there_until_its_sheet_is_closed() {
    let (backend, mut st) = (servers(), KeysUi::default());
    let answer = run(&backend, None, "main", HOST, KeysCall::Make { wish: wish("GitHub"), into: None });
    assert!(!format!("{answer:?}").contains("5e5e"), "not in a log");
    assert_eq!(apply(&mut st, HOST, answer), After::Show);
    let (model, stage) = world();
    let Step::Copy(text) = update(&mut st, &model, &stage.facts(), 1, KeysAct::CopyShown) else { panic!() };
    assert!(text.starts_with("azlin-deploy-1:shop.example.net:3:"));
    assert!(!format!("{st:?}").contains(text.as_str()));
    st.closed();
    assert_eq!(update(&mut st, &model, &stage.facts(), 1, KeysAct::CopyShown), Step::Nothing);
}

#[test]
fn a_form_is_checked_before_anything_is_asked_of_a_server() {
    let (model, stage) = world();
    let mut st = KeysUi::default();
    let f = stage.facts();
    assert_eq!(update(&mut st, &model, &f, 1, KeysAct::New), Step::Open(KeySheet::New));
    let words = |step: Step| if let Step::Refused(words) = step { words.key } else { panic!("{step:?}") };
    assert_eq!(words(update(&mut st, &model, &f, 1, KeysAct::Make)), "azworkspace-site-keys-no-name");
    st.form.set(KeyField::Name, "  GitHub ");
    let _ = update(&mut st, &model, &f, 1, KeysAct::May(May::Ask));
    let _ = update(&mut st, &model, &f, 1, KeysAct::Days(30));
    let Step::Call(call) = update(&mut st, &model, &f, 1, KeysAct::Make) else { panic!() };
    assert_eq!(call, KeysCall::Make { wish: Wish { name: "GitHub".to_string(), may: May::Ask, days: 30, by: String::new() }, into: kept(SECRET_NAME, "") });
    assert!(call.is_change() && !KeysCall::Look.is_change());
    // Another network has a list of its own; a person without the right changes nothing and may look.
    assert_eq!(words(update(&mut st, &model, &f, 2, KeysAct::Make)), "azworkspace-site-keys-several-networks");
    let stranger = Stage::new("nobody@example.org");
    let stop = KeysAct::Stop { id: "3c".to_string(), name: "GitHub".to_string() };
    for act in [KeysAct::New, KeysAct::Make, stop, KeysAct::Let(yes("9b"))] {
        assert_eq!(words(update(&mut st, &model, &stranger.facts(), 1, act)), "azworkspace-pages-not-allowed");
    }
    assert_eq!(update(&mut st, &model, &stranger.facts(), 2, KeysAct::Look), Step::Call(KeysCall::Look));
}

#[test]
fn one_change_at_a_time_and_a_shown_key_is_closed_by_nothing_else() {
    let (model, stage) = world();
    let (backend, mut st, f) = (servers(), KeysUi::default(), stage.facts());
    st.form.set(KeyField::Name, "GitHub");
    st.form.place = Place::Show;
    let Step::Call(call) = update(&mut st, &model, &f, 1, KeysAct::Make) else { panic!() };
    let stop = KeysAct::Stop { id: "3c".to_string(), name: "Old".to_string() };
    assert!(matches!(update(&mut st, &model, &f, 1, stop.clone()), Step::Refused(words) if words.key == "azworkspace-site-keys-running"));
    // A look in between ends nothing.
    let _ = apply(&mut st, HOST, run(&backend, None, "main", HOST, KeysCall::Look));
    assert!(matches!(update(&mut st, &model, &f, 1, stop.clone()), Step::Refused(_)));
    assert_eq!(apply(&mut st, HOST, run(&backend, None, "main", HOST, call)), After::Show);
    assert!(matches!(update(&mut st, &model, &f, 1, stop), Step::Call(_)));
    assert!(matches!(apply(&mut st, HOST, run(&backend, None, "main", HOST, KeysCall::Stop { id: "3c".repeat(32), name: "Old".to_string() })), After::Say(_)));
    assert!(st.shown.is_some(), "only a stored key closes its form");
}

#[test]
fn a_key_that_comes_after_the_sign_out_is_dropped_and_named() {
    let (backend, mut st) = (servers(), KeysUi::default());
    let mut answer = run(&backend, None, "main", HOST, KeysCall::Make { wish: wish("GitHub"), into: None });
    answer.drop_secret();
    assert!(matches!(apply(&mut st, HOST, answer), After::Fault(words) if words.key == "azworkspace-site-keys-left-over"));
    assert!(st.shown.is_none());
}

#[test]
fn an_answer_says_how_it_ended_and_a_fault_leaves_the_rows() {
    let (backend, mut st) = (servers(), KeysUi::default());
    assert_eq!(apply(&mut st, HOST, run(&backend, None, "main", HOST, KeysCall::Look)), After::Nothing);
    let key = st.seen(HOST).unwrap().keys[0].clone();
    let said = |after: After| if let After::Say(words) | After::Stored(words) | After::Fault(words) = after { words.key } else { panic!("{after:?}") };
    assert_eq!(said(apply(&mut st, HOST, run(&backend, None, "main", HOST, KeysCall::Stop { id: key.id.clone(), name: key.name.clone() }))), "azworkspace-site-keys-stopped-done");
    assert!(!st.seen(HOST).unwrap().keys.contains(&key));
    let wait = st.seen(HOST).unwrap().waiting[0].clone();
    assert_eq!(said(apply(&mut st, HOST, run(&backend, None, "main", HOST, KeysCall::Let(yes(&wait.build))))), "azworkspace-site-keys-let-done");
    assert!(st.seen(HOST).unwrap().waiting.is_empty());
    let late = KeysAnswer { done: Some(Ok(Done::Stopped { name: "GitHub".to_string(), missed: vec!["web2".to_string()] })), seen: Err(Words::new("azworkspace-site-failed")) };
    assert_eq!(said(apply(&mut st, HOST, late)), "azworkspace-site-keys-stopped-without");
    assert!(st.seen(HOST).is_some() && st.problem(HOST).is_some());
}

#[test]
fn every_word_is_there_in_both_languages() {
    let sources = [include_str!("ws_site_keys.rs"), include_str!("ws_site_keys_ui.rs"), include_str!("ws_question.rs")];
    for words in [include_str!("../resources/en.ftl"), include_str!("../resources/de.ftl")] {
        for source in sources {
            for key in source.split('"').filter(|text| text.starts_with("azworkspace-site-keys-") || text.starts_with("azworkspace-ask-site-") || text.starts_with("azworkspace-busy-site-key")) {
                assert!(words.contains(&format!("\n{key} = ")), "{key}");
            }
        }
    }
}
