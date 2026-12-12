//! Qwen3 on candle: the weights stay quantized as the GGUF file has them, the forward pass is written here.
//!
//! Why not `candle_transformers::models::quantized_qwen3`: it turns the token embedding into f32 (622 MB for a 0.6B model, a
//! third of its memory), hides the cache, and cannot take explicit positions and a mask, which Kev needs (a block-causal mask
//! and positions that restart per question). This is the same architecture with the three differences.
//!
//! Layout of one layer (all matrices are `[out, in]` and quantized, the norms are f32):
//! `x + o(attn(rope(norm_k(k(h))), rope(norm_q(q(h))), v(h)))` with `h = rms(x)`, then `x + down(silu(gate(h)) * up(h))`.
//! Attention is grouped: `n_head` query heads share `n_kv_head` key and value heads. The K and V of a group are not copied
//! per query head: the query heads of a group are stacked as rows of one matrix product.

use std::{
    io::{Read, Seek},
    path::Path,
    sync::Arc,
};

use candle_core::{
    quantized::{gguf_file, QMatMul, QTensor},
    DType, Device, Module, Result, Tensor,
};
use candle_nn::{
    ops::{rms_norm, silu, softmax_last_dim},
    rotary_emb::rope,
};

/// Tokens of one prefill step. The score matrix of a step is `n_head x step x context` floats, so a step bounds the memory.
pub const PREFILL_CHUNK: usize = 256;

/// The numbers of the architecture, from the metadata of the GGUF file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub n_layer: usize,
    pub n_embd: usize,
    pub n_head: usize,
    pub n_kv_head: usize,
    pub head_dim: usize,
    pub rms_eps: f32,
    pub rope_base: f64,
    /// The longest context the model was trained for.
    pub n_ctx_train: usize,
    /// Rows of the token embedding.
    pub vocab: usize,
}

fn meta<'a>(content: &'a gguf_file::Content, key: &str) -> Result<&'a gguf_file::Value> {
    match content.metadata.get(key) {
        Some(v) => Ok(v),
        None => candle_core::bail!("the file has no {key}"),
    }
}

impl Config {
    /// Reads the architecture from the metadata (`qwen3.*`).
    ///
    /// # Errors
    ///
    /// The file is not a Qwen3 file, or lacks a number.
    pub fn from_gguf(content: &gguf_file::Content) -> Result<Self> {
        let arch = meta(content, "general.architecture")?.to_string()?.clone();
        if arch != "qwen3" {
            candle_core::bail!("the architecture is {arch}, not qwen3");
        }
        let embed = content.tensor_infos.get("token_embd.weight");
        let Some(embed) = embed else { candle_core::bail!("the file has no token_embd.weight") };
        let [vocab, n_embd_rows] = embed.shape.dims() else { candle_core::bail!("token_embd.weight is not a matrix") };
        let n_embd = meta(content, "qwen3.embedding_length")?.to_u32()? as usize;
        if n_embd != *n_embd_rows {
            candle_core::bail!("embedding_length {n_embd} and the embedding table's {n_embd_rows} differ");
        }
        let cfg = Config {
            n_layer: meta(content, "qwen3.block_count")?.to_u32()? as usize,
            n_embd,
            n_head: meta(content, "qwen3.attention.head_count")?.to_u32()? as usize,
            n_kv_head: meta(content, "qwen3.attention.head_count_kv")?.to_u32()? as usize,
            head_dim: meta(content, "qwen3.attention.key_length")?.to_u32()? as usize,
            rms_eps: meta(content, "qwen3.attention.layer_norm_rms_epsilon")?.to_f32()?,
            rope_base: f64::from(meta(content, "qwen3.rope.freq_base")?.to_f32()?),
            n_ctx_train: meta(content, "qwen3.context_length")?.to_u32()? as usize,
            vocab: *vocab,
        };
        if cfg.n_head == 0 || cfg.n_kv_head == 0 || !cfg.n_head.is_multiple_of(cfg.n_kv_head) || cfg.head_dim == 0 || !cfg.head_dim.is_multiple_of(2) || cfg.n_layer == 0 {
            candle_core::bail!("the architecture numbers are not usable: {cfg:?}");
        }
        Ok(cfg)
    }

