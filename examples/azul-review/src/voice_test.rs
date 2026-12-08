//! The dictation of a window: what a stop does to a running dictation and to the dwell. No window, no
//! thread (the worker's loop is `dictation_test.rs`'s).

use std::sync::atomic::Ordering;

use azul::{
    speech::{BuiltinSpeechStatus, HeardStatus, SpeechHeard, SpeechRecognizer, SpeechWord},
    vec::SpeechWordVec,
};

use super::*;
use crate::{
    dictation::{Mic, Out, Status},
    dwell::{Allow, Config},
    review_session::State as ReviewState,
    standby::{self, Action, Standby},
};

fn voice() -> Voice {
    Voice::new(Config::default(), 10_000)
}

#[test]
fn nothing_runs_until_a_dictation_starts() {
    let mut v = voice();
    assert!(!v.is_listening());
    assert_eq!(v.running_note(), None);
    assert!(!v.request_stop(Cause::Button), "nothing to stop");
}

#[test]
fn a_stop_is_asked_once_it_tells_the_worker_and_keeps_the_dictation_until_the_worker_ends() {
    let mut v = voice();
    v.running = Some(Running::for_test(1, 7));
    assert!(v.is_listening());
    assert_eq!(v.running_note(), Some(7));

    assert!(v.request_stop(Cause::Key));
    let running = v.running.as_ref().expect("still there: its worker has yet to finish its call");
    assert!(running.stop.load(Ordering::Relaxed), "the worker looks at this between two calls");
    assert_eq!(running.stopping, Some(Cause::Key));
    assert!(!v.is_listening(), "finishing is not listening");
    assert_eq!(v.running_note(), Some(7), "its words are still coming in");

    assert!(!v.request_stop(Cause::Button), "asked once: the first cause stays");
    assert_eq!(v.running.as_ref().and_then(|r| r.stopping), Some(Cause::Key));
}

#[test]
fn a_dictation_takes_words_only_once_its_microphone_is_ready_and_not_while_it_finishes() {
    let mut v = voice();
    v.running = Some(Running::for_test(1, 7));
    assert!(v.is_listening(), "it is going");
    assert!(!v.is_ready(), "its microphone is still opening");
    assert_eq!(v.ready_note(), None);

    assert!(v.told(&Out::Ready));
    assert!(v.is_ready());
    assert_eq!(v.ready_note(), Some(7));

    assert!(v.request_stop(Cause::Button));
    assert!(!v.is_ready(), "finishing takes no new words");
    assert_eq!(v.ready_note(), None);
}

#[test]
fn what_the_worker_tells_of_the_microphone_and_the_words_so_far_is_kept_and_a_change_asks_for_a_frame() {
    let mut v = voice();
    v.running = Some(Running::for_test(1, 7));
    assert_eq!(v.mic, Mic::Cold);
    assert!(v.told(&Out::State(Mic::Armed)));
    assert_eq!(v.mic, Mic::Armed);
    assert!(!v.told(&Out::State(Mic::Armed)), "nothing changed: no frame");

    assert!(v.told(&Out::Ready));
    assert_eq!(v.mic, Mic::Listening, "a microphone that takes words is listening");
    assert!(!v.told(&Out::Ready), "told once");

    assert!(v.told(&Out::Partial("this lo".to_string())));
    assert_eq!(v.partial(), "this lo");
    assert!(!v.told(&Out::Partial("this lo".to_string())));
    assert!(v.told(&Out::Partial("this loop".to_string())));
    assert!(v.told(&Out::Text(crate::dictation::Said::plain("this loop is"))), "the words are the note's now");
    assert_eq!(v.partial(), "", "the words so far became the text");
}

#[test]
fn words_so_far_that_come_after_a_stop_are_not_shown_and_none_come_to_a_dictation_that_is_not_there() {
    let mut v = voice();
    assert!(!v.told(&Out::Partial("nobody asked".to_string())));
    assert_eq!(v.partial(), "");
    v.running = Some(Running::for_test(1, 1));
    assert!(v.request_stop(Cause::Key));
    assert!(!v.told(&Out::Partial("late".to_string())));
    assert_eq!(v.partial(), "");
}

