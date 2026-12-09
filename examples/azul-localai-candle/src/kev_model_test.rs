use std::io::Cursor;

use azul_localai::{
    ask::{AiError, Classifier},
    kev,
    limits::Limits,
};
use candle_core::quantized::gguf_file::Content;

use crate::{
    kev_model::{layout_of, CandleKev, Delimiters, KevModel, MAX_PACKED_TOKENS},
    testmodel::{tiny_gguf, tiny_kev_gguf, tiny_tokenizer, HEAD_DP},
};

fn kev_model(seed: u64, temperature: f32) -> KevModel {
    let mut cursor = Cursor::new(tiny_kev_gguf(seed, temperature));
    let content = Content::read(&mut cursor).unwrap();
    KevModel::from_gguf(&content, &mut cursor).unwrap()
}

const D: Delimiters = Delimiters::published();

/// state: S a b c / question 1: Q x OPT n END OPT y END DECIDE / question 2: Q z w OPT n END OPT y END DECIDE
fn packed(q1: &[u32], q2: &[u32]) -> (Vec<u32>, Vec<usize>, Vec<usize>) {
    let state = vec![D.state, 10, 11, 12];
    let branch = |q: &[u32]| {
        let mut b = vec![D.question];
        b.extend_from_slice(q);
        let mut ends = Vec::new();
        for opt in [[70u32, 71], [80, 81]] {
            b.push(D.option_start);
            b.extend_from_slice(&opt);
            b.push(D.option_end);
            ends.push(b.len() - 1);
        }
        b.push(D.decide);
        (b, ends)
    };
    let (b1, e1) = branch(q1);
    let (b2, e2) = branch(q2);
    let mut ids = state.clone();
    let base1 = ids.len();
    ids.extend(&b1);
    let base2 = ids.len();
    ids.extend(&b2);
    let first: Vec<usize> = e1.iter().map(|e| base1 + e).collect();
    let second: Vec<usize> = e2.iter().map(|e| base2 + e).collect();
    (ids, first, second)
}

fn alone(q: &[u32]) -> (Vec<u32>, Vec<usize>) {
    let (ids, first, _) = packed(q, &[]);
    // the second question has no tokens of its own: cut the sequence after the first one
    let cut = ids.iter().rposition(|&t| t == D.question).unwrap();
    (ids[..cut].to_vec(), first)
}

fn close(a: &[f32], b: &[f32], tolerance: f32) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() <= tolerance, "{a:?} vs {b:?}");
    }
}

#[test]
fn segments_and_positions_come_from_the_delimiters() {
    let (ids, _, _) = packed(&[20, 21], &[30]);
    let l = layout_of(&ids, &D);
    assert_eq!(l.segments.len(), ids.len());
    // the state: 4 tokens, positions 0 to 3
    assert_eq!(&l.segments[..4], &[0, 0, 0, 0]);
    assert_eq!(&l.positions[..4], &[0, 1, 2, 3]);
    // the first question starts at index 4 and its first token has position 4 (the state length)
    assert_eq!(l.segments[4], 1);
    assert_eq!(l.positions[4], 4);
    // the second question starts at its <q> token and its positions restart after the state, not after the first question
    let second = ids.iter().rposition(|&t| t == D.question).unwrap();
    assert_eq!(l.segments[second], 2);
    assert_eq!(l.positions[second], 4);
    assert_eq!(l.positions[second + 1], 5);
    // the <decide> token of each question
    let decides: Vec<usize> = ids.iter().enumerate().filter(|(_, &t)| t == D.decide).map(|(i, _)| i).collect();
    assert_eq!(l.decide, vec![None, Some(decides[0]), Some(decides[1])]);
}

#[test]
fn a_sequence_without_a_question_is_all_state() {
    let l = layout_of(&[D.state, 1, 2, 3], &D);
    assert_eq!(l.segments, vec![0, 0, 0, 0]);
    assert_eq!(l.positions, vec![0, 1, 2, 3]);
    assert_eq!(l.decide, vec![None]);
}

