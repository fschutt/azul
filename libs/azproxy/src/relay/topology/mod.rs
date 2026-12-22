//! More than one database behind one alias of a site: which server a statement goes to.
//!
//! The file `sites/HOST/relay/topology.toml` ([`config::Topology`]) names the servers and what each is for. Without the file a
//! site has one database, and nothing of this module runs. With it, [`router::Router`] stands where the one pool stood: it is a
//! [`SqlBackend`] that chooses among backends.
//!
//! * **Primary and replicas:** a write goes to the primary and nowhere else. A read goes to a replica that is not more than
//!   `max_lag_s` behind and that has what this visitor wrote last through this proxy. When none is, the primary reads. The proxies of
//!   a network do not tell each other about writes: a visitor who writes through one and reads through another can see a state that is
//!   up to `max_lag_s` old.
//! * **Multi-primary:** every member of a Galera cluster or of a MySQL group takes writes. A server that is in no cluster is never
//!   used, so two servers that do not know each other cannot both take writes. A conflict is tried again, at most three times.
//! * **Sharded:** the shard key is a claim of the visitor's token that the proxy checked, or one argument of an approved
//!   statement. Each shard has one primary and may have replicas.
//!
//! A write whose answer was lost is never sent again: nobody knows whether it ran. Switching the primary is a person's
//! decision ([`promote`]): the old one is closed for writes first, and only then the file names the new one, with a higher epoch.

pub mod command;
pub mod config;
pub mod pick;
pub mod position;
pub mod probe;
pub mod promote;
#[cfg(feature = "install")]
pub mod remote;
pub mod router;

#[cfg(test)]
#[path = "fake_test.rs"]
pub(in crate::relay) mod fake;
#[cfg(test)]
#[path = "live_test.rs"]
mod live;

use std::{path::Path, sync::Arc, time::Duration};

use zeroize::Zeroizing;

use self::config::{Node, Topology};
use super::{
    backend::{BackendConfig, DbAddress, RelayError, SqlBackend, TlsMode, HARD_ROW_CAP},
    build_pool, build_pool_with,
    mysql::SessionRules,
    store::{self, RelayConfig},
};

/// The settings of a connection to a server: its address, and the password from the secret file it names. The certificate of an own
/// authority is `ca.pem` in the relay folder of the site.
///
/// # Errors
///
/// [`RelayError::BadConfig`] when the secret is missing, is readable for others or is no text, or the address is none. The text names the secret and never its value.
pub fn node_config(relay_dir: &Path, secrets_dir: &Path, host: &str, node: &Node, wait: Duration) -> Result<BackendConfig, RelayError> {
    let bytes = Zeroizing::new(store::secret_read(secrets_dir, host, &node.secret_name).map_err(|_| RelayError::BadConfig(format!("the secret {} of server {} cannot be read", node.secret_name, node.name)))?);
    let secret = std::str::from_utf8(&bytes).map(|text| Zeroizing::new(text.trim_end_matches(['\r', '\n']).to_string())).map_err(|_| RelayError::BadConfig(format!("the secret {} of server {} is not text", node.secret_name, node.name)))?;
    let tls = match &node.tls {
        TlsMode::VerifyCa(path) => TlsMode::VerifyCa(relay_dir.join(path)),
        other => secrets_dir.parent().map_or_else(|| other.clone(), |root| other.clone().of_site(root, host)),
    };
    Ok(DbAddress::parse(node.engine(), &node.address)?.with_secret(secret, tls, wait))
}

/// How long closing or opening a server may take: closing waits for the writes that run.
const SWITCH_TIME: Duration = Duration::from_secs(20);

