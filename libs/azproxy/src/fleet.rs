//! What a server says about its programs: which azproxy, azrun and azci it runs, whether they answer, which networks it is in,
//! and which proxies are there that this computer has no record of. Everything here only reads the server; [`crate::upgrade`]
//! changes it.
//!
//! A program is known by the SHA-256 of the file that RUNS (`/proc/PID/exe` of its service), not by the version it prints:
//! two builds can print the same version, and a file that was replaced without a restart is not what answers the visitors.

use std::path::{Path, PathBuf};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_mesh::{
    list::{judge, Known, Refused, MOST_KNOWN_BYTES},
    NetworkKind,
};
use azlin_sdt::network::Network;
use azrun::unit::Names;
use azul_crypto::sig::VerifyKeys;
use azworkspace_core::{
    fleet::newer,
    ssh::{unpin, Output, SshTransport, Target},
    stalwart_plan::{triple_for, values},
};

use crate::{
    app_install::ENGINE_PATH,
    home::{proxy_failure, split_login, valid_name, Home, ProxyRecord, NAME_RULE},
    install::default_name,
    machines::{networks_of, remove, How},
    records::MAX_SIGNATURE_HEX,
    remote::{pick, pick_key, trust_host, Remote, ROOM, SCRIPT_SECONDS},
    server_program::{Part, Release},
    serverlist::{self, About, LinkId, Saved, ServerList},
    unit::{Instance, Mode},
};

/// The most sites of one server that are read and asked.
pub const SITES_MOST: usize = 128;

/// The most proxies that are looked for on one server.
pub const FOUND_MOST: usize = 16;

/// The most lists that are read of one server, which is in one network.
const MAX_LISTS: usize = 4;
/// The longest line of a server list that a script hands back: the signature.
const LIST_LINE_MAX: usize = MAX_SIGNATURE_HEX + 8;
/// The line before each list in the answer of [`adopt_script`] and [`list_script`]; no list has such a line.
pub(crate) const LIST_MARK: &str = "--";

/// A program on a server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Running {
    /// What the program prints as its version (`azproxy 0.2.0`), plain text.
    pub version: String,
    /// The SHA-256 of what runs; of the file when the service does not run. Empty when the server did not say.
    pub sha256: String,
    /// The service is active.
    pub active: bool,
    /// The version of the program that a rollback starts again, when one is kept.
    pub kept: Option<String>,
}

/// What a server says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The triple of the programs the server takes; empty for a CPU there is no program for.
    pub triple: String,
    pub azproxy: Option<Running>,
    pub azrun: Option<Running>,
    /// The engine of the app runner: a file, so it has no version here and no service.
    pub engine: Option<Running>,
    /// The packages of the app runner, each by its SHA-256.
    pub tools: Vec<String>,
    /// azci of the user that signs in, or of the system.
    pub azci: Option<Running>,
    /// The networks whose signed server list the proxy holds, with the time when each was signed (seconds since 1970).
    pub lists: Vec<(String, u64)>,
    /// The sites of the proxy.
    pub sites: Vec<String>,
    /// The serial of the release it was updated to; none before the first update that wrote it.
    pub serial: Option<u128>,
}

/// How a program stands against the release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It is the one of the release.
    Current,
    /// It is another one.
    Outdated,
    /// It is another one, and the release is the older of the two: the server was updated to a higher serial, or its program says a
    /// higher version. An update never goes backwards.
    Newer,
    /// The program is not on the server.
    Absent,
    /// The release has no program for this server, or the server did not say what it runs.
    Unknown,
}

impl Seen {
    /// The program `part`, when it is on the server.
    #[must_use]
    pub fn part(&self, part: Part) -> Option<&Running> {
        match part {
            Part::Proxy => self.azproxy.as_ref(),
            Part::Runner => self.azrun.as_ref(),
            Part::Engine => self.engine.as_ref(),
            // One of the packages: `standing` looks for it by its SHA-256.
            Part::Php => None,
        }
    }

    /// How `part` stands against `release`.
    #[must_use]
    pub fn standing(&self, part: Part, release: &Release) -> Standing {
        if part == Part::Php && self.azrun.is_some() {
            return match release.file(part, &self.triple) {
                Some(file) if self.tools.contains(&file.sha256) => Standing::Current,
                Some(_) if self.serial.is_some_and(|serial| serial > release.serial) => Standing::Newer,
                Some(_) => Standing::Outdated,
                None => Standing::Unknown,
            };
        }
        let Some(running) = self.part(part) else { return Standing::Absent };
        match release.file(part, &self.triple) {
            Some(file) if running.sha256.len() == 64 => {
                let here = running.version.rsplit(' ').next().unwrap_or_default();
                if file.sha256 == running.sha256 {
                    Standing::Current
                } else if self.serial.is_some_and(|serial| serial > release.serial) || (part == Part::Proxy && newer(here, &release.version)) {
                    Standing::Newer
                } else {
                    Standing::Outdated
                }
            }
            _ => Standing::Unknown,
        }
    }

