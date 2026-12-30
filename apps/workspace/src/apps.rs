//! What the buttons of the installed apps do (the Updates section draws them, `ws_updates`): Check for updates and
//! Update all; per app Update, Revert (to the one previous version kept) and Uninstall, and for a copy someone else
//! installed (Homebrew, apt, Flatpak, Snap, the Store) Copy of the command that updates it: the manager checks such a
//! copy, it never touches it. Then what the worker reports back.

use azul::{dom::ClipboardContent, option::OptionString, prelude::*, str::String as AzString, vec::StyledTextRunVec};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    update::seen::Hole,
};

use crate::{
    jobs::{self, Job},
    model::{self, AppEntry, Installed, Status},
    Manager,
};

/// A row's button: which app it acts on.
struct RowAction {
    /// The manager's data.
    app: RefAny,
    key: &'static str,
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// What a row's button carries: the manager's data and the app it acts on.
pub(crate) fn row_ref(app: &RefAny, key: &'static str) -> RefAny {
    RefAny::new(RowAction { app: app.clone(), key })
}

/// The apps that have something to update to (the manager's own copies).
pub(crate) fn updatable(m: &Manager) -> Vec<&Installed> {
    m.apps
        .iter()
        .filter(|a| a.is_managed() && matches!(a.status, Status::Available(_) | Status::Staged(_)))
        .collect()
}

/// How many apps have an update waiting: the Overview's card of Updates and its line.
pub(crate) fn updatable_count(m: &Manager) -> usize {
    updatable(m).len()
}

// ==== Callbacks ====

/// Whether the timer looks for newer versions of the apps now, whatever page is open. It looks also when no app updates itself: that switch says
/// who puts a new version in place, and without a look the pages would call an old app up to date.
pub(crate) fn look_is_due(m: &Manager, now: u64) -> bool {
    let can_look = m.sample_apps || model::has_source(&m.updates);
    if m.busy || m.apps.is_empty() || !can_look {
        return false;
    }
    let soon = m.ws.section == crate::ws_nav::Section::Updates || !all_looked_at(m);
    let every = if soon { crate::CHECK_SOON_SECS } else { crate::CHECK_EVERY_SECS };
    now.saturating_sub(m.last_check_unix) >= every
}

/// Whether every installed app was looked at. One that is no longer made has no newer version to look for.
fn all_looked_at(m: &Manager) -> bool {
    m.apps.iter().filter(|a| !a.entry.is_retired()).all(|a| !matches!(a.status, Status::Unchecked | Status::Checking))
}

/// How many apps have an update waiting, as the Overview and Updates say it. `None`: none is known, and not every app could be looked at, so
/// nobody may say "Up to date".
pub(crate) fn updates_ready(m: &Manager) -> Option<usize> {
    let could_look = all_looked_at(m) && !m.apps.iter().any(|a| matches!(a.status, Status::Failed(_)));
    match updatable_count(m) {
        0 if !could_look => None,
        ready => Some(ready),
    }
}

/// Starts checking every installed app (F5, the periodic check).
pub(crate) fn check_all(m: &mut Manager, info: &mut CallbackInfo, app: &RefAny) {
    if m.busy || m.apps.is_empty() {
        return;
    }
    if m.sample_apps {
        // the invented apps of a scene were checked when they were made
        m.last_check_unix = azul_appkit::update::unix_now();
        check_finished(m);
        return;
    }
    m.busy = true;
    m.checking = true;
    m.notice.clear();
    m.last_check_unix = azul_appkit::update::unix_now();
    for a in &mut m.apps {
        a.status = Status::Checking;
    }
    let apps = m.apps.clone();
    jobs::spawn(info, app, Job::Check { apps }, m.fetching());
}

pub(crate) extern "C" fn on_update_all(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    let apps: Vec<(Installed, Option<azul_appkit::update::Release>)> = updatable(&m)
        .into_iter()
        .map(|a| {
            let release = match &a.status {
                Status::Available(r) | Status::Staged(r) => Some(r.clone()),
                _ => None,
            };
            (a.clone(), release)
        })
        .collect();
    if apps.is_empty() {
        return Update::DoNothing;
    }
    start_update(&mut m, &mut info, &app, apps);
    Update::RefreshDom
}

/// Whether AzWorkspace looks for new versions by itself: for every app that is still updated, whoever installed it.
pub(crate) fn has_one_to_check(m: &Manager) -> bool {
    m.apps.iter().any(|a| !a.entry.is_retired())
}

/// Updates `apps` on the worker, or at once for the invented apps of a scene.
fn start_update(m: &mut Manager, info: &mut CallbackInfo, app: &RefAny, apps: Vec<(Installed, Option<azul_appkit::update::Release>)>) {
    m.notice.clear();
    if m.sample_apps {
        sample_update(m, &apps);
        return;
    }
    m.busy = true;
    m.changing = true;
    m.apps_failed = false;
    let fetching = m.fetching();
    jobs::spawn(info, app, Job::Update { apps }, fetching);
}

/// The update of invented apps: each is on its new version at once, nothing is fetched (the scenes of the pictures
/// and of the scenarios).
pub(crate) fn sample_update(m: &mut Manager, apps: &[(Installed, Option<azul_appkit::update::Release>)]) {
    let now = azul_appkit::update::unix_now();
    for (a, release) in apps {
        let Some(release) = release else { continue };
        let mut registration = a.registration.clone();
        registration.version = release.version.clone();
        registration.updated_unix = now;
        updated(m, a.entry.key, Ok(registration));
    }
    m.ws.updates_ready = updates_ready(m);
}

/// The manager's data and the app of a row's button.
fn row_target(data: &mut RefAny) -> Option<(RefAny, &'static AppEntry)> {
    let action = data.downcast_ref::<RowAction>()?;
    Some((action.app.clone(), model::entry(action.key)?))
}

pub(crate) extern "C" fn on_update(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, entry)) = row_target(&mut data) else {
        return Update::DoNothing;
    };
    let app_ref = app.clone();
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let Some(a) = m.apps.iter().find(|a| a.entry.key == entry.key).cloned() else {
        return Update::DoNothing;
    };
    if m.busy || !a.is_managed() {
        return Update::DoNothing;
    }
    let release = match &a.status {
        Status::Available(r) | Status::Staged(r) => Some(r.clone()),
        _ => None,
    };
    start_update(&mut m, &mut info, &app_ref, vec![(a, release)]);
    Update::RefreshDom
}

