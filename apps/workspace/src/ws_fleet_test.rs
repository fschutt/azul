//! The updates of the servers with the stand-in of the core crate, without a window.

use std::sync::Arc;

use azworkspace_core::{fleet::Standing, fleet_fake::{FakeFleet, NEWEST, OLD}};

use super::*;
use crate::screen::Stage;

/// A machine whose id is its name, as the sample has them.
fn named(id: &str) -> crate::ws_mesh::Named {
    crate::ws_mesh::Named { id: id.to_string(), name: id.to_string() }
}

/// A workspace that imported the folder with the two servers of the network `mesh`, and the stand-in `fleet`.
fn imported(fleet: FakeFleet) -> (Stage, Workspace, FleetUi, Arc<FakeFleet>) {
    let fleet = Arc::new(fleet);
    let mut stage = Stage::new("account:me");
    stage.backends.fleet = fleet.clone();
    let (mut model, mut st) = (Workspace::made_by("me"), FleetUi::default());
    let cmds = press(&stage, &mut st, &mut model, FleetAct::Import("/old/home".to_string()));
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Open(FleetSheet::Keys { files }) if files.len() == 2)));
    (stage, model, st, fleet)
}

/// Presses a button and lets the work it starts run, with everything that follows from it.
fn press(stage: &Stage, st: &mut FleetUi, model: &mut Workspace, act: FleetAct) -> Vec<Cmd> {
    let mut cmds = update(st, model, &stage.facts(), &[], None, act);
    let mut all = Vec::new();
    while !cmds.is_empty() {
        let mut next = Vec::new();
        for cmd in cmds {
            if let Cmd::Out(Out::Job { job, .. }) = cmd {
                let mut said = Vec::new();
                let answer = run(job, &mut |answer| said.push(answer));
                for answer in said {
                    assert!(matches!(answer, Answer::Step { .. }));
                    assert!(apply(st, model, &stage.facts(), answer).is_empty());
                }
                next.extend(apply(st, model, &stage.facts(), answer));
            } else {
                all.push(cmd);
            }
        }
        cmds = next;
    }
    // a look is stamped with the clock of the computer, and the stage has a time of its own
    if st.looked_at != 0 {
        st.looked_at = Stage::NOW;
    }
    all
}

fn said(cmds: &[Cmd]) -> Option<&str> {
    cmds.iter().rev().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words.key.as_str()),
        _ => None,
    })
}

fn mesh(model: &Workspace) -> Id {
    model.networks_of_kind(NetworkKind::Pages)[0].id.clone()
}

#[test]
fn an_import_shows_both_servers_out_of_date_at_once() {
    let (_, model, st, _) = imported(FakeFleet::new());
    let count = tally(&st, &model, &mesh(&model));
    assert_eq!(count, Tally { all: 2, outdated: 2, silent: 0, kept: 0 });
    assert_eq!(st.release().map(|newest| newest.version.as_str()), Some(NEWEST));
    let seen = st.seen["vps1"].as_ref().unwrap();
    assert_eq!((seen.nodes[0].version.as_str(), seen.nodes[0].standing), (OLD, Standing::Outdated));
    assert_eq!(lines(&st, &model).len(), 1);
}

#[test]
fn update_all_brings_the_network_to_the_release_and_a_rollback_takes_it_back() {
    let (stage, mut model, mut st, fleet) = imported(FakeFleet::new());
    let cmds = press(&stage, &mut st, &mut model, FleetAct::Update(None));
    assert_eq!(said(&cmds), Some("azworkspace-fleet-done"));
    let id = mesh(&model);
    assert_eq!(tally(&st, &model, &id), Tally { all: 2, outdated: 0, silent: 0, kept: 2 });
    assert!(lines(&st, &model).is_empty() && !st.running());
    let cmds = press(&stage, &mut st, &mut model, FleetAct::Back(id.clone()));
    assert_eq!(said(&cmds), Some("azworkspace-fleet-back-done"));
    assert_eq!(tally(&st, &model, &id).outdated, 2);
    assert_eq!(fleet.calls(), ["import /old/home", "update vps1 vps2", "back vps1 vps2"]);
}

