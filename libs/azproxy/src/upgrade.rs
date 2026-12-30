//! Bringing servers to a release, and back.
//!
//! [`upgrade`] changes one server in one script that runs there to its end even when the connection is lost. Every new file is
//! written beside the old one first, so that a full disk ends the update before anything was replaced; then the files change
//! places, the services restart, and every site of the proxy is asked before and after, over HTTP and over HTTPS. A site that
//! answered before and does not answer now, a service that is not active or that starts again and again, brings the old programs
//! back in the same script. The settings, the keys and the pages are not touched.
//!
//! What an update replaced is kept as `FILE.prev`, and nothing else is: a file that it left alone keeps no older one, so that
//! [`roll_back`] always starts the programs that ran together before the last update. What ran until then is not kept.
//!
//! The answer of the script lies in its folder until it was read. After a lost connection it is read there; when it cannot be
//! read, nobody knows what the server runs, and [`Outcome::Unknown`] says so: it counts as changed.
//!
//! [`rollout`] does it for the servers of a network: one server first (the canary), a wait, a second look with requests to its
//! sites, then the others one after the other in the same way. The first server that fails ends the run, and every server that
//! the run had changed gets its old programs back, so that the network runs one build.
//!
//! One step has no way back: an azrun that gives each site a user of its own takes the place of one that had one user for all. The old runner is stopped first,
//! and the new one tries itself with a small site. Up to there a failure starts the old one again, and no folder of a site has changed. Then the update makes the
//! call `azrun cross`, and the sites get their users one after the other. One that cannot stays down alone.
//!
//! The app runner is its program, its engine and its PHP. The engine goes back with the programs. PHP lies in a folder of packages under
//! its SHA-256 and takes no other's place, so it stays there.
//!
//! A program that several proxies of one server share is not updated here: a rollback of one would change the others. The server
//! keeps the serial of the release (`FILE.serial`), and refuses an older one from whatever computer it comes.

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{text::hex, Suite};
use azrun::{unit::Names, words::Crossing};
use azul_crypto::{rng::OsRng, Rng};
use azworkspace_core::{
    ssh::{Output, SshTransport},
    stalwart_plan::{sh_quote, values},
};

use crate::{
    alert::Announced,
    app_install::ENGINE_PATH,
    fleet::{look, look_at, query_of, sign_in, Seen, Standing, Update, SITES_MOST},
    home::Home,
    install::{elf_arch, elf_interpreter, BINARY_MAX},
    outcome,
    random::hex_token,
    remote::{pick, Remote},
    server_program::{newest, program, Listed, Part, Release, ServerSource, TRIPLES},
    unit::{Instance, Mode},
};

/// How long the script on the server may run: the requests to every site before and after, two restarts, and the way back.
pub const UPGRADE_SECONDS: u64 = 3600;

/// How long a site may take to answer, in seconds: an app that starts with the first request needs a while.
pub const SITE_SECONDS: u64 = 30;

/// How long the app of a site may take to start after the restart, in seconds. While it starts the runner answers 503 at once, and
/// `start_seconds` of a page goes up to two minutes (the template of WordPress has it).
pub const START_SECONDS: u64 = 180;

/// How many sites are asked at the same time: each may be an app that sleeps, and all of them share the server with the visitors.
pub const SITES_AT_ONCE: usize = 8;

/// What has to stay free on the disk of a server after the programs were written, in KiB.
const DISK_RESERVE_KIB: u64 = 200 * 1024;

/// How long the first server of a rollout runs the new programs before the others follow.
pub const CANARY_WAIT: Duration = Duration::from_secs(20);

/// What a server answered for one site: the HTTP status before and after (0: no answer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteCheck {
    pub site: String,
    pub before: u16,
    pub after: u16,
}

/// What a change of the programs of one server did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The new programs run, and the sites answer as before.
    Done(Vec<SiteCheck>),
    /// The new programs run, and the sites, which had one user together, have a user each. There is no way back to the azrun of before. The sites with an app
    /// were down for `down` seconds; `None` when an earlier update began it and was stopped on the way.
    Crossed { sites: Vec<SiteCheck>, down: Option<u64> },
    /// The server had the programs already.
    Unchanged,
    /// The new programs failed, for the reason `why`; the old ones run again.
    RolledBack { why: Why, sites: Vec<SiteCheck> },
    /// The new programs failed, and the old ones do not answer either. A person has to look at the server.
    Broken { why: Why },
    /// The script began, and how it ended is not known. The server counts as changed.
    Unknown { why: String },
    /// The release has no program for this server, or the server did not say what it runs. Nothing was changed.
    NoProgram,
}

/// Why new programs were taken back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// A service is not active, or starts again and again.
    Service(String),
    /// A site that answered does not answer any more.
    Site(String),
    /// Another word of the script.
    Other(String),
}

impl Why {
    fn read(text: &str) -> Why {
        match text.split_once(' ') {
            Some(("service", name)) => Why::Service(name.to_string()),
            Some(("site", name)) => Why::Site(name.to_string()),
            _ => Why::Other(text.to_string()),
        }
    }

    /// The reason as a sentence of the command line.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Why::Service(name) => format!("{name} did not stay up"),
            Why::Site(name) => format!("{name} stopped answering"),
            Why::Other(word) => word.clone(),
        }
    }
}

/// A new program on its way to a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub part: Part,
    /// Its SHA-256.
    pub sha256: String,
}

/// What the script does with the programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    /// The programs in the stage folder take the place of the ones that run.
    Upgrade,
    /// The kept programs take their place.
    Back,
    /// An update that gives each site a user of its own was stopped on the way, for example because the machine started again. Its new files are on the
    /// server, and it goes on from there.
    Finish,
}

/// The line of a script that sets `RAS`, what a step inside the folder of the app runner runs through.
pub(crate) fn runner_as(user: &str) -> String {
    format!("if [ \"$(id -u)\" = 0 ]; then RAS='runuser -u {user} --'; else RAS='sudo -n -u {user}'; fi\n")
}

/// The shell function `package FILE FOLDER SHA256`: puts a package into the folder of the app runner, under its SHA-256. The file is
/// written with the rights of the user of the runner, who owns the folder. `rights` is the shell variable with the command that switches to
/// that user, for example `$RAS`.
pub(crate) fn package_function(rights: &str) -> String {
    format!(
        r#"package() {{
  cat "$1" | {rights} sh -c 'umask 027; cat > "$1.part" && [ "$(sha256sum "$1.part" | cut -c1-64)" = "$2" ] && mv -f -- "$1.part" "$1" && exit 0; rm -f -- "$1.part"; exit 1' sh "$2/$3" "$3"
}}
"#
    )
}

/// The shell function that says of a unit whether its azrun has one user for all sites. One that gives each site a user starts with `!`.
pub(crate) static ONE_USER: &str = "# UNIT: whether its azrun has one user for all sites. One that gives each site a user starts with `!`\none_user() { $SUDO test -f \"$1\" && ! $SUDO grep -q '^ExecStart=!' \"$1\"; }\n";

