//! The text of the systemd unit. `azdrive print-unit` prints it, and the `Drive` step of the
//! Workspace app writes exactly this text, so its check can compare the file with it.

/// `/etc/systemd/system/azdrive.service`.
///
/// It starts only when the drive is linked, reaches the network (the storage) and writes only
/// below `/var/lib/azlin`.
pub static AZDRIVE: &str = "\
[Unit]
Description=Azlin drive upload: sends the sealed mail files to the team drive and reads them back
After=network-online.target
Wants=network-online.target
ConditionPathExists=/etc/azlin/drive.json

[Service]
Type=simple
User=azlin
Group=azlin
ExecStart=/usr/local/bin/azdrive run
Restart=always
RestartSec=10
UMask=0077
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictAddressFamilies=AF_INET AF_INET6
RestrictNamespaces=true
LockPersonality=true
SystemCallArchitectures=native
ReadWritePaths=/var/lib/azlin
ReadOnlyPaths=/etc/azlin

[Install]
WantedBy=multi-user.target
";
