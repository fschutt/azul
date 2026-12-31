//! Taking azproxy away from a server: [`look`] says what is there, [`remove`] takes it away.
//!
//! The person sees a list of everything that goes and agrees to it first. What nobody can make again (websites, uploads, databases in a file, the apps' own keys, visitors) is put into
//! one folder on the server that only root reads ([`crate::takeaway`]); everything else that an install and its updates put there goes: the services,
//! the programs, the settings, the users, the folders with the keys of the server. When the saving fails (the disk is full, for example), the
//! services start again and every file stays. The state folders are renamed before they are deleted, so a removal that was cut off is told from a server that runs, and the same command
//! goes on with it.

use std::path::PathBuf;

use azdrive_cli::tools::exit::{self, Failure};
use azrun::unit::Names;
use azworkspace_core::ssh::{HostKey, Output, SshTransport, Target};

use crate::{
    alert::STOP,
    app_install::ENGINE_PATH,
    home::{split_login, Home, ProxyRecord},
    machines::check_not_in_network,
    remote::{link_guard, pick, script_failure, Remote, SCRIPT_SECONDS},
    takeaway::{plain, Listing, SiteHas, Standing},
    unit::{Instance, Mode},
};

/// How far [`remove`] goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Only the list of this computer: the machine is gone, or keeps running as it is.
    Forget,
    /// Everything of azproxy goes from the server, and what nobody can make again is kept there in one folder.
    TakeAway,
}

/// How long the removal may take: uploads that lie on another disk are copied.
const REMOVE_SECONDS: u64 = 4 * 3600;

/// Where the server keeps it.
fn kept_folder(instance: &Instance) -> &'static str {
    match instance.mode() {
        Mode::System => "/var/backups/azproxy",
        Mode::User => "$HOME/azproxy-kept",
    }
}

/// The app runner beside an instance: a service of the system.
fn runner_of(instance: &Instance) -> Result<Option<Names>, Failure> {
    match instance.mode() {
        Mode::System => Names::new(instance.name()).map(Some).map_err(Failure::usage),
        Mode::User => Ok(None),
    }
}

/// A thing that an install or an update put on the server. The words are the ones of the scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Service,
    Runner,
    Watch,
    Settings,
    Folder,
    RunnerFolder,
    User,
    RunnerUser,
    Program,
    RunnerProgram,
}

impl Part {
    const ALL: [Part; 10] = [Part::Service, Part::Runner, Part::Watch, Part::Settings, Part::Folder, Part::RunnerFolder, Part::User, Part::RunnerUser, Part::Program, Part::RunnerProgram];

    const fn word(self) -> &'static str {
        match self {
            Part::Service => "unit",
            Part::Runner => "runner-unit",
            Part::Watch => "watch-unit",
            Part::Settings => "settings",
            Part::Folder => "folder",
            Part::RunnerFolder => "runner-folder",
            Part::User => "user",
            Part::RunnerUser => "runner-user",
            Part::Program => "program",
            Part::RunnerProgram => "runner-program",
        }
    }

    /// What it is, with its place on the server.
    fn named(self, instance: &Instance) -> String {
        let names = Names::new(instance.name()).unwrap_or_default();
        let shown = |path: String| path.replace("$HOME", "~");
        match self {
            Part::Service => format!("the service {}", instance.service()),
            Part::Runner => format!("the service {}", names.service()),
            Part::Watch => format!("the service {}", instance.watch_service()),
            Part::Settings => format!("the settings {}", shown(instance.config_path())),
            Part::Folder => format!("the folder {} with the keys of the server", shown(instance.root())),
            Part::RunnerFolder => format!("the folder {} of the apps", names.home()),
            Part::User => format!("the user {}", instance.user()),
            Part::RunnerUser => format!("the user {}", names.user()),
            Part::Program => format!("the program {}", shown(instance.binary())),
            Part::RunnerProgram => format!("the program {} with its engine", azrun::unit::BINARY_PATH),
        }
    }
}