/// The script for one server. `stage` holds the programs of `sent`, each under its own name; `serial` is the one of the release.
/// `only`: a way back is for these programs alone (their SHA-256); empty for one that a person asked for.
///
/// # Errors
///
/// A usage failure (64) for an instance that has no runner names.
fn script(task: Task, stage: &str, sent: &[Sent], serial: u128, only: &[String], instance: &Instance) -> Result<String, Failure> {
    let names = Names::new(instance.name()).map_err(Failure::usage)?;
    let want = |part: Part| sent.iter().find(|one| one.part == part).map_or_else(String::new, |one| one.sha256.clone());
    let runner_unit = format!("/etc/systemd/system/{}", names.service());
    let (runner_bin, runner_unit, engine) = match instance.mode() {
        Mode::System => (azrun::unit::BINARY_PATH, runner_unit, ENGINE_PATH),
        Mode::User => ("", String::new(), ""),
    };
    Ok(format!(
        r#"{privilege}STAGE={stage}
BIN={binary}
UNIT={unit}
SERVICE={service}
CONF={config}
ROOT={root}
RBIN='{runner_bin}'
RUNIT='{runner_unit}'
RSERVICE={runner_service}
ENGINE='{engine}'
TOOLS={runner_home}/tools
RHOME={runner_home}
{runner_as}SOCKET={socket}
WANT_PROXY='{want_proxy}'
WANT_RUNNER='{want_runner}'
WANT_ENGINE='{want_engine}'
WANT_PHP='{want_php}'
SERIAL={serial}
ONLY='{only}'
TASK={task}
PROBE=''
SITES=''
RUNNER=0
RWAS=''
# 1: this update takes the server from one user for all sites to a user for each. The file `azrun.crossing` with the serial of the
# release is there as long as that is on its way, and `azrun.back` as long as the programs of before come back
CROSSING=0
HALTED=''
# the client made the folder. Without it nobody waits for this script any more, and it was said that nothing was changed
if ! [ -d "$STAGE" ]; then echo 'AZ-ERROR=late' >&2; exit 52; fi
: > "$STAGE/began"
sha() {{ $SUDO sha256sum "$1" 2>/dev/null | awk '{{ print $1 }}'; }}
runs() {{ P=$({query} show -p MainPID --value "$1" 2>/dev/null); if [ -n "$P" ] && [ "$P" != 0 ]; then sha "/proc/$P/exe"; else sha "$2"; fi; }}
# a second name for a file: it needs no room, so a full disk does not stop the way back
second() {{ $SUDO ln -f -- "$1" "$2" 2>/dev/null || $SUDO cp -p -- "$1" "$2"; }}
# FILE NEW MODE: the new file beside the old one, and a second name for the old one; nothing is replaced yet
prepare() {{
  if $SUDO cmp -s "$2" "$1"; then return 0; fi
  $SUDO install -m "$3" "$2" "$1.new" && $SUDO cmp -s "$2" "$1.new" && second "$1" "$1.keep" || return 1
  $SUDO sync -- "$1.new" 2>/dev/null || true
}}
commit() {{
  $SUDO test -f "$1.new" || return 0
  # an update that was stopped between these two has the first one behind it
  if $SUDO test -f "$1.keep"; then $SUDO mv -f -- "$1.keep" "$1.prev" || return 1; fi
  $SUDO mv -f -- "$1.new" "$1"
}}
# there is a program under the name at every moment
swap() {{
  $SUDO test -f "$1.prev" || return 0
  second "$1" "$1.other" && $SUDO mv -f -- "$1.prev" "$1" && $SUDO mv -f -- "$1.other" "$1.prev"
}}
# the one of before again, and what failed is not kept: a rollback never starts it. A second call finds nothing to do, so this goes on after a stop
restore() {{ $SUDO test -f "$1.prev" || return 0; $SUDO mv -f -- "$1.prev" "$1"; }}
{one_user}# the runner has stopped, and nobody writes in the folders of the sites
halt() {{
  {systemctl} stop "$RSERVICE" || return 1
  case "$({query} is-active "$RSERVICE" 2>/dev/null)" in inactive|failed) return 0 ;; esac
  return 1
}}
# the last step of an update that gives each site a user of its own. Up to here the new runner has run a small site of its own and touched no folder of the
# others. The call writes the mark `users`, after which the sites get their users, and no update goes back over it. The answer is one line of JSON, and this
# script does not read it. A server on which azrun cannot have a user for each site gets no mark: then the sites are asked as in any other update
cross_over() {{
  if [ "$CROSSING" = 0 ]; then return 0; fi
  if ! $SUDO "$RBIN" cross --socket "$SOCKET" > "$STAGE/crossing" 2>/dev/null; then WHY=crossing; return 1; fi
  if $SUDO test -e "$RHOME/users"; then return 0; fi
  CROSSING=0
  healthy
}}
# the sites come again one after the other, each when its folders belong to its user. One that does not come stays down alone, with its reason in the state
returned() {{
  LEFT=$SITES
  SINCE=$(date +%s)
  while :; do
    ask "$STAGE/round" $LEFT
    BAD=''
    for S in $LEFT; do
      cp "$STAGE/round/$S" "$STAGE/after/$S" 2>/dev/null
      # after an update that was stopped on the way the sites were down when it was asked for the first time
      if ! same "$(code "$STAGE/before" "$S")" "$(code "$STAGE/round" "$S")" || {{ [ "$TASK" = finish ] && [ "$(code "$STAGE/round" "$S")" = 503 ]; }}; then BAD="$BAD $S"; fi
    done
    LEFT=$BAD
    if [ -z "$LEFT" ] || [ $(($(date +%s) - SINCE)) -ge {START_SECONDS} ]; then return 0; fi
    sleep 3
  done
}}
forget() {{ $SUDO rm -f -- "$1.prev"; }}
clean() {{ $SUDO rm -f -- "$1.new" "$1.keep" "$1.other"; }}
each() {{
  for K in "$BIN" "$UNIT" "$RBIN" "$RUNIT" "$ENGINE"; do
    [ -n "$K" ] || continue
    "$1" "$K" || return 1
  done
}}
{package}# DIR SITE...: the answers of the sites over HTTP, and over HTTPS in DIR.tls
ask() {{
  D=$1; shift
  rm -rf -- "$D" "$D.tls"; mkdir -p "$D" "$D.tls"
  N=0
  for S in "$@"; do
    (
      "$PROBE" probe --host "$HOST" --port "$PORT" --site "$S" --seconds {SITE_SECONDS} 2>/dev/null | sed -n 's/^AZ-HTTP=//p' > "$D/$S"
      if [ -n "$TLS_PORT" ]; then "$PROBE" probe --tls --host "$TLS_HOST" --port "$TLS_PORT" --site "$S" --seconds {SITE_SECONDS} 2>/dev/null | sed -n 's/^AZ-TLS=//p' > "$D.tls/$S"; fi
    ) &
    N=$((N + 1))
    if [ "$N" -ge {SITES_AT_ONCE} ]; then wait; N=0; fi
  done
  wait
}}
code() {{ C=$(cat "$1/$2" 2>/dev/null); echo "${{C:-0}}"; }}
# BEFORE AFTER: a page or a redirect stays one, any other answer stays an answer; 421 is a site that is gone. What gave none before is not asked for
same() {{
  if [ "$1" -gt 0 ] && [ "$1" != 421 ] && [ "$2" = 421 ]; then return 1; fi
  if [ "$1" -ge 200 ] && [ "$1" -lt 400 ]; then [ "$2" -ge 200 ] && [ "$2" -lt 400 ]
  elif [ "$1" -gt 0 ] && [ "$1" -lt 500 ]; then [ "$2" -gt 0 ] && [ "$2" -lt 500 ]
  fi
}}
# BEFORE AFTER: a certificate that browsers trust stays one, any other one stays a certificate
safe() {{
  case "$1" in
    trusted) [ "$2" = trusted ] ;;
    shown) [ "$2" = trusted ] || [ "$2" = shown ] ;;
  esac
}}
answers() {{ [ -n "$("$1" probe --host "$HOST" --port "$PORT" 2>/dev/null | sed -n 's/^AZ-HTTP=//p')" ]; }}
up() {{
  for _ in $(seq 1 30); do
    if [ "$({query} is-active "$1" 2>/dev/null)" = active ]; then break; fi
    sleep 1
  done
  P1=$({query} show -p MainPID --value "$1" 2>/dev/null)
  sleep 3
  [ "$({query} is-active "$1" 2>/dev/null)" = active ] && [ "$P1" = "$({query} show -p MainPID --value "$1" 2>/dev/null)" ]
}}
# the runner starts again only when it or its engine changed: every app of the server would start with it. One that somebody stopped stays stopped
start() {{
  {systemctl} daemon-reload
  if [ "$RUNNER" = 1 ] && [ -n "$WANT_RUNNER$WANT_ENGINE" ] && [ "$RWAS" != inactive ]; then {systemctl} restart "$RSERVICE"; fi
  {systemctl} restart "$SERVICE"
}}
# the crossing is not on its way any more
settled() {{ if [ "$RUNNER" = 1 ]; then $SUDO rm -f -- "$RBIN.crossing" "$RBIN.back"; fi; }}
# the runner that was stopped for the crossing runs again
resume() {{ {systemctl} start "$RSERVICE"; settled; }}
healthy() {{
  # the runner has to run when it ran before, or was started again
  if [ "$RUNNER" = 1 ] && [ "$RWAS" != inactive ] && {{ [ "$RWAS" = active ] || [ -n "$WANT_RUNNER$WANT_ENGINE" ]; }}; then
    if ! up "$RSERVICE"; then WHY="service $RSERVICE"; return 1; fi
    for _ in $(seq 1 20); do if $SUDO test -S "$SOCKET"; then break; fi; sleep 1; done
    if ! $SUDO test -S "$SOCKET"; then WHY="service $RSERVICE"; return 1; fi
  fi
  if ! up "$SERVICE"; then WHY="service $SERVICE"; return 1; fi
  # a busy machine takes a while until the program listens
  OPEN=0
  for _ in $(seq 1 10); do if answers "$PROBE"; then OPEN=1; break; fi; sleep 3; done
  if [ "$OPEN" = 0 ]; then WHY="service $SERVICE"; return 1; fi
  LEFT=$SITES
  BEGAN=$(date +%s)
  FAULTS=0
  while :; do
    ask "$STAGE/round" $LEFT
    BAD=''
    STARTS=1
    for S in $LEFT; do
      cp "$STAGE/round/$S" "$STAGE/after/$S" 2>/dev/null
      C=$(code "$STAGE/round" "$S")
      # the new runner starts no app before the sites have their users: the proxy says 503 for these, and any other site answers as before
      if [ "$CROSSING" = 1 ] && [ "$C" = 503 ]; then C=$(code "$STAGE/before" "$S"); fi
      if ! same "$(code "$STAGE/before" "$S")" "$C" || ! safe "$(code "$STAGE/before.tls" "$S")" "$(code "$STAGE/round.tls" "$S")"; then
        BAD="$BAD $S"
        [ "$(code "$STAGE/round" "$S")" = 503 ] || STARTS=0
      fi
    done
    if [ -z "$BAD" ]; then return 0; fi
    LEFT=$BAD
    # 503 is the answer for an app that starts: it has its time. Any other fault is asked three times
    if [ "$STARTS" = 1 ]; then
      if [ $(($(date +%s) - BEGAN)) -ge {START_SECONDS} ]; then break; fi
    else
      FAULTS=$((FAULTS + 1))
      if [ "$FAULTS" -ge 3 ]; then break; fi
    fi
    sleep 3
  done
  for S in $BAD; do WHY="site $S"; break; done
  return 1
}}
said() {{ for S in $SITES; do echo "AZ-SITE=$S $(code "$STAGE/before" "$S") $(code "$STAGE/after" "$S")"; done; }}
# HAVE OFFERED: whether the serial of the server is the higher one (the numbers may be longer than the shell counts)
ahead() {{
  case "$1" in ''|*[!0-9]*) return 1 ;; esac
  if [ "${{#1}}" != "${{#2}}" ]; then [ "${{#1}}" -gt "${{#2}}" ]; else expr "x$1" '>' "x$2" > /dev/null; fi
}}
main() {{
  if ! $SUDO test -x "$BIN" || ! $SUDO test -f "$CONF"; then echo 'AZ-ERROR=not-installed'; return 40; fi
  # one change of the program at a time, whatever proxy it is for: the lock is on the folder it lies in
  DIR=$(dirname "$BIN")
  if command -v flock >/dev/null 2>&1 && [ -r "$DIR" ]; then exec 8< "$DIR"; if ! flock -n 8; then echo 'AZ-ERROR=busy'; return 47; fi; fi
  if [ "$($SUDO ls -1 "$(dirname "$UNIT")" 2>/dev/null | grep -cE '^azproxy(-[a-z0-9-]+)?\.service$')" -gt 1 ]; then echo 'AZ-ERROR=shared'; return 50; fi
  if [ -n "$RUNIT" ] && $SUDO test -f "$RUNIT" && $SUDO test -x "$RBIN"; then RUNNER=1; fi
  for F in azproxy azrun wasmer php; do
    ASK=version
    case "$F" in
      azproxy) WANT=$WANT_PROXY ;;
      azrun) WANT=$WANT_RUNNER ;;
      wasmer) WANT=$WANT_ENGINE; ASK=--version ;;
      php) WANT=$WANT_PHP ;;
    esac
    [ -n "$WANT" ] || continue
    if [ "$(sha256sum "$STAGE/$F" 2>/dev/null | awk '{{ print $1 }}')" != "$WANT" ]; then echo 'AZ-ERROR=checksum'; return 41; fi
    # a package is no program of this machine
    if [ "$F" = php ]; then continue; fi
    chmod 0755 "$STAGE/$F"
    if ! "$STAGE/$F" $ASK >/dev/null 2>&1; then echo 'AZ-ERROR=binary-does-not-run'; return 42; fi
  done
  STOPPED=0
  RETURNING=0
  if [ "$RUNNER" = 1 ] && $SUDO test -e "$RBIN.crossing"; then STOPPED=1; fi
  if [ "$RUNNER" = 1 ] && $SUDO test -e "$RBIN.back"; then STOPPED=1; RETURNING=1; fi
  if [ "$TASK" = finish ]; then
    if [ "$STOPPED" = 0 ]; then echo 'AZ-RESULT=unchanged'; return 0; fi
    WANT_RUNNER=finish
    SERIAL=$($SUDO cat "$RBIN.crossing" 2>/dev/null | head -n 1)
  elif [ "$TASK" = upgrade ]; then
    if [ "$STOPPED" = 1 ]; then echo 'AZ-ERROR=half'; return 57; fi
    if ahead "$($SUDO cat "$BIN.serial" 2>/dev/null | head -n 1)" "$SERIAL"; then echo 'AZ-ERROR=older'; return 51; fi
    if [ -z "$WANT_PROXY" ] || [ "$(runs "$SERVICE" "$BIN")" = "$WANT_PROXY" ]; then WANT_PROXY=''; fi
    if [ "$RUNNER" = 0 ] || [ -z "$WANT_RUNNER" ] || [ "$(runs "$RSERVICE" "$RBIN")" = "$WANT_RUNNER" ]; then WANT_RUNNER=''; fi
    if [ "$RUNNER" = 0 ] || [ -z "$WANT_ENGINE" ] || [ "$(sha "$ENGINE")" = "$WANT_ENGINE" ]; then WANT_ENGINE=''; fi
    if [ "$RUNNER" = 0 ] || [ -z "$WANT_PHP" ] || $SUDO test -f "$TOOLS/$WANT_PHP"; then WANT_PHP=''; fi
    if [ -z "$WANT_PROXY$WANT_RUNNER$WANT_ENGINE$WANT_PHP" ]; then echo 'AZ-RESULT=unchanged'; return 0; fi
  elif [ -n "$ONLY" ] && ! printf '%s\n' $ONLY | grep -qx "$(sha "$BIN")"; then echo 'AZ-ERROR=not-this'; return 53
  elif ! $SUDO test -x "$BIN.prev" && ! {{ [ "$RUNNER" = 1 ] && {{ $SUDO test -x "$RBIN.prev" || $SUDO test -x "$ENGINE.prev"; }}; }}; then echo 'AZ-ERROR=nothing-kept'; return 48
  elif [ "$RUNNER" = 1 ] && one_user "$RUNIT.prev" && $SUDO test -e "$RHOME/users"; then echo 'AZ-ERROR=one-way'; return 54
  fi
  # a proxy that somebody stopped is not started by an update
  ACTIVE=$({query} is-active "$SERVICE" 2>/dev/null)
  if [ "$ACTIVE" = inactive ]; then echo 'AZ-ERROR=stopped'; return 43; fi
  if [ "$RUNNER" = 1 ]; then RWAS=$({query} is-active "$RSERVICE" 2>/dev/null); fi
  # it was the update that stopped the runner, so it starts again
  if [ "$STOPPED" = 1 ]; then RWAS=active; fi
  if ! cp "$BIN" "$STAGE/old"; then echo 'AZ-ERROR=disk'; return 49; fi
  if [ -x "$STAGE/azproxy" ]; then PROBE="$STAGE/azproxy"; else PROBE="$STAGE/old"; fi
  HOST=$($SUDO sed -n 's/^bind //p' "$CONF" | head -n 1)
  PORT=$($SUDO sed -n 's/^port //p' "$CONF" | head -n 1)
  TLS_HOST=$($SUDO sed -n 's/^https-bind //p' "$CONF" | head -n 1)
  TLS_PORT=$($SUDO sed -n 's/^https-port //p' "$CONF" | head -n 1)
  case "$HOST" in 0.0.0.0) HOST=127.0.0.1 ;; '::') HOST='::1' ;; esac
  case "$TLS_HOST" in 0.0.0.0) TLS_HOST=127.0.0.1 ;; '::') TLS_HOST='::1' ;; esac
  # the new program asks the questions: one that cannot ask a proxy that answers the old one is not put in its place. A proxy
  # that answers nobody is the reason for an update or a rollback, and stops neither
  if [ "$TASK" = upgrade ] && [ "$ACTIVE" = active ] && ! answers "$PROBE" && answers "$STAGE/old"; then echo 'AZ-ERROR=probe'; return 42; fi
  ALL=$($SUDO ls -1 "$ROOT/sites" 2>/dev/null | grep -E '^[a-z0-9][a-z0-9.-]*$')
  SITES=$(printf '%s\n' "$ALL" | head -n {SITES_MOST})
  COUNT=$(printf '%s\n' "$ALL" | grep -c .)
  if [ "$COUNT" -gt {SITES_MOST} ]; then echo "AZ-NOT-ASKED=$((COUNT - {SITES_MOST}))"; fi
  mkdir -p "$STAGE/after"
  ask "$STAGE/before" $SITES
  # an update that was stopped on the way has its new files ready
  if [ "$TASK" != finish ]; then each clean; fi
  if [ "$RETURNING" = 1 ]; then WHY='an earlier update failed and was stopped on its way back'
  elif [ "$TASK" = finish ]; then
    if ! each commit; then echo 'AZ-ERROR=disk'; return 49; fi
    CROSSING=1
  elif [ "$TASK" = upgrade ]; then
    # every new file is written and compared before the first one changes places
    READY=1
    if [ -n "$WANT_PROXY" ]; then
      if ! $SUDO "$STAGE/azproxy" print-unit --root "$ROOT"{instance_flag} > "$STAGE/unit" 2>/dev/null || ! [ -s "$STAGE/unit" ]; then echo 'AZ-ERROR=unit'; return 44; fi
      prepare "$BIN" "$STAGE/azproxy" 0755 || READY=0
      if $SUDO test -f "$UNIT"; then prepare "$UNIT" "$STAGE/unit" 0644 || READY=0; fi
    fi
    if [ -n "$WANT_RUNNER" ]; then
      if ! $SUDO "$STAGE/azrun" print-unit{instance_flag} --engine {ENGINE_PATH} > "$STAGE/runit" 2> "$STAGE/why" || ! [ -s "$STAGE/runit" ]; then each clean; echo "AZ-WHY=$(head -n 1 "$STAGE/why" | cut -c1-290)"; echo 'AZ-ERROR=unit'; return 44; fi
      if one_user "$STAGE/runit"; then
        if $SUDO test -e "$RHOME/users"; then each clean; echo 'AZ-ERROR=one-way'; return 54; fi
      elif one_user "$RUNIT" && ! $SUDO test -e "$RHOME/users"; then CROSSING=1
      fi
      # the small site has to run, and a runner that somebody stopped is not started by an update
      if [ "$CROSSING" = 1 ] && [ "$RWAS" = inactive ]; then each clean; echo 'AZ-ERROR=runner-stopped'; return 55; fi
      prepare "$RBIN" "$STAGE/azrun" 0755 || READY=0
      prepare "$RUNIT" "$STAGE/runit" 0644 || READY=0
    fi
    if [ -n "$WANT_ENGINE" ]; then prepare "$ENGINE" "$STAGE/wasmer" 0755 || READY=0; fi
    if [ "$READY" = 1 ] && [ -n "$WANT_PHP" ]; then package "$STAGE/php" "$TOOLS" "$WANT_PHP" || READY=0; fi
    if [ "$READY" = 0 ]; then each clean; echo 'AZ-ERROR=disk'; return 49; fi
    if [ "$CROSSING" = 1 ]; then
      if ! printf '%s\n' "$SERIAL" > "$STAGE/serial" || ! $SUDO install -m 0644 "$STAGE/serial" "$RBIN.crossing" || ! $SUDO sync -- "$RBIN.crossing"; then settled; each clean; echo 'AZ-ERROR=disk'; return 49; fi
      HALTED=$(date +%s)
      if ! halt; then resume; each clean; echo 'AZ-ERROR=runner-goes-on'; return 56; fi
    fi
    # what this update leaves alone keeps no older one: it would be of another release
    each forget
    if ! each commit; then each restore; each clean; if [ "$CROSSING" = 1 ]; then resume; fi; echo 'AZ-ERROR=disk'; return 49; fi
  else
    if [ "$RUNNER" = 1 ] && {{ $SUDO test -f "$RBIN.prev" || $SUDO test -f "$RUNIT.prev" || $SUDO test -f "$ENGINE.prev"; }}; then WANT_RUNNER=back; fi
    each swap
  fi
  if [ "$RETURNING" = 0 ]; then start; fi
  if [ "$RETURNING" = 0 ] && healthy && cross_over; then
    settled
    if [ "$CROSSING" = 1 ]; then
      returned
      if [ -n "$HALTED" ]; then echo "AZ-DOWN=$(($(date +%s) - HALTED))"; fi
      echo 'AZ-RESULT=crossed'
    else echo 'AZ-RESULT=done'
    fi
    # what was taken back is not kept: a second rollback never starts it, an update brings it again
    if [ "$TASK" = back ]; then each forget
    elif [ -n "$SERIAL" ] && printf '%s\n' "$SERIAL" > "$STAGE/serial"; then $SUDO install -m 0644 "$STAGE/serial" "$BIN.serial"
    fi
    said
  else
    echo "AZ-WHY=$WHY"
    if [ "$WHY" = crossing ]; then echo "AZ-CROSSING=$(head -n 1 "$STAGE/crossing" | cut -c1-4000)"; fi
    said
    if [ "$CROSSING" = 1 ]; then
      # the runner writes the number of a site into `users` before it changes the first folder. Without a number all folders are as before. This can only be
      # another way when the call wrote the mark and its answer was lost, or when a server without sites got its first one in these seconds
      halt
      if $SUDO test -s "$RHOME/users"; then resume; each clean; echo 'AZ-RESULT=stays'; return 0; fi
      # from here on it goes back, also after a stop. A new name needs no room on the disk
      $SUDO mv -f -- "$RBIN.crossing" "$RBIN.back"
      $SUDO rm -f -- "$RHOME/users"
      CROSSING=0
    fi
    # the programs that a rollback started stay kept when they fail, because an update brought them
    if [ "$TASK" = back ]; then each swap; else each restore; fi
    start
    settled
    if healthy; then echo 'AZ-RESULT=back'; else echo 'AZ-RESULT=broken'; fi
  fi
  each clean
  echo "VERSION=$("$BIN" version 2>/dev/null | head -n 1)"
  return 0
}}
umask 077
trap '' HUP PIPE
RC=0
# the answer is held in memory: a full disk does not cut it
SAID=$(main 2>/dev/null < /dev/null) || RC=$?
printf '%s\n' "$SAID"
printf '%s\n' "$SAID" | sed -n 's/^AZ-ERROR=/AZ-ERROR=/p' >&2
# and it stays in the folder until it was read
rm -rf -- "$STAGE/azproxy" "$STAGE/azrun" "$STAGE/wasmer" "$STAGE/php" "$STAGE/old" "$STAGE/before" "$STAGE/before.tls" "$STAGE/round" "$STAGE/round.tls" "$STAGE/after" "$STAGE/unit" "$STAGE/runit" "$STAGE/why" "$STAGE/serial" "$STAGE/crossing"
if printf '%s\nAZ-EXIT=%s\n' "$SAID" "$RC" > "$STAGE/answer"; then mv -f -- "$STAGE/answer" "$STAGE/ended"; fi
exit $RC
"#,
        privilege = instance.privilege(),
        stage = sh_quote(stage),
        binary = instance.binary(),
        unit = instance.unit_path(),
        service = instance.service(),
        config = instance.config_path(),
        root = instance.root_word(),
        runner_service = names.service(),
        runner_home = names.home(),
        runner_as = runner_as(&names.user()),
        package = package_function("$RAS"),
        one_user = ONE_USER,
        socket = names.socket(),
        want_proxy = want(Part::Proxy),
        want_runner = want(Part::Runner),
        want_engine = want(Part::Engine),
        want_php = want(Part::Php),
        only = only.join(" "),
        task = match task {
            Task::Upgrade => "upgrade",
            Task::Back => "back",
            Task::Finish => "finish",
        },
        query = query_of(instance),
        systemctl = instance.systemctl(),
        instance_flag = instance.instance_flag(),
    ))
}

