//! Settings > Agents: who answers a question about the code (exploration) and who proposes a change (editing), with which model, for how long
//! and at what cost, and "Test", which asks once and says who answered and how fast.
//!
//! The rows are the fields of `agent_settings` ([`FIELDS`](crate::agent_settings::FIELDS)); this draws them and hands what is chosen or typed
//! to [`AgentSettings::set`](crate::agent_settings::AgentSettings::set). What cannot be used is told under its row and changes nothing; what is
//! used is in effect for the next question, and in the settings file. A key that was pasted where its name belongs is refused, taken out of
//! the field, and kept nowhere.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, ComboBoxOnSelectCallbackType, ComboBoxOnTextInputCallbackType, DropDownOnChoiceChangeCallbackType,
        TextInputOnFocusLostCallbackType, TextInputOnTextInputCallbackType, WriteBackCallbackType,
    },
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{Button, ComboBox, ComboBoxState, DropDown, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{label, t, t_args, Arg},
    ui as kit,
};

use crate::{
    agent_backend::{run_task, AgentError, Backend, BackendKind, Control, Request, Task, WallClock},
    agent_limits::Limits,
    agent_pool::Factory,
    agent_settings::{self, fields_for, presets, test_report, test_request, FieldKind, FieldSpec, Problem, ProblemKind, TestReport, GLOBALS, KEY_PREFIX},
    ids, AppState,
};

/// The category of the settings page (its place in the list the kit is given at the start).
pub const CATEGORY: usize = 2;
/// The tasks the window gives to an agent, in the order they are shown.
pub static SHOWN: [Task; 2] = [Task::Exploration, Task::Editing];
/// The rows everybody needs; the others are behind "More settings".
static MAIN: [&str; 5] = ["backend", "model", "key", "timeout", "budget"];

const FIELD: &str = "flex-grow: 1; min-width: 0px; max-width: 320px;";
const NUMBER: &str = "width: 96px; flex-grow: 0; flex-shrink: 0;";

/// The try of a task's settings that "Test" started.
#[derive(Debug, Clone, PartialEq)]
pub enum Trial {
    /// The agent was asked; the number tells a late answer from the one that is waited for.
    Asked(u64),
    Done(TestReport),
}

