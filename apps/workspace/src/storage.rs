//! The first page's question: where the storage is. Two optional fields, the storage server
//! (empty: Azlin storage at storage.azlin.io) and the team drive ID (empty: none). Each is kept
//! with Enter or when the field is left, and goes into the shared config's `workspace` record on
//! the worker. Both empty is a skipped question: nothing is written. Nothing uses the answer yet;
//! the server steps of Azlin Workspace read it.

use azul::{
    callbacks::{TextInputOnFocusLostCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::VirtualKeyCode,
    prelude::*,
    str::String as AzString,
    widgets::{OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{l10n::t, pieces};

use crate::{
    jobs::{self, Job},
    model::{self, StorageAnswer},
    Manager,
};

/// The two fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Server,
    Drive,
}

/// A field's callback data: the manager's data and which field it is.
struct FieldTarget {
    app: RefAny,
    field: Field,
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// One labelled field.
fn field(app: &RefAny, which: Field, value: &str, label: &str, placeholder: &str, id: &str, css: &str) -> Dom {
    let target = RefAny::new(FieldTarget {
        app: app.clone(),
        field: which,
    });
    let input = TextInput::create()
        .with_text(s(value))
        .with_placeholder(s(&t(placeholder)))
        .with_accessibility_name(s(&t(label)))
        .with_on_virtual_key_down(target.clone(), on_key as TextInputOnVirtualKeyDownCallbackType)
        .with_on_focus_lost(target, on_blur as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(s(id));
    pieces::column(
        css,
        vec![pieces::block("font-size: 12px;", pieces::text(t(label))), input],
    )
}

/// The question: its title and sentence, the two fields, and the line under them (what is
/// wrong with the last text typed, else how to skip).
pub(crate) fn section(m: &Manager, app: &RefAny) -> Dom {
    section_with(m, app, true)
}

/// [`section`], with or without its title: a page that has a title of its own (the first setup)
/// leaves it out.
pub(crate) fn section_with(m: &Manager, app: &RefAny, titled: bool) -> Dom {
    let server = field(
        app,
        Field::Server,
        m.storage.server.as_deref().unwrap_or(""),
        "azworkspace-storage-server",
        "azworkspace-storage-server-placeholder",
        "workspace-storage-server",
        "gap: 3px; flex-grow: 2; min-width: 0px;",
    );
    let drive = field(
        app,
        Field::Drive,
        m.storage.team_drive.as_deref().unwrap_or(""),
        "azworkspace-storage-drive",
        "azworkspace-storage-drive-placeholder",
        "workspace-storage-drive",
        "gap: 3px; flex-grow: 1; min-width: 0px;",
    );
    // a field is kept when it is left, without a button: the line under the fields says that it was, or why not
    let help = match (m.storage_wrong, &m.storage_save) {
        (Some(why), _) => t(why),
        (None, Save::Failed(why)) => why.clone(),
        (None, Save::Done) => t("azworkspace-storage-saved"),
        (None, Save::Nothing | Save::Runs) => String::new(),
    };
    let mut rows = Vec::new();
    if titled {
        rows.push(pieces::block("font-weight: bold;", pieces::text(t("azworkspace-storage-title"))));
    }
    rows.push(pieces::flex_row("gap: 12px;", vec![server, drive]));
    // where the mail goes when nobody types a server
    rows.push(pieces::block("font-size: 12px; opacity: 0.8;", pieces::text(t("azworkspace-storage-default"))));
    rows.push(pieces::block("font-size: 11px; opacity: 0.8;", pieces::text(help)).with_id(s("workspace-storage-help")));
    pieces::column("gap: 6px; padding: 8px 16px 12px 16px; flex-shrink: 0;", rows)
}

/// Enter in a field keeps what it holds.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            info.stop_propagation();
            keep_from(&mut data, &mut info, state.get_text().as_str())
        }
        _ => Update::DoNothing,
    };
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// Leaving a field keeps what it holds (a click on Next or Back included).
extern "C" fn on_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    keep_from(&mut data, &mut info, state.get_text().as_str())
}

/// Keeps `text` for the field the callback data names.
fn keep_from(data: &mut RefAny, info: &mut CallbackInfo, text: &str) -> Update {
    let (app, which) = {
        let Some(target) = data.downcast_ref::<FieldTarget>() else {
            return Update::DoNothing;
        };
        (target.app.clone(), target.field)
    };
    keep(&app, info, which, text)
}

/// How an answer stands on its way to the disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Save {
    /// Nothing was typed in this run.
    #[default]
    Nothing,
    Runs,
    Done,
    /// Why it is not on the disk, in words.
    Failed(String),
}

