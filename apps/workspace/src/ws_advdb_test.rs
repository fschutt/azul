use serde_json::json;

use super::*;
use crate::{ws_e2e_site::replicas, ws_site_backend::SampleSite};

/// For servers that can have a topology.
fn update(st: &mut AdvUi, act: AdvAct, may: bool) -> Result<Option<AdvCall>, Words> {
    super::update(st, act, may, true)
}

fn opened(backend: &dyn SiteBackend) -> AdvUi {
    let mut st = AdvUi::default();
    let call = update(&mut st, AdvAct::Toggle, true).unwrap().unwrap();
    assert_eq!(apply(&mut st, run(backend, "main", "shop.example.org", call)), None);
    st
}

fn typed(st: &mut AdvUi, name: &str, address: &str, password: &str) {
    st.set(AdvField::Name, name);
    st.set(AdvField::Address, address);
    st.set(AdvField::Password, password);
}

#[test]
fn a_site_starts_with_one_database_and_gets_a_replica() {
    let backend = SampleSite::new(0, false, None);
    let mut st = opened(&backend);
    assert_eq!((st.edit.kind, st.edit.nodes.len(), st.dirty), (Kind::Single, 1, false));
    update(&mut st, AdvAct::Kind(Kind::Replicas), true).unwrap();
    typed(&mut st, "db2", "shop@db2.example.net/shop", "geheim");
    update(&mut st, AdvAct::Add, true).unwrap();
    assert!(st.password.expose().is_empty(), "the field is empty after Add");
    let Some(AdvCall::Save { topology, passwords, moved: false }) = update(&mut st, AdvAct::Save, true).unwrap() else { panic!() };
    assert_eq!((topology.epoch, topology.nodes[1].address.as_str(), topology.nodes[1].role), (1, "mysql://shop@db2.example.net:3306/shop", Role::Replica));
    assert_eq!((passwords.len(), passwords[0].0.as_str()), (1, "DB_DB2"));
    assert!(!topology.to_toml().contains("geheim"));
    let answer = run(&backend, "main", "shop.example.org", AdvCall::Save { topology, passwords, moved: false });
    assert_eq!((answer.end, answer.tell.as_ref().unwrap().key.as_str()), (End::Servers, "azworkspace-advdb-saved"));
    assert_eq!(apply(&mut st, answer), None);
    assert!(st.passwords.is_empty(), "they are on the servers now");
    assert_eq!((st.held.as_ref().unwrap().topology.epoch, st.held.as_ref().unwrap().nodes.len(), st.dirty), (1, 2, false));
}

#[test]
fn what_cannot_work_is_refused_before_a_server_is_asked() {
    let backend = SampleSite::new(0, false, Some(replicas()));
    let mut st = opened(&backend);
    let said = |st: &mut AdvUi, act| update(st, act, true).unwrap_err().key;
    typed(&mut st, "db4", "shop@db4.example.net/shop", "");
    assert_eq!(said(&mut st, AdvAct::Add), "azworkspace-advdb-no-password");
    typed(&mut st, "db4", "mysql://shop@db2.example.net:3306/shop", "x");
    assert_eq!(said(&mut st, AdvAct::Add), "azworkspace-advdb-same-server");
    typed(&mut st, "db 4", "shop@db4.example.net/shop", "x");
    assert_eq!(said(&mut st, AdvAct::Add), "azworkspace-advdb-name-invalid");
    typed(&mut st, "db4", "shop:geheim@db4.example.net/shop", "x");
    let refused = update(&mut st, AdvAct::Add, true).unwrap_err();
    assert!(!format!("{refused:?}").contains("geheim"), "{refused:?}");
    assert_eq!(said(&mut st, AdvAct::Remove("db1".to_string())), "azworkspace-advdb-primary-stays");
    st.set(AdvField::Lag, "0");
    assert_eq!(said(&mut st, AdvAct::Save), "azworkspace-advdb-lag-invalid");
    assert_eq!(st.edit, replicas());
    update(&mut st, AdvAct::Kind(Kind::MultiPrimary), true).unwrap();
    update(&mut st, AdvAct::Remove("db3".to_string()), true).unwrap();
    st.set(AdvField::Lag, "5");
    assert!(update(&mut st, AdvAct::Save, true).is_err(), "two servers are no cluster");
}

