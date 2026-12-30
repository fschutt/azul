use azworkspace_core::{admin_model::sample, limits::Limits, networks_sample::sample_with_networks};

use super::*;
use crate::ws::Services;

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/nonexistent"), sample(), Limits::default(), Services::sample(), None)
}

/// Finding 2 of the second review: the lid was closed for ten seconds while a relay was switched on. The server sent through the relay, and
/// the file here said "direct" for ever, because the job that writes it was thrown away with the others.
#[test]
fn a_sign_out_keeps_the_writes_and_lets_go_of_the_rest() {
    let mut ws = window();
    let keep = |name: &str| std::path::PathBuf::from("/nonexistent").join(name);
    let mut next = Next::default();
    next.jobs.push(WsJob::Mail(Box::new(crate::ws_mail_work::Job::Relay(crate::ws_mail_relay::Job::Keep { path: keep("relay"), text: String::new() }))));
    next.jobs.push(WsJob::MakeKey { label: "a key".to_string(), keyring: None });
    next.jobs.push(WsJob::Mail(Box::new(crate::ws_mail_work::Job::Port25(crate::ws_port25::Job::Keep { path: keep("port25"), text: String::new() }))));
    (ws.vm.ending, ws.vm.loaded) = (Some(3), true);
    hold_back(&mut ws, &mut next);
    assert_eq!(next.jobs.len(), 2, "no work that needs a key or asks a server");
    assert!(next.jobs.iter().all(|job| after_sign_out(job) == AfterSignOut::Goes));
    // the order is in the journal: the next sign-in reads it and goes on. One that is being sent is not sent twice
    assert_eq!((ws.vm.ending, ws.vm.loaded), (Some(3), false));
}

/// The work was thrown away without a word: nobody knew that the test mail, or the new key of the server, had not come to its end.
#[test]
fn what_a_sign_out_ends_is_in_the_activity_and_told_with_the_next_sign_in() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let server = ws.workspace.servers[0].id.clone();
    let look = crate::ws_jobs::releases_job(&ws);
    let mut next = Next { jobs: vec![WsJob::MakeKey { label: "a key".to_string(), keyring: None }, WsJob::MakeKey { label: "another".to_string(), keyring: None }, look], ..Next::nothing() };
    hold_back(&mut ws, &mut next);
    assert!(next.jobs.is_empty());
    assert_eq!(ws.left_off, [Left::Keys], "a look comes by itself, and one kind is told once");
    assert_eq!(ws.activity.iter().filter(|line| line.words == Left::Keys.words()).count(), 2);
    ws.notice = None;
    ws.tell_left();
    assert_eq!(ws.notice, Some(Left::Keys.words()));
    ws.notice = None;
    ws.tell_left();
    assert_eq!(ws.notice, None, "once");
    // the move of a server to its new key was written down before it began: it may be asked for again
    ws.ssh_ui.upgrading.push(server.clone());
    let services = ws.services.clone();
    let target = azworkspace_core::ssh::Target { host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), key_path: std::path::PathBuf::from("k"), known_hosts: std::path::PathBuf::from("h") };
    let key = crate::ws_e2e::made_key();
    let mut next = Next { jobs: vec![WsJob::Ssh(Box::new(SshJob::Upgrade { server, target, current: key, stays: Vec::new(), services, keyring: None }))], ..Next::nothing() };
    hold_back(&mut ws, &mut next);
    assert!(next.jobs.is_empty() && ws.ssh_ui.upgrading.is_empty());
}

/// "Update all" was at its first network: the others were forgotten without a word. And a purchase whose answer was lost was not looked
/// at again after the next sign-in.
#[test]
fn a_sign_out_tells_of_the_updates_that_were_to_follow() {
    let mut ws = Ws::with(std::path::PathBuf::from("/nonexistent"), sample_with_networks(), Limits::default(), Services::sample(), None);
    ws.buy.loaded = true;
    ws.lock();
    assert_eq!((ws.left_off.as_slice(), ws.buy.loaded), ([].as_slice(), false));
    let network = ws.workspace.networks.list[0].id.clone();
    ws.fleet_ui.later.push(network);
    ws.lock();
    assert_eq!(ws.left_off, [Left::Update]);
}

/// The buttons of a page stayed grey, and the sheet of a new mailbox said for ever that the test mail was on its way.
#[test]
fn what_a_screen_waited_for_is_let_go() {
    let mut ws = window();
    ws.requests_ui.busy = true;
    ws.mail_test = Some(crate::ws::MailTest { address: "ada@example.org".to_string(), check: None });
    let target = azworkspace_core::ssh::Target { host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), key_path: std::path::PathBuf::from("k"), known_hosts: std::path::PathBuf::from("h") };
    let mail = WsJob::TestMail { target, address: "ada@example.org".to_string(), password: azworkspace_core::stalwart_plan::Secret::from_string("x".to_string()), services: ws.services.clone() };
    let look = crate::ws_actions::reduce(&mut ws, crate::ws_actions::Act::Requests(crate::ws_requests::RequestsAct::Look)).into_iter().find_map(|effect| match effect {
        crate::ws_actions::Effect::Job(job) => Some(*job),
        _ => None,
    });
    let look = look.expect("a look");
    ws.left_off.clear();
    let mut next = Next { jobs: vec![mail, look], ..Next::nothing() };
    hold_back(&mut ws, &mut next);
    assert!(next.jobs.is_empty() && !ws.requests_ui.busy && ws.mail_test.is_none());
    assert_eq!(ws.left_off, [Left::TestMail]);
}

/// A server that had only the mail on it was told to be on the list of azproxy still.
#[test]
fn an_ended_server_without_azproxy_is_on_no_list() {
    let ws = window();
    let has_none = |id: &str| !ws.workspace.has_program(id, azworkspace_core::installs::Program::Azproxy);
    let server = ws.workspace.servers.iter().find(|server| has_none(&server.id)).expect("a server without azproxy");
    let job = crate::ws_host_fleet::forget_job(&ws, &server.id).expect("its host key goes");
    assert_eq!(after_sign_out(&job), AfterSignOut::Goes);
}

/// Every sentence exists, in both languages.
#[test]
fn each_kind_has_its_sentence() {
    const ALL: [Left; 19] = [
        Left::ServerCheck,
        Left::HostKey,
        Left::MailServer,
        Left::Mailbox,
        Left::TestMail,
        Left::Names,
        Left::Keys,
        Left::Drive,
        Left::Settings,
        Left::Order,
        Left::Page,
        Left::Install,
        Left::Update,
        Left::Servers,
        Left::Listed,
        Left::MailboxPassword,
        Left::SitePassword,
        Left::SiteKey,
        Left::Invitation,
    ];
    let said = || ALL.map(|left| azul_appkit::l10n::t(&left.words().key));
    let english = {
        let _words = crate::l10n::in_english();
        said()
    };
    let german = {
        let _words = azul_appkit::l10n::keep_in(&crate::l10n::sources(), "de-DE");
        said()
    };
    for (n, sentence) in english.iter().enumerate() {
        assert!(!sentence.starts_with("azworkspace-") && !german[n].starts_with("azworkspace-") && *sentence != german[n], "{sentence} {}", german[n]);
        assert_eq!(english.iter().filter(|other| *other == sentence).count(), 1, "{sentence}");
    }
}