/// The parts that the lines `WORD=...` of an answer name. A word that this program does not know is one too, as it stands.
fn parts(output: &str, word: &str, instance: &Instance) -> Vec<String> {
    let words = output.lines().filter_map(|line| line.trim().strip_prefix(word)?.strip_prefix('='));
    words.map(|word| Part::ALL.into_iter().find(|part| part.word() == word).map_or_else(|| plain(word), |part| part.named(instance))).collect()
}

/// The lines that both scripts begin with: the rights, and the places. Every path is made of checked names, and none is a link.
fn head(instance: &Instance) -> Result<String, Failure> {
    let runner = runner_of(instance)?;
    let sudo = match instance.mode() {
        Mode::System => "if [ -n \"$SUDO\" ] && ! sudo -n true 2>/dev/null; then echo 'AZ-ERROR=no-sudo' >&2; exit 41; fi\n",
        Mode::User => "",
    };
    let of = |value: fn(&Names) -> String| runner.as_ref().map(value).unwrap_or_default();
    Ok(format!(
        "set -u\n{privilege}{sudo}ROOT=\"{root}\"; RHOME=\"{home}\"; BIN=\"{binary}\"; RBIN=\"{runner_binary}\"; ENGINE_DIR=\"{engine}\"\n\
         SERVICE={service}; RUNNER=\"{runner_service}\"; USER_NAME={user}; RUSER=\"{runner_user}\"; CONFIG=\"{config}\"; CONFIG_DIR=\"{config_dir}\"\n\
         UNIT=\"{unit}\"; UNIT_DIR=$(dirname \"$UNIT\"); RUNIT=\"\"; if [ -n \"$RUNNER\" ]; then RUNIT=\"$UNIT_DIR/$RUNNER\"; fi\n\
         ctl() {{ {systemctl} \"$@\"; }}\n\
         is_there() {{ $SUDO test -e \"$1\" || $SUDO test -L \"$1\"; }}\n\
         WATCH={watch}; WUNIT=\"$UNIT_DIR/$WATCH\"\n\
         {guard}\
         {HOLDS}{left}",
        privilege = instance.privilege(),
        root = instance.root(),
        home = of(Names::home),
        binary = instance.binary(),
        runner_binary = if runner.is_some() { azrun::unit::BINARY_PATH } else { "" },
        engine = if runner.is_some() { ENGINE_PATH.rsplit_once('/').map_or("", |(dir, _)| dir) } else { "" },
        service = instance.service(),
        watch = instance.watch_service(),
        runner_service = of(Names::service),
        user = instance.user(),
        runner_user = of(Names::user),
        config = instance.config_path(),
        config_dir = instance.config_dir(),
        unit = instance.unit_path(),
        systemctl = instance.systemctl(),
        guard = link_guard(if runner.is_some() { "\"$ROOT\" \"$RHOME\"" } else { "\"$ROOT\"" }),
        left = PARTS,
    ))
}

/// The shell function that names, with the word `$1`, every part that is on the server. The programs count when no other instance uses them: the
/// line of a program that stays for another one is `SHARED=...`.
static PARTS: &str = r#"others() { for F in "$UNIT_DIR"/$1*.service; do [ -e "$F" ] || continue; [ "$F" = "$2" ] || { echo yes; return; }; done; }
parts() {
  if is_there "$UNIT"; then echo "$1=unit"; fi
  if [ -n "$RUNIT" ] && is_there "$RUNIT"; then echo "$1=runner-unit"; fi
  if is_there "$WUNIT"; then echo "$1=watch-unit"; fi
  if is_there "$CONFIG"; then echo "$1=settings"; fi
  if holds "$ROOT" || is_there "$ROOT.going"; then echo "$1=folder"; fi
  if [ -n "$RHOME" ] && { holds "$RHOME" || is_there "$RHOME.going"; }; then echo "$1=runner-folder"; fi
  if [ -n "$RUNNER" ] && id "$USER_NAME" >/dev/null 2>&1; then echo "$1=user"; fi
  if [ -n "$RUSER" ] && id "$RUSER" >/dev/null 2>&1; then echo "$1=runner-user"; fi
  if is_there "$BIN"; then if [ -n "$(others azproxy "$UNIT")" ]; then echo 'SHARED=program'; else echo "$1=program"; fi; fi
  if [ -n "$RBIN" ] && { is_there "$RBIN" || is_there "$ENGINE_DIR"; }; then if [ -n "$(others azrun "$RUNIT")" ]; then echo 'SHARED=runner-program'; else echo "$1=runner-program"; fi; fi
}
"#;