#[test]
fn a_switch_asks_first_and_makes_one_primary() {
    let backend = SampleSite::new(0, false, Some(replicas()));
    let mut st = opened(&backend);
    assert!(update(&mut st, AdvAct::Switch(false), true).unwrap().is_none(), "nothing was asked");
    update(&mut st, AdvAct::Promote("db2".to_string()), true).unwrap();
    st.set(AdvField::Admin, "root");
    st.set(AdvField::AdminPassword, "geheim");
    let call = update(&mut st, AdvAct::Switch(false), true).unwrap().unwrap();
    assert!(st.admin_password.expose().is_empty(), "it is in the call and nowhere else");
    assert!(matches!(&call, AdvCall::Promote { admin: Some((user, password)), .. } if user == "root" && password.expose() == "geheim"));
    assert_eq!(apply(&mut st, run(&backend, "main", "shop.example.org", call)), None);
    let roles: Vec<&str> = st.edit.nodes.iter().map(|node| node.role.word()).collect();
    assert_eq!((roles, st.edit.epoch), (vec!["replica", "primary", "replica"], 4));
}

#[test]
fn after_a_switch_one_database_is_the_new_primary() {
    let backend = SampleSite::new(0, false, Some(replicas()));
    let mut st = opened(&backend);
    update(&mut st, AdvAct::Promote("db2".to_string()), true).unwrap();
    let call = update(&mut st, AdvAct::Switch(false), true).unwrap().unwrap();
    apply(&mut st, run(&backend, "main", "shop.example.org", call));
    update(&mut st, AdvAct::Kind(Kind::Single), true).unwrap();
    assert_eq!(st.edit.nodes.iter().map(|node| node.name.as_str()).collect::<Vec<_>>(), ["db2"], "db1 is behind by now");
    let call = update(&mut st, AdvAct::Save, true).unwrap().unwrap();
    apply(&mut st, run(&backend, "main", "shop.example.org", call));
    assert_eq!(st.held.as_ref().unwrap().topology.nodes[0].name, "db2");
}

#[test]
fn a_member_with_no_right_changes_nothing() {
    let mut st = opened(&SampleSite::new(0, false, Some(replicas())));
    for act in [AdvAct::Kind(Kind::Single), AdvAct::Add, AdvAct::Remove("db2".into()), AdvAct::Save, AdvAct::Promote("db2".into()), AdvAct::Switch(true), AdvAct::SaveSettings] {
        assert_eq!(update(&mut st, act, false).unwrap_err().key, "azworkspace-databases-not-allowed");
    }
}

#[test]
fn only_the_settings_that_changed_are_sent() {
    let mut st = opened(&SampleSite::new(0, false, None));
    assert!(update(&mut st, AdvAct::SaveSettings, true).unwrap().is_none());
    st.set(AdvField::Setting(0), "12");
    st.set(AdvField::Columns, "password , pin");
    let Some(AdvCall::Settings(words)) = update(&mut st, AdvAct::SaveSettings, true).unwrap() else { panic!() };
    assert_eq!(words, ["max_running=12", "secret_columns=password,pin"]);
    st.set(AdvField::Setting(0), "9999");
    assert_eq!(update(&mut st, AdvAct::SaveSettings, true).unwrap_err().key, "azworkspace-advdb-range");
}