    /// Floats of the K and the V cache of one token, over all layers.
    #[must_use]
    pub fn kv_floats_per_token(&self) -> usize {
        2 * self.n_layer * self.n_kv_head * self.head_dim
    }
}

struct Layer {
    attn_norm: Tensor,
    q: QMatMul,
    k: QMatMul,
    v: QMatMul,
    o: QMatMul,
    q_norm: Tensor,
    k_norm: Tensor,
    ffn_norm: Tensor,
    gate: QMatMul,
    up: QMatMul,
    down: QMatMul,
}

/// The keys and values of the tokens read so far, preallocated for `capacity` tokens: `[1, n_kv_head, capacity, head_dim]` per layer.
pub struct KvCache {
    k: Vec<Tensor>,
    v: Vec<Tensor>,
    len: usize,
    capacity: usize,
}

impl KvCache {
    /// An empty cache for `capacity` tokens. The memory is zeroed lazily by the system: a long capacity costs nothing until it is used.
    ///
    /// # Errors
    ///
    /// The allocation failed.
    pub fn new(cfg: &Config, capacity: usize, device: &Device) -> Result<Self> {
        let shape = (1, cfg.n_kv_head, capacity, cfg.head_dim);
        let mut k = Vec::with_capacity(cfg.n_layer);
        let mut v = Vec::with_capacity(cfg.n_layer);
        for _ in 0..cfg.n_layer {
            k.push(Tensor::zeros(shape, DType::F32, device)?);
            v.push(Tensor::zeros(shape, DType::F32, device)?);
        }
        Ok(Self { k, v, len: 0, capacity })
    }

    /// Tokens in the cache.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Tokens it can hold.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }
}

/// Qwen3 with quantized weights.
pub struct Qwen3 {
    cfg: Config,
    embed: Arc<QTensor>,
    layers: Vec<Layer>,
    out_norm: Tensor,
    /// `None` when the file is read for a model that never writes text (Kev): the table is not turned into a matrix.
    lm_head: Option<QMatMul>,
    device: Device,
}

/// `0` where a query may look and minus infinity where it may not: query `i` (token `past + i`) sees keys `0 ..= past + i`.
fn causal_mask(len: usize, past: usize, device: &Device) -> Result<Tensor> {
    let total = past + len;
    let mut data = vec![0f32; len * total];
    for i in 0..len {
        for j in (past + i + 1)..total {
            data[i * total + j] = f32::NEG_INFINITY;
        }
    }
    Tensor::from_vec(data, (len, total), device)
}

/// The tensors [`Qwen3::layer_trace`] returns, in order.
pub static LAYER_STAGES: [&str; 16] = [
    "attn_norm", "q_proj", "k_proj", "v_proj", "q_norm", "k_norm", "ctx", "o_proj", "resid_attn", "ffn_norm", "gate", "up", "act", "ff", "down", "out",
];

impl Qwen3 {
    /// Loads a GGUF file from disk.
    ///
    /// # Errors
    ///
    /// The file is missing, not GGUF, not Qwen3, or incomplete.
    pub fn load(path: &Path) -> Result<Self> {
        let mut file = std::fs::File::open(path)?;
        let content = gguf_file::Content::read(&mut file)?;
        Self::from_gguf(&content, &mut file)
    }

    /// Builds the model from a read GGUF file.
    ///
    /// # Errors
    ///
    /// A tensor is missing or has the wrong kind.
    pub fn from_gguf<R: Read + Seek>(content: &gguf_file::Content, reader: &mut R) -> Result<Self> {
        Self::from_gguf_with(content, reader, true)
    }

