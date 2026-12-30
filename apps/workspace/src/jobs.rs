//! The manager's work on an azul `Thread`: installing, checking, updating, reverting, removing,
//! and the apps' "Update now". No callback waits on the network or the disk: each step's outcome
//! comes back to the window as a write-back ([`Progress`], `crate::on_progress`).

use std::path::Path;

use azul::{
    option::OptionThreadSendMsg,
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSendMsg, ThreadSender, ThreadWriteBackMsg},
};
use azul_appkit::{
    azlin_config::{AzlinConfig, Channel},
    update::{
        install, read_json,
        trial::{self, DidNotStart, Started, Trial, Verdict, Watch},
        unix_now, AzulEngine, AppPaths, Registration, Release, UpdateEngine,
    },
};

use crate::model::{self, AppEntry, Fetching, Installed, PackageManager, Status, StorageAnswer};

/// One piece of work.
pub(crate) enum Job {
    /// The first install of `apps` from `channel`. The wizard's choices go into the config before: the channel and auto-update for every app, the install folder
    /// when it is not the default one.
    Install {
        apps: Vec<&'static AppEntry>,
        channel: Channel,
        autoupdate: bool,
        install_dir: Option<String>,
    },
    /// Read the installed apps again (their registrations and owners).
    Load,
    /// Check (and stage, as each app's policy says) every app of `apps`.
    Check { apps: Vec<Installed> },
    /// Update each app to its release (`None`: look for it first).
    Update {
        apps: Vec<(Installed, Option<Release>)>,
    },
    Revert { entry: &'static AppEntry },
    /// Put the version before back in place of the one that did not open.
    GoBack { entry: &'static AppEntry },
    Uninstall { entry: &'static AppEntry },
    /// The apps' waiting "Update now": install the version each said yes to once its process
    /// is gone, then start it again and see whether it comes up.
    Requests,
    /// A change of the update policy, into the config.
    Config(ConfigChange),
    /// The first page's answer (the storage server and the team drive ID), into the config.
    SaveStorage(StorageAnswer),
    /// The first install through the system's package manager: its commands, one after the
    /// other.
    ThroughManager {
        manager: PackageManager,
        runs: Vec<Vec<String>>,
    },
}

/// Which kind of job finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JobKind {
    /// Install, check, update, revert, uninstall: the buttons waited for it.
    Work,
    /// The poll of the apps' requests: it runs beside the others.
    Requests,
    /// Reading the apps, writing a setting: quick, beside the others.
    Background,
}

impl Job {
    fn kind(&self) -> JobKind {
        match self {
            Job::Requests => JobKind::Requests,
            Job::Load | Job::Config(_) | Job::SaveStorage(_) => JobKind::Background,
            _ => JobKind::Work,
        }
    }
}

/// A change of the update policy: for every app (`None`) or one app (its key), or the update
/// source every app is fetched from (`None`: no source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfigChange {
    Autoupdate(Option<&'static str>, bool),
    Channel(Option<&'static str>, Channel),
    Source(Option<String>),
}

impl ConfigChange {
    /// The change in a line, for scripts.
    pub(crate) fn describe(&self) -> String {
        match self {
            ConfigChange::Autoupdate(key, on) => format!("autoupdate {} {on}", key.unwrap_or("*")),
            ConfigChange::Channel(key, channel) => {
                format!("channel {} {}", key.unwrap_or("*"), channel.name())
            }
            ConfigChange::Source(url) => format!("source {}", url.as_deref().unwrap_or("-")),
        }
    }

    /// Makes the change in `updates`. A change for every app is every app's: the apps whose own
    /// choice differs take it too.
    fn apply(self, updates: &mut azul_appkit::azlin_config::UpdatesSection) {
        match self {
            ConfigChange::Autoupdate(None, on) => {
                updates.set_autoupdate(None, on);
                for a in &model::APPS {
                    if updates.policy_for(a.key).autoupdate != on {
                        updates.set_autoupdate(Some(a.key), on);
                    }
                }
            }
            ConfigChange::Autoupdate(Some(key), on) => updates.set_autoupdate(Some(key), on),
            ConfigChange::Channel(None, channel) => {
                updates.set_channel(None, channel);
                for a in &model::APPS {
                    if updates.policy_for(a.key).channel != channel {
                        updates.set_channel(Some(a.key), channel);
                    }
                }
            }
            ConfigChange::Channel(Some(key), channel) => updates.set_channel(Some(key), channel),
            ConfigChange::Source(url) => updates.manifest_url = url,
        }
    }
}

/// What a step of a job came to.
#[derive(Clone, Debug)]
pub(crate) enum Progress {
    /// Work on the app `key` began.
    Started { key: String },
    Installed {
        key: String,
        result: Result<Registration, String>,
        /// The shortcuts that could not be made (the app is installed either way).
        problems: Vec<String>,
    },
    Checked { key: String, status: Status },
    Loaded { apps: Vec<Installed> },
    /// The policy as the config says it after a change, or why it could not be written.
    Configured {
        result: Result<azul_appkit::azlin_config::UpdatesSection, String>,
    },
    /// The first page's answer was written, or why it could not be.
    StorageSaved { result: Result<(), String> },
    Updated {
        key: String,
        result: Result<Registration, String>,
    },
    /// The version reverted from and the registration of the version gone back to.
    Reverted {
        key: String,
        result: Result<(String, Registration), String>,
    },
    Uninstalled {
        key: String,
        result: Result<(), String>,
    },
    /// An app's "Update now" was carried out (and the app started again when it asked).
    Requested {
        key: String,
        result: Result<Registration, String>,
    },
    /// The apps whose new version was started and did not open, by key.
    DidNotOpen { apps: Vec<(String, Trial)> },
    /// The new version of an app did not start: the version before it is back, or why it is not.
    WentBack {
        key: String,
        trial: Trial,
        result: Result<(DidNotStart, Registration), String>,
    },
    /// A command of the package manager ran: its output's lines, or why it failed.
    RanManager {
        command: String,
        result: Result<Vec<String>, String>,
    },
    /// The job is done.
    Finished { kind: JobKind },
}

impl Progress {
    /// The step with its reason as a sentence of the window (`update::said`). The worker has no words, so it sends the key of the
    /// sentence and what exactly was wrong.
    pub(crate) fn said(self) -> Progress {
        let say = |why: String| azul_appkit::update::said(&why);
        match self {
            Progress::Installed { key, result, problems } => Progress::Installed { key, result: result.map_err(say), problems },
            Progress::Checked { key, status: Status::Failed(why) } => Progress::Checked { key, status: Status::Failed(say(why)) },
            Progress::Updated { key, result } => Progress::Updated { key, result: result.map_err(say) },
            Progress::Reverted { key, result } => Progress::Reverted { key, result: result.map_err(say) },
            Progress::Uninstalled { key, result } => Progress::Uninstalled { key, result: result.map_err(say) },
            Progress::Requested { key, result } => Progress::Requested { key, result: result.map_err(say) },
            Progress::WentBack { key, trial, result } => Progress::WentBack { key, trial, result: result.map_err(say) },
            other => other,
        }
    }
}

/// What the job of the requests does with programs. A test puts its own in: it starts nothing and does not wait.
pub(crate) trait Programs {
    /// Starts the installed program.
    fn start(&mut self, program: &Path) -> Result<Box<dyn Started>, String>;
    /// Waits for one [`trial::STEP`].
    fn pause(&mut self) -> Pause;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pause {
    GoOn,
    /// AzWorkspace is being closed.
    Stop,
}

/// The programs of this computer.
struct Real<'a> {
    receiver: &'a mut ThreadReceiver,
}

impl Programs for Real<'_> {
    fn start(&mut self, program: &Path) -> Result<Box<dyn Started>, String> {
        model::launch(program).map(|child| Box::new(child) as Box<dyn Started>)
    }

    fn pause(&mut self) -> Pause {
        std::thread::sleep(trial::STEP);
        while let OptionThreadSendMsg::Some(message) = self.receiver.recv() {
            if matches!(message, ThreadSendMsg::TerminateThread) {
                return Pause::Stop;
            }
        }
        Pause::GoOn
    }
}

/// What the worker thread gets.
struct JobInit {
    /// Taken by the worker (a `RefAny` hands out references only).
    job: Option<Job>,
    fetching: Fetching,
}

/// Runs `job` on a `Thread`; every step comes back to `app` through `crate::on_progress`.
pub(crate) fn spawn(info: &mut CallbackInfo, app: &RefAny, job: Job, fetching: Fetching) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit {
                job: Some(job),
                fetching,
            }),
            app.clone(),
            worker,
        ),
    );
}

