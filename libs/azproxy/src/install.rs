//! `azproxy install USER@HOST`: put the program on a server and start it as a service, or bring one
//! that is there to this version. It can be run again and again: what is as wanted is left alone, and the
//! last line of the script says whether anything changed. The steps are the same as `azci node add`: a count
//! in front of each, a check at the end, and the next command as the last line.
//!
//! 1. connect: the host key is confirmed (or checked against the one that was), the server is asked what it is.
//! 2. copy: the program goes to a private folder in `/tmp`; its CPU is checked against the server's, and its
//!    SHA-256 is compared on the server after the copy.
//! 3. install: the user `azproxy`, the folders, the program, the key of the proxy, the public control key of this
//!    computer (so that `site remove` and `set` are taken), the unit; the service is started, or restarted when the
//!    program, the unit or the settings changed.
//! 4. check: the service is active and answers on its port.
//!
//! A server can run more than one proxy. The first has the names azproxy has always used. Another is an instance
//! (`--instance NAME`, see [`Instance`]) with a user, a state folder, a settings file and a service of its own; the
//! program is shared. The name is checked before any name of a unit, a user or a path is made from it.

use std::{
    io::Write,
    net::{IpAddr, ToSocketAddrs},
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{keys::public_from_text, text::hex, Suite};
use azul_crypto::Rng;
use azworkspace_core::{
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_plan::{sh_quote, triple_for, StepState},
};

use crate::{
    alert::Announced,
    config::{check_bind, valid_bind, Config, Https, DEFAULT_BIND, DEFAULT_PORT},
    home::{split_login, valid_name, Home, ProxyRecord, NAME_MAX, NAME_RULE},
    lan::{discover, is_lan_address, DiscoverSettings},
    random::hex_token,
    remote::{link_guard, pick, pick_key, state, trust_host, Remote, FILE_FUNCTIONS, SCRIPT_SECONDS},
    proxy_protocol::Trusted,
    server_program::Part,
    tls::Policy,
    unit::{Instance, Mode},
};

/// The largest program this command copies.
pub use crate::server_program::BINARY_MAX;

/// What the command was given.
#[derive(Clone, Debug, Default)]
pub struct InstallArgs {
    /// `USER@HOST` or `USER@HOST:PORT`.
    pub ssh: String,
    /// The key that signs in: a file, or `store:NAME` for a key that the transport reads from the key store of an app (see
    /// [`crate::sshkey`]).
    pub key: PathBuf,
    pub name: Option<String>,
    pub binary: Option<PathBuf>,
    pub port: Option<u16>,
    pub bind: Option<String>,
    /// The address of the HTTPS listener; with it HTTPS is on.
    pub https_bind: Option<String>,
    pub https_port: Option<u16>,
    /// 0 is no redirect listener.
    pub redirect_port: Option<u16>,
    /// Refuse a visitor that lists no hybrid key exchange group.
    pub require_post_quantum: bool,
    /// The addresses of the balancers in front of the proxy (`proxy-from`, see [`crate::proxy_protocol`]); `none` takes the line out.
    pub proxy_from: Option<String>,
    pub host_key: Option<String>,
    /// The name of the instance on the server, when this proxy is not the first one there (`--instance`).
    pub instance: Option<String>,
    /// Put the app runner on the server too (`--runner`, see [`crate::app_install`]).
    pub runner: bool,
    /// The folder with the programs and packages of the runner (`--runner-files`); when not given, see [`crate::app_install::Stock::find`].
    pub runner_files: Option<PathBuf>,
    /// The share of the memory of the server for the apps, in percent (`--runner-memory`); what the server has when not given.
    pub runner_memory: Option<u64>,
    /// A service of the system or of the user (`--mode`); when not given, what the record of the proxy says, else the system.
    pub mode: Option<Mode>,
    /// Where the program for the server is fetched from when none is named and none is beside this program (see
    /// [`crate::server_program`]); none: it is not fetched.
    pub server_source: Option<crate::server_program::ServerSource>,
}

/// Whether the proxy takes records of the control key of this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// It takes them from now on.
    Set,
    /// It already takes records from another owner key, so `site remove` and `set` from this computer are refused.
    Other,
    /// The script did not say.
    Unknown,
}

impl Control {
    /// The word of the JSON output.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Control::Set => "set",
            Control::Other => "other",
            Control::Unknown => "unknown",
        }
    }
}

/// What `install` did: the lines it prints, as values (the Workspace app reads these).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// The name of the proxy on this computer.
    pub name: String,
    /// `user@host`.
    pub login: String,
    pub ssh_port: u16,
    /// The instance on the server, when it is not the first proxy there.
    pub instance: Option<String>,
    /// A service of the system or of the user.
    pub mode: Mode,
    /// For a service of the user: whether its manager lingers, so that the service runs when the user is signed out. `None` for a
    /// service of the system.
    pub lingers: Option<bool>,
    /// What the program on the server says it is (`azproxy 0.1.0`).
    pub version: String,
    /// Whether anything on the server changed (false: it was as wanted).
    pub changed: bool,
    /// The port the proxy listens on.
    pub port: u16,
    /// What the proxy answered at the check (`503`: no page yet).
    pub http: String,
    pub control: Control,
    /// HTTPS is on and there is no certificate yet.
    pub wants_certificate: bool,
    /// It is on the Internet and answers on its own loopback address only.
    pub only_there: bool,
    /// What the proxy follows, when it is connected.
    pub follows: Option<String>,
    /// A sentence when HTTPS is on and the firewall of the server does not list the ports 443 or 80.
    pub firewall: Option<String>,
    /// The command to type next.
    pub next: String,
}

impl Installed {
    /// The flags that a deploy to this server needs so that its site gets a certificate, with a space before them.
    #[must_use]
    pub fn certificate_words(&self) -> &'static str {
        if self.wants_certificate { " --acme --accept-terms" } else { "" }
    }

    /// The lines `install` prints, the last one the next command.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut which = self.instance.as_deref().map_or_else(String::new, |other| format!(", instance {other}"));
        if self.mode == Mode::User {
            which.push_str(", a service of the user");
        }
        let mut text = format!("{} is installed on {} as {:?}{which} ({})\n", self.version, self.login, self.name, if self.changed { "changed" } else { "unchanged: it was as wanted" });
        if self.lingers == Some(false) {
            let user = self.login.split_once('@').map_or(self.login.as_str(), |(user, _)| user);
            text.push_str(&format!("the service stops when {user} signs out: as root on the server run loginctl enable-linger {user}\n"));
        }
        text.push_str(&format!("it answers on port {} (HTTP {}{})\n", self.port, self.http, match self.http.as_str() { "503" => ": no page yet", "421" => ": the proxy has several sites and the check names none", _ => "" }));
        match self.control {
            Control::Set => text.push_str("it takes records signed by the control key of this computer from now on (azproxy site remove, azproxy set)\n"),
            Control::Other => text.push_str("it takes records from another owner key already, so azproxy site remove and azproxy set from this computer are refused. To change the owner on purpose, run on the server: azproxy trust KEYFILE --replace (KEYFILE: azproxy control-key > owner-control.pub)\n"),
            Control::Unknown => {}
        }
        if self.wants_certificate {
            text.push_str("HTTPS is on, and there is no certificate yet\n");
        }
        if self.only_there {
            text.push_str(&format!("no visitor reaches it: it answers on the server itself only. For visitors: azproxy install {} --public\n", self.login));
        }
        if self.wants_certificate {
            // Said above.
        } else if let Some(object) = &self.follows {
            text.push_str(&format!("it follows {object}\n"));
        }
        if let Some(firewall) = &self.firewall {
            text.push_str(&format!("{firewall}\n"));
        }
        text.push_str(&format!("Next: {}\n", self.next));
        text
    }

    /// The same as JSON, for `--json` and for a program that calls this one.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "login": self.login,
            "ssh_port": self.ssh_port,
            "instance": self.instance,
            "mode": self.mode.word(),
            "lingers": self.lingers,
            "version": self.version,
            "changed": self.changed,
            "port": self.port,
            "http": self.http,
            "control": self.control.word(),
            "wants_certificate": self.wants_certificate,
            "only_there": self.only_there,
            "follows": self.follows,
            "firewall": self.firewall,
            "next": self.next,
        })
    }
}

/// The key that signs in when `--key` is not given: the first of `id_ed25519`, `id_ecdsa` and `id_rsa` in the ssh folder of
/// this computer.
///
/// # Errors
///
/// A failure (2) that says to give `--key FILE` when none of them is there.
pub fn default_key(ssh_dir: Option<&Path>) -> Result<PathBuf, Failure> {
    let missing = || Failure::new(exit::REFUSED, "no-key", "there is no ssh key to sign in with: give one with --key FILE (azproxy looked for id_ed25519, id_ecdsa and id_rsa in the folder .ssh of your home)");
    let dir = ssh_dir.ok_or_else(missing)?;
    ["id_ed25519", "id_ecdsa", "id_rsa"].into_iter().map(|name| dir.join(name)).find(|path| path.is_file()).ok_or_else(missing)
}

/// Where `--lan` found the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    /// `USER@HOST:PORT` for [`InstallArgs::ssh`]: as it was given when its name is an address of a local network, else the
    /// address of the machine that announced the name.
    pub target: String,
    /// The address of the machine.
    pub address: IpAddr,
    /// The name the machine announced, when that is how it was found.
    pub announced: Option<String>,
}

