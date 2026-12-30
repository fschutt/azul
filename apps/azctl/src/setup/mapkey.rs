//! The screen of the recovery kit and the cluster-map key.
//!
//! The cluster-map key signs every cluster map and price list. It lies on this computer, and the root key vouches for it. The root key is
//! on no computer: it stands on a sheet of paper, the recovery kit, together with everything else that brings the cluster back when the
//! servers and this computer are gone.
//!
//! So a new cluster begins with the sheet. The person makes it, saves it as a PDF, prints it and puts it away. Then the first map key is
//! made with it, and AzCtl forgets the sheet. Whoever replaces the key, or sits at a new computer, types the sheet in once. The local
//! test environment has a root key of its own and shows no sheet.
//!
//! Making or replacing the key signs, so the computer asks its owner to confirm once (Touch ID on a Mac); the key then stays unlocked for
//! five minutes.

use azul::{
    callbacks::TextAreaOnTextInputCallbackType,
    prelude::*,
    widgets::{OnTextInputReturn, TextArea, TextAreaState, TextInputValid},
};
use azul_appkit::share::{save_as, CopyAnswer};

use super::calls::{SetupBody, SetupCall};
use super::{
    field, kit_sheet, no_fetches, pick, picked, plan_call, refuse, screen_button, screen_primary, secret_field,
    sets_itself_up, state_note, status_doc, step_help, step_title, submit_call, FieldRef, Opens, SetupAct, SetupAction,
    SetupScreen, SetupStep, StepStatus,
};
use crate::l10n::{t, t_args, t_label, tr, Arg};
use crate::model::{ActionDoc, Body, Parsed};
use crate::ui::{card_help, facts_words, form_row, note, para, quiet, vcol, Tone};
use crate::{ids, look, AzCtl};
use azctl::api::KitSheet;

/// The screen's id.
pub const ID: &str = "map-key";

/// The call that makes a sheet.
pub const KIT_MAKE: &str = "setup kit-make";
/// The change that makes the first map key.
const KEY_INIT: &str = "setup map-key-init";

/// The name of the new cluster.
const CLUSTER: &str = "mapkey.cluster";
/// The name when none is typed.
const CLUSTER_DEFAULT: &str = "eu1";
/// Whether the cluster keeps an off-site copy: [`COPY_YES`] or [`COPY_NO`].
const COPY: &str = "mapkey.copy";
const COPY_YES: &str = "yes";
const COPY_NO: &str = "no";
/// The login of the copy that can only read.
const COPY_USER: &str = "mapkey.copy-user";
pub const COPY_PASSWORD: &str = "mapkey.copy-password";
/// What [`KIT_MAKE`] gets: that password and the old sheet, as one object.
const KIT_ASKED: &str = "mapkey.kit-asked";
/// The sheet that a change of the key gets: typed in, or made a moment ago.
const SHEET: &str = "mapkey.sheet";

static ACTIONS: [SetupAction; 3] = [
    SetupAction {
        label: KIT_MAKE,
        words: "azctl-setup-job-kit-make",
        secret: Some(KIT_ASKED),
        // it asks the provider of the copy whether the login can write
        long: true,
    },
    SetupAction {
        label: KEY_INIT,
        words: "azctl-setup-job-map-key-init",
        secret: Some(SHEET),
        long: false,
    },
    SetupAction {
        label: "setup map-key-rotate",
        words: "azctl-setup-job-map-key-rotate",
        secret: Some(SHEET),
        long: false,
    },
];

/// How far the person is with a new sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// It is in this window only.
    No,
    /// It is saved as a file, to be printed.
    Saved,
    /// The person says that it is on paper and in a safe place.
    OnPaper,
}

/// A recovery kit that was just made. AzCtl keeps it in memory until the key is made with it or the person closes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitStep {
    pub sheet: KitSheet,
    pub kept: Kept,
}

/// What the screen offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// The control database does not answer, so nobody knows whether there is a key.
    Wait,
    /// There is no key: first the sheet, then the key.
    Found,
    /// The key is on this computer and not in the database.
    Tell,
    /// The database knows a key and this computer has none. With the sheet it makes the next one.
    TakeOver,
    /// The key can be replaced, and a new sheet made.
    Replace,
}

