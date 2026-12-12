use crate::{
    ask::{AiError, Flow, GenLimits, Generated, Generator},
    limits::Limits,
    summary::{
        chunk_prompt, chunks, extractive, merge_prompt, parse_sections, parse_transcript, render, split_long_turns, shared_links, summarize, to_markdown, unverified_terms, Headings, Line, Source, Step,
    },
};

fn line(t: u64, speaker: &str, text: &str) -> Line {
    Line { t0_us: t * 1_000_000, t1_us: t * 1_000_000 + 1, speaker: speaker.to_string(), text: text.to_string() }
}

fn words(n: usize) -> String {
    vec!["word"; n].join(" ")
}

struct Fake {
    prompts: Vec<String>,
}

impl Fake {
    fn new() -> Self {
        Self { prompts: Vec::new() }
    }
}

impl Generator for Fake {
    fn version(&self) -> &str {
        "fake@1"
    }

    fn generate(&mut self, _system: &str, user: &str, _limits: &GenLimits, cancel: &dyn Fn() -> bool, on_text: &mut dyn FnMut(&str) -> Flow) -> Result<Generated, AiError> {
        if cancel() {
            return Err(AiError::Cancelled);
        }
        self.prompts.push(user.to_string());
        let text = if user.contains("Transcript part") {
            "Decisions:\n- Speaker A: we will ship on Friday\nAction items:\n- Speaker B will send the budget by Monday\nOpen questions:\nnone"
        } else {
            "Summary: The group planned the launch. Dana joined at 14:30.\nDecisions:\n- Ship on Friday\nAction items:\n- Speaker B: send the budget by Monday\nOpen questions:\n- none"
        };
        on_text(text);
        Ok(Generated { text: text.to_string(), prompt_tokens: user.len() / 4, new_tokens: text.len() / 4, cut_short: false })
    }
}

#[test]
fn a_transcript_is_read_leniently_and_a_torn_last_line_is_skipped() {
    let text = "{\"t0_us\":1000000,\"t1_us\":2000000,\"speaker\":\"Anna\",\"text\":\"Hello everyone\"}\n\
                {\"t0_us\":3000000,\"t1_us\":4000000,\"text\":\"No speaker here\",\"lang\":\"en\",\"words\":[]}\n\
                not json at all\n\
                {\"t0_us\":5000000,\"text\":\"   \"}\n\
                {\"t0_us\":6000000,\"t1_us\":7000000,\"speaker\":\"Ben\",\"text\":\"torn";
    let (lines, notes) = parse_transcript(text, &Limits::DEFAULT);
    assert!(notes.is_empty());
    assert_eq!(lines.len(), 2);
    assert_eq!((lines[0].speaker.as_str(), lines[0].text.as_str()), ("Anna", "Hello everyone"));
    assert_eq!(lines[1].speaker, "Speaker");
}

#[test]
fn a_transcript_of_many_hours_is_cut_at_the_ceiling_and_the_cut_is_noted() {
    let mut limits = Limits::DEFAULT;
    limits.transcript_lines = 10;
    let text: String = (0..25).map(|i| format!("{{\"t0_us\":{i},\"speaker\":\"A\",\"text\":\"line {i}\"}}\n")).collect();
    let (lines, notes) = parse_transcript(&text, &limits);
    assert_eq!(lines.len(), 10);
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].key, notes[0].asked, notes[0].used), ("ai-limit-transcript", 25, 10));
}

#[test]
fn a_line_is_rendered_with_minutes_and_seconds_past_the_hour() {
    let out = render(&[line(5, "Anna", "Hi"), line(75 * 60 + 3, "Ben", "Late")]);
    assert_eq!(out, "[0:05] Anna: Hi\n[75:03] Ben: Late\n");
}