/// Whether the folder `$1` still holds something: a disk that is mounted there stays as an empty folder.
static HOLDS: &str = r#"holds() { is_there "$1" && ! { mountpoint -q "$1" 2>/dev/null && [ -z "$($SUDO ls -A -- "$1")" ]; }; }
"#;

/// The flags of `azproxy keep` for the folders that are there.
static KEEP: &str = r#"keep() {
  if [ -n "$RHOME" ] && $SUDO test -d "$RHOME"; then $SUDO "$BIN" keep --root "$ROOT" --runner-home "$RHOME" "$@" </dev/null; else $SUDO "$BIN" keep --root "$ROOT" "$@" </dev/null; fi
}
data() { holds "$ROOT" || { [ -n "$RHOME" ] && holds "$RHOME"; }; }
if data && ! "$BIN" version >/dev/null 2>&1; then echo 'AZ-ERROR=no-program' >&2; exit 44; fi
if data && ! keep >/dev/null 2>&1; then keep >/dev/null; echo 'AZ-ERROR=keep' >&2; exit 43; fi
"#;

/// The script that lists what the server has. It only reads.
///
/// # Errors
///
/// A usage failure (64) for an instance that is none.
pub fn look_script(instance: &Instance) -> Result<String, Failure> {
    Ok(format!("{}{KEEP}parts HAS\nif data; then echo DATA=yes; keep; fi\nif is_there \"{to}\"; then echo \"KEPT_BEFORE={to}\"; fi\necho 'LOOKED=yes'\n", head(instance)?, to = kept_folder(instance)))
}

