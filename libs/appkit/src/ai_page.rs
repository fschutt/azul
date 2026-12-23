//! The "On-device AI" page: the models of `azlin-localai` as rows (name, what it does, size, state, buttons), a download that runs on a
//! thread, and the two settings. One page, the same words in every app. An app that uses on-device AI adds one category to its settings
//! and puts [`content`] in it:
//!
//! ```text
//! let panel = ai_page::AiPanel::create(&kit_ref, ai_page::models_root(&kit), keyrings.clone());   // once; the app keeps the RefAny
//! AppSection { category, title: "ai-page-title".into(), content: ai_page::content(&panel) }
//! ```
//!
//! What it does and does not do:
//!
//! - Nothing is fetched until the person pressed Download, saw the size and the sentence that nothing leaves the device, and pressed
//!   Download once more. The `Consent` value is made in that second handler and nowhere else.
//! - One download runs at a time. It is a job of the kit's board (`job_ui`): a thread, a progress the page reads four times a second,
//!   and a Cancel that stops it. Pause stops it and keeps the file; Resume goes on from the file's length.
//! - Cancel stops it and deletes what it had fetched. Delete removes a model. Check files hashes every file again (a job, it takes
//!   seconds for a model of a gigabyte).
//! - The page reads the state of the models with `ModelStore::status`, which only looks at file sizes. It hashes nothing in a layout.
//! - The two settings are in the app's settings file (`ai_idle_minutes`, `ai_only_charging`); the app reads them with
//!   [`settings_of`] to unload a model after its idle time.

use std::path::PathBuf;