    /// [`Self::from_gguf`], and `with_lm_head` says whether the output matrix is built. A model that only reads text (Kev) does not
    /// need it, and for a file that keeps the table in f16 it would cost a second, f32 copy of the table.
    ///
    /// # Errors
    ///
    /// A tensor is missing or has the wrong kind.
    pub fn from_gguf_with<R: Read + Seek>(content: &gguf_file::Content, reader: &mut R, with_lm_head: bool) -> Result<Self> {
        let cfg = Config::from_gguf(content)?;
        let device = Device::Cpu;
        let matmul = |reader: &mut R, name: &str| -> Result<QMatMul> { QMatMul::from_qtensor(content.tensor(reader, name, &device)?) };
        let vector = |reader: &mut R, name: &str| -> Result<Tensor> { content.tensor(reader, name, &device)?.dequantize(&device) };
        let embed = Arc::new(content.tensor(reader, "token_embd.weight", &device)?);
        let mut layers = Vec::with_capacity(cfg.n_layer);
        for i in 0..cfg.n_layer {
            let p = format!("blk.{i}");
            layers.push(Layer {
                attn_norm: vector(reader, &format!("{p}.attn_norm.weight"))?,
                q: matmul(reader, &format!("{p}.attn_q.weight"))?,
                k: matmul(reader, &format!("{p}.attn_k.weight"))?,
                v: matmul(reader, &format!("{p}.attn_v.weight"))?,
                o: matmul(reader, &format!("{p}.attn_output.weight"))?,
                q_norm: vector(reader, &format!("{p}.attn_q_norm.weight"))?,
                k_norm: vector(reader, &format!("{p}.attn_k_norm.weight"))?,
                ffn_norm: vector(reader, &format!("{p}.ffn_norm.weight"))?,
                gate: matmul(reader, &format!("{p}.ffn_gate.weight"))?,
                up: matmul(reader, &format!("{p}.ffn_up.weight"))?,
                down: matmul(reader, &format!("{p}.ffn_down.weight"))?,
            });
        }
        let out_norm = vector(reader, "output_norm.weight")?;
        // a model with tied embeddings has no output.weight: the embedding table is the output matrix too, still quantized
        let lm_head = if !with_lm_head {
            None
        } else if content.tensor_infos.contains_key("output.weight") {
            Some(matmul(reader, "output.weight")?)
        } else {
            Some(QMatMul::from_arc(embed.clone())?)
        };
        Ok(Self { cfg, embed, layers, out_norm, lm_head, device })
    }

    #[must_use]
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    #[must_use]
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// The cos and sin of the rotary embedding for `positions`, `[len, head_dim / 2]` each. Computed in f64 and rounded once.
    fn rope_tables(&self, positions: &[usize]) -> Result<(Tensor, Tensor)> {
        let half = self.cfg.head_dim / 2;
        let inv: Vec<f64> = (0..half).map(|i| 1.0 / self.cfg.rope_base.powf(2.0 * i as f64 / self.cfg.head_dim as f64)).collect();
        let mut cos = Vec::with_capacity(positions.len() * half);
        let mut sin = Vec::with_capacity(positions.len() * half);
        for &p in positions {
            for f in &inv {
                let angle = p as f64 * f;
                cos.push(angle.cos() as f32);
                sin.push(angle.sin() as f32);
            }
        }
        Ok((Tensor::from_vec(cos, (positions.len(), half), &self.device)?, Tensor::from_vec(sin, (positions.len(), half), &self.device)?))
    }

    /// The embeddings of `ids`, `[1, len, n_embd]`: each row is read from the quantized table and dequantized.
    fn embed_ids(&self, ids: &[u32]) -> Result<Tensor> {
        let ids = Tensor::new(ids, &self.device)?;
        self.embed.embedding(&ids)?.unsqueeze(0)
    }

