//! `azdrive hook install | status | uninstall | print`: puts `azdrive backup run <job>` on the
//! scheduler of this computer, and takes it off again.
//!
//! * The scheduler is found, not asked for: systemd (a timer and a service), else cron (a file of
//!   `/etc/cron.d` for the system, a marked block in the crontab of a user). `--scheduler` names one.
//! * Nothing is changed without `--yes`. Without it the command prints what it would write and
//!   run, and ends with the status the real run would end with, a refusal included.
//! * Everything it writes carries a marker with the job name. A file or a block without it is
//!   somebody else's and is left alone. Installing twice changes nothing the second time.
//! * Root is needed for the system scope only, and a missing root is said before anything is done.
//! * Programs are started through the same seam as the dump tools, files are reached through
//!   [`super::platform::Platform::physical`], so a test works in a folder that stands for `/`.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use super::{
    args,
    around::Around,
    backup, config, engines,
    exit::{self, Failure},
    only_root::{self, NotRoots},
    perm,
    platform::{Account, Os, Platform},
    proc::ProcSpec,
    schedule::{self, Schedule},
    server,
    snippets, spec,
    started::{self, StartsFor},
    timefmt,
    units::{self, Change, Scope, UnitInput},
    Ctx,
};

/// The folder of the unit files of the system.
pub static SYSTEMD_SYSTEM_DIR: &str = "/etc/systemd/system";
/// The folder of the cron files of the system.
pub static CRON_D_DIR: &str = "/etc/cron.d";
/// The folder of the launchd jobs of the system.
pub static LAUNCHD_SYSTEM_DIR: &str = "/Library/LaunchDaemons";
/// The most bytes of a file that is read to see whether azdrive wrote it.
pub const READ_MAX: u64 = 256 * 1024;

/// The schedulers this version writes for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheduler {
    Systemd,
    Cron,
    Launchd,
}

impl Scheduler {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Scheduler::Systemd => "systemd",
            Scheduler::Cron => "cron",
            Scheduler::Launchd => "launchd",
        }
    }

    /// The scheduler a `--scheduler` word names.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for any other word.
    pub fn named(word: &str) -> Result<Scheduler, Failure> {
        match word {
            "systemd" => Ok(Scheduler::Systemd),
            "cron" => Ok(Scheduler::Cron),
            "launchd" => Ok(Scheduler::Launchd),
            other => Err(Failure::usage(format!("--scheduler takes systemd, cron or launchd, not \"{other}\""))),
        }
    }
}

/// What the computer has, for the choice of a scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub os: Os,
    /// `/run/systemd/system` is there: systemd is the init system that runs now.
    pub systemd_dir: bool,
    pub systemctl: bool,
    /// `systemctl --user` answers: there is a user manager.
    pub systemd_user: bool,
    /// `/etc/cron.d` is there.
    pub cron_d: bool,
    pub crontab: bool,
    /// `launchctl` is installed.
    pub launchctl: bool,
}

fn none_found(scope: Scope, facts: &Facts) -> Failure {
    let what = match scope {
        Scope::System if facts.os == Os::Macos => "launchd (launchctl) or cron (/etc/cron.d)",
        Scope::User if facts.os == Os::Macos => "launchd (launchctl) or crontab",
        Scope::System => "systemd (/run/systemd/system and systemctl) or cron (/etc/cron.d)",
        Scope::User => "a systemd user manager (systemctl --user) or crontab",
    };
    Failure::new(
        exit::REFUSED,
        "no-scheduler",
        format!(
            "no scheduler this version writes for was found on this {} computer: it looks for {what}. \
Run `azdrive hook print` for the text of a unit or cron line, or call `azdrive backup run JOB` from your own scheduler{}",
            facts.os.name(),
            if scope == Scope::System { ". Without root, add --user" } else { "" }
        ),
    )
}

/// The scheduler to use and why. Pure.
///
/// # Errors
///
/// A refusal (2, `no-scheduler`) when the wanted one is not there, or none is.
pub fn choose(want: Option<Scheduler>, scope: Scope, facts: &Facts) -> Result<(Scheduler, String), Failure> {
    if facts.os == Os::Windows {
        return Err(Failure::new(
            exit::REFUSED,
            "no-scheduler",
            "this version writes hooks for systemd, launchd and cron. On Windows call `azdrive backup run JOB` from a scheduled task of your own".to_string(),
        ));
    }
    let systemd = match scope {
        Scope::System if facts.systemd_dir && facts.systemctl => Some("systemd: /run/systemd/system is there and systemctl is installed".to_string()),
        Scope::User if facts.systemctl && facts.systemd_user => Some("systemd: systemctl --user answers".to_string()),
        _ => None,
    };
    let cron = match scope {
        Scope::System if facts.cron_d => Some("cron: /etc/cron.d is there".to_string()),
        Scope::User if facts.crontab => Some("cron: crontab is installed".to_string()),
        _ => None,
    };
    let launchd = (facts.os == Os::Macos && facts.launchctl).then(|| "launchd: launchctl is installed".to_string());
    match want {
        Some(Scheduler::Launchd) => launchd
            .map(|why| (Scheduler::Launchd, why))
            .ok_or_else(|| none_found(scope, facts)),
        Some(Scheduler::Systemd) => systemd
            .map(|why| (Scheduler::Systemd, why))
            .ok_or_else(|| none_found(scope, facts)),
        Some(Scheduler::Cron) => cron.map(|why| (Scheduler::Cron, why)).ok_or_else(|| none_found(scope, facts)),
        None => match (launchd, systemd, cron) {
            (Some(why), _, _) => Ok((Scheduler::Launchd, why)),
            (None, Some(why), _) => Ok((Scheduler::Systemd, why)),
            (None, None, Some(why)) => Ok((Scheduler::Cron, why)),
            (None, None, None) => Err(none_found(scope, facts)),
        },
    }
}

/// Whether this program runs as root.
fn is_root(cx: &Ctx<'_, '_>) -> bool {
    cx.parts
        .runner
        .capture(&ProcSpec::new("id", &["-u"]))
        .is_ok_and(|c| c.exit.success() && String::from_utf8_lossy(&c.stdout).trim() == "0")
}

fn gather(cx: &Ctx<'_, '_>, scope: Scope) -> Facts {
    let platform = &cx.parts.platform;
    let runner = &cx.parts.runner;
    let systemctl = runner.find("systemctl").is_some();
    Facts {
        os: platform.os,
        systemd_dir: platform.physical(Path::new("/run/systemd/system")).is_dir(),
        systemctl,
        systemd_user: systemctl
            && scope == Scope::User
            && runner
                .capture(&ProcSpec::new("systemctl", &["--user", "show-environment"]))
                .is_ok_and(|c| c.exit.success()),
        cron_d: platform.physical(Path::new(CRON_D_DIR)).is_dir(),
        crontab: runner.find("crontab").is_some(),
        launchctl: runner.find("launchctl").is_some(),
    }
}

fn scope_of(cx: &Ctx<'_, '_>) -> Result<Scope, Failure> {
    let (system, user) = (cx.parsed.has("system"), cx.parsed.has("user"));
    if system && user {
        return Err(Failure::usage("--system and --user exclude each other"));
    }
    Ok(if system {
        Scope::System
    } else if user {
        Scope::User
    } else if is_root(cx) {
        Scope::System
    } else {
        Scope::User
    })
}

fn job_name(cx: &Ctx<'_, '_>, what: &str) -> Result<String, Failure> {
    let [job] = cx.parsed.positionals.as_slice() else {
        return Err(Failure::usage(format!("{what}: name the job, for example: azdrive {what} nightly")));
    };
    if !units::valid_job(job) {
        return Err(Failure::usage(format!(
            "\"{job}\" is not a name for a job: letters, digits, _ and - (at most {}, no leading dash)",
            units::JOB_CHARS_MAX
        )));
    }
    Ok(job.clone())
}

