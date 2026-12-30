//! The update kit inside an Azlin app (feature `azul`).
//!
//! An app calls [`start`] where it builds its `AppConfig`, and puts [`banner`] at the top of its
//! window; the kit does the rest:
//!
//! - at the start it reads the policy from `~/.azlin/config.json`, registers the app
//!   (`current.json`: its name, version and program) and arms the engine's own update settings
//!   (`AppConfig.updates`, notify-only: an app never replaces its own program);
//! - from the window's creation on, a timer checks the app's manifest every six hours under the
//!   machine's rollout cohort, and stages a newer release when auto-update is on and the program
//!   is the manager's install ([`super::background_round`], on a `Thread`);
//! - a staged or available release shows a thin bar: "A new version of AzWriter is available
//!   (2.1.0). [Update now] [Later] [Skip this version]";
//! - "Update now" writes the request for AzWorkspace, starts it with `--apply <key>` and
//!   closes the app's window (the app's own close guard still asks to save); the manager installs
//!   once the app's process is gone and starts the app again. For a copy that somebody unpacked it
//!   opens the app's page, where the download is; a copy of a package manager has no such button;
//! - a version that is just installed says when its window was drawn ([`super::trial`]). When it does not come up, the one before it is
//!   started again, and its bar says so.

use std::path::{Path, PathBuf};

use azlin_run_program::{Env, Program, Run, Time as RunTime};
use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn, UpdateMode},
    prelude::*,
    str::String as AzString,
    task::{
        Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg,
        Timer, TimerId,
    },
    time::{Duration, SystemTimeDiff},
    widgets::{Button, ButtonType},
};

use super::{
    audience_for, background_round, install_dir, machine_cohort, manifest_url_for, read_json,
    register, request_apply, same_program,
    trial::{self, DidNotStart, Hole, InApp},
    unix_now, AppPaths, ApplyRequest, Audience, AzulEngine,
    InstallKind, Registration, Release, Round, RoundOutcome, Staged, Starting, UpdateEngine, MANAGER_KEY,
};
use crate::{
    anchors,
    azlin_config::AzlinConfig,
    l10n::{t, t_args, Arg},
    pieces,
    ui::Kit,
};

/// How often the timer looks whether a check is due.
const TICK_MS: u64 = 60_000;
/// How long after a check the next one is due.
pub const CHECK_EVERY_SECS: u64 = 6 * 3600;
/// How long "Later" keeps the banner away.
const LATER_SECS: u64 = 24 * 3600;

/// A newer release the banner offers.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Offer {
    release: Release,
    /// Fetched and verified already: "Update now" installs at once.
    staged: bool,
}

/// One app's update kit, kept in its [`Kit`] from [`start`] on.
pub struct AppUpdates {
    /// The app's key (`azwriter`): its registry folder, its manifest's `{app}`.
    key: &'static str,
    /// The app's name and the version that runs (the kit's About facts).
    name: &'static str,
    version: &'static str,
    /// The running program.
    binary: PathBuf,
    paths: AppPaths,
    /// The shared config: the policy is read from it before every check.
    config: PathBuf,
    /// The running program is the manager's install: "Update now" goes through the manager,
    /// and only then is anything staged for it.
    managed: bool,
    /// Somebody else installs this copy (a package manager): the banner only tells.
    told: bool,
    /// This version was just put in place of another one, and that one goes back when this one does not come up.
    trial: InApp,
    /// A newer version did not start here, and this one is back: the banner says so until the person closes it.
    came_back: Option<DidNotStart>,
    /// What the banner offers (`None`: no banner).
    offer: Option<Offer>,
    /// "Later": the banner stays away until then.
    later_until: u64,
    /// A check runs on its thread.
    checking: bool,
    /// When the last check began (0: none yet, the first tick checks).
    last_check: u64,
    /// The banner's line after "Update now" when the manager could not be started.
    note: String,
}