pub(crate) extern "C" fn on_revert(data: RefAny, info: CallbackInfo) -> Update {
    to_the_version_before(data, info, |entry| Job::Revert { entry })
}

/// Goes back from a version that did not open.
pub(crate) extern "C" fn on_go_back(data: RefAny, info: CallbackInfo) -> Update {
    to_the_version_before(data, info, |entry| Job::GoBack { entry })
}

fn to_the_version_before(mut data: RefAny, mut info: CallbackInfo, job: fn(&'static AppEntry) -> Job) -> Update {
    let Some((mut app, entry)) = row_target(&mut data) else {
        return Update::DoNothing;
    };
    let app_ref = app.clone();
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    m.busy = true;
    m.changing = true;
    m.apps_failed = false;
    m.notice.clear();
    let fetching = m.fetching();
    jobs::spawn(&mut info, &app_ref, job(entry), fetching);
    Update::RefreshDom
}

pub(crate) extern "C" fn on_ask_uninstall(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, entry)) = row_target(&mut data) else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if m.busy {
        return Update::DoNothing;
    }
    m.confirm_uninstall = Some(entry);
    println!("AZWORKSPACE_ASK_UNINSTALL {}", entry.key);
    Update::RefreshDom
}

/// The answer to "Uninstall <app>?": Yes removes it.
pub(crate) fn uninstall_answered(m: &mut Manager, info: &mut CallbackInfo, app: &RefAny, yes: bool) {
    let Some(entry) = m.confirm_uninstall.take() else {
        return;
    };
    if !yes || m.busy {
        return;
    }
    m.busy = true;
    m.changing = true;
    m.apps_failed = false;
    m.notice.clear();
    let fetching = m.fetching();
    jobs::spawn(info, app, Job::Uninstall { entry }, fetching);
}

pub(crate) extern "C" fn on_copy_update_command(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, entry)) = row_target(&mut data) else {
        return Update::DoNothing;
    };
    let Some(mut m) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let Some(a) = m.apps.iter().find(|a| a.entry.key == entry.key) else {
        return Update::DoNothing;
    };
    let command = a.owner.update_command(&entry.packages());
    info.set_clipboard_content(ClipboardContent {
        plain_text: s(&command),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
    let says = t_args("azworkspace-copied-command", &[("command", Arg::from(command.as_str()))]);
    m.copies(crate::ws_copying::Copied::UpdateCommand(says));
    println!("AZWORKSPACE_COPIED {command}");
    Update::RefreshDom
}

// ==== The worker's steps ====

fn find<'a>(m: &'a mut Manager, key: &str) -> Option<&'a mut Installed> {
    m.apps.iter_mut().find(|a| a.entry.key == key)
}

/// Work on an app began.
pub(crate) fn started(m: &mut Manager, key: &str) {
    let checking = m.checking;
    if let Some(a) = find(m, key) {
        a.status = if checking {
            Status::Checking
        } else {
            Status::Working
        };
    }
}

/// An app was checked.
pub(crate) fn checked(m: &mut Manager, key: &str, status: Status) {
    if let Some(a) = find(m, key) {
        a.status = status;
        println!("{}", model::row_line(a));
    }
}

