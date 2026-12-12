//! qwen_candle <model.gguf> <prompt.json> <n_gen> <repeat>: greedy decoding of a Qwen3 GGUF file in candle (quantized_qwen3).
//! Every repeat loads the model afresh (so the KV cache starts empty) and times load, prefill and the decoded tokens.

use std::time::Instant;

use anyhow::Result;
use candle_core::{quantized::gguf_file, Device, Tensor};
use candle_transformers::models::quantized_qwen3::ModelWeights;
use serde::Deserialize;

#[derive(Deserialize)]
struct Prompt {
    input_ids: Vec<u32>,
}

fn rss_mb() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let get = |k: &str| {
        s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) / 1024
    };
    (get("VmRSS:"), get("VmHWM:"))
}

fn argmax(t: &Tensor) -> Result<u32> {
    let v = t.flatten_all()?.to_vec1::<f32>()?;
    let mut best = 0;
    for (i, x) in v.iter().enumerate() {
        if *x > v[best] {
            best = i;
        }
    }
    Ok(best as u32)
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (path, prompt_path, n_gen, repeat) = (&a[1], &a[2], a[3].parse::<usize>()?, a[4].parse::<usize>()?);
    let prompt: Prompt = serde_json::from_str(&std::fs::read_to_string(prompt_path)?)?;
    let device = Device::Cpu;
    for rep in 0..repeat {
        let t = Instant::now();
        let mut file = std::fs::File::open(path)?;
        let content = gguf_file::Content::read(&mut file)?;
        let mut model = ModelWeights::from_gguf(content, &mut file, &device)?;
        let load_s = t.elapsed().as_secs_f64();
        let (rss, _) = rss_mb();
        let input = Tensor::new(prompt.input_ids.as_slice(), &device)?.unsqueeze(0)?;
        let t = Instant::now();
        let logits = model.forward(&input, 0)?;
        let mut next = argmax(&logits)?;
        let prefill_ms = t.elapsed().as_secs_f64() * 1000.0;
        let mut generated = vec![next];
        let mut decode_ms = Vec::new();
        for i in 0..n_gen {
            let input = Tensor::new(&[next], &device)?.unsqueeze(0)?;
            let t = Instant::now();
            let logits = model.forward(&input, prompt.input_ids.len() + i)?;
            next = argmax(&logits)?;
            decode_ms.push(t.elapsed().as_secs_f64() * 1000.0);
            generated.push(next);
        }
        decode_ms.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        let (_, peak) = rss_mb();
        println!(
            "{}",
            serde_json::json!({
                "bench": "qwen_candle", "model": path, "repeat": rep, "load_s": load_s, "rss_mb_after_load": rss, "peak_mb": peak,
                "prompt_tokens": prompt.input_ids.len(), "prefill_ms": prefill_ms, "prefill_tokens_per_s": prompt.input_ids.len() as f64 / (prefill_ms / 1000.0),
                "decode_ms_median": decode_ms[decode_ms.len() / 2], "decode_tokens_per_s": 1000.0 / decode_ms[decode_ms.len() / 2], "generated_ids": generated,
            })
        );
    }
    Ok(())
}
