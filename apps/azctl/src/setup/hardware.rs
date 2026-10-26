//! The hardware and releases screen: the hardware types (each kind of server, which decides the
//! system image it starts) with their registration in the control database; a new type's file
//! made from a server's capture; a new release prepared in the system's source folder (the
//! oldest version servers may go back to, the oldest that updates to it directly, the oldest
//! approver list they accept); and, once a GitHub token is stored on this computer (the owner's
//! choice), the button that has CI build the release's images.

use azul::{dialog::FileDialog, prelude::*};

use super::calls::{body, SetupBody, SetupCall};
use super::{
    browse, field, pick, picked, plan_call, refuse, screen_button, screen_primary, secret_field, status_doc,
    step_help, step_title, stored_badge, submit_call, Opens, SetupAct, SetupAction, SetupScreen, SetupStep,
    StepStatus,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::pages::{Fetch, Filters};
use crate::ui::{badge, card_help, facts_dom, form_row, note, quiet, table, text, vcol, Row, Tone};
use crate::AzCtl;
use azctl::api::ProfileView;

/// The screen's id.
pub const ID: &str = "hardware";

/// The slot of the hardware types.
pub const KEY: &str = "setup-profiles";

static ACTIONS: [SetupAction; 4] = [
    SetupAction {
        label: "setup profile-register",
        words: "azctl-setup-job-profile-register",
        secret: None,
        long: false,
    },
    SetupAction {
        label: "setup release-prepare",
        words: "azctl-setup-job-release-prepare",
        secret: None,
        long: false,
    },
    SetupAction {
        label: "setup ci-build",
        words: "azctl-setup-job-ci-build",
        secret: None,
        long: true,
    },
    SetupAction {
        label: "setup ci-token",
        words: "azctl-setup-job-ci-token",
        secret: Some("hardware.github-token"),
        long: false,
    },
];

/// The hardware types' fetch.
#[must_use]
pub fn profiles_fetch() -> Fetch {
    Fetch { key: KEY.to_string(), args: SetupCall::Profiles.args() }
}

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![profiles_fetch(), super::relkeys::keys_fetch()]
}

fn line_fetches(_f: &Filters) -> Vec<Fetch> {
    vec![profiles_fetch()]
}

/// The hardware screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: super::always, fetches, view, act, actions: &ACTIONS }
}

/// The checklist's line: done once a hardware type is registered.
#[must_use]
pub fn step() -> SetupStep {
    SetupStep {
        id: ID,
        title: step_title(ID),
        help: step_help(ID),
        required: true,
        opens: Opens::Screen(ID),
        fetches: line_fetches,
        status,
    }
}

/// The hardware types, when they were read.
#[must_use]
pub fn profiles(s: &AzCtl) -> Option<&[ProfileView]> {
    match body(s, KEY)? {
        SetupBody::Profiles(v) => Some(v),
        _ => None,
    }
}

/// A type's state in words (a key of the resources) and its tone.
#[must_use]
pub fn profile_state(p: &ProfileView) -> (&'static str, Tone) {
    match (p.registered, p.retired_at, p.differs, p.draft) {
        (false, _, _, _) => ("azctl-setup-hw-unregistered", Tone::Muted),
        (true, Some(_), _, _) => ("azctl-setup-hw-retired", Tone::Muted),
        (true, None, true, _) => ("azctl-setup-hw-differs", Tone::Bad),
        (true, None, false, true) => ("azctl-setup-hw-draft", Tone::Warn),
        (true, None, false, false) => ("azctl-setup-hw-confirmed", Tone::Ok),
    }
}

/// The types a server can be registered with: registered and not retired.
#[must_use]
pub fn usable(v: &[ProfileView]) -> Vec<&ProfileView> {
    v.iter().filter(|p| p.registered && p.retired_at.is_none()).collect()
}

fn status(s: &AzCtl) -> StepStatus {
    match profiles(s) {
        Some(v) if !usable(v).is_empty() => {
            StepStatus::done(t_args("azctl-setup-hw-done", &[("n", Arg::from(usable(v).len()))]))
        }
        Some(_) => StepStatus::to_do(t("azctl-setup-hw-todo")),
        None => StepStatus::unknown(""),
    }
}

/// Why a release's numbers cannot be prepared; none when they can.
#[must_use]
pub fn release_refusal(tag: &str, floor: &str, min_from: &str, approvers: &str) -> Option<String> {
    let missing = |what: &str| t_args("azctl-form-missing", &[("what", Arg::from(t(what)))]);
    if tag.trim().is_empty() {
        return Some(missing("azctl-setup-hw-tag"));
    }
    if floor.trim().is_empty() {
        return Some(missing("azctl-setup-hw-floor"));
    }
    if min_from.trim().is_empty() {
        return Some(missing("azctl-setup-hw-min-from"));
    }
    match approvers.trim().parse::<u64>() {
        Ok(n) if n >= 1 => None,
        _ => Some(t("azctl-setup-hw-approvers-number")),
    }
}