use azul::{
    callbacks::{ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, NumberInputOnValueChangeCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{Button, CheckBox, CheckBoxState, NumberInput, NumberInputState, ProgressBar},
};
use azul_localai::{
    catalog::{ModelSpec, CATALOG},
    page::{self, done_bytes, Active, Row, RowState, Settings, KEY_IDLE_MINUTES, KEY_ONLY_CHARGING},
    store::{Consent, ModelStore, Progress, StoreError},
    transport_fetch::TransportFetch,
};
use azul_storage::{beneath::free_space, cap::Cap};
use azul_storage_azul::azul_transport::AzulTransport;
/// The keyrings of an app (one gate, a handle for the person's actions, one for timers): the app builds one at its start and hands it to
/// [`AiPanel::create`], so the key of a provider is read only after the person acted.
pub use azul_storage_azul::azul_keyring::AppKeyrings;

use crate::{
    ai_remote::{self, RemoteForm},
    data,
    job::{Board, Failure, JobId, Outcome, Stop},
    job_ui::{self, Spec},
    l10n::{label, phrase_dom, span, text_dom, Arg, Phrase, Text},
    look::{note, row},
    pieces::{column, text},
    ui::{set_value, Kit},
};

/// Lets go of the model an app keeps in memory ([`AiPanel::on_delete`]).
pub type LetGo = std::sync::Arc<dyn Fn() + Send + Sync>;

/// What the download says of itself to the server.
const USER_AGENT: &str = "AzlinModels/1";
/// The folder of the shared models in the data root: `<data root>/models/`.
pub const MODELS_FOLDER: &str = "models";

/// The folder of the models, shared by every Azlin app on this computer.
#[must_use]
pub fn models_root(kit: &Kit) -> PathBuf {
    data::local_path(&kit.data_root, MODELS_FOLDER)
}

/// [`models_root`] for an app that holds the kit as a `RefAny`. An empty path when it is not a kit.
#[must_use]
pub fn models_root_of(kit: &RefAny) -> PathBuf {
    let mut handle = kit.clone();
    let root = handle.downcast_ref::<Kit>().map_or_else(PathBuf::new, |k| models_root(&k));
    root
}

/// The two settings of the page as the app's settings file has them.
#[must_use]
pub fn settings_of(kit: &Kit) -> Settings {
    let get = |key: &str| kit.settings.get(key).map(str::to_string);
    Settings::read(&get, cfg!(any(target_os = "android", target_os = "ios"))).0
}

/// [`settings_of`] for an app that holds the kit as a `RefAny`.
#[must_use]
pub fn settings_of_ref(kit: &RefAny) -> Settings {
    let mut handle = kit.clone();
    let settings = handle.downcast_ref::<Kit>().map_or(Settings::default_for(false), |k| settings_of(&k));
    settings
}

/// The variable that tells the page what the device has free, in megabytes, in place of what the system says: a screenshot run of a
/// phone page says the phone's budget, whatever the runner has. A value that is not a whole number above 0 is ignored.
pub const FREE_RAM_VAR: &str = "AZLIN_AI_FREE_MB";

/// The free memory the variable names, in megabytes (`None` for a missing or unusable value).
#[must_use]
#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
fn free_ram_from_var(value: Option<&str>) -> Option<u64> {
    value.and_then(|v| v.trim().parse::<u64>().ok()).filter(|mb| *mb > 0)
}

/// What this device has free in memory now, megabytes; `None` when the system does not say. A phone is taken to have its budget
/// ([`azul_localai::limits::PHONE_MODEL_BUDGET_MB`]), which promises nothing about its speed.
#[must_use]
pub fn free_ram_mb() -> Option<u64> {
    system_free_ram_mb()
}

/// What a computer has free in memory now, megabytes; `None` when the system does not say.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn system_free_ram_mb() -> Option<u64> {
    if let Some(mb) = free_ram_from_var(std::env::var(FREE_RAM_VAR).ok().as_deref()) {
        return Some(mb);
    }
    // sysinfo 0.40: a system that cannot be read says so, and the answer is then none.
    let mut system = sysinfo::System::new().ok()?;
    system.refresh_memory();
    let free = system.available_memory() / (1024 * 1024);
    (free > 0).then_some(free)
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn system_free_ram_mb() -> Option<u64> {
    Some(azul_localai::limits::PHONE_MODEL_BUDGET_MB)
}

/// What a job of the page did.
enum Done {
    Downloaded,
    Checked,
}

/// The state of the page: one per app, kept in a `RefAny` by the app.
pub struct AiPanel {
    /// The kit, for the settings.
    pub(crate) kit: RefAny,
    store_root: PathBuf,
    pub(crate) board: Board,
    /// The download that runs and its model. One at a time.
    running: Option<(JobId, &'static str)>,
    /// The person pressed Pause for this model; the job ends at its next window.
    pausing: Option<&'static str>,
    /// The person pressed Cancel for this model; what was fetched goes when the job ends.
    cancelling: Option<&'static str>,
    /// The model whose Download was pressed once: the page asks before it fetches.
    asked: Option<&'static str>,
    /// The last thing that went wrong or that was checked.
    notice: Option<Text>,
    /// What the device had free in memory when the panel was made, in megabytes ([`system_free_ram_mb`]); a phone gets a fixed budget.
    /// Unknown: no model is called too big. A model that does not fit is shown with the reason and has no Download.
    pub free_ram_mb: Option<u64>,
    /// A `--sample` run (pictures and scenario files): the models folder holds fake files, and a press on the second Download or on
    /// Check files asks no question and starts no job. Nothing is fetched and nothing is read. Nothing is sent to a provider either.
    pub(crate) sample: bool,
    /// The form of the other providers ([`ai_remote`]).
    pub(crate) remote: RemoteForm,
    /// The app's keyrings, behind its gate: the page's key buttons use the person's one.
    pub(crate) keyrings: AppKeyrings,
    /// Called before the files of a model are deleted: the app lets the model go that it keeps in memory.
    let_go: Option<LetGo>,
}

impl AiPanel {
    /// A panel for the kit `kit` and the models at `store_root`, whose provider keys are kept in the app's
    /// `keyrings` (behind the app's gate: the panel reads and writes nothing until a button of it is pressed).
    /// The app keeps the `RefAny`.
    ///
    /// In a `--sample` run the folder gets the fake model files of [`azul_localai::sample`] first, and the panel starts no download.
    #[must_use]
    pub fn create(kit: &RefAny, store_root: PathBuf, keyrings: AppKeyrings) -> RefAny {
        let (sample, initial_provider) = {
            let mut handle = kit.clone();
            let found = match handle.downcast_ref::<Kit>() {
                Some(k) => (k.args.sample, ai_remote::chosen_provider(&k)),
                None => (false, None),
            };
            found
        };
        if sample {
            if let Err(e) = azul_localai::sample::install(&store_root) {
                eprintln!("[appkit] the sample models could not be made in {}: {e}", store_root.display());
            }
        }
        RefAny::new(AiPanel {
            kit: kit.clone(),
            store_root,
            board: Board::default(),
            running: None,
            pausing: None,
            cancelling: None,
            asked: None,
            notice: None,
            free_ram_mb: system_free_ram_mb(),
            sample,
            remote: RemoteForm::new(initial_provider.as_deref()),
            keyrings,
            let_go: None,
        })
    }

    /// `let_go` runs before the files of a model are deleted: the app that keeps a model in memory ([`azul_localai::keep`]) lets it go,
    /// since Windows deletes no file that is open.
    pub fn on_delete(panel: &RefAny, let_go: LetGo) {
        let mut handle = panel.clone();
        if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
            p.let_go = Some(let_go);
        };
    }

    fn settings(&self) -> Settings {
        settings_of_ref(&self.kit)
    }

    /// The downloads the page shows: the one that runs, with how far it is.
    fn actives(&self) -> Vec<Active> {
        let Some((_, model_id)) = self.running else { return Vec::new() };
        let Some(spec) = CATALOG.iter().find(|m| m.id == model_id) else { return Vec::new() };
        let total = spec.total_bytes();
        let fraction = self.board.line().and_then(|l| l.progress.fraction).unwrap_or(0.0);
        vec![Active { model_id, done: done_bytes(fraction, total), total, paused: self.pausing == Some(model_id) }]
    }
}

/// What a click on a button of a row does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Do {
    Page(page::Button),
    /// "No" to the question of a download.
    Dismiss,
}

