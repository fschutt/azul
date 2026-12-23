//! `azci metrics` (what a node answers to the machine that started a run), `azci report` (what the numbers of
//! a run say), and the recorder a `split` starts.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    job::Store,
    metrics::{self, Ask, Config, MOST_ASKS},
    metrics_flow::{self, Recorder},
    metrics_report, say,
};

const METRICS_USAGE: &str = "usage: azci metrics CODE (`azci metrics --help` lists the forms and the flags)";
const REPORT_USAGE: &str = "usage: azci report [<run>|<file.sqlite>] [--json] [--html [file.html]] [--runs <folder>]";

/// `azci metrics <job> [--since N] [--every K] [--max-bytes B]`: the records of a job after number N, as lines of JSON
/// and a last line that says where to go on. `--jobs` asks for several jobs in one call.
pub fn metrics(store: &Store, args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|a| a == "--jobs") {
        let asks: Vec<Ask> = args[1..].iter().map(|a| Ask::parse(a).ok_or_else(|| METRICS_USAGE.to_string())).collect::<Result<_, _>>()?;
        if asks.len() > MOST_ASKS {
            eprintln!("AzCI: metrics: at most {MOST_ASKS} jobs in one call, the rest is left out");
        }
        print!("{}", metrics::serve(&store.root, &asks));
        return Ok(());
    }
    let name = args.first().ok_or(METRICS_USAGE)?;
    let job = store.job_named(name)?;
    let (mut since, mut every, mut max_bytes) = (0u64, 1u32, 64 * 1024usize);
    let mut rest = args[1..].iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or(METRICS_USAGE)?;
        match flag.as_str() {
            "--since" => since = value.parse().map_err(|_| METRICS_USAGE)?,
            "--every" => every = value.parse::<u32>().map_err(|_| METRICS_USAGE)?.max(1),
            "--max-bytes" => max_bytes = value.parse::<usize>().map_err(|_| METRICS_USAGE)?.clamp(256, 1 << 20),
            _ => return Err(METRICS_USAGE.to_string()),
        }
    }
    print!("{}", metrics::answer_text(&metrics::read_since(&job.dir.join("metrics"), since, every, max_bytes)));
    Ok(())
}

/// The recorder of a run that is about to start ([`open`]), and the line that names it.
pub fn start(store: &Store, work: Option<&Path>, places: Option<&str>, hidden: Vec<String>) -> Result<Option<Recorder>, String> {
    let recorder = open(store, work, places, hidden)?;
    if let Some(recorder) = &recorder {
        let run = &recorder.run;
        say(&format!("run {run}: the numbers go to {}; azci report {run}", places.unwrap_or("here")));
    }
    Ok(recorder)
}

/// A recorder: where its numbers go, from `--metrics-to` (default `here`). `None` when the machine's owner turned the numbers off. A place that was
/// asked for and cannot be used is an error.
pub fn open(store: &Store, work: Option<&Path>, places: Option<&str>, hidden: Vec<String>) -> Result<Option<Recorder>, String> {
    let config = Config::load(&store.root, work, std::env::var("AZCI_METRICS").ok().as_deref());
    if config.off {
        if places.is_some() {
            eprintln!("AzCI: metrics are off ([metrics] off = true, or AZCI_METRICS=off): --metrics-to is ignored");
        }
        return Ok(None);
    }
    #[cfg(not(feature = "metrics-db"))]
    if places.is_none() {
        eprintln!("AzCI: this build has no metrics database: the numbers stay on the nodes (`azci metrics CODE` shows them)");
        return Ok(None);
    }
    let run = metrics_flow::new_run_id()?;
    let sinks = metrics_flow::open_places(places.unwrap_or("here"), &run)?;
    Ok(Some(Recorder::new(&run, sinks, hidden, config.pull_s)))
}