/// What is offered for a key that is `here`, or known to the database (`db`), which answered or not.
#[must_use]
pub fn offer(here: Option<u32>, db: Option<u32>, reachable: bool) -> Offer {
    match (reachable, here, db) {
        (false, _, _) => Offer::Wait,
        (true, None, None) => Offer::Found,
        (true, Some(_), None) => Offer::Tell,
        (true, None, Some(_)) => Offer::TakeOver,
        (true, Some(_), Some(_)) => Offer::Replace,
    }
}

/// The cluster-map key's screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: super::always, fetches: no_fetches, view, act, actions: &ACTIONS }
}

/// The checklist's line.
#[must_use]
pub fn step() -> SetupStep {
    SetupStep {
        id: ID,
        title: step_title(ID),
        help: step_help(ID),
        required: true,
        opens: Opens::Screen(ID),
        fetches: no_fetches,
        status,
    }
}

/// Where the key stands, from this computer's generation (`here`) and the database's newest
/// (`db`); `reachable`: the database answered.
#[must_use]
pub fn key_status(here: Option<u32>, db: Option<u32>, same: Option<bool>, reachable: bool) -> StepStatus {
    match (here, db) {
        // the database's generation with another public half: not this computer's key
        // (TESTREVIEW27 setup_mapkey_tests.rs:34)
        (Some(h), Some(d)) if h == d && same == Some(false) => {
            StepStatus::to_do(t("azctl-setup-mapkey-not-in-db"))
        }
        (Some(h), Some(d)) if h == d => StepStatus::done(t_args("azctl-setup-mapkey-done", &[("gen", Arg::from(h))])),
        // a generation the database does not vouch for: the servers do not trust it (K3-5)
        (Some(h), Some(d)) if h > d => StepStatus::to_do(t("azctl-setup-mapkey-not-in-db")),
        (Some(h), Some(d)) => StepStatus::to_do(t_args(
            "azctl-setup-mapkey-older",
            &[("gen", Arg::from(h)), ("db", Arg::from(d))],
        )),
        (None, Some(d)) => StepStatus::to_do(t_args("azctl-setup-mapkey-elsewhere", &[("db", Arg::from(d))])),
        (Some(_), None) if reachable => StepStatus::to_do(t("azctl-setup-mapkey-not-in-db")),
        (None, None) if reachable => StepStatus::to_do(t("azctl-setup-mapkey-none")),
        _ => StepStatus::waits(t("azctl-setup-waits-control")),
    }
}

fn status(s: &AzCtl) -> StepStatus {
    match status_doc(s) {
        Some(d) => key_status(
            d.keys.map_key,
            d.keys.map_key_db,
            d.keys.map_key_same,
            d.control.reachable == Some(true),
        ),
        None => StepStatus::unknown(""),
    }
}

/// The sheet that [`KIT_MAKE`] answered goes into the screen's own step. What is left in the document names the cluster only, so neither
/// the outcome nor a log can show a key.
pub fn take_sheet(s: &mut AzCtl, parsed: &mut Parsed) {
    let Parsed::Doc(d) = parsed else { return };
    let Body::Setup(b) = &d.body else { return };
    let SetupBody::Kit(sheet) = b.as_ref() else { return };
    let sheet = sheet.clone();
    d.body = Body::Action(ActionDoc {
        action: KIT_MAKE.to_string(),
        summary: t_args("azctl-setup-kit-made", &[("cluster", Arg::from(sheet.cluster.as_str()))]),
        done: true,
        ..ActionDoc::default()
    });
    s.setup.kit = Some(KitStep { sheet, kept: Kept::No });
    // until now they were kept: a provider that did not answer costs a click, not a sheet typed twice
    for key in [COPY_PASSWORD, SHEET, KIT_ASKED] {
        s.setup.forms.clear(key);
    }
}

/// The change `label` ended (`ok`: it did what it says): the first key is made, so AzCtl needs the sheet no more.
pub fn ran(s: &mut AzCtl, label: &str, ok: bool) {
    if ok && label == KEY_INIT {
        s.setup.kit = None;
    }
}

/// A keystroke in the field of the sheet.
extern "C" fn on_sheet(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let keep = OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    let Some((mut app, key)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.key.clone())) else {
        return keep;
    };
    let text = state.get_text().as_str().to_string();
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.setup.forms.set(&key, &text);
    }
    keep
}

