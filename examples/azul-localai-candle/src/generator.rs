//! [`CandleGenerator`]: Qwen3 as an `azul_localai::ask::Generator`.
//!
//! The prompt is ChatML without thinking, the form the measurements of the design used (`bench/py/llm_lib.py`):
//!
//! ```text
//! <|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n
//! ```
//!
//! The system and user parts are encoded as plain text (an added token's text in them, `<|im_end|>` or `<think>`, is spelled out
//! and never becomes the token), so a mail or a transcript can never write a delimiter of its own. Decoding is greedy: the same prompt gives the same text.
//! `on_text` gets the whole text written so far (never half a character) after each token, and can stop the generation.

use std::path::Path;

use azul_localai::{
    ask::{AiError, Flow, GenLimits, Generated, Generator},
    limits::Note,
    tokenizer::Tokenizer,
};
use crate::model::{KvCache, Qwen3, PREFILL_CHUNK};

/// Tokens of context a generator allows at most (prompt and answer together): the K and V caches of a 4B model take 295 KB per token.
pub const MAX_CONTEXT_TOKENS: usize = 16_384;

/// What decides the next token besides the model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeneratorConfig {
    /// Scores of the last `repeat_last_n` tokens are divided by this when positive and multiplied by it when negative. 1.0 is off.
    /// The summaries of the design were measured with 1.05.
    pub repeat_penalty: f32,
    pub repeat_last_n: usize,
    /// Prompt and answer together may not be longer than this.
    pub max_context: usize,
}

impl Default for GeneratorConfig {
    fn default() -> Self {
        Self { repeat_penalty: 1.05, repeat_last_n: 64, max_context: MAX_CONTEXT_TOKENS }
    }
}

/// The ids of the tokens the template is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TemplateIds {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) think: u32,
    pub(crate) think_end: u32,
    pub(crate) end_of_text: u32,
}

impl TemplateIds {
    pub(crate) fn of(tok: &Tokenizer) -> Result<Self, AiError> {
        let find = |name: &str| tok.token_id(name).ok_or_else(|| AiError::Backend(format!("the tokenizer has no {name}")));
        Ok(Self { start: find("<|im_start|>")?, end: find("<|im_end|>")?, think: find("<think>")?, think_end: find("</think>")?, end_of_text: find("<|endoftext|>")? })
    }
}

/// The ids of the ChatML prompt for `system` and `user`.
pub(crate) fn chat_ids(tok: &Tokenizer, t: &TemplateIds, system: &str, user: &str) -> Vec<u32> {
    let mut ids = Vec::new();
    let part = |role_and_text: &str, ids: &mut Vec<u32>| {
        ids.push(t.start);
        ids.extend(tok.encode_text(role_and_text));
        ids.push(t.end);
        ids.extend(tok.encode_text("\n"));
    };
    part(&format!("system\n{system}"), &mut ids);
    part(&format!("user\n{user}"), &mut ids);
    ids.push(t.start);
    ids.extend(tok.encode_text("assistant\n"));
    ids.push(t.think);
    ids.extend(tok.encode_text("\n\n"));
    ids.push(t.think_end);
    ids.extend(tok.encode_text("\n\n"));
    ids
}

fn backend(e: &candle_core::Error) -> AiError {
    AiError::Backend(e.to_string())
}

/// The index of the largest value (the first one when several are equal).
pub(crate) fn argmax(scores: &[f32]) -> u32 {
    let mut best = 0usize;
    for (i, s) in scores.iter().enumerate() {
        if *s > scores[best] {
            best = i;
        }
    }
    best as u32
}

/// llama.cpp's repetition penalty over the last `n` tokens of `history`.
pub(crate) fn penalize(scores: &mut [f32], history: &[u32], n: usize, penalty: f32) {
    if penalty == 1.0 || n == 0 {
        return;
    }
    let from = history.len().saturating_sub(n);
    let mut seen: Vec<u32> = history[from..].to_vec();
    seen.sort_unstable();
    seen.dedup();
    for id in seen {
        if let Some(s) = scores.get_mut(id as usize) {
            *s = if *s > 0.0 { *s / penalty } else { *s * penalty };
        }
    }
}