/// The script that takes azproxy away. It says `KEPT=PATH`, and `STAYS=` for each part that is still there when it looks at the end.
///
/// # Errors
///
/// As [`look_script`].
pub fn remove_script(instance: &Instance) -> Result<String, Failure> {
    let pid_again_user = format!(
        "  if [ -n \"$PID_RAN\" ] && is_there \"$BIN\" && is_there \"$CONFIG\" && is_there \"$ROOT\"; then\n\
           ( umask 077; ulimit -n {open_files} 2>/dev/null || true; unset INVOCATION_ID SYSTEMD_EXEC_PID WATCHDOG_PID; if command -v setsid >/dev/null 2>&1; then setsid \"$BIN\" serve --config \"$CONFIG\" --root \"$ROOT\" </dev/null >>\"$ROOT/serve.log\" 2>&1 & else nohup \"$BIN\" serve --config \"$CONFIG\" --root \"$ROOT\" </dev/null >>\"$ROOT/serve.log\" 2>&1 & fi; echo $! > \"$PID_FILE\" )\n\
         fi\n",
        open_files = crate::limits::UNIT_OPEN_FILES
    );
    let (pid_init, pid_again, pid_stop) = match instance.mode() {
        Mode::System => ("", "", ""),
        Mode::User => (
            "PID_RAN=''; PID_FILE=\"$ROOT/serve.pid\"\n\
             if [ -f \"$PID_FILE\" ]; then\n\
               PF=$(cat \"$PID_FILE\" 2>/dev/null || true)\n\
               case \"$PF\" in ''|*[!0-9]*) ;; *) if kill -0 \"$PF\" 2>/dev/null; then PID_RAN=1; fi ;; esac\n\
             fi\n",
            pid_again_user.as_str(),
            "if [ -f \"$PID_FILE\" ]; then\n\
               PF=$(cat \"$PID_FILE\" 2>/dev/null || true)\n\
               case \"$PF\" in\n\
                 ''|*[!0-9]*) rm -f -- \"$PID_FILE\" ;;\n\
                 *)\n\
                   if kill -0 \"$PF\" 2>/dev/null; then\n\
                     kill -TERM \"$PF\" 2>/dev/null || true\n\
                     for _ in $(seq 1 15); do kill -0 \"$PF\" 2>/dev/null || break; sleep 1; done\n\
                     if kill -0 \"$PF\" 2>/dev/null; then kill -KILL \"$PF\" 2>/dev/null || true; sleep 1; fi\n\
                     if kill -0 \"$PF\" 2>/dev/null; then again; echo 'AZ-ERROR=stop' >&2; exit 42; fi\n\
                   fi\n\
                   rm -f -- \"$PID_FILE\"\n\
                   ;;\n\
               esac\n\
             fi\n",
        ),
    };
    Ok(format!(
        r#"{head}trap '' PIPE
{KEEP}RAN=''; ENABLED=''
{pid_init}for S in $SERVICE $RUNNER $WATCH; do
  if ctl is-enabled "$S" >/dev/null 2>&1; then ENABLED="$ENABLED $S"; fi
  case "$(ctl is-active "$S" 2>/dev/null)" in active|activating|reloading) RAN="$RAN $S";; esac
done
again() {{
  for S in $ENABLED; do ctl enable "$S" >/dev/null 2>&1; done
  for S in $RAN; do ctl start "$S" >/dev/null 2>&1; done
{pid_again}}}
# a connection that ends here leaves the server as it was
trap 'again; exit 45' HUP INT TERM
# The watch is told first that it ends: it takes the decoy files away that it put into the folders of keys, and tells the owner. systemd starts it
# again a second later, so it is stopped right behind that; `disable`, which may take longer, comes before. What failed here, the loop below does again.
if is_there "$WUNIT"; then
  ctl disable "$WATCH" >/dev/null 2>&1 || true # drop: the loop below says it
  # drop: a watch that does not run says no goodbye
  $AS "$BIN" alert {STOP} --root "$ROOT" </dev/null >/dev/null 2>&1 || true
  ctl stop "$WATCH" >/dev/null 2>&1 || true # drop: the loop below says it
fi
for S in $WATCH $SERVICE $RUNNER; do
  case "$S" in "$SERVICE") FILE="$UNIT";; "$RUNNER") FILE="$RUNIT";; *) FILE="$WUNIT";; esac
  # without its file it is no service of this server, unless it still runs
  if ! is_there "$FILE"; then case "$(ctl is-active "$S" 2>/dev/null)" in ''|inactive|failed|unknown) continue;; esac; fi
  if ! ctl disable --now "$S" >/dev/null 2>&1; then again; echo 'AZ-ERROR=stop' >&2; exit 42; fi
done
{pid_stop}KEPT=''
if data; then
  if SAID=$(keep --to "{to}"); then
    KEPT=$(printf '%s\n' "$SAID" | sed -n 's/^KEPT=//p' | head -n 1)
    case "$SAID" in *KEPT=*) ;; *) again; echo 'AZ-ERROR=keep' >&2; exit 43;; esac
  else
    again; echo 'AZ-ERROR=keep' >&2; exit 43
  fi
