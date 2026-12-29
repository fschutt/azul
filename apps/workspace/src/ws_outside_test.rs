use serde_json::json;

use azproxy::outcome::{Cause, Reason};

use super::*;
use crate::ws_site_backend::SampleSite;

const HOST: &str = "shop.example.org";

fn main_only() -> Vec<String> {
    vec!["main".to_string()]
}

fn opened(backend: &dyn SiteBackend) -> OutUi {
    let mut st = OutUi::default();
    st.turn_to(HOST);
    let call = update(&mut st, OutAct::Toggle, true).unwrap().unwrap();
    assert_eq!(apply(&mut st, HOST, run(backend, &main_only(), HOST, call)), None);
    st
}

fn words_of(call: Option<OutCall>) -> (Vec<String>, Option<String>) {
    match call {
        Some(OutCall::Set(words, password)) => (words, password.map(|password| password.expose().to_string())),
        other => panic!("{other:?}"),
    }
}

/// Two servers that answer as they are told to.
struct Two(fn(&[&str], usize) -> Result<Value, String>);

impl SiteBackend for Two {
    fn is_sample(&self) -> bool {
        true
    }
    fn day(&self, _: &str, _: &str) -> Result<azworkspace_core::site_day::SiteDay, Words> {
        unreachable!()
    }
    fn numbers(&self, _: &str, _: &str, _: u32) -> Result<azworkspace_core::site_numbers::tally::View, Words> {
        unreachable!()
    }
    fn changes(&self, _: &str, _: Option<&str>) -> Result<crate::ws_changes::Seen, Words> {
        unreachable!()
    }
    fn relay(&self, _: &str, _: &str, _: &[&str]) -> Result<Vec<Said>, Words> {
        unreachable!()
    }
    fn hosts(&self, _: &str, _: &str) -> Result<Vec<Said>, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    fn mail(&self, _: &str, _: &str, words: &[&str], _: Option<&Secret>) -> Result<Vec<Said>, Words> {
        let answer = |at| (self.0)(words, at).map_or_else(|why| Answer::Failed(Reason::new(Cause::NoServer, why)), Answer::Done);
        Ok((0..2).map(|at| Said { server: format!("pages-{}", at + 1), answer: answer(at) }).collect())
    }
}

fn set_on(host: &str) -> Value {
    json!({ "ok": true, "is": "set", "settings": { "server": { "host": host, "port": 587, "user": "u", "password": true, "from": "shop@example.org" }, "per_hour": 200, "previews": "hold" }, "last": [], "held": [] })
}

#[test]
fn a_password_is_sent_once_and_only_when_one_is_typed() {
    let mut st = opened(&SampleSite::new(1_800_000_000, false));
    assert_eq!(st.text(OutField::Host), "smtp.example.org");
    st.set(OutField::Port, "465");
    let (words, password) = words_of(update(&mut st, OutAct::Save, true).unwrap());
    assert_eq!(words, ["set", "--host=smtp.example.org", "--port=465", "--user=shop@example.org", "--keep-password"]);
    assert_eq!(password, None);
    st.set(OutField::Password, "geheim");
    assert!(!format!("{st:?}").contains("geheim"));
    let call = update(&mut st, OutAct::Save, true).unwrap();
    assert!(!format!("{call:?}").contains("geheim"));
    let (words, password) = words_of(call.clone());
    assert_eq!((words.last().map(String::as_str), password.as_deref()), (Some("--user=shop@example.org"), Some("geheim")));
    assert!(!words.iter().any(|word| word.contains("geheim")), "it is in no argument");
    let answer = run(&SampleSite::new(1_800_000_000, false), &main_only(), HOST, call.unwrap());
    assert_eq!(apply(&mut st, HOST, answer), None);
    assert!(st.text(OutField::Password).is_empty(), "the servers have it");
}

