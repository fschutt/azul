//! The Servers & disks page's documents, read from the fixtures the fake azctl answers with, and
//! what its buttons and the Add-server wizard run. No azul types.

use super::*;
use crate::actions::ActionKind;
use crate::forms::{Field, Forms};
use crate::model::{parse, Body, Parsed};
use crate::pages::{Filters, Page};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

fn servers_body(text: &str) -> ServersBody {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => match d.body {
            Body::Servers(b) => *b,
            other => panic!("not the page's document: {other:?}"),
        },
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn the_map_reads_into_its_tree_with_the_draft_on_top_of_the_published_epoch() {
    let ServersBody::Map(d) = servers_body(fixture!("map-show.json")) else {
        panic!("map show reads into the map");
    };
    assert_eq!(d.published.as_ref().map(|m| m.epoch), Some(3));
    let draft = d.draft.as_ref().expect("a draft");
    assert_eq!(draft.map.epoch, 4);
    assert_eq!(draft.map.servers.len(), 2);
    assert_eq!(draft.map.rule().max_per_server, 6);
    assert_eq!(
        draft
            .map
            .disks
            .iter()
            .filter(|k| k.state == "burn-in")
            .count(),
        11
    );
    assert_eq!(draft.refused[0].dev, "sdl");
    assert_eq!(d.servers[1].burn_in, 11);
}

#[test]
fn the_plan_says_what_moves_how_long_it_takes_and_why_it_is_not_ready() {
    let ServersBody::Plan(p) = servers_body(fixture!("map-plan.json")) else {
        panic!("map plan reads into the plan");
    };
    assert!(!p.ok);
    let m = p.plan.as_ref().expect("moves");
    assert_eq!((m.moved, m.optimum), (45_210, 40_960));
    assert!(!m.survival.survives_server);
    assert_eq!(p.gate[0].disk, 23);
    assert!(p.gate[0].why.contains("burn-in"));
    assert_eq!(p.seconds, 5519);
}

#[test]
fn a_server_is_waiting_until_it_reported_then_its_check_shows_each_level() {
    let ServersBody::Server(w) = servers_body(fixture!("server-status-waiting.json")) else {
        panic!("server status reads into the server");
    };
    assert!(w.waiting);
    assert!(w.check.is_empty());
    let ServersBody::Server(d) = servers_body(fixture!("server-status.json")) else {
        panic!("server status reads into the server");
    };
    assert!(!d.waiting);
    let level = |id: &str| {
        d.check
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.level.as_str())
    };
    assert_eq!(level("ssd"), Some("amber"));
    assert_eq!(level("disks"), Some("red"));
    assert_eq!(level("link"), Some("green"));
    assert!(d
        .check
        .iter()
        .filter(|r| r.level != "green")
        .all(|r| !r.fix.is_empty()));
    assert_eq!(d.inventory.as_ref().map(|i| i.disks.len()), Some(12));
}

#[test]
fn confirm_names_the_disks_it_took_and_the_ones_it_refused() {
    let ServersBody::Server(d) = servers_body(fixture!("server-confirm.json")) else {
        panic!("server confirm reads into the server");
    };
    let c = d.confirmed.expect("what confirm did");
    assert_eq!(c.added.len(), 11);
    assert_eq!(c.refused.len(), 1);
    assert!(c.refused[0].why.contains("SMR"));
}

#[test]
fn the_page_fetches_the_map_editor_its_moves_the_disks_the_profiles_and_the_wizards_server() {
    let mut f = Filters::default();
    let keys: Vec<String> = Page::Servers
        .fetches(&f)
        .into_iter()
        .map(|x| x.key)
        .collect();
    assert_eq!(
        keys,
        [
            crate::mapedit::EDITOR_KEY,
            crate::mapedit::MOVES_KEY,
            LIFE_KEY,
            PROFILES_KEY
        ]
    );
    f.servers_server = "4".into();
    let all = Page::Servers.fetches(&f);
    let status = all
        .iter()
        .find(|x| x.key == SERVER_KEY)
        .expect("the wizard's server");
    assert_eq!(status.args, ["server", "status", "4"]);
    assert_eq!(Page::named("servers"), Some(Page::Servers));
}

