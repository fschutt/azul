//! The sheet of the lock down, step by step.

use std::{collections::BTreeSet, path::PathBuf};

use azworkspace_core::{
    admin_model,
    key_store::MemoryKeyStore,
    limits::Limits,
    server_orders::{ports::Row, Known, Number, Port, ServerId},
    ssh_keys::generate_in_store,
    words::Words,
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_orders::{ws_orders_test::signers, LockUi},
};

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    dom.children.as_slice().iter().for_each(|child| texts(child, out));
}

/// The sheet of the first server at this step, and every word on it.
fn at(step: Step) -> (Dom, String) {
    before(step, Then::Nothing)
}

fn before(step: Step, then: Then) -> (Dom, String) {
    let _words = crate::l10n::in_english();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    ws.workspace.servers[0].name = "web".to_string();
    let server = ws.workspace.servers[0].id.clone();
    ws.ssh_ui.lock = Some(LockUi { server: server.clone(), step, then });
    let (title, dom) = sheet(&ws, &RefAny::new(()), &server);
    assert_eq!(title, "azworkspace-lock-title");
    let mut out = Vec::new();
    texts(&dom, &mut out);
    (dom, out.join("\n"))
}

#[test]
fn the_sheet_names_what_closes_before_it_closes() {
    let row = |protocol, number, program: &str, usual, stays| Row { port: Port { protocol, number }, program: program.to_string(), usual, stays };
    let rows = vec![
        row(Protocol::Tcp, 443, "azproxy", Usual::Web, Stays::Open),
        row(Protocol::Tcp, 993, "", Usual::Mail, Stays::Open),
        row(Protocol::Tcp, 5432, "postgres", Usual::Other, Stays::Shut),
        row(Protocol::Udp, 53, "", Usual::Other, Stays::Shut),
    ];
    let program = ProgramThere::Old { says: Words::new("azworkspace-orders-old-program").arg("host", "web").arg("version", "0.0.1"), why: Words::new("azworkspace-orders-file-older").arg("host", "web") };
    let (dom, words) = at(Step::Choose { rows, program, others: BTreeSet::from([OtherFirewall::Ufw]).into_iter().collect() });
    for line in ["443, websites (azproxy)", "993, mail", "5432, postgres", "53/udp", "All other ports close", "ufw also runs there", "version 0.0.1"] {
        assert!(words.contains(line), "{line} is missing in {words}");
    }
    for id in ["workspace-lock-port-0", "workspace-lock-port-3", "workspace-lock-old-program", "workspace-lock-other-firewall", "workspace-lock-down-yes"] {
        assert!(has_id(&dom, id), "{id}");
    }
}

#[test]
fn the_page_says_whether_scripts_run_and_only_an_owner_changes_it() {
    let _words = crate::l10n::in_english();
    let shown = |opens, role| {
        let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
        let known = Known { server: ServerId([7; 32]), last: Number::new(3), changed: Number::NONE };
        let server = &mut ws.workspace.servers[0];
        server.key = Some(generate_in_store(&MemoryKeyStore::new(), "k").unwrap());
        (server.user, server.orders) = ("root".to_string(), TakesOrders::Yes { known, lock: Lock::Down { at: 1 }, opens });
        let server = server.clone();
        ws.ssh_ui.signers.insert(server.id.clone(), signers(role, Role::Owner));
        let (dom, mut out) = (state(&ws, &RefAny::new(()), &server), Vec::new());
        texts(&dom, &mut out);
        (out.join("\n"), has_id(&dom, "workspace-server-scripts-allow"), has_id(&dom, "workspace-server-scripts-refuse"))
    };
    for opens in [KeyOpens::Shell, KeyOpens::ShellForAScript] {
        let (words, allow, refuse) = shown(opens, Role::Owner);
        assert!(words.contains("still accepts scripts") && !allow && refuse, "{words}");
    }
    let (words, allow, refuse) = shown(KeyOpens::OnlyOrders, Role::Owner);
    assert!(words.contains("runs no scripts") && allow && !refuse, "{words}");
    for opens in [KeyOpens::Shell, KeyOpens::OnlyOrders, KeyOpens::ShellForAScript] {
        let (words, allow, refuse) = shown(opens, Role::Admin);
        assert!(!allow && !refuse, "{words}");
    }
}

