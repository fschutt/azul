use azproxy::outcome::{Net, Reason, Sent};
use serde_json::json;

use super::*;
use crate::ws_site_backend::SampleSite;

fn opened(backend: &dyn SiteBackend) -> AdvUi {
    let mut st = AdvUi::default();
    let call = update(&mut st, AdvAct::Toggle, true).unwrap().unwrap();
    assert_eq!(apply(&mut st, run(backend, "main", "shop.example.org", call)), None);
    st
}

#[test]
fn only_the_settings_that_changed_are_sent() {
    let mut st = opened(&SampleSite::new(0, false));
    assert!(st.held.as_ref().unwrap().address.starts_with("mysql://"));
    assert!(update(&mut st, AdvAct::SaveSettings, true).unwrap().is_none());
    st.set(AdvField::Setting(0), "12");
    st.set(AdvField::Columns, "password , pin");
    let Some(AdvCall::Settings(words)) = update(&mut st, AdvAct::SaveSettings, true).unwrap() else { panic!() };
    assert_eq!(words, ["max_running=12", "secret_columns=password,pin"]);
    update(&mut st, AdvAct::OnlyOurs, true).unwrap();
    let Some(AdvCall::Settings(words)) = update(&mut st, AdvAct::SaveSettings, true).unwrap() else { panic!() };
    assert_eq!(words.last().unwrap(), "only_our_writes=on");
    st.set(AdvField::Setting(0), "9999");
    assert_eq!(update(&mut st, AdvAct::SaveSettings, true).unwrap_err().key, "azworkspace-advdb-range");
}

#[test]
fn a_member_with_no_right_changes_nothing() {
    let mut st = opened(&SampleSite::new(0, false));
    st.set(AdvField::Setting(0), "12");
    assert_eq!(update(&mut st, AdvAct::SaveSettings, false).unwrap_err().key, "azworkspace-databases-not-allowed");
}

/// Two servers that answer as they are told to.
struct Two(fn(&[&str], usize) -> Answer<Value>);

fn no_space() -> Answer<Value> {
    Answer::Failed(Reason::new(Cause::Unlisted("io".to_string()), "no space"))
}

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
    fn relay(&self, _: &str, _: &str, words: &[&str]) -> Result<Vec<Said>, Words> {
        Ok((0..2).map(|at| Said { server: format!("pages-{}", at + 1), answer: (self.0)(words, at) }).collect())
    }
}

fn settings() -> Value {
    json!({ "address": "mysql://shop@db1/shop", "settings": [{ "name": "max_running", "value": 8, "least": 1, "most": 256 }], "secret_columns": [] })
}

#[test]
fn what_no_server_took_stays_in_the_fields_and_what_one_missed_names_it() {
    for (backend, end, key, told) in [
        (Two(|words, _| if words.len() > 1 { no_space() } else { Answer::Done(settings()) }), End::Refused, "azworkspace-advdb-missed", "pages-1, pages-2"),
        (Two(|words, at| if words.len() > 1 && at == 1 { no_space() } else { Answer::Done(settings()) }), End::Settings, "azworkspace-advdb-missed", "pages-2"),
        // A line that broke: the servers may have the change, so what they hold is shown.
        (Two(|words, _| if words.len() > 1 { Answer::NoAnswer { sent: Sent::Maybe, reason: Reason::new(Cause::Net(Net::LinkLost), "the line broke") } } else { Answer::Done(settings()) }), End::Settings, "azworkspace-databases-unsure", "pages-1, pages-2"),
    ] {
        let mut st = opened(&backend);
        st.set(AdvField::Setting(0), "12");
        let call = update(&mut st, AdvAct::SaveSettings, true).unwrap().unwrap();
        let answer = run(&backend, "main", "shop.example.org", call);
        let tell = answer.tell.clone().unwrap();
        assert_eq!((answer.end, tell.key.as_str(), tell.args[0].1.as_str()), (end, key, told));
        assert_eq!(apply(&mut st, answer), None);
        assert_eq!(st.text(AdvField::Setting(0)), if end == End::Refused { "12" } else { "8" });
    }
}

#[test]
fn a_site_without_a_database_is_an_answer() {
    // The refusal of azproxy itself.
    let bare = Two(|words, _| {
        assert_eq!(words, ["settings"], "nothing else is asked");
        let folder = azul_storage::testing::TempDir::new("ws-no-database");
        azproxy::outcome::failed(&azproxy::relay::settings::run(&[], folder.path(), true).unwrap_err())
    });
    assert_eq!(run(&bare, "main", "shop.example.org", AdvCall::Look).held.unwrap(), Held::default());
}

/// Settings that cannot be read are no missing database.
#[test]
fn a_database_whose_settings_cannot_be_read_is_not_called_missing() {
    let damaged = Two(|_, _| Answer::Refused(Reason::new(Cause::Unlisted("relay-refused".to_string()), "the configuration cannot be used")));
    let words = run(&damaged, "main", "shop.example.org", AdvCall::Look).held.unwrap_err();
    assert_eq!(words.key, "azworkspace-site-failed");
}