    /// The files that `release` does not have for the processor of this server and that its programs need, by name: with the app runner of a release
    /// goes its engine. Empty for a processor that no release has programs for ([`Standing::Unknown`]).
    #[must_use]
    pub fn lacks(&self, release: &Release) -> Vec<&'static str> {
        let mut parts = Vec::new();
        if self.azproxy.is_some() {
            parts.push(Part::Proxy);
        }
        if self.azrun.is_some() {
            parts.extend([Part::Runner, Part::Engine]);
        }
        release.lacks(&parts, &self.triple)
    }

    /// Whether a program of the server is not the one of `release`.
    #[must_use]
    pub fn outdated(&self, release: &Release) -> bool {
        self.standing(Part::Proxy, release) == Standing::Outdated || self.runner_standing(release) == Standing::Outdated
    }

    /// How the app runner stands against `release` with all that belongs to it: its program, its engine and its PHP. An update brings the three.
    #[must_use]
    pub fn runner_standing(&self, release: &Release) -> Standing {
        let of_the_runner = [Part::Runner, Part::Engine, Part::Php];
        if of_the_runner.into_iter().any(|part| self.standing(part, release) == Standing::Outdated) { Standing::Outdated } else { self.standing(Part::Runner, release) }
    }

    /// Whether a rollback has a program to start.
    #[must_use]
    pub fn can_roll_back(&self) -> bool {
        [Part::Proxy, Part::Runner].into_iter().any(|part| self.part(part).is_some_and(|running| running.kept.is_some()))
    }
}

/// The shell function that says what a service runs: `az_program NAME FILE SERVICE [PIDFILE]` prints `NAME_VERSION`, `NAME_SHA`,
/// `NAME_ACTIVE` and, when another program is kept beside it, `NAME_KEPT`.
pub(crate) fn program_function(query: &str) -> String {
    format!(
        r#"az_sha() {{ $SUDO sha256sum "$1" 2>/dev/null | awk '{{ print $1 }}'; }}
az_program() {{
  $SUDO test -x "$2" || return 0
  SHA=''
  if [ -n "$3" ]; then
    P=$({query} show -p MainPID --value "$3" 2>/dev/null || true)
    ACT=$({query} is-active "$3" 2>/dev/null || true)
    if [ "$ACT" != active ] && [ -n "${{4:-}}" ] && [ -f "$4" ]; then
      PF=$(cat "$4" 2>/dev/null || true)
      case "$PF" in ''|*[!0-9]*) ;; *) if kill -0 "$PF" 2>/dev/null; then P=$PF; ACT=active; fi ;; esac
    fi
    if [ -n "$P" ] && [ "$P" != 0 ]; then SHA=$(az_sha "/proc/$P/exe"); fi
    echo "$1_ACTIVE=$ACT"
  fi
  FILE=$(az_sha "$2")
  echo "$1_SHA=${{SHA:-$FILE}}"
  echo "$1_VERSION=$("$2" version 2>/dev/null | head -n 1)"
  if $SUDO test -x "$2.prev" && [ "$(az_sha "$2.prev")" != "$FILE" ]; then echo "$1_KEPT=$("$2.prev" version 2>/dev/null | head -n 1)"; fi
}}
"#
    )
}

/// What `systemctl` is asked as without a right to change anything.
pub(crate) fn query_of(instance: &Instance) -> &'static str {
    match instance.mode() {
        Mode::System => "systemctl",
        Mode::User => "systemctl --user",
    }
}

/// The part of a script that sets `LISTS` to the names in the folder with the server list of the proxy, in the folder `$ROOM` of its network. Without the folder
/// there are none yet. One that is there and cannot be read is an error, not a server without a network: `AZ-ERROR=lists-unread`.
static LIST_NAMES: &str = r#"if LISTS=$($AS ls -1 "$ROOM/network" 2>/dev/null); then :
elif $SUDO test -e "$ROOM/network"; then echo 'AZ-ERROR=lists-unread' >&2; exit 50
else LISTS=; fi
"#;