#[test]
fn a_question_does_not_see_another_question() {
    let m = kev_model(3, 1.0);
    let (ids, first, second) = packed(&[20, 21], &[30]);
    let all: Vec<usize> = first.iter().chain(&second).copied().collect();
    let together = m.logits_at(&ids, &all, &|| false).unwrap().unwrap();
    let (ids1, wanted1) = alone(&[20, 21]);
    let one = m.logits_at(&ids1, &wanted1, &|| false).unwrap().unwrap();
    close(&together[..2], &one, 1e-4);
    // the second question alone: the state and its own branch, nothing of the first question in between
    let q2_start = ids.iter().rposition(|&t| t == D.question).unwrap();
    let state_len = 4;
    let mut only_second: Vec<u32> = ids[..state_len].to_vec();
    only_second.extend(&ids[q2_start..]);
    let shifted: Vec<usize> = second.iter().map(|w| w - q2_start + state_len).collect();
    let two = m.logits_at(&only_second, &shifted, &|| false).unwrap().unwrap();
    close(&together[2..], &two, 1e-4);
    assert!(together.iter().all(|z| z.is_finite()));
}

#[test]
fn the_scores_are_the_head_applied_to_the_hidden_states() {
    let m = kev_model(5, 1.0);
    let (ids, first, _) = packed(&[20, 21], &[30]);
    let layout = layout_of(&ids, &D);
    let h = m.hidden(&ids, &layout, &|| false).unwrap().unwrap().to_vec2::<f32>().unwrap();
    // the head, read from the file again and applied by hand
    let mut cursor = Cursor::new(tiny_kev_gguf(5, 1.0));
    let content = Content::read(&mut cursor).unwrap();
    let dev = candle_core::Device::Cpu;
    let mut get = |name: &str| content.tensor(&mut cursor, name, &dev).unwrap().dequantize(&dev).unwrap();
    let (qw, qb) = (get("kev.head_q.weight").to_vec2::<f32>().unwrap(), get("kev.head_q.bias").to_vec1::<f32>().unwrap());
    let (kw, kb) = (get("kev.head_k.weight").to_vec2::<f32>().unwrap(), get("kev.head_k.bias").to_vec1::<f32>().unwrap());
    let project = |w: &Vec<Vec<f32>>, b: &Vec<f32>, x: &Vec<f32>| -> Vec<f32> { (0..HEAD_DP).map(|r| b[r] + w[r].iter().zip(x).map(|(a, c)| a * c).sum::<f32>()).collect() };
    let decide = layout.decide[1].unwrap();
    let q = project(&qw, &qb, &h[decide]);
    let expected: Vec<f32> = first
        .iter()
        .map(|&i| {
            let k = project(&kw, &kb, &h[i]);
            k.iter().zip(&q).map(|(a, b)| a * b).sum::<f32>() / (HEAD_DP as f32).sqrt()
        })
        .collect();
    let got = m.logits_at(&ids, &first, &|| false).unwrap().unwrap();
    close(&got, &expected, 1e-4);
    assert!(got[0] != got[1], "the two options score differently");
}

#[test]
fn the_temperature_divides_the_scores() {
    let (ids, first, _) = packed(&[20, 21], &[30]);
    let one = kev_model(5, 1.0).logits_at(&ids, &first, &|| false).unwrap().unwrap();
    let two = kev_model(5, 2.0).logits_at(&ids, &first, &|| false).unwrap().unwrap();
    let half: Vec<f32> = one.iter().map(|x| x / 2.0).collect();
    close(&two, &half, 1e-5);
    assert_eq!(kev_model(5, 2.0).temperature(), 2.0);
}

#[test]
fn a_state_token_and_a_question_without_decide_have_no_score() {
    let m = kev_model(3, 1.0);
    let (mut ids, first, _) = packed(&[20, 21], &[30]);
    // a state token, and the first end token
    let z = m.logits_at(&ids, &[1, first[0]], &|| false).unwrap().unwrap();
    assert!(z[0].is_nan());
    assert!(z[1].is_finite());
    // cut the sequence before the <decide> of the last question: its end tokens have no query
    let last_decide = ids.iter().rposition(|&t| t == D.decide).unwrap();
    ids.truncate(last_decide);
    let end = ids.len() - 1;
    let z = m.logits_at(&ids, &[end], &|| false).unwrap().unwrap();
    assert!(z[0].is_nan());
}

#[test]
fn a_position_outside_the_sequence_and_a_long_sequence_are_errors() {
    let m = kev_model(3, 1.0);
    let (ids, _, _) = packed(&[20], &[30]);
    assert!(m.logits_at(&ids, &[ids.len()], &|| false).is_err());
    assert!(m.logits_at(&[], &[], &|| false).is_err());
    let long = vec![D.state; MAX_PACKED_TOKENS + 1];
    assert!(m.logits_at(&long, &[0], &|| false).is_err());
}