/// The hardware-type choices of the CI build: every type that is not a draft, then each one.
fn ci_choices(s: &AzCtl) -> Vec<(String, String)> {
    let mut v = vec![(String::new(), t("azctl-setup-hw-ci-all"))];
    if let Some(p) = profiles(s) {
        v.extend(usable(p).iter().map(|p| (p.slug.clone(), p.slug.clone())));
    }
    v
}

/// The oldest approver list a server of the new release accepts, to start from: the newest
/// list there is (a release never lets servers fall back below it), else the first.
fn approvers_min(s: &AzCtl) -> String {
    super::relkeys::keys(s)
        .and_then(|d| d.approvers.as_ref())
        .map_or(1, |l| l.seq.max(1))
        .to_string()
}

fn types_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if let Some(f) = s.slots.get(KEY).and_then(|slot| slot.error.as_ref()) {
        body.add_child(crate::ui::error_banner(s, app, "azctl-setup-hw-slot", "azctl-setup-hw-slot", f));
    }
    match profiles(s) {
        Some(v) if v.is_empty() => body.add_child(quiet(tr("azctl-setup-hw-none"))),
        Some(v) => {
            let rows = v
                .iter()
                .map(|p| {
                    let (word, tone) = profile_state(p);
                    let register = if p.registered {
                        text("")
                    } else {
                        screen_button(
                            "azctl-setup-hw-register",
                            &format!("setup-hw-register-{}", p.slug),
                            app,
                            SetupAct::with(ID, "register", p.slug.clone()),
                        )
                    };
                    Row {
                        label: format!("{} {word}", p.slug),
                        cells: vec![
                            text(p.slug.clone()),
                            text(format!("{} {}", p.arch, p.cpu_level)),
                            badge(tr(word), tone),
                            text(p.servers.len().to_string()),
                            register,
                        ],
                        pick: None,
                        picked: false,
                        values: Vec::new(),
                        menu: Vec::new(),
                    }
                })
                .collect();
            body.add_child(table(
                "setup-hw-types",
                &[
                    ("azctl-setup-hw-col-type", 34.0),
                    ("azctl-setup-hw-col-cpu", 16.0),
                    ("azctl-setup-col-state", 22.0),
                    ("azctl-setup-hw-col-servers", 12.0),
                    ("", 16.0),
                ],
                rows,
                app,
            ));
            if v.iter().any(|p| !p.registered) {
                body.add_child(form_row(vec![screen_button(
                    "azctl-setup-hw-register-all",
                    "setup-hw-register-all",
                    app,
                    SetupAct::new(ID, "register-all"),
                )]));
            }
        }
        None => body.add_child(crate::view::pending(s, KEY, "azctl-setup-hw-slot")),
    }
    col.add_child(card_help("azctl-setup-hw-types", "azctl-setup-hw-types-tip", Vec::new(), body));
}

fn capture_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(card_help(
        "azctl-setup-hw-capture",
        "azctl-setup-hw-capture-tip",
        Vec::new(),
        vcol(
            "min-width: 0px;",
            vec![
                quiet(tr("azctl-setup-hw-capture-text")),
                form_row(vec![
                    field(s, app, "hardware.capture", "azctl-setup-hw-capture-file", "", 300.0),
                    screen_button("azctl-setup-hw-browse", "setup-hw-browse", app, SetupAct::new(ID, "browse")),
                ]),
                form_row(vec![
                    field(s, app, "hardware.slug", "azctl-setup-hw-slug", "", 260.0),
                    screen_button("azctl-setup-hw-capture-go", "setup-hw-capture", app, SetupAct::new(ID, "capture")),
                ]),
            ],
        ),
    ));
}

fn release_card(col: &mut Dom, s: &AzCtl, app: &RefAny, source: bool) {
    let body = if source {
        let approvers = if s.setup.forms.get("hardware.approvers").is_empty() {
            approvers_min(s)
        } else {
            String::new()
        };
        vcol(
            "min-width: 0px;",
            vec![
                form_row(vec![
                    field(s, app, "hardware.tag", "azctl-setup-hw-tag", "v1.0.0", 140.0),
                    field(s, app, "hardware.floor", "azctl-setup-hw-floor", "v1.0.0", 140.0),
                    field(s, app, "hardware.min-from", "azctl-setup-hw-min-from", "v1.0.0", 140.0),
                    field(s, app, "hardware.approvers", "azctl-setup-hw-approvers", &approvers, 100.0),
                ]),
                form_row(vec![screen_primary(
                    "azctl-setup-hw-prepare",
                    "setup-hw-prepare",
                    app,
                    SetupAct::new(ID, "prepare"),
                )]),
            ],
        )
    } else {
        vcol("min-width: 0px;", vec![note(tr("azctl-setup-hw-no-source"), Tone::Muted)])
    };
    col.add_child(card_help("azctl-setup-hw-release", "azctl-setup-hw-release-tip", Vec::new(), body));
}

