//! `azci bench`: one JSON result file for each run, and the arithmetic of what a run costs.
//!
//! `bench machine` says what the machine is. `bench time` runs a command several times and keeps the median, the
//! least and the most. `bench cost` takes results of the suite `e2e` and a file of prices and does only
//! arithmetic. The prices are data (`analysis/prices.json`), each with its source and the date it was read.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

use serde_json::{json, Map, Value};

use crate::{job::Engine, metrics_flow, runtime, say};

const USAGE: &str = "usage: azci bench machine [--engine E] | azci bench time [--runs N] [--name NAME] [--suite S] [--engine E] \
                     [--out FILE] -- <command> [args...] | azci bench cost [--prices FILE] [--plan NAME] [--hours H] [--json] \
                     [--out FILE] [<result.json>...]";

/// The format of the result files. A reader refuses a number it does not know.
pub const FORMAT: u64 = 1;
/// More runs than this are capped.
pub const MOST_RUNS: usize = 100;
/// Runs when `--runs` is not given.
pub const DEFAULT_RUNS: usize = 5;
/// A result file or a price file larger than this is not read.
const LARGEST_FILE: u64 = 4 << 20;
/// More result files than this in one call are left out.
const MOST_FILES: usize = 200;
/// More jobs than this in one result file are left out.
const MOST_JOBS: usize = 20_000;

/// The prices that come with AzCI, for a call without `--prices`.
static BUILT_IN_PRICES: &str = include_str!("../analysis/prices.json");

// ---------------------------------------------------------------------------------------------------------------
// the machine

/// The model of the processor from the text of `/proc/cpuinfo`.
pub fn cpu_model(cpuinfo: &str) -> Option<String> {
    cpuinfo
        .lines()
        .find_map(|l| {
            let (key, value) = l.split_once(':')?;
            matches!(key.trim(), "model name" | "Model Name" | "Hardware" | "cpu model").then(|| value.trim().to_string())
        })
        .filter(|m| !m.is_empty())
}

