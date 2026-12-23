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
pub static UNIT_NUMBER: &str = "2";

/// Why this process runs no server functions: it is a service whose unit is older than they are. Without `OOMPolicy=continue` one function
/// that takes too much memory would end the runner and every app with it.
#[must_use]
pub fn too_old_for_functions(var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    // The service manager gives every service an INVOCATION_ID.
    (var("INVOCATION_ID").is_some() && var(UNIT_ENV).as_deref() != Some(UNIT_NUMBER)).then(|| "the service of the app runner on this server is older than server functions: run azproxy install --runner for it once".to_string())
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

fn plain(path: &str) -> bool {
    path.starts_with('/') && path.len() <= 200 && !path.contains("..") && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
}

/// The unit for a runner that starts the engine `engine`.
///
/// # Errors
///
/// A sentence for a path that is not absolute and plain (it goes into a line of the unit, where a space or a `%` would mean
/// something else).
pub fn unit_text(names: &Names, binary: &str, engine: &str) -> Result<String, String> {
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
MemoryMax=2G
# One program that takes too much ends alone, and not the runner with every app.
OOMPolicy=continue
Environment={UNIT_ENV}={UNIT_NUMBER}
TasksMax=1024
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
        runtime_name = runtime.trim_start_matches("/run/")
    ))
}

#[cfg(test)]
#[path = "unit_test.rs"]
mod tests;