#[test]
fn the_end_of_a_dictation_closes_the_microphone_it_only_knew_as_listening() {
    let mut v = voice();
    v.running = Some(Running::for_test(1, 1));
    assert!(v.told(&Out::Ready));
    v.ended_microphone();
    assert_eq!(v.mic, Mic::Cold);

    // what the engine itself said stays: it knows whether it is still armed
    v.running = Some(Running::for_test(2, 2));
    assert!(v.told(&Out::State(Mic::Armed)));
    v.ended_microphone();
    assert_eq!(v.mic, Mic::Armed);
}

#[test]
fn a_stop_frees_the_dwell_to_judge_the_pen_afresh() {
    use crate::dwell::{Anchor, Reaction, Sample};
    let mut v = voice();
    v.running = Some(Running::for_test(1, 1));
    v.dwell.session_started(Anchor { page: 0, x: 100.0, y: 50.0, contact: false });
    assert!(v.request_stop(Cause::Moved));
    // The session is over for the dwell: a pen far away is no news.
    let far = Sample { page: 0, x: 900.0, y: 50.0, pen: true, contact: false };
    assert_eq!(v.dwell.observe(far, 0), Reaction::Stay);
}

#[test]
fn the_clock_of_the_dwell_runs_forward() {
    let v = voice();
    let a = v.now_ms();
    std::thread::sleep(std::time::Duration::from_millis(3));
    assert!(v.now_ms() > a);
}

#[test]
fn a_refusal_is_told_in_this_apps_words_with_the_engines_after_them() {
    let _words = crate::l10n::in_english();
    let denied = refusal(Status::Denied, "no answer to the prompt");
    assert!(denied.contains("not allowed") && denied.contains("no answer to the prompt"), "{denied}");
    let unavailable = refusal(Status::Unavailable, "no Info.plist");
    assert!(unavailable.starts_with("Dictation is not available"), "{unavailable}");
    assert!(unavailable.contains("no Info.plist"), "{unavailable}");
    let failed = refusal(Status::Failed, "the microphone did not start");
    assert!(failed.starts_with("Dictation failed"), "{failed}");
}

// ---- what the speech session answers, as the dictation sees it ----

fn answer(status: HeardStatus, recognizer: SpeechRecognizer, text: &str, words: &[(&str, u32, u32, f32)]) -> SpeechHeard {
    let items: Vec<SpeechWord> = words
        .iter()
        .map(|(w, s, e, p)| SpeechWord { text: (*w).to_string().into(), start_ms: *s, end_ms: *e, probability: *p, biased: false })
        .collect();
    SpeechHeard {
        text: text.to_string().into(),
        message: "".to_string().into(),
        language: "en-US".to_string().into(),
        words: if items.is_empty() { SpeechWordVec::create() } else { SpeechWordVec::copy_from_ptr(&items[0], items.len()) },
        started_unix_ms: 1_764_000_000_000,
        confidence: 0.9,
        status,
        recognizer,
    }
}

#[test]
fn a_session_answer_keeps_its_words_with_their_times_and_says_who_answered() {
    let heard = heard_of(&answer(
        HeardStatus::Heard,
        SpeechRecognizer::Builtin,
        "enum await",
        &[("enum", 0, 300, 0.99), ("await", 320, 700, 0.8)],
    ));
    assert_eq!(heard.status, Status::Heard);
    assert_eq!(heard.text, "enum await");
    assert_eq!(heard.recognizer, crate::dictation::Recognizer::Builtin);
    assert_eq!(heard.started_unix_ms, 1_764_000_000_000);
    assert_eq!(heard.words.len(), 2);
    assert_eq!((heard.words[1].text.as_str(), heard.words[1].start_ms, heard.words[1].end_ms), ("await", 320, 700));
}

