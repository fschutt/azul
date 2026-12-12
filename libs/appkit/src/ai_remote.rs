//! The "Other providers" part of the On-device AI page: the person pastes their own key for a provider, tests the connection, and
//! allows that provider for sorting mail or for writing meeting notes. Nothing leaves the device before that.
//!
//! - The key is kept in the app's keyring, behind its gate (entry `ai-remote/<provider>`), read and written on a worker thread.
//!   The settings file keeps only the fact that a key is saved. The key is in no file, no log and no command line. The text field shows
//!   bullets, and what was typed is cleared when Save key is pressed.
//! - A provider is allowed for one use at a time: the two checkboxes set the engine of mail sorting and of meeting notes
//!   (`ai_engine_mail`, `ai_engine_meet`) to the provider, and off sets it back to the models on this device. The page says in plain
//!   words what is sent. A provider that needs a key cannot be allowed before a key is saved.
//! - The test button sends one tiny fixed request. It holds no text of the person.
//! - An app that uses a provider reads [`chosen`] on the UI thread and calls [`with_engine`] on a worker. [`with_engine`] holds the
//!   only call that makes a transport to a provider (the `transport_class_gate` lists it with the hosts).
//! - A `--sample` run (pictures, scenario files) sends nothing and touches no keyring.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{Button, CheckBox, CheckBoxState, DropDown, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_localai::{
    remote::{preset, Remote, RemoteEngine, RemoteError, Secret, CUSTOM_ID, PRESETS},
    remote_settings::{engine_choice, key_saved, key_saved_key, keyring_name, model_key, remote_of, url_key, Use, ENGINE_LOCAL},
};
use azul_storage::keyring::KeyringStore;
use azul_storage_azul::azul_transport::AzulTransport;

use crate::{
    ai_page::AiPanel,
    job::{Board, Failure, JobId, Outcome, Stop},
    job_ui::{self, Spec},
    l10n::{label, span, text_dom, Arg, Phrase, Text},
    look::{note, row, section as band_section},
    pieces::column,
    ui::{set_value, Kit},
};

/// What the requests to a provider say of themselves to the server.
const USER_AGENT: &str = "AzlinProviders/1";

/// The state of the form: which provider it shows, the key as typed, the job that runs, what the last one said.
pub struct RemoteForm {
    /// An index into [`PRESETS`]; one past the last is the server whose address the person types.
    pick: usize,
    /// What was typed in the key field. Cleared when Save key is pressed or the provider changes. Never written anywhere.
    key_input: Secret,
    /// Its own board: a download of the page runs next to a test.
    pub(crate) board: Board,
    job: Option<JobId>,
    notice: Option<Text>,
}

impl RemoteForm {
    /// A form that starts at `provider` (the one a use takes) or at the first preset.
    #[must_use]
    pub fn new(provider: Option<&str>) -> Self {
        Self { pick: provider.map_or(0, index_of), key_input: Secret::new(String::new()), board: Board::default(), job: None, notice: None }
    }
}

/// The index of a provider id in the list the drop-down shows.
fn index_of(provider: &str) -> usize {
    PRESETS.iter().position(|p| p.id == provider).unwrap_or(PRESETS.len())
}

/// The id of the provider at an index of the drop-down.
fn id_at(index: usize) -> &'static str {
    PRESETS.get(index).map_or(CUSTOM_ID, |p| p.id)
}

fn get_of(kit: &Kit) -> impl Fn(&str) -> Option<String> + '_ {
    |key: &str| kit.settings.get(key).map(str::to_string)
}

/// The provider the person allowed for mail or for meetings, if any (the form starts there).
#[must_use]
pub fn chosen_provider(kit: &Kit) -> Option<String> {
    let get = get_of(kit);
    [Use::Mail, Use::Meet].into_iter().find_map(|u| engine_choice(&get, u)).map(|r| r.provider)
}

/// The provider this use takes, from the settings: `None` is the models on this device. Read on the UI thread; the result goes to the
/// worker that calls [`with_engine`].
#[must_use]
pub fn chosen(kit: &Kit, use_: Use) -> Option<Remote> {
    engine_choice(&get_of(kit), use_)
}

