//! Bringing servers to a release, and back.
//!
//! [`upgrade`] changes one server in one script that runs there to its end even when the connection is lost: the programs are
//! checked, the ones that run are kept beside the new ones (`FILE.prev`), the services restart, and every site of the proxy is
//! asked before and after. A site that answered before and does not answer now, a service that is not active or that starts
//! again and again, brings the kept programs back in the same script. The settings, the keys and the pages are not touched.
//!
//! [`rollout`] does it for the servers of a network: one server first (the canary), a wait, a second look with requests to its
//! sites, then the others one after the other. The first server that fails ends the run, and every server that the run had
//! changed gets its old programs back, so that the network runs one build.
//!
//! [`roll_back`] starts the kept programs of a server again. What ran until then is not kept: an update brings it again.

use std::{io::Write, path::PathBuf, time::Duration};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{text::hex, Suite};
use azrun::unit::Names;
use azul_crypto::{rng::OsRng, Rng};
use azworkspace_core::{
    ssh::{Output, SshTransport},
    stalwart_plan::{sh_quote, values},
};

use crate::{
    app_install::ENGINE_PATH,
    fleet::{look, look_at, query_of, sign_in, Seen, Standing, SITES_MOST},
    home::Home,
    install::{elf_arch, elf_interpreter, BINARY_MAX},
    random::hex_token,
    remote::{pick, Remote},
    server_program::{newest, program, Part, Release, ServerSource},
    unit::{Instance, Mode},
};

/// How long the script on the server may run: two rounds of requests to every site, two restarts, and the way back.
pub const UPGRADE_SECONDS: u64 = 900;

/// How long a site may take to answer, in seconds: an app that starts with the first request needs a while.
pub const SITE_SECONDS: u64 = 60;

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
    /// The server had the programs already.
    Unchanged,
    /// The new programs failed, for the reason `why`; the old ones run again.
    RolledBack { why: Why, sites: Vec<SiteCheck> },
    /// The new programs failed, and the old ones do not answer either. A person has to look at the server.
    Broken { why: Why },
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
}