#[test]
fn every_status_and_every_recogniser_has_its_own_word() {
    for (from, to) in [
        (HeardStatus::Heard, Status::Heard),
        (HeardStatus::NothingHeard, Status::Nothing),
        (HeardStatus::Denied, Status::Denied),
        (HeardStatus::Unavailable, Status::Unavailable),
        (HeardStatus::Failed, Status::Failed),
    ] {
        assert_eq!(heard_of(&answer(from, SpeechRecognizer::Native, "", &[])).status, to);
    }
    for (from, to) in [
        (SpeechRecognizer::Native, crate::dictation::Recognizer::Native),
        (SpeechRecognizer::Builtin, crate::dictation::Recognizer::Builtin),
        (SpeechRecognizer::Scripted, crate::dictation::Recognizer::Scripted),
        (SpeechRecognizer::None, crate::dictation::Recognizer::None),
    ] {
        assert_eq!(heard_of(&answer(HeardStatus::Heard, from, "x", &[])).recognizer, to);
    }
}

#[test]
fn every_state_of_the_built_in_recogniser_has_its_own_word() {
    let words: std::collections::BTreeSet<&str> = [
        BuiltinSpeechStatus::Ready,
        BuiltinSpeechStatus::EngineMissing,
        BuiltinSpeechStatus::EngineIncompatible,
        BuiltinSpeechStatus::ModelMissing,
        BuiltinSpeechStatus::ModelRejected,
    ]
    .into_iter()
    .map(builtin_word)
    .collect();
    assert_eq!(words.len(), 5);
}

// ---- the microphone's standby, as the window asks it ----

/// A voice whose session can open the microphone ahead, and whose review session records (the person pressed Start), for the pointers
/// `allow` lets dictate.
fn standing(allow: Allow) -> Voice {
    let mut v = Voice::new(Config { allow, ..Config::default() }, 10_000);
    v.can_arm = true;
    v.review = Session::recording_for_test(0);
    v
}

/// A voice that can open the microphone ahead and whose review session was NOT started: how a window is after the launch.
fn not_started(allow: Allow, standby: Standby) -> Voice {
    let mut v = Voice::new(Config { allow, ..Config::default() }, 10_000);
    v.can_arm = true;
    v.arming = Arming::new(standby::Config { standby, idle_ms: standby::DEFAULT_IDLE_MS });
    v
}

#[test]
fn a_window_whose_session_cannot_open_the_microphone_ahead_asks_for_nothing() {
    let mut v = voice();
    assert!(!v.can_arm, "nothing is asked until the session has the calls (and under the e2e server, only counted)");
    assert_eq!(v.start_standby(), None);
    assert_eq!(v.pen_near(true), None);
    assert_eq!(v.standby_tick(true), None);
    assert_eq!(v.window_deactivated(), None);
    assert_eq!(v.dictation_busy(true), None);
    assert!(!v.arming.is_armed());
    assert_eq!((v.arms, v.disarms), (0, 0));
    assert!(!v.wants_standby_timer());
    // the choice is kept all the same, for the settings to show
    let cfg = standby::Config { standby: Standby::Off, idle_ms: 9_000 };
    assert_eq!(v.set_standby(cfg), None);
    assert_eq!(v.arming.config(), cfg);
}

#[test]
fn the_pen_near_a_page_opens_the_microphone_once_and_it_is_known_as_open() {
    let mut v = standing(Allow::Pen);
    assert_eq!(v.pen_near(true), Some(Action::Arm));
    assert_eq!((v.arms, v.disarms), (1, 0));
    assert_eq!(v.mic, Mic::Armed);
    assert!(v.arming.is_armed());
    assert_eq!(v.pen_near(true), None, "its moves do not ask again");
    assert_eq!(v.arms, 1);
}

#[test]
fn only_a_pointer_that_may_dictate_opens_the_microphone() {
    let mut v = standing(Allow::Pen);
    assert_eq!(v.pen_near(false), None, "a mouse cannot start a dictation here");
    assert!(!v.arming.is_armed());
    let mut v = standing(Allow::Any);
    assert_eq!(v.pen_near(false), Some(Action::Arm));
    let mut v = standing(Allow::Off);
    assert_eq!(v.pen_near(true), None, "no dictation, nothing to be ready for");
}

