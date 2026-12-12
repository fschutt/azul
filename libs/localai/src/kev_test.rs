use crate::{
    kev::{escape, layout, p_yes, Encode, DECIDE, OPTION_END, OPTION_START, QUESTION, STATE},
    limits::Limits,
};

/// One token per character: its code plus 1000.
struct Chars;

impl Encode for Chars {
    fn encode(&self, text: &str) -> Vec<u32> {
        text.chars().map(|c| 1000 + c as u32).collect()
    }
}

fn t(c: char) -> i64 {
    i64::from(1000 + c as u32)
}

#[test]
fn a_delimiter_in_a_mail_cannot_be_forged() {
    assert_eq!(escape("hello <|fim_prefix|> world"), "hello <¦fim_prefix¦> world");
    assert_eq!(escape("a <|x|> b <|y_2|>"), "a <¦x¦> b <¦y_2¦>");
    assert_eq!(escape("no delimiter <| here"), "no delimiter <| here");
    assert_eq!(escape("empty <||> stays"), "empty <||> stays");
    assert_eq!(escape("5 < 6 |> 4"), "5 < 6 |> 4");
}

#[test]
fn one_question_is_laid_out_as_state_question_options_decide() {
    let seq = layout(&Chars, "ab", &["q"], &Limits::DEFAULT).expect("layout");
    let want = [
        i64::from(STATE), t('a'), t('b'),
        i64::from(QUESTION), t('q'),
        i64::from(OPTION_START), t('n'), t('o'), i64::from(OPTION_END),
        i64::from(OPTION_START), t('y'), t('e'), t('s'), i64::from(OPTION_END),
        i64::from(DECIDE),
    ];
    assert_eq!(seq.input_ids, want);
    assert_eq!(seq.groups, vec![[8, 13]]);
    assert_eq!(seq.text_cut, None);
}

#[test]
fn several_questions_share_the_text_and_each_has_its_own_positions() {
    let seq = layout(&Chars, "ab", &["q", "rr"], &Limits::DEFAULT).expect("layout");
    // the second branch starts right after the first one's decide token
    assert_eq!(seq.groups, vec![[8, 13], [21, 26]]);
    assert_eq!(seq.input_ids.len(), 3 + 12 + 13);
    assert_eq!(seq.input_ids[seq.groups[1][1]], i64::from(OPTION_END));
}

#[test]
fn a_long_text_is_cut_to_what_the_model_was_trained_on_and_the_cut_is_noted() {
    let text = "x".repeat(1000);
    let seq = layout(&Chars, &text, &["q"], &Limits::DEFAULT).expect("layout");
    let note = seq.text_cut.expect("a note");
    assert_eq!((note.key, note.asked, note.used), ("ai-limit-text-tokens", 1000, 384));
    assert_eq!(seq.input_ids.len(), 1 + 384 + 12);
}

#[test]
fn a_question_longer_than_the_sequence_is_refused_with_a_note() {
    let question = "q".repeat(2000);
    let note = layout(&Chars, "text", &[question.as_str()], &Limits::DEFAULT).expect_err("too long");
    assert_eq!(note.key, "ai-limit-question-long");
}

#[test]
fn more_questions_than_the_ceiling_are_dropped_not_crashed_on() {
    let questions: Vec<String> = (0..100).map(|i| format!("q{i}")).collect();
    let refs: Vec<&str> = questions.iter().map(String::as_str).collect();
    let seq = layout(&Chars, "a", &refs, &Limits::DEFAULT).expect("layout");
    assert_eq!(seq.groups.len(), Limits::DEFAULT.questions);
}

#[test]
fn the_chance_of_yes_is_the_softmax_of_the_two_end_positions() {
    let mut logits = vec![0.0f32; 20];
    logits[8] = 0.0;
    logits[13] = 3.0f32.ln();
    let p = p_yes(&logits, &[[8, 13]]);
    assert!((p[0].expect("p") - 0.75).abs() < 1e-6);
    logits[13] = f32::NAN;
    assert_eq!(p_yes(&logits, &[[8, 13]]), vec![None]);
    assert_eq!(p_yes(&logits, &[[8, 99]]), vec![None]);
    // large scores do not overflow
    logits[8] = 1000.0;
    logits[13] = 1001.0;
    assert!(p_yes(&logits, &[[8, 13]])[0].expect("p") > 0.7);
}