#[test]
fn chunks_end_at_a_turn_and_a_huge_turn_is_a_chunk_of_its_own() {
    let mut limits = Limits::DEFAULT;
    limits.chunk_words = 110;
    let lines = vec![line(0, "A", &words(60)), line(1, "B", &words(30)), line(2, "A", &words(50)), line(3, "B", &words(500)), line(4, "A", &words(10))];
    let (parts, note) = chunks(&lines, &limits);
    assert_eq!(note, None);
    let ranges: Vec<_> = parts.iter().map(|c| (c.lines.start, c.lines.end)).collect();
    assert_eq!(ranges, vec![(0, 2), (2, 3), (3, 4), (4, 5)]);
    assert_eq!(parts[2].words, 500);
}

#[test]
fn more_chunks_than_the_ceiling_are_dropped_with_a_note() {
    let mut limits = Limits::DEFAULT;
    limits.chunk_words = 10;
    limits.chunks = 3;
    let lines: Vec<Line> = (0..10).map(|i| line(i, "A", &words(10))).collect();
    let (parts, note) = chunks(&lines, &limits);
    assert_eq!(parts.len(), 3);
    assert_eq!(note.map(|n| (n.asked, n.used)), Some((10, 3)));
}

#[test]
fn the_prompts_have_no_placeholder_left() {
    let p = chunk_prompt(2, 5, "[0:01] A: hi");
    assert!(p.contains("part 2 of 5") && p.contains("[0:01] A: hi"));
    assert!(!p.contains("{i}") && !p.contains("{n}") && !p.contains("{text}"));
    let m = merge_prompt("Part 1: notes");
    assert!(m.contains("Part 1: notes") && !m.contains("{notes}"));
}

#[test]
fn the_models_text_is_read_into_sections_in_the_formats_models_write() {
    let (s, d, a, o) = parse_sections("Summary: The team met.\nIt agreed on a plan.\n\nDecisions:\n- Ship on Friday\n- Use the old logo\n**Action items:**\n1. Ben: send the budget\n2) Anna: book the room\n## Open questions\nnone\n");
    assert_eq!(s, "The team met. It agreed on a plan.");
    assert_eq!(d, vec!["Ship on Friday", "Use the old logo"]);
    assert_eq!(a, vec!["Ben: send the budget", "Anna: book the room"]);
    assert!(o.is_empty());
    let (s, d, _, _) = parse_sections("Summary: (three sentences)\nThe launch is planned.\nDecisions:\nOpen the shop on Monday\n");
    assert_eq!(s, "The launch is planned.");
    assert_eq!(d, vec!["Open the shop on Monday"], "a line that starts with a heading word but no colon is an item");
}

#[test]
fn names_and_numbers_the_transcript_never_says_are_found() {
    let transcript = "[0:01] Speaker A: Anna will send the budget of 12000 euros on Friday at 9:30.\n";
    let ok = "Anna sends 12000 euros at 9:30.";
    assert!(unverified_terms(ok, transcript).is_empty(), "{:?}", unverified_terms(ok, transcript));
    let bad = "The team met. Dana will pay 14000 euros at 14:30, said Marco.";
    let found = unverified_terms(bad, transcript);
    for expected in ["14000", "14:30", "Dana", "Marco"] {
        assert!(found.iter().any(|f| f == expected), "{expected} not in {found:?}");
    }
}

#[test]
fn a_word_after_the_label_of_a_speaker_the_transcript_has_is_a_sentence_start_not_a_name() {
    let transcript = "[0:01] Dana: Nobody knows yet who tells the customers.\n[0:09] Ravi: I will update the price list on Thursday.\n";
    let summary = "- Dana: No one knows who tells customers.\n- Ravi: Prepare the price list.";
    assert!(unverified_terms(summary, transcript).is_empty(), "{:?}", unverified_terms(summary, transcript));
    // A name that is made up is still found after a colon of a label the transcript does not have, and after a full stop.
    let made_up = "- Marco: Marco will call Dana. Then Priya sends it.";
    let found = unverified_terms(made_up, transcript);
    assert!(found.iter().any(|f| f == "Priya"), "{found:?}");
}

