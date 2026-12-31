//! The systemd unit of the proxy. `azproxy print-unit` prints it and `install` writes it, so the server
//! and the program that installs it never disagree about what the service may do: it runs as its own
//! user, gets no new privileges, sees the disk read-only except its state folder, and can bind a low port
//! and nothing else of the system's powers.
//!
//! A server runs one proxy with the names azproxy has always used. A second proxy on the same server is an
//! instance ([`Instance`]) and has names of its own, made from its name: the service, the user, the state folder and
//! the settings file.

use std::path::{Path, PathBuf};

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::proxy::valid_instance;

use crate::config::DEFAULT_ROOT;

/// Where the program is installed. Every instance of a server shares it.
pub static BINARY_PATH: &str = "/usr/local/bin/azproxy";
/// Where the settings are.
pub static CONFIG_PATH: &str = "/etc/azproxy/azproxy.conf";
/// The name of the service.
pub static SERVICE: &str = "azproxy.service";
/// The user and the group of the service.
pub static USER: &str = "azproxy";

/// What an instance name must be, in words: the sentence for a name that is not one.
pub static INSTANCE_RULE: &str = "an instance name is from 1 to 24 lower case letters, digits and dashes, the first a letter, no dash last, no two dashes in a row";

/// How a proxy is installed on its server: a service of the system, or a service of the user that signs in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// A service of the system with a user of its own (`install` needs root or `sudo` without a password).
    #[default]
    System,
    /// A service of the user that signs in (`systemctl --user`), with every file in the home of that user. It needs no
    /// `sudo`; it listens on ports from 1024 up unless the server lets every user take a lower one.
    User,
}

impl Mode {
    /// The word of the record and of `--mode`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Mode::System => "system",
            Mode::User => "user",
        }
    }

    /// The mode of a word, `None` for a word that names none.
    #[must_use]
    pub fn parse(word: &str) -> Option<Mode> {
        match word {
            "system" => Some(Mode::System),
            "user" => Some(Mode::User),
            _ => None,
        }
    }
}

/// The folders of a proxy that is a service of the user, under the home of that user (`$HOME` in a script, `%h` in a unit).
static USER_BIN: &str = ".local/bin/azproxy";
static USER_ROOT: &str = ".local/share/azproxy";
static USER_CONFIG_DIR: &str = ".config/azproxy";
static USER_UNIT_DIR: &str = ".config/systemd/user";

/// The lines of a script for a service of the system that set `SUDO`, what the steps outside the folder of the proxy run through
/// (the unit, the program, the settings, the user), and `AS`, what every step inside the folder runs through: the user the
/// proxy runs as, so that a link that the service user made in its own folder leads to no place that the service user could
/// not reach already; then the folder `/`, so that no step starts in a folder that the service user cannot enter.
#[must_use]
pub fn system_privilege(user: &str) -> String {
    format!("if [ \"$(id -u)\" = 0 ]; then SUDO=''; AS='runuser -u {user} --'; else SUDO='sudo -n'; AS='sudo -n -u {user}'; fi\ncd /\n")
}

/// One proxy on a server. The default instance has the names above. An instance with a name has names of its own: the
/// service `azproxy-NAME.service`, the user `azproxy-NAME`, the state folder `/var/lib/azproxy-NAME` and the settings file
/// `/etc/azproxy/azproxy-NAME.conf`. The name is checked when the instance is made, and no name of a unit, a user or a path
/// is made from anything that was not checked.
///
/// An instance is also the table of the paths of the proxy on its server, for both [`Mode`]s: every script reads its paths
/// from here. A service of the user keeps the program in `~/.local/bin`, the state in `~/.local/share/azproxy[-NAME]`, the
/// settings in `~/.config/azproxy` and the unit in `~/.config/systemd/user`; in a script these paths start with `$HOME`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Instance {
    name: Option<String>,
    mode: Mode,
}