#[test]
fn a_failure_on_the_second_server_leaves_the_version_of_before_everywhere_and_holds_the_release() {
    let (stage, mut model, mut st, _) = imported(FakeFleet::new().breaking("vps2"));
    let id = mesh(&model);
    press(&stage, &mut st, &mut model, FleetAct::Auto { network: id.clone(), on: true });
    let cmds = press(&stage, &mut st, &mut model, FleetAct::Update(Some(id.clone())));
    assert_eq!(said(&cmds), Some("azworkspace-fleet-stopped"));
    let run = st.run.clone().unwrap();
    assert_eq!(run.steps["vps1"], Step::TakenBack);
    assert!(matches!(run.steps["vps2"], Step::RolledBack(_)));
    assert_eq!(tally(&st, &model, &id).outdated, 2);
    // the switch is on, and the release that failed is not tried again by itself
    assert_eq!(due(&st, &model, &stage.facts()), None);
}

#[test]
fn a_network_with_the_switch_on_updates_by_itself_and_one_without_does_not() {
    let (stage, mut model, mut st, _) = imported(FakeFleet::new());
    let id = mesh(&model);
    assert_eq!(due(&st, &model, &stage.facts()), None);
    press(&stage, &mut st, &mut model, FleetAct::Auto { network: id.clone(), on: true });
    assert_eq!(due(&st, &model, &stage.facts()), Some(FleetAct::Update(Some(id))));
    st.looked_at = 0;
    assert_eq!(due(&st, &model, &stage.facts()), Some(FleetAct::Look), "the hour is over");
}

#[test]
fn a_release_that_needs_a_newer_app_is_never_rolled_out() {
    let (stage, mut model, mut st, fleet) = imported(FakeFleet::new().needing_newer());
    let id = mesh(&model);
    press(&stage, &mut st, &mut model, FleetAct::Auto { network: id.clone(), on: true });
    assert_eq!(due(&st, &model, &stage.facts()), None);
    let cmds = press(&stage, &mut st, &mut model, FleetAct::Update(None));
    assert_eq!(said(&cmds), Some("azworkspace-fleet-needs-newer"));
    assert_eq!(st.newer_app(), Some("9.0.0"));
    assert_eq!(fleet.calls(), ["import /old/home"]);
}

#[test]
fn without_a_release_nothing_is_called_current_or_old() {
    let (_, model, st, _) = imported(FakeFleet::new().without_release());
    assert_eq!(st.newest.as_ref().unwrap().as_ref().unwrap_err().key, "azworkspace-fleet-no-release");
    assert_eq!(tally(&st, &model, &mesh(&model)).outdated, 0);
}

#[test]
fn the_machines_of_azci_follow_one_after_the_other_and_stop_at_a_failure() {
    let mut st = FleetUi { machines: vec![named("b"), named("c")], ..FleetUi::default() };
    assert!(matches!(machine_done(&mut st, true), Some(Cmd::Out(Out::Machine(machine))) if machine.id == "b"));
    assert!(machine_done(&mut st, false).is_none());
    assert!(st.machines.is_empty());
}

/// A server that was found by itself has no signed list that says its network: it is shown and updated all the same.
#[test]
fn a_server_in_no_network_is_shown_updated_and_taken_back() {
    let (stage, mut model, mut st, fleet) = imported(FakeFleet::new());
    let network = mesh(&model);
    model.networks.list.clear();
    assert!(model.network(&network).is_none());
    assert_eq!((groups(&model), proxies_of(&model, ALONE)), (vec![ALONE.to_string()], vec!["vps1".to_string(), "vps2".to_string()]));
    let line = lines(&st, &model);
    assert_eq!((line.len(), line[0].source.as_str()), (1, "vps1, vps2"));
    press(&stage, &mut st, &mut model, FleetAct::Update(None));
    assert!(lines(&st, &model).is_empty() && fleet.calls().contains(&"update vps1 vps2".to_string()));
    press(&stage, &mut st, &mut model, FleetAct::Back(ALONE.to_string()));
    assert_eq!(lines(&st, &model).len(), 1);
}

/// Findings 4, 6 and 10 of the review of 22 December: the sentence at the end is true for every server it speaks of.
#[test]
fn the_sentence_at_the_end_says_no_more_than_is_known() {
    let words = |back: bool, steps: &[(&str, Step)]| end_words("mesh", back, &steps.iter().map(|(name, step)| ((*name).to_string(), step.clone())).collect::<Vec<_>>()).key;
    let why = || Words::new("azworkspace-fleet-why-other");
    let unknown = || Step::Unknown("lost".to_string());
    assert_eq!(words(false, &[("a", Step::TakenBack), ("b", unknown())]), "azworkspace-fleet-not-known");
    assert_eq!(words(false, &[("a", Step::Broken(why())), ("b", Step::RolledBack(why()))]), "azworkspace-fleet-broken");
    assert_eq!(words(false, &[("a", Step::TakenBack), ("b", Step::Failed(String::new()))]), "azworkspace-fleet-stopped");
    assert_eq!(words(false, &[("a", Step::Updated), ("b", Step::NoProgram)]), "azworkspace-fleet-no-program");
    assert_eq!(words(false, &[("a", Step::Updated), ("b", Step::Current)]), "azworkspace-fleet-done");
    assert_eq!(words(true, &[("a", Step::TakenBack), ("b", Step::Failed("it keeps nothing".to_string()))]), "azworkspace-fleet-back-failed");
    assert_eq!(words(true, &[("a", unknown())]), "azworkspace-fleet-not-known");
    assert_eq!(words(true, &[("a", Step::TakenBack)]), "azworkspace-fleet-back-done");
}

