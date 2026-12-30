use azworkspace_core::{
    admin_model::{sample, ConnectPath, NewServer, ServerRole, Workspace},
    advanced::{PtrSpec, RowKind},
    dns_records::State,
    domain_facts::Verdict,
    ssh::HostKey,
    ssh_keys::KeyRef,
    mail_setup_fake::SampleMail,
    stalwart_plan::{HostReport, StepId},
    zone_net::CheckSource,
};

use std::sync::Arc;

use super::*;
use crate::ws_picker::Pick;
use crate::ws_fakes::{CASE_CONNECT, CASE_NO_TEMPLATE, CASE_OWN_NS, CASE_UNKNOWN, SAMPLE_FINGERPRINT};

fn window_with(domain: &str, services: Services) -> Ws {
    let mut workspace = Workspace::default();
    workspace.add_domain(domain, &Limits::default()).expect("a domain of the sample cases");
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), services, None)
}

/// The window after the discovery of `domain` ran against `services`.
fn discovered(domain: &str, services: Services) -> Ws {
    let mut ws = window_with(domain, services.clone());
    let answer = run(WsJob::Discover { domain: domain.to_string(), services }, &Limits::default());
    let next = apply(&mut ws, answer);
    assert!(next.save, "the workspace keeps what was found");
    ws
}

fn why_of(ws: &Ws, domain: &str) -> String {
    match ws.domain_view_of(domain).expect("a view of the domain").route() {
        Route::Checklist { why } => why.key,
        Route::Automatic => String::new(),
    }
}

fn with_server() -> (Ws, String) {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    let id = ws
        .workspace
        .add_server(
            NewServer { name: "Mail".to_string(), host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] },
            &Limits::default(),
        )
        .expect("a server")
        .id;
    (ws, id)
}

// ---- the five cases of "who looks after the names" ----

#[test]
fn case_one_the_provider_takes_our_template_and_the_signer_answers_so_the_button_is_offered() {
    let ws = discovered(CASE_CONNECT, Services::sample());
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert!(view.connect_offered());
    let entry = ws.workspace.domain(CASE_CONNECT).expect("the domain");
    assert_eq!(entry.path, ConnectPath::Connect);
    assert_eq!(entry.provider.as_deref(), Some("Cloudflare"));
}

#[test]
fn case_two_the_provider_does_not_know_our_template_so_the_checklist_is_the_page() {
    let ws = discovered(CASE_NO_TEMPLATE, Services::sample());
    assert!(!ws.domain_view_of(CASE_NO_TEMPLATE).expect("a view").connect_offered());
    assert_eq!(why_of(&ws, CASE_NO_TEMPLATE), "azworkspace-dc-why-no-template");
    assert_eq!(ws.workspace.domain(CASE_NO_TEMPLATE).expect("the domain").path, ConnectPath::Checklist);
}

#[test]
fn case_three_there_is_no_signing_service_so_there_is_no_button_though_the_template_is_known() {
    // a signer that does not answer is not asked here: the real one refuses a question that is no link (`Services::can_sign`)
    let services = Services { signer: None, ..Services::sample() };
    let ws = discovered(CASE_CONNECT, services);
    assert!(!ws.domain_view_of(CASE_CONNECT).expect("a view").connect_offered());
    assert_eq!(why_of(&ws, CASE_CONNECT), "azworkspace-dc-why-no-signer");
}

#[test]
fn case_four_a_provider_nobody_knows_has_the_checklist_and_no_name() {
    let ws = discovered(CASE_UNKNOWN, Services::sample());
    assert!(!ws.domain_view_of(CASE_UNKNOWN).expect("a view").connect_offered());
    assert_eq!(why_of(&ws, CASE_UNKNOWN), "azworkspace-dc-why-no-provider");
    assert_eq!(ws.workspace.domain(CASE_UNKNOWN).expect("the domain").provider, None);
}

#[test]
fn case_five_the_zones_own_name_servers_are_each_asked_by_the_check() {
    let records = sample().domains[0].records.clone();
    let services = Services { sample_dns: Some(3), ..Services::sample() };
    let answer = run(
        WsJob::Look { domain: CASE_OWN_NS.to_string(), records, source: CheckSource::ZoneServers, ptr: None, services },
        &Limits::default(),
    );
    match answer {
        WsResult::Looked { records, view, .. } => {
            let who: Vec<(&str, bool)> = view.servers.iter().map(|s| (s.host.as_str(), s.answered)).collect();
            assert_eq!(who, vec![("ns1.ownns.example", true), ("ns2.ownns.example", false)], "each name server of the zone is asked by itself");
            assert_eq!(records.iter().filter(|r| r.state == State::Found).count(), 3);
            assert!(view.problem.is_none(), "one server answered: that is no problem");
        }
        other => panic!("a look answers with Looked, not {other:?}"),
    }
}

#[test]
fn a_look_of_the_public_resolvers_asks_one_and_holds_every_line_when_the_sample_does() {
    let records = sample().domains[0].records.clone();
    let services = Services { sample_dns: Some(99), ..Services::sample() };
    let job = WsJob::Look { domain: CASE_CONNECT.to_string(), records: records.clone(), source: CheckSource::PublicResolvers, ptr: None, services };
    match run(job, &Limits::default()) {
        WsResult::Looked { records: looked, view, .. } => {
            assert_eq!(view.servers.len(), 1);
            assert!(view.servers[0].answered);
            assert_eq!(looked.iter().filter(|r| r.state == State::Found).count(), records.len());
            assert!(view.ready, "every required line is there");
        }
        other => panic!("a look answers with Looked, not {other:?}"),
    }
}

