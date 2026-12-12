//! The measuring tool of the candle runtime, run on a runner by `bench/run.sh`.
//!
//! * `parity_gen parity <model.gguf> <tokenizer.json> <prompts.json> <n_new> <out.json> [repeat_penalty]`: greedy decoding of every
//!   prompt of `prompts.json` (`{"prompts": [{"name", "text", "ids"}]}`, the ids from the reference tokenizer) from the reference ids,
//!   and the ids of the written tokens, for the comparison with llama.cpp.
//! * `parity_gen forced <model.gguf> <tokenizer.json> <prompts.json> <llama-ref.json> <out.json>`: the model reads the prompt and then the tokens
//!   llama.cpp wrote, and says at every step what it thought of the next token (the five best and the given one, log probabilities).
//! * `parity_gen speed <model.gguf> <prompt.json> <n_new> <repeat>`: load time, memory, prefill and decode speed on `{"input_ids": [..]}`.
//! * `parity_gen kev-pack <in.gguf> <out.gguf> <q8_0|q4k>`: re-packs the matrices of a Kev (or Qwen3) file to a smaller type.
//! * `parity_gen kev <kev.gguf> <ref.json> <out.json> <tokenizer.json>`: the scores of Kev at the option ends of every sequence of
//!   `ref.json` (`{"prompts": [{"name", "state", "questions", "ids", "groups"}]}`); it also lays each sequence out itself and says
//!   whether its ids and groups are the reference's.
//! * `parity_gen kev-trace <kev.gguf> <ref.json> <prompt index> <out.bin> <tokenizer.json>`: the hidden states after the embedding, after
//!   every layer and after the final norm for one sequence of `ref.json`, as little-endian f32 `[stages, tokens, n_embd]`
//!   (`py/kev_layers.py` compares them with the same stages of Hugging Face, layer by layer).
//! * `parity_gen kev-trace-layer <kev.gguf> <ref.json> <prompt index> <layer> <out.bin> <tokenizer.json>`: the steps inside one layer
//!   (`azul_localai_candle::model::LAYER_STAGES`) as little-endian f32, each flattened, one after the other.
//! * `parity_gen kev-mail <kev.gguf> <tokenizer.json> <mails.jsonl> <rules.json> <out.json> [limit]`: the chance of "yes" of every
//!   rule for every mail, through the `Classifier`, for the AUC per rule.
//! * `parity_gen kev-speed <kev.gguf> <tokenizer.json> <mails.jsonl> <rules.json> <mails> <repeat>`: load time, memory and the time
//!   of one request (five questions) on the first mails.

use std::{path::Path, time::Instant};

use azul_localai::{
    ask::{Classifier, Flow, GenLimits},
    kev,
    limits::Limits,
};
use azul_localai_candle::{
    generator::{CandleGenerator, GeneratorConfig},
    kev_model::{layout_of, CandleKev},
    model::{block_causal_mask, KvCache, Qwen3, LAYER_STAGES, PREFILL_CHUNK},
    pack::{pack, Scheme},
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
struct KevRef {
    prompts: Vec<KevRefPrompt>,
}

#[derive(Deserialize)]
struct KevRefPrompt {
    name: String,
    state: String,
    questions: Vec<String>,
    ids: Vec<u32>,
    groups: Vec<[usize; 2]>,
}

#[derive(Deserialize)]
struct Mail {
    from_name: String,
    from_addr: String,
    subject: String,
    body: String,
}

#[derive(Deserialize)]
struct Rules {
    rules: std::collections::BTreeMap<String, Rule>,
}

#[derive(Deserialize)]
struct Rule {
    question: String,
}

fn mail_state(m: &Mail) -> String {
    format!("From: {} <{}>\nSubject: {}\n\n{}", m.from_name, m.from_addr, m.subject, m.body)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?).map_err(|e| format!("{path}: {e}"))
}

fn read_mails(path: &str, limit: usize) -> Result<Vec<Mail>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut mails = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(if limit == 0 { usize::MAX } else { limit }) {
        mails.push(serde_json::from_str::<Mail>(line).map_err(|e| format!("{path}: {e}"))?);
    }
    Ok(mails)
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

#[derive(Deserialize)]
struct LlamaRef {
    results: Vec<LlamaRefEntry>,
}

