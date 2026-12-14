//! `azci workaround ls|prove`, `azci explain <run>/<job>`, and the part of `azci check` that lists, for each job, the
//! workarounds it would use and the steps that are still without one.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{
    check::{Report, Verdict},
    job::Store,
    metrics::Kind,
    metrics_cmd, metrics_report,
    say,
    step_class::Class,
    workaround::{self, Facts, Keeps, Set},
    workflow::Workflow,
};

const WORKAROUND_USAGE: &str = "usage: azci workaround ls [--json] | azci workaround prove";
const EXPLAIN_USAGE: &str = "usage: azci explain <run>[/<job>] [--json] [--runs <folder>]";

/// The folder where entries of the tool store are put, next to the built-in ones.
pub fn folder_of(store: &Store) -> PathBuf {
    store.root.join("workarounds")
}

/// The built-in entries and those of the folder.
pub fn load(store: Option<&Store>) -> Result<Set, String> {
    Set::load(store.map(folder_of).as_deref())
}

/// `azci workaround ls | prove`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let set = load(Some(store))?;
    match args.first().map(String::as_str) {
        Some("ls") | None => {
            let json = args.iter().any(|a| a == "--json");
            if args.iter().skip(1).any(|a| a != "--json") {
                return Err(WORKAROUND_USAGE.to_string());
            }
            if json {
                let list: Vec<Value> = set
                    .entries
                    .iter()
                    .map(|e| {
                        json!({"id": e.id, "title": e.title, "keeps": e.keeps.name(), "available": e.available, "to_confirm": e.to_confirm, "when": e.looks_for(),
                               "until": e.until.as_ref().map(|(t, v)| format!("{t} {v}")), "until_text": e.until_text, "note": e.note, "proof": e.proof.fixture})
                    })
                    .collect();
                say(&serde_json::to_string_pretty(&json!({"format": 1, "workarounds": list, "sources": set.sources})).map_err(|e| e.to_string())?);
                return Ok(0);
            }
            for e in &set.entries {
                let state = match (e.available, e.to_confirm) {
                    (false, _) => "not available yet".to_string(),
                    (true, false) => e.keeps.name().to_string(),
                    (true, true) => format!("{}, to confirm", e.keeps.name()),
                };
                let until = match (&e.until, &e.until_text) {
                    (Some((t, v)), _) => format!(", off from {t} {v}"),
                    (None, Some(text)) => format!(", off when {text}"),
                    (None, None) => String::new(),
                };
                say(&format!("{:<22} {state}{until}\n    {}\n    when: {}", e.id, e.title, e.looks_for()));
            }
            Ok(0)
        }
        Some("prove") if args.len() == 1 => {
            let failures = workaround::prove_all(&set, Some(&folder_of(store)));
            for entry in &set.entries {
                let failed = failures.iter().any(|f| f.starts_with(&format!("{}:", entry.id)));
                say(&format!("{:<22} {}", entry.id, if failed { "proof FAILS" } else { "proof holds" }));
            }
            for failure in &failures {
                say(failure);
            }
            Ok(if failures.is_empty() { 0 } else { 3 })
        }
        _ => Err(WORKAROUND_USAGE.to_string()),
    }
}