#[test]
fn the_mails_of_the_previews_go_out_only_when_the_switch_is_on_and_saved() {
    let backend = SampleSite::new(1_800_000_000, false);
    let mut st = opened(&backend);
    assert_eq!(st.previews(), Previews::Hold);
    assert_eq!(update(&mut st, OutAct::Previews, false).unwrap_err().key, "azworkspace-pages-not-allowed");
    assert!(update(&mut st, OutAct::Previews, true).unwrap().is_none(), "nothing is asked before it is saved");
    assert_eq!((st.previews(), update(&mut st, OutAct::Test, true).unwrap_err().key.as_str()), (Previews::Send, "azworkspace-outside-save-first"));
    let call = update(&mut st, OutAct::Save, true).unwrap().unwrap();
    assert!(words_of(Some(call.clone())).0.contains(&"--previews=send".to_string()));
    assert_eq!(apply(&mut st, HOST, run(&backend, &main_only(), HOST, call)), None);
    assert!(matches!(st.held.as_ref().unwrap().one(), Some(Stand::Set(server)) if server.previews == Previews::Send));
    assert!(update(&mut st, OutAct::Previews, true).unwrap().is_none());
    assert_eq!(st.previews(), Previews::Hold);
}

/// The form was read before another person turned the mails of the previews on. Saving another number here must not turn them off again, and it says nothing of a
/// mail server that nobody changed here.
#[test]
fn only_what_was_changed_here_goes_to_the_servers() {
    let backend = SampleSite::new(1_800_000_000, false);
    let mut st = opened(&backend);
    let theirs = OutCall::Set(vec!["set".to_string(), "--previews=send".to_string()], None);
    assert!(matches!(run(&backend, &main_only(), HOST, theirs).end, End::Changed(_)));
    st.set(OutField::PerHour, "30");
    let call = update(&mut st, OutAct::Save, true).unwrap();
    assert_eq!(words_of(call.clone()), (vec!["set".to_string(), "--per-hour=30".to_string()], None));
    assert_eq!(apply(&mut st, HOST, run(&backend, &main_only(), HOST, call.unwrap())), None);
    assert!(matches!(st.held.as_ref().unwrap().one(), Some(Stand::Set(server)) if (server.previews, server.per_hour) == (Previews::Send, 30)));
    // Servers that differ get everything, so that they are the same afterwards.
    let two = Two(|_, at| Ok(set_on(if at == 0 { "new.example.org" } else { "old.example.org" })));
    let (words, _) = words_of(update(&mut opened(&two), OutAct::Save, true).unwrap());
    assert_eq!(words, ["set", "--from=shop@example.org", "--per-hour=200", "--previews=hold", "--host=new.example.org", "--port=587", "--user=u", "--keep-password"]);
}

#[test]
fn the_mails_of_previews_that_went_to_nobody_are_counted_over_all_servers() {
    let one = json!({ "held": [{ "version": 8, "mails": 2, "at": 50, "to": "anna@example.net" }, { "version": 7, "mails": 1, "at": 40, "to": "bob@example.net" }] });
    let two = json!({ "held": [{ "version": 8, "mails": 4, "at": 60, "to": "carla@example.net" }] });
    assert_eq!(kept_back(&[&one, &two]), KeptBack::Mails { mails: 7, at: 60, to: "carla@example.net".to_string() });
    assert_eq!((kept_back(&[&json!({ "held": [] })]), kept_back(&[])), (KeptBack::None, KeptBack::None));
    assert_eq!(kept_back(&[&one, &json!({ "held": null })]), KeptBack::NotKnown, "a server that cannot read its list has not none");
    let st = opened(&SampleSite::new(1_800_000_000, false));
    assert_eq!(st.held.unwrap().kept_back, KeptBack::Mails { mails: 4, at: 1_800_000_000 - 900, to: "anna@example.net".to_string() });
}

