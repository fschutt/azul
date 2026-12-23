//! The machines this computer installed on: `list`, `remove` and `update`. Each is a function with a result value, so that a
//! program that is not the command line (the Workspace app) calls it and reads the value; the command line prints the value as
//! lines, or as JSON with `--json`.
//!
//! `list` reads the records in `<home>/proxies/`. `remove` stops the service on the server (it is not deleted: its user, its
//! folder with the keys and the pages, the settings and the program stay, and the answer says so) and moves the record away
//! (to `removed-proxies/`, nothing is deleted on this computer either). A proxy that is in a network is not removed: it is
//! taken out of the network first, so that the next deploy to the network does not go to it. `update` is `install` again from the
//! record: the program on the server is brought to the one on this computer, the settings are left as they are.

use azdrive_cli::tools::exit::{self, Failure};

use crate::home::{Home, ProxyRecord};

/// One machine of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub name: String,
    /// `user@host`; empty when the record cannot be read.
    pub login: String,
    pub ssh_port: u16,
    /// Where the proxy answers, `host:port`.
    pub address: String,
    /// What the program on the server said it is, at the last install.
    pub version: String,
    /// The instance on the server, when it is not the first proxy there.
    pub instance: Option<String>,
    /// What the proxy follows, when it is connected.
    pub follows: Option<String>,
    /// The networks the proxy is a member of.
    pub networks: Vec<String>,
    /// Why the record cannot be read, when it cannot.
    pub problem: Option<String>,
}

impl Machine {
    fn of(record: &ProxyRecord, networks: Vec<String>) -> Machine {
        Machine {
            name: record.name.clone(),
            login: record.login.clone(),
            ssh_port: record.ssh_port,
            address: record.address(),
            version: record.version.replace('_', " "),
            instance: record.instance.clone(),
            follows: record.object.clone(),
            networks,
            problem: None,
        }
    }
}

/// The networks `name` is a member of, in the order of their names.
#[must_use]
pub fn networks_of(home: &Home, name: &str) -> Vec<String> {
    home.network_names().into_iter().filter(|network| home.network(network).is_ok_and(|one| one.members.iter().any(|member| member == name))).collect()
}

/// Refuses a proxy that is a member of a network.
///
/// # Errors
///
/// A refusal (2, `in-network`) whose sentence names the command that takes the proxy out of each network.
pub fn check_not_in_network(home: &Home, name: &str) -> Result<(), Failure> {
    let networks = networks_of(home, name);
    if networks.is_empty() {
        return Ok(());
    }
    let steps: Vec<String> = networks.iter().map(|network| format!("azproxy network remove {network} {name}")).collect();
    Err(Failure::new(exit::REFUSED, "in-network", format!("{name} is a member of {}, and the next deploy to the network would still go to it. Take it out first: {}", networks.join(", "), steps.join(" ; "))))
}

/// The machines this computer installed on, by name. A record that cannot be read is a line of its own with the reason.
#[must_use]
pub fn list(home: &Home) -> Vec<Machine> {
    home.names()
        .into_iter()
        .map(|name| match home.record(&name) {
            Ok(record) => Machine::of(&record, networks_of(home, &name)),
            Err(failure) => Machine { name, login: String::new(), ssh_port: 0, address: String::new(), version: String::new(), instance: None, follows: None, networks: Vec::new(), problem: Some(failure.message) },
        })
        .collect()
}

/// The lines of `azproxy list`.
#[must_use]
pub fn list_text(machines: &[Machine]) -> String {
    if machines.is_empty() {
        return "no proxies yet\nNext: azproxy install --ssh USER@HOST --name web1\n".to_string();
    }
    let mut text = String::new();
    for machine in machines {
        if let Some(problem) = &machine.problem {
            text.push_str(&format!("{:<16} unreadable: {problem}\n", machine.name));
            continue;
        }
        let follows = machine.follows.as_deref().map_or_else(|| "not connected".to_string(), |object| format!("follows {object}"));
        let networks = if machine.networks.is_empty() { String::new() } else { format!("  in {}", machine.networks.join(", ")) };
        text.push_str(&format!("{:<16} {}:{}  http://{}/  {follows}{networks}\n", machine.name, machine.login, machine.ssh_port, machine.address));
    }
    text.push_str("Next: azproxy status\n");
    text
}