#[derive(Deserialize)]
struct LlamaRefEntry {
    name: String,
    ids: Vec<u32>,
}

fn forced(args: &[String]) -> Result<(), String> {
    let [model, tokenizer, prompts, reference, out] = &args[..5] else { return Err("forced needs 5 arguments".to_string()) };
    let prompts: Prompts = read_json(prompts)?;
    let reference: LlamaRef = read_json(reference)?;
    let mut g = CandleGenerator::load(Path::new(model), Path::new(tokenizer), "forced", GeneratorConfig { repeat_penalty: 1.0, ..GeneratorConfig::default() }).map_err(|e| format!("{e:?}"))?;
    let mut results = Vec::new();
    for p in &prompts.prompts {
        let Some(r) = reference.results.iter().find(|r| r.name == p.name) else { return Err(format!("{}: no reference", p.name)) };
        let mut given = r.ids.clone();
        while given.last().is_some_and(|t| *t == 151_645 || *t == 151_643) {
            given.pop();
        }
        let stats = g.teacher_forced(&p.ids, &given).map_err(|e| format!("{}: {e:?}", p.name))?;
        let steps: Vec<serde_json::Value> = stats.iter().map(|s| serde_json::json!({"top": s.top, "given": s.given})).collect();
        results.push(serde_json::json!({"name": p.name, "given": given, "steps": steps}));
    }
    std::fs::write(out, serde_json::json!({"model": model, "results": results}).to_string()).map_err(|e| e.to_string())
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
        let peak_after_load = status_mb("VmHWM:");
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
                "bench": "azul_localai_candle", "model": model, "repeat": rep, "load_s": load_s, "rss_mb_after_load": rss_after_load, "peak_mb_after_load": peak_after_load, "rss_mb_after_run": status_mb("VmRSS:"), "peak_mb": status_mb("VmHWM:"),
                "prompt_tokens": prompt.input_ids.len(), "prefill_ms": prefill_ms, "prefill_tokens_per_s": prompt.input_ids.len() as f64 / (prefill_ms / 1000.0),
                "decode_ms_median": median, "decode_tokens_per_s": 1000.0 / median, "generated_ids": generated,
            })
        );
    }
    Ok(())
}

fn kev_pack(args: &[String]) -> Result<(), String> {
    let [input, output, scheme] = &args[..3] else { return Err("kev-pack needs 3 arguments".to_string()) };
    let scheme = Scheme::parse(scheme).ok_or("the scheme is q8_0 or q4k")?;
    let t = Instant::now();
    let report = pack(Path::new(input), Path::new(output), scheme).map_err(|e| e.to_string())?;
    let bytes = std::fs::metadata(output).map_err(|e| e.to_string())?.len();
    println!("{}", serde_json::json!({"pack": output, "scheme": format!("{scheme:?}"), "tensors": report.tensors, "quantized": report.quantized, "file_bytes": bytes, "seconds": t.elapsed().as_secs_f64(), "peak_mb": status_mb("VmHWM:")}));
    Ok(())
}

fn kev_scores(args: &[String]) -> Result<(), String> {
    let [model, reference, out, tokenizer] = &args[..4] else { return Err("kev needs 4 arguments".to_string()) };
    let reference: KevRef = read_json(reference)?;
    let t = Instant::now();
    let c = CandleKev::load(Path::new(model), Path::new(tokenizer), "parity").map_err(|e| format!("{e:?}"))?;
    let load_s = t.elapsed().as_secs_f64();
    let temperature = c.model().temperature();
    let mut results = Vec::new();
    for p in &reference.prompts {
        let wanted: Vec<usize> = p.groups.iter().flat_map(|g| [g[0], g[1]]).collect();
        let t = Instant::now();
        let z = c.model().logits_at(&p.ids, &wanted, &|| false).map_err(|e| format!("{}: {e}", p.name))?.ok_or("stopped")?;
        let seconds = t.elapsed().as_secs_f64();
        let questions: Vec<&str> = p.questions.iter().map(String::as_str).collect();
        let mine = kev::layout(c.tokenizer(), &p.state, &questions, &Limits::DEFAULT).map_err(|n| format!("{}: {n:?}", p.name))?;
        let mine_ids: Vec<u32> = mine.input_ids.iter().map(|&i| i as u32).collect();
        let pairs: Vec<[f32; 2]> = z.chunks(2).map(|c| [c[0], c[1]]).collect();
        let raw: Vec<[f32; 2]> = pairs.iter().map(|c| [c[0] * temperature, c[1] * temperature]).collect();
        results.push(serde_json::json!({
            "name": p.name, "tokens": p.ids.len(), "seconds": seconds, "z": pairs, "raw": raw,
            "ids_equal": mine_ids == p.ids, "groups_equal": mine.groups == p.groups,
        }));
    }
    let report = serde_json::json!({"model": model, "temperature": temperature, "load_s": load_s, "results": results, "peak_mb": status_mb("VmHWM:")});
    std::fs::write(out, report.to_string()).map_err(|e| e.to_string())
}

