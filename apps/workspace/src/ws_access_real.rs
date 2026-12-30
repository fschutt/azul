//! The real systems behind [`AccessSystems`]: the mail servers and the logins of the servers over ssh,
//! the sites through azproxy, the runners through azci, the Azlin drives through the token server.
//!
//! Each call runs on a worker. A place that this build or this workspace cannot ask says so with a
//! reason; it is never reported as empty.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use azul_crypto::rng::OsRng;
use azcloud_kit::{SharedKeyring, TokenServer};
use azul_storage::{
    keyring::{KeyringNamespace, KeyringStore},
    transport::Transport,
};
use azworkspace_core::{
    access::{
        model::{Entry, Place, Ref, RefKind, Seen},
        seam::{AccessSystems, Off, Take, Taken},
    },
    admin_model::Id,
    mesh::{Machine, MachineKind, MachineState, MeshBackend, MeshError, Removed},
    pages_backend::{PagesBackend, PagesError},
    pages_net::SitePlan,
    server_orders::{Known, OwnedServer},
    stalwart_plan::Secret,
    words::Words,
};
use serde_json::Value;

use crate::{
    ws_access_pages,
    ws_connect_real::{AzproxyConnect, Ran},
    ws_orders::{RealDoor, Served},
};

/// How a server is reached.
pub(crate) struct Reach {
    pub(crate) server: Served,
    /// The public line of the key this computer signs in with.
    pub(crate) keep: String,
}

/// What `azproxy` answers with: a seam, so that a test needs no server.
pub(crate) trait Azproxy: Send + Sync {
    fn run(&self, args: &[String], stdin: Option<&Secret>) -> Result<Ran, Words>;
}

impl Azproxy for AzproxyConnect {
    fn run(&self, args: &[String], stdin: Option<&Secret>) -> Result<Ran, Words> {
        Ok(AzproxyConnect::run(self, self.keychain()?, args, stdin))
    }
}

/// The Azlin drives of this computer: their ids and token servers.
#[derive(Clone)]
pub(crate) struct Drives {
    pub(crate) keyring: Arc<dyn KeyringStore>,
    pub(crate) http: Arc<dyn Transport>,
    /// Drive id and the address of its token server.
    pub(crate) list: Vec<(String, String)>,
}

/// The systems of one workspace.
pub(crate) struct RealSystems {
    pub(crate) servers: BTreeMap<Id, Reach>,
    pub(crate) door: RealDoor,
    pub(crate) mesh: Arc<dyn MeshBackend>,
    pub(crate) pages: Arc<dyn PagesBackend>,
    pub(crate) azproxy: Arc<dyn Azproxy>,
    pub(crate) drives: Drives,
    /// The networks that serve pages, and the folder with the list of the senders.
    pub(crate) page_networks: Vec<String>,
    pub(crate) dir: PathBuf,
    /// What the deploy keys of the sites need.
    pub(crate) keys: crate::ws_access_keys::KeyWorld,
}

/// The Azlin drives in the drive list of this computer.
pub(crate) fn drives_here() -> Vec<(String, String)> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let endpoint = azcloud_kit::endpoints::token_endpoint(None, None, &|name: &str| std::env::var(name).ok(), home.as_deref());
    let config = azul::file::FilePath::get_config_dir().into_option().map(|p| PathBuf::from(p.inner.as_str()));
    let Some(path) = azul_storage::config::drives_file(std::env::var(azul_storage::config::DRIVES_VAR).ok().as_deref(), config) else { return Vec::new() };
    let Ok(file) = azul_storage::config::DrivesFile::load(&path) else { return Vec::new() };
    file.drives.iter().filter_map(|entry| azcloud_kit::azlin_target(entry, endpoint.url.as_deref())).map(|t| (t.drive_id, t.token_url)).collect()
}

/// What azproxy ends with when some servers did not take it.
const TRY_LATER: i32 = 75;

fn failed(what: &str) -> Words {
    Words::new("azworkspace-access-site-answer").arg("detail", what)
}