/// `install --lan`: the machine must be on a local network. A name or an address that the system knows must be an address of
/// a local network (a public address is refused: `--lan` is for debugging with a machine beside this computer). A name that the
/// system does not know is looked for among the machines that answer `azproxy announce`. The host key is confirmed by `install`
/// as for any server: it is shown, and `--host-key` is the fingerprint you read on the machine.
///
/// # Errors
///
/// A usage failure (64) for a target that is none, a refusal (2) for a public address (`not-lan`) or a name nobody on the
/// local network answers to (`lan-not-found`).
pub fn locate_on_lan(ssh: &str, settings: &DiscoverSettings) -> Result<Located, Failure> {
    let (login, port) = parse_target(ssh)?;
    let (user, host) = split_login(&login)?;
    let resolved: Vec<IpAddr> = (host, port).to_socket_addrs().map(|found| found.map(|address| address.ip()).collect()).unwrap_or_default();
    if let Some(public) = resolved.iter().find(|address| !is_lan_address(**address)) {
        return Err(Failure::new(exit::REFUSED, "not-lan", format!("{host} is {public}, which is not an address of a local network (10.x.x.x, 172.16 to 172.31, 192.168.x.x, 169.254.x.x). --lan is for a machine beside this computer; for a server on the Internet leave --lan out")));
    }
    if let Some(address) = resolved.first() {
        return Ok(Located { target: ssh.to_string(), address: *address, announced: None });
    }
    let found = discover(settings)?;
    let one = found.iter().find(|one| one.announcement.name == host && one.address.is_ipv4()).ok_or_else(|| {
        Failure::new(exit::REFUSED, "lan-not-found", format!("no machine called {host} is known to this computer or answered on the local network in {} seconds. On that machine run: azproxy announce (or give its address instead of its name). To see who answers: azproxy discover", settings.wait.as_secs().max(1)))
    })?;
    let ssh_port = if ssh.contains(':') { port } else { one.announcement.ssh_port };
    Ok(Located { target: format!("{user}@{}:{ssh_port}", one.address), address: one.address, announced: Some(one.announcement.name.clone()) })
}

/// Whether an address is one that a carrier or a private network of machines (Tailscale) shares out: 100.64.0.0/10. Nobody else reaches it.
fn is_shared_address(address: IpAddr) -> bool {
    matches!(address.to_canonical(), IpAddr::V4(v4) if v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64)
}

/// Whether the host of a login is on the Internet: every address of it is a public one.
fn is_public_host(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let addresses = bare.parse::<IpAddr>().map_or_else(|_| crate::mesh::system_resolve(bare), |address| vec![address]);
    !addresses.is_empty() && addresses.iter().all(|address| !is_lan_address(*address) && !is_shared_address(*address) && !address.is_loopback() && !address.is_unspecified())
}

/// The lines of the settings file for HTTPS, from what `install` was given; empty when it was given nothing about
/// HTTPS (the server keeps what it has).
///
/// # Errors
///
/// A usage failure (64) for a flag that has no meaning without `--https-bind`, an address that is none, or a
/// port that is not 1 to 65535.
pub fn https_lines(args: &InstallArgs) -> Result<Option<String>, Failure> {
    let Some(bind) = &args.https_bind else {
        if args.https_port.is_some() || args.redirect_port.is_some() || args.require_post_quantum {
            return Err(Failure::usage("--https-port, --redirect-port and --tls-require-post-quantum need --https-bind"));
        }
        return Ok(None);
    };
    if !valid_bind(bind) {
        return Err(Failure::usage(format!("--https-bind {bind:?} is not an IP address (0.0.0.0 is every address of the server)")));
    }
    let port = args.https_port.unwrap_or(443);
    if port == 0 {
        return Err(Failure::usage("--https-port is from 1 to 65535"));
    }
    let redirect = args.redirect_port.unwrap_or(80);
    let policy = if args.require_post_quantum { Policy::PostQuantumOnly } else { Policy::Hybrid };
    let https = Https { bind: bind.clone(), port, redirect_port: (redirect != 0).then_some(redirect), policy };
    if https.redirect_port == Some(port) {
        return Err(Failure::usage("--redirect-port and --https-port are the same port"));
    }
    let config = Config { https: Some(https), ..Config::default() };
    let text = config.to_text();
    // The lines after `poll`: what the server adds to the settings it already has.
    let at = text.find("https-bind").unwrap_or(text.len());
    Ok(Some(text[at..].to_string()))
}

/// The `proxy-from` line of the settings file from what `install` was given: `None` when it was given no value (the server keeps the
/// line it has), the text of the list (`""` for `none`).
///
/// # Errors
///
/// A usage failure (64) for a list that [`Trusted::parse`] refuses.
pub fn proxy_from_line(args: &InstallArgs) -> Result<Option<String>, Failure> {
    match args.proxy_from.as_deref() {
        None => Ok(None),
        Some("none") => Ok(Some(String::new())),
        Some(list) => Trusted::parse(list).map(|trusted| Some(trusted.to_text())).map_err(|why| Failure::usage(format!("--proxy-from {list:?}: {why}"))),
    }
}

/// `user@host[:port]` as the login and the ssh port.
///
/// # Errors
///
/// A usage failure (64) for a target that is not that.
pub fn parse_target(target: &str) -> Result<(String, u16), Failure> {
    let (login, port) = match target.rsplit_once(':') {
        Some((login, port)) => (login, port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage(format!("{port:?} is not an ssh port (1 to 65535)")))?),
        None => (target, 22),
    };
    split_login(login)?;
    Ok((login.to_string(), port))
}

/// What the proxy is called on this computer when `--name` is not given: the host, and for an instance the host and the
/// name of the instance (the host is cut short so that the name of the instance stays, and no instance takes the record
/// of another).
#[must_use]
pub fn default_name(host: &str, instance: &Instance) -> String {
    match instance.name() {
        None => host.chars().take(NAME_MAX).collect(),
        Some(other) => {
            let suffix = format!("-{other}");
            let room = NAME_MAX.saturating_sub(suffix.len());
            format!("{}{suffix}", host.chars().take(room).collect::<String>())
        }
    }
}

/// What the server is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub arch: String,
    pub triple: &'static str,
    pub installed: String,
    /// What `PRIVILEGE=` reported (`root`, `sudo`, or `none`).
    pub privilege: String,
    /// The lowest port a user without privileges may listen on (`net.ipv4.ip_unprivileged_port_start`, 1024 when the server
    /// does not say).
    pub port_start: u16,
    /// No settings of azproxy are there yet.
    pub is_fresh: bool,
    /// The server said that no program listens on port 80 and port 443.
    pub web_ports_free: bool,
}

/// The first script: what the server is, and a private folder for the program. For a service of the user it also asks
/// whether the user has a systemd manager of its own.
#[must_use]
pub fn probe_script(stage: &str, instance: &Instance) -> String {
    let user_lines = match instance.mode() {
        Mode::System => String::new(),
        Mode::User => "XDG_RUNTIME_DIR=\"${XDG_RUNTIME_DIR:-/run/user/$(id -u)}\"; export XDG_RUNTIME_DIR\n\
             DBUS_SESSION_BUS_ADDRESS=\"${DBUS_SESSION_BUS_ADDRESS:-unix:path=$XDG_RUNTIME_DIR/bus}\"; export DBUS_SESSION_BUS_ADDRESS\n\
             if [ -d /run/systemd/system ] && systemctl --user show-environment >/dev/null 2>&1; then echo 'USER_SYSTEMD=1'; else echo 'USER_SYSTEMD=0'; fi\n\
             echo \"PORT_START=$(cat /proc/sys/net/ipv4/ip_unprivileged_port_start 2>/dev/null)\"\n"
            .to_string(),
    };
    format!(
        "set -u\n\
         echo \"KERNEL=$(uname -s)\"\n\
         echo \"ARCH=$(uname -m)\"\n\
         if [ \"$(id -u)\" = 0 ]; then echo 'PRIVILEGE=root'; elif sudo -n true 2>/dev/null; then echo 'PRIVILEGE=sudo'; else echo 'PRIVILEGE=none'; fi\n\
         if [ -d /run/systemd/system ]; then echo 'SYSTEMD=1'; else echo 'SYSTEMD=0'; fi\n\
         {user_lines}echo \"INSTALLED=$({binary} version 2>/dev/null | head -n 1)\"\n\
         PATH_BIN=$(command -v azproxy 2>/dev/null || true)\n\
         case \"$PATH_BIN\" in /*) REAL_PATH=$(readlink -f \"$PATH_BIN\" 2>/dev/null || echo \"$PATH_BIN\"); REAL_BIN=$(readlink -f \"{binary}\" 2>/dev/null || echo \"{binary}\"); if [ \"$REAL_PATH\" != \"$REAL_BIN\" ]; then echo \"SHADOW_BIN=$PATH_BIN\"; fi ;; esac\n\
         if [ -e \"{config}\" ] || [ -e \"{root}\" ]; then echo 'SETTINGS=1'; else echo 'SETTINGS=0'; fi\n\
         if command -v ss >/dev/null 2>&1; then for P in 80 443; do if [ -z \"$(ss -Hltn \"sport = :$P\" 2>/dev/null)\" ]; then echo \"FREE_$P=1\"; fi; done; fi\n\
         if mkdir -m 0700 {stage} 2>/dev/null; then echo 'STAGE=ok'; else echo 'STAGE=no'; fi\n",
        config = instance.config_path(),
        root = instance.root(),
        binary = instance.binary(),
        stage = sh_quote(stage)
    )
}

/// Reads the answer of [`probe_script`].
///
/// # Errors
///
/// A failure that says what the server must be: Linux on x86_64 or aarch64, with systemd, and for a service of the system root
/// or `sudo` without a password; for a service of the user, a systemd manager of the user that answers.
pub fn parse_probe(output: &Output, mode: Mode) -> Result<Facts, Failure> {
    let value = |name: &str| pick(output, name).unwrap_or_default();
    let unfit = |code: &str, why: &str| Failure::new(exit::REFUSED, code, format!("the server cannot take azproxy: {why}"));
    if value("KERNEL") != "Linux" {
        return Err(unfit("not-linux", &format!("it is {:?}, not Linux", value("KERNEL"))));
    }
    let arch = value("ARCH");
    let triple = triple_for(&arch).map_err(|_| unfit("cpu", &format!("its CPU is {arch:?}; x86_64 and aarch64 are supported")))?;
    let privilege = value("PRIVILEGE");
    if mode == Mode::System && (privilege == "none" || privilege.is_empty()) {
        return Err(unfit("no-sudo", "the user is not root and sudo asks for a password; use root, allow sudo without a password for this user, or install the proxy as a service of this user: --mode user"));
    }
    if mode == Mode::System && value("SYSTEMD") != "1" {
        return Err(unfit("no-systemd", "it does not run systemd; this version installs a systemd service only"));
    }
    if value("STAGE") != "ok" {
        return Err(unfit("no-stage", "a private folder cannot be made in /tmp"));
    }
    let port_start = value("PORT_START").parse::<u16>().unwrap_or(1024);
    let web_ports_free = value("FREE_80") == "1" && value("FREE_443") == "1";
    Ok(Facts { arch, triple, installed: value("INSTALLED"), privilege, port_start, is_fresh: value("SETTINGS") == "0", web_ports_free })
}

