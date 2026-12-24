//! The screens in front of the ERP: the first-run set-up (company, language, the administrator's
//! name, email and password twice), the login (email and password), the wait while the database
//! opens and the page that says it could not be opened. Each screen is one centred card; the
//! password fields show bullets and refuse copy and cut (`TextInputKind::Password`).
//!
//! What is typed goes into the drafts of [`crate::access::Access`] as it is typed (no rebuild of the
//! window: the field shows it). Enter in a field or the button runs the job ([`super::jobs`]); a
//! sentence under the fields says what was wrong, one sentence for every wrong sign-in.
//!
//! Every id is in `ids.rs` (`__azerp_setup-*`, `__azerp_login-*`).

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType,
        TextInputOnVirtualKeyDownCallbackType, TimerCallbackInfo, TimerCallbackReturn,
    },
    dom::VirtualKeyCode,
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::StringVec,
    widgets::{
        Button, ButtonType, DropDown, OnTextInputReturn, TextInput, TextInputKind, TextInputState, TextInputValid,
    },
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    shell,
};
use azul_erp_core::limits;

use super::{jobs, states, text, with_erp, Erp, PROBLEM_INK, QUIET_FLORA};
use crate::{
    access::{Gate, Problem},
    auth::{LoginProblem, SetUpProblem},
    ids,
};

/// The most characters a draft of a name or an email holds: more is cut. (The set-up cuts a name to
/// its own cap, with a line on stdout; the draft only keeps the memory bounded.)
const DRAFT_CHARS: usize = 1_024;

/// The sentence for what went wrong, in the language of the window.
#[must_use]
pub(crate) fn problem_text(problem: &Problem) -> String {
    match problem {
        Problem::SetUp(problem) => match problem {
            SetUpProblem::Empty => t("azerp-setup-problem-empty"),
            SetUpProblem::Email => t("azerp-setup-problem-email"),
            SetUpProblem::Short(min) => t_args("azerp-setup-problem-short", &[("min", Arg::from(*min))]),
            SetUpProblem::Long(max) => t_args("azerp-setup-problem-long", &[("max", Arg::from(*max))]),
            SetUpProblem::Same => t("azerp-setup-problem-same"),
            SetUpProblem::Done => t("azerp-setup-problem-done"),
            SetUpProblem::Failed => t("azerp-setup-problem-failed"),
        },
        Problem::Login(problem) => match problem {
            LoginProblem::Wrong => t("azerp-login-wrong"),
            LoginProblem::Locked(seconds) => t_args("azerp-login-locked", &[("seconds", Arg::from(*seconds))]),
            LoginProblem::Failed => t("azerp-login-failed"),
        },
        Problem::Idle(minutes) => t_args("azerp-login-idle", &[("minutes", Arg::from(*minutes))]),
    }
}

/// The window in front of the ERP, for the gate it is at.
pub(crate) fn screen(s: &Erp, app: &RefAny, info: &LayoutCallbackInfo) -> Dom {
    let card = match &s.access.gate {
        Gate::Opening | Gate::Open => states::quiet("hourglass_empty", &t("azerp-db-opening"), &t("azerp-db-opening-detail")),
        Gate::Unavailable(why) => unavailable(app, why),
        Gate::SetUp => setup(s, app),
        Gate::Login => login(s, app),
    };
    shell::clear_of_bars(card, info)
}

/// A centred column for a card.
fn centred(id: AzString, children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css(
            "display: flex; flex-direction: column; flex-grow: 1; align-items: center; justify-content: center; \
             min-height: 0px; min-width: 0px; padding: 16px; overflow: auto;",
        )
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; gap: 12px; width: 100%; max-width: 420px;")
                .with_children(DomVec::from_vec(children)),
        )
}

/// A heading.
fn heading(words: &str, id: AzString) -> Dom {
    text(words).with_id(id).with_css("font-size: 1.5rem; font-weight: 700; padding-bottom: 4px;")
}

/// A line of explanation.
fn quiet_line(words: &str) -> Dom {
    text(words).with_css(format!("font-size: 0.8125rem; {QUIET_FLORA}"))
}

/// The sentence under the fields, or nothing.
fn problem_line(s: &Erp, id: AzString) -> Option<Dom> {
    s.access
        .problem
        .as_ref()
        .map(|problem| text(&problem_text(problem)).with_id(id).with_css(format!("font-size: 0.8125rem; user-select: text; {PROBLEM_INK}")))
}