/// The script for one server. `stage` holds the programs of `sent`, each under its own name.
///
/// # Errors
///
/// A usage failure (64) for an instance that has no runner names.
fn script(task: Task, stage: &str, sent: &[Sent], instance: &Instance) -> Result<String, Failure> {
    let names = Names::new(instance.name()).map_err(Failure::usage)?;
    let want = |part: Part| sent.iter().find(|one| one.part == part).map_or_else(String::new, |one| one.sha256.clone());
    let runner_unit = format!("/etc/systemd/system/{}", names.service());
    let (runner_bin, runner_unit) = match instance.mode() {
        Mode::System => (azrun::unit::BINARY_PATH, runner_unit),
        Mode::User => ("", String::new()),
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
SOCKET={socket}
WANT_PROXY='{want_proxy}'
WANT_RUNNER='{want_runner}'
TASK={task}
PROBE=''
SITES=''
RUNNER=0
DONE_FILES=''
sha() {{ $SUDO sha256sum "$1" 2>/dev/null | awk '{{ print $1 }}'; }}
runs() {{ P=$({query} show -p MainPID --value "$1" 2>/dev/null); if [ -n "$P" ] && [ "$P" != 0 ]; then sha "/proc/$P/exe"; else sha "$2"; fi; }}
keep() {{ $SUDO cp -p -- "$1" "$1.keep" && $SUDO mv -f -- "$1.keep" "$1.prev"; }}
place() {{ $SUDO install -m "$3" "$1" "$2.new" && $SUDO mv -f -- "$2.new" "$2"; }}
swap() {{
  $SUDO test -f "$1.prev" || return 0
  $SUDO mv -f -- "$1" "$1.other" && $SUDO mv -f -- "$1.prev" "$1" && $SUDO mv -f -- "$1.other" "$1.prev"
}}
ask() {{
  mkdir -p "$1"
  for S in $SITES; do
    ( "$PROBE" probe --host "$HOST" --port "$PORT" --site "$S" --seconds {SITE_SECONDS} 2>/dev/null | sed -n 's/^AZ-HTTP=//p' > "$1/$S" ) &
  done
  wait
}}
code() {{ C=$(cat "$1/$2" 2>/dev/null); echo "${{C:-0}}"; }}
# BEFORE AFTER: a page or a redirect stays one (421 is a site that is gone), any other answer stays an answer; what gave none before is not asked for
same() {{
  if [ "$1" -ge 200 ] && [ "$1" -lt 400 ]; then [ "$2" -ge 200 ] && [ "$2" -lt 400 ]
  elif [ "$1" -gt 0 ] && [ "$1" -lt 500 ]; then [ "$2" -gt 0 ] && [ "$2" -lt 500 ]
  fi
}}
answers() {{ [ -n "$("$PROBE" probe --host "$HOST" --port "$PORT" 2>/dev/null | sed -n 's/^AZ-HTTP=//p')" ]; }}
up() {{
  for _ in $(seq 1 30); do
    if [ "$({query} is-active "$1" 2>/dev/null)" = active ]; then break; fi
    sleep 1
  done
  P1=$({query} show -p MainPID --value "$1" 2>/dev/null)
  sleep 3
  [ "$({query} is-active "$1" 2>/dev/null)" = active ] && [ "$P1" = "$({query} show -p MainPID --value "$1" 2>/dev/null)" ]
}}
start() {{
  {systemctl} daemon-reload
  if [ "$RUNNER" = 1 ]; then {systemctl} restart "$RSERVICE"; fi
  {systemctl} restart "$SERVICE"
}}
healthy() {{
  if [ "$RUNNER" = 1 ]; then
    if ! up "$RSERVICE"; then WHY="service $RSERVICE"; return 1; fi
    for _ in $(seq 1 20); do if $SUDO test -S "$SOCKET"; then break; fi; sleep 1; done
    if ! $SUDO test -S "$SOCKET"; then WHY="service $RSERVICE"; return 1; fi
  fi
  if ! up "$SERVICE"; then WHY="service $SERVICE"; return 1; fi
  if ! answers; then WHY="service $SERVICE"; return 1; fi
  for ROUND in 1 2 3; do
    ask "$STAGE/after"
    WHY=''
    for S in $SITES; do
      if ! same "$(code "$STAGE/before" "$S")" "$(code "$STAGE/after" "$S")"; then WHY="site $S"; fi
    done
    [ -n "$WHY" ] || return 0
    sleep 3
  done
  return 1
}}
main() {{
  if ! $SUDO test -x "$BIN" || ! $SUDO test -f "$CONF"; then echo 'AZ-ERROR=not-installed'; return 40; fi
  exec 8< "$CONF"
  if command -v flock >/dev/null 2>&1 && ! flock -n 8; then echo 'AZ-ERROR=busy'; return 47; fi
  if [ -n "$RUNIT" ] && $SUDO test -f "$RUNIT" && $SUDO test -x "$RBIN"; then RUNNER=1; fi
  for F in azproxy azrun; do
    if [ "$F" = azproxy ]; then WANT=$WANT_PROXY; else WANT=$WANT_RUNNER; fi
    [ -n "$WANT" ] || continue
    if [ "$(sha256sum "$STAGE/$F" | awk '{{ print $1 }}')" != "$WANT" ]; then echo 'AZ-ERROR=checksum'; return 41; fi
    chmod 0755 "$STAGE/$F"
    if ! "$STAGE/$F" version >/dev/null 2>&1; then echo 'AZ-ERROR=binary-does-not-run'; return 42; fi
  done
  if [ "$TASK" = upgrade ]; then
    if [ -z "$WANT_PROXY" ] || [ "$(runs "$SERVICE" "$BIN")" = "$WANT_PROXY" ]; then WANT_PROXY=''; fi
    if [ "$RUNNER" = 0 ] || [ -z "$WANT_RUNNER" ] || [ "$(runs "$RSERVICE" "$RBIN")" = "$WANT_RUNNER" ]; then WANT_RUNNER=''; fi
    if [ -z "$WANT_PROXY$WANT_RUNNER" ]; then echo 'AZ-RESULT=unchanged'; return 0; fi
  else
    if ! $SUDO test -x "$BIN.prev" && ! {{ [ "$RUNNER" = 1 ] && $SUDO test -x "$RBIN.prev"; }}; then echo 'AZ-ERROR=nothing-kept'; return 48; fi
  fi
  if [ -x "$STAGE/azproxy" ]; then PROBE="$STAGE/azproxy"; else cp "$BIN" "$STAGE/probe" && PROBE="$STAGE/probe"; fi
  HOST=$($SUDO sed -n 's/^bind //p' "$CONF" | head -n 1)
  PORT=$($SUDO sed -n 's/^port //p' "$CONF" | head -n 1)
  case "$HOST" in 0.0.0.0) HOST=127.0.0.1 ;; '::') HOST='::1' ;; esac
  # the new program asks the questions: one that cannot ask the proxy that runs now is not put in its place
  if [ "$({query} is-active "$SERVICE" 2>/dev/null)" = active ] && ! answers; then echo 'AZ-ERROR=probe'; return 42; fi
  SITES=$($SUDO ls -1 "$ROOT/sites" 2>/dev/null | grep -E '^[a-z0-9.-]+$' | head -n {SITES_MOST})
  ask "$STAGE/before"
  if [ "$TASK" = upgrade ]; then
    if [ -n "$WANT_PROXY" ]; then
      if [ "$(sha "$BIN")" != "$WANT_PROXY" ]; then
        keep "$BIN" && place "$STAGE/azproxy" "$BIN" 0755 || {{ echo 'AZ-ERROR=disk'; return 49; }}
      fi
      $SUDO "$BIN" print-unit --root "$ROOT"{instance_flag} > "$STAGE/unit" 2>/dev/null
      if [ -s "$STAGE/unit" ] && ! $SUDO cmp -s "$STAGE/unit" "$UNIT"; then keep "$UNIT" && place "$STAGE/unit" "$UNIT" 0644; else $SUDO rm -f -- "$UNIT.prev"; fi
    fi
    if [ -n "$WANT_RUNNER" ]; then
      if [ "$(sha "$RBIN")" != "$WANT_RUNNER" ]; then
        keep "$RBIN" && place "$STAGE/azrun" "$RBIN" 0755 || {{ if [ -n "$WANT_PROXY" ]; then swap "$BIN"; swap "$UNIT"; fi; echo 'AZ-ERROR=disk'; return 49; }}
      fi
      $SUDO "$RBIN" print-unit{instance_flag} --engine {ENGINE_PATH} > "$STAGE/runit" 2>/dev/null
      if [ -s "$STAGE/runit" ] && ! $SUDO cmp -s "$STAGE/runit" "$RUNIT"; then keep "$RUNIT" && place "$STAGE/runit" "$RUNIT" 0644; else $SUDO rm -f -- "$RUNIT.prev"; fi
    fi
  else
    if $SUDO test -x "$BIN.prev"; then WANT_PROXY=back; swap "$BIN"; swap "$UNIT"; fi
    if [ "$RUNNER" = 1 ] && $SUDO test -x "$RBIN.prev"; then WANT_RUNNER=back; swap "$RBIN"; swap "$RUNIT"; fi
  fi
  start
  if healthy; then
    echo 'AZ-RESULT=done'
    # what was taken back is not kept: a second rollback never starts it, an update brings it again
    if [ "$TASK" = back ]; then
      if [ -n "$WANT_PROXY" ]; then $SUDO rm -f -- "$BIN.prev" "$UNIT.prev"; fi
      if [ -n "$WANT_RUNNER" ]; then $SUDO rm -f -- "$RBIN.prev" "$RUNIT.prev"; fi
    fi
  else
    echo "AZ-WHY=$WHY"
    for S in $SITES; do echo "AZ-SITE=$S $(code "$STAGE/before" "$S") $(code "$STAGE/after" "$S")"; done
    SITES_SAID=1
    if [ -n "$WANT_PROXY" ]; then swap "$BIN"; swap "$UNIT"; fi
    if [ -n "$WANT_RUNNER" ]; then swap "$RBIN"; swap "$RUNIT"; fi
    # a program that failed is not kept: a rollback never starts it
    if [ "$TASK" = upgrade ]; then
      if [ -n "$WANT_PROXY" ]; then $SUDO rm -f -- "$BIN.prev" "$UNIT.prev"; fi
      if [ -n "$WANT_RUNNER" ]; then $SUDO rm -f -- "$RBIN.prev" "$RUNIT.prev"; fi
    fi
    start
    if healthy; then echo 'AZ-RESULT=back'; else echo 'AZ-RESULT=broken'; fi
  fi
  if [ -z "${{SITES_SAID:-}}" ]; then for S in $SITES; do echo "AZ-SITE=$S $(code "$STAGE/before" "$S") $(code "$STAGE/after" "$S")"; done; fi
  echo "VERSION=$("$BIN" version 2>/dev/null | head -n 1)"
  return 0
}}
umask 077
mkdir -p "$STAGE"
trap '' HUP PIPE
RC=0
main > "$STAGE/said" 2> "$STAGE/errors" < /dev/null || RC=$?
cat "$STAGE/said"
sed -n 's/^AZ-ERROR=/AZ-ERROR=/p' "$STAGE/said" >&2
rm -rf -- "$STAGE"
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
        socket = names.socket(),
        want_proxy = want(Part::Proxy),
        want_runner = want(Part::Runner),
        task = match task {
            Task::Upgrade => "upgrade",
            Task::Back => "back",
        },
        query = query_of(instance),
        systemctl = instance.systemctl(),
        instance_flag = instance.instance_flag(),
    ))
}