/// The ports the proxy listens on after this install: `port`, and with `--https-bind` the port of HTTPS (443 when not given) and of
/// the redirect (80 when not given, none for 0).
#[must_use]
pub fn listening_ports(port: u16, args: &InstallArgs) -> Vec<u16> {
    let mut ports = vec![port];
    if args.https_bind.is_some() {
        ports.push(args.https_port.unwrap_or(443));
        ports.push(args.redirect_port.unwrap_or(80));
    }
    ports
}

/// For a service of the user: the ports below what the server lets a user take (`port_start`), each once, in the order given.
#[must_use]
pub fn low_ports(ports: &[u16], port_start: u16) -> Vec<u16> {
    let mut low: Vec<u16> = Vec::new();
    for port in ports.iter().copied().filter(|port| *port != 0 && *port < port_start) {
        if !low.contains(&port) {
            low.push(port);
        }
    }
    low
}

/// The CPU an ELF program is for, from its first bytes.
///
/// # Errors
///
/// A failure (2) for a file that is not a 64-bit little-endian ELF program.
pub fn elf_arch(head: &[u8]) -> Result<&'static str, Failure> {
    let not = || Failure::new(exit::REFUSED, "not-elf", "the program is not a 64-bit Linux program (an ELF file): build it for the server with --target x86_64-unknown-linux-musl or aarch64-unknown-linux-musl");
    if head.len() < 20 || &head[..4] != b"\x7fELF" || head[4] != 2 || head[5] != 1 {
        return Err(not());
    }
    match u16::from_le_bytes([head[18], head[19]]) {
        0x3e => Ok("x86_64"),
        0xb7 => Ok("aarch64"),
        _ => Err(not()),
    }
}

/// The loader an ELF program names (its `PT_INTERP`): a program linked against the C library of the system has one, a static program
/// (the musl targets) has none. `None` also for a head that is too short or not a 64-bit little-endian ELF file.
#[must_use]
pub fn elf_interpreter(bytes: &[u8]) -> Option<String> {
    let field = |at: usize, len: usize| bytes.get(at..at.checked_add(len)?);
    let u16_at = |at: usize| field(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |at: usize| field(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let u64_at = |at: usize| field(at, 8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes);
    if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" || bytes[4] != 2 || bytes[5] != 1 {
        return None;
    }
    let table = usize::try_from(u64_at(0x20)?).ok()?;
    let size = usize::from(u16_at(0x36)?);
    let count = usize::from(u16_at(0x38)?).min(256);
    (0..count).find_map(|index| {
        let at = table.checked_add(index.checked_mul(size)?)?;
        if u32_at(at)? != 3 {
            return None;
        }
        let start = usize::try_from(u64_at(at.checked_add(8)?)?).ok()?;
        let length = usize::try_from(u64_at(at.checked_add(32)?)?).ok()?.min(256);
        let text = bytes.get(start..start.checked_add(length)?)?;
        Some(String::from_utf8_lossy(text).trim_end_matches('\0').to_string())
    })
}

/// Which file is the program for this server: the one named, else `azproxy-<triple>` beside this program, else the one of the
/// signed manifest of the release, fetched from `source` and kept ([`crate::server_program::fetch`]).
///
/// # Errors
///
/// A failure (2) that says what to build and how to name it, when there is no source; the failure of the fetch otherwise.
pub fn find_binary(explicit: Option<&Path>, beside: Option<&Path>, source: Option<&crate::server_program::ServerSource>, triple: &str) -> Result<PathBuf, Failure> {
    if let Some(file) = explicit {
        return if file.is_file() { Ok(file.to_path_buf()) } else { Err(Failure::new(exit::REFUSED, "no-binary", format!("there is no program file {}", file.display()))) };
    }
    let name = format!("azproxy-{triple}");
    if let Some(found) = beside.map(|dir| dir.join(&name)).filter(|file| file.is_file()) {
        return Ok(found);
    }
    // A build without the release key cannot check a manifest: it says what to build, as before.
    if let Some(source) = source.filter(|source| source.release.is_some()) {
        return crate::server_program::fetch(source, triple);
    }
    Err(Failure::new(
        exit::REFUSED,
        "no-binary",
        format!("there is no {name} beside this program. Build the program for the server and name it: CARGO_PROFILE_RELEASE_PANIC=unwind cargo build --release --no-default-features --features server --target {triple} -p azlin-azproxy, then azproxy install ... --binary target/{triple}/release/azproxy"),
    ))
}

/// The second script: everything that is not a copy. `stage` holds the program; `sha256` is what it must
/// hash to; `force_config` rewrites the settings with `bind` and `port` (when `--port` or `--bind` was given); `https`
/// is the lines of the settings that turn HTTPS on (when `--https-bind` was given); without it a rewrite keeps the HTTPS
/// lines the settings have. `control_public` is the text of the public control key of the owner: the proxy takes it as
/// the only key it takes records from, unless it has another one (then the script says `CONTROL=other` and changes nothing).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn install_script(stage: &str, sha256: &str, bind: &str, port: u16, force_config: bool, https: Option<&str>, proxy_from: Option<&str>, control_public: &str, instance: &Instance) -> String {
    let (service, user, root, config, instance_flag) = (instance.service(), instance.user(), instance.root(), instance.config_path(), instance.instance_flag());
    let (binary, unit, systemctl, config_dir) = (instance.binary(), instance.unit_path(), instance.systemctl(), instance.config_dir());
    // A service of the system has a user of its own; one of the user runs as the user that signs in, in folders of its home.
    let (make_user, make_root, owner, query) = match instance.mode() {
        Mode::System => (
            format!("if ! id {user} >/dev/null 2>&1; then\n  $SUDO useradd --system --user-group --home-dir \"$ROOT\" --no-create-home --shell /usr/sbin/nologin {user}\n  CHANGED=1\nfi\n"),
            format!("if ! $SUDO test -d \"$ROOT\"; then\n  $SUDO install -d -m 0700 -o {user} -g {user} \"$ROOT\"\nfi\n"),
            // Only the owner, and the group of what root made: the folders on the way to the versions, and the versions of a site with an
            // app, are in the group of the runner, and a `chown -R USER:GROUP` here would take the files away from an app that runs.
            format!("$SUDO chown -R -h {user} \"$ROOT\"\n$SUDO find \"$ROOT\" -group root -execdir chown -h :{user} {{}} +\n"),
            "systemctl",
        ),
        Mode::User => (String::new(), "install -d -m 0700 \"$ROOT\"\ninstall -d -m 0755 \"$(dirname \"$BIN\")\" \"$(dirname \"$UNIT\")\"\n".to_string(), String::new(), "systemctl --user"),
    };
    // A service of the user uses systemd when its manager answers and lingers; otherwise it runs detached under azlin-service-parent.
    let service_block = match instance.mode() {
        Mode::System => format!(
            "$SUDO \"$BIN\" print-unit --root \"$ROOT\"{instance_flag} > \"$STAGE/unit\"\n\
             if ! $SUDO test -f \"$UNIT\" || ! $SUDO cmp -s \"$STAGE/unit\" \"$UNIT\"; then\n\
               $SUDO install -m 0644 \"$STAGE/unit\" \"$UNIT\"\n\
               {systemctl} daemon-reload\n\
               UNIT_CHANGED=1\n\
               CHANGED=1\n\
             fi\n\
             {systemctl} enable {service} >/dev/null 2>&1 || true\n\
             ACTIVE=$({query} is-active {service} 2>/dev/null || true)\n\
             RUN_CHANGED=0\n\
             if [ \"$ACTIVE\" = active ]; then\n\
               MAINPID=$({query} show -p MainPID --value {service} 2>/dev/null || true)\n\
               case \"$MAINPID\" in\n\
                 ''|0|*[!0-9]*) ;;\n\
                 *)\n\
                   if $SUDO test -r \"/proc/$MAINPID/exe\" && ! $SUDO cmp -s \"$STAGE/azproxy\" \"/proc/$MAINPID/exe\" 2>/dev/null; then\n\
                     RUN_CHANGED=1\n\
                     CHANGED=1\n\
                   fi\n\
                   ;;\n\
               esac\n\
             fi\n\
             if [ \"$ACTIVE\" != active ]; then\n\
               {systemctl} start {service}\n\
               CHANGED=1\n\
             elif [ \"$BIN_CHANGED\" = 1 ] || [ \"$CONF_CHANGED\" = 1 ] || [ \"$UNIT_CHANGED\" = 1 ] || [ \"$RUN_CHANGED\" = 1 ]; then\n\
               {systemctl} restart {service}\n\
             fi\n"
        ),
        Mode::User => format!(
            "USER_SYSTEMD=0\n\
             if [ -d /run/systemd/system ] && systemctl --user show-environment >/dev/null 2>&1; then USER_SYSTEMD=1; fi\n\
             LINGER=no\n\
             if [ \"$USER_SYSTEMD\" = 1 ]; then\n\
               if [ \"$(loginctl show-user \"$(id -un)\" -p Linger --value 2>/dev/null || true)\" = yes ]; then\n\
                 LINGER=yes\n\
               elif loginctl enable-linger >/dev/null 2>&1; then\n\
                 LINGER=yes\n\
                 CHANGED=1\n\
               fi\n\
             fi\n\
             PID_FILE=\"$ROOT/serve.pid\"\n\
             OLD_PID=''\n\
             if [ -f \"$PID_FILE\" ]; then\n\
               P=$(cat \"$PID_FILE\" 2>/dev/null || true)\n\
               case \"$P\" in ''|*[!0-9]*) ;; *) if kill -0 \"$P\" 2>/dev/null; then OLD_PID=$P; fi ;; esac\n\
             fi\n\
             stop_old_pid() {{\n\
               if [ -n \"$OLD_PID\" ]; then\n\
                 kill -TERM \"$OLD_PID\" 2>/dev/null || true\n\
                 for _ in $(seq 1 15); do kill -0 \"$OLD_PID\" 2>/dev/null || break; sleep 1; done\n\
                 if kill -0 \"$OLD_PID\" 2>/dev/null; then kill -KILL \"$OLD_PID\" 2>/dev/null || true; sleep 1; fi\n\
               fi\n\
               rm -f -- \"$PID_FILE\"\n\
             }}\n\
             if [ \"$USER_SYSTEMD\" = 1 ] && [ \"$LINGER\" = yes ]; then\n\
               stop_old_pid\n\
               $SUDO \"$BIN\" print-unit --root \"$ROOT\"{instance_flag} > \"$STAGE/unit\"\n\
               if ! $SUDO test -f \"$UNIT\" || ! $SUDO cmp -s \"$STAGE/unit\" \"$UNIT\"; then\n\
                 $SUDO install -m 0644 \"$STAGE/unit\" \"$UNIT\"\n\
                 {systemctl} daemon-reload\n\
                 UNIT_CHANGED=1\n\
                 CHANGED=1\n\
               fi\n\
               {systemctl} enable {service} >/dev/null 2>&1 || true\n\
               ACTIVE=$({query} is-active {service} 2>/dev/null || true)\n\
               RUN_CHANGED=0\n\
               if [ \"$ACTIVE\" = active ]; then\n\
                 MAINPID=$({query} show -p MainPID --value {service} 2>/dev/null || true)\n\
                 case \"$MAINPID\" in\n\
                   ''|0|*[!0-9]*) ;;\n\
                   *)\n\
                     if [ -r \"/proc/$MAINPID/exe\" ] && ! cmp -s \"$STAGE/azproxy\" \"/proc/$MAINPID/exe\" 2>/dev/null; then\n\
                       RUN_CHANGED=1\n\
                       CHANGED=1\n\
                     fi\n\
                     ;;\n\
                 esac\n\
               fi\n\
               if [ \"$ACTIVE\" != active ]; then\n\
                 {systemctl} start {service}\n\
                 CHANGED=1\n\
               elif [ \"$BIN_CHANGED\" = 1 ] || [ \"$CONF_CHANGED\" = 1 ] || [ \"$UNIT_CHANGED\" = 1 ] || [ \"$RUN_CHANGED\" = 1 ]; then\n\
                 {systemctl} restart {service}\n\
               fi\n\
             else\n\
               if [ \"$USER_SYSTEMD\" = 1 ]; then {systemctl} disable --now {service} >/dev/null 2>&1 || true; fi\n\
               RUN_CHANGED=0\n\
               if [ -n \"$OLD_PID\" ] && [ -r \"/proc/$OLD_PID/exe\" ] && ! cmp -s \"$STAGE/azproxy\" \"/proc/$OLD_PID/exe\" 2>/dev/null; then\n\
                 RUN_CHANGED=1\n\
                 CHANGED=1\n\
               fi\n\
               if [ -z \"$OLD_PID\" ] || [ \"$BIN_CHANGED\" = 1 ] || [ \"$CONF_CHANGED\" = 1 ] || [ \"$RUN_CHANGED\" = 1 ]; then\n\
                 stop_old_pid\n\
                 (\n\
                   umask 077\n\
                   ulimit -n {open_files} 2>/dev/null || true\n\
                   unset INVOCATION_ID SYSTEMD_EXEC_PID WATCHDOG_PID\n\
                   if command -v setsid >/dev/null 2>&1; then\n\
                     setsid \"$BIN\" serve --config \"$CONF\" --root \"$ROOT\" </dev/null >>\"$ROOT/serve.log\" 2>&1 8<&- &\n\
                   else\n\
                     nohup \"$BIN\" serve --config \"$CONF\" --root \"$ROOT\" </dev/null >>\"$ROOT/serve.log\" 2>&1 8<&- &\n\
                   fi\n\
                   echo $! > \"$PID_FILE\"\n\
                 )\n\
                 CHANGED=1\n\
               fi\n\
             fi\n\
             echo \"USER_SYSTEMD=$USER_SYSTEMD\"\n\
             echo \"LINGER=$LINGER\"\n",
            open_files = crate::limits::UNIT_OPEN_FILES
        ),
    };
    format!(
        r#"set -eu
{privilege}{functions}STAGE={stage}
WANT={sha256}
BIN={binary}
CONF={config}
ROOT={root}
UNIT={unit}
BIND={bind}
PORT={port}
FORCE={force}
HTTPS={https}
HTTPS_GIVEN={https_given}
PROXY_FROM={proxy_from}
PROXY_GIVEN={proxy_given}
trap 'rm -rf "$STAGE"' EXIT
GOT=$(sha256sum "$STAGE/azproxy" | awk '{{ print $1 }}')
if [ "$GOT" != "$WANT" ]; then echo 'AZ-ERROR=checksum' >&2; exit 41; fi
chmod 0755 "$STAGE/azproxy"
if ! "$STAGE/azproxy" version >/dev/null 2>&1; then echo 'AZ-ERROR=binary-does-not-run' >&2; exit 42; fi
CHANGED=0
BIN_CHANGED=0
CONF_CHANGED=0
UNIT_CHANGED=0
{make_user}{guard}{make_root}$SUDO install -d -m 0755 {config_dir}
if ! $SUDO cmp -s "$STAGE/azproxy" "$BIN" 2>/dev/null; then
  # one change of the program at a time, with the updates (upgrade.rs): the lock is on the folder it lies in
  DIR=$(dirname "$BIN")
  if command -v flock >/dev/null 2>&1 && [ -r "$DIR" ]; then exec 8< "$DIR"; if ! flock -w 60 8; then echo 'AZ-ERROR=busy' >&2; exit 47; fi; fi
  if ! $SUDO install -m 0755 "$STAGE/azproxy" "$BIN.new"; then $SUDO rm -f -- "$BIN.new"; echo 'AZ-ERROR=disk' >&2; exit 49; fi
  $SUDO mv -f "$BIN.new" "$BIN"
  # a program that an earlier update kept is not the one that ran until now: a rollback never starts it
  $SUDO rm -f -- "$BIN.prev" "$UNIT.prev"
  BIN_CHANGED=1
  CHANGED=1
fi
if ! $SUDO test -f "$CONF" || [ "$FORCE" = 1 ]; then
  POLL={poll}
  if $SUDO test -f "$CONF"; then
    P=$($SUDO sed -n 's/^poll //p' "$CONF" | head -n 1)
    if [ -n "$P" ]; then POLL=$P; fi
  fi
  if [ "$PROXY_GIVEN" != 1 ] && $SUDO test -f "$CONF"; then
    PROXY_FROM=$($SUDO sed -n 's/^proxy-from //p' "$CONF" | head -n 1)
  fi
  if [ -n "$PROXY_FROM" ]; then PROXY_FROM="proxy-from $PROXY_FROM
"; fi
  if [ "$HTTPS_GIVEN" != 1 ] && $SUDO test -f "$CONF"; then
    HTTPS=$($SUDO sed -n '/^https-bind /,$p' "$CONF")
    if [ -n "$HTTPS" ]; then HTTPS="$HTTPS
"; fi
  fi
  printf 'azproxy-config 1\nroot %s\nbind %s\nport %s\npoll %s\n%s%s' "$ROOT" "$BIND" "$PORT" "$POLL" "$PROXY_FROM" "$HTTPS" > "$STAGE/conf"
  if ! $SUDO test -f "$CONF" || ! $SUDO cmp -s "$STAGE/conf" "$CONF"; then
    $SUDO install -m 0644 "$STAGE/conf" "$CONF"
    CONF_CHANGED=1
    CHANGED=1
  fi
fi
KEYS=$($AS "$BIN" keygen --root "$ROOT")
cat > "$STAGE/owner-control.pub" <<'AZPROXY_CONTROL_KEY_END'
{control}AZPROXY_CONTROL_KEY_END
az_dir "$ROOT/control"
az_put 0600 "$ROOT/control/owner-control.pub" < "$STAGE/owner-control.pub"
CONTROL_RC=0
CONTROL_OUT=$($AS "$BIN" trust "$ROOT/control/owner-control.pub" --root "$ROOT" 2>&1) || CONTROL_RC=$?
az_rm "$ROOT/control/owner-control.pub"
case "$CONTROL_RC:$CONTROL_OUT" in
  0:*"nothing changed"*) echo 'CONTROL=unchanged' ;;
  0:*) echo 'CONTROL=set'; CHANGED=1 ;;
  2:*) echo 'CONTROL=other' ;;
  *) echo 'AZ-ERROR=trust' >&2; exit 43 ;;
