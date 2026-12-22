//! The accounts page: every account with its state, its address books or calendars to tick, and the form of a
//! new one.

use azlin_dav::{
    account::Account,
    client::Kind,
    round::Problem,
};
use azul::{
    callbacks::{ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    widgets::{CheckBox, CheckBoxState, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{label, t, t_args, t_text, Arg},
    look::{note, row, NARROW},
    pieces::{block, button, column, flex_row, primary, text},
    ui::AppSection,
};

use crate::{
    jobs::{pump, Host},
    model::{problem_words, Form, NewPassword, Status, Trouble},
    DavUi,
};

/// What a button of the page does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    /// The form of a new account.
    New,
    /// The search, or the yes to its question.
    Go,
    /// The account that was found is kept.
    Keep,
    Cancel,
    SyncNow(String),
    AskRemove(String),
    KeepAccount,
    Remove(String),
    Discard(String),
    /// The field for a new password of an account, and what it holds is kept.
    AskPassword(String),
    KeepPassword,
    NoPassword,
    /// The older encryption of a host is allowed for an account.
    Allow(String, String),
    /// A collection of an account is wanted, or not.
    Choose(String, String),
    /// A collection goes from this device with the changes that wait in it, or stays.
    Untick(String, String),
    KeepTicked,
    /// A collection of the account that was found.
    Tick(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Address,
    Password,
    Server,
    NewPassword,
}

struct Click {
    app: RefAny,
    act: Act,
}

struct Typed {
    app: RefAny,
    field: Field,
}

fn act<S: Host>(label: &str, id: &str, first: bool, app: &RefAny, act: Act) -> Dom {
    let data = RefAny::new(Click { app: app.clone(), act });
    let call = on_click::<S> as ButtonOnClickCallbackType;
    let made = if first { primary(label, id.into(), &data, call) } else { button(label, id.into(), &data, call) };
    block("margin-right: 8px;", made)
}

fn tick<S: Host>(name: &str, id: String, ticked: bool, app: &RefAny, act: Act) -> Dom {
    let data = RefAny::new(Click { app: app.clone(), act });
    flex_row(
        "padding: 3px 0px;",
        vec![
            CheckBox::create(ticked)
                .with_accessibility_name(name)
                .with_on_toggle(data, on_tick::<S> as CheckBoxOnToggleCallbackType)
                .dom()
                .with_id(id),
            block("padding-left: 8px; font-size: 13px;", text(name.to_string())),
        ],
    )
}

fn input<S: Host>(app: &RefAny, field: Field, value: &str, name: &str, id: &str) -> Dom {
    let input = if matches!(field, Field::Password | Field::NewPassword) { TextInput::create_password() } else { TextInput::create() };
    input
        .with_text(value)
        .with_accessibility_name(label(name))
        .with_on_text_input(
            RefAny::new(Typed { app: app.clone(), field }),
            on_typed::<S> as TextInputOnTextInputCallbackType,
        )
        .dom()
        .with_id(id)
        // in a narrow window the row is a column, and the field is as wide as it
        .with_css(format!("{NARROW} {{ align-self: stretch; }}"))
}

/// The name of a collection with what is special about it.
fn collection_words(name: &str, writable: bool, shared: bool, gone: bool) -> String {
    let mut words = name.to_string();
    for (is, key) in [(shared, "azdav-shared"), (!writable, "azdav-read-only"), (gone, "azdav-gone")] {
        if is {
            words = format!("{words} \u{b7} {}", t(key));
        }
    }
    words
}

fn clock(unix: u64) -> String {
    // the time of day here; the page is looked at on the day of the sync
    use azul_appkit::l10n::{date_text, DateStyle};
    let at = i64::try_from(unix).ok().and_then(|s| chrono::DateTime::from_timestamp(s, 0)).map(|t| t.with_timezone(&chrono::Local));
    let Some(at) = at else { return String::new() };
    let time = at.format("%H:%M").to_string();
    if at.date_naive() == chrono::Local::now().date_naive() {
        return time;
    }
    use chrono::Datelike;
    let day = date_text(DateStyle::DayMonth, at.year(), at.month(), at.day(), at.weekday().num_days_from_sunday());
    format!("{day}, {time}")
}

/// The one line that says how an account is.
fn state_words(account: &Account, kind: Kind, status: &Status) -> String {
    if status.running {
        return t("azdav-state-working");
    }
    if let Some(problem) = &status.problem {
        return t_text(&problem_words(problem));
    }
    match account.synced(kind) {
        Some(at) => t_args(if status.paused { "azdav-state-paused" } else { "azdav-state-synced" }, &[("time", Arg::from(clock(at)))]),
        None => t("azdav-state-never"),
    }
}

fn account_view<S: Host>(dav: &DavUi, account: &Account, app: &RefAny) -> Dom {
    let nothing = Status::default();
    let status = dav.model.status.get(&account.id).unwrap_or(&nothing);
    let mut children = vec![
        block("font-size: 14px; font-weight: 600;", text(account.name.clone())),
        note(&state_words(account, dav.kind, status)).with_id("dav-state"),
    ];
    let count = |key: &str, n: usize| t_args(key, &[("count", Arg::from(n))]);
    if status.waiting > 0 {
        children.push(note(&count("azdav-waiting", status.waiting)));
    }
    if status.kept_both > 0 {
        children.push(note(&count("azdav-kept-both", status.kept_both)));
    }
    if status.unusable > 0 {
        children.push(note(&count("azdav-unusable", status.unusable)));
    }
    if status.refused > 0 {
        children.push(note(&count("azdav-refused", status.refused)));
        children.push(flex_row("padding: 4px 0px;", vec![act::<S>("azdav-discard", "dav-discard", false, app, Act::Discard(account.id.clone()))]));
    }
    if let Some(new) = dav.model.password.as_ref().filter(|new| new.account == account.id) {
        children.push(row("azdav-password", input::<S>(app, Field::NewPassword, &new.text, "azdav-password", "dav-new-password")));
        children.push(flex_row(
            "padding: 4px 0px;",
            vec![
                act::<S>("azdav-save", "dav-password-save", true, app, Act::KeepPassword),
                act::<S>("azdav-cancel", "dav-password-cancel", false, app, Act::NoPassword),
            ],
        ));
    } else if let Some(help) = match status.problem.as_ref().filter(|_| !status.running) {
        Some(Problem::Login | Problem::Keyring) => Some(act::<S>("azdav-enter-password", "dav-enter-password", true, app, Act::AskPassword(account.id.clone()))),
        Some(Problem::OldEncryption(host)) => Some(act::<S>("azdav-allow", "dav-allow", true, app, Act::Allow(account.id.clone(), host.clone()))),
        _ => None,
    } {
        children.push(flex_row("padding: 4px 0px;", vec![help]));
    }
    for c in account.of(dav.kind) {
        let words = collection_words(&c.name, c.writable, c.shared, c.gone);
        children.push(tick::<S>(&words, format!("dav-choose-{}", c.id), c.chosen, app, Act::Choose(account.id.clone(), c.id.clone())));
        if let Some((_, _, waiting)) = dav.model.unticking.as_ref().filter(|(a, id, _)| *a == account.id && *id == c.id) {
            children.push(note(&count("azdav-remove-waiting", *waiting)));
            children.push(flex_row(
                "padding: 4px 0px;",
                vec![
                    act::<S>("azdav-remove", "dav-untick-yes", false, app, Act::Untick(account.id.clone(), c.id.clone())),
                    act::<S>("azdav-cancel", "dav-untick-no", true, app, Act::KeepTicked),
                ],
            ));
        }
    }
    children.push(if dav.model.removing.as_deref() == Some(account.id.as_str()) {
        let question = if status.waiting + status.refused > 0 {
            count("azdav-remove-waiting", status.waiting + status.refused)
        } else {
            t("azdav-remove-question")
        };
        column(
            "padding: 6px 0px;",
            vec![
                note(&question),
                flex_row(
                    "padding-top: 6px;",
                    vec![
                        act::<S>("azdav-remove", "dav-remove-yes", false, app, Act::Remove(account.id.clone())),
                        act::<S>("azdav-cancel", "dav-remove-no", true, app, Act::KeepAccount),
                    ],
                ),
            ],
        )
    } else {
        flex_row(
            "padding: 6px 0px;",
            vec![
                act::<S>("azdav-sync-now", "dav-sync-now", false, app, Act::SyncNow(account.id.clone())),
                act::<S>("azdav-remove-more", "dav-remove", false, app, Act::AskRemove(account.id.clone())),
            ],
        )
    });
    column("padding: 4px 0px 14px 0px;", children).with_id(format!("dav-account-{}", account.id))
}

fn form_view<S: Host>(dav: &DavUi, form: &Form, app: &RefAny) -> Dom {
    if let Some((found, ticked)) = &form.found {
        let mut children = vec![block("font-size: 14px; font-weight: 600; padding-bottom: 4px;", text(form.address.trim().to_string()))];
        children.extend(found.collections.iter().enumerate().filter(|(_, (kind, _))| *kind == dav.kind).map(|(i, (_, about))| {
            let words = collection_words(&about.name, about.writable, about.shared, false);
            tick::<S>(&words, format!("dav-tick-{i}"), ticked.get(i).copied().unwrap_or(false), app, Act::Tick(i))
        }));
        if !found.collections.iter().any(|(kind, _)| *kind == dav.kind) {
            children.push(note("azdav-trouble-nothing"));
        }
        if let Some(trouble) = &form.trouble {
            children.push(note(&t_text(&trouble.words())));
        }
        children.push(flex_row(
            "padding-top: 8px;",
            vec![
                act::<S>("azdav-add", "dav-keep", true, app, Act::Keep),
                act::<S>("azdav-cancel", "dav-cancel", false, app, Act::Cancel),
            ],
        ));
        return column("padding: 4px 0px;", children).with_id("dav-found");
    }
    let mut children = vec![
        row("azdav-address", input::<S>(app, Field::Address, &form.address, "azdav-address", "dav-address")),
        row("azdav-password", input::<S>(app, Field::Password, &form.password, "azdav-password", "dav-password")),
    ];
    if let Some(provider) = form.app_password() {
        children.push(note(&t_args("azdav-app-password", &[("name", Arg::from(provider))])));
    }
    children.push(row("azdav-server", input::<S>(app, Field::Server, &form.server, "azdav-server", "dav-server")));
    if form.busy {
        children.push(note("azdav-searching"));
    } else if let Some(trouble) = &form.trouble {
        children.push(note(&t_text(&trouble.words())).with_id("dav-trouble").with_css("color: system:danger; opacity: 1;"));
    }
    let go = match &form.trouble {
        Some(Trouble::OtherHost(_)) => "azdav-send-there",
        Some(Trouble::OldEncryption(_)) => "azdav-allow",
        _ => "azdav-continue",
    };
    children.push(flex_row(
        "padding-top: 8px;",
        vec![
            act::<S>(go, "dav-go", true, app, Act::Go),
            act::<S>("azdav-cancel", "dav-cancel", false, app, Act::Cancel),
        ],
    ));
    column("padding: 4px 0px;", children).with_id("dav-form")
}

/// The page: the accounts, and the way to a new one.
#[must_use]
pub fn page<S: Host>(dav: &DavUi, app: &RefAny) -> Dom {
    let mut children: Vec<Dom> = dav.model.accounts.iter().map(|a| account_view::<S>(dav, a, app)).collect();
    children.push(match &dav.model.form {
        Some(form) => form_view::<S>(dav, form, app),
        None => flex_row("", vec![act::<S>("azdav-new", "dav-new", dav.model.accounts.is_empty(), app, Act::New)]),
    });
    column("", children).with_id("dav-page")
}

/// The page as a section of the settings, in the app's category `category`.
#[must_use]
pub fn section<S: Host>(dav: &DavUi, app: &RefAny, category: usize) -> AppSection {
    AppSection { category, title: String::from("azdav-accounts"), content: page::<S>(dav, app) }
}

fn run<S: Host>(app: &mut RefAny, info: &mut CallbackInfo, act: Act) -> Update {
    let handle = app.clone();
    let Some(mut s) = app.downcast_mut::<S>() else { return Update::DoNothing };
    let dav = s.dav();
    match act {
        Act::New => dav.model.form = Some(Form::default()),
        Act::Go if dav.model.form.as_ref().is_some_and(Form::asks_since_a_moment) => return Update::DoNothing,
        Act::Go => {
            if let Some(form) = dav.model.form.as_mut() {
                form.say_yes();
            }
            dav.search();
        }
        Act::Keep => dav.keep(),
        Act::Cancel => dav.model.form = None,
        Act::SyncNow(id) => {
            dav.model.status(&id).kept_both = 0;
            dav.sync_now(&id);
        }
        Act::AskRemove(id) => dav.model.removing = Some(id),
        Act::KeepAccount => dav.model.removing = None,
        Act::Remove(id) => dav.remove(&id),
        Act::Discard(id) => dav.discard(&id),
        Act::AskPassword(account) => dav.model.password = Some(NewPassword { account, ..NewPassword::default() }),
        Act::KeepPassword => dav.keep_password(),
        Act::NoPassword => dav.model.password = None,
        Act::Allow(account, host) => dav.allow(&account, &host),
        Act::Choose(account, collection) => {
            let chosen = dav.model.accounts.iter().flat_map(|a| &a.collections).any(|c| c.id == collection && c.chosen);
            dav.choose(&account, &collection, !chosen, false);
        }
        Act::Untick(account, collection) => dav.choose(&account, &collection, false, true),
        Act::KeepTicked => dav.model.unticking = None,
        Act::Tick(i) => {
            if let Some((_, ticked)) = dav.model.form.as_mut().and_then(|f| f.found.as_mut()) {
                if let Some(t) = ticked.get_mut(i) {
                    *t = !*t;
                }
            }
        }
    }
    pump::<S>(&handle, dav, info);
    Update::RefreshDom
}

extern "C" fn on_click<S: Host>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<Click>().map(|c| (c.app.clone(), c.act.clone())) else {
        return Update::DoNothing;
    };
    run::<S>(&mut app, &mut info, act)
}

extern "C" fn on_tick<S: Host>(data: RefAny, info: CallbackInfo, _state: CheckBoxState) -> Update {
    on_click::<S>(data, info)
}

extern "C" fn on_typed<S: Host>(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let mut update = Update::DoNothing;
    if let Some((mut app, field)) = data.downcast_ref::<Typed>().map(|t| (t.app.clone(), t.field)) {
        let value = state.get_text().as_str().to_string();
        if let Some(mut s) = app.downcast_mut::<S>() {
            let model = &mut s.dav().model;
            if field == Field::NewPassword {
                if let Some(new) = model.password.as_mut() {
                    new.text = value;
                }
            } else if let Some(form) = model.form.as_mut() {
                let before = (form.trouble.is_some() || form.busy, form.app_password());
                match field {
                    Field::Address => form.address = value,
                    Field::Password => form.password = value,
                    Field::Server => form.server = value,
                    Field::NewPassword => {}
                }
                form.typed();
                if before != (false, form.app_password()) {
                    update = Update::RefreshDom;
                }
            }
        }
    }
    OnTextInputReturn { update, valid: TextInputValid::Yes }
}