impl AppUpdates {
    /// The background round of now, under the policy the config says now (`None`: no update
    /// source is configured, or this build cannot prove an update and checks for none).
    fn round(&self) -> Option<Round> {
        let (shared, _) = AzlinConfig::load(&self.config);
        let updates = shared.updates;
        // collapse-ok: start() said once why a build has no way to prove an update.
        let proof = anchors::update_policy(&updates).ok()?;
        let policy = updates.policy_for(self.key);
        let manifest_url = manifest_url_for(&updates, self.key, policy.channel)?;
        let engine = AzulEngine::default();
        let (cohort, problem) = machine_cohort(&engine, &self.config, &updates);
        if let Some(problem) = problem {
            eprintln!("[{}] {problem}", self.key);
        }
        let kind = if self.managed {
            InstallKind::UserWritable
        } else {
            engine.install_kind(&self.binary)
        };
        Some(Round {
            paths: self.paths.clone(),
            current_version: self.version.to_string(),
            manifest_url,
            channel: policy.channel,
            cohort,
            audience: audience_for(kind, policy.channel),
            policy: proof,
            autoupdate: policy.autoupdate && self.managed,
            skip_version: policy.skip_version,
            maintenance_window: updates.maintenance_window.clone().unwrap_or_default(),
        })
    }
}

/// Starts the update kit of the app whose kit is `kit_ref` and whose key is `key` (`azwriter`):
/// registers it, arms `config.updates` and shows a release staged before at once. Called where
/// the app builds its `AppConfig`, before the window. Nothing without a shared config
/// (`AZLIN_CONFIG=off`, a `--shot` run).
pub fn start(kit_ref: &RefAny, config: &mut AppConfig, key: &'static str) {
    let mut kit = kit_ref.clone();
    let Some(mut k) = kit.downcast_mut::<Kit>() else {
        return;
    };
    let Some(config_path) = k.config_path.clone() else {
        return;
    };
    let (shared, _) = AzlinConfig::load(&config_path);
    let updates = shared.updates;
    let azlin_dir = config_path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let paths = AppPaths::new(&azlin_dir, &install_dir(&azlin_dir, &updates), key);
    let binary = std::env::current_exe().unwrap_or_default();
    let (name, version) = (k.about.name, k.about.version);
    let started = register(
        &paths,
        &Starting {
            name,
            key,
            version,
            binary: &binary,
            now_unix: unix_now(),
        },
    );
    if let Err(e) = started {
        eprintln!("[{key}] {}: {e}", paths.registration().display());
    }
    let managed = read_json::<Registration>(&paths.registration())
        .is_some_and(|r| r.managed && same_program(Path::new(&r.binary), &binary));
    // An "Update now" of an earlier run is void: the user started the app again.
    let _ = std::fs::remove_file(paths.request());
    let policy = updates.policy_for(key);
    let offer = read_json::<Staged>(&paths.staged())
        .filter(|s| {
            managed
                && s.release.version != version
                && paths
                    .staged_file(&s.release.version)
                    .is_some_and(|f| f.exists())
                && policy.skip_version.as_deref() != Some(s.release.version.as_str())
        })
        .map(|s| Offer {
            release: s.release,
            staged: true,
        });
    if let Some(offer) = &offer {
        println!("AZLIN_UPDATE_OFFER {key} {} staged", offer.release.version);
    }

    // libazul's own updater is for apps that bring a minisign key. An Azlin app never replaces its own
    // program, and no list of ours is read there.
    config.updates.mode = UpdateMode::NotifyOnly;
    config.updates.app_name = AzString::from(key);
    config.updates.current_version = AzString::from(version);
    if let Err(why) = anchors::update_policy(&updates) {
        eprintln!("[{key}] {why}");
    }

    let came_back = managed.then(|| trial::came_back(&paths, version)).flatten();
    let trial = if managed && !trial::is_accepted(&paths, version) {
        trial::started(&paths, version, unix_now());
        InApp::NoWindow
    } else {
        InApp::Over
    };

    k.updates = Some(AppUpdates {
        key,
        name,
        version,
        binary,
        paths,
        config: config_path,
        managed,
        told: false,
        trial,
        came_back,
        offer,
        later_until: 0,
        checking: false,
        last_check: 0,
        note: String::new(),
    });
}