#[test]
fn a_mail_server_without_a_user_has_no_login() {
    let mut st = opened(&SampleSite::new(1_800_000_000, false));
    st.set(OutField::User, " ");
    st.set(OutField::Password, "left over");
    let (words, password) = words_of(update(&mut st, OutAct::Save, true).unwrap());
    assert_eq!((words.last().map(String::as_str), password), (Some("--no-login"), None));
}

#[test]
fn what_is_missing_or_no_number_is_said_before_a_server_is_asked() {
    let mut st = opened(&SampleSite::new(1_800_000_000, false));
    st.set(OutField::Port, "70000");
    assert_eq!(update(&mut st, OutAct::Save, true).unwrap_err().key, "azworkspace-outside-port-range");
    st.set(OutField::Port, "465");
    st.set(OutField::PerHour, "0");
    assert_eq!(update(&mut st, OutAct::Save, true).unwrap_err().key, "azworkspace-outside-per-hour-range");
    st.set(OutField::PerHour, "10");
    assert_eq!(update(&mut st, OutAct::Test, true).unwrap_err().key, "azworkspace-outside-save-first");
    st.set(OutField::Host, "");
    assert_eq!(update(&mut st, OutAct::Save, true).unwrap_err().key, "azworkspace-outside-missing");
    for act in [OutAct::Save, OutAct::Off, OutAct::Test] {
        assert_eq!(update(&mut st, act, false).unwrap_err().key, "azworkspace-pages-not-allowed");
    }
    st.running.insert(HOST.to_string());
    assert_eq!(update(&mut st, OutAct::Off, true).unwrap_err().key, "azworkspace-outside-running");
}

#[test]
fn a_word_that_is_not_known_is_never_a_mail_that_was_sent() {
    let backend = Two(|words, at| match words[0] {
        "test" if at == 0 => Ok(json!({ "ok": true, "outcome": { "is": "sent", "words": "250 ok" } })),
        "test" => Ok(json!({ "ok": true, "outcome": { "is": "on-its-way", "words": "" } })),
        _ => Ok(set_on("smtp.example.org")),
    });
    let mut st = opened(&backend);
    st.set(OutField::To, "me");
    assert_eq!(update(&mut st, OutAct::Test, true).unwrap_err().key, "azworkspace-outside-no-address");
    st.set(OutField::To, "me@example.org");
    let call = update(&mut st, OutAct::Test, true).unwrap().unwrap();
    assert_eq!(apply(&mut st, HOST, run(&backend, &main_only(), HOST, call)), None);
    let tried = |server: &str, became, words: &str| (server.to_string(), Tried::Became(became, words.to_string()));
    assert_eq!(st.told[HOST], Told::Tried(vec![tried("pages-1", Became::Known(Kind::Sent), "250 ok"), tried("pages-2", Became::NotKnown, "")]));
    assert_eq!(st.text(OutField::To), "me@example.org");
}

#[test]
fn servers_that_differ_are_shown_one_by_one_and_the_one_that_missed_a_change_is_named() {
    let backend = Two(|words, at| match words[0] {
        "set" if at == 1 => Err("no space".to_string()),
        "set" => Ok(json!({ "ok": true })),
        _ => Ok(set_on(if at == 0 { "new.example.org" } else { "old.example.org" })),
    });
    let mut st = opened(&backend);
    assert_eq!((st.held.as_ref().unwrap().one(), st.held.as_ref().unwrap().stands.len()), (None, 2));
    let call = update(&mut st, OutAct::Save, true).unwrap().unwrap();
    assert_eq!(apply(&mut st, HOST, run(&backend, &main_only(), HOST, call)), None);
    let Told::Say(words) = &st.told[HOST] else { panic!() };
    assert_eq!((words.key.as_str(), words.args[0].1.as_str()), ("azworkspace-advdb-missed", "pages-2"));
}