/// The access settings of one site as `azproxy access show` prints them.
struct Site {
    settings: Value,
    serial: u64,
    /// The servers that did not answer or have older settings.
    behind: Vec<String>,
}

impl RealSystems {
    /// Gives orders to a server. They get the public line of the key that this computer signs in with.
    fn give<T>(&self, server: &str, orders: impl FnOnce(&OwnedServer<'_>, &mut Known, &str) -> Result<T, Off>) -> Result<T, Off> {
        let reach = self.servers.get(server).ok_or_else(|| Off::refused(Words::new("azworkspace-access-server-unknown")))?;
        // a server without the program can have it at the next try
        reach.server.give(&self.door, |server, known| orders(server, known, &reach.keep)).map_err(Off::unreachable)?
    }

    // ---- the sites ----

    /// The settings of a site. `None`: no visitor has to sign in there.
    fn site(&self, host: &str, network: &str) -> Result<Option<Site>, Off> {
        let args = ["access", "show", "--site", host, "--network", network].map(str::to_string);
        let ran = self.azproxy.run(&args, None).map_err(Off::refused)?;
        // an azproxy without the command has no sign-in for visitors at all
        if ran.why.contains("there is no command \"access\"") {
            return Ok(None);
        }
        // A server that is silent is a row of the answer, whatever the status says. Without an answer the status says why.
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| match ran.status {
            0 => Off::unreachable(failed("JSON")),
            TRY_LATER => Off::unreachable(failed(&ran.why)),
            _ => Off::refused(failed(&ran.why)),
        })?;
        let serial = value.get("serial").and_then(Value::as_u64).unwrap_or(0);
        let servers = value.get("servers").and_then(Value::as_array).cloned().unwrap_or_default();
        // a server of the network that does not have the site lets nobody in there
        let has_it = |s: &&Value| s.get("site").and_then(Value::as_bool) != Some(false);
        let newest = |s: &Value| s.get("error").is_none() && s.get("serial").and_then(Value::as_u64) == Some(serial);
        // two changes at the same moment leave the same number on different settings: nobody knows whose team counts where
        let digests: BTreeSet<&str> = servers.iter().filter(has_it).filter(|s| newest(s)).map(|s| text(s, "digest")).collect();
        let behind: Vec<String> = servers
            .iter()
            .filter(has_it)
            .filter(|s| !newest(s) || digests.len() > 1)
            .filter_map(|s| s.get("proxy").and_then(Value::as_str).map(str::to_string))
            .collect();
        // nobody answered: that is not "no sign-in"
        if !behind.is_empty() && servers.iter().filter(has_it).all(|s| s.get("error").is_some()) {
            return Err(Off::unreachable(Words::new("azworkspace-access-open-missed").arg("names", behind.join(", "))));
        }
        let settings = value.get("settings").cloned().ok_or_else(|| Off::unreachable(failed("settings")))?;
        Ok(Some(Site { settings, serial, behind }))
    }

    fn put_site(&self, host: &str, network: &str, settings: &Value) -> Result<(), Off> {
        let args = ["access", "set", "--site", host, "--network", network].map(str::to_string);
        // the settings go to the standard input: they never hold a secret, it is left out of what is shown
        let ran = self.azproxy.run(&args, Some(&Secret::new(&settings.to_string()))).map_err(Off::refused)?;
        // One server has it, or may have it: the look after it says which do not.
        let some = ran.rows.iter().any(|(_, answer)| azproxy::outcome::may_have(answer));
        match (ran.status, some) {
            (0, _) | (_, true) => Ok(()),
            (TRY_LATER, false) => Err(Off::unreachable(failed(&ran.why))),
            (_, false) => Err(Off::refused(failed(&ran.why))),
        }
    }

    fn look_site(&self, host: &str, network: &str) -> Result<Seen, Off> {
        Ok(self.site(host, network)?.map_or_else(Seen::default, |site| seen_site(&site)))
    }

