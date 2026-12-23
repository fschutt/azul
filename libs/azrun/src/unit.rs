//! The systemd unit of the runner. `azrun print-unit` prints it and the install of azproxy writes it, so the server and the program
//! that installs it never disagree about what the runner may do.
//!
//! The runner is a service of its own and not a child of the proxy. The unit of the proxy forbids what an engine needs (a JIT that
//! writes and executes memory, namespaces), and a child inherits those limits. Here the engine may have them, and the runner has
//! only the loopback network, so an app has no route out: `PrivateNetwork=yes`. The proxy reads the files of the versions and the
//! runner reads them through the group `azrun`, which the proxy is a member of (`SupplementaryGroups=azrun` in its unit).

use azlin_sdt::proxy::valid_instance;

/// The variable by which the runner sees that its service has a unit that is fit for server functions. An update of the program leaves the unit
/// of the server as it is; an install writes it.
pub static UNIT_ENV: &str = "AZRUN_UNIT";
pub const UNIT_NUMBER: u32 = 3;
/// The first unit that is fit for server functions, and the first one that hands the control of memory to the runner ([`crate::cap`]).
pub const FUNCTIONS_SINCE: u32 = 2;
pub const CAPS_SINCE: u32 = 3;

/// What started this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Unit {
    ByHand,
    /// A service whose unit is from before the numbers.
    WithoutNumber,
    Number(u32),
}

/// Reads it from the environment: the service manager gives every service an `INVOCATION_ID`.
pub fn unit_of(var: &dyn Fn(&str) -> Option<String>) -> Unit {
    if var("INVOCATION_ID").is_none() {
        return Unit::ByHand;
    }
    var(UNIT_ENV).and_then(|text| text.parse().ok()).map_or(Unit::WithoutNumber, Unit::Number)
}

/// Why this process runs no server functions: it is a service whose unit is older than they are. Without `OOMPolicy=continue` one function
/// that takes too much memory would end the runner and every app with it.
#[must_use]
pub fn too_old_for_functions(var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let too_old = match unit_of(var) {
        Unit::ByHand => false,
        Unit::WithoutNumber => true,
        Unit::Number(number) => number < FUNCTIONS_SINCE,
    };
    too_old.then(|| "the service of the app runner on this server is older than server functions: run azproxy install --runner for it once".to_string())
}

/// The share of the memory of the server that the runner and all its apps may take together, in percent, when nobody said another one.
pub const MEMORY_PERCENT: u64 = 60;
/// The least they get, whatever the share: one app needs it.
const LEAST_MIB: u64 = 1024;
/// The folder of the engine, which only root writes. The share that a person chose (`azproxy install --runner-memory`) lies there as a number:
/// each update of the program writes the unit anew, and it keeps the choice.
static SHARE_DIR: &str = "/usr/local/lib/azrun";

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

/// The unit for a runner that starts the engine `engine` and gives its apps `percent` of the memory ([`memory_lines`]).
///
/// # Errors
///
/// A sentence for a path that is not absolute and plain (it goes into a line of the unit, where a space or a `%` would mean
/// something else).
pub fn unit_text(names: &Names, binary: &str, engine: &str, percent: u64, total_mib: Option<u64>) -> Result<String, String> {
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

[Service]
Type=simple
User={user}
Group={user}
ExecStart={binary} serve --home {home} --engine {engine} --socket {runtime}/azrun.sock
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
# The engine compiles to machine code in memory, which MemoryDenyWriteExecute forbids.
MemoryDenyWriteExecute=no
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
Environment={UNIT_ENV}={UNIT_NUMBER}
# The threads of the runner, one for each open request, and the ones of the engine in
# each process of an app, which grow with the processors of the server.
TasksMax=4096
KillMode=control-group
TimeoutStopSec=30
Restart=on-failure
RestartSec=2
# azrun says that it answers; one that hangs is started again.
WatchdogSec={watchdog}
NotifyAccess=main

[Install]
WantedBy=multi-user.target
",
        watchdog = crate::watchdog::SECONDS,
        memory = memory_lines(percent, total_mib),
        runtime_name = runtime.trim_start_matches("/run/")
    ))
}

#[cfg(test)]
#[path = "unit_test.rs"]
mod tests;
