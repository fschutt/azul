use azul::widgets::SidebarState;
use azul_workspace_core::admin_model::{sample, Workspace};

use super::*;

fn window_on(workspace: Workspace) -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None)
}

#[test]
fn a_new_workspace_opens_on_the_first_setup_and_a_finished_one_on_the_frame() {
    assert!(window_on(Workspace::default()).onboarding_open);
    assert!(!window_on(sample()).onboarding_open);
}

#[test]
fn a_workspace_with_servers_and_domains_but_not_finished_is_not_thrown_back_to_the_start() {
    let mut workspace = sample();
    workspace.onboarding.finished = false;
    workspace.onboarding.furthest = azul_workspace_core::admin_model::Page::Install;
    workspace.onboarding.page = azul_workspace_core::admin_model::Page::Install;
    let ws = window_on(workspace);
    assert!(ws.onboarding_open);
    assert_eq!(ws.workspace.onboarding.resume_page(), Some(azul_workspace_core::admin_model::Page::Install));
}

#[test]
fn opening_a_section_goes_to_its_first_tab_and_lets_go_of_the_sheet_and_the_setup() {
    let mut ws = window_on(Workspace::default());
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
fn the_services_of_a_sample_run_sign_and_the_signer_that_fails_does_not() {
    let mut services = Services::sample();
    assert!(services.can_sign());
    services.signer = Some(Arc::new(ws_fakes::SampleSigner { works: false }));
    assert!(!services.can_sign());
    services.signer = None;
    assert!(!services.can_sign());
}