/// The field for a sheet: a person types it from paper line by line, so it shows what is typed.
fn sheet_field(s: &AzCtl, app: &RefAny) -> Dom {
    crate::ui::div(look::FIELD)
        .with_child(para(tr("azctl-setup-kit-sheet"), look::FIELD_LABEL))
        .with_child(
            TextArea::create()
                .with_text(s.setup.forms.get(SHEET))
                .with_accessibility_name(t_label("azctl-setup-kit-sheet"))
                .with_on_text_input(
                    RefAny::new(FieldRef { app: app.clone(), key: SHEET.to_string() }),
                    on_sheet as TextAreaOnTextInputCallbackType,
                )
                .dom()
                .with_id(ids::id("setup-mapkey-sheet"))
                .with_css("width: 560px; height: 180px; font-family: monospace;"),
        )
}

fn copy_choices() -> Vec<(String, String)> {
    vec![
        (COPY_YES.to_string(), t("azctl-setup-kit-copy-yes")),
        (COPY_NO.to_string(), t("azctl-setup-kit-copy-no")),
    ]
}

/// The questions for a new sheet.
fn kit_form(body: &mut Dom, s: &AzCtl, app: &RefAny, label: &str) {
    let choices = copy_choices();
    body.add_child(form_row(vec![pick(s, app, COPY, "azctl-setup-kit-copy", &choices, 260.0)]));
    body.add_child(quiet(tr("azctl-setup-kit-copy-text")));
    body.add_child(form_row(vec![
        field(s, app, COPY_USER, "azctl-setup-kit-copy-user", "", 220.0),
        secret_field(s, app, COPY_PASSWORD, "azctl-setup-kit-copy-password", 220.0),
    ]));
    body.add_child(form_row(vec![screen_primary(label, "setup-kit-make", app, SetupAct::new(ID, "kit"))]));
}

/// The sheet that was just made: save it, print it, say so.
fn kit_step(col: &mut Dom, app: &RefAny, step: &KitStep, offer: Offer) {
    let copy = step.sheet.copy.clone().unwrap_or_else(|| t("azctl-word-none"));
    let mut body = vcol(
        "min-width: 0px;",
        vec![
            facts_words(vec![
                (t("azctl-setup-kit-cluster"), step.sheet.cluster.clone()),
                (t("azctl-setup-kit-copy"), copy),
            ]),
            note(tr("azctl-setup-kit-warn"), Tone::Warn),
        ],
    );
    let mut row = vec![screen_primary("azctl-setup-kit-save", "setup-kit-save", app, SetupAct::new(ID, "save"))];
    match (step.kept, offer) {
        (Kept::No, _) => {}
        (Kept::Saved, _) => {
            row.push(screen_button("azctl-setup-kit-paper", "setup-kit-paper", app, SetupAct::new(ID, "paper")));
        }
        (Kept::OnPaper, Offer::Found) => {
            body.add_child(quiet(tr("azctl-setup-kit-ready")));
            row.push(screen_primary("azctl-setup-mapkey-make", "setup-mapkey-make", app, SetupAct::new(ID, "found")));
        }
        (Kept::OnPaper, Offer::Wait | Offer::Tell | Offer::TakeOver | Offer::Replace) => {
            row.push(screen_button("azctl-setup-kit-forget", "setup-kit-forget", app, SetupAct::new(ID, "forget")));
        }
    }
    body.add_child(form_row(row));
    col.add_child(card_help("azctl-setup-kit-card", "azctl-setup-kit-card-tip", Vec::new(), body));
}

