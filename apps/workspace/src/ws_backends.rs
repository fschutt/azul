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

use azci::workflows_view::Sources;
use azworkspace_core::{
    connect::ConnectBackend,
    connect_fake::FakeConnect,
    databases_backend::{AuditFormat, AuditSummary, AuditVerify, BindPlan, DatabasesBackend, DatabasesError, DbDelivery, DbHealth, SiteNeed, StatementRow},
    databases_backend_fake::FakeDatabases,
    fleet::FleetBackend,
    fleet_fake::FakeFleet,
    installs::{InstallBackend, InstallError, InstallPlan, InstallStage, Installed},
    installs_fake::FakeInstall,
    mesh::{Found, JoinRequest, MachineKind, Machines, MeshBackend, MeshError, Removed},
    runner_rules::{Rules, RunnerList},
    mesh_fake::FakeMesh,
    networks::{MemberChange, NetworkSync},
    ssh::SshTransport,
    pages_backend::{Delivery, PagesBackend, PagesError, PreviewLink, SiteReport, Synced},
    pages_backend_fake::FakePages,
    runs::{Run, RunStep, RunsBackend, RunsError},
    runs_fake::FakeRuns,
    pages_net::{DeployPlan, DeploySource, ModePlan, PreviewPlan, RolloutPlan, SitePlan},
    stalwart_plan::Secret,
};

use azul_storage::keyring::KeyringStore;

use crate::{ws::Ws, ws_connect_real::AzproxyConnect, ws_databases_real::AzproxyDatabases, ws_fleet_real::AzproxyFleet, ws_install_real::AzproxyInstall, ws_keyssh::KeySsh, ws_mesh_real::AzciMesh, ws_pages_real::AzproxyPages, ws_runs_real::AzciRuns};

/// The handles of a window.
#[derive(Clone)]
pub(crate) struct Backends {
    pub(crate) pages: Arc<dyn PagesBackend>,
    pub(crate) mesh: Arc<dyn MeshBackend>,
    pub(crate) install: Arc<dyn InstallBackend>,
    /// "Connect" of a page: the site and its certificate through the library of azproxy.
    pub(crate) connect: Arc<dyn ConnectBackend>,
    /// SQL relay of databases: bind, secret rotation, health check, statements, audit log.
    pub(crate) databases: Arc<dyn DatabasesBackend>,
    /// The numbers of a site and the servers of its database.
    pub(crate) site: Arc<dyn crate::ws_site_backend::SiteBackend>,
    /// The updates of the servers, and taking over what is there.
    pub(crate) fleet: Arc<dyn FleetBackend>,
    /// The runs of AzCI that this computer started.
    pub(crate) runs: Arc<dyn RunsBackend>,
    /// The repositories that the servers run, and their runs.
    pub(crate) ci_servers: Arc<dyn crate::ws_ci_server::CiServers>,
    /// What the jobs of the runners cost: the sums of azci on this computer.
    pub(crate) times: Arc<dyn crate::ws_times::TimesBackend>,
    /// Where the check of a workflow takes the list of the tools and the actions of others from.
    pub(crate) ci: Sources,
    /// The keyring with the owner key of the network, for the approval of a repository. It never asks the person. Without one nothing is approved.
    pub(crate) ci_keys: Option<Arc<dyn KeyringStore>>,
}

impl Backends {
    /// The real world: the pages, "Connect", databases, and the installs of azproxy and azci call their libraries in this process, with the
    /// keyring of the app's keys (`keyring`, the ssh keys the app keeps) and the one of azproxy's keys (`owner_keyring`), both
    /// behind the gate of the app: they are read only when a job runs.
    pub(crate) fn real(keyring: Arc<dyn KeyringStore>, timer_keyring: Arc<dyn KeyringStore>, owner_keyring: Arc<dyn KeyringStore>) -> Backends {
        let ssh: Arc<dyn SshTransport> = Arc::new(KeySsh::new(Some(keyring.clone())));
        let azproxy = || AzproxyConnect::of_this_computer().with_keyring(Some(owner_keyring.clone())).with_ssh(ssh.clone());
        let mesh = Arc::new(AzciMesh::of_this_computer(Some(keyring.clone()), Some(timer_keyring.clone())));
        Backends {
            pages: Arc::new(AzproxyPages::new(azproxy())),
            ci_servers: Arc::new(crate::ws_ci_server_real::AzciServers(mesh.clone())),
            mesh,
            connect: Arc::new(azproxy()),
            databases: Arc::new(AzproxyDatabases::new(azproxy())),
            fleet: Arc::new(AzproxyFleet::of_this_computer(owner_keyring.clone(), keyring.clone(), ssh.clone())),
            install: Arc::new(AzproxyInstall::of_this_computer(Some(keyring), Some(owner_keyring.clone()), Some(timer_keyring.clone()))),
            site: Arc::new(crate::ws_site_backend::AzproxySite(azproxy())),
            runs: Arc::new(AzciRuns::of_this_computer()),
            times: Arc::new(crate::ws_times::AzciTimes(crate::ws_mesh_real::store_root())),
            ci: Sources::Asked,
            ci_keys: Some(timer_keyring),
        }
    }

