//! The screen of the databases on the servers of the owner, with the invented servers.

use super::*;
use crate::{
    ws::{Sheet, Ws},
    ws_e2e_owndb::{act, fresh, site, start},
};

fn window(has: bool, failing: &'static str) -> Ws {
    let mut ws = fresh();
    start(&mut ws, has, failing);
    ws
}

fn ask_of(ws: &Ws) -> Ask {
    Ask { site: site(ws), server: "vps1".to_string(), network: Some("main".to_string()) }
}

fn open(ws: &Ws) -> Option<OwnDbSheet> {
    if let Sheet::OwnDb(sheet) = &ws.sheet { Some(sheet.clone()) } else { None }
}

#[test]
fn a_set_up_shows_everything_it_changes_before_it_changes_anything() {
    let mut ws = window(false, "");
    assert!(ws.owndb_ui.rows().is_empty() && ws.owndb_ui.looked.is_some());
    act(&mut ws, OwnDbAct::New);
    let site = site(&ws);
    act(&mut ws, OwnDbAct::Site(site.clone()));
    assert_eq!(ws.owndb_ui.place.as_ref().unwrap().servers, ["vps1", "vps2"]);
    // Without a plan that was seen nothing starts.
    act(&mut ws, OwnDbAct::SetUp);
    assert!(ws.owndb_ui.run.is_none());
    act(&mut ws, OwnDbAct::Plan);
    assert_eq!(open(&ws), Some(OwnDbSheet::Plan));
    let plan = ws.owndb_ui.plan.clone().unwrap();
    assert!(plan.items.iter().any(|item| item.name == "mariadb-server") && plan.notes.contains(&azproxy::database::look::Note::Empty));
    act(&mut ws, OwnDbAct::SetUp);
    let run = ws.owndb_ui.run.clone().unwrap();
    assert!(matches!(&run.ended, Some(Ok(End::Done(done))) if done.servers == ["vps1", "vps2"]));
    assert_eq!(run.step.unwrap().word, "check");
    assert_eq!(ws.owndb_ui.rows().len(), 1, "the list was asked again");
}

#[test]
fn a_set_up_that_stops_says_why_and_offers_the_same_again() {
    let mut ws = window(false, "set-up");
    act(&mut ws, OwnDbAct::New);
    let site = site(&ws);
    act(&mut ws, OwnDbAct::Site(site));
    act(&mut ws, OwnDbAct::Plan);
    act(&mut ws, OwnDbAct::SetUp);
    let run = ws.owndb_ui.run.clone().unwrap();
    assert_eq!((run.step.unwrap().word, run.again), ("packages", Some(OwnDbAct::SetUp)));
    assert!(matches!(run.ended, Some(Err(words)) if words.key == "azworkspace-owndb-disk"));
}

#[test]
fn a_removal_needs_the_name_of_the_page() {
    let mut ws = window(true, "");
    let ask = ask_of(&ws);
    act(&mut ws, OwnDbAct::Remove(ask.clone()));
    act(&mut ws, OwnDbAct::RemoveNow);
    assert_eq!(open(&ws), Some(OwnDbSheet::Remove(ask.clone())), "the first question alone removes nothing");
    act(&mut ws, OwnDbAct::Sure);
    for typed in ["", "yes", "other.example.org"] {
        ws.owndb_ui.typed = typed.to_string();
        act(&mut ws, OwnDbAct::RemoveNow);
        assert_eq!((open(&ws), ws.owndb_ui.rows().len()), (Some(OwnDbSheet::RemoveSure(ask.clone())), 1), "{typed:?}");
    }
    ws.owndb_ui.typed = format!(" {} ", ask.site.to_uppercase());
    act(&mut ws, OwnDbAct::RemoveNow);
    assert!(ws.owndb_ui.rows().is_empty());
    assert!(matches!(&ws.owndb_ui.run.as_ref().unwrap().ended, Some(Ok(End::Done(done))) if done.kept.is_some()));
}

