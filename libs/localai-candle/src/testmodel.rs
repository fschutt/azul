//! A tiny Qwen3 in GGUF form with random weights, made in memory, for the tests: the plumbing (cache, chunks, masks, loading) is
//! checked on it without a download. Whether the numbers are Qwen3's is checked against llama.cpp on a runner (`bench/run.sh`).

use std::io::Cursor;

use azul_localai::tokenizer::Tokenizer;
use candle_core::{
    quantized::{
        gguf_file::{self, Value},
        GgmlDType, QTensor,
    },
    Device, Tensor,
};

use crate::model::Qwen3;

pub const N_EMBD: usize = 64;
pub const N_HEAD: usize = 4;
pub const N_KV: usize = 2;
pub const HEAD_DIM: usize = 32;
pub const N_FF: usize = 128;
pub const N_LAYER: usize = 2;
pub const VOCAB: usize = 320;

/// A deterministic stream of numbers in `[-scale, scale]`.
pub struct Noise(u64);

impl Noise {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self, scale: f32) -> f32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (((self.0 >> 33) as f32) / ((1u64 << 31) as f32) - 0.5) * 2.0 * scale
    }
}

fn matrix(noise: &mut Noise, rows: usize, cols: usize, dtype: GgmlDType) -> QTensor {
    let data: Vec<f32> = (0..rows * cols).map(|_| noise.next(0.15)).collect();
    let t = Tensor::from_vec(data, (rows, cols), &Device::Cpu).expect("tensor");
    QTensor::quantize(&t, dtype).expect("quantize")
}

fn vector(n: usize, value: f32) -> QTensor {
    let t = Tensor::from_vec(vec![value; n], n, &Device::Cpu).expect("tensor");
    QTensor::quantize(&t, GgmlDType::F32).expect("quantize")
}

/// The pointer dimension of the tiny Kev head.
pub const HEAD_DP: usize = 16;

/// What the tiny file holds besides the Qwen3 tensors.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub seed: u64,
    /// Rows of the embedding table.
    pub vocab: usize,
    /// The type of the matrices.
    pub dtype: GgmlDType,
    /// `Some(temperature)`: a Kev head, with the published delimiter tokens.
    pub kev: Option<f32>,
}

/// The bytes of a GGUF file with the architecture above. Tied embeddings: there is no `output.weight`.
pub fn tiny_gguf(seed: u64) -> Vec<u8> {
    tiny_gguf_shaped(Shape { seed, vocab: VOCAB, dtype: GgmlDType::Q8_0, kev: None })
}

