//! The release keys and approvers screen. System images are signed on this computer before the
//! servers install them, and paired phones approve each release. The screen shows the keys
//! (the development key sealed with a passphrase until AzCtl carries the Developer ID, then the
//! production key behind Touch ID), makes the development key with its backup shares (B sealed
//! onto removable media, C a text to print), and lists the approvers the servers accept. It says
//! plainly how signing asks: once, then the signing keys stay unlocked for five minutes.

use azul::{dialog::FileDialog, option::OptionString, prelude::*};

use super::calls::{body, SetupBody, SetupCall};
use super::{
    plan_call, refuse, screen_button, screen_primary, secret_field, step_help, step_title, Opens, SetupAct,
    SetupAction, SetupScreen, SetupStep, StepStatus,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::pages::{Fetch, Filters};
use crate::ui::{badge, card_help, facts_words, form_row, note, quiet, table, text, vcol, Row, Tone};
use crate::AzCtl;
use azctl::api::ReleaseKeysDoc;

/// The screen's id.
pub const ID: &str = "release-keys";

/// The slot of the release keys and approvers.
pub const KEY: &str = "setup-release-keys";

/// The field the two passphrases go to the run in, as one object.
const PASSES: &str = "release.passes";

static ACTIONS: [SetupAction; 1] = [SetupAction {
    label: "setup release-key-new",
    words: "azctl-setup-job-release-key-new",
    secret: Some(PASSES),
    long: false,
}];

/// The file names of the shares in the folders picked.
pub const SHARE_B_FILE: &str = "azlin-release-share-b.sealed";
pub const SHARE_C_FILE: &str = "azlin-release-share-c.txt";

/// The release keys' fetch.
#[must_use]
pub fn keys_fetch() -> Fetch {
    Fetch { key: KEY.to_string(), args: SetupCall::ReleaseKeys.args() }
}

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![keys_fetch()]
}

/// The release keys screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: super::always, fetches, view, act, actions: &ACTIONS }
}

/// The checklist's line: done once this version signs with the production key and the servers
/// accept an approver list.
#[must_use]
pub fn step() -> SetupStep {
    SetupStep {
        id: ID,
        title: step_title(ID),
        help: step_help(ID),
        required: true,
        opens: Opens::Screen(ID),
        fetches,
        status,
    }
}

/// The release keys, when they were read.
#[must_use]
pub fn keys(s: &AzCtl) -> Option<&ReleaseKeysDoc> {
    match body(s, KEY)? {
        SetupBody::ReleaseKeys(d) => Some(d),
        _ => None,
    }
}

/// Where the release keys stand.
#[must_use]
pub fn keys_status(d: &ReleaseKeysDoc) -> StepStatus {
    if !d.keychain || d.current.is_none() {
        return StepStatus::to_do(if d.dev_key.is_some() {
            t("azctl-setup-relkey-dev-only")
        } else {
            t("azctl-setup-relkey-none")
        });
    }
    match &d.approvers {
        Some(l) if l.valid && !l.approvers.is_empty() => {
            StepStatus::done(t_args("azctl-setup-relkey-done", &[("n", Arg::from(l.approvers.len()))]))
        }
        Some(_) => StepStatus::to_do(t("azctl-setup-relkey-approvers-invalid")),
        None => StepStatus::to_do(t("azctl-setup-relkey-no-approvers")),
    }
}

fn status(s: &AzCtl) -> StepStatus {
    keys(s).map_or_else(|| StepStatus::unknown(""), keys_status)
}

/// Why the development key's form cannot go ahead; none when it can. The passphrases are typed
/// twice and differ from each other; the shares go to two different folders.
#[must_use]
pub fn key_refusal(key: (&str, &str), share: (&str, &str), b_dir: &str, c_dir: &str) -> Option<String> {
    if key.0.is_empty() || share.0.is_empty() {
        return Some(t("azctl-setup-relkey-passes-needed"));
    }
    if key.0 != key.1 || share.0 != share.1 {
        return Some(t("azctl-setup-relkey-passes-differ"));
    }
    if key.0 == share.0 {
        return Some(t("azctl-setup-relkey-passes-same"));
    }
    if b_dir.trim().is_empty() || c_dir.trim().is_empty() {
        return Some(t("azctl-setup-relkey-folders-needed"));
    }
    if b_dir.trim() == c_dir.trim() {
        return Some(t("azctl-setup-relkey-folders-same"));
    }
    None
}