/// A button's data: the panel, the model, the action.
struct Click {
    panel: RefAny,
    model: &'static str,
    action: Do,
}

/// A setting's data: the panel.
struct Setting {
    panel: RefAny,
}

fn button(panel: &RefAny, model: &'static str, key: &str, action: Do) -> Dom {
    Button::create(label(key))
        .with_on_click(RefAny::new(Click { panel: panel.clone(), model, action }), on_click as ButtonOnClickCallbackType)
        .dom()
        // A dot in a model's id (`qwen3-1.7b`) would read as a class in a selector.
        .with_id(AzString::from(format!("appkit-ai-{}-{key}", model.replace('.', "-")).as_str()))
}

fn size_dom(bytes: u64) -> Dom {
    let size = page::size_text(bytes);
    Dom::create_span().with_children(DomVec::from_vec(vec![text(size.number + " "), span(size.unit_key, &[])]))
}

fn row_dom(panel: &RefAny, r: &Row, asked: bool) -> Dom {
    let model = r.model_id;
    let mut lines = vec![
        Dom::create_div()
            .with_css("font-size: 14px; font-weight: 600; overflow-wrap: anywhere;")
            .with_child(span(r.name_key, &[])),
        Dom::create_div()
            .with_css("font-size: 12px; opacity: 0.75; padding-top: 2px;")
            .with_children(DomVec::from_vec(vec![span(r.role_key, &[]), text(" - ".to_string()), size_dom(r.download_bytes), text(format!(" - {}", r.licence))])),
    ];
    if let Some(key) = r.quality_key {
        lines.push(Dom::create_div().with_css("font-size: 12px; padding-top: 2px; overflow-wrap: anywhere;").with_child(span(key, &[])));
    }
    if let Some(key) = r.language_key {
        lines.push(note(key));
    }
    if let Some(key) = r.time_key {
        lines.push(Dom::create_div().with_css("font-size: 12px; padding-top: 2px;").with_child(span(key, &[])));
    }
    // How much free memory the model needs, on every row.
    let ram = format!("{} {}", r.ram_size.number, crate::l10n::t(r.ram_size.unit_key));
    lines.push(Dom::create_div().with_css("font-size: 12px; padding-top: 2px;").with_child(span("ai-ram-needs", &[("size", Arg::from(ram))])));
    let state_line = match r.state {
        RowState::Downloading { done, total, paused } => {
            let percent = if total == 0 { 0.0 } else { (done as f32 / total as f32) * 100.0 };
            let bar = ProgressBar::create(percent).with_height(azul::css::PixelValue::px(8.0)).dom().with_css("margin: 4px 0px;");
            lines.push(bar);
            let key = if paused { "ai-state-paused" } else { "ai-state-downloading" };
            Dom::create_div().with_css("font-size: 12px;").with_children(DomVec::from_vec(vec![span(key, &[]), text(format!(" {}%", percent.round() as u32))]))
        }
        RowState::Partial { done, total } => {
            let percent = if total == 0 { 0.0 } else { (done as f32 / total as f32) * 100.0 };
            Dom::create_div().with_css("font-size: 12px;").with_children(DomVec::from_vec(vec![span(r.state.key(), &[]), text(format!(" {}%", percent.round() as u32))]))
        }
        other => Dom::create_div().with_css("font-size: 12px;").with_child(span(other.key(), &[])),
    };
    lines.push(state_line);
    if let Some(n) = r.too_big {
        lines.push(Dom::create_div().with_css("font-size: 12px;").with_child(span(n.key, &[("asked", Arg::from(n.asked)), ("used", Arg::from(n.used))])));
    }
    let mut buttons = Vec::new();
    if asked {
        let name = crate::l10n::t(r.name_key);
        let size = page::size_text(r.download_bytes);
        let size = format!("{} {}", size.number, crate::l10n::t(size.unit_key));
        lines.push(Dom::create_div().with_css("padding: 6px 0px;").with_child(span("ai-download-ask", &[("name", Arg::from(name)), ("size", Arg::from(size))])));
        buttons.push(button(panel, model, "ai-button-download", Do::Page(page::Button::Download)));
        buttons.push(button(panel, model, "ai-button-cancel", Do::Dismiss));
    } else {
        // A model that needs more memory than is free keeps all its buttons: the warning above says what may happen, the person decides.
        for b in &r.buttons {
            buttons.push(button(panel, model, b.key(), Do::Page(*b)));
        }
    }
    lines.push(Dom::create_div().with_css("display: flex; flex-direction: row; gap: 8px; padding-top: 6px; flex-wrap: wrap;").with_children(DomVec::from_vec(buttons)));
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; border: 1px solid system:grid; border-radius: 6px; padding: 8px; margin: 6px 0px; min-width: 0px;")
        .with_children(DomVec::from_vec(lines))
}