impl Instance {
    /// The instance of that name, or the default one for `None`, as a service of the system.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that is not one ([`INSTANCE_RULE`]).
    pub fn new(name: Option<&str>) -> Result<Instance, Failure> {
        match name {
            None => Ok(Instance::default()),
            Some(name) if valid_instance(name) => Ok(Instance { name: Some(name.to_string()), mode: Mode::System }),
            Some(name) => Err(Failure::usage(format!("{name:?} cannot name an instance: {INSTANCE_RULE}"))),
        }
    }

    /// The instance that has this state folder on the server where this program runs: `/var/lib/azproxy-shop` is `shop`, and `/home/ada/.local/share/azproxy`
    /// is the default one as a service of the user with the home `/home/ada`. `None` for a folder that no install makes, for example the one of a trial.
    #[must_use]
    pub fn of_root(root: &Path, home: Option<&Path>) -> Option<Instance> {
        let name = match root.file_name()?.to_str()?.strip_prefix("azproxy")? {
            "" => None,
            rest => Some(rest.strip_prefix('-')?),
        };
        let instance = Instance::new(name).ok()?;
        [Mode::System, Mode::User].into_iter().map(|mode| instance.clone().in_mode(mode)).find(|one| in_home(&one.root(), home).as_deref() == Some(root))
    }

    /// The same instance installed in `mode`.
    #[must_use]
    pub fn in_mode(self, mode: Mode) -> Instance {
        Instance { mode, ..self }
    }

    /// The name, or `None` for the default instance.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// How the proxy is installed.
    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// `-NAME` for an instance with a name, else nothing.
    fn suffix(&self) -> String {
        self.name.as_ref().map_or_else(String::new, |name| format!("-{name}"))
    }

    /// The name of the service.
    #[must_use]
    pub fn service(&self) -> String {
        format!("azproxy{}.service", self.suffix())
    }

    /// The name of the service of the watch (`azproxy alert on`): `alert-azproxy.service`, for the instance `shop` `alert-azproxy-shop.service`. Its unit
    /// lies beside the one of the proxy. It begins with another word because the proxies of a server are found by the names `azproxy.service` and
    /// `azproxy-NAME.service`: a watch with such a name counts as a second proxy, and an update stops when it finds two.
    #[must_use]
    pub fn watch_service(&self) -> String {
        format!("alert-{}", self.service())
    }

    /// The user and the group of a service of the system. A service of the user runs as the user that signs in.
    #[must_use]
    pub fn user(&self) -> String {
        self.name.as_ref().map_or_else(|| USER.to_string(), |name| format!("azproxy-{name}"))
    }

    /// The program.
    #[must_use]
    pub fn binary(&self) -> String {
        match self.mode {
            Mode::System => BINARY_PATH.to_string(),
            Mode::User => format!("$HOME/{USER_BIN}"),
        }
    }

    /// The state folder.
    #[must_use]
    pub fn root(&self) -> String {
        match self.mode {
            Mode::System => format!("{DEFAULT_ROOT}{}", self.suffix()),
            Mode::User => format!("$HOME/{USER_ROOT}{}", self.suffix()),
        }
    }

    /// The state folder as one word of a script: in single quotes for a service of the system, in double quotes for one of the
    /// user, so that the shell reads `$HOME`. The folder is made of checked names only, so neither quote is in it.
    #[must_use]
    pub fn root_word(&self) -> String {
        match self.mode {
            Mode::System => format!("'{}'", self.root()),
            Mode::User => format!("\"{}\"", self.root()),
        }
    }

    /// The line of a script that sets `AS`, what a step inside the folder of the proxy runs through: the user of a service of
    /// the system, nothing for a service of the user (the script runs as that user already).
    #[must_use]
    pub fn as_line(&self) -> String {
        match self.mode {
            Mode::System => format!("if [ \"$(id -u)\" = 0 ]; then AS='runuser -u {user} --'; else AS='sudo -n -u {user}'; fi\n", user = self.user()),
            Mode::User => "AS=''\n".to_string(),
        }
    }