/// A labelled field of the drafts.
fn field(app: &RefAny, which: Field, value: &str, label: &str, id: AzString, kind: TextInputKind) -> Dom {
    let target = RefAny::new(FieldRef { app: app.clone(), field: which });
    let input = TextInput::create()
        .with_kind(kind)
        .with_text(value)
        .with_accessibility_name(t(label))
        .with_on_text_input(target.clone(), on_input as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(target, on_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_id(id);
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px;")
        .with_child(text(&t(label)).with_css(format!("font-size: 0.75rem; {QUIET_FLORA}")))
        .with_child(input)
}

/// A primary button.
fn button(app: &RefAny, words: &str, id: AzString, on_click: ButtonOnClickCallbackType) -> Dom {
    Button::create(words)
        .with_button_type(ButtonType::Primary)
        .with_on_click(app.clone(), on_click)
        .dom()
        .with_id(id)
}

/// The first-run set-up.
fn setup(s: &Erp, app: &RefAny) -> Dom {
    let draft = &s.access.setup;
    let german = if draft.language.is_empty() { jobs::default_language() == "de" } else { draft.language == "de" };
    let languages = StringVec::from(vec![
        AzString::from(t("azerp-setup-language-en")),
        AzString::from(t("azerp-setup-language-de")),
    ]);
    let language = Dom::create_div()
        .with_css("display: flex; flex-direction: column; gap: 4px;")
        .with_child(text(&t("azerp-setup-language")).with_css(format!("font-size: 0.75rem; {QUIET_FLORA}")))
        .with_child(
            DropDown::create(languages)
                .with_selected(usize::from(german))
                .with_accessibility_name(t("azerp-setup-language"))
                .with_on_choice_change(app.clone(), on_language as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::SETUP_LANGUAGE),
        );
    let mut children = vec![
        heading(&t("azerp-setup-title"), ids::SETUP_TITLE),
        quiet_line(&t("azerp-setup-intro")),
        field(app, Field::Company, &draft.company, "azerp-setup-company", ids::SETUP_COMPANY, TextInputKind::Text),
        language,
        field(app, Field::Name, &draft.name, "azerp-setup-name", ids::SETUP_NAME, TextInputKind::Text),
        field(app, Field::SetupEmail, &draft.email, "azerp-setup-email", ids::SETUP_EMAIL, TextInputKind::Email),
        field(app, Field::SetupPassword, &draft.password, "azerp-setup-password", ids::SETUP_PASSWORD, TextInputKind::Password),
        field(app, Field::SetupAgain, &draft.again, "azerp-setup-password-again", ids::SETUP_PASSWORD_AGAIN, TextInputKind::Password),
    ];
    children.extend(problem_line(s, ids::SETUP_PROBLEM));
    let submit = if s.access.busy { t("azerp-setup-busy") } else { t("azerp-setup-submit") };
    children.push(button(app, &submit, ids::SETUP_SUBMIT, on_setup as ButtonOnClickCallbackType));
    centred(ids::SETUP, children)
}

/// The login.
fn login(s: &Erp, app: &RefAny) -> Dom {
    let draft = &s.access.login;
    let mut children = vec![
        heading(&t("azerp-login-title"), ids::LOGIN_TITLE),
        field(app, Field::LoginEmail, &draft.email, "azerp-login-email", ids::LOGIN_EMAIL, TextInputKind::Email),
        field(app, Field::LoginPassword, &draft.password, "azerp-login-password", ids::LOGIN_PASSWORD, TextInputKind::Password),
    ];
    children.extend(problem_line(s, ids::LOGIN_PROBLEM));
    let submit = if s.access.busy { t("azerp-login-busy") } else { t("azerp-login-submit") };
    children.push(button(app, &submit, ids::LOGIN_SUBMIT, on_login as ButtonOnClickCallbackType));
    centred(ids::LOGIN, children)
}

/// The database could not be opened.
fn unavailable(app: &RefAny, why: &str) -> Dom {
    centred(
        ids::LOGIN,
        vec![
            heading(&t("azerp-db-unavailable"), ids::LOGIN_TITLE),
            quiet_line(why),
            Button::create(t("azerp-db-retry"))
                .with_button_type(ButtonType::Primary)
                .with_on_click(app.clone(), on_retry as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::LOGIN_SUBMIT),
        ],
    )
}

// ==== What is typed ====

/// Which draft a field keeps.
#[derive(Clone, Copy)]
enum Field {
    Company,
    Name,
    SetupEmail,
    SetupPassword,
    SetupAgain,
    LoginEmail,
    LoginPassword,
}

/// A field's callback data: the app and which draft it keeps.
struct FieldRef {
    app: RefAny,
    field: Field,
}

/// `text` cut to `max` characters.
fn bounded(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The draft of `field` holds `text`.
fn keep(app: &mut RefAny, field: Field, text: &str) {
    let Some(mut s) = app.downcast_mut::<Erp>() else {
        return;
    };
    let access = &mut s.access;
    match field {
        Field::Company => access.setup.company = bounded(text, DRAFT_CHARS),
        Field::Name => access.setup.name = bounded(text, DRAFT_CHARS),
        Field::SetupEmail => access.setup.email = bounded(text, DRAFT_CHARS),
        Field::SetupPassword => access.setup.password = bounded(text, limits::MAX_PASSWORD_CHARS + 1),
        Field::SetupAgain => access.setup.again = bounded(text, limits::MAX_PASSWORD_CHARS + 1),
        Field::LoginEmail => access.login.email = bounded(text, DRAFT_CHARS),
        Field::LoginPassword => access.login.password = bounded(text, limits::MAX_PASSWORD_CHARS + 1),
    }
}

extern "C" fn on_input(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some((mut app, field)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field)) {
        keep(&mut app, field, state.get_text().as_str());
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

/// Enter in a field runs the screen's button.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let mut update = Update::DoNothing;
    if matches!(key, Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter)) {
        info.stop_propagation();
        if let Some((mut app, field)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field)) {
            keep(&mut app, field, state.get_text().as_str());
            update = match field {
                Field::LoginEmail | Field::LoginPassword => run_login(&mut app, &mut info),
                _ => run_setup(&mut app, &mut info),
            };
        }
    }
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}

/// The language of the set-up was chosen.
extern "C" fn on_language(mut data: RefAny, mut info: CallbackInfo, choice: usize) -> Update {
    let tag = if choice == 1 { "de" } else { "en" };
    let Some(mut s) = data.downcast_mut::<Erp>() else {
        return Update::DoNothing;
    };
    s.access.setup.language = tag.to_string();
    // the screen answers in the language just chosen
    jobs::follow_language(&s, &mut info, tag);
    Update::RefreshDom
}

// ==== The buttons ====

fn run_setup(app: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let handle = app.clone();
    with_erp(app, info, |s, info| jobs::submit_setup(s, info, &handle))
}

fn run_login(app: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let handle = app.clone();
    with_erp(app, info, |s, info| jobs::submit_login(s, info, &handle))
}

extern "C" fn on_setup(mut data: RefAny, mut info: CallbackInfo) -> Update {
    run_setup(&mut data, &mut info)
}

extern "C" fn on_login(mut data: RefAny, mut info: CallbackInfo) -> Update {
    run_login(&mut data, &mut info)
}

extern "C" fn on_retry(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let handle = data.clone();
    with_erp(&mut data, &mut info, |s, info| jobs::retry(s, info, &handle))
}

// ==== The lock ====

/// How often the window looks at the idle clock, ms.
const IDLE_LOOK_MS: u64 = 15_000;

/// Starts the timer that locks the window after too long without use. The window that was created
/// calls it once. (A callback of the user is activity; the timer is not.)
pub(crate) fn watch_idle(info: &mut CallbackInfo, app: &RefAny) {
    let timer = Timer::create(app.clone(), look_idle, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(IDLE_LOOK_MS)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn look_idle(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut s) = data.downcast_mut::<Erp>() else {
        // the state is in the hands of a callback just now: the next look finds it free
        return TimerCallbackReturn::continue_unchanged();
    };
    let now = crate::auth::millis(chrono::Utc::now().naive_utc());
    if s.access.check_idle(now) {
        println!("AZERP_LOCKED idle");
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

#[cfg(test)]
#[path = "login_test.rs"]
mod login_test;