esac
{owner}printf '%s\n' "$KEYS" | grep -E '^(BRIDGE_PUBLIC|LINK_ID)='
case "$KEYS" in *AZ-STATE=changed*) CHANGED=1 ;; esac
{service_block}echo "VERSION=$("$BIN" version | head -n 1)"
if [ "$CHANGED" = 1 ]; then echo 'AZ-STATE=changed'; else echo 'AZ-STATE=unchanged'; fi
"#,
        stage = sh_quote(stage),
        sha256 = sh_quote(sha256),
        bind = sh_quote(bind),
        force = u8::from(force_config),
        https = sh_quote(https.unwrap_or("")),
        https_given = u8::from(https.is_some()),
        proxy_from = sh_quote(proxy_from.unwrap_or("")),
        proxy_given = u8::from(proxy_from.is_some()),
        poll = Config::default().poll_seconds,
        control = if control_public.ends_with('\n') { control_public.to_string() } else { format!("{control_public}\n") },
        privilege = instance.privilege(),
        functions = FILE_FUNCTIONS,
        guard = link_guard("\"$ROOT\""),
    )
}

/// The third script: is the service up, and does it answer.
#[must_use]
pub fn check_script(instance: &Instance) -> String {
    let (service, config, root, binary, journal) = (instance.service(), instance.config_path(), instance.root(), instance.binary(), instance.journal());
    let (privilege, state_fn, log_lines) = match instance.mode() {
        Mode::System => (
            "if [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n".to_string(),
            format!("service_state() {{ systemctl is-active {service} 2>/dev/null || true; }}\n"),
            format!("{journal} -n 12 --no-pager 2>&1 | sed 's/^/LOG=/' || true"),
        ),
        Mode::User => (
            instance.privilege(),
            format!(
                "ROOT={root}\n\
                 pid_alive() {{\n\
                   [ -f \"$ROOT/serve.pid\" ] || return 1\n\
                   P=$(cat \"$ROOT/serve.pid\" 2>/dev/null || true)\n\
                   case \"$P\" in ''|*[!0-9]*) return 1 ;; esac\n\
                   kill -0 \"$P\" 2>/dev/null\n\
                 }}\n\
                 service_state() {{\n\
                   S=$(systemctl --user is-active {service} 2>/dev/null || true)\n\
                   if [ \"$S\" = active ] || pid_alive; then echo active; else echo \"${{S:-inactive}}\"; fi\n\
                 }}\n"
            ),
            format!("if [ -f \"$ROOT/serve.log\" ]; then tail -n 12 \"$ROOT/serve.log\" 2>&1 | sed 's/^/LOG=/' || true; else {journal} -n 12 --no-pager 2>&1 | sed 's/^/LOG=/' || true; fi"),
        ),
    };
    format!(
        r#"set -u
{privilege}{state_fn}for _ in $(seq 1 20); do
  if [ "$(service_state)" = active ]; then break; fi
  sleep 1
done
STATE=$(service_state)
echo "SERVICE=$STATE"
PORT=$(sed -n 's/^port //p' {config} | head -n 1)
HOST=$(sed -n 's/^bind //p' {config} | head -n 1)
case "$HOST" in 0.0.0.0) HOST=127.0.0.1 ;; '::') HOST='::1' ;; esac
CODE=''
for _ in 1 2 3 4 5 6 7 8 9 10; do
  CODE=$({binary} probe --host "$HOST" --port "$PORT" 2>/dev/null | sed -n 's/^AZ-HTTP=//p') || true
  if [ -n "$CODE" ]; then break; fi
  sleep 1