/// Reads the answer of [`script`].
fn outcome_of(output: &Output) -> Result<Outcome, Failure> {
    if output.code != 0 {
        return Err(match pick(output, "AZ-ERROR").as_deref() {
            Some("busy") => Failure::new(exit::TRY_LATER, "server-busy", "another update runs on the server"),
            Some("nothing-kept") => Failure::new(exit::REFUSED, "nothing-kept", "the server keeps no older program to go back to"),
            Some("probe") => Failure::new(exit::FAILED, "probe", "the new program cannot ask the proxy that runs: nothing was changed"),
            Some("disk") => Failure::new(exit::FAILED, "disk", "the program could not be written on the server (is its disk full?)"),
            _ => crate::remote::script_failure(output, "updating"),
        });
    }
    let sites = values(&output.stdout, "AZ-SITE", 300)
        .into_iter()
        .take(SITES_MOST)
        .filter_map(|line| {
            let mut words = line.split(' ');
            Some(SiteCheck { site: words.next()?.to_string(), before: words.next()?.parse().ok()?, after: words.next()?.parse().ok()? })
        })
        .collect();
    let why = || Why::read(&pick(output, "AZ-WHY").unwrap_or_default());
    match pick(output, "AZ-RESULT").as_deref() {
        Some("done") => Ok(Outcome::Done(sites)),
        Some("unchanged") => Ok(Outcome::Unchanged),
        Some("back") => Ok(Outcome::RolledBack { why: why(), sites }),
        Some("broken") => Ok(Outcome::Broken { why: why() }),
        _ => Err(Failure::new(exit::FAILED, "no-result", "the server did not say how the update ended: look at it again")),
    }
}