#[test]
fn the_shards_that_hold_rows_keep_their_map() {
    let mut topology = replicas();
    change_kind(&mut topology, Kind::Sharded);
    topology.shard_claim = Some("tenant".to_string());
    topology.shard_map = even_map(&topology.shards());
    let mut st = AdvUi { edit: topology, ..AdvUi::default() };
    st.set(AdvField::Lag, "5");
    st.set(AdvField::Claim, "tenant");
    assert!(ready(&st).is_ok());
    // From one database every key stays where it is, until a person says that the rows were moved.
    let mut fresh = st.clone();
    fresh.edit.shard_map.clear();
    assert_eq!(ready(&fresh).unwrap().shard_map.len(), 1);
    fresh.moved = true;
    assert_eq!(ready(&fresh).unwrap().shard_map.len(), 3);
    st.edit.nodes.pop();
    assert_eq!(ready(&st).unwrap_err().key, "azworkspace-advdb-map-fixed");
}

#[test]
fn a_server_that_one_proxy_does_not_reach_is_named() {
    let said = |server: &str, up: bool| Said { server: server.to_string(), result: Ok(json!({ "nodes": [{ "name": "db1", "up": up, "writable": up, "lag_ms": 40, "latency_ms": 2, "served": 5 }] })) };
    let nodes = nodes_of(&[said("a", true), said("b", false), Said { server: "c".into(), result: Err("down".into()) }]);
    assert_eq!(nodes["db1"], NodeState { up: true, writable: true, unseen_by: vec!["b".into()], lag_ms: Some(40), latency_ms: 2, served: 10 });
}

#[test]
fn a_server_that_missed_a_switch_is_named_and_gets_the_newest_topology() {
    let old = replicas();
    let mut new = old.clone();
    (new.epoch, new.nodes[0].role, new.nodes[1].role) = (old.epoch + 1, Role::Replica, Role::Primary);
    let json = azproxy::relay::topology::command::to_json;
    let said = |server: &str, topology: &Topology| Said { server: server.to_string(), result: Ok(json(topology)) };
    let gone = Said { server: "c".to_string(), result: Err("no route".to_string()) };
    let answers = [said("a", &old), said("b", &new), gone];
    let (newest, apart) = newest(&answers).unwrap();
    assert_eq!((newest["epoch"].as_u64(), apart), (Some(new.epoch), vec!["a"]), "the first one that answers has the old primary");
    let mut st = AdvUi { held: Some(Held { topology: new.clone(), ..Held::default() }), ..AdvUi::default() };
    assert!(matches!(update(&mut st, AdvAct::Tell, true), Ok(Some(AdvCall::Tell(topology))) if topology == new));
    assert_eq!(update(&mut st, AdvAct::Tell, false).unwrap_err().key, "azworkspace-databases-not-allowed");
    let backend = SampleSite::new(0, false, Some(old));
    let answer = run(&backend, "main", "shop.example.org", AdvCall::Tell(new.clone()));
    assert_eq!((answer.held.unwrap().topology, answer.tell.unwrap().key.as_str()), (new, "azworkspace-advdb-saved"));
}

/// Servers that do not do what they are told.
struct Odd {
    inner: SampleSite,
    /// A password cannot be written.
    no_secret: bool,
    /// How many of the two servers refuse another topology.
    refusing: usize,
    /// They cannot be asked any more after a change.
    silent_after: bool,
    changed: std::sync::atomic::AtomicBool,
}

impl Odd {
    fn new() -> Odd {
        Odd { inner: SampleSite::new(0, false, Some(replicas())), no_secret: false, refusing: 0, silent_after: false, changed: std::sync::atomic::AtomicBool::new(false) }
    }
}