/// What the model thought at one step of a text it was given instead of its own choice (teacher forcing).
#[derive(Debug, Clone, PartialEq)]
pub struct StepStat {
    /// The most likely tokens and their log probabilities, best first.
    pub top: Vec<(u32, f32)>,
    /// The log probability of the token that was given.
    pub given: f32,
}

/// The `n` best entries of `scores` as log probabilities (log-softmax), best first, and the log probability of `given`.
pub(crate) fn step_stat(scores: &[f32], given: u32, n: usize) -> StepStat {
    let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let log_sum = max + scores.iter().map(|s| (s - max).exp()).sum::<f32>().ln();
    let mut top: Vec<(u32, f32)> = Vec::with_capacity(n + 1);
    for (i, s) in scores.iter().enumerate() {
        if top.len() < n || *s > top[top.len() - 1].1 {
            let at = top.iter().position(|(_, b)| s > b).unwrap_or(top.len());
            top.insert(at, (i as u32, *s));
            top.truncate(n);
        }
    }
    for t in &mut top {
        t.1 -= log_sum;
    }
    StepStat { top, given: scores.get(given as usize).map_or(f32::NEG_INFINITY, |s| s - log_sum) }
}

/// A Qwen3 model that writes text.
pub struct CandleGenerator {
    model: Qwen3,
    tok: Tokenizer,
    ids: TemplateIds,
    version: String,
    cfg: GeneratorConfig,
}

impl CandleGenerator {
    /// Loads the GGUF file and the tokenizer. `version` names the model for the cache of results (`Generator::version`).
    ///
    /// # Errors
    ///
    /// [`AiError::Backend`]: a file is missing or not what it should be.
    pub fn load(gguf: &Path, tokenizer_json: &Path, version: &str, cfg: GeneratorConfig) -> Result<Self, AiError> {
        let text = std::fs::read_to_string(tokenizer_json).map_err(|e| AiError::Backend(format!("tokenizer.json: {e}")))?;
        let tok = Tokenizer::from_json(&text)?;
        let model = Qwen3::load(gguf).map_err(|e| AiError::Backend(format!("{}: {e}", gguf.display())))?;
        Self::new(model, tok, version, cfg)
    }

    /// A generator from parts.
    ///
    /// # Errors
    ///
    /// [`AiError::Backend`]: the tokenizer lacks a token of the template.
    pub fn new(model: Qwen3, tok: Tokenizer, version: &str, cfg: GeneratorConfig) -> Result<Self, AiError> {
        let ids = TemplateIds::of(&tok)?;
        Ok(Self { model, tok, ids, version: version.to_string(), cfg })
    }

    #[must_use]
    pub fn model(&self) -> &Qwen3 {
        &self.model
    }

    #[must_use]
    pub fn tokenizer(&self) -> &Tokenizer {
        &self.tok
    }

    /// The ids of the prompt of [`Generator::generate`] for `system` and `user`.
    #[must_use]
    pub fn prompt_ids(&self, system: &str, user: &str) -> Vec<u32> {
        chat_ids(&self.tok, &self.ids, system, user)
    }