/// The program `part` of the release for the server, checked for its CPU and for being static.
fn checked_program(source: &ServerSource, release: &Release, part: Part, triple: &str) -> Result<(PathBuf, String), Failure> {
    let file = program(source, release, part, triple)?;
    let bytes = perm::read_capped(&file, BINARY_MAX)?;
    let arch = elf_arch(&bytes)?;
    if !triple.starts_with(arch) {
        return Err(Failure::new(exit::REFUSED, "wrong-cpu", format!("the release has a program for {arch} where the server needs {triple}")));
    }
    if let Some(loader) = elf_interpreter(&bytes) {
        return Err(Failure::new(exit::REFUSED, "not-static", format!("{} of the release needs the C library of the system ({loader})", part.bin())));
    }
    Ok((file, hex(&Suite::V1.digest(&[&bytes]))))
}

/// The version of the program of a record, after a change: what the server says it runs now.
fn note_version(home: &Home, name: &str, remote: &Remote<'_>, instance: &Instance) -> Result<Seen, Failure> {
    let seen = look_at(remote, instance)?;
    if let Some(running) = &seen.azproxy {
        let mut record = home.record(name)?;
        record.version.clone_from(&running.version);
        home.save_record(&record)?;
    }
    Ok(seen)
}

/// Refuses a release that this program is too old for.
fn usable(release: &Release) -> Result<(), Failure> {
    if release.needs_newer() {
        return Err(Failure::new(exit::REFUSED, "needs-newer", format!("the release {} needs a newer azproxy on this computer: update this program first", release.version)));
    }
    Ok(())
}