/// What an install is about.
#[derive(Clone, Debug)]
pub struct Target {
    pub job: String,
    pub scope: Scope,
    pub scheduler: Scheduler,
    pub why: String,
    pub schedule: Schedule,
    pub run_as: Option<String>,
    pub exe: PathBuf,
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    pub path_var: Option<String>,
    /// The folder of the unit files (systemd) or property lists (launchd); `None` for cron.
    pub unit_dir: Option<PathBuf>,
    /// The launchd domain: `system` or `gui/<uid>`.
    pub domain: Option<String>,
}

fn user_config_home(vars: &config::Vars) -> Result<PathBuf, Failure> {
    let get = |name: &str| vars.get(name).map(String::as_str).filter(|v| !v.is_empty());
    if let Some(dir) = get("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(dir));
    }
    get("HOME")
        .map(|home| Path::new(home).join(".config"))
        .ok_or_else(|| Failure::config("no-home", "neither XDG_CONFIG_HOME nor HOME is set, so the unit files of a user have no place. Use --system as root"))
}

/// The folder of the unit files (systemd) or property lists (launchd) of a scheduler and scope.
fn unit_dir_of(vars: &config::Vars, scheduler: Scheduler, scope: Scope) -> Result<Option<PathBuf>, Failure> {
    Ok(match (scheduler, scope) {
        (Scheduler::Systemd, Scope::System) => Some(PathBuf::from(SYSTEMD_SYSTEM_DIR)),
        (Scheduler::Systemd, Scope::User) => Some(user_config_home(vars)?.join("systemd").join("user")),
        (Scheduler::Launchd, Scope::System) => Some(PathBuf::from(LAUNCHD_SYSTEM_DIR)),
        (Scheduler::Launchd, Scope::User) => Some(home_of(vars)?.join("Library").join("LaunchAgents")),
        (Scheduler::Cron, _) => None,
    })
}

fn home_of(vars: &config::Vars) -> Result<PathBuf, Failure> {
    vars.get("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| Failure::config("no-home", "HOME is not set, so the files of a user have no place. Use --system as root"))
}

fn config_and_state(vars: &config::Vars, scope: Scope, job: &str) -> (PathBuf, PathBuf) {
    match scope {
        Scope::System => (config::system_config_dir(vars), config::state_dir(vars, true).join(job)),
        Scope::User => (config::config_dir(vars, false), config::state_dir(vars, false)),
    }
}

fn target(cx: &Ctx<'_, '_>, job: &str, scope: Scope) -> Result<Target, Failure> {
    let schedule = schedule::parse(cx.parsed.value("every"), cx.parsed.value("at"), cx.parsed.value("on"))?;
    let want = cx.parsed.value("scheduler").map(Scheduler::named).transpose()?;
    let run_as = cx.parsed.value("run-as").map(str::to_string);
    if run_as.is_some() && scope == Scope::User {
        return Err(Failure::usage("--run-as is for the system scope: a user hook runs as that user"));
    }
    if let Some(user) = &run_as {
        if user.is_empty() || user.chars().any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))) || user.starts_with('-') {
            return Err(Failure::usage(format!("--run-as: \"{user}\" is not a user name")));
        }
    }
    let exe = match cx.parsed.value("exe") {
        Some(path) if Path::new(path).is_absolute() => PathBuf::from(path),
        Some(path) => return Err(Failure::usage(format!("--exe takes an absolute path, not \"{path}\""))),
        None => cx.parts.platform.exe.clone(),
    };
    let (scheduler, why) = choose(want, scope, &gather(cx, scope))?;
    let (config_dir, state_dir) = config_and_state(&cx.parts.vars, scope, job);
    let unit_dir = unit_dir_of(&cx.parts.vars, scheduler, scope)?;
    let domain = match scheduler {
        Scheduler::Launchd => Some(launchd_domain(cx, scope)?),
        _ => None,
    };
    Ok(Target {
        job: job.to_string(),
        scope,
        scheduler,
        why,
        schedule,
        run_as,
        exe,
        config_dir,
        state_dir,
        path_var: cx.parts.vars.get("PATH").cloned(),
        unit_dir,
        domain,
    })
}

/// `system`, or `gui/<uid>` for the user that runs this.
fn launchd_domain(cx: &Ctx<'_, '_>, scope: Scope) -> Result<String, Failure> {
    if scope == Scope::System {
        return Ok("system".to_string());
    }
    let captured = cx
        .parts
        .runner
        .capture(&ProcSpec::new("id", &["-u"]))
        .map_err(|e| missing_program("id", &e))?;
    let uid = String::from_utf8_lossy(&captured.stdout).trim().to_string();
    if captured.exit.success() && !uid.is_empty() && uid.chars().all(|c| c.is_ascii_digit()) {
        Ok(format!("gui/{uid}"))
    } else {
        Err(Failure::new(exit::TOOL_FAILED, "step-failed", "id -u did not print the number of this user".to_string()))
    }
}

/// Checks a job of the system: as whom it runs is written down, and the other users of this computer can change nothing that it
/// starts. With a program or a `PATH` below the home folder of ada, ada is root at the next backup (S0040). Takes the folders of
/// others out of the `PATH` and says so.
///
/// # Errors
///
/// A usage failure (64) without `--run-as`: root is no silent default. A failure (66) for a job file that is not there, and (77,
/// `not-roots`) for a program, a job file or a word of the job that somebody else can change.
fn for_the_system(cx: &Ctx<'_, '_>, t: &mut Target, job_args: Option<&[String]>) -> Result<Vec<String>, Failure> {
    let Some(user) = t.run_as.clone() else {
        return Err(Failure::usage(
            "say as whom the job runs: --run-as USER, for example --run-as postgres. A job that needs root takes --run-as root",
        ));
    };
    let platform = &cx.parts.platform;
    let account = Account::of(number_of(cx, &user)?);
    let refused = |what: &str, why: &NotRoots| {
        Failure::new(
            exit::DENIED,
            "not-roots",
            format!("{what} is run by {user}, and {why}. {}", why.way_out()),
        )
    };
    only_root::there(platform, &t.exe, account.own()).map_err(|why| refused("the program", &why))?;
    let written = match job_args {
        Some(args) => {
            only_root::check(platform, &job_path(t), account.own()).map_err(|why| refused("the job file", &why))?;
            args.to_vec()
        }
        None => {
            let path = job_path(t);
            let file = only_root::open(platform, &path, account.own()).map_err(|why| match why {
                NotRoots::Missing(_) => job_missing(t),
                NotRoots::Owner(..) | NotRoots::Writable(..) | NotRoots::NotRead(..) => refused("the job file", &why),
            })?;
            let bytes = perm::read_open_capped(&file, &path, READ_MAX)?;
            backup::job_args(&String::from_utf8_lossy(&bytes), &path)?
        }
    };
    check_started(platform, StartsFor::Job(account), &written)?;
    let kept = only_root::path_for_root(platform, t.path_var.as_deref(), account.own());
    t.path_var = kept.path_var;
    Ok(kept.left_out.iter().map(|(folder, why)| format!("{folder} is not in the PATH of the job: {why}")).collect())
}

/// The flags whose files say where a backup goes and who can open it.
static WHERE_IT_GOES: &[&str] = &["config", "link", "recipient"];

/// Whether the job may start everything that its arguments name (the command after `--`, `--pre` and `--post`), and whether the
/// files that say where the backup goes are safe.
fn check_started(platform: &Platform, starts_for: StartsFor, words_of_job: &[String]) -> Result<(), Failure> {
    let what = words_of_job.get(1).map_or("", String::as_str);
    let Some(command) = spec::find(&format!("backup {what}")) else {
        return Ok(());
    };
    let parsed = args::parse(command, words_of_job.get(2..).unwrap_or(&[]))?;
    started::check_files(platform, starts_for, WHERE_IT_GOES.iter().filter_map(|flag| parsed.value(flag)).map(Path::new))?;
    match Around::judge(platform, starts_for, parsed.value("pre"), parsed.value("post")) {
        Around::NoneGiven | Around::Allowed { .. } => {}
        Around::Refused(why) => return Err(Failure::new(exit::DENIED, "not-roots", why)),
    }
    if what == "command" {
        started::check_command(platform, starts_for, &parsed.rest)?;
    } else {
        started::check_args(platform, starts_for, &parsed.rest)?;
    }
    Ok(())
}