#[test]
fn the_page_says_that_a_server_kept_an_old_program_and_why() {
    let _words = crate::l10n::in_english();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    let server = ws.workspace.servers[0].clone();
    assert!(!has_id(&state(&ws, &RefAny::new(()), &server), "workspace-server-old-program"));
    let words = |key: &str| Words::new(key).arg("host", "web").arg("version", "0.0.1");
    ws.ssh_ui.old_programs.insert(server.id.clone(), vec![words("azworkspace-orders-old-program"), words("azworkspace-orders-file-older")]);
    let (dom, mut out) = (state(&ws, &RefAny::new(()), &server), Vec::new());
    texts(&dom, &mut out);
    let shown = out.join("\n");
    assert!(has_id(&dom, "workspace-server-old-program") && shown.contains("version 0.0.1") && shown.contains("next release"), "{shown}");
}

#[test]
fn another_computer_that_gives_orders_is_a_warning_and_only_an_owner_takes_it_out() {
    let _words = crate::l10n::in_english();
    let server = admin_model::sample().servers[0].clone();
    let shown = |own, other| {
        let mut out = Vec::new();
        let rows = others(&RefAny::new(()), &server, &signers(own, other));
        rows.iter().for_each(|row| texts(row, &mut out));
        (rows.iter().any(|row| has_id(row, "workspace-signer-out-0")), out.join("\n"))
    };
    let (may, words) = shown(Role::Owner, Role::Admin);
    assert!(may && words.contains("Clara, tower (Administrator)") && !words.contains("Anna"), "{words}");
    let (may, words) = shown(Role::Admin, Role::Owner);
    assert!(!may && words.contains("Clara, tower (Owner)"), "{words}");
}

#[test]
fn the_person_reads_before_the_yes_that_an_install_follows() {
    let choose = || Step::Choose { rows: Vec::new(), program: ProgramThere::Newest, others: Vec::new() };
    for step in [Step::MayBring, choose()] {
        assert!(!has_id(&at(step.clone()).0, "workspace-lock-then"));
        let (dom, words) = before(step, Then::Mail);
        assert!(has_id(&dom, "workspace-lock-then") && words.contains("the mail server is installed"));
    }
}

/// A server that cannot be locked down, for example one with another system, still takes a program when the person says so. The mail server needs the
/// lock down.
#[test]
fn a_program_can_go_to_a_server_that_cannot_be_locked_down() {
    let not = || Step::Not(Words::new("azworkspace-orders-other-machine").arg("host", "web"));
    let install = ProgramsAct::Install { server: "srv".to_string(), program: azworkspace_core::installs::Program::Azci };
    let (dom, _) = before(not(), Then::Programs(install.clone()));
    assert!(has_id(&dom, "workspace-lock-without") && has_id(&dom, "workspace-lock-again"));
    for then in [Then::Nothing, Then::Mail] {
        assert!(!has_id(&before(not(), then).0, "workspace-lock-without"));
    }
    let (_, words) = before(Step::MayBring, Then::Programs(install));
    assert!(words.contains("azci is installed"), "{words}");
}

#[test]
fn a_step_that_waits_offers_nothing_to_press_twice() {
    for step in [Step::Looking, Step::Locking] {
        let (dom, _) = at(step);
        assert!(has_id(&dom, "workspace-sheet-close"));
        assert!(!has_id(&dom, "workspace-lock-down-yes") && !has_id(&dom, "workspace-lock-bring-yes") && !has_id(&dom, "workspace-lock-again"));
    }
    let (dom, words) = at(Step::MayBring);
    assert!(has_id(&dom, "workspace-lock-bring-yes") && words.contains("azlin-root") && words.contains("web"));
    let (dom, words) = at(Step::Not(Words::new("azworkspace-orders-busy").arg("host", "web")));
    assert!(has_id(&dom, "workspace-lock-again") && words.contains("Another change runs on web"));
}