#[test]
fn cancel_stops_the_pass() {
    let m = kev_model(3, 1.0);
    let (ids, first, _) = packed(&[20], &[30]);
    assert!(m.logits_at(&ids, &first, &|| true).unwrap().is_none());
}

#[test]
fn a_file_without_a_head_is_not_a_kev_file() {
    let mut cursor = Cursor::new(tiny_gguf(1));
    let content = Content::read(&mut cursor).unwrap();
    let err = KevModel::from_gguf(&content, &mut cursor).err().expect("refused");
    assert!(err.to_string().contains("kev."), "{err}");
}

fn classifier(seed: u64) -> CandleKev {
    CandleKev::new(kev_model(seed, 1.0), tiny_tokenizer(), "tiny", Limits::DEFAULT).unwrap()
}

#[test]
fn the_classifier_answers_every_question_with_a_chance() {
    let mut c = classifier(9);
    assert_eq!(c.version(), "tiny");
    let answers = c.ask("hello there", &["is this a greeting?", "is this a bill?"], &|| false).unwrap();
    assert_eq!(answers.len(), 2);
    for a in &answers {
        let p = a.expect("an answer");
        assert!(p > 0.0 && p < 1.0, "{p}");
    }
    // the same input gives the same answer
    assert_eq!(c.ask("hello there", &["is this a greeting?", "is this a bill?"], &|| false).unwrap(), answers);
}

#[test]
fn a_question_gets_the_same_chance_alone_and_with_others() {
    let mut c = classifier(9);
    let together = c.ask("hello there", &["is this a greeting?", "is this a bill?"], &|| false).unwrap();
    let first = c.ask("hello there", &["is this a greeting?"], &|| false).unwrap();
    let second = c.ask("hello there", &["is this a bill?"], &|| false).unwrap();
    assert!((together[0].unwrap() - first[0].unwrap()).abs() < 1e-4, "{together:?} {first:?}");
    assert!((together[1].unwrap() - second[0].unwrap()).abs() < 1e-4, "{together:?} {second:?}");
}

#[test]
fn the_classifier_cancels_and_answers_nothing_to_no_questions() {
    let mut c = classifier(9);
    assert_eq!(c.ask("text", &["a?"], &|| true), Err(AiError::Cancelled));
    assert_eq!(c.ask("text", &[], &|| false), Ok(vec![]));
}

#[test]
fn more_questions_than_the_cap_get_no_answer_and_a_text_is_cut() {
    let mut c = classifier(9);
    let questions: Vec<&str> = vec!["a?"; 40];
    let answers = c.ask("text", &questions, &|| false).unwrap();
    assert_eq!(answers.len(), 40);
    assert!(answers[..Limits::DEFAULT.questions].iter().all(Option::is_some));
    assert!(answers[Limits::DEFAULT.questions..].iter().all(Option::is_none));
    // a text of more than 384 tokens is cut, not refused
    let long = "word ".repeat(2000);
    assert!(c.ask(&long, &["a?"], &|| false).unwrap()[0].is_some());
}

#[test]
fn a_question_too_long_for_the_sequence_is_too_large() {
    let mut c = classifier(9);
    let huge = "x".repeat(5000);
    match c.ask("text", &[huge.as_str()], &|| false) {
        Err(AiError::TooLarge(note)) => assert_eq!(note.key, "ai-limit-question-long"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_with_other_delimiters_is_refused() {
    let mut bytes = tiny_kev_gguf(1, 1.0);
    // the first four bytes equal to the decide id are its metadata value (the metadata comes before the tensors): flip one bit
    let needle = kev::DECIDE.to_le_bytes();
    let at = bytes.windows(4).position(|w| w == needle).expect("the decide id");
    bytes[at] ^= 1;
    let mut cursor = Cursor::new(bytes);
    let content = Content::read(&mut cursor).unwrap();
    let model = KevModel::from_gguf(&content, &mut cursor).unwrap();
    assert_ne!(model.delimiters(), Delimiters::published());
    assert!(CandleKev::new(model, tiny_tokenizer(), "x", Limits::DEFAULT).is_err());
}
