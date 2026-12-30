//! "Write notes": which lines of the notes the room's view shows, what a finished job says and writes, and the key sentences the thread
//! picks from a transcript and a chat.

use super::*;

const TRANSCRIPT: &str = concat!(
    "{\"t0_us\":1000000,\"t1_us\":5000000,\"speaker\":\"Anna\",\"text\":\"We decided to publish the release on Thursday after the check.\"}\n",
    "{\"t0_us\":6000000,\"t1_us\":9000000,\"speaker\":\"Bernd\",\"text\":\"I will send the sizes report before the tag today.\"}\n",
    "{\"t0_us\":10000000,\"t1_us\":12000000,\"speaker\":\"Carla\",\"text\":\"Are the release notes in the shared folder already?\"}\n",
);

fn output(markdown: &str) -> Output {
    Output { markdown: markdown.to_string(), source: Source::Extractive, sent: None, empty: false }
}

#[test]
fn the_view_keeps_the_first_lines_of_the_notes_and_cuts_what_is_long() {
    let long = "x".repeat(EXCERPT_CHARS + 50);
    let mut markdown = String::from("# Title\n\n## Decisions\n\n");
    markdown.push_str(&long);
    markdown.push('\n');
    for i in 0..40 {
        markdown.push_str(&format!("- line {i}\n"));
    }
    let lines = excerpt(&markdown);
    assert_eq!(lines.len(), EXCERPT_LINES);
    assert_eq!(lines[0], "# Title");
    assert_eq!(lines[1], "## Decisions", "empty lines are left out");
    assert_eq!(lines[2].chars().count(), EXCERPT_CHARS + 1, "cut, with the sign of a cut");
    assert!(lines[2].ends_with('…'));
    assert!(excerpt("").is_empty());
    assert!(excerpt("\n \n").is_empty());
}

#[test]
fn a_line_of_the_notes_is_shown_without_the_signs_of_markdown() {
    for (line, words, look) in [
        ("# Release night", "Release night", "font-weight: bold;"),
        ("## Decisions", "Decisions", "font-weight: bold;"),
        ("- **Anna**: the release is on Thursday", "\u{2022} Anna: the release is on Thursday", ""),
        ("_Key sentences_", "Key sentences", "font-style: italic;"),
        ("#release is the channel", "#release is the channel", ""),
        ("_", "_", ""),
    ] {
        let (said, css) = shown(line);
        assert_eq!(said, words);
        assert!(css.starts_with(look) && css.is_empty() == look.is_empty(), "{line}: {css}");
    }
}

#[test]
fn a_run_says_it_writes_and_then_how_it_went_and_only_in_the_room_it_is_about() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    assert_eq!(view(&s, "room-1"), View::default());
    s.notes.begin("room-1");
    assert!(s.notes.busy());
    let v = view(&s, "room-1");
    assert!(v.busy);
    assert_eq!(v.status, "Writing notes...");
    assert_eq!(view(&s, "room-2"), View::default(), "another room's view says nothing of it");
    s.notes.end("room-1", Text::key("azmeet-notes-empty"), vec!["a".to_string()]);
    assert!(!s.notes.busy());
    let v = view(&s, "room-1");
    assert!(!v.busy);
    assert_eq!(v.excerpt, vec!["a".to_string()]);
    s.notes.clear();
    assert_eq!(view(&s, "room-1"), View::default());
}

#[test]
fn a_transcript_with_no_line_writes_no_file_and_says_nothing_was_said() {
    let _words = crate::l10n::in_english();
    let done = finished("room-1", Ok(Output { markdown: "# t\n".to_string(), source: Source::Extractive, sent: None, empty: true }), true);
    assert_eq!(done.file, None);
    assert!(done.excerpt.is_empty());
    assert_eq!(t_text(&done.status), "Nothing was transcribed, so there are no notes.");
}

#[test]
fn a_failed_job_says_why_and_writes_nothing() {
    let _words = crate::l10n::in_english();
    let done = finished("room-1", Err(Failure::Failed("the transcript is too long".to_string())), true);
    assert_eq!(done.file, None);
    assert_eq!(t_text(&done.status), "The notes could not be written: the transcript is too long");
}

