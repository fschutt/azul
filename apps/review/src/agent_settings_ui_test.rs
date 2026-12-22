//! Settings > Agents without a window: what a change does to the settings and to the file, what a wrong one does, that a key is kept nowhere,
//! and what "Test" comes to.

use azul::{prelude::*, str::String as AzString};

use super::*;
use crate::{agent_mock::MockBackend, lib_test::app_with_file, model::Semantic};

fn nodes(dom: &Dom) -> Vec<&Dom> {
    let mut out = vec![dom];
    for child in dom.children.as_slice() {
        out.extend(nodes(child));
    }
    out
}

fn page(s: &AppState) -> Dom {
    let app = RefAny::new(0u8);
    let mut all = Dom::create_div();
    for section in settings_sections(s, &app) {
        assert_eq!(section.category, CATEGORY);
        assert!(!section.title.is_empty());
        all.add_child(section.content);
    }
    all
}

fn has_id(dom: &Dom, id: &str) -> bool {
    nodes(dom).into_iter().any(|n| n.root.has_id(AzString::from(id)))
}

fn texts(dom: &Dom) -> Vec<String> {
    nodes(dom).into_iter().filter_map(|n| n.root.node_type.get_text().into_option()).map(|t| t.as_str().to_string()).collect()
}

fn keys(rows: &[(String, String)]) -> Vec<&str> {
    rows.iter().map(|(k, _)| k.as_str()).collect()
}

#[test]
fn both_tasks_are_there_and_the_rare_rows_only_when_they_are_asked_for() {
    let _words = crate::l10n::in_english();
    let mut s = app_with_file();
    let dom = page(&s);
    for id in ["__azreview_agent-exploration-backend", "__azreview_agent-editing-backend", "__azreview_agent-editing-model", "__azreview_agent-editing-key", "__azreview_agent-test-editing", "__azreview_agent-more"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "__azreview_agent-editing-args") && !has_id(&dom, "__azreview_agent-all-agent-max-concurrent"));
    s.hub.page.more = true;
    let dom = page(&s);
    assert!(has_id(&dom, "__azreview_agent-editing-args") && has_id(&dom, "__azreview_agent-all-agent-max-concurrent"));
    assert!(!has_id(&dom, "__azreview_agent-editing-base-url"), "Claude Code has no address: a row that does nothing is not shown");
}

#[test]
fn the_scripted_backend_is_offered_only_where_it_is_chosen() {
    assert!(!offered(BackendKind::ClaudePrint).contains(&BackendKind::Mock));
    assert!(offered(BackendKind::Mock).contains(&BackendKind::Mock));
}

#[test]
fn a_change_holds_for_the_next_question_and_is_what_the_file_keeps() {
    let mut s = app_with_file();
    let rows = s.set_agent_row(Some(Task::Editing), "backend", "anthropic-api");
    assert_eq!(s.hub.settings.task(Task::Editing).backend, BackendKind::AnthropicApi);
    assert_eq!(s.hub.settings.task(Task::Exploration).backend, BackendKind::ClaudePrint, "each task has its own");
    let changed = keys(&rows);
    assert!(changed.contains(&"agent-editing-backend") && changed.contains(&"agent-editing-model"), "the model of the old backend means nothing on the new one: {changed:?}");
    assert!(changed.iter().all(|k| k.starts_with("agent-editing-")), "{changed:?}");
    let values = rows.into_iter().collect();
    let (read, problems) = agent_settings::AgentSettings::from_values(&values);
    assert_eq!((read.task(Task::Editing), problems.len()), (s.hub.settings.task(Task::Editing), 0));
    assert!(s.set_agent_row(Some(Task::Editing), "backend", "anthropic-api").is_empty(), "nothing changed, nothing is written");
    // how many work at once, and how large the limits are
    assert_eq!(keys(&s.set_agent_row(None, agent_settings::KEY_MAX_CONCURRENT, "5")), vec![agent_settings::KEY_MAX_CONCURRENT]);
    assert_eq!(s.hub.pool.cap(), 5);
    s.set_agent_row(None, agent_settings::KEY_LIMIT_SCALE, "2");
    assert_eq!(s.hub.for_test(Task::Editing).0, Limits::default().scaled(2));
}