/// [`chosen`] for an app that holds the kit as a `RefAny`.
#[must_use]
pub fn chosen_of(kit: &RefAny, use_: Use) -> Option<Remote> {
    let mut handle = kit.clone();
    let found = handle.downcast_ref::<Kit>().and_then(|k| chosen(&k, use_));
    found
}

/// Runs `work` with an engine for `remote`. Call it on a worker thread: the keyring may wait, and the request waits for the network.
/// The key is read from `keyring` here and goes into one header of the request. The app's keyrings are behind its gate: a button of
/// the page passes the person's keyring (its read opens the gate), a sync or a job in the background passes the one of work that
/// runs by itself (it never opens the gate and never shows a prompt).
///
/// # Errors
///
/// [`RemoteError::NoKey`] when a provider that needs a key has none saved, [`RemoteError::Keyring`] when the keyring cannot be read.
/// What `work` returns is its own (the engine is a `Classifier` and a `Generator`, and counts its requests).
pub fn with_engine<T>(remote: &Remote, keyring: &dyn KeyringStore, work: impl FnOnce(RemoteEngine<'_>) -> T) -> Result<T, RemoteError> {
    let key = if remote.needs_key() {
        match keyring.get(&keyring_name(&remote.provider)) {
            Ok(Some(text)) if !text.trim().is_empty() => Some(Secret::new(text.trim().to_string())),
            Ok(_) => return Err(RemoteError::NoKey),
            Err(_) => return Err(RemoteError::Keyring),
        }
    } else {
        None
    };
    let transport = AzulTransport::foreign(USER_AGENT);
    Ok(work(RemoteEngine::new(&transport, remote.clone(), key)))
}

/// What the app says when a request to a provider failed.
#[must_use]
pub fn said(error: &RemoteError) -> Text {
    let phrase = Phrase::new(error.key());
    Text::from(match error {
        RemoteError::Status(code) => phrase.arg("code", u32::from(*code)),
        _ => phrase,
    })
}

/// [`said`] as a sentence, for an app that puts it inside another one. Call it on the UI thread: the words are the window's.
#[must_use]
pub fn said_string(error: &RemoteError) -> String {
    let args: Vec<(&str, Arg)> = match error {
        RemoteError::Status(code) => vec![("code", Arg::from(u32::from(*code)))],
        _ => Vec::new(),
    };
    crate::l10n::t_args(error.key(), &args)
}

/// The badge "Sent to <provider>" an app shows where a result came from a provider.
#[must_use]
pub fn sent_to(provider: &str) -> Text {
    Text::from(Phrase::new("ai-remote-sent-to").arg("provider", provider))
}

fn failure_of(error: &RemoteError) -> Failure {
    match error {
        RemoteError::Cancelled => Failure::Stopped(Stop::Cancelled),
        other => Failure::Said(said(other)),
    }
}

/// What a job of the form did.
enum Done {
    Tested,
    KeySaved(&'static str),
    KeyRemoved(&'static str),
}

/// What a button of the form does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Do {
    SaveKey,
    RemoveKey,
    Test,
}

impl Do {
    fn key(self) -> &'static str {
        match self {
            Do::SaveKey => "ai-button-save-key",
            Do::RemoveKey => "ai-button-remove-key",
            Do::Test => "ai-button-test",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Do::SaveKey => "appkit-ai-remote-save-key",
            Do::RemoveKey => "appkit-ai-remote-remove-key",
            Do::Test => "appkit-ai-remote-test",
        }
    }
}

/// A button's data.
struct Click {
    panel: RefAny,
    action: Do,
}

/// The field a text goes to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Url,
    Model,
    Key,
}

struct Typed {
    panel: RefAny,
    field: Field,
}

/// A checkbox's data: the panel and the use it allows the provider for.
struct Allow {
    panel: RefAny,
    use_: Use,
}

/// The drop-down's data.
struct Pick {
    panel: RefAny,
}

/// What the form needs from the panel and the kit when it is drawn.
struct View {
    id: &'static str,
    remote: Option<Remote>,
    key_saved: bool,
    mail: bool,
    meet: bool,
    key_text: String,
    url: String,
    model: String,
    notice: Option<Text>,
    busy: bool,
    pick: usize,
}