/// The script that reads what the server runs. It only reads. Files in the folder of the proxy or of the runner are
/// read with the rights of the user of that service.
///
/// # Errors
///
/// A usage failure (64) for an instance that has no runner names. The script itself ends with `AZ-ERROR=sites-unread` when the folder of the
/// websites is there and cannot be read, and with `AZ-ERROR=lists-unread` for the one of the server lists.
pub fn look_script(instance: &Instance) -> Result<String, Failure> {
    let names = Names::new(instance.name()).map_err(Failure::usage)?;
    Ok(format!(
        r#"set -u
{privilege}{functions}ROOT={root}
echo "ARCH=$(uname -m)"
az_program AZPROXY {binary} {service}{pidfile}
{runner_line}for B in "$HOME/.local/bin/azci" /usr/local/bin/azci "$(command -v azci 2>/dev/null || true)"; do
  if [ -n "$B" ] && [ -x "$B" ]; then
    echo "AZCI_VERSION=$("$B" --version 2>/dev/null | head -n 1)"
    echo "AZCI_SHA=$(az_sha "$B")"
    break
  fi
done
echo "SERIAL=$($SUDO cat {binary}.serial 2>/dev/null | head -n 1)"
{room}# without the folder there are no websites yet. A folder that is there and cannot be read is an error, not a server without websites
if SITES=$($AS ls -1 "$ROOM/sites" 2>/dev/null); then printf '%s\n' "$SITES" | head -n {SITES_MOST} | sed -n 's/^./SITE=&/p'
elif $SUDO test -e "$ROOM/sites"; then echo 'AZ-ERROR=sites-unread' >&2; exit 50; fi
{LIST_NAMES}for F in $(printf '%s\n' "$LISTS" | grep -E '^[A-Za-z0-9._-]+\.txt$' | head -n {MAX_LISTS}); do
  if ! ISSUED="$($AS sed -n 's/^issued //p' "$ROOM/network/$F" 2>/dev/null)"; then echo 'AZ-ERROR=lists-unread' >&2; exit 50; fi
  echo "LIST=${{F%.txt}} $(printf '%s\n' "$ISSUED" | head -n 1)"
done
"#,
        privilege = instance.privilege(),
        room = crate::remote::room_if_any(),
        functions = program_function(query_of(instance)),
        root = instance.root_word(),
        binary = instance.binary(),
        service = instance.service(),
        pidfile = match instance.mode() {
            Mode::System => "",
            Mode::User => " \"$ROOT/serve.pid\"",
        },
        // the app runner is a service of the system: a proxy that is a service of the user has none
        runner_line = match instance.mode() {
            Mode::System => format!("{runner_as}if $SUDO test -f /etc/systemd/system/{service}; then az_program AZRUN {} {service}; if $SUDO test -f {ENGINE_PATH}; then echo \"ENGINE_SHA=$(az_sha {ENGINE_PATH})\"; fi; $RAS ls -1 {home}/tools 2>/dev/null | grep -E '^[0-9a-f]{{64}}$' | head -n {MAX_TOOLS} | sed 's/^/TOOL=/'; fi\n", azrun::unit::BINARY_PATH, runner_as = crate::upgrade::runner_as(&names.user()), service = names.service(), home = names.home()),
            Mode::User => String::new(),
        },
    ))
}

/// The most packages of the app runner that are listed of one server.
const MAX_TOOLS: usize = 200;

/// A SHA-256 as the server wrote it, or `None` for anything else.
fn digest(text: &str) -> Option<String> {
    (text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then(|| text.to_string())
}

/// The program `name` in the answer of [`look_script`].
fn running_in(output: &Output, name: &str) -> Option<Running> {
    let version = pick(output, &format!("{name}_VERSION"))?;
    let sha256 = pick(output, &format!("{name}_SHA")).filter(|text| text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or_default();
    Some(Running { version, sha256, active: pick(output, &format!("{name}_ACTIVE")).is_none_or(|word| word == "active"), kept: pick(output, &format!("{name}_KEPT")) })
}

/// Reads the answer of [`look_script`]. What the server says is cut at the caps, and a word that is not what it should be is left out.
#[must_use]
pub fn parse_look(output: &Output) -> Seen {
    let triple = pick(output, "ARCH").and_then(|arch| triple_for(&arch).ok()).unwrap_or_default().to_string();
    let lists = values(&output.stdout, "LIST", 120).into_iter().take(MAX_LISTS).filter_map(|line| line.split_once(' ')).filter(|(name, _)| valid_name(name)).filter_map(|(name, serial)| Some((name.to_string(), serial.parse().ok()?))).collect();
    let sites = values(&output.stdout, "SITE", 260).into_iter().filter(|site| crate::store::valid_site_name(site)).take(SITES_MOST).map(str::to_string).collect();
    let engine = pick(output, "ENGINE_SHA").map(|text| Running { sha256: digest(&text).unwrap_or_default(), active: true, ..Running::default() });
    let tools = values(&output.stdout, "TOOL", 80).into_iter().take(MAX_TOOLS).filter_map(digest).collect();
    Seen { triple, engine, tools, azproxy: running_in(output, "AZPROXY"), azrun: running_in(output, "AZRUN"), azci: running_in(output, "AZCI"), lists, sites, serial: pick(output, "SERIAL").filter(|text| text.len() <= 20).and_then(|text| text.parse().ok()) }
}

/// The login of the proxy `record`, with its host key checked against the one that was confirmed. Nothing is confirmed here.
///
/// # Errors
///
/// A connection that does not work, a host key that is new or is not the one that was confirmed (77).
pub(crate) fn sign_in<'a>(ssh: &'a dyn SshTransport, home: &Home, record: &ProxyRecord) -> Result<Remote<'a>, Failure> {
    let (user, host) = split_login(&record.login)?;
    let remote = Remote::new(ssh, Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() });
    remote.validate()?;
    trust_host(ssh, home, host, record.ssh_port, None, &mut |_| false)?;
    Ok(remote)
}