/// Arms the periodic check (the kit's window-created callback calls it when [`start`] ran).
pub(crate) fn arm(kit_ref: &RefAny, info: &mut CallbackInfo) {
    let timer = Timer::create(kit_ref.clone(), on_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS)));
    info.add_timer(TimerId::unique(), timer);
    let mut kit = kit_ref.clone();
    let is_on_trial = kit
        .downcast_ref::<Kit>()
        .is_some_and(|k| k.updates.as_ref().is_some_and(|u| u.trial != InApp::Over));
    if is_on_trial {
        let step = u64::try_from(trial::STEP.as_millis()).unwrap_or(500);
        let timer = Timer::create(kit_ref.clone(), on_trial, info.get_system_time_fn())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(step)));
        info.add_timer(TimerId::unique(), timer);
    }
}

/// The version on trial says that its window was drawn, and closes the trial after 60 seconds.
extern "C" fn on_trial(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut k) = data.downcast_mut::<Kit>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some(u) = k.updates.as_mut() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let frames = info.callback_info.get_frame_timings().frame_count;
    u.trial = u.trial.look(&u.paths, u.version, frames);
    match u.trial {
        InApp::NoWindow | InApp::Up(_) => TimerCallbackReturn::continue_unchanged(),
        InApp::Over => TimerCallbackReturn::terminate_unchanged(),
    }
}

/// Whether this version stays: no other one goes back in its place by itself any more. **Before that an app changes the form of no
/// file that it keeps.** It reads the old form and writes the old form, because the version that goes back has to read it.
#[must_use]
pub fn is_accepted(kit_ref: &RefAny) -> bool {
    let mut kit = kit_ref.clone();
    kit.downcast_ref::<Kit>()
        .is_none_or(|k| k.updates.as_ref().is_none_or(|u| u.trial == InApp::Over))
}

/// What the round's thread gets.
struct RoundInit {
    /// Taken by the worker.
    round: Option<Round>,
    now: u64,
}

extern "C" fn on_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let kit_ref = data.clone();
    let Some(mut k) = data.downcast_mut::<Kit>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some(u) = k.updates.as_mut() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let now = unix_now();
    if u.checking || now.saturating_sub(u.last_check) < CHECK_EVERY_SECS {
        return TimerCallbackReturn::continue_unchanged();
    }
    u.last_check = now;
    let Some(round) = u.round() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    u.checking = true;
    u.told = round.audience == Audience::NotifyOnly;
    drop(k);
    info.callback_info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(RoundInit {
                round: Some(round),
                now,
            }),
            kit_ref,
            round_worker,
        ),
    );
    TimerCallbackReturn::continue_unchanged()
}

extern "C" fn round_worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((round, now)) = init
        .downcast_mut::<RoundInit>()
        .and_then(|mut i| Some((i.round.take()?, i.now)))
    else {
        return;
    };
    let outcome = background_round(&AzulEngine::default(), &round, now);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_round,
        RefAny::new(outcome),
    )));
}

