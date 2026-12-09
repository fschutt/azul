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
//! * `parity_gen kev-mail <kev.gguf> <tokenizer.json> <mails.jsonl> <rules.json> <out.json> [limit]`: the chance of "yes" of every
//!   rule for every mail, through the `Classifier`, for the AUC per rule.
//! * `parity_gen kev-speed <kev.gguf> <tokenizer.json> <mails.jsonl> <rules.json> <mails> <repeat>`: load time, memory and the time
//!   of one request (five questions) on the first mails.
//! * `parity_gen kev-worst <kev.gguf> <tokenizer.json> <rules.json>`: the largest request the limits allow (a mail of the character cap,
//!   the question cap): the memory Kev needs at its worst.

use std::{path::Path, time::Instant};

use azul_localai::{
    ask::{Classifier, Flow, GenLimits},
    kev,
    limits::Limits,
};
use azul_localai_candle::{
    generator::{CandleGenerator, GeneratorConfig},
    kev_model::CandleKev,
    model::{KvCache, Qwen3, PREFILL_CHUNK},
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

/// The largest request the limits allow: a mail of the character cap and the question cap, to measure the memory a model needs at its worst.
fn kev_worst(args: &[String]) -> Result<(), String> {
    let [model, tokenizer, rules] = &args[..3] else { return Err("kev-worst needs 3 arguments".to_string()) };
    let rules: Rules = read_json(rules)?;
    let base: Vec<&str> = rules.rules.values().map(|r| r.question.as_str()).collect();
    let limits = Limits::DEFAULT;
    let questions: Vec<String> = (0..limits.questions).map(|i| format!("{} (variant {i})", base[i % base.len()])).collect();
    let questions: Vec<&str> = questions.iter().map(String::as_str).collect();
    let sentence = "The quarterly figures, the schedule of the move and the open invoices of the three suppliers are attached, please read them before Friday. ";
    let mut state = String::from("From: Worst Case <worst@example.org>\nSubject: A very long mail\n\n");
    while state.chars().count() < limits.mail_chars {
        state.push_str(sentence);
    }
    let t = Instant::now();
    let mut c = CandleKev::load(Path::new(model), Path::new(tokenizer), "kev").map_err(|e| format!("{e:?}"))?;
    let load_s = t.elapsed().as_secs_f64();
    let rss_after_load = status_mb("VmRSS:");
    let seq = kev::layout(c.tokenizer(), &state, &questions, &limits).map_err(|n| format!("{n:?}"))?;
    let mut times = Vec::new();
    for _ in 0..2 {
        let t = Instant::now();
        let answers = c.ask(&state, &questions, &|| false).map_err(|e| format!("{e:?}"))?;
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        if answers.len() != questions.len() {
            return Err(format!("{} answers for {} questions", answers.len(), questions.len()));
        }
    }
    println!(
        "{}",
        serde_json::json!({"bench": "azul_localai_candle_kev_worst", "model": model, "load_s": load_s, "rss_mb_after_load": rss_after_load, "peak_mb": status_mb("VmHWM:"),
            "questions": questions.len(), "sequence_tokens": seq.input_ids.len(), "request_ms_all": times})
    );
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
        Some("kev-mail") if args.len() >= 6 => kev_mail(&args[1..]),
        Some("kev-speed") if args.len() >= 7 => kev_speed(&args[1..]),
        Some("kev-worst") if args.len() >= 4 => kev_worst(&args[1..]),
        _ => Err("usage: parity_gen parity|forced|speed|kev-pack|kev|kev-mail|kev-speed|kev-worst ... (see the top of the file)".to_string()),
    };
    if let Err(e) = result {
        eprintln!("parity_gen: {e}");
        std::process::exit(1);
    }
}
