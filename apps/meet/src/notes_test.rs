use azul_localai::{
    ask::{AiError, Flow, GenLimits, Generated, Generator},
    limits::Limits,
    summary::{Source, Step},
};

use crate::notes::{notes_key, transcript_key, write, Writer};

const TRANSCRIPT: &str = concat!(
    r#"{"t0_us":1000000,"t1_us":4000000,"speaker":"Dana","text":"We will ship the new release on Friday after the final review."}"#,
    "\n",
    r#"{"t0_us":5000000,"t1_us":9000000,"speaker":"Sam","text":"I will send the budget to finance by Monday so they can plan."}"#,
    "\n",
    r#"{"t0_us":10000000,"t1_us":12000000,"speaker":"Dana","text":"Who is going to take care of the translations for the website?"}"#,
    "\n",
    "this line is not json\n",
    r#"{"t0_us":13000000,"speaker":"Sam","text":"   "}"#,
    "\n",
);

const CHAT: &str = concat!(
    r#"{"id":"a","name":"Sam","text":"The plan is here: https://example.org/plan.pdf, please read it.","mine":false,"ts":1}"#,
    "\n",
    r#"{"id":"b","name":"Dana","text":"Thanks. Same link again https://example.org/plan.pdf and (https://example.org/notes).","mine":true,"ts":2}"#,
    "\n",
);

struct Fake {
    answer: Result<&'static str, AiError>,
    calls: usize,
}

impl Generator for Fake {
    fn version(&self) -> &str {
        "fake-1.7b@1"
    }

    fn generate(&mut self, _s: &str, _u: &str, _l: &GenLimits, cancel: &dyn Fn() -> bool, on_text: &mut dyn FnMut(&str) -> Flow) -> Result<Generated, AiError> {
        self.calls += 1;
        if cancel() {
            return Err(AiError::Cancelled);
        }
        match &self.answer {
            Ok(text) => {
                on_text(text);
                Ok(Generated { text: (*text).to_string(), prompt_tokens: 10, new_tokens: 10, cut_short: false })
            }
            Err(e) => Err(e.clone()),
        }
    }
}

fn never() -> bool {
    false
}

#[test]
fn the_notes_live_next_to_the_transcript_in_the_meeting_folder() {
    assert_eq!(transcript_key("abc-defg-hij").as_deref(), Some("meet/abc-defg-hij/transcript.jsonl"));
    assert_eq!(notes_key("abc-defg-hij").as_deref(), Some("meet/abc-defg-hij/notes.md"));
    assert_eq!(notes_key("  "), None);
}