#[test]
fn a_value_that_cannot_be_used_is_told_and_changes_nothing() {
    let _words = crate::l10n::in_english();
    let mut s = app_with_file();
    let before = s.hub.settings.clone();
    assert!(s.set_agent_row(Some(Task::Editing), "timeout", "soon").is_empty());
    assert_eq!(s.hub.settings, before);
    let dom = page(&s);
    assert!(has_id(&dom, "__azreview_agent-problem-editing-timeout") && !has_id(&dom, "__azreview_agent-problem-exploration-timeout"));
    let told = texts(&dom);
    assert!(told.iter().any(|t| t.starts_with("Timeout (seconds)") && t.contains("soon")), "under the name of the row: {told:?}");
    // held to what a person can mean: used, and said
    let rows = s.set_agent_row(Some(Task::Editing), "timeout", "999999");
    assert_eq!(rows, vec![(value_key(Task::Editing, "timeout"), "1800".to_string())]);
    assert!(has_id(&page(&s), "__azreview_agent-problem-editing-timeout"));
    s.set_agent_row(Some(Task::Editing), "timeout", "60");
    assert!(!has_id(&page(&s), "__azreview_agent-problem-editing-timeout"), "a value that is fine takes the word away");
    assert!(s.set_agent_row(None, agent_settings::KEY_MAX_CONCURRENT, "many").is_empty());
    assert!(!s.hub.page.problems.is_empty());
}

#[test]
fn a_key_that_is_pasted_is_refused_and_kept_nowhere() {
    let _words = crate::l10n::in_english();
    let mut s = app_with_file();
    let pasted = format!("sk-{}", "a1b2".repeat(12));
    let rows = s.set_agent_row(Some(Task::Exploration), "key", &pasted);
    assert!(rows.is_empty(), "nothing goes to the file");
    let kept = format!("{:?} {:?}", s.hub.settings, s.hub.page);
    assert!(!kept.contains("a1b2a1b2"), "{kept}");
    let dom = page(&s);
    assert!(has_id(&dom, "__azreview_agent-problem-exploration-key"));
    assert!(!texts(&dom).iter().any(|t| t.contains("a1b2a1b2")), "nor is it on the screen");
    let rows = s.set_agent_row(Some(Task::Exploration), "key", "env:ANTHROPIC_API_KEY");
    assert_eq!(rows, vec![("agent-exploration-key".to_string(), "env:ANTHROPIC_API_KEY".to_string())]);
}

#[test]
fn a_test_says_who_answered_and_an_answer_that_is_late_says_nothing() {
    let _words = crate::l10n::in_english();
    let mut s = app_with_file();
    s.set_agent_row(Some(Task::Editing), "backend", "mock");
    let first = s.begin_agent_test(Task::Editing);
    let job = s.begin_agent_test(Task::Editing);
    let number = job.number;
    let ended = |stop: &AtomicBool| stop.load(Ordering::Relaxed);
    assert!(ended(&first.stop) && !ended(&job.stop), "one at a time: the agent of the one before is stopped");
    assert_eq!(s.hub.page.trial(Task::Editing), Some(&Trial::Asked(number)));
    // a field that is left as it was
    assert!(s.set_agent_row(Some(Task::Editing), "timeout", &s.hub.settings.task(Task::Editing).timeout_secs.to_string()).is_empty());
    assert_eq!(s.hub.page.trial(Task::Editing), Some(&Trial::Asked(number)), "changes nothing, and its answer is still waited for");
    let report = try_agent(&job.request, &job.limits, job.make, &job.stop);
    assert!(report.ok, "{report:?}");
    assert!(!s.end_agent_test(Task::Editing, first.number, report.clone()), "the answer of the test before");
    assert!(s.end_agent_test(Task::Editing, number, report.clone()));
    let words = trial_words(&Trial::Done(report.clone()));
    assert!(words.starts_with("Mock (scripted) answered in "), "{words}");
    assert!(has_id(&page(&s), "__azreview_agent-result-editing"));
    // other settings: what the old ones answered is no answer about them
    s.set_agent_row(Some(Task::Editing), "timeout", "61");
    assert_eq!(s.hub.page.trial(Task::Editing), None);
    assert!(!s.end_agent_test(Task::Editing, number, report.clone()));
    // a test that runs is stopped by another setting, and by Cancel; its answer is not taken for the next one's
    let running = s.begin_agent_test(Task::Editing);
    s.set_agent_row(Some(Task::Editing), "timeout", "62");
    assert!(ended(&running.stop));
    let running = s.begin_agent_test(Task::Editing);
    let file = s.hub.saved.to_values();
    s.hub.reload(&file);
    assert!(ended(&running.stop));
    let next = s.begin_agent_test(Task::Editing);
    assert!(next.number > running.number);
    assert!(!s.end_agent_test(Task::Editing, running.number, report));
}