#[test]
fn an_old_spf_line_is_a_line_with_another_value_and_the_reverse_name_is_a_row_of_its_own() {
    let records = sample().domains[0].records.clone();
    let services = Services { sample_dns: Some(0), ..Services::sample() };
    let ptr = Some(PtrSpec::new("203.0.113.10", "mail.example.org"));
    let job = WsJob::Look { domain: CASE_CONNECT.to_string(), records: records.clone(), source: CheckSource::ZoneServers, ptr, services };
    match run(job, &Limits::default()) {
        WsResult::Looked { records: looked, view, .. } => {
            // providers merge the SPF line into the one that is there: it is no line "in the way"
            assert_eq!(view.rows.iter().filter(|r| r.new_line.is_some()).count(), 0);
            assert_eq!(view.rows.iter().filter(|r| r.kind == RowKind::Reverse).count(), 1);
            let spf = looked.iter().find(|r| r.value.starts_with("v=spf1")).expect("an SPF line");
            assert!(matches!(spf.state, State::Wrong(_)), "the line of the user is a line with another value");
            let row = view.rows.iter().find(|r| r.value.starts_with("v=spf1")).expect("the SPF row");
            assert_eq!(row.state.key, "azworkspace-adv-state-wrong");
            assert!(row.state.get("found").is_some_and(|found| found.contains(crate::ws_fakes::OLD_SPF)), "{:?}", row.state);
        }
        other => panic!("a look answers with Looked, not {other:?}"),
    }
}

#[test]
fn a_discovery_that_could_not_ask_keeps_the_domain_on_the_checklist_with_the_reason() {
    let mut ws = window_with("a.example", Services::sample());
    let next = apply(
        &mut ws,
        WsResult::Discovered { domain: "a.example".to_string(), result: Err(Words::new("azworkspace-dns-unreachable").arg("server", "1.1.1.1")), can_sign: true },
    );
    assert!(!next.save);
    let view = ws.domain_view_of("a.example").expect("a view");
    assert!(view.failed.is_some());
    assert!(!view.connect_offered());
}

/// IONOS is chosen on page 4, its name servers are none that the app knows, and its page has a name of its own.
#[test]
fn the_company_that_the_user_chose_keeps_its_field_for_the_key_when_its_page_has_another_name() {
    let services = Services::sample();
    let mut found = discovered(CASE_NO_TEMPLATE, services.clone()).domain_view_of(CASE_NO_TEMPLATE).and_then(|view| view.discovery.clone()).expect("what was found");
    found.name_servers = vec!["ns1.somewhere.example".to_string()];
    found.endpoint = Some("api.somewhere.example".to_string());
    let settings = found.settings.as_mut().expect("the settings of the page");
    (settings.provider_name, settings.provider_display_name) = ("IONOS".to_string(), None);
    settings.url_sync_ux = Some("https://page.somewhere.example/connect".to_string());
    let mut ws = window_with(CASE_NO_TEMPLATE, services);
    let look = |ws: &mut Ws| apply(ws, WsResult::Discovered { domain: CASE_NO_TEMPLATE.to_string(), result: Ok(found.clone()), can_sign: true });
    let name_of = |ws: &Ws| ws.workspace.domain(CASE_NO_TEMPLATE).and_then(|domain| domain.provider.clone());
    look(&mut ws);
    assert_eq!(name_of(&ws).as_deref(), Some("IONOS (page.somewhere.example)"), "nobody chose: the page says who it is");
    ws.workspace.domain_mut(CASE_NO_TEMPLATE).expect("the domain").provider = Some("IONOS".to_string());
    let before = crate::ws_cloudflare::company_of(&ws, CASE_NO_TEMPLATE);
    assert!(before.is_some(), "IONOS takes a key");
    look(&mut ws);
    assert_eq!((name_of(&ws).as_deref(), crate::ws_cloudflare::company_of(&ws, CASE_NO_TEMPLATE)), (Some("IONOS"), before));
}

// ---- the link, the look, the first setup ----

#[test]
fn a_link_is_made_for_the_automatic_case_and_not_for_the_others() {
    let services = Services::sample();
    let ws = discovered(CASE_CONNECT, services.clone());
    let found = ws.domain_view_of(CASE_CONNECT).and_then(|v| v.discovery.clone()).expect("what was found");
    // the template needs the keys the server made, as they are known after the install
    let spec = MailSpec { domain: CASE_CONNECT.to_string(), server_ip: Some("203.0.113.10".to_string()), dkim: sample().domains[0].dkim.clone(), dmarc: azworkspace_core::dns_records::DmarcPolicy::None };
    match run(WsJob::ApplyLink { domain: CASE_CONNECT.to_string(), discovery: Box::new(found), spec, mail: MailMove::NotYet, services }, &Limits::default()) {
        WsResult::ApplyLink { result: Ok(url), .. } => assert!(url.starts_with("https://"), "{url}"),
        other => panic!("a link was expected, not {other:?}"),
    }
}

