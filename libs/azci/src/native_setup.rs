//! `azci native setup --print`: the lines that make a node a place for native steps, and what this node holds now.
//!
//! The box of a native step belongs to the user of azci. The lines make that user a user of its own: a home that only it enters, the group kvm, and a
//! unit that delegates its cgroup. The key that signs the entries of the cache gets another user, whose signer answers over a socket: azci and
//! what breaks out of a job can ask it for a signature and cannot take the key away. `node.key` stays with the user of azci, because the listener
//! and the jobs are one user; the lock of the engine and the box of a native job keep it from them. Below the lines the command looks at this node and tells what it found: the mode of the list file, the
//! cgroup, the group kvm, and the credentials that the user holds, as the names of files and variables. The person at the node runs
//! the lines.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crate::{cgroup, job::Store, job_run, kvm, native_linux, private};

/// Files below a home that hold a credential.
static FILES: [&str; 11] = [
    ".aws/credentials",
    ".config/gh/hosts.yml",
    ".config/rclone/rclone.conf",
    ".netrc",
    ".git-credentials",
    ".docker/config.json",
    ".kube/config",
    ".npmrc",
    ".pypirc",
    ".cargo/credentials.toml",
    ".cargo/credentials",
];

/// Folders below a home that hold credentials once they have an entry.
static FOLDERS: [&str; 4] = [".config/gcloud", ".azure", ".gnupg/private-keys-v1.d", ".local/share/keyrings"];

/// What a folder `.ssh` holds besides keys.
static SSH_OTHER: [&str; 5] = ["known_hosts", "known_hosts.old", "config", "authorized_keys", "environment"];

/// Variables that point to a credential, besides those that a name with TOKEN, SECRET, PASSWORD and the like gives away.
static VARIABLES: [&str; 3] = ["SSH_AUTH_SOCK", "AWS_ACCESS_KEY_ID", "KUBECONFIG"];

/// The user of the signer.
static SIGNER: &str = "azci-sign";

/// What the two units have in common. Root installs the service; the process itself runs as its own user, without capabilities.
static OF_BOTH: &str = "NoNewPrivileges=yes
CapabilityBoundingSet=
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
RestrictRealtime=yes
SystemCallArchitectures=native
SystemCallErrorNumber=EPERM
Restart=on-failure
RestartSec=1";

/// The unit of the signer. It has no network, no namespace and no folder but its own.
fn signer_unit(user: &str) -> String {
    format!(
        "[Unit]
Description=azci signer: holds the key that signs the entries of the cache

[Service]
User={SIGNER}
Group={user}
Environment=AZCI_HOME=/var/lib/{SIGNER} AZCI_CACHE_SIGN_HOME=/var/lib/{SIGNER}
StateDirectory={SIGNER}
StateDirectoryMode=0700
RuntimeDirectory={SIGNER}
RuntimeDirectoryMode=0750
UMask=0077
ExecStartPre=/usr/local/bin/azci cache pool-key --create
ExecStart=/usr/local/bin/azci cache pool-key --serve --group --socket /run/{SIGNER}/socket
{OF_BOTH}
PrivateNetwork=yes
PrivateDevices=yes
RestrictAddressFamilies=AF_UNIX
RestrictNamespaces=yes
RestrictSUIDSGID=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
ProtectClock=yes
ProtectControlGroups=yes
ProtectHostname=yes
ProtectKernelLogs=yes
ProtectKernelModules=yes
ProtectKernelTunables=yes
ProtectProc=invisible
SystemCallFilter=@system-service

[Install]
WantedBy=multi-user.target"
    )
}