/// Looks at the server of the proxy `name`.
///
/// # Errors
///
/// As [`sign_in`]; (2) for a proxy that this computer has no record of.
pub fn look(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Seen, Failure> {
    let record = home.record(name)?;
    let remote = sign_in(ssh, home, &record)?;
    look_at(&remote, &record.server()?)
}

/// [`look`] on a login that is there already.
///
/// # Errors
///
/// A connection that does not work.
pub fn look_at(remote: &Remote<'_>, instance: &Instance) -> Result<Seen, Failure> {
    remote.run_ok(&look_script(instance)?, SCRIPT_SECONDS, "looking at the programs").map(|output| parse_look(&output))
}

// ---- a proxy that is there already ----

/// A server to look at that this computer has no record of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// `user@host`.
    pub login: String,
    pub ssh_port: u16,
    /// A key file, or `store:NAME`.
    pub key: PathBuf,
    /// The fingerprint of the host key that the person confirmed.
    pub host_key: String,
}

impl Address {
    fn remote<'a>(&self, ssh: &'a dyn SshTransport, home: &Home) -> Result<Remote<'a>, Failure> {
        let (user, host) = split_login(&self.login)?;
        let remote = Remote::new(ssh, Target { host: host.to_string(), port: self.ssh_port, user: user.to_string(), key_path: self.key.clone(), known_hosts: home.known_hosts() });
        remote.validate()?;
        azdrive_cli::tools::perm::make_private_dir(home.dir())?;
        trust_host(ssh, home, host, self.ssh_port, Some(&self.host_key), &mut |_| false)?;
        Ok(remote)
    }
}

/// The script that looks for the proxies of a server: the services azproxy installs, of the system and of the user.
#[must_use]
pub fn find_script() -> String {
    format!(
        r#"set -u
for D in /etc/systemd/system "$HOME/.config/systemd/user"; do
  MODE=user; if [ "$D" = /etc/systemd/system ]; then MODE=system; fi
  ls -1 "$D" 2>/dev/null | sed -n -e 's/^azproxy\.service$/-/p' -e 's/^azproxy-\([a-z0-9-]*\)\.service$/\1/p' | head -n {FOUND_MOST} | sed "s/^/PROXY=$MODE /"
done
USER_UNITS="$HOME/.config/systemd/user"
for R in "$HOME/.local/share/azproxy" "$HOME/.local/share"/azproxy-*; do
  [ ! -L "$R" ] && [ -f "$R/serve.pid" ] || continue
  P=$(cat "$R/serve.pid" 2>/dev/null || true)
  case "$P" in ''|*[!0-9]*) continue ;; esac
  kill -0 "$P" 2>/dev/null || continue
  BASE=$(basename "$R")
  case "$BASE" in
    azproxy) NAME='-'; UNIT="$USER_UNITS/azproxy.service" ;;
    azproxy-*) NAME=${{BASE#azproxy-}}; UNIT="$USER_UNITS/azproxy-$NAME.service" ;;
    *) continue ;;
  esac
  case "$NAME" in -|[a-z0-9-]*) ;; *) continue ;; esac
  [ -e "$UNIT" ] && continue
  echo "PROXY=user $NAME"
done | head -n {FOUND_MOST}
for B in "$HOME/.local/bin/azci" /usr/local/bin/azci "$(command -v azci 2>/dev/null || true)"; do
  if [ -n "$B" ] && [ -x "$B" ]; then echo "AZCI=$("$B" --version 2>/dev/null | head -n 1)"; break; fi
done
"#
    )
}

/// What runs on a server that this computer may have no record of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The proxies: the instance and how it is installed.
    pub proxies: Vec<Instance>,
    /// The version of azci of the user that signs in.
    pub azci: Option<String>,
}

/// Looks for the programs of the server at `address`. Nothing on the server changes; its host key is kept.
///
/// # Errors
///
/// A connection that does not work, a host key that is not the one that was confirmed (77).
pub fn find(ssh: &dyn SshTransport, home: &Home, address: &Address) -> Result<Found, Failure> {
    let output = address.remote(ssh, home)?.run_ok(&find_script(), SCRIPT_SECONDS, "looking for azproxy")?;
    let proxies = values(&output.stdout, "PROXY", 80)
        .into_iter()
        .take(FOUND_MOST)
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(mode, name)| Some(Instance::new((name != "-").then_some(name)).ok()?.in_mode(Mode::parse(mode)?)))
        .collect();
    Ok(Found { proxies, azci: pick(&output, "AZCI") })
}

