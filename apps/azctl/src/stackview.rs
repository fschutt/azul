//! The Local stack card on the Local page, and what its buttons do. Its words and its decisions
//! are [`crate::stackcard`]'s; this module draws them and starts the commands.

use azul::prelude::*;

use azctl::api::{
    Component, LocalStack, PartState, PartStatus, StackRequest, StackState, StackStatus,
    TestProfile,
};

use crate::{
    forms::Field,
    l10n::{t, t_args, Arg},
    local::StartChoice,
    look,
    model::Body,
    pages::Page,
    stackcard::{self, StackAct},
    ui::{self, badge, div, field, form_row, hrow, para, quiet, text, unable, vcol, Tone},
    Act, AzCtl,
};

/// The stack's latest status.
fn status(s: &AzCtl) -> Option<&StackStatus> {
    match s.doc(stackcard::STATUS_KEY).map(|d| &d.body) {
        Some(Body::StackStatus(st)) => Some(st),
        _ => None,
    }
}

/// The start the card asks for now: the page's shape and the checkboxes.
fn current_request(s: &AzCtl) -> Result<StackRequest, String> {
    let f = &s.forms;
    stackcard::request(
        &s.local_cfg,
        &s.stack.chosen,
        StartChoice::of_index(f.local_preset),
        f.local_vms,
        f.get(Field::LocalNodes),
        f.get(Field::LocalLayout),
    )
}

/// The plan the running stack started with (none: nothing runs).
fn running_plan(st: Option<&StackStatus>) -> Option<&LocalStack> {
    st.filter(|x| x.state != StackState::Stopped)
        .and_then(|x| x.plan.as_ref())
}

fn state_tone(s: StackState) -> Tone {
    match s {
        StackState::Running => Tone::Ok,
        StackState::Starting | StackState::Degraded => Tone::Warn,
        StackState::Failed => Tone::Bad,
        StackState::Stopped => Tone::Muted,
    }
}

fn part_tone(s: PartState) -> Tone {
    match s {
        PartState::Running => Tone::Ok,
        PartState::Starting => Tone::Warn,
        PartState::Failed => Tone::Bad,
        PartState::Stopped | PartState::Off => Tone::Muted,
    }
}

/// A button that acts, or says why it cannot.
fn act_or(
    label: &str,
    id: &str,
    app: &RefAny,
    act: StackAct,
    blocked: Option<String>,
    main: bool,
) -> Dom {
    match blocked {
        Some(why) => unable(label, &why, id),
        None if main => ui::primary(label, id, app, Act::Stack(act)),
        None => ui::button(label, id, app, Act::Stack(act)),
    }
}

