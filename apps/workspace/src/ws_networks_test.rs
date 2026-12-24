//! The networks screen on its own: no window, only the model, the facts of a stand-in world and the commands it answers with.

use azworkspace_core::networks_sample::sample_world;

use super::*;
use crate::screen::Stage;

fn world() -> (Workspace, Stage) {
    let (model, _machines) = sample_world();
    (model, Stage::new("anna@example.org"))
}

fn network(model: &Workspace, name: &str) -> String {
    model.networks_of_kind(NetworkKind::Pages).iter().find(|n| n.name == name).map(|n| n.id.clone()).expect("a network")
}

/// What the commands are, in the order they came.
fn shape(cmds: &[Cmd]) -> Vec<&'static str> {
    cmds.iter()
        .map(|cmd| match cmd {
            Cmd::Open(_) => "open",
            Cmd::Close => "close",
            Cmd::Notice(None) => "quiet",
            Cmd::Notice(Some(_)) => "notice",
            Cmd::Save => "save",
            Cmd::Copy(_) | Cmd::CopySecret(_) => "copy",
            Cmd::Log(..) => "log",
            Cmd::Notify(_) => "notify",
            Cmd::Unfocus => "unfocus",
            Cmd::Out(Out::Sync(..)) => "sync",
        })
        .collect()
}

fn said(cmds: &[Cmd]) -> Option<&str> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words.key.as_str()),
        _ => None,
    })
}

#[test]
fn a_person_who_may_not_change_the_networks_gets_words_and_no_sheet() {
    let (mut model, mut stage) = world();
    stage.actor = "ben@example.org".to_string();
    let mut st = NetworksUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Sheet(NetworkSheet::New { kind: NetworkKind::Pages }));
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-networks-not-allowed"));
}

#[test]
fn a_sheet_opens_with_an_empty_form_and_the_cursor_nowhere() {
    let (mut model, stage) = world();
    let mut st = NetworksUi::default();
    st.drafts.name = "left over".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Sheet(NetworkSheet::New { kind: NetworkKind::Pages }));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "open"]);
    assert!(st.drafts.name.is_empty());
}

#[test]
fn a_network_is_made_saved_and_its_machines_asked_to_match() {
    let (mut model, stage) = world();
    let mut st = NetworksUi::default();
    st.drafts.name = "eu-west".to_string();
    let before = model.networks_of_kind(NetworkKind::Pages).len();
    let sheet = NetworkSheet::New { kind: NetworkKind::Pages };
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), NetworksAct::Enter);
    assert_eq!(shape(&cmds), ["quiet", "save", "sync", "close"]);
    assert_eq!(model.networks_of_kind(NetworkKind::Pages).len(), before + 1);
    let made = network(&model, "eu-west");
    assert_eq!(st.open.as_deref(), Some(made.as_str()));
    assert!(matches!(&cmds[2], Cmd::Out(Out::Sync(id, MemberChange::Made)) if *id == made));
    assert!(st.drafts.name.is_empty());
}

#[test]
fn on_a_phone_the_made_network_is_a_sheet() {
    let (mut model, mut stage) = world();
    stage.phone = true;
    let mut st = NetworksUi::default();
    st.drafts.name = "eu-west".to_string();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Create(NetworkKind::Pages));
    assert_eq!(shape(&cmds), ["quiet", "save", "sync", "open"]);
    let made = network(&model, "eu-west");
    assert!(matches!(cmds.last(), Some(Cmd::Open(NetworkSheet::Network { id })) if *id == made));
}

#[test]
fn a_name_the_model_refuses_says_why_and_changes_nothing() {
    let (mut model, stage) = world();
    let mut st = NetworksUi::default();
    st.drafts.name = "-bad name".to_string();
    let before = model.networks_of_kind(NetworkKind::Pages).len();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Create(NetworkKind::Pages));
    assert_eq!(shape(&cmds), ["notice"]);
    assert!(said(&cmds).is_some());
    assert_eq!(model.networks_of_kind(NetworkKind::Pages).len(), before);
    assert_eq!(st.drafts.name, "-bad name", "the form keeps what was typed");
}