#[test]
fn another_service_gets_nothing_of_the_one_before() {
    let mut s = app_with_file();
    let row = |s: &mut AppState, key: &'static str, value: &str| s.set_agent_row(Some(Task::Editing), key, value);
    row(&mut s, "backend", "anthropic-api");
    row(&mut s, "key", "env:ANTHROPIC_API_KEY");
    row(&mut s, "base-url", "https://proxy.example.com");
    row(&mut s, "program", "/opt/claude");
    row(&mut s, "args", "--verbose");
    row(&mut s, "timeout", "never");
    let rows = row(&mut s, "backend", "gemini-api");
    let now = s.hub.settings.task(Task::Editing);
    assert_eq!((now.key.as_str(), now.base_url.as_str(), now.program.as_str(), now.extra_args.as_str()), ("", "", "", ""));
    assert!(rows.contains(&("agent-editing-key".to_string(), String::new())) && rows.contains(&("agent-editing-base-url".to_string(), String::new())), "in the file too: {rows:?}");
    assert!(s.hub.page.typed.is_empty() && s.hub.page.problems.is_empty());
}

#[test]
fn a_key_is_refused_in_every_row() {
    let mut s = app_with_file();
    let key = format!("sk-{}", "a1b2".repeat(12));
    s.set_agent_row(Some(Task::Editing), "backend", "anthropic-api");
    let before = s.hub.settings.clone();
    for (row, text) in [("key", format!("keychain:{key}")), ("key", format!("keychain:  sk-ant-{}", "a1b2-c3d4_".repeat(6))), ("key", format!("keychain:{}", "a1b2".repeat(12))), ("model", key.clone()), ("program", key.clone()), ("args", format!("--api-key={key}")), ("timeout", key.clone()), ("effort", key.clone()), ("base-url", format!("https://example.com/{key}"))] {
        assert!(s.set_agent_row(Some(Task::Editing), row, &text).is_empty(), "{row}");
        let kept = format!("{:?} {:?} {:?}", s.hub.settings, s.hub.saved, s.hub.page);
        assert!(!kept.contains("a1b2a1b2"), "{row}: {kept}");
        assert_eq!(s.hub.settings, before, "{row}");
    }
    assert!(s.set_agent_row(None, agent_settings::KEY_LIMIT_SCALE, &key).is_empty());
    assert!(!format!("{:?}", s.hub.page).contains("a1b2a1b2"));
    // typed key by key, its beginning was a name like any other until it was long enough
    for n in 1..key.len() {
        s.set_agent_row(Some(Task::Editing), "model", &key[..n]);
    }
    assert_eq!(s.hub.settings.task(Task::Editing).model, "");
}

#[test]
fn a_switch_of_the_run_is_not_written_over_what_the_file_has() {
    let mut s = app_with_file();
    let mut file = agent_settings::AgentSettings::default();
    file.set(Task::Editing, "model", "opus").expect("a model");
    file.set(Task::Editing, "budget", "77").expect("a limit");
    s.hub = crate::agent_window::Hub::new(&file.to_values(), Vec::new(), std::path::Path::new(""), Some(BackendKind::Mock), 1, false);
    assert_eq!(s.set_agent_row(Some(Task::Editing), "timeout", "61"), vec![("agent-editing-timeout".to_string(), "61".to_string())]);
    assert_eq!(s.hub.settings.task(Task::Editing).backend, BackendKind::Mock, "the switch holds");
    for (row, text) in [("key", "env:GEMINI_API_KEY"), ("model", "other"), ("base-url", "https://example.com"), ("program", "/opt/x"), ("args", "--verbose")] {
        assert!(s.set_agent_row(Some(Task::Editing), row, text).is_empty(), "{row} is for the backend of the switch, not for the file's");
    }
    assert!(s.set_agent_row(Some(Task::Editing), "backend", "claude-print").is_empty(), "the file says so already");
    let now = s.hub.settings.task(Task::Editing);
    assert_eq!((now.backend, now.model.as_str(), now.budget_cents), (BackendKind::ClaudePrint, "opus", 77));
}