/// A file `name` in the folder `dir`.
#[must_use]
pub fn in_folder(dir: &str, name: &str) -> String {
    std::path::Path::new(dir.trim()).join(name).display().to_string()
}

/// How this computer asks before it signs, in the window's words.
fn confirm_words() -> String {
    t(if cfg!(target_os = "macos") {
        "azctl-setup-confirm-macos"
    } else if cfg!(target_os = "windows") {
        "azctl-setup-confirm-windows"
    } else {
        "azctl-setup-confirm-linux"
    })
}

fn keys_card(col: &mut Dom, app: &RefAny, d: &ReleaseKeysDoc) {
    let none = || t("azctl-word-none");
    let signs = if d.keychain {
        t_args("azctl-setup-relkey-signs-keychain", &[("confirm", Arg::from(confirm_words()))])
    } else {
        t("azctl-setup-relkey-signs-dev")
    };
    let body = vcol(
        "min-width: 0px;",
        vec![
            facts_words(vec![
                (t("azctl-setup-relkey-dev"), d.dev_key.clone().unwrap_or_else(none)),
                (t("azctl-setup-relkey-current"), d.current.clone().unwrap_or_else(none)),
                (t("azctl-setup-relkey-next"), d.next.clone().unwrap_or_else(none)),
                (t("azctl-setup-relkey-signs"), signs),
            ]),
            super::state_note(&keys_status(d)),
            note(
                t_args("azctl-setup-relkey-unlock", &[("confirm", Arg::from(confirm_words()))]),
                Tone::Muted,
            ),
        ],
    );
    col.add_child(card_help(
        "azctl-setup-relkey-card",
        "azctl-setup-relkey-card-tip",
        vec![screen_button("azctl-setup-relkey-again", "setup-relkey-again", app, SetupAct::new(ID, "again"))],
        body,
    ));
}

fn new_key_card(col: &mut Dom, s: &AzCtl, app: &RefAny, d: &ReleaseKeysDoc) {
    if !d.dev_build {
        return;
    }
    let mut body = vcol("min-width: 0px;", vec![quiet(tr("azctl-setup-relkey-new-text"))]);
    if d.dev_key.is_some() {
        body.add_child(note(tr("azctl-setup-relkey-replaces"), Tone::Warn));
    }
    body.add_child(form_row(vec![
        secret_field(s, app, "release.key-pass", "azctl-setup-relkey-key-pass", 220.0),
        secret_field(s, app, "release.key-pass2", "azctl-setup-relkey-again-pass", 220.0),
    ]));
    body.add_child(form_row(vec![
        secret_field(s, app, "release.share-pass", "azctl-setup-relkey-share-pass", 220.0),
        secret_field(s, app, "release.share-pass2", "azctl-setup-relkey-again-pass", 220.0),
    ]));
    body.add_child(form_row(vec![
        super::field(s, app, "release.share-b", "azctl-setup-relkey-share-b", "", 300.0),
        screen_button("azctl-setup-relkey-pick", "setup-relkey-pick-b", app, SetupAct::with(ID, "pick", "release.share-b")),
    ]));
    body.add_child(form_row(vec![
        super::field(s, app, "release.share-c", "azctl-setup-relkey-share-c", "", 300.0),
        screen_button("azctl-setup-relkey-pick", "setup-relkey-pick-c", app, SetupAct::with(ID, "pick", "release.share-c")),
    ]));
    let label = if d.dev_key.is_some() { "azctl-setup-relkey-replace-go" } else { "azctl-setup-relkey-make-go" };
    body.add_child(form_row(vec![screen_primary(label, "setup-relkey-make", app, SetupAct::new(ID, "make"))]));
    col.add_child(card_help("azctl-setup-relkey-new", "azctl-setup-relkey-new-tip", Vec::new(), body));
}