#[test]
fn written_notes_go_into_the_meetings_folder_and_the_line_names_the_file() {
    let _words = crate::l10n::in_english();
    let done = finished("room-1", Ok(output("# Title\n\nA line.\n")), true);
    let (key, bytes) = done.file.expect("a file to write");
    assert_eq!(key, "meet/room-1/notes.md");
    assert_eq!(bytes, b"# Title\n\nA line.\n");
    assert_eq!(t_text(&done.status), "Writing notes...", "it is not on the disk yet");
    assert_eq!(done.excerpt, vec!["# Title".to_string(), "A line.".to_string()]);
}

#[test]
fn a_run_that_keeps_no_files_shows_the_notes_and_says_they_are_not_kept() {
    let _words = crate::l10n::in_english();
    let done = finished("room-1", Ok(output("# Title\n")), false);
    assert_eq!(done.file, None);
    assert_eq!(t_text(&done.status), "The notes are written, but this session does not save files.");
    assert_eq!(done.excerpt, vec!["# Title".to_string()]);
}

#[test]
fn a_meeting_id_that_is_no_folder_name_is_made_into_one_and_the_file_stays_in_the_meet_folder() {
    let _words = crate::l10n::in_english();
    let done = finished("../outside", Ok(output("# Title\n")), true);
    let (key, _) = done.file.expect("a file to write");
    assert!(key.starts_with("meet/") && key.ends_with("/notes.md"), "{key}");
    assert!(!key.contains(".."), "{key}");
    assert_eq!(key.split('/').count(), 3, "one folder under meet/, nothing above it: {key}");
}

#[test]
fn the_thread_picks_the_decisions_the_actions_and_the_open_questions_by_their_cue_words() {
    let _words = crate::l10n::in_english();
    let out = write_notes("Release night", TRANSCRIPT, None, None, &|| false).expect("notes");
    assert!(!out.empty);
    assert!(out.markdown.starts_with("# Release night"), "{}", out.markdown);
    assert!(out.markdown.contains("We decided to publish the release on Thursday"), "{}", out.markdown);
    assert!(out.markdown.contains("I will send the sizes report"), "{}", out.markdown);
    assert!(out.markdown.contains("Are the release notes in the shared folder already?"), "{}", out.markdown);
    assert!(out.markdown.contains(&t("ai-summary-heading-decisions")), "{}", out.markdown);
}

#[test]
fn the_links_of_the_chat_are_listed_and_nothing_is_said_of_a_meeting_nobody_spoke_in() {
    let _words = crate::l10n::in_english();
    let chat = "{\"id\":\"00000000000000000000000000000001\",\"name\":\"Anna\",\"text\":\"The notes: https://example.org/notes\",\"mine\":false,\"ts\":1}\n";
    let out = write_notes("Release night", TRANSCRIPT, Some(chat), None, &|| false).expect("notes");
    assert!(out.markdown.contains("https://example.org/notes"), "{}", out.markdown);
    let none = write_notes("Release night", "", None, None, &|| false).expect("notes");
    assert!(none.empty);
    let garbage = write_notes("Release night", "not json\n{\"t0_us\":\"x\"}\n", None, None, &|| false).expect("notes");
    assert!(garbage.empty, "lines that are no lines of a transcript are not one");
}

#[test]
fn the_notes_are_written_in_the_language_of_the_thread() {
    let _words = crate::l10n::in_english();
    let _language = azul_appkit::l10n::set_locale("de-DE");
    let out = write_notes("Release night", TRANSCRIPT, None, None, &|| false).expect("notes");
    assert!(out.markdown.contains(&t("ai-summary-heading-decisions")));
    assert_ne!(t("ai-summary-heading-decisions"), {
        let _language = azul_appkit::l10n::set_locale("en-US");
        t("ai-summary-heading-decisions")
    });
    let _language = azul_appkit::l10n::set_locale("en-US");
}

fn in_stage(stage: Stage) -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    let mut room = RoomSession::new(String::new(), rooms::Relay::Default);
    room.stage = stage;
    s.room = Some(room);
    s
}