/// The cores (not threads) from the text of `/proc/cpuinfo`: one for each pair of `physical id` and `core id`.
pub fn physical_cores(cpuinfo: &str) -> Option<usize> {
    let mut pairs = std::collections::BTreeSet::new();
    let (mut package, mut core) = (None::<String>, None::<String>);
    for line in cpuinfo.lines().chain(std::iter::once("")) {
        if line.trim().is_empty() {
            if let (Some(p), Some(c)) = (package.take(), core.take()) {
                pairs.insert((p, c));
            }
            package = None;
            core = None;
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            match key.trim() {
                "physical id" => package = Some(value.trim().to_string()),
                "core id" => core = Some(value.trim().to_string()),
                _ => {}
            }
        }
    }
    (!pairs.is_empty()).then_some(pairs.len())
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// What this machine is: processor, cores, memory, kernel, and the Wasmer that would run the steps.
pub fn machine(store: &crate::job::Store, engine: &str) -> Value {
    let cpuinfo = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = cpu_model(&cpuinfo)
        .or_else(|| command_output("sysctl", &["-n", "machdep.cpu.brand_string"]))
        .unwrap_or_else(|| "unknown".to_string());
    let logical = std::thread::available_parallelism().map_or(1, usize::from);
    let physical = physical_cores(&cpuinfo)
        .or_else(|| command_output("sysctl", &["-n", "hw.physicalcpu"]).and_then(|n| n.parse().ok()))
        .unwrap_or(logical);
    let kernel = command_output("uname", &["-sr"]).unwrap_or_else(|| "unknown".to_string());
    json!({
        "cpu_model": model,
        "cores_logical": logical,
        "cores_physical": physical,
        "ram_mb": crate::plan::memory_mb(),
        "kernel": kernel,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "wasmer": runtime::build_id(store),
        "engine": engine,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// numbers of several runs

/// The median, the least and the most of some numbers, and the numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub median: f64,
    pub min: f64,
    pub max: f64,
    pub values: Vec<f64>,
}

impl Stats {
    /// `None` for no numbers. A number that is not finite is left out.
    pub fn of(values: &[f64]) -> Option<Stats> {
        let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
        if sorted.is_empty() {
            return None;
        }
        sorted.sort_by(f64::total_cmp);
        let middle = sorted.len() / 2;
        let median = if sorted.len() % 2 == 1 { sorted[middle] } else { (sorted[middle - 1] + sorted[middle]) / 2.0 };
        Some(Stats { median, min: sorted[0], max: sorted[sorted.len() - 1], values: values.iter().copied().filter(|v| v.is_finite()).collect() })
    }

    pub fn to_json(&self, name: &str, unit: &str) -> Value {
        json!({
            "name": name,
            "unit": unit,
            "runs": self.values.len(),
            "median": self.median,
            "min": self.min,
            "max": self.max,
            "values": self.values,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the result file

/// The date and time of `ms` since 1970 as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso_time(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // days since 1970-01-01 to a date, after Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// The commit: `GITHUB_SHA`, else what git says here, else `unknown`.
fn commit() -> String {
    std::env::var("GITHUB_SHA")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| command_output("git", &["rev-parse", "HEAD"]))
        .unwrap_or_else(|| "unknown".to_string())
}

/// The id of the run: the GitHub run, else `AZCI_RUN`, else a new one.
fn run_id() -> Result<String, String> {
    match std::env::var("GITHUB_RUN_ID").ok().filter(|s| !s.is_empty()) {
        Some(id) => Ok(id),
        None => metrics_flow::new_run_id(),
    }
}

/// The result file of a run.
#[allow(clippy::too_many_arguments)]
pub fn result_file(suite: &str, name: &str, run: &str, commit: &str, at_ms: u64, machine: Value, results: Vec<Value>, notes: Vec<String>) -> Value {
    json!({
        "format": FORMAT,
        "suite": suite,
        "name": name,
        "run_id": run,
        "commit": commit,
        "at": iso_time(at_ms),
        "at_ms": at_ms,
        "machine": machine,
        "results": results,
        "notes": notes,
    })
}

fn engine_name(args: &[String]) -> Result<String, String> {
    match args.iter().position(|a| a == "--engine") {
        Some(at) => Ok(Engine::parse(args.get(at + 1).ok_or(USAGE)?)?.name().to_string()),
        None => Ok(Engine::default().name().to_string()),
    }
}

/// The number of runs, capped, and a note when it was.
pub fn capped_runs(runs: usize) -> Result<(usize, Option<String>), String> {
    match runs {
        0 => Err("--runs must be at least 1".to_string()),
        n if n > MOST_RUNS => Ok((MOST_RUNS, Some(format!("--runs {n} was capped at {MOST_RUNS}")))),
        n => Ok((n, None)),
    }
}

/// `bench time`: the command is run `runs` times, its output is thrown away, and a run that does not exit 0 is an error.
fn time(store: &crate::job::Store, args: &[String]) -> Result<u8, String> {
    let split = args.iter().position(|a| a == "--").ok_or(USAGE)?;
    let (flags, command) = (&args[..split], &args[split + 1..]);
    let (program, rest) = command.split_first().ok_or(USAGE)?;
    let (mut runs, mut name, mut suite, mut out) = (DEFAULT_RUNS, None::<String>, "time".to_string(), None::<PathBuf>);
    let mut flags_iter = flags.iter();
    while let Some(flag) = flags_iter.next() {
        let value = flags_iter.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--runs" => runs = value.parse().map_err(|_| USAGE)?,
            "--name" => name = Some(value.clone()),
            "--suite" => suite = value.clone(),
            "--out" => out = Some(PathBuf::from(value)),
            "--engine" => {}
            _ => return Err(USAGE.to_string()),
        }
    }
    let mut notes = Vec::new();
    let (capped, note) = capped_runs(runs)?;
    if let Some(note) = note {
        eprintln!("AzCI: bench: {note}");
        notes.push(note);
    }
    runs = capped;
    let name = name.unwrap_or_else(|| Path::new(program).file_name().map_or_else(|| "command".to_string(), |n| n.to_string_lossy().into_owned()));
    let mut seconds = Vec::new();
    for round in 1..=runs {
        let began = Instant::now();
        let status = Command::new(program)
            .args(rest)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("{program}: {e}"))?;
        let took = began.elapsed().as_secs_f64();
        if !status.success() {
            return Err(format!("run {round} of {runs} of {name} ended with {status}: no result was written"));
        }
        seconds.push(took);
    }
    let stats = Stats::of(&seconds).ok_or("no numbers")?;
    let run = run_id()?;
    let at_ms = crate::job::now_ms();
    let value = result_file(&suite, &name, &run, &commit(), at_ms, machine(store, &engine_name(flags)?), vec![stats.to_json("wall", "s")], notes);
    let file = out.unwrap_or_else(|| PathBuf::from(format!("bench-{suite}-{run}.json")));
    write_json(&file, &value)?;
    say(&format!(
        "{name}: median {:.3} s, least {:.3} s, most {:.3} s over {} runs: {}",
        stats.median,
        stats.min,
        stats.max,
        stats.values.len(),
        file.display()
    ));
    Ok(0)
}

fn write_json(file: &Path, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    if let Some(parent) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(file, text + "\n").map_err(|e| format!("{}: {e}", file.display()))
}

// ---------------------------------------------------------------------------------------------------------------
// prices and cost

/// How a server is billed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Billing {
    Hourly,
    Monthly,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    pub name: String,
    pub billing: Billing,
    pub currency: String,
    pub per_month: f64,
    /// Hourly servers only.
    pub per_hour: f64,
    /// Threads of a machine, or vCPUs of a virtual one: 0 when the price file does not say.
    pub threads: f64,
    pub source: String,
    pub date: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub name: String,
    pub server: String,
    pub servers: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BreakEven {
    pub monthly: String,
    pub hourly: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prices {
    pub hours_per_month: f64,
    pub github_currency: String,
    pub github_source: String,
    pub github_date: String,
    pub github_per_minute: BTreeMap<String, f64>,
    pub platform_default: BTreeMap<String, String>,
    pub servers: BTreeMap<String, Server>,
    pub plans: Vec<Plan>,
    pub break_even: Vec<BreakEven>,
}

fn number(object: &Map<String, Value>, key: &str) -> Option<f64> {
    object.get(key).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0)
}

fn text(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_string)
}

impl Prices {
    /// Reads a price file. A price without a source or a date is refused: a price nobody can check is no price.
    pub fn parse(text_of_file: &str) -> Result<Prices, String> {
        let root: Value = serde_json::from_str(text_of_file).map_err(|e| format!("the prices: {e}"))?;
        let root = root.as_object().ok_or("the prices: not an object")?;
        if root.get("format").and_then(Value::as_u64) != Some(FORMAT) {
            return Err(format!("the prices: format {:?} is not {FORMAT}", root.get("format")));
        }
        let hours_per_month = number(root, "hours_per_month").filter(|h| *h > 0.0).ok_or("the prices: hours_per_month")?;
        let github = root.get("github").and_then(Value::as_object).ok_or("the prices: no github section")?;
        let (github_currency, github_source, github_date) = (
            text(github, "currency").ok_or("the prices: github has no currency")?,
            text(github, "source").ok_or("the prices: github has no source")?,
            text(github, "date").ok_or("the prices: github has no date")?,
        );
        let mut github_per_minute = BTreeMap::new();
        for (name, price) in github.get("per_minute").and_then(Value::as_object).ok_or("the prices: github has no per_minute")? {
            github_per_minute.insert(name.clone(), price.as_f64().filter(|p| p.is_finite() && *p >= 0.0).ok_or_else(|| format!("the prices: github {name}"))?);
        }
        let platform_default = github
            .get("platform_default")
            .and_then(Value::as_object)
            .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
            .unwrap_or_default();
        let mut servers = BTreeMap::new();
        for (name, value) in root.get("servers").and_then(Value::as_object).ok_or("the prices: no servers")? {
            let object = value.as_object().ok_or_else(|| format!("the prices: server {name}"))?;
            let billing = match object.get("billing").and_then(Value::as_str) {
                Some("hourly") => Billing::Hourly,
                Some("monthly") => Billing::Monthly,
                _ => return Err(format!("the prices: server {name} is billed neither hourly nor monthly")),
            };
            let per_month = number(object, "per_month").ok_or_else(|| format!("the prices: server {name} has no per_month"))?;
            let per_hour = match billing {
                Billing::Hourly => number(object, "per_hour").ok_or_else(|| format!("the prices: server {name} has no per_hour"))?,
                Billing::Monthly => 0.0,
            };
            let server = Server {
                name: name.clone(),
                billing,
                currency: text(object, "currency").ok_or_else(|| format!("the prices: server {name} has no currency"))?,
                per_month,
                per_hour,
                threads: number(object, "threads").or_else(|| number(object, "vcpu")).unwrap_or(0.0),
                source: text(object, "source").ok_or_else(|| format!("the prices: server {name} has no source"))?,
                date: text(object, "date").ok_or_else(|| format!("the prices: server {name} has no date"))?,
            };
            servers.insert(name.clone(), server);
        }
        let mut plans = Vec::new();
        for value in root.get("plans").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
            let object = value.as_object().ok_or("the prices: a plan is not an object")?;
            let plan = Plan {
                name: text(object, "name").ok_or("the prices: a plan has no name")?,
                server: text(object, "server").ok_or("the prices: a plan has no server")?,
                servers: object.get("servers").and_then(Value::as_u64).filter(|n| (1..=10_000).contains(n)).ok_or("the prices: a plan has no servers")?,
            };
            if !servers.contains_key(&plan.server) {
                return Err(format!("the prices: plan {} names the server {}, which is not listed", plan.name, plan.server));
            }
            plans.push(plan);
        }
        let mut break_even = Vec::new();
        for value in root.get("break_even").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
            let object = value.as_object().ok_or("the prices: a break_even is not an object")?;
            let pair = BreakEven {
                monthly: text(object, "monthly").ok_or("the prices: break_even has no monthly")?,
                hourly: text(object, "hourly").ok_or("the prices: break_even has no hourly")?,
            };
            for (name, billing) in [(&pair.monthly, Billing::Monthly), (&pair.hourly, Billing::Hourly)] {
                if servers.get(name).map(|s| s.billing) != Some(billing) {
                    return Err(format!("the prices: break_even {} against {}: {name} is not {billing:?}", pair.monthly, pair.hourly));
                }
            }
            break_even.push(pair);
        }
        Ok(Prices { hours_per_month, github_currency, github_source, github_date, github_per_minute, platform_default, servers, plans, break_even })
    }

    /// The price of one hour of a server that is paid by the month: the month divided by the hours of a month.
    pub fn per_hour_of(&self, server: &Server) -> f64 {
        match server.billing {
            Billing::Hourly => server.per_hour,
            Billing::Monthly => server.per_month / self.hours_per_month,
        }
    }
}

/// The utilisation at which a monthly server costs what hourly servers of the same number of threads cost: the price
/// of an hour of the monthly server divided by the price of an hour of as many hourly machines as it has threads.
/// Below it hourly servers are cheaper, above it the monthly one. `None` when a thread count is missing.
pub fn break_even(prices: &Prices, pair: &BreakEven) -> Option<(f64, f64, f64)> {
    let monthly = prices.servers.get(&pair.monthly)?;
    let hourly = prices.servers.get(&pair.hourly)?;
    if monthly.threads <= 0.0 || hourly.threads <= 0.0 || hourly.per_hour <= 0.0 {
        return None;
    }
    let monthly_per_hour = prices.per_hour_of(monthly);
    let equal = hourly.per_hour * monthly.threads / hourly.threads;
    Some((monthly_per_hour, equal, monthly_per_hour / equal))
}

/// What a run did, from a result of the suite `e2e`.
#[derive(Debug, Clone, PartialEq)]
pub struct E2e {
    pub file: String,
    pub name: String,
    pub wall_seconds: f64,
    pub jobs: Vec<E2eJob>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct E2eJob {
    pub name: String,
    pub platform: String,
    /// The GitHub price entry of the runner, when the result names one.
    pub runner: Option<String>,
    pub seconds: f64,
}

impl E2e {
    pub fn parse(file: &str, text_of_file: &str) -> Result<E2e, String> {
        let root: Value = serde_json::from_str(text_of_file).map_err(|e| format!("{file}: {e}"))?;
        if root.get("format").and_then(Value::as_u64).is_some_and(|f| f != FORMAT) {
            return Err(format!("{file}: format {} is not {FORMAT}", root["format"]));
        }
        let wall_seconds = root.get("wall_seconds").and_then(Value::as_f64).filter(|s| s.is_finite() && *s >= 0.0);
        let mut jobs = Vec::new();
        let list = root.get("jobs").and_then(Value::as_array).ok_or_else(|| format!("{file}: there is no list of jobs"))?;
        if list.len() > MOST_JOBS {
            eprintln!("AzCI: bench: {file}: only the first {MOST_JOBS} jobs are read");
        }
        for job in list.iter().take(MOST_JOBS) {
            let seconds = job.get("seconds").and_then(Value::as_f64).filter(|s| s.is_finite() && *s >= 0.0);
            let (Some(name), Some(seconds)) = (job.get("name").and_then(Value::as_str), seconds) else {
                return Err(format!("{file}: a job has no name or no seconds"));
            };
            jobs.push(E2eJob {
                name: name.to_string(),
                platform: job.get("platform").and_then(Value::as_str).unwrap_or("linux").to_string(),
                runner: job.get("runner").and_then(Value::as_str).map(str::to_string),
                seconds,
            });
        }
        let longest = jobs.iter().map(|j| j.seconds).fold(0.0, f64::max);
        Ok(E2e {
            file: file.to_string(),
            name: root.get("name").and_then(Value::as_str).unwrap_or("e2e").to_string(),
            wall_seconds: wall_seconds.unwrap_or(longest),
            jobs,
        })
    }

    /// The minutes of all jobs, each rounded up to a whole minute as GitHub bills.
    #[cfg(test)]
    pub fn billed_minutes(&self) -> u64 {
        self.jobs.iter().map(|j| (j.seconds / 60.0).ceil() as u64).sum()
    }

    /// The minutes of all jobs as they ran.
    pub fn job_minutes(&self) -> f64 {
        self.jobs.iter().map(|j| j.seconds).sum::<f64>() / 60.0
    }
}

/// One line of the bill at the list price of GitHub: a platform, its jobs, its billed minutes and what they cost.
#[derive(Debug, Clone, PartialEq)]
pub struct ListLine {
    pub runner: String,
    pub jobs: usize,
    pub billed_minutes: u64,
    pub price_per_minute: f64,
    pub cost: f64,
}

/// What the jobs would cost at the list price of GitHub (no free minutes): each job rounded up to a whole minute.
/// A job whose runner has no price is returned in the second part, not guessed.
pub fn github_list(prices: &Prices, run: &E2e) -> (Vec<ListLine>, Vec<String>) {
    let mut by_runner: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    let mut unpriced = Vec::new();
    for job in &run.jobs {
        let runner = job.runner.clone().or_else(|| prices.platform_default.get(&job.platform).cloned());
        match runner.filter(|r| prices.github_per_minute.contains_key(r)) {
            Some(runner) => {
                let entry = by_runner.entry(runner).or_default();
                entry.0 += 1;
                entry.1 += (job.seconds / 60.0).ceil() as u64;
            }
            None => unpriced.push(format!("{} ({})", job.name, job.platform)),
        }
    }
    let lines = by_runner
        .into_iter()
        .map(|(runner, (jobs, billed))| {
            let price = prices.github_per_minute[&runner];
            ListLine { runner, jobs, billed_minutes: billed, price_per_minute: price, cost: billed as f64 * price }
        })
        .collect();
    (lines, unpriced)
}

/// What a plan costs for `hours` of wall time: servers x hours billed x price per hour. An hourly server is billed
/// for whole hours; a monthly one for the share of the month that the run takes (its setup is not counted).
pub fn plan_cost(prices: &Prices, plan: &Plan, hours: f64) -> Option<(f64, f64, String)> {
    let server = prices.servers.get(&plan.server)?;
    let billed_hours = match server.billing {
        Billing::Hourly => hours.max(0.0).ceil().max(1.0),
        Billing::Monthly => hours.max(0.0),
    };
    let cost = plan.servers as f64 * billed_hours * prices.per_hour_of(server);
    Some((cost, billed_hours, server.currency.clone()))
}

fn read_limited(file: &str) -> Result<String, String> {
    let meta = fs::metadata(file).map_err(|e| format!("{file}: {e}"))?;
    if meta.len() > LARGEST_FILE {
        return Err(format!("{file}: {} bytes is more than the {LARGEST_FILE} that are read", meta.len()));
    }
    fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))
}