/// Opens the servers as an administrator of the database, whose password was typed for one switch.
#[must_use]
pub fn admin_connector(relay_dir: &Path, user: &str, password: Zeroizing<String>) -> router::Connect {
    let (dir, user) = (relay_dir.to_path_buf(), user.to_string());
    Box::new(move |node, _| {
        let tls = match &node.tls {
            TlsMode::VerifyCa(path) => TlsMode::VerifyCa(dir.join(path)),
            other => other.clone(),
        };
        let mut address = DbAddress::parse(node.engine(), &node.address)?;
        if tls == TlsMode::Plaintext {
            return Err(RelayError::Tls(format!("server {} is reached without TLS, and an administrator's password must not cross the network like that", node.name)));
        }
        if user.is_empty() || user.len() > 128 || user.chars().any(char::is_control) || address.user.is_empty() {
            return Err(RelayError::BadConfig("an administrator has a name of up to 128 characters, and signs in to MySQL or MariaDB".to_string()));
        }
        address.user.clone_from(&user);
        Ok(build_pool(&address.with_secret(password.clone(), tls, SWITCH_TIME), 1)? as Arc<dyn SqlBackend>)
    })
}

/// Signs in to every server of the topology once: `Some(())` when each shard has a server that takes writes, `None` for a site with one database.
///
/// # Errors
///
/// A sentence that names the server.
pub fn check(relay_dir: &Path, secrets_dir: &Path, host: &str) -> Result<Option<()>, String> {
    let Some(topology) = Topology::load(relay_dir)? else { return Ok(None) };
    let connect = connector(relay_dir, secrets_dir, host, 1, probe::TIMEOUT, SessionRules { read_only: true, visitors: false, row_limit: HARD_ROW_CAP });
    router::Router::still(topology, None, connect).and_then(|router| router.check()).map(Some).map_err(|error| error.to_string())
}

/// Opens the servers of the topology of `host`: a pool of `pool_max` connections for the statements, whose sessions `rules` sets, and one connection for the looks.
#[must_use]
pub fn connector(relay_dir: &Path, secrets_dir: &Path, host: &str, pool_max: usize, wait: Duration, rules: SessionRules) -> router::Connect {
    let (dir, secrets, site) = (relay_dir.to_path_buf(), secrets_dir.to_path_buf(), host.to_string());
    Box::new(move |node, use_of| {
        Ok(match use_of {
            // A read that calls something that writes must not write on a replica, whatever its read_only says.
            router::Use::Statements => build_pool_with(&node_config(&dir, &secrets, &site, node, wait)?, pool_max, SessionRules { read_only: rules.read_only || node.role == config::Role::Replica, ..rules })?,
            router::Use::Probe => build_pool(&node_config(&dir, &secrets, &site, node, probe::TIMEOUT.min(wait))?, 1)?,
            router::Use::Switch => build_pool(&node_config(&dir, &secrets, &site, node, SWITCH_TIME)?, 1)?,
        } as Arc<dyn SqlBackend>)
    })
}

/// The backend of a site that has a topology file, `None` for a site with one database (its one pool is opened as before). `rules` are
/// those of the caller, as for [`build_pool_with`]. What the databases take is counted by the caller ([`crate::traffic::Timed`]).
///
/// # Errors
///
/// [`RelayError::BadConfig`] for a topology file or a secret that cannot be used. The site must not fall back to one database then.
pub fn open(relay_dir: &Path, secrets_dir: &Path, host: &str, config: &RelayConfig, rules: SessionRules) -> Result<Option<Arc<dyn SqlBackend>>, RelayError> {
    let Some(topology) = Topology::load(relay_dir).map_err(RelayError::BadConfig)? else { return Ok(None) };
    let wait = Duration::from_secs(config.backend_timeout_s.clamp(1, 120));
    let router = router::Router::start(topology, Some(relay_dir.to_path_buf()), connector(relay_dir, secrets_dir, host, config.pool_max, wait, rules))?;
    Ok(Some(router))
}