#[test]
fn the_notes_are_written_after_a_call_so_a_live_call_turns_the_button_off() {
    let _words = crate::l10n::in_english();
    let none = MeetState::new("Ada", make_kit());
    assert!(!call_is_live(&none));
    assert!(!view(&none, "room-1").blocked);
    for (stage, live) in [(Stage::Start, false), (Stage::Opening, false), (Stage::Waiting, true), (Stage::InRoom, true), (Stage::Ended, false)] {
        let s = in_stage(stage);
        assert_eq!(call_is_live(&s), live, "{stage:?}");
        assert_eq!(view(&s, "room-1").blocked, live, "{stage:?}");
    }
    assert_eq!(t("azmeet-write-notes"), "Write notes");
    assert_eq!(t("azmeet-notes-after-call"), "Written after the call, in the room.");
}

/// The transcript of the direct calls lay in its folder, and no page had a button for it.
#[test]
fn the_page_of_the_direct_calls_writes_the_notes_of_the_direct_calls() {
    let _words = crate::l10n::in_english();
    let mut s = in_stage(Stage::Start);
    s.open_room = Some(String::from("room-1"));
    assert_eq!(data_tree::shown_folder(&s).as_deref(), Some("room-1"));
    s.direct.open = true;
    let shown = data_tree::shown_folder(&s).expect("a page with notes");
    assert_eq!(shown, store::DIRECT_CALLS_ROOM);
    let (key, _) = finished(&shown, Ok(output("# Notes\n")), true).file.expect("a file");
    assert!(key.ends_with("meet/_direct-calls/notes.md"), "{key}");
    s.notes.end(&shown, Text::from(String::from("done")), Vec::new());
    assert_eq!(direct_call::view(&s).notes.status, "done");
    assert!(view(&s, "room-1").status.is_empty());
}

#[test]
fn a_call_that_begins_stops_the_run_that_goes_on_and_a_run_that_is_over_is_left_alone() {
    let mut s = in_stage(Stage::Start);
    s.notes.begin("room-1");
    let flag = Arc::new(AtomicBool::new(false));
    s.notes.hold(flag.clone());
    stop_for_call(&mut s);
    assert!(!flag.load(Ordering::Relaxed), "no call, no stop");
    s.room.as_mut().expect("a room").stage = Stage::Waiting;
    stop_for_call(&mut s);
    assert!(flag.load(Ordering::Relaxed), "a call began: the thread reads the flag at its next step");
    assert!(s.notes.busy(), "the run is over when its thread answers, not before");
    s.notes.end("room-1", Text::key("azmeet-notes-stopped"), Vec::new());
    let other = Arc::new(AtomicBool::new(false));
    s.notes.hold(other.clone());
    assert!(!s.notes.stop(), "a run that is over has nothing to stop");
    assert!(!other.load(Ordering::Relaxed));
}

#[test]
fn the_thread_leaves_the_work_when_the_flag_is_set_and_a_stopped_run_writes_nothing() {
    let _words = crate::l10n::in_english();
    assert_eq!(write_notes("Release night", TRANSCRIPT, None, None, &|| true), Err(Failure::Stopped));
    assert!(write_notes("Release night", TRANSCRIPT, None, None, &|| false).is_ok());
    let done = finished("room-1", Err(Failure::Stopped), true);
    assert_eq!(done.file, None, "the notes an earlier run wrote stay as they are");
    assert!(done.excerpt.is_empty());
    assert_eq!(t_text(&done.status), "A call started, so the notes were not finished. Write them again after the call.");
}

/// A generator that always fails, to see that the notes still come out.
struct Failing;

impl azul_localai::ask::Generator for Failing {
    fn version(&self) -> &str {
        "failing@1"
    }

    fn generate(
        &mut self,
        _system: &str,
        _user: &str,
        _limits: &azul_localai::ask::GenLimits,
        _cancel: &dyn Fn() -> bool,
        _on_text: &mut dyn FnMut(&str) -> azul_localai::ask::Flow,
    ) -> Result<azul_localai::ask::Generated, azul_localai::ask::AiError> {
        Err(azul_localai::ask::AiError::Backend("no runtime".to_string()))
    }
}

/// A generator that answers the way the notes ask.
struct Writing;

