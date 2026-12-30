//! The text of the systemd unit and the timer of the sampler. `azlin-root` writes them on a server when the app tells it to (`watch-set-timer`), and
//! `azdrive monitor print-unit` and `azdrive monitor print-timer` print them for somebody who sets a server up by hand.
//!
//! The sampler runs once a minute, as its own user, and ends. It reads what the machine says about
//! itself (/proc, `df`, `systemctl`, `ss`, the journal) and the names of the files in the spool
//! folder. It cannot reach the network (no IP address at all, no socket family but local ones and
//! netlink), cannot write anywhere but its own folder, and cannot see the secrets of the other two
//! units.

/// `/etc/systemd/system/azlin-monitor.service`.
///
/// Every path of `InaccessiblePaths` and `ReadOnlyPaths` starts with `-`: a path that is not there is left out. Without the `-` a server that
/// has no drive yet (no `drive.credentials.json`, no spool) cannot start the unit: systemd ends it with 226/NAMESPACE.
///
/// `ProtectProc=default` and `ProcSubset=all` on purpose: the sampler reads /proc/stat, /proc/meminfo
/// and /proc/net/dev, which a private /proc would hide. `AF_NETLINK` is for `ss`.
pub static SERVICE: &str = "\
[Unit]
Description=Azlin monitor: one look at this server every minute, kept in a small ring file

[Service]
Type=oneshot
User=azlin-monitor
Group=azlin-monitor
SupplementaryGroups=azlin systemd-journal
ExecStart=/usr/local/bin/azdrive monitor sample --mail --unit stalwart.service --unit azlin-deliver.service --unit azlin-sync.service
TimeoutStartSec=60
UMask=0077
NoNewPrivileges=true
CapabilityBoundingSet=
AmbientCapabilities=
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
SystemCallArchitectures=native
MemoryDenyWriteExecute=true
LockPersonality=true
RestrictRealtime=true
RestrictSUIDSGID=true
RestrictNamespaces=true
RestrictAddressFamilies=AF_UNIX AF_NETLINK
IPAddressDeny=any
IPAddressAllow=localhost
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
ProtectControlGroups=true
ProtectClock=true
ProtectHostname=true
ProtectProc=default
ProcSubset=all
RemoveIPC=true
ReadWritePaths=/var/lib/azlin/monitor
ReadOnlyPaths=-/var/lib/azlin/spool
InaccessiblePaths=-/etc/azlin/mailboxes -/etc/azlin/rules.json -/etc/azlin/drive.json -/etc/azlin/drive.credentials.json -/var/lib/azlin/state -/var/lib/azlin/sync -/etc/stalwart -/var/lib/stalwart-mail -/opt/stalwart-mail
";

/// `/etc/systemd/system/azlin-monitor.timer`: a minute after the last run ended, and at boot.
pub static TIMER: &str = "\
[Unit]
Description=Azlin monitor: the look at this server, once a minute

[Timer]
OnBootSec=30
OnUnitInactiveSec=60
AccuracySec=5
Persistent=false

[Install]
WantedBy=timers.target
";