fn wizard_forms() -> Forms {
    let mut f = Forms::default();
    f.set(Field::SrvName, "ams1-s2");
    f.set(Field::SrvDc, "ams1");
    f.set(Field::SrvProfile, "t640-x86-v4-xfs12disk");
    f.set(Field::SrvMetro, "ams");
    f.set(Field::SrvPublicIp, "198.51.100.4, 2001:db8::4");
    f.set(Field::SrvIpmiAddr, "10.1.2.4");
    f.set(Field::CostPrice, "2499.00");
    f.set(Field::CostRent, "514.00");
    f
}

#[test]
fn register_plans_server_add_with_the_details_and_the_costs() {
    let _words = crate::l10n::in_english();
    let r = add_request(&wizard_forms()).expect("the form checks out");
    assert_eq!(r.kind, ActionKind::ServerAdd);
    let a = r.plan_args();
    let has = |flag: &str, value: &str| a.windows(2).any(|w| w[0] == flag && w[1] == value);
    assert!(has("--name", "ams1-s2") && has("--dc", "ams1") && has("--metro", "ams"));
    assert!(has("--public-ip", "198.51.100.4") && has("--public-ip", "2001:db8::4"));
    assert!(has("--price", "2499.00") && has("--rent", "514.00"));
    // no provider, VAT or boot method of one operator's setup goes along: azctl's defaults apply
    assert!(!a.iter().any(|x| x == "--provider" || x == "--vat" || x == "--boot"), "{a:?}");
    assert_eq!(
        a.last().map(String::as_str),
        Some("--dry-run"),
        "planned first"
    );
    assert!(
        !a.iter().any(|x| x.contains("password")),
        "no IPMI password ever"
    );
    let mut bad = wizard_forms();
    bad.set(Field::SrvPublicIp, "not-an-ip");
    assert!(add_request(&bad).is_err());
    let mut nameless = wizard_forms();
    nameless.set(Field::SrvName, " ");
    assert!(add_request(&nameless).is_err());
}

/// `server add` needs the server's hardware profile: it decides which image the server boots.
#[test]
fn register_names_the_hardware_profile_picked_and_refuses_without_one() {
    let _words = crate::l10n::in_english();
    let mut f = wizard_forms();
    let a = add_request(&f).expect("the form checks out").plan_args();
    assert!(
        a.windows(2).any(|w| w[0] == "--profile" && w[1] == "t640-x86-v4-xfs12disk"),
        "{a:?}"
    );
    f.set(Field::SrvProfile, " ");
    assert!(add_request(&f).is_err(), "no Register without a hardware profile");
}

fn profile(slug: &str, draft: bool, retired_at: Option<i64>) -> crate::model::ProfileRow {
    crate::model::ProfileRow {
        slug: slug.to_string(),
        draft,
        retired_at,
        ..crate::model::ProfileRow::default()
    }
}

#[test]
fn the_wizard_offers_the_registered_profiles_drafts_marked_retired_ones_left_out() {
    let _words = crate::l10n::in_english();
    let doc = crate::model::ProfilesDoc {
        profiles: vec![
            profile("t640-x86-v4-xfs12disk", false, None),
            profile("cx-x86-v3-draft", true, None),
            profile("sx65-x86-v3", false, Some(1)),
        ],
    };
    let choices = profile_choices(Some(&doc));
    let values: Vec<&str> = choices.iter().map(|(v, _)| v.as_str()).collect();
    assert_eq!(values, ["", "t640-x86-v4-xfs12disk", "cx-x86-v3-draft"], "first: nothing picked");
    assert!(choices[2].1.contains("cx-x86-v3-draft") && choices[2].1 != "cx-x86-v3-draft");
    assert_eq!(profile_choices(None).len(), 1, "before the list came: only the prompt");
    assert!(
        fetches(&Filters::default())
            .iter()
            .any(|f| f.args == ["profile", "list"]),
        "the page asks for the profiles the wizard offers"
    );
}

