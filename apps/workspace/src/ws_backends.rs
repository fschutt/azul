//! What the window asks of the machines of the pages and the runners, and what answers it.
//!
//! The window never calls a program of the pages or the runners itself: it holds one handle for
//! each seam of the core crate (`PagesBackend`, `MeshBackend`, `InstallBackend`). A sample run and
//! the scenes hold the stand-ins of the core crate. A run for users holds the library of azproxy for the pages
//! ([`crate::ws_pages_real`]), the library of azci for the runners ([`crate::ws_mesh_real`]), and both libraries for
//! installing programs over ssh ([`crate::ws_install_real`]); a seam whose program is not wired in holds [`Unbuilt`]: every
//! call answers `NotBuilt` with the name of what is missing, so a screen says so in words and never
//! shows invented machines as real ones.

use std::sync::Arc;

use azworkspace_core::{
    connect::ConnectBackend,
    connect_fake::FakeConnect,
    databases::SiteOn,
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbHealth, PerServer, StatementRow},
    databases_backend_fake::FakeDatabases,
    fleet::FleetBackend,
    fleet_fake::FakeFleet,
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Installed},
    installs_fake::FakeInstall,
    mesh::{Found, JoinRequest, Machine, MeshBackend, MeshError},
    mesh_fake::FakeMesh,
    networks::NetworkSync,
    ssh::SshTransport,
    pages_backend::{Delivery, PagesBackend, PagesError, PreviewLink, SiteReport},
    pages_backend_fake::FakePages,
    pages_net::{DeployPlan, DeploySource, ModePlan, PreviewPlan, RolloutPlan, SitePlan},
    stalwart_plan::Secret,
};

use azul_storage::keyring::KeyringStore;

use crate::{ws::Ws, ws_connect_real::AzproxyConnect, ws_databases_real::AzproxyDatabases, ws_fleet_real::AzproxyFleet, ws_install_real::AzproxyInstall, ws_keyssh::KeySsh, ws_mesh_real::AzciMesh, ws_pages_real::AzproxyPages};

/// The handles of a window.
#[derive(Clone)]
pub(crate) struct Backends {
    pub(crate) pages: Arc<dyn PagesBackend>,
    pub(crate) mesh: Arc<dyn MeshBackend>,
    pub(crate) install: Arc<dyn InstallBackend>,
    /// "Connect" of a page: the site and its certificate through the library of azproxy.
    pub(crate) connect: Arc<dyn ConnectBackend>,
    /// The databases of the websites: the SQL relays of the servers.
    pub(crate) databases: Arc<dyn DatabasesBackend>,
    /// The updates of the servers, and taking over what is there.
    pub(crate) fleet: Arc<dyn FleetBackend>,
}

impl Backends {
    /// The real world: the pages, "Connect", databases, and the installs of azproxy and azci call their libraries in this process, with the
    /// keyring of the app's keys (`keyring`, the ssh keys the app keeps) and the one of azproxy's keys (`owner_keyring`), both
    /// behind the gate of the app: they are read only when a job runs.
    pub(crate) fn real(keyring: Arc<dyn KeyringStore>, owner_keyring: Arc<dyn KeyringStore>) -> Backends {
        let ssh: Arc<dyn SshTransport> = Arc::new(KeySsh::new(Some(keyring.clone())));
        let azproxy = || AzproxyConnect::of_this_computer().with_keyring(Some(owner_keyring.clone())).with_ssh(ssh.clone());
        Backends {
            pages: Arc::new(AzproxyPages::new(azproxy())),
            mesh: Arc::new(AzciMesh::of_this_computer(Some(keyring.clone()))),
            connect: Arc::new(azproxy()),
            databases: Arc::new(AzproxyDatabases::of_this_computer(ssh.clone())),
            fleet: Arc::new(AzproxyFleet::of_this_computer(owner_keyring.clone(), keyring.clone(), ssh.clone())),
            install: Arc::new(AzproxyInstall::of_this_computer(Some(keyring), Some(owner_keyring.clone()))),
        }
    }

