//! The outside world of "Get a server": the file the journal of the orders is kept in, the clock,
//! and, in a sample run, the simulators of the hosting companies. The key store the token is kept in
//! is the one of the services of the window (`Services::keyring`).
//!
//! A run for users has the journal in the folder of the workspace and the real clock. A `--sample`
//! run and the scenes have a journal in memory, a clock that only counts, and the web of the
//! testbeds: four simulators with the programming interfaces of Hetzner, Vultr, DigitalOcean and
//! Linode and the public order pages of BuyVM. Only the ledger of a simulator "bills". Nothing here
//! reaches a real provider.

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};
use azworkspace_core::{
    registrar::{FileJournal, JournalStore, MemoryJournal},
    timing::{CountingPace, Pace, SystemPace},
    vm::model::ProviderId,
};
use azworkspace_testbeds::{
    buyvm_sim::{self, BuyVmSim},
    net::VirtualNet,
    vm_sim::{Dialect, VmSim},
};

/// The token every simulator accepts: what a scene types into the field of the token.
pub(crate) const SAMPLE_VM_TOKEN: &str = azworkspace_testbeds::vm_sim::TOKEN;

/// The name of the file the journal of the orders is kept in, in the folder of the workspace.
pub(crate) const JOURNAL_FILE: &str = "vm-orders.json";

/// Where a lost call is lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lose {
    /// The call never reaches the provider: no server is made.
    Before,
    /// The provider handles the call and the answer never comes back: the server is made.
    After,
}

/// The web of a sample run for the hosting companies: the simulators at the real host names, and a
/// way to lose the next create call.
#[derive(Clone)]
pub(crate) struct VmWorld {
    net: VirtualNet,
    hetzner: VmSim,
    vultr: VmSim,
    digitalocean: VmSim,
    linode: VmSim,
    buyvm: BuyVmSim,
    lose: Arc<Mutex<Option<Lose>>>,
}

impl Default for VmWorld {
    fn default() -> VmWorld {
        VmWorld::new()
    }
}

impl VmWorld {
    /// Four accounts with the sample catalog and the shop of BuyVM with everything out of stock.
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
        let buyvm = BuyVmSim::new();
        net.add(buyvm_sim::HOST, Arc::new(buyvm.clone()));
        VmWorld { net, hetzner, vultr, digitalocean, linode, buyvm, lose: Arc::new(Mutex::new(None)) }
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

    /// The host key the order's cloud-config gave the server at `host`, at any of the four
    /// simulators. `None`: no such server, or its order carried no user data.
    pub(crate) fn host_key_at(&self, host: &str) -> Option<String> {
        [&self.hetzner, &self.vultr, &self.digitalocean, &self.linode].into_iter().find_map(|sim| sim.servers().into_iter().find(|s| s.ipv4 == host).and_then(|s| s.host_key))
    }

    /// The shop of BuyVM.
    pub(crate) fn shop(&self) -> &BuyVmSim {
        &self.buyvm
    }

    /// The next call that creates a server is lost, one way or the other.
    pub(crate) fn lose_next_create(&self, lose: Lose) {
        *self.lose.lock().unwrap_or_else(PoisonError::into_inner) = Some(lose);
    }

    /// Whether `url` is at one of the hosts of the simulators.
    pub(crate) fn serves(url: &str) -> bool {
        let Some((_, host, _, _)) = azworkspace_testbeds::net::split_url(url) else { return false };
        host == buyvm_sim::HOST || Dialect::all().iter().any(|d| d.host() == host)
    }

    /// Whether the call is the one that makes a server: a POST to the path of the dialect.
    fn is_create(call: &HttpCall) -> bool {
        let path = call.url.split('?').next().unwrap_or_default();
        call.method == Method::Post && Dialect::all().iter().any(|d| path.ends_with(d.create_path()) && path.contains(d.host()))
    }
}

impl Transport for VmWorld {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        if VmWorld::is_create(call) {
            let lose = self.lose.lock().unwrap_or_else(PoisonError::into_inner).take();
            match lose {
                Some(Lose::Before) => return Err("connection refused".to_string()),
                Some(Lose::After) => {
                    let _handled = self.net.send(call);
                    return Err("connection reset by peer".to_string());
                }
                None => {}
            }
        }
        self.net.send(call)
    }
}

/// What the ordering of a server touches besides the web: copied into each job.
#[derive(Clone)]
pub(crate) struct VmServices {
    /// `None`: the journal is the file in the folder of the workspace.
    pub(crate) journal: Option<Arc<dyn JournalStore>>,
    /// Held while a worker changes the journal.
    pub(crate) lock: Arc<Mutex<()>>,
    /// The clock and the waiting: a sample run only counts.
    pub(crate) pace: Arc<dyn Pace>,
    /// The simulators of a sample run; `None` in a run for users.
    pub(crate) world: Option<VmWorld>,
}

impl VmServices {
    /// The real world: the file and the real clock.
    pub(crate) fn real() -> VmServices {
        VmServices { journal: None, lock: Arc::default(), pace: Arc::new(SystemPace), world: None }
    }

    /// The stand-ins: a journal in memory, a clock that only counts, and `world`.
    pub(crate) fn sample(world: VmWorld) -> VmServices {
        let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0);
        VmServices { journal: Some(Arc::new(MemoryJournal::new())), lock: Arc::default(), pace: Arc::new(CountingPace::at(now)), world: Some(world) }
    }

    /// The journal of the orders: the file in `dir`, or the one in memory of a sample run.
    pub(crate) fn journal_in(&self, dir: &Path) -> Arc<dyn JournalStore> {
        self.journal.clone().unwrap_or_else(|| Arc::new(FileJournal::new(&dir.join(JOURNAL_FILE))))
    }
}

#[cfg(test)]
#[path = "ws_vm_fakes_test.rs"]
mod tests;