fn view_of(panel: &RefAny) -> Option<View> {
    let mut handle = panel.clone();
    let p = handle.downcast_ref::<AiPanel>()?;
    let id = id_at(p.remote.pick);
    let mut kit_ref = p.kit.clone();
    let kit = kit_ref.downcast_ref::<Kit>()?;
    let get = get_of(&kit);
    let remote = remote_of(&get, id);
    let allowed = |u: Use| engine_choice(&get, u).is_some_and(|r| r.provider == id);
    let default_model = preset(id).map(|d| d.model).unwrap_or_default();
    let view = View {
        id,
        key_saved: key_saved(&get, id),
        mail: allowed(Use::Mail),
        meet: allowed(Use::Meet),
        key_text: p.remote.key_input.expose().to_string(),
        url: get(&url_key(id)).unwrap_or_default(),
        model: get(&model_key(id)).filter(|m| !m.trim().is_empty()).unwrap_or_else(|| default_model.to_string()),
        notice: p.remote.notice.clone(),
        busy: p.remote.job.is_some(),
        pick: p.remote.pick,
        remote,
    };
    Some(view)
}

/// The form: provider, address (a custom one), model, key, the buttons, and the two consent checkboxes with their sentences.
#[must_use]
pub fn section(panel: &RefAny) -> Dom {
    let Some(v) = view_of(panel) else { return Dom::create_div() };
    let name = v.remote.as_ref().map_or_else(|| crate::l10n::t("ai-remote-custom"), |r| r.name.clone());
    let needs_key = v.remote.as_ref().is_none_or(Remote::needs_key);
    let mut rows = vec![note("ai-remote-intro")];

    let mut names: Vec<AzString> = PRESETS.iter().map(|d| label(d.name)).collect();
    names.push(label("ai-remote-custom"));
    rows.push(row(
        "ai-remote-provider",
        DropDown::create(StringVec::from_vec(names))
            .with_selected(v.pick)
            .with_accessibility_name(label("ai-remote-provider"))
            .with_on_choice_change(RefAny::new(Pick { panel: panel.clone() }), on_pick as DropDownOnChoiceChangeCallbackType)
            .dom()
            .with_id("appkit-ai-remote-provider"),
    ));
    if v.id == CUSTOM_ID {
        rows.push(row("ai-remote-url", field(panel, Field::Url, &v.url, "ai-remote-url", "appkit-ai-remote-url", false)));
    }
    rows.push(row("ai-remote-model", field(panel, Field::Model, &v.model, "ai-remote-model", "appkit-ai-remote-model", false)));
    if needs_key {
        rows.push(row("ai-remote-key", field(panel, Field::Key, &v.key_text, "ai-remote-key", "appkit-ai-remote-key", true)));
        rows.push(note("ai-remote-key-note"));
        let state = if v.key_saved { "ai-remote-key-saved" } else { "ai-remote-key-none" };
        rows.push(Dom::create_div().with_id("appkit-ai-remote-key-state").with_css("font-size: 12px; padding: 2px 0px;").with_child(span(state, &[])));
    } else {
        rows.push(note("ai-remote-key-not-needed"));
    }

    let mut buttons = Vec::new();
    if needs_key {
        buttons.push(button(panel, Do::SaveKey));
        if v.key_saved {
            buttons.push(button(panel, Do::RemoveKey));
        }
    }
    buttons.push(button(panel, Do::Test));
    rows.push(Dom::create_div().with_css("display: flex; flex-direction: row; gap: 8px; padding: 6px 0px; flex-wrap: wrap;").with_children(DomVec::from_vec(buttons)));
    if let Some(n) = &v.notice {
        rows.push(Dom::create_div().with_id("appkit-ai-remote-notice").with_css("padding: 4px 0px; font-size: 12px;").with_child(text_dom(n)));
    }

    for (use_, on, label_key, consent_key, id) in [
        (Use::Mail, v.mail, "ai-remote-use-mail", "ai-remote-consent-mail", "appkit-ai-remote-use-mail"),
        (Use::Meet, v.meet, "ai-remote-use-meet", "ai-remote-consent-meet", "appkit-ai-remote-use-meet"),
    ] {
        rows.push(row(
            label_key,
            CheckBox::create(on).with_on_toggle(RefAny::new(Allow { panel: panel.clone(), use_ }), on_allow as CheckBoxOnToggleCallbackType).dom().with_id(id),
        ));
        rows.push(Dom::create_div().with_css("font-size: 12px; padding: 0px 0px 6px 0px; overflow-wrap: anywhere; min-width: 0px;").with_child(span(consent_key, &[("provider", Arg::from(name.as_str()))])));
    }
    band_section("ai-remote-title", column("min-width: 0px;", rows))
}