#[test]
fn the_window_going_to_the_back_closes_it_and_the_microphone_is_known_as_closed() {
    let mut v = standing(Allow::Pen);
    v.pen_near(true);
    assert_eq!(v.window_deactivated(), Some(Action::Disarm));
    assert_eq!((v.arms, v.disarms), (1, 1));
    assert_eq!(v.mic, Mic::Cold);
}

#[test]
fn a_dictation_that_runs_holds_the_microphone_open_and_its_end_lets_it_go() {
    let mut v = standing(Allow::Pen);
    v.pen_near(true);
    assert_eq!(v.dictation_busy(true), None);
    assert_eq!(v.window_deactivated(), None, "not under a dictation");
    assert!(v.arming.is_armed());
    assert_eq!(v.dictation_busy(false), Some(Action::Disarm), "the window went to the back meanwhile");
}

#[test]
fn what_the_session_says_of_a_listening_microphone_is_not_taken_back_by_the_policy() {
    let mut v = standing(Allow::Pen);
    v.mic = Mic::Listening;
    v.pen_near(true);
    assert_eq!(v.mic, Mic::Listening);
    v.window_deactivated();
    assert_eq!(v.mic, Mic::Listening, "the dictation is still taking words");
}

#[test]
fn a_choice_in_the_settings_applies_at_once() {
    let mut v = standing(Allow::Pen);
    let cfg = |standby| standby::Config { standby, idle_ms: standby::DEFAULT_IDLE_MS };
    assert_eq!(v.set_standby(cfg(Standby::Always)), Some(Action::Arm));
    assert_eq!(v.set_standby(cfg(Standby::Off)), Some(Action::Disarm));
    assert_eq!(v.pen_near(true), None);
}

#[test]
fn the_standby_timer_is_wanted_for_the_pen_near_only_and_once() {
    let mut v = standing(Allow::Pen);
    assert!(!v.wants_standby_timer(), "nothing is open");
    v.pen_near(true);
    assert!(v.wants_standby_timer());
    v.standby_ticking = true;
    assert!(!v.wants_standby_timer(), "one timer looks after it");

    let mut always = standing(Allow::Pen);
    always.set_standby(standby::Config { standby: Standby::Always, idle_ms: standby::DEFAULT_IDLE_MS });
    assert!(always.arming.is_armed());
    assert!(!always.wants_standby_timer(), "nothing closes it: no timer looks");
}

#[test]
fn a_pen_that_is_not_in_the_tablets_range_is_noticed_by_the_tick_and_closes_the_microphone_after_the_grace() {
    let mut v = standing(Allow::Pen);
    v.pen_near(true);
    assert_eq!(v.standby_tick(true), None, "the pen is here");
    assert_eq!(v.standby_tick(false), None, "away, but within the grace");
    assert!(v.arming.is_armed());
}

// ---- the review session: nothing listens until the person starts one ----

#[test]
fn a_new_window_does_not_listen_and_its_review_session_is_idle() {
    let v = voice();
    assert!(!v.may_listen());
    assert_eq!(v.review.state(), ReviewState::Idle);
    assert!(!v.review_ticking);
    assert_eq!((v.arms, v.disarms, v.mic), (0, 0, Mic::Cold));
}

#[test]
fn a_storm_of_hovering_in_a_window_that_was_not_started_opens_no_microphone_whatever_the_settings() {
    for allow in [Allow::Pen, Allow::Any] {
        for standby in Standby::ALL {
            let mut v = not_started(allow, standby);
            assert_eq!(v.start_standby(), None, "the launch: {allow:?} {standby:?}");
            for i in 0..5_000_u32 {
                let pen = i % 2 == 0;
                assert_eq!(v.pen_near(pen), None, "{allow:?} {standby:?}: a pointer over a page opened the microphone");
                assert_eq!(v.standby_tick(pen), None, "{allow:?} {standby:?}: the standby's clock opened it");
                assert_eq!(v.dictation_busy(pen), None, "{allow:?} {standby:?}");
                if i % 250 == 0 {
                    assert_eq!(v.window_deactivated(), None, "{allow:?} {standby:?}: the window going to the back opened it");
                }
            }
            assert_eq!((v.arms, v.disarms), (0, 0), "{allow:?} {standby:?}");
            assert_eq!(v.mic, Mic::Cold, "{allow:?} {standby:?}");
            assert!(!v.arming.is_armed() && !v.wants_standby_timer() && !v.may_listen(), "{allow:?} {standby:?}");
            assert_eq!(v.review.state(), ReviewState::Idle, "nothing the person does over the page starts a session");
        }
    }
}

