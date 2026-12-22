//! The text of the systemd unit of the sync side. `azdrive sync print-unit` prints it, and the
//! `Drive` step of the Workspace app writes exactly this text, so its check can compare the file
//! with it.
//!
//! This is the side that holds the storage credentials and sees only sealed files. It runs under
//! its own user, cannot read the Stalwart passwords, the rule file or the journal of the deliver
//! side, and reaches the network (the storage). See `azlin-deliver`'s `units` for the other unit.

/// `/etc/systemd/system/azlin-sync.service`.
///
/// It starts only when the drive is linked, reaches the network and writes only the spool and its
/// own state. It runs as the user `azlin-sync` with no capability at all.
pub static SYNC: &str = "\
[Unit]
Description=Azlin drive sync: sends the sealed mail files to the team drive and reads them back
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
InaccessiblePaths=-/etc/azlin/mailboxes -/etc/azlin/rules.json -/var/lib/azlin/state -/var/lib/stalwart-mail -/opt/stalwart-mail

[Install]
WantedBy=multi-user.target
";
