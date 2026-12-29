//! The Runners pages inside the window: the buttons are pressed through the host, the workers are run in place against the stand-in mesh,
//! and the answers are read in the window and on the pages.

use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    groups::day_of,
    limits::Limits,
    mesh::MeshBackend,
    mesh_fake::FakeMesh,
    runner_rules::{Follows, Hardware, Native, Rules, RunnerList, Stop},
    runners_sample::sample_with_runners,
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_actions::Act,
    ws_e2e::press,
    ws_mesh::{Draft, MeshAct},
    ws_nav::{Section, View},
};

const NOW: u64 = 1_800_000_000;
const BUILD: &str = "build-server";

/// A window on `view` of the Runners section, on the sample with runners, after a look at `mesh`.
fn manager(view: View, mesh: FakeMesh) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(NOW));
    ws.open_view(Section::Runners, view);
    ws.services.backends.mesh = std::sync::Arc::new(mesh);
    press(&mut ws, Act::Mesh(MeshAct::Check));
    m.ws = ws;
    m
}

/// The sample mesh with its settings changed.
fn mesh_with(to: impl FnOnce(&mut RunnerList)) -> FakeMesh {
    let mesh = FakeMesh::sample(NOW);
    let mut rules = mesh.rules().expect("asked").expect("a network");
    to(&mut rules);
    mesh.with_rules(rules)
}

/// The same with the card of the build server open, and "Advanced" too.
fn advanced(mesh: FakeMesh) -> Manager {
    let mut m = manager(View::Runners, mesh);
    go(&mut m, RunnersAct::OpenRunner(BUILD.to_string()));
    go(&mut m, RunnersAct::Advanced);
    m
}

/// The rules of the build server changed to `rules`, not saved.
fn draft_of(m: &Manager, rules: Rules) -> Box<Draft> {
    Box::new(Draft { id: BUILD.to_string(), was: rules_of(&m.ws, BUILD), rules })
}

fn change(m: &mut Manager, rules: Rules) {
    let draft = draft_of(m, rules);
    go(m, RunnersAct::Draft(draft));
}

fn go(m: &mut Manager, act: RunnersAct) {
    press(&mut m.ws, Act::Runners(act));
}

fn app() -> RefAny {
    RefAny::new(())
}