/// The hosts of all servers stand together, and a server that does not say is no server without hosts.
#[test]
fn the_hosts_of_the_app_are_the_ones_of_every_version_and_server() {
    let said = |versions: Value, refused: Value| Said { server: "pages-1".to_string(), answer: Answer::Done(json!({ "ok": true, "versions": versions, "refused": refused })) };
    let silent = Said { server: "pages-2".to_string(), answer: Answer::Failed(Reason::new(Cause::NoServer, "no route")) };
    let heard = |said: Vec<Said>| Heard { said, silent: Vec::new() };
    let no_route = ("pages-2".to_string(), Trouble::Known(Words::new("azworkspace-answer-no-server")));
    assert_eq!(reach_of(&heard(vec![silent.clone()])), Reach::Silent(vec![no_route.clone()]));
    assert_eq!(reach_of(&heard(Vec::new())), Reach::NotKnown);
    let one = said(json!([{ "version": 3, "hosts": ["api.example.org"] }, { "version": 4, "hosts": ["api.example.org", "pay.example.org"] }]), json!([{ "at": 5, "host": "a.example.org", "is": "not-listed" }]));
    let two = said(json!([]), json!([{ "at": 9, "host": "b.example.org", "is": "moved" }]));
    let refused = vec![NotReached { at: 9, host: "b.example.org".to_string(), why: Why::NotKnown }, NotReached { at: 5, host: "a.example.org".to_string(), why: Why::Known(hosts_command::Kind::NotListed) }];
    // The answer to another question is no list without hosts.
    let odd = Said { server: "pages-3".to_string(), answer: Answer::Done(json!({ "ok": true })) };
    assert_eq!(reach_of(&heard(vec![odd.clone()])), Reach::Silent(vec![("pages-3".to_string(), Trouble::Unread)]));
    let missing = vec![no_route, ("pages-3".to_string(), Trouble::Unread)];
    assert_eq!(reach_of(&heard(vec![one, two, silent, odd])), Reach::Known { names: ["api.example.org", "pay.example.org"].map(str::to_string).into(), refused, silent: missing });
    let st = opened(&SampleSite::new(1_800_000_000, false));
    assert!(matches!(&st.held.unwrap().reach, Reach::Known { names, .. } if names.contains("api.example.org")));
}

/// One server answers and the other does not: the good one does not stand for both.
#[test]
fn a_server_that_does_not_answer_is_shown() {
    let backend = Two(|words, at| match (words[0], at) {
        (_, 1) => Err("no route".to_string()),
        ("test", _) => Ok(json!({ "ok": true, "outcome": { "is": "sent", "words": "" } })),
        _ => Ok(json!({ "is": "set", "settings": set_on("smtp.example.org")["settings"], "last": [{ "at": 5, "is": "sent", "to": "example.net", "recipients": 2, "refused": 1, "words": "" }] })),
    });
    let mut st = opened(&backend);
    let held = st.held.clone().unwrap();
    assert_eq!((held.one(), held.stands[1].clone(), held.last[0].refused), (None, ("pages-2".to_string(), Stand::Silent { why: Trouble::Known(Words::new("azworkspace-answer-no-server")) }), 1));
    st.set(OutField::To, "me@example.org");
    let call = update(&mut st, OutAct::Test, true).unwrap().unwrap();
    assert_eq!(apply(&mut st, HOST, run(&backend, &main_only(), HOST, call)), None);
    let Told::Tried(all) = &st.told[HOST] else { panic!() };
    assert_eq!(all[1], ("pages-2".to_string(), Tried::NotAsked(Trouble::Known(Words::new("azworkspace-answer-no-server")))));
}

/// The connection broke after the server was asked for a mail: nobody says that it failed, or somebody sends it twice.
#[test]
fn a_test_mail_without_an_answer_may_be_sent() {
    let row = |answer: Answer<Value>| tried(Said { server: "pages-1".to_string(), answer }).1;
    let reason = || Reason::new(Cause::NoServer, "it broke");
    let lost = Tried::Lost(Words::new("azworkspace-answer-no-server"));
    assert_eq!((row(Answer::NoAnswer { sent: Sent::Maybe, reason: reason() }), row(Answer::NotKnown(reason()))), (lost.clone(), lost));
    assert!(matches!(row(Answer::NoAnswer { sent: Sent::No, reason: reason() }), Tried::NotAsked(_)));
    let left = vec![azproxy::outcome::Left::Undone(reason())];
    assert_eq!(row(Answer::Partly { did: json!({ "outcome": { "is": "refused-by-server", "words": "535" } }), left }), Tried::Became(Became::Known(Kind::RefusedByServer), "535".to_string()));
}

