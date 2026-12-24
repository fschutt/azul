//! Writes the `workspace.json` of a test bed: one owner, one server at a loopback port that runs a proxy, and the network it is in. The
//! two-person run of the approval of pages starts AzWorkspace on it (`apps/workspace/scripts/page_approval_e2e.sh`).
//!
//! `pages_workspace DIR HOST PORT USER PROXY NETWORK`

use std::{path::Path, process::ExitCode};

use azworkspace_core::{
    admin_model::{save, NewServer, Role, ServerRole, Workspace},
    installs::{Program, ProgramRecord},
    limits::Limits,
    networks::NetworkKind,
    pages::PagesCtx,
    words::Words,
};

fn make(dir: &Path, host: &str, port: u16, user: &str, proxy: &str, network: &str) -> Result<(), Words> {
    let limits = Limits::default();
    let mut ws = Workspace { name: "Test".to_string(), ..Workspace::default() };
    ws.onboarding.stage = azworkspace_core::admin_model::Stage::Finished;
    ws.add_domain("example.org", &limits)?;
    ws.add_person_with_mail("Ada Admin", "ada", "example.org", Role::Owner, &limits)?;
    let server = ws.add_server(NewServer { name: proxy.to_string(), host: host.to_string(), port, user: user.to_string(), roles: vec![ServerRole::Pages] }, &limits)?.id;
    if let Some(entry) = ws.server_mut(&server) {
        entry.programs.push(ProgramRecord { program: Program::Azproxy, name: proxy.to_string(), version: "azproxy".to_string(), at: 0 });
    }
    let c = PagesCtx { actor: "ada@example.org", today: 20_000, limits: &limits };
    let id = ws.add_network(&c, network, NetworkKind::Pages)?.id;
    ws.set_network_member(&c, &id, &server, true)?;
    save(dir, &ws, &limits)
}

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [dir, host, port, user, proxy, network] = words.as_slice() else {
        eprintln!("pages_workspace DIR HOST PORT USER PROXY NETWORK");
        return ExitCode::from(64);
    };
    let Ok(port) = port.parse() else {
        eprintln!("{port} is no port");
        return ExitCode::from(64);
    };
    match make(Path::new(dir), host, port, user, proxy, network) {
        Ok(()) => ExitCode::SUCCESS,
        Err(words) => {
            eprintln!("{words:?}");
            ExitCode::FAILURE
        }
    }
}