/// The owner's servers served two sites, and Pages said "No website yet".
#[test]
fn a_site_that_is_no_page_of_the_list_is_named_with_its_servers() {
    let (_, mut model, st, _) = imported(FakeFleet::new());
    let both = vec!["vps1".to_string(), "vps2".to_string()];
    assert_eq!(sites_beside(&st, &model), [("shop.example.net".to_string(), both.clone()), ("wp.example.org".to_string(), both.clone())]);
    let stage = Stage::new("account:me");
    let f = stage.facts();
    let c = PagesCtx { actor: f.actor, today: f.today, limits: f.limits };
    let id = model.add_page(&c, "Blog", "blog.sdt", azworkspace_core::pages::PageMode::Proxy).expect("a page").id;
    model.set_page_address(&c, &id, "WP.example.org").expect("an address");
    assert_eq!(sites_beside(&st, &model), [("shop.example.net".to_string(), both)], "its address is a page's now");
}

#[test]
fn a_server_without_the_app_runner_gets_it_and_runs_apps_from_then_on() {
    let (stage, mut model, mut st, fleet) = imported(FakeFleet::up_to_date());
    let runs = |st: &FleetUi| ["vps1", "vps2"].map(|proxy| st.seen[proxy].as_ref().unwrap().runs_apps());
    assert_eq!(runs(&st), [true, false]);
    let network = mesh(&model);
    let act = FleetAct::Runner { network: network.clone(), proxy: "vps2".to_string() };
    // While it runs the row says so, and no update can begin.
    let cmds = update(&mut st, &mut model, &stage.facts(), &[], None, act.clone());
    assert!(st.running() && cmds.iter().any(|cmd| matches!(cmd, Cmd::Out(Out::Job { job, .. }) if job.changes())));
    assert!(update(&mut st, &mut model, &stage.facts(), &[], None, FleetAct::Update(None)).is_empty());
    st.run = None;
    let cmds = press(&stage, &mut st, &mut model, act);
    assert_eq!((said(&cmds), runs(&st), st.running()), (Some("azworkspace-fleet-runner-done"), [true, true], false));
    assert!(fleet.calls().contains(&"runner vps2".to_string()));
}

/// "Try again" for a change that no server had.
#[test]
fn a_list_that_nobody_could_be_asked_for_is_said_and_sent_again() {
    let (stage, mut model, mut st, fleet) = imported(FakeFleet::up_to_date());
    let network = mesh(&model);
    let answer = Answer::Listed { network: "mesh".to_string(), result: Err(FleetError::NobodyAnswers), seen: Vec::new(), at: Stage::NOW };
    let cmds = apply(&mut st, &mut model, &stage.facts(), answer);
    assert_eq!((said(&cmds), model.network(&network).unwrap().sent), (Some("azworkspace-networks-unsent-silent"), Sent::NotYet(NotYet::Silent)));
    let cmds = press(&stage, &mut st, &mut model, FleetAct::Publish(network.clone()));
    assert_eq!((said(&cmds), model.network(&network).unwrap().sent), (Some("azworkspace-fleet-list-done"), Sent::Yes));
    assert!(fleet.calls().contains(&"list mesh".to_string()));
}

#[test]
fn a_release_without_an_engine_says_so_and_changes_nothing() {
    let (stage, mut model, mut st, _) = imported(FakeFleet::up_to_date().without_engine());
    let network = mesh(&model);
    let cmds = press(&stage, &mut st, &mut model, FleetAct::Runner { network, proxy: "vps2".to_string() });
    assert_eq!((said(&cmds), st.running()), (Some("azworkspace-fleet-runner-none"), false));
    assert!(!st.seen["vps2"].as_ref().unwrap().runs_apps());
}