impl SiteBackend for Odd {
    fn is_sample(&self) -> bool {
        true
    }
    fn has_topologies(&self) -> bool {
        true
    }
    fn day(&self, network: &str, host: &str) -> Result<azworkspace_core::site_day::SiteDay, Words> {
        self.inner.day(network, host)
    }
    fn numbers(&self, network: &str, host: &str, days: u32) -> Result<azworkspace_core::site_numbers::tally::View, Words> {
        self.inner.numbers(network, host, days)
    }
    fn changes(&self, network: &str, host: Option<&str>) -> Result<crate::ws_changes::Seen, Words> {
        self.inner.changes(network, host)
    }
    fn relay(&self, network: &str, host: &str, words: &[&str], input: Option<&Secret>) -> Result<Vec<Said>, Words> {
        use std::sync::atomic::Ordering::SeqCst;
        if self.silent_after && self.changed.load(SeqCst) {
            return Err(Words::new("azworkspace-pages-backend-unreachable"));
        }
        if words.first() != Some(&"topology") || words.len() < 2 {
            return self.inner.relay(network, host, words, input);
        }
        self.changed.store(true, SeqCst);
        let mut said = if self.refusing < 2 { self.inner.relay(network, host, words, input)? } else { ["pages-1", "pages-2"].map(|server| Said { server: server.to_string(), result: Ok(Value::Null) }).to_vec() };
        for one in said.iter_mut().take(self.refusing) {
            one.result = Err("db2 takes writes and is a replica".to_string());
        }
        Ok(said)
    }
    fn promote(&self, network: &str, host: &str, name: &str, lost: bool, admin: Option<(&str, &Secret)>) -> Result<(Vec<String>, Vec<String>), Words> {
        self.changed.store(true, std::sync::atomic::Ordering::SeqCst);
        self.inner.promote(network, host, name, lost, admin)?;
        Ok((vec!["let db3 follow db2".to_string()], vec!["pages-2".to_string()]))
    }
    fn secret(&self, network: &str, host: &str, name: &str, value: &Secret) -> Result<(), Words> {
        if self.no_secret { Err(wrong("pages-1: failed: no space".to_string())) } else { self.inner.secret(network, host, name, value) }
    }
}

/// A form with a fourth server and its password, and the call that Save makes of it.
fn with_a_fourth(backend: &Odd) -> (AdvUi, AdvCall) {
    let mut st = opened(backend);
    typed(&mut st, "db4", "mysql://shop@db4.example.net:3306/shop", "geheim");
    update(&mut st, AdvAct::Add, true).unwrap();
    st.set(AdvField::Setting(0), "11");
    let call = update(&mut st, AdvAct::Save, true).unwrap().unwrap();
    (st, call)
}

#[test]
fn a_change_that_no_server_took_leaves_everything_that_was_typed() {
    for backend in [Odd { no_secret: true, ..Odd::new() }, Odd { refusing: 2, ..Odd::new() }] {
        let (mut st, call) = with_a_fourth(&backend);
        let answer = run(&backend, "main", "shop.example.org", call);
        let why = answer.tell.clone().unwrap().args;
        assert!(answer.end == End::Refused && why.iter().any(|(_, text)| text.contains("no space") || text.contains("takes writes")), "{why:?}");
        assert_eq!(apply(&mut st, answer), None);
        assert_eq!((st.edit.nodes.len(), st.dirty, st.passwords.len(), st.passwords[0].1.expose()), (4, true, 1, "geheim"));
        assert_eq!(st.text(AdvField::Setting(0)), "11");
        // Cancel is what takes the servers back, and the number that was typed is another matter.
        update(&mut st, AdvAct::Undo, true).unwrap();
        assert_eq!((st.edit.nodes.len(), st.dirty, st.passwords.len(), st.text(AdvField::Setting(0))), (3, false, 0, "11"));
    }
}

#[test]
fn a_change_that_one_server_missed_is_done_and_names_it() {
    let backend = Odd { refusing: 1, ..Odd::new() };
    let (mut st, call) = with_a_fourth(&backend);
    let answer = run(&backend, "main", "shop.example.org", call);
    let tell = answer.tell.clone().unwrap();
    assert_eq!((answer.end, tell.key.as_str(), tell.args[0].1.as_str()), (End::Servers, "azworkspace-advdb-missed", "pages-1"));
    apply(&mut st, answer);
    assert_eq!((st.edit.nodes.len(), st.passwords.len()), (4, 0));
}