/// The content of the "On-device AI" category: the intro, the models, the two settings.
#[must_use]
pub fn content(panel: &RefAny) -> Dom {
    let mut handle = panel.clone();
    let Some(p) = handle.downcast_ref::<AiPanel>() else { return Dom::create_div() };
    let store = ModelStore::at(&p.store_root);
    // A phone lists what fits it; a computer lists everything, with a warning where memory is short.
    let rows = if cfg!(any(target_os = "android", target_os = "ios")) {
        page::rows_on_phone(&store, &p.actives(), azul_localai::limits::PHONE_MODEL_BUDGET_MB)
    } else {
        page::rows(&store, &p.actives(), p.free_ram_mb)
    };
    let settings = p.settings();
    let mut children = vec![note(page::intro_key()), note("ai-page-nothing-leaves"), note("ai-page-time-phones")];
    let disk = page::size_text(store.disk_bytes());
    let disk = format!("{} {}", disk.number, crate::l10n::t(disk.unit_key));
    children.push(Dom::create_div().with_css("padding: 4px 0px; font-size: 12px;").with_child(span("ai-page-uses-disk", &[("size", Arg::from(disk))])));
    if let Some(n) = p.notice.as_ref() {
        children.push(Dom::create_div().with_id("appkit-ai-notice").with_css("padding: 6px 0px; font-size: 12px;").with_child(text_dom(n)));
    }
    for r in &rows {
        children.push(row_dom(panel, r, p.asked == Some(r.model_id)));
    }
    let setting = || RefAny::new(Setting { panel: panel.clone() });
    children.push(row(
        "ai-setting-idle",
        NumberInput::create(settings.idle_minutes as f32)
            .with_accessibility_name(label("ai-setting-idle"))
            .with_on_value_change(setting(), on_idle as NumberInputOnValueChangeCallbackType)
            .dom()
            .with_id("appkit-ai-idle"),
    ));
    children.push(row(
        "ai-setting-charging",
        CheckBox::create(settings.only_charging).with_on_toggle(setting(), on_charging as CheckBoxOnToggleCallbackType).dom().with_id("appkit-ai-charging"),
    ));
    children.push(ai_remote::section(panel));
    column("min-width: 0px;", children).with_id("appkit-ai")
}

fn failure_of(error: &StoreError) -> Failure {
    match error {
        StoreError::Cancelled => Failure::Stopped(Stop::Cancelled),
        other => Failure::Said(Text::from(Phrase::new(other.key()))),
    }
}

/// A `--sample` run starts no job: the question is answered with nothing (and closed).
fn sample_run(panel_ref: &RefAny) -> bool {
    let mut handle = panel_ref.clone();
    let Some(mut p) = handle.downcast_mut::<AiPanel>() else { return false };
    if p.sample {
        p.asked = None;
    }
    p.sample
}