/// What a word of the script means: every one of them is said before anything was replaced, or after all of it was put back.
fn refusal(word: &str) -> Option<Failure> {
    let refused = |code: &str, text: &str| Some(Failure::new(exit::REFUSED, code, text));
    let failed = |code: &str, text: &str| Some(Failure::new(exit::FAILED, code, text));
    match word {
        "busy" => Some(Failure::new(exit::TRY_LATER, "server-busy", "another update runs on the server")),
        "not-this" => refused("not-this", "the server does not hold the program of this update"),
        "late" => failed("late", "the update came too late and did nothing"),
        "nothing-kept" => refused("nothing-kept", "the server keeps no older program to go back to"),
        "shared" => refused("shared-program", "several proxies on this server share the program: install each of them again with azproxy install USER@HOST --instance NAME"),
        "older" => refused("release-older", "the server had a newer release than this one"),
        "stopped" => refused("stopped", "the proxy is stopped on the server: start it first"),
        "not-installed" => failed("not-installed", "azproxy is not installed on the server, or the user who signs in may not read it"),
        "checksum" => failed("checksum", "a program arrived damaged: nothing was changed"),
        "binary-does-not-run" => failed("binary-does-not-run", "the new program does not run on the server: nothing was changed"),
        "probe" => failed("probe", "the new program cannot ask the proxy that runs: nothing was changed"),
        "unit" => failed("unit", "the new program did not say how its service is started: nothing was changed"),
        "one-way" => refused("one-way", "each site of this server has a user of its own, and that azrun is older than this: there is no way back to it"),
        "runner-stopped" => refused("runner-stopped", "this update tries the new azrun before it changes the sites, and the app runner is stopped on the server: start it first"),
        "runner-goes-on" => failed("runner-goes-on", "the app runner did not stop: nothing was changed"),
        "half" => failed("half", "an update was stopped on the way on this server: run azproxy update again"),
        "disk" => failed("disk", "the program could not be written on the server (is its disk full?): nothing was changed"),
        _ => None,
    }
}