fn job_missing(t: &Target) -> Failure {
    Failure::new(
        exit::NOT_FOUND,
        "job-missing",
        format!(
            "there is no job file {}. Give the backup after --, for example: azdrive hook install {} -- backup db postgres shop",
            job_path(t).display(),
            t.job
        ),
    )
}

/// The number of the user `user`.
fn number_of(cx: &Ctx<'_, '_>, user: &str) -> Result<u32, Failure> {
    let captured = cx.parts.runner.capture(&ProcSpec::new("id", &["-u", user])).map_err(|e| missing_program("id", &e))?;
    let number = String::from_utf8_lossy(&captured.stdout).trim().parse().ok();
    number
        .filter(|_| captured.exit.success())
        .ok_or_else(|| Failure::usage(format!("--run-as: there is no user \"{user}\" on this computer")))
}

fn input(t: &Target) -> UnitInput<'_> {
    UnitInput {
        job: &t.job,
        scope: t.scope,
        exe: &t.exe,
        schedule: &t.schedule,
        config_dir: &t.config_dir,
        state_dir: &t.state_dir,
        path_var: t.path_var.as_deref(),
        run_as: t.run_as.as_deref(),
    }
}

/// One thing an install does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// A file, as a path of the computer.
    Write { path: PathBuf, content: String, mode: u32 },
    /// A folder, made when it is not there.
    Dir { path: PathBuf, mode: u32 },
    Run { spec: ProcSpec },
    /// A command whose failure is no failure: stopping a job that is not loaded.
    Try { spec: ProcSpec },
    /// The block of the job in the crontab of the user.
    Crontab { block: String },
}

fn systemctl(t: &Target, args: &[&str]) -> Step {
    let mut all: Vec<&str> = Vec::new();
    if t.scope == Scope::User {
        all.push("--user");
    }
    all.extend_from_slice(args);
    Step::Run {
        spec: ProcSpec::new("systemctl", &all),
    }
}

fn job_path(t: &Target) -> PathBuf {
    t.config_dir.join("jobs").join(format!("{}.job", t.job))
}

/// The steps of an install. Pure.
///
/// # Errors
///
/// A usage failure (64) for text that cannot be written (a path that cron cannot carry, an argument
/// that cannot be a line of a job file).
pub fn install_steps(t: &Target, job_args: Option<&[String]>) -> Result<Vec<Step>, Failure> {
    let mut steps = Vec::new();
    if let Some(args) = job_args {
        steps.push(Step::Write {
            path: job_path(t),
            content: units::job_file(&t.job, args)?,
            mode: 0o644,
        });
    }
    let unit = input(t);
    match t.scheduler {
        Scheduler::Systemd => {
            let dir = t.unit_dir.clone().unwrap_or_default();
            steps.push(Step::Write {
                path: dir.join(format!("azdrive-{}.service", t.job)),
                content: units::systemd_service(&unit)?,
                mode: 0o644,
            });
            steps.push(Step::Write {
                path: dir.join(format!("azdrive-{}.timer", t.job)),
                content: units::systemd_timer(&unit),
                mode: 0o644,
            });
            steps.push(systemctl(t, &["daemon-reload"]));
            steps.push(systemctl(t, &["enable", "--now", &format!("azdrive-{}.timer", t.job)]));
        }
        Scheduler::Launchd => {
            let dir = t.unit_dir.clone().unwrap_or_default();
            let label = units::launchd_label(&t.job);
            let plist = dir.join(format!("{label}.plist"));
            let domain = t.domain.clone().unwrap_or_else(|| "system".to_string());
            let log = t.state_dir.join(format!("azdrive-{}.log", t.job));
            steps.push(Step::Dir {
                path: t.state_dir.clone(),
                mode: if t.scope == Scope::System { 0o755 } else { 0o700 },
            });
            steps.push(Step::Write {
                path: plist.clone(),
                content: units::launchd_plist(&unit, &log)?,
                mode: 0o644,
            });
            steps.push(Step::Try {
                spec: ProcSpec::new("launchctl", &["bootout", &format!("{domain}/{label}")]),
            });
            steps.push(Step::Run {
                spec: ProcSpec::new("launchctl", &["bootstrap", &domain, &plist.display().to_string()]),
            });
        }
        Scheduler::Cron => match t.scope {
            Scope::System => steps.push(Step::Write {
                path: Path::new(CRON_D_DIR).join(format!("azdrive-{}", t.job)),
                content: units::cron_d(&unit)?,
                mode: 0o644,
            }),
            Scope::User => steps.push(Step::Crontab {
                block: units::crontab_block(&unit)?,
            }),
        },
    }
    Ok(steps)
}

fn read_existing(path: &Path) -> Result<Option<String>, Failure> {
    match fs::File::open(path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(READ_MAX)
                .read_to_end(&mut bytes)
                .map_err(|e| Failure::io(&path.display().to_string(), &e))?;
            Ok(Some(String::from_utf8_lossy(&bytes).to_string()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Failure::io(&path.display().to_string(), &e)),
    }
}

/// What a file is, compared with what would be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Existing {
    New,
    Same,
    Ours,
}

fn classify(cx: &Ctx<'_, '_>, path: &Path, content: &str, job: &str) -> Result<Existing, Failure> {
    let physical = cx.parts.platform.physical(path);
    match read_existing(&physical)? {
        None => Ok(Existing::New),
        Some(text) if !units::is_marked(&text, job) => Err(Failure::new(
            exit::CANNOT_CREATE,
            "not-ours",
            format!(
                "{} is there already, and azdrive did not write it. It is left as it is. Use another job name, or move the file away",
                path.display()
            ),
        )),
        Some(text) if text == content => Ok(Existing::Same),
        Some(_) => Ok(Existing::Ours),
    }
}

/// What one step came to.
#[derive(Clone, Debug)]
pub struct Done {
    pub kind: &'static str,
    pub path: Option<PathBuf>,
    pub command: Option<Vec<String>>,
    /// `new`, `changed`, `unchanged` for a file; `added`, `changed`, `unchanged`, `removed`,
    /// `absent` for a crontab; `run` for a program.
    pub state: &'static str,
    pub content: Option<String>,
    pub mode: Option<u32>,
}

fn argv(spec: &ProcSpec) -> Vec<String> {
    std::iter::once(spec.program.clone()).chain(spec.args.iter().cloned()).collect()
}

fn missing_program(program: &str, error: &std::io::Error) -> Failure {
    if error.kind() == std::io::ErrorKind::NotFound {
        Failure::new(exit::REFUSED, "tool-missing", format!("{program} is not installed or not on PATH"))
    } else {
        Failure::io(program, error)
    }
}

fn run_program(cx: &Ctx<'_, '_>, spec: &ProcSpec) -> Result<(), Failure> {
    let captured = cx.parts.runner.capture(spec).map_err(|e| missing_program(&spec.program, &e))?;
    if captured.exit.success() {
        return Ok(());
    }
    let tail = captured.exit.stderr_tail.trim();
    Err(Failure::new(
        exit::TOOL_FAILED,
        "step-failed",
        format!(
            "{} ended with {}{}. What was written before stays. Run the same command again once that is fixed",
            argv(spec).join(" "),
            captured.exit.describe(),
            if tail.is_empty() { String::new() } else { format!(": {tail}") }
        ),
    ))
}

/// The crontab of the user as text; nothing when there is none.
fn read_crontab(cx: &Ctx<'_, '_>) -> Result<String, Failure> {
    let spec = ProcSpec::new("crontab", &["-l"]);
    let captured = cx.parts.runner.capture(&spec).map_err(|e| missing_program("crontab", &e))?;
    if captured.exit.success() {
        // The text goes back whole with the job's block in it: a part of it, or letters that were
        // replaced, would take the rest of the crontab away.
        let whole = (!captured.cut).then(|| String::from_utf8(captured.stdout).ok()).flatten();
        return whole.ok_or_else(|| {
            Failure::new(
                exit::CANNOT_CREATE,
                "crontab-unreadable",
                "the crontab is longer than 64 KiB or is not UTF-8 text, so it is left as it is. Edit it with crontab -e; azdrive hook print shows the lines of a job",
            )
        });
    }
    if captured.exit.stderr_tail.to_ascii_lowercase().contains("no crontab") {
        return Ok(String::new());
    }
    Err(Failure::new(
        exit::TOOL_FAILED,
        "step-failed",
        format!("crontab -l ended with {}: {}", captured.exit.describe(), captured.exit.stderr_tail.trim()),
    ))
}