/// The Local stack card: the stack's state, the parts to start (checkboxes), Start all, Stop,
/// Wipe (after the typed word), "Check it works", AzDrive as test profile A or B, then each
/// part's state, address, log and restart, and the last check in plain words.
pub fn card(s: &AzCtl, app: &RefAny) -> Dom {
    let st = status(s);
    let state = st.map_or(StackState::Stopped, |x| x.state);
    let running = running_plan(st);
    let request = current_request(s);
    let plan = request.as_ref().ok().map(|r| s.stack.plan(&s.local_cfg, r));
    let mut body = vcol("min-width: 0px;", Vec::new()).with_id(crate::ids::id("stack-card"));

    body.add_child(hrow(
        "gap: 8px; padding-bottom: 6px;",
        vec![
            badge(stackcard::stack_state_words(state), state_tone(state)),
            text(t_args(
                "azctl-stack-state-line",
                &[("state", Arg::from(stackcard::stack_state_words(state)))],
            )),
        ],
    ));
    if let Some(f) = st.and_then(|x| x.failure.as_deref()) {
        body.add_child(ui::note(
            t_args("azctl-stack-last-start-failed", &[("why", Arg::from(f))]),
            Tone::Bad,
        ));
    }

    // the parts to start: Local testing's choice until the person changes one
    body.add_child(para(t("azctl-stack-parts"), look::FIELD_LABEL));
    let mut boxes = Vec::new();
    for c in Component::ALL {
        let name = stackcard::part_name(c);
        let id = format!("stack-part-{}", c.key());
        let left_out = plan
            .as_ref()
            .and_then(|p| p.as_ref().ok())
            .and_then(|p| p.part(c))
            .filter(|p| !p.on)
            .and_then(|p| p.why_not.clone());
        let dom = if stackcard::is_fixed(c) {
            unable(&name, &t("azctl-stack-part-always"), &id)
        } else if let Some(why) = left_out {
            // this computer cannot run it: the reason says what to set up first
            unable(&name, &why, &id)
        } else {
            let on = stackcard::checked(&s.local_cfg, &s.stack.chosen, running, c);
            ui::choice(&name, on, &id, app, Act::Stack(StackAct::Toggle(c)))
        };
        boxes.push(ui::tip_words(dom, stackcard::part_tip(c)));
    }
    body.add_child(hrow("gap: 6px; flex-wrap: wrap;", boxes));
    body.add_child(quiet(t("azctl-stack-parts-note")));

    // the buttons
    // without QEMU the servers run as processes only
    let vm_why = request
        .as_ref()
        .ok()
        .filter(|r| r.vms)
        .and_then(|_| azctl::api::vms_unavailable(&s.local_cfg));
    let problems = match (&request, &plan) {
        (Err(why), _) => Some(why.clone()),
        (Ok(_), Some(Err(why))) => Some(why.clone()),
        _ => None,
    }
    .or(vm_why);
    body.add_child(form_row(vec![
        act_or(
            "azctl-stack-start",
            "stack-start",
            app,
            StackAct::Start,
            stackcard::start_blocked(state, problems.as_deref()),
            true,
        ),
        act_or(
            "azctl-stack-stop",
            "stack-stop",
            app,
            StackAct::Stop,
            stackcard::stop_blocked(state),
            false,
        ),
        act_or(
            "azctl-stack-wipe",
            "stack-wipe",
            app,
            StackAct::WipeAsk,
            None,
            false,
        ),
        act_or(
            "azctl-stack-check",
            "stack-check",
            app,
            StackAct::Check,
            stackcard::check_blocked(state),
            false,
        ),
        act_or(
            "azctl-stack-open-a",
            "stack-open-a",
            app,
            StackAct::OpenAzdrive(TestProfile::A),
            stackcard::open_blocked(state),
            false,
        ),
        act_or(
            "azctl-stack-open-b",
            "stack-open-b",
            app,
            StackAct::OpenAzdrive(TestProfile::B),
            stackcard::open_blocked(state),
            false,
        ),
    ]));
    if let Some(why) = &problems {
        body.add_child(ui::note(
            t_args(
                "azctl-stack-cannot-start",
                &[("why", Arg::from(why.as_str()))],
            ),
            Tone::Warn,
        ));
    }
    body.add_child(quiet(t("azctl-stack-profiles-note")));

    // Wipe: the typed word first
    if s.stack.wiping {
        let dir = st.map(|x| x.state_dir.clone()).unwrap_or_default();
        let mut ask = vcol("min-width: 0px; gap: 4px;", Vec::new());
        ask.add_child(ui::note(
            t_args(
                "azctl-stack-wipe-ask",
                &[
                    ("word", Arg::from(stackcard::wipe_word())),
                    ("dir", Arg::from(dir)),
                ],
            ),
            Tone::Bad,
        ));
        // the field says nothing back while it is typed in: Wipe checks the word when pressed
        ask.add_child(form_row(vec![
            field(
                "azctl-stack-wipe-type",
                Field::StackWipeWord,
                s,
                app,
                "stack-wipe-word",
                "",
                160.0,
            ),
            ui::button(
                "azctl-stack-wipe-confirm",
                "stack-wipe-confirm",
                app,
                Act::Stack(StackAct::WipeConfirm),
            ),
            ui::button(
                "azctl-stack-wipe-cancel",
                "stack-wipe-cancel",
                app,
                Act::Stack(StackAct::WipeCancel),
            ),
        ]));
        body.add_child(ask);
    }

    // each part: its state, address, log and restart
    if let Some(st) = st.filter(|x| x.state != StackState::Stopped) {
        body.add_child(para(t("azctl-stack-running-parts"), look::FIELD_LABEL));
        for p in st.parts.iter().filter(|p| p.state != PartState::Off) {
            body.add_child(part_row(s, app, p, state));
        }
    }

    // the last check, in plain words
    if let Some(c) = st.and_then(|x| x.check.as_ref()) {
        let (ok, words) = stackcard::check_words(c);
        body.add_child(ui::note(words, if ok { Tone::Ok } else { Tone::Bad }));
    }
    ui::card_help("azctl-stack-card", "azctl-stack-card-tip", Vec::new(), body)
}