    /// One layer. `kv` is the cache of this layer and where the new tokens go (`None`: attention over the new tokens only, with `mask`).
    fn layer(&self, layer: &Layer, x: &Tensor, cos: &Tensor, sin: &Tensor, kv: Option<(&Tensor, &Tensor, usize)>, mask: Option<&Tensor>) -> Result<Tensor> {
        let c = &self.cfg;
        let (_, len, _) = x.dims3()?;
        let h = rms_norm(x, &layer.attn_norm, c.rms_eps)?;
        let q = layer.q.forward(&h)?.reshape((1, len, c.n_head, c.head_dim))?.transpose(1, 2)?.contiguous()?;
        let k = layer.k.forward(&h)?.reshape((1, len, c.n_kv_head, c.head_dim))?.transpose(1, 2)?.contiguous()?;
        let v = layer.v.forward(&h)?.reshape((1, len, c.n_kv_head, c.head_dim))?.transpose(1, 2)?.contiguous()?;
        let q = rope(&rms_norm(&q, &layer.q_norm, c.rms_eps)?, cos, sin)?;
        let k = rope(&rms_norm(&k, &layer.k_norm, c.rms_eps)?, cos, sin)?;
        let (k_all, v_all) = match kv {
            Some((cache_k, cache_v, start)) => {
                cache_k.slice_set(&k, 2, start)?;
                cache_v.slice_set(&v, 2, start)?;
                (cache_k.narrow(2, 0, start + len)?, cache_v.narrow(2, 0, start + len)?)
            }
            None => (k, v),
        };
        let total = k_all.dim(2)?;
        let rep = c.n_head / c.n_kv_head;
        // the query heads of a group are rows of one matrix: [1, n_kv_head, rep * len, head_dim]
        let q = q.reshape((1, c.n_kv_head, rep * len, c.head_dim))?;
        let scores = (q.matmul(&k_all.transpose(2, 3)?)? * (1.0 / (c.head_dim as f64).sqrt()))?;
        let scores = match mask {
            Some(m) => scores.reshape((1, c.n_kv_head, rep, len, total))?.broadcast_add(m)?.reshape((1, c.n_kv_head, rep * len, total))?,
            None => scores,
        };
        let probs = softmax_last_dim(&scores.contiguous()?)?;
        let ctx = probs.matmul(&v_all)?;
        let ctx = ctx.reshape((1, c.n_head, len, c.head_dim))?.transpose(1, 2)?.reshape((1, len, c.n_head * c.head_dim))?;
        let x = (x + layer.o.forward(&ctx)?)?;
        let h = rms_norm(&x, &layer.ffn_norm, c.rms_eps)?;
        let ff = (silu(&layer.gate.forward(&h)?)? * layer.up.forward(&h)?)?;
        x + layer.down.forward(&ff)?
    }

    /// Reads `ids` after the tokens that are in `cache` and appends their keys and values. Returns the hidden states after the
    /// final norm, `[1, ids.len(), n_embd]`.
    ///
    /// # Errors
    ///
    /// The cache is full, or a tensor operation failed.
    pub fn forward_chunk(&self, ids: &[u32], cache: &mut KvCache) -> Result<Tensor> {
        let len = ids.len();
        if len == 0 {
            candle_core::bail!("no tokens to read");
        }
        let start = cache.len;
        if start + len > cache.capacity {
            candle_core::bail!("the cache holds {} tokens and {} are asked for", cache.capacity, start + len);
        }
        let positions: Vec<usize> = (start..start + len).collect();
        let (cos, sin) = self.rope_tables(&positions)?;
        let mask = if len > 1 { Some(causal_mask(len, start, &self.device)?) } else { None };
        let mut x = self.embed_ids(ids)?;
        for (i, layer) in self.layers.iter().enumerate() {
            x = self.layer(layer, &x, &cos, &sin, Some((&cache.k[i], &cache.v[i], start)), mask.as_ref())?;
        }
        cache.len = start + len;
        rms_norm(&x, &self.out_norm, self.cfg.rms_eps)
    }