fn set_crontab(cx: &Ctx<'_, '_>, state_dir: &Path, text: &str, now: u64) -> Result<(), Failure> {
    let work = cx.parts.platform.physical(&state_dir.join("tmp"));
    perm::make_private_dir(&work)?;
    let file = work.join(format!("crontab-{}-{now}", std::process::id()));
    perm::write_file(&file, text.as_bytes(), 0o600, true)?;
    let spec = ProcSpec {
        program: "crontab".to_string(),
        args: vec![file.display().to_string()],
        env: Vec::new(),
    };
    let result = run_program(cx, &spec);
    let _ = fs::remove_file(&file);
    result
}

fn write_file_step(cx: &Ctx<'_, '_>, path: &Path, content: &str, mode: u32) -> Result<(), Failure> {
    let physical = cx.parts.platform.physical(path);
    if let Some(parent) = physical.parent() {
        perm::make_dir(parent, 0o755)?;
    }
    perm::write_file(&physical, content.as_bytes(), mode, true)
}

/// Looks at every step, then (unless `dry`) does them. A refusal is found before anything is done.
fn execute(cx: &mut Ctx<'_, '_>, t: &Target, steps: &[Step], dry: bool) -> Result<Vec<Done>, Failure> {
    let now = cx.parts.clock.now();
    let mut done = Vec::new();
    let mut crontab_text: Option<(String, Change)> = None;
    for step in steps {
        match step {
            Step::Write { path, content, mode } => {
                let state = match classify(cx, path, content, &t.job)? {
                    Existing::New => "new",
                    Existing::Ours => "changed",
                    Existing::Same => "unchanged",
                };
                done.push(Done {
                    kind: "write",
                    path: Some(path.clone()),
                    command: None,
                    state,
                    content: (state != "unchanged").then(|| content.clone()),
                    mode: Some(*mode),
                });
            }
            Step::Dir { path, mode } => {
                let there = cx.parts.platform.physical(path).is_dir();
                done.push(Done {
                    kind: "dir",
                    path: Some(path.clone()),
                    command: None,
                    state: if there { "exists" } else { "new" },
                    content: None,
                    mode: Some(*mode),
                });
            }
            Step::Run { spec } | Step::Try { spec } => done.push(Done {
                kind: "run",
                path: None,
                command: Some(argv(spec)),
                state: "run",
                content: None,
                mode: None,
            }),
            Step::Crontab { block } => {
                let existing = read_crontab(cx)?;
                let (text, change) = units::upsert_block(&existing, &t.job, block)?;
                done.push(Done {
                    kind: "crontab",
                    path: None,
                    command: Some(vec!["crontab".to_string()]),
                    state: match change {
                        Change::Added => "new",
                        Change::Updated => "changed",
                        Change::Unchanged => "unchanged",
                    },
                    content: (change != Change::Unchanged).then(|| block.clone()),
                    mode: None,
                });
                crontab_text = Some((text, change));
            }
        }
    }
    if dry {
        return Ok(done);
    }
    for step in steps {
        match step {
            Step::Write { path, content, mode } => {
                let unchanged = done.iter().any(|d| d.path.as_deref() == Some(path.as_path()) && d.state == "unchanged");
                if !unchanged {
                    write_file_step(cx, path, content, *mode)?;
                }
            }
            Step::Dir { path, mode } => perm::make_dir(&cx.parts.platform.physical(path), *mode)?,
            Step::Run { spec } => run_program(cx, spec)?,
            Step::Try { spec } => {
                // A job that is not loaded cannot be stopped: that is what the step is for.
                let _ = run_program(cx, spec);
            }
            Step::Crontab { .. } => {
                if let Some((text, change)) = &crontab_text {
                    if *change != Change::Unchanged {
                        set_crontab(cx, &t.state_dir, text, now)?;
                    }
                }
            }
        }
    }
    Ok(done)
}

fn mode_text(mode: u32) -> String {
    format!("{mode:o}")
}

fn indent(text: &str) -> String {
    text.lines().map(|l| format!("| {l}\n")).collect()
}

fn render_dry(title: &str, t: &Target, command: &str, done: &[Done], warnings: &[String]) -> String {
    let mut out = format!("{title}: dry run, nothing is changed. Add --yes to do it.\n\n");
    out.push_str(&format!("scheduler  {} ({} scope): {}\n", t.scheduler.word(), t.scope.word(), t.why));
    out.push_str(&format!("schedule   {} (local time)\n", t.schedule.describe()));
    out.push_str(&format!("runs       {command}\n"));
    if let Some(user) = &t.run_as {
        out.push_str(&format!("as user    {user}\n"));
    }
    out.push('\n');
    for item in done {
        match (item.kind, item.path.as_deref()) {
            ("write", Some(path)) => {
                let mode = item.mode.map(mode_text).unwrap_or_default();
                match item.state {
                    "unchanged" => out.push_str(&format!("unchanged  {} (already as it should be)\n", path.display())),
                    state => {
                        out.push_str(&format!("{state:<10} {} (mode {mode})\n", path.display()));
                        out.push_str(&indent(item.content.as_deref().unwrap_or("")));
                    }
                }
            }
            ("dir", Some(path)) => {
                if item.state == "new" {
                    out.push_str(&format!("new        {} (a folder, mode {})\n", path.display(), item.mode.map(mode_text).unwrap_or_default()));
                }
            }
            ("crontab", _) => match item.state {
                "unchanged" => out.push_str("unchanged  the crontab of this user (the block is there already)\n"),
                state => {
                    out.push_str(&format!("{state:<10} a block in the crontab of this user\n"));
                    out.push_str(&indent(item.content.as_deref().unwrap_or("")));
                }
            },
            (_, _) => {
                out.push_str(&format!("run        {}\n", item.command.as_deref().unwrap_or(&[]).join(" ")));
            }
        }
    }
    for warning in warnings {
        out.push_str(&format!("\nwarning: {warning}\n"));
    }
    out
}

fn json_done(done: &[Done]) -> Vec<Value> {
    done.iter()
        .map(|d| {
            json!({
                "kind": d.kind,
                "state": d.state,
                "path": d.path.as_ref().map(|p| p.display().to_string()),
                "command": d.command,
                "mode": d.mode,
                "content": d.content,
            })
        })
        .collect()
}

/// The words of what runs.
fn command_line(t: &Target) -> String {
    format!("{} backup run {}", t.exe.display(), t.job)
}

fn warn_line(cx: &mut Ctx<'_, '_>, text: &str) {
    let _ = writeln!(cx.io.stderr, "azdrive: warning: {text}");
}