fn kev_trace(args: &[String]) -> Result<(), String> {
    let [model, reference, index, out, tokenizer] = &args[..5] else { return Err("kev-trace needs 5 arguments".to_string()) };
    let reference: KevRef = read_json(reference)?;
    let index: usize = index.parse().map_err(|_| "the prompt index is a number".to_string())?;
    let p = reference.prompts.get(index).ok_or("the prompt index is outside the reference")?;
    let c = CandleKev::load(Path::new(model), Path::new(tokenizer), "trace").map_err(|e| format!("{e:?}"))?;
    let layout = layout_of(&p.ids, &c.model().delimiters());
    let backbone = c.model().backbone();
    let mask = block_causal_mask(&layout.segments, backbone.device()).map_err(|e| e.to_string())?;
    let stages = backbone.forward_packed_trace(&p.ids, &layout.positions, &mask).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    for stage in &stages {
        let values: Vec<f32> = stage.flatten_all().and_then(|t| t.to_vec1()).map_err(|e| e.to_string())?;
        bytes.extend(values.iter().flat_map(|v| v.to_le_bytes()));
    }
    std::fs::write(out, bytes).map_err(|e| e.to_string())?;
    println!("{}", serde_json::json!({"trace": out, "prompt": p.name, "stages": stages.len(), "tokens": p.ids.len(), "n_embd": backbone.config().n_embd}));
    Ok(())
}

fn kev_trace_layer(args: &[String]) -> Result<(), String> {
    let [model, reference, index, layer, out, tokenizer] = &args[..6] else { return Err("kev-trace-layer needs 6 arguments".to_string()) };
    let reference: KevRef = read_json(reference)?;
    let index: usize = index.parse().map_err(|_| "the prompt index is a number".to_string())?;
    let layer: usize = layer.parse().map_err(|_| "the layer is a number".to_string())?;
    let p = reference.prompts.get(index).ok_or("the prompt index is outside the reference")?;
    let c = CandleKev::load(Path::new(model), Path::new(tokenizer), "trace").map_err(|e| format!("{e:?}"))?;
    let layout = layout_of(&p.ids, &c.model().delimiters());
    let backbone = c.model().backbone();
    let mask = block_causal_mask(&layout.segments, backbone.device()).map_err(|e| e.to_string())?;
    let stages = backbone.forward_packed_trace(&p.ids, &layout.positions, &mask).map_err(|e| e.to_string())?;
    let input = stages.get(layer).ok_or("the layer is outside the model")?;
    let steps = backbone.layer_trace(layer, input, &layout.positions, &mask).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    for step in &steps {
        let values: Vec<f32> = step.flatten_all().and_then(|t| t.to_vec1()).map_err(|e| e.to_string())?;
        bytes.extend(values.iter().flat_map(|v| v.to_le_bytes()));
    }
    std::fs::write(out, bytes).map_err(|e| e.to_string())?;
    println!("{}", serde_json::json!({"trace": out, "prompt": p.name, "layer": layer, "stages": LAYER_STAGES, "tokens": p.ids.len()}));
    Ok(())
}