#[test]
fn a_link_that_could_not_be_made_leaves_the_lines_to_copy_as_the_page() {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    let next = apply(&mut ws, WsResult::ApplyLink { domain: CASE_CONNECT.to_string(), result: Err(Words::new("azworkspace-dc-signer-unreachable")) });
    assert!(next.jobs.is_empty());
    let view = ws.domain_view_of(CASE_CONNECT).expect("a view");
    assert!(view.advanced);
    assert!(!view.can_sign);
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_link_that_was_made_opens_the_provider_sheet() {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    apply(&mut ws, WsResult::ApplyLink { domain: CASE_CONNECT.to_string(), result: Ok("https://dash.example/apply".to_string()) });
    assert_eq!(ws.sheet, Sheet::Connect { domain: CASE_CONNECT.to_string(), url: "https://dash.example/apply".to_string() });
}

/// The address of the page comes from an answer that nobody signed: a page of a company that is not known never opens inside the window, where no
/// address stands above it.
#[test]
fn only_the_page_of_a_known_company_opens_inside_the_window() {
    let _words = crate::l10n::in_english();
    let shown = |url: &str| {
        let mut ws = window_with(CASE_CONNECT, Services::sample());
        ws.sheet = Sheet::Connect { domain: CASE_CONNECT.to_string(), url: url.to_string() };
        let dom = crate::ws_sheet::desktop(&ws, &azul::prelude::RefAny::new(())).expect("the sheet");
        let host_is_named = crate::ws_mac_test::texts(std::slice::from_ref(&dom)).iter().any(|text| text.contains("dash.cloudflare.com.evil.example"));
        (crate::has_id(&dom, "workspace-connect-page"), host_is_named)
    };
    assert!(shown("https://dash.cloudflare.com/domainconnect/v2/x?domain=example.org").0);
    assert_eq!(shown("https://dash.cloudflare.com.evil.example/domainconnect/v2/x?domain=example.org"), (false, true));
}

#[test]
fn the_quick_check_of_the_address_says_who_sold_it_and_where_its_names_are() {
    let _words = crate::l10n::in_english();
    let services = Services::sample();
    let mut ws = window_with(CASE_CONNECT, services.clone());
    ws.drafts.domain = "Example.org".to_string();
    ws.onboard.quick = Quick::Running;
    let answer = run(WsJob::Identify { typed: "example.org".to_string(), services }, &Limits::default());
    apply(&mut ws, answer);
    match &ws.onboard.quick {
        Quick::Good(words) => {
            assert_eq!(words.key, "azworkspace-facts-both");
            assert_eq!(words.get("seller"), Some("Namecheap"));
            assert_eq!(words.get("host"), Some("Cloudflare"));
        }
        other => panic!("a good answer was expected, not {other:?}"),
    }
    assert_eq!(ws.onboard.picker.pick, Some(Pick::Provider("cloudflare")));
}

#[test]
fn a_look_for_a_name_that_was_typed_over_is_not_shown() {
    let services = Services::sample();
    let mut ws = window_with(CASE_CONNECT, services.clone());
    ws.drafts.domain = "other.org".to_string();
    ws.onboard.quick = Quick::Running;
    let answer = run(WsJob::Identify { typed: "example.org".to_string(), services }, &Limits::default());
    apply(&mut ws, answer);
    assert_eq!(ws.onboard.quick, Quick::Running);
    assert_eq!(ws.onboard.picker.pick, None);
}

#[test]
fn names_that_no_row_knows_lead_to_the_lines_to_copy_with_the_names_shown() {
    let services = Services::sample();
    let mut ws = window_with(CASE_UNKNOWN, services.clone());
    ws.drafts.domain = CASE_UNKNOWN.to_string();
    ws.onboard.quick = Quick::Running;
    apply(&mut ws, run(WsJob::Identify { typed: CASE_UNKNOWN.to_string(), services }, &Limits::default()));
    match &ws.onboard.quick {
        Quick::Problem(words) => {
            assert_eq!(words.key, "azworkspace-facts-unknown");
            assert!(words.get("servers").unwrap_or_default().contains("ns1.smalldns.example"));
        }
        other => panic!("a calm warning was expected, not {other:?}"),
    }
    assert_eq!(ws.onboard.picker.pick, Some(Pick::Advanced));
}

#[test]
fn a_name_is_taken_looks_free_or_cannot_be_told_and_the_newest_is_the_one_shown() {
    let services = Services::sample();
    let mut ws = window_with(CASE_CONNECT, services.clone());
    for (name, verdict) in [("my-mail.com", Verdict::Taken), ("my-mail.org", Verdict::LooksFree), ("my-mail.de", Verdict::CannotTell)] {
        apply(&mut ws, run(WsJob::Available { name: name.to_string(), services: services.clone() }, &Limits::default()));
        let last = ws.onboard.picker.names.last().expect("an answer");
        assert_eq!((last.name.as_str(), last.verdict), (name, verdict));
        assert_eq!(ws.onboard.picker.chosen_name.as_deref(), Some(name));
    }
    assert_eq!(ws.onboard.picker.names.len(), 3);
}

#[test]
fn a_name_that_is_no_name_is_said_in_words_and_changes_no_list() {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    apply(&mut ws, run(WsJob::Available { name: "nodots".to_string(), services: Services::sample() }, &Limits::default()));
    assert!(ws.onboard.picker.names.is_empty());
    assert!(ws.onboard.picker.failed_name.is_some());
}

// ---- the server ----

#[test]
fn a_new_host_key_is_shown_to_be_confirmed_and_a_changed_one_is_shown_as_a_warning() {
    let (mut ws, id) = with_server();
    let key = HostKey { line: String::new(), algorithm: "ssh-ed25519".to_string(), fingerprint: SAMPLE_FINGERPRINT.to_string() };
    apply(&mut ws, WsResult::HostScanned { server: id.clone(), result: Ok(HostTrust::New(key.clone())) });
    assert!(matches!(ws.sheet, Sheet::HostKey { changed: false, .. }));
    apply(&mut ws, WsResult::HostScanned { server: id, result: Ok(HostTrust::Changed { pinned: vec!["SHA256:old".to_string()], seen: key }) });
    assert!(matches!(ws.sheet, Sheet::HostKey { changed: true, .. }));
}

#[test]
fn a_server_that_did_not_answer_has_a_failed_check_and_a_notice() {
    let (mut ws, id) = with_server();
    let next = apply(&mut ws, WsResult::HostScanned { server: id.clone(), result: Err(Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.10")) });
    assert!(next.save);
    assert!(ws.notice.is_some());
    assert_eq!(ws.workspace.server(&id).expect("the server").checks[0].level, Level::Fail);
}

#[test]
fn a_confirmed_key_is_remembered_and_the_first_setup_goes_on_to_the_look_at_the_server() {
    let (mut ws, id) = with_server();
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = admin_model::Page::Fingerprint;
    ws.workspace.onboarding.furthest = admin_model::Page::Fingerprint;
    ws.sheet = Sheet::HostKey {
        host: "203.0.113.10".to_string(),
        port: 22,
        key: HostKey { line: String::new(), algorithm: "ssh-ed25519".to_string(), fingerprint: SAMPLE_FINGERPRINT.to_string() },
        changed: false,
    };
    let next = apply(&mut ws, WsResult::HostPinned { server: id.clone(), fingerprint: SAMPLE_FINGERPRINT.to_string(), result: Ok(()) });
    assert!(next.save);
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.workspace.server(&id).and_then(|s| s.host_key.clone()).as_deref(), Some(SAMPLE_FINGERPRINT));
    assert_eq!(ws.workspace.onboarding.page, admin_model::Page::HostCheck);
}

#[test]
fn a_key_that_was_pasted_is_the_one_of_the_next_server_and_its_text_is_let_go() {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    ws.drafts.key_text = "pasted".to_string();
    let key = KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: Some("ssh-ed25519 AAAA mail".to_string()),
        fingerprint: Some(SAMPLE_FINGERPRINT.to_string()),
        key_id: None,
        generated: false,
    };
    apply(&mut ws, WsResult::KeyReady(Ok(key.clone())));
    assert_eq!((&ws.vm.pasted, &ws.pending_key, &ws.sheet), (&Some(key.clone()), &None, &Sheet::None));
    // the first setup keeps it with its answers
    ws.onboarding_open = true;
    apply(&mut ws, WsResult::KeyReady(Ok(key.clone())));
    assert_eq!((&ws.pending_key, &ws.sheet), (&Some(key), &Sheet::None));
    assert!(ws.drafts.key_text.is_empty());
    ws.drafts.key_text = "pasted again".to_string();
    apply(&mut ws, WsResult::KeyReady(Err(Words::new("azworkspace-ssh-key-invalid"))));
    assert!(ws.drafts.key_text.is_empty(), "the text is let go whatever came of it");
    assert!(ws.notice.is_some());
}

/// The key that the app makes by itself comes when it comes: it takes the place of nothing.
#[test]
fn a_late_made_key_leaves_a_pasted_one_and_the_open_sheet_alone() {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    ws.onboarding_open = true;
    let made = crate::ws_e2e::made_key();
    let own = KeyRef { label: "own".to_string(), generated: false, ..made.clone() };
    ws.pending_key = Some(own.clone());
    ws.sheet = Sheet::Key;
    ws.drafts.key_text = "half a key".to_string();
    apply(&mut ws, WsResult::KeyReady(Ok(made)));
    assert_eq!((&ws.pending_key, &ws.sheet, ws.drafts.key_text.as_str()), (&Some(own), &Sheet::Key, "half a key"));
}

#[test]
fn a_job_with_a_pasted_key_never_prints_the_key() {
    let job = WsJob::ImportKey { label: "mail".to_string(), pasted: Secret::from_string("-----BEGIN OPENSSH PRIVATE KEY----- secret".to_string()), keyring: None };
    let shown = format!("{job:?}");
    assert!(!shown.contains("secret") && !shown.contains("BEGIN"), "{shown}");
    assert_eq!(job.name(), "import-key");
}

#[test]
fn a_pasted_key_is_taken_into_the_key_store_and_the_answer_holds_its_public_half_only() {
    let pair = ssh_keys::generate("test").expect("a key pair");
    let job = WsJob::ImportKey { label: "mail".to_string(), pasted: Secret::from_string(pair.private_pem.clone()), keyring: None };
    let WsResult::KeyReady(Ok(key)) = run(job, &Limits::default()) else { panic!("the key was taken") };
    assert!(key.path.is_empty(), "no file holds it: it is in the key store");
    assert!(!key.generated);
    // the public half of a pasted key has no comment: the label is the key's name in the store
    let without_comment = pair.public_line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    assert_eq!(key.public_line.as_deref(), Some(without_comment.as_str()));
    assert!(key.store_name().is_some_and(|name| name.starts_with("azlin-workspace-ssh-mail-")));
    let saved = serde_json::to_string(&key).expect("the answer is saved with the server");
    assert!(!saved.contains("PRIVATE KEY"), "{saved}");
    let shown = format!("{:?}", WsResult::KeyReady(Ok(key)));
    assert!(!shown.contains("PRIVATE KEY"), "{shown}");
}

#[test]
fn a_pasted_text_that_is_no_private_key_is_refused_and_its_words_hold_none_of_it() {
    for text in ["hello this-is-my-secret-text", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGk2Qm7Xv0cD9fT1pL3sH8nW4eRzY6uJ5aB2xKq7NtVo me@example.org"] {
        let job = WsJob::ImportKey { label: "mail".to_string(), pasted: Secret::from_string(text.to_string()), keyring: None };
        let WsResult::KeyReady(Err(words)) = run(job, &Limits::default()) else { panic!("{text} was refused") };
        assert!(words.args.iter().all(|(_, value)| !value.contains("this-is-my-secret-text") && !value.contains("AAAAC3")), "{words:?}");
    }
}

#[test]
fn a_key_the_app_makes_is_kept_in_the_key_store_and_the_answer_holds_its_public_half_only() {
    let WsResult::KeyReady(Ok(key)) = run(WsJob::MakeKey { label: "mail".to_string(), keyring: None }, &Limits::default()) else { panic!("the key was made") };
    assert!(key.path.is_empty(), "no file holds it");
    assert!(key.generated);
    assert!(key.public_line.as_deref().is_some_and(|line| line.starts_with("ssh-ed25519 ")));
    assert!(key.fingerprint.as_deref().is_some_and(|fingerprint| fingerprint.starts_with("SHA256:")));
    assert!(key.store_name().is_some());
}

#[test]
fn a_key_job_of_a_sample_run_touches_no_keyring() {
    // `sample` picks the key store of the job: one in memory that is gone when the job ends
    let store = key_store(None);
    let pair = ssh_keys::generate("test").expect("a key pair");
    store.put("a-name", &Secret::from_string(pair.private_pem)).expect("kept in memory");
    assert!(key_store(None).get("a-name").expect("asked").is_none(), "another sample store knows nothing of it");
}

#[test]
fn a_server_whose_key_is_in_the_key_store_is_reached_through_the_ssh_that_reads_it_from_there() {
    let mut services = Services::sample();
    services.sample_dns = None;
    let mut ws = window_with(CASE_CONNECT, services);
    let id = ws
        .workspace
        .add_server(NewServer { name: "Mail".to_string(), host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] }, &Limits::default())
        .expect("a server")
        .id;
    let WsResult::KeyReady(Ok(key)) = run(WsJob::MakeKey { label: "mail".to_string(), keyring: None }, &Limits::default()) else { panic!("the key was made") };
    ws.workspace.server_mut(&id).expect("the server").key = Some(key);
    let Some(WsJob::HostCheck { asked: AskHost::Script(target), services, .. }) = host_check_job(&ws, &id) else { panic!("a look at the host") };
    assert!(target.key_path.as_os_str().is_empty(), "the target names no file");
    assert!(!std::ptr::addr_eq(Arc::as_ptr(&services.ssh), Arc::as_ptr(&ws.services.ssh)), "the job has the ssh of its key");
}

#[test]
fn a_look_at_the_server_needs_its_key() {
    let (mut ws, id) = with_server();
    assert!(host_check_job(&ws, &id).is_none());
    ws.workspace.server_mut(&id).expect("the server").key = Some(KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    });
    assert!(matches!(host_check_job(&ws, &id), Some(WsJob::HostCheck { asked: AskHost::Script(_), .. })), "it has no program for orders yet");
    crate::ws_orders::ws_orders_test::locked(&mut ws, &id);
    let job = host_check_job(&ws, &id).expect("a look");
    assert!(matches!(&job, WsJob::HostCheck { asked: AskHost::Order(_), .. }));
    let WsResult::HostChecked { result, .. } = run(job, &ws.limits) else { panic!("a look at the host") };
    assert_eq!(result.expect("an answer").report.ipv4, "203.0.113.7");
}