fn said_on(dom: &Dom) -> String {
    fn texts(dom: &Dom, out: &mut Vec<String>) {
        if let Some(text) = dom.root.node_type.get_text().into_option() {
            out.push(text.as_str().to_string());
        }
        dom.children.as_slice().iter().for_each(|child| texts(child, out));
    }
    let mut out = Vec::new();
    texts(dom, &mut out);
    out.join(" | ")
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn rules_of(ws: &Ws, id: &str) -> Rules {
    ws.mesh_ui.rules.as_ref().and_then(|list| list.get(id)).map(|r| r.rules.clone()).expect("a runner")
}

fn assert_ids(dom: &Dom, there: &[&str], not_there: &[&str]) {
    for id in there {
        assert!(has_id(dom, id), "{id} is there");
    }
    for id in not_there {
        assert!(!has_id(dom, id), "{id} is not there");
    }
}

// ---- the card of a runner ----

#[test]
fn a_runner_opens_with_its_state_and_everything_else_under_advanced() {
    let _words = crate::l10n::in_english();
    let mut m = manager(View::Runners, FakeMesh::sample(NOW));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-page-runners", "workspace-runner-add", "workspace-mesh-open-1", "workspace-runner-row-2"], &["workspace-runner-detail", "workspace-mesh-open-0", "workspace-runners-empty"]);
    go(&mut m, RunnersAct::OpenRunner(BUILD.to_string()));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-runner-detail", "workspace-runner-state", "workspace-runner-follows", "workspace-runner-advanced"], &["workspace-runner-builds", "workspace-runner-save"]);
    let said = said_on(&dom);
    assert!(said.contains("Settings version 4 since") && said.contains("2 changed"), "{said}");
    go(&mut m, RunnersAct::Advanced);
    assert_ids(
        &page(&m, &app()),
        &["workspace-runner-builds", "workspace-runner-tests", "workspace-runner-heavy", "workspace-runner-compute", "workspace-runner-secret-0", "workspace-runner-senders-every", "workspace-runner-defaults", "workspace-runner-save"],
        &["workspace-runner-compute-idle", "workspace-runner-sender-0", "workspace-runner-not-allowed"],
    );
}

#[test]
fn a_runner_with_the_defaults_says_nothing_of_changes() {
    let _words = crate::l10n::in_english();
    let mut m = manager(View::Runners, mesh_with(|list| list.list.iter_mut().for_each(|r| r.rules = Rules::default())));
    go(&mut m, RunnersAct::OpenRunner(BUILD.to_string()));
    assert_ids(&page(&m, &app()), &["workspace-runner-advanced"], &["workspace-runner-advanced-changed"]);
}

#[test]
fn a_change_is_signed_by_save_and_the_card_shows_what_the_runner_follows_then() {
    let _words = crate::l10n::in_english();
    let mut m = advanced(FakeMesh::sample(NOW));
    let to = Rules { builds: false, ..rules_of(&m.ws, BUILD) };
    change(&mut m, to.clone());
    assert!(rules_of(&m.ws, BUILD).builds, "a switch alone changes no runner");
    assert!(said_on(&page(&m, &app())).contains("3 changed"));
    go(&mut m, RunnersAct::SaveRules);
    assert_eq!(notice(&m.ws), Some("azworkspace-runner-saved"));
    assert_eq!(rules_of(&m.ws, BUILD), to);
    assert!(said_on(&page(&m, &app())).contains("Settings version 5 since"));
    // back to the defaults
    change(&mut m, Rules::default());
    go(&mut m, RunnersAct::SaveRules);
    assert_eq!(rules_of(&m.ws, BUILD).changed(), 0);
}

#[test]
fn a_machine_that_is_not_reached_is_older_or_takes_nothing_says_so() {
    let _words = crate::l10n::in_english();
    for (follows, words) in [
        (Follows::Silent, "Not reachable"),
        (Follows::Version { version: 3, since: NOW }, "(version 4 has not arrived yet)"),
        (Follows::Stopped(Stop::Damaged), "Takes no runs: its settings are damaged"),
        (Follows::Version { version: 4, since: 0 }, "Settings version 4"),
    ] {
        let mut m = manager(View::Runners, mesh_with(|list| list.list.iter_mut().filter(|r| r.id == BUILD).for_each(|r| r.follows = follows.clone())));
        go(&mut m, RunnersAct::OpenRunner(BUILD.to_string()));
        let said = said_on(&page(&m, &app()));
        assert!(said.contains(words), "{words}: {said}");
    }
}

#[test]
fn a_computer_without_the_key_of_the_network_and_a_member_see_the_switches_and_the_reason() {
    let _words = crate::l10n::in_english();
    let mut m = advanced(mesh_with(|list| list.may_sign = false));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-runner-not-allowed", "workspace-runner-builds"], &[]);
    assert!(said_on(&dom).contains("Only the computer that created the network"));
    change(&mut m, Rules::default());
    go(&mut m, RunnersAct::SaveRules);
    assert_eq!(notice(&m.ws), Some("azworkspace-runner-no-owner-key"));
    assert_eq!(rules_of(&m.ws, BUILD).changed(), 2, "nothing was saved");

    let mut m = advanced(FakeMesh::sample(NOW));
    m.ws.groups_ui.actor = Some("clara@example.org".to_string());
    assert!(!m.ws.may_change_runners());
    assert!(said_on(&page(&m, &app())).contains("Only admins and owners"));
    // neither the button nor the call behind it
    change(&mut m, Rules::default());
    assert!(m.ws.runners_ui.draft.is_none());
    for act in [MeshAct::SaveRules(draft_of(&m, Rules::default())), MeshAct::SetAgent(BUILD.to_string(), true)] {
        press(&mut m.ws, Act::Mesh(act));
        assert_eq!(notice(&m.ws), Some("azworkspace-runners-not-allowed"));
    }
    assert_eq!(rules_of(&m.ws, BUILD).changed(), 2);
}

#[test]
fn compute_is_off_where_the_hardware_has_none_and_the_card_says_why() {
    let _words = crate::l10n::in_english();
    let m = advanced(FakeMesh::sample(NOW));
    assert!(said_on(&page(&m, &app())).contains("no active AMD SEV-SNP"));
    let on = Rules { compute: true, ..Rules::default() };
    let m = advanced(mesh_with(|list| {
        for runner in &mut list.list {
            runner.compute = Hardware::Possible;
            runner.rules = on.clone();
        }
    }));
    assert_ids(&page(&m, &app()), &["workspace-runner-compute-idle"], &["workspace-runner-compute-why"]);
}

#[test]
fn native_runs_of_others_are_off_and_the_card_says_when_the_runner_itself_refuses() {
    let _words = crate::l10n::in_english();
    let mut m = advanced(FakeMesh::sample(NOW));
    assert!(!rules_of(&m.ws, BUILD).native);
    assert_ids(&page(&m, &app()), &["workspace-runner-native"], &["workspace-runner-native-reads", "workspace-runner-native-off-there"]);
    let on = Rules { native: true, ..rules_of(&m.ws, BUILD) };
    change(&mut m, on);
    assert!(said_on(&page(&m, &app())).contains("can read what native runs"), "it is said before it is saved");
    go(&mut m, RunnersAct::SaveRules);
    assert!(rules_of(&m.ws, BUILD).native);
    let m = advanced(mesh_with(|list| list.list.iter_mut().for_each(|runner| runner.native = Native::OffThere)));
    assert!(said_on(&page(&m, &app())).contains("azci set native-from-members on"));
}

#[test]
fn a_runner_that_left_is_said_to_be_gone_on_a_phone() {
    let _words = crate::l10n::in_english();
    let mut m = manager(View::Runners, FakeMesh::sample(NOW));
    m.ws.phone = true;
    go(&mut m, RunnersAct::OpenRunner(BUILD.to_string()));
    let Sheet::Runners(open) = m.ws.sheet.clone() else { panic!("a phone opens the runner as a sheet") };
    assert!(!has_id(&page(&m, &app()), "workspace-runner-detail"));
    assert_ids(&sheet(&m.ws, &app(), &open).1, &["workspace-runner-detail", "workspace-runner-advanced", "workspace-sheet-close"], &[]);
    m.ws.mesh_ui.rules.as_mut().expect("asked").list.clear();
    assert!(said_on(&sheet(&m.ws, &app(), &open).1).contains("no longer in the network"));
}

// ---- the agents ----

#[test]
fn a_member_is_made_an_agent_and_a_member_again() {
    let _words = crate::l10n::in_english();
    let mut m = manager(View::Agents, FakeMesh::sample(NOW));
    assert_ids(&page(&m, &app()), &["workspace-page-agents", "workspace-agent-row-0", "workspace-agent-row-1"], &["workspace-agent-row-2"]);
    press(&mut m.ws, Act::Mesh(MeshAct::SetAgent(BUILD.to_string(), true)));
    assert_eq!(notice(&m.ws), Some("azworkspace-runner-agent-on"));
    m.ws.tab = 0;
    go(&mut m, RunnersAct::OpenRunner(BUILD.to_string()));
    assert_ids(&page(&m, &app()), &["workspace-runner-agent"], &["workspace-runner-advanced"]);
    press(&mut m.ws, Act::Mesh(MeshAct::SetAgent(BUILD.to_string(), false)));
    assert_eq!(notice(&m.ws), Some("azworkspace-runner-agent-off"));
}

#[test]
fn a_computer_in_no_network_says_so() {
    let _words = crate::l10n::in_english();
    let m = manager(View::Agents, FakeMesh::new());
    assert_ids(&page(&m, &app()), &["workspace-agents-empty"], &["workspace-agent-row-0"]);
}

// ---- the names of the secrets ----

#[test]
fn the_secrets_page_has_a_row_for_each_name_and_who_gets_it() {
    let _words = crate::l10n::in_english();
    let mesh = mesh_with(|list| list.list.iter_mut().filter(|r| r.id == BUILD).for_each(|r| r.rules.names = Some(["PAGES_DEPLOY_KEY".to_string()].into())));
    let mut m = manager(View::Secrets, mesh);
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-secret-row-3", "workspace-secret-rename-0", "workspace-secret-remove-0"], &["workspace-secret-row-4"]);
    assert_eq!(said_on(&dom).matches("Seen by: build-server").count(), 1);
    m.ws.groups_ui.actor = Some("clara@example.org".to_string());
    assert_ids(&page(&m, &app()), &["workspace-secret-row-0"], &["workspace-secret-rename-0", "workspace-secret-remove-0"]);
    m.ws.workspace.runners.secrets.clear();
    assert_ids(&page(&m, &app()), &["workspace-secrets-empty"], &["workspace-secret-row-0"]);
}

#[test]
fn every_sheet_has_a_title_that_is_a_key_and_what_the_model_said() {
    let _words = crate::l10n::in_english();
    let mut m = manager(View::Secrets, FakeMesh::sample(NOW));
    let id = m.ws.workspace.runners.secrets[0].id.clone();
    for open in [RunnerSheet::Runner { id: BUILD.to_string() }, RunnerSheet::Secret { rename: None }, RunnerSheet::Secret { rename: Some(id.clone()) }, RunnerSheet::RemoveSecret { id }] {
        m.ws.notice = Some(azworkspace_core::words::Words::new("azworkspace-runners-secret-name-empty"));
        let (title, dom) = sheet(&m.ws, &app(), &open);
        assert_ne!(azul_appkit::l10n::t(title), title);
        assert!(said_on(&dom).contains("Enter a secret name."), "{open:?}");
    }
    go(&mut m, RunnersAct::Sheet(RunnerSheet::Secret { rename: None }));
    m.ws.runners_ui.drafts.secret = "RELEASE_SIGNING_KEY".to_string();
    go(&mut m, RunnersAct::SaveSecret);
    assert_eq!((m.ws.sheet.clone(), m.ws.workspace.runners.secrets.len()), (Sheet::None, 5));
}

#[test]
fn adding_a_runner_opens_the_way_to_a_server_for_a_runner() {
    let mut m = manager(View::Runners, FakeMesh::sample(NOW));
    go(&mut m, RunnersAct::AddRunner);
    assert_eq!((m.ws.flows.shown(), m.ws.vm.role), (Some(crate::ws_flow::Flow::Server), azworkspace_core::vm::lights::Role::Runner));
}
