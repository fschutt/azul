//! `azproxy install --runner`: puts the app runner (`azrun`) on the server next to the proxy that `install` has just made.
//!
//! The runner is a service of its own, with a user and a state folder of its own (`azrun::unit::Names`). What this adds to an install:
//!
//! 1. the programs: `azrun` and the engine (`wasmer`) are copied from a folder of this computer, checked against the CPU of the server and
//!    against their SHA-256 after the copy;
//! 2. the packages of the tools store that sites name in `[run].runtime`: every file of the folder `tools/` is put in the tools folder of
//!    the runner under its own SHA-256, which is the name the runner looks for;
//! 3. the user and the group `azrun`, the service, the user of the proxy as a member of that group, and a drop-in for the unit of the proxy
//!    (`SupplementaryGroups=azrun`), so that the proxy and the programs that run as its user (`azproxy accept`, started over ssh) reach the
//!    socket of the runner and hand it the files of a version;
//! 4. the check: the service is active and its socket is there.
//!
//! The files are looked at before the server is touched: [`check_folder`] before the first connection, [`prepare`] as soon as the CPU of
//! the server is known and before anything is copied.
//!
//! It can be run again and again: what is as wanted is left alone, and a program that changed restarts the service.
//!
//! The files come from the signed release, or from a folder that a person names ([`Stock`]).

use std::path::{Path, PathBuf};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{text::hex, Suite};
use azlin_watch::{
    item::{Item, Kind},
    signed::Comes,
};
use azul_crypto::Rng;
use azrun::unit::{Names, BINARY_PATH};
use azworkspace_core::{ssh::SshTransport, stalwart_plan::sh_quote};

use crate::{
    alert::Announced,
    fleet,
    home::Home,
    install::{elf_arch, parse_probe, probe_script, Event, Facts, BINARY_MAX},
    random::hex_token,
    remote::{ended_well, link_guard, pick, privilege_line, Remote, SCRIPT_SECONDS},
    server_program::{newest, program, Part, Release, ServerSource},
    unit::{Instance, Mode},
};

pub use azrun::unit::ENGINE_PATH;

/// The most packages one install puts in the tools folder.
pub const TOOLS_MAX: usize = 16;

/// Nobody signs in as the user of the runner.
const NO_SHELL: &str = "/usr/sbin/nologin";

/// The files of this computer that the runner install copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub azrun: PathBuf,
    pub engine: PathBuf,
    /// The packages, in the order of their names.
    pub tools: Vec<PathBuf>,
}

/// The files for a server of the CPU `triple` in `folder`: `azrun-TRIPLE`, `wasmer-TRIPLE` and the files of `tools/`.
///
/// # Errors
///
/// A failure (2) that says which file is missing and how to make it, or that the folder `tools/` holds more files than one install puts
/// in the tools folder.
pub fn find_files(folder: &Path, triple: &str) -> Result<Files, Failure> {
    let find = |name: String| -> Result<PathBuf, Failure> {
        let file = folder.join(&name);
        if file.is_file() {
            Ok(file)
        } else {
            Err(Failure::new(exit::REFUSED, "no-runner-files", format!("there is no {name} in {}. Leave --runner-files out, and azproxy takes the app runner from the signed release", folder.display())))
        }
    };
    let azrun = find(format!("azrun-{triple}"))?;
    let engine = find(format!("wasmer-{triple}"))?;
    Ok(Files { azrun, engine, tools: tools_of(folder)? })
}