/// Whose records the proxy takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The control key of this computer.
    Mine,
    /// Another key: this computer can look, and cannot change the pages.
    Other,
    /// Nobody's yet.
    Nobody,
}

/// A proxy that was taken over from a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adopted {
    pub record: ProxyRecord,
    pub owner: Owner,
    /// The server lists the proxy holds that the control key of this computer signed: the networks it is in, with the other servers of
    /// each. A list of any other signature is a claim of the server about itself and is left out.
    pub networks: Vec<ServerList>,
}

/// The part of a script that prints the files with a server list of the network that the proxy at `$ROOT` is in, each after a line with [`LIST_MARK`] and its name. The file may hold
/// older lists behind the newest one. A folder or a file that is there and cannot be read ends the script with `AZ-ERROR=lists-unread`: it is no server without a
/// network.
fn read_lists() -> String {
    format!(
        r#"{ROOM}{LIST_NAMES}for F in $(printf '%s\n' "$LISTS" | grep -E '^[A-Za-z0-9._-]+\.txt$' | head -n {MAX_LISTS}); do
  printf '\nLISTED=%s\n' "{LIST_MARK}$F"
  if ! TEXT="$($AS head -c {MOST_KNOWN_BYTES} "$ROOM/network/$F" 2>/dev/null)"; then echo 'AZ-ERROR=lists-unread' >&2; exit 50; fi
  printf '%s\n' "$TEXT" | sed 's/^/LISTED=/'
done
"#
    )
}

/// The first lines of a script for the server of `instance`. They give the values their names, and what stands behind them is a constant text that uses the
/// names: `ROOT` is the folder of the proxy, `BIN` its program, `CONF` its settings file. No value goes into a script at another place.
fn names_of(instance: &Instance) -> String {
    format!("set -u\n{}ROOT={}\nBIN={}\nCONF={}\n", instance.privilege(), instance.root_word(), instance.binary(), instance.config_path())
}

/// Reads what a record needs, behind [`names_of`]. [`read_lists`] comes after it.
static ADOPT: &str = r#"if ! $SUDO test -x "$BIN" || ! $SUDO test -f "$CONF" || ! $SUDO test -d "$ROOT"; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi
# keygen makes a key where there is none, and nothing is made here
if ! $SUDO test -f "$ROOT/bridge.key" || ! $SUDO test -f "$ROOT/link.key"; then echo 'AZ-ERROR=no-key' >&2; exit 45; fi
echo "VERSION=$("$BIN" version | head -n 1)"
for K in bind port https-bind redirect-port; do echo "$K=$($SUDO sed -n "s/^$K //p" "$CONF" | head -n 1)"; done
$AS "$BIN" keygen --root "$ROOT" | grep -E '^(BRIDGE_PUBLIC|LINK_ID)='
$AS cat "$ROOT/control/owner.pub" 2>/dev/null | tr '\n' ' ' | sed 's/^/OWNER=/'
echo
"#;

/// The script that reads what a record needs: the settings, the public key of the proxy, the key it takes records from, its lists.
#[must_use]
pub fn adopt_script(instance: &Instance) -> String {
    [names_of(instance).as_str(), ADOPT, &read_lists()].concat()
}

/// The networks in the answer of [`adopt_script`] and [`list_script`], each with the text of its file as the server has it.
fn texts_in(output: &Output) -> Vec<(String, String)> {
    let mut texts: Vec<(String, String)> = Vec::new();
    for line in values(&output.stdout, "LISTED", LIST_LINE_MAX) {
        if let Some(name) = line.strip_prefix(LIST_MARK) {
            texts.push((name.strip_suffix(".txt").unwrap_or(name).to_string(), String::new()));
        } else if let Some((_, text)) = texts.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    texts.truncate(MAX_LISTS);
    texts
}

/// The parts of [`list_script`] before and behind the lists.
static HAS_A_PROXY: &str = r#"if ! $SUDO test -d "$ROOT"; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi
"#;
static ALL_READ: &str = r"printf '\nLIST_READ=yes\n'
";

/// The script that reads which server lists a server holds.
#[must_use]
pub fn list_script(instance: &Instance) -> String {
    [names_of(instance).as_str(), HAS_A_PROXY, &read_lists(), ALL_READ].concat()
}

/// What a server says about the network that a command asks it for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holding {
    NoList,
    /// A whole list that the control key of this computer did not sign. Example: the owner lost his key and gave the servers a new one.
    OfAnotherKey,
    /// A file that is no list. The server was in this network, and does not say who else is.
    Damaged,
    List(Box<Known>),
    /// It is in this other network of the owner.
    Elsewhere(String),
}

