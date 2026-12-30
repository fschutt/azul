//! The texts of the systemd units of `azdrive`: the two sides of the copy of the mail, and the look at the server once a minute.
//!
//! `azlin-root` writes them on a server when the app tells it to (`drive-bring`, `watch-set-timer`). `azdrive` prints them for somebody who sets a server
//! up by hand: `azdrive deliver print-unit`, `azdrive sync print-unit`, `azdrive monitor print-unit` and `azdrive monitor print-timer`.
//!
//! The program is one file. What keeps its sides apart are the units, with an account for each:
//!
//! ```text
//! azlin-deliver.service   sees the plain mail and has the passwords of the mail server; no key of the storage, no network
//! azlin-sync.service      has the key of the storage; sees sealed files only, reaches the network
//! azlin-monitor.service   sees numbers and the names of files; reaches no network
//! ```
//!
//! A path in `InaccessiblePaths` begins with `-`, so that one that is not there is left out. Without it systemd ends the unit with 226/NAMESPACE.

/// `/etc/systemd/system/azlin-deliver.service`.
///
/// It starts only when the public key of the drive is there, and talks to this computer only: the TLS code that is linked into the program cannot be used.
pub static DELIVER: &str = "\
[Unit]
Description=Azlin mail delivery: reads Stalwart, seals each message, hands it to the sync unit
After=network.target stalwart.service
ConditionPathExists=/etc/azlin/drop.json

[Service]
Type=simple
User=azlin-deliver
Group=azlin-deliver
SupplementaryGroups=azlin
ExecStart=/usr/local/bin/azdrive deliver run
Restart=always
RestartSec=10
UMask=0027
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
RestrictAddressFamilies=AF_INET AF_INET6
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
ProtectProc=invisible
ProcSubset=pid
RemoveIPC=true
ReadWritePaths=/var/lib/azlin/spool /var/lib/azlin/state
ReadOnlyPaths=/etc/azlin
InaccessiblePaths=-/etc/azlin/drive.json -/etc/azlin/drive.credentials.json -/var/lib/azlin/sync

[Install]
WantedBy=multi-user.target
";

/// `/etc/systemd/system/azlin-sync.service`.
///
/// It starts only when the server knows where the drive is.
pub static SYNC: &str = "\
[Unit]
Description=Azlin drive sync: sends the sealed mail files to the storage and keeps its receipts
After=network-online.target
Wants=network-online.target
ConditionPathExists=/etc/azlin/drive.json

[Service]
Type=simple
User=azlin-sync
Group=azlin-sync
SupplementaryGroups=azlin
ExecStart=/usr/local/bin/azdrive sync run
Restart=always
RestartSec=10
UMask=0027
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
RestrictAddressFamilies=AF_INET AF_INET6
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
ProtectProc=invisible
ProcSubset=pid
RemoveIPC=true
ReadWritePaths=/var/lib/azlin/spool /var/lib/azlin/sync
ReadOnlyPaths=/etc/azlin
InaccessiblePaths=-/etc/azlin/mailboxes -/etc/azlin/rules.json -/var/lib/azlin/state -/etc/stalwart -/var/lib/stalwart

[Install]
WantedBy=multi-user.target
";

/// `/etc/systemd/system/azlin-monitor.service`.
///
/// It runs once a minute and ends. It reads what the machine says about itself (/proc, `df`, `systemctl`, `ss`, the journal) and the names of the files in
/// the folder of the spool. A server without a drive has no such folder yet.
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
InaccessiblePaths=-/etc/azlin/mailboxes -/etc/azlin/rules.json -/etc/azlin/drive.json -/etc/azlin/drive.credentials.json -/var/lib/azlin/state -/var/lib/azlin/sync -/etc/stalwart -/var/lib/stalwart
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