fn kev_mail(args: &[String]) -> Result<(), String> {
    let [model, tokenizer, mails, rules, out] = &args[..5] else { return Err("kev-mail needs 5 arguments".to_string()) };
    let limit: usize = args.get(5).map_or(Ok(0), |l| l.parse()).map_err(|e| format!("{e}"))?;
    let mails = read_mails(mails, limit)?;
    let rules: Rules = read_json(rules)?;
    let t = Instant::now();
    let mut c = CandleKev::load(Path::new(model), Path::new(tokenizer), "kev").map_err(|e| format!("{e:?}"))?;
    let load_s = t.elapsed().as_secs_f64();
    let names: Vec<&String> = rules.rules.keys().collect();
    let questions: Vec<&str> = rules.rules.values().map(|r| r.question.as_str()).collect();
    let mut probs: Vec<Vec<Option<f32>>> = names.iter().map(|_| Vec::with_capacity(mails.len())).collect();
    let t = Instant::now();
    for (i, m) in mails.iter().enumerate() {
        let answers = c.ask(&mail_state(m), &questions, &|| false).map_err(|e| format!("mail {i}: {e:?}"))?;
        for (slot, a) in probs.iter_mut().zip(answers) {
            slot.push(a);
        }
    }
    let seconds = t.elapsed().as_secs_f64();
    let by_rule: serde_json::Map<String, serde_json::Value> = names.iter().zip(probs).map(|(n, p)| ((*n).clone(), serde_json::json!(p))).collect();
    let report = serde_json::json!({"model": model, "mails": mails.len(), "load_s": load_s, "seconds": seconds, "seconds_per_mail": seconds / mails.len().max(1) as f64, "probs": by_rule, "peak_mb": status_mb("VmHWM:")});
    std::fs::write(out, report.to_string()).map_err(|e| e.to_string())
}

fn kev_speed(args: &[String]) -> Result<(), String> {
    let [model, tokenizer, mails, rules, count, repeat] = &args[..6] else { return Err("kev-speed needs 6 arguments".to_string()) };
    let count: usize = count.parse().map_err(|e| format!("{e}"))?;
    let repeat: usize = repeat.parse().map_err(|e| format!("{e}"))?;
    let mails = read_mails(mails, count)?;
    let rules: Rules = read_json(rules)?;
    let questions: Vec<&str> = rules.rules.values().map(|r| r.question.as_str()).collect();
    for rep in 0..repeat {
        let t = Instant::now();
        let mut c = CandleKev::load(Path::new(model), Path::new(tokenizer), "kev").map_err(|e| format!("{e:?}"))?;
        let load_s = t.elapsed().as_secs_f64();
        let rss_after_load = status_mb("VmRSS:");
        let mut times = Vec::new();
        let mut tokens = Vec::new();
        for m in &mails {
            let state = mail_state(m);
            let seq = kev::layout(c.tokenizer(), &state, &questions, &Limits::DEFAULT).map_err(|n| format!("{n:?}"))?;
            tokens.push(seq.input_ids.len());
            let t = Instant::now();
            c.ask(&state, &questions, &|| false).map_err(|e| format!("{e:?}"))?;
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let mean_ms = times.iter().sum::<f64>() / times.len().max(1) as f64;
        let mean_tokens = tokens.iter().sum::<usize>() as f64 / tokens.len().max(1) as f64;
        println!(
            "{}",
            serde_json::json!({"bench": "azul_localai_candle_kev", "model": model, "repeat": rep, "load_s": load_s, "rss_mb_after_load": rss_after_load, "peak_mb": status_mb("VmHWM:"),
                "mails": times.len(), "mean_sequence_tokens": mean_tokens, "request_ms_mean": mean_ms, "tokens_per_s": mean_tokens / (mean_ms / 1000.0), "request_ms_all": times})
        );
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("parity") if args.len() >= 6 => parity(&args[1..]),
        Some("speed") if args.len() >= 5 => speed(&args[1..]),
        Some("forced") if args.len() >= 6 => forced(&args[1..]),
        Some("kev-pack") if args.len() >= 4 => kev_pack(&args[1..]),
        Some("kev") if args.len() >= 5 => kev_scores(&args[1..]),
        Some("kev-trace") if args.len() >= 6 => kev_trace(&args[1..]),
        Some("kev-trace-layer") if args.len() >= 7 => kev_trace_layer(&args[1..]),
        Some("kev-mail") if args.len() >= 6 => kev_mail(&args[1..]),
        Some("kev-speed") if args.len() >= 7 => kev_speed(&args[1..]),
        _ => Err("usage: parity_gen parity|forced|speed|kev-pack|kev|kev-trace|kev-trace-layer|kev-mail|kev-speed ... (see the top of the file)".to_string()),
    };
    if let Err(e) = result {
        eprintln!("parity_gen: {e}");
        std::process::exit(1);
    }
}
