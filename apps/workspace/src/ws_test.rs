use azul::widgets::SidebarState;
use azworkspace_core::admin_model::{sample, Workspace};

use super::*;

fn window_on(workspace: Workspace) -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None)
}

#[test]
fn a_new_and_a_finished_workspace_both_open_on_the_overview_frame() {
    let fresh = window_on(Workspace::default());
    assert!(!fresh.onboarding_open);
    assert_eq!(fresh.section, Section::Overview);
    let done = window_on(sample());
    assert!(!done.onboarding_open);
    assert_eq!(done.section, Section::Overview);
}

#[test]
fn an_unfinished_workspace_opens_on_the_overview_and_keeps_its_resume_page() {
    let mut workspace = sample();
    workspace.onboarding.finished = false;
    workspace.onboarding.furthest = azworkspace_core::admin_model::Page::Install;
    workspace.onboarding.page = azworkspace_core::admin_model::Page::Install;
    let ws = window_on(workspace);
    assert!(!ws.onboarding_open);
    assert_eq!(ws.section, Section::Overview);
    assert_eq!(ws.workspace.onboarding.resume_page(), Some(azworkspace_core::admin_model::Page::Install));
}

#[test]
fn opening_a_section_goes_to_its_first_tab_and_lets_go_of_the_sheet_and_the_setup() {
    let mut ws = window_on(Workspace::default());
    ws.onboarding_open = true;
    ws.sheet = Sheet::AddServer;
    ws.tab = 2;
    ws.open_section(Section::Domains);
    assert_eq!(ws.section, Section::Domains);
    assert_eq!(ws.tab, 0);
    assert_eq!(ws.sheet, Sheet::None);
    assert!(!ws.onboarding_open);
    assert_eq!(ws.view(), View::Domains);
}

#[test]
fn the_overview_goes_on_with_the_setup_of_the_email_until_it_is_finished() {
    let _english = crate::l10n::in_english();
    let dir = PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json");
    let updates = azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates;

    // Fresh workspace: the email is one of the things to do, and there is nothing to go on with.
    let mut m = crate::Manager::for_test(dir.clone(), updates.clone());
    m.ws = window_on(Workspace::default());
    let app = azul::prelude::RefAny::new(0u8);
    let dom = crate::ws_overview::page(&m, &app, &m.ws.lines());
    assert!(!crate::has_id(&dom, "workspace-setup-card"));
    assert!(crate::has_id(&dom, "workspace-guide-email"));

    // Mid-way workspace: card offers Continue and Start again.
    let mut mid = Workspace::default();
    mid.onboarding.page = azworkspace_core::admin_model::Page::WebAddress;
    mid.onboarding.furthest = azworkspace_core::admin_model::Page::WebAddress;
    mid.onboarding.stopped = true;
    m.ws = window_on(mid);
    let dom = crate::ws_overview::page(&m, &app, &m.ws.lines());
    assert!(crate::has_id(&dom, "workspace-setup-card"));
    assert!(crate::has_id(&dom, "workspace-ob-resume"));
    assert!(crate::has_id(&dom, "workspace-ob-restart"));
    assert!(!crate::has_id(&dom, "workspace-guide-email"), "it is offered once");

    // Finished workspace: setup card is gone.
    m.ws = window_on(sample());
    let dom = crate::ws_overview::page(&m, &app, &m.ws.lines());
    assert!(!crate::has_id(&dom, "workspace-setup-card"));
}

#[test]
fn the_activity_list_has_the_newest_first_and_is_capped() {
    let mut ws = window_on(sample());
    for at in 0..(ACTIVITY_MAX as u64 + 20) {
        ws.log(at, Words::new("azworkspace-adv-copied"));
    }
    assert_eq!(ws.activity.len(), ACTIVITY_MAX);
    assert_eq!(ws.activity[0].at, ACTIVITY_MAX as u64 + 19);
}

#[test]
fn the_view_of_a_domain_is_made_once() {
    let mut ws = window_on(Workspace::default());
    ws.domain_view("a.example").advanced = true;
    assert!(ws.domain_view("a.example").advanced);
    assert_eq!(ws.domains.iter().filter(|d| d.name == "a.example").count(), 1);
    assert!(ws.domain_view_of("b.example").is_none());
}

#[test]
fn a_domain_nobody_asked_about_has_the_checklist_and_no_connect_button() {
    let view = DomainView::new("a.example");
    assert!(matches!(view.route(), Route::Checklist { .. }));
    assert!(!view.connect_offered());
}

#[test]
fn a_window_that_becomes_a_phone_closes_its_sidebar_and_one_that_is_widened_opens_it() {
    let mut ws = window_on(sample());
    ws.set_phone(false);
    assert_eq!(ws.sidebar, SidebarState::Expanded);
    ws.set_phone(true);
    assert!(ws.phone);
    assert_eq!(ws.sidebar, SidebarState::Rail);
    ws.set_phone(false);
    assert_eq!(ws.sidebar, SidebarState::Expanded);
}

#[test]
fn the_drafts_hold_what_was_typed_and_the_key_is_only_ever_in_memory() {
    let mut drafts = Drafts::default();
    drafts.set(&Field::ServerHost, "203.0.113.10");
    drafts.set(&Field::KeyText, "-----BEGIN OPENSSH PRIVATE KEY-----");
    assert_eq!(drafts.get(&Field::ServerHost), "203.0.113.10");
    assert_eq!(drafts.get(&Field::None), "");
    // the saved workspace has no place for it
    let saved = serde_json::to_string(&sample()).expect("the workspace is plain data");
    assert!(!saved.contains("BEGIN OPENSSH PRIVATE KEY"));
}