    /// Reads `ids` at the given `positions` with an explicit additive `mask` (`[len, len]`: 0 or minus infinity), with no cache.
    /// This is what Kev needs: one sequence of a state and many questions, where a question sees the state and itself only.
    ///
    /// # Errors
    ///
    /// The shapes do not agree, or a tensor operation failed.
    pub fn forward_packed(&self, ids: &[u32], positions: &[usize], mask: &Tensor) -> Result<Tensor> {
        match self.forward_packed_with(ids, positions, mask, &|| false)? {
            Some(h) => Ok(h),
            None => candle_core::bail!("stopped without being asked"),
        }
    }

    /// [`Self::forward_packed`] that asks `cancel` before every layer and returns `None` when it says stop.
    ///
    /// # Errors
    ///
    /// The shapes do not agree, or a tensor operation failed.
    pub fn forward_packed_with(&self, ids: &[u32], positions: &[usize], mask: &Tensor, cancel: &dyn Fn() -> bool) -> Result<Option<Tensor>> {
        if ids.is_empty() || ids.len() != positions.len() {
            candle_core::bail!("{} tokens and {} positions", ids.len(), positions.len());
        }
        let (cos, sin) = self.rope_tables(positions)?;
        let mut x = self.embed_ids(ids)?;
        for layer in &self.layers {
            if cancel() {
                return Ok(None);
            }
            x = self.layer(layer, &x, &cos, &sin, None, Some(mask))?;
        }
        rms_norm(&x, &self.out_norm, self.cfg.rms_eps).map(Some)
    }

    /// [`Self::forward_packed`] that keeps the state after the embedding, after every layer and after the final norm: `n_layer + 2`
    /// tensors of `[1, len, n_embd]`, for the comparison with another implementation layer by layer (`parity_gen kev-trace`).
    ///
    /// # Errors
    ///
    /// The shapes do not agree, or a tensor operation failed.
    pub fn forward_packed_trace(&self, ids: &[u32], positions: &[usize], mask: &Tensor) -> Result<Vec<Tensor>> {
        if ids.is_empty() || ids.len() != positions.len() {
            candle_core::bail!("{} tokens and {} positions", ids.len(), positions.len());
        }
        let (cos, sin) = self.rope_tables(positions)?;
        let mut x = self.embed_ids(ids)?;
        let mut stages = Vec::with_capacity(self.layers.len() + 2);
        stages.push(x.clone());
        for layer in &self.layers {
            x = self.layer(layer, &x, &cos, &sin, None, Some(mask))?;
            stages.push(x.clone());
        }
        stages.push(rms_norm(&x, &self.out_norm, self.cfg.rms_eps)?);
        Ok(stages)
    }