#[test]
fn a_server_joins_a_network_and_the_sheet_goes_back_on_a_phone_only() {
    let (mut model, mut stage) = world();
    let (main, edge) = (network(&model, "main"), network(&model, "edge"));
    let third = model.network(&edge).expect("edge").members[0].clone();
    let sheet = NetworkSheet::AddServer { id: main.clone() };
    let mut st = NetworksUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), NetworksAct::Member { id: main.clone(), server: third.clone(), on: true });
    assert_eq!(shape(&cmds), ["quiet", "save", "sync", "close"]);
    assert!(model.network(&main).expect("main").members.contains(&third));
    stage.phone = true;
    let cmds = update(&mut st, &mut model, &stage.facts(), Some(&sheet), NetworksAct::Member { id: main.clone(), server: third.clone(), on: false });
    assert_eq!(shape(&cmds), ["quiet", "save", "sync", "open"]);
    assert!(matches!(cmds.last(), Some(Cmd::Open(NetworkSheet::Network { id })) if *id == main));
    assert!(!model.network(&main).expect("main").members.contains(&third));
}

#[test]
fn back_goes_to_the_network_on_a_phone_and_closes_on_a_desktop() {
    let (mut model, mut stage) = world();
    let mut st = NetworksUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Back(Some("n1".to_string())));
    assert_eq!(shape(&cmds), ["close"]);
    stage.phone = true;
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Back(Some("n1".to_string())));
    assert!(matches!(cmds.as_slice(), [Cmd::Open(NetworkSheet::Network { id })] if id == "n1"));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Back(None));
    assert_eq!(shape(&cmds), ["close"]);
}

#[test]
fn opening_a_network_opens_a_sheet_on_a_phone_only() {
    let (mut model, mut stage) = world();
    let mut st = NetworksUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Open("n1".to_string()));
    assert!(cmds.is_empty());
    assert_eq!(st.open.as_deref(), Some("n1"));
    stage.phone = true;
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::Open("n2".to_string()));
    assert_eq!(shape(&cmds), ["open"]);
}

#[test]
fn the_open_network_is_the_one_chosen_while_it_is_of_the_kind_else_the_first() {
    let (model, _) = world();
    let (main, edge) = (network(&model, "main"), network(&model, "edge"));
    let mut st = NetworksUi::default();
    assert_eq!(open_network(&st, &model, NetworkKind::Pages), Some(main.clone()));
    st.open = Some(edge.clone());
    assert_eq!(open_network(&st, &model, NetworkKind::Pages), Some(edge.clone()));
    assert_ne!(open_network(&st, &model, NetworkKind::Runners), Some(edge), "a network of another kind is not shown");
    st.open = Some("gone".to_string());
    assert_eq!(open_network(&st, &model, NetworkKind::Pages), Some(main));
}

#[test]
fn a_page_is_served_by_a_network_and_the_notice_says_what_the_machines_keep_serving() {
    let (mut model, stage) = world();
    let edge = network(&model, "edge");
    let docs = model.pages.list.iter().find(|p| p.name == "Documentation").map(|p| p.id.clone()).expect("the page");
    let mut st = NetworksUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::PageNetwork { page: docs.clone(), network: edge.clone(), on: true });
    assert_eq!(shape(&cmds), ["save", "notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-pages-network-added"));
    let cmds = update(&mut st, &mut model, &stage.facts(), None, NetworksAct::PageNetwork { page: docs, network: edge, on: false });
    assert_eq!(said(&cmds), Some("azworkspace-pages-network-removed"));
}

#[test]
fn every_sheet_has_a_name_for_the_state_op() {
    assert_eq!(name(&NetworkSheet::Network { id: "n".into() }), "network");
    assert_eq!(name(&NetworkSheet::New { kind: NetworkKind::Pages }), "network-new");
    assert_eq!(name(&NetworkSheet::AddServer { id: "n".into() }), "network-add-server");
    assert_eq!(name(&NetworkSheet::RemoveServer { id: "n".into(), server: "s".into() }), "network-remove-server");
}