/// Asks the server `name` for its list of `network`, and checks it with `owner`, the key of this computer.
///
/// # Errors
///
/// A server that this computer does not know (2) or that does not answer, and one where no azproxy is.
pub fn read_list(ssh: &dyn SshTransport, home: &Home, name: &str, network: &str, owner: &VerifyKeys) -> Result<Holding, Failure> {
    let record = home.record(name)?;
    let texts = lists_of(ssh, home, &record)?;
    let text = texts.iter().find(|(of, _)| of == network).map(|(_, text)| text.as_str());
    let known: Vec<Known> = known_in(&texts, owner);
    let names_it = |known: &&Known| known.list().server(&record.link).is_some();
    let elsewhere = known.iter().find(|known| known.list().network != network && names_it(known)).map(|known| known.list().network.clone());
    Ok(match (known.into_iter().find(|known| known.list().network == network), elsewhere) {
        (Some(known), _) => Holding::List(Box::new(known)),
        (None, Some(other)) => Holding::Elsewhere(other),
        (None, None) => match text {
            None => Holding::NoList,
            Some(text) => match judge(None, text, NetworkKind::Proxy, network, owner) {
                Err(Refused::NotSigned | Refused::OtherSuite) if is_whole(text) => Holding::OfAnotherKey,
                Err(Refused::NotSigned | Refused::OtherSuite) => Holding::Damaged,
                Ok(_) | Err(Refused::Malformed(_) | Refused::OtherOrigin | Refused::OtherKind(_) | Refused::OtherNetwork(_) | Refused::NoNetwork | Refused::Older { .. } | Refused::NotMade(_)) => Holding::Damaged,
            },
        },
    })
}