/// For `check`: what each job would use, what is without a workaround, and the steps that never run in best
/// effort. `limit` jobs are listed in the text; the JSON has all.
pub fn for_check(workflow: &Workflow, report: &Report, root: Option<&Path>, set: &Set, limit: usize) -> (String, Value) {
    let facts = Facts::new(root.map(Path::to_path_buf));
    let found = workaround::scan(workflow, set, &facts);
    let blocked: Vec<(String, String, Option<usize>, String, String)> = report
        .findings
        .iter()
        .filter(|f| matches!(f.verdict, Verdict::Missing | Verdict::Native | Verdict::Unsure))
        .map(|f| (f.job.clone(), f.cell.clone(), f.step, f.what.clone(), f.verdict.name().to_string()))
        .collect();
    let jobs: Vec<(String, String)> = workflow.jobs.iter().map(|j| (j.key.clone(), j.id.clone())).collect();
    let plans = workaround::plan(&found, &blocked, &jobs);
    let publishers: usize = report
        .classes
        .iter()
        .map(|j| j.steps.iter().filter(|(class, _)| *class == Some(Class::Publisher)).map(|(_, n)| *n).sum::<usize>())
        .sum();
    let approximate = found.iter().filter(|f| f.available && f.keeps == Keeps::Approximate).count();
    let waiting = found.iter().filter(|f| !f.available).count();
    let used_same = found.iter().filter(|f| f.available && f.keeps == Keeps::Same).count();
    let to_confirm = found.iter().filter(|f| f.available && f.to_confirm).count();
    let steps_without: usize = plans.iter().map(|p| p.without.len()).sum();
    let mut text = String::new();
    if plans.is_empty() && publishers == 0 {
        text.push_str("workarounds: none would be used, and no step is without one\n");
    } else {
        text.push_str(&format!(
            "workarounds: {used_same} same, {approximate} approximated, {waiting} matched and not available yet; {steps_without} steps are still without one; {publishers} publisher steps never run\n"
        ));
        let shown: Vec<_> = plans.iter().take(limit).cloned().collect();
        text.push_str(&workaround::plan_text(&shown));
        if plans.len() > shown.len() {
            text.push_str(&format!("  ... {} more jobs (--all lists them)\n", plans.len() - shown.len()));
        }
        if to_confirm > 0 {
            text.push_str(&format!("  {to_confirm} of them are to confirm: the entry rests on something that is not known yet (its note says what)\n"));
        }
    }
    let value = json!({
        "same": used_same,
        "approximate": approximate,
        "to_confirm": to_confirm,
        "not_available": waiting,
        "steps_without": steps_without,
        "publisher_steps": publishers,
        "jobs": workaround::plan_json(&plans),
    });
    (text, value)
}

/// What a run recorded of workarounds: one row for each step and workaround.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    node: String,
    step: Option<usize>,
    id: String,
    keeps: String,
    /// The job of the step on its node, when the step has samples.
    job: Option<u64>,
    program: String,
}

fn rows_of(data: &metrics_report::RunData, report: &metrics_report::Report) -> Vec<Row> {
    let mut rows: Vec<Row> = data
        .events
        .iter()
        .filter(|e| e.event.kind == Kind::Workaround && !e.event.program.is_empty())
        .map(|e| {
            let step = report.steps.iter().find(|s| s.step.is_some() && s.step == e.step && (s.node == e.node || e.node == "-"));
            Row {
                node: e.node.clone(),
                step: e.step,
                id: e.event.program.clone(),
                keeps: metrics_report::workaround_keeps(e.event.value).to_string(),
                job: step.map(|s| s.job),
                program: step.map(|s| s.program.clone()).unwrap_or_default(),
            }
        })
        .collect();
    rows.sort();
    rows.dedup();
    rows
}

/// `ran with 3 workarounds (2 same, 1 approximated)`. Each workaround counts once, however many steps ran with it.
fn workaround_line(rows: &[Row]) -> String {
    let mut seen: BTreeMap<&str, bool> = BTreeMap::new();
    for row in rows {
        match row.keeps.as_str() {
            "same" => seen.entry(row.id.as_str()).or_insert(true),
            "approximate" => seen.entry(row.id.as_str()).or_insert(false),
            _ => continue,
        };
    }
    let same = seen.values().filter(|same| **same).count();
    match seen.len() {
        0 => "ran with no workarounds".to_string(),
        1 => format!("ran with 1 workaround ({})", if same == 1 { "same" } else { "approximated" }),
        n => format!("ran with {n} workarounds ({same} same, {} approximated)", n - same),
    }
}

/// Whether a row is of the job asked for: a job number, or `node:number`.
fn is_job(row: &Row, wanted: &str) -> bool {
    match wanted.split_once(':') {
        Some((node, number)) => row.node == node && number.parse::<u64>().is_ok_and(|n| Some(n) == row.job),
        None => wanted.parse::<u64>().is_ok_and(|n| Some(n) == row.job),
    }
}