    /// The folder of the settings files.
    #[must_use]
    pub fn config_dir(&self) -> String {
        match self.mode {
            Mode::System => "/etc/azproxy".to_string(),
            Mode::User => format!("$HOME/{USER_CONFIG_DIR}"),
        }
    }

    /// The settings file.
    #[must_use]
    pub fn config_path(&self) -> String {
        format!("{}/azproxy{}.conf", self.config_dir(), self.suffix())
    }

    /// The unit file.
    #[must_use]
    pub fn unit_path(&self) -> String {
        match self.mode {
            Mode::System => format!("/etc/systemd/system/{}", self.service()),
            Mode::User => format!("$HOME/{USER_UNIT_DIR}/{}", self.service()),
        }
    }

    /// The unit file of the watch, beside the one of the proxy.
    #[must_use]
    pub fn watch_unit_path(&self) -> String {
        // the name of the service stands once in the path, at its end
        self.unit_path().replace(&format!("/{}", self.service()), &format!("/{}", self.watch_service()))
    }

    /// What a script runs `systemctl` as: `$SUDO systemctl` for a service of the system, `systemctl --user` for one of the user.
    #[must_use]
    pub fn systemctl(&self) -> &'static str {
        match self.mode {
            Mode::System => "$SUDO systemctl",
            Mode::User => "systemctl --user",
        }
    }

    /// What a script runs `journalctl` as for the log of the service.
    #[must_use]
    pub fn journal(&self) -> String {
        match self.mode {
            Mode::System => format!("$SUDO journalctl -u {}", self.service()),
            Mode::User => format!("journalctl --user -u {}", self.service()),
        }
    }

    /// The first lines of every script for this proxy: `SUDO` and `AS` ([`system_privilege`]); for a service of the user both
    /// are empty, and `XDG_RUNTIME_DIR` is set so that `systemctl --user` finds the manager of the user over ssh.
    #[must_use]
    pub fn privilege(&self) -> String {
        match self.mode {
            Mode::System => system_privilege(&self.user()),
            Mode::User => "SUDO=''; AS=''\nXDG_RUNTIME_DIR=\"${XDG_RUNTIME_DIR:-/run/user/$(id -u)}\"; export XDG_RUNTIME_DIR\nDBUS_SESSION_BUS_ADDRESS=\"${DBUS_SESSION_BUS_ADDRESS:-unix:path=$XDG_RUNTIME_DIR/bus}\"; export DBUS_SESSION_BUS_ADDRESS\ncd /\n".to_string(),
        }
    }

    /// What follows the program on the server so that it finds the settings of this instance: nothing for the default one of
    /// the system.
    #[must_use]
    pub fn config_flag(&self) -> String {
        if self.name.is_none() && self.mode == Mode::System {
            String::new()
        } else {
            format!(" --config {}", self.config_path())
        }
    }

    /// What follows `print-unit` on the server so that it prints the unit of this instance: nothing for the default one of the
    /// system.
    #[must_use]
    pub fn instance_flag(&self) -> String {
        let name = self.name.as_ref().map_or_else(String::new, |name| format!(" --instance {name}"));
        match self.mode {
            Mode::System => name,
            Mode::User => format!("{name} --mode user"),
        }
    }
}

/// A path of an [`Instance`] on the server itself, where `$HOME` is the folder `home`. `None` for a path in a home that is not known.
#[must_use]
pub fn in_home(path: &str, home: Option<&Path>) -> Option<PathBuf> {
    match path.strip_prefix("$HOME/") {
        Some(rest) => Some(home?.join(rest)),
        None => Some(PathBuf::from(path)),
    }
}