/// The unit of the service that takes jobs. Three settings that a strict unit usually has are left out:
/// `ProtectProc` and `ProcSubset`, because the box of a native job mounts a `/proc` of its own and the kernel allows that only while the one of the
/// service is complete; and `MemoryDenyWriteExecute`, because the engine compiles WebAssembly to machine code in memory and runs it.
fn node_unit(user: &str) -> String {
    format!(
        "[Unit]
Description=azci listener: takes the jobs of the machines of this network
After={SIGNER}.service network-online.target
Wants={SIGNER}.service network-online.target

[Service]
User={user}
Group={user}
Environment=AZCI_HOME=/var/lib/{user} AZCI_CACHE_SIGNER_SOCKET=/run/{SIGNER}/socket
ExecStart=/usr/local/bin/azci __serve
# the jobs go on when the listener starts again
KillMode=process
# systemd 255 or newer: azci runs in a subgroup, and the cgroup above it hands controllers to the folders of the steps
Delegate=pids memory cpu
DelegateSubgroup=azci
{OF_BOTH}
ReadWritePaths=/var/lib/{user}
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
SystemCallFilter=~@clock @module @raw-io @reboot @swap bpf perf_event_open userfaultfd add_key request_key keyctl

[Install]
WantedBy=multi-user.target"
    )
}

/// The user that the lines make, the default of `--user`.
static DEFAULT_USER: &str = "azci-node";

/// The credentials below a home and among the names of variables, as names: `~/.ssh/id_ed25519`, `$GITHUB_TOKEN`. The files are
/// looked at by their names, and their content stays unread.
pub fn credentials(home: Option<&Path>, variables: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    let home = home.unwrap_or(Path::new(""));
    if home.as_os_str().is_empty() {
        return variables_found(variables);
    }
    if let Ok(entries) = fs::read_dir(home.join(".ssh")) {
        let mut keys: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| !name.ends_with(".pub") && !SSH_OTHER.contains(&name.as_str()))
            .collect();
        keys.sort();
        found.extend(keys.into_iter().map(|name| format!("~/.ssh/{name}")));
    }
    for file in FILES {
        if home.join(file).is_file() {
            found.push(format!("~/{file}"));
        }
    }
    for folder in FOLDERS {
        if fs::read_dir(home.join(folder)).is_ok_and(|mut entries| entries.next().is_some()) {
            found.push(format!("~/{folder}/"));
        }
    }
    found.extend(variables_found(variables));
    found
}

/// The variables among `names` that point to a credential, as `$NAME`, in order.
fn variables_found(names: &[String]) -> Vec<String> {
    let mut found: Vec<&String> = names.iter().filter(|name| job_run::withheld(name) || VARIABLES.contains(&name.as_str())).collect();
    found.sort();
    found.dedup();
    found.into_iter().map(|name| format!("${name}")).collect()
}

/// The names of the variables of an environment: the values are dropped here.
pub fn variable_names(environment: impl Iterator<Item = (OsString, OsString)>) -> Vec<String> {
    environment.filter_map(|(name, _)| name.into_string().ok()).collect()
}

/// Whether the groups of a process hold the group kvm, from the text of `/proc/self/status` and of `/etc/group`. `None` for a
/// system where the group kvm is absent.
pub fn kvm_member(status: &str, groups: &str) -> Option<bool> {
    let id = groups.lines().find_map(|line| {
        let mut fields = line.split(':');
        (fields.next() == Some("kvm")).then(|| fields.nth(1).map(str::to_string)).flatten()
    })?;
    let held = status.lines().find_map(|line| line.strip_prefix("Groups:")).unwrap_or("");
    Some(held.split_whitespace().any(|group| group == id))
}