/// A part's row: its name, state, address, Open log and Restart, and its log's last lines while
/// they show.
fn part_row(s: &AzCtl, app: &RefAny, p: &PartStatus, state: StackState) -> Dom {
    let c = p.component;
    let mut row = vec![
        div(&format!("{} width: 200px;", look::CELL)).with_child(text(stackcard::part_name(c))),
        badge(stackcard::part_state_words(p.state), part_tone(p.state)),
        div(&format!("{} flex-grow: 1;", look::CELL))
            .with_child(text(p.address.clone().unwrap_or_default())),
    ];
    if !p.logs.is_empty() {
        let label = if s.stack.log == Some(c) {
            "azctl-stack-log-hide"
        } else {
            "azctl-stack-log"
        };
        row.push(ui::button(
            label,
            &format!("stack-log-{}", c.key()),
            app,
            Act::Stack(StackAct::Log(c)),
        ));
    }
    let restartable = state != StackState::Stopped && p.state != PartState::Off;
    if restartable {
        row.push(ui::button_with_tip(
            "azctl-stack-restart",
            &format!("stack-restart-{}", c.key()),
            app,
            Act::Stack(StackAct::Restart(c)),
            t_args(
                "azctl-stack-restart-part-tip",
                &[("part", Arg::from(stackcard::part_name(c)))],
            ),
        ));
    }
    let mut col = vcol("min-width: 0px;", vec![hrow("gap: 8px;", row)]);
    if let Some(d) = &p.detail {
        col.add_child(quiet(d.clone()));
    }
    if s.stack.log == Some(c) {
        for path in &p.logs {
            let lines = stackcard::tail(std::path::Path::new(path), stackcard::LOG_LINES);
            col.add_child(quiet(path.clone()));
            let shown = if lines.is_empty() {
                t("azctl-stack-log-empty")
            } else {
                lines.join("\n")
            };
            col.add_child(para(shown, look::MONO));
        }
    }
    col
}

/// What a button of the card does.
pub fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: StackAct) {
    match a {
        StackAct::Toggle(c) => {
            if !stackcard::is_fixed(c) {
                let running = running_plan(status(s)).cloned();
                let now = stackcard::checked(&s.local_cfg, &s.stack.chosen, running.as_ref(), c);
                s.stack.chosen.insert(c, !now);
            }
        }
        StackAct::Start => match current_request(s)
            .and_then(
                |r| match azctl::api::vms_unavailable(&s.local_cfg).filter(|_| r.vms) {
                    Some(why) => Err(why),
                    None => Ok(r),
                },
            )
            .and_then(|r| s.stack.plan(&s.local_cfg, &r).map(|_| r))
        {
            Ok(r) => crate::submit(
                app,
                s,
                info,
                stackcard::start_args(&r),
                "dev stack up",
                true,
            ),
            Err(why) => crate::form_error(s, Page::Local, &why),
        },
        StackAct::Stop => {
            crate::submit(app, s, info, stackcard::stop_args(), "dev stack down", true)
        }
        StackAct::WipeAsk => {
            s.stack.wiping = true;
            s.forms.clear(Field::StackWipeWord);
        }
        StackAct::WipeCancel => {
            s.stack.wiping = false;
            s.forms.clear(Field::StackWipeWord);
        }
        StackAct::WipeConfirm => {
            if stackcard::wipe_ready(s.forms.get(Field::StackWipeWord)) {
                s.stack.wiping = false;
                s.forms.clear(Field::StackWipeWord);
                crate::submit(app, s, info, stackcard::wipe_args(), "dev stack wipe", true);
            } else {
                let why = t_args(
                    "azctl-stack-wipe-type-first",
                    &[("word", Arg::from(stackcard::wipe_word()))],
                );
                crate::form_error(s, Page::Local, &why);
            }
        }
        StackAct::Restart(c) => {
            crate::submit(
                app,
                s,
                info,
                stackcard::restart_args(c),
                "dev stack restart",
                true,
            );
        }
        StackAct::Log(c) => {
            s.stack.log = if s.stack.log == Some(c) {
                None
            } else {
                Some(c)
            };
        }
        StackAct::Check => crate::submit(
            app,
            s,
            info,
            stackcard::check_args(),
            "dev stack check",
            true,
        ),
        StackAct::OpenAzdrive(p) => {
            crate::submit(
                app,
                s,
                info,
                stackcard::open_args(p),
                "dev stack open-azdrive",
                false,
            );
        }
    }
}

/// The stack's status on every poll while the Local page shows (not while a look runs already).
pub fn poll(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    if s.page != Page::Local || s.env.is_none() {
        return;
    }
    let f = crate::pages::Fetch::new(stackcard::STATUS_KEY, &stackcard::STATUS);
    crate::fetch(app, s, info, f, Page::Local, false);
}
