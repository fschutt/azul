//! kev_tract <kev model.onnx> <cases.json> <threads>: the Kev-0.6B ONNX file in tract, against onnxruntime's answers.

use std::time::Instant;

use anyhow::{Context, Result};
use serde::Deserialize;
use tract::prelude::*;

#[derive(Deserialize)]
struct Case {
    name: String,
    tokens: usize,
    input_ids: Vec<i64>,
    groups: Vec<Vec<usize>>,
    ort_p: Vec<f64>,
    ort_ms_median: f64,
}

#[derive(Deserialize)]
struct CaseFile {
    cases: Vec<Case>,
}

/// (current, peak) resident memory in MB, from /proc.
fn rss_mb() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let get = |k: &str| {
        s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) / 1024
    };
    (get("VmRSS:"), get("VmHWM:"))
}

fn build(path: &str, len: &str) -> Result<Runnable> {
    let mut inf = tract::onnx()?.load(path)?;
    let fact = format!("1,{len},i64");
    inf.set_input_fact(0, fact.as_str())?;
    inf.set_input_fact(1, fact.as_str())?;
    let model = inf.into_model()?;
    model.into_runnable()
}

fn run_case(runnable: &Runnable, case: &Case) -> Result<Vec<f64>> {
    let n = case.input_ids.len();
    let ids = Tensor::from_slice(&[1, n], &case.input_ids)?;
    let mask = Tensor::from_slice(&[1, n], &vec![1i64; n])?;
    let out = runnable.run([ids, mask])?;
    let t = &out[0];
    let t32 = if t.datum_type()? == DatumType::F32 { t.clone() } else { t.convert_to(DatumType::F32)? };
    let lg = t32.as_slice::<f32>()?;
    Ok(case
        .groups
        .iter()
        .map(|g| {
            let (a, b) = (f64::from(lg[g[0]]), f64::from(lg[g[1]]));
            let m = a.max(b);
            (b - m).exp() / ((a - m).exp() + (b - m).exp())
        })
        .collect())
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[v.len() / 2]
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (model, cases_path, threads) = (&args[1], &args[2], args[3].parse::<usize>()?);
    tract_linalg::multithread::set_default_executor(tract_linalg::multithread::Executor::multithread(threads));
    let file: CaseFile = serde_json::from_str(&std::fs::read_to_string(cases_path)?).context("cases")?;
    let t = Instant::now();
    // A graph that does not accept a symbolic length is built again for every length.
    let symbolic = match build(model, "S") {
        Ok(r) => match run_case(&r, &file.cases[0]) {
            Ok(_) => Some(r),
            Err(e) => {
                println!("{}", serde_json::json!({"note": "symbolic length built but did not run", "error": format!("{e:?}")}));
                None
            }
        },
        Err(e) => {
            println!("{}", serde_json::json!({"note": "symbolic length failed to build", "error": format!("{e:?}")}));
            None
        }
    };
    let mode = if symbolic.is_some() { "symbolic S" } else { "one build per length" };
    let load_s = t.elapsed().as_secs_f64();
    let (rss, peak) = rss_mb();
    println!("{}", serde_json::json!({"bench": "kev_tract", "mode": mode, "threads": threads, "build_and_first_run_s": load_s, "rss_mb": rss, "peak_mb": peak}));
    for case in &file.cases {
        let local;
        let runnable: &Runnable = match &symbolic {
            Some(r) => r,
            None => {
                let t = Instant::now();
                local = build(model, &case.tokens.to_string())?;
                println!("{}", serde_json::json!({"build_s_for_length": case.tokens, "s": t.elapsed().as_secs_f64()}));
                &local
            }
        };
        let p = run_case(runnable, case)?;
        let mut ms = Vec::new();
        for _ in 0..5 {
            let t = Instant::now();
            run_case(runnable, case)?;
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let diff = p.iter().zip(&case.ort_p).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        let (_, peak) = rss_mb();
        println!(
            "{}",
            serde_json::json!({"case": case.name, "tokens": case.tokens, "tract_ms_median": median(ms), "ort_ms_median": case.ort_ms_median, "max_abs_diff_p": diff, "p": p, "ort_p": case.ort_p, "peak_mb": peak})
        );
    }
    Ok(())
}