/// Where the files of the runner come from.
#[derive(Clone, Copy, Debug)]
pub enum Stock<'a> {
    /// A folder of this computer, laid out as [`find_files`] reads it.
    Folder(&'a Path),
    /// The newest signed release.
    Release(&'a ServerSource),
}

impl<'a> Stock<'a> {
    /// The folder `named` by the person, else the folder `beside` this program when a runner and an engine lie in it, else the release. The
    /// server is not asked anything for it.
    ///
    /// # Errors
    ///
    /// A failure (2) for a folder that is none or holds too many packages, and for a build that cannot check a release.
    pub fn find(named: Option<&'a Path>, beside: Option<&'a Path>, source: Option<&'a ServerSource>) -> Result<Stock<'a>, Failure> {
        if let Some(folder) = named.or_else(|| beside.filter(|folder| holds_a_runner(folder))) {
            check_folder(folder)?;
            return Ok(Stock::Folder(folder));
        }
        source
            .filter(|source| source.release.is_some())
            .map(Stock::Release)
            .ok_or_else(|| Failure::new(exit::REFUSED, "no-runner-files", "this build of azproxy has no key to check a release with: name a folder with azrun-TRIPLE, wasmer-TRIPLE and a folder tools with the packages: --runner-files DIR"))
    }

    /// Gets the files for the server described by `facts` and reads them once, before anything is copied to the server.
    ///
    /// # Errors
    ///
    /// As [`find_files`], [`of_release`] and the checks of the programs: a file that is missing, built for another CPU or larger than the cap.
    pub fn prepare(self, facts: &Facts) -> Result<Prepared, Failure> {
        let files = match self {
            Stock::Folder(folder) => find_files(folder, facts.triple)?,
            Stock::Release(source) => newest(source).and_then(|release| release.usable().and_then(|()| of_release(source, &release, facts.triple))).map_err(|failure| or_by_hand(failure, source, facts.triple))?,
        };
        read(files, &facts.arch)
    }
}

fn holds_a_runner(folder: &Path) -> bool {
    // drop: a folder beside the program that cannot be read offers no runner, and the signed release is taken
    let names: Vec<String> = std::fs::read_dir(folder).map(|entries| entries.filter_map(Result::ok).map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    ["azrun-", "wasmer-"].iter().all(|start| names.iter().any(|name| name.starts_with(start)))
}

/// The three files of the runner in `release`, fetched where this computer does not keep them yet: azrun, its engine and PHP.
///
/// # Errors
///
/// As [`program`].
fn of_release(source: &ServerSource, release: &Release, triple: &str) -> Result<Files, Failure> {
    release.has_all(&[Part::Runner, Part::Engine, Part::Php], triple)?;
    let [azrun, engine, php] = [Part::Runner, Part::Engine, Part::Php].map(|part| program(source, release, part, triple));
    Ok(Files { azrun: azrun?, engine: engine?, tools: vec![php?] })
}

/// Without a way to the download, the sentence says which files a person can bring.
fn or_by_hand(failure: Failure, source: &ServerSource, triple: &str) -> Failure {
    if failure.code != "source-unreachable" {
        return failure;
    }
    let message = format!("{}. From another computer: the files stand in {}/azproxy/manifest. Put them into one folder as azrun-{triple}, wasmer-{triple} and tools/php, and add --runner-files DIR", failure.message, source.base.trim_end_matches('/'));
    Failure { message, ..failure }
}

/// The packages of the folder `tools/` of `folder`, in the order of their names. A file whose name starts with a dot (`.DS_Store`, a
/// partial copy) is no package.
fn tools_of(folder: &Path) -> Result<Vec<PathBuf>, Failure> {
    let mut tools: Vec<PathBuf> = match std::fs::read_dir(folder.join("tools")) {
        Ok(entries) => entries.filter_map(Result::ok).filter(|entry| !entry.file_name().to_string_lossy().starts_with('.')).map(|entry| entry.path()).filter(|path| path.is_file()).collect(),
        Err(_) => Vec::new(),
    };
    tools.sort();
    if tools.len() > TOOLS_MAX {
        return Err(Failure::new(exit::REFUSED, "too-many-tools", format!("{} holds {} packages and one install puts at most {TOOLS_MAX} in the tools folder of the runner", folder.join("tools").display(), tools.len())));
    }
    Ok(tools)
}

/// What can be said about the folder of the files before the server is asked for its CPU: that it is given, that it is a folder, and that
/// its packages are not more than one install takes.
///
/// # Errors
///
/// A failure (2) that names the folder and what to do.
fn check_folder(folder: &Path) -> Result<(), Failure> {
    if !folder.is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-runner-files", format!("{} is not a folder: give the folder that holds azrun-TRIPLE, wasmer-TRIPLE and tools with --runner-files DIR", folder.display())));
    }
    tools_of(folder).map(|_| ())
}

/// The files of the runner for one server, found and checked: the SHA-256 of each, and for the two programs the CPU they are built for.
#[derive(Clone, Debug)]
pub struct Prepared {
    files: Files,
    azrun_sha: String,
    engine_sha: String,
    /// The SHA-256 of each package, in the order of `files.tools`.
    tools: Vec<String>,
    /// The share of the memory for the apps that a person chose now; the server keeps the one it has when this is `None`.
    memory: Option<u64>,
}

impl Prepared {
    /// The same files, with a share of the memory for the apps in percent.
    #[must_use]
    pub fn with_memory(mut self, percent: Option<u64>) -> Prepared {
        self.memory = percent;
        self
    }
}

/// Reads the files of the runner for a server of the CPU `arch`.
///
/// # Errors
///
/// A failure (2) for a file that is missing, built for another CPU or larger than the cap.
pub fn read(files: Files, arch: &str) -> Result<Prepared, Failure> {
    let azrun_sha = digest_of(&files.azrun, Some(arch))?;
    let engine_sha = digest_of(&files.engine, Some(arch))?;
    let mut tools = Vec::new();
    for file in &files.tools {
        tools.push(digest_of(file, None)?);
    }
    Ok(Prepared { files, azrun_sha, engine_sha, tools, memory: None })
}

/// A line of a log of the server as one line of plain text: the control characters (a terminal escape in the journal) are taken out, and
/// a line is at most 400 characters.
fn plain_line(line: &str) -> String {
    line.chars().filter(|c| !c.is_control()).take(400).collect()
}

/// The script that does the install on the server. `stage` holds `azrun`, `wasmer` and `tool-1`, `tool-2`, ... (the packages, in the order of
/// `tools`, the SHA-256 of each as hexadecimal digits).
#[must_use]
pub fn runner_script(stage: &str, azrun_sha: &str, engine_sha: &str, tools: &[String], memory: Option<u64>, instance: &Instance, names: &Names) -> String {
    let (user, service, home, socket) = (names.user(), names.service(), names.home(), names.socket());
    let proxy_service = instance.service();
    let instance_flag = instance.instance_flag();
    let tools_block = if tools.is_empty() {
        String::new()
    } else {
        format!(
            "{package}N=0\nfor H in {list}; do\n  N=$((N + 1))\n  GOT=$(sha256sum \"$STAGE/tool-$N\" | awk '{{ print $1 }}')\n  if [ \"$GOT\" != \"$H\" ]; then echo 'AZ-ERROR=checksum' >&2; exit 41; fi\n  if [ \"$($AS sha256sum \"$RHOME/tools/$H\" 2>/dev/null | cut -c1-64)\" != \"$H\" ]; then\n    if ! package \"$STAGE/tool-$N\" \"$RHOME/tools\" \"$H\"; then echo 'AZ-ERROR=disk' >&2; exit 49; fi\n    CHANGED=1\n  fi\ndone\n",
            package = crate::upgrade::package_function("$AS"),
            list = tools.join(" ")
        )
    };
    let dropin = group_lines(&user);
    // Only root writes this file. The unit is made from it now and at each update.
    let share = memory.map_or_else(String::new, |percent| format!("printf '%s\\n' {percent} > \"$STAGE/share\"\n$SUDO install -m 0644 \"$STAGE/share\" {}\n", names.share_file()));
    format!(
        r#"set -eu
{privilege}STAGE={stage}
WANT_AZRUN={azrun_sha}
WANT_ENGINE={engine_sha}
BIN={BINARY_PATH}
ENGINE={ENGINE_PATH}
RHOME={home}
UNIT=/etc/systemd/system/{service}
DROPIN_DIR=/etc/systemd/system/{proxy_service}.d
trap 'rm -rf "$STAGE"' EXIT
GOT=$(sha256sum "$STAGE/azrun" | awk '{{ print $1 }}')
if [ "$GOT" != "$WANT_AZRUN" ]; then echo 'AZ-ERROR=checksum' >&2; exit 41; fi
GOT=$(sha256sum "$STAGE/wasmer" | awk '{{ print $1 }}')
if [ "$GOT" != "$WANT_ENGINE" ]; then echo 'AZ-ERROR=checksum' >&2; exit 41; fi
chmod 0755 "$STAGE/azrun" "$STAGE/wasmer"
if ! "$STAGE/azrun" version >/dev/null 2>&1; then echo 'AZ-ERROR=binary-does-not-run' >&2; exit 42; fi
CHANGED=0
RESTART=0
if ! id {user} >/dev/null 2>&1; then
  $SUDO useradd --system --user-group --home-dir "$RHOME" --no-create-home --shell {NO_SHELL} {user}
  CHANGED=1
fi
{guard}$SUDO install -d -m 0750 -o {user} -g {user} "$RHOME" "$RHOME/tools"
$SUDO install -d -m 0755 /usr/local/lib/azrun
if ! $SUDO cmp -s "$STAGE/azrun" "$BIN" 2>/dev/null; then
  $SUDO install -m 0755 "$STAGE/azrun" "$BIN.new"
  $SUDO mv -f "$BIN.new" "$BIN"
  # a runner that an earlier update kept is not the one that ran until now: a rollback never starts it
  $SUDO rm -f -- "$BIN.prev" "$UNIT.prev"
  RESTART=1
  CHANGED=1
fi
if ! $SUDO cmp -s "$STAGE/wasmer" "$ENGINE" 2>/dev/null; then
  $SUDO install -m 0755 "$STAGE/wasmer" "$ENGINE.new"
  $SUDO mv -f "$ENGINE.new" "$ENGINE"
  RESTART=1
  CHANGED=1
fi
{tools_block}{share}$SUDO "$BIN" print-unit{instance_flag} --engine "$ENGINE" > "$STAGE/unit"
RELOAD=0
if ! $SUDO test -f "$UNIT" || ! $SUDO cmp -s "$STAGE/unit" "$UNIT"; then
  $SUDO install -m 0644 "$STAGE/unit" "$UNIT"
  RELOAD=1
  RESTART=1
  CHANGED=1
fi
cat > "$STAGE/dropin" <<'AZ_DROPIN'
{dropin}AZ_DROPIN
PROXY_RESTART=0
if ! $SUDO test -f "$DROPIN_DIR/azrun.conf" || ! $SUDO cmp -s "$STAGE/dropin" "$DROPIN_DIR/azrun.conf"; then
  $SUDO install -d -m 0755 "$DROPIN_DIR"
  $SUDO install -m 0644 "$STAGE/dropin" "$DROPIN_DIR/azrun.conf"
  RELOAD=1
  PROXY_RESTART=1
  CHANGED=1
fi
if ! id -nG {proxy_user} | tr ' ' '\n' | grep -qx {user}; then
  $SUDO usermod -aG {user} {proxy_user}
  CHANGED=1
fi
if [ "$RELOAD" = 1 ]; then $SUDO systemctl daemon-reload; fi
$SUDO systemctl enable {service} >/dev/null 2>&1 || true
ACTIVE=$(systemctl is-active {service} 2>/dev/null || true)
if [ "$ACTIVE" != active ]; then
  $SUDO systemctl start {service}
  CHANGED=1
elif [ "$RESTART" = 1 ]; then
  $SUDO systemctl restart {service}
fi
if [ "$PROXY_RESTART" = 1 ]; then $SUDO systemctl restart {proxy_service}; fi
for _ in $(seq 1 20); do
  if $SUDO test -S {socket}; then break; fi
  sleep 1
done
if $SUDO test -S {socket}; then echo 'SOCKET=present'; else echo 'SOCKET=none'; fi
echo "RUNNER=$(systemctl is-active {service} 2>/dev/null || true)"
echo "PROXY=$(systemctl is-active {proxy_service} 2>/dev/null || true)"
if [ "$(systemctl is-active {service} 2>/dev/null || true)" != active ]; then
  $SUDO journalctl -u {service} -n 12 --no-pager 2>&1 | sed 's/^/LOG=/' || true
fi
echo "VERSION=$("$BIN" version | head -n 1)"
# a watch that runs already knows neither the runner nor the group that may ask it: it starts again
if [ "$CHANGED" = 1 ]; then $SUDO systemctl try-restart {watch_service} 2>/dev/null || true; fi # drop: a server without a watch has no such service, and the runner is installed either way
if [ "$CHANGED" = 1 ]; then echo 'AZ-STATE=changed'; else echo 'AZ-STATE=unchanged'; fi
"#,
        stage = sh_quote(stage),
        azrun_sha = sh_quote(azrun_sha),
        engine_sha = sh_quote(engine_sha),
        privilege = privilege_line(&user),
        guard = link_guard("\"$RHOME\""),
        proxy_user = instance.user(),
        watch_service = instance.watch_service(),
    )
}

/// The file beside the unit of the proxy that lets it ask the runner: the group of the runner's user.
fn group_lines(runner_user: &str) -> String {
    format!("[Service]\nSupplementaryGroups={runner_user}\n")
}

/// What the install makes on the server and the watch there looks at: the program, the account, and the group of the proxy. The unit and the link that
/// switches it on are not here: the watch asks the announced program for its unit. The engine and the packages are no items of the watch.
fn makes(prepared: &Prepared, instance: &Instance, names: &Names) -> Result<Vec<(Item, Comes)>, String> {
    let dropin = format!("/etc/systemd/system/{}.d/azrun.conf", instance.service());
    Ok(vec![
        (Item::new(Kind::Program, BINARY_PATH), Comes::As { digest: azlin_watch::command::program_digest(&prepared.files.azrun)? }),
        (Item::new(Kind::Service, dropin), Comes::As { digest: azlin_watch::digest(group_lines(&names.user()).as_bytes()) }),
        (Item::new(Kind::User, names.user()), Comes::Account { home: names.home(), shell: NO_SHELL.to_string() }),
    ])
}

/// The server whose watch hears of an install before it begins.
#[derive(Clone, Copy)]
pub enum Watch<'a> {
    /// The proxy `name`. This computer knew it before, so it can have a watch that takes the word of its owner.
    Of { ssh: &'a dyn SshTransport, home: &'a Home, name: &'a str },
    /// The server is new.
    None,
}

impl Watch<'_> {
    /// Tells it what the script of [`run`] is about to make, so that the owner's own command is no alarm. The install goes on whatever the watch answers: one
    /// that was not told reports the runner.
    fn announce(self, instance: &Instance, names: &Names, prepared: &Prepared) -> Announced {
        match self {
            // a file that cannot be read any more: the script is next, and says so
            Watch::Of { ssh, home, name } => makes(prepared, instance, names).map_or(Announced::NotTold, |comes| crate::alert::before_runner(ssh, home, name, &comes)),
            Watch::None => Announced::NoWatch,
        }
    }

    fn is_over(self, announced: &Announced) {
        match self {
            Watch::Of { ssh, home, name } => crate::alert::change_is_over(ssh, home, name, announced),
            Watch::None => {}
        }
    }
}

/// The SHA-256 of a program or a package of this computer, read to at most [`BINARY_MAX`] bytes; a program is checked against the CPU of the
/// server.
fn digest_of(file: &Path, program_for: Option<&str>) -> Result<String, Failure> {
    let bytes = perm::read_capped(file, BINARY_MAX)?;
    if let Some(arch) = program_for {
        let built_for = elf_arch(&bytes)?;
        if built_for != arch.replace("amd64", "x86_64").replace("arm64", "aarch64") {
            return Err(Failure::new(exit::REFUSED, "wrong-cpu", format!("{} is built for {built_for} and the server is {arch}: take the one for the server", file.display())));
        }
    }
    Ok(hex(&Suite::V1.digest(&[&bytes])))
}

/// Puts the app runner on the server of the proxy `name`, so that it runs apps itself: azrun, its engine and PHP, all from `release`. A
/// server where it runs already is left alone; one where it is stopped gets it again.
///
/// # Errors
///
/// As [`fleet::sign_in`]; (2) for a proxy that is a service of a user, older than the release or not known, and for a release without one of the files; as
/// [`run`] for an install that did not end well. Nothing is copied before all files are here and checked.
pub fn add(ssh: &dyn SshTransport, home: &Home, source: &ServerSource, release: &Release, name: &str, rng: &mut dyn Rng, on: &mut dyn FnMut(&Event)) -> Result<(), Failure> {
    let record = home.record(name)?;
    let instance = record.server()?;
    if instance.mode() == Mode::User {
        return Err(Failure::new(exit::REFUSED, "user-service", format!("{name} is a service of a user, and the app runner is one of the system: install azproxy there with root or sudo")));
    }
    let remote = fleet::sign_in(ssh, home, &record)?;
    let seen = fleet::look_at(&remote, &instance)?;
    if seen.azrun.as_ref().is_some_and(|azrun| azrun.active) {
        return Ok(());
    }
    match seen.standing(Part::Proxy, release) {
        fleet::Standing::Current | fleet::Standing::Newer => {}
        fleet::Standing::Outdated => return Err(Failure::new(exit::REFUSED, "old-proxy", format!("{name} runs an older azproxy than the release {}: update it first", release.version))),
        // nothing is known of a processor that the release has no program for
        fleet::Standing::Unknown if release.file(Part::Proxy, &seen.triple).is_none() => return Err(Failure::new(exit::REFUSED, "no-server-build", format!("the release {} has no program for a server like {name}", release.version))),
        fleet::Standing::Absent | fleet::Standing::Unknown => return Err(Failure::new(exit::REFUSED, "unknown-proxy", format!("{name} does not say which azproxy it runs: look at it with azproxy status"))),
    }
    // drop: a split has a first part always, and an empty CPU is refused by the check of the programs
    let prepared = read(of_release(source, release, &seen.triple)?, seen.triple.split('-').next().unwrap_or_default())?;
    run(&remote, &instance, &prepared, Watch::Of { ssh, home, name }, rng, on)
}

/// Puts the runner on the server of `remote` and starts it. `folder` is the folder with the files (see [`find_files`]); the proxy of
/// `instance` is there already (the install ran before). `watch` hears of it when all files are there: copying them over a slow line takes longer than an
/// announcement is valid. Progress goes to `on`.
///
/// # Errors
///
/// A failure for a file that is missing, wrong for the CPU or too large, a script that did not end well, or a runner that is not active
/// or has no socket at the end (its log is part of the sentence).
pub fn run(remote: &Remote, instance: &Instance, prepared: &Prepared, watch: Watch<'_>, rng: &mut dyn Rng, on: &mut dyn FnMut(&Event)) -> Result<(), Failure> {
    let names = Names::new(instance.name()).map_err(Failure::usage)?;
    let Prepared { files, azrun_sha, engine_sha, tools, memory } = prepared;
    let stage = format!("/tmp/azlin-stage.azrun-{}", hex_token(rng, 8)?);
    // The runner is a service of the system, whatever the proxy is.
    parse_probe(&remote.run_ok(&probe_script(&stage, &Instance::default()), SCRIPT_SECONDS, "asking the server for a private folder")?, Mode::System)?;
    let mut staged = crate::remote::Stage::new(remote, &stage);
    on(&Event::Note(format!("the app runner: copying azrun, the engine and {} package{} to the server", tools.len(), if tools.len() == 1 { "" } else { "s" })));
    remote.copy(&files.azrun, &format!("{stage}/azrun"))?;
    remote.copy(&files.engine, &format!("{stage}/wasmer"))?;
    for (at, file) in files.tools.iter().enumerate() {
        remote.copy(file, &format!("{stage}/tool-{}", at + 1))?;
    }
    on(&Event::Note(format!("the app runner: installing the service {}, its user and the group of the proxy", names.service())));
    let announced = watch.announce(instance, &names, prepared);
    staged.is_taken();
    // After a lost connection this returns here: the script may be at work still, so nobody says that it is done, and the announcement ends with its time.
    let done = remote.run(&runner_script(&stage, azrun_sha, engine_sha, tools, *memory, instance, &names), SCRIPT_SECONDS)?;
    watch.is_over(&announced);
    let done = ended_well(done, "installing the app runner")?;
    let value = |name: &str| pick(&done, name).unwrap_or_default();
    if value("RUNNER") != "active" || value("SOCKET") != "present" || value("PROXY") != "active" {
        let log: Vec<String> = done.stdout.lines().filter_map(|line| line.strip_prefix("LOG=")).map(plain_line).collect();
        return Err(Failure::new(
            exit::FAILED,
            "runner-not-running",
            format!("{} is {:?}, its socket {} and {} is {:?}{}", names.service(), value("RUNNER"), if value("SOCKET") == "present" { "is there" } else { "is not there" }, instance.service(), value("PROXY"), if log.is_empty() { String::new() } else { format!(". Its log:\n{}", log.join("\n")) }),
        ));
    }
    on(&Event::Note(format!("the app runner is active ({}) and listens on {}: sites of the kind wasix can be deployed", value("VERSION"), names.socket())));
    Ok(())
}

#[cfg(test)]
#[path = "app_install_test.rs"]
mod tests;
