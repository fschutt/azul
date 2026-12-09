//! The measuring tool of the candle runtime, run on a runner by `bench/run.sh`.
//!
//! * `parity_gen parity <model.gguf> <tokenizer.json> <prompts.json> <n_new> <out.json> [repeat_penalty]`: greedy decoding of every
//!   prompt of `prompts.json` (`{"prompts": [{"name", "text", "ids"}]}`, the ids from the reference tokenizer) from the reference ids,
//!   and the ids of the written tokens, for the comparison with llama.cpp.
//! * `parity_gen speed <model.gguf> <prompt.json> <n_new> <repeat>`: load time, memory, prefill and decode speed on `{"input_ids": [..]}`.

use std::{path::Path, time::Instant};

use azul_localai::ask::{Flow, GenLimits};
use azul_localai_candle::{
    generator::{CandleGenerator, GeneratorConfig},
    model::{KvCache, Qwen3, PREFILL_CHUNK},
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Prompts {
    prompts: Vec<PromptEntry>,
}

#[derive(Deserialize)]
struct PromptEntry {
    name: String,
    text: String,
    ids: Vec<u32>,
}

#[derive(Deserialize)]
struct SpeedPrompt {
    input_ids: Vec<u32>,
}

fn status_mb(key: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) / 1024
}

fn argmax(v: &[f32]) -> u32 {
    let mut best = 0;
    for (i, x) in v.iter().enumerate() {
        if *x > v[best] {
            best = i;
        }
    }
    best as u32
}

fn parity(args: &[String]) -> Result<(), String> {
    let [model, tokenizer, prompts, n_new, out] = &args[..5] else { return Err("parity needs 5 arguments".to_string()) };
    let penalty: f32 = args.get(5).map_or(Ok(1.0), |p| p.parse()).map_err(|e| format!("{e}"))?;
    let n_new: usize = n_new.parse().map_err(|e| format!("{e}"))?;
    let prompts: Prompts = serde_json::from_str(&std::fs::read_to_string(prompts).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let cfg = GeneratorConfig { repeat_penalty: penalty, ..GeneratorConfig::default() };
    let mut g = CandleGenerator::load(Path::new(model), Path::new(tokenizer), "parity", cfg).map_err(|e| format!("{e:?}"))?;
    let mut results = Vec::new();
    for p in &prompts.prompts {
        let mine = g.tokenizer().encode(&p.text);
        let limits = GenLimits { max_prompt_tokens: 100_000, max_new_tokens: n_new };
        let t = Instant::now();
        let (generated, ids) = g.generate_ids(&p.ids, &limits, &|| false, &mut |_| Flow::Continue).map_err(|e| format!("{}: {e:?}", p.name))?;
        results.push(serde_json::json!({
            "name": p.name,
            "prompt_tokens": p.ids.len(),
            "prompt_ids_equal": mine == p.ids,
            "ids": ids,
            "text": generated.text,
            "seconds": t.elapsed().as_secs_f64(),
        }));
    }
    let report = serde_json::json!({"model": model, "n_new": n_new, "repeat_penalty": penalty, "results": results, "peak_mb": status_mb("VmHWM:")});
    std::fs::write(out, report.to_string()).map_err(|e| e.to_string())
}

fn speed(args: &[String]) -> Result<(), String> {
    let [model, prompt, n_new, repeat] = &args[..4] else { return Err("speed needs 4 arguments".to_string()) };
    let n_new: usize = n_new.parse().map_err(|e| format!("{e}"))?;
    let repeat: usize = repeat.parse().map_err(|e| format!("{e}"))?;
    let prompt: SpeedPrompt = serde_json::from_str(&std::fs::read_to_string(prompt).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    for rep in 0..repeat {
        let t = Instant::now();
        let m = Qwen3::load(Path::new(model)).map_err(|e| e.to_string())?;
        let load_s = t.elapsed().as_secs_f64();
        let rss_after_load = status_mb("VmRSS:");
        let mut cache = KvCache::new(m.config(), prompt.input_ids.len() + n_new + 1, m.device()).map_err(|e| e.to_string())?;
        let t = Instant::now();
        let mut hidden = None;
        for step in prompt.input_ids.chunks(PREFILL_CHUNK) {
            hidden = Some(m.forward_chunk(step, &mut cache).map_err(|e| e.to_string())?);
        }
        let hidden = hidden.ok_or("an empty prompt")?;
        let mut next = argmax(&m.logits_last(&hidden).map_err(|e| e.to_string())?);
        let prefill_ms = t.elapsed().as_secs_f64() * 1000.0;
        let mut generated = vec![next];
        let mut decode_ms = Vec::new();
        for _ in 0..n_new {
            let t = Instant::now();
            let h = m.forward_chunk(&[next], &mut cache).map_err(|e| e.to_string())?;
            next = argmax(&m.logits_last(&h).map_err(|e| e.to_string())?);
            decode_ms.push(t.elapsed().as_secs_f64() * 1000.0);
            generated.push(next);
        }
        decode_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = decode_ms[decode_ms.len() / 2];
        println!(
            "{}",
            serde_json::json!({
                "bench": "azul_localai_candle", "model": model, "repeat": rep, "load_s": load_s, "rss_mb_after_load": rss_after_load, "peak_mb": status_mb("VmHWM:"),
                "prompt_tokens": prompt.input_ids.len(), "prefill_ms": prefill_ms, "prefill_tokens_per_s": prompt.input_ids.len() as f64 / (prefill_ms / 1000.0),
                "decode_ms_median": median, "decode_tokens_per_s": 1000.0 / median, "generated_ids": generated,
            })
        );
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("parity") if args.len() >= 6 => parity(&args[1..]),
        Some("speed") if args.len() >= 5 => speed(&args[1..]),
        _ => Err("usage: parity_gen parity|speed ... (see the top of the file)".to_string()),
    };
    if let Err(e) = result {
        eprintln!("parity_gen: {e}");
        std::process::exit(1);
    }
}