/// Things that will go wrong when the job runs, found now. They never stop an install: the login may
/// come after it.
fn warnings(cx: &Ctx<'_, '_>, t: &Target, root: bool) -> Vec<String> {
    let platform = &cx.parts.platform;
    let mut out = Vec::new();
    if t.scope == Scope::System && !root {
        out.push("you are not root, so --yes is refused. Run it with sudo, or add --user".to_string());
    }
    let dir = &t.config_dir;
    let login = if t.scope == Scope::System { " --system" } else { "" };
    if !platform.physical(&dir.join("link.json")).is_file() {
        out.push(format!(
            "there is no login in {}: the job fails until you run: azdrive login --from-link FILE{login}",
            dir.display()
        ));
    }
    if !platform.physical(&dir.join("recipient.pub")).is_file() {
        out.push(format!(
            "there is no public key in {}: a backup is sealed to it. Make one with azdrive keygen and give it with azdrive login --recipient FILE{login}",
            dir.display()
        ));
    }
    if t.scope == Scope::User && t.scheduler == Scheduler::Systemd {
        let user = cx.parts.vars.get("USER").cloned().unwrap_or_default();
        let linger = Path::new("/var/lib/systemd/linger").join(&user);
        if !user.is_empty() && !platform.physical(&linger).exists() {
            out.push(format!(
                "a user timer runs only while {user} is logged in unless lingering is on. As root: loginctl enable-linger {user}"
            ));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(user) = t.run_as.as_deref().filter(|user| *user != "root") {
            let mode = fs::metadata(platform.physical(dir)).map(|m| m.permissions().mode()).unwrap_or(0o755);
            if mode & 0o005 == 0 {
                out.push(format!(
                    "{} is not readable by others (mode {:o}), so {user} cannot read the job in it. Run: chmod 755 {}",
                    dir.display(),
                    mode & 0o777,
                    dir.display()
                ));
            }
        }
    }
    out
}

fn is_file_flag(arg: &str) -> Option<(&str, Option<&str>)> {
    for flag in ["--password-file", "--recipient", "--secret-file", "--link", "--config", "--prom-dir", "--state-dir"] {
        if arg == flag {
            return Some((flag, None));
        }
        if let Some(value) = arg.strip_prefix(&format!("{flag}=")) {
            return Some((flag, Some(value)));
        }
    }
    (arg == "-r").then_some(("-r", None))
}

/// The arguments after `--` of the install of `job`: a backup command, with absolute paths for files.
fn check_job_args(job: &str, words_of_job: &[String]) -> Result<(), Failure> {
    let ok = words_of_job.first().map(String::as_str) == Some("backup")
        && matches!(words_of_job.get(1).map(String::as_str), Some("db" | "dir" | "command" | "prune" | "verify"));
    if !ok {
        return Err(Failure::usage(
            "the job after -- starts with backup db, backup dir, backup command, backup prune or backup verify, for example: -- backup db postgres shop --keep-daily 7",
        ));
    }
    let absolute = |flag: &str, value: &str| -> Result<(), Failure> {
        if Path::new(value).is_absolute() {
            Ok(())
        } else {
            Err(Failure::usage(format!(
                "the job runs from another folder than this one, so {flag} takes an absolute path, not \"{value}\""
            )))
        }
    };
    let mut words = words_of_job.iter();
    while let Some(arg) = words.next() {
        if arg == "--" {
            break;
        }
        match is_file_flag(arg) {
            Some((flag, Some(value))) => absolute(flag, value)?,
            Some((flag, None)) => {
                if let Some(value) = words.next() {
                    absolute(flag, value)?;
                }
            }
            None => {}
        }
    }
    // The job file is readable by everyone, so a password is refused here and not first when it runs. Read
    // as the run will read it: a flag may stand before the engine.
    let what = words_of_job.get(1).map(String::as_str);
    let command = match what {
        Some("db") => spec::find("backup db"),
        Some("command") => spec::find("backup command"),
        Some("dir") => spec::find("backup dir"),
        _ => None,
    };
    let Some(command) = command else {
        return Ok(());
    };
    let parsed = args::parse(command, words_of_job.get(2..).unwrap_or(&[]))?;
    if what == Some("dir") {
        return match parsed.positionals.as_slice() {
            [path] => absolute("backup dir", path),
            _ => Err(Failure::usage("backup dir takes one folder, for example: -- backup dir /srv/www --keep-daily 7")),
        };
    }
    if what == Some("command") {
        return engines::check_command(&parsed.rest);
    }
    let engine = parsed.positionals.first().and_then(|word| engines::engine_of(word)).unwrap_or("");
    let database = parsed.positionals.get(1);
    if engine == "sqlite" && database.is_some_and(|p| !Path::new(p).is_absolute()) {
        return Err(Failure::usage("the job runs from another folder than this one, so the sqlite file takes an absolute path"));
    }
    engines::check_extra(engine, &parsed.rest).map_err(|mut failure| {
        failure.message = format!("the job {job}: {}", failure.message);
        failure
    })
}

/// `azdrive hook install <job> [-- backup ...]`
///
/// # Errors
///
/// A failure with the exit status of its cause: 64 for the arguments, 2 when no scheduler is
/// there, 66 for a job that does not exist, 73 for a file that is not azdrive's, 77 without root for
/// the system scope and for a job that somebody else can change, 10 for a step that failed.
pub fn install(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let job = job_name(cx, "hook install")?;
    let scope = scope_of(cx)?;
    // The arguments first: to find the scheduler of a user, `systemctl` is started.
    let job_args = (!cx.parsed.rest.is_empty()).then(|| cx.parsed.rest.clone());
    if let Some(args) = &job_args {
        check_job_args(&job, args)?;
        units::job_file(&job, args)?;
    }
    let mut t = target(cx, &job, scope)?;
    let left_out = match t.scope {
        Scope::System => for_the_system(cx, &mut t, job_args.as_deref())?,
        Scope::User => Vec::new(),
    };
    let root = t.scope == Scope::User || is_root(cx);
    let steps = install_steps(&t, job_args.as_deref())?;
    if job_args.is_none() {
        let have = cx.parts.platform.physical(&job_path(&t)).is_file()
            || cx.parts.platform.physical(&config::system_config_dir(&cx.parts.vars).join("jobs").join(format!("{}.job", t.job))).is_file();
        if !have {
            return Err(job_missing(&t));
        }
    }
    let dry = !cx.parsed.has("yes");
    if !dry && !root {
        return Err(Failure::new(
            exit::DENIED,
            "needs-root",
            format!("the system scope writes to {SYSTEMD_SYSTEM_DIR} and {CRON_D_DIR}, which needs root. Run it with sudo, or add --user"),
        ));
    }
    let mut notes = warnings(cx, &t, root);
    notes.extend(left_out);
    let done = execute(cx, &t, &steps, dry)?;
    let command = command_line(&t);
    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "hook install",
            "dry_run": dry,
            "job": t.job,
            "scheduler": t.scheduler.word(),
            "scope": t.scope.word(),
            "why": t.why,
            "schedule": t.schedule.describe(),
            "runs": command,
            "run_as": t.run_as,
            "steps": json_done(&done),
            "warnings": notes,
        }));
    }
    if dry {
        let text = render_dry(&format!("azdrive hook install {}", t.job), &t, &command, &done, &notes);
        return cx.print(&text);
    }
    for item in &done {
        let line = match (item.kind, item.path.as_deref(), item.state) {
            ("dir", _, "exists") => continue,
            ("dir", Some(path), _) => format!("made the folder {}", path.display()),
            ("write", Some(path), "unchanged") => format!("unchanged {}", path.display()),
            ("write", Some(path), _) => format!("wrote {}", path.display()),
            ("crontab", _, "unchanged") => "unchanged the crontab".to_string(),
            ("crontab", _, _) => "wrote the block in the crontab".to_string(),
            _ => format!("ran {}", item.command.as_deref().unwrap_or(&[]).join(" ")),
        };
        cx.note(&line);
    }
    for warning in &notes {
        warn_line(cx, warning);
    }
    cx.note(&format!(
        "installed {}: {} ({}), {}. See it with: azdrive hook status {}",
        t.job,
        t.scheduler.word(),
        t.scope.word(),
        t.schedule.describe(),
        t.job
    ));
    Ok(())
}

/// The container snippet the flags ask for, if any.
fn snippet_kind(cx: &Ctx<'_, '_>) -> Result<Option<&'static str>, Failure> {
    let asked: Vec<&'static str> = ["kubernetes-cronjob", "compose-sidecar", "docker-run"]
        .into_iter()
        .filter(|flag| cx.parsed.has(flag))
        .collect();
    match asked.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        _ => Err(Failure::usage("--kubernetes-cronjob, --compose-sidecar and --docker-run exclude each other")),
    }
}

