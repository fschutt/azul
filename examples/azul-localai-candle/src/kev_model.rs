//! Kev on candle: the decision model of the mail sorter, as an `azul_localai::ask::Classifier`.
//!
//! Kev is Qwen3-0.6B-Base with a merged LoRA adapter and a pointer head. It does not write text. One sequence holds a text (the
//! "state") and any number of questions; a question may look at the state and at itself, never at another question; the positions
//! of a question continue after the state. The score of an option is a dot product: the head's key of the hidden state at the end
//! of the option, against the head's query of the hidden state at the `<decide>` token of the same question, times `scale`
//! (1 / sqrt(256)), divided by the temperature the checkpoint carries.
//!
//! The published ONNX graph derives the segments and the positions from the delimiter ids. [`layout_of`] does the same here, so
//! the same ids give the same numbers. The GGUF file is the Qwen3 file of the merged weights, plus four head tensors
//! (`kev.head_q.weight`, `kev.head_q.bias`, `kev.head_k.weight`, `kev.head_k.bias`, all f32) and the metadata `kev.head_dim`,
//! `kev.scale`, `kev.temperature` and the five delimiter ids (`kev.token.*`). `bench/py/kev_convert.py` makes it.

use std::{io::Seek, path::Path};

use azul_localai::{
    ask::{AiError, Classifier},
    kev,
    limits::{Limits, Note},
    tokenizer::Tokenizer,
};
use candle_core::{
    quantized::gguf_file::{self, Content},
    Device, Result, Tensor,
};

use crate::model::{block_causal_mask, Qwen3};

/// The longest sequence one pass takes. The block mask and the attention scores grow with its square: at 2,048 tokens the scores
/// of one layer are 256 MB.
pub const MAX_PACKED_TOKENS: usize = 2048;

/// The five delimiter tokens of a Kev file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delimiters {
    pub state: u32,
    pub question: u32,
    pub option_start: u32,
    pub option_end: u32,
    pub decide: u32,
}

impl Delimiters {
    /// The ones of `config.json` of the published model, which `azul_localai::kev` lays sequences out with.
    #[must_use]
    pub const fn published() -> Self {
        Self { state: kev::STATE, question: kev::QUESTION, option_start: kev::OPTION_START, option_end: kev::OPTION_END, decide: kev::DECIDE }
    }
}

/// The segment and the position of every token of a packed sequence, and where each question's `<decide>` token is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// `0` for the state, `k` for the k-th question (a question starts at its `<q>` token).
    pub segments: Vec<usize>,
    /// The position of each token: the state counts from 0, a question continues after the state.
    pub positions: Vec<usize>,
    /// Per segment (index 0 is the state, it has none): the index of the last `<decide>` token of the segment.
    pub decide: Vec<Option<usize>>,
}

/// Derives [`Layout`] from the ids alone, as the published graph does.
#[must_use]
pub fn layout_of(ids: &[u32], d: &Delimiters) -> Layout {
    let state_len = ids.iter().position(|&t| t == d.question).unwrap_or(ids.len());
    let mut segments = Vec::with_capacity(ids.len());
    let mut positions = Vec::with_capacity(ids.len());
    let mut decide: Vec<Option<usize>> = vec![None];
    let (mut segment, mut start) = (0usize, 0usize);
    for (i, &t) in ids.iter().enumerate() {
        if t == d.question {
            segment += 1;
            start = i;
            decide.push(None);
        }
        segments.push(segment);
        positions.push(if segment == 0 { i } else { state_len + (i - start) });
        if t == d.decide && segment > 0 {
            decide[segment] = Some(i);
        }
    }
    Layout { segments, positions, decide }
}

/// The pointer head.
struct Head {
    /// `[n_embd, dp]`.
    q_w: Tensor,
    q_b: Tensor,
    k_w: Tensor,
    k_b: Tensor,
    scale: f32,
    temperature: f32,
}

fn meta<'a>(content: &'a Content, key: &str) -> Result<&'a gguf_file::Value> {
    match content.metadata.get(key) {
        Some(v) => Ok(v),
        None => candle_core::bail!("the file has no {key}"),
    }
}

/// The Kev model: the backbone and the head.
pub struct KevModel {
    backbone: Qwen3,
    head: Head,
    delimiters: Delimiters,
}

impl KevModel {
    /// Loads a Kev GGUF file from disk.
    ///
    /// # Errors
    ///
    /// The file is missing, not GGUF, not Qwen3, or has no Kev head.
    pub fn load(path: &Path) -> Result<Self> {
        let mut file = std::fs::File::open(path)?;
        let content = Content::read(&mut file)?;
        Self::from_gguf(&content, &mut file)
    }

