//! The systemd unit of the runner. `azrun print-unit` prints it and the install of azproxy writes it, so the server and the program
//! that installs it never disagree about what the runner may do.
//!
//! The runner is a service of its own and not a child of the proxy. The unit of the proxy forbids what an engine needs (a JIT that
//! writes and executes memory, namespaces), and a child inherits those limits. Here the engine may have them, and the runner has
//! only the loopback network, so an app has no route out: `PrivateNetwork=yes`. The proxy reads the files of the versions and the
//! runner reads them through the group `azrun`, which the proxy is a member of (`SupplementaryGroups=azrun` in its unit).

use azlin_sdt::proxy::valid_instance;

use crate::words::Users;

/// What started this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Began {
    ByHand,
    Service,
}

/// Reads it from the environment: the service manager gives every service an `INVOCATION_ID`.
pub fn began(var: &dyn Fn(&str) -> Option<String>) -> Began {
    if var("INVOCATION_ID").is_some() { Began::Service } else { Began::ByHand }
}

/// The share of the memory of the server that the runner and all its apps may take together, in percent, when nobody said another one.
pub const MEMORY_PERCENT: u64 = 60;
/// The least they get, whatever the share: one app needs it.
const LEAST_MIB: u64 = 1024;
/// The folder of the engine, which only root writes. The share that a person chose (`azproxy install --runner-memory`) lies there as a number:
/// each update of the program writes the unit anew, and it keeps the choice.
static SHARE_DIR: &str = "/usr/local/lib/azrun";
/// Where the engine goes on the server: a folder that only root writes, so the app cannot change the program that starts it.
pub static ENGINE_PATH: &str = "/usr/local/lib/azrun/wasmer";

/// Reads the share that a person chose: a whole number from 10 to 90.
///
/// # Errors
///
/// A sentence for anything else.
pub fn percent(text: &str) -> Result<u64, String> {
    text.trim().parse().ok().filter(|percent| (10..=90).contains(percent)).ok_or_else(|| format!("the share of the memory for the apps is a whole number from 10 to 90 (percent), not {:?}", text.trim().chars().take(20).collect::<String>()))
}

/// `MemoryHigh` and `MemoryMax` of the service: above the first the apps are slowed, above the second one of them ends. A server where the
/// share is under the least gets the least. `total_mib` is the memory of the server, when it is known.
#[must_use]
pub fn memory_lines(percent: u64, total_mib: Option<u64>) -> String {
    if total_mib.is_some_and(|total| total * percent / 100 < LEAST_MIB) {
        return format!("MemoryHigh={}M\nMemoryMax={LEAST_MIB}M", LEAST_MIB * 9 / 10);
    }
    format!("MemoryHigh={}%\nMemoryMax={percent}%", percent * 9 / 10)
}

/// The lines of a unit that say when a service that crashed is started again: after a second, and later each time up to ten seconds (a
/// systemd before 254 leaves the last two lines out and starts it after a second each time).
pub const RESTART_LINES: &str = "RestartSec=1\nRestartSteps=5\nRestartMaxDelaySec=10\n";

/// `WatchdogSec` of the units. The question is asked six times in it, so one slow answer ends nothing.
pub const WATCHDOG_SECONDS: u64 = 90;
/// The files that the unit lets the runner open, and each process that it starts (`LimitNOFILE`). A system gives 1024 when nobody says more, and that
/// is less than the caps of the runner (`limits`) need.
pub const UNIT_OPEN_FILES: u64 = 65_536;
/// The most files that one connection of the proxy holds here: its socket twice (one end reads, one writes), and the one to the app with the body of a
/// large request, or a picture of the site's folder in three formats.
pub const FILES_OF_A_CONNECTION: usize = 5;
/// Where the program is installed.
pub static BINARY_PATH: &str = "/usr/local/bin/azrun";
/// The state folder of the default instance of the proxy.
pub static PROXY_ROOT: &str = "/var/lib/azproxy";