/// `azci explain <run>[/<job>]`: the workarounds a run used, and why each matched. The record of a run keeps the
/// ids and whether they keep the result the same, not the commands, so the reason is what the entry looks for.
pub fn explain(store: &Store, args: &[String]) -> Result<u8, String> {
    say(explain_text(store, args)?.trim_end());
    Ok(0)
}

/// The text of [`explain`].
pub(crate) fn explain_text(store: &Store, args: &[String]) -> Result<String, String> {
    let mut out = String::new();
    let mut say = |line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    let (mut target, mut json, mut root) = (None::<String>, false, None::<PathBuf>);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--runs" => root = Some(PathBuf::from(rest.next().ok_or(EXPLAIN_USAGE)?)),
            flag if flag.starts_with("--") => return Err(EXPLAIN_USAGE.to_string()),
            name if target.is_none() => target = Some(name.to_string()),
            _ => return Err(EXPLAIN_USAGE.to_string()),
        }
    }
    let target = target.ok_or(EXPLAIN_USAGE)?;
    let (run, job) = match target.split_once('/') {
        Some((run, job)) => (run.to_string(), Some(job.to_string())),
        None => (target, None),
    };
    let file = metrics_cmd::locate(Some(&run), root)?;
    let data = metrics_cmd::load(&file)?;
    let report = metrics_report::build(&data);
    let set = load(Some(store))?;
    let all = rows_of(&data, &report);
    let line = workaround_line(&all);
    if let Some(job) = &job {
        if !report.steps.iter().any(|s| match job.split_once(':') {
            Some((node, number)) => s.node == node && number.parse::<u64>().is_ok_and(|n| n == s.job),
            None => job.parse::<u64>().is_ok_and(|n| n == s.job),
        }) {
            return Err(format!("run {run} has no job {job:?} (a job number as `azci report` shows it, or node:number)"));
        }
    }
    let rows: Vec<&Row> = all.iter().filter(|r| job.as_deref().is_none_or(|j| is_job(r, j))).collect();
    if json {
        let list: Vec<Value> = rows
            .iter()
            .map(|r| {
                let entry = set.get(&r.id);
                json!({
                    "node": r.node, "job": r.job, "step": r.step, "program": r.program,
                    "id": r.id, "keeps": r.keeps, "title": entry.map(|e| e.title.clone()),
                    "when": entry.map(|e| e.looks_for()), "known": entry.is_some(),
                })
            })
            .collect();
        say(&serde_json::to_string_pretty(&json!({"format": 1, "run": run, "line": line, "workarounds": list})).map_err(|e| e.to_string())?);
        return Ok(out);
    }
    say(&format!("run {run}: {line}"));
    if rows.is_empty() {
        say(match job {
            Some(_) => "this job used no workaround",
            None => "no step used a workaround",
        });
    }
    let mut last: Option<(&str, Option<usize>)> = None;
    for r in rows {
        if last != Some((r.node.as_str(), r.step)) {
            last = Some((r.node.as_str(), r.step));
            let which: Vec<String> = [r.job.map(|j| format!("job {j}")), r.step.map(|n| format!("step {n}"))].into_iter().flatten().collect();
            say(&format!(
                "{} on {}{}:",
                if which.is_empty() { "a step".to_string() } else { which.join(", ") },
                r.node,
                if r.program.is_empty() { String::new() } else { format!(", {}", r.program) }
            ));
        }
        match set.get(&r.id) {
            Some(e) => {
                let until = match (&e.until, &e.until_text) {
                    (Some((t, v)), _) => format!("; off from {t} {v}"),
                    (None, Some(text)) => format!("; off when {text}"),
                    (None, None) => String::new(),
                };
                say(&format!("  {} ({}): {}", r.id, r.keeps, e.title));
                say(&format!("    matched because: {}", e.looks_for()));
                if e.to_confirm {
                    say("    status: to confirm");
                }
                if !e.note.is_empty() {
                    say(&format!("    note: {}{until}", e.note));
                }
            }
            None => say(&format!("  {} ({}): this AzCI does not know the entry", r.id, r.keeps)),
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "workaround_cmd_test.rs"]
mod tests;