fn print_snippet(cx: &mut Ctx<'_, '_>, kind: &str, job: &str) -> Result<(), Failure> {
    if ["scheduler", "user", "system", "run-as", "exe"].iter().any(|flag| cx.parsed.has(flag)) {
        return Err(Failure::usage(format!(
            "--{kind} prints a snippet for a container: --scheduler, --system, --user, --run-as and --exe do not apply"
        )));
    }
    if cx.parsed.rest.is_empty() {
        return Err(Failure::usage(format!(
            "--{kind} needs the backup after --, for example: azdrive hook print {job} --{kind} -- backup db postgres shop --set shop"
        )));
    }
    check_job_args(job, &cx.parsed.rest)?;
    let args = &cx.parsed.rest;
    let word = args.get(1).map(String::as_str);
    let named = args.iter().take_while(|a| *a != "--").any(|a| a == "--set" || a.starts_with("--set="));
    if word == Some("db") && !named {
        return Err(Failure::usage(format!(
            "--{kind}: the container keeps nothing between two runs, so name the set of its backups: --set NAME"
        )));
    }
    let server = match server::given_id(cx.settings)? {
        None if matches!(word, Some("db" | "command")) => Some(server::new_id(&mut *cx.parts.entropy)?),
        given => given,
    };
    let schedule = schedule::parse(cx.parsed.value("every"), cx.parsed.value("at"), cx.parsed.value("on"))?;
    let input = snippets::SnippetInput {
        job,
        args: &cx.parsed.rest,
        schedule: &schedule,
        image: cx.parsed.value("image").unwrap_or("azdrive:latest"),
        secret_name: cx.parsed.value("secret-name").unwrap_or("azdrive-login"),
        server: server.as_deref(),
    };
    let text = match kind {
        "kubernetes-cronjob" => snippets::kubernetes_cronjob(&input)?,
        "compose-sidecar" => snippets::compose_sidecar(&input)?,
        _ => snippets::docker_run(&input)?,
    };
    if cx.settings.json {
        return cx.print_json(&json!({ "ok": true, "command": "hook print", "job": job, "kind": kind, "content": text }));
    }
    cx.print(&text)
}

/// `azdrive hook print <job> [-- backup ...]`: the files of an install, or a snippet for a
/// container, and nothing else. It reads nothing of this computer and starts nothing.
///
/// # Errors
///
/// A usage failure (64) for arguments that are not a job.
pub fn print(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let job = job_name(cx, "hook print")?;
    if let Some(kind) = snippet_kind(cx)? {
        return print_snippet(cx, kind, &job);
    }
    for flag in ["image", "secret-name"] {
        if cx.parsed.has(flag) {
            return Err(Failure::usage(format!(
                "--{flag} goes with --kubernetes-cronjob, --compose-sidecar or --docker-run"
            )));
        }
    }
    let scope = if cx.parsed.has("user") { Scope::User } else { Scope::System };
    let schedule = schedule::parse(cx.parsed.value("every"), cx.parsed.value("at"), cx.parsed.value("on"))?;
    let scheduler = Scheduler::named(cx.parsed.value("scheduler").unwrap_or("systemd"))?;
    let exe = match cx.parsed.value("exe") {
        Some(path) if Path::new(path).is_absolute() => PathBuf::from(path),
        Some(path) => return Err(Failure::usage(format!("--exe takes an absolute path, not \"{path}\""))),
        None => cx.parts.platform.exe.clone(),
    };
    let (config_dir, state_dir) = config_and_state(&cx.parts.vars, scope, &job);
    let unit_dir = unit_dir_of(&cx.parts.vars, scheduler, scope)?;
    let domain = match (scheduler, scope) {
        (Scheduler::Launchd, Scope::System) => Some("system".to_string()),
        (Scheduler::Launchd, Scope::User) => Some("gui/$(id -u)".to_string()),
        _ => None,
    };
    let t = Target {
        job,
        scope,
        scheduler,
        why: "named with --scheduler".to_string(),
        schedule,
        // the printed unit says it, too, when the job is one of root
        run_as: match scope {
            Scope::System => Some(cx.parsed.value("run-as").unwrap_or("root").to_string()),
            Scope::User => cx.parsed.value("run-as").map(str::to_string),
        },
        exe,
        config_dir,
        state_dir,
        path_var: cx.parts.vars.get("PATH").cloned(),
        unit_dir,
        domain,
    };
    let job_args = (!cx.parsed.rest.is_empty()).then(|| cx.parsed.rest.clone());
    if let Some(args) = &job_args {
        check_job_args(&t.job, args)?;
    }
    let steps = install_steps(&t, job_args.as_deref())?;
    if cx.settings.json {
        let items: Vec<Value> = steps
            .iter()
            .map(|s| match s {
                Step::Write { path, content, mode } => json!({ "kind": "write", "path": path.display().to_string(), "mode": mode, "content": content }),
                Step::Dir { path, mode } => json!({ "kind": "dir", "path": path.display().to_string(), "mode": mode }),
                Step::Run { spec } | Step::Try { spec } => json!({ "kind": "run", "command": argv(spec) }),
                Step::Crontab { block } => json!({ "kind": "crontab", "content": block }),
            })
            .collect();
        return cx.print_json(&json!({ "ok": true, "command": "hook print", "job": t.job, "scheduler": t.scheduler.word(), "scope": t.scope.word(), "steps": items }));
    }
    let mut text = String::new();
    for step in &steps {
        match step {
            Step::Write { path, content, .. } => text.push_str(&format!("### {}\n{content}\n", path.display())),
            Step::Dir { path, mode } => text.push_str(&format!("### make the folder {} (mode {})\n\n", path.display(), mode_text(*mode))),
            Step::Run { spec } | Step::Try { spec } => text.push_str(&format!("### run: {}\n\n", argv(spec).join(" "))),
            Step::Crontab { block } => text.push_str(&format!("### add to the crontab (crontab -e)\n{block}\n")),
        }
    }
    cx.print(&text)
}

/// What an uninstall finds.
#[derive(Debug, Default)]
struct Found {
    files: Vec<PathBuf>,
    job_file: Option<PathBuf>,
    /// The command that stops the job before its files go.
    stop: Option<ProcSpec>,
    /// systemd must read its units again.
    reload: bool,
    crontab_after: Option<String>,
    left_alone: Vec<PathBuf>,
}

fn look(cx: &Ctx<'_, '_>, path: &Path, job: &str, found: &mut Found) -> Result<bool, Failure> {
    match read_existing(&cx.parts.platform.physical(path))? {
        None => Ok(false),
        Some(text) if units::is_marked(&text, job) => Ok(true),
        Some(_) => {
            found.left_alone.push(path.to_path_buf());
            Ok(false)
        }
    }
}

fn discover(cx: &Ctx<'_, '_>, t: &Target, job: &str) -> Result<Found, Failure> {
    let mut found = Found::default();
    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Ok(Some(dir)) = unit_dir_of(&cx.parts.vars, Scheduler::Systemd, t.scope) {
        candidates.push((dir.join(format!("azdrive-{job}.service")), "unit"));
        candidates.push((dir.join(format!("azdrive-{job}.timer")), "timer"));
    }
    if let Ok(Some(dir)) = unit_dir_of(&cx.parts.vars, Scheduler::Launchd, t.scope) {
        candidates.push((dir.join(format!("{}.plist", units::launchd_label(job))), "plist"));
    }
    if t.scope == Scope::System {
        candidates.push((Path::new(CRON_D_DIR).join(format!("azdrive-{job}")), "cron"));
    }
    for (path, kind) in candidates {
        if !look(cx, &path, job, &mut found)? {
            continue;
        }
        match kind {
            "timer" => {
                let unit = format!("azdrive-{job}.timer");
                let mut args = Vec::new();
                if t.scope == Scope::User {
                    args.push("--user");
                }
                args.extend(["disable", "--now"]);
                args.push(&unit);
                found.stop = Some(ProcSpec::new("systemctl", &args));
                found.reload = true;
            }
            "unit" => found.reload = true,
            "plist" => {
                let domain = launchd_domain(cx, t.scope)?;
                found.stop = Some(ProcSpec::new("launchctl", &["bootout", &format!("{domain}/{}", units::launchd_label(job))]));
            }
            _ => {}
        }
        found.files.push(path);
    }
    if t.scope == Scope::User && cx.parts.runner.find("crontab").is_some() {
        let existing = read_crontab(cx)?;
        let (after, removed) = units::remove_block(&existing, job)?;
        if removed {
            found.crontab_after = Some(after);
        }
    }
    let jobs = job_path(t);
    if look(cx, &jobs, job, &mut found)? {
        found.job_file = Some(jobs);
    }
    Ok(found)
}