// ---- the install on a server ----

fn server_with_key() -> (Ws, String) {
    let (mut ws, id) = with_server();
    let server = ws.workspace.server_mut(&id).expect("the server");
    server.key = Some(KeyRef {
        label: "mail".to_string(),
        path: "/keys/mail.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: None,
        fingerprint: None,
        key_id: None,
        generated: false,
    });
    server.host_key = Some(SAMPLE_FINGERPRINT.to_string());
    (ws, id)
}

#[test]
fn the_install_waits_for_the_key_and_the_confirmed_code_of_the_server() {
    let (ws, id) = with_server();
    assert!(install_job(&ws, &id).is_none(), "no key, no code");
    let (ws, id) = server_with_key();
    assert_eq!(install_job(&ws, &id).map(|j| j.name()), Some("install"));
    assert_eq!(look_install_job(&ws, &id).map(|j| j.name()), Some("look-install"));
    assert_eq!(apply_step_job(&ws, &id, StepId::Service).map(|j| j.name()), Some("apply-step"));
    assert_eq!(mail_domain_of(&ws, &id).as_deref(), Some(CASE_CONNECT));
}

#[test]
fn a_step_that_began_is_running_and_one_that_ended_is_saved() {
    let (mut ws, id) = server_with_key();
    let next = apply(&mut ws, WsResult::InstallStep { server: id.clone(), step: StepId::Download, status: StepStatus::Running });
    assert!(!next.save);
    assert_eq!(ws.workspace.server(&id).expect("the server").install.status(StepId::Download), &StepStatus::Running);
    let next = apply(&mut ws, WsResult::InstallStep { server: id.clone(), step: StepId::Download, status: StepStatus::Done(azworkspace_core::stalwart_plan::StepState::Changed) });
    assert!(next.save);
}