/// Reads the answer of [`script`]. An error is a server that runs what it ran; an end that is not known is [`Outcome::Unknown`].
fn outcome_of(output: &Output) -> Result<Outcome, Failure> {
    if let Some(word) = output.stderr.lines().chain(output.stdout.lines()).find_map(|line| line.strip_prefix("AZ-ERROR=")) {
        let Some(mut refused) = refusal(word.trim()) else { return Err(crate::remote::script_failure(output, "updating")) };
        if let Some(why) = pick(output, "AZ-WHY").filter(|why| !why.is_empty()) {
            refused.message = format!("{} ({why})", refused.message);
        }
        return Err(refused);
    }
    let sites = values(&output.stdout, "AZ-SITE", 300)
        .into_iter()
        .take(SITES_MOST)
        .filter_map(|line| {
            let mut words = line.split(' ');
            Some(SiteCheck { site: words.next()?.to_string(), before: words.next()?.parse().ok()?, after: words.next()?.parse().ok()? })
        })
        .collect();
    let why = || match pick(output, "AZ-WHY").map(|word| Why::read(&word)) {
        Some(Why::Other(word)) if word == "crossing" => Why::Other(small_site(output)),
        Some(why) => why,
        None => Why::Other("the server did not say why".to_string()),
    };
    Ok(match pick(output, "AZ-RESULT").as_deref() {
        Some("done") => Outcome::Done(sites),
        Some("crossed") => Outcome::Crossed { sites, down: pick(output, "AZ-DOWN").and_then(|text| text.parse().ok()) },
        Some("stays") => Outcome::Broken { why: Why::Other(format!("{}, and the azrun of before cannot come back: a site has a user of its own already", why().text())) },
        Some("unchanged") => Outcome::Unchanged,
        Some("back") => Outcome::RolledBack { why: why(), sites },
        Some("broken") => Outcome::Broken { why: why() },
        _ => Outcome::Unknown { why: "the server did not say how it ended".to_string() },
    })
}

