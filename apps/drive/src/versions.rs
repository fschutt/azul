//! "Versions" of a file on an encrypted drive: what it was before, when, from which computer, and the way back
//! ([`crate::encryption::file_versions`]). A version that is put back is the drive's file again; the one it takes the
//! place of stays in the list. The drive keeps a version for as long as "Restore as of..." reaches back.
//!
//! What a job came to belongs to the dialog that asked, by its number: an answer that comes after it was closed is
//! said in the window.
//!
//! On stdout, for scripts: `AZDRIVE_VERSIONS <drive> <count>`, `AZDRIVE_VERSION_BACK <drive> <time>`.

use std::sync::Arc;

use azcloud_kit::{azlin_contract::BucketOp, restore::FileVersion};
use azul::{
    callbacks::ButtonOnClickCallbackType,
    dom::AttributeType,
    prelude::*,
    str::String as AzString,
    widgets::{Button, ButtonType},
};
use azul_appkit::l10n::{self, t, t_args, Arg, Phrase, Text};
use azul_storage::{meta::ObjectId, AutoEncrypted, Drive, DriveError};

use crate::{
    ids,
    jobs::Job,
    spawn,
    ui_dialogs::{button, buttons, line, on_cancel_popup, text_line},
    with_state, DriveState, Popup,
};

const SMALL: &str = "font-size: 12px; opacity: 0.75;";

pub(crate) struct Dialog {
    /// Which one of this run of the app it is.
    number: u64,
    drive_id: String,
    /// The file as the drive names it.
    key: String,
    name: String,
    /// The newest first; `None` until the drive answered.
    versions: Option<Vec<FileVersion>>,
    /// The drive has no such file any more: the newest version can go back, too.
    gone: bool,
    /// A version is on its way back.
    busy: bool,
    error: Text,
}

fn dialog(s: &mut DriveState) -> Option<&mut Dialog> {
    match s.popup.as_mut() {
        Some(Popup::Versions(d)) => Some(d),
        _ => None,
    }
}

/// The one selected file, when its drive keeps versions: the drive, the file's key and its name.
fn chosen(s: &DriveState) -> Option<(String, String, String)> {
    let slot = &s.slots[s.current_drive()?];
    let file = s.single_selected().filter(|item| !item.is_folder)?;
    crate::names_from_drive_index(slot).then(|| (slot.entry.id.clone(), file.key.clone(), file.name.clone()))
}

/// Whether the selection has older versions to show.
pub(crate) fn offered(s: &DriveState) -> bool {
    chosen(s).is_some()
}

/// "Versions" of the selected file.
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some((drive_id, key, name)) = chosen(s) else { return };
    s.popups_opened += 1;
    let number = s.popups_opened;
    s.popup.open(Popup::Versions(Box::new(Dialog {
        number,
        drive_id,
        key,
        name,
        versions: None,
        gone: false,
        busy: false,
        error: Text::default(),
    })));
    start(info, app, s, None);
}

/// Begins the look at the versions, or the way back of one.
fn start(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, back: Option<(ObjectId, i64)>) {
    let Some((number, drive_id, key, name)) =
        dialog(s).map(|d| (d.number, d.drive_id.clone(), d.key.clone(), d.name.clone()))
    else {
        return;
    };
    let auto = crate::encryption::auto_of(s, &drive_id);
    let Some(d) = dialog(s) else { return };
    let Some(auto) = auto else {
        d.error = Text::key("azdrive-restore-open-first");
        return;
    };
    d.busy = back.is_some();
    d.error = Text::default();
    spawn(info, app, s, Job::Versions(VersionJob { dialog: number, drive_id, key, name, auto, back }));
}

// ==== The work ====

pub(crate) struct VersionJob {
    pub(crate) dialog: u64,
    pub(crate) drive_id: String,
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) auto: Arc<AutoEncrypted>,
    /// The version that goes back and its time; none: only the list is wanted.
    pub(crate) back: Option<(ObjectId, i64)>,
}

impl VersionJob {
    /// Whether a close that cut it off would leave something half done.
    pub(crate) const fn cuts_data(&self) -> bool {
        self.back.is_some()
    }
}

pub(crate) struct VersionOutcome {
    dialog: u64,
    drive_id: String,
    name: String,
    /// The time of the version that went back.
    back: Option<i64>,
    /// The versions there are now, the newest first.
    pub(crate) result: Result<Vec<FileVersion>, Text>,
    /// The drive has no such file any more.
    pub(crate) gone: bool,
}

/// Does the work, on a worker thread.
pub(crate) fn run(job: VersionJob) -> VersionOutcome {
    let VersionJob { dialog, drive_id, key, name, auto, back } = job;
    let keyring = Arc::clone(auto.keyring());
    let done = match back {
        Some((id, _)) => crate::encryption::restore_file_version(&auto, keyring.as_ref(), &key, id),
        None => Ok(()),
    };
    let result = match (done, back) {
        (Err(why), _) => Err(why),
        // It is back: that the list cannot be read again is no failure of it.
        (Ok(()), Some(_)) => Ok(crate::encryption::file_versions(&auto, keyring.as_ref(), &key).unwrap_or_default()),
        (Ok(()), None) => crate::encryption::file_versions(&auto, keyring.as_ref(), &key),
    };
    let gone = matches!(auto.head(&key), Err(DriveError::NotFound { .. }));
    VersionOutcome {
        gone,
        dialog,
        drive_id,
        name,
        back: back.map(|(_, at)| at),
        result: result.map_err(|why| crate::l10n::said(&why)).map(|mut versions| {
            versions.reverse();
            versions
        }),
    }
}