    /// A run whose programs are all missing: every call answers `NotBuilt` (the tests of the words of the screens).
    #[cfg(test)]
    pub(crate) fn unbuilt() -> Backends {
        Backends { pages: Arc::new(Unbuilt), mesh: Arc::new(Unbuilt), install: Arc::new(Unbuilt), connect: Arc::new(AzproxyConnect::of_this_computer()), databases: Arc::new(Unbuilt), site: Arc::new(crate::ws_site_backend::AzproxySite(AzproxyConnect::of_this_computer())), fleet: Arc::new(FakeFleet::new().without_release()), runs: Arc::new(Unbuilt), ci_servers: Arc::new(crate::ws_ci_server::SampleCiServers(0)), times: Arc::new(crate::ws_times::AzciTimes(None)), ci: Sources::Kept, ci_keys: None }
    }

    /// The stand-ins: empty machines at the time `now`, a mesh with a few machines and one request, an install that works.
    pub(crate) fn sample(now: u64) -> Backends {
        Backends { pages: Arc::new(FakePages::new(now)), mesh: Arc::new(FakeMesh::sample(now)), install: Arc::new(FakeInstall::new()), connect: Arc::new(FakeConnect::new()), databases: Arc::new(FakeDatabases::sample(now)), site: Arc::new(crate::ws_site_backend::SampleSite::new(now, false)), fleet: Arc::new(FakeFleet::up_to_date()), runs: Arc::new(FakeRuns::sample(now)), ci_servers: Arc::new(crate::ws_ci_server::SampleCiServers(now)), times: Arc::new(crate::ws_times::SampleTimes(now)), ci: Sources::Kept, ci_keys: None }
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

    fn sync_network(&self, _sync: &NetworkSync, _change: &MemberChange) -> Result<Synced, PagesError> {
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

    fn pause_site(&self, _: &SitePlan, _: bool) -> Result<Delivery, PagesError> {
        Err(PagesError::NotBuilt(PAGES))
    }
}

impl MeshBackend for Unbuilt {
    fn is_sample(&self) -> bool {
        false
    }

    fn machines(&self) -> Result<Machines, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn requests(&self, _now: u64) -> Result<Vec<JoinRequest>, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn accept(&self, _id: &str, _code: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn refuse(&self, _id: &str, _code: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn ask(&self, _id: &str, _code: &str) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn discover(&self, _wait_seconds: u32) -> Result<Vec<Found>, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn update(&self, _name: &str, _host_key: Option<&str>) -> Result<(), MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn remove(&self, _name: &str, _kind: MachineKind) -> Result<Removed, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn rules(&self) -> Result<Option<RunnerList>, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn save_rules(&self, _id: &str, _was: &Rules, _rules: &Rules) -> Result<RunnerList, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }

    fn set_agent(&self, _id: &str, _on: bool) -> Result<RunnerList, MeshError> {
        Err(MeshError::NotBuilt(MESH))
    }
}

impl RunsBackend for Unbuilt {
    fn runs(&self, _most: usize) -> Result<Vec<Run>, RunsError> {
        Err(RunsError::NotBuilt(MESH))
    }

    fn steps(&self, _code: &str) -> Result<Vec<RunStep>, RunsError> {
        Err(RunsError::NotBuilt(MESH))
    }

    fn log(&self, _code: &str, _most: u64) -> Result<String, RunsError> {
        Err(RunsError::NotBuilt(MESH))
    }

    fn stop(&self, _code: &str) -> Result<(), RunsError> {
        Err(RunsError::NotBuilt(MESH))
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

    fn need(&self, _host: &str) -> Result<SiteNeed, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn bind(&self, _plan: &BindPlan) -> Result<DbDelivery, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn unbind(&self, _host: &str) -> Result<DbDelivery, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn set_secret(&self, _host: &str, _name: &str, _value: &Secret) -> Result<DbDelivery, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn check(&self, _host: &str, _alias: &str) -> Result<DbHealth, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn statements(&self, _host: &str) -> Result<Vec<StatementRow>, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn approve_statement(&self, _host: &str, _id: &str) -> Result<(), DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn disable_statement(&self, _host: &str, _id: &str) -> Result<(), DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn audit_read(&self, _host: &str, _limit: usize) -> Result<AuditSummary, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn audit_verify(&self, _host: &str) -> Result<AuditVerify, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }

    fn audit_export(&self, _host: &str, _format: AuditFormat) -> Result<String, DatabasesError> {
        Err(DatabasesError::NotBuilt(DATABASES))
    }
}

#[cfg(test)]
#[path = "ws_backends_test.rs"]
mod ws_backends_test;