/// `azdrive hook uninstall <job>`
///
/// # Errors
///
/// A failure with the exit status of its cause: 77 without root for the system scope, 10 for a step
/// that failed. A job that is not installed is not an error.
pub fn uninstall(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let job = job_name(cx, "hook uninstall")?;
    let scope = scope_of(cx)?;
    let facts = gather(cx, scope);
    let t = Target {
        job: job.clone(),
        scope,
        scheduler: if facts.systemctl && (facts.systemd_dir || scope == Scope::User) { Scheduler::Systemd } else { Scheduler::Cron },
        why: String::new(),
        schedule: schedule::parse(None, None, None)?,
        run_as: None,
        exe: cx.parts.platform.exe.clone(),
        config_dir: config_and_state(&cx.parts.vars, scope, &job).0,
        state_dir: config_and_state(&cx.parts.vars, scope, &job).1,
        path_var: None,
        unit_dir: None,
        domain: None,
    };
    let found = discover(cx, &t, &job)?;
    let dry = !cx.parsed.has("yes");
    let keep_job = cx.parsed.has("keep-job");
    let root = scope == Scope::User || is_root(cx);
    let nothing = found.files.is_empty() && found.crontab_after.is_none() && found.job_file.is_none();
    if !dry && !root && !nothing {
        return Err(Failure::new(
            exit::DENIED,
            "needs-root",
            "the system scope removes files of /etc, which needs root. Run it with sudo, or add --user".to_string(),
        ));
    }
    let mut lines: Vec<(String, String)> = Vec::new();
    let mut steps: Vec<ProcSpec> = Vec::new();
    if let Some(spec) = &found.stop {
        steps.push(spec.clone());
    }
    for path in &found.files {
        lines.push(("remove".to_string(), path.display().to_string()));
    }
    if found.crontab_after.is_some() {
        lines.push(("remove".to_string(), "the block of the job in the crontab of this user".to_string()));
    }
    if let Some(path) = &found.job_file {
        if keep_job {
            lines.push(("keep".to_string(), format!("{} (--keep-job)", path.display())));
        } else {
            lines.push(("remove".to_string(), path.display().to_string()));
        }
    }
    let mut after: Vec<ProcSpec> = Vec::new();
    if found.reload {
        after.push(ProcSpec::new("systemctl", if scope == Scope::User { &["--user", "daemon-reload"][..] } else { &["daemon-reload"][..] }));
    }
    let mut notes: Vec<String> = found
        .left_alone
        .iter()
        .map(|p| format!("{} is there and azdrive did not write it, so it is left as it is", p.display()))
        .collect();
    if !dry {
        for spec in &steps {
            if let Err(failure) = run_program(cx, spec) {
                notes.push(format!("{} (the files are removed all the same)", failure.message));
            }
        }
        for path in &found.files {
            let physical = cx.parts.platform.physical(path);
            fs::remove_file(&physical).map_err(|e| Failure::io(&path.display().to_string(), &e))?;
        }
        if let Some(text) = &found.crontab_after {
            if text.trim().is_empty() {
                run_program(cx, &ProcSpec::new("crontab", &["-r"]))?;
            } else {
                let now = cx.parts.clock.now();
                set_crontab(cx, &t.state_dir, text, now)?;
            }
        }
        if let (Some(path), false) = (&found.job_file, keep_job) {
            let physical = cx.parts.platform.physical(path);
            fs::remove_file(&physical).map_err(|e| Failure::io(&path.display().to_string(), &e))?;
        }
        for spec in &after {
            if let Err(failure) = run_program(cx, spec) {
                notes.push(failure.message);
            }
        }
    }
    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "hook uninstall",
            "dry_run": dry,
            "job": job,
            "scope": scope.word(),
            "removed": lines.iter().filter(|(k, _)| k == "remove").map(|(_, v)| v.clone()).collect::<Vec<_>>(),
            "kept": lines.iter().filter(|(k, _)| k == "keep").map(|(_, v)| v.clone()).collect::<Vec<_>>(),
            "installed": !nothing,
            "warnings": notes,
        }));
    }
    let mut text = String::new();
    if nothing {
        text.push_str(&format!("azdrive hook uninstall {job}: {} hook {job} is not installed here. Nothing to remove.\n", scope.word()));
    } else if dry {
        text.push_str(&format!("azdrive hook uninstall {job}: dry run, nothing is changed. Add --yes to do it.\n\n"));
        for spec in &steps {
            text.push_str(&format!("run        {}\n", argv(spec).join(" ")));
        }
        for (kind, what) in &lines {
            text.push_str(&format!("{kind:<10} {what}\n"));
        }
        for spec in &after {
            text.push_str(&format!("run        {}\n", argv(spec).join(" ")));
        }
    } else {
        for (kind, what) in &lines {
            text.push_str(&format!("{} {what}\n", if kind == "remove" { "removed" } else { "kept" }));
        }
        text.push_str(&format!("uninstalled {job} ({} scope)\n", scope.word()));
    }
    if dry || nothing {
        for note in &notes {
            text.push_str(&format!("\nwarning: {note}\n"));
        }
        return cx.print(&text);
    }
    for line in text.lines() {
        cx.note(line);
    }
    for note in &notes {
        warn_line(cx, note);
    }
    Ok(())
}

/// One installed hook, as `status` found it.
#[derive(Debug)]
struct Entry {
    job: String,
    scheduler: Scheduler,
    scope: Scope,
    files: Vec<PathBuf>,
    schedule: String,
    details: Vec<(String, String)>,
}

fn names_in(cx: &Ctx<'_, '_>, dir: &Path, prefix: &str, suffix: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(cx.parts.platform.physical(dir)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.starts_with(prefix) && n.ends_with(suffix))
        .collect();
    names.sort();
    names
}

fn systemd_details(cx: &Ctx<'_, '_>, scope: Scope, job: &str) -> Vec<(String, String)> {
    let mut details = Vec::new();
    let mut query = |unit: String, props: &[&str]| {
        let mut args: Vec<String> = Vec::new();
        if scope == Scope::User {
            args.push("--user".to_string());
        }
        args.extend(["show".to_string(), unit]);
        for p in props {
            args.push("-p".to_string());
            args.push((*p).to_string());
        }
        let spec = ProcSpec {
            program: "systemctl".to_string(),
            args,
            env: Vec::new(),
        };
        if let Ok(captured) = cx.parts.runner.capture(&spec) {
            for line in String::from_utf8_lossy(&captured.stdout).lines() {
                if let Some((key, value)) = line.split_once('=') {
                    if !value.trim().is_empty() {
                        details.push((key.to_string(), value.trim().to_string()));
                    }
                }
            }
        }
    };
    query(
        format!("azdrive-{job}.timer"),
        &["UnitFileState", "ActiveState", "NextElapseUSecRealtime", "LastTriggerUSec"],
    );
    query(format!("azdrive-{job}.service"), &["Result", "ExecMainStatus"]);
    details
}

/// The calendar of a property list as `Hour=3 Minute=15`.
fn plist_schedule(text: &str) -> String {
    let mut in_calendar = false;
    let mut key: Option<String> = None;
    let mut parts: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line == "<key>StartCalendarInterval</key>" {
            in_calendar = true;
        } else if in_calendar && line == "</dict>" {
            break;
        } else if in_calendar {
            if let Some(k) = line.strip_prefix("<key>").and_then(|l| l.strip_suffix("</key>")) {
                key = Some(k.to_string());
            } else if let (Some(k), Some(v)) = (&key, line.strip_prefix("<integer>").and_then(|l| l.strip_suffix("</integer>"))) {
                parts.push(format!("{k}={v}"));
            }
        }
    }
    parts.join(" ")
}

/// What `launchctl print` says about a loaded job: `state`, `runs`, `last exit code`.
fn launchd_details(cx: &Ctx<'_, '_>, scope: Scope, job: &str) -> Vec<(String, String)> {
    let Ok(domain) = launchd_domain(cx, scope) else {
        return Vec::new();
    };
    let spec = ProcSpec::new("launchctl", &["print", &format!("{domain}/{}", units::launchd_label(job))]);
    let mut details = Vec::new();
    if let Ok(captured) = cx.parts.runner.capture(&spec) {
        for line in String::from_utf8_lossy(&captured.stdout).lines() {
            let Some((key, value)) = line.trim().split_once(" = ") else {
                continue;
            };
            if matches!(key, "state" | "runs" | "last exit code") {
                details.push((key.to_string(), value.trim().to_string()));
            }
        }
    }
    details
}

