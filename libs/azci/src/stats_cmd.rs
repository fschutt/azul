//! `azci stats`: what the jobs cost in time and memory, which got slower, and the time of each repository by the week. The numbers are the sums
//! of [`crate::stats`]; what is made of them is `azlin_metrics::tally::jobs`.

use azlin_metrics::tally::{
    cell::hour_of,
    jobs::{date_text, Jobs, Slower, Sum, Which},
};

use crate::{clock, job::Store, say, stats};

const USAGE: &str = "usage: azci stats [--days N] [--repo REPOSITORY] [--job TEXT] [--machine NAME] [--by job|repo|machine|week] [--json | --csv]";
/// Five years.
const MOST_DAYS: u32 = 1826;
/// The rows of the table: `--csv` has all.
const SHOWN: usize = 30;

/// What the rows of the table are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum By {
    #[default]
    Job,
    Repository,
    Machine,
    Week,
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    days: u32,
    which: Which,
    by: By,
    json: bool,
    csv: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options { days: 30, which: Which::default(), by: By::default(), json: false, csv: false };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().ok_or(USAGE);
        match arg.as_str() {
            "--days" => options.days = value()?.parse().ok().filter(|days| (1..=MOST_DAYS).contains(days)).ok_or_else(|| format!("--days is from 1 to {MOST_DAYS}"))?,
            "--repo" => options.which.repository = Some(value()?),
            "--job" => options.which.job = Some(value()?),
            "--machine" => options.which.machine = Some(value()?),
            "--by" => {
                options.by = match value()?.as_str() {
                    "job" => By::Job,
                    "repo" => By::Repository,
                    "machine" => By::Machine,
                    "week" => By::Week,
                    other => return Err(format!("--by {other}: job, repo, machine or week")),
                }
            }
            "--json" => options.json = true,
            "--csv" => options.csv = true,
            _ => return Err(USAGE.to_string()),
        }
    }
    if options.json && options.csv {
        return Err("give --json or --csv, not both".to_string());
    }
    Ok(options)
}

/// The jobs of the last `days` days, as this machine knows them.
///
/// # Errors
///
/// The folder of the sums cannot be read.
pub fn jobs(store: &Store, which: &Which, days: u32, now_s: u64) -> Result<Jobs, String> {
    let now = hour_of(now_s);
    let book = stats::read(&stats::folder(store), Jobs::reach(days, now))?;
    Ok(Jobs::of(&book, which, days, now))
}

/// `4.2 s`, `3 min 05 s`, `12 h 40 min`.
fn time(ms: u64) -> String {
    let seconds = ms / 1_000;
    match seconds {
        0..=59 => format!("{seconds}.{} s", ms % 1_000 / 100),
        60..=3_599 => format!("{} min {:02} s", seconds / 60, seconds % 60),
        _ => format!("{} h {:02} min", seconds / 3_600, seconds % 3_600 / 60),
    }
}

/// The rows as columns: the first one to the left, the numbers to the right.
fn columns(rows: &[Vec<String>]) -> Vec<String> {
    let width = |at: usize| rows.iter().filter_map(|row| row.get(at)).map(|cell| cell.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..rows.first().map_or(0, Vec::len)).map(width).collect();
    let line = |row: &Vec<String>| row.iter().zip(&widths).enumerate().map(|(at, (cell, width))| if at == 0 { format!("  {cell:<width$}") } else { format!("  {cell:>width$}") }).collect::<String>();
    rows.iter().map(line).collect()
}

fn maybe(value: Option<u64>, text: impl Fn(u64) -> String) -> String {
    value.map_or_else(|| "-".to_string(), text)
}

fn cells(sum: &Sum) -> Vec<String> {
    vec![
        sum.runs.to_string(),
        sum.failed.to_string(),
        sum.unfinished().to_string(),
        time(sum.run_ms),
        maybe(sum.mean_ms(), time),
        maybe(sum.most_ms, time),
        maybe(sum.wait_ms, time),
        maybe(sum.cpu_ms, time),
        maybe(sum.peak_bytes, |bytes| format!("{} MiB", bytes >> 20)),
        if sum.cache_asks == 0 { "-".to_string() } else { format!("{}/{}", sum.cache_hits, sum.cache_asks) },
    ]
}

fn slower_line(one: &Slower) -> String {
    let more = one.now_ms.saturating_sub(one.before_ms);
    let part = more.saturating_mul(100) / one.before_ms.max(1);
    format!("  {} on {}: {} -> {} (+{part} %, chance makes {}), {} runs after {}", one.name.subject(), one.machine, time(one.before_ms), time(one.now_ms), time(one.noise_ms), one.now_runs, one.before_runs)
}

fn text(found: &Jobs, by: By) -> String {
    let mut out = vec![format!("jobs from {} to {} (UTC): {} runs, {}", date_text(found.from), date_text(found.to.saturating_sub(24)), found.all.runs, time(found.all.run_ms))];
    if found.all.runs == 0 {
        return out.remove(0);
    }
    let (title, rows): (&str, Vec<(String, Sum)>) = match by {
        By::Job => ("JOB", found.jobs.iter().map(|(name, sum)| (name.subject(), *sum)).collect()),
        By::Repository => ("REPOSITORY", found.repositories.clone()),
        By::Machine => ("MACHINE", found.machines.clone()),
        By::Week => ("WEEK", found.weeks.iter().map(|(week, repository, sum)| (format!("{} {repository}", date_text(*week)), *sum)).collect()),
    };
    let mut table = vec![vec![title.to_string(), "RUNS".to_string(), "FAILED".to_string(), "NOT ENDED".to_string(), "TIME".to_string(), "MEAN".to_string(), "95 %".to_string(), "WAIT 95 %".to_string(), "CPU".to_string(), "MEMORY".to_string(), "CACHE".to_string()]];
    let all = rows.len();
    table.extend(rows.into_iter().take(SHOWN).map(|(name, sum)| std::iter::once(name).chain(cells(&sum)).collect()));
    out.extend(columns(&table));
    if all > SHOWN {
        out.push(format!("  and {} more", all - SHOWN));
    }
    if !found.slower.is_empty() {
        out.push("slower in the last 7 days than in the 28 before:".to_string());
        out.extend(found.slower.iter().take(SHOWN).map(slower_line));
    }
    out.join("\n")
}

/// Runs `azci stats`.
///
/// # Errors
///
/// A flag that is none, a folder that cannot be read.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let options = parse(args)?;
    let found = jobs(store, &options.which, options.days, clock::now_s())?;
    if options.json {
        crate::say_json(&found.to_json());
    } else if options.csv {
        // `say` ends the lines itself.
        say(found.csv().replace("\r\n", "\n").trim_end());
    } else {
        say(&text(&found, options.by));
    }
    Ok(0)
}

#[cfg(test)]
#[path = "stats_cmd_test.rs"]
mod tests;