/// Why the small site of the new runner did not work. The program on the server said it in one JSON value; here it becomes one line of plain text.
fn small_site(output: &Output) -> String {
    let said = values(&output.stdout, "AZ-CROSSING", 5000).into_iter().next().and_then(|line| serde_json::from_str::<serde_json::Value>(line).ok());
    let reason = said.and_then(|value| Crossing::of(value["stands"].as_str()?, value["why"].as_str())).and_then(|crossing| crossing.why().map(|why| why.chars().filter(|c| !c.is_control()).take(400).collect::<String>()));
    format!("the new azrun could not give a user to a small site of its own, and no other site was changed ({})", reason.unwrap_or_else(|| "it did not say why".to_string()))
}

/// The file `part` of the release for the server with the SHA-256 of the RELEASE, a program checked for its CPU, and ours for being static:
/// what this disk holds a moment later is compared with it here and once more on the server.
fn checked_program(source: &ServerSource, release: &Release, part: Part, triple: &str) -> Result<(PathBuf, Listed), Failure> {
    let file = program(source, release, part, triple)?;
    let listed = release.file(part, triple).cloned().ok_or_else(|| Failure::new(exit::REFUSED, "no-server-build", format!("the release has no {} for {triple}", part.bin())))?;
    let bytes = perm::read_capped(&file, BINARY_MAX)?;
    if hex(&Suite::V1.digest(&[&bytes])) != listed.sha256 {
        return Err(Failure::new(exit::REFUSED, "program-changed", format!("{} is not the program of the release any more", file.display())));
    }
    if part == Part::Php {
        return Ok((file, listed));
    }
    let arch = elf_arch(&bytes)?;
    if !triple.starts_with(arch) {
        return Err(Failure::new(exit::REFUSED, "wrong-cpu", format!("the release has a program for {arch} where the server needs {triple}")));
    }
    // The engine needs the C library of the system. Whether it starts there the server says before anything is replaced.
    if let Some(loader) = elf_interpreter(&bytes).filter(|_| part != Part::Engine) {
        return Err(Failure::new(exit::REFUSED, "not-static", format!("{} of the release needs the C library of the system ({loader})", part.bin())));
    }
    Ok((file, listed))
}

/// The version of the program in the record, after a change: what the server says it runs now. The outcome is known already, so a
/// look that does not come through, or a disk that is full here, changes nothing about it.
fn note_version(home: &Home, name: &str, remote: &Remote<'_>, instance: &Instance) {
    let running = look_at(remote, instance).ok().and_then(|seen| seen.azproxy);
    if let (Some(running), Ok(mut record)) = (running, home.record(name)) {
        record.version = running.version;
        let _ = home.save_record(&record);
    }
}

/// The script that makes the folder of one update and says how much room there is, in KiB.
fn stage_script(stage: &str, instance: &Instance) -> String {
    format!(
        "umask 077; mkdir -m 0700 {stage}\nfor D in {stage} \"$(dirname {binary})\"; do F=$(df -Pk \"$D\" 2>/dev/null | awk 'NR == 2 {{ print $4 }}'); echo \"FREE=${{F:-?}}\"; done\n",
        stage = sh_quote(stage),
        binary = instance.binary(),
    )
}

/// Refuses an update that would fill a disk of the server: the programs lie in the folder of the update with a copy of the old one,
/// and the new ones beside the old ones.
fn room(output: &Output, programs: u64) -> Result<(), Failure> {
    let needed = (programs * 3).div_ceil(1024) + DISK_RESERVE_KIB;
    match values(&output.stdout, "FREE", 30).into_iter().filter_map(|text| text.trim().parse::<u64>().ok()).min() {
        Some(free) if free < needed => Err(Failure::new(exit::FAILED, "disk", format!("the server has {} MB free and the update needs {} MB: nothing was changed", free / 1024, needed.div_ceil(1024)))),
        _ => Ok(()),
    }
}

/// How often, and how many times, a server whose connection was lost is asked whether its script is done.
const SETTLE_EVERY: Duration = Duration::from_secs(10);
const SETTLE_TIMES: u32 = 360;

/// How many of these looks a script has to begin: one that did not begin by then finds its folder gone.
const SETTLE_BEGIN: u32 = 3;

/// Where the script of a lost connection is.
enum Settled {
    /// It ended, with this answer.
    Ended(Output),
    /// It never began, and cannot any more: its folder is gone.
    NeverBegan,
    /// Nobody knows.
    Unknown,
}

/// Waits for the end of a script whose connection was lost, and reads the answer it left.
fn settled(remote: &Remote<'_>, stage: &str, pause: &mut dyn FnMut()) -> Settled {
    let folder = sh_quote(stage);
    let look = format!("S={folder}\nif [ -f \"$S/ended\" ]; then cat \"$S/ended\"; elif [ -f \"$S/began\" ]; then echo 'RUNS=1'; elif [ -d \"$S\" ]; then echo 'RUNS=0'; else echo 'RUNS=gone'; fi\n");
    for turn in 1..=SETTLE_TIMES {
        pause();
        let Ok(output) = remote.run(&look, 30) else { continue };
        match pick(&output, "RUNS").as_deref() {
            Some("1") => {}
            // the machine was started again in the middle of it
            Some("gone") => return Settled::Unknown,
            Some(_) if turn >= SETTLE_BEGIN => {
                // a script that begins now finds no folder, and ends before anything is changed
                return if remote.run_ok(&format!("rm -rf -- {folder}\n"), 30, "ending the update").is_ok() { Settled::NeverBegan } else { Settled::Unknown };
            }
            Some(_) => {}
            None => {
                let code = pick(&output, "AZ-EXIT").and_then(|text| text.parse().ok()).unwrap_or(1);
                return Settled::Ended(Output { code, ..output });
            }
        }
    }
    Settled::Unknown
}

/// Runs one [`script`] in its folder `stage`, reads how it ended, also when the connection is lost, and takes the folder away.
fn change(remote: &Remote<'_>, stage: &str, text: &str, pause: &mut dyn FnMut()) -> Result<Outcome, Failure> {
    let outcome = match remote.run(text, UPGRADE_SECONDS) {
        Ok(output) => outcome_of(&output),
        Err(lost) => match settled(remote, stage, pause) {
            Settled::Ended(output) => outcome_of(&output),
            // nothing was done, and nothing will be: that is a server that was not reached
            Settled::NeverBegan => return Err(Failure { code: outcome::SSH_UNREACHABLE.to_string(), ..lost }),
            Settled::Unknown => return Ok(Outcome::Unknown { why: lost.message }),
        },
    };
    let _ = remote.run(&format!("rm -rf -- {}\n", sh_quote(stage)), 60);
    outcome
}

/// Runs a [`script`] that needs no file from here.
fn run_without_files(remote: &Remote<'_>, instance: &Instance, task: Task, only: &[String], rng: &mut dyn Rng, pause: &mut dyn FnMut()) -> Result<Outcome, Failure> {
    let stage = new_stage(rng)?;
    remote.run_ok(&stage_script(&stage, instance), 60, "making a folder")?;
    change(remote, &stage, &script(task, &stage, &[], 0, only, instance)?, pause)
}

fn new_stage(rng: &mut dyn Rng) -> Result<String, Failure> {
    Ok(format!("/tmp/azlin-stage.upgrade-{}", hex_token(rng, 8)?))
}

fn settle_pause() {
    std::thread::sleep(SETTLE_EVERY);
}