impl azul_localai::ask::Generator for Writing {
    fn version(&self) -> &str {
        "writing-1.7b@1"
    }

    fn generate(
        &mut self,
        _system: &str,
        _user: &str,
        _limits: &azul_localai::ask::GenLimits,
        _cancel: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str) -> azul_localai::ask::Flow,
    ) -> Result<azul_localai::ask::Generated, azul_localai::ask::AiError> {
        let text = "Summary: The group planned the release.\nDecisions:\n- Publish on Thursday\nAction items:\n- Bernd: send the sizes report\nOpen questions:\nnone";
        on_text(text);
        Ok(azul_localai::ask::Generated { text: text.to_string(), prompt_tokens: 10, new_tokens: 10, cut_short: false })
    }
}

#[test]
fn a_device_without_a_generator_gets_the_key_sentences_and_one_with_a_generator_writes_the_notes_and_is_named() {
    let _words = crate::l10n::in_english();
    let plain = write_notes("Release night", TRANSCRIPT, None, None, &|| false).expect("notes");
    assert_eq!(plain.source, Source::Extractive);
    assert!(plain.markdown.contains(&t("ai-summary-footer-extractive")), "{}", plain.markdown);
    let mut writing = Writing;
    let by_model = write_notes("Release night", TRANSCRIPT, None, Some(&mut writing), &|| false).expect("notes");
    assert_eq!(by_model.source, Source::Model { version: "writing-1.7b@1".to_string() });
    assert!(by_model.markdown.contains("The group planned the release."), "{}", by_model.markdown);
    assert!(by_model.markdown.contains("writing-1.7b@1"), "the footer names the model: {}", by_model.markdown);
}

#[test]
fn a_generator_that_fails_leaves_the_key_sentences_and_a_stop_ends_the_run_with_a_generator_too() {
    let _words = crate::l10n::in_english();
    let plain = write_notes("Release night", TRANSCRIPT, None, None, &|| false).expect("notes");
    let mut failing = Failing;
    let fallen_back = write_notes("Release night", TRANSCRIPT, None, Some(&mut failing), &|| false).expect("notes");
    assert_eq!(fallen_back.source, Source::Extractive, "a model that fails leaves the key sentences");
    assert_eq!(plain.markdown, fallen_back.markdown);
    let mut writing = Writing;
    assert_eq!(write_notes("Release night", TRANSCRIPT, None, Some(&mut writing), &|| true), Err(Failure::Stopped));
}

fn by_provider(requests: u64, error: Option<RemoteError>) -> Output {
    Output {
        markdown: "# Title\n\nA line.\n".to_string(),
        source: Source::Model { version: "remote:openai:gpt-4o-mini".to_string() },
        sent: Some(Sent { provider: "OpenAI".to_string(), requests, error }),
        empty: false,
    }
}

#[test]
fn notes_a_provider_wrote_say_where_the_transcript_went() {
    let _words = crate::l10n::in_english();
    let done = finished("room-1", Ok(by_provider(3, None)), true);
    assert_eq!(done.sent.as_ref().map(t_text), Some("Sent to OpenAI".to_string()));
    assert_eq!(done.problem, None);
    assert!(done.file.is_some(), "the notes are written like any others");
}

#[test]
fn a_provider_that_could_not_be_used_sends_nothing_and_says_why_and_the_notes_are_the_key_sentences() {
    let _words = crate::l10n::in_english();
    let done = finished("room-1", Ok(by_provider(0, Some(RemoteError::NoKey))), true);
    assert_eq!(done.sent, None, "no request left this device, so no badge");
    assert_eq!(done.problem.as_ref().map(t_text), Some("No key is saved for this provider.".to_string()));
    assert!(done.file.is_some());
    let status = finished("room-1", Ok(by_provider(2, Some(RemoteError::Status(503)))), true);
    assert!(status.sent.is_some(), "requests left before the provider failed");
    assert_eq!(status.problem.as_ref().map(t_text), Some("The provider returned status 503.".to_string()));
}