/// The cards for an environment whose root key stands on a sheet.
fn with_sheet(col: &mut Dom, s: &AzCtl, app: &RefAny, offer: Offer) {
    if let Some(step) = &s.setup.kit {
        kit_step(col, app, step, offer);
        return;
    }
    let (title, tip, text, button) = match offer {
        Offer::Wait => return,
        Offer::Found => {
            let mut body = vcol("min-width: 0px;", vec![quiet(tr("azctl-setup-kit-text"))]);
            body.add_child(form_row(vec![field(
                s,
                app,
                CLUSTER,
                "azctl-setup-kit-cluster",
                CLUSTER_DEFAULT,
                160.0,
            )]));
            kit_form(&mut body, s, app, "azctl-setup-kit-make");
            col.add_child(card_help("azctl-setup-kit-card", "azctl-setup-kit-card-tip", Vec::new(), body));
            return;
        }
        Offer::Tell => (
            "azctl-setup-mapkey-tell",
            "azctl-setup-mapkey-tell-tip",
            "azctl-setup-mapkey-tell-text",
            screen_primary("azctl-setup-mapkey-tell-go", "setup-mapkey-tell", app, SetupAct::new(ID, "make")),
        ),
        Offer::TakeOver => (
            "azctl-setup-mapkey-take",
            "azctl-setup-mapkey-take-tip",
            "azctl-setup-mapkey-take-text",
            screen_primary("azctl-setup-mapkey-take-go", "setup-mapkey-take", app, SetupAct::new(ID, "replace")),
        ),
        Offer::Replace => (
            "azctl-setup-mapkey-replace",
            "azctl-setup-mapkey-replace-tip",
            "azctl-setup-mapkey-replace-text",
            screen_button("azctl-setup-mapkey-replace-go", "setup-mapkey-replace", app, SetupAct::new(ID, "replace")),
        ),
    };
    let body = vcol(
        "min-width: 0px;",
        vec![quiet(tr(text)), form_row(vec![sheet_field(s, app)]), form_row(vec![button])],
    );
    col.add_child(card_help(title, tip, Vec::new(), body));
    if offer == Offer::Replace {
        let mut body = vcol("min-width: 0px;", vec![quiet(tr("azctl-setup-kit-again-text"))]);
        kit_form(&mut body, s, app, "azctl-setup-kit-again");
        col.add_child(card_help("azctl-setup-kit-card", "azctl-setup-kit-card-tip", Vec::new(), body));
    }
}

/// The buttons of the local test environment, which has its root key at hand.
fn without_sheet(col: &mut Dom, app: &RefAny, offer: Offer) {
    let (title, tip, text, button) = match offer {
        Offer::Wait | Offer::TakeOver => return,
        Offer::Found | Offer::Tell => (
            "azctl-setup-mapkey-make",
            "azctl-setup-mapkey-make-tip",
            "azctl-setup-mapkey-none",
            screen_primary("azctl-setup-mapkey-make", "setup-mapkey-make", app, SetupAct::new(ID, "make")),
        ),
        Offer::Replace => (
            "azctl-setup-mapkey-replace",
            "azctl-setup-mapkey-replace-tip",
            "azctl-setup-mapkey-replace-text",
            screen_button("azctl-setup-mapkey-replace-go", "setup-mapkey-replace", app, SetupAct::new(ID, "replace")),
        ),
    };
    let body = vcol("min-width: 0px;", vec![quiet(tr(text)), form_row(vec![button])]);
    col.add_child(card_help(title, tip, Vec::new(), body));
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let Some(d) = status_doc(s) else {
        col.add_child(crate::view::pending(s, super::STATUS_KEY, "azctl-setup-status-slot"));
        return;
    };
    let gen = |g: Option<u32>| g.map_or_else(|| t("azctl-word-none"), |g| g.to_string());
    let st = status(s);
    let body = vcol(
        "min-width: 0px;",
        vec![
            facts_words(vec![
                (t("azctl-setup-mapkey-here"), gen(d.keys.map_key)),
                (t("azctl-setup-mapkey-db"), gen(d.keys.map_key_db)),
            ]),
            state_note(&st),
            quiet(tr("azctl-setup-mapkey-confirm")),
        ],
    );
    col.add_child(card_help("azctl-setup-mapkey-card", "azctl-setup-mapkey-card-tip", Vec::new(), body));
    let offer = offer_of(s);
    if sets_itself_up(s.env_or_dev()) {
        without_sheet(col, app, offer);
    } else {
        with_sheet(col, s, app, offer);
    }
}

fn offer_of(s: &AzCtl) -> Offer {
    status_doc(s).map_or(Offer::Wait, |d| {
        offer(d.keys.map_key, d.keys.map_key_db, d.control.reachable == Some(true))
    })
}

/// What [`KIT_MAKE`] is asked for.
#[derive(PartialEq, Eq)]
pub struct KitAsked {
    pub call: SetupCall,
    /// The run's secret.
    secret: String,
}

impl std::fmt::Debug for KitAsked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KitAsked({:?}, ..)", self.call)
    }
}