fi
if ! echo "KEPT=$KEPT"; then again; exit 45; fi
# All of it is saved: from here on the way leads forward only, also when the connection ends.
trap '' HUP INT TERM
away() {{
  case "$1" in /var/lib/azproxy|/var/lib/azproxy-[a-z]*|/var/lib/azrun|/var/lib/azrun-[a-z]*|"$HOME"/.local/share/azproxy|"$HOME"/.local/share/azproxy-[a-z]*) ;; *) return 0;; esac
  if is_there "$1.going"; then $SUDO rm -rf -- "$1.going"; fi
  # a disk of its own cannot be renamed: it is emptied where it is
  if mountpoint -q "$1" 2>/dev/null; then $SUDO find "$1" -xdev -mindepth 1 -delete; return 0; fi
  if ! is_there "$1.going" && $SUDO test -d "$1" && $SUDO mv -- "$1" "$1.going"; then $SUDO rm -rf -- "$1.going"; fi
}}
away "$ROOT"
if [ -n "$RHOME" ]; then away "$RHOME"; fi
# With a folder that would not go, the users stay who own it, and the program that can save it again.
if holds "$ROOT" || is_there "$ROOT.going" || {{ [ -n "$RHOME" ] && {{ holds "$RHOME" || is_there "$RHOME.going"; }}; }}; then parts STAYS; echo 'GONE=yes'; exit 0; fi
$SUDO rm -f -- "$UNIT" "$UNIT.prev" "$CONFIG"
$SUDO rmdir -- "$CONFIG_DIR" >/dev/null 2>&1
if [ -n "$RUNIT" ]; then
  $SUDO rm -f -- "$RUNIT" "$RUNIT.prev" "$UNIT.d/azrun.conf" "{share}"
  $SUDO rmdir -- "$UNIT.d" >/dev/null 2>&1
fi
$SUDO rm -f -- "$WUNIT" "$WUNIT.prev"
ctl daemon-reload >/dev/null 2>&1
for S in $SERVICE $RUNNER $WATCH; do ctl reset-failed "$S" >/dev/null 2>&1; done
if [ -z "$(others azproxy "$UNIT")" ]; then $SUDO rm -f -- "$BIN" "$BIN.prev" "$BIN.serial" "$BIN.new"; fi
if [ -n "$RBIN" ] && [ -z "$(others azrun "$RUNIT")" ]; then
  $SUDO rm -f -- "$RBIN" "$RBIN.prev" "$RBIN.new"
  $SUDO rm -rf -- /usr/local/lib/azrun
fi
if [ -n "$RUNNER" ]; then
  for U in "$USER_NAME" "$RUSER"; do
    if id "$U" >/dev/null 2>&1; then $SUDO userdel "$U" >/dev/null 2>&1; fi
    if getent group "$U" >/dev/null 2>&1; then $SUDO groupdel "$U" >/dev/null 2>&1; fi
  done
fi
# what an install or an update that was cut off left there
find /tmp -maxdepth 1 -type d -name 'azlin-stage.*' -user "$(id -un)" -exec rm -rf -- {{}} + 2>/dev/null
# the users of these files are gone: they are for root alone, as the folder around them has been from the start
if [ -n "$KEPT" ] && [ -n "$RUNNER" ]; then $SUDO chown -R -P 0:0 "$KEPT" && $SUDO chmod -R u=rwX,go= "$KEPT"; fi
parts STAYS
echo 'GONE=yes'
"#,
        head = head(instance)?,
        to = kept_folder(instance),
        share = runner_of(instance)?.map(|names| names.share_file()).unwrap_or_default(),
    ))
}

/// What is on a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub login: String,
    /// The services, folders, users and programs of azproxy that are there, in words. All of them go.
    pub goes: Vec<String>,
    /// The programs that stay, since another azproxy of this server uses them.
    pub shared: Vec<String>,
    /// The websites with what is kept of each.
    pub sites: Listing,
    /// Where it is kept.
    pub to: String,
    /// Whether that folder holds something of an earlier removal.
    pub kept_before: bool,
    mode: Mode,
}