/// What a text that was taken asks for.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Taken {
    /// It is kept already.
    Same,
    Write,
}

/// Whether `answer` has to be written: it is a new one, or the same one and it is not on the disk.
pub(crate) fn taken(kept: &StorageAnswer, save: &Save, answer: &StorageAnswer) -> Taken {
    match save {
        Save::Failed(_) => Taken::Write,
        Save::Nothing | Save::Runs | Save::Done if answer == kept => Taken::Same,
        Save::Nothing | Save::Runs | Save::Done => Taken::Write,
    }
}

/// Keeps `text` as the field's answer: at once in the manager, and in the config on the worker.
/// A text the field does not take is not kept; the line under the fields says why.
fn keep(app: &RefAny, info: &mut CallbackInfo, which: Field, text: &str) -> Update {
    let mut app_ref = app.clone();
    let Some(mut m) = app_ref.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let kept = m.storage.clone();
    let answer = match changed(&kept, which, text) {
        Ok(answer) => answer,
        Err(key) => {
            m.storage_wrong = Some(key);
            return Update::RefreshDom;
        }
    };
    let was_wrong = m.storage_wrong.take().is_some();
    match taken(&kept, &m.storage_save, &answer) {
        Taken::Same if was_wrong => return Update::RefreshDom,
        Taken::Same => return Update::DoNothing,
        Taken::Write => {}
    }
    m.storage = answer.clone();
    m.storage_save = Save::Runs;
    // the first setup keeps the same answer in the workspace
    m.ws.workspace.onboarding.storage = azworkspace_core::admin_model::StorageAnswer {
        skipped: false,
        server: answer.server.clone().unwrap_or_default(),
        drive: answer.team_drive.clone().unwrap_or_default(),
    };
    let workspace_save = m.ws.take_save().map(|save| (save, m.ws.limits.clone()));
    let fetching = m.fetching();
    drop(m);
    println!("{}", describe(&answer));
    jobs::spawn(info, app, Job::SaveStorage(answer), fetching);
    if let Some((save, limits)) = workspace_save {
        crate::ws_jobs::spawn(info, app, save, limits);
    }
    Update::RefreshDom
}

/// `kept` with the field `which` set from `text`, or the message key of why the text is none.
pub(crate) fn changed(kept: &StorageAnswer, which: Field, text: &str) -> Result<StorageAnswer, &'static str> {
    let mut answer = kept.clone();
    match which {
        Field::Server => answer.server = model::server_from_text(text)?,
        Field::Drive => answer.team_drive = model::team_drive_from_text(text)?,
    }
    Ok(answer)
}

/// The answer in a line, for scripts.
pub(crate) fn describe(answer: &StorageAnswer) -> String {
    format!(
        "AZWORKSPACE_STORAGE server={} drive={}",
        answer.server.as_deref().unwrap_or("-"),
        answer.team_drive.as_deref().unwrap_or("-")
    )
}

/// The worker wrote the answer, or could not: the line under the fields says why.
pub(crate) fn saved(m: &mut Manager, result: Result<(), String>) {
    match result {
        Ok(()) => m.storage_save = Save::Done,
        Err(why) => m.storage_save = Save::Failed(why),
    }
}
