use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::words::Words;

use super::*;
use crate::{
    ws::{Busy, Sheet},
    ws_actions::work,
    ws_jobs::{releases_job, WsResult},
};

fn manager() -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates)
}

/// A job of a kind that has no rule of its own: the words of the call decide.
fn mixed() -> WsJob {
    WsJob::SaveText { path: PathBuf::from("/azworkspace-test-nothing-is-written-here/x"), text: String::new() }
}

fn busy(m: &mut Manager, key: &str) {
    m.ws.running = 1;
    m.ws.holds = holds(&mixed(), Some(key));
    m.ws.busy = Some(Busy { words: Words::new(key) });
}

#[test]
fn only_work_that_changes_something_holds_the_window() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    assert!(!works(&m));
    busy(&mut m, "azworkspace-busy-fleet-look");
    assert!(!works(&m), "a look");
    busy(&mut m, "azworkspace-busy-fleet-update");
    assert!(works(&m));
    m.ws.running = 0;
    assert!(!works(&m), "it is over");
    m.wizard.step = model::Step::Installing;
    assert!(works(&m), "an install of the apps");
    m.wizard.progress.finished = true;
    assert!(!works(&m));
}

/// Every key of the list is one that a job really shows, in both languages.
#[test]
fn the_list_names_words_that_exist() {
    let _words = crate::l10n::in_english();
    for key in LOOKS {
        assert_ne!(t(key), key, "{key}");
    }
}

#[test]
fn each_answer_does_what_its_button_says() {
    let _words = crate::l10n::in_english();
    let mut closing = Closing::default();
    answered(&mut closing, &Held::Work, CloseGuardEventKind::Ask);
    assert!(closing.asking);
    answered(&mut closing, &Held::Work, CloseGuardEventKind::Cancel);
    assert_eq!(closing, Closing::default());
    answered(&mut closing, &Held::Work, CloseGuardEventKind::Save);
    answered(&mut closing, &Held::Work, CloseGuardEventKind::Ask);
    assert!(closing.after, "the cross once more does not take back what was pressed");
    let mut m = manager();
    busy(&mut m, "azworkspace-busy-install");
    m.closing = closing;
    assert!(!due(&mut m), "the work still runs");
    m.ws.running = 0;
    m.ws.saving = true;
    assert!(!due(&mut m), "what came of it is not on the disk yet");
    m.ws.saving = false;
    assert!(due(&mut m));
    answered(&mut closing, &Held::Work, CloseGuardEventKind::Discard);
    assert!(closing.now && !closing.asking);
}

/// The foot says the words of the newest job. A look that starts while an install runs must not hide the install.
#[test]
fn a_look_that_starts_later_does_not_let_the_window_go() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    let mut out = Vec::new();
    work(&mut m.ws, "azworkspace-busy-fleet-update", mixed(), &mut out);
    let job = releases_job(&m.ws);
    work(&mut m.ws, "azworkspace-busy-versions", job, &mut out);
    assert!(works(&m));
}

/// Work that follows from an answer has no words of its own: a server that makes its new host key now must not lose the answer.
#[test]
fn what_follows_from_an_answer_holds_the_window_by_its_kind() {
    let _words = crate::l10n::in_english();
    assert!(holds(&mixed(), None));
    assert!(!holds(&mixed(), Some("azworkspace-busy-fleet-look")));
    let m = manager();
    assert!(!holds(&releases_job(&m.ws), None), "a look at the newest version");
}

/// The window was to close by itself, and the password of a new mailbox is shown once: it would have gone unread.
#[test]
fn a_window_with_something_to_read_does_not_close_by_itself() {
    let _words = crate::l10n::in_english();
    let waiting = || {
        let mut m = manager();
        m.closing.after = true;
        m
    };
    let mut m = waiting();
    m.ws.sheet = Sheet::Password { address: "anna@example.org".to_string(), password: "shown once".to_string(), ended: None };
    assert!(!due(&mut m) && !m.closing.after, "it stays open, also at the next tick");
    let mut m = waiting();
    m.ws.notice = Some(Words::new("azworkspace-fleet-stopped"));
    assert!(!due(&mut m));
    let mut m = waiting();
    m.apps_failed = true;
    assert!(!due(&mut m));
    let mut m = waiting();
    m.ws.notice = Some(Words::new("azworkspace-fleet-done"));
    assert!(due(&mut m), "all went well: nobody has to read that");
}