/// Brings the programs of the proxy `name` to `release`: azproxy, and azrun with its engine and its PHP when the server has it.
///
/// # Errors
///
/// A failure before anything was changed on the server, or after all of it was put back. Every other end is an [`Outcome`].
pub fn upgrade(ssh: &dyn SshTransport, home: &Home, source: &ServerSource, release: &Release, name: &str, rng: &mut dyn Rng) -> Result<Outcome, Failure> {
    upgrade_with(ssh, home, source, release, name, rng, &mut settle_pause)
}

/// [`upgrade`] with the wait between two looks at a lost script handed in.
#[allow(clippy::too_many_arguments)]
fn upgrade_with(ssh: &dyn SshTransport, home: &Home, source: &ServerSource, release: &Release, name: &str, rng: &mut dyn Rng, pause: &mut dyn FnMut()) -> Result<Outcome, Failure> {
    release.usable()?;
    let record = home.record(name)?;
    let instance = record.server()?;
    let remote = sign_in(ssh, home, &record)?;
    let mut seen = look_at(&remote, &instance)?;
    let mut finished = Outcome::Unchanged;
    match seen.update {
        Update::Ended => {}
        Update::StoppedOnTheWay => {
            // Its files were announced to the watch when it began.
            finished = run_without_files(&remote, &instance, Task::Finish, &[], rng, pause)?;
            // drop: a watch that does not start again goes silent, and the other servers say so
            let _ = remote.run(&crate::alert::restart_words(&instance), 60);
            note_version(home, name, &remote, &instance);
            match finished {
                Outcome::Done(_) | Outcome::Crossed { .. } | Outcome::Unchanged => seen = look_at(&remote, &instance)?,
                Outcome::RolledBack { .. } | Outcome::Broken { .. } | Outcome::Unknown { .. } | Outcome::NoProgram => return Ok(finished),
            }
        }
    }
    let lacks = seen.lacks(release);
    if !lacks.is_empty() {
        return Err(Failure::new(exit::REFUSED, "no-server-build", release.lacks_text(&lacks, &seen.triple)));
    }
    let mut files = Vec::new();
    for part in [Part::Proxy, Part::Runner, Part::Engine, Part::Php] {
        match (part, seen.standing(part, release)) {
            (_, Standing::Outdated) => files.push((part, checked_program(source, release, part, &seen.triple)?)),
            (_, Standing::Current | Standing::Newer) | (Part::Runner, Standing::Absent) | (Part::Engine | Part::Php, Standing::Absent | Standing::Unknown) => {}
            (_, Standing::Unknown) | (Part::Proxy, Standing::Absent) => return Ok(Outcome::NoProgram),
        }
    }
    if files.is_empty() {
        return Ok(finished);
    }
    let stage = new_stage(rng)?;
    let made = remote.run_ok(&stage_script(&stage, &instance), 60, "making a folder for the programs")?;
    let arrived = room(&made, files.iter().map(|(_, (_, listed))| listed.size).sum()).and_then(|()| files.iter().try_for_each(|(part, (file, _))| remote.copy(file, &format!("{stage}/{}", part.bin()))));
    if let Err(failure) = arrived {
        let _ = remote.run(&format!("rm -rf -- {}\n", sh_quote(&stage)), 60);
        return Err(failure);
    }
    let sent: Vec<Sent> = files.iter().map(|(part, (_, listed))| Sent { part: *part, sha256: listed.sha256.clone() }).collect();
    let coming: Vec<(&str, &Path)> = files.iter().map(|(part, (file, _))| (part.bin(), file.as_path())).collect();
    let announced = crate::alert::before_update(ssh, home, name, &coming);
    let outcome = change(&remote, &stage, &script(Task::Upgrade, &stage, &sent, release.serial, &[], &instance)?, pause)?;
    match announced {
        Announced::NoWatch => {}
        // an update that could not be announced goes on: the watch then tells it as a change that nobody announced
        Announced::Told(_) | Announced::NotTold => {
            // drop: a watch that does not start again goes silent, and the other servers say so
            let _ = remote.run(&crate::alert::restart_words(&instance), 60);
        }
    }
    note_version(home, name, &remote, &instance);
    Ok(outcome)
}

/// Starts the kept programs of the proxy `name` again. A second call has nothing to start.
///
/// # Errors
///
/// A failure that left the server as it was; (2, `nothing-kept`) when the server keeps no program.
pub fn roll_back_now(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Outcome, Failure> {
    roll_back(ssh, home, name, &mut OsRng)
}

/// [`roll_back_now`] with the random source handed in.
///
/// # Errors
///
/// As [`roll_back_now`].
pub fn roll_back(ssh: &dyn SshTransport, home: &Home, name: &str, rng: &mut dyn Rng) -> Result<Outcome, Failure> {
    roll_back_from(ssh, home, name, &[], rng)
}

/// The way back of an update that failed on another server, or whose end here is not known: only a server that holds one of the
/// programs `only` goes back. One that the update never reached keeps what an EARLIER update kept, and that is two releases old.
fn roll_back_from(ssh: &dyn SshTransport, home: &Home, name: &str, only: &[String], rng: &mut dyn Rng) -> Result<Outcome, Failure> {
    let record = home.record(name)?;
    let instance = record.server()?;
    let remote = sign_in(ssh, home, &record)?;
    match crate::alert::before_way_back(ssh, home, name) {
        // the programs go back whatever the watch answers: one that was not told reports them
        Announced::NoWatch | Announced::Told(_) | Announced::NotTold => {}
    }
    let outcome = run_without_files(&remote, &instance, Task::Back, only, rng, &mut settle_pause)?;
    // In any case, since a program that does not run any more cannot say whether there is a watch.
    // drop: without a watch these words start nothing; one that does not start again goes silent, and the other servers say so
    let _ = remote.run(&crate::alert::restart_words(&instance), 60);
    note_version(home, name, &remote, &instance);
    Ok(outcome)
}

/// Where a server is in a rollout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The programs are on their way to it.
    Updating,
    /// It runs the new programs; the run waits and asks its sites again before the others follow.
    Watching,
    /// It runs the new programs.
    Updated,
    /// It runs the new programs, and each of its sites has a user of its own now. The sites in `still` did not come again: the reason of each is in the status.
    Crossed { down: Option<u64>, still: Vec<String> },
    /// It ran them already.
    Current,
    /// The new programs failed there; the old ones run.
    RolledBack(Why),
    /// It had worked, and got its old programs back because another server failed.
    TakenBack,
    /// Nothing was changed there: the reason.
    Failed(String),
    /// The old programs do not run either.
    Broken(Why),
    /// It is not known what it runs: the reason. A person has to look at it.
    Unknown(String),
    /// The release has no program for it, or it did not say what it runs.
    NoProgram,
    /// The run ended before its turn.
    Skipped,
}

impl Step {
    /// The step as a line of the command line.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Step::Updating => "updating".to_string(),
            Step::Watching => "updated; its sites are asked once more".to_string(),
            Step::Updated => "updated".to_string(),
            Step::Crossed { down, still } => {
                let down = down.map_or_else(String::new, |seconds| format!(". The sites with an app were down for {seconds} seconds"));
                let still = if still.is_empty() { String::new() } else { format!(". Still down: {} (azproxy status says why)", still.join(", ")) };
                format!("updated, and each site has a user of its own now{down}{still}")
            }
            Step::Current => "up to date already".to_string(),
            Step::RolledBack(why) => format!("went back to the program of before: {}", why.text()),
            Step::TakenBack => "went back to the program of before, with the others".to_string(),
            Step::Failed(why) => format!("not changed: {why}"),
            Step::Broken(why) => format!("DOWN: the program of before does not run either: {}", why.text()),
            Step::Unknown(why) => format!("LOOK AT IT, it did not say what it runs: {why}"),
            Step::NoProgram => "not changed: the release has no program for it".to_string(),
            Step::Skipped => "not updated".to_string(),
        }
    }
}

/// The end of a rollout: each server with where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rollout {
    pub servers: Vec<(String, Step)>,
}

impl Rollout {
    /// Whether every server runs the release.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.servers.iter().all(|(_, step)| matches!(step, Step::Updated | Step::Crossed { .. } | Step::Current))
    }
}

/// What a rollout does to one server. The real one is [`Fleet`]; the tests have one in memory.
pub trait Hands {
    /// Brings the server to the release.
    ///
    /// # Errors
    ///
    /// A failure that left the server as it was. An end that is not known is no error but [`Outcome::Unknown`].
    fn upgrade(&mut self, name: &str) -> Result<Outcome, Failure>;

    /// Starts the kept programs of the server.
    ///
    /// # Errors
    ///
    /// A failure that left the server as it was.
    fn back(&mut self, name: &str) -> Result<Outcome, Failure>;

    /// Waits, then asks whether the server still runs well: `None`, or what is wrong. `sites` is what they answered at the end of
    /// the update.
    ///
    /// # Errors
    ///
    /// The server does not answer.
    fn watch(&mut self, name: &str, sites: &[SiteCheck]) -> Result<Option<Why>, Failure>;
}