/// What a job came to: the list into the dialog; a version that is back closes it, and the window says so.
pub(crate) fn finished(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, outcome: VersionOutcome) {
    let VersionOutcome { dialog: number, drive_id, name, back, result, gone } = outcome;
    let open = dialog(s).is_some_and(|d| d.number == number);
    match (result, back) {
        (Ok(_), Some(at)) => {
            println!("AZDRIVE_VERSION_BACK {drive_id} {at}");
            if open {
                s.popup.close();
            }
            s.success(Phrase::new("azdrive-versions-back").arg("name", name).arg("date", when(at)));
            if s.current_drive_id().as_deref() == Some(drive_id.as_str()) {
                crate::refresh(info, app, s);
            }
        }
        (Ok(versions), None) => {
            println!("AZDRIVE_VERSIONS {drive_id} {}", versions.len());
            if let Some(d) = dialog(s).filter(|d| d.number == number) {
                (d.versions, d.gone) = (Some(versions), gone);
            }
        }
        (Err(why), _) => match dialog(s).filter(|d| d.number == number) {
            Some(d) => (d.busy, d.error) = (false, why),
            // Only what was asked for by hand is said once the dialog is gone.
            None if back.is_some() => s.error(why),
            None => {}
        },
    }
}

// ==== What it shows ====

fn when(at: i64) -> String {
    crate::browse::format_modified(u64::try_from(at).ok(), &chrono::Local)
}

/// The dialog's title and content.
pub(crate) fn dialog_parts(d: &Dialog, s: &DriveState, app: &RefAny) -> (String, Dom) {
    let mut rows = Vec::new();
    match d.versions.as_deref() {
        None if d.error.is_empty() => rows.push(line("azdrive-versions-loading")),
        None => {}
        Some([]) => rows.push(line("azdrive-versions-none").with_id(ids::VERSIONS_NONE)),
        Some([_]) if !d.gone => rows.push(line("azdrive-versions-none").with_id(ids::VERSIONS_NONE)),
        Some(versions) => {
            let writes = crate::access::refuses_op(s, &d.drive_id, BucketOp::Write).is_none();
            let list = versions.iter().enumerate().map(|(at, version)| row(d, version, at, writes, app)).collect::<Vec<_>>();
            rows.push(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: column; max-height: 360px; overflow-y: auto;")
                    .with_children(DomVec::from(list)),
            );
        }
    }
    if d.busy {
        rows.push(line("azdrive-versions-restoring"));
    }
    if !d.error.is_empty() {
        rows.push(text_line(&d.error).with_css("color: system:danger;").with_id(ids::VERSIONS_ERROR));
    }
    rows.push(buttons(vec![button("azdrive-button-close", app, on_cancel_popup)]));
    (
        t_args("azdrive-versions-title", &[("name", Arg::from(d.name.as_str()))]),
        Dom::create_div()
            .with_id(ids::VERSIONS)
            .with_css("display: flex; flex-direction: column; min-width: 280px; max-width: 520px;")
            .with_children(DomVec::from(rows)),
    )
}

/// A version: when it became the drive's file and from which computer. The first one is the file as it is, unless it is gone.
fn row(d: &Dialog, version: &FileVersion, at: usize, writes: bool, app: &RefAny) -> Dom {
    let date = when(version.at);
    let mut words = vec![Dom::create_span_with_text(AzString::from(date.as_str())).with_css("font-weight: bold;")];
    // AzDrive writes its own name there on every computer: that says nothing.
    if !version.device.is_empty() && version.device != "AzDrive" {
        words.push(Dom::create_span_with_text(AzString::from(version.device.as_str())).with_css(SMALL));
    }
    let mut cells = vec![Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
        .with_children(DomVec::from(words))];
    if at == 0 && !d.gone {
        cells.push(Dom::create_span_with_text(AzString::from(t("azdrive-versions-now"))).with_css(SMALL));
    } else if writes && !d.busy {
        let data = RefAny::new(VersionRef { app: app.clone(), id: version.id, at: version.at });
        cells.push(
            Button::with_type(l10n::label("azdrive-restore-button"), ButtonType::Default)
                .with_on_click(data, on_back as ButtonOnClickCallbackType)
                .dom()
                .with_css("margin-left: 6px; flex-shrink: 0;")
                .with_attribute(AttributeType::AriaLabel(AzString::from(t_args(
                    "azdrive-versions-restore-named",
                    &[("date", Arg::from(date))],
                ))))
                .with_id(AzString::from(format!("__azdrive_versions_back_{at}"))),
        );
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 8px 0px;")
        .with_children(DomVec::from(cells))
}

struct VersionRef {
    app: RefAny,
    id: ObjectId,
    at: i64,
}

extern "C" fn on_back(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id, at)) = data.downcast_ref::<VersionRef>().map(|v| (v.app.clone(), v.id, v.at)) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        if dialog(s).is_some_and(|d| !d.busy) {
            start(info, app, s, Some((id, at)));
        }
    })
}

/// The dialog of a scene: a picture, or a test of what it shows.
pub(crate) fn of_scene(file: &str, versions: &[crate::scene::SceneVersion]) -> Dialog {
    let version = |(at, one): (usize, &crate::scene::SceneVersion)| FileVersion {
        id: ObjectId([u8::try_from(at).unwrap_or(u8::MAX); 32]),
        at: one.at,
        device: one.device.clone(),
    };
    Dialog {
        number: 1,
        drive_id: crate::HOME_ID.to_string(),
        key: file.to_string(),
        name: file.rsplit('/').next().unwrap_or(file).to_string(),
        versions: Some(versions.iter().enumerate().map(version).collect()),
        gone: false,
        busy: false,
        error: Text::default(),
    }
}

#[cfg(test)]
#[path = "versions_test.rs"]
mod versions_test;
