//! qwen_tract <model.onnx> <prompt.json> <n_gen> <threads> <kv_heads> <head_dim> <f16|f32> <out.json>:
//! greedy decoding of a Qwen3 ONNX file (onnx-community layout: input_ids, attention_mask, position_ids, past_key_values.N.key/value)
//! in tract. Prints the build time, the prefill time and the time per decoded token.

use std::time::Instant;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use tract::prelude::*;

#[derive(Deserialize)]
struct Prompt {
    input_ids: Vec<i64>,
}

fn rss_mb() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let get = |k: &str| {
        s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) / 1024
    };
    (get("VmRSS:"), get("VmHWM:"))
}

fn argmax_last_row(t: &Tensor, rows: usize) -> Result<i64> {
    let t32 = if t.datum_type()? == DatumType::F32 { t.clone() } else { t.convert_to(DatumType::F32)? };
    let lg = t32.as_slice::<f32>()?;
    let v = lg.len() / rows;
    let last = &lg[(rows - 1) * v..];
    let mut best = 0;
    for (i, x) in last.iter().enumerate() {
        if *x > last[best] {
            best = i;
        }
    }
    Ok(best as i64)
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (path, prompt_path, n_gen, threads) = (&a[1], &a[2], a[3].parse::<usize>()?, a[4].parse::<usize>()?);
    let (heads, dim, dt_name, out_path) = (a[5].parse::<usize>()?, a[6].parse::<usize>()?, a[7].as_str(), &a[8]);
    tract_linalg::multithread::set_default_executor(tract_linalg::multithread::Executor::multithread(threads));
    let prompt: Prompt = serde_json::from_str(&std::fs::read_to_string(prompt_path)?)?;
    let kv_dt = if dt_name == "f16" { DatumType::F16 } else { DatumType::F32 };

    let t_build = Instant::now();
    let mut inf = tract::onnx()?.load(path)?;
    let n_in = inf.input_count()?;
    let mut names = Vec::new();
    for i in 0..n_in {
        let n = inf.input_name(i)?;
        let spec = if n == "input_ids" || n == "position_ids" {
            "1,S,i64".to_string()
        } else if n == "attention_mask" {
            "1,T,i64".to_string()
        } else if n.starts_with("past_key_values") {
            format!("1,{heads},P,{dim},{dt_name}")
        } else {
            bail!("unexpected model input {n}");
        };
        inf.set_input_fact(i, spec.as_str())?;
        names.push(n);
    }
    let model = inf.into_model()?;
    let out_names: Vec<String> = (0..model.output_count()?).map(|i| model.output_name(i)).collect::<Result<_>>()?;
    let runnable = model.into_runnable()?;
    let build_s = t_build.elapsed().as_secs_f64();
    let (rss_build, _) = rss_mb();

    let empty = Tensor::from_slice::<f32>(&[1, heads, 0, dim], &[])?.convert_to(kv_dt)?;
    let mut past: Vec<Option<Tensor>> = names.iter().map(|n| n.starts_with("past_key_values").then(|| empty.clone())).collect();
    let logits_ix = out_names.iter().position(|n| n == "logits").context("no output named logits")?;
    // output j named present.L.key -> the input past_key_values.L.key
    let feed: Vec<Option<usize>> = out_names
        .iter()
        .map(|n| n.strip_prefix("present").and_then(|rest| names.iter().position(|m| *m == format!("past_key_values{rest}"))))
        .collect();

    let mut step = |tokens: &[i64], total: usize| -> Result<(i64, f64)> {
        let s = tokens.len();
        let mut inputs = Vec::new();
        for (i, n) in names.iter().enumerate() {
            inputs.push(match n.as_str() {
                "input_ids" => Tensor::from_slice(&[1, s], tokens)?,
                "attention_mask" => Tensor::from_slice(&[1, total], &vec![1i64; total])?,
                "position_ids" => Tensor::from_slice(&[1, s], &(total - s..total).map(|x| x as i64).collect::<Vec<_>>())?,
                _ => past[i].clone().context("missing past")?,
            });
        }
        let t = Instant::now();
        let out = runnable.run(inputs)?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        for (j, f) in feed.iter().enumerate() {
            if let Some(i) = f {
                past[*i] = Some(out[j].clone());
            }
        }
        Ok((argmax_last_row(&out[logits_ix], s)?, ms))
    };

    let n_prompt = prompt.input_ids.len();
    let (mut next, prefill_ms) = step(&prompt.input_ids, n_prompt)?;
    let mut generated = vec![next];
    let mut decode_ms = Vec::new();
    for i in 0..n_gen {
        let (t, ms) = step(&[next], n_prompt + 1 + i)?;
        next = t;
        generated.push(t);
        decode_ms.push(ms);
    }
    decode_ms.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let (_, peak) = rss_mb();
    let report = serde_json::json!({
        "bench": "qwen_tract", "model": path, "threads": threads, "build_s": build_s, "rss_mb_after_build": rss_build, "peak_mb": peak,
        "prompt_tokens": n_prompt, "prefill_ms": prefill_ms, "prefill_tokens_per_s": n_prompt as f64 / (prefill_ms / 1000.0),
        "decode_ms_median": decode_ms[decode_ms.len() / 2], "decode_tokens_per_s": 1000.0 / decode_ms[decode_ms.len() / 2], "generated_ids": generated,
    });
    std::fs::write(out_path, serde_json::to_string_pretty(&report)?)?;
    println!("{report}");
    Ok(())
}
