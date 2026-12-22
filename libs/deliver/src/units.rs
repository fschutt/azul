//! The text of the systemd unit of the deliver side. `azdrive deliver print-unit` prints it, and the
//! `Deliver` step of the Workspace app writes exactly this text, so its check can compare the file
//! with it.
//!
//! The two sides of the program run as two units under two users. This one is the side that sees
//! the plain mail: it holds the Stalwart passwords and no storage credential, and it cannot reach
//! the network. The other (`azdrive sync print-unit`) holds the storage credentials and sees only
//! sealed files. The program is one file; the separation is the units, not the files.

/// `/etc/systemd/system/azlin-deliver.service`.
///
/// It starts only when the drop key file is there (`ConditionPathExists`), talks to this computer
/// only (`IPAddressDeny=any`, `IPAddressAllow=localhost`: the TLS code that is linked into the
/// program cannot be used), writes only the spool and its own state, cannot read the sync side's
/// files, and runs as the user `azlin-deliver` with no capability at all.
pub static DELIVER: &str = "\
[Unit]
Description=Azlin mail delivery: reads Stalwart, seals each message, hands it to the sync unit
After=network.target stalwart-mail.service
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