/// An app was updated (by the table, or by its own "Update now").
pub(crate) fn updated(m: &mut Manager, key: &str, result: Result<azul_appkit::update::Registration, String>) {
    let name = model::entry(key).map_or(key, |e| e.name);
    match result {
        Ok(registration) => {
            println!("AZWORKSPACE_UPDATED {key} {}", registration.version);
            m.notice = t_args(
                "azworkspace-updated",
                &[("app", Arg::from(name)), ("version", Arg::from(registration.version.as_str()))],
            );
            if let Some(a) = find(m, key) {
                a.previous = Some(a.registration.version.clone());
                a.registration = registration;
                a.status = Status::UpToDate;
            }
        }
        Err(why) => {
            println!("AZWORKSPACE_UPDATE_FAILED {key} {why}");
            m.notice = t_args(
                "azworkspace-update-failed",
                &[("app", Arg::from(name)), ("reason", Arg::from(why.as_str()))],
            );
            if let Some(a) = find(m, key) {
                a.status = Status::Failed(why);
            }
        }
    }
}

/// An app was rolled back. The version that was left is skipped from now on. That does not hold for one that closes a hole, so with a known hole the
/// notice says that instead, and the row waits for the next check.
pub(crate) fn reverted(
    m: &mut Manager,
    key: &str,
    result: Result<(String, azul_appkit::update::Registration), String>,
    hole: Hole,
) {
    let name = model::entry(key).map_or(key, |e| e.name);
    match result {
        Ok((from, registration)) => {
            println!("AZWORKSPACE_REVERTED {key} {}", registration.version);
            let sentence = match hole {
                Hole::Known => "azworkspace-reverted-has-hole",
                Hole::NoneKnown | Hole::NotKnown => "azworkspace-reverted",
            };
            m.notice = t_args(
                sentence,
                &[
                    ("app", Arg::from(name)),
                    ("version", Arg::from(registration.version.as_str())),
                    ("skipped", Arg::from(from.as_str())),
                ],
            );
            // The policy now skips the version left: read it again.
            m.updates = azul_appkit::azlin_config::AzlinConfig::load(&m.places.config).0.updates;
            if let Some(a) = find(m, key) {
                a.previous = None;
                a.registration = registration;
                a.status = if from.is_empty() || hole == Hole::Known {
                    Status::Unchecked
                } else {
                    Status::Skipped(from)
                };
            }
        }
        Err(why) => {
            println!("AZWORKSPACE_REVERT_FAILED {key} {why}");
            m.notice = why.clone();
            if let Some(a) = find(m, key) {
                a.status = Status::Failed(why);
            }
        }
    }
}

/// An app went back from a version that did not open. That one stays on offer.
pub(crate) fn went_back(m: &mut Manager, key: &str, result: Result<(String, azul_appkit::update::Registration), String>) {
    let name = model::entry(key).map_or(key, |e| e.name);
    match result {
        Ok((left, registration)) => {
            println!("AZWORKSPACE_WENT_BACK {key} {left} {}", registration.version);
            m.notice = t_args(
                "azworkspace-went-back",
                &[
                    ("app", Arg::from(name)),
                    ("version", Arg::from(registration.version.as_str())),
                ],
            );
            m.did_not_open.retain(|(other, _)| other != key);
            if let Some(a) = find(m, key) {
                a.previous = None;
                a.registration = registration;
                a.status = Status::Unchecked;
            }
        }
        Err(why) => {
            println!("AZWORKSPACE_GO_BACK_FAILED {key} {why}");
            m.notice = why.clone();
            if let Some(a) = find(m, key) {
                a.status = Status::Failed(why);
            }
        }
    }
}

/// An app was removed.
pub(crate) fn uninstalled(m: &mut Manager, key: &str, result: Result<(), String>) {
    let name = model::entry(key).map_or(key, |e| e.name);
    match result {
        Ok(()) => {
            println!("AZWORKSPACE_UNINSTALLED {key}");
            m.apps.retain(|a| a.entry.key != key);
            m.notice = t_args("azworkspace-uninstalled", &[("app", Arg::from(name))]);
        }
        Err(why) => {
            println!("AZWORKSPACE_UNINSTALL_FAILED {key} {why}");
            m.notice = why.clone();
            if let Some(a) = find(m, key) {
                a.status = Status::Failed(why);
            }
        }
    }
}

/// A check of every app is done: what it found, in one line.
pub(crate) fn check_finished(m: &mut Manager) {
    m.checking = false;
    let found = updatable(m).len();
    let failed: Vec<String> = m
        .apps
        .iter()
        .filter_map(|a| match &a.status {
            Status::Failed(why) => Some(why.clone()),
            _ => None,
        })
        .collect();
    println!("AZWORKSPACE_CHECKED available={found} failed={}", failed.len());
    m.notice = match (found, failed.first()) {
        (_, Some(why)) => t_args("azworkspace-check-failed", &[("reason", Arg::from(why.as_str()))]),
        (0, None) => t("azworkspace-all-up-to-date"),
        (n, None) => t_args("azworkspace-updates-found", &[("count", Arg::from(n))]),
    };
}
