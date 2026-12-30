//! What the mail server is made of on the disk.
//!
//! ```text
//! /opt/stalwart/1.4.0/stalwart               the program, root's
//! /etc/stalwart/config.json                  where its data lie
//! /etc/stalwart/stalwart.env                 its environment, with a hash of the administrator's password
//! /etc/stalwart/cli.env                      the password itself, for this program
//! /etc/systemd/system/stalwart.service       which of the programs runs, and what it may do
//! /var/lib/stalwart                          the mail. systemd makes it for the account
//! ```
//!
//! No link says which program is the right one: the service names it. So one file, written in one step, decides.

use std::{collections::BTreeSet, fs, path::{Path, PathBuf}};

use azlin_known::Read;
use azlin_orders::{
    server::{Content, Place},
    SecretText,
};
use zeroize::Zeroizing;

use super::super::{
    administrator::{hash_of, ENVIRONMENT},
    ADMINISTRATOR, MAIL_USER,
};
use crate::{
    mail::program::{Difference, Is, Part, Program, Version},
    names::DnsName,
    Seen,
};

pub const PROGRAMS: &str = "/opt/stalwart";
pub const FOLDER: &str = "/etc/stalwart";
pub const DATA: &str = "/var/lib/stalwart";
pub const UNIT: &str = "/etc/systemd/system/stalwart.service";
const SETTINGS: &str = "/etc/stalwart/config.json";
const STARTS: &str = "ExecStart=/opt/stalwart/";
const FILE_MOST: u64 = 64 << 10;

/// What the mail server may do. It reads letters from everybody, so it gets nothing that it does not need. A system call that is missing answers as in a
/// kernel that has none.
pub static WALLS: [&str; 33] = [
    "AmbientCapabilities=CAP_NET_BIND_SERVICE",
    "CapabilityBoundingSet=CAP_NET_BIND_SERVICE",
    "NoNewPrivileges=true",
    "LockPersonality=true",
    "MemoryDenyWriteExecute=true",
    "SystemCallArchitectures=native",
    "SystemCallFilter=@system-service",
    "SystemCallFilter=~@aio @keyring @setuid splice vmsplice tee userfaultfd process_vm_readv process_vm_writev process_madvise kcmp pidfd_getfd name_to_handle_at personality remap_file_pages",
    "SystemCallErrorNumber=ENOSYS",
    "RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX",
    "RestrictNamespaces=true",
    "RestrictRealtime=true",
    "RestrictSUIDSGID=true",
    "RemoveIPC=true",
    "PrivateDevices=true",
    "PrivateTmp=true",
    "ProtectClock=true",
    "ProtectControlGroups=true",
    "ProtectHome=true",
    "ProtectHostname=true",
    "ProtectKernelLogs=true",
    "ProtectKernelModules=true",
    "ProtectKernelTunables=true",
    "ProtectProc=invisible",
    "ProtectSystem=strict",
    // systemd makes both folders for the account, and nothing else can be written
    "StateDirectory=stalwart",
    "StateDirectoryMode=0750",
    "LogsDirectory=stalwart",
    "UMask=0027",
    "LimitCORE=0",
    "LimitNOFILE=65536",
    "TasksMax=4096",
    "MemoryMax=80%",
];

/// Where the program of this version is.
pub fn program_of(version: Version) -> PathBuf {
    Path::new(PROGRAMS).join(version.to_string()).join("stalwart")
}

/// The words that start it: the program and where its settings are.
pub fn start(version: Version) -> [String; 2] {
    [program_of(version).display().to_string(), format!("--config={SETTINGS}")]
}

/// The file of the service.
pub fn unit(version: Version) -> String {
    format!(
        "[Unit]\nDescription=Stalwart Mail Server (set up by azlin-root)\nAfter=network-online.target\nWants=network-online.target\n\n\
        [Service]\nType=simple\nUser={MAIL_USER}\nGroup={MAIL_USER}\nEnvironmentFile={ENVIRONMENT}\nExecStart={}\n{}\nRestart=on-failure\nRestartSec=3\n\n\
        [Install]\nWantedBy=multi-user.target\n",
        start(version).join(" "),
        WALLS.join("\n")
    )
}

/// Which program the service starts.
pub fn program(place: &Place) -> Program {
    let content = match place.read(Path::new(UNIT), FILE_MOST) {
        Read::Known(content) => content,
        Read::NotThere => return Program::None,
        Read::NotKnown(_) => return Program::NotKnown,
    };
    let text = String::from_utf8_lossy(&content.bytes);
    let mut starts = text.lines().filter(|line| line.starts_with("ExecStart"));
    let version = match (starts.next(), starts.next()) {
        (Some(line), None) => line.strip_prefix(STARTS).and_then(|rest| rest.split_once("/stalwart ")).and_then(|(version, _)| Version::try_from(version).ok()),
        _ => None,
    };
    version.map_or(Program::Other, Program::Is)
}

/// The versions that lie on the server.
pub fn brought(place: &Place) -> Seen<BTreeSet<Version>> {
    match place.folder(Path::new(PROGRAMS)) {
        Read::Known(()) => {}
        Read::NotThere => return Seen::Known(BTreeSet::new()),
        Read::NotKnown(_) => return Seen::NotKnown,
    }
    let Ok(folders) = fs::read_dir(place.at(Path::new(PROGRAMS))) else { return Seen::NotKnown };
    let mut brought = BTreeSet::new();
    for folder in folders {
        let Ok(folder) = folder else { return Seen::NotKnown };
        // a folder with another name is none of this program
        let Some(version) = folder.file_name().to_str().and_then(|name| Version::try_from(name).ok()) else { continue };
        match place.open(&program_of(version)) {
            Read::Known(_) => {
                brought.insert(version);
            }
            Read::NotThere => {}
            Read::NotKnown(_) => return Seen::NotKnown,
        }
    }
    Seen::Known(brought)
}

/// One file, as it should be.
pub struct Wanted {
    pub part: Part,
    pub path: &'static str,
    pub content: Content,
}

fn wanted(part: Part, path: &'static str, mode: u32, text: String) -> Wanted {
    Wanted { part, path, content: Content { bytes: Zeroizing::new(text.into_bytes()), mode } }
}

/// The unit is the last one: what it names is there when it says so.
pub fn all(version: Version, host: &DnsName, password: &SecretText) -> [Wanted; 4] {
    [
        wanted(Part::Settings, SETTINGS, 0o644, format!("{{\"@type\":\"RocksDb\",\"path\":\"{DATA}/data\"}}\n")),
        wanted(
            Part::Environment,
            ENVIRONMENT,
            0o600,
            format!("STALWART_RECOVERY_ADMIN={}\nSTALWART_PUBLIC_URL=https://{host}\n", hash_of(password.expose())),
        ),
        wanted(
            Part::Administrator,
            ADMINISTRATOR,
            0o600,
            format!("STALWART_URL=http://127.0.0.1:8080\nSTALWART_USER=admin\nSTALWART_PASSWORD={}\n", password.expose()),
        ),
        wanted(Part::Service, UNIT, 0o644, unit(version)),
    ]
}

impl Wanted {
    /// How the file on the disk differs from this one.
    pub fn differs(&self, place: &Place) -> Option<Difference> {
        let is = match place.read(Path::new(self.path), FILE_MOST) {
            Read::Known(content) if content == self.content => return None,
            Read::Known(_) => Is::Different,
            Read::NotThere => Is::Missing,
            Read::NotKnown(_) => Is::NotKnown,
        };
        Some(Difference { part: self.part, is })
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;