/// A web without the files of the mail server, which keeps the addresses that it was asked for.
#[derive(Default)]
struct NoFiles(std::sync::Mutex<Vec<String>>);

impl azul_storage::transport::Transport for NoFiles {
    fn send(&self, call: &azul_storage::transport::HttpCall) -> Result<azul_storage::transport::HttpReply, String> {
        self.0.lock().expect("the addresses").push(call.url.clone());
        Err("no such file".to_string())
    }
}

#[test]
fn a_try_that_failed_with_a_withdrawn_version_goes_on_with_the_checked_one() {
    use azworkspace_core::stalwart_plan::{Release, DEFAULT_STALWART};
    let (mut ws, id) = server_with_key();
    // what an older app wrote down: the version whose files are gone, and the failure
    let install = &mut ws.workspace.server_mut(&id).expect("the server").install;
    install.release = Release { stalwart: "v1.2.4".to_string() };
    install.set(StepId::Download, StepStatus::Failed(Words::new("azworkspace-install-failed")));
    let web = Arc::new(NoFiles::default());
    ws.services.http = web.clone();
    ws.services.door = Arc::new(crate::ws_fakes::SampleDoor::with_mail(SampleMail::missing()));
    let job = install_job(&ws, &id).expect("an install job");
    let WsResult::Installed { install, result, .. } = run(job, &ws.limits) else { panic!("an install") };
    assert_eq!(result.expect_err("there is no file").key, "azworkspace-install-download");
    assert!(matches!(install.status(StepId::Download), StepStatus::Failed(_)));
    let asked = web.0.lock().expect("the addresses");
    assert!(!asked.is_empty() && asked.iter().all(|url| url.contains(DEFAULT_STALWART) && !url.contains("v1.2.4")), "{asked:?}");
}

