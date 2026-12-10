//! The layout of a question for Kev-0.6B and how its answer is read. Pure functions; the tokenizer is a seam ([`Encode`]).
//!
//! Kev is not a text generator. One text (the "state") and any number of questions are packed into ONE sequence of token ids:
//!
//! ```text
//! <state> text...  <q> question...  <opt> no </opt>  <opt> yes </opt>  <decide>   <q> next question ...
//! ```
//!
//! The graph returns one number per token. The score of an option is the number at that option's end token, and the answer of a
//! question is the softmax over its options: for a yes/no question, the chance of "yes". Source: the model card of
//! `onnx-community/kev-0.6b-ONNX` (its Transformers.js recipe) and `kev-core.js` of the vianney extension, which this ports.

use crate::limits::{cap, Limits, Note};

/// The five delimiter tokens of `config.json`.
pub const STATE: u32 = 151_659;
pub const QUESTION: u32 = 151_660;
pub const OPTION_START: u32 = 151_648;
pub const OPTION_END: u32 = 151_649;
pub const DECIDE: u32 = 151_661;

/// Turns text into token ids WITHOUT special tokens (the tokenizer of the model's `tokenizer.json`).
pub trait Encode {
    fn encode(&self, text: &str) -> Vec<u32>;
}

/// `<|name|>` becomes `<¦name¦>`, so that a mail can never forge a delimiter.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("<|") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        match after.find("|>") {
            Some(end) if end > 0 && after[..end].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                out.push_str("<¦");
                out.push_str(&after[..end]);
                out.push_str("¦>");
                rest = &after[end + 2..];
            }
            _ => {
                out.push_str("<|");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A packed sequence and where to read the answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sequence {
    pub input_ids: Vec<i64>,
    /// Per question: the positions of the end tokens of "no" and of "yes".
    pub groups: Vec<[usize; 2]>,
    /// The text was cut to fit.
    pub text_cut: Option<Note>,
}

/// Lays out `state` and `questions` (each answered yes or no).
///
/// # Errors
///
/// A [`Note`] when a question alone is longer than the model's sequence allows.
pub fn layout(enc: &dyn Encode, state: &str, questions: &[&str], limits: &Limits) -> Result<Sequence, Note> {
    let (count, _) = cap("ai-limit-questions", questions.len(), limits.questions);
    let no = enc.encode("no");
    let yes = enc.encode("yes");
    let mut branches: Vec<(Vec<i64>, [usize; 2])> = Vec::new();
    for question in &questions[..count] {
        let mut branch: Vec<i64> = vec![i64::from(QUESTION)];
        branch.extend(enc.encode(&escape(question)).into_iter().map(i64::from));
        let mut ends = [0usize; 2];
        for (slot, option) in [&no, &yes].into_iter().enumerate() {
            branch.push(i64::from(OPTION_START));
            branch.extend(option.iter().map(|t| i64::from(*t)));
            branch.push(i64::from(OPTION_END));
            ends[slot] = branch.len() - 1;
        }
        branch.push(i64::from(DECIDE));
        branches.push((branch, ends));
    }
    let longest = branches.iter().map(|(b, _)| b.len()).max().unwrap_or(0);
    // The state delimiter counts against the budget.
    let Some(budget) = limits.kev_sequence_tokens.checked_sub(1 + longest) else {
        return Err(Note { key: "ai-limit-question-long", asked: (longest + 1) as u64, used: limits.kev_sequence_tokens as u64 });
    };
    let tokens = enc.encode(&escape(state));
    let (keep, text_cut) = cap("ai-limit-text-tokens", tokens.len(), limits.kev_state_tokens.min(budget));
    let mut input_ids: Vec<i64> = vec![i64::from(STATE)];
    input_ids.extend(tokens[..keep].iter().map(|t| i64::from(*t)));
    let mut groups = Vec::new();
    for (branch, ends) in branches {
        let base = input_ids.len();
        input_ids.extend(branch);
        groups.push([base + ends[0], base + ends[1]]);
    }
    Ok(Sequence { input_ids, groups, text_cut })
}

/// The chance of "yes" for each question, from the graph's output (one number per token). `None` for a question whose numbers are
/// not finite or out of range.
#[must_use]
pub fn p_yes(logits: &[f32], groups: &[[usize; 2]]) -> Vec<Option<f32>> {
    groups
        .iter()
        .map(|g| {
            let (no, yes) = (*logits.get(g[0])?, *logits.get(g[1])?);
            if !no.is_finite() || !yes.is_finite() {
                return None;
            }
            let m = no.max(yes);
            let (a, b) = ((no - m).exp(), (yes - m).exp());
            Some(b / (a + b))
        })
        .collect()
}

#[cfg(test)]
#[path = "kev_test.rs"]
mod kev_test;
