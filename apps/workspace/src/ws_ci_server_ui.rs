//! The card "CI" on the page of a server with azci: the address of a repository, the key that it may miss, what it opens, and the way to the runs.

use azci::workflows_view::Waits;
use azul::prelude::*;
use azul_appkit::l10n::{t, t_args, Arg};
use azworkspace_core::{admin_model::Server, installs::Program};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_ci::CiAct,
    ws_ci_server::{CiServerAct, HostKey, Work},
    ws_look::{button, card, controls, field, heading, muted, plain, primary, say},
};

fn act(act: CiServerAct) -> Act {
    Act::Ci(CiAct::Server(act))
}

fn named(key: &str, name: &str) -> String {
    t_args(key, &[("name", Arg::from(name))])
}

/// The card; none on a server without azci.
pub(crate) fn card_of(ws: &Ws, app: &RefAny, server: &Server) -> Option<Dom> {
    ws.workspace.program_record(&server.id, Program::Azci)?;
    let work = ws.ci_server.on(&server.id);
    let other = || button(app, "azworkspace-ci-server-other", "workspace-ci-server-other", act(CiServerAct::Other));
    let runs = || button(app, "azworkspace-view-runs", "workspace-ci-server-runs", act(CiServerAct::Runs));
    let mut rows = vec![heading(&t("azworkspace-ci-server-title"))];
    let address = |rows: &mut Vec<Dom>| {
        rows.push(field(app, Field::CiRepository, &ws.ci_server.address, "azworkspace-ci-server-repository", "azworkspace-ci-server-repository-placeholder", "workspace-ci-server-repository", "gap: 3px;"));
        rows.push(controls(vec![primary(app, "azworkspace-ci-server-connect", "workspace-ci-server-connect", act(CiServerAct::Find)), runs()]));
    };
    match work {
        Work::Nothing => address(&mut rows),
        Work::Failed(words) => {
            rows.push(plain(&say(words)).with_id("workspace-ci-server-failed"));
            address(&mut rows);
        }
        Work::Fetching(repository) => rows.extend([plain(repository.name()), muted(&t("azworkspace-ci-server-fetching")).with_id("workspace-ci-server-fetching")]),
        Work::NeedsKey { repository, line, host } => {
            rows.push(plain(&named("azworkspace-ci-server-key", repository.name())).with_id("workspace-ci-server-key"));
            rows.extend(crate::ws_sshkeys_ui::public_key(ws, app, line, "-ci-server"));
            let name = ("name", Arg::from(repository.host()));
            match host {
                HostKey::Published => {}
                HostKey::Shown(print) => rows.push(plain(&t_args("azworkspace-ci-server-host-key", &[name, ("print", Arg::from(print.as_str()))])).with_id("workspace-ci-server-host-key")),
                HostKey::NotRead => rows.push(plain(&t_args("azworkspace-ci-server-host-key-not-read", &[name])).with_id("workspace-ci-server-host-key")),
            }
            let page = repository.key_page().map(|page| button(app, &named("azworkspace-ci-server-key-page", repository.host()), "workspace-ci-server-key-page", Act::OpenUrl(page)));
            rows.push(controls(page.into_iter().chain([primary(app, "azworkspace-try-again", "workspace-ci-server-again", act(CiServerAct::Find)), other()]).collect()));
        }
        Work::Found(found) => {
            rows.push(plain(found.repository.name()));
            if found.workflows == 0 {
                rows.push(plain(&t("azworkspace-ci-server-no-workflows")).with_id("workspace-ci-server-no-workflows"));
                rows.push(controls(vec![primary(app, "azworkspace-try-again", "workspace-ci-server-again", act(CiServerAct::Find)), other()]));
            } else {
                let label = if found.proposal.waits() != Waits::No {
                    rows.extend(crate::ws_ci_ui::asked(&found.proposal));
                    "azworkspace-ci-server-allow"
                } else {
                    "azworkspace-ci-server-start"
                };
                rows.push(controls(vec![primary(app, label, "workspace-ci-server-start", act(CiServerAct::Start)), other()]));
            }
        }
        Work::Starting(found) => rows.extend([plain(found.repository.name()), muted(&t("azworkspace-ci-server-starting")).with_id("workspace-ci-server-starting")]),
        Work::Started(repository) => {
            rows.push(plain(&named("azworkspace-ci-server-started", repository.name())).with_id("workspace-ci-server-started"));
            rows.push(controls(vec![primary(app, "azworkspace-view-runs", "workspace-ci-server-runs", act(CiServerAct::Runs)), other()]));
        }
    }
    Some(card("workspace-ci-server", rows))
}