/// The round's outcome: what the banner offers.
extern "C" fn on_round(mut data: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(outcome) = msg
        .downcast_ref::<RoundOutcome>()
        .map(|o| RoundOutcome::clone(&o))
    else {
        return Update::DoNothing;
    };
    let Some(mut k) = data.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    let Some(u) = k.updates.as_mut() else {
        return Update::DoNothing;
    };
    u.checking = false;
    let before = u.offer.clone();
    match outcome {
        RoundOutcome::Staged(staged) => {
            u.offer = Some(Offer {
                release: staged.release,
                staged: true,
            });
        }
        RoundOutcome::Available(release) => {
            u.offer = Some(Offer {
                release,
                staged: false,
            });
        }
        RoundOutcome::UpToDate | RoundOutcome::Skipped(_) | RoundOutcome::DidNotStart(_) => u.offer = None,
        RoundOutcome::Failed(why) => eprintln!("[{}] update check: {why}", u.key),
    }
    if let Some(offer) = &u.offer {
        let how = if offer.staged { "staged" } else { "available" };
        println!("AZLIN_UPDATE_OFFER {} {} {how}", u.key, offer.release.version);
    }
    if u.offer == before {
        Update::DoNothing
    } else {
        Update::RefreshDom
    }
}

/// The banner over the app's window while a newer release is offered (`None`: none, or the
/// user said Later).
#[must_use]
pub fn banner(kit_ref: &RefAny) -> Option<Dom> {
    let mut kit = kit_ref.clone();
    let k = kit.downcast_ref::<Kit>()?;
    let u = k.updates.as_ref()?;
    if let Some(record) = &u.came_back {
        let close = Button::create(AzString::from(t("kit-button-ok"))).with_on_click(kit_ref.clone(), on_came_back_read);
        let close = close.dom().with_id(AzString::from("kit-update-came-back-ok"));
        return Some(row(vec![pieces::block("flex-grow: 1;", pieces::text(said_came_back(u.name, record))), close]));
    }
    let offer = u.offer.as_ref()?;
    if unix_now() < u.later_until {
        return None;
    }
    let line = if u.note.is_empty() {
        t_args(
            if u.told {
                "kit-update-banner-elsewhere"
            } else {
                "kit-update-banner"
            },
            &[
                ("app", Arg::from(u.name)),
                ("version", Arg::from(offer.release.version.as_str())),
            ],
        )
    } else {
        u.note.clone()
    };
    let button = |key: &str, id: &str, primary: bool, cb: azul::callbacks::ButtonOnClickCallbackType| {
        let b = Button::create(AzString::from(t(key))).with_on_click(kit_ref.clone(), cb);
        let b = if primary {
            b.with_button_type(ButtonType::Primary)
        } else {
            b
        };
        b.dom().with_id(AzString::from(id))
    };
    let mut children = vec![
        Dom::create_icon(AzString::from("system_update_alt")),
        pieces::block("flex-grow: 1;", pieces::text(line)),
    ];
    if !u.told {
        children.push(button("kit-update-now", "kit-update-now", true, on_update_now));
    }
    children.push(button("kit-update-later", "kit-update-later", false, on_later));
    children.push(button("kit-update-skip", "kit-update-skip", false, on_skip));
    Some(row(children))
}

fn row(children: Vec<Dom>) -> Dom {
    pieces::flex_row(
        "gap: 8px; padding: 4px 10px; flex-shrink: 0; \
         background: rgba(47, 74, 133, 0.12); border-bottom: 1px solid rgba(47, 74, 133, 0.35);",
        children,
    )
    .with_id(AzString::from("kit-update-banner"))
}

/// "AzMail 0.3.1 did not start. 0.3.0 is back.", and when it has one, that the version that is back has a known hole.
#[must_use]
pub fn said_came_back(name: &str, record: &DidNotStart) -> String {
    let key = match record.hole {
        Hole::Known => "kit-update-came-back-hole",
        Hole::NoneKnown => "kit-update-came-back",
    };
    t_args(
        key,
        &[
            ("app", Arg::from(name)),
            ("version", Arg::from(record.version.as_str())),
            ("back", Arg::from(record.back.as_str())),
        ],
    )
}

/// The person has read that a version did not start.
extern "C" fn on_came_back_read(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut k) = data.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    let Some(u) = k.updates.as_mut() else {
        return Update::DoNothing;
    };
    let Some(record) = u.came_back.take() else {
        return Update::DoNothing;
    };
    if let Err(e) = trial::told(&u.paths, &record) {
        eprintln!("[{}] {}: {e}", u.key, u.paths.registry.display());
    }
    Update::RefreshDom
}