/// Makes the folder of the model store when it is missing: `rwx------` whatever the umask is.
pub(crate) fn make_store_root(root: &std::path::Path) -> std::io::Result<()> {
    azul_storage::durable::create_private_dirs(root)
}

fn start_download(panel_ref: &RefAny, info: &mut CallbackInfo, spec: &'static ModelSpec) {
    if sample_run(panel_ref) {
        return;
    }
    // The person asked, saw the size and the sentence that nothing leaves the device, and pressed Download: this is that handler.
    let consent = Consent::given_for(spec);
    let (board, root) = {
        let mut handle = panel_ref.clone();
        let Some(p) = handle.downcast_ref::<AiPanel>() else { return };
        (p.board.clone(), p.store_root.clone())
    };
    let name = crate::l10n::t(spec.name_key);
    let id = job_ui::spawn(
        info,
        panel_ref,
        &board,
        Spec { verb: "ai-job-downloading", subject: &name, budget: None },
        move |token| {
            drop(make_store_root(&root));
            let free = match free_space(&root) {
                Cap::Known(bytes) => Some(bytes),
                Cap::Unknown(_) => None,
            };
            let store = ModelStore::at(&root);
            let transport = AzulTransport::foreign(USER_AGENT);
            let fetch = TransportFetch::new(&transport);
            let progress = |p: Progress| {
                let fraction = if p.total == 0 { 0.0 } else { p.done as f32 / p.total as f32 };
                token.progress(fraction, "");
            };
            store.download(spec, &consent, free, &fetch, &progress, &|| token.is_cancelled()).map(|()| Done::Downloaded).map_err(|e| failure_of(&e))
        },
        on_done,
        None,
    );
    let mut handle = panel_ref.clone();
    if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
        p.running = Some((id, spec.id));
        p.pausing = None;
        p.cancelling = None;
        p.asked = None;
        p.notice = None;
    };
}

fn start_check(panel_ref: &RefAny, info: &mut CallbackInfo, spec: &'static ModelSpec) {
    if sample_run(panel_ref) {
        return;
    }
    let (board, root) = {
        let mut handle = panel_ref.clone();
        let Some(p) = handle.downcast_ref::<AiPanel>() else { return };
        (p.board.clone(), p.store_root.clone())
    };
    let name = crate::l10n::t(spec.name_key);
    let id = job_ui::spawn(
        info,
        panel_ref,
        &board,
        Spec { verb: "ai-job-checking", subject: &name, budget: None },
        move |_token| ModelStore::at(&root).verify_all(spec).map(|()| Done::Checked).map_err(|e| failure_of(&e)),
        on_done,
        None,
    );
    let mut handle = panel_ref.clone();
    if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
        p.running = Some((id, spec.id));
        p.notice = None;
    };
}

extern "C" fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((panel_ref, model, action)) = data.downcast_ref::<Click>().map(|c| (c.panel.clone(), c.model, c.action)) else {
        return Update::DoNothing;
    };
    // A button of a row is about the row's model, also one that is offered no more; the question of a download is the catalog's.
    let spec = match action {
        Do::Page(button) => page::pressed(model, button),
        Do::Dismiss => azul_localai::catalog::find(model),
    };
    let Some(spec) = spec else { return Update::DoNothing };
    let mut handle = panel_ref.clone();
    let (busy, asked, running) = match handle.downcast_ref::<AiPanel>() {
        Some(p) => (p.running.is_some(), p.asked, p.running),
        None => return Update::DoNothing,
    };
    let say_busy = |panel: &mut RefAny| {
        if let Some(mut p) = panel.downcast_mut::<AiPanel>() {
            p.notice = Some(Text::from(Phrase::new("ai-note-one-download")));
        }
    };
    match action {
        Do::Dismiss => {
            if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
                p.asked = None;
            }
        }
        Do::Page(page::Button::Download) => {
            if asked == Some(model) {
                if busy {
                    say_busy(&mut handle);
                } else {
                    start_download(&panel_ref, &mut info, spec);
                }
            } else if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
                // Once: show the size and ask.
                p.asked = Some(model);
                p.notice = None;
            }
        }
        // A resume goes on with a download the person asked for already.
        Do::Page(page::Button::Resume) => {
            if busy {
                say_busy(&mut handle);
            } else {
                start_download(&panel_ref, &mut info, spec);
            }
        }
        Do::Page(page::Button::Pause) => {
            if let Some((id, running_model)) = running.filter(|(_, m)| *m == model) {
                let board = handle.downcast_ref::<AiPanel>().map(|p| p.board.clone());
                if let (Some(board), Some(mut p)) = (board, handle.downcast_mut::<AiPanel>()) {
                    p.pausing = Some(running_model);
                    drop(p);
                    board.cancel(id);
                }
            }
        }
        Do::Page(page::Button::Cancel) => {
            if let Some((id, running_model)) = running.filter(|(_, m)| *m == model) {
                let board = handle.downcast_ref::<AiPanel>().map(|p| p.board.clone());
                if let (Some(board), Some(mut p)) = (board, handle.downcast_mut::<AiPanel>()) {
                    p.cancelling = Some(running_model);
                    drop(p);
                    board.cancel(id);
                }
            }
        }
        Do::Page(page::Button::Check) => {
            if busy {
                say_busy(&mut handle);
            } else {
                start_check(&panel_ref, &mut info, spec);
            }
        }
        Do::Page(page::Button::Delete) => {
            // Removing the files of one model is a few unlinks; no hashing, no waiting.
            if let Some(mut p) = handle.downcast_mut::<AiPanel>() {
                if let Some(let_go) = p.let_go.as_ref() {
                    let_go();
                }
                if let Err(e) = ModelStore::at(&p.store_root).delete(spec) {
                    p.notice = Some(Text::from(Phrase::new(e.key())));
                }
            }
        }
    }
    Update::RefreshDom
}