    /// Builds the model from a read GGUF file.
    ///
    /// # Errors
    ///
    /// A tensor or a metadata key is missing, or the head does not fit the backbone.
    pub fn from_gguf<R: std::io::Read + Seek>(content: &Content, reader: &mut R) -> Result<Self> {
        let backbone = Qwen3::from_gguf_with(content, reader, false)?;
        let device = Device::Cpu;
        let n_embd = backbone.config().n_embd;
        let dp = meta(content, "kev.head_dim")?.to_u32()? as usize;
        let tensor = |reader: &mut R, name: &str, shape: &[usize]| -> Result<Tensor> {
            let t = content.tensor(reader, name, &device)?.dequantize(&device)?;
            if t.dims() != shape {
                candle_core::bail!("{name} has the shape {:?}, expected {shape:?}", t.dims());
            }
            Ok(t)
        };
        // the matrices are kept as `[n_embd, dp]`, ready to multiply the hidden states from the left
        let transposed = |t: Tensor| -> Result<Tensor> { t.t()?.contiguous() };
        let head = Head {
            q_w: transposed(tensor(reader, "kev.head_q.weight", &[dp, n_embd])?)?,
            q_b: tensor(reader, "kev.head_q.bias", &[dp])?,
            k_w: transposed(tensor(reader, "kev.head_k.weight", &[dp, n_embd])?)?,
            k_b: tensor(reader, "kev.head_k.bias", &[dp])?,
            scale: meta(content, "kev.scale")?.to_f32()?,
            temperature: meta(content, "kev.temperature")?.to_f32()?,
        };
        if !(head.temperature.is_finite() && head.temperature > 0.0 && head.scale.is_finite() && head.scale > 0.0) {
            candle_core::bail!("the head's scale {} and temperature {} are not usable", head.scale, head.temperature);
        }
        let id = |key: &str| -> Result<u32> { meta(content, key)?.to_u32() };
        let delimiters = Delimiters {
            state: id("kev.token.state")?,
            question: id("kev.token.question")?,
            option_start: id("kev.token.option_start")?,
            option_end: id("kev.token.option_end")?,
            decide: id("kev.token.decide")?,
        };
        Ok(Self { backbone, head, delimiters })
    }

    #[must_use]
    pub fn backbone(&self) -> &Qwen3 {
        &self.backbone
    }

    #[must_use]
    pub fn delimiters(&self) -> Delimiters {
        self.delimiters
    }

    /// What the head divides every score by.
    #[must_use]
    pub fn temperature(&self) -> f32 {
        self.head.temperature
    }

    /// The hidden states of all positions after the final norm, `[ids.len(), n_embd]`, with the block-causal mask and the positions
    /// of [`layout_of`]. `None` when `cancel` said stop.
    ///
    /// # Errors
    ///
    /// The sequence is empty or longer than [`MAX_PACKED_TOKENS`], or a tensor operation failed.
    pub fn hidden(&self, ids: &[u32], layout: &Layout, cancel: &dyn Fn() -> bool) -> Result<Option<Tensor>> {
        if ids.is_empty() || ids.len() > MAX_PACKED_TOKENS {
            candle_core::bail!("{} tokens: a sequence takes 1 to {MAX_PACKED_TOKENS}", ids.len());
        }
        let mask = block_causal_mask(&layout.segments, self.backbone.device())?;
        Ok(self.backbone.forward_packed_with(ids, &layout.positions, &mask, cancel)?.map(|h| h.squeeze(0)).transpose()?)
    }

    /// The score of the tokens at `wanted`: the key of the token against the query of the `<decide>` token of its question, times
    /// the scale, divided by the temperature. `NaN` for a token of the state and for a question without a `<decide>` token. `None`
    /// when `cancel` said stop.
    ///
    /// # Errors
    ///
    /// A position is out of range, the sequence is too long, or a tensor operation failed.
    pub fn logits_at(&self, ids: &[u32], wanted: &[usize], cancel: &dyn Fn() -> bool) -> Result<Option<Vec<f32>>> {
        if let Some(&bad) = wanted.iter().find(|&&w| w >= ids.len()) {
            candle_core::bail!("position {bad} is outside a sequence of {} tokens", ids.len());
        }
        let layout = layout_of(ids, &self.delimiters);
        let Some(h) = self.hidden(ids, &layout, cancel)? else { return Ok(None) };
        // the questions that have a <decide> token, and for each wanted token the row of its question's query (or none)
        let mut deciders: Vec<u32> = Vec::new();
        let mut row_of_segment: Vec<Option<usize>> = vec![None; layout.decide.len()];
        for (segment, d) in layout.decide.iter().enumerate() {
            if let Some(d) = d {
                row_of_segment[segment] = Some(deciders.len());
                deciders.push(*d as u32);
            }
        }
        let mut out = vec![f32::NAN; wanted.len()];
        let mut rows: Vec<u32> = Vec::new();
        let mut query_rows: Vec<u32> = Vec::new();
        let mut at: Vec<usize> = Vec::new();
        for (slot, &w) in wanted.iter().enumerate() {
            if let Some(r) = row_of_segment[layout.segments[w]] {
                rows.push(w as u32);
                query_rows.push(r as u32);
                at.push(slot);
            }
        }
        if rows.is_empty() {
            return Ok(Some(out));
        }
        let device = self.backbone.device();
        let h_decide = h.index_select(&Tensor::new(deciders.as_slice(), device)?, 0)?;
        let q = h_decide.matmul(&self.head.q_w)?.broadcast_add(&self.head.q_b)?;
        let h_wanted = h.index_select(&Tensor::new(rows.as_slice(), device)?, 0)?;
        let k = h_wanted.matmul(&self.head.k_w)?.broadcast_add(&self.head.k_b)?;
        let q = q.index_select(&Tensor::new(query_rows.as_slice(), device)?, 0)?;
        let z = ((k * q)?.sum(1)? * f64::from(self.head.scale / self.head.temperature))?.to_vec1::<f32>()?;
        for (slot, value) in at.into_iter().zip(z) {
            out[slot] = value;
        }
        Ok(Some(out))
    }
}

