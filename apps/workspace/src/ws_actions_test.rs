use azworkspace_core::{
    admin_model::{sample, Mailbox, NewServer, ServerRole, Workspace},
    limits::Limits,
    zone_net::CheckSource,
};

use super::*;
use crate::{
    ws::{Lines, Services},
    ws_fakes::{CASE_CONNECT, CASE_NO_TEMPLATE},
};

fn window_on(workspace: Workspace) -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None)
}

fn finished() -> Ws {
    window_on(sample())
}

/// A window whose domain was looked at the way the sample services answer it.
fn discovered(domain: &str) -> Ws {
    let mut ws = window_on(Workspace::default());
    ws.workspace.add_domain(domain, &Limits::default()).expect("a domain");
    let services = ws.services.clone();
    let answer = ws_jobs::run(WsJob::Discover { domain: domain.to_string(), services }, &Limits::default());
    ws_jobs::apply(&mut ws, answer);
    ws
}

fn jobs(effects: &[Effect]) -> Vec<&'static str> {
    effects.iter().filter_map(|e| if let Effect::Job(job) = e { Some(job.name()) } else { None }).collect()
}

// ---- the phone's Back ----

#[test]
fn back_closes_the_open_server_then_shows_the_overview_then_leaves() {
    let mut ws = finished();
    let server = ws.workspace.servers[0].id.clone();
    ws.open_section(Section::Servers);
    let _ = reduce(&mut ws, Act::OpenServer(server.clone()));
    assert!(ws.step_back());
    assert_eq!((ws.section, ws.server_open.as_deref()), (Section::Servers, None));
    ws.server_open = Some(server);
    ws.open_section(Section::Mail);
    assert!(ws.step_back(), "a server that is open on another page is none of this one's");
    assert_eq!(ws.section, Section::Overview);
    assert!(!ws.step_back(), "nothing to go back to: the phone leaves the app");

    ws.open_section(Section::Mail);
    (ws.phone, ws.sidebar) = (true, azul::widgets::SidebarState::Expanded);
    assert!(!ws.step_back(), "the drawer over the page takes this one");
    assert_eq!(ws.section, Section::Mail);
}

// ---- domains ----

#[test]
fn adding_a_domain_looks_up_who_keeps_its_names_and_saves() {
    let mut ws = window_on(Workspace::default());
    ws.drafts.domain = "example.org".to_string();
    let effects = reduce(&mut ws, Act::AddDomain);
    assert_eq!(jobs(&effects), vec!["discover"]);
    assert!(effects.contains(&Effect::Save));
    assert_eq!(ws.domain_open.as_deref(), Some("example.org"));
    assert!(ws.drafts.domain.is_empty());
    assert_eq!(ws.running, 1);
    assert!(ws.busy.is_some());
}

#[test]
fn a_domain_that_is_not_one_is_refused_with_words_and_nothing_runs() {
    let mut ws = window_on(Workspace::default());
    ws.drafts.domain = "not a domain".to_string();
    let effects = reduce(&mut ws, Act::AddDomain);
    assert!(effects.is_empty());
    assert!(ws.notice.is_some());
    assert!(ws.workspace.domains.is_empty());
    assert_eq!(ws.running, 0);
}

#[test]
fn the_connect_button_starts_the_link_only_when_it_is_offered() {
    let mut automatic = discovered(CASE_CONNECT);
    automatic.workspace.add_server(
        NewServer { name: "Mail".to_string(), host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] },
        &Limits::default(),
    )
    .expect("a server");
    let effects = reduce(&mut automatic, Act::ConnectAt(CASE_CONNECT.to_string()));
    assert_eq!(jobs(&effects), vec!["apply-link"]);

    let mut checklist = discovered(CASE_NO_TEMPLATE);
    let effects = reduce(&mut checklist, Act::ConnectAt(CASE_NO_TEMPLATE.to_string()));
    assert!(jobs(&effects).is_empty(), "a provider that does not know us gets no link");
    assert!(checklist.domain_view_of(CASE_NO_TEMPLATE).expect("a view").advanced, "the lines to copy are the page instead");
}

#[test]
fn the_advanced_page_is_entered_and_left_and_its_choices_are_kept_per_domain() {
    let mut ws = discovered(CASE_CONNECT);
    reduce(&mut ws, Act::Advanced(CASE_CONNECT.to_string(), true));
    reduce(&mut ws, Act::LinesAs(CASE_CONNECT.to_string(), Lines::Zone));
    reduce(&mut ws, Act::AskWho(CASE_CONNECT.to_string(), Ask::Public));
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert!(view.advanced);
    assert_eq!(view.lines, Lines::Zone);
    assert_eq!(view.ask, Ask::Public);
    reduce(&mut ws, Act::Advanced(CASE_CONNECT.to_string(), false));
    assert!(!ws.domain_view_of(CASE_CONNECT).expect("a view").advanced);
}