extern "C" fn worker(mut init: RefAny, mut sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some((job, fetching)) = init
        .downcast_mut::<JobInit>()
        .and_then(|mut i| Some((i.job.take()?, i.fetching.clone())))
    else {
        return;
    };
    let kind = job.kind();
    let mut send = |progress: Progress| {
        let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
            crate::on_progress,
            RefAny::new(progress),
        )));
    };
    run(&AzulEngine::default(), job, &fetching, &mut Real { receiver: &mut receiver }, &mut send);
    send(Progress::Finished { kind });
}

/// Runs `job` with `engine`, telling `send` every step. Blocking.
pub(crate) fn run(
    engine: &dyn UpdateEngine,
    job: Job,
    fetching: &Fetching,
    programs: &mut dyn Programs,
    send: &mut dyn FnMut(Progress),
) {
    match job {
        Job::Install {
            apps,
            channel,
            autoupdate,
            install_dir,
        } => {
            let kept = AzlinConfig::edit(&fetching.places.config, |c| {
                c.updates.set_channel(None, channel);
                c.updates.set_autoupdate(None, autoupdate);
                if let Some(dir) = &install_dir {
                    c.updates.install_dir = Some(dir.clone());
                }
            });
            match kept {
                Ok(_) => install(engine, fetching, &apps, channel, send),
                // the choices of the wizard are not kept: apps in a folder and with updates that nobody chose are worse than none
                Err(e) => {
                    let why = format!("{}: {e}", fetching.places.config.display());
                    for app in apps {
                        let key = app.key.to_string();
                        send(Progress::Started { key: key.clone() });
                        send(Progress::Installed { key, result: Err(why.clone()), problems: Vec::new() });
                    }
                }
            }
        }
        Job::Load => send(Progress::Loaded {
            apps: model::installed(engine, &fetching.places, &fetching.updates),
        }),
        Job::Check { apps } => {
            for app in apps {
                let key = app.entry.key.to_string();
                send(Progress::Started { key: key.clone() });
                let status = model::check_installed(engine, fetching, &app, unix_now());
                send(Progress::Checked { key, status });
            }
        }
        Job::Update { apps } => {
            for (app, release) in apps {
                let key = app.entry.key.to_string();
                send(Progress::Started { key: key.clone() });
                let release = match release {
                    Some(release) => Ok(release),
                    None => model::release_now(engine, fetching, &app, unix_now()),
                };
                let result = release.and_then(|release| {
                    model::update_to(engine, fetching, app.entry, &release, app.channel, unix_now())
                });
                send(Progress::Updated { key, result });
            }
        }
        Job::Revert { entry } => {
            let key = entry.key.to_string();
            send(Progress::Started { key: key.clone() });
            let result = model::revert(&fetching.places, entry, unix_now());
            send(Progress::Reverted { key, result });
        }
        Job::GoBack { entry } => {
            let paths = fetching.places.app(entry.key);
            // The window may have come since the button was drawn. Then the version stays, and the next poll takes the line away.
            if let Some(trial) = trial::did_not_open(&paths, unix_now(), model::process_alive) {
                let key = entry.key.to_string();
                send(Progress::Started { key: key.clone() });
                let result = model::go_back(&fetching.places, entry, &trial, unix_now());
                if let Ok((record, _)) = &result {
                    // The person did it, so the app does not tell it again.
                    if let Err(e) = trial::told(&paths, record) {
                        eprintln!("[workspace] {key}: {e}");
                    }
                }
                send(Progress::WentBack { key, trial, result });
            }
        }
        Job::Uninstall { entry } => {
            let key = entry.key.to_string();
            send(Progress::Started { key: key.clone() });
            let result = model::uninstall(&fetching.places, entry);
            send(Progress::Uninstalled { key, result });
        }
        Job::Requests => requests(engine, fetching, programs, send),
        Job::Config(change) => {
            let result = AzlinConfig::edit(&fetching.places.config, |c| change.apply(&mut c.updates))
                .map(|c| c.updates)
                .map_err(|e| format!("{}: {e}", fetching.places.config.display()));
            send(Progress::Configured { result });
        }
        Job::SaveStorage(answer) => {
            let result = AzlinConfig::edit(&fetching.places.config, |c| model::write_storage(c, &answer))
                .map(|_| ())
                .map_err(|e| format!("{}: {e}", fetching.places.config.display()));
            send(Progress::StorageSaved { result });
        }
        Job::ThroughManager { manager, runs } => {
            for run in runs {
                let command = model::shell_words(&run);
                let result = through_manager(manager, &command, || {
                    eprintln!("[workspace] {}: {command}", manager.name());
                    model::run_command(&run)
                });
                send(Progress::RanManager { command, result });
            }
        }
    }
}