/// The lines for the user `user`, and what this node holds: the verdict on the list file, the look at the cgroup, whether this user is in
/// the group kvm, the credentials found.
pub fn text(user: &str, root: &Path, list: &Result<(), String>, cgroup: &Result<String, String>, member: Option<bool>, found: &[String], engine: &str, signer: &str) -> String {
    let mut lines = vec![
        "# as root: azci prints these lines, and you run them".to_string(),
        format!("useradd --system --create-home --home-dir /var/lib/{user} --shell /usr/sbin/nologin --groups kvm {user}"),
        format!("chmod 700 /var/lib/{user}"),
        format!("useradd --system --no-create-home --home-dir /var/lib/{SIGNER} --shell /usr/sbin/nologin {SIGNER}"),
        format!("# the file /etc/systemd/system/{SIGNER}.service"),
        signer_unit(user),
        "# the file /etc/systemd/system/azci.service".to_string(),
        node_unit(user),
        "# with both files there, and azci in /usr/local/bin".to_string(),
        "systemctl daemon-reload".to_string(),
        format!("systemctl enable --now {SIGNER}.service azci.service"),
        format!("# as {user}: the list of the programs is the file {} with mode 600, and azci writes it so", native_linux::list_path(root).display()),
        native_linux::allow_line("PROGRAM"),
        "# what this node holds now".to_string(),
    ];
    lines.push(match list {
        Ok(()) => "list file: in order".to_string(),
        Err(why) => format!("list file: {why}"),
    });
    lines.push(match cgroup {
        Ok(said) => format!("cgroup: {said}"),
        Err(why) => format!("{}: {why}", cgroup::DIAGNOSTIC),
    });
    lines.push(format!("engine: {engine}"));
    lines.push(format!("signing key of the cache: {signer}"));
    match member {
        Some(true) => lines.push("group kvm: this user is in it".to_string()),
        Some(false) => lines.push("group kvm: this user is outside it; as root: usermod --append --groups kvm USER".to_string()),
        None => {}
    }
    if found.is_empty() {
        lines.push("credentials: 0 found in the home and the variables of this user".to_string());
    } else {
        lines.push(format!(
            "warning: this user holds credentials, and the native steps of an approved repository run as this user: {}. Run azci as a user of its own: the useradd line above",
            found.join(", ")
        ));
    }
    lines.join("\n")
}

/// Where this user has credentials: files in the home folder, for example `~/.aws/credentials`, and names of variables.
pub fn credentials_here() -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    credentials(home.as_deref(), &variable_names(std::env::vars_os()))
}

/// The text of `azci native setup --print` for this node.
pub fn here(store: &Store, user: &str) -> String {
    let found = credentials_here();
    let list = private::check_files(&native_linux::files_of(&store.root));
    let look = cgroup::look(&cgroup::Source::here());
    let member = match (fs::read_to_string("/proc/self/status"), fs::read_to_string("/etc/group")) {
        (Ok(status), Ok(groups)) => kvm_member(&status, &groups),
        _ => None,
    };
    let variable = |name: &str| std::env::var(name).ok();
    let setup = text(user, &store.root, &list, &look, member, &found, &crate::engine_lock::state(crate::engine_lock::Lock::of(store)), &signer(&variable));
    let weaker = crate::weaker::lines(&variable, &crate::mesh::settings::load(store));
    [setup].into_iter().chain(weaker.into_iter().map(|line| format!("warning: {line}"))).collect::<Vec<_>>().join("\n")
}

/// Who holds the key that signs the entries of the cache.
fn signer(get: &dyn Fn(&str) -> Option<String>) -> String {
    if let Some(socket) = crate::cache_signer::socket_path(get) {
        return match crate::cache_signer::Remote::new(socket.clone()).key_id() {
            Ok(id) => format!("in the signer at {} (key {id})", socket.display()),
            Err(why) => format!("in the signer, which does not answer: {why}"),
        };
    }
    match crate::cache_trust::sign_key_path(get).filter(|path| path.is_file()) {
        Some(path) => format!("in a file that this user reads ({}); the lines above give it a user of its own", path.display()),
        None => "there is none".to_string(),
    }
}

/// `azci native setup --print [--user NAME]`.
pub fn command(store: &Store, args: &[&str]) -> Result<(), String> {
    let (mut printing, mut user) = (false, DEFAULT_USER.to_string());
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match *flag {
            "--print" => printing = true,
            "--user" => {
                user = rest.next().filter(|name| kvm::valid_user(name)).ok_or("--user takes a name of lower case letters, digits, _ and -")?.to_string();
            }
            _ => return Err("usage: azci native setup --print [--user NAME]".to_string()),
        }
    }
    if !printing {
        return Err("the lines are for you to run: `azci native setup --print` shows them".to_string());
    }
    if cfg!(target_os = "macos") {
        // the Mac needs a user for the jobs, and azci stays with the person
        crate::say(&crate::mac_user::setup_here()?);
        return Ok(());
    }
    crate::say(&here(store, &user));
    Ok(())
}

#[cfg(test)]
#[path = "native_setup_test.rs"]
mod tests;