/// The one server for the app of the site, whose connections stay on it from their start to their end: the primary, a member of the
/// cluster that is ready now, or the router of a sharded database. `None` for a site with no topology file.
///
/// # Errors
///
/// [`RelayError::BadConfig`] for a topology or a secret that cannot be used, or shards with no router; [`RelayError::Io`] when no member is ready.
pub fn app_database(relay_dir: &Path, secrets_dir: &Path, host: &str, wait: Duration) -> Result<Option<BackendConfig>, RelayError> {
    let Some(topology) = Topology::load(relay_dir).map_err(RelayError::BadConfig)? else { return Ok(None) };
    let with = |role: config::Role| topology.nodes.iter().find(|node| node.role == role);
    let node = match topology.kind {
        config::Kind::Single | config::Kind::Replicas => with(config::Role::Primary),
        config::Kind::Sharded => Some(with(config::Role::Router).ok_or_else(|| RelayError::BadConfig("an app that sends its own SQL needs a server with the role router".to_string()))?),
        config::Kind::MultiPrimary => {
            let connect = connector(relay_dir, secrets_dir, host, 1, probe::TIMEOUT, SessionRules { read_only: false, visitors: false, row_limit: HARD_ROW_CAP });
            let ready = |node: &&Node| connect(node, router::Use::Probe).and_then(|server| probe::look(&*server, topology.kind)).is_ok_and(|look| look.member && look.writable);
            Some(topology.nodes.iter().find(ready).ok_or_else(|| RelayError::Io("no server of the cluster is ready".to_string()))?)
        }
    };
    node.map(|node| node_config(relay_dir, secrets_dir, host, node, wait)).transpose()
}

/// The names of the secrets that a topology uses: a relay is made again when one of them changes.
#[must_use]
pub fn secret_names(relay_dir: &Path) -> Vec<String> {
    Topology::load(relay_dir).ok().flatten().map(|topology| topology.nodes.into_iter().map(|node| node.secret_name).collect()).unwrap_or_default()
}

/// The topology of a site after `relay bind` named another database: the same one server with the new address. `None` when nothing changes there.
///
/// # Errors
///
/// A sentence for a site with several servers: which of them the new address stands for is not known.
pub fn rebound(relay_dir: &Path, config: &RelayConfig) -> Result<Option<Topology>, String> {
    let (Some(mut topology), Some(address)) = (Topology::load(relay_dir)?, config.address.as_ref()) else { return Ok(None) };
    // The certificate of an own authority is written with its folder in the one file and without it in the other.
    let whole = |tls: &TlsMode| match tls {
        TlsMode::VerifyCa(path) => TlsMode::VerifyCa(relay_dir.join(path)),
        other => other.clone(),
    };
    let node = Node { tls: whole(&config.tls), ..Node::new("main", address, &config.secret_name) };
    if let [only] = topology.nodes.as_slice() {
        let node = Node { name: only.name.clone(), ..node };
        if (Node { tls: whole(&only.tls), ..only.clone() }) == node {
            return Ok(None);
        }
        topology.nodes = vec![node];
        topology.epoch += 1;
        return Ok(Some(topology));
    }
    if topology.nodes.iter().any(|one| one.role != config::Role::Replica && one.is_at(address) && one.secret_name == config.secret_name && whole(&one.tls) == node.tls) {
        return Ok(None);
    }
    Err("this site has several database servers, and relay bind sets one: change them with relay topology set, or go back to one with relay topology remove".to_string())
}

/// Writes the primary of the topology into the configuration of the relay. `relay bind` starts from it, and it must not bring back a
/// primary of before. A sharded site or a cluster keeps the address it has while that is one of its servers.
///
/// # Errors
///
/// A sentence when the configuration cannot be read or written. A site with no configuration has nothing to write.
pub fn sync_config(relay_dir: &Path, topology: &Topology) -> Result<(), String> {
    if !relay_dir.join("config.toml").exists() {
        return Ok(());
    }
    let mut settings = store::load_config(relay_dir)?;
    let is_here = |node: &&Node| settings.address.as_ref().is_some_and(|address| node.is_at(address));
    let writers = || topology.nodes.iter().filter(|node| node.role != config::Role::Replica);
    let Some(node) = writers().find(is_here).or_else(|| writers().next()).cloned() else { return Ok(()) };
    settings.engine = node.engine();
    (settings.address, settings.secret_name) = (Some(node.address), node.secret_name);
    settings.tls = match node.tls {
        TlsMode::VerifyCa(path) => TlsMode::VerifyCa(relay_dir.join(path)),
        other => other,
    };
    store::save_config(relay_dir, &settings)
}