#[test]
fn copy_all_puts_the_table_on_the_clipboard_and_a_phone_shows_it_in_a_sheet_too() {
    let mut ws = finished();
    let name = ws.workspace.domains[0].name.clone();
    let effects = reduce(&mut ws, Act::CopyAll(name.clone()));
    let text = ws_dns::table_text(&name, &ws.workspace.domains[0].records);
    assert!(effects.contains(&Effect::Copy(text.clone())));
    assert_eq!(ws.sheet, Sheet::None, "a desktop shows no sheet for it");
    ws.phone = true;
    reduce(&mut ws, Act::CopyAll(name.clone()));
    assert_eq!(ws.sheet, Sheet::Text { title: "azworkspace-adv-sheet-lines", text, name });
}

#[test]
fn copy_one_row_copies_that_line_only() {
    let mut ws = finished();
    let name = ws.workspace.domains[0].name.clone();
    let record = ws.workspace.domains[0].records[1].clone();
    let effects = reduce(&mut ws, Act::CopyRow(name, 1));
    assert!(effects.contains(&Effect::Copy(ws_dns::row_text(&record))));
}

#[test]
fn the_zone_file_is_saved_where_the_person_says() {
    let mut ws = finished();
    let name = ws.workspace.domains[0].name.clone();
    let effects = reduce(&mut ws, Act::SaveZone(name));
    assert!(matches!(effects.as_slice(), [Effect::SaveAs { name, text }] if name.ends_with(".zone") && !text.is_empty()), "{effects:?}");
}

#[test]
fn check_now_looks_at_every_domain_that_has_lines() {
    let mut ws = finished();
    let effects = reduce(&mut ws, Act::CheckNow);
    assert_eq!(jobs(&effects), vec!["look"], "the sample server has no key: it cannot be reached yet");
    let mut empty = window_on(Workspace::default());
    assert!(reduce(&mut empty, Act::CheckNow).is_empty());
}

#[test]
fn the_look_asks_the_servers_of_the_zone_the_public_resolver_or_the_one_typed() {
    let mut ws = discovered(CASE_CONNECT);
    ws.workspace.add_server(
        NewServer { name: "Mail".to_string(), host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] },
        &Limits::default(),
    )
    .expect("a server");
    let server = ws.workspace.servers[0].id.clone();
    // the host check found the address of the server; the lines have an A line only with it
    ws.workspace.server_mut(&server).expect("the server").ipv4 = Some("203.0.113.10".to_string());
    ws.workspace.plan_mail_records(CASE_CONNECT, &server).expect("lines");
    let asked = |ws: &mut Ws| match reduce(ws, Act::LookNow(CASE_CONNECT.to_string())).into_iter().next() {
        Some(Effect::Job(job)) => match *job {
            WsJob::Look { source, ptr, .. } => (source, ptr),
            other => panic!("a look was expected, not {other:?}"),
        },
        other => panic!("a job was expected, not {other:?}"),
    };
    let (source, ptr) = asked(&mut ws);
    assert_eq!(source, CheckSource::ZoneServers);
    assert_eq!(ptr.expect("the reverse name of the mail server").host, "mail.example.org");
    reduce(&mut ws, Act::AskWho(CASE_CONNECT.to_string(), Ask::Public));
    assert_eq!(asked(&mut ws).0, CheckSource::PublicResolvers);
    reduce(&mut ws, Act::AskWho(CASE_CONNECT.to_string(), Ask::OneServer));
    ws.drafts.name_server = "203.0.113.5".to_string();
    assert_eq!(asked(&mut ws).0, CheckSource::Named(vec!["203.0.113.5:53".parse().expect("an address")]));
    ws.drafts.name_server = "not an address".to_string();
    assert!(reduce(&mut ws, Act::LookNow(CASE_CONNECT.to_string())).is_empty(), "a server that is no address is asked nothing");
    assert!(ws.notice.is_some(), "and the user is told why");
}

// ---- servers ----

#[test]
fn the_button_that_adds_a_server_shows_the_flow() {
    let mut ws = finished();
    reduce(&mut ws, Act::AddServerSheet);
    assert_eq!((ws.flows.shown(), &ws.sheet), (Some(crate::ws_flow::Flow::Server), &Sheet::None));
}

