//! The numbers of the pages and of the runners for the monitor: read from azproxy and azci by a look that nobody asked for, so with the
//! keyrings that never ask the person.

use std::sync::Arc;

use azlin_watch::board::Board;
use azworkspace_core::{
    mesh::MeshBackend,
    metrics::source_other::{page_readings, runner_readings, PageReading, PagesApi, RunnerReading, RunnersApi, WatchApi},
    networks::NetworkKind,
    runs::RunsBackend,
    words::{Outcome, Words},
};

use crate::{ws::Ws, ws_site_backend::SiteBackend, ws_watch::{Boards, Kept, Origin}};

/// The runs that are read for the numbers of the runners.
const RUNS: usize = 200;

/// The pages on the servers of the workspace.
pub(crate) struct Pages {
    site: Arc<dyn SiteBackend>,
    networks: Vec<String>,
    /// Nobody opened the keyring yet: a server whose key is in it cannot be asked, and that says nothing about its pages.
    waits: bool,
    now: u64,
}

impl Pages {
    pub(crate) fn of(ws: &Ws, now: u64) -> Pages {
        let networks = ws.workspace.networks.list.iter().filter(|network| network.kind == NetworkKind::Pages && !network.members.is_empty()).map(|network| network.name.clone()).collect();
        Pages { site: ws.services.for_timer().backends.site, networks, waits: ws.servers_wait_for_keys(), now }
    }
}

impl PagesApi for Pages {
    fn read(&self) -> Outcome<Vec<PageReading>> {
        if self.waits {
            return Ok(Vec::new());
        }
        let (mut out, mut why) = (Vec::<PageReading>::new(), Words::new("azworkspace-gap-pages-none"));
        for network in &self.networks {
            match self.site.every_day(network) {
                // a page in two networks is one line: the first network that has it
                Ok(days) => out.extend(page_readings(&days, self.now).into_iter().filter(|one| !out.iter().any(|had| had.name == one.name)).collect::<Vec<_>>()),
                Err(words) => why = words,
            }
        }
        if out.is_empty() { Err(why) } else { Ok(out) }
    }
}

/// The machines that build and test.
pub(crate) struct Runners {
    mesh: Arc<dyn MeshBackend>,
    runs: Arc<dyn RunsBackend>,
    here: String,
    now: u64,
}

impl Runners {
    pub(crate) fn of(ws: &Ws, now: u64) -> Runners {
        let backends = ws.services.for_timer().backends;
        Runners { mesh: backends.mesh, runs: backends.runs, here: azci::mesh::net::client::hostname(), now }
    }
}

impl RunnersApi for Runners {
    fn read(&self) -> Outcome<Vec<RunnerReading>> {
        let (machines, runs) = (self.mesh.machines(), self.runs.runs(RUNS));
        let list = machines.as_ref().map_or(&[][..], |machines| &machines.list);
        let out = runner_readings(list, runs.as_deref().unwrap_or(&[]), &self.here, self.now);
        match (out.is_empty(), machines, runs) {
            (false, _, _) => Ok(out),
            (true, Err(error), _) => Err(error.words()),
            (true, Ok(_), Err(error)) => Err(error.words()),
            (true, Ok(_), Ok(_)) => Err(Words::new("azworkspace-gap-runners-none")),
        }
    }
}

/// The board of the watch that azci keeps on this computer, or that it is in no network.
type OwnBoard = fn() -> Result<Option<Board>, String>;

/// What the watch of the servers found: in every network of pages, and in the network of azci that this computer is in.
pub(crate) struct Watched {
    pages: Pages,
    own: OwnBoard,
    /// Where the page of the alerts reads them.
    kept: Boards,
}

impl Watched {
    pub(crate) fn of(ws: &Ws) -> Watched {
        let own: OwnBoard = if ws.services.is_real() { azci::mesh::net::alert_net::board } else { || Ok(None) };
        Watched { pages: Pages::of(ws, 0), own, kept: ws.monitor.boards.clone() }
    }
}

impl WatchApi for Watched {
    fn read(&self) -> Outcome<Vec<Board>> {
        let (mut out, mut why) = (Vec::new(), Words::new("azworkspace-gap-watch-none"));
        match (self.own)() {
            Ok(board) => out.extend(board.map(|board| Kept { from: Origin::Here, board })),
            Err(error) => why = Words::new("azworkspace-site-failed").arg("why", error),
        }
        // nobody opened the keyring: the servers are not asked
        let networks = if self.pages.waits { &[][..] } else { &self.pages.networks[..] };
        for network in networks {
            match self.pages.site.alerts(network) {
                Ok(board) => out.push(Kept { from: Origin::Network(network.clone()), board }),
                Err(words) => why = words,
            }
        }
        if out.is_empty() && !self.pages.waits {
            return Err(why);
        }
        let boards = out.iter().map(|one| one.board.clone()).collect();
        self.kept.keep(out);
        Ok(boards)
    }
}

#[cfg(test)]
#[path = "ws_monitor_sources_test.rs"]
mod tests;