/// After the steps: the table of the steps goes into the places, and a line says where to look.
pub fn finish(recorder: &Recorder) {
    if let Some(report) = recorder.finish() {
        let stuck = report.stretches.len();
        say(&format!(
            "run {}: {} steps, {} samples; {stuck} stretches where a node did next to nothing: azci report {}",
            recorder.run,
            report.steps.len(),
            report.samples,
            recorder.run
        ));
        // what the nodes sent, against the 2 KB a second each may send
        let seconds = (report.last_ms.saturating_sub(report.first_ms) / 1000).max(1);
        let sent: Vec<String> = recorder
            .pulled()
            .into_iter()
            .map(|(node, bytes)| format!("{node} {bytes} bytes ({} bytes/s)", bytes / seconds))
            .collect();
        if !sent.is_empty() {
            say(&format!("numbers pulled: {}", sent.join(", ")));
        }
        if recorder.dropped() > 0 {
            say(&format!("{} records were dropped because they looked like a secret", recorder.dropped()));
        }
    }
}

/// The file of the run to report on: a name in the folder of the runs, a file, or the newest run.
pub(crate) fn locate(run: Option<&str>, root: Option<PathBuf>) -> Result<PathBuf, String> {
    let root = match root {
        Some(root) => root,
        None => metrics_flow::runs_root()?,
    };
    if let Some(run) = run {
        let as_file = PathBuf::from(run);
        if as_file.is_file() {
            return Ok(as_file);
        }
        if !metrics_flow::valid_run_id(run) {
            return Err(format!("{run:?} is no run name"));
        }
        let file = root.join(run).join("metrics.sqlite");
        return if file.is_file() { Ok(file) } else { Err(format!("there is no run {run:?} in {}", root.display())) };
    }
    let mut runs: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("metrics.sqlite"))
        .filter_map(|file| Some((fs::metadata(&file).ok()?.modified().ok()?, file)))
        .collect();
    runs.sort();
    runs.pop().map(|(_, file)| file).ok_or_else(|| format!("there is no run in {}: start one with `azci split`", root.display()))
}

#[cfg(feature = "metrics-db")]
pub(crate) fn load(file: &std::path::Path) -> Result<metrics_report::RunData, String> {
    use crate::metrics_flow::Sink;
    let mut db = crate::metrics_db::Db::open_existing(file)?;
    db.load()
}

#[cfg(not(feature = "metrics-db"))]
pub(crate) fn load(file: &std::path::Path) -> Result<metrics_report::RunData, String> {
    Err(format!("{}: this AzCI was built without the metrics database (feature metrics-db)", file.display()))
}

/// What `azci report` says of a run that has no step with numbers.
pub(crate) fn without_numbers(data: &metrics_report::RunData) -> String {
    match data.events.iter().filter(|row| row.event.kind == metrics::Kind::Workaround).count() {
        0 => format!("run {}: no numbers were recorded", data.run),
        records => format!("run {}: no numbers were recorded, only {records} workaround records: azci explain {}", data.run, data.run),
    }
}

/// `azci report [<run>] [--json] [--html [file.html]] [--runs <folder>]`
pub fn report(args: &[String]) -> Result<u8, String> {
    let (mut run, mut json, mut html, mut root): (Option<String>, bool, Option<Option<PathBuf>>, Option<PathBuf>) = (None, false, None, None);
    let mut rest = args.iter().peekable();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--html" => html = Some(rest.next_if(|next| next.ends_with(".html")).map(PathBuf::from)),
            "--runs" => root = Some(PathBuf::from(rest.next().ok_or(REPORT_USAGE)?)),
            "--against" => return Err("--against (two runs side by side) is not built yet".to_string()),
            flag if flag.starts_with("--") => return Err(REPORT_USAGE.to_string()),
            name if run.is_none() => run = Some(name.to_string()),
            _ => return Err(REPORT_USAGE.to_string()),
        }
    }
    let file = locate(run.as_deref(), root)?;
    let mut data = load(&file)?;
    if data.run.is_empty() {
        data.run = file.parent().and_then(|p| p.file_name()).map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    }
    let report = metrics_report::build(&data);
    if let Some(target) = html {
        let target = target.unwrap_or_else(|| file.with_file_name("report.html"));
        fs::write(&target, metrics_report::html(&report, &data)).map_err(|e| format!("{}: {e}", target.display()))?;
        say(&format!("{}", target.display()));
    }
    if json {
        say(&serde_json::to_string_pretty(&metrics_report::json(&report)).map_err(|e| e.to_string())?);
    } else if report.steps.is_empty() {
        say(&without_numbers(&data));
    } else {
        print!("{}", metrics_report::text(&report));
    }
    Ok(0)
}