#[test]
fn a_restore_can_be_taken_back() {
    let mut ws = window(true, "");
    let ask = ask_of(&ws);
    act(&mut ws, OwnDbAct::Backups(ask.clone()));
    let from = ws.owndb_ui.backups.clone().unwrap().own[1].name.clone();
    let before = ws.owndb_ui.rows()[0].2.database.clone();
    act(&mut ws, OwnDbAct::Restore { ask: ask.clone(), from, copy: false });
    assert_eq!(ws.owndb_ui.rows()[0].2.before.as_deref(), Some(before.as_str()));
    act(&mut ws, OwnDbAct::GoBack(ask));
    assert_eq!(ws.owndb_ui.rows()[0].2.database, before);
}

/// "Try again" after a restore that missed a server connects that server; it does not restore a second time.
#[test]
fn a_server_that_missed_a_restore_is_connected_and_nothing_is_restored_again() {
    let mut ws = window(true, "");
    let ask = ask_of(&ws);
    for act_of in [OwnDbAct::Restore { ask: ask.clone(), from: "2026-12-20T023000Z.sql.gz".to_string(), copy: false }, OwnDbAct::GoBack(ask.clone())] {
        act(&mut ws, act_of);
        assert_eq!(ws.owndb_ui.run.as_ref().unwrap().again, Some(OwnDbAct::Connect(ask.clone())));
    }
}

#[test]
fn a_call_that_runs_keeps_others_away_and_comes_back_when_its_sheet_was_closed() {
    let mut ws = window(true, "");
    let ask = ask_of(&ws);
    ws.owndb_ui.run = Some(Run { head: "azworkspace-owndb-head-restore", name: ask.site.clone(), step: None, ended: None, again: None });
    act(&mut ws, OwnDbAct::BackUp(ask.clone()));
    assert_eq!(ws.notice.as_ref().unwrap().key, "azworkspace-owndb-busy");
    ws.close_sheet();
    assert!(ws.owndb_ui.run.is_some(), "a call that runs is not forgotten");
    let _next = crate::ws_host_owndb::apply(&mut ws, Answer::Ended(Ok(End::Done(Done::default())), 7));
    assert_eq!(open(&ws), Some(OwnDbSheet::Run));
    ws.close_sheet();
    assert!(ws.owndb_ui.run.is_none());
}

#[test]
fn an_answer_about_another_page_is_dropped() {
    let mut ws = window(false, "");
    act(&mut ws, OwnDbAct::New);
    ws.owndb_ui.site = "b.example.org".to_string();
    ws.owndb_ui.place = None;
    let _next = crate::ws_host_owndb::apply(&mut ws, Answer::Place("a.example.org".to_string(), Ok(Place::default())));
    assert!(ws.owndb_ui.place.is_none());
}

#[test]
fn the_servers_are_asked_once_by_themselves_and_only_on_the_page() {
    let mut ws = window(false, "");
    let stage = crate::screen::Stage::new("");
    let f = stage.facts();
    let fresh = OwnDbUi::default();
    assert!(due(&fresh, &ws.workspace, &f));
    assert!(!due(&fresh, &ws.workspace, &Facts { shown: false, ..f }) && !due(&fresh, &ws.workspace, &Facts { calm: false, ..f }) && !due(&fresh, &ws.workspace, &Facts { running: 1, ..f }));
    assert!(!due(&OwnDbUi { looking: true, ..OwnDbUi::default() }, &ws.workspace, &f));
    assert!(!due(&ws.owndb_ui, &ws.workspace, &f), "they were asked");
    // A company with no server of its own has nothing to ask and no such part.
    ws.workspace.servers.iter_mut().for_each(|server| server.programs.clear());
    assert!(!due(&fresh, &ws.workspace, &f));
}

#[test]
fn every_scene_is_in_the_list_of_the_scenes() {
    for name in crate::ws_e2e_owndb::SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name}");
    }
}