#[test]
fn a_server_cannot_be_added_without_a_key_nor_with_a_bad_port() {
    let mut ws = finished();
    ws.drafts.server_host = "203.0.113.20".to_string();
    let effects = reduce(&mut ws, Act::SubmitServer);
    assert!(effects.is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-server-needs-key"));
    ws.pending_key = Some(azworkspace_core::ssh_keys::KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: true,
    });
    ws.drafts.server_port = "99999".to_string();
    assert!(reduce(&mut ws, Act::SubmitServer).is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-ssh-port-invalid"));
}

#[test]
fn a_server_with_a_key_is_added_saved_and_its_host_key_is_read() {
    let mut ws = window_on(Workspace::default());
    (ws.drafts.server_port, ws.drafts.server_user) = ("22".to_string(), "root".to_string());
    ws.drafts.server_name = "Mail".to_string();
    ws.drafts.server_host = "203.0.113.20".to_string();
    ws.pending_key = Some(azworkspace_core::ssh_keys::KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: true,
    });
    let effects = reduce(&mut ws, Act::SubmitServer);
    assert_eq!(jobs(&effects), vec!["scan-host-key"]);
    assert!(effects.contains(&Effect::Save));
    assert_eq!(ws.workspace.servers.len(), 1);
    assert!(ws.workspace.servers[0].key.is_some());
    assert!(ws.pending_key.is_none());
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn refusing_the_host_key_takes_the_server_out_again() {
    let mut ws = finished();
    let id = ws.workspace.servers[0].id.clone();
    let host = ws.workspace.servers[0].host.clone();
    ws.sheet = Sheet::HostKey {
        host,
        port: 22,
        key: azworkspace_core::ssh::HostKey { line: String::new(), algorithm: "ssh-ed25519".to_string(), fingerprint: "SHA256:x".to_string() },
        changed: false,
    };
    let effects = reduce(&mut ws, Act::RefuseHostKey);
    assert!(effects.contains(&Effect::Save));
    assert!(ws.workspace.server(&id).is_none());
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_changed_host_key_cannot_be_confirmed() {
    let mut ws = finished();
    let host = ws.workspace.servers[0].host.clone();
    ws.sheet = Sheet::HostKey {
        host,
        port: 22,
        key: azworkspace_core::ssh::HostKey { line: String::new(), algorithm: "ssh-ed25519".to_string(), fingerprint: "SHA256:x".to_string() },
        changed: true,
    };
    assert!(reduce(&mut ws, Act::ConfirmHostKey).is_empty());
}

#[test]
fn an_empty_pasted_key_is_refused_and_a_full_one_goes_to_a_worker() {
    let mut ws = finished();
    reduce(&mut ws, Act::KeySheet);
    assert_eq!(ws.sheet, Sheet::Key);
    assert!(reduce(&mut ws, Act::UseKey).is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-server-key-empty"));
    ws.drafts.key_text = "-----BEGIN OPENSSH PRIVATE KEY-----".to_string();
    assert_eq!(jobs(&reduce(&mut ws, Act::UseKey)), vec!["import-key"]);
    assert!(ws.drafts.key_text.is_empty(), "the text moved into the job");
}

// ---- the lines to look at ----

#[test]
fn a_fix_for_a_domain_line_opens_the_names_of_that_domain() {
    let mut ws = finished();
    let name = ws.workspace.domains[0].name.clone();
    ws.workspace.domains[0].records[0].state = azworkspace_core::dns_records::State::Missing;
    let line = ws.lines().into_iter().find(|l| l.id.ends_with(":required")).expect("a line for the required records");
    let effects = reduce(&mut ws, Act::Fix(line.id));
    assert_eq!(ws.section, Section::Domains);
    assert_eq!(ws.domain_open.as_deref(), Some(name.as_str()));
    assert_eq!(jobs(&effects), vec!["look"]);
}

#[test]
fn opening_a_section_says_so_on_stdout_for_the_scripts() {
    let mut ws = finished();
    let effects = reduce(&mut ws, Act::Open(Section::Mail));
    assert!(effects.contains(&Effect::Say("AZWORKSPACE_SECTION mail".to_string())));
}

#[test]
fn a_person_is_added_with_an_address_and_a_mailbox_to_make() {
    let mut ws = finished();
    ws.drafts.person_name = "Carl Example".to_string();
    ws.drafts.person_local = "carl".to_string();
    let effects = reduce(&mut ws, Act::AddPerson);
    assert!(effects.contains(&Effect::Save));
    assert_eq!(ws.workspace.people.last().and_then(|p| p.address()), Some("carl@example.org".to_string()));
    ws.drafts.person_local = "carl".to_string();
    assert!(reduce(&mut ws, Act::AddPerson).is_empty(), "the address is taken");
    assert!(ws.notice.is_some());
}

// ---- the first setup ----

#[test]
fn looking_around_needs_no_setup_so_the_app_opens() {
    let mut ws = window_on(Workspace::default());
    assert!(!ws.onboarding_open);
    reduce(&mut ws, Act::Resume);
    assert!(ws.onboarding_open);
    reduce(&mut ws, Act::Next);
    assert_eq!(ws.workspace.onboarding.page, Page::Goal);
    reduce(&mut ws, Act::Choose(Goal::Look));
    let effects = reduce(&mut ws, Act::Next);
    assert!(effects.contains(&Effect::Save));
    assert!(ws.workspace.onboarding.finished);
    assert!(!ws.onboarding_open);
}

#[test]
fn stopping_keeps_every_answer_and_coming_back_continues_or_starts_again() {
    let mut ws = window_on(Workspace::default());
    reduce(&mut ws, Act::Resume);
    assert!(ws.onboarding_open);
    reduce(&mut ws, Act::Next);
    reduce(&mut ws, Act::Choose(Goal::Mail));
    reduce(&mut ws, Act::Next);
    assert_eq!(ws.workspace.onboarding.page, Page::Storage);
    let effects = reduce(&mut ws, Act::Stop);
    assert!(effects.contains(&Effect::Save));
    assert!(ws.workspace.onboarding.stopped);
    assert!(!ws.onboarding_open, "stopping returns to the Overview");
    assert_eq!(ws.section, Section::Overview);
    reduce(&mut ws, Act::Resume);
    assert!(!ws.workspace.onboarding.stopped);
    assert!(ws.onboarding_open);
    assert_eq!(ws.workspace.onboarding.page, Page::Storage);
    assert_eq!(ws.workspace.onboarding.goal, Some(Goal::Mail));
    reduce(&mut ws, Act::Stop);
    assert!(!ws.onboarding_open);
    reduce(&mut ws, Act::StartAgain);
    assert!(ws.onboarding_open);
    assert_eq!(ws.workspace.onboarding.page, Page::Welcome);
    assert_eq!(ws.workspace.onboarding.goal, None);
}

#[test]
fn the_web_address_page_adds_the_domain_and_looks_it_up_and_does_not_go_on_without_one() {
    let mut ws = window_on(Workspace::default());
    ws.workspace.onboarding.go_to(Page::Welcome);
    ws.workspace.onboarding.page = Page::WebAddress;
    ws.workspace.onboarding.furthest = Page::WebAddress;
    assert!(reduce(&mut ws, Act::Next).is_empty());
    assert_eq!(ws.workspace.onboarding.page, Page::WebAddress);
    assert!(ws.notice.is_some());
    ws.drafts.domain = "Example.org".to_string();
    let effects = reduce(&mut ws, Act::Next);
    assert_eq!(jobs(&effects), vec!["discover"]);
    assert_eq!(ws.workspace.onboarding.domain, "example.org");
    assert_eq!(ws.workspace.onboarding.page, Page::Server);
}

#[test]
fn back_goes_to_the_page_before_and_the_rail_only_to_pages_that_were_reached() {
    let mut ws = window_on(Workspace::default());
    reduce(&mut ws, Act::Next);
    reduce(&mut ws, Act::Choose(Goal::Mail));
    reduce(&mut ws, Act::Next);
    reduce(&mut ws, Act::Back);
    assert_eq!(ws.workspace.onboarding.page, Page::Goal);
    reduce(&mut ws, Act::GoTo(Page::Install));
    assert_eq!(ws.workspace.onboarding.page, Page::Goal, "a page that was not reached stays shut");
    reduce(&mut ws, Act::GoTo(Page::Storage));
    assert_eq!(ws.workspace.onboarding.page, Page::Storage);
}

#[test]
fn the_quick_check_of_the_address_waits_for_an_address_and_then_asks() {
    let mut ws = window_on(Workspace::default());
    assert!(reduce(&mut ws, Act::QuickAddress).is_empty());
    assert!(matches!(ws.onboard.quick, crate::ws_onboard::Quick::Problem(_)));
    ws.drafts.domain = "example.org".to_string();
    assert_eq!(jobs(&reduce(&mut ws, Act::QuickAddress)), vec!["identify"]);
    assert_eq!(ws.onboard.quick, crate::ws_onboard::Quick::Running);
}

// ---- the look that repeats itself ----

#[test]
fn the_open_names_page_looks_again_after_half_a_minute_and_a_sample_run_never_does() {
    let mut ws = finished();
    ws.services = Services { sample_dns: None, ..Services::sample() };
    let name = ws.workspace.domains[0].name.clone();
    ws.open_section(Section::Domains);
    ws.tab = 1;
    ws.domain_open = Some(name.clone());
    ws.workspace.domains[0].checked_at = 1_000;
    assert_eq!(look_due(&ws, 1_000 + LOOK_EVERY_SECS - 1), None);
    assert_eq!(look_due(&ws, 1_000 + LOOK_EVERY_SECS), Some(name));
    ws.running = 1;
    assert_eq!(look_due(&ws, 1_000_000), None, "not while work runs");
    ws.running = 0;
    ws.open_section(Section::Mail);
    assert_eq!(look_due(&ws, 1_000_000), None, "not on another page");
    ws.services = Services::sample();
    ws.open_section(Section::Domains);
    ws.tab = 1;
    assert_eq!(look_due(&ws, 1_000_000), None, "a sample run has nothing to ask");
}

#[test]
fn check_now_also_looks_at_the_health_of_a_server_that_is_installed_and_has_its_key() {
    let mut ws = with_confirmed_server();
    let effects = reduce(&mut ws, Act::CheckNow);
    assert_eq!(jobs(&effects), vec!["look", "health"]);
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.servers[0].install = azworkspace_core::admin_model::Install::default();
    let effects = reduce(&mut ws, Act::CheckServer(id));
    assert_eq!(jobs(&effects), vec!["host-check"], "a server that is not installed is looked at as a host");
}

// ---- the install and the health of a server ----

fn with_confirmed_server() -> Ws {
    let mut ws = finished();
    ws.workspace.servers[0].key = Some(azworkspace_core::ssh_keys::KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    });
    ws
}

#[test]
fn set_it_up_now_needs_a_server_with_its_key_and_code_and_then_runs_one_job() {
    let mut ws = window_on(Workspace::default());
    assert!(reduce(&mut ws, Act::InstallNow).is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-ob-install-needs-server"));
    let mut ws = with_confirmed_server();
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.onboarding.server = Some(id.clone());
    crate::ws_orders::ws_orders_test::locked(&mut ws, &id);
    ws.running = 0;
    assert_eq!(jobs(&reduce(&mut ws, Act::InstallNow)), vec!["install"]);
    assert_eq!(ws.running, 1);
}

/// A new server lets everybody in until it is locked down, so no program goes there before.
#[test]
fn a_server_is_locked_down_before_the_mail_server_is_installed() {
    let presses: [fn(&str) -> Act; 2] = [|_| Act::InstallNow, |id| Act::ServerFix(id.to_string(), Fix::InstallAgain)];
    for press in presses {
        let mut ws = with_confirmed_server();
        let id = ws.workspace.servers[0].id.clone();
        ws.workspace.onboarding.server = Some(id.clone());
        assert!(jobs(&reduce(&mut ws, press(&id))).is_empty());
        assert!(matches!(&ws.sheet, Sheet::Ssh(_)), "the lock down asks first");
        assert_eq!(ws.ssh_ui.lock.as_ref().map(|lock| lock.then.clone()), Some(ws_orders::Then::Mail));
        crate::ws_orders::ws_orders_test::locked(&mut ws, &id);
        assert_eq!(jobs(&reduce(&mut ws, press(&id))), vec!["install"]);
    }
}

#[test]
fn the_health_page_looks_by_itself_when_it_opens_and_every_fifteen_minutes() {
    let mut ws = with_confirmed_server();
    ws.services = Services { sample_dns: None, ..Services::sample() };
    ws.open_section(Section::Mail);
    ws.tab = 2;
    let id = ws.workspace.servers[0].id.clone();
    assert_eq!(health_due(&ws, 1_000_000), Some(id.clone()), "it never looked");
    ws.drift.push(crate::ws::DriftLook { server: id.clone(), at: 1_000_000, rows: Vec::new(), failed: None });
    assert_eq!(health_due(&ws, 1_000_000 + HEALTH_EVERY_SECS - 1), None);
    assert_eq!(health_due(&ws, 1_000_000 + HEALTH_EVERY_SECS), Some(id));
    ws.tab = 0;
    assert_eq!(health_due(&ws, 9_000_000), None, "not on another tab");
}

#[test]
fn keep_it_takes_the_difference_as_the_wanted_state_and_saves() {
    let mut ws = with_confirmed_server();
    let id = ws.workspace.servers[0].id.clone();
    let reports = vec![(
        StepId::Service,
        Ok(azworkspace_core::stalwart_plan::CheckReport {
            state: Some(azworkspace_core::stalwart_plan::CheckState::Drift),
            drift: vec!["unit:/etc/systemd/system/stalwart.service".to_string()],
            missing: Vec::new(),
        }),
    )];
    let rows = azworkspace_core::drift::drift_view(&reports, &ws.workspace.servers[0].install);
    assert_eq!(rows[0].state, azworkspace_core::drift::RowState::Differs);
    ws.drift.push(crate::ws::DriftLook { server: id.clone(), at: 1, rows, failed: None });
    let effects = reduce(&mut ws, Act::KeepStep(id.clone(), StepId::Service));
    assert!(effects.contains(&Effect::Save));
    assert_eq!(ws.drift[0].rows[0].state, azworkspace_core::drift::RowState::Kept);
    assert!(!ws.workspace.servers[0].install.accepted_for(StepId::Service).is_empty());
}

#[test]
fn apply_this_step_runs_one_job_and_check_again_runs_a_look() {
    let mut ws = with_confirmed_server();
    let id = ws.workspace.servers[0].id.clone();
    assert_eq!(jobs(&reduce(&mut ws, Act::ApplyStep(id.clone(), StepId::Firewall))), vec!["apply-step"]);
    assert_eq!(jobs(&reduce(&mut ws, Act::LookInstall(id))), vec!["look-install"]);
}

// ---- the first address, the mailboxes and the fixes on a server ----

/// The jobs of `effects` run at once, as a worker would; what the answers ask for is run too.
fn work_through(ws: &mut Ws, effects: Vec<Effect>) -> Vec<&'static str> {
    let mut queue: Vec<WsJob> = effects.into_iter().filter_map(|e| if let Effect::Job(job) = e { Some(*job) } else { None }).collect();
    let mut ran = Vec::new();
    while let Some(job) = queue.pop() {
        ran.push(job.name());
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        queue.extend(ws_jobs::apply(ws, answer).jobs);
    }
    ran
}

#[test]
fn the_first_address_adds_the_owner_and_the_server_makes_the_mailbox_and_then_the_page_after_opens() {
    let mut ws = with_confirmed_server();
    ws.workspace.people.clear();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "Carla@example.org".to_string();
    let effects = reduce(&mut ws, Act::Next);
    assert_eq!(jobs(&effects), vec!["make-mailbox"]);
    assert_eq!(ws.workspace.onboarding.page, Page::FirstAddress, "the page waits for the server");
    work_through(&mut ws, effects);
    let carla = ws.workspace.person("carla@example.org").expect("the person was added");
    assert!(carla.has_mailbox());
    assert_eq!(carla.role, Role::Owner);
    assert_eq!(ws.workspace.onboarding.page, Page::Done);
    assert_eq!(ws.workspace.onboarding.first_address, "carla");
    match &ws.sheet {
        Sheet::Password { address, password, ended } => {
            assert!(ended.is_none(), "a new mailbox had nothing to end");
            assert_eq!(address, "carla@example.org");
            assert_eq!(password, crate::ws_fakes::SAMPLE_PASSWORD);
        }
        other => panic!("the password is shown once, not {other:?}"),
    }
}

/// The page is about the address of the one who sets the workspace up. When they say that it is somebody else's, that person is a member.
#[test]
fn the_first_address_of_somebody_else_is_a_member_s() {
    let mut ws = with_confirmed_server();
    ws.workspace.people.clear();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "lena@example.org".to_string();
    reduce(&mut ws, Act::PickWhose(Whose::SomebodyElse));
    reduce(&mut ws, Act::Next);
    let lena = ws.workspace.person("lena@example.org").expect("the person was added");
    assert_eq!((lena.role, lena.account.as_deref()), (Role::Member, None));
    assert_eq!(ws.workspace.maker.as_deref(), Some(crate::ws::SAMPLE_ACCOUNT), "the workspace stays with the one who made it");
}

/// The setup is no way to make a second owner: only an owner may do that, in the People section.
#[test]
fn the_first_address_of_a_workspace_that_has_an_owner_adds_a_member() {
    let mut ws = with_confirmed_server();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "carla".to_string();
    reduce(&mut ws, Act::Next);
    let carla = ws.workspace.person("carla@example.org").expect("the person was added");
    assert_eq!(carla.role, Role::Member);
}

#[test]
fn the_password_of_a_mailbox_is_in_no_saved_file_and_no_job_name() {
    let mut ws = with_confirmed_server();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "carla".to_string();
    let effects = reduce(&mut ws, Act::Next);
    for effect in &effects {
        assert!(!format!("{effect:?}").contains(crate::ws_fakes::SAMPLE_PASSWORD));
    }
    work_through(&mut ws, effects);
    let saved = serde_json::to_string(&ws.workspace).expect("the workspace is JSON");
    assert!(!saved.contains(crate::ws_fakes::SAMPLE_PASSWORD));
}

#[test]
fn a_mailbox_that_is_made_lets_the_user_go_on_without_asking_the_server_again() {
    let mut ws = with_confirmed_server();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "anna".to_string();
    let effects = reduce(&mut ws, Act::Next);
    assert!(jobs(&effects).is_empty());
    assert_eq!(ws.workspace.onboarding.page, Page::Done);
}

#[test]
fn an_empty_first_address_asks_for_one_and_runs_nothing() {
    let mut ws = with_confirmed_server();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "  ".to_string();
    assert!(jobs(&reduce(&mut ws, Act::Next)).is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-ob-first-empty"));
    assert_eq!(ws.workspace.onboarding.page, Page::FirstAddress);
    assert_eq!(ws.running, 0);
}

#[test]
fn without_a_server_that_is_ready_the_mailbox_waits_and_the_notice_says_why() {
    let mut ws = finished();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "carla".to_string();
    assert!(jobs(&reduce(&mut ws, Act::Next)).is_empty(), "the server has no key");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-mailbox-needs-server"));
    assert_eq!(ws.workspace.onboarding.page, Page::FirstAddress);
}

#[test]
fn a_mailbox_the_server_cannot_make_stays_on_the_page_with_its_reason_and_can_be_tried_again() {
    let mut ws = with_confirmed_server();
    ws.services.door = std::sync::Arc::new(crate::ws_fakes::SampleDoor::refusing(Words::new("azworkspace-ssh-unreachable").arg("host", "h")));
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::FirstAddress;
    ws.drafts.first_address = "carla".to_string();
    let effects = reduce(&mut ws, Act::Next);
    work_through(&mut ws, effects);
    let carla = ws.workspace.person("carla@example.org").and_then(|p| p.mail.as_ref()).expect("the person was added");
    assert!(matches!(carla.mailbox, Mailbox::Failed(_)));
    assert_eq!(ws.workspace.onboarding.page, Page::FirstAddress);
    assert!(ws.notice.is_some());
    assert!(matches!(ws.sheet, Sheet::None), "no password was shown");
    // the server comes back: the same press makes it
    ws.services = Services::sample();
    let effects = reduce(&mut ws, Act::Next);
    assert_eq!(jobs(&effects), vec!["make-mailbox"]);
    work_through(&mut ws, effects);
    assert_eq!(ws.workspace.onboarding.page, Page::Done);
}

#[test]
fn a_person_added_on_the_mail_page_gets_the_mailbox_at_once_and_a_new_password_is_asked_for() {
    let mut ws = with_confirmed_server();
    ws.drafts.person_local = "ben2".to_string();
    let effects = reduce(&mut ws, Act::AddPerson);
    assert_eq!(jobs(&effects), vec!["make-mailbox"]);
    work_through(&mut ws, effects);
    assert!(ws.workspace.person("ben2@example.org").is_some_and(|p| p.has_mailbox()));
    ws.sheet = Sheet::None;
    let ask = crate::ws_password::PasswordAct::Ask("anna@example.org".to_string());
    assert!(reduce(&mut ws, Act::Password(ask)).is_empty(), "a question first");
    let effects = reduce(&mut ws, Act::Password(crate::ws_password::PasswordAct::Go));
    assert_eq!(jobs(&effects), vec!["make-mailbox"]);
    work_through(&mut ws, effects);
    assert!(matches!(ws.sheet, Sheet::Password { ended: Some(_), .. }));
}

#[test]
fn a_fix_on_a_server_runs_there_and_a_look_follows_that_shows_what_it_changed() {
    let mut ws = with_confirmed_server();
    let id = ws.workspace.servers[0].id.clone();
    let effects = reduce(&mut ws, Act::ServerFix(id.clone(), Fix::GetCertificate));
    assert_eq!(jobs(&effects), vec!["server-fix"]);
    let ran = work_through(&mut ws, effects);
    assert_eq!(ran, vec!["server-fix", "health"], "the look at the server follows");
    assert!(ws.cert_asked.contains(&id));
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-fix-done-certificate"));
    // the look found a real certificate
    assert!(ws.workspace.servers[0].checks.iter().any(|c| c.id == "certificate" && c.level == azworkspace_core::checks::Level::Ok));
}

#[test]
fn the_ports_of_a_server_that_is_locked_down_open_with_an_order() {
    let mut ws = with_confirmed_server();
    let id = ws.workspace.servers[0].id.clone();
    crate::ws_orders::ws_orders_test::locked(&mut ws, &id);
    let effects = reduce(&mut ws, Act::ServerFix(id, Fix::OpenPorts));
    assert_eq!(work_through(&mut ws, effects), vec!["ssh-keys", "health"]);
    assert_eq!(ws.notice.as_ref().and_then(|words| words.get("ports")), Some("25, 80, 443, 465, 587, 993"));

    // any other server has the firewall that it came with
    let mut ws = with_confirmed_server();
    let id = ws.workspace.servers[0].id.clone();
    assert_eq!(jobs(&reduce(&mut ws, Act::ServerFix(id, Fix::OpenPorts))), vec!["server-fix"]);
}

#[test]
fn a_fix_needs_the_key_of_the_server_and_says_so() {
    let mut ws = finished();
    let id = ws.workspace.servers[0].id.clone();
    assert!(reduce(&mut ws, Act::ServerFix(id, Fix::RestartService)).is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-fix-needs-key"));
}

#[test]
fn the_button_of_a_line_that_needs_a_fix_on_the_server_runs_it() {
    let mut ws = with_confirmed_server();
    ws.workspace.servers[0].checks = vec![azworkspace_core::checks::Check::new("service", azworkspace_core::checks::Level::Fail, Words::new("azworkspace-check-service-stopped").arg("state", "inactive")).fixed_by(Fix::RestartService)];
    let id = ws.workspace.servers[0].id.clone();
    let effects = reduce(&mut ws, Act::Fix(format!("server:{id}:service")));
    assert_eq!(jobs(&effects), vec!["server-fix"]);
}

#[test]
fn the_button_of_a_change_that_no_server_knows_sends_it_again() {
    use azworkspace_core::networks::{NetworkKind, NotYet, Sent};
    let mut ws = finished();
    let (model, _) = azworkspace_core::networks_sample::sample_world();
    ws.workspace.networks = model.networks;
    ws.workspace.note_sent(NetworkKind::Pages, "main", Sent::NotYet(NotYet::Silent));
    let line = ws.lines().into_iter().find(|line| line.id.ends_with(":unsent")).expect("a line");
    assert!(repairs(&ws, &line.id), "it needs the right to manage servers");
    assert_eq!(jobs(&reduce(&mut ws, Act::Fix(line.id))), vec!["fleet"]);
}

/// The sheet with the imported keys moved by a line under the pointer, because a look of the timer took the words above its buttons away.
#[test]
fn a_look_of_the_timer_takes_no_words_away() {
    let mut ws = finished();
    ws.notice = Some(Words::new("azworkspace-fleet-taken"));
    let _ = reduce_timed(&mut ws, Act::Dismiss);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-fleet-taken"));
    let _ = reduce_pressed(&mut ws, Act::Dismiss);
    assert_eq!(ws.notice, None, "the person may");
}

#[test]
fn a_sheet_that_opens_says_only_what_belongs_to_it() {
    let mut ws = finished();
    ws.notice = Some(Words::new("azworkspace-fleet-taken"));
    let id = ws.workspace.servers[0].id.clone();
    let _ = reduce_pressed(&mut ws, Act::ChangeServerSheet(id));
    assert!(crate::ws_sheet::is_open(&ws));
    assert_eq!(ws.notice, None);
    ws.drafts.server_port = "none".to_string();
    let _ = reduce_pressed(&mut ws, Act::ChangeServer);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-ssh-port-invalid"), "a wrong port is said in the open sheet");
}

// ---- what was typed about the server of the setup ----

#[test]
fn the_typed_server_and_its_key_are_there_again_after_a_restart() {
    let mut ws = window_on(Workspace::default());
    reduce(&mut ws, Act::Resume);
    ws.workspace.onboarding.page = Page::Key;
    ws.workspace.onboarding.furthest = Page::Key;
    ws.drafts.server_name = "Mail".to_string();
    ws.drafts.server_host = " 203.0.113.20 ".to_string();
    ws.drafts.server_user = "admin".to_string();
    let key = azworkspace_core::ssh_keys::KeyRef { label: "mail".to_string(), path: String::new(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: true };
    let next = ws_jobs::apply(&mut ws, ws_jobs::WsResult::KeyReady(Ok(key.clone())));
    assert!(next.save, "the key is at the provider before the server is in the list");
    assert!(ws.take_save().is_some());
    // the app is closed here and opened again
    let mut again = window_on(ws.workspace.clone());
    assert!(again.drafts.server_host.is_empty() && again.pending_key.is_none());
    reduce(&mut again, Act::Resume);
    assert_eq!((again.drafts.server_name.as_str(), again.drafts.server_host.as_str(), again.drafts.server_user.as_str()), ("Mail", "203.0.113.20", "admin"));
    assert_eq!(again.pending_key, Some(key));
    // a save after a sign-out keeps it, "Start again" lets it go
    again.lock();
    again.saving = false;
    assert!(again.take_save().is_some());
    assert_eq!(again.workspace.onboarding.typed.host, "203.0.113.20");
    reduce(&mut again, Act::StartAgain);
    again.saving = false;
    assert!(again.take_save().is_some());
    assert!(again.workspace.onboarding.typed.is_empty() && again.pending_key.is_none());
}

/// The public half of the first key may be at the provider: nothing makes a second one behind the person's back.
#[test]
fn a_key_that_was_kept_is_taken_before_a_new_one_is_made() {
    let mut ws = window_on(Workspace::default());
    let kept = crate::ws_e2e::made_key();
    ws.onboarding_open = true;
    ws.workspace.onboarding.typed.key = Some(kept.clone());
    let effects = reduce(&mut ws, Act::MakeKey);
    assert!(!effects.iter().any(|effect| matches!(effect, Effect::Job(_))), "no key is made");
    assert_eq!(ws.pending_key, Some(kept));
}

#[test]
fn a_secret_can_be_read_after_a_press_and_not_on_the_next_page() {
    let mut ws = finished();
    reduce(&mut ws, Act::Reveal(Field::Drive(crate::ws_drive::DriveField::UploadSecret)));
    assert_eq!(ws.readable, Field::Drive(crate::ws_drive::DriveField::UploadSecret));
    reduce(&mut ws, Act::Reveal(Field::MoveKey));
    assert_eq!(ws.readable, Field::MoveKey, "one at a time");
    reduce(&mut ws, Act::Reveal(Field::MoveKey));
    assert_eq!(ws.readable, Field::None);
    reduce(&mut ws, Act::Reveal(Field::Drive(crate::ws_drive::DriveField::UploadSecret)));
    reduce(&mut ws, Act::Open(crate::ws_nav::Section::Servers));
    assert_eq!(ws.readable, Field::None);
    reduce(&mut ws, Act::Reveal(Field::Drive(crate::ws_drive::DriveField::UploadSecret)));
    ws.lock();
    assert_eq!(ws.readable, Field::None);
}

/// "Check" on a server without its key, and "Check now" with nothing in the workspace, did nothing and said nothing.
#[test]
fn a_button_that_cannot_start_its_work_says_why() {
    let said = |ws: &Ws| ws.notice.as_ref().map(|words| words.key.clone()).unwrap_or_default();
    let mut ws = finished();
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.servers[0].key = None;
    for act in [Act::CheckServer(id.clone()), Act::LookInstall(id.clone()), Act::ApplyStep(id.clone(), StepId::ALL[0]), Act::ServerFix(id.clone(), Fix::RestartService)] {
        ws.notice = None;
        let started = reduce(&mut ws, act.clone()).into_iter().any(|effect| matches!(effect, Effect::Job(_)));
        assert_eq!((started, said(&ws).as_str()), (false, "azworkspace-fix-needs-key"), "{act:?}");
    }
    // the key is there, and no domain says what mail the server is for
    ws.workspace.servers[0].key = Some(crate::ws_e2e::made_key());
    ws.workspace.domains.clear();
    ws.workspace.onboarding.domain.clear();
    ws.notice = None;
    let _effects = reduce(&mut ws, Act::LookInstall(id));
    assert_eq!(said(&ws), "azworkspace-fix-needs-domain");
    let mut empty = window_on(Workspace::default());
    let _effects = reduce(&mut empty, Act::CheckNow);
    assert_eq!(said(&empty), "azworkspace-overview-empty");
}