#[test]
fn without_a_model_the_notes_are_key_sentences_and_say_so() {
    let _words = crate::l10n::in_english();
    let out = write("Launch", TRANSCRIPT, Some(CHAT), Writer::KeySentences, &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
    assert!(!out.empty);
    assert_eq!(out.source, Source::Extractive);
    assert_eq!(out.model_error, None);
    assert!(out.markdown.starts_with("# Launch\n"));
    assert!(out.markdown.contains("## Decisions\n\n- Dana: We will ship the new release on Friday"));
    assert!(out.markdown.contains("## Tasks\n\n- Sam: I will send the budget to finance by Monday"));
    assert!(out.markdown.contains("## Open questions\n\n- Dana: Who is going to take care of the translations for the website?"));
    assert!(out.markdown.contains("## Links from the chat\n\n- https://example.org/plan.pdf\n- https://example.org/notes\n"));
    let footer = azul_appkit::l10n::t("ai-summary-footer-extractive");
    assert!(out.markdown.trim_end().ends_with(&format!("_{footer}_")), "{}", out.markdown);
    assert!(footer.contains("without AI"), "{footer}");
    // the chat's link was found once, with no comma and no bracket
    assert_eq!(out.markdown.matches("https://example.org/plan.pdf").count(), 1);
}

#[test]
fn a_model_writes_the_notes_and_the_footer_names_it() {
    let _words = crate::l10n::in_english();
    let mut fake = Fake { answer: Ok("Summary: The group planned the launch.\nDecisions:\n- Ship on Friday\nAction items:\n- Sam: send the budget\nOpen questions:\nnone"), calls: 0 };
    let mut steps: Vec<Step> = Vec::new();
    let out = write("Launch", TRANSCRIPT, None, Writer::Model(&mut fake), &Limits::DEFAULT, &never, &mut |s| steps.push(s)).unwrap();
    assert_eq!(out.source, Source::Model { version: "fake-1.7b@1".to_string() });
    assert!(out.markdown.contains("## Summary\n\nThe group planned the launch."));
    assert!(out.markdown.contains("- Ship on Friday"));
    assert!(out.markdown.trim_end().ends_with("_Written on this device by fake-1.7b@1. Check names and numbers against the transcript._"));
    assert!(fake.calls >= 2, "a chunk and the merge");
    assert!(!steps.is_empty());
}

#[test]
fn a_model_that_fails_leaves_the_key_sentences_and_the_reason() {
    let _words = crate::l10n::in_english();
    for (error, key) in [(AiError::Backend("boom".into()), "ai-error-backend"), (AiError::NoModel, "ai-error-no-model")] {
        let mut fake = Fake { answer: Err(error), calls: 0 };
        let out = write("Launch", TRANSCRIPT, None, Writer::Model(&mut fake), &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
        assert_eq!(out.source, Source::Extractive);
        assert_eq!(out.model_error, Some(key));
        assert!(out.markdown.contains(&azul_appkit::l10n::t("ai-summary-footer-extractive")), "{}", out.markdown);
        assert!(out.markdown.contains("- Dana: We will ship"));
    }
}

#[test]
fn a_cancel_gives_nothing_to_write() {
    let _words = crate::l10n::in_english();
    let mut fake = Fake { answer: Ok("Summary: x"), calls: 0 };
    let result = write("Launch", TRANSCRIPT, None, Writer::Model(&mut fake), &Limits::DEFAULT, &|| true, &mut |_| {});
    assert_eq!(result, Err(AiError::Cancelled));
}

#[test]
fn a_transcript_without_a_line_is_empty_and_says_there_is_nothing_yet() {
    let _words = crate::l10n::in_english();
    let out = write("Launch", "not json\n\n", None, Writer::KeySentences, &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
    assert!(out.empty);
    assert!(out.markdown.contains("No summary available yet."));
    assert_eq!(out.model_error, None);
}

#[test]
fn a_transcript_over_the_ceiling_is_cut_and_the_notes_say_how_much() {
    let _words = crate::l10n::in_english();
    let limits = Limits { transcript_lines: 2, ..Limits::DEFAULT };
    let out = write("Launch", TRANSCRIPT, None, Writer::KeySentences, &limits, &never, &mut |_| {}).unwrap();
    assert_eq!(out.notes.len(), 1);
    assert_eq!(out.notes[0].key, "ai-limit-transcript");
    assert!(out.markdown.contains("Only the first 2 of 3 lines of the transcript were read."), "{}", out.markdown);
}

#[test]
fn the_german_notes_have_german_headings_and_footer() {
    let _words = crate::l10n::speak_in(azul_appkit::args::LanguagePref::German, "de-DE");
    let out = write("Start", TRANSCRIPT, None, Writer::KeySentences, &Limits::DEFAULT, &never, &mut |_| {}).unwrap();
    assert!(out.markdown.contains("## Entscheidungen"), "{}", out.markdown);
    assert!(out.markdown.contains("## Aufgaben"));
    let footer = azul_appkit::l10n::t("ai-summary-footer-extractive");
    assert!(out.markdown.contains(&footer) && footer.contains("ohne KI"), "{footer}: {}", out.markdown);
}

#[test]
fn every_ai_key_the_two_modules_name_is_a_key_of_the_crate() {
    let keys = azul_localai::words::keys();
    for (file, source) in [("notes.rs", include_str!("notes.rs")), ("transcript.rs", include_str!("transcript.rs"))] {
        let mut rest = source;
        while let Some(at) = rest.find("\"ai-") {
            let tail = &rest[at + 1..];
            let end = tail.find('"').unwrap_or(tail.len());
            let key = &tail[..end];
            if key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
                assert!(keys.contains(&key), "{file} names {key}, which azul_localai::words::keys() lacks");
            }
            rest = &tail[end..];
        }
    }
}