/// Brings the programs of the proxy `name` to `release`: azproxy, and azrun when the server has it.
///
/// # Errors
///
/// A failure of the connection, of the release, or of the copy. Once the programs are on the server the answer is an [`Outcome`].
pub fn upgrade(ssh: &dyn SshTransport, home: &Home, source: &ServerSource, release: &Release, name: &str, rng: &mut dyn Rng) -> Result<Outcome, Failure> {
    usable(release)?;
    let record = home.record(name)?;
    let instance = record.server()?;
    let remote = sign_in(ssh, home, &record)?;
    let seen = look_at(&remote, &instance)?;
    let mut files = Vec::new();
    for part in [Part::Proxy, Part::Runner] {
        if seen.standing(part, release) == Standing::Outdated {
            files.push((part, checked_program(source, release, part, &seen.triple)?));
        }
    }
    if files.is_empty() {
        return Ok(Outcome::Unchanged);
    }
    let stage = format!("/tmp/azlin-stage.upgrade-{}", hex_token(rng, 8)?);
    remote.run_ok(&format!("umask 077; mkdir -m 0700 {}\n", sh_quote(&stage)), 60, "making a folder for the programs")?;
    for (part, (file, _)) in &files {
        if let Err(failure) = remote.copy(file, &format!("{stage}/{}", part.bin())) {
            let _ = remote.run(&format!("rm -rf -- {}\n", sh_quote(&stage)), 60);
            return Err(failure);
        }
    }
    let sent: Vec<Sent> = files.iter().map(|(part, (_, sha256))| Sent { part: *part, sha256: sha256.clone() }).collect();
    let outcome = match remote.run(&script(Task::Upgrade, &stage, &sent, &instance)?, UPGRADE_SECONDS) {
        Ok(output) => outcome_of(&output)?,
        // the script runs on without the connection: what it did is read when it is done
        Err(lost) => {
            let seen = settled(&remote, &instance, &stage).ok_or(lost)?;
            if seen.outdated(release) {
                Outcome::RolledBack { why: Why::Other("the connection was lost".to_string()), sites: Vec::new() }
            } else {
                Outcome::Done(Vec::new())
            }
        }
    };
    note_version(home, name, &remote, &instance)?;
    Ok(outcome)
}

/// How often, and how many times, a server whose connection was lost is asked whether its script is done.
const SETTLE_EVERY: Duration = Duration::from_secs(10);
const SETTLE_TIMES: u32 = 60;

/// Waits for the end of a script whose connection was lost (it takes its stage folder away as its last act), and looks at the
/// server. `None` when the server does not answer in that time.
fn settled(remote: &Remote<'_>, instance: &Instance, stage: &str) -> Option<Seen> {
    for _ in 0..SETTLE_TIMES {
        std::thread::sleep(SETTLE_EVERY);
        let Ok(output) = remote.run(&format!("if [ -d {} ]; then echo 'RUNS=1'; else echo 'RUNS=0'; fi\n", sh_quote(stage)), 30) else { continue };
        if pick(&output, "RUNS").as_deref() == Some("0") {
            return look_at(remote, instance).ok();
        }
    }
    None
}

/// Starts the kept programs of the proxy `name` again. A second call has nothing to start.
///
/// # Errors
///
/// A failure of the connection; (2, `nothing-kept`) when the server keeps no program.
pub fn roll_back_now(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Outcome, Failure> {
    roll_back(ssh, home, name, &mut OsRng)
}

/// [`roll_back_now`] with the random source handed in.
///
/// # Errors
///
/// As [`roll_back_now`].
pub fn roll_back(ssh: &dyn SshTransport, home: &Home, name: &str, rng: &mut dyn Rng) -> Result<Outcome, Failure> {
    let record = home.record(name)?;
    let instance = record.server()?;
    let remote = sign_in(ssh, home, &record)?;
    let stage = format!("/tmp/azlin-stage.upgrade-{}", hex_token(rng, 8)?);
    let outcome = outcome_of(&remote.run(&script(Task::Back, &stage, &[], &instance)?, UPGRADE_SECONDS)?)?;
    note_version(home, name, &remote, &instance)?;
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
    /// The run ended before its turn.
    Skipped,
}

impl Step {
    /// The step as a line of the command line.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Step::Updating => "updating".to_string(),
            Step::Watching => "updated; its sites are asked again before the others follow".to_string(),
            Step::Updated => "updated".to_string(),
            Step::Current => "up to date already".to_string(),
            Step::RolledBack(why) => format!("rolled back: {}", why.text()),
            Step::TakenBack => "rolled back with the others".to_string(),
            Step::Failed(why) => format!("not changed: {why}"),
            Step::Broken(why) => format!("DOES NOT ANSWER after the rollback: {}", why.text()),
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
        self.servers.iter().all(|(_, step)| matches!(step, Step::Updated | Step::Current))
    }
}