#[test]
fn what_the_person_does_over_the_page_is_no_start_whatever_it_is_called() {
    for standby in Standby::ALL {
        for event in ReviewEvent::ALL.into_iter().filter(|e| e.is_annotation()) {
            let mut v = not_started(Allow::Any, standby);
            assert_eq!(v.review_event(event), Capture::Unchanged, "{event:?} with {standby:?}");
            assert!(!v.may_listen(), "{event:?} with {standby:?}");
            assert_eq!((v.arms, v.disarms, v.mic), (0, 0, Mic::Cold), "{event:?} with {standby:?}");
        }
    }
}

#[test]
fn a_start_opens_the_microphone_once_where_the_standby_wants_it_and_a_stop_closes_it_at_once_whatever_the_standby() {
    for (standby, opens) in [(Standby::Near, 1), (Standby::Always, 1), (Standby::Off, 0)] {
        let mut v = not_started(Allow::Pen, standby);
        assert_eq!(v.review_event(ReviewEvent::Start), Capture::Open);
        assert!(v.may_listen());
        assert_eq!((v.arms, v.mic.is_open()), (opens, opens == 1), "{standby:?}");
        assert_eq!(v.review_event(ReviewEvent::Start), Capture::Unchanged, "a start of a session that runs");
        assert_eq!(v.arms, opens, "{standby:?}: a second start opened it again");
        assert_eq!(v.review_event(ReviewEvent::Stop), Capture::Close);
        assert!(!v.may_listen());
        assert!(!v.mic.is_open(), "{standby:?}: the microphone stayed open after the stop");
        assert_eq!((v.arms, v.disarms), (opens, opens), "{standby:?}");
        assert!(!v.arming.is_armed(), "{standby:?}");
        assert_eq!(v.review.state(), ReviewState::Stopped);
    }
}

#[test]
fn a_pause_closes_the_microphone_and_a_resume_opens_it_again_and_nothing_else_does() {
    let mut v = not_started(Allow::Pen, Standby::Near);
    v.review_event(ReviewEvent::Start);
    assert!(v.mic.is_open());
    assert_eq!(v.review_event(ReviewEvent::Pause), Capture::Close);
    assert!(!v.mic.is_open() && !v.may_listen());
    // the pen near, the clock, the window coming and going: nothing opens the microphone of a session that is held
    let arms = v.arms;
    for pen in [true, false] {
        assert_eq!(v.pen_near(pen), None);
        assert_eq!(v.standby_tick(pen), None);
    }
    assert_eq!(v.window_deactivated(), None);
    assert_eq!(v.arms, arms);
    assert!(!v.mic.is_open());
    assert_eq!(v.review_event(ReviewEvent::Resume), Capture::Open);
    assert!(v.mic.is_open() && v.may_listen());
    assert_eq!(v.arms, arms + 1);
}

#[test]
fn a_stop_ends_a_dictation_that_listens_and_what_waited_for_a_rest_with_it() {
    let mut v = not_started(Allow::Pen, Standby::Near);
    v.review_event(ReviewEvent::Start);
    v.running = Some(Running::for_test(1, 7));
    v.pending = Some(crate::dwell::Anchor { page: 0, x: 1.0, y: 2.0, contact: false });
    assert!(v.is_listening());
    v.review_event(ReviewEvent::Stop);
    assert!(!v.is_listening(), "the dictation was asked to stop");
    let running = v.running.as_ref().expect("its worker has yet to finish its call");
    assert_eq!(running.stopping, Some(Cause::Stopped));
    assert!(running.stop.load(Ordering::Relaxed), "the worker looks at this between two calls");
    assert!(v.pending.is_none(), "a rest that waited for the last worker starts nothing after the stop");
}

