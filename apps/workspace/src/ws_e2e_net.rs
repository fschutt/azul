//! The scenes of the networks and of the machines behind them: the Pages section with servers that serve the sites (a staged
//! version, a rollout, a server that is behind), the sheets of Deploy, Roll out, Roll back and Preview, the Networks tab and its
//! sheets, the programs on a server and their install, and the mesh of the runners with a machine that wants to join.
//!
//! The machines are the stand-ins of the core crate (`networks_sample::sample_world`, `FakeMesh::sample`, `FakeInstall`), put into
//! the window after it was reset. Nothing here reaches a machine, and the screens say so in words.

use std::sync::Arc;

use azworkspace_core::{
    admin_model::ServerRole,
    groups::day_of,
    installs::{InstallError, Program},
    installs_fake::FakeInstall,
    networks::NetworkKind,
    networks_sample::{sample_world, SAMPLE_SECONDS},
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_backends::stand_in,
    ws_deploy::{DeployAct, DeploySheet},
    ws_e2e::{press, reset},
    ws_mesh::MeshAct,
    ws_networks::{NetworkSheet, NetworksAct},
    ws_nav::Section,
    ws_programs::ProgramsAct,
};

/// The scenes this file makes.
static SCENES: &[&str] = &[
    "net-pages",
    "net-page-detail",
    "net-sheet-deploy",
    "net-sheet-folder-pages",
    "net-sheet-folder-new",
    "net-sheet-folder-wordpress",
    "net-sheet-rollout",
    "net-sheet-rollback",
    "net-sheet-preview",
    "net-sheet-preview-links",
    "net-networks",
    "net-sheet-network-new",
    "net-sheet-network-add",
    "net-server-programs",
    "net-sheet-install",
    "net-sheet-install-failed",
    "net-runners",
    "net-sheet-request",
];

/// The folder of a website that AzDrive sends in the scenes.
const FOLDER: &str = "/home/anna/Sites/Garden shop";

/// The folder of a WordPress that is not set up yet: the stand-in servers know it by the word in its name.
const WORDPRESS: &str = "/home/anna/Sites/garden-wordpress";

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The window on the sample with networks and the stand-in machines that match it, on `tab` of `section`.
fn start(ws: &mut Ws, section: Section, tab: usize) {
    let (workspace, machines) = sample_world();
    reset(ws, workspace);
    stand_in(ws, machines);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    ws.open_section(section);
    ws.tab = tab;
}

/// The id of the page with this name.
fn page(ws: &Ws, name: &str) -> String {
    ws.workspace.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).unwrap_or_default()
}

/// The id of the network of pages with this name.
fn network(ws: &Ws, name: &str) -> String {
    ws.workspace.networks_of_kind(NetworkKind::Pages).iter().find(|n| n.name == name).map(|n| n.id.clone()).unwrap_or_default()
}

/// The id of the first server that has the mail role: it has no program yet, and its host key is confirmed.
fn mail_server(ws: &mut Ws) -> String {
    let id = ws.workspace.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).unwrap_or_default();
    if let Some(server) = ws.workspace.server_mut(&id) {
        if server.host_key.is_none() {
            server.host_key = Some("SHA256:c2FtcGxlLWhvc3Qta2V5LW9mLXRoZS1zZXJ2ZXI".to_string());
        }
    }
    id
}