/// The system calls of the program and what it may use of the machine. The group of systemd for a service holds more than a web server needs: the
/// second line takes out the ring, pages that are lent to a pipe, the memory of other processes, the keys of the kernel and a change of the user,
/// where most holes of kernels were. A call that is missing answers as in a kernel that has none, and the program goes the plain way.
static CALLS: &str = "SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallFilter=~@aio @keyring @setuid splice vmsplice tee userfaultfd process_vm_readv process_vm_writev process_madvise kcmp pidfd_getfd name_to_handle_at personality remap_file_pages
SystemCallErrorNumber=ENOSYS
RestrictRealtime=true
# Each request that waits has a thread (the setting busy-requests goes up to 4096).
TasksMax=8192
MemoryMax=80%
";

/// The unit for a proxy that keeps its state in `root`, as the instance `instance`.
///
/// # Errors
///
/// A usage failure (64) for a root that is not an absolute path of plain characters (it goes into a line
/// of the unit, where a space or a `%` would mean something else).
pub fn unit_text(root: &str, instance: &Instance) -> Result<String, Failure> {
    let plain = root.starts_with('/') && root.len() <= 200 && !root.contains("..") && root.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b));
    if !plain {
        return Err(Failure::usage(format!("print-unit: the root {root:?} must be an absolute path of letters, digits and . _ - /")));
    }
    // The folder in memory (/run) holds the key the visitors of today are counted with ([`crate::numbers::key`]): it outlives a restart of
    // the program and not one of the machine.
    let suffix = instance.suffix();
    let which = instance.name().map_or_else(String::new, |name| format!(" (instance {name})"));
    let open_files = crate::limits::UNIT_OPEN_FILES;
    // The program says that its listeners answer ([`azrun::watchdog`]); one that hangs is started again.
    let watchdog = azrun::unit::WATCHDOG_SECONDS;
    // However often it ends, it is started again: every site waits for it.
    let restart = azrun::unit::RESTART_LINES;
    if instance.mode() == Mode::User {
        // A unit of the user names the home as %h. The manager of a user cannot make namespaces, so the unit keeps to what
        // the kernel enforces without them: no new privileges and a filter of the system calls.
        return Ok(format!(
            "[Unit]
Description=azproxy: serves the newest verified .sdt file of a drive as static pages{which}
Documentation=man:azproxy(1)
StartLimitIntervalSec=0

[Service]
Type=simple
ExecStart=%h/{USER_BIN} serve --config %h/{USER_CONFIG_DIR}/azproxy{suffix}.conf --root {root}
Restart=on-failure
{restart}WatchdogSec={watchdog}
NotifyAccess=main
UMask=0077
RuntimeDirectory=azproxy{suffix}
RuntimeDirectoryMode=0700
RuntimeDirectoryPreserve=restart
LimitNOFILE={open_files}
LimitCORE=0
NoNewPrivileges=true
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=true
LockPersonality=true
MemoryDenyWriteExecute=true
{CALLS}RestrictSUIDSGID=true

[Install]
WantedBy=default.target
"
        ));
    }
    let user = instance.user();
    let config = instance.config_path();
    Ok(format!(
        "[Unit]
Description=azproxy: serves the newest verified .sdt file of a drive as static pages{which}
Documentation=man:azproxy(1)
After=network-online.target
Wants=network-online.target
StartLimitIntervalSec=0

[Service]
Type=simple
User={user}
Group={user}
ExecStart={BINARY_PATH} serve --config {config} --root {root}
Restart=on-failure
{restart}WatchdogSec={watchdog}
NotifyAccess=main
# When the memory of the server runs out, the apps end before the proxy.
OOMScoreAdjust=-900
UMask=0077
RuntimeDirectory=azproxy{suffix}
RuntimeDirectoryMode=0700
RuntimeDirectoryPreserve=restart
LimitNOFILE={open_files}
LimitCORE=0
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=true
LockPersonality=true
MemoryDenyWriteExecute=true
{CALLS}ProtectKernelLogs=true
ProtectClock=true
ProtectHostname=true
ProtectProc=invisible
ProcSubset=pid
RestrictSUIDSGID=true
ReadWritePaths={root}
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE

[Install]
WantedBy=multi-user.target
"
    ))
}

#[cfg(test)]
#[path = "unit_test.rs"]
mod tests;