#[test]
fn the_services_of_a_sample_run_sign_and_missing_signer_does_not() {
    let mut services = Services::sample();
    assert!(services.can_sign());
    services.signer = Some(Arc::new(ws_fakes::SampleSigner { works: false }));
    assert!(services.can_sign());
    services.signer = None;
    assert!(!services.can_sign());
}

// ==== The keyring's gate: the start reads nothing, the person's action opens it ====

/// A window whose services are the real shape for the timer (not a sample run) behind a gate that is
/// closed, as at the start of the app, over a keyring that counts what reaches it.
fn closed_window() -> (Ws, std::sync::Arc<azul_storage::keyring::CountingKeyring>) {
    use azul_storage::keyring::{CountingKeyring, GatedKeyring, KeyringGate, KeyringStore};
    let counting = std::sync::Arc::new(CountingKeyring::new());
    let gate = KeyringGate::closed();
    let person: Arc<dyn KeyringStore> = Arc::new(GatedKeyring::new(counting.clone(), gate.clone()).opening_for("a workspace action"));
    let timer: Arc<dyn KeyringStore> = Arc::new(GatedKeyring::new(counting.clone(), gate.clone()));
    let services = Services { sample_dns: None, keyring: person, timer_keyring: timer, gate, ..Services::sample() };
    let ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::runners_sample::sample_with_runners(), Limits::default(), services, None);
    (ws, counting)
}

#[test]
fn nothing_the_timer_asks_for_waits_on_a_page_that_needs_the_keys_until_the_person_reads_them() {
    let (mut ws, counting) = closed_window();
    // The Stores tab, the order page, the buy cards and the first look of a purchase that is open.
    ws.open_section(Section::Runners);
    ws.tab = crate::ws_monitor::tab_of(Section::Runners, View::Stores).expect("the Stores tab");
    assert_eq!(crate::ws_secrets::due(&ws, 0), None, "the first look of the stores waits");
    assert!(ws.waits_for_keys(), "the page says so");
    ws.open_section(Section::Servers);
    ws.tab = crate::ws_monitor::tab_of(Section::Servers, View::Order).expect("the order tab");
    assert_eq!(crate::ws_vm_picker::due(&ws, 0), None, "the journal's look of the order page waits");
    ws.open_section(Section::Overview);
    assert_eq!(crate::ws_buy::due(&ws, 1_000_000), None, "the buy journals' first look waits");
    assert_eq!(counting.operations(), 0, "nothing reached the keyring");
    assert_eq!(ws.services.gate.refused(), 0, "and nothing even tried");

    // The person's own act: the gate opens and the looks are due.
    let _jobs = crate::ws_actions::reduce(&mut ws, crate::ws_actions::Act::ReadKeys);
    assert!(ws.services.keys_ready());
    assert_eq!(ws.services.gate.opened_by(), Some("read the saved keys"));
    assert!(!ws.waits_for_keys());
    assert_eq!(crate::ws_buy::due(&ws, 1_000_000), Some(crate::ws_buy::BuyAct::Load));
}

#[test]
fn the_timers_services_never_open_the_gate_and_the_persons_do() {
    let (ws, counting) = closed_window();
    let timer = ws.services.for_timer();
    assert_eq!(timer.keyring.get("a"), Err(azul_storage::keyring::KeyringError::Deferred));
    assert!(!ws.services.keys_ready(), "a timer's reach opens nothing");
    assert_eq!(counting.operations(), 0);

    assert_eq!(ws.services.keyring.get("a"), Ok(None));
    assert!(ws.services.keys_ready(), "the person's first reach opens it");
    assert_eq!(ws.services.gate.opened_by(), Some("a workspace action"));
    assert_eq!(timer.keyring.get("a"), Ok(None), "and the timer's keyring follows");
    assert_eq!(counting.counts(), (2, 0, 0));
}

#[test]
fn a_server_key_in_the_key_store_makes_the_timers_looks_over_ssh_wait() {
    let (mut ws, counting) = closed_window();
    ws.workspace = sample();
    let by_file = azworkspace_core::ssh_keys::KeyRef {
        label: "mail".to_string(),
        path: "/home/anna/.ssh/id_ed25519".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    };
    let in_store = azworkspace_core::ssh_keys::KeyRef { path: String::new(), key_id: Some("0123456789abcdef".to_string()), ..by_file.clone() };
    assert!(!ws.workspace.servers.is_empty(), "the sample has a server");
    for server in &mut ws.workspace.servers {
        server.key = Some(by_file.clone());
    }
    assert!(!ws.servers_wait_for_keys(), "a key file is no keyring's business");
    for server in &mut ws.workspace.servers {
        server.key = Some(in_store.clone());
    }
    assert!(ws.servers_wait_for_keys(), "a key in the key store waits for the person");
    assert!(!crate::ws_actions::versions_due(&ws, 1_000_000));
    assert_eq!(crate::ws_actions::health_due(&ws, 1_000_000), None);
    assert!(!crate::ws_sync::due(&ws, 1_000_000));
    assert_eq!(counting.operations(), 0);
    ws.services.gate.open("a click");
    assert!(!ws.servers_wait_for_keys());
}