done
echo "BIND=$(sed -n 's/^bind //p' {config} | head -n 1)"
echo "PORT=$PORT"
echo "HTTP=$CODE"
if grep -q '^https-bind ' {config}; then echo 'HTTPS=on'; else echo 'HTTPS=off'; fi
HTTPS_PORT=$(sed -n 's/^https-port //p' {config} | head -n 1)
REDIRECT_PORT=$(sed -n 's/^redirect-port //p' {config} | head -n 1)
echo "HTTPS_PORT=$HTTPS_PORT"
echo "REDIRECT=$REDIRECT_PORT"
case "$HTTPS_PORT" in ''|0|*[!0-9]*) HTTPS_PORT=443 ;; esac
CHECK_PORTS="$HTTPS_PORT"
case "$REDIRECT_PORT" in ''|0|*[!0-9]*) ;; *) if [ "$REDIRECT_PORT" != "$CHECK_PORTS" ]; then CHECK_PORTS="$CHECK_PORTS $REDIRECT_PORT"; fi ;; esac
if $SUDO find {root}/networks -maxdepth 5 -name bundle.pem -path '*/sites/*/tls/*' 2>/dev/null | grep -q .; then echo 'CERTIFICATE=present'; else echo 'CERTIFICATE=none'; fi
FIREWALL=none
CLOSED=''
SAID=''
if command -v ufw > /dev/null 2>&1; then
  # in English, whatever the language of the server is
  if SAID=$($SUDO env LC_ALL=C ufw status 2>/dev/null); then
    case "$SAID" in "Status: active"*) FIREWALL=ufw ;; esac
  else
    FIREWALL=not-known
  fi
fi
if [ "$FIREWALL" != ufw ] && command -v firewall-cmd > /dev/null 2>&1; then
  if STATE_FW=$($SUDO env LC_ALL=C firewall-cmd --state 2>&1); then
    if [ "$STATE_FW" = running ]; then FIREWALL=firewalld; else FIREWALL=not-known; fi
  elif [ "$STATE_FW" != 'not running' ]; then
    FIREWALL=not-known
  fi
fi
if [ "$FIREWALL" = not-known ]; then
  CLOSED=" $CHECK_PORTS"
elif [ "$FIREWALL" = ufw ]; then
  for P in $CHECK_PORTS; do
    printf '%s\n' "$SAID" | grep -Eq "^$P(/tcp)?[[:space:]]+ALLOW" || CLOSED="$CLOSED $P"
  done
elif [ "$FIREWALL" = firewalld ]; then
  PORTS=$($SUDO firewall-cmd --list-ports 2>/dev/null || true)
  SERVICES=$($SUDO firewall-cmd --list-services 2>/dev/null || true)
  for P in $CHECK_PORTS; do
    NAMED=''
    if [ "$P" = 443 ]; then NAMED=https; elif [ "$P" = 80 ]; then NAMED=http; fi
    case " $PORTS " in *" $P/tcp "*) continue ;; esac
    if [ -n "$NAMED" ]; then
      case " $SERVICES " in *" $NAMED "*) continue ;; esac
    fi
    CLOSED="$CLOSED $P"
  done
fi
echo "FIREWALL=$FIREWALL"
echo "FIREWALL_CLOSED=$CLOSED"
LOCAL_OPEN=''
if command -v ss >/dev/null 2>&1; then
  for P in $CHECK_PORTS; do
    if [ -n "$(ss -Hltn "sport = :$P" 2>/dev/null)" ]; then LOCAL_OPEN="$LOCAL_OPEN $P"; fi
  done
fi
echo "LOCAL_OPEN=$LOCAL_OPEN"
if [ "$STATE" != active ]; then
  {log_lines}
fi
"#
    )
}

/// Where persistent unprivileged-port sysctl config is written for user-mode installs.
pub const SYSCTL_PORTS_CONF: &str = "/etc/sysctl.d/99-azproxy-ports.conf";

/// Formats a single `azproxy install` command for installing in system mode (which prompts for sudo
/// interactively when the server requires a password).
#[must_use]
pub fn sudo_install_command(login: &str, ssh_port: u16, extra_flags: &str) -> String {
    let target = if ssh_port == 22 { login.to_string() } else { format!("{login}:{ssh_port}") };
    let flags = if extra_flags.is_empty() { String::new() } else { format!(" {extra_flags}") };
    format!("azproxy install {target} --mode system{flags}")
}

/// Formats the hidden sudo password prompt shown interactively when low ports require sudo.
#[must_use]
pub fn sudo_password_prompt(ports: &[u16], login: &str) -> String {
    if ports.is_empty() {
        format!("server requires sudo. Password for {login}: ")
    } else {
        let mut sorted = ports.to_vec();
        sorted.sort_unstable();
        let list = sorted.iter().map(u16::to_string).collect::<Vec<_>>().join(" and ");
        format!("cannot open port {list}: server requires sudo. Password for {login}: ")
    }
}

/// Prompts interactively on the controlling terminal for a sudo password with echo disabled.
/// Returns `None` when no foreground controlling terminal exists, input is cancelled, or echo
/// cannot be disabled.
#[must_use]
pub fn prompt_sudo_password(prompt: &str) -> Option<zeroize::Zeroizing<String>> {
    use azworkspace_core::local_account_terminal::{Terminal, Typed};
    let mut terminal = Terminal::of_this_run()?;
    match terminal.ask_hidden(prompt, std::time::Duration::from_secs(120)) {
        Typed::Password(password) => Some(password),
        Typed::Closed | Typed::NoAnswer | Typed::Broken => None,
    }
}

/// Builds the fixed shell command that lowers `net.ipv4.ip_unprivileged_port_start` to `min_port`
/// (only if currently higher) and persists it under [`SYSCTL_PORTS_CONF`]. No untrusted text is
/// interpolated: `min_port` is strictly validated as `1..1024`.
///
/// # Errors
///
/// Returns a usage failure if `min_port` is `0` or `>= 1024`.
pub fn enable_low_ports_command(min_port: u16) -> Result<String, Failure> {
    if min_port == 0 || min_port >= 1024 {
        return Err(Failure::usage(format!("privileged port must be from 1 to 1023, got {min_port}")));
    }
    Ok(format!(
        "CUR=$(cat /proc/sys/net/ipv4/ip_unprivileged_port_start 2>/dev/null || echo 1024); \
         if [ \"$CUR\" -gt {min_port} ]; then \
           sysctl -w net.ipv4.ip_unprivileged_port_start={min_port} >/dev/null \
           && install -d -m 0755 /etc/sysctl.d \
           && printf 'net.ipv4.ip_unprivileged_port_start={min_port}\\n' > {SYSCTL_PORTS_CONF} \
           && chmod 0644 {SYSCTL_PORTS_CONF}; \
         fi"
    ))
}

/// Builds the script sent over SSH stdin that feeds `password` strictly over stdin into
/// `sudo -S -p '' sh -c <fixed_cmd>` (never argv, never env). The returned buffer is zeroized on drop.
fn sudo_stdin_script(fixed_cmd: &str, password: &str, delimiter: &str) -> Result<zeroize::Zeroizing<String>, Failure> {
    if password.is_empty() || password.bytes().any(|b| matches!(b, b'\0' | b'\r' | b'\n')) {
        return Err(Failure::new(exit::REFUSED, "sudo-password", "the sudo password cannot be empty or contain line breaks or NUL bytes"));
    }
    if password == delimiter {
        return Err(Failure::new(exit::REFUSED, "sudo-password", "could not frame sudo input safely; try again"));
    }
    let mut script = zeroize::Zeroizing::new(String::with_capacity(fixed_cmd.len() + password.len() + delimiter.len() * 2 + 48));
    script.push_str("set -eu\nsudo -S -p '' sh -c ");
    script.push_str(&sh_quote(fixed_cmd));
    script.push_str(" <<'");
    script.push_str(delimiter);
    script.push_str("'\n");
    script.push_str(password);
    script.push('\n');
    script.push_str(delimiter);
    script.push('\n');
    Ok(script)
}

/// Runs a fixed privileged command on `remote` via `sudo -S -p '' sh -c ...`, piping `password`
/// strictly over SSH stdin (never argv, never env, never printed or logged).
///
/// # Errors
///
/// Returns a failure when password framing fails, the SSH connection fails, or `sudo` / the command exits non-zero.
pub fn run_sudo_fixed(remote: &Remote<'_>, fixed_cmd: &str, password: &str, rng: &mut dyn Rng, seconds: u64, step: &str) -> Result<Output, Failure> {
    let delimiter = format!("AZPROXY_SUDO_{}", hex_token(rng, 16)?);
    let script = sudo_stdin_script(fixed_cmd, password, &delimiter)?;
    let output = remote.run(&script, seconds)?;
    drop(script);
    if output.code == 0 {
        return Ok(output);
    }
    let lower = output.stderr.to_ascii_lowercase();
    let why = if lower.contains("incorrect password") || lower.contains("authentication failure") || lower.contains("sorry, try again") {
        "sudo authentication failed".to_string()
    } else {
        let line = output
            .stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .filter(|l| !l.contains(password))
            .unwrap_or("sudo exited with an error");
        format!("sudo failed ({line})")
    };
    Err(Failure::new(exit::DENIED, "sudo-failed", format!("{step}: {why}")))
}

