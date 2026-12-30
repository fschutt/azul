//! The sheet of the lock down of a server, and the line about it on the page of the server.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{KeyOpens, Lock, Server, TakesOrders},
    checks::Level,
    server_orders::{
        accounts::Opens,
        ports::{firewall_name, Row, Stays, Usual},
        signers::{Digest, Role, Signers},
        OtherFirewall, ProgramThere, Protocol,
    },
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_key_work::KeyAct,
    ws_look::{button, controls, danger, line_row, muted, plain, primary, say},
    ws_orders::{opens_noted, runs_without_scripts, LockAct, Step, Then},
    ws_programs::ProgramsAct,
    ws_runners_ui::switch,
    ws_sshkeys::SshAct,
};

fn act(a: LockAct) -> Act {
    Act::Ssh(SshAct::Key(KeyAct::Lock(a)))
}

fn cancel(app: &RefAny) -> Dom {
    button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet)
}

fn host(server: &Server) -> [(&'static str, Arg); 1] {
    [("server", Arg::from(server.name.as_str()))]
}

/// `443, website (azproxy)`.
fn row_text(row: &Row) -> String {
    let number = match row.port.protocol {
        Protocol::Tcp => row.port.number.to_string(),
        Protocol::Udp => format!("{}/udp", row.port.number),
    };
    let usual = match row.usual {
        Usual::Web => Some(t("azworkspace-lock-usual-web")),
        Usual::Mail => Some(t("azworkspace-lock-usual-mail")),
        Usual::Other => None,
    };
    let program = (!row.program.is_empty()).then(|| row.program.clone());
    match (usual, program) {
        (Some(usual), Some(program)) => format!("{number}, {usual} ({program})"),
        (Some(one), None) | (None, Some(one)) => format!("{number}, {one}"),
        (None, None) => number,
    }
}

/// What starts by itself after the lock down.
fn after(then: &Then) -> Option<Dom> {
    let words = match then {
        Then::Nothing | Then::Adopt => return None,
        Then::Mail => t("azworkspace-lock-then-mail"),
        Then::Programs(act) => {
            let names: Vec<&str> = match act {
                ProgramsAct::Install { program, .. } => vec![program.bin()],
                ProgramsAct::InstallMany { programs, .. } => programs.iter().map(|program| program.bin()).collect(),
                ProgramsAct::Show | ProgramsAct::Done | ProgramsAct::OpenNetworks => return None,
            };
            t_args("azworkspace-lock-then-programs", &[("programs", Arg::from(names.join(", ")))])
        }
    };
    Some(plain(&words).with_id("workspace-lock-then"))
}

/// The lines to tick, and what the button does with the rest.
fn choose(app: &RefAny, server: &Server, rows: &[Row], program: &ProgramThere, others: &[OtherFirewall], then: &Then) -> Vec<Dom> {
    let mut lines = vec![plain(&t_args("azworkspace-lock-choose", &host(server))), muted(&t_args("azworkspace-lock-ssh", &[("port", Arg::from(server.port.to_string()))]))];
    for (i, row) in rows.iter().enumerate() {
        let is_open = match row.stays {
            Stays::Open => true,
            Stays::Shut => false,
        };
        lines.push(switch(app, &format!("workspace-lock-port-{i}"), &row_text(row), is_open, act(LockAct::Turn(row.port)), true));
    }
    lines.push(plain(&t("azworkspace-lock-effect")));
    lines.extend(after(then));
    match program {
        ProgramThere::Newest => {}
        ProgramThere::Old { says, why } => lines.push(muted(&format!("{} {}", say(says), say(why))).with_id("workspace-lock-old-program")),
    }
    for other in others {
        lines.push(muted(&t_args("azworkspace-lock-other-firewall", &[("name", Arg::from(firewall_name(*other)))])).with_id("workspace-lock-other-firewall"));
    }
    lines.push(controls(vec![cancel(app), danger(app, "azworkspace-lock-yes", "workspace-lock-down-yes", act(LockAct::Down(server.id.clone())))]));
    lines
}

/// The sheet: its title and what stands in it.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, id: &str) -> (&'static str, Dom) {
    let lock = ws.ssh_ui.lock.as_ref().filter(|lock| lock.server == id);
    let then = lock.map_or(&Then::Nothing, |lock| &lock.then);
    let lines = match (ws.workspace.server(id), lock.map(|lock| &lock.step)) {
        (Some(server), Some(Step::MayBring)) => {
            let mut lines = vec![plain(&t_args("azworkspace-lock-bring", &host(server)))];
            lines.extend(after(then));
            lines.push(controls(vec![cancel(app), primary(app, "azworkspace-button-next", "workspace-lock-bring-yes", act(LockAct::Bring(server.id.clone())))]));
            lines
        }
        (Some(server), Some(Step::Looking)) => vec![plain(&t_args("azworkspace-lock-looking", &host(server))), controls(vec![cancel(app)])],
        (Some(server), Some(Step::Choose { rows, program, others })) => choose(app, server, rows, program, others, then),
        (Some(server), Some(Step::Locking)) => vec![plain(&t_args("azworkspace-lock-working", &host(server))), controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)])],
        (Some(server), Some(Step::Not(words))) => {
            let mut buttons = vec![cancel(app)];
            match then {
                // the program may run on another system, or for a login that is not root
                Then::Programs(_) => buttons.push(danger(app, "azworkspace-lock-without", "workspace-lock-without", act(LockAct::Without(server.id.clone())))),
                Then::Nothing | Then::Mail | Then::Adopt => {}
            }
            buttons.push(primary(app, "azworkspace-try-again", "workspace-lock-again", act(LockAct::Ask(server.id.clone()))));
            vec![plain(&say(words)).with_id("workspace-lock-not"), controls(buttons)]
        }
        // the server is gone, or the person signed out in between
        (None, _) | (Some(_), None) => vec![controls(vec![cancel(app)])],
    };
    ("azworkspace-lock-title", pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", lines).with_id("workspace-lock-down"))
}