impl Found {
    /// Whether the server has no part of azproxy: no service, no program, no folder.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.goes.is_empty()
    }

    /// Whether this list names everything that is in `now`. A website that somebody deployed after the person agreed makes it false. The sizes are not compared: a website that runs writes files.
    fn covers(&self, now: &Found) -> bool {
        self.login == now.login && self.goes == now.goes && self.shared == now.shared && self.sites.sites.iter().map(SiteHas::names).eq(now.sites.sites.iter().map(SiteHas::names))
    }

    fn before_text(&self) -> String {
        if self.kept_before { format!("What an earlier removal kept is still in {}\n", self.to) } else { String::new() }
    }

    /// The websites that visitors are shown now.
    #[must_use]
    pub fn online(&self) -> Vec<&str> {
        self.sites.sites.iter().filter(|site| site.standing == Standing::Here).map(|site| site.host.as_str()).collect()
    }

    /// The list, for a person who is asked next.
    #[must_use]
    pub fn to_text(&self) -> String {
        if self.is_empty() {
            return format!("{} has nothing of azproxy\n{}", self.login, self.before_text());
        }
        let online = self.online();
        let mut text = String::new();
        if !online.is_empty() {
            text.push_str(&format!("These websites are no longer answered by {}: {}\n", self.login, online.join(", ")));
        }
        text.push_str(&format!("For good goes from {}:\n", self.login));
        for part in &self.goes {
            text.push_str(&format!("  {part}\n"));
        }
        for site in &self.sites.sites {
            if site.certificate {
                text.push_str(&format!("  {}: the certificate with its private key\n", site.label()));
            }
            if !site.passwords.is_empty() {
                text.push_str(&format!("  {}: the passwords {}\n", site.label(), site.passwords.iter().map(|name| plain(name)).collect::<Vec<_>>().join(", ")));
            }
        }
        if !online.is_empty() {
            text.push_str("  the visitor numbers, the logs, the previews and the older versions of the websites\n");
        }
        if !self.sites.has_nothing() {
            text.push_str(&format!("Kept there in {}{}:\n", self.to, match self.mode { Mode::System => ", for root alone", Mode::User => "" }));
            for site in &self.sites.sites {
                text.push_str(&format!("  {}: {}\n", site.label(), site.kept_text()));
            }
        }
        for part in &self.shared {
            text.push_str(&format!("{part} stays: another azproxy of this server uses it\n"));
        }
        text.push_str(&self.before_text());
        text.push_str("The log of the system keeps what the services wrote.\n");
        text
    }

    /// What it has of each website, for the ones that a move leaves in the folder of the network before.
    #[must_use]
    pub fn kept_sites(&self) -> &[SiteHas] {
        &self.sites.sites
    }

    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "login": self.login, "goes": self.goes, "stays": self.shared, "kept": self.sites.to_json()["sites"], "kept_in": self.to, "kept_before": self.kept_before })
    }
}

/// What `remove` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    pub name: String,
    pub login: String,
    pub how: How,
    /// What went from the server.
    pub gone: Vec<String>,
    /// The folder on the server with what was kept; `None` for a server without websites, whose list of things to keep is empty.
    pub kept: Option<String>,
    /// The programs that another azproxy of the server uses.
    pub shared: Vec<String>,
    /// Where the record of this computer was moved to; `None` when it had been moved before.
    pub record: Option<PathBuf>,
}

impl Removed {
    /// The lines `remove` prints.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = match self.how {
            How::Forget => format!("{:?} is no longer in your list. {} was not asked: if it is on, azproxy and its websites keep running there\nTo take them away too: azproxy remove {}\n", self.name, self.login, self.name),
            How::TakeAway if self.gone.is_empty() => format!("{} has nothing of azproxy\n", self.login),
            How::TakeAway => format!("gone from {}: {}\n", self.login, self.gone.join(", ")),
        };
        if let Some(kept) = &self.kept {
            text.push_str(&format!("kept there: {kept}   (PUT-BACK.txt in it says how to put a website back)\n"));
        }
        for part in &self.shared {
            text.push_str(&format!("{part} stays: another azproxy of this server uses it\n"));
        }
        text.push_str("Next: azproxy list\n");
        text
    }

    /// The same as JSON.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "login": self.login,
            "state": match self.how { How::Forget => "forgotten", How::TakeAway if self.gone.is_empty() => "empty", How::TakeAway => "gone" },
            "gone": self.gone,
            "kept": self.kept,
            "stays": self.shared,
            "record": self.record.as_ref().map(|path| path.display().to_string()),
        })
    }
}