/// Enables unprivileged binding down to `min_port` on `remote` by running [`enable_low_ports_command`]
/// with `password` piped strictly over SSH stdin into `sudo -S -p ''`.
///
/// # Errors
///
/// As [`enable_low_ports_command`] and [`run_sudo_fixed`].
pub fn enable_low_ports_via_sudo(remote: &Remote<'_>, min_port: u16, password: &str, rng: &mut dyn Rng) -> Result<(), Failure> {
    let cmd = enable_low_ports_command(min_port)?;
    run_sudo_fixed(remote, &cmd, password, rng, 30, "enabling privileged ports").map(|_| ())
}

/// Stages a shell script (containing no secrets) at `path` and runs it under `sudo -S -p ''` using
/// `password` piped strictly over SSH stdin.
fn run_staged_script_via_sudo(remote: &Remote<'_>, stage: &str, filename: &str, body: &str, password: &str, rng: &mut dyn Rng, seconds: u64, step: &str) -> Result<Output, Failure> {
    let delimiter = format!("AZPROXY_SCRIPT_{}", hex_token(rng, 16)?);
    if body.contains(&delimiter) {
        return Err(Failure::new(exit::FAILED, "stage-script", format!("{step}: could not frame staged script safely")));
    }
    let path = format!("{stage}/{filename}");
    let trailing = if body.ends_with('\n') { "" } else { "\n" };
    let upload = format!("set -eu\numask 077\ncat > {} <<'{delimiter}'\n{body}{trailing}{delimiter}\n", sh_quote(&path));
    remote.run_ok(&upload, SCRIPT_SECONDS, &format!("staging {step}"))?;
    let cmd = format!("sh {}", sh_quote(&path));
    run_sudo_fixed(remote, &cmd, password, rng, seconds, step)
}

fn system_install_flags(args: &InstallArgs) -> String {
    let mut parts = Vec::new();
    if let Some(port) = args.port {
        parts.push(format!("--port {port}"));
    }
    if let Some(bind) = &args.https_bind {
        if bind == "0.0.0.0" && args.https_port.is_none() && args.redirect_port.is_none() {
            parts.push("--public".to_string());
        } else {
            parts.push(format!("--https-bind {bind}"));
            if let Some(port) = args.https_port {
                parts.push(format!("--https-port {port}"));
            }
            if let Some(port) = args.redirect_port {
                parts.push(format!("--redirect-port {port}"));
            }
        }
    }
    parts.join(" ")
}

/// Explains why user mode cannot bind privileged ports below `port_start` and names the fixes.
#[must_use]
pub fn low_port_message(low: &[u16], port_start: u16) -> String {
    let list = low.iter().map(u16::to_string).collect::<Vec<_>>().join(" and ");
    let min = low.iter().min().copied().unwrap_or(80);
    format!(
        "a service of the user cannot bind port {list}: non-root users are limited by net.ipv4.ip_unprivileged_port_start (currently {port_start}).\n\
         Alternatives:\n\
         - Lower the limit as root: sudo sysctl -w net.ipv4.ip_unprivileged_port_start={min}\n\
         - Grant bind capability as root: sudo setcap 'cap_net_bind_service=+ep' $(command -v azproxy)\n\
         - Install as a system service: --mode system\n\
         - Or choose unprivileged ports >= {port_start} (--port, --https-port, --redirect-port)"
    )
}

/// Explains a low-port refusal with server privilege context: when `privilege` is `"none"` or empty,
/// explicitly states `"cannot open port <ports>: server requires sudo"` and prints the single
/// `azproxy install` command to run interactively.
#[must_use]
pub fn low_port_message_for(low: &[u16], port_start: u16, privilege: &str, login: &str, ssh_port: u16, extra_flags: &str) -> String {
    if matches!(privilege, "none" | "") {
        let mut sorted = low.to_vec();
        sorted.sort_unstable();
        let list = sorted.iter().map(u16::to_string).collect::<Vec<_>>().join(" and ");
        let cmd = sudo_install_command(login, ssh_port, extra_flags);
        format!(
            "cannot open port {list}: server requires sudo\n\
             Run interactively: {cmd}\n\
             {}",
            low_port_message(low, port_start)
        )
    } else {
        low_port_message(low, port_start)
    }
}

/// Checks whether a port is reachable via TCP from this machine.
#[must_use]
pub fn probe_tcp_reachability(host: &str, port: u16, timeout: std::time::Duration) -> Result<(), String> {
    use std::net::{TcpStream, ToSocketAddrs};
    let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or_else(|| "no address resolved".to_string())?;
    TcpStream::connect_timeout(&addr, timeout).map(|_| ()).map_err(|e| e.to_string())
}

/// Configured HTTPS and redirect ports reported by [`check_script`] when `HTTPS=on`.
#[must_use]
pub fn configured_web_ports(checked: &Output) -> Vec<u16> {
    if pick(checked, "HTTPS").as_deref() != Some("on") {
        return Vec::new();
    }
    let https_port = pick(checked, "HTTPS_PORT").and_then(|p| p.parse::<u16>().ok()).filter(|p| *p != 0).unwrap_or(443);
    let redirect_port = match pick(checked, "REDIRECT") {
        None => Some(80),
        Some(text) => text.parse::<u16>().ok().filter(|p| *p != 0),
    };
    let mut ports = vec![https_port];
    if let Some(redirect) = redirect_port.filter(|redirect| *redirect != https_port) {
        ports.push(redirect);
    }
    ports
}

/// Ports reported in `LOCAL_OPEN=...` by [`check_script`] (or the deploy reachability check).
#[must_use]
pub fn local_open_ports(output: &Output) -> Vec<u16> {
    pick(output, "LOCAL_OPEN").map(|text| text.split_whitespace().filter_map(|word| word.parse::<u16>().ok()).filter(|port| *port != 0).collect()).unwrap_or_default()
}

/// Probes external TCP reachability of `ports` on `host`, comparing against `local_open` reported
/// by the server, and returns any actionable warning lines.
#[must_use]
pub fn reachability_warnings(host: &str, ports: &[u16], local_open: &[u16], probe: &dyn Fn(&str, u16) -> Result<(), String>) -> Vec<String> {
    ports
        .iter()
        .copied()
        .filter(|port| *port != 0)
        .filter_map(|port| {
            let result = probe(host, port);
            let borrowed = match &result {
                Ok(()) => Ok(()),
                Err(why) => Err(why.as_str()),
            };
            external_reachability_message(host, port, local_open.contains(&port), borrowed)
        })
        .collect()
}

/// Formats an actionable external reachability diagnostic, clearly distinguishing a port that is open
/// locally but blocked by an external/hoster firewall (such as Netcup) from a local bind/sudo failure.
#[must_use]
pub fn external_reachability_message(host: &str, port: u16, local_open: bool, external_result: Result<(), &str>) -> Option<String> {
    match external_result {
        Ok(()) => None,
        Err(why) if local_open => Some(format!(
            "port {port} on {host} is open locally but blocked externally ({why}): check your hoster/cloud firewall (for example Netcup SCP, Hetzner, or security group rules) and local firewall (sudo ufw status; sudo nft list ruleset)"
        )),
        Err(why) => {
            let local_hint = if port < 1024 {
                "verify the service is bound to it (low ports < 1024 require sudo / --mode system or cap_net_bind_service)"
            } else {
                "verify the service is listening"
            };
            Some(format!(
                "port {port} on {host} is not open locally and not reachable externally ({why}): {local_hint}, then check local firewall (sudo ufw status; sudo nft list ruleset) and hoster firewall"
            ))
        }
    }
}

/// The sentence about the firewall of the server: `ufw` or `firewalld` is on and does not list the port of HTTPS (443) or of the
/// redirect (80), or the server did not say it. `None` when there is no such firewall or both ports are listed.
pub fn firewall_hint(which: Option<&str>, closed: Option<&str>, configured: &[u16]) -> Option<String> {
    let sentence = firewall_sentence(which, closed, configured)?;
    if matches!(which, Some("ufw" | "firewalld" | "not-known")) {
        Some(format!("{sentence} (also check sudo ufw status, sudo nft list ruleset, and any hoster firewall)"))
    } else {
        Some(sentence)
    }
}

fn firewall_sentence(which: Option<&str>, closed: Option<&str>, configured: &[u16]) -> Option<String> {
    let ports: Vec<&str> = closed?.split_whitespace().filter(|port| port.parse::<u16>().ok().is_some_and(|n| n != 0 && configured.contains(&n))).collect();
    if ports.is_empty() {
        return None;
    }
    let list = ports.join(" and ");
    let allow = match which? {
        "not-known" => return Some(format!("the server did not say whether its firewall lets port {list} in: if visitors cannot connect, look at the firewall")),
        "ufw" => ports.iter().map(|port| format!("sudo ufw allow {port}/tcp")).collect::<Vec<_>>().join(" && "),
        "firewalld" => format!("{} && sudo firewall-cmd --reload", ports.iter().map(|port| format!("sudo firewall-cmd --permanent --add-port={port}/tcp")).collect::<Vec<_>>().join(" && ")),
        _ => return None,
    };
    Some(format!("the firewall of the server ({}) does not list port {list}: if visitors cannot connect, open {}: {allow}", which?, if ports.len() == 1 { "it" } else { "them" }))
}

/// What the install says while it runs: one of its four steps, or a note that the person should read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Step `step` of `of` has begun: `text` says what it does.
    Step { step: u8, of: u8, text: String },
    /// Something to read that is not a step (the owner key moved into the keyring).
    Note(String),
}

impl Event {
    fn step(step: u8, text: String) -> Event {
        Event::Step { step, of: 4, text }
    }

    /// The line the command prints for it: `[1/4] connected to ...`, or `azproxy: ...`.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Event::Step { step, of, text } => format!("[{step}/{of}] {text}"),
            Event::Note(note) => format!("azproxy: {note}"),
        }
    }
}

