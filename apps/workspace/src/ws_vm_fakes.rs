//! The outside world of "Add server": the list of the servers that an earlier version ordered, and, in a sample run, the simulators of
//! the companies they are at. The key store is the one of the services of the window (`Services::keyring`).
//!
//! A run for users has the list in the folder of the workspace. A `--sample` run and the scenes have one in memory and the web of the
//! testbeds: four simulators that know the servers of an account and delete them. Nothing here reaches a real provider.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use azul_storage::transport::{HttpCall, HttpReply, Transport};
use azworkspace_core::{
    registrar::{FileJournal, JournalStore, MemoryJournal},
    vm::{
        model::ProviderId,
        ordered::{self, VmJournal, VmJournalFile, JOURNAL_FILE},
    },
    words::Outcome,
};
use azworkspace_testbeds::{
    net::VirtualNet,
    vm_sim::{Dialect, VmSim},
};

/// Where a lost call is lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lose {
    /// The call never reaches the other side: nothing happens.
    Before,
    /// The other side handles the call and the answer never comes back.
    After,
}

/// The web of a sample run for the companies: the simulators at the real host names.
#[derive(Clone)]
pub(crate) struct VmWorld {
    net: VirtualNet,
    hetzner: VmSim,
    vultr: VmSim,
    digitalocean: VmSim,
    linode: VmSim,
}

impl Default for VmWorld {
    fn default() -> VmWorld {
        VmWorld::new()
    }
}

impl VmWorld {
    /// Four accounts with no server.
    pub(crate) fn new() -> VmWorld {
        let net = VirtualNet::new();
        let make = |dialect: Dialect| {
            let sim = VmSim::new(dialect);
            net.add(dialect.host(), Arc::new(sim.clone()));
            sim
        };
        let hetzner = make(Dialect::Hetzner);
        let vultr = make(Dialect::Vultr);
        let digitalocean = make(Dialect::DigitalOcean);
        let linode = make(Dialect::Linode);
        VmWorld { net, hetzner, vultr, digitalocean, linode }
    }

    /// The account simulator of `provider` (none for BuyVM, which has no programming interface).
    pub(crate) fn sim(&self, provider: ProviderId) -> Option<&VmSim> {
        match provider {
            ProviderId::Hetzner => Some(&self.hetzner),
            ProviderId::Vultr => Some(&self.vultr),
            ProviderId::DigitalOcean => Some(&self.digitalocean),
            ProviderId::Linode => Some(&self.linode),
            ProviderId::BuyVm => None,
        }
    }

    /// Whether `url` is at one of the hosts of the simulators.
    pub(crate) fn serves(url: &str) -> bool {
        let Some((_, host, _, _)) = azworkspace_testbeds::net::split_url(url) else { return false };
        Dialect::all().iter().any(|dialect| dialect.host() == host)
    }
}

impl Transport for VmWorld {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.net.send(call)
    }
}

/// Where the lists of the servers are.
#[derive(Clone)]
enum Lists {
    /// A file in the folder of each workspace of this computer.
    Files,
    /// The one of a sample run.
    Memory(Arc<dyn JournalStore>),
}

/// What the servers of an earlier version touch besides the web: copied into each job.
#[derive(Clone)]
pub(crate) struct VmServices {
    lists: Lists,
    /// Held while a worker changes the list.
    pub(crate) lock: Arc<Mutex<()>>,
    /// The simulators of a sample run; `None` in a run for users.
    pub(crate) world: Option<VmWorld>,
}

impl VmServices {
    /// The real world: the files.
    pub(crate) fn real() -> VmServices {
        VmServices { lists: Lists::Files, lock: Arc::default(), world: None }
    }

    /// The stand-ins: a list in memory, and `world`.
    pub(crate) fn sample(world: VmWorld) -> VmServices {
        VmServices { lists: Lists::Memory(Arc::new(MemoryJournal::new())), lock: Arc::default(), world: Some(world) }
    }

    /// The list of the workspace in `dir`, or the one in memory of a sample run.
    pub(crate) fn journal_in(&self, dir: &Path) -> Arc<dyn JournalStore> {
        match &self.lists {
            Lists::Files => Arc::new(FileJournal::new(&dir.join(JOURNAL_FILE))),
            Lists::Memory(list) => list.clone(),
        }
    }

    /// The lists of every account of this computer, whose folders are in `home`, with the one of the workspace in `dir`: a token of the
    /// key store is shared by all of them.
    ///
    /// # Errors
    ///
    /// One of them cannot be read.
    pub(crate) fn lists_of(&self, home: &Path, dir: &Path) -> Outcome<Vec<VmJournalFile>> {
        let own = VmJournal::new(self.journal_in(dir).as_ref()).read()?;
        let mut all = match self.lists {
            Lists::Files => ordered::lists_in(home)?,
            Lists::Memory(_) => Vec::new(),
        };
        all.push(own);
        Ok(all)
    }
}

#[cfg(test)]
#[path = "ws_vm_fakes_test.rs"]
mod tests;