#[test]
fn the_end_of_a_switch_is_told_with_its_notes_also_when_nobody_can_be_asked_after_it() {
    let backend = Odd { silent_after: true, ..Odd::new() };
    let mut st = opened(&backend);
    let answer = run(&backend, "main", "shop.example.org", AdvCall::Promote { name: "db2".to_string(), lost: false, admin: None });
    let tell = answer.tell.clone().unwrap();
    assert_eq!((answer.end, tell.key.as_str()), (End::Servers, "azworkspace-advdb-promoted-missed"));
    let text = format!("{:?}", tell.args);
    assert!(text.contains("db2") && text.contains("pages-2") && text.contains("let db3 follow db2"), "{text}");
    assert_eq!(apply(&mut st, answer).unwrap().key, "azworkspace-pages-backend-unreachable", "and why the list is old");
}

#[test]
fn two_servers_never_share_a_password() {
    let mut st = opened(&SampleSite::new(0, false, Some(replicas())));
    typed(&mut st, "DB2", "mysql://shop@other.example.net:3306/shop", "x");
    assert_eq!(update(&mut st, AdvAct::Add, true).unwrap_err().key, "azworkspace-advdb-name-taken");
    assert!(st.passwords.is_empty());
}

#[test]
fn the_word_that_rows_were_moved_is_about_one_topology() {
    let mut st = opened(&SampleSite::new(0, false, Some(replicas())));
    update(&mut st, AdvAct::Kind(Kind::Sharded), true).unwrap();
    update(&mut st, AdvAct::Moved(true), true).unwrap();
    update(&mut st, AdvAct::Kind(Kind::Replicas), true).unwrap();
    assert!(!st.moved);
}

#[test]
fn servers_that_cannot_have_a_topology_only_take_the_caps() {
    let mut st = opened(&SampleSite::new(0, false, None));
    for act in [AdvAct::Kind(Kind::Replicas), AdvAct::Add, AdvAct::Save, AdvAct::Promote("db1".into()), AdvAct::Switch(true), AdvAct::Tell] {
        assert_eq!(super::update(&mut st, act, true, false).unwrap_err().key, "azworkspace-advdb-not-yet");
    }
    st.set(AdvField::Setting(0), "12");
    assert!(matches!(super::update(&mut st, AdvAct::SaveSettings, true, false), Ok(Some(AdvCall::Settings(_)))));
}

#[test]
fn a_site_without_a_database_is_an_answer() {
    struct Bare;
    impl SiteBackend for Bare {
        fn is_sample(&self) -> bool {
            false
        }
        fn has_topologies(&self) -> bool {
            false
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
        fn relay(&self, _: &str, _: &str, words: &[&str], _: Option<&Secret>) -> Result<Vec<Said>, Words> {
            assert_eq!(words, ["settings"], "nothing else is asked");
            // The words of azproxy itself.
            let folder = azul_storage::testing::TempDir::new("ws-no-database");
            let why = azproxy::relay::settings::run(&[], folder.path(), true).unwrap_err();
            Ok(["pages-1", "pages-2"].map(|server| Said { server: server.to_string(), result: Err(why.clone()) }).to_vec())
        }
        fn promote(&self, _: &str, _: &str, _: &str, _: bool, _: Option<(&str, &Secret)>) -> Result<(Vec<String>, Vec<String>), Words> {
            unreachable!()
        }
        fn secret(&self, _: &str, _: &str, _: &str, _: &Secret) -> Result<(), Words> {
            unreachable!()
        }
    }
    let answer = run(&Bare, "main", "shop.example.org", AdvCall::Look);
    assert!(answer.held.unwrap().topology.nodes.is_empty());
}