/// [`tiny_gguf`] with a choice of table size, matrix type, and a Kev head. A Kev file needs the rows of the published delimiter
/// tokens (151,648 and up), so its table is large; the numbers stay small (64 columns).
pub fn tiny_gguf_shaped(shape: Shape) -> Vec<u8> {
    let mut noise = Noise::new(shape.seed);
    let dtype = shape.dtype;
    let mut tensors: Vec<(String, QTensor)> = vec![("token_embd.weight".to_string(), matrix(&mut noise, shape.vocab, N_EMBD, dtype)), ("output_norm.weight".to_string(), vector(N_EMBD, 1.0))];
    for i in 0..N_LAYER {
        let p = format!("blk.{i}");
        tensors.push((format!("{p}.attn_norm.weight"), vector(N_EMBD, 1.0)));
        tensors.push((format!("{p}.attn_q.weight"), matrix(&mut noise, N_HEAD * HEAD_DIM, N_EMBD, dtype)));
        tensors.push((format!("{p}.attn_k.weight"), matrix(&mut noise, N_KV * HEAD_DIM, N_EMBD, dtype)));
        tensors.push((format!("{p}.attn_v.weight"), matrix(&mut noise, N_KV * HEAD_DIM, N_EMBD, dtype)));
        tensors.push((format!("{p}.attn_output.weight"), matrix(&mut noise, N_EMBD, N_HEAD * HEAD_DIM, dtype)));
        tensors.push((format!("{p}.attn_q_norm.weight"), vector(HEAD_DIM, 1.0)));
        tensors.push((format!("{p}.attn_k_norm.weight"), vector(HEAD_DIM, 1.0)));
        tensors.push((format!("{p}.ffn_norm.weight"), vector(N_EMBD, 1.0)));
        tensors.push((format!("{p}.ffn_gate.weight"), matrix(&mut noise, N_FF, N_EMBD, dtype)));
        tensors.push((format!("{p}.ffn_up.weight"), matrix(&mut noise, N_FF, N_EMBD, dtype)));
        tensors.push((format!("{p}.ffn_down.weight"), matrix(&mut noise, N_EMBD, N_FF, dtype)));
    }
    let mut meta: Vec<(&str, Value)> = vec![
        ("general.architecture", Value::String("qwen3".to_string())),
        ("qwen3.block_count", Value::U32(N_LAYER as u32)),
        ("qwen3.embedding_length", Value::U32(N_EMBD as u32)),
        ("qwen3.attention.head_count", Value::U32(N_HEAD as u32)),
        ("qwen3.attention.head_count_kv", Value::U32(N_KV as u32)),
        ("qwen3.attention.key_length", Value::U32(HEAD_DIM as u32)),
        ("qwen3.attention.layer_norm_rms_epsilon", Value::F32(1e-6)),
        ("qwen3.rope.freq_base", Value::F32(10_000.0)),
        ("qwen3.context_length", Value::U32(512)),
    ];
    if let Some(temperature) = shape.kev {
        // the head is f32, as the converter writes it; its weights are larger than the backbone's so that the scores differ visibly
        let head = |noise: &mut Noise, rows: usize, cols: usize| {
            let data: Vec<f32> = (0..rows * cols).map(|_| noise.next(0.4)).collect();
            QTensor::quantize(&Tensor::from_vec(data, (rows, cols), &Device::Cpu).expect("tensor"), GgmlDType::F32).expect("quantize")
        };
        let bias = |noise: &mut Noise| {
            let data: Vec<f32> = (0..HEAD_DP).map(|_| noise.next(0.4)).collect();
            QTensor::quantize(&Tensor::from_vec(data, HEAD_DP, &Device::Cpu).expect("tensor"), GgmlDType::F32).expect("quantize")
        };
        tensors.push(("kev.head_q.weight".to_string(), head(&mut noise, HEAD_DP, N_EMBD)));
        tensors.push(("kev.head_q.bias".to_string(), bias(&mut noise)));
        tensors.push(("kev.head_k.weight".to_string(), head(&mut noise, HEAD_DP, N_EMBD)));
        tensors.push(("kev.head_k.bias".to_string(), bias(&mut noise)));
        meta.push(("kev.head_dim", Value::U32(HEAD_DP as u32)));
        meta.push(("kev.scale", Value::F32(1.0 / (HEAD_DP as f32).sqrt())));
        meta.push(("kev.temperature", Value::F32(temperature)));
        meta.push(("kev.token.state", Value::U32(azul_localai::kev::STATE)));
        meta.push(("kev.token.question", Value::U32(azul_localai::kev::QUESTION)));
        meta.push(("kev.token.option_start", Value::U32(azul_localai::kev::OPTION_START)));
        meta.push(("kev.token.option_end", Value::U32(azul_localai::kev::OPTION_END)));
        meta.push(("kev.token.decide", Value::U32(azul_localai::kev::DECIDE)));
    }
    let meta_refs: Vec<(&str, &Value)> = meta.iter().map(|(k, v)| (*k, v)).collect();
    let tensor_refs: Vec<(&str, &QTensor)> = tensors.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let mut out = Cursor::new(Vec::new());
    gguf_file::write(&mut out, &meta_refs, &tensor_refs).expect("write the gguf");
    out.into_inner()
}

/// A tiny Kev file: a table of 151,700 rows (the delimiter tokens are at 151,648 and up).
pub fn tiny_kev_gguf(seed: u64, temperature: f32) -> Vec<u8> {
    tiny_gguf_shaped(Shape { seed, vocab: 151_700, dtype: GgmlDType::Q8_0, kev: Some(temperature) })
}

/// The tiny model.
pub fn tiny_model(seed: u64) -> Qwen3 {
    let mut cursor = Cursor::new(tiny_gguf(seed));
    let content = gguf_file::Content::read(&mut cursor).expect("read the gguf");
    Qwen3::from_gguf(&content, &mut cursor).expect("build the model")
}

/// A byte-level tokenizer with no merges and the five special tokens of the template at 300 to 304.
pub fn tiny_tokenizer() -> Tokenizer {
    Tokenizer::from_json(&tiny_tokenizer_json()).expect("the tiny tokenizer loads")
}

/// The `tokenizer.json` text of [`tiny_tokenizer`].
pub fn tiny_tokenizer_json() -> String {
    // GPT-2's byte alphabet: printable bytes are themselves, the others go to U+0100 and up in order
    let mut vocab = serde_json::Map::new();
    let mut next = 256u32;
    for b in 0..=255u32 {
        let printable = (33..=126).contains(&b) || (161..=172).contains(&b) || (174..=255).contains(&b);
        let c = if printable {
            char::from_u32(b).expect("char")
        } else {
            let c = char::from_u32(next).expect("char");
            next += 1;
            c
        };
        vocab.insert(c.to_string(), serde_json::json!(b));
    }
    let added = |id: u32, content: &str, special: bool| serde_json::json!({"id": id, "content": content, "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": special});
    let file = serde_json::json!({
        "added_tokens": [added(300, "<|im_start|>", true), added(301, "<|im_end|>", true), added(302, "<think>", false), added(303, "</think>", false), added(304, "<|endoftext|>", true)],
        "normalizer": {"type": "NFC"},
        "pre_tokenizer": {"type": "Sequence", "pretokenizers": [
            {"type": "Split", "pattern": {"Regex": azul_localai::tokenizer::QWEN_PATTERN}, "behavior": "Isolated", "invert": false},
            {"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false},
        ]},
        "model": {"type": "BPE", "vocab": vocab, "merges": []},
    });
    file.to_string()
}