    fn take_site(&self, host: &str, network: &str, take: &Take) -> Result<Taken, Off> {
        let Some(site) = self.site(host, network)? else {
            return Ok(Taken { gone: take.items.clone(), ..Taken::default() });
        };
        let theirs = |member: &Value| {
            let id = text(member, "id");
            take.items.iter().any(|i| i.kind == RefKind::SiteMember && i.id.eq_ignore_ascii_case(id)) || (take.whole && person_of(member).is_some_and(|p| take.person.is(&p)))
        };
        let mut settings = site.settings.clone();
        let mut gone: Vec<Ref> = Vec::new();
        if let Some(team) = settings.get_mut("team").and_then(Value::as_array_mut) {
            gone.extend(team.iter().filter(|m| theirs(m)).map(member_ref));
            team.retain(|m| !theirs(m));
        }
        // a server that was off gets the newest settings again, also when this one changes nothing
        if !gone.is_empty() || !site.behind.is_empty() {
            self.put_site(host, network, &settings)?;
        }
        let after = self.site(host, network)?.ok_or_else(|| Off::unreachable(failed("settings")))?;
        let seen = seen_site(&after);
        let mut taken = Taken { missed: after.behind.clone(), ..Taken::default() };
        gone.extend(take.items.iter().filter(|i| !gone.iter().any(|g| g.same(i))).cloned().collect::<Vec<_>>());
        for item in gone {
            let there = seen.entries.iter().any(|e| e.item.same(&item));
            (if there { &mut taken.left } else { &mut taken.gone }).push(item);
        }
        Ok(taken)
    }

    // ---- the runners ----

    fn look_mesh(&self) -> Result<Seen, Off> {
        let machines = self.mesh.machines().map_err(|e| mesh_off(&e))?;
        let mut entries: Vec<Entry> = Vec::new();
        for m in &machines.list {
            let item = Ref::new(RefKind::Machine, m.whole_name(), format!("{} {}", m.name, m.login));
            // one machine can be there both ways, under one name
            if !entries.iter().any(|e| e.item.same(&item)) {
                entries.push(Entry { item, person: None, made_at: None });
            }
        }
        // a machine that is silent may have the old list, and takes whoever was in that
        let missed = machines.list.iter().filter(|m| is_silent(m)).map(|m| m.name.clone()).collect();
        Ok(Seen { entries, cut: machines.missing.is_some(), missed, ..Seen::default() })
    }

    fn take_mesh(&self, take: &Take) -> Result<Taken, Off> {
        let before = self.mesh.machines().map_err(|e| mesh_off(&e))?;
        let mut refused: Vec<(&Ref, Off)> = Vec::new();
        for item in &take.items {
            // one machine can be there both ways, under one name
            for machine in before.list.iter().filter(|m| m.whole_name().eq_ignore_ascii_case(&item.id)) {
                match self.mesh.remove(&machine.id, machine.kind) {
                    // the look below asks every machine again, and the ones that are silent then are the ones to name
                    Ok(Removed::Everywhere | Removed::NotYetAt(_)) => {}
                    Err(error) => refused.push((item, mesh_off(&error))),
                }
            }
        }
        // the look hands the new list to every member that answers; one that is silent has the old list and still takes the
        // removed machine
        let after = self.mesh.machines().map_err(|e| mesh_off(&e))?;
        // a list that names some machines and not others proves nothing about those
        let mut taken = Taken { missed: after.list.iter().filter(|m| is_silent(m)).map(|m| m.name.clone()).collect(), open: after.missing.clone(), ..Taken::default() };
        for item in &take.items {
            let is_there = after.list.iter().any(|m| m.whole_name().eq_ignore_ascii_case(&item.id));
            match refused.iter().find(|(of, _)| *of == item) {
                _ if !is_there => taken.gone.push(item.clone()),
                Some((_, off)) => taken.stuck_with([item.clone()], off.clone()),
                None => taken.left.push(item.clone()),
            }
        }
        Ok(taken)
    }

    // ---- the drives ----

    fn drive_members(&self, id: &str) -> Result<(Vec<String>, Option<String>), Off> {
        let keyring = SharedKeyring::new(self.drives.keyring.clone(), KeyringNamespace::azlin_shared());
        let server = self.drive_server(id)?;
        let status = keyring.with_drive_token(id, |token| server.drive_status(id, token)).map_err(|e| drive_off(&e.to_string()))?.map_err(|e| drive_off(&e.to_string()))?;
        Ok((status.members, status.you))
    }