#[test]
fn an_agent_that_cannot_be_asked_or_falls_over_is_an_answer_too() {
    let _words = crate::l10n::in_english();
    let (request, going) = (test_request("en-US"), AtomicBool::new(false));
    let report = try_agent(&request, &Limits::default(), Box::new(|| Err(AgentError::KeyMissing { reference: "env:X".to_string() })), &going);
    assert!(!report.ok);
    assert!(trial_words(&Trial::Done(report)).contains("env:X"));
    let report = try_agent(&request, &Limits::default(), Box::new(|| panic!("no")), &going);
    assert!(!report.ok && report.error.is_some());
    let empty = try_agent(&request, &Limits::default(), Box::new(|| Ok(Box::new(MockBackend::scripted(Vec::new())))), &going);
    assert!(!trial_words(&Trial::Done(empty)).is_empty());
}

#[test]
fn cancel_puts_the_settings_back_and_a_switch_of_the_run_keeps_its_backend() {
    let mut s = app_with_file();
    let file = s.hub.settings.to_values();
    s.set_agent_row(Some(Task::Editing), "model", "opus");
    s.set_agent_row(Some(Task::Editing), "timeout", "soon");
    s.hub.reload(&file);
    assert_eq!(s.hub.settings.to_values(), file);
    assert!(s.hub.page.problems.is_empty() && s.hub.page.typed.is_empty());
    let mut forced = crate::agent_window::Hub::new(&file, Vec::new(), std::path::Path::new(""), Some(BackendKind::Mock), 1, false);
    forced.reload(&file);
    assert_eq!(forced.settings.task(Task::Editing).backend, BackendKind::Mock);
}

#[test]
fn a_question_is_asked_of_the_agent_that_reads_and_a_change_of_the_one_that_edits() {
    use crate::{agent_window::task_of, dictation::Said};
    assert_eq!(task_of(&[], Semantic::Question), Task::Exploration, "nothing was drawn: the pen in hand tells");
    assert_eq!(task_of(&[], Semantic::Issue), Task::Editing);
    assert_eq!(task_of(&[Semantic::Issue], Semantic::Question), Task::Editing, "what was drawn with it is said by it");
    let mut s = app_with_file();
    let mut draw = |s: &mut AppState, id: u64, started_unix_ms: u64| {
        let point = |x: f32| crate::model::InkPoint { x, y: 60.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: 0 };
        s.keep(crate::model::Stroke { page: 0, semantic: Semantic::Question, points: vec![point(120.0), point(160.0)], id, epoch: 0, started_unix_ms });
    };
    draw(&mut s, 1, 1_000_000);
    let mut note = crate::model::Note::listening(1, 0, 130.0, 60.0, "en-US");
    note.talk.said.push(Said { text: "what calls this?".to_string(), started_unix_ms: 1_001_000, words: Vec::new() });
    s.notes.push(note);
    s.pick(Semantic::Scope);
    assert_eq!(task_of(&s.pens_of_request(1), s.ink_meaning()), Task::Exploration, "the question pen drew while it was said");
    // an hour later, beside the old question mark, something is to be changed
    let mut note = crate::model::Note::listening(2, 0, 130.0, 60.0, "en-US");
    note.talk.said.push(Said { text: "rename it".to_string(), started_unix_ms: 4_601_000, words: Vec::new() });
    s.notes.push(note);
    assert_eq!(s.strokes_for_request(2).len(), 1, "the agent is told of the stroke");
    assert_eq!(task_of(&s.pens_of_request(2), s.ink_meaning()), Task::Editing, "but it asks nothing now");
}