/// `azproxy list --json`.
#[must_use]
pub fn list_json(machines: &[Machine]) -> String {
    let rows: Vec<serde_json::Value> = machines
        .iter()
        .map(|machine| {
            serde_json::json!({
                "name": machine.name,
                "login": machine.login,
                "ssh_port": machine.ssh_port,
                "address": machine.address,
                "version": machine.version,
                "instance": machine.instance,
                "follows": machine.follows,
                "networks": machine.networks,
                "problem": machine.problem,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({ "machines": rows })).unwrap_or_default() + "\n"
}

#[cfg(feature = "install")]
pub use remote_part::{remove, remove_script, update, How, Removed, Stopped, Updated};

#[cfg(feature = "install")]
mod remote_part {
    use std::{
        io::Write,
        path::{Path, PathBuf},
    };

    use azdrive_cli::tools::exit::{self, Failure};
    use azul_crypto::Rng;
    use azworkspace_core::ssh::{HostKey, SshTransport, Target};

    use crate::{
        home::{split_login, Home},
        install::{self, InstallArgs, Installed},
        remote::{pick, Remote, SCRIPT_SECONDS},
        unit::{Instance, Mode, BINARY_PATH},
    };

    /// How far `remove` goes.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum How {
        /// Stop the service and keep everything on the server (the default).
        Stop,
        /// Do not ask the server: the machine is gone.
        Forget,
        /// Stop the service and delete it from the server: the unit, the settings, the state folder with its keys and pages, the
        /// user, and the program when no other proxy of the server uses it.
        Uninstall,
    }

    /// What happened to the service.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Stopped {
        /// It was stopped and will not start again at boot.
        Stopped,
        /// The server has no such service (it was removed by hand, or never installed).
        NotThere,
        /// The server was not asked (`--forget`).
        NotAsked,
    }

    impl Stopped {
        /// The word of the JSON output.
        #[must_use]
        pub fn word(self) -> &'static str {
            match self {
                Stopped::Stopped => "stopped",
                Stopped::NotThere => "not-there",
                Stopped::NotAsked => "not-asked",
            }
        }
    }

    /// What `remove` did.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Removed {
        pub name: String,
        pub login: String,
        /// The service on the server.
        pub service: String,
        pub stopped: Stopped,
        /// Where the record of this computer was moved to.
        pub record: PathBuf,
        /// What stays on the server.
        pub left_on_server: Vec<String>,
        /// Whether the proxy was deleted from the server (`--uninstall`).
        pub uninstalled: bool,
        /// What `--uninstall` deleted on the server, for the mode of the proxy (`its unit`, `its user`, ...): empty without it.
        pub deleted: Vec<String>,
    }

    impl Removed {
        /// The lines `remove` prints.
        #[must_use]
        pub fn to_text(&self) -> String {
            let first = match self.stopped {
                Stopped::Stopped if self.uninstalled => format!("{} on {} is stopped and deleted: {}\n", self.service, self.login, listed(&self.deleted)),
                Stopped::Stopped => format!("{} on {} is stopped and will not start again\n", self.service, self.login),
                Stopped::NotThere => format!("{} is not on {}: there was nothing to stop\n", self.service, self.login),
                Stopped::NotAsked => format!("{} was not asked: {} may still run if the machine is there\n", self.login, self.service),
            };
            let mut text = format!("{first}{:?} is no longer in your list; its record is kept in {}\n", self.name, self.record.display());
            if self.stopped != Stopped::NotAsked && !self.left_on_server.is_empty() {
                text.push_str(&format!("left on the server: {}\n", self.left_on_server.join("; ")));
            }
            text.push_str("Next: azproxy list\n");
            text
        }

        /// The same as JSON.
        #[must_use]
        pub fn to_json(&self) -> serde_json::Value {
            serde_json::json!({
                "name": self.name,
                "login": self.login,
                "service": self.service,
                "stopped": self.stopped.word(),
                "record": self.record.display().to_string(),
                "uninstalled": self.uninstalled,
                "left_on_server": self.left_on_server,
                "deleted": self.deleted,
            })
        }
    }

    /// The script that stops the service of the instance and keeps it from starting at boot. It deletes nothing, unless
    /// `uninstall` is set: then it also deletes the unit, the settings, the state folder (the keys and the pages), the user, and
    /// the program when no other unit of azproxy is left on the server. It says `PROGRAM=removed` or `PROGRAM=kept`, and `STAYS=` for each
    /// [`Part`] that is still there when it looks at the end.
    #[must_use]
    pub fn remove_script(instance: &Instance, uninstall: bool) -> String {
        let (service, user, root, config) = (instance.service(), instance.user(), instance.root(), instance.config_path());
        if instance.mode() == Mode::User {
            return remove_user_script(instance, uninstall);
        }
        let mut script = format!(
            "set -u\n\
             if [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n\
             if [ -n \"$SUDO\" ] && ! sudo -n true 2>/dev/null; then echo 'AZ-ERROR=no-sudo' >&2; exit 41; fi\n\
             if $SUDO systemctl cat {service} >/dev/null 2>&1; then\n\
               if $SUDO systemctl disable --now {service} >/dev/null 2>&1; then echo 'SERVICE=stopped'; else echo 'AZ-ERROR=stop' >&2; exit 42; fi\n\
             else\n\
               echo 'SERVICE=none'\n\
             fi\n"
        );
        if uninstall {
            script.push_str(&format!(
                "$SUDO rm -f /etc/systemd/system/{service}\n\
                 $SUDO systemctl daemon-reload >/dev/null 2>&1 || true\n\
                 $SUDO rm -f {config}\n\
                 $SUDO rmdir /etc/azproxy >/dev/null 2>&1 || true\n\
                 case {root} in /var/lib/azproxy|/var/lib/azproxy-[a-z]*) $SUDO rm -rf -- {root};; esac\n\
                 $SUDO userdel {user} >/dev/null 2>&1 || true\n\
                 if ls /etc/systemd/system/azproxy*.service >/dev/null 2>&1; then echo 'PROGRAM=kept'; else $SUDO rm -f {BINARY_PATH}; if [ -e {BINARY_PATH} ]; then echo 'STAYS=program'; else echo 'PROGRAM=removed'; fi; fi\n\
                 if [ -e /etc/systemd/system/{service} ]; then echo 'STAYS=unit'; fi\n\
                 if $SUDO test -e {config}; then echo 'STAYS=settings'; fi\n\
                 if $SUDO test -e {root}; then echo 'STAYS=folder'; fi\n\
                 if id {user} >/dev/null 2>&1; then echo 'STAYS=user'; fi\n"
            ));
        }
        script
    }

    /// [`remove_script`] for a service of the user: the same steps with `systemctl --user` and the folders in the home of the user,
    /// and no user to delete.
    fn remove_user_script(instance: &Instance, uninstall: bool) -> String {
        let (service, root, config, config_dir, unit, binary) = (instance.service(), instance.root(), instance.config_path(), instance.config_dir(), instance.unit_path(), instance.binary());
        let mut script = format!(
            "set -u\n{privilege}\
             if systemctl --user cat {service} >/dev/null 2>&1; then\n\
               if systemctl --user disable --now {service} >/dev/null 2>&1; then echo 'SERVICE=stopped'; else echo 'AZ-ERROR=stop' >&2; exit 42; fi\n\
             else\n\
               echo 'SERVICE=none'\n\
             fi\n",
            privilege = instance.privilege()
        );
        if uninstall {
            script.push_str(&format!(
                "rm -f \"{unit}\"\n\
                 systemctl --user daemon-reload >/dev/null 2>&1 || true\n\
                 rm -f \"{config}\"\n\
                 rmdir \"{config_dir}\" >/dev/null 2>&1 || true\n\
                 case \"{root}\" in \"$HOME\"/.local/share/azproxy|\"$HOME\"/.local/share/azproxy-[a-z]*) rm -rf -- \"{root}\";; esac\n\
                 if ls \"$HOME\"/.config/systemd/user/azproxy*.service >/dev/null 2>&1; then echo 'PROGRAM=kept'; else rm -f \"{binary}\"; if [ -e \"{binary}\" ]; then echo 'STAYS=program'; else echo 'PROGRAM=removed'; fi; fi\n\
                 if [ -e \"{unit}\" ]; then echo 'STAYS=unit'; fi\n\
                 if [ -e \"{config}\" ]; then echo 'STAYS=settings'; fi\n\
                 if [ -e \"{root}\" ]; then echo 'STAYS=folder'; fi\n"
            ));
        }
        script
    }

    /// A part of a proxy on its server that `--uninstall` deletes. The words are the ones of the script.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Part {
        Unit,
        Settings,
        Folder,
        User,
        Program,
    }

    impl Part {
        const ALL: [Part; 5] = [Part::Unit, Part::Settings, Part::Folder, Part::User, Part::Program];

        const fn word(self) -> &'static str {
            match self {
                Part::Unit => "unit",
                Part::Settings => "settings",
                Part::Folder => "folder",
                Part::User => "user",
                Part::Program => "program",
            }
        }

        /// What it is, with its place on the server.
        fn named(self, instance: &Instance) -> String {
            match self {
                Part::Unit => format!("the unit {}", shown(&instance.unit_path())),
                Part::Settings => format!("the settings {}", shown(&instance.config_path())),
                Part::Folder => format!("the folder {} with its keys and pages", shown(&instance.root())),
                Part::User => format!("the user {}", instance.user()),
                Part::Program => format!("the program {}", shown(&instance.binary())),
            }
        }
    }

    /// The parts that the script found when everything was deleted. A word that this program does not know is one too.
    pub(super) fn stays(output: &str, instance: &Instance) -> Vec<String> {
        let words = output.lines().filter_map(|line| line.trim().strip_prefix("STAYS="));
        words.map(|word| Part::ALL.into_iter().find(|part| part.word() == word).map_or_else(|| word.to_string(), |part| part.named(instance))).collect()
    }

    /// `a, b, and c`: the parts of a list in a sentence.
    fn listed(parts: &[String]) -> String {
        match parts {
            [] => String::new(),
            [one] => one.clone(),
            [first @ .., last] => format!("{}, and {last}", first.join(", ")),
        }
    }

    /// What `--uninstall` deletes on the server for `instance`: a service of the system has a user of its own, one of the user has
    /// none. The program is named when the script said that it went too (no other proxy of the server uses it).
    fn deleted_parts(instance: &Instance, program_removed: bool) -> Vec<String> {
        let mut parts = vec!["its unit".to_string(), "its settings".to_string(), "its folder with the keys and the pages".to_string()];
        if instance.mode() == Mode::System {
            parts.push("its user".to_string());
        }
        if program_removed {
            parts.push(format!("the program {}", shown(&instance.binary())));
        }
        parts
    }

    /// A path of the server as a person reads it: `~` for the home of the user.
    fn shown(path: &str) -> String {
        path.replace("$HOME", "~")
    }

    /// Stops the service of the proxy `name` on its server and takes it out of the list of this computer. With [`How::Forget`]
    /// the server is not asked (the machine is gone). Nothing is deleted on the server unless [`How::Uninstall`] says so; the
    /// record of this computer is always kept, in `removed-proxies`.
    ///
    /// # Errors
    ///
    /// A failure (2) for a proxy this computer does not know or that is a member of a network (`in-network`: the sentence names
    /// the command that takes it out), a connection that does not work, a host key that is not the confirmed one, a service
    /// that cannot be stopped; (74) for the disk. `uninstall-left` (1) when a part of it is still on the server after `--uninstall`: the
    /// record stays in the list, so that the command can be said again.
    pub fn remove(ssh: &dyn SshTransport, home: &Home, name: &str, how: How, now: u64) -> Result<Removed, Failure> {
        let record = home.record(name)?;
        super::check_not_in_network(home, name)?;
        let instance = record.server()?;
        let mut program_kept = true;
        let stopped = if how == How::Forget {
            Stopped::NotAsked
        } else {
            let (user, host) = split_login(&record.login)?;
            let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
            let remote = Remote::new(ssh, target);
            remote.validate()?;
            let mut never = |_: &HostKey| false;
            crate::remote::trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
            let output = remote.run_ok(&remove_script(&instance, how == How::Uninstall), SCRIPT_SECONDS, "stopping the service")?;
            let stays = stays(&output.stdout, &instance);
            if !stays.is_empty() {
                return Err(Failure::new(
                    exit::FAILED,
                    "uninstall-left",
                    format!("{} on {} is stopped, and not everything could be deleted. Still on the server: {}. {name:?} stays in your list: delete these on the server, or say the command again", instance.service(), record.login, listed(&stays)),
                ));
            }
            program_kept = pick(&output, "PROGRAM").as_deref() != Some("removed");
            if pick(&output, "SERVICE").as_deref() == Some("stopped") {
                Stopped::Stopped
            } else {
                Stopped::NotThere
            }
        };
        let moved = home.retire_record(name, now)?;
        let uninstalled = how == How::Uninstall;
        let program = shown(&instance.binary());
        let left_on_server = if uninstalled {
            if program_kept { vec![format!("the program {program} (another proxy of this server uses it)")] } else { Vec::new() }
        } else {
            let mut left = vec![format!("the folder {} (its keys and pages)", shown(&instance.root())), format!("the settings {}", shown(&instance.config_path())), format!("the program {program}")];
            if instance.mode() == Mode::System {
                left.insert(0, format!("the user {}", instance.user()));
            }
            left
        };
        let deleted = if uninstalled { deleted_parts(&instance, !program_kept) } else { Vec::new() };
        Ok(Removed { name: name.to_string(), login: record.login, service: instance.service(), stopped, record: moved, left_on_server, uninstalled, deleted })
    }

    /// What `update` did for one proxy.
    #[derive(Debug)]
    pub struct Updated {
        pub name: String,
        pub result: Result<Installed, Failure>,
    }

    /// Brings the program on the server of each named proxy (all of them when `names` is empty) to the one on this computer:
    /// `install` again, from the record. The settings on the server stay as they are. A proxy that fails does not stop the
    /// others; each failure is a line on `err`. `ask` is the answer to "is this your server" for a host key that is new (the
    /// first argument is the login), which a proxy installed from this computer never needs.
    ///
    /// # Errors
    ///
    /// A failure (2) when there is no proxy to update.
    #[allow(clippy::too_many_arguments)]
    pub fn update(ssh: &dyn SshTransport, home: &Home, names: &[String], binary: Option<&Path>, beside: Option<&Path>, source: Option<&crate::server_program::ServerSource>, ask: &mut dyn FnMut(&str, &HostKey) -> bool, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Vec<Updated>, Failure> {
        let names: Vec<String> = if names.is_empty() { home.names() } else { names.to_vec() };
        if names.is_empty() {
            return Err(Failure::new(exit::REFUSED, "no-proxies", "there is no proxy to update. Install one: azproxy install --ssh USER@HOST"));
        }
        let mut done = Vec::new();
        for name in names {
            let result = update_one(ssh, home, &name, binary, beside, source, ask, rng, out, err);
            if let Err(failure) = &result {
                let _ = writeln!(err, "azproxy: {name}: {}", failure.message);
            }
            done.push(Updated { name, result });
        }
        Ok(done)
    }

    #[allow(clippy::too_many_arguments)]
    fn update_one(ssh: &dyn SshTransport, home: &Home, name: &str, binary: Option<&Path>, beside: Option<&Path>, source: Option<&crate::server_program::ServerSource>, ask: &mut dyn FnMut(&str, &HostKey) -> bool, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Installed, Failure> {
        let record = home.record(name)?;
        let label = record.login.clone();
        // An instance needs its port, and gets the one it has: what is on the server is written again as it is.
        let (port, bind) = if record.instance.is_some() { (Some(record.port), Some(record.bind.clone())) } else { (None, None) };
        let args = InstallArgs { ssh: format!("{}:{}", record.login, record.ssh_port), key: record.key.clone(), name: Some(record.name.clone()), binary: binary.map(Path::to_path_buf), port, bind, instance: record.instance.clone(), server_source: source.cloned(), ..InstallArgs::default() };
        install::run(ssh, home, &args, beside, &mut |key| ask(&label, key), rng, out, err)
    }
}

#[cfg(test)]
#[path = "machines_test.rs"]
mod tests;