/// One command of a manager's install: `run` it, unless the manager asks for administrator rights.
/// Such a manager is never run from here, whatever asked for it (X-DELTA-AZDRIVE-KEYS-36, AZ-Y14):
/// the packages `azlin-<name>` of the system's repositories are names nobody has proved to be
/// Azlin's, and a squatted one would install as root. The page shows its command and the user runs it.
fn through_manager<T>(
    manager: PackageManager,
    command: &str,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if manager.runs_as_root() {
        return Err(format!(
            "{} asks for administrator rights and Setup does not run it: run `{command}` yourself",
            manager.name()
        ));
    }
    run()
}

/// The first install: every app, one after the other. One that fails does not stop the others.
fn install(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    apps: &[&'static AppEntry],
    channel: Channel,
    send: &mut dyn FnMut(Progress),
) {
    for entry in apps {
        let key = entry.key.to_string();
        send(Progress::Started { key: key.clone() });
        let (result, problems) = match model::install_new(engine, fetching, entry, channel, unix_now()) {
            Ok((registration, problems)) => (Ok(registration), problems),
            Err(why) => (Err(why), Vec::new()),
        };
        send(Progress::Installed {
            key,
            result,
            problems,
        });
    }
}

/// A new version that this job started, until it is up or taken back.
struct OnTrial {
    entry: &'static AppEntry,
    paths: AppPaths,
    watch: Watch,
    /// Keeps a second AzWorkspace away from the app.
    _mine: install::Lock,
}

/// The apps' "Update now": what is asked for is installed ([`carry_out_requests`]), and each app that was started again is watched until
/// it is up ([`trial`]). A request that comes in the meantime does not wait for that. An app that does not come up gets the version
/// before back.
fn requests(engine: &dyn UpdateEngine, fetching: &Fetching, programs: &mut dyn Programs, send: &mut dyn FnMut(Progress)) {
    send(Progress::DidNotOpen { apps: did_not_open(fetching) });
    let mut on_trial = left_open(fetching, programs, send);
    loop {
        carry_out_requests(engine, fetching, programs, &mut on_trial, send);
        on_trial.retain_mut(|app| match app.watch.step(&app.paths) {
            Verdict::GoOn => true,
            Verdict::Stays | Verdict::Open => false,
            Verdict::Fails => {
                take_back(fetching, app.entry, app.watch.trial(), programs, send);
                false
            }
        });
        if on_trial.is_empty() {
            return;
        }
        match programs.pause() {
            Pause::GoOn => {}
            // What is still on trial stays open, and the next AzWorkspace looks at it.
            Pause::Stop => return,
        }
    }
}

/// The apps that were updated from the list, and did not open when the person started them.
fn did_not_open(fetching: &Fetching) -> Vec<(String, Trial)> {
    let look = |entry: &AppEntry| trial::did_not_open(&fetching.places.app(entry.key), unix_now(), model::process_alive);
    model::APPS.iter().filter_map(|entry| Some((entry.key.to_string(), look(entry)?))).collect()
}

/// The trials that an AzWorkspace before this one did not see to their end: the apps are started once more.
fn left_open(fetching: &Fetching, programs: &mut dyn Programs, send: &mut dyn FnMut(Progress)) -> Vec<OnTrial> {
    let mut on_trial = Vec::new();
    for entry in &model::APPS {
        let paths = fetching.places.app(entry.key);
        if trial::unwatched(&paths, model::process_alive).is_none() {
            continue;
        }
        let Ok(mine) = install::lock_request(&paths) else {
            continue;
        };
        // Another AzWorkspace may have ended it before this one got the lock.
        let Some(trial) = trial::unwatched(&paths, model::process_alive) else {
            continue;
        };
        let Some(registration) = read_json::<Registration>(&paths.registration()) else {
            continue;
        };
        on_trial.extend(start_on_trial(fetching, entry, &trial, Path::new(&registration.binary), mine, programs, send));
    }
    on_trial
}

/// Starts the new version of an app. When it does not even start, the version before comes back at once.
fn start_on_trial(
    fetching: &Fetching,
    entry: &'static AppEntry,
    trial: &Trial,
    program: &Path,
    mine: install::Lock,
    programs: &mut dyn Programs,
    send: &mut dyn FnMut(Progress),
) -> Option<OnTrial> {
    let paths = fetching.places.app(entry.key);
    match Watch::start(&paths, trial, || programs.start(program)) {
        Ok(watch) => Some(OnTrial { entry, paths, watch, _mine: mine }),
        Err(why) => {
            eprintln!("[workspace] {why}");
            take_back(fetching, entry, trial, programs, send);
            None
        }
    }
}

/// The new version did not come up: the one before it goes back in place and is started.
fn take_back(fetching: &Fetching, entry: &'static AppEntry, trial: &Trial, programs: &mut dyn Programs, send: &mut dyn FnMut(Progress)) {
    let result = model::go_back(&fetching.places, entry, trial, unix_now());
    match &result {
        Ok((_, registration)) => start_again(Path::new(&registration.binary), programs),
        // Or the next look would start the version again that does not come up.
        Err(_) => trial::close(&fetching.places.app(entry.key)),
    }
    send(Progress::WentBack { key: entry.key.to_string(), trial: trial.clone(), result });
}

/// Starts an app that nobody watches.
fn start_again(program: &Path, programs: &mut dyn Programs) {
    if let Err(why) = programs.start(program) {
        eprintln!("[workspace] {why}");
    }
}

/// For each request whose app has quit, the newest release the update source offers is installed (a
/// staged file of it is checked once more and used; see [`model::carry_out`]: the request is a trigger,
/// it names no version and no file), and the app starts again when it asked. A request of an app still
/// running waits for the next look; one that is a day old is void.
fn carry_out_requests(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    programs: &mut dyn Programs,
    on_trial: &mut Vec<OnTrial>,
    send: &mut dyn FnMut(Progress),
) {
    for (key, request) in model::pending_requests(&fetching.places.azlin_dir) {
        if model::process_alive(request.pid) {
            continue;
        }
        let Some(entry) = model::entry(&key) else {
            continue;
        };
        if model::request_is_stale(&request, unix_now()) {
            model::spend_request(&fetching.places.app(&key));
            eprintln!("[workspace] the Update now of {key} is too old; ignored");
            continue;
        }
        // A second AzWorkspace sees the same request: one of them carries it out, and only while it is there.
        let paths = fetching.places.app(&key);
        let Ok(mine) = install::lock_request(&paths) else {
            continue;
        };
        if !paths.request().exists() {
            continue;
        }
        send(Progress::Started { key: key.clone() });
        // The request is spent after the attempt, and the app comes back whatever the attempt came
        // to (X-DELTA-AZDRIVE-KEYS-35).
        let run = model::run_request(engine, fetching, entry, &request, unix_now());
        let is_new = run.result.is_ok();
        send(Progress::Requested { key, result: run.result });
        let Some(program) = run.relaunch else {
            continue;
        };
        // The new version is in the folder of the app's name of today; the request can lie in the one of its former name.
        match trial::open(&fetching.places.app(entry.key)).filter(|_| is_new) {
            Some(trial) => on_trial.extend(start_on_trial(fetching, entry, &trial, &program, mine, programs, send)),
            None => start_again(&program, programs),
        }
    }
}

#[cfg(test)]
#[path = "jobs_signed_test.rs"]
mod jobs_signed_test;

#[cfg(test)]
mod tests {
    use super::*;

    /// X-DELTA-AZDRIVE-KEYS-36 (AZ-Y14): the install ran `pkexec sh -c 'apt update && apt install -y
    /// azlin-<name>'` as root for packages nobody has proved to be Azlin's. A manager that asks for
    /// root is not run; one that does not is.
    #[test]
    fn x_delta_azdrive_keys_36_a_manager_that_asks_for_root_is_never_run() {
        for manager in [
            PackageManager::Apt,
            PackageManager::Dnf,
            PackageManager::Pacman,
        ] {
            let ran = std::cell::Cell::new(false);
            let result = through_manager(manager, "pkexec dnf install -y azlin-writer", || {
                ran.set(true);
                Ok(String::new())
            });
            assert!(!ran.get(), "{}: pkexec was run", manager.name());
            let why = result.unwrap_err();
            assert!(why.contains("administrator rights"), "{why}");
            assert!(why.contains("yourself"), "{why}");
        }
        for manager in [
            PackageManager::Homebrew,
            PackageManager::Flatpak,
            PackageManager::Winget,
        ] {
            let result = through_manager(manager, "a command", || Ok(String::from("done")));
            assert_eq!(result.as_deref(), Ok("done"), "{}", manager.name());
        }
    }

    #[test]
    fn a_new_update_source_is_kept_in_the_config_and_an_empty_one_removes_it() {
        let url = "https://example.org/{app}/{channel}.json";
        let mut updates = azul_appkit::azlin_config::UpdatesSection::default();
        let change = ConfigChange::Source(Some(url.to_string()));
        assert_eq!(change.describe(), format!("source {url}"));
        change.apply(&mut updates);
        assert_eq!(updates.manifest_url.as_deref(), Some(url));
        let change = ConfigChange::Source(None);
        assert_eq!(change.describe(), "source -");
        change.apply(&mut updates);
        assert_eq!(updates.manifest_url, None);
    }
}