#[test]
fn the_window_hears_how_far_the_orders_of_an_install_are_also_when_it_fails() {
    let (mut ws, id) = server_with_key();
    ws.services.door = Arc::new(crate::ws_fakes::SampleDoor::with_mail(SampleMail::missing()));
    ws.services.http = Arc::new(crate::ws_fakes::Offline);
    let mut heard = 0;
    let _ended = run_with(install_job(&ws, &id).expect("an install job"), &ws.limits, &mut |result| heard += usize::from(matches!(result, WsResult::Heard(_))));
    assert_eq!(heard, 1, "their number is used up");
}

#[test]
fn a_fix_is_an_order_and_the_look_after_it_shows_what_it_changed() {
    use azworkspace_core::server_orders::{program::{Answers, Certificate, Order, Runs}, Seen};
    let (mut ws, id) = server_with_key();
    let door = Arc::new(crate::ws_fakes::SampleDoor::default());
    ws.services.door = door.clone();
    door.mail_server().change(|stand| (stand.runs, stand.answers, stand.certificate) = (Seen::Known(Runs::No), Answers::No, Seen::Known(Certificate::Own)));
    for fix in [Fix::RestartService, Fix::OpenPorts, Fix::GetCertificate] {
        let answer = run(fix_job(&ws, &id, fix).expect("a fix"), &ws.limits);
        assert!(matches!(&answer, WsResult::Fixed { result: Ok(()), .. }), "{answer:?}");
        assert_eq!(apply(&mut ws, answer).jobs.iter().map(WsJob::name).collect::<Vec<_>>(), ["health"]);
    }
    let orders: Vec<&str> = door.mail_server().orders().iter().map(Order::word).collect();
    assert_eq!(orders, ["mail-restart", "mail-get-certificate"]);
    let answer = run(health_job(&ws, &id).expect("a look"), &ws.limits);
    apply(&mut ws, answer);
    let checks = &ws.workspace.server(&id).expect("the server").checks;
    assert!(!checks.is_empty() && checks.iter().all(|check| check.level == Level::Ok), "{checks:?}");
    let other = run(fix_job(&ws, &id, Fix::AddKey).expect("a fix"), &ws.limits);
    assert!(matches!(other, WsResult::Fixed { result: Err(_), .. }));
}

#[test]
fn an_install_that_stopped_keeps_what_the_steps_came_to_and_says_why() {
    let (mut ws, id) = server_with_key();
    let mut install = Install::default();
    install.set(StepId::Download, StepStatus::Done(azworkspace_core::stalwart_plan::StepState::Changed));
    install.set(StepId::Service, StepStatus::Failed(Words::new("azworkspace-ssh-timeout").arg("host", "203.0.113.10")));
    let next = apply(
        &mut ws,
        WsResult::Installed { server: id.clone(), domain: CASE_CONNECT.to_string(), install: Box::new(install), result: Err(Words::new("azworkspace-ssh-timeout").arg("host", "203.0.113.10")) },
    );
    assert!(next.save);
    assert!(ws.notice.is_some());
    let kept = &ws.workspace.server(&id).expect("the server").install;
    assert!(matches!(kept.status(StepId::Service), StepStatus::Failed(_)));
    assert!(matches!(kept.status(StepId::Download), StepStatus::Done(_)));
}

#[test]
fn a_mail_server_that_comes_after_the_lock_down_gets_its_ports() {
    let done = |server: &str| {
        let installed = azworkspace_core::mail_setup::Installed { checks: Vec::new(), keys: Vec::new(), version: azworkspace_core::mail_setup_fake::OLD };
        let found = (HostCheck { report: HostReport::default(), checks: Vec::new() }, SetUp { installed, drift: Vec::new() });
        WsResult::Installed { server: server.to_string(), domain: CASE_CONNECT.to_string(), install: Box::new(Install::default()), result: Ok(Box::new(found)) }
    };
    let (mut ws, id) = server_with_key();
    let next = apply(&mut ws, done(&id));
    assert!(next.save && next.jobs.is_empty(), "no firewall of ours is there");
    crate::ws_orders::ws_orders_test::locked(&mut ws, &id);
    let next = apply(&mut ws, done(&id));
    assert!(next.save);
    assert_eq!(next.jobs.iter().map(WsJob::name).collect::<Vec<_>>(), ["ssh-keys"]);
}