fn approvers_card(col: &mut Dom, app: &RefAny, d: &ReleaseKeysDoc) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if let Some(why) = &d.problem {
        body.add_child(note(crate::model::without_commands(why), Tone::Bad));
    }
    match &d.approvers {
        None => body.add_child(quiet(tr("azctl-setup-relkey-no-approvers"))),
        Some(l) => {
            body.add_child(if l.valid {
                badge(t_args("azctl-setup-relkey-list-valid", &[("seq", Arg::from(l.seq))]), Tone::Ok)
            } else {
                badge(t_args("azctl-setup-relkey-list-invalid", &[("seq", Arg::from(l.seq))]), Tone::Bad)
            });
            if let Some(why) = &l.problem {
                body.add_child(quiet(crate::model::without_commands(why)));
            }
            let rows = l
                .approvers
                .iter()
                .map(|a| Row::texts(vec![a.name.clone(), a.device_id.clone(), crate::format::utc_date(a.added)]))
                .collect();
            body.add_child(table(
                "setup-relkey-approvers",
                &[
                    ("azctl-setup-relkey-col-name", 34.0),
                    ("azctl-setup-relkey-col-device", 40.0),
                    ("azctl-setup-relkey-col-added", 26.0),
                ],
                rows,
                app,
            ));
        }
    }
    body.add_child(quiet(tr("azctl-setup-relkey-pairing")));
    col.add_child(card_help("azctl-setup-relkey-approvers", "azctl-setup-relkey-approvers-tip", Vec::new(), body));
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    if let Some(f) = s.slots.get(KEY).and_then(|slot| slot.error.as_ref()) {
        col.add_child(crate::ui::error_banner("azctl-setup-relkey-slot", f));
    }
    let Some(d) = keys(s) else {
        col.add_child(crate::view::pending(s, KEY, "azctl-setup-relkey-slot"));
        return;
    };
    keys_card(col, app, d);
    new_key_card(col, s, app, d);
    approvers_card(col, app, d);
}

/// The app and the field a folder dialog fills.
struct FolderRef {
    app: RefAny,
    key: String,
}

/// The dialog's answer: the folder picked goes into the field.
extern "C" fn on_folder(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let picked = azul::dialog::FileOpenResult::downcast(result)
        .into_option()
        .and_then(|r| r.path.into_option());
    let Some(path) = picked else { return Update::DoNothing };
    let Some((mut app, key)) = data.downcast_ref::<FolderRef>().map(|r| (r.app.clone(), r.key.clone())) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.setup.forms.set(&key, path.inner.as_str());
    }
    Update::RefreshDom
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "again" => super::fetch(app, s, info, keys_fetch()),
        "pick" => {
            let data = RefAny::new(FolderRef { app: app.clone(), key: a.arg.clone() });
            let title = crate::l10n::label("azctl-setup-relkey-pick-title");
            let _request = FileDialog::open_directory(title, OptionString::None, data, on_folder);
        }
        "make" => {
            let f = &s.setup.forms;
            let (b_dir, c_dir) = (f.get("release.share-b").to_string(), f.get("release.share-c").to_string());
            let why = key_refusal(
                (f.get("release.key-pass"), f.get("release.key-pass2")),
                (f.get("release.share-pass"), f.get("release.share-pass2")),
                &b_dir,
                &c_dir,
            );
            if let Some(why) = why {
                refuse(s, &why);
                return;
            }
            let passes = serde_json::json!({ "key": f.get("release.key-pass"), "share": f.get("release.share-pass") }).to_string();
            for k in ["release.key-pass", "release.key-pass2", "release.share-pass", "release.share-pass2"] {
                s.setup.forms.clear(k);
            }
            s.setup.forms.set(PASSES, &passes);
            let call = SetupCall::ReleaseKeyNew {
                share_b: in_folder(&b_dir, SHARE_B_FILE),
                share_c: in_folder(&c_dir, SHARE_C_FILE),
                dry_run: true,
            };
            plan_call(app, s, info, &call);
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_relkeys_tests.rs"]
mod tests;