#[test]
fn notes_written_on_this_device_have_no_badge_and_no_problem_line() {
    let _words = crate::l10n::in_english();
    let done = finished("room-1", Ok(output("# Title\n")), true);
    assert_eq!((done.sent, done.problem), (None, None));
    let mut s = MeetState::new("Ada", make_kit());
    s.notes.begin("room-1");
    s.notes.end("room-1", Text::key("azmeet-notes-written"), Vec::new());
    s.notes.provider(Some(ai_remote::sent_to("OpenAI")), Some(ai_remote::said(&RemoteError::Network)));
    let v = view(&s, "room-1");
    assert_eq!(v.sent, "Sent to OpenAI");
    assert_eq!(v.problem, "The provider could not be reached.");
    s.notes.begin("room-1");
    let v = view(&s, "room-1");
    assert_eq!((v.sent.as_str(), v.problem.as_str()), ("", ""), "a new run forgets the last run's badge");
}

#[test]
fn a_stop_ends_a_provider_run_before_anything_leaves_the_device() {
    let _words = crate::l10n::in_english();
    let remote = Remote::from_preset(&azul_localai::remote::PRESETS[0]);
    assert_eq!(write_notes_at(&remote, &azul_storage::keyring::MemoryKeyring::new(), "Release night", TRANSCRIPT, None, &|| true), Err(Failure::Stopped));
}

#[test]
fn no_choice_on_the_page_means_this_device_writes_the_notes() {
    let s = MeetState::new("Ada", make_kit());
    assert_eq!(ai_remote::chosen_of(&s.kit, Use::Meet), None, "nothing is sent until the person allows a provider");
}

/// "Notes saved" stood there before the write, and stayed when the write failed.
#[test]
fn notes_are_saved_when_their_file_is_on_the_disk() {
    let _words = crate::l10n::in_english();
    let dir = azul_storage::testing::TempDir::new("meet-notes-land");
    let full = dir.path().join("a-file");
    std::fs::write(&full, "x").unwrap();
    let mut s = MeetState::new("Ada", make_kit());
    let done = finished("room-1", Ok(output("# Title\n")), true);
    let file = done.file.expect("a file to write");
    s.notes.begin("room-1");
    s.notes.end("room-1", done.status, done.excerpt);
    let file = s.notes.writes(file);
    s.files.put(vec![file]);
    let batch = s.files.take().expect("a batch");
    assert!(data_tree::batch_landed(&mut s, store::write(&full, batch)));
    assert!(view(&s, "room-1").status.starts_with("The notes could not be written: "), "{}", view(&s, "room-1").status);
    assert!(data_tree::notice_shown(&s).starts_with("1 file could not be saved: "));
    // the next file takes it along
    s.files.put(Vec::new());
    let batch = s.files.take().expect("a second try");
    assert!(data_tree::batch_landed(&mut s, store::write(dir.path(), batch)));
    assert_eq!(view(&s, "room-1").status, "Notes saved: meet/room-1/notes.md");
    assert_eq!(data_tree::notice_shown(&s), "", "the line goes when the file is there");
}

/// "Write notes" twice, with a disk that is still at the first ones: "Notes saved" was said for the second ones, which were not there yet.
#[test]
fn notes_that_are_written_twice_are_saved_when_the_second_ones_are_on_the_disk() {
    let _words = crate::l10n::in_english();
    let dir = azul_storage::testing::TempDir::new("meet-notes-twice");
    let mut s = MeetState::new("Ada", make_kit());
    let write_notes = |s: &mut MeetState, words: &str| {
        let done = finished("room-1", Ok(output(words)), true);
        s.notes.begin("room-1");
        s.notes.end("room-1", done.status, done.excerpt);
        let file = s.notes.writes(done.file.expect("a file to write"));
        s.files.put(vec![file]);
    };
    write_notes(&mut s, "# First\n");
    let first = s.files.take().expect("a batch");
    write_notes(&mut s, "# Second\n");
    data_tree::batch_landed(&mut s, store::write(dir.path(), first));
    let not_yet = view(&s, "room-1").status;
    assert!(!not_yet.starts_with("Notes saved"), "{not_yet}");
    let second = s.files.take().expect("the second ones");
    assert!(data_tree::batch_landed(&mut s, store::write(dir.path(), second)));
    assert_eq!(view(&s, "room-1").status, "Notes saved: meet/room-1/notes.md");
}