fn ci_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let Some(d) = status_doc(s) else { return };
    let mut body = vcol(
        "min-width: 0px;",
        vec![facts_dom(vec![
            ("azctl-setup-hw-github-token", stored_badge(d.ci.token)),
            ("azctl-setup-hw-repo", text(crate::ui::or_dash(d.ci.repo.as_deref()))),
        ])],
    );
    if d.ci.token {
        // the owner: the build button only once a token is stored
        let choices = ci_choices(s);
        body.add_child(form_row(vec![
            field(s, app, "hardware.ci-tag", "azctl-setup-hw-tag", "v1.0.0", 140.0),
            pick(s, app, "hardware.ci-profile", "azctl-setup-hw-ci-profile", &choices, 220.0),
            screen_primary("azctl-setup-hw-ci-build", "setup-hw-ci-build", app, SetupAct::new(ID, "ci-build")),
        ]));
    } else {
        body.add_child(quiet(tr("azctl-setup-hw-ci-needs-token")));
    }
    body.add_child(form_row(vec![
        secret_field(s, app, "hardware.github-token", "azctl-setup-hw-github-token", 260.0),
        screen_button("azctl-setup-hw-token-save", "setup-hw-token-save", app, SetupAct::new(ID, "token")),
    ]));
    let repo_hint = d.ci.repo.clone().unwrap_or_else(|| "owner/name".to_string());
    body.add_child(form_row(vec![
        field(s, app, "hardware.repo", "azctl-setup-hw-repo", &repo_hint, 260.0),
        screen_button("azctl-setup-hw-repo-save", "setup-hw-repo-save", app, SetupAct::new(ID, "repo")),
    ]));
    col.add_child(card_help("azctl-setup-hw-ci", "azctl-setup-hw-ci-tip", Vec::new(), body));
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    types_card(col, s, app);
    capture_card(col, s, app);
    let source = status_doc(s).is_some_and(|d| d.ci.source.is_some());
    release_card(col, s, app, source);
    ci_card(col, s, app);
}

/// Reads the capture file, makes the type's file from it through the library and offers it to
/// save: the new type becomes part of the system with the next version of its source.
fn capture(s: &mut AzCtl) {
    let path = s.setup.forms.get("hardware.capture").trim().to_string();
    let slug = s.setup.forms.get("hardware.slug").trim().to_string();
    if slug.is_empty() {
        let why = t_args("azctl-form-missing", &[("what", Arg::from(t("azctl-setup-hw-slug")))]);
        super::refuse(s, &why);
        return;
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => {
            super::refuse(s, &t("azctl-setup-hw-capture-unread"));
            return;
        }
    };
    match azctl::api::profile_from_capture(&text, &slug) {
        Ok(file) => {
            let saved = FileDialog::save_bytes(format!("{slug}.toml"), "text/plain", file.into_bytes());
            s.say(t(if saved { "azctl-setup-hw-capture-saved" } else { "azctl-setup-hw-capture-not-saved" }));
        }
        Err(why) => super::refuse(s, &why),
    }
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "register" => plan_call(
            app,
            s,
            info,
            &SetupCall::ProfileRegister { slugs: vec![a.arg.clone()], dry_run: true },
        ),
        "register-all" => plan_call(app, s, info, &SetupCall::ProfileRegister { slugs: Vec::new(), dry_run: true }),
        "browse" => browse(app, "hardware.capture"),
        "capture" => capture(s),
        "prepare" => {
            let f = &s.setup.forms;
            let approvers = if f.get("hardware.approvers").trim().is_empty() {
                approvers_min(s)
            } else {
                f.get("hardware.approvers").trim().to_string()
            };
            let (tag, floor, min_from) = (
                f.get("hardware.tag").trim().to_string(),
                f.get("hardware.floor").trim().to_string(),
                f.get("hardware.min-from").trim().to_string(),
            );
            if let Some(why) = release_refusal(&tag, &floor, &min_from, &approvers) {
                refuse(s, &why);
                return;
            }
            let approvers_min = approvers.parse().unwrap_or(1);
            plan_call(app, s, info, &SetupCall::ReleasePrepare { tag, floor, min_from, approvers_min, dry_run: true });
        }
        "ci-build" => {
            let tag = s.setup.forms.get("hardware.ci-tag").trim().to_string();
            if tag.is_empty() {
                let why = t_args("azctl-form-missing", &[("what", Arg::from(t("azctl-setup-hw-tag")))]);
                refuse(s, &why);
                return;
            }
            let choices = ci_choices(s);
            let profile = picked(s, "hardware.ci-profile", &choices).to_string();
            plan_call(app, s, info, &SetupCall::CiBuild { tag, profile, dry_run: true });
        }
        "token" => {
            if s.setup.forms.get("hardware.github-token").trim().is_empty() {
                let why = t_args("azctl-form-missing", &[("what", Arg::from(t("azctl-setup-hw-github-token")))]);
                refuse(s, &why);
                return;
            }
            submit_call(app, s, info, &SetupCall::CiToken);
        }
        "repo" => {
            let repo = s.setup.forms.get("hardware.repo").trim().to_string();
            if !azctl::api::repo_name_ok(&repo) {
                refuse(s, &t("azctl-setup-hw-repo-bad"));
                return;
            }
            submit_call(app, s, info, &SetupCall::ConfigSet { key: "ci.repo".to_string(), value: repo });
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_hardware_tests.rs"]
mod tests;