#[test]
fn an_app_that_is_replaced_now_holds_the_window() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    m.busy = true;
    assert!(!works(&m), "a look for updates");
    m.changing = true;
    assert!(works(&m));
}

/// The window closed in the middle of a save, and after a save that failed: the change was gone without a word.
#[test]
fn a_change_that_is_not_on_the_disk_holds_the_window() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    assert_eq!(held(&m), Held::Nothing);
    let save = m.ws.take_save();
    assert_eq!((save.is_some(), held(&m)), (true, Held::Saving));
    let why = Words::new("azworkspace-model-save-failed").arg("path", "/nowhere");
    let next = crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Err(why.clone())));
    assert!(!next.save, "a disk that is full is not asked again at once");
    assert_eq!(held(&m), Held::Unsaved(why.clone()));
    // a press takes the last words away, not this
    crate::ws_actions::reduce(&mut m.ws, crate::ws_actions::Act::Dismiss);
    assert_eq!((m.ws.notice.as_ref(), held(&m)), (None, Held::Unsaved(why)));
    let _save = m.ws.take_save();
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Ok(())));
    assert_eq!(held(&m), Held::Nothing);
}

/// "Save and close" tries once more. The window goes when that worked, and stays with the reason when it did not: it never waits for ever.
#[test]
fn save_and_close_tries_once_more() {
    let _words = crate::l10n::in_english();
    let failed = || WsResult::Saved(Err(Words::new("azworkspace-model-save-failed").arg("path", "/nowhere")));
    for (answer, closes) in [(WsResult::Saved(Ok(())), true), (failed(), false)] {
        let mut m = manager();
        crate::ws_jobs::apply(&mut m.ws, failed());
        assert!(save_first(&mut m, CloseGuardEventKind::Cancel).is_none(), "\"Stay\" saves nothing");
        let held_now = held(&m);
        answered(&mut m.closing, &held_now, CloseGuardEventKind::Save);
        assert!(matches!(save_first(&mut m, CloseGuardEventKind::Save), Some(WsJob::Save { .. })));
        assert!(!due(&mut m) && m.closing.after, "it is being written");
        crate::ws_jobs::apply(&mut m.ws, answer);
        assert_eq!((due(&mut m), m.closing.after), (closes, closes));
    }
}

/// An update ran, and the question spoke of it alone: "Close now" lost a change that could not be written before.
#[test]
fn a_change_that_is_not_on_the_disk_is_named_beside_the_work() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    let why = Words::new("azworkspace-model-save-failed").arg("path", "/nowhere");
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Err(why.clone())));
    busy(&mut m, "azworkspace-busy-fleet-update");
    assert_eq!(held(&m), Held::WorkUnsaved(why.clone()));
    let held_now = held(&m);
    answered(&mut m.closing, &held_now, CloseGuardEventKind::Save);
    assert!(save_first(&mut m, CloseGuardEventKind::Save).is_some(), "it is tried once more, beside the work");
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Err(why.clone())));
    assert!(!due(&mut m) && m.closing.after, "the work runs");
    m.ws.running = 0;
    assert!(!due(&mut m) && !m.closing.after, "the window stays with the reason");
    assert_eq!(held(&m), Held::Unsaved(why));
}

/// A save takes a moment: nobody is asked "Work is still running", and the window goes when it is done.
#[test]
fn a_close_in_the_middle_of_a_save_waits_for_it_and_asks_nothing() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    let _save = m.ws.take_save();
    let held_now = held(&m);
    answered(&mut m.closing, &held_now, CloseGuardEventKind::Ask);
    assert!(!m.closing.asking && !due(&mut m));
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Ok(())));
    assert!(due(&mut m));
}

/// The timer wrote what the question was about: it stood there until somebody answered, and the next work asked by itself.
#[test]
fn a_question_goes_with_its_reason() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Err(Words::new("azworkspace-model-save-failed").arg("path", "/nowhere"))));
    let held_now = held(&m);
    answered(&mut m.closing, &held_now, CloseGuardEventKind::Ask);
    assert!(m.closing.asking);
    let _save = m.ws.take_save();
    crate::ws_jobs::apply(&mut m.ws, WsResult::Saved(Ok(())));
    assert!(!due(&mut m) && !m.closing.asking, "nothing closes that nobody told to");
}