/// The IPMI password is typed in the wizard, not in a terminal: it goes to azctl as the run's
/// own variable (azctl stores it in the secrets repo with the server), never on its command
/// line, which AzCtl prints.
#[test]
fn the_ipmi_password_goes_to_azctl_as_a_variable_of_the_run_never_as_an_argument() {
    let mut f = wizard_forms();
    assert!(add_vars(&f).is_empty(), "none typed: none handed");
    f.set(Field::SrvIpmiPassword, "  hunter2-ipmi ");
    assert_eq!(
        add_vars(&f),
        vec![("AZLIN_IPMI_PASSWORD".to_string(), "hunter2-ipmi".to_string())]
    );
    let r = add_request(&f).expect("the form checks out");
    assert!(
        !r.plan_args().iter().chain(r.run_args().iter()).any(|x| x.contains("hunter2")),
        "the password never on the command line"
    );
}

#[test]
fn drain_remove_replace_and_apply_are_planned_before_they_run() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        drain_request(4).plan_args(),
        ["server", "drain", "4", "--dry-run"]
    );
    assert_eq!(
        remove_request(4).run_args(),
        ["server", "remove", "4", "--yes"]
    );
    // a dead disk is a switch beside Replace, not a word typed after the serial
    let mut f = Forms::default();
    f.set(Field::DiskSerial, "ZL2ABC05");
    f.flip(crate::forms::Toggle::ReplaceDead);
    assert_eq!(
        replace_request(&f).unwrap().args,
        ["disk", "replace", "ZL2ABC05", "--dead"]
    );
    f.flip(crate::forms::Toggle::ReplaceDead);
    assert_eq!(replace_request(&f).unwrap().args, ["disk", "replace", "ZL2ABC05"]);
    f.set(Field::DiskSerial, "");
    assert!(replace_request(&f).is_err());
    assert_eq!(apply_request().plan_args(), ["map", "apply", "--dry-run"]);
    assert_eq!(confirm_args(" 4 "), ["server", "confirm", "4"]);
}

#[test]
fn a_registered_server_hands_its_id_and_boot_instructions_to_the_next_step() {
    let Parsed::Doc(d) = parse(fixture!("server-add-done.json"), Some(0)) else {
        panic!("a document");
    };
    let Body::Action(a) = d.body else {
        panic!("an action");
    };
    let (sid, boot) = added(&a.result).expect("the new server");
    assert_eq!(sid, "4");
    assert!(boot.contains("AZLINESP"));
}

/// A disk's next step, from what its row says (its lifecycle, its disk in the map, the weight
/// the rules give it), planned like every map change: what azctl's advice names as a command.
#[test]
fn a_disks_next_step_is_a_planned_map_change() {
    let row = |lifecycle: &str, map_state: Option<&str>| LifeRowBody {
        lifecycle: lifecycle.into(),
        map_disk: Some(7),
        map_state: map_state.map(String::from),
        weight_milli: Some(250),
        ..LifeRowBody::default()
    };
    let next = |r: &LifeRowBody| disk_next(r).map(|q| (q.kind, q.args.join(" ")));
    assert_eq!(next(&row("suspect", Some("in"))), Some((ActionKind::DiskWeight, "disk weight 7 250".into())));
    assert_eq!(next(&row("drain-advised", Some("in"))), Some((ActionKind::DiskState, "disk state 7 draining".into())));
    assert_eq!(next(&row("drained", Some("draining"))), Some((ActionKind::DiskState, "disk state 7 out".into())));
    assert_eq!(
        next(&row("untested", Some("in"))),
        Some((ActionKind::DiskState, "disk state 7 draining".into())),
        "in the map but never burned in here: it drains first"
    );
    assert_eq!(next(&row("untested", None)), None, "the Burn in button");
    assert_eq!(next(&row("serving", Some("in"))), None);
    let mut no_disk = row("suspect", Some("in"));
    no_disk.map_disk = None;
    assert_eq!(next(&no_disk), None, "nothing to change without its disk in the map");
    let plan = disk_next(&row("drain-advised", Some("in"))).unwrap().plan_args();
    assert_eq!(plan.last().map(String::as_str), Some("--dry-run"), "planned first");
}