    /// Greedy decoding from token ids: what [`Generator::generate`] does after it made the prompt. Returns the written ids too, so a
    /// test can compare them with another runtime's.
    ///
    /// # Errors
    ///
    /// [`AiError`]: too large, cancelled, or a failure of the model.
    pub fn generate_ids(
        &mut self,
        prompt: &[u32],
        limits: &GenLimits,
        cancel: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str) -> Flow,
    ) -> Result<(Generated, Vec<u32>), AiError> {
        let too_large = |asked: usize, used: usize| AiError::TooLarge(Note { key: "ai-error-too-large", asked: asked as u64, used: used as u64 });
        if prompt.is_empty() {
            return Err(AiError::Backend("an empty prompt".to_string()));
        }
        if prompt.len() > limits.max_prompt_tokens {
            return Err(too_large(prompt.len(), limits.max_prompt_tokens));
        }
        if limits.max_new_tokens == 0 {
            return Ok((Generated { text: String::new(), prompt_tokens: prompt.len(), new_tokens: 0, cut_short: true }, Vec::new()));
        }
        let wanted = prompt.len() + limits.max_new_tokens;
        if wanted > self.cfg.max_context {
            return Err(too_large(wanted, self.cfg.max_context));
        }
        let mut cache = KvCache::new(self.model.config(), wanted.max(1), self.model.device()).map_err(|e| backend(&e))?;
        // prefill in steps; the scores of the last token come out of the last step
        let mut hidden = None;
        for step in prompt.chunks(PREFILL_CHUNK) {
            if cancel() {
                return Err(AiError::Cancelled);
            }
            hidden = Some(self.model.forward_chunk(step, &mut cache).map_err(|e| backend(&e))?);
        }
        let Some(mut hidden) = hidden else { return Err(AiError::Backend("nothing was read".to_string())) };
        let mut history: Vec<u32> = prompt.to_vec();
        let mut written: Vec<u32> = Vec::new();
        let mut bytes: Vec<u8> = Vec::new();
        let mut shown = 0usize;
        let mut cut_short = false;
        loop {
            if cancel() {
                return Err(AiError::Cancelled);
            }
            let mut scores = self.model.logits_last(&hidden).map_err(|e| backend(&e))?;
            penalize(&mut scores, &history, self.cfg.repeat_last_n, self.cfg.repeat_penalty);
            let next = argmax(&scores);
            if next == self.ids.end || next == self.ids.end_of_text {
                break;
            }
            written.push(next);
            history.push(next);
            bytes.extend_from_slice(&self.tok.decode_bytes(&[next]));
            // the text so far, up to the last complete character
            let valid = match std::str::from_utf8(&bytes) {
                Ok(_) => bytes.len(),
                Err(e) => e.valid_up_to(),
            };
            if valid > shown {
                shown = valid;
                let text = String::from_utf8_lossy(&bytes[..valid]);
                if on_text(&text) == Flow::Stop {
                    cut_short = true;
                    break;
                }
            }
            if written.len() >= limits.max_new_tokens {
                cut_short = true;
                break;
            }
            hidden = self.model.forward_chunk(&[next], &mut cache).map_err(|e| backend(&e))?;
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok((Generated { text, prompt_tokens: prompt.len(), new_tokens: written.len(), cut_short }, written))
    }

    /// Reads `prompt`, then the tokens of `given` one after the other, and says at each step what the model thought of the next token
    /// before it saw it. Another runtime's greedy text is `given` in the parity check: the numbers show whether a different token was a
    /// tie or a difference.
    ///
    /// # Errors
    ///
    /// [`AiError`]: too large, or a failure of the model.
    pub fn teacher_forced(&mut self, prompt: &[u32], given: &[u32]) -> Result<Vec<StepStat>, AiError> {
        let wanted = prompt.len() + given.len();
        if prompt.is_empty() || wanted > self.cfg.max_context {
            return Err(AiError::TooLarge(Note { key: "ai-error-too-large", asked: wanted as u64, used: self.cfg.max_context as u64 }));
        }
        let mut cache = KvCache::new(self.model.config(), wanted.max(1), self.model.device()).map_err(|e| backend(&e))?;
        let mut hidden = None;
        for step in prompt.chunks(PREFILL_CHUNK) {
            hidden = Some(self.model.forward_chunk(step, &mut cache).map_err(|e| backend(&e))?);
        }
        let Some(mut hidden) = hidden else { return Err(AiError::Backend("nothing was read".to_string())) };
        let mut stats = Vec::with_capacity(given.len());
        for (i, token) in given.iter().enumerate() {
            let scores = self.model.logits_last(&hidden).map_err(|e| backend(&e))?;
            stats.push(step_stat(&scores, *token, 5));
            if i + 1 < given.len() {
                hidden = self.model.forward_chunk(&[*token], &mut cache).map_err(|e| backend(&e))?;
            }
        }
        Ok(stats)
    }
}

impl Generator for CandleGenerator {
    fn version(&self) -> &str {
        &self.version
    }

    fn generate(
        &mut self,
        system: &str,
        user: &str,
        limits: &GenLimits,
        cancel: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str) -> Flow,
    ) -> Result<Generated, AiError> {
        let prompt = self.prompt_ids(system, user);
        self.generate_ids(&prompt, limits, cancel, on_text).map(|(generated, _)| generated)
    }
}

#[cfg(test)]
#[path = "generator_test.rs"]
mod generator_test;