fn button(panel: &RefAny, action: Do) -> Dom {
    Button::create(label(action.key()))
        .with_on_click(RefAny::new(Click { panel: panel.clone(), action }), on_click as ButtonOnClickCallbackType)
        .dom()
        .with_id(action.id())
}

fn field(panel: &RefAny, which: Field, text: &str, name: &str, id: &str, secret: bool) -> Dom {
    let input = if secret { TextInput::create_password() } else { TextInput::create() };
    input
        .with_text(AzString::from(text))
        .with_accessibility_name(label(name))
        .with_on_text_input(RefAny::new(Typed { panel: panel.clone(), field: which }), on_typed as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(AzString::from(id))
        .with_css("flex-grow: 1; min-width: 0px;")
}

fn kit_of(panel: &RefAny) -> Option<RefAny> {
    let mut handle = panel.clone();
    let kit = handle.downcast_ref::<AiPanel>().map(|p| p.kit.clone());
    kit
}

extern "C" fn on_pick(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some(panel) = data.downcast_ref::<Pick>().map(|d| d.panel.clone()) else { return Update::DoNothing };
    let mut handle = panel;
    let Some(mut p) = handle.downcast_mut::<AiPanel>() else { return Update::DoNothing };
    p.remote.pick = index.min(PRESETS.len());
    p.remote.key_input = Secret::new(String::new());
    p.remote.notice = None;
    Update::RefreshDom
}

extern "C" fn on_typed(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let done = OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    let Some((panel, which)) = data.downcast_ref::<Typed>().map(|d| (d.panel.clone(), d.field)) else { return done };
    let typed = state.get_text().as_str().to_string();
    let mut handle = panel.clone();
    let id = match handle.downcast_mut::<AiPanel>() {
        Some(mut p) => {
            if which == Field::Key {
                // The key stays in the panel until Save key; no settings file gets it.
                p.remote.key_input = Secret::new(typed);
                return done;
            }
            id_at(p.remote.pick)
        }
        None => return done,
    };
    if let Some(kit) = kit_of(&panel) {
        let key = if which == Field::Url { url_key(id) } else { model_key(id) };
        set_value(&kit, &mut info, &key, typed.trim());
    }
    done
}

/// A checkbox: the provider takes this use or the models of this device take it back.
extern "C" fn on_allow(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    let Some((panel, use_)) = data.downcast_ref::<Allow>().map(|d| (d.panel.clone(), d.use_)) else { return Update::DoNothing };
    let Some(view) = view_of(&panel) else { return Update::DoNothing };
    let Some(kit) = kit_of(&panel) else { return Update::DoNothing };
    let mut notice = None;
    if state.checked {
        let needs_key = view.remote.as_ref().is_none_or(Remote::needs_key);
        if view.remote.is_none() {
            notice = Some(Text::key("ai-remote-error-bad-url"));
        } else if needs_key && !view.key_saved {
            notice = Some(Text::key("ai-remote-need-key-first"));
        } else {
            set_value(&kit, &mut info, use_.key(), view.id);
        }
    } else if (use_ == Use::Mail && view.mail) || (use_ == Use::Meet && view.meet) {
        set_value(&kit, &mut info, use_.key(), ENGINE_LOCAL);
    }
    let mut handle = panel;
    if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
        p.remote.notice = notice;
    }
    Update::RefreshDom
}