/// The text of the cost of one run and of the plans, and the same as JSON.
pub fn cost_report(prices: &Prices, runs: &[E2e], plan_name: Option<&str>, hours: Option<f64>) -> Result<(String, Value), String> {
    let plans: Vec<&Plan> = prices.plans.iter().filter(|p| plan_name.is_none_or(|n| p.name == n)).collect();
    if plans.is_empty() && plan_name.is_some() {
        return Err(format!("there is no plan {:?} in the prices: {}", plan_name.unwrap_or(""), prices.plans.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")));
    }
    let mut out = String::new();
    let mut json_runs = Vec::new();
    for run in runs {
        let job_minutes = run.job_minutes();
        out += &format!("{}: {} jobs, {:.1} job-minutes, wall {:.1} min\n", run.name, run.jobs.len(), job_minutes, run.wall_seconds / 60.0);
        let (lines, unpriced) = github_list(prices, run);
        let mut list_total = 0.0;
        let mut json_lines = Vec::new();
        out += &format!("  GitHub list price ({}, each job up to a whole minute; public repositories pay nothing for standard runners):\n", prices.github_currency);
        for line in &lines {
            out += &format!("    {:<16} {:>4} jobs {:>6} billed min x {:.4} = {:>8.2}\n", line.runner, line.jobs, line.billed_minutes, line.price_per_minute, line.cost);
            list_total += line.cost;
            json_lines.push(json!({"runner": line.runner, "jobs": line.jobs, "billed_minutes": line.billed_minutes, "per_minute": line.price_per_minute, "cost": line.cost}));
        }
        out += &format!("    total {:.2} {}\n", list_total, prices.github_currency);
        for job in &unpriced {
            out += &format!("    no price for the runner of {job}: left out\n");
        }
        let per_thousand = |cost: f64| if job_minutes > 0.0 { cost / (job_minutes / 1000.0) } else { 0.0 };
        out += &format!("    per 1000 job-minutes {:.2} {}\n", per_thousand(list_total), prices.github_currency);
        let wall_hours = hours.unwrap_or(run.wall_seconds / 3600.0);
        let mut json_plans = Vec::new();
        out += &format!("  Servers for {wall_hours:.2} h of wall time (hourly servers are billed in whole hours):\n");
        for plan in &plans {
            let Some((cost, billed, currency)) = plan_cost(prices, plan, wall_hours) else { continue };
            out += &format!(
                "    {:<12} {} x {} x {:.2} h = {:>8.2} {currency}; per 1000 job-minutes {:.2} {currency}\n",
                plan.name,
                plan.servers,
                plan.server,
                billed,
                cost,
                per_thousand(cost)
            );
            json_plans.push(json!({"plan": plan.name, "server": plan.server, "servers": plan.servers, "hours_billed": billed, "currency": currency, "cost": cost, "per_1000_job_minutes": per_thousand(cost)}));
        }
        json_runs.push(json!({
            "file": run.file,
            "name": run.name,
            "jobs": run.jobs.len(),
            "job_minutes": job_minutes,
            "wall_seconds": run.wall_seconds,
            "github_list": {"currency": prices.github_currency, "lines": json_lines, "total": list_total, "per_1000_job_minutes": per_thousand(list_total), "unpriced": unpriced},
            "plans": json_plans,
        }));
    }
    out += "Monthly server against hourly servers of as many threads (the utilisation above which the monthly server costs less):\n";
    let mut json_break = Vec::new();
    for pair in &prices.break_even {
        match break_even(prices, pair) {
            Some((monthly_hour, equal, share)) => {
                let currency = prices.servers.get(&pair.monthly).map_or("", |s| s.currency.as_str());
                out += &format!(
                    "    {} {:.4}/h against {} with as many threads {:.4}/h: {:.1} percent ({currency})\n",
                    pair.monthly,
                    monthly_hour,
                    pair.hourly,
                    equal,
                    share * 100.0
                );
                json_break.push(json!({"monthly": pair.monthly, "hourly": pair.hourly, "monthly_per_hour": monthly_hour, "hourly_equal_threads_per_hour": equal, "utilisation": share, "currency": currency}));
            }
            None => out += &format!("    {} against {}: a thread count is missing in the prices\n", pair.monthly, pair.hourly),
        }
    }
    let sources: Vec<Value> = prices
        .servers
        .values()
        .map(|s| json!({"server": s.name, "source": s.source, "date": s.date}))
        .chain(std::iter::once(json!({"server": "github", "source": prices.github_source, "date": prices.github_date})))
        .collect();
    let value = json!({"format": FORMAT, "suite": "cost", "runs": json_runs, "break_even": json_break, "hours_per_month": prices.hours_per_month, "sources": sources});
    Ok((out, value))
}

fn cost(args: &[String]) -> Result<u8, String> {
    let (mut prices_file, mut plan, mut hours, mut as_json, mut out) = (None::<String>, None::<String>, None::<f64>, false, None::<PathBuf>);
    let mut files = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--prices" => prices_file = Some(rest.next().ok_or(USAGE)?.clone()),
            "--plan" => plan = Some(rest.next().ok_or(USAGE)?.clone()),
            "--hours" => hours = Some(rest.next().and_then(|h| h.parse::<f64>().ok()).filter(|h| h.is_finite() && *h > 0.0 && *h <= 24.0 * 31.0).ok_or("--hours: a number of hours up to 744")?),
            "--json" => as_json = true,
            "--out" => out = Some(PathBuf::from(rest.next().ok_or(USAGE)?)),
            flag if flag.starts_with("--") => return Err(USAGE.to_string()),
            file => files.push(file.to_string()),
        }
    }
    if files.len() > MOST_FILES {
        eprintln!("AzCI: bench: only the first {MOST_FILES} result files are read");
        files.truncate(MOST_FILES);
    }
    let prices = match &prices_file {
        Some(file) => Prices::parse(&read_limited(file)?)?,
        None => Prices::parse(BUILT_IN_PRICES)?,
    };
    let mut runs = Vec::new();
    for file in &files {
        runs.push(E2e::parse(file, &read_limited(file)?)?);
    }
    let (text, value) = cost_report(&prices, &runs, plan.as_deref(), hours)?;
    if let Some(file) = &out {
        write_json(file, &value)?;
    }
    if as_json {
        say(&serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?);
    } else {
        print!("{text}");
    }
    Ok(0)
}

/// `azci bench ...`
pub fn command(store: &crate::job::Store, args: &[String]) -> Result<u8, String> {
    let Some((name, rest)) = args.split_first() else {
        return Err(USAGE.to_string());
    };
    match name.as_str() {
        "machine" => {
            let value = machine(store, &engine_name(rest)?);
            say(&serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?);
            Ok(0)
        }
        "time" => time(store, rest),
        "cost" => cost(rest),
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "bench_test.rs"]
mod tests;