/// Ends the agent a "Test" started when nobody waits for its answer any more (another row was chosen, Cancel, the window closed).
#[derive(Debug, Default)]
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// What the page keeps beside the settings themselves.
#[derive(Debug, Default)]
pub struct Page {
    /// What is wrong with what was typed last, by task (`None`: a setting of all agents) and row.
    problems: BTreeMap<(Option<Task>, &'static str), Problem>,
    /// What was typed and is not in use (a number that is none, an address that is none), so that the field still shows it.
    typed: BTreeMap<(Option<Task>, &'static str), String>,
    trials: BTreeMap<Task, Trial>,
    /// The tests that run, one of a task at most.
    running: BTreeMap<Task, Stop>,
    more: bool,
    asked: u64,
}

impl Page {
    /// The page as it is after Cancel: nothing typed, nothing tried. The count of the tests goes on, so that the late answer of one from before
    /// is not taken for the next one's.
    #[must_use]
    pub fn after_cancel(&self) -> Self {
        Self { asked: self.asked, more: self.more, ..Self::default() }
    }

    /// How the try of `task` stands.
    #[must_use]
    pub fn trial(&self, task: Task) -> Option<&Trial> {
        self.trials.get(&task)
    }

    /// The rows behind "More settings" are shown.
    #[must_use]
    pub fn shows_more(&self) -> bool {
        self.more
    }
}

/// Which row a control is.
#[derive(Clone)]
struct RowTag {
    app: RefAny,
    task: Option<Task>,
    key: &'static str,
}

/// The settings file's key of a row.
#[must_use]
pub fn value_key(task: Task, field: &str) -> String {
    format!("{KEY_PREFIX}{}-{field}", task.key())
}

/// The backends that are offered: what answers for real, and the scripted one only where it is chosen already.
#[must_use]
pub fn offered(current: BackendKind) -> Vec<BackendKind> {
    BackendKind::ALL.into_iter().filter(|k| *k != BackendKind::Mock || current == BackendKind::Mock).collect()
}

/// A problem in the reviewer's words, under the name the row has on the screen.
#[must_use]
pub fn problem_words(problem: &Problem, row: &str) -> String {
    let args: Vec<(&str, Arg)> =
        problem.l10n_args().into_iter().map(|(k, v)| (k, Arg::from(if k == "field" { t(row) } else { v }))).collect();
    t_args(problem.l10n_key(), &args)
}

/// What a try came to: who answered, how fast and with what; or why nobody did.
#[must_use]
pub fn trial_words(trial: &Trial) -> String {
    match trial {
        Trial::Asked(_) => t("azreview-agent-test-asked"),
        Trial::Done(report) => match &report.error {
            None => t_args(
                "azreview-agent-test-ok",
                &[
                    ("who", Arg::from(t(report.identity.kind.label()))),
                    ("seconds", Arg::from(format!("{:.1}", report.latency_ms as f64 / 1_000.0))),
                    ("words", Arg::from(report.first_words.clone())),
                ],
            ),
            Some(error) => {
                let args: Vec<(&str, Arg)> = error.l10n_args().into_iter().map(|(k, v)| (k, Arg::from(v))).collect();
                t_args(error.l10n_key(), &args)
            }
        },
    }
}

// ==== what a change does ====

impl AppState {
    /// A row of the agents' settings was changed to `value`. The settings file's rows that are different now (none: it cannot be used, and
    /// the page says why). `task`: `None` for a setting of all agents.
    pub fn set_agent_row(&mut self, task: Option<Task>, key: &'static str, value: &str) -> Vec<(String, String)> {
        let (before, kept) = (self.hub.settings.clone(), self.hub.saved.to_values());
        let at = (task, key);
        // the file's settings beside the ones in effect: a switch of this run (`--agent`) names a backend that is nobody's choice for good, and
        // what is typed for that one (its key, its model) is not for the one the file names
        let same_backend = task.is_none_or(|task| self.hub.saved.task(task).backend == self.hub.settings.task(task).backend);
        if same_backend || matches!(key, "backend" | "timeout" | "max-tokens" | "budget" | "max-turns") {
            let _same = self.hub.saved.set_row(task, key, value);
        }
        let answer = self.hub.settings.set_row(task, key, value);
        if let (Some(task), true) = (task, key == "backend" && answer.is_ok()) {
            self.hub.settings.tasks.insert(task, self.hub.saved.task(task));
            // what was typed for the service before is not for this one
            self.hub.page.typed.retain(|(of, _), _| *of != Some(task));
            self.hub.page.problems.retain(|(of, _), _| *of != Some(task));
        }
        self.hub.page.typed.remove(&at);
        self.hub.page.problems.remove(&at);
        match answer {
            Ok(note) => {
                if let Some(note) = note {
                    self.hub.page.problems.insert(at, note);
                }
            }
            Err(problem) => {
                // what may be a key is not kept, not even to be shown again
                if !matches!(problem.kind, ProblemKind::KeyLooksLikeSecret | ProblemKind::KeyRefInvalid) {
                    self.hub.page.typed.insert(at, crate::agent_limits::cap_chars(value, 200).0);
                }
                self.hub.page.problems.insert(at, problem);
            }
        }
        let rows = self.hub.saved.to_values().into_iter().filter(|(k, v)| kept.get(k) != Some(v)).collect();
        if self.hub.settings == before {
            // (a field that is left as it was changes nothing, and the test that runs goes on)
            return rows;
        }
        if let Some(task) = task {
            // an answer of the settings before says nothing about these
            self.hub.page.trials.remove(&task);
            self.hub.page.running.remove(&task);
        }
        self.hub.settings_changed();
        rows
    }

    /// "Test" of `task`: what a thread asks with. A test of it that still runs is ended.
    pub fn begin_agent_test(&mut self, task: Task) -> TestJob {
        self.hub.page.asked += 1;
        let number = self.hub.page.asked;
        self.hub.page.trials.insert(task, Trial::Asked(number));
        let stop = Arc::new(AtomicBool::new(false));
        self.hub.page.running.insert(task, Stop(stop.clone()));
        let language = crate::voice::language_of(&self.kit);
        let (limits, make) = self.hub.for_test(task);
        TestJob { number, request: test_request(&language), limits, make, stop }
    }

    /// The answer of a test came; whether it is the one that is waited for.
    pub fn end_agent_test(&mut self, task: Task, number: u64, report: TestReport) -> bool {
        if self.hub.page.trials.get(&task) != Some(&Trial::Asked(number)) {
            return false;
        }
        self.hub.page.running.remove(&task);
        self.hub.page.trials.insert(task, Trial::Done(report));
        true
    }
}

fn change(tag: &RowTag, info: &mut CallbackInfo, value: &str) {
    let mut app = tag.app.clone();
    let changed = app.downcast_mut::<AppState>().map(|mut s| (s.set_agent_row(tag.task, tag.key, value), s.kit.clone()));
    if let Some((rows, kit_ref)) = changed {
        for (key, value) in rows {
            kit::set_value(&kit_ref, info, &key, &value);
        }
    }
}

// ==== the page ====

/// The sections of Settings > Agents: one for each task, then what holds for all agents.
#[must_use]
pub fn settings_sections(s: &AppState, app: &RefAny) -> Vec<kit::AppSection> {
    let mut out: Vec<kit::AppSection> = SHOWN
        .iter()
        .map(|task| kit::AppSection { category: CATEGORY, title: t(task.spec().label), content: task_rows(s, app, *task) })
        .collect();
    let mut all = Dom::create_div().with_css("display: flex; flex-direction: column;");
    let more = s.hub.page.more;
    if more {
        for spec in &GLOBALS {
            let value = if spec.key == agent_settings::KEY_MAX_CONCURRENT { s.hub.settings.max_concurrent.to_string() } else { s.hub.settings.limit_scale.to_string() };
            let tag = RowTag { app: app.clone(), task: None, key: spec.key };
            add_row(&mut all, s, None, spec.key, spec.label, spec.hint, text_field(&tag, spec.label, &shown(s, None, spec.key, value), NUMBER));
        }
    }
    all.add_child(
        Button::create(label(if more { "azreview-agent-less" } else { "azreview-agent-more" }))
            .with_on_click(app.clone(), on_more as ButtonOnClickCallbackType)
            .dom()
            .with_id(ids::AGENT_MORE)
            .with_css("align-self: flex-start; margin-top: 6px;"),
    );
    out.push(kit::AppSection { category: CATEGORY, title: t("azreview-agent-all"), content: all });
    out
}

/// What a field shows: what was typed and is not in use, else what is.
fn shown(s: &AppState, task: Option<Task>, key: &'static str, value: String) -> String {
    s.hub.page.typed.get(&(task, key)).cloned().unwrap_or(value)
}

fn task_rows(s: &AppState, app: &RefAny, task: Task) -> Dom {
    let now = s.hub.settings.task(task);
    let mut rows = Dom::create_div().with_css("display: flex; flex-direction: column;");
    for spec in fields_for(now.backend) {
        if !MAIN.contains(&spec.key) && !s.hub.page.more {
            continue;
        }
        let value = shown(s, Some(task), spec.key, s.hub.settings.get(task, spec.key).unwrap_or_default());
        let tag = RowTag { app: app.clone(), task: Some(task), key: spec.key };
        add_row(&mut rows, s, Some(task), spec.key, spec.label, spec.hint, control(spec, &tag, now.backend, &value));
    }
    let trial = s.hub.page.trial(task);
    let asked = matches!(trial, Some(Trial::Asked(_)));
    let mut test = Button::create(label("azreview-agent-test"))
        .with_on_click(RefAny::new(RowTag { app: app.clone(), task: Some(task), key: "backend" }), on_test as ButtonOnClickCallbackType);
    if asked {
        test = test.with_disabled(label("azreview-agent-test-asked"));
    }
    let mut line = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; flex-wrap: wrap; gap: 10px; padding-top: 6px;")
        .with_child(
            test.dom()
                .with_id(AzString::from(format!("__azreview_agent-test-{}", task.key())))
                .with_accessibility_name(AzString::from(t_args("azreview-agent-test-name", &[("task", Arg::from(t(task.spec().label)))]))),
        );
    if let Some(trial) = trial {
        let failed = matches!(trial, Trial::Done(r) if !r.ok);
        line.add_child(
            Dom::create_span_with_text(trial_words(trial).as_str())
                .with_id(AzString::from(format!("__azreview_agent-result-{}", task.key())))
                .with_css(if failed { "font-size: 12px; color: system:danger;" } else { "font-size: 12px; color: system:secondary-text;" }),
        );
    }
    rows.add_child(line);
    rows
}

fn add_row(rows: &mut Dom, s: &AppState, task: Option<Task>, key: &'static str, name: &str, hint: &str, control: Dom) {
    rows.add_child(crate::ui::with_tip(kit::row(name, control), &label(hint)));
    if let Some(problem) = s.hub.page.problems.get(&(task, key)) {
        rows.add_child(
            Dom::create_span_with_text(problem_words(problem, name).as_str())
                .with_id(AzString::from(format!("__azreview_agent-problem-{}-{key}", task.map_or("all", Task::key))))
                .with_css("font-size: 12px; color: system:danger; padding: 0px 0px 4px 0px;"),
        );
    }
}

fn words(names: &[String]) -> StringVec {
    names.iter().map(|n| AzString::from(n.as_str())).collect::<Vec<_>>().into()
}

fn control(spec: &FieldSpec, tag: &RowTag, backend: BackendKind, value: &str) -> Dom {
    let id = AzString::from(format!("__azreview_agent-{}-{}", tag.task.map_or("all", Task::key), spec.key));
    match spec.kind {
        FieldKind::Backend => {
            let kinds = offered(backend);
            DropDown::create(words(&kinds.iter().map(|k| t(k.label())).collect::<Vec<_>>()))
                .with_selected(kinds.iter().position(|k| *k == backend).unwrap_or(0))
                .with_accessibility_name(label(spec.label))
                .with_on_choice_change(RefAny::new(tag.clone()), on_backend as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(id)
        }
        FieldKind::Model => ComboBox::create_with_items(words(&presets(backend).iter().map(|m| (*m).to_string()).collect::<Vec<_>>()))
            .with_text(AzString::from(value))
            .with_placeholder(label("azreview-agent-model-default"))
            .with_accessibility_name(label(spec.label))
            .with_on_select(RefAny::new(tag.clone()), on_model as ComboBoxOnSelectCallbackType)
            .with_on_text_input(RefAny::new(tag.clone()), on_model_typed as ComboBoxOnTextInputCallbackType)
            .dom()
            .with_id(id)
            .with_css("width: 240px;"),
        FieldKind::Choice(choices) => {
            let mut names = vec![t("azreview-agent-effort-default")];
            names.extend(choices.iter().map(|c| (*c).to_string()));
            DropDown::create(words(&names))
                .with_selected(choices.iter().position(|c| *c == value).map_or(0, |i| i + 1))
                .with_accessibility_name(label(spec.label))
                .with_on_choice_change(RefAny::new(tag.clone()), on_effort as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(id)
        }
        FieldKind::Number { .. } => text_field(tag, spec.label, value, NUMBER),
        FieldKind::KeyRef | FieldKind::Program | FieldKind::Url | FieldKind::Args => text_field(tag, spec.label, value, FIELD),
    }
}

fn text_field(tag: &RowTag, name: &str, value: &str, css: &str) -> Dom {
    TextInput::create()
        .with_text(AzString::from(value))
        .with_accessibility_name(label(name))
        .with_on_text_input(RefAny::new(tag.clone()), on_typed as TextInputOnTextInputCallbackType)
        .with_on_focus_lost(RefAny::new(tag.clone()), on_left as TextInputOnFocusLostCallbackType)
        .dom()
        .with_id(AzString::from(format!("__azreview_agent-{}-{}", tag.task.map_or("all", Task::key), tag.key)))
        .with_css(css)
}

// ==== the keys ====

fn tag_of(data: &mut RefAny) -> Option<RowTag> {
    data.downcast_ref::<RowTag>().map(|tag| tag.clone())
}

extern "C" fn on_backend(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some(tag) = tag_of(&mut data) else {
        return Update::DoNothing;
    };
    let mut app = tag.app.clone();
    let chosen = app.downcast_ref::<AppState>().and_then(|s| offered(s.hub.settings.task(tag.task?).backend).get(index).copied());
    if let Some(kind) = chosen {
        change(&tag, &mut info, kind.key());
    }
    Update::RefreshDom
}

extern "C" fn on_effort(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    if let Some(tag) = tag_of(&mut data) {
        let word = index.checked_sub(1).and_then(|i| agent_settings::EFFORTS.get(i)).copied().unwrap_or("");
        change(&tag, &mut info, word);
    }
    Update::RefreshDom
}

extern "C" fn on_model(mut data: RefAny, mut info: CallbackInfo, state: ComboBoxState) -> Update {
    if let Some(tag) = tag_of(&mut data) {
        change(&tag, &mut info, state.text.as_str());
    }
    Update::RefreshDom
}

/// (the field keeps the keyboard: the window is built again when it is left)
extern "C" fn on_model_typed(mut data: RefAny, mut info: CallbackInfo, state: ComboBoxState) -> Update {
    if let Some(tag) = tag_of(&mut data) {
        change(&tag, &mut info, state.text.as_str());
    }
    Update::DoNothing
}

/// A program's path counts at every key, so that it is not lost when the window closes; everything else is looked at when the field is left
/// (half a number, half an argument is not what was meant).
extern "C" fn on_typed(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(tag) = tag_of(&mut data) {
        if tag.key == "program" {
            change(&tag, &mut info, state.get_text().as_str());
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

extern "C" fn on_left(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    if let Some(tag) = tag_of(&mut data) {
        change(&tag, &mut info, state.get_text().as_str());
    }
    Update::RefreshDom
}

extern "C" fn on_more(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<AppState>() {
        s.hub.page.more = !s.hub.page.more;
    }
    Update::RefreshDom
}

// ==== the test ====

/// What the thread of a "Test" is given.
pub struct TestJob {
    /// Tells its answer from a late one.
    pub number: u64,
    pub request: Request,
    pub limits: Limits,
    pub make: Factory,
    /// Set when nobody waits for the answer.
    pub stop: Arc<AtomicBool>,
}

struct TestInit {
    task: Task,
    job: Option<TestJob>,
}

struct TestDone {
    task: Task,
    number: u64,
    report: TestReport,
}

/// "Test": the agent is asked one small question, on a thread.
extern "C" fn on_test(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(RowTag { app, task: Some(task), .. }) = tag_of(&mut data) else {
        return Update::DoNothing;
    };
    let mut handle = app.clone();
    let job = handle.downcast_mut::<AppState>().map(|mut s| s.begin_agent_test(task));
    let Some(job) = job else {
        return Update::DoNothing;
    };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(TestInit { task, job: Some(job) }), app, test_worker));
    Update::RefreshDom
}

/// Asks, with the clock of the task's own time limit, and says what came of it. (An agent that panics is an answer too.)
#[must_use]
pub fn try_agent(request: &Request, limits: &Limits, make: Factory, stop: &AtomicBool) -> TestReport {
    let mut asked = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut backend: Box<dyn Backend> = make()?;
        asked = Some(backend.identity());
        let mut clock = WallClock::new();
        run_task(backend.as_mut(), request, limits, &mut Control::new(&mut clock, &|| stop.load(Ordering::Relaxed)))
    }))
    .unwrap_or_else(|_| Err(AgentError::Unsupported { why: "the agent stopped unexpectedly".to_string() }));
    let asked = asked.unwrap_or(crate::agent_backend::Identity { kind: BackendKind::ClaudePrint, model: String::new() });
    test_report(&result, &asked)
}

extern "C" fn test_worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((task, job)) = init.downcast_mut::<TestInit>().and_then(|mut i| Some((i.task, i.job.take()?))) else {
        return;
    };
    let number = job.number;
    let report = try_agent(&job.request, &job.limits, job.make, &job.stop);
    println!("AZREVIEW_AGENT_TEST {} {} {} ms", task.key(), if report.ok { "ok" } else { "failed" }, report.latency_ms);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_tested as WriteBackCallbackType,
        RefAny::new(Some(TestDone { task, number, report })),
    )));
}

extern "C" fn on_tested(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(done) = msg.downcast_mut::<Option<TestDone>>().and_then(|mut m| m.take()) else {
        return Update::DoNothing;
    };
    let shown = app.downcast_mut::<AppState>().is_some_and(|mut s| s.end_agent_test(done.task, done.number, done.report));
    if shown {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

#[cfg(test)]
#[path = "agent_settings_ui_test.rs"]
mod agent_settings_ui_test;