/// Whether the last line of `text` is a signature of the full length. One that was cut off in its signature, the longest line of a list, is damaged and not signed by
/// another key.
fn is_whole(text: &str) -> bool {
    let length = azul_crypto::sig::sigset_len(azlin_mesh::SUITE).unwrap_or(0);
    text.lines().last().and_then(|line| line.strip_prefix("sig ")).is_some_and(|digits| digits.len() == 2 * length && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// The files with a server list on the server of `record`, each with the name of its network.
fn lists_of(ssh: &dyn SshTransport, home: &Home, record: &ProxyRecord) -> Result<Vec<(String, String)>, Failure> {
    let output = sign_in(ssh, home, record)?.run_ok(&list_script(&record.server()?), SCRIPT_SECONDS, "reading the server list")?;
    if pick(&output, "LIST_READ").is_none() {
        return Err(Failure::new(exit::FAILED, "list-raw", "its answer was cut short"));
    }
    Ok(texts_in(&output))
}

/// The network of a server, by the signed list that it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    NoNetwork,
    In(String),
    /// It holds a list that is damaged, or that the control key of this computer did not sign.
    NotReadable,
}

/// Which network the server `name` is in, by its own files: another computer of the owner may have put it into one that this computer does not know.
///
/// # Errors
///
/// As [`read_list`], and the failure of the control key. A computer without one gets [`Named::NoNetwork`]: it has signed no list, and `install` refuses a server
/// that takes its records from another key.
pub fn network_on(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Named, Failure> {
    let keys = match home.control_keys(false) {
        Ok(held) => held.keys,
        Err(failure) if failure.code == crate::keychain::NO_CONTROL_KEY => return Ok(Named::NoNetwork),
        Err(failure) => return Err(failure),
    };
    let record = home.record(name)?;
    let texts = lists_of(ssh, home, &record)?;
    if texts.is_empty() {
        return Ok(Named::NoNetwork);
    }
    let known = known_in(&texts, &keys.verify_keys());
    let names_it = |member: &serverlist::Member| member.name == name || member.link == record.link;
    let found = known.iter().filter_map(|known| ServerList::of(known.list()).ok()).find(|list| list.members.iter().any(names_it));
    Ok(match found {
        Some(list) => Named::In(list.network),
        None if known.len() == texts.len() => Named::NoNetwork,
        None => Named::NotReadable,
    })
}

/// The lists in the answer of a server that `owner` signed. A list says who is in a network and gets its pages, its records in
/// DNS and its token: the word of a server about itself is worth nothing. One that is no list is left out, and the ones beside it stay.
fn known_in(texts: &[(String, String)], owner: &VerifyKeys) -> Vec<Known> {
    let read = |(name, text): &(String, String)| match judge(None, text, NetworkKind::Proxy, name, owner) {
        Ok(taken) => ServerList::of(taken.held.list()).is_ok().then_some(taken.held),
        // drop: a list of another kind or network, or one that the owner did not sign, is none of this network
        Err(Refused::Malformed(_) | Refused::NotSigned | Refused::OtherOrigin | Refused::OtherKind(_) | Refused::OtherNetwork(_) | Refused::NoNetwork | Refused::Older { .. } | Refused::OtherSuite | Refused::NotMade(_)) => None,
    };
    texts.iter().filter_map(read).collect()
}

/// Makes a new key for the links, behind [`names_of`].
static NEW_LINK_KEY: &str = r#"set -e
if ! $SUDO test -x "$BIN" || ! $SUDO test -d "$ROOT"; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi
$AS "$BIN" keygen --root "$ROOT" --new-link-key | grep -E '^LINK_ID='
"#;

/// Makes a new key for the links of the server `name` on it, and keeps its id in the record. A server that was taken out of a network comes back with a new one:
/// the list names the old id as removed for ever.
///
/// # Errors
///
/// A server that this computer does not know (2) or that does not answer, one where no azproxy is, the disk (74).
pub fn renew_link_key(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<LinkId, Failure> {
    let record = home.record(name)?;
    let script = [names_of(&record.server()?).as_str(), NEW_LINK_KEY].concat();
    let output = sign_in(ssh, home, &record)?.run_ok(&script, SCRIPT_SECONDS, "making a new key for the links")?;
    let link = pick_key(&output, "LINK_ID").and_then(|text| LinkId::parse(&text)).ok_or_else(|| Failure::new(exit::FAILED, "no-key", "the server did not say the id of its new key"))?;
    home.save_record(&ProxyRecord { link, ..record })?;
    Ok(link)
}

/// Makes the record of a proxy that is on a server already: it is not installed again, and nothing on the server changes. The
/// proxy is called as the lists that this computer signed call it, else `name`, else as an install would call it.
///
/// # Errors
///
/// A connection that does not work, a server without that proxy (1, `not-installed`), a name another proxy has here (2,
/// `name-taken`), a proxy that this computer reaches at another address already (2, `other-address`: a server only says which key it
/// has, so its word moves no record), the disk (74).
pub fn adopt(ssh: &dyn SshTransport, home: &Home, address: &Address, instance: &Instance, name: Option<&str>) -> Result<Adopted, Failure> {
    let remote = address.remote(ssh, home)?;
    let output = remote.run_ok(&adopt_script(instance), SCRIPT_SECONDS, "reading the proxy")?;
    let bridge_public = pick_key(&output, "BRIDGE_PUBLIC").and_then(|text| azlin_sdt::keys::public_from_text(&text).ok()).ok_or_else(|| Failure::new(exit::FAILED, "no-key", "the server did not say the public key of the proxy"))?;
    let link = pick_key(&output, "LINK_ID").and_then(|text| azlin_mesh::Id::parse(&text)).ok_or_else(|| Failure::new(exit::FAILED, "no-key", "the server did not say the id of its key for the other servers"))?;
    let mine = home.control_keys(false).ok().map(|held| held.keys.verify_keys());
    let texts = texts_in(&output);
    let networks: Vec<ServerList> = mine.iter().flat_map(|owner| known_in(&texts, owner)).filter_map(|known| ServerList::of(known.list()).ok()).collect();
    let id = crate::records::fingerprint(&bridge_public);
    let listed = networks.iter().find_map(|list| list.member(&id)).map(|member| member.name.clone());
    let host = split_login(&address.login)?.1;
    let name = listed.or_else(|| name.map(str::to_string)).unwrap_or_else(|| default_name(host, instance));
    if !valid_name(&name) {
        return Err(Failure::usage(format!("{name:?} cannot name a proxy: {NAME_RULE}")));
    }
    let same_proxy = home.names().iter().filter_map(|name| home.record(name).ok()).find(|record| record.bridge_public == bridge_public);
    if let Some(there) = same_proxy.filter(|there| (there.login.as_str(), there.ssh_port) != (address.login.as_str(), address.ssh_port)) {
        return Err(Failure::new(exit::REFUSED, "other-address", format!("{} says that it is the proxy {}, which this computer reaches at {}: remove that one first if the server moved", address.login, there.name, there.login)));
    }
    let known = home.record(&name).ok();
    if known.as_ref().is_some_and(|known| known.bridge_public != bridge_public) {
        return Err(Failure::new(exit::REFUSED, "name-taken", format!("the name {name:?} is another proxy on this computer")));
    }
    let number = |key: &str| pick(&output, key).and_then(|text| text.parse::<u16>().ok()).filter(|port| *port != 0);
    let https = pick(&output, "https-bind").is_some_and(|text| !text.is_empty());
    let record = ProxyRecord {
        name,
        login: address.login.clone(),
        ssh_port: address.ssh_port,
        key: address.key.clone(),
        bind: pick(&output, "bind").filter(|text| azlin_sdt::proxy::valid_bind(text)).unwrap_or_else(|| crate::config::DEFAULT_BIND.to_string()),
        port: number("port").unwrap_or(crate::config::DEFAULT_PORT),
        bridge_public,
        link,
        version: pick(&output, "VERSION").unwrap_or_default(),
        object: known.as_ref().and_then(|known| known.object.clone()),
        drive: known.as_ref().and_then(|known| known.drive.clone()),
        publisher: known.as_ref().and_then(|known| known.publisher),
        instance: instance.name().map(str::to_string),
        peer_port: number("redirect-port").filter(|port| https && *port != 80),
        mode: instance.mode(),
    };
    home.save_record(&record)?;
    let trusted = values(&output.stdout, "OWNER", 32 * 1024).into_iter().next().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    let mine = mine.map(|keys| crate::records::public_text(&keys));
    let same = |left: &str, right: &str| left.split_whitespace().eq(right.split_whitespace());
    let owner = match (trusted, mine) {
        (None, _) => Owner::Nobody,
        (Some(theirs), Some(mine)) if same(&theirs, &mine) => Owner::Mine,
        (Some(_), _) => Owner::Other,
    };
    Ok(Adopted { record, owner, networks })
}

/// Puts the servers of `list` that this computer has records of into the network of that name. The network is made when there is none;
/// one that is there and cannot be read is a failure and never taken for one that is not there. `list` is one of [`Adopted::networks`]:
/// this computer signed it. When this computer holds a newer list of the network, that one counts: a server that was away knows
/// nothing of a member that was taken out since.
///
/// # Errors
///
/// A damaged record of the network (78), more members than a network has (2), the disk (74).
pub fn join(home: &Home, list: &ServerList) -> Result<Network, Failure> {
    let _turn = home.turn(&list.network)?;
    let _is_new = home.make_network(&Network::new(&list.network).map_err(|error| proxy_failure(&error))?)?;
    // One that was founded again elsewhere has a list of its own, and the next command that changes it says so ([`serverlist::catch_up`]).
    let mine = serverlist::saved(home, &list.network)?.list().filter(|mine| mine.origin != list.origin || mine.serial >= list.serial);
    let (network, ()) = home.change_network(&list.network, |network| {
        for member in &mine.as_ref().unwrap_or(list).members {
            if home.record(&member.name).is_ok_and(|record| crate::records::fingerprint(&record.bridge_public) == member.id) {
                network.add(&member.name).map_err(|error| proxy_failure(&error))?;
            }
        }
        Ok(())
    })?;
    Ok(network)
}

/// Takes the proxy `name` out of the care of this computer: it leaves its networks, so that no page, no record in DNS and no token
/// goes to it any more, the servers that stay get the list without it, and its record is put away (`removed-proxies`). The server is
/// not asked and nothing on it changes; the ones that stay are asked for their lists first. Gives the servers that did not get the new list.
///
/// # Errors
///
/// (2) for a proxy that this computer does not know, (78) for a damaged record or network, the disk (74).
pub fn leave(ssh: &dyn SshTransport, home: &Home, name: &str, now: u64) -> Result<Vec<String>, Failure> {
    let record = home.record(name)?;
    let mut missed = Vec::new();
    for network in networks_of(home, name)? {
        let caught = serverlist::catch_up(ssh, home, &network, About::Without(name), &mut std::io::sink(), &mut std::io::sink())?;
        // whatever stops the rest, the next list that is signed goes without it
        serverlist::will_leave(ssh, home, &network, &[name])?;
        let (members, _) = home.change_network(&network, |members| members.remove(name).map_err(|error| proxy_failure(&error)))?;
        // the servers that stay, the ones without a login here too; a list that was never signed is known to no server
        let stay: Vec<String> = serverlist::members(home, &network).into_iter().filter(|server| server != name).collect();
        if !stay.is_empty() && (serverlist::saved(home, &network)? != Saved::Nothing || matches!(caught.found, serverlist::Found::Nobody(_))) {
            // without the key of the network nothing is signed, and no other key is made in its place
            if home.control_keys(false).is_err() {
                missed.extend(stay);
                continue;
            }
            match serverlist::publish_quietly(ssh, home, &members, caught, &[name]) {
                Ok(done) => missed.extend(done.failed.into_iter().map(|(server, _)| server)),
                Err(_) => missed.extend(stay),
            }
        }
    }
    remove(ssh, home, name, How::Forget, None, now)?;
    let (_, host) = split_login(&record.login)?;
    forget_host(home, host, record.ssh_port)?;
    missed.sort();
    missed.dedup();
    Ok(missed)
}

/// Lets go of the confirmed host key of `host:port`, when no proxy of this computer is there any more: a server that is set up again
/// shows a new key, and it is confirmed like any other.
///
/// # Errors
///
/// The disk.
pub fn forget_host(home: &Home, host: &str, port: u16) -> Result<(), Failure> {
    let still = home.names().iter().filter_map(|name| home.record(name).ok()).any(|record| record.ssh_port == port && record.login.split_once('@').is_some_and(|(_, at)| at == host));
    if still {
        return Ok(());
    }
    unpin(&home.known_hosts(), host, port).map_err(|words| crate::remote::failure_of(&words))
}

/// The folder of a proxy home that a person picked: the folder itself, or the `home` in it.
#[must_use]
pub fn home_in(folder: &Path) -> Option<PathBuf> {
    [folder.to_path_buf(), folder.join("home")].into_iter().find(|dir| dir.join("proxies").is_dir())
}

#[cfg(test)]
#[path = "fleet_test.rs"]
mod tests;
