//! The systemd unit of the proxy. `azproxy print-unit` prints it and `install` writes it, so the server
//! and the program that installs it never disagree about what the service may do: it runs as its own
//! user, gets no new privileges, sees the disk read-only except its state folder, and can bind a low port
//! and nothing else of the system's powers.
//!
//! A server runs one proxy with the names azproxy has always used. A second proxy on the same server is an
//! instance ([`Instance`]) and has names of its own, made from its name: the service, the user, the state folder and
//! the settings file.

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

/// One proxy on a server. The default instance has the names above. An instance with a name has names of its own: the
/// service `azproxy-NAME.service`, the user `azproxy-NAME`, the state folder `/var/lib/azproxy-NAME` and the settings file
/// `/etc/azproxy/azproxy-NAME.conf`. The name is checked when the instance is made, and no name of a unit, a user or a path
/// is made from anything that was not checked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Instance {
    name: Option<String>,
}

impl Instance {
    /// The instance of that name, or the default one for `None`.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that is not one ([`INSTANCE_RULE`]).
    pub fn new(name: Option<&str>) -> Result<Instance, Failure> {
        match name {
            None => Ok(Instance::default()),
            Some(name) if valid_instance(name) => Ok(Instance { name: Some(name.to_string()) }),
            Some(name) => Err(Failure::usage(format!("{name:?} cannot name an instance: {INSTANCE_RULE}"))),
        }
    }

    /// The name, or `None` for the default instance.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The name of the service.
    #[must_use]
    pub fn service(&self) -> String {
        self.name.as_ref().map_or_else(|| SERVICE.to_string(), |name| format!("azproxy-{name}.service"))
    }

    /// The user and the group of the service.
    #[must_use]
    pub fn user(&self) -> String {
        self.name.as_ref().map_or_else(|| USER.to_string(), |name| format!("azproxy-{name}"))
    }

    /// The state folder.
    #[must_use]
    pub fn root(&self) -> String {
        self.name.as_ref().map_or_else(|| DEFAULT_ROOT.to_string(), |name| format!("{DEFAULT_ROOT}-{name}"))
    }

    /// The settings file.
    #[must_use]
    pub fn config_path(&self) -> String {
        self.name.as_ref().map_or_else(|| CONFIG_PATH.to_string(), |name| format!("/etc/azproxy/azproxy-{name}.conf"))
    }

    /// What follows the program on the server so that it finds the settings of this instance: nothing for the default one.
    #[must_use]
    pub fn config_flag(&self) -> String {
        self.name.as_ref().map_or_else(String::new, |_| format!(" --config {}", self.config_path()))
    }

    /// What follows `print-unit` on the server so that it prints the unit of this instance: nothing for the default one.
    #[must_use]
    pub fn instance_flag(&self) -> String {
        self.name.as_ref().map_or_else(String::new, |name| format!(" --instance {name}"))
    }
}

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
    let user = instance.user();
    let config = instance.config_path();
    let which = instance.name().map_or_else(String::new, |name| format!(" (instance {name})"));
    let open_files = crate::limits::UNIT_OPEN_FILES;
    Ok(format!(
        "[Unit]
Description=azproxy: serves the newest verified .sdt file of a drive as static pages{which}
Documentation=man:azproxy(1)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User={user}
Group={user}
ExecStart={BINARY_PATH} serve --config {config} --root {root}
Restart=on-failure
RestartSec=5
UMask=0077
LimitNOFILE={open_files}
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
SystemCallFilter=@system-service
ProtectKernelLogs=true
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