#[test]
fn closing_the_window_and_quitting_close_the_microphone_and_end_what_listens() {
    for event in [ReviewEvent::WindowClose, ReviewEvent::AppQuit] {
        let mut v = not_started(Allow::Pen, Standby::Always);
        v.review_event(ReviewEvent::Start);
        assert!(v.mic.is_open(), "'always' keeps it open for a session that records");
        v.running = Some(Running::for_test(1, 7));
        assert_eq!(v.review_event(event), Capture::Close, "{event:?}");
        assert!(!v.mic.is_open(), "{event:?}");
        assert_eq!(v.running.as_ref().and_then(|r| r.stopping), Some(Cause::Closed), "{event:?}");
        assert_eq!(v.review.state(), ReviewState::Stopped, "{event:?}");
        // and a window that was never started has nothing to end
        let mut idle = not_started(Allow::Pen, Standby::Always);
        assert_eq!(idle.review_event(event), Capture::Unchanged);
        assert_eq!((idle.arms, idle.disarms), (0, 0));
    }
}

#[test]
fn a_microphone_that_is_lost_holds_the_session_and_the_pen_does_not_open_another() {
    let mut v = not_started(Allow::Pen, Standby::Near);
    v.review_event(ReviewEvent::Start);
    assert_eq!(v.review_event(ReviewEvent::DeviceLost), Capture::Close);
    assert_eq!(v.review.state(), ReviewState::Paused);
    assert!(!v.mic.is_open());
    assert_eq!(v.pen_near(true), None);
    assert_eq!(v.arms, 1, "only the start opened it");
}

#[test]
fn a_start_before_the_speech_session_is_ready_opens_nothing_and_its_readiness_opens_it() {
    let mut v = voice();
    assert!(!v.can_arm);
    assert_eq!(v.review_event(ReviewEvent::Start), Capture::Open);
    assert!(v.may_listen());
    assert_eq!((v.arms, v.mic), (0, Mic::Cold), "nothing to open it with yet");
    // what the speech session being ready does
    v.can_arm = true;
    v.open_for_session();
    assert_eq!((v.arms, v.mic), (1, Mic::Armed));
    // the readiness after a start that opened it asks nothing more (under the e2e server the policy runs from the first moment)
    let mut again = not_started(Allow::Pen, Standby::Near);
    again.review_event(ReviewEvent::Start);
    again.open_for_session();
    assert_eq!(again.arms, 1, "it was open already");
    // a session that ended while the engine was made is not opened for
    let mut stopped = voice();
    stopped.review_event(ReviewEvent::Start);
    stopped.review_event(ReviewEvent::Stop);
    stopped.can_arm = true;
    stopped.open_for_session();
    assert_eq!((stopped.arms, stopped.mic), (0, Mic::Cold));
}

#[test]
fn a_standby_chosen_before_a_start_opens_nothing_and_is_the_one_the_start_uses() {
    let mut v = not_started(Allow::Pen, Standby::Off);
    let always = standby::Config { standby: Standby::Always, idle_ms: standby::DEFAULT_IDLE_MS };
    assert_eq!(v.set_standby(always), None, "no session records: nothing opens");
    assert_eq!(v.arming.config(), always, "the choice is kept");
    assert_eq!(v.arms, 0);
    assert_eq!(v.review_event(ReviewEvent::Start), Capture::Open);
    assert_eq!((v.arms, v.mic), (1, Mic::Armed), "'always' opens it at the start");
}