/// The sites that answered before the crossing and give an error after it. An update that was stopped on the way does not know what they answered before, so
/// each error counts there.
fn still_down(sites: &[SiteCheck], down: Option<u64>) -> Vec<String> {
    let error = |code: u16| code == 0 || code >= 500;
    sites.iter().filter(|check| error(check.after) && (!error(check.before) || down.is_none())).map(|check| check.site.clone()).collect()
}

/// Brings `names` to a release: the first server that changes alone, then the others, each with a second look. The first failure
/// ends the run and takes every server that it changed back, also one whose end is not known. `on` hears of every step.
pub fn rollout(hands: &mut dyn Hands, names: &[String], on: &mut dyn FnMut(&str, &Step)) -> Rollout {
    let mut servers: Vec<(String, Step)> = Vec::new();
    let mut changed: Vec<String> = Vec::new();
    let mut failed = false;
    for name in names {
        if failed {
            servers.push((name.clone(), Step::Skipped));
            continue;
        }
        on(name, &Step::Updating);
        let step = match hands.upgrade(name) {
            Ok(Outcome::Unchanged) => Step::Current,
            Ok(Outcome::NoProgram) => Step::NoProgram,
            Ok(Outcome::Done(sites)) => {
                changed.push(name.clone());
                on(name, &Step::Watching);
                match hands.watch(name, &sites) {
                    Ok(None) => Step::Updated,
                    Ok(Some(why)) => Step::RolledBack(why),
                    Err(failure) => Step::Unknown(failure.message),
                }
            }
            Ok(Outcome::Crossed { sites, down }) => {
                changed.push(name.clone());
                on(name, &Step::Watching);
                match hands.watch(name, &sites) {
                    Ok(None) => Step::Crossed { down, still: still_down(&sites, down) },
                    Ok(Some(why)) => Step::RolledBack(why),
                    Err(failure) => Step::Unknown(failure.message),
                }
            }
            Ok(Outcome::Unknown { why }) => {
                changed.push(name.clone());
                Step::Unknown(why)
            }
            Ok(Outcome::RolledBack { why, .. }) => Step::RolledBack(why),
            Ok(Outcome::Broken { why }) => Step::Broken(why),
            Err(failure) => Step::Failed(failure.message),
        };
        // a server that failed its second look still runs the new programs: it goes back with the others
        failed = !matches!(step, Step::Updated | Step::Crossed { .. } | Step::Current | Step::NoProgram);
        if !failed {
            on(name, &step);
        }
        servers.push((name.clone(), step));
    }
    if failed {
        for name in changed.iter().rev() {
            let Some(at) = servers.iter().position(|(have, _)| have == name) else { continue };
            let was = servers[at].1.clone();
            servers[at].1 = match (hands.back(name), was) {
                (Ok(Outcome::Done(_)), Step::RolledBack(why)) => Step::RolledBack(why),
                (Ok(Outcome::Done(_)), Step::Unknown(why)) => Step::RolledBack(Why::Other(why)),
                (Ok(Outcome::Done(_)), _) => Step::TakenBack,
                (Ok(Outcome::Broken { why }), _) => Step::Broken(why),
                // the programs of before failed as well, and the new ones run again
                (Ok(Outcome::RolledBack { why, .. }), _) => Step::Unknown(format!("the programs of before did not run ({}), the new ones run again", why.text())),
                (Ok(Outcome::Unknown { why }), _) => Step::Unknown(why),
                (Ok(Outcome::Unchanged | Outcome::NoProgram | Outcome::Crossed { .. }), _) => Step::Unknown("the way back changed nothing".to_string()),
                // it runs well, and there is no way back from there
                (Err(failure), was @ Step::Crossed { .. }) if failure.code == "one-way" => was,
                (Err(failure), Step::Unknown(why)) => Step::Unknown(format!("{why}; {}", failure.message)),
                (Err(failure), _) => Step::Unknown(format!("the new programs still run: {}", failure.message)),
            };
        }
    }
    for (name, step) in &servers {
        if failed {
            on(name, step);
        }
    }
    Rollout { servers }
}

/// How long the second look may take: every site once.
const WATCH_SECONDS: u64 = SITE_SECONDS * (SITES_MOST.div_ceil(SITES_AT_ONCE) as u64) + 60;

/// How often the second look is tried when the server cannot be reached, or when a site does not answer as it did.
const WATCH_TIMES: u32 = 3;

/// The servers of this computer as [`Hands`].
pub struct Fleet<'a> {
    pub ssh: &'a dyn SshTransport,
    pub home: &'a Home,
    pub source: &'a ServerSource,
    pub release: &'a Release,
    /// How long a server runs before its second look.
    pub wait: Duration,
}

impl Hands for Fleet<'_> {
    fn upgrade(&mut self, name: &str) -> Result<Outcome, Failure> {
        upgrade(self.ssh, self.home, self.source, self.release, name, &mut OsRng)
    }

    fn back(&mut self, name: &str) -> Result<Outcome, Failure> {
        let only: Vec<String> = TRIPLES.iter().filter_map(|triple| self.release.file(Part::Proxy, triple)).map(|file| file.sha256.clone()).collect();
        roll_back_from(self.ssh, self.home, name, &only, &mut OsRng)
    }

    fn watch(&mut self, name: &str, sites: &[SiteCheck]) -> Result<Option<Why>, Failure> {
        std::thread::sleep(self.wait);
        // one lost connection is no reason to take a server back, and neither is one error of a site: the last answer counts
        let mut answer = watch(self.ssh, self.home, name, sites);
        for _ in 1..WATCH_TIMES {
            if !matches!(answer, Ok(Some(Why::Site(_))) | Err(_)) {
                break;
            }
            std::thread::sleep(self.wait);
            answer = watch(self.ssh, self.home, name, sites);
        }
        answer
    }
}

/// What `azproxy update` does with the servers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    /// Brings them to the newest release.
    Update,
    /// Says what each one runs, and changes nothing.
    Check,
    /// Starts the programs again that ran before the last update.
    Back,
}

impl Step {
    /// The word of the JSON output.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Step::Updating => "updating",
            Step::Watching => "watching",
            Step::Updated => "updated",
            Step::Crossed { .. } => "crossed",
            Step::Current => "current",
            Step::RolledBack(_) => "rolled-back",
            Step::TakenBack => "taken-back",
            Step::Failed(_) => "failed",
            Step::Broken(_) => "broken",
            Step::Unknown(_) => "unknown",
            Step::NoProgram => "no-program",
            Step::Skipped => "skipped",
        }
    }
}

/// How the programs of a server stand against a release, for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Way {
    /// Every program is the one of the release, or a newer one.
    Newest,
    /// `azproxy 0.3.1 -> 0.3.2, azrun 0.3.1 -> 0.3.2`.
    Forward(String),
    /// The release has no program for it, or it did not say what it runs.
    NoProgram,
    /// The release lacks files for its processor: the sentence with their names.
    Lacks(String),
    /// It did not answer.
    Silent(Failure),
}

impl Way {
    fn of(seen: Result<Seen, Failure>, release: &Release) -> Way {
        let seen = match seen {
            Ok(seen) => seen,
            Err(failure) => return Way::Silent(failure),
        };
        let lacks = seen.lacks(release);
        if !lacks.is_empty() {
            return Way::Lacks(release.lacks_text(&lacks, &seen.triple));
        }
        let mut steps = Vec::new();
        match seen.update {
            Update::Ended => {}
            Update::StoppedOnTheWay => steps.push("an update was stopped on the way and goes on".to_string()),
        }
        for (part, standing) in [(Part::Proxy, seen.standing(Part::Proxy, release)), (Part::Runner, seen.runner_standing(release))] {
            match (part, standing) {
                (_, Standing::Outdated) => {
                    let here = seen.part(part).and_then(|running| running.version.rsplit(' ').next()).filter(|version| !version.is_empty()).unwrap_or("?");
                    steps.push(if here == release.version { format!("{} {here} -> another build of {here}", part.bin()) } else { format!("{} {here} -> {}", part.bin(), release.version) });
                }
                // A server without the app runner has nothing to bring forward there; one without azproxy is not a server of ours yet.
                (_, Standing::Current | Standing::Newer) | (Part::Runner | Part::Engine | Part::Php, Standing::Absent) => {}
                (Part::Proxy, Standing::Absent) | (_, Standing::Unknown) => return Way::NoProgram,
            }
        }
        if steps.is_empty() { Way::Newest } else { Way::Forward(steps.join(", ")) }
    }

    const fn word(&self) -> &'static str {
        match self {
            Way::Newest => "current",
            Way::Forward(_) => "outdated",
            Way::NoProgram => "no-program",
            Way::Lacks(_) => "file-missing",
            Way::Silent(_) => "no-answer",
        }
    }

    fn text(&self, release: &Release) -> String {
        match self {
            Way::Newest => format!("up to date ({})", release.version),
            Way::Forward(steps) => steps.clone(),
            Way::NoProgram => format!("the release {} has no program for it", release.version),
            Way::Lacks(words) => words.clone(),
            Way::Silent(failure) => format!("no answer: {}", failure.message),
        }
    }
}