extern "C" fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((panel, action)) = data.downcast_ref::<Click>().map(|c| (c.panel.clone(), c.action)) else { return Update::DoNothing };
    let Some(view) = view_of(&panel) else { return Update::DoNothing };
    let mut handle = panel.clone();
    let (board, sample, keyring) = match handle.downcast_ref::<AiPanel>() {
        Some(p) => (p.remote.board.clone(), p.sample, p.keyrings.user()),
        None => return Update::DoNothing,
    };
    // A picture or a scenario sends nothing and touches no keyring.
    if sample || view.busy {
        return Update::DoNothing;
    }
    let say = |handle: &mut RefAny, text: Text| {
        if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
            p.remote.notice = Some(text);
        }
    };
    let Some(remote) = view.remote.clone() else {
        say(&mut handle, Text::key("ai-remote-error-bad-url"));
        return Update::RefreshDom;
    };
    let provider = preset(&remote.provider).map_or(CUSTOM_ID, |d| d.id);
    let name = remote.name.clone();
    let id = match action {
        Do::SaveKey => {
            let key = match handle.downcast_mut::<AiPanel>() {
                Some(mut p) => std::mem::replace(&mut p.remote.key_input, Secret::new(String::new())),
                None => return Update::DoNothing,
            };
            if key.is_empty() {
                say(&mut handle, Text::key("ai-remote-error-no-key"));
                return Update::RefreshDom;
            }
            job_ui::spawn(
                &mut info,
                &panel,
                &board,
                Spec { verb: "ai-job-saving-key", subject: &name, budget: None },
                move |_token| match keyring.set(&keyring_name(provider), key.expose().trim()) {
                    Ok(()) => Ok(Done::KeySaved(provider)),
                    Err(_) => Err(failure_of(&RemoteError::Keyring)),
                },
                on_done,
                None,
            )
        }
        Do::RemoveKey => job_ui::spawn(
            &mut info,
            &panel,
            &board,
            Spec { verb: "ai-job-removing-key", subject: &name, budget: None },
            move |_token| match keyring.delete(&keyring_name(provider)) {
                Ok(()) => Ok(Done::KeyRemoved(provider)),
                Err(_) => Err(failure_of(&RemoteError::Keyring)),
            },
            on_done,
            None,
        ),
        Do::Test => job_ui::spawn(
            &mut info,
            &panel,
            &board,
            Spec { verb: "ai-job-testing", subject: &name, budget: None },
            move |_token| with_engine(&remote, keyring.as_ref(), |engine| engine.test()).and_then(|tested| tested).map(|()| Done::Tested).map_err(|e| failure_of(&e)),
            on_done,
            None,
        ),
    };
    if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
        p.remote.job = Some(id);
        p.remote.notice = None;
    }
    Update::RefreshDom
}

/// A job of the form ended: the notice says how, the settings learn of a saved or removed key.
extern "C" fn on_done(mut panel: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(board) = panel.downcast_ref::<AiPanel>().map(|p| p.remote.board.clone()) else { return Update::DoNothing };
    let Some((id, outcome)) = job_ui::finished::<Done>(&mut msg, &board) else { return Update::DoNothing };
    let Some(kit) = kit_of(&panel) else { return Update::DoNothing };
    let mut writes: Vec<(String, &'static str)> = Vec::new();
    let notice = match outcome {
        Outcome::Done(Done::Tested) => Some(Text::key("ai-remote-test-ok")),
        Outcome::Done(Done::KeySaved(provider)) => {
            writes.push((key_saved_key(provider), "true"));
            Some(Text::key("ai-remote-key-saved"))
        }
        Outcome::Done(Done::KeyRemoved(provider)) => {
            writes.push((key_saved_key(provider), "false"));
            // Without a key nothing may be sent: the uses that took this provider go back to this device.
            let get = |k: &str| {
                let mut kit_ref = kit.clone();
                let value = kit_ref.downcast_ref::<Kit>().and_then(|k2| k2.settings.get(k).map(str::to_string));
                value
            };
            for use_ in [Use::Mail, Use::Meet] {
                if engine_choice(&get, use_).is_some_and(|r| r.provider == provider) {
                    writes.push((use_.key().to_string(), ENGINE_LOCAL));
                }
            }
            Some(Text::key("ai-remote-key-none"))
        }
        Outcome::Stopped(_) => None,
        Outcome::Failed(text) => Some(text),
    };
    for (key, value) in writes {
        set_value(&kit, &mut info, &key, value);
    }
    let Some(mut p) = panel.downcast_mut::<AiPanel>() else { return Update::DoNothing };
    if p.remote.job == Some(id) {
        p.remote.job = None;
    }
    p.remote.notice = notice;
    Update::RefreshDom
}