/// The record of `name`: the one of the list, else the last one that was taken out of the list, so that a server that was only forgotten can still be
/// cleaned. Such a one is not taken when its server is in the list again under another name.
///
/// # Errors
///
/// (2, `unknown-proxy`) for a name that no record has, (2, `other-name`) when the server is in the list under another name.
pub fn find(home: &Home, name: &str) -> Result<ProxyRecord, Failure> {
    let unknown = match home.record(name) {
        Err(failure) if failure.code == "unknown-proxy" => failure,
        found => return found,
    };
    let Some(record) = home.removed_record(name) else { return Err(unknown) };
    let same = |other: &ProxyRecord| {
        let host = |record: &ProxyRecord| split_login(&record.login).map(|(_, host)| host.to_string()).ok();
        host(other) == host(&record) && other.ssh_port == record.ssh_port && other.instance == record.instance && other.mode == record.mode
    };
    // drop: a record that cannot be read has no login to compare, and `azproxy list` says so
    if let Some(other) = home.names().into_iter().filter_map(|name| home.record(&name).ok()).find(same) {
        return Err(Failure::new(exit::REFUSED, "other-name", format!("{name} is no longer in your list, and its server is there as {}: azproxy remove {}", other.name, other.name)));
    }
    Ok(record)
}

fn sign_in<'a>(ssh: &'a dyn SshTransport, home: &Home, record: &ProxyRecord) -> Result<Remote<'a>, Failure> {
    let (user, host) = split_login(&record.login)?;
    let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
    let remote = Remote::new(ssh, target);
    remote.validate()?;
    let mut never = |_: &HostKey| false;
    crate::remote::trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
    Ok(remote)
}

/// The failure of one of the two scripts.
fn failed(output: &Output, step: &str, record: &ProxyRecord) -> Failure {
    let word = output.stderr.lines().find_map(|line| line.strip_prefix("AZ-ERROR=")).unwrap_or("");
    let said = || output.stderr.lines().filter_map(|line| line.strip_prefix("azproxy: ")).next_back().map(|line| format!(": {}", plain(line))).unwrap_or_default();
    match word {
        "keep" => Failure::new(exit::FAILED, "not-kept", format!("{step}: the data of the websites cannot be read or saved on {}{}. Nothing was deleted. When the azproxy there is an older one: azproxy update {}", record.login, said(), record.name)),
        "no-program" => Failure::new(exit::FAILED, "no-program", format!("{step}: {} has data of azproxy and no azproxy that can save it. Nothing was deleted. Install it again first: azproxy install {}", record.login, record.login)),
        _ => script_failure(output, step),
    }
}

/// What the server of `name` has of azproxy, and what a removal keeps. Only reads.
///
/// # Errors
///
/// As [`find`], a connection that does not work, and data that cannot be read: nobody agrees to a list with a gap.
pub fn look(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Found, Failure> {
    let record = find(home, name)?;
    let instance = record.server()?;
    let output = sign_in(ssh, home, &record)?.run(&look_script(&instance)?, SCRIPT_SECONDS)?;
    let step = "looking at the server";
    if output.code != 0 {
        return Err(failed(&output, step, &record));
    }
    let gap = || Failure::new(exit::FAILED, "list-damaged", format!("{step}: {} did not say all that it has. Nothing was changed. If its azproxy is an earlier one, bring it up to date first: azproxy update {name}", record.login));
    if output.truncated || pick(&output, "LOOKED").is_none() {
        return Err(gap());
    }
    let sites = match output.stdout.lines().find_map(|line| line.strip_prefix("KEEP=")) {
        Some(text) => Listing::parse(text).ok_or_else(gap)?,
        None if pick(&output, "DATA").is_some() => return Err(gap()),
        None => Listing::default(),
    };
    Ok(Found { kept_before: pick(&output, "KEPT_BEFORE").is_some(), login: record.login, goes: parts(&output.stdout, "HAS", &instance), shared: parts(&output.stdout, "SHARED", &instance), sites, to: kept_folder(&instance).replace("$HOME", "~"), mode: instance.mode() })
}

/// What the server `name` has of the one website `host`, first in the network that it is in, then in the ones from before. Empty when the server has no file of
/// that website. Only reads.
///
/// # Errors
///
/// As [`look`].
pub fn look_at_site(ssh: &dyn SshTransport, home: &Home, name: &str, host: &str) -> Result<Vec<SiteHas>, Failure> {
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is no name of a website")));
    }
    let record = home.record(name)?;
    let script = format!("{}{KEEP}if data; then keep --site {host}; fi\necho 'LOOKED=yes'\n", head(&record.server()?)?);
    let output = sign_in(ssh, home, &record)?.run(&script, SCRIPT_SECONDS)?;
    let step = "looking at the website";
    if output.code != 0 {
        return Err(failed(&output, step, &record));
    }
    let gap = || Failure::new(exit::FAILED, "list-damaged", format!("{step}: {} did not say all that it has", record.login));
    if output.truncated || pick(&output, "LOOKED").is_none() {
        return Err(gap());
    }
    match output.stdout.lines().find_map(|line| line.strip_prefix("KEEP=")) {
        Some(text) => Ok(Listing::parse(text).ok_or_else(gap)?.sites.into_iter().filter(|site| site.host == host).collect()),
        None => Ok(Vec::new()),
    }
}