#[test]
fn a_look_at_the_install_becomes_the_rows_of_the_health_page_one_per_server() {
    use azworkspace_core::{drift::RowState, stalwart_plan::{CheckReport, CheckState}};
    let (mut ws, id) = server_with_key();
    let reports = vec![
        (StepId::Download, Ok(CheckReport { state: Some(CheckState::Unchanged), drift: Vec::new(), missing: Vec::new() })),
        (StepId::Service, Ok(CheckReport { state: Some(CheckState::Drift), drift: vec!["unit:/etc/systemd/system/stalwart.service".to_string()], missing: Vec::new() })),
        (StepId::Firewall, Err(Words::new("azworkspace-ssh-timeout").arg("host", "203.0.113.10"))),
    ];
    apply(&mut ws, WsResult::InstallLooked { server: id.clone(), result: Ok(reports.clone()), at: 100 });
    apply(&mut ws, WsResult::InstallLooked { server: id.clone(), result: Ok(reports), at: 200 });
    assert_eq!(ws.drift.len(), 1, "a new look replaces the old one");
    let look = &ws.drift[0];
    assert_eq!(look.at, 200);
    assert_eq!(look.rows[0].state, RowState::Done);
    assert_eq!(look.rows[1].state, RowState::Differs);
    assert!(matches!(look.rows[2].state, RowState::Unknown(_)));
    apply(&mut ws, WsResult::InstallLooked { server: id, result: Err(Words::new("azworkspace-ssh-unreachable").arg("host", "x")), at: 300 });
    assert!(ws.drift[0].failed.is_some());
    assert!(ws.drift[0].rows.is_empty());
}

#[test]
fn a_step_done_again_is_looked_at_again_and_one_that_failed_says_why() {
    let (mut ws, id) = server_with_key();
    let ok = apply(&mut ws, WsResult::StepApplied { server: id.clone(), step: StepId::Service, result: Ok(StepStatus::Done(azworkspace_core::stalwart_plan::StepState::Changed)) });
    assert!(ok.save);
    assert_eq!(ok.jobs.iter().map(WsJob::name).collect::<Vec<_>>(), vec!["look-install"]);
    let bad = apply(&mut ws, WsResult::StepApplied { server: id.clone(), step: StepId::Service, result: Err(Words::new("azworkspace-ssh-timeout").arg("host", "x")) });
    assert!(bad.jobs.is_empty());
    assert!(matches!(ws.workspace.server(&id).expect("the server").install.status(StepId::Service), StepStatus::Failed(_)));
    assert!(ws.notice.is_some());
}