/// The names of one runner: the default one, or an instance next to the proxy of the same instance name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    instance: Option<String>,
}

impl Names {
    /// The names of an instance (`None` for the default).
    ///
    /// # Errors
    ///
    /// A sentence for a name that is not 1 to 24 lower case letters, digits and dashes (the rule of the proxy).
    pub fn new(instance: Option<&str>) -> Result<Names, String> {
        match instance {
            None => Ok(Names::default()),
            Some(name) if valid_instance(name) => Ok(Names { instance: Some(name.to_string()) }),
            Some(name) => Err(format!("{name:?} cannot name an instance: an instance name is from 1 to 24 lower case letters, digits and dashes, the first a letter, no dash last, no two dashes in a row")),
        }
    }

    fn suffixed(&self, base: &str) -> String {
        self.instance.as_ref().map_or_else(|| base.to_string(), |name| format!("{base}-{name}"))
    }

    /// The name of the service: `azrun.service` or `azrun-NAME.service`.
    #[must_use]
    pub fn service(&self) -> String {
        format!("{}.service", self.suffixed("azrun"))
    }

    /// The user and the group of the service.
    #[must_use]
    pub fn user(&self) -> String {
        self.suffixed("azrun")
    }

    /// The home of the runner: its mounts, logs, run folders and tools.
    #[must_use]
    pub fn home(&self) -> String {
        format!("/var/lib/{}", self.suffixed("azrun"))
    }

    /// The folder of the socket (the runtime folder of the service).
    #[must_use]
    pub fn runtime_dir(&self) -> String {
        format!("/run/{}", self.suffixed("azrun"))
    }

    /// The socket the proxy connects to.
    #[must_use]
    pub fn socket(&self) -> String {
        format!("{}/azrun.sock", self.runtime_dir())
    }

    /// The state folder of the proxy that goes with this runner.
    #[must_use]
    pub fn proxy_root(&self) -> String {
        self.suffixed(PROXY_ROOT)
    }
}

impl Names {
    /// The file with the share of the memory for the apps of this runner.
    #[must_use]
    pub fn share_file(&self) -> String {
        format!("{SHARE_DIR}/{}", self.suffixed("memory-percent"))
    }
}

fn plain(path: &str) -> bool {
    path.starts_with('/') && path.len() <= 200 && !path.contains("..") && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
}

/// The folders of the home in which folders of the sites lie, and how many steps down. Example: `previews/blog.example/v3/uploads` is three steps down.
/// The update of azproxy gives them back when it goes back to a runner with one user for all sites.
pub static PLACES: [(&str, usize); 6] = [("mounts", 2), ("old", 2), ("notes", 2), ("engine-cache", 2), ("previews", 3), ("apps", 3)];

/// Whether the service of this unit gives each site a user of its own.
#[must_use]
pub fn users_of(text: &str) -> Users {
    if text.lines().any(|line| line.starts_with("ExecStart=!")) { Users::Each } else { Users::One }
}

/// How the service begins, and the rights that it begins with.
fn start_lines(users: Users, user: &str, command: &str) -> String {
    match users {
        Users::Each => format!(
            "# The exclamation mark: the program begins as root, for a few calls of the system. With them it makes a range of users, one for each site, in which
# root of this machine does not exist, and becomes the user above for good. It needs these four rights for that and has none of them afterwards.
ExecStart=!{command_first} as-service {user} {command_rest}
CapabilityBoundingSet=CAP_SETUID CAP_SETGID CAP_SETPCAP CAP_SYS_ADMIN",
            command_first = command.split_once(' ').map_or(command, |(first, _)| first),
            command_rest = command.split_once(' ').map_or("", |(_, rest)| rest),
        ),
        Users::One => format!(
            "# This server does not let the program make a range of users, so all sites have the user above. The service runs without the rights of root.
ExecStart={command}
CapabilityBoundingSet="
        ),
    }
}