/// Takes the proxy `name` out of the list of this computer, and with [`How::TakeAway`] azproxy away from its server. `agreed` is what [`look`] found
/// and a person said yes to: a server that has something else by now is left as it is. The record of this computer is moved to `removed-proxies` and not deleted.
///
/// # Errors
///
/// As [`find`]; (2, `changed-meanwhile`) for a server that has more than was agreed to; (2, `in-network`) for a member of a network; a service that cannot be stopped and data that cannot be saved: then the services run
/// again and every file is still there; `uninstall-left` (1) when a part is still on the server at the end: the record stays in the list, so that the command
/// can be said again.
pub fn remove(ssh: &dyn SshTransport, home: &Home, name: &str, how: How, agreed: Option<&Found>, now: u64) -> Result<Removed, Failure> {
    let record = match how {
        How::Forget => home.record(name)?,
        How::TakeAway => find(home, name)?,
    };
    check_not_in_network(home, name)?;
    let listed = home.names().iter().any(|one| one == name);
    let (mut gone, mut kept, mut shared) = (Vec::new(), None, Vec::new());
    if how == How::TakeAway {
        let instance = record.server()?;
        let had = look(ssh, home, name)?;
        if !had.is_empty() {
            if !agreed.is_some_and(|agreed| agreed.covers(&had)) {
                return Err(Failure::new(exit::REFUSED, "changed-meanwhile", format!("{} has something else than the list that was agreed to. Nothing was changed. Look again: azproxy remove {name}", record.login)));
            }
            let output = sign_in(ssh, home, &record)?.run(&remove_script(&instance)?, REMOVE_SECONDS)?;
            if output.code != 0 {
                return Err(failed(&output, "taking azproxy away", &record));
            }
            kept = pick(&output, "KEPT").filter(|path| !path.is_empty());
            let place = kept.as_ref().map(|path| format!(" What was kept is in {path}.")).unwrap_or_default();
            let left = parts(&output.stdout, "STAYS", &instance);
            if !left.is_empty() || pick(&output, "GONE").is_none() {
                let what = if left.is_empty() { "it did not say what is left".to_string() } else { format!("still there: {}", left.join(", ")) };
                return Err(Failure::new(exit::FAILED, "uninstall-left", format!("{} is stopped on {}, and not everything went: {what}.{place} Say the command again, or delete these on the server", instance.service(), record.login)));
            }
            gone = had.goes;
            shared = parts(&output.stdout, "SHARED", &instance);
        }
    }
    crate::machines::leave_own_networks(home, name)?;
    let moved = if listed { Some(home.retire_record(name, now)?) } else { None };
    Ok(Removed { name: name.to_string(), login: record.login, how, gone, kept, shared, record: moved })
}

#[cfg(all(test, unix))]
#[path = "farewell_test.rs"]
mod tests;