/// Whether the server is locked down, for its page. A server that is locked down still says that it takes scripts, as long as a part of this app sends
/// some there. The button changes what the key of this computer opens; only an owner gets the shell back, so only an owner is asked.
pub(crate) fn state(ws: &Ws, app: &RefAny, server: &Server) -> Dom {
    let is_owner = ws.ssh_ui.signers.get(&server.id).is_some_and(|signers| signers.role() == Role::Owner);
    let press = |label: &str, id: &str, opens: Opens| button(app, label, id, act(LockAct::KeyOpens { server: server.id.clone(), opens }));
    let change = match opens_noted(ws, &server.id) {
        KeyOpens::OnlyOrders if is_owner => Some(press("azworkspace-lock-scripts-allow", "workspace-server-scripts-allow", Opens::Shell)),
        KeyOpens::Shell | KeyOpens::ShellForAScript if runs_without_scripts(ws, &server.id) => Some(press("azworkspace-lock-scripts-refuse", "workspace-server-scripts-refuse", Opens::OnlyOrders)),
        KeyOpens::OnlyOrders | KeyOpens::Shell | KeyOpens::ShellForAScript => None,
    };
    let key = match server.orders {
        TakesOrders::NotYet | TakesOrders::Yes { lock: Lock::Open, .. } => "azworkspace-lock-state-open",
        TakesOrders::Yes { lock: Lock::Down { .. }, opens: KeyOpens::Shell | KeyOpens::ShellForAScript, .. } => "azworkspace-lock-state-down",
        TakesOrders::Yes { lock: Lock::Down { .. }, opens: KeyOpens::OnlyOrders, .. } => "azworkspace-lock-state-orders",
    };
    let mut parts = vec![muted(&t(key)).with_id("workspace-server-lock-state")];
    parts.extend(change);
    match ws.ssh_ui.old_programs.get(&server.id) {
        None => controls(parts),
        Some(old) => {
            let old = old.iter().map(say).collect::<Vec<_>>().join(" ");
            pieces::column("gap: 4px; min-width: 0px;", vec![controls(parts), muted(&old).with_id("workspace-server-old-program")])
        }
    }
}

/// The start of the digest of a key in groups of four, as two people read it to each other.
fn print(key: Digest) -> String {
    let digits: Vec<char> = key.to_string().chars().take(20).collect();
    digits.chunks(4).map(|group| group.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// The other computers that may give orders to the server. This app has let none of them in, so each is a warning until an owner takes it out.
pub(crate) fn others(app: &RefAny, server: &Server, signers: &Signers) -> Vec<Dom> {
    let mut rows = Vec::new();
    for (i, entry) in signers.unknown().enumerate() {
        let role = t(match entry.role {
            Role::Owner => "azworkspace-role-owner",
            Role::Admin => "azworkspace-role-admin",
        });
        let key = entry.key.print();
        let words = t_args("azworkspace-signers-unknown", &[("name", Arg::from(entry.name.as_str())), ("role", Arg::from(role)), ("key", Arg::from(print(key)))]);
        let take_out = || danger(app, "azworkspace-signers-take-out", &format!("workspace-signer-out-{i}"), act(LockAct::TakeOut { server: server.id.clone(), key }));
        let end = match signers.role() {
            Role::Owner => vec![take_out()],
            Role::Admin => Vec::new(),
        };
        rows.push(line_row(&format!("workspace-signer-{i}"), Level::Warn, "", &words, end));
    }
    rows.extend(signers.last_by().map(|name| muted(&t_args("azworkspace-signers-last", &[("name", Arg::from(name))])).with_id("workspace-signers-last")));
    rows
}

#[cfg(test)]
#[path = "ws_orders_ui_test.rs"]
mod ws_orders_ui_test;