#[test]
fn what_no_server_took_stays_in_the_form() {
    let backend = Two(|words, _| if words[0] == "set" { Err("no space".to_string()) } else { Ok(json!({ "is": "not-set-up", "last": [] })) });
    let mut st = opened(&backend);
    assert_eq!(st.held.as_ref().unwrap().one(), Some(&Stand::NotSetUp));
    assert!(!st.held.as_ref().unwrap().has_any());
    st.set(OutField::Host, "smtp.example.org");
    st.set(OutField::From, "shop@example.org");
    st.set(OutField::User, "u");
    st.set(OutField::Password, "geheim");
    let call = update(&mut st, OutAct::Save, true).unwrap().unwrap();
    assert!(call.is_change());
    assert_eq!(apply(&mut st, HOST, run(&backend, &main_only(), HOST, call)), None);
    assert_eq!((st.text(OutField::Host), st.text(OutField::Password)), ("smtp.example.org", "geheim"));
    st.forget();
    assert!(st.text(OutField::Password).is_empty());
}

#[test]
fn what_was_typed_for_one_site_never_reaches_another() {
    let mut st = opened(&SampleSite::new(1_800_000_000, false));
    st.set(OutField::Password, "geheim");
    st.running.insert(HOST.to_string());
    assert!(st.turn_to("other.example.org") && !st.turn_to("other.example.org"));
    assert!(st.held.is_none() && st.text(OutField::Password).is_empty() && st.text(OutField::Host).is_empty());
    // The change of the first site ends while the other one is open.
    let held = Ok(Held::default());
    let words = apply(&mut st, HOST, OutAnswer { end: End::Changed(Words::new("azworkspace-outside-saved")), held }).unwrap();
    assert_eq!(words.key, "azworkspace-outside-elsewhere");
    assert!(st.held.is_none() && st.told.contains_key(HOST) && !st.running.contains(HOST));
}

#[test]
fn a_status_that_is_not_known_or_not_readable_is_no_empty_form() {
    assert_eq!(stand_of(&json!({ "is": "parked" })), Stand::NotKnown);
    assert_eq!(stand_of(&json!({ "is": "set" })), Stand::NotKnown);
    // Nobody is told that a preview sends nothing when that is not known.
    for word in [json!("maybe"), Value::Null] {
        let mut odd = set_on("smtp.example.org");
        assert!(matches!(stand_of(&odd), Stand::Set(_)));
        odd["settings"]["previews"] = word;
        assert_eq!(stand_of(&odd), Stand::NotKnown);
    }
    assert_eq!(stand_of(&json!({ "is": "unreadable", "message": "damaged" })), Stand::Unreadable);
}

/// The answers of azproxy itself are read as they are written.
#[test]
fn the_answers_of_azproxy_are_understood() {
    let written = json!({ "server": { "host": "smtp.example.org", "port": 465, "user": "u", "password": "geheim", "from": "shop@example.org" }, "per_hour": 200 });
    let settings = azproxy::outside::settings::MailSettings::from_json(&written, None).unwrap();
    let answer = json!({ "is": "set", "settings": settings.to_json(false), "last": [] });
    assert!(!answer.to_string().contains("geheim"));
    assert_eq!(stand_of(&answer), Stand::Set(MailServer { host: "smtp.example.org".to_string(), port: 465, user: "u".to_string(), from: "shop@example.org".to_string(), per_hour: 200, previews: Previews::Hold }));
}
