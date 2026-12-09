//! The text of the systemd unit. `azlin-deliver print-unit` prints it, and the `Deliver` step of
//! the Workspace app writes exactly this text, so its check can compare the file with it.

/// `/etc/systemd/system/azlin-deliver.service`.
///
/// It starts only when the drive is linked (`ConditionPathExists`), talks to this computer only
/// (`IPAddressDeny=any`, `IPAddressAllow=localhost`), writes only below `/var/lib/azlin` and runs
/// as the user `azlin`.
pub static DELIVER: &str = "\
[Unit]
Description=Azlin mail delivery: reads Stalwart, seals each message, hands it to azdrive
After=network.target stalwart-mail.service
ConditionPathExists=/etc/azlin/drive.json

[Service]
Type=simple
User=azlin
Group=azlin
ExecStart=/usr/local/bin/azlin-deliver run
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
IPAddressDeny=any
IPAddressAllow=localhost
ReadWritePaths=/var/lib/azlin
ReadOnlyPaths=/etc/azlin

[Install]
WantedBy=multi-user.target
";