    /// A run whose programs are all missing: every call answers `NotBuilt` (the tests of the words of the screens).
    #[cfg(test)]
    pub(crate) fn unbuilt() -> Backends {
        Backends { pages: Arc::new(Unbuilt), mesh: Arc::new(Unbuilt), install: Arc::new(Unbuilt), connect: Arc::new(AzproxyConnect::of_this_computer()), databases: Arc::new(Unbuilt), fleet: Arc::new(FakeFleet::new().without_release()) }
    }

    /// The stand-ins: empty machines at the time `now`, a mesh with a few machines and one request, an install that works.
    pub(crate) fn sample(now: u64) -> Backends {
        Backends { pages: Arc::new(FakePages::new(now)), mesh: Arc::new(FakeMesh::sample(now)), install: Arc::new(FakeInstall::new()), connect: Arc::new(FakeConnect::new()), databases: Arc::new(FakeDatabases::sample(now)), fleet: Arc::new(FakeFleet::up_to_date()) }
    }
}

/// Puts the stand-in machines `pages` into the window, in place of the empty ones a scene starts with.
pub(crate) fn stand_in(ws: &mut Ws, pages: FakePages) {
    ws.services.backends.pages = Arc::new(pages);
}

/// The backend of a run that has no programs wired in.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Unbuilt;

/// What is missing: the names of the programs (the sentence around them is in the resources).
const PAGES: &str = "azproxy";
const MESH: &str = "azci";
const INSTALL: &str = "azproxy, azci";
const DATABASES: &str = "azproxy";

impl PagesBackend for Unbuilt {
    fn is_sample(&self) -> bool {
        false
    }

    fn sync_network(&self, _sync: &NetworkSync) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn read_networks(&self) -> Result<Vec<NetworkSync>, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn read_sites(&self, _network: &str) -> Result<Vec<SiteReport>, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn deploy(&self, _plan: &DeployPlan, _source: &DeploySource) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn set_mode(&self, _plan: &ModePlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn rollout(&self, _plan: &RolloutPlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn preview(&self, _plan: &PreviewPlan) -> Result<PreviewLink, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn revoke_previews(&self, _site: &SitePlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }

    fn remove_site(&self, _site: &SitePlan) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }
}

impl MeshBackend for Unbuilt {
    fn is_sample(&self) -> bool {
        false
    }

    fn machines(&self) -> Result<Vec<Machine>, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn requests(&self, _now: u64) -> Result<Vec<JoinRequest>, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn accept(&self, _id: &str, _code: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn refuse(&self, _id: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn ask(&self, _id: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn discover(&self, _wait_seconds: u32) -> Result<Vec<Found>, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn update(&self, _name: &str, _confirmed: Option<&str>) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn remove(&self, _name: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }
}

impl InstallBackend for Unbuilt {
    fn is_sample(&self) -> bool {
        false
    }

    fn install(&self, _plan: &InstallPlan, _progress: &mut dyn FnMut(InstallStage)) -> Result<Installed, InstallError> {
        Err(InstallError::NotBuilt(INSTALL))
    }
}

impl DatabasesBackend for Unbuilt {
    fn is_sample(&self) -> bool {
        false
    }

    fn set_secret(&self, _site: &SiteOn, _name: &str, _value: &Secret) -> Result<PerServer<()>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn bind(&self, _plan: &BindPlan) -> Result<PerServer<()>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn unbind(&self, _site: &SiteOn) -> Result<PerServer<()>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn check(&self, _site: &SiteOn) -> Result<PerServer<DbHealth>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn statements(&self, _site: &SiteOn) -> Result<PerServer<Vec<StatementRow>>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn set_statement(&self, _site: &SiteOn, _id: &str, _on: bool) -> Result<PerServer<()>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn audit_read(&self, _site: &SiteOn, _limit: usize) -> Result<PerServer<AuditSummary>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn audit_verify(&self, _site: &SiteOn) -> Result<PerServer<AuditVerify>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn audit_export(&self, _server: &str, _host: &str, _format: AuditFormat) -> Result<String, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }
}

#[cfg(test)]
#[path = "ws_backends_test.rs"]
mod ws_backends_test;