#[test]
fn a_transcript_is_summarised_in_chunks_and_one_merge_and_the_made_up_name_is_flagged() {
    let mut limits = Limits::DEFAULT;
    limits.chunk_words = 50;
    let lines: Vec<Line> = (0..6).map(|i| line(i * 10, "Speaker A", &words(40))).collect();
    let mut fake = Fake::new();
    let steps = std::cell::RefCell::new(Vec::new());
    let s = summarize(&mut fake, &lines, &limits, &|| false, &mut |st: Step| steps.borrow_mut().push(st)).expect("summary");
    assert_eq!(s.chunks, 6);
    assert_eq!(fake.prompts.len(), 6 + 1, "six notes and one merge");
    assert_eq!(s.source, Source::Model { version: "fake@1".to_string() });
    assert_eq!(s.decisions, vec!["Ship on Friday"]);
    assert_eq!(s.actions, vec!["Speaker B: send the budget by Monday"]);
    assert!(s.open.is_empty());
    assert!(s.unverified.iter().any(|u| u == "Dana") && s.unverified.iter().any(|u| u == "14:30"), "{:?}", s.unverified);
    let steps = steps.borrow();
    assert!(steps.windows(2).all(|w| w[0].done <= w[1].done));
    assert_eq!(steps.last().map(|s| s.done == s.total), Some(true));
}

#[test]
fn many_chunks_are_merged_in_groups_so_that_no_prompt_grows_without_end() {
    let mut limits = Limits::DEFAULT;
    limits.chunk_words = 10;
    let lines: Vec<Line> = (0..20).map(|i| line(i, "A", &words(10))).collect();
    let mut fake = Fake::new();
    let s = summarize(&mut fake, &lines, &limits, &|| false, &mut |_| {}).expect("summary");
    // 20 notes, then groups of six: 4 merges, then (4 <= 6) the last merge
    assert_eq!(s.chunks, 20);
    assert_eq!(fake.prompts.len(), 20 + 4 + 1);
    assert!(fake.prompts.iter().all(|p| p.len() < 20_000));
}

#[test]
fn a_cancel_stops_the_summary_with_an_error_and_no_partial_result() {
    let lines: Vec<Line> = (0..3).map(|i| line(i, "A", &words(2000))).collect();
    let mut fake = Fake::new();
    let calls = std::cell::Cell::new(0);
    let r = summarize(&mut fake, &lines, &Limits::DEFAULT, &|| {
        calls.set(calls.get() + 1);
        calls.get() > 2
    }, &mut |_| {});
    assert_eq!(r.err(), Some(AiError::Cancelled));
}

#[test]
fn the_extractive_summary_picks_lines_by_cue_words_in_english_and_german_and_writes_nothing_of_its_own() {
    let lines = vec![
        line(0, "Anna", "okay so we decided that the launch is on Friday morning"),
        line(1, "Ben", "ich schicke dir das Budget bis Freitag zu, gar kein Problem"),
        line(2, "Anna", "wer übernimmt eigentlich die Einladung der Presse zum Termin?"),
        line(3, "Ben", "short one"),
        line(4, "Anna", "wir haben beschlossen dass wir das Logo behalten wie es ist"),
        line(5, "Ben", "we will also need a second room for the demo on Friday"),
    ];
    let s = extractive(&lines, 2);
    assert_eq!(s.source, Source::Extractive);
    assert!(s.summary.is_empty());
    assert_eq!(s.decisions.len(), 2);
    assert!(s.decisions[0].starts_with("Anna: okay so we decided"));
    assert_eq!(s.actions.len(), 1);
    assert!(s.actions[0].starts_with("Ben: ich schicke"));
    assert_eq!(s.open.len(), 1);
    assert!(s.open[0].contains("Einladung"));
    assert!(s.unverified.is_empty());
}