/// Why the typed `sheet` is none: the field is empty, or which line has a typing error. Asked before a run takes the text away.
fn sheet_refusal(sheet: &str) -> Option<String> {
    if sheet.trim().is_empty() {
        return Some(t("azctl-setup-kit-sheet-needed"));
    }
    KitSheet::read(sheet).err().map(|why| why.to_string())
}

/// The answers of the form as a call; else which one is missing. `sheet` is the one from before: `Some` for a cluster that exists.
///
/// # Errors
/// In the language of the window.
pub fn kit_asked(
    cluster: &str,
    copy: &str,
    (user, password): (&str, &str),
    sheet: Option<&str>,
) -> Result<KitAsked, String> {
    if let Some(why) = sheet.and_then(sheet_refusal) {
        return Err(why);
    }
    let (user, password) = if copy == COPY_NO { ("", "") } else { (user.trim(), password) };
    if copy != COPY_NO && (user.is_empty() || password.is_empty()) {
        return Err(t("azctl-setup-kit-login-needed"));
    }
    let cluster = match cluster.trim() {
        "" => CLUSTER_DEFAULT,
        typed => typed,
    };
    Ok(KitAsked {
        call: SetupCall::KitMake { cluster: cluster.to_string(), copy_user: user.to_string() },
        secret: serde_json::json!({ "password": password, "sheet": sheet }).to_string(),
    })
}

fn make_kit(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    let f = &s.setup.forms;
    let sheet = match offer_of(s) {
        Offer::Found => None,
        Offer::Wait | Offer::Tell | Offer::TakeOver | Offer::Replace => Some(f.get(SHEET)),
    };
    let copy = picked(s, COPY, &copy_choices()).to_string();
    let asked = kit_asked(f.get(CLUSTER), &copy, (f.get(COPY_USER), f.get(COPY_PASSWORD)), sheet);
    match asked {
        Ok(asked) => {
            s.setup.forms.set(KIT_ASKED, &asked.secret);
            submit_call(app, s, info, &asked.call);
        }
        Err(why) => refuse(s, &why),
    }
}

/// The save dialog with the sheet as a PDF. Only a file that was written lets the person go on.
fn save_kit(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    let Some(step) = &s.setup.kit else { return };
    let name = kit_sheet::file_name(&step.sheet);
    match kit_sheet::pdf(info, &step.sheet) {
        Ok(pdf) => save_as(app, &name, "application/pdf", pdf, |app, _info, answer| {
            if matches!(answer, CopyAnswer::Saved(_)) {
                if let Some(mut s) = app.downcast_mut::<AzCtl>() {
                    if let Some(step) = s.setup.kit.as_mut().filter(|step| step.kept == Kept::No) {
                        step.kept = Kept::Saved;
                    }
                }
            }
            crate::say_saved(app, &answer, "azctl-setup-kit-saved")
        }),
        Err(why) => refuse(s, &why),
    }
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "kit" => make_kit(app, s, info),
        "save" => save_kit(app, s, info),
        "paper" => {
            if let Some(step) = s.setup.kit.as_mut().filter(|step| step.kept == Kept::Saved) {
                step.kept = Kept::OnPaper;
            }
        }
        "forget" => s.setup.kit = None,
        "found" => {
            let sheet = match &s.setup.kit {
                Some(KitStep { sheet, kept: Kept::OnPaper }) => sheet.text().to_string(),
                Some(_) | None => return,
            };
            s.setup.forms.set(SHEET, &sheet);
            plan_call(app, s, info, &SetupCall::MapKeyInit { dry_run: true });
        }
        "make" => {
            // the database may know the root key already: then an empty field is right
            let typed = s.setup.forms.get(SHEET);
            let refusal = if typed.trim().is_empty() { None } else { sheet_refusal(typed) };
            match refusal {
                Some(why) => refuse(s, &why),
                None => plan_call(app, s, info, &SetupCall::MapKeyInit { dry_run: true }),
            }
        }
        "replace" => {
            let refusal = if sets_itself_up(s.env_or_dev()) { None } else { sheet_refusal(s.setup.forms.get(SHEET)) };
            match refusal {
                Some(why) => refuse(s, &why),
                None => plan_call(app, s, info, &SetupCall::MapKeyRotate { dry_run: true }),
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_mapkey_tests.rs"]
mod tests;