    /// The steps inside one layer, for the comparison with another implementation (`parity_gen kev-trace-layer`): the layer `index`
    /// reads `x` (`[1, len, n_embd]`, the state before it) with the packed form of [`Self::forward_packed`], and every tensor of
    /// [`LAYER_STAGES`] is returned in that order. The shapes are the ones of Hugging Face (`[1, len, heads, head_dim]` for the
    /// normalised queries and keys), so the two can be laid side by side.
    ///
    /// # Errors
    ///
    /// There is no such layer, the shapes do not agree, or a tensor operation failed.
    pub fn layer_trace(&self, index: usize, x: &Tensor, positions: &[usize], mask: &Tensor) -> Result<Vec<Tensor>> {
        let Some(layer) = self.layers.get(index) else { candle_core::bail!("the model has {} layers, not {index}", self.layers.len()) };
        let c = &self.cfg;
        let (_, len, _) = x.dims3()?;
        if positions.len() != len {
            candle_core::bail!("{} tokens and {} positions", len, positions.len());
        }
        let (cos, sin) = self.rope_tables(positions)?;
        let h = rms_norm(x, &layer.attn_norm, c.rms_eps)?;
        let q_raw = layer.q.forward(&h)?;
        let k_raw = layer.k.forward(&h)?;
        let v_raw = layer.v.forward(&h)?;
        let q = q_raw.reshape((1, len, c.n_head, c.head_dim))?.transpose(1, 2)?.contiguous()?;
        let k = k_raw.reshape((1, len, c.n_kv_head, c.head_dim))?.transpose(1, 2)?.contiguous()?;
        let v = v_raw.reshape((1, len, c.n_kv_head, c.head_dim))?.transpose(1, 2)?.contiguous()?;
        let q = rms_norm(&q, &layer.q_norm, c.rms_eps)?;
        let k = rms_norm(&k, &layer.k_norm, c.rms_eps)?;
        let (q_norm, k_norm) = (q.transpose(1, 2)?.contiguous()?, k.transpose(1, 2)?.contiguous()?);
        let q = rope(&q, &cos, &sin)?;
        let k = rope(&k, &cos, &sin)?;
        let rep = c.n_head / c.n_kv_head;
        let q = q.reshape((1, c.n_kv_head, rep * len, c.head_dim))?;
        let scores = (q.matmul(&k.transpose(2, 3)?)? * (1.0 / (c.head_dim as f64).sqrt()))?;
        let scores = scores.reshape((1, c.n_kv_head, rep, len, len))?.broadcast_add(mask)?.reshape((1, c.n_kv_head, rep * len, len))?;
        let probs = softmax_last_dim(&scores.contiguous()?)?;
        let ctx = probs.matmul(&v)?;
        let ctx = ctx.reshape((1, c.n_head, len, c.head_dim))?.transpose(1, 2)?.reshape((1, len, c.n_head * c.head_dim))?;
        let attn_out = layer.o.forward(&ctx)?;
        let resid = (x + &attn_out)?;
        let h2 = rms_norm(&resid, &layer.ffn_norm, c.rms_eps)?;
        let gate = layer.gate.forward(&h2)?;
        let up = layer.up.forward(&h2)?;
        let act = silu(&gate)?;
        let ff = (&act * &up)?;
        let down = layer.down.forward(&ff)?;
        let out = (&resid + &down)?;
        Ok(vec![h, q_raw, k_raw, v_raw, q_norm, k_norm, ctx, attn_out, resid, h2, gate, up, act, ff, down, out])
    }

    /// The scores of every token of the vocabulary for the token after the last one of `hidden` (`[1, len, n_embd]`).
    ///
    /// # Errors
    ///
    /// A tensor operation failed.
    pub fn logits_last(&self, hidden: &Tensor) -> Result<Vec<f32>> {
        let Some(lm_head) = &self.lm_head else { candle_core::bail!("this model was loaded without its output matrix") };
        let (_, len, n_embd) = hidden.dims3()?;
        let last = hidden.narrow(1, len - 1, 1)?.contiguous()?.reshape((1, n_embd))?;
        lm_head.forward(&last)?.flatten_all()?.to_vec1::<f32>()
    }
}

/// An additive block-causal mask for Kev, `[len, len]`: token `i` sees token `j` when `j <= i` and `j` is in the state (segment 0) or in
/// `i`'s own segment.
///
/// # Errors
///
/// The tensor could not be made.
pub fn block_causal_mask(segments: &[usize], device: &Device) -> Result<Tensor> {
    let len = segments.len();
    let mut data = vec![f32::NEG_INFINITY; len * len];
    for i in 0..len {
        for j in 0..=i {
            if segments[j] == 0 || segments[j] == segments[i] {
                data[i * len + j] = 0.0;
            }
        }
    }
    Tensor::from_vec(data, (len, len), device)
}

/// [`causal_mask`] for the tests.
#[cfg(test)]
pub(crate) fn causal_mask_for_tests(len: usize, past: usize, device: &Device) -> Result<Tensor> {
    causal_mask(len, past, device)
}

#[cfg(test)]
#[path = "model_test.rs"]
mod model_test;