#[test]
fn a_health_look_that_cannot_connect_says_so_on_the_server_and_saves() {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    let id = ws
        .workspace
        .add_server(NewServer { name: "Mail".to_string(), host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] }, &Limits::default())
        .expect("a server")
        .id;
    let next = apply(&mut ws, WsResult::Healthy { server: id.clone(), result: Err(Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.10")), at: 500 });
    assert!(next.save);
    let server = ws.workspace.server(&id).expect("the server");
    assert_eq!(server.checked_at, 500);
    assert_eq!(server.checks.len(), 1);
    assert_eq!(server.checks[0].level, azworkspace_core::checks::Level::Fail);
}

#[test]
fn keeping_the_part_of_a_share_link_in_a_sample_run_touches_no_keyring_and_says_the_name() {
    let name = azworkspace_core::page_link::share_store_name("pag-1");
    let (_, part) = azworkspace_core::page_link::parse_share_link(
        "https://view.example.org/s/9f3a1c#k=1111111111111111111111111111111111111111111111111111111111111111",
        20_833,
        &Limits::default(),
    )
    .expect("a link");
    let job = WsJob::KeepShare { name: name.clone(), part: Some(part), keyring: None };
    assert_eq!(job.name(), "keep-share");
    assert!(!format!("{job:?}").contains("1111"), "the log of a job holds no digit of the link");
    let WsResult::ShareKept { name: kept, result } = run(job, &Limits::default()) else { panic!("a share was kept") };
    assert_eq!(kept, name);
    assert!(result.is_ok());
    let WsResult::ShareKept { result, .. } = run(WsJob::KeepShare { name, part: None, keyring: None }, &Limits::default()) else { panic!("a share was forgotten") };
    assert!(result.is_ok());
}

#[test]
fn a_share_that_could_not_be_kept_takes_the_link_off_its_page_and_says_why() {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::pages_sample::sample_with_pages(), Limits::default(), Services::sample(), None);
    let id = ws.workspace.pages.list.iter().find(|p| p.name == "Product launch").map(|p| p.id.clone()).expect("a page");
    assert!(ws.workspace.page(&id).expect("the page").link.is_some());
    let name = azworkspace_core::page_link::share_store_name(&id);
    let kept = apply(&mut ws, WsResult::ShareKept { name: name.clone(), result: Ok(()) });
    assert!(!kept.save && kept.jobs.is_empty());
    assert!(ws.workspace.page(&id).expect("the page").link.is_some(), "a kept key leaves the link where it is");
    let lost = apply(&mut ws, WsResult::ShareKept { name, result: Err(Words::new("azworkspace-key-store-failed").arg("name", "the key store")) });
    assert!(lost.save);
    assert!(ws.workspace.page(&id).expect("the page").link.is_none(), "no key, so no link");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-key-store-failed"));
}

#[test]
fn a_forgotten_share_of_another_name_changes_no_page() {
    let mut ws = window_with(CASE_CONNECT, Services::sample());
    let before = ws.workspace.clone();
    let next = apply(&mut ws, WsResult::ShareKept { name: "something-else".to_string(), result: Err(Words::new("azworkspace-key-store-failed").arg("name", "x")) });
    assert!(next.save);
    assert_eq!(ws.workspace, before);
}

// ---- the test mail of a new mailbox ----

fn a_password() -> Secret {
    Secret::from_string("valve-ocean-31-quiet".to_string())
}

#[test]
fn a_mailbox_that_was_made_shows_its_password_once_and_has_a_test_mail_sent_with_it() {
    let (mut ws, _id) = server_with_key();
    let next = apply(&mut ws, WsResult::MailboxMade { domain: CASE_CONNECT.to_string(), local: "ben".to_string(), result: Ok(Some(a_password())), ended: None });
    assert!(next.save);
    assert_eq!(next.jobs.iter().map(WsJob::name).collect::<Vec<_>>(), vec!["test-mail"]);
    assert!(matches!(&ws.sheet, Sheet::Password { address, .. } if *address == format!("ben@{CASE_CONNECT}")));
    assert_eq!(ws.mail_test, Some(MailTest { address: format!("ben@{CASE_CONNECT}"), check: None }));
    let shown = format!("{:?}", next.jobs[0]);
    assert!(!shown.contains("valve-ocean"), "the job prints no more than its name: {shown}");
}

#[test]
fn a_mailbox_that_could_not_be_made_and_a_server_with_no_key_send_no_test_mail() {
    let (mut ws, _id) = server_with_key();
    let failed = apply(&mut ws, WsResult::MailboxMade { domain: CASE_CONNECT.to_string(), local: "ben".to_string(), result: Err(Words::new("azworkspace-ssh-timeout").arg("host", "x")), ended: None });
    assert!(failed.jobs.is_empty());
    assert!(ws.notice.is_some());
    assert_eq!(ws.mail_test, None);
    let (mut ws, _id) = with_server();
    let no_key = apply(&mut ws, WsResult::MailboxMade { domain: CASE_CONNECT.to_string(), local: "ben".to_string(), result: Ok(Some(a_password())), ended: None });
    assert!(no_key.jobs.is_empty());
    assert_eq!(ws.mail_test, None);
}

#[test]
fn the_test_mail_runs_against_the_server_and_says_it_arrived() {
    let (ws, id) = server_with_key();
    let way = crate::ws_orders::Way::to(&ws, &id).expect("a way");
    let job = WsJob::TestMail { way, address: "ben@example.org".to_string(), password: a_password() };
    let WsResult::MailTested { address, check } = run(job, &Limits::default()) else { panic!("a test mail was tried") };
    assert_eq!(address, "ben@example.org");
    assert_eq!(check.words.key, "azworkspace-test-mail-ok");
    assert_eq!(check.level, azworkspace_core::checks::Level::Ok);
}

#[test]
fn an_address_that_is_none_is_a_failed_line_with_the_words_of_the_core() {
    let (ws, id) = server_with_key();
    let way = crate::ws_orders::Way::to(&ws, &id).expect("a way");
    let job = WsJob::TestMail { way, address: "Ben Example@example.org".to_string(), password: a_password() };
    let WsResult::MailTested { check, .. } = run(job, &Limits::default()) else { panic!("a test mail was tried") };
    assert_eq!(check.words.key, "azworkspace-test-mail-address-bad");
    assert_eq!(check.level, azworkspace_core::checks::Level::Fail);
}

#[test]
fn what_the_test_mail_found_is_kept_for_its_mailbox_and_goes_to_the_activity() {
    let (mut ws, _id) = server_with_key();
    ws.mail_test = Some(MailTest { address: "ben@example.org".to_string(), check: None });
    let found = azworkspace_core::test_mail::TestMail { address: "ben@example.org".to_string(), tried: azworkspace_core::test_mail::Tried::Late { seconds: 30 } };
    let check = azworkspace_core::test_mail::check_of(&found);
    let other = azworkspace_core::test_mail::check_of(&azworkspace_core::test_mail::TestMail { address: "dora@example.org".to_string(), ..found.clone() });
    apply(&mut ws, WsResult::MailTested { address: "dora@example.org".to_string(), check: other });
    assert_eq!(ws.mail_test.as_ref().and_then(|t| t.check.as_ref()), None, "the line of another mailbox is not this one's");
    apply(&mut ws, WsResult::MailTested { address: "ben@example.org".to_string(), check: check.clone() });
    assert_eq!(ws.mail_test.as_ref().and_then(|t| t.check.clone()), Some(check));
    assert_eq!(ws.activity.len(), 2);
    assert_eq!(ws.activity[0].words.key, "azworkspace-test-mail-late");
}

/// S653: the release cache and the saved zone file are for this user alone.
#[cfg(unix)]
#[test]
fn the_release_cache_and_a_saved_text_are_0600_in_folders_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_release_cache_and_a_saved_text_are_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let releases = base.join("state").join("releases.json");
            keep_releases(&releases, &ReleaseCache::default());
            assert_eq!(mode_bits(&releases), 0o600, "the release cache");
            assert_eq!(mode_bits(releases.parent().unwrap()), 0o700, "its folder");

            let zone = base.join("zones").join("example.org.zone");
            assert_eq!(crate::ws_save::write(&zone, "example.org. IN A 192.0.2.1\n").key, "azworkspace-adv-saved");
            assert_eq!(mode_bits(&zone), 0o600, "the zone file");
            assert_eq!(mode_bits(zone.parent().unwrap()), 0o700, "its folder");
        },
    );
}

#[test]
fn the_list_that_came_before_an_installation_is_the_one_the_window_goes_on_with() {
    let (mut ws, id) = server_with_key();
    let Some(WsJob::Install { lists, .. }) = install_job(&ws, &id) else { panic!("an install job") };
    assert_eq!(lists, ws.services.sample_dns.is_none().then(|| ws.dir.clone()), "a sample run asks nobody");
    let built_in = (*ws.services.approved).clone();
    let release = azworkspace_core::stalwart_plan::Release { stalwart: "v99.0.0".to_string() };
    let list = Approved { serial: 9, release, ..built_in };
    let _next = apply(&mut ws, WsResult::MailList(Box::new(list)));
    assert_eq!((ws.services.approved.serial, ws.services.approved.release.stalwart.as_str()), (9, "v99.0.0"));
}