    fn drive_server(&self, id: &str) -> Result<TokenServer<'_>, Off> {
        let (_, url) = self.drives.list.iter().find(|(drive, _)| drive == id).ok_or_else(|| Off::refused(Words::new("azworkspace-access-drive-unknown")))?;
        TokenServer::new(url, self.drives.http.as_ref()).map_err(|e| drive_off(&e.to_string()))
    }

    fn look_drive(&self, id: &str) -> Result<Seen, Off> {
        let (members, you) = self.drive_members(id)?;
        let entries = members.iter().filter(|m| Some(*m) != you.as_ref()).map(|m| Entry { item: Ref::new(RefKind::DriveMember, m.as_str(), m.as_str()), person: None, made_at: None }).collect();
        Ok(Seen { entries, ..Seen::default() })
    }

    fn take_drive(&self, id: &str, take: &Take) -> Result<Taken, Off> {
        let keyring = SharedKeyring::new(self.drives.keyring.clone(), KeyringNamespace::azlin_shared());
        let (before, you) = self.drive_members(id)?;
        let server = self.drive_server(id)?;
        let mut refused: Vec<(&Ref, Off)> = Vec::new();
        for item in take.items.iter().filter(|item| before.contains(&item.id)) {
            if you.as_deref() == Some(item.id.as_str()) {
                refused.push((item, Off::refused(Words::new("azworkspace-access-drive-own"))));
            } else if let Err(error) = keyring.remove_member(&server, id, &item.id) {
                refused.push((item, drive_off(&error.to_string())));
            }
        }
        let (after, _) = self.drive_members(id)?;
        let mut taken = Taken::default();
        for item in &take.items {
            match refused.iter().find(|(of, _)| *of == item) {
                _ if !after.contains(&item.id) => taken.gone.push(item.clone()),
                Some((_, off)) => taken.stuck_with([item.clone()], off.clone()),
                None => taken.left.push(item.clone()),
            }
        }
        Ok(taken)
    }

    fn take_previews(&self, host: &str, network: &str) -> Result<Taken, Off> {
        let site = SitePlan { page: String::new(), network: network.to_string(), host: host.to_string() };
        let delivery = self.pages.revoke_previews(&site).map_err(|e| match e {
            PagesError::Unreachable | PagesError::Failed(_) => Off::unreachable(e.words()),
            // azproxy says nothing beside a call for the access
            PagesError::Refused(_) | PagesError::MayStand { .. } | PagesError::NotBuilt(_) | PagesError::Beside { .. } => Off::refused(e.words()),
        })?;
        Ok(Taken { gone: vec![Ref::new(RefKind::PreviewLinks, "", "")], missed: delivery.unconfirmed(), ..Taken::default() })
    }
}

/// A member of the mesh that gave no answer.
fn is_silent(machine: &Machine) -> bool {
    machine.kind == MachineKind::Member && matches!(machine.state, MachineState::Silent(_))
}

fn text<'v>(value: &'v Value, key: &str) -> &'v str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The address of a member of a team: the one it names, else its id when that is an address.
fn person_of(member: &Value) -> Option<String> {
    [text(member, "email"), text(member, "id")].into_iter().find(|t| t.contains('@')).map(str::to_string)
}

fn member_ref(member: &Value) -> Ref {
    let id = if text(member, "id").is_empty() { text(member, "email") } else { text(member, "id") };
    Ref::new(RefKind::SiteMember, id, text(member, "name"))
}

fn seen_site(site: &Site) -> Seen {
    let mode = text(&site.settings, "mode");
    let team = site.settings.get("team").and_then(Value::as_array).cloned().unwrap_or_default();
    Seen {
        entries: if mode == "team" { team.iter().map(|m| Entry { item: member_ref(m), person: person_of(m), made_at: None }).collect() } else { Vec::new() },
        hours: (mode != "anonymous" && site.serial > 0).then(|| site.settings.get("session_hours").and_then(Value::as_u64)).flatten(),
        open_mode: (!matches!(mode, "" | "anonymous" | "team")).then(|| mode.to_string()),
        missed: site.behind.clone(),
        ..Seen::default()
    }
}