/// The unit for a runner that starts the engine `engine` and gives its apps `percent` of the memory ([`memory_lines`]).
///
/// # Errors
///
/// A sentence for a path that is not absolute and plain (it goes into a line of the unit, where a space or a `%` would mean
/// something else).
pub fn unit_text(names: &Names, users: Users, binary: &str, engine: &str, percent: u64, total_mib: Option<u64>) -> Result<String, String> {
    for (what, path) in [("the program", binary), ("the engine", engine)] {
        if !plain(path) {
            return Err(format!("print-unit: {what} {path:?} must be an absolute path of letters, digits and . _ - /"));
        }
    }
    let (user, home, runtime, proxy) = (names.user(), names.home(), names.runtime_dir(), names.proxy_root());
    let which = names.instance.as_ref().map_or_else(String::new, |name| format!(" (instance {name})"));
    Ok(format!(
        "[Unit]
Description=azrun: starts the apps of the sites that azproxy serves, under Wasmer{which}
After=network.target
# However often it ends, it is started again: every app of every site waits for it.
StartLimitIntervalSec=0

[Service]
Type=simple
User={user}
Group={user}
{start}
RuntimeDirectory={runtime_name}
RuntimeDirectoryMode=0750
UMask=0027
# The app has the loopback network and no other: no route out of the machine.
# Its database is reached through the socket of the proxy, which the runner passes
# on from a port of this loopback.
PrivateNetwork=yes
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadOnlyPaths={proxy}
ReadWritePaths={home}
# It cannot change the settings of the kernel. It can write the control groups below: it gives each app a limit for its memory there.
AmbientCapabilities=
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectClock=yes
RestrictSUIDSGID=yes
SystemCallArchitectures=native
# What only root needs does not exist here. Sockets, namespaces, ptrace and the like are not in this line on purpose: the runner refuses them to
# each engine itself and counts who asks, and the kernel would not tell it of a call that this unit had refused already.
SystemCallFilter=~@clock @cpu-emulation @module @mount @obsolete @raw-io @reboot @swap
SystemCallErrorNumber=ENOSYS
# The engine compiles to machine code in memory, which MemoryDenyWriteExecute forbids.
MemoryDenyWriteExecute=no
# A visitor's request holds up to {each} files here (its connection, the one to the app, a large body or a
# picture), and a system gives 1024 when nobody says more.
LimitNOFILE={open_files}
LimitCORE=0
# All apps together. The proxy and the system keep the rest.
{memory}
# The runner makes a control group for each app below the one of the service, and
# one for each process of it, with a hard cap on its memory. It starts in a group
# of its own (a systemd before 254 leaves that line out, and the runner goes there).
Delegate=memory pids
DelegateSubgroup=runner
# One program that takes too much ends alone, and not the runner with every app.
OOMPolicy=continue
# When the memory of the whole server runs out, an app ends first (the runner marks
# each one), then the runner, and the proxy last.
OOMScoreAdjust=200
# The threads of the runner, one for each open request, and the ones of the engine in
# each process of an app, which grow with the processors of the server.
TasksMax=4096
KillMode=control-group
TimeoutStopSec=30
Restart=on-failure
{restart}# azrun says that it answers; one that hangs is started again.
WatchdogSec={watchdog}
NotifyAccess=main

[Install]
WantedBy=multi-user.target
",
        start = start_lines(users, &user, &format!("{binary} serve --home {home} --engine {engine} --socket {runtime}/azrun.sock")),
        restart = RESTART_LINES,
        watchdog = WATCHDOG_SECONDS,
        each = FILES_OF_A_CONNECTION,
        open_files = UNIT_OPEN_FILES,
        memory = memory_lines(percent, total_mib),
        runtime_name = runtime.trim_start_matches("/run/")
    ))
}

#[cfg(test)]
#[path = "unit_test.rs"]
mod tests;