/// What the command does, with the transport, the home, the answer to "is this your server" and the random
/// source handed in. Progress goes to `err`, the result to `out` and, as values, to the caller.
///
/// # Errors
///
/// As [`run_with`].
#[allow(clippy::too_many_arguments)]
pub fn run(ssh: &dyn SshTransport, home: &Home, args: &InstallArgs, beside: Option<&Path>, ask: &mut dyn FnMut(&HostKey) -> bool, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Installed, Failure> {
    run_with(
        ssh,
        home,
        args,
        beside,
        ask,
        rng,
        &mut |event| {
            let _ = writeln!(err, "{}", event.line());
        },
        out,
    )
}

/// [`run_with`] for a program that calls it in its own process (AzWorkspace): the random source of the system, no output, the
/// progress and the result as values only.
///
/// # Errors
///
/// As [`run_with`].
pub fn run_in_process(ssh: &dyn SshTransport, home: &Home, args: &InstallArgs, beside: Option<&Path>, ask: &mut dyn FnMut(&HostKey) -> bool, on: &mut dyn FnMut(&Event)) -> Result<Installed, Failure> {
    run_with(ssh, home, args, beside, ask, &mut azul_crypto::rng::OsRng, on, &mut std::io::sink())
}

/// [`run`] with the progress handed to `on` as it happens (a program with a screen shows the four steps live) instead of
/// written to a stream. The result is also written to `out`; a caller that wants only the value passes `std::io::sink()`.
///
/// `args.key` is a key file, or `store:NAME` (see [`crate::sshkey`]) for a key that `ssh` reads from a key store: such a key is
/// not looked for as a file here, and a transport that reads files refuses it in a sentence at its first call.
///
/// # Errors
///
/// The failure of the first step that did not work; what was done before stays (the command is safe to run
/// again).
#[allow(clippy::too_many_arguments)]
pub fn run_with(ssh: &dyn SshTransport, home: &Home, args: &InstallArgs, beside: Option<&Path>, ask: &mut dyn FnMut(&HostKey) -> bool, rng: &mut dyn Rng, on: &mut dyn FnMut(&Event), out: &mut dyn Write) -> Result<Installed, Failure> {
    run_with_probe(ssh, home, args, beside, ask, rng, on, out, None)
}

/// Like [`run_with`], and when `probe` is `Some`, checks external TCP reachability of the configured
/// HTTPS and redirect ports after step 4 and emits warning notes comparing against `LOCAL_OPEN`.
///
/// # Errors
///
/// As [`run_with`].
#[allow(clippy::too_many_arguments)]
pub fn run_with_probe(ssh: &dyn SshTransport, home: &Home, args: &InstallArgs, beside: Option<&Path>, ask: &mut dyn FnMut(&HostKey) -> bool, rng: &mut dyn Rng, on: &mut dyn FnMut(&Event), out: &mut dyn Write, probe: Option<&dyn Fn(&str, u16) -> Result<(), String>>) -> Result<Installed, Failure> {
    run_with_probe_and_sudo(ssh, home, args, beside, ask, rng, on, out, probe, None)
}

/// Like [`run_with_probe`], and when `prompt_sudo` is `Some`, interactively asks for a sudo
/// password (hidden input) when `PRIVILEGE=none` blocks system install or user-mode low ports,
/// piping it strictly over SSH stdin into `sudo -S -p ''`.
///
/// # Errors
///
/// As [`run_with`], plus sudo verification or privileged-command failures.
#[allow(clippy::too_many_arguments)]
pub fn run_with_probe_and_sudo(
    ssh: &dyn SshTransport,
    home: &Home,
    args: &InstallArgs,
    beside: Option<&Path>,
    ask: &mut dyn FnMut(&HostKey) -> bool,
    rng: &mut dyn Rng,
    on: &mut dyn FnMut(&Event),
    out: &mut dyn Write,
    probe: Option<&dyn Fn(&str, u16) -> Result<(), String>>,
    prompt_sudo: Option<&dyn Fn(&[u16], &str) -> Option<zeroize::Zeroizing<String>>>,
) -> Result<Installed, Failure> {
    // The name of an instance is checked first: no name of a unit, a user or a path is made from it before that.
    let instance = Instance::new(args.instance.as_deref())?;
    if instance.name().is_some() && args.port.is_none() {
        return Err(Failure::usage("install --instance: give the port of this instance too: --port N. The first proxy of a server has the port 8080, and two proxies cannot listen on one port"));
    }
    let (login, ssh_port) = parse_target(&args.ssh)?;
    let (user, host) = split_login(&login)?;
    let name = args.name.clone().unwrap_or_else(|| default_name(host, &instance));
    if !valid_name(&name) {
        return Err(Failure::usage(format!("{name:?} cannot name a proxy: {NAME_RULE}; name it with --name")));
    }
    let key = match crate::sshkey::store_name(&args.key) {
        Some(name) if crate::sshkey::valid_store_name(name) => args.key.clone(),
        Some(_) => return Err(Failure::usage("--key store:NAME: the name of a key in the key store is letters, digits, . _ - (at most 200)")),
        None => {
            let key = std::path::absolute(&args.key).map_err(|error| Failure::io(&args.key.display().to_string(), &error))?;
            if !key.is_file() {
                return Err(Failure::new(exit::REFUSED, "no-key", format!("there is no key file {}", key.display())));
            }
            key
        }
    };
    let bind = args.bind.clone().unwrap_or_else(|| DEFAULT_BIND.to_string());
    if !valid_bind(&bind) {
        return Err(Failure::usage(format!("--bind {bind:?} is not an IP address (127.0.0.1 is this computer)")));
    }
    check_bind(&bind, false)?;
    let port = args.port.unwrap_or(DEFAULT_PORT);
    if port == 0 {
        return Err(Failure::usage("--port is from 1 to 65535"));
    }
    let https = https_lines(args)?;
    let proxy_from = proxy_from_line(args)?;
    if let Ok(known) = home.record(&name) {
        if known.login != login || known.ssh_port != ssh_port {
            return Err(Failure::new(exit::REFUSED, "name-taken", format!("the name {name:?} is a proxy on {}:{}; give this one another name with --name", known.login, known.ssh_port)));
        }
        if known.instance.as_deref() != instance.name() {
            let what = known.instance.as_deref().map_or_else(|| "the first proxy".to_string(), |other| format!("the instance {other}"));
            return Err(Failure::new(exit::REFUSED, "name-taken", format!("the name {name:?} is {what} of {login}; give this one another name with --name")));
        }
        if args.mode.is_some_and(|mode| mode != known.mode) {
            return Err(Failure::new(exit::REFUSED, "mode-taken", format!("the proxy {name:?} on {login} is a service of the {}: give --mode {} or leave --mode out. To move it, remove it first (azproxy remove {name}) and install it again", if known.mode == Mode::User { "user" } else { "system" }, known.mode.word())));
        }
    }
    // The mode is what was given, else what the record says: a proxy that is brought to a new version stays where it is.
    let mode = args.mode.or_else(|| home.record(&name).ok().map(|known| known.mode)).unwrap_or_default();
    let instance = instance.in_mode(mode);
    if mode == Mode::User && args.runner {
        return Err(Failure::usage("install --mode user --runner: the app runner is a service of the system; install it with root or sudo, and leave --mode user out"));
    }
    if args.runner_memory.is_some() && !args.runner {
        return Err(Failure::usage("install --runner-memory goes with --runner: it is the share of the memory for the app runner"));
    }
    // Where the files of the runner come from is known before the server is asked anything.
    let stock = if args.runner { Some(crate::app_install::Stock::find(args.runner_files.as_deref(), beside, args.server_source.as_ref())?) } else { None };
    let target = Target { host: host.to_string(), port: ssh_port, user: user.to_string(), key_path: key, known_hosts: home.known_hosts() };
    let remote = Remote::new(ssh, target);
    remote.validate()?;
    perm::make_private_dir(home.dir())?;
    // The control key of this computer is taken before anything is changed on the server: a keyring that is declined stops the
    // command here.
    let held = home.control_keys(true)?;
    for note in &held.notes {
        on(&Event::Note(note.clone()));
    }
    let control_public = crate::records::public_text(&held.keys.verify_keys());
    let fingerprint = trust_host(ssh, home, host, ssh_port, args.host_key.as_deref(), ask)?;
    on(&Event::step(1, format!("connected to {login}:{ssh_port}, host key {fingerprint}")));
    let stage = format!("/tmp/azlin-stage.azproxy-{}", hex_token(rng, 8)?);
    let probed = remote.run_ok(&probe_script(&stage, &instance), SCRIPT_SECONDS, "asking the server what it is")?;
    // The folder is taken away again when anything stops the install before the script that does it itself.
    let mut staged = crate::remote::Stage::new(&remote, &stage);
    let mut sudo_password: Option<zeroize::Zeroizing<String>> = None;
    let mut facts = match parse_probe(&probed, mode) {
        Ok(facts) => facts,
        Err(failure) if failure.code == "no-sudo" && mode == Mode::System => {
            let fresh_public = pick(&probed, "SETTINGS").as_deref() == Some("0")
                && pick(&probed, "FREE_80").as_deref() == Some("1")
                && pick(&probed, "FREE_443").as_deref() == Some("1")
                && args.bind.is_none()
                && args.port.is_none()
                && https.is_none()
                && home.record(&name).is_err()
                && is_public_host(host);
            let mut prompt_ports = if fresh_public { vec![80, 443] } else { low_ports(&listening_ports(port, args), 1024) };
            prompt_ports.sort_unstable();
            if let Some(pw) = prompt_sudo.and_then(|ask_pw| ask_pw(&prompt_ports, &login)) {
                run_sudo_fixed(&remote, "true", &pw, rng, 30, "checking sudo")?;
                sudo_password = Some(pw);
                let mut system_output = probed.clone();
                system_output.stdout = system_output
                    .stdout
                    .lines()
                    .map(|line| if line.starts_with("PRIVILEGE=") { "PRIVILEGE=sudo" } else { line })
                    .collect::<Vec<_>>()
                    .join("\n");
                if !system_output.stdout.ends_with('\n') {
                    system_output.stdout.push('\n');
                }
                parse_probe(&system_output, mode)?
            } else {
                let cmd = sudo_install_command(&login, ssh_port, &system_install_flags(args));
                let lead = if prompt_ports.is_empty() {
                    String::new()
                } else {
                    format!("cannot open port {}: server requires sudo\n", prompt_ports.iter().map(u16::to_string).collect::<Vec<_>>().join(" and "))
                };
                return Err(Failure::new(failure.exit, &failure.code, format!("{lead}{}\nRun interactively: {cmd}", failure.message)));
            }
        }
        Err(failure) => return Err(failure),
    };
    if let Some(shadow) = pick(&probed, "SHADOW_BIN").filter(|path| !path.is_empty()) {
        on(&Event::Note(format!("warning: {shadow} on PATH shadows {}", instance.binary().replace("$HOME", "~"))));
    }
    // A new server that the Internet reaches is there for visitors. One that has settings keeps them, and a port that another program has is not taken.
    let by_itself = facts.is_fresh && facts.web_ports_free && mode == Mode::System && args.bind.is_none() && args.port.is_none() && https.is_none() && home.record(&name).is_err() && is_public_host(host);
    let https = if by_itself { https_lines(&InstallArgs { https_bind: Some("0.0.0.0".to_string()), ..args.clone() })? } else { https };
    if mode == Mode::User {
        let low = low_ports(&listening_ports(port, args), facts.port_start);
        if !low.is_empty() {
            let mut opened = false;
            if matches!(facts.privilege.as_str(), "none" | "") {
                if let Some(pw) = prompt_sudo.and_then(|ask_pw| ask_pw(&low, &login)) {
                    let min_low = low.iter().copied().min().unwrap_or(80);
                    enable_low_ports_via_sudo(&remote, min_low, &pw, rng)?;
                    facts.port_start = facts.port_start.min(min_low);
                    let mut sorted = low.clone();
                    sorted.sort_unstable();
                    let list = sorted.iter().map(u16::to_string).collect::<Vec<_>>().join(" and ");
                    on(&Event::Note(format!("enabled privileged port {list} via sysctl (persisted in {SYSCTL_PORTS_CONF})")));
                    opened = true;
                }
            }
            if !opened {
                return Err(Failure::new(exit::REFUSED, "low-port", low_port_message_for(&low, facts.port_start, &facts.privilege, &login, ssh_port, &system_install_flags(args))));
            }
        }
        if args.https_bind.is_none() || args.redirect_port.is_none() {
            on(&Event::Note(format!("warning: user-mode install without --https-bind / --redirect-port: mesh peer TLS rides on redirect-port (default 80; unprivileged >= {} in user mode, unless already configured)", facts.port_start)));
        }
    }
    // The files of the runner are found and read as soon as the CPU is known: a missing one stops the install before the proxy is copied.
    let runner_files = stock.map(|stock| stock.prepare(&facts)).transpose()?.map(|files| files.with_memory(args.runner_memory));

    let binary = find_binary(args.binary.as_deref(), beside, args.server_source.as_ref(), facts.triple)?;
    let bytes = perm::read_capped(&binary, BINARY_MAX)?;
    let built_for = elf_arch(&bytes)?;
    if built_for != facts.arch.replace("amd64", "x86_64").replace("arm64", "aarch64") {
        return Err(Failure::new(exit::REFUSED, "wrong-cpu", format!("{} is built for {built_for} and the server is {}: build it for the server", binary.display(), facts.arch)));
    }
    // A program that needs the loader of the system runs only where the C library is as new as the one it was built with; a server
    // with an older one prints a warning for each start or does not start it at all.
    if let Some(loader) = elf_interpreter(&bytes) {
        return Err(Failure::new(exit::REFUSED, "not-static", format!("{} needs the C library of the system ({loader}), and a server with another version of it may not start it: build it with --target {}-unknown-linux-musl, which makes a program that needs nothing", binary.display(), built_for)));
    }
    let sha256 = hex(&Suite::V1.digest(&[&bytes]));
    on(&Event::step(2, format!("copying {} ({built_for}, {:.1} MiB) to the server", binary.display(), bytes.len() as f64 / (1024.0 * 1024.0))));
    remote.copy(&binary, &format!("{stage}/azproxy"))?;
    // Only a server that this computer knew before can have a watch that takes the word of its owner. It is told what comes, as before an update.
    let was_known = home.record(&name).is_ok();
    let announced = if was_known { crate::alert::before_update(ssh, home, &name, &[(Part::Proxy.bin(), binary.as_path())]) } else { Announced::NoWatch };

    on(&Event::step(3, "installing: the user, the folders, the program, the key of the proxy, the service".to_string()));
    let install_body = install_script(&stage, &sha256, &bind, port, args.port.is_some() || args.bind.is_some() || https.is_some() || proxy_from.is_some(), https.as_deref(), proxy_from.as_deref(), &control_public, &instance);
    let installed = if let Some(pw) = sudo_password.as_deref() {
        let out = run_staged_script_via_sudo(&remote, &stage, "install.sh", &install_body, pw, rng, SCRIPT_SECONDS, "installing")?;
        staged.is_taken();
        out
    } else {
        staged.is_taken();
        remote.run_ok(&install_body, SCRIPT_SECONDS, "installing")?
    };
    let bridge_public = pick_key(&installed, "BRIDGE_PUBLIC").and_then(|text| public_from_text(&text).ok()).ok_or_else(|| Failure::new(exit::FAILED, "no-key", "installing: the server did not say the public key of the proxy"))?;
    let link = pick_key(&installed, "LINK_ID").and_then(|text| azlin_mesh::Id::parse(&text)).ok_or_else(|| Failure::new(exit::FAILED, "no-key", "installing: the server did not say the id of its key for the other servers"))?;
    let version = pick(&installed, "VERSION").unwrap_or_default();
    let changed = state(&installed) == StepState::Changed;

    let service = instance.service();
    on(&Event::step(4, format!("checking that {service} is active and answers")));
    let check_body = check_script(&instance);
    let checked = if let Some(pw) = sudo_password.take() {
        let check_stage = format!("/tmp/azlin-check.azproxy-{}", hex_token(rng, 8)?);
        let mk = format!("mkdir -m 0700 {}\n", sh_quote(&check_stage));
        remote.run_ok(&mk, 20, "preparing check")?;
        let mut check_guard = crate::remote::Stage::new(&remote, &check_stage);
        let wrapped = format!("trap 'rm -rf -- {}' EXIT\n{check_body}", sh_quote(&check_stage));
        let out = run_staged_script_via_sudo(&remote, &check_stage, "check.sh", &wrapped, &pw, rng, SCRIPT_SECONDS, "checking")?;
        check_guard.is_taken();
        out
    } else {
        remote.run(&check_body, SCRIPT_SECONDS)?
    };
    let active = pick(&checked, "SERVICE").unwrap_or_default();
    let listening_on = pick(&checked, "PORT").and_then(|text| text.parse::<u16>().ok()).unwrap_or(port);
    let http = pick(&checked, "HTTP").unwrap_or_default();
    if active != "active" || http.is_empty() {
        let log: Vec<&str> = checked.stdout.lines().filter_map(|line| line.strip_prefix("LOG=")).collect();
        return Err(Failure::new(exit::FAILED, "not-running", format!("{service} is {active:?} and {} on its port{}", if http.is_empty() { "does not answer" } else { "answers" }, if log.is_empty() { String::new() } else { format!(". Its log:\n{}", log.join("\n")) })));
    }
    let configured = ProxyRecord { name: name.clone(), login: login.clone(), ssh_port, key: remote.target.key_path.clone(), bind: pick(&checked, "BIND").unwrap_or_else(|| bind.clone()), port: listening_on, bridge_public, link, version: version.clone(), object: home.record(&name).ok().and_then(|known| known.object), drive: home.record(&name).ok().and_then(|known| known.drive), publisher: home.record(&name).ok().and_then(|known| known.publisher), instance: instance.name().map(str::to_string), peer_port: peer_port_of(&checked), mode };
    home.save_record(&configured)?;
    match announced {
        Announced::Told(1..) | Announced::NotTold if changed => {
            // drop: a watch that does not start again goes silent, and the other servers say so
            let _ = remote.run(&crate::alert::restart_words(&instance), SCRIPT_SECONDS);
        }
        // the watch that runs is of the same program, or there is none
        Announced::NoWatch | Announced::Told(_) | Announced::NotTold => {}
    }
    if let Some(prepared) = &runner_files {
        if was_known {
            crate::app_install::announce(ssh, home, &name, &instance, prepared);
        }
        crate::app_install::run(&remote, &instance, prepared, rng, on)?;
    }

    let control = match pick(&installed, "CONTROL").as_deref() {
        Some("set") => Control::Set,
        Some("other") => Control::Other,
        _ => Control::Unknown,
    };
    let follows = home.record(&name).ok().and_then(|known| known.object);
    let wants_certificate = pick(&checked, "HTTPS").is_some_and(|word| word == "on") && pick(&checked, "CERTIFICATE").is_none_or(|word| word == "none");
    let https_on = pick(&checked, "HTTPS").is_some_and(|word| word == "on");
    let firewall = if https_on {
        let configured = configured_web_ports(&checked);
        firewall_sentence(pick(&checked, "FIREWALL").as_deref(), pick(&checked, "FIREWALL_CLOSED").as_deref(), &configured)
    } else {
        None
    };
    if let Some(probe) = probe {
        let web_ports = configured_web_ports(&checked);
        let open_local = local_open_ports(&checked);
        for warning in reachability_warnings(host, &web_ports, &open_local, probe) {
            on(&Event::Note(format!("warning: {warning}")));
        }
    }
    let next = if follows.is_some() {
        format!("azproxy status --proxy {name}")
    } else {
        format!("azproxy deploy FOLDER --site HOST --proxy {name}{}", if wants_certificate { " --acme --accept-terms" } else { "" })
    };
    let only_there = !https_on && configured.bind.parse::<IpAddr>().is_ok_and(|address| address.is_loopback()) && is_public_host(host);
    // A service of the user whose manager does not linger stops when the user signs out.
    let lingers = (mode == Mode::User).then(|| pick(&installed, "LINGER").is_some_and(|word| word == "yes"));
    let report = Installed { name, login, ssh_port, instance: instance.name().map(str::to_string), mode, lingers, version, changed, port: listening_on, http, control, wants_certificate, only_there, follows, firewall, next };
    let _ = out.write_all(report.to_text().as_bytes());
    Ok(report)
}

/// The port the peers of a network ask this server on (its redirect listener), when it is not 80: what the server said its settings
/// hold. `None` for 80, and for a server without HTTPS or without a redirect listener (its peers then ask port 80 and find nothing).
fn peer_port_of(checked: &Output) -> Option<u16> {
    let https_on = pick(checked, "HTTPS").is_some_and(|word| word == "on");
    pick(checked, "REDIRECT").and_then(|port| port.parse::<u16>().ok()).filter(|port| https_on && *port != 80 && *port != 0)
}

#[cfg(test)]
#[path = "install_test.rs"]
mod tests;