#[test]
fn the_disks_as_their_nodes_see_them_read_from_disk_life() {
    let ServersBody::Life(d) = servers_body(fixture!("disk-life.json")) else {
        panic!("disk life reads into the disks' life");
    };
    assert_eq!(d.disks.len(), 5);
    let burning = &d.disks[0];
    assert_eq!(burning.lifecycle, "burn-in");
    assert_eq!(burning.burnin.as_ref().map(|b| b.permille), Some(175));
    assert_eq!(burning.slot, "Slot 01");
    let suspect = d.disks.iter().find(|r| r.lifecycle == "suspect").unwrap();
    assert_eq!(suspect.smart.as_ref().and_then(|s| s.pending), Some(2));
    // azctl's advice is the command to type; the row offers it as a button instead
    assert!(suspect.advice.is_empty(), "{:?}", suspect.advice);
    assert_eq!(
        disk_next(suspect).map(|r| (r.kind, r.args)),
        Some((ActionKind::DiskWeight, vec!["disk".to_string(), "weight".into(), "4".into(), "500".into()]))
    );
    assert_eq!(
        d.safe_to_remove,
        vec!["ams1-s1: safe to remove: Slot 07, serial ZL2ABC07"]
    );
    assert!(d.disks[4].unverified.is_some(), "a row that did not verify");
}

#[test]
fn the_page_fetches_the_disks_life_with_the_map() {
    let f = fetches(&Filters::default());
    assert!(
        f.iter()
            .any(|x| x.key == LIFE_KEY && x.args == vec!["disk".to_string(), "life".to_string()]),
        "{f:?}"
    );
}

#[test]
fn a_burn_in_runs_only_with_the_disks_serial_typed() {
    let _words = crate::l10n::in_english();
    assert!(burnin_request("ams1-s2", "azlin-data2", "  ").is_err());
    let r = burnin_request("ams1-s2", "azlin-data2", " ZL2ABC14 ").unwrap();
    assert_eq!(r.kind, ActionKind::DiskBurnin);
    assert_eq!(
        r.args,
        vec![
            "disk",
            "burnin",
            "ams1-s2",
            "azlin-data2",
            "--confirm",
            "ZL2ABC14"
        ]
    );
    assert_eq!(r.plan_args().last().map(String::as_str), Some("--dry-run"));
    assert!(r.run_args().contains(&"--yes".to_string()));
    assert!(!r.run_args().contains(&"--dry-run".to_string()));
    let a = burnin_abort_request("ams1-s2", "azlin-data1");
    assert_eq!(a.kind, ActionKind::DiskBurninAbort);
    assert_eq!(
        a.args,
        vec!["disk", "burnin-abort", "ams1-s2", "azlin-data1"]
    );
}

#[test]
fn a_disk_in_burn_in_on_the_map_shows_its_nodes_progress() {
    let ServersBody::Life(d) = servers_body(fixture!("disk-life.json")) else {
        panic!("disk life");
    };
    assert_eq!(burnin_progress(Some(&d), "a1b2c3d4e5f6000d"), Some(175));
    assert_eq!(
        burnin_progress(Some(&d), "a1b2c3d4e5f6000e"),
        None,
        "not started"
    );
    assert_eq!(burnin_progress(None, "a1b2c3d4e5f6000d"), None);
}

/// A disk's SMART counters are named, not numbered by their attribute ids (5, 197, 187, 198).
#[test]
fn a_disks_smart_counters_are_named_not_numbered() {
    let _words = crate::l10n::in_english();
    let m = SmartBody {
        passed: Some(true),
        reallocated: Some(0),
        pending: Some(2),
        uncorrectable: Some(0),
        offline_uncorrectable: Some(1),
        temp_c: Some(34),
        power_on_hours: Some(812),
        last_self_test: None,
    };
    assert_eq!(
        smart_text(&m),
        "Replaced sectors 0, waiting 2, unreadable 0 (in the offline scan: 1), 34 °C, 812 h in use"
    );
}

/// Disks is one place: every disk (the Disks page's list) beside their tests, health and
/// removals.
#[test]
fn the_disks_sub_page_fetches_every_disk_beside_their_life() {
    let f = Filters {
        servers_tab: 1,
        ..Filters::default()
    };
    let keys: Vec<String> = fetches(&f).into_iter().map(|x| x.key).collect();
    assert!(keys.iter().any(|k| k == "disks"), "{keys:?}");
    assert!(keys.iter().any(|k| k == LIFE_KEY), "{keys:?}");
}
