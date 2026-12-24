use std::path::PathBuf;

use azworkspace_core::{installs::ProgramRecord, limits::Limits, runs::RunState};

use super::*;
use crate::{
    ws::{Field, Services},
    ws_actions::Act,
    ws_ci::CiAct,
    ws_e2e::press,
    ws_nav::View,
    ws_servers::ServerTab,
};

fn act(ws: &mut Ws, act: CiServerAct) {
    press(ws, Act::Ci(CiAct::Server(act)));
}

#[test]
fn an_address_is_a_repository_and_only_plain_letters_get_into_a_script() {
    for address in ["https://github.com/Acme/Shop", "github.com/acme/shop.git", "git@github.com:acme/shop.git", " https://github.com/acme/shop/ "] {
        let read = Repository::read(address).unwrap_or_else(|words| panic!("{address}: {words:?}"));
        assert_eq!((read.name(), read.host()), ("github.com/acme/shop", "github.com"), "{address}");
        assert_eq!((read.https().as_str(), read.ssh().as_str(), read.folder().as_str()), ("https://github.com/acme/shop.git", "git@github.com:acme/shop.git", "github.com-acme-shop"));
    }
    for wrong in ["", "shop", "github.com/shop", "https://github.com/a/$(id)", "https://github.com/a/b c", "https://github.com/../b", "github.com/-a/b", "https://github.com/a/b'"] {
        assert!(Repository::read(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_repository_is_fetched_allowed_and_its_runs_open() {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::sample(), Limits::default(), Services::sample(), None);
    let server = ws.workspace.servers[0].id.clone();
    ws.workspace.server_mut(&server).expect("it is there").programs = vec![ProgramRecord { program: Program::Azci, name: "ci".to_string(), version: "azci 0.1.0".to_string(), at: 1 }];
    ws.show_server(&server, ServerTab::State);
    act(&mut ws, CiServerAct::Find);
    assert!(matches!(ws.ci_server.on(&server), Work::Failed(_)), "no address was typed");
    ws.keep_draft(&Field::CiRepository, "https://github.com/acme/shop");
    act(&mut ws, CiServerAct::Find);
    let Work::Found(found) = ws.ci_server.on(&server) else { panic!("{:?}", ws.ci_server) };
    assert_eq!((found.repository.name(), found.proposal.new.len()), ("github.com/acme/shop", 1));
    assert_eq!(ws.ci_server.on("another"), &Work::Nothing);
    act(&mut ws, CiServerAct::Start);
    assert!(matches!(ws.ci_server.on(&server), Work::Started(_)));
    assert_eq!((ws.view(), ws.runs_ui.at.as_ref()), (View::Runs, Some(&server)));
    assert!(ws.runs_ui.seen.runs.iter().any(|run| run.state == RunState::Running), "the runs of the server are shown");
}