/// The manager's program, from its registration.
fn manager_program(u: &AppUpdates) -> Option<PathBuf> {
    super::program_of(u.config.parent()?, MANAGER_KEY)
}

/// The page of the app whose downloads are in `folder`: they are called by the same word.
fn page_of(release: &Release) -> String {
    format!("https://azlin.io/apps/{}", release.folder).trim_end_matches('/').to_string()
}

/// "Update now": the manager's install asks the manager (the request, the manager started with
/// `--apply <key>`, the window closed); any other copy opens the app's page.
extern "C" fn on_update_now(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut k) = data.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    let Some(u) = k.updates.as_mut() else {
        return Update::DoNothing;
    };
    let Some(offer) = u.offer.clone() else {
        return Update::DoNothing;
    };
    if !u.managed {
        return match crate::files::open_link(&page_of(&offer.release)) {
            Ok(()) => Update::DoNothing,
            Err(e) => {
                u.note = t_args("kit-update-failed", &[("reason", Arg::from(e))]);
                Update::RefreshDom
            }
        };
    }
    let request = ApplyRequest {
        version: offer.release.version.clone(),
        pid: std::process::id(),
        relaunch: true,
        asked_unix: unix_now(),
    };
    if let Err(e) = request_apply(&u.paths, &request) {
        u.note = t_args("kit-update-failed", &[("reason", Arg::from(e.to_string()))]);
        return Update::RefreshDom;
    }
    println!("AZLIN_UPDATE_REQUESTED {} {}", u.key, request.version);
    // it lives on after this app and starts it again
    let started = manager_program(u).map(|program| {
        let env = Env::WholeOfThePerson { because: "it starts this app again, as the person had started it" };
        Run::new(Program::File(program), ["--apply", u.key], env, RunTime::NoLimit { because: "it waits until this app has ended" }).leave(|_| {})
    });
    match started {
        Some(Ok(_)) => {
            drop(k);
            // The app's own close guard still asks to save; the manager waits for the process.
            info.close_window();
            Update::DoNothing
        }
        Some(Err(e)) => {
            u.note = t_args("kit-update-failed", &[("reason", Arg::from(e.to_string()))]);
            Update::RefreshDom
        }
        None => {
            u.note = t("kit-update-no-manager");
            Update::RefreshDom
        }
    }
}

extern "C" fn on_later(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut k) = data.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    let Some(u) = k.updates.as_mut() else {
        return Update::DoNothing;
    };
    u.later_until = unix_now() + LATER_SECS;
    println!("AZLIN_UPDATE_LATER {}", u.key);
    Update::RefreshDom
}

/// "Skip this version": the policy skips it (the manager and the next check leave it), the
/// staged file is thrown away; a newer release is offered again.
extern "C" fn on_skip(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut k) = data.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    let Some(u) = k.updates.as_mut() else {
        return Update::DoNothing;
    };
    let Some(offer) = u.offer.take() else {
        return Update::DoNothing;
    };
    let version = offer.release.version;
    let key = u.key;
    if let Err(e) = AzlinConfig::edit(&u.config, |c| {
        c.updates.set_skip_version(key, Some(version.as_str()));
    }) {
        eprintln!("[{key}] {}: {e}", u.config.display());
    }
    if let Some(staged) = read_json::<Staged>(&u.paths.staged()) {
        if staged.release.version == version {
            // The file it is kept in is the one the code names, not the one the record does.
            if let Some(file) = u.paths.staged_file(&version) {
                let _ = std::fs::remove_file(file);
            }
            let _ = std::fs::remove_file(u.paths.staged());
        }
    }
    println!("AZLIN_UPDATE_SKIPPED {key} {version}");
    Update::RefreshDom
}