#[test]
fn the_one_place_that_opens_the_microphone_refuses_where_no_session_records_and_closing_is_always_allowed() {
    let mut v = not_started(Allow::Any, Standby::Always);
    // a policy that asks all the same: a path that forgot the gate
    assert_eq!(v.apply(Some(Action::Arm)), None);
    assert_eq!((v.arms, v.mic), (0, Mic::Cold));
    assert!(!v.arming.is_armed(), "the policy starts cold again: it does not think the microphone open");
    assert_eq!(v.apply(Some(Action::Disarm)), Some(Action::Disarm));
    assert_eq!(v.disarms, 1);
    // and the same ask is taken while a session records
    let mut recording = standing(Allow::Any);
    assert_eq!(recording.apply(Some(Action::Arm)), Some(Action::Arm));
    assert_eq!(recording.arms, 1);
}

#[test]
fn a_scripted_listener_says_its_utterances_one_by_one_and_then_nothing() {
    let mut l = ScriptListener::new(vec!["first".to_string(), "second".to_string()], 0);
    let one = l.listen("en", 1_000);
    assert_eq!((one.status, one.text.as_str()), (Status::Heard, "first"));
    assert!(one.started_unix_ms > 0, "the moment it was said, on the wall clock");
    assert_eq!(l.listen("en", 1_000).text, "second");
    let done = l.listen("en", 10);
    assert_eq!((done.status, done.text.as_str()), (Status::Nothing, ""));
    assert_eq!(l.listen("en", 10).status, Status::Nothing, "and nothing again");
}

#[test]
fn a_scripted_dictation_cannot_say_more_than_a_person_could() {
    let many: Vec<String> = (0..500).map(|i| format!("word {i}")).collect();
    let l = ScriptListener::new(many, 0);
    assert_eq!(l.remaining(), MAX_SCRIPT_UTTERANCES);
    let long = ScriptListener::new(vec!["é".repeat(MAX_SCRIPT_CHARS + 10)], 0);
    assert_eq!(long.first().map(|t| t.chars().count()), Some(MAX_SCRIPT_CHARS));
}

#[test]
fn a_word_the_recogniser_was_told_to_favour_is_biased_in_what_the_dictation_sees() {
    let mut heard = answer(HeardStatus::Heard, SpeechRecognizer::Builtin, "compute_stale_flag now", &[("compute_stale_flag", 0, 300, 0.3), ("now", 320, 500, 0.9)]);
    // the engine says which of the words it favoured; the helper's words say none, the first is made one that was
    let items = vec![
        SpeechWord { text: "compute_stale_flag".to_string().into(), start_ms: 0, end_ms: 300, probability: 0.3, biased: true },
        SpeechWord { text: "now".to_string().into(), start_ms: 320, end_ms: 500, probability: 0.9, biased: false },
    ];
    heard.words = SpeechWordVec::copy_from_ptr(&items[0], items.len());
    let seen = heard_of(&heard);
    assert!(seen.words[0].biased, "a low probability on a favoured word is no doubt, and the dictation knows which it is");
    assert!(!seen.words[1].biased);
}

// ---- the microphone's thread: what the standby is to the engine ----

#[test]
fn the_engine_keeps_the_microphone_as_the_standby_says() {
    use super::{engine_standby, EngineStandby};
    use crate::standby::Standby;
    assert_eq!(engine_standby(Standby::Off), EngineStandby::Off, "off keeps nothing between calls");
    assert_eq!(engine_standby(Standby::Near), EngineStandby::WhileArmed, "near is open while the pen is, by arm and disarm");
    assert_eq!(engine_standby(Standby::Always), EngineStandby::Always);
}

#[test]
fn what_the_policy_asks_is_only_counted_where_no_thread_opens_the_microphone() {
    use crate::{dwell::Config, standby::Action};
    let mut voice = Voice::new(Config::default(), 10_000);
    // (a session that records: the only state in which the microphone is asked to open; `Voice::apply` refuses it in every other)
    voice.review = Session::recording_for_test(0);
    assert!(voice.mic_thread.is_none(), "a window has no microphone thread before its session is there, and none under a test");
    assert_eq!(voice.apply(Some(Action::Arm)), Some(Action::Arm));
    assert_eq!(voice.apply(Some(Action::Disarm)), Some(Action::Disarm));
    assert_eq!((voice.arms, voice.disarms), (1, 1));
    assert_eq!(voice.apply(None), None);
}