/// Kev as a [`Classifier`]: one pass per text, with all its questions packed after it.
pub struct CandleKev {
    model: KevModel,
    tokenizer: Tokenizer,
    version: String,
    limits: Limits,
}

impl CandleKev {
    /// Loads the model and its tokenizer (`tokenizer.json` of the Kev repository).
    ///
    /// # Errors
    ///
    /// The files cannot be read, or the file's delimiters are not the published ones.
    pub fn load(gguf: &Path, tokenizer_json: &Path, version: &str) -> std::result::Result<Self, AiError> {
        let model = KevModel::load(gguf).map_err(|e| AiError::Backend(format!("the Kev model {}: {e}", gguf.display())))?;
        let json = std::fs::read_to_string(tokenizer_json).map_err(|e| AiError::Backend(format!("{}: {e}", tokenizer_json.display())))?;
        let tokenizer = Tokenizer::from_json(&json)?;
        Self::new(model, tokenizer, version, Limits::DEFAULT)
    }

    /// From parts.
    ///
    /// # Errors
    ///
    /// The model's delimiters are not the published ones, which the layout of `azul_localai::kev` uses.
    pub fn new(model: KevModel, tokenizer: Tokenizer, version: &str, limits: Limits) -> std::result::Result<Self, AiError> {
        if model.delimiters() != Delimiters::published() {
            return Err(AiError::Backend("the Kev file has other delimiter tokens than the published model".to_string()));
        }
        Ok(Self { model, tokenizer, version: version.to_string(), limits })
    }

    #[must_use]
    pub fn model(&self) -> &KevModel {
        &self.model
    }

    #[must_use]
    pub fn tokenizer(&self) -> &Tokenizer {
        &self.tokenizer
    }

    /// Changes the ceilings (a larger state, more questions); a sequence is never longer than [`MAX_PACKED_TOKENS`].
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = Limits { kev_sequence_tokens: limits.kev_sequence_tokens.min(MAX_PACKED_TOKENS), ..limits };
    }
}

impl Classifier for CandleKev {
    fn version(&self) -> &str {
        &self.version
    }

    fn ask(&mut self, text: &str, questions: &[&str], cancel: &dyn Fn() -> bool) -> std::result::Result<Vec<Option<f32>>, AiError> {
        if cancel() {
            return Err(AiError::Cancelled);
        }
        if questions.is_empty() {
            return Ok(Vec::new());
        }
        let limits = Limits { kev_sequence_tokens: self.limits.kev_sequence_tokens.min(MAX_PACKED_TOKENS), ..self.limits };
        let seq = kev::layout(&self.tokenizer, text, questions, &limits).map_err(AiError::TooLarge)?;
        let n = seq.input_ids.len();
        if n > MAX_PACKED_TOKENS {
            return Err(AiError::TooLarge(Note { key: "ai-limit-text-tokens", asked: n as u64, used: MAX_PACKED_TOKENS as u64 }));
        }
        let ids: Vec<u32> = seq.input_ids.iter().map(|&t| t as u32).collect();
        let wanted: Vec<usize> = seq.groups.iter().flat_map(|g| [g[0], g[1]]).collect();
        let scores = match self.model.logits_at(&ids, &wanted, cancel) {
            Ok(Some(z)) => z,
            Ok(None) => return Err(AiError::Cancelled),
            Err(e) => return Err(AiError::Backend(format!("Kev: {e}"))),
        };
        // `p_yes` reads a number per token; only the option ends are filled
        let mut per_token = vec![f32::NAN; n];
        for (w, z) in wanted.iter().zip(scores) {
            per_token[*w] = z;
        }
        let mut answers = kev::p_yes(&per_token, &seq.groups);
        answers.resize(questions.len(), None);
        Ok(answers)
    }
}

#[cfg(test)]
#[path = "kev_model_test.rs"]
mod kev_model_test;
