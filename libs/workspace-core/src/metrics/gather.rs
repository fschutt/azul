//! The sources of a workspace: which servers are looked at, which domains, and what is asked of
//! each. The app hands in the world it has (the way to each server, the port check, DNS, the registry, the
//! three readers of the parts that are not set up yet) and gets the list of sources back; a test
//! hands in the stand-ins.
//!
//! A server is looked at when it has a key and its code was confirmed: the same two things every
//! other action on a server needs. A server without them is not asked, and no zero is written for
//! it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use azlin_metrics::Time;

use crate::{
    admin_model::{Server, ServerRole, Workspace},
    dns::DnsLookup,
    dns_records,
    metrics::{
        source::{Part, Source},
        source_domains::{DomainsSource, Expiry},
        source_drive::DriveSource,
        source_mail::MailSource,
        source_other::{PagesApi, PagesSource, RunnersApi, RunnersSource, StorageApi, StorageSource, WatchApi, WatchSource, WorkspaceSource},
        source_reputation::ID_PREFIX,
        source_server::ServerSource,
    },
    server_orders::watch::{self, Asks},
    ssh::Target,
    stalwart_ssh::Reach,
};

/// The world the sources look at.
#[derive(Clone)]
pub struct Env {
    /// The way to each server that can be asked, by its id ([`reachable`]).
    pub servers: BTreeMap<String, Arc<dyn Asks>>,
    pub reach: Arc<dyn Reach>,
    pub dns: Arc<dyn DnsLookup>,
    pub expiry: Arc<dyn Expiry>,
    pub pages: Arc<dyn PagesApi>,
    pub runners: Arc<dyn RunnersApi>,
    pub watch: Arc<dyn WatchApi>,
    pub storage: Arc<dyn StorageApi>,
}

/// The way in to a server, when it has a key and its code was confirmed.
#[must_use]
pub fn target_of(server: &Server, known_hosts: &Path) -> Option<Target> {
    server.host_key.as_ref()?;
    let key = server.key.as_ref()?;
    // a key that the app keeps has no file: the transport reads it by its name
    let key_path = key.store_name().map_or_else(|| PathBuf::from(&key.path), |name| PathBuf::from(format!("store:{name}")));
    Some(Target { host: server.host.clone(), port: server.port, user: server.user.clone(), key_path, known_hosts: known_hosts.to_path_buf() })
}

/// The servers that can be asked, with the way in to each. `known_hosts` is the workspace's own: the keys the user confirmed.
#[must_use]
pub fn reachable(workspace: &Workspace, known_hosts: &Path) -> Vec<(String, Target)> {
    workspace.servers.iter().filter_map(|s| Some((s.id.clone(), target_of(s, known_hosts)?))).collect()
}

/// The domain the mail of `server` is for: the one of the first setup, else the first domain that has
/// this server for its mail, else the first domain.
#[must_use]
pub fn mail_domain(workspace: &Workspace, server: &str) -> Option<String> {
    let setup = &workspace.onboarding;
    if setup.server.as_deref() == Some(server) && !setup.domain.is_empty() {
        return Some(setup.domain.clone());
    }
    workspace.domains.iter().find(|d| d.mail_server.as_deref() == Some(server)).or_else(|| workspace.domains.first()).map(|d| d.name.clone())
}

/// Every source of the workspace: a look at each server, the mail and the mail copy of each mail
/// server, the domains, the four parts that are read through a seam, and the counters.
#[must_use]
pub fn sources(workspace: &Workspace, env: &Env) -> Vec<Arc<dyn Source>> {
    let mut out: Vec<Arc<dyn Source>> = Vec::new();
    for server in &workspace.servers {
        let Some(asks) = env.servers.get(&server.id) else { continue };
        let mail = server.roles.contains(&ServerRole::Mail);
        let is = if mail { watch::Server::Mail } else { watch::Server::Other };
        out.push(Arc::new(ServerSource { id: server.id.clone(), asks: asks.clone(), is }));
        if mail {
            if let Some(domain) = mail_domain(workspace, &server.id) {
                out.push(Arc::new(MailSource {
                    server: server.id.clone(),
                    asks: asks.clone(),
                    host: server.host.clone(),
                    reach: env.reach.clone(),
                    mail_host: dns_records::mail_host(&domain),
                }));
            }
            out.push(Arc::new(DriveSource { server: server.id.clone(), asks: asks.clone() }));
        }
    }
    if !workspace.domains.is_empty() {
        out.push(Arc::new(DomainsSource { domains: workspace.domains.clone(), dns: env.dns.clone(), expiry: env.expiry.clone() }));
    }
    out.push(Arc::new(PagesSource(env.pages.clone())));
    out.push(Arc::new(RunnersSource(env.runners.clone())));
    out.push(Arc::new(WatchSource(env.watch.clone())));
    out.push(Arc::new(StorageSource(env.storage.clone())));
    out.push(Arc::new(WorkspaceSource::of(workspace)));
    out
}

/// How often a part is looked at, given the base step of the settings: the names of the domains and
/// the account of the storage change slowly and cost a few questions to other people's servers, and the numbers of a page come in
/// steps of five minutes, so they are asked at most every five minutes.
#[must_use]
pub fn cadence(part: Part, base: u64) -> u64 {
    match part {
        Part::Domains | Part::Storage | Part::Pages => base.max(SLOW_STEP),
        _ => base,
    }
}

/// The step of the slow parts, in seconds.
pub const SLOW_STEP: u64 = 300;

/// The step of the reputation looks, in seconds: the block lists and the reports are asked a few times
/// a day at most.
pub const REPUTATION_STEP: u64 = 6 * 3600;

/// How often `source` is looked at: a reputation look by its own slow step, every other by its part.
#[must_use]
pub fn cadence_of(source: &dyn Source, base: u64) -> u64 {
    if source.id().starts_with(ID_PREFIX) {
        REPUTATION_STEP.max(base)
    } else {
        cadence(source.part(), base)
    }
}

/// The sources that are due at `now`: those not looked at within their cadence. `last` is when each
/// source (by its id) was looked at.
#[must_use]
pub fn due(sources: Vec<Arc<dyn Source>>, last: &BTreeMap<String, Time>, now: Time, base: u64) -> Vec<Arc<dyn Source>> {
    sources
        .into_iter()
        .filter(|source| match last.get(&source.id()) {
            Some(at) => now.saturating_sub(*at) >= cadence_of(&**source, base),
            None => true,
        })
        .collect()
}
