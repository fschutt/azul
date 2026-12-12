//! The systemd unit of the proxy. `azproxy print-unit` prints it and `install` writes it, so the server
//! and the program that installs it never disagree about what the service may do: it runs as its own
//! user, gets no new privileges, sees the disk read-only except its state folder, and can bind a low port
//! and nothing else of the system's powers.

use azdrive_cli::tools::exit::Failure;

/// Where the program is installed.
pub static BINARY_PATH: &str = "/usr/local/bin/azproxy";
/// Where the settings are.
pub static CONFIG_PATH: &str = "/etc/azproxy/azproxy.conf";
/// The name of the service.
pub static SERVICE: &str = "azproxy.service";
/// The user and the group of the service.
pub static USER: &str = "azproxy";

/// The unit for a proxy that keeps its state in `root`.
///
/// # Errors
///
/// A usage failure (64) for a root that is not an absolute path of plain characters (it goes into a line
/// of the unit, where a space or a `%` would mean something else).
pub fn unit_text(root: &str) -> Result<String, Failure> {
    let plain = root.starts_with('/') && root.len() <= 200 && !root.contains("..") && root.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b));
    if !plain {
        return Err(Failure::usage(format!("print-unit: the root {root:?} must be an absolute path of letters, digits and . _ - /")));
    }
    Ok(format!(
        "[Unit]
Description=azproxy: serves the newest verified .sdt file of a drive as static pages
Documentation=man:azproxy(1)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User={USER}
Group={USER}
ExecStart={BINARY_PATH} serve --config {CONFIG_PATH} --root {root}
Restart=on-failure
RestartSec=5
UMask=0077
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