/// Opens a sheet of the calls to the machines as its button does.
fn open(ws: &mut Ws, sheet: DeploySheet) {
    press(ws, Act::Deploy(DeployAct::Sheet(sheet)));
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "net-pages" => {
            start(ws, Section::Pages, 0);
            ws.pages_ui.page = Some(page(ws, "Company site"));
        }
        "net-page-detail" => {
            start(ws, Section::Pages, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            if ws.phone {
                ws.sheet = crate::ws::Sheet::Pages(crate::ws_pages::PageSheet::Page { id });
            }
        }
        "net-sheet-deploy" => {
            start(ws, Section::Pages, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            open(ws, DeploySheet::Deploy { page: id });
            ws.deploy_ui.drafts.path = "./site".to_string();
        }
        // a folder that AzDrive sent: which page it goes to, a page of its own, and a WordPress that is not set up yet
        "net-sheet-folder-pages" => {
            start(ws, Section::Pages, 0);
            press(ws, Act::Deploy(DeployAct::Folder(FOLDER.to_string())));
        }
        "net-sheet-folder-new" => {
            start(ws, Section::Pages, 0);
            press(ws, Act::Deploy(DeployAct::Folder(FOLDER.to_string())));
            press(ws, Act::Deploy(DeployAct::NewPage(FOLDER.to_string())));
        }
        "net-sheet-folder-wordpress" => {
            start(ws, Section::Pages, 0);
            press(ws, Act::Deploy(DeployAct::Folder(WORDPRESS.to_string())));
            press(ws, Act::Deploy(DeployAct::NewPage(WORDPRESS.to_string())));
        }
        "net-sheet-rollout" => {
            start(ws, Section::Pages, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            open(ws, DeploySheet::Rollout { page: id });
        }
        "net-sheet-rollback" => {
            start(ws, Section::Pages, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            open(ws, DeploySheet::RollBack { page: id });
        }
        "net-sheet-preview" => {
            start(ws, Section::Pages, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            open(ws, DeploySheet::Preview { page: id });
        }
        "net-sheet-preview-links" => {
            start(ws, Section::Pages, 0);
            let id = page(ws, "Company site");
            ws.pages_ui.page = Some(id.clone());
            open(ws, DeploySheet::Preview { page: id });
            press(ws, Act::Deploy(DeployAct::Preview));
        }
        "net-networks" => {
            start(ws, Section::Pages, 0);
            ws.tab = ws.views().len() - 1;
        }
        "net-sheet-network-new" => {
            start(ws, Section::Pages, 0);
            ws.tab = ws.views().len() - 1;
            press(ws, Act::Networks(NetworksAct::Sheet(NetworkSheet::New { kind: NetworkKind::Pages })));
            ws.networks_ui.drafts.name = "edge-2".to_string();
        }
        "net-sheet-network-add" => {
            start(ws, Section::Pages, 0);
            ws.tab = ws.views().len() - 1;
            let id = network(ws, "edge");
            ws.networks_ui.open = Some(id.clone());
            press(ws, Act::Networks(NetworksAct::Sheet(NetworkSheet::AddServer { id })));
        }
        "net-server-programs" => {
            start(ws, Section::Servers, 0);
            ws.server_open = Some(mail_server(ws));
        }
        "net-sheet-install" => {
            start(ws, Section::Servers, 0);
            let server = mail_server(ws);
            ws.server_open = Some(server.clone());
            press(ws, Act::Programs(ProgramsAct::Install { server, program: Program::Azproxy }));
        }
        "net-sheet-install-failed" => {
            start(ws, Section::Servers, 0);
            let server = mail_server(ws);
            ws.server_open = Some(server.clone());
            let install = FakeInstall::new();
            install.fail_at(3, InstallError::Failed { step: Some(3), text: "the service did not start".to_string() });
            ws.services.backends.install = Arc::new(install);
            press(ws, Act::Programs(ProgramsAct::Install { server, program: Program::Azproxy }));
        }
        "net-runners" => {
            start(ws, Section::Runners, crate::ws_monitor::tab_of(Section::Runners, crate::ws_nav::View::Runners).unwrap_or(0));
            press(ws, Act::Mesh(MeshAct::Look));
        }
        "net-sheet-request" => {
            start(ws, Section::Runners, crate::ws_monitor::tab_of(Section::Runners, crate::ws_nav::View::Runners).unwrap_or(0));
            press(ws, Act::Mesh(MeshAct::Look));
            if let Some(id) = ws.mesh_ui.requests.first().map(|r| r.id.clone()) {
                press(ws, Act::Mesh(MeshAct::OpenRequest(id)));
            }
        }
        other => return Err(format!("no scene named {other} among the scenes of the networks")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_net_test.rs"]
mod ws_e2e_net_test;