fn mesh_off(error: &MeshError) -> Off {
    match error {
        MeshError::Unreachable | MeshError::Failed(_) => Off::unreachable(error.words()),
        _ => Off::refused(error.words()),
    }
}

fn drive_off(detail: &str) -> Off {
    let detail: String = detail.chars().take(160).collect();
    Off::unreachable(Words::new("azworkspace-access-drive-answer").arg("detail", detail))
}

impl AccessSystems for RealSystems {
    fn look(&self, place: &Place) -> Result<Seen, Off> {
        match place {
            Place::Mail { server } => self.give(server, |server, known, _| server.look_at_mail(known, &mut OsRng)),
            Place::Shell { server } => self.give(server, |server, known, keep| server.look_at_ways_in(known, keep, &mut OsRng)),
            Place::Site { host, network } => self.look_site(host, network),
            Place::Mesh => self.look_mesh(),
            Place::Pages => ws_access_pages::look(&self.dir, &self.page_networks, self.pages.as_ref()),
            Place::Drive { id } => self.look_drive(id),
            Place::DeployKeys { host, network } => crate::ws_access_keys::look(&self.keys, host, network, azul_appkit::update::unix_now()),
            // they name nobody: there is nothing to list
            Place::MailAdmin { .. } | Place::Previews { .. } => Ok(Seen::default()),
        }
    }

    fn take(&self, take: &Take) -> Result<Taken, Off> {
        match &take.place {
            Place::Mail { server } => {
                self.give(server, |server, known, _| Ok(server.take_from_mail(known, take.person.address.as_deref(), &take.items, take.whole, &mut OsRng)))
            }
            Place::MailAdmin { server } => {
                self.give(server, |server, known, _| server.new_administrator(known, &mut OsRng).map_err(Off::unreachable))?;
                Ok(Taken { gone: vec![Ref::new(RefKind::AdminPassword, "", "")], ..Taken::default() })
            }
            Place::Shell { server } => self.give(server, |server, known, keep| Ok(server.take_ways_in(known, keep, &take.items, &mut OsRng))),
            Place::Site { host, network } => self.take_site(host, network, take),
            Place::Previews { host, network } => self.take_previews(host, network),
            Place::Mesh => self.take_mesh(take),
            Place::Pages => Ok(ws_access_pages::take(&self.dir, &self.page_networks, self.pages.as_ref(), take, azul_appkit::update::unix_now())),
            Place::Drive { id } => self.take_drive(id, take),
            Place::DeployKeys { host, network } => crate::ws_access_keys::take(&self.keys, host, network, take),
        }
    }

    fn limit_hours(&self, place: &Place, hours: u64) -> Result<Vec<String>, Off> {
        let Place::Site { host, network } = place else { return Ok(Vec::new()) };
        let Some(site) = self.site(host, network)? else { return Ok(Vec::new()) };
        let now = site.settings.get("session_hours").and_then(Value::as_u64);
        if now.is_none_or(|n| n > hours) || !site.behind.is_empty() {
            let mut settings = site.settings.clone();
            if now.is_none_or(|n| n > hours) {
                settings["session_hours"] = Value::from(hours);
            }
            self.put_site(host, network, &settings)?;
        }
        let after = self.site(host, network)?.ok_or_else(|| Off::unreachable(failed("settings")))?;
        match after.settings.get("session_hours").and_then(Value::as_u64) {
            Some(n) if n <= hours => Ok(after.behind),
            _ => Err(Off::refused(failed("session_hours"))),
        }
    }

    fn start_again(&self, server: &str, account: &str) -> Result<Vec<String>, Off> {
        self.give(server, |server, known, _| server.bring_back(known, account, &mut OsRng))
    }
}

#[cfg(test)]
#[path = "ws_access_real_test.rs"]
mod ws_access_real_test;