/// `azproxy update [NAME... | --network NAME] [--check | --rollback]`, for the servers `names`. With `json` the lines go to `err` and one object with
/// a row for each server to `out`.
///
/// # Errors
///
/// No server at all (2), a release that cannot be read or needs a newer program, the output (74).
#[allow(clippy::too_many_arguments)]
pub fn command(ssh: &dyn SshTransport, home: &Home, source: &ServerSource, names: &[String], wish: Wish, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let say = |out: &mut dyn Write, line: String| out.write_all(line.as_bytes()).map_err(|error| Failure::io("the output", &error));
    let row = |name: &str, state: &str, text: &str| serde_json::json!({ "name": name, "state": state, "message": text });
    let wide = names.iter().map(|name| name.len()).max().unwrap_or(0);
    if names.is_empty() {
        return Err(Failure::new(exit::REFUSED, "no-proxies", "there is no server to update. Add one: azproxy install USER@HOST"));
    }
    if wish == Wish::Back {
        let (mut worst, mut rows) = (exit::OK, Vec::new());
        for name in names {
            let step = match roll_back_now(ssh, home, name) {
                Ok(Outcome::Done(_)) => Step::TakenBack,
                Ok(Outcome::RolledBack { why, .. }) => Step::Failed(format!("the programs of before did not run ({}), the new ones run again", why.text())),
                Ok(Outcome::Broken { why }) => Step::Broken(why),
                Ok(Outcome::Unknown { why }) => Step::Unknown(why),
                Ok(Outcome::Unchanged | Outcome::NoProgram | Outcome::Crossed { .. }) => Step::Failed("there was nothing to go back to".to_string()),
                Err(failure) => {
                    worst = failure.exit;
                    Step::Failed(failure.message)
                }
            };
            if step != Step::TakenBack && worst == exit::OK {
                worst = exit::FAILED;
            }
            let text = if step == Step::TakenBack { "the programs of before run again".to_string() } else { step.text() };
            say(if json { &mut *err } else { &mut *out }, format!("{name:<wide$}  {text}\n"))?;
            rows.push(row(name, step.word(), &text));
        }
        if json {
            say(out, crate::json::pretty(&serde_json::json!({ "servers": rows })))?;
        } else {
            say(out, "Next: azproxy status\n".to_string())?;
        }
        return Ok(worst);
    }
    let release = newest(source)?;
    let ways: Vec<(&String, Way)> = names.iter().map(|name| (name, Way::of(look(ssh, home, name), &release))).collect();
    let silent = ways.iter().find_map(|(_, way)| if let Way::Silent(failure) = way { Some(failure.exit) } else { None });
    let waits = ways.iter().any(|(_, way)| matches!(way, Way::Forward(_)));
    for (name, way) in &ways {
        say(if json { &mut *err } else { &mut *out }, format!("{name:<wide$}  {}\n", way.text(&release)))?;
    }
    // One server that would stay behind stops the run before the first one changes: the servers of a network run one release.
    let lacks: Vec<&str> = ways.iter().filter(|(_, way)| matches!(way, Way::Lacks(_))).map(|(name, _)| name.as_str()).collect();
    if wish == Wish::Update && !lacks.is_empty() {
        if json {
            let rows: Vec<_> = ways.iter().map(|(name, way)| row(name, way.word(), &way.text(&release))).collect();
            say(out, crate::json::pretty(&serde_json::json!({ "release": release.version, "servers": rows })))?;
        } else {
            say(out, format!("No server was changed, because {} would stay behind. To update the others alone, name them: azproxy update NAME...\n", lacks.join(", ")))?;
        }
        return Ok(exit::REFUSED);
    }
    if wish == Wish::Check || !waits {
        if json {
            let rows: Vec<_> = ways.iter().map(|(name, way)| row(name, way.word(), &way.text(&release))).collect();
            say(out, crate::json::pretty(&serde_json::json!({ "release": release.version, "servers": rows })))?;
        } else if waits {
            say(out, "Next: azproxy update\n".to_string())?;
        }
        return Ok(silent.unwrap_or(exit::OK));
    }
    release.usable()?;
    // A server that is down when the run begins stops nobody: it is told apart from one that fails in the middle of it.
    let turn: Vec<String> = ways.iter().filter(|(_, way)| matches!(way, Way::Forward(_))).map(|(name, _)| (*name).clone()).collect();
    let mut hands = Fleet { ssh, home, source, release: &release, wait: CANARY_WAIT };
    let done = rollout(&mut hands, &turn, &mut |name, step| {
        // drop: a reader that went away ends no update that is under way
        let _ = writeln!(err, "{name:<wide$}  {}", step.text());
    });
    if json {
        let rows: Vec<_> = ways
            .iter()
            .map(|(name, way)| match done.servers.iter().find(|(server, _)| server == *name) {
                Some((_, step)) => row(name, step.word(), &step.text()),
                None => row(name, way.word(), &way.text(&release)),
            })
            .collect();
        say(out, crate::json::pretty(&serde_json::json!({ "release": release.version, "servers": rows })))?;
    } else if done.complete() {
        say(out, format!("{} of {} servers run {}\nNext: azproxy status\n", names.len() - ways.iter().filter(|(_, way)| matches!(way, Way::Silent(_) | Way::NoProgram | Way::Lacks(_))).count(), names.len(), release.version))?;
    } else {
        say(out, format!("{} is not on every server: the line of each one says what it runs\nNext: azproxy status\n", release.version))?;
    }
    Ok(if done.complete() { silent.unwrap_or(exit::OK) } else { exit::FAILED })
}

/// The script of the second look: the service is active and was not started again since the update, and each site is asked once
/// more. The service is looked at last: a program that falls over with the first visitors is seen.
fn watch_script(instance: &Instance) -> String {
    format!(
        r#"set -u
{privilege}BIN={binary}
CONF={config}
ROOT={root}
HOST=$($SUDO sed -n 's/^bind //p' "$CONF" | head -n 1)
PORT=$($SUDO sed -n 's/^port //p' "$CONF" | head -n 1)
case "$HOST" in 0.0.0.0) HOST=127.0.0.1 ;; '::') HOST='::1' ;; esac
N=0
for S in $($SUDO ls -1 "$ROOT/sites" 2>/dev/null | grep -E '^[a-z0-9][a-z0-9.-]*$' | head -n {SITES_MOST}); do
  ( C=$("$BIN" probe --host "$HOST" --port "$PORT" --site "$S" --seconds {SITE_SECONDS} 2>/dev/null | sed -n 's/^AZ-HTTP=//p'); echo "SITE=$S ${{C:-0}}" ) &
  N=$((N + 1))
  if [ "$N" -ge {SITES_AT_ONCE} ]; then wait; N=0; fi
done
wait
echo "RESTARTS=$({query} show -p NRestarts --value {service} 2>/dev/null)"
echo "SERVICE=$({query} is-active {service} 2>/dev/null)"
"#,
        privilege = instance.privilege(),
        binary = instance.binary(),
        config = instance.config_path(),
        root = instance.root_word(),
        query = query_of(instance),
        service = instance.service(),
    )
}

/// Asks the server of `name` and its sites whether they answer: `None` when they do. A site counts as gone when it answered at the
/// end of the update (`sites`) and gives no answer now, or one that says that the server does not have it (421), or an error of the server
/// (500 and up) where it had a page.
///
/// # Errors
///
/// A failure of the connection.
pub fn watch(ssh: &dyn SshTransport, home: &Home, name: &str, sites: &[SiteCheck]) -> Result<Option<Why>, Failure> {
    let record = home.record(name)?;
    let instance = record.server()?;
    let output = sign_in(ssh, home, &record)?.run_ok(&watch_script(&instance), WATCH_SECONDS, "asking the sites")?;
    Ok(wrong_in(&output, &instance, sites))
}

/// Reads the answer of [`watch_script`].
fn wrong_in(output: &Output, instance: &Instance, sites: &[SiteCheck]) -> Option<Why> {
    let restarts = pick(output, "RESTARTS").and_then(|text| text.trim().parse::<u32>().ok()).unwrap_or(0);
    if pick(output, "SERVICE").as_deref() != Some("active") || restarts > 0 {
        return Some(Why::Service(instance.service()));
    }
    let gone = |(site, code): &(&str, &str)| {
        let Some(known) = sites.iter().find(|known| known.site == *site) else { return false };
        let silent = ["0", "421"].contains(code);
        let error = known.after < 500 && code.parse::<u16>().is_ok_and(|code| code >= 500);
        known.after != 0 && known.after != 421 && (silent || error)
    };
    values(&output.stdout, "SITE", 300).into_iter().filter_map(|line| line.rsplit_once(' ')).find(gone).map(|(site, _)| Why::Site(site.to_string()))
}

#[cfg(test)]
#[path = "upgrade_test.rs"]
mod tests;