/// What a rollout does to one server. The real one is [`Fleet`]; the tests have one in memory.
pub trait Hands {
    /// Brings the server to the release.
    ///
    /// # Errors
    ///
    /// A failure before anything was changed there.
    fn upgrade(&mut self, name: &str) -> Result<Outcome, Failure>;

    /// Starts the kept programs of the server.
    ///
    /// # Errors
    ///
    /// A failure that left the server as it was.
    fn back(&mut self, name: &str) -> Result<Outcome, Failure>;

    /// Waits, then asks whether the server still runs well: `None`, or what is wrong.
    ///
    /// # Errors
    ///
    /// The server does not answer.
    fn watch(&mut self, name: &str) -> Result<Option<Why>, Failure>;
}

/// Brings `names` to a release: the first server that changes alone, then the others. The first failure ends the run and takes
/// every server that it changed back. `on` hears of every step.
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
            Ok(Outcome::Done(_)) => {
                let first = changed.is_empty();
                changed.push(name.clone());
                // one server alone is no canary: its sites were asked already
                if first && names.len() > 1 {
                    on(name, &Step::Watching);
                    match hands.watch(name) {
                        Ok(None) => Step::Updated,
                        Ok(Some(why)) => Step::RolledBack(why),
                        Err(failure) => Step::RolledBack(Why::Other(failure.message)),
                    }
                } else {
                    Step::Updated
                }
            }
            Ok(Outcome::RolledBack { why, .. }) => Step::RolledBack(why),
            Ok(Outcome::Broken { why }) => Step::Broken(why),
            Err(failure) => Step::Failed(failure.message),
        };
        // a canary that failed its second look still runs the new programs: it goes back with the others
        failed = !matches!(step, Step::Updated | Step::Current);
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
                (Ok(Outcome::Done(_) | Outcome::Unchanged), Step::RolledBack(why)) => Step::RolledBack(why),
                (Ok(Outcome::Done(_) | Outcome::Unchanged), _) => Step::TakenBack,
                (Ok(Outcome::RolledBack { why, .. } | Outcome::Broken { why }), _) => Step::Broken(why),
                (Err(failure), _) => Step::Broken(Why::Other(failure.message)),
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

/// The servers of this computer as [`Hands`].
pub struct Fleet<'a> {
    pub ssh: &'a dyn SshTransport,
    pub home: &'a Home,
    pub source: &'a ServerSource,
    pub release: &'a Release,
    /// How long the first server runs before its second look.
    pub wait: Duration,
}

impl Hands for Fleet<'_> {
    fn upgrade(&mut self, name: &str) -> Result<Outcome, Failure> {
        upgrade(self.ssh, self.home, self.source, self.release, name, &mut OsRng)
    }

    fn back(&mut self, name: &str) -> Result<Outcome, Failure> {
        roll_back(self.ssh, self.home, name, &mut OsRng)
    }

    fn watch(&mut self, name: &str) -> Result<Option<Why>, Failure> {
        std::thread::sleep(self.wait);
        watch(self.ssh, self.home, name)
    }
}

