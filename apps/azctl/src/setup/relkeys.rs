//! The release keys and approvers screen. System images are signed on this computer before the
//! servers install them, and paired phones approve each release. The screen shows the keys
//! (the development key sealed with a passphrase until AzCtl carries the Developer ID, then the
//! production key behind Touch ID), makes the development key with its backup shares (B sealed
//! onto removable media, C a text to print), and lists the approvers the servers accept. It says
//! plainly how signing asks: once, then the signing keys stay unlocked for five minutes.
//!
//! A phone is paired here in person: the screen shows a QR code, the phone scans it, and both
//! show six digits the owner compares. A paired phone approves nothing until it joins the
//! approver list; a change of the list is signed by this computer's release key and confirmed
//! on a current approver's phone (else it waits for the offline machine's next key), and while
//! the phone is asked the screen says so with the time left.

use azul::{dialog::FileDialog, option::OptionString, prelude::*};

use super::calls::{body, PairStep, SetupBody, SetupCall};
use super::{
    pairing, plan_call, refuse, screen_button, screen_primary, secret_field, step_help, step_title, Opens,
    SetupAct, SetupAction, SetupScreen, SetupStep, StepStatus,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::pages::{Fetch, Filters};
use crate::ui::{
    badge, card_help, div, facts_words, form_row, hrow, note, para, quiet, spacer, table, text, vcol, Row, Tone,
};
use crate::AzCtl;
use azctl::api::{ApproverOp, ApproversDoc, PairStart, ReleaseKeysDoc};

/// The screen's id.
pub const ID: &str = "release-keys";

/// The slot of the release keys and approvers.
pub const KEY: &str = "setup-release-keys";

/// The slot of the approver list with the phones paired here.
pub const APPROVERS_KEY: &str = "setup-approvers";

/// The slot of a pairing's start (its code).
pub const PAIR_KEY: &str = "setup-pair";

/// The slot of a pairing's digits and its end.
pub const PAIR_CODE_KEY: &str = "setup-pair-code";

/// The change of the approver list.
pub const APPROVER_CHANGE: &str = "setup approver-change";

/// The field the two passphrases go to the run in, as one object.
const PASSES: &str = "release.passes";

/// The development key's passphrase for a change of the approver list.
const APPROVER_PASS: &str = "release.approver-pass";

/// The name the phone shows for this computer.
const PAIR_NAME: &str = "release.pair-name";

/// The paired phone that takes a lost approver's place.
const REPLACE_WITH: &str = "release.replace-with";

/// How long a phone is asked: the library's request lives this long (ARCH27 K1 PATTERN: it was
/// restated here).
const ASK_SECS: i64 = azctl::api::APPROVAL_TTL_SECS.to_i64();

static ACTIONS: [SetupAction; 2] = [
    SetupAction {
        label: "setup release-key-new",
        words: "azctl-setup-job-release-key-new",
        secret: Some(PASSES),
        long: false,
    },
    SetupAction {
        label: APPROVER_CHANGE,
        words: "azctl-setup-job-approver-change",
        secret: Some(APPROVER_PASS),
        long: true,
    },
];

/// The file names of the shares in the folders picked.
pub const SHARE_B_FILE: &str = "azlin-release-share-b.sealed";
pub const SHARE_C_FILE: &str = "azlin-release-share-c.txt";

/// The release keys' fetch.
#[must_use]
pub fn keys_fetch() -> Fetch {
    Fetch { key: KEY.to_string(), args: SetupCall::ReleaseKeys.args() }
}

/// The approver list's fetch, with the phones paired here.
#[must_use]
pub fn approvers_fetch() -> Fetch {
    Fetch { key: APPROVERS_KEY.to_string(), args: SetupCall::Approvers.args() }
}

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![keys_fetch(), approvers_fetch()]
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

/// The approver list with the phones paired here, when it was read.
#[must_use]
pub fn approvers(s: &AzCtl) -> Option<&ApproversDoc> {
    match body(s, APPROVERS_KEY)? {
        SetupBody::Approvers(d) => Some(d),
        _ => None,
    }
}

fn pair_step<'a>(s: &'a AzCtl, key: &str) -> Option<&'a PairStep> {
    match body(s, key)? {
        SetupBody::Pair(p) => Some(p),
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
        // K5: lists that could not be read are no "no list yet": unknown, with why
        None => match &d.problem {
            Some(why) => StepStatus::unknown(t_args(
                "azctl-setup-relkey-approvers-unread",
                &[("why", Arg::from(why.as_str()))],
            )),
            None => StepStatus::to_do(t("azctl-setup-relkey-no-approvers")),
        },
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

/// `secs` as minutes and seconds (`1:58`); none below zero.
#[must_use]
pub fn left(secs: i64) -> String {
    let s = secs.max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// The six digits in two groups of three, as a person compares them.
#[must_use]
pub fn spaced(code: &str) -> String {
    match (code.get(..3), code.get(3..)) {
        (Some(a), Some(b)) if code.len() == 6 => format!("{a} {b}"),
        _ => code.to_string(),
    }
}

/// Whether a change can be confirmed on a phone: a current approver that is paired here stays
/// in the list (`leaving`: the one the change removes).
#[must_use]
pub fn phone_can_confirm(d: &ApproversDoc, leaving: Option<&str>) -> bool {
    d.current
        .as_ref()
        .is_some_and(|l| l.approvers.iter().any(|a| a.paired && Some(a.device_id.as_str()) != leaving))
}

/// The paired phones that are not approvers yet, as a pick's choices (device id, name).
#[must_use]
pub fn not_listed(d: &ApproversDoc) -> Vec<(String, String)> {
    d.paired.iter().filter(|p| !p.in_list).map(|p| (p.device_id.clone(), p.name.clone())).collect()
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

/// The QR code of a pairing, module by module on a white ground (with the quiet zone a reader
/// needs); runs of one colour in a row are one box.
fn qr_dom(p: &PairStart) -> Dom {
    const MODULE: usize = 4;
    let w = p.qr_width;
    let mut code = div(&format!(
        "display: flex; flex-direction: column; background: #ffffff; padding: {}px; align-self: flex-start;",
        4 * MODULE
    ));
    let dark = |x: usize, y: usize| p.qr_dark.get(y * w + x).copied().unwrap_or(false);
    for y in 0..w {
        let mut row = div("display: flex; flex-direction: row;");
        let mut x = 0;
        while x < w {
            let d = dark(x, y);
            let mut n = 1;
            while x + n < w && dark(x + n, y) == d {
                n += 1;
            }
            row.add_child(div(&format!(
                "width: {}px; height: {MODULE}px; background: {};",
                n * MODULE,
                if d { "#000000" } else { "#ffffff" }
            )));
            x += n;
        }
        code.add_child(row);
    }
    code
}

fn pair_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let running = pairing::running();
    let mut body = vcol("min-width: 0px;", Vec::new());
    for key in [PAIR_KEY, PAIR_CODE_KEY] {
        if let Some(f) = s.slots.get(key).and_then(|slot| slot.error.as_ref()) {
            if !running {
                body.add_child(crate::ui::error_banner(s, app, "azctl-setup-pair-slot", "azctl-setup-pair-slot", f));
            }
        }
    }
    match (pair_step(s, PAIR_CODE_KEY), pair_step(s, PAIR_KEY)) {
        (Some(PairStep::Paired(v)), _) if !running => {
            body.add_child(note(t_args("azctl-setup-pair-done", &[("name", Arg::from(v.name.clone()))]), Tone::Ok));
            body.add_child(form_row(vec![screen_button(
                "azctl-setup-pair-again",
                "setup-pair-again",
                app,
                SetupAct::new(ID, "pair-reset"),
            )]));
        }
        (Some(PairStep::Code(c)), _) if running => {
            body.add_child(quiet(tr("azctl-setup-pair-check")));
            body.add_child(para(spaced(&c.code), "font-size: 32px; font-weight: bold; letter-spacing: 4px; margin: 8px 0px;"));
            body.add_child(quiet(t_args(
                "azctl-setup-pair-phone",
                &[("name", Arg::from(c.phone_name.clone())), ("platform", Arg::from(c.platform.clone()))],
            )));
            body.add_child(form_row(vec![
                screen_primary("azctl-setup-pair-same", "setup-pair-same", app, SetupAct::new(ID, "pair-same")),
                screen_button("azctl-setup-pair-differ", "setup-pair-differ", app, SetupAct::new(ID, "pair-differ")),
            ]));
        }
        (_, Some(PairStep::Started(p))) if running => {
            body.add_child(quiet(tr("azctl-setup-pair-scan")));
            body.add_child(qr_dom(p));
            let secs = p.expires - crate::format::now();
            body.add_child(quiet(t_args("azctl-setup-pair-left", &[("left", Arg::from(left(secs)))])));
            body.add_child(note(t_args("azctl-setup-pair-shows", &[("name", Arg::from(p.name.clone()))]), Tone::Muted));
            body.add_child(form_row(vec![screen_button(
                "azctl-setup-pair-cancel",
                "setup-pair-cancel",
                app,
                SetupAct::new(ID, "pair-cancel"),
            )]));
        }
        _ => {
            body.add_child(quiet(tr("azctl-setup-pair-text")));
            body.add_child(form_row(vec![
                super::field(s, app, PAIR_NAME, "azctl-setup-pair-name", azctl::api::PairOptions::default().name.as_str(), 260.0),
                screen_primary("azctl-setup-pair-go", "setup-pair-go", app, SetupAct::new(ID, "pair")),
            ]));
        }
    }
    col.add_child(card_help("azctl-setup-pair", "azctl-setup-pair-tip", Vec::new(), body));
}

/// The run of an approver change that asks a phone, while it runs.
fn asking(s: &AzCtl) -> Option<&crate::Job> {
    s.jobs.iter().find(|j| match &j.purpose {
        crate::Purpose::Run(r) => {
            r.args.iter().any(|a| a == "approver-change") && r.args.iter().any(|a| a == "--ask-phone")
        }
        _ => false,
    })
}

fn waiting_card(col: &mut Dom, s: &AzCtl) {
    let Some(job) = asking(s) else { return };
    let names: Vec<String> = approvers(s)
        .and_then(|d| d.current.as_ref())
        .map(|l| l.approvers.iter().filter(|a| a.paired).map(|a| a.name.clone()).collect())
        .unwrap_or_default();
    let elapsed = i64::try_from(job.started.elapsed().as_secs()).unwrap_or(i64::MAX);
    let secs = ASK_SECS - elapsed;
    let connected = job.progress.lines().iter().any(|l| l.contains("Phone connected"));
    let mut body = vcol(
        "min-width: 0px;",
        vec![quiet(t_args(
            "azctl-setup-wait-text",
            &[("names", Arg::from(names.join(", "))), ("left", Arg::from(left(secs)))],
        ))],
    );
    body.add_child(if secs <= 0 {
        note(tr("azctl-setup-wait-over"), Tone::Warn)
    } else if connected {
        note(tr("azctl-setup-wait-connected"), Tone::Ok)
    } else {
        note(tr("azctl-setup-wait-not-yet"), Tone::Muted)
    });
    col.add_child(card_help("azctl-setup-wait", "azctl-setup-wait-tip", Vec::new(), body));
}

/// Whether the screen shows a time that runs down (a pairing's code, a phone being asked): the
/// window draws it again on its poll.
#[must_use]
pub fn ticking(s: &AzCtl) -> bool {
    s.page == crate::pages::Page::Setup && (pairing::running() || asking(s).is_some())
}

fn approver_rows(d: &ApproversDoc) -> Vec<Row> {
    d.current
        .as_ref()
        .map(|l| {
            l.approvers
                .iter()
                .map(|a| {
                    Row::texts(vec![
                        a.name.clone(),
                        a.device_id.clone(),
                        crate::format::utc_date(a.added),
                        if a.paired { t("azctl-setup-approvers-paired-here") } else { String::new() },
                    ])
                })
                .collect()
        })
        .unwrap_or_default()
}

fn approvers_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if let Some(f) = s.slots.get(APPROVERS_KEY).and_then(|slot| slot.error.as_ref()) {
        body.add_child(crate::ui::error_banner(s, app, "azctl-setup-approvers-slot", "azctl-setup-approvers-slot", f));
    }
    let Some(d) = approvers(s) else {
        // the approvers' own read is not there yet: the list the release keys' read saw
        if let Some(l) = keys(s).and_then(|k| k.approvers.as_ref()) {
            body.add_child(if l.valid {
                badge(t_args("azctl-setup-relkey-list-valid", &[("seq", Arg::from(l.seq))]), Tone::Ok)
            } else {
                badge(t_args("azctl-setup-relkey-list-invalid", &[("seq", Arg::from(l.seq))]), Tone::Bad)
            });
        }
        body.add_child(crate::view::pending(s, APPROVERS_KEY, "azctl-setup-approvers-slot"));
        col.add_child(card_help("azctl-setup-relkey-approvers", "azctl-setup-relkey-approvers-tip", Vec::new(), body));
        return;
    };
    if let Some(why) = &d.problem {
        body.add_child(note(crate::model::without_commands(why), Tone::Bad));
    }
    match &d.current {
        None => body.add_child(quiet(tr("azctl-setup-relkey-no-approvers"))),
        Some(l) => {
            body.add_child(badge(t_args("azctl-setup-relkey-list-valid", &[("seq", Arg::from(l.seq))]), Tone::Ok));
            body.add_child(table(
                "setup-approvers",
                &[
                    ("azctl-setup-relkey-col-name", 28.0),
                    ("azctl-setup-relkey-col-device", 36.0),
                    ("azctl-setup-relkey-col-added", 18.0),
                    ("azctl-setup-approvers-col-paired", 18.0),
                ],
                approver_rows(d),
                app,
            ));
        }
    }
    // the key the change is signed with, as azctl decides it (`approvers::change_action`)
    let dev = keys(s).is_some_and(|k| k.dev_build);
    if dev {
        body.add_child(form_row(vec![secret_field(s, app, APPROVER_PASS, "azctl-setup-approvers-pass", 260.0)]));
    }
    // each approver: removed, or replaced by a paired phone that is not one yet
    let newcomers = not_listed(d);
    if let Some(l) = &d.current {
        for a in &l.approvers {
            let mut row = vec![text(a.name.clone()), spacer()];
            row.push(screen_button(
                "azctl-setup-approvers-remove",
                &format!("setup-approvers-remove-{}", a.device_id),
                app,
                SetupAct::with(ID, "approver-remove", a.device_id.clone()),
            ));
            if !newcomers.is_empty() {
                row.push(screen_button(
                    "azctl-setup-approvers-replace",
                    &format!("setup-approvers-replace-{}", a.device_id),
                    app,
                    SetupAct::with(ID, "approver-replace", a.device_id.clone()),
                ));
            }
            body.add_child(hrow("gap: 8px; margin-top: 4px;", row));
        }
    }
    if newcomers.is_empty() {
        if d.paired.is_empty() {
            body.add_child(quiet(tr("azctl-setup-approvers-none-paired")));
        }
    } else {
        body.add_child(quiet(tr("azctl-setup-approvers-not-listed")));
        body.add_child(form_row(vec![
            super::pick(s, app, REPLACE_WITH, "azctl-setup-approvers-pick", &newcomers, 260.0),
            screen_primary("azctl-setup-approvers-add", "setup-approvers-add", app, SetupAct::new(ID, "approver-add")),
        ]));
    }
    body.add_child(note(
        tr(if phone_can_confirm(d, None) {
            "azctl-setup-approvers-asks-phone"
        } else {
            "azctl-setup-approvers-asks-offline"
        }),
        Tone::Muted,
    ));
    body.add_child(quiet(t_args(
        "azctl-setup-approvers-this",
        &[("name", Arg::from(d.this_name.clone())), ("id", Arg::from(d.this_computer.clone()))],
    )));
    col.add_child(card_help("azctl-setup-relkey-approvers", "azctl-setup-relkey-approvers-tip", Vec::new(), body));
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    if let Some(f) = s.slots.get(KEY).and_then(|slot| slot.error.as_ref()) {
        col.add_child(crate::ui::error_banner(s, app, "azctl-setup-relkey-slot", "azctl-setup-relkey-slot", f));
    }
    let Some(d) = keys(s) else {
        col.add_child(crate::view::pending(s, KEY, "azctl-setup-relkey-slot"));
        return;
    };
    keys_card(col, app, d);
    new_key_card(col, s, app, d);
    waiting_card(col, s);
    pair_card(col, s, app);
    approvers_card(col, s, app);
}

/// The app and the field a folder dialog fills.
struct FolderRef {
    app: RefAny,
    key: String,
}

/// The dialog's answer: the folder picked goes into the field.
extern "C" fn on_folder(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some((mut app, key)) = data.downcast_ref::<FolderRef>().map(|r| (r.app.clone(), r.key.clone())) else {
        return Update::DoNothing;
    };
    let path = match azul_appkit::picked::path(result).or_say(|why| azul_appkit::picked::tell::<AzCtl>(&mut app, |s| s.say(why))) {
        Ok(path) => path,
        Err(update) => return update,
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.setup.forms.set(&key, &path.display().to_string());
    }
    Update::RefreshDom
}

/// A pairing's call answered (`key` its slot): a start goes on to wait for the phone, an end
/// reads the approver list again.
pub fn answered(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, key: &str) {
    let (started, paired) = match pair_step(s, key) {
        Some(PairStep::Started(_)) => (key == PAIR_KEY, false),
        Some(PairStep::Paired(_)) => (false, key == PAIR_CODE_KEY),
        _ => (false, false),
    };
    if started && pairing::running() {
        let f = Fetch { key: PAIR_CODE_KEY.to_string(), args: SetupCall::PairWait.args() };
        super::fetch(app, s, info, f);
    }
    if paired {
        super::fetch(app, s, info, approvers_fetch());
    }
}

/// Plans the approver change `op`: a phone confirms it when a paired approver stays in the list.
fn plan_change(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, op: ApproverOp, leaving: Option<&str>) {
    // the key the change is signed with, as azctl decides it (`approvers::change_action`)
    let dev = keys(s).is_some_and(|k| k.dev_build);
    if dev && s.setup.forms.get(APPROVER_PASS).trim().is_empty() {
        refuse(s, &t("azctl-setup-approvers-pass-needed"));
        return;
    }
    let ask_phone = approvers(s).is_some_and(|d| phone_can_confirm(d, leaving));
    plan_call(app, s, info, &SetupCall::ApproverChange { op, ask_phone, dry_run: true });
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "again" => {
            super::fetch(app, s, info, keys_fetch());
            super::fetch(app, s, info, approvers_fetch());
        }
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
        "pair" => {
            let typed = s.setup.forms.get(PAIR_NAME).trim().to_string();
            let name = if typed.is_empty() { azctl::api::PairOptions::default().name } else { typed };
            s.slots.remove(PAIR_KEY);
            s.slots.remove(PAIR_CODE_KEY);
            let f = Fetch { key: PAIR_KEY.to_string(), args: SetupCall::PairStart { name }.args() };
            super::fetch(app, s, info, f);
        }
        "pair-same" | "pair-differ" => {
            let same = a.action == "pair-same";
            let f = Fetch { key: PAIR_CODE_KEY.to_string(), args: SetupCall::PairConfirm { same }.args() };
            super::fetch(app, s, info, f);
        }
        "pair-cancel" | "pair-reset" => {
            pairing::cancel();
            s.slots.remove(PAIR_KEY);
            s.slots.remove(PAIR_CODE_KEY);
        }
        "approver-add" => {
            let choices = approvers(s).map(not_listed).unwrap_or_default();
            let device = super::picked(s, REPLACE_WITH, &choices).to_string();
            if device.is_empty() {
                refuse(s, &t("azctl-setup-approvers-replace-needed"));
                return;
            }
            plan_change(app, s, info, ApproverOp::Add { device }, None);
        }
        "approver-remove" => {
            let device = a.arg.clone();
            plan_change(app, s, info, ApproverOp::Remove { device: device.clone() }, Some(&device));
        }
        "approver-replace" => {
            let choices = approvers(s).map(not_listed).unwrap_or_default();
            let add = super::picked(s, REPLACE_WITH, &choices).to_string();
            if add.is_empty() {
                refuse(s, &t("azctl-setup-approvers-replace-needed"));
                return;
            }
            let remove = a.arg.clone();
            plan_change(app, s, info, ApproverOp::Replace { remove: remove.clone(), add }, Some(&remove));
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_relkeys_tests.rs"]
mod tests;