#[test]
fn the_written_file_uses_the_apps_headings_and_leaves_out_empty_sections() {
    let h = Headings {
        summary: "Zusammenfassung".to_string(),
        decisions: "Entscheidungen".to_string(),
        actions: "Aufgaben".to_string(),
        open: "Offene Fragen".to_string(),
        links: "Links aus dem Chat".to_string(),
        footer: "Auf diesem Gerät geschrieben.".to_string(),
        unverified: "Bitte prüfen".to_string(),
    };
    let mut s = extractive(&[], 3);
    s.summary = "Das Team traf sich.".to_string();
    s.decisions = vec!["Start am Freitag".to_string()];
    s.unverified = vec!["Dana".to_string()];
    let md = to_markdown("Projekt", &s, &h);
    assert!(md.starts_with("# Projekt\n\n## Zusammenfassung\n\nDas Team traf sich.\n\n## Entscheidungen\n\n- Start am Freitag\n"));
    assert!(!md.contains("Aufgaben") && !md.contains("Offene Fragen"));
    assert!(md.contains("Bitte prüfen: Dana") && md.trim_end().ends_with("_Auf diesem Gerät geschrieben._"));
}

#[test]
fn many_short_turns_cost_more_than_their_words() {
    let mut limits = Limits::DEFAULT;
    limits.chunk_words = 100;
    // 30 turns of 2 words: 60 words, but each turn costs its label too, so they do not fit one chunk
    let lines: Vec<Line> = (0..30).map(|i| line(i, "A", "yes ok")).collect();
    let (parts, _) = chunks(&lines, &limits);
    assert!(parts.len() >= 3, "{} chunks", parts.len());
    assert_eq!(parts.iter().map(|c| c.words).sum::<usize>(), 60);
}

#[test]
fn a_turn_without_a_break_is_cut_at_word_edges_and_keeps_its_speaker() {
    let lines = vec![line(5, "Anna", &words(25)), line(9, "Ben", "short")];
    let cut = split_long_turns(&lines, 10);
    assert_eq!(cut.len(), 3 + 1);
    assert!(cut[..3].iter().all(|l| l.speaker == "Anna" && l.t0_us == lines[0].t0_us));
    assert_eq!(cut.iter().take(3).map(|l| l.text.split_whitespace().count()).collect::<Vec<_>>(), vec![10, 10, 5]);
    assert_eq!(cut[3], lines[1]);
}

#[test]
fn a_monologue_is_summarised_in_pieces_that_each_fit() {
    let mut limits = Limits::DEFAULT;
    limits.chunk_words = 100;
    let lines = vec![line(0, "Anna", &words(900))];
    let mut fake = Fake::new();
    let s = summarize(&mut fake, &lines, &limits, &|| false, &mut |_| {}).expect("summary");
    assert!(s.chunks >= 9, "{} chunks", s.chunks);
    assert!(fake.prompts.iter().all(|p| p.split_whitespace().count() < 900), "no prompt holds the whole monologue");
}

#[test]
fn links_of_the_chat_are_found_once_each_in_order_without_the_punctuation_of_the_sentence() {
    let chat = ["see https://example.org/plan. And (https://example.org/budget), thanks", "again https://example.org/plan and http://intranet/x?y=1;", "no link: https:// or ftp://old"];
    let links = shared_links(&chat, 10);
    assert_eq!(links, vec!["https://example.org/plan", "https://example.org/budget", "http://intranet/x?y=1"]);
}

#[test]
fn the_links_are_capped_and_the_written_file_has_them_under_their_heading() {
    let many: Vec<String> = (0..20).map(|i| format!("https://example.org/{i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(shared_links(&refs, 5).len(), 5);
    let h = Headings {
        summary: "Summary".to_string(),
        decisions: "Decisions".to_string(),
        actions: "Action items".to_string(),
        open: "Open questions".to_string(),
        links: "Links from the chat".to_string(),
        footer: "Written here.".to_string(),
        unverified: "Check".to_string(),
    };
    let mut s = extractive(&[], 3);
    s.links = vec!["https://example.org/plan".to_string()];
    let md = to_markdown("Talk", &s, &h);
    assert!(md.contains("## Links from the chat\n\n- https://example.org/plan\n"), "{md}");
}