/// A job ended: a download, a check.
extern "C" fn on_done(mut panel: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(board) = panel.downcast_ref::<AiPanel>().map(|p| p.board.clone()) else { return Update::DoNothing };
    let Some((id, outcome)) = job_ui::finished::<Done>(&mut msg, &board) else { return Update::DoNothing };
    let Some(mut p) = panel.downcast_mut::<AiPanel>() else { return Update::DoNothing };
    let model = match p.running {
        Some((running, model)) if running == id => Some(model),
        _ => None,
    };
    if model.is_some() {
        p.running = None;
    }
    let cancelled = model.is_some() && p.cancelling == model;
    p.pausing = None;
    p.cancelling = None;
    match outcome {
        Outcome::Done(Done::Checked) => p.notice = Some(Text::from(Phrase::new("ai-note-checked"))),
        Outcome::Done(Done::Downloaded) => p.notice = None,
        Outcome::Stopped(_) => {
            if cancelled {
                if let Some(spec) = CATALOG.iter().find(|m| Some(m.id) == model) {
                    // What a cancelled download had fetched goes; a few unlinks.
                    drop(ModelStore::at(&p.store_root).delete(spec));
                }
            }
        }
        Outcome::Failed(text) => p.notice = Some(text),
    }
    Update::RefreshDom
}

extern "C" fn on_idle(mut data: RefAny, mut info: CallbackInfo, state: NumberInputState) -> Update {
    let Some(panel_ref) = data.downcast_ref::<Setting>().map(|s| s.panel.clone()) else { return Update::DoNothing };
    let mut handle = panel_ref.clone();
    let Some(kit) = handle.downcast_ref::<AiPanel>().map(|p| p.kit.clone()) else { return Update::DoNothing };
    // A number the field cannot say as a count of minutes is held in range by `Settings::read` when the settings are read.
    let minutes = if state.number.is_finite() && state.number >= 0.0 { state.number.round() as u32 } else { 0 };
    set_value(&kit, &mut info, KEY_IDLE_MINUTES, &minutes.to_string());
    Update::RefreshDom
}

extern "C" fn on_charging(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    let Some(panel_ref) = data.downcast_ref::<Setting>().map(|s| s.panel.clone()) else { return Update::DoNothing };
    let mut handle = panel_ref.clone();
    let Some(kit) = handle.downcast_ref::<AiPanel>().map(|p| p.kit.clone()) else { return Update::DoNothing };
    set_value(&kit, &mut info, KEY_ONLY_CHARGING, if state.checked { "true" } else { "false" });
    Update::RefreshDom
}

/// The row of a phrase, for an app that shows a notice of the page elsewhere.
#[must_use]
pub fn phrase(key: &str) -> Dom {
    phrase_dom(&Phrase::new(key))
}

#[cfg(test)]
#[path = "ai_page_free_ram_test.rs"]
mod free_ram_test;