fn timer_schedule(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("OnCalendar="))
        .unwrap_or("")
        .trim()
        .to_string()
}

fn collect(cx: &Ctx<'_, '_>, filter: Option<&str>) -> Result<Vec<Entry>, Failure> {
    let mut entries = Vec::new();
    let mut systemd_dirs = vec![(Scope::System, PathBuf::from(SYSTEMD_SYSTEM_DIR))];
    if let Ok(home) = user_config_home(&cx.parts.vars) {
        systemd_dirs.push((Scope::User, home.join("systemd").join("user")));
    }
    for (scope, dir) in systemd_dirs {
        for name in names_in(cx, &dir, "azdrive-", ".timer") {
            let path = dir.join(&name);
            let Some(text) = read_existing(&cx.parts.platform.physical(&path))? else {
                continue;
            };
            let Some(job) = units::marked_job(&text) else {
                continue;
            };
            if filter.is_some_and(|f| f != job) {
                continue;
            }
            entries.push(Entry {
                scheduler: Scheduler::Systemd,
                scope,
                files: vec![dir.join(format!("azdrive-{job}.service")), path],
                schedule: timer_schedule(&text),
                details: systemd_details(cx, scope, &job),
                job,
            });
        }
    }
    let mut launchd_dirs = vec![(Scope::System, PathBuf::from(LAUNCHD_SYSTEM_DIR))];
    if let Ok(home) = home_of(&cx.parts.vars) {
        launchd_dirs.push((Scope::User, home.join("Library").join("LaunchAgents")));
    }
    for (scope, dir) in launchd_dirs {
        for name in names_in(cx, &dir, units::LAUNCHD_PREFIX, ".plist") {
            let path = dir.join(&name);
            let Some(text) = read_existing(&cx.parts.platform.physical(&path))? else {
                continue;
            };
            let Some(job) = units::marked_job(&text) else {
                continue;
            };
            if filter.is_some_and(|f| f != job) || name != format!("{}.plist", units::launchd_label(&job)) {
                continue;
            }
            entries.push(Entry {
                scheduler: Scheduler::Launchd,
                scope,
                schedule: plist_schedule(&text),
                details: launchd_details(cx, scope, &job),
                files: vec![path],
                job,
            });
        }
    }
    for name in names_in(cx, Path::new(CRON_D_DIR), "azdrive-", "") {
        let path = Path::new(CRON_D_DIR).join(&name);
        let Some(text) = read_existing(&cx.parts.platform.physical(&path))? else {
            continue;
        };
        let Some(job) = units::marked_job(&text) else {
            continue;
        };
        if filter.is_some_and(|f| f != job) {
            continue;
        }
        let schedule = text
            .lines()
            .find(|l| !l.trim().is_empty() && !l.starts_with('#') && !l.contains('='))
            .map(|l| units::first_fields(l, 5))
            .unwrap_or_default();
        entries.push(Entry {
            job,
            scheduler: Scheduler::Cron,
            scope: Scope::System,
            files: vec![path],
            schedule,
            details: Vec::new(),
        });
    }
    if cx.parts.runner.find("crontab").is_some() {
        if let Ok(text) = read_crontab(cx) {
            for line in text.lines() {
                let Some(rest) = line.strip_prefix("# BEGIN ") else {
                    continue;
                };
                let Some(job) = units::marked_job(rest) else {
                    continue;
                };
                if filter.is_some_and(|f| f != job) {
                    continue;
                }
                entries.push(Entry {
                    schedule: units::block_schedule(&text, &job).unwrap_or_default(),
                    job,
                    scheduler: Scheduler::Cron,
                    scope: Scope::User,
                    files: Vec::new(),
                    details: Vec::new(),
                });
            }
        }
    }
    Ok(entries)
}

/// The last runs, from the status files of the state folder.
fn last_runs(cx: &Ctx<'_, '_>, state_dir: &Path) -> Vec<Value> {
    let dir = cx.parts.platform.physical(&state_dir.join("status"));
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|p| fs::read(p).ok())
        .filter_map(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .collect()
}

/// `azdrive hook status [<job>]`
///
/// # Errors
///
/// A failure (74) for a folder that cannot be read.
pub fn status(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let filter = match cx.parsed.positionals.as_slice() {
        [] => None,
        [job] if units::valid_job(job) => Some(job.clone()),
        _ => return Err(Failure::usage("hook status: name one job, or none for all")),
    };
    let entries = collect(cx, filter.as_deref())?;
    let mut runs: Vec<(Scope, String, Value)> = Vec::new();
    for entry in &entries {
        let (_, state_dir) = config_and_state(&cx.parts.vars, entry.scope, &entry.job);
        if entry.scope == Scope::System || !runs.iter().any(|(s, _, _)| *s == Scope::User) {
            for value in last_runs(cx, &state_dir) {
                runs.push((entry.scope, entry.job.clone(), value));
            }
        }
    }
    if cx.settings.json {
        let mut text = String::new();
        for entry in &entries {
            let details: serde_json::Map<String, Value> = entry.details.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
            let line = json!({
                "kind": "hook",
                "job": entry.job,
                "scheduler": entry.scheduler.word(),
                "scope": entry.scope.word(),
                "schedule": entry.schedule,
                "files": entry.files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                "details": details,
            });
            text.push_str(&format!("{line}\n"));
        }
        for (scope, job, value) in &runs {
            text.push_str(&format!("{}\n", json!({ "kind": "run", "scope": scope.word(), "job": job, "status": value })));
        }
        return cx.print(&text);
    }
    if entries.is_empty() {
        let what = filter.map_or_else(|| "no hook".to_string(), |j| format!("no hook {j}"));
        return cx.print(&format!("{what} is installed here. Install one with: azdrive hook install JOB -- backup db ...\n"));
    }
    let mut text = String::new();
    for entry in &entries {
        let get = |key: &str| entry.details.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        let state = match (get("UnitFileState"), get("ActiveState"), get("state")) {
            (Some(file), Some(active), _) => format!("{file}, {active}"),
            (_, _, Some(launchd)) => format!("loaded, {launchd}"),
            _ => "installed".to_string(),
        };
        text.push_str(&format!("{}: {} ({} scope), {state}\n", entry.job, entry.scheduler.word(), entry.scope.word()));
        text.push_str(&format!("  schedule: {}\n", entry.schedule));
        if let Some(next) = get("NextElapseUSecRealtime") {
            text.push_str(&format!("  next run: {next}\n"));
        }
        if let Some(last) = get("LastTriggerUSec") {
            let result = get("Result").map(|r| format!(", result {r}")).unwrap_or_default();
            text.push_str(&format!("  last run: {last}{result}\n"));
        }
        if let Some(code) = get("last exit code") {
            let runs = get("runs").map(|n| format!(", {n} runs since it was loaded")).unwrap_or_default();
            text.push_str(&format!("  last exit code: {code}{runs}\n"));
        }
        for file in &entry.files {
            text.push_str(&format!("  file: {}\n", file.display()));
        }
    }
    for (scope, job, value) in &runs {
        let set = value.get("set").and_then(Value::as_str).unwrap_or("?");
        let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let finished = value.get("finished").and_then(Value::as_u64).unwrap_or(0);
        let tail = if ok {
            value.get("key").and_then(Value::as_str).map(|k| format!(", {k}")).unwrap_or_default()
        } else {
            value.get("error").and_then(Value::as_str).map(|e| format!(": {e}")).unwrap_or_default()
        };
        text.push_str(&format!(
            "backup {set} ({job}, {} scope): {} at {} UTC{tail}\n",
            scope.word(),
            if ok { "ok" } else { "failed" },
            timefmt::utc(finished)
        ));
    }
    cx.print(&text)
}

#[cfg(test)]
#[path = "hook_test.rs"]
mod hook_test;