/// `azproxy update --network NAME [--check | --rollback]`.
///
/// # Errors
///
/// A network that is not there (2), a release that cannot be read or needs a newer program, the output (74).
#[allow(clippy::too_many_arguments)]
pub fn command(ssh: &dyn SshTransport, home: &Home, source: &ServerSource, network: &str, check: bool, back: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let say = |out: &mut dyn Write, line: String| out.write_all(line.as_bytes()).map_err(|error| Failure::io("the output", &error));
    let members = home.network(network)?.members;
    if back {
        let mut worst = exit::OK;
        for name in &members {
            let line = match roll_back_now(ssh, home, name) {
                Ok(Outcome::Done(_) | Outcome::Unchanged) => format!("{name}: the programs of before run again\n"),
                Ok(Outcome::RolledBack { why, .. } | Outcome::Broken { why }) => {
                    worst = exit::FAILED;
                    format!("{name}: {}\n", why.text())
                }
                Err(failure) => {
                    worst = failure.exit;
                    format!("{name}: {}\n", failure.message)
                }
            };
            say(out, line)?;
        }
        return Ok(worst);
    }
    let release = newest(source)?;
    if !check {
        usable(&release)?;
    }
    if check {
        say(out, format!("the newest release is {} (serial {})\n", release.version, release.serial))?;
        for name in &members {
            let line = match look(ssh, home, name) {
                Err(failure) => failure.message,
                Ok(seen) => [Part::Proxy, Part::Runner]
                    .into_iter()
                    .filter_map(|part| Some((seen.part(part)?, seen.standing(part, &release))))
                    .map(|(running, standing)| {
                        let word = match standing {
                            Standing::Current => "up to date",
                            Standing::Outdated => "out of date",
                            Standing::Absent | Standing::Unknown => "not in the release",
                        };
                        format!("{} ({}) {word}", running.version, running.sha256.get(..8).unwrap_or("?"))
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            say(out, format!("{name}: {line}\n"))?;
        }
        return Ok(exit::OK);
    }
    let mut hands = Fleet { ssh, home, source, release: &release, wait: CANARY_WAIT };
    let done = rollout(&mut hands, &members, &mut |name, step| {
        let _ = writeln!(err, "{name}: {}", step.text());
    });
    if done.complete() {
        say(out, format!("{network} runs {}\n", release.version))?;
        return Ok(exit::OK);
    }
    say(out, format!("the update of {network} was stopped; its servers run what they ran before, unless a line above says otherwise\n"))?;
    Ok(exit::FAILED)
}

/// The script of the second look: the services are active, and each site is asked once more.
fn watch_script(instance: &Instance) -> String {
    format!(
        r#"set -u
{privilege}BIN={binary}
CONF={config}
ROOT={root}
echo "SERVICE=$({query} is-active {service} 2>/dev/null)"
HOST=$($SUDO sed -n 's/^bind //p' "$CONF" | head -n 1)
PORT=$($SUDO sed -n 's/^port //p' "$CONF" | head -n 1)
case "$HOST" in 0.0.0.0) HOST=127.0.0.1 ;; '::') HOST='::1' ;; esac
for S in $($SUDO ls -1 "$ROOT/sites" 2>/dev/null | grep -E '^[a-z0-9.-]+$' | head -n {SITES_MOST}); do
  ( C=$("$BIN" probe --host "$HOST" --port "$PORT" --site "$S" --seconds {SITE_SECONDS} 2>/dev/null | sed -n 's/^AZ-HTTP=//p'); echo "SITE=$S ${{C:-0}}" ) &
done
wait
"#,
        privilege = instance.privilege(),
        binary = instance.binary(),
        config = instance.config_path(),
        root = instance.root_word(),
        query = query_of(instance),
        service = instance.service(),
    )
}

/// Asks the server of `name` and its sites whether they answer: `None` when they do. A site counts as gone when it gives no
/// answer at all; one that answers with an error did so before the update too, or the update would have been taken back.
///
/// # Errors
///
/// A failure of the connection.
pub fn watch(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Option<Why>, Failure> {
    let record = home.record(name)?;
    let instance = record.server()?;
    let output = sign_in(ssh, home, &record)?.run_ok(&watch_script(&instance), SITE_SECONDS + 60, "asking the sites")?;
    if pick(&output, "SERVICE").as_deref() != Some("active") {
        return Ok(Some(Why::Service(instance.service())));
    }
    let silent = values(&output.stdout, "SITE", 300).into_iter().filter_map(|line| line.rsplit_once(' ')).find(|(_, code)| *code == "0");
    Ok(silent.map(|(site, _)| Why::Site(site.to_string())))
}

#[cfg(test)]
#[path = "upgrade_test.rs"]
mod tests;
