//! The jobs of build machines: which ones cost most, what each repository took in each week, and what got slower.
//!
//! A cell is one day of one job on one machine; its subject is `REPOSITORY FILE JOB` ([`Name`]). The day of a run is the one it began on.
//! [`count::RUNS`] is counted when a run begins and the result when it ends, so a run that was killed, or whose machine went away, is the
//! difference ([`Sum::unfinished`]) without anybody having to notice it.
//!
//! **What got slower.** The runs of the last week are compared with those of the four weeks before, for each job on each machine by itself: a
//! job that moved to a slower machine did not get slower. Only runs that passed count, because one that fails ends early. From the count, the
//! sum and the sum of the squares of the times come the mean and how far single runs are from it. The difference is told when it is more
//! than three times what chance would make of it and more than a tenth ([`slower`]).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{
    book::Book,
    cell::{day_of, Cell, ServerId, Span},
    count::{self, times},
    fold::Total,
    shelf::date_of,
};

/// The most rows of each list.
pub const ROWS: usize = 500;
/// The days that are compared with the ones before them, and how many of those.
pub const NEW_DAYS: u32 = 7;
pub const OLD_DAYS: u32 = 28;
/// The least runs on each side of a comparison, and on both together: three runs alone look steady by chance.
pub const FEWEST_RUNS: u64 = 3;
pub const FEWEST_TOGETHER: u64 = 9;
/// How often more than chance, and what part of the time before, a difference has to be.
const TIMES_CHANCE: f64 = 3.0;
const LEAST_PART: f64 = 0.1;

/// What a job is called.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub repository: String,
    pub file: String,
    pub job: String,
}

impl Name {
    /// The subject of the cells of the job. The first two parts have no spaces in it.
    #[must_use]
    pub fn subject(&self) -> String {
        let tight = |text: &str| -> String {
            let text: String = text.chars().filter(|c| !c.is_control()).map(|c| if c == ' ' { '_' } else { c }).take(100).collect();
            if text.is_empty() { "-".to_string() } else { text }
        };
        let job: String = self.job.chars().filter(|c| !c.is_control()).collect();
        let mut out = format!("{} {} {job}", tight(&self.repository), tight(&self.file));
        while out.len() > super::book::SUBJECT_BYTES {
            out.pop();
        }
        out
    }

    #[must_use]
    pub fn of(subject: &str) -> Name {
        let mut parts = subject.splitn(3, ' ').map(str::to_string);
        let mut next = || parts.next().unwrap_or_default();
        Name { repository: next(), file: next(), job: next() }
    }
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Passed,
    Failed,
}

/// What is known of a run when it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    pub end: End,
    pub run_ms: u64,
    /// The time from being ready to start until it did; `None` when nobody knows.
    pub wait_ms: Option<u64>,
    pub cpu_ms: Option<u64>,
    /// The memory of its largest process, in bytes.
    pub peak_bytes: Option<u64>,
    pub cache_hits: u64,
    pub cache_asks: u64,
}

/// Counts the start of a run.
pub fn begin(cell: &mut Cell) {
    cell.count(count::RUNS, 1);
}

/// Counts its end.
pub fn end(cell: &mut Cell, ended: &Ended) {
    cell.count(
        match ended.end {
            End::Passed => count::PASSED,
            End::Failed => count::FAILED,
        },
        1,
    );
    cell.count(count::RUN_MS, ended.run_ms);
    cell.hists.entry(times::RUN).or_default().count(ended.run_ms.saturating_mul(1_000));
    if ended.end == End::Passed {
        // Tenths of a second, so that the squares of many long jobs fit. The sum is of the same rounded numbers as the squares: only then does
        // the difference of the two say how far the runs are apart.
        let tenths = ended.run_ms.saturating_add(50) / 100;
        cell.count(count::PASSED_TENTHS, tenths);
        cell.count(count::PASSED_SQUARES, tenths.saturating_mul(tenths));
    }
    if let Some(wait) = ended.wait_ms {
        cell.count(count::WAIT_MS, wait);
        cell.hists.entry(times::WAIT).or_default().count(wait.saturating_mul(1_000));
    }
    if let Some(cpu) = ended.cpu_ms {
        cell.count(count::CPU_MS, cpu);
        cell.count(count::CPU_KNOWN, 1);
    }
    if let Some(peak) = ended.peak_bytes {
        cell.count(count::PEAK_MEMORY, peak);
    }
    cell.count(count::CACHE_HITS, ended.cache_hits);
    cell.count(count::CACHE_ASKS, ended.cache_asks);
}

/// The numbers of any runs together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub runs: u64,
    pub passed: u64,
    pub failed: u64,
    pub run_ms: u64,
    /// The median and the 95 % of the run times, in milliseconds, right to within 41 %; the mean of `run_ms` is exact.
    pub half_ms: Option<u64>,
    pub most_ms: Option<u64>,
    /// The 95 % of the times the runs waited.
    pub wait_ms: Option<u64>,
    pub cpu_ms: Option<u64>,
    pub peak_bytes: Option<u64>,
    pub cache_hits: u64,
    pub cache_asks: u64,
}

impl Sum {
    fn of(total: &Total) -> Sum {
        let time = |id: u8, percent: u64| total.time(id, percent).map(|micros| micros / 1_000);
        let known = |id: count::Id| total.counts.get(&id).copied();
        Sum {
            runs: total.get(count::RUNS),
            passed: total.get(count::PASSED),
            failed: total.get(count::FAILED),
            run_ms: total.get(count::RUN_MS),
            half_ms: time(times::RUN, 50),
            most_ms: time(times::RUN, 95),
            wait_ms: time(times::WAIT, 95),
            cpu_ms: known(count::CPU_MS),
            peak_bytes: known(count::PEAK_MEMORY),
            cache_hits: total.get(count::CACHE_HITS),
            cache_asks: total.get(count::CACHE_ASKS),
        }
    }

    /// The runs that began and never said how they ended: stopped, lost with their machine, or running now.
    #[must_use]
    pub fn unfinished(&self) -> u64 {
        self.runs.saturating_sub(self.passed.saturating_add(self.failed))
    }

    /// The mean time of the runs that ended.
    #[must_use]
    pub fn mean_ms(&self) -> Option<u64> {
        self.run_ms.checked_div(self.passed.saturating_add(self.failed))
    }

    fn to_json(self) -> Value {
        json!([self.runs, self.passed, self.failed, self.run_ms, self.half_ms, self.most_ms, self.wait_ms, self.cpu_ms, self.peak_bytes, self.cache_hits, self.cache_asks])
    }

    fn of_json(value: &Value) -> Option<Sum> {
        let number = |at: usize| value.get(at).and_then(Value::as_u64);
        let maybe = |at: usize| match value.get(at)? {
            Value::Null => Some(None),
            other => other.as_u64().map(Some),
        };
        Some(Sum {
            runs: number(0)?,
            passed: number(1)?,
            failed: number(2)?,
            run_ms: number(3)?,
            half_ms: maybe(4)?,
            most_ms: maybe(5)?,
            wait_ms: maybe(6)?,
            cpu_ms: maybe(7)?,
            peak_bytes: maybe(8)?,
            cache_hits: number(9)?,
            cache_asks: number(10)?,
        })
    }
}

/// A job that got slower on a machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Slower {
    pub name: Name,
    pub machine: String,
    /// The mean times of the runs that passed, before and now, and how many there were.
    pub before_ms: u64,
    pub now_ms: u64,
    pub before_runs: u64,
    pub now_runs: u64,
    /// What chance alone makes of the difference of two such means, in one of a hundred comparisons at most.
    pub noise_ms: u64,
}

/// Which jobs a question is about; every field that is given has to fit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Which {
    pub repository: Option<String>,
    /// A part of the name of the job.
    pub job: Option<String>,
    pub machine: Option<String>,
}

/// The jobs of some days.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Jobs {
    /// The first hour, and the one after the last.
    pub from: u32,
    pub to: u32,
    pub all: Sum,
    /// Each day; `None` for one without a run.
    pub days: Vec<Option<Sum>>,
    /// The jobs, repositories and machines, the one that ran longest first.
    pub jobs: Vec<(Name, Sum)>,
    pub repositories: Vec<(String, Sum)>,
    pub machines: Vec<(String, Sum)>,
    /// For each Monday (as an hour) and repository; the first and the last week may be in part.
    pub weeks: Vec<(u32, String, Sum)>,
    pub slower: Vec<Slower>,
}

/// The first hour of the Monday of a week. 1 January 1970 was a Thursday.
fn monday_of(hour: u32) -> u32 {
    let day = hour / 24;
    day.saturating_sub((day + 3) % 7) * 24
}

fn mean_and_spread(total: &Total) -> Option<(f64, f64, f64)> {
    let runs = total.get(count::PASSED);
    if runs < FEWEST_RUNS {
        return None;
    }
    let n = runs as f64;
    let mean = total.get(count::PASSED_TENTHS) as f64 / n;
    let squares = total.get(count::PASSED_SQUARES) as f64 / n;
    // Runs that all took the same time to the tenth are still a rounding apart.
    let variance = ((squares - mean * mean).max(0.0) + 1.0 / 12.0) * n / (n - 1.0);
    // In milliseconds.
    Some((n, mean * 100.0, variance * 10_000.0))
}

/// The jobs whose runs of the last [`NEW_DAYS`] days take longer than those of the [`OLD_DAYS`] days before them. `to` is the hour after the
/// last day.
#[must_use]
pub fn slower(book: &Book, which: &Which, to: u32) -> Vec<Slower> {
    let border = to.saturating_sub(NEW_DAYS * 24);
    let start = border.saturating_sub(OLD_DAYS * 24);
    let mut sides: BTreeMap<(&str, ServerId), [Total; 2]> = BTreeMap::new();
    for (key, entry) in book.cells.iter().filter(|(key, _)| key.span == Span::Day && key.start >= start && key.start < to) {
        if fits(book, which, &key.subject, key.server) {
            sides.entry((key.subject.as_str(), key.server)).or_default()[usize::from(key.start >= border)].add(&entry.cell);
        }
    }
    let mut out: Vec<Slower> = sides
        .into_iter()
        .filter_map(|((subject, machine), [before, now])| {
            let ((n0, mean0, variance0), (n1, mean1, variance1)) = (mean_and_spread(&before)?, mean_and_spread(&now)?);
            if n0 + n1 < FEWEST_TOGETHER as f64 {
                return None;
            }
            // When nothing changed both sides are spread alike, so the wider one counts for both.
            let noise = TIMES_CHANCE * (variance0.max(variance1) * (1.0 / n0 + 1.0 / n1)).sqrt();
            let more = mean1 - mean0;
            (more > noise && more > mean0 * LEAST_PART).then(|| Slower {
                name: Name::of(subject),
                machine: name_of(book, machine),
                before_ms: mean0.round() as u64,
                now_ms: mean1.round() as u64,
                before_runs: n0 as u64,
                now_runs: n1 as u64,
                noise_ms: noise.round() as u64,
            })
        })
        .collect();
    // What costs most first: the time more for each run, times the runs.
    let cost = |one: &Slower| one.now_ms.saturating_sub(one.before_ms).saturating_mul(one.now_runs);
    out.sort_by(|a, b| cost(b).cmp(&cost(a)).then_with(|| a.name.cmp(&b.name)).then_with(|| a.machine.cmp(&b.machine)));
    out.truncate(ROWS);
    out
}

fn plain_name(book: &Book, machine: ServerId) -> String {
    book.servers.get(&machine).map_or_else(|| machine.text(), |name| name.name.clone())
}

/// The name of a machine; with the start of its id when another one has the same.
fn name_of(book: &Book, machine: ServerId) -> String {
    let name = plain_name(book, machine);
    if book.servers.iter().any(|(id, other)| *id != machine && other.name == name) { format!("{name} {}", &machine.text()[..4]) } else { name }
}

fn fits(book: &Book, which: &Which, subject: &str, machine: ServerId) -> bool {
    let name = Name::of(subject);
    !name.job.is_empty()
        && which.repository.as_ref().is_none_or(|repository| *repository == name.repository)
        && which.job.as_ref().is_none_or(|part| name.job.contains(part.as_str()))
        && which.machine.as_ref().is_none_or(|wanted| *wanted == plain_name(book, machine) || *wanted == name_of(book, machine))
}

fn sorted<K: Ord + Clone>(sums: BTreeMap<K, Total>) -> Vec<(K, Sum)> {
    let mut out: Vec<(K, Sum)> = sums.into_iter().map(|(key, total)| (key, Sum::of(&total))).collect();
    out.sort_by(|a, b| b.1.run_ms.cmp(&a.1.run_ms).then_with(|| a.0.cmp(&b.0)));
    out.truncate(ROWS);
    out
}

impl Jobs {
    /// The jobs of the last `days` days with today; `now` is the hour. The book has to hold [`Jobs::reach`] days for the list of what got
    /// slower.
    #[must_use]
    pub fn of(book: &Book, which: &Which, days: u32, now: u32) -> Jobs {
        let to = day_of(now).saturating_add(24);
        let from = to.saturating_sub(days.max(1).saturating_mul(24));
        let mut all = Total::default();
        let mut by_day: BTreeMap<u32, Total> = BTreeMap::new();
        let mut by_job: BTreeMap<Name, Total> = BTreeMap::new();
        let mut by_repository: BTreeMap<String, Total> = BTreeMap::new();
        let mut by_machine: BTreeMap<String, Total> = BTreeMap::new();
        let mut by_week: BTreeMap<(u32, String), Total> = BTreeMap::new();
        for (key, entry) in book.cells.iter().filter(|(key, _)| key.span == Span::Day && key.start >= from && key.start < to) {
            if !fits(book, which, &key.subject, key.server) {
                continue;
            }
            let name = Name::of(&key.subject);
            all.add(&entry.cell);
            by_day.entry(key.start).or_default().add(&entry.cell);
            by_repository.entry(name.repository.clone()).or_default().add(&entry.cell);
            by_machine.entry(name_of(book, key.server)).or_default().add(&entry.cell);
            by_week.entry((monday_of(key.start), name.repository.clone())).or_default().add(&entry.cell);
            by_job.entry(name).or_default().add(&entry.cell);
        }
        let repositories = sorted(by_repository);
        // The weeks of as many repositories as fit, each with all of its weeks: a cut in time would look like weeks without work.
        let weeks_there = by_week.keys().map(|(week, _)| *week).collect::<BTreeSet<_>>().len().max(1);
        let whole: BTreeSet<&str> = repositories.iter().take((ROWS / weeks_there).max(1)).map(|(name, _)| name.as_str()).collect();
        let weeks = by_week.iter().filter(|((_, repository), _)| whole.contains(repository.as_str())).take(ROWS).map(|((week, repository), total)| (*week, repository.clone(), Sum::of(total))).collect();
        Jobs {
            from,
            to,
            all: Sum::of(&all),
            days: (from..to).step_by(24).map(|day| by_day.get(&day).map(Sum::of)).collect(),
            jobs: sorted(by_job),
            repositories,
            machines: sorted(by_machine),
            weeks,
            slower: slower(book, which, to),
        }
    }

    /// The first hour a book has to hold for the last `days` days.
    #[must_use]
    pub fn reach(days: u32, now: u32) -> u32 {
        day_of(now).saturating_add(24).saturating_sub(days.max(NEW_DAYS + OLD_DAYS).saturating_mul(24))
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        let named = |rows: &[(String, Sum)]| rows.iter().map(|(name, sum)| json!([name, sum.to_json()])).collect::<Vec<_>>();
        json!({
            "format": 1,
            "from": self.from,
            "to": self.to,
            "columns": ["runs", "passed", "failed", "run_ms", "median_ms", "p95_ms", "wait_p95_ms", "cpu_ms", "peak_bytes", "cache_hits", "cache_asks"],
            "all": self.all.to_json(),
            "days": self.days.iter().map(|day| day.map_or(Value::Null, Sum::to_json)).collect::<Vec<_>>(),
            "jobs": self.jobs.iter().map(|(name, sum)| json!([name.repository, name.file, name.job, sum.to_json()])).collect::<Vec<_>>(),
            "repositories": named(&self.repositories),
            "machines": named(&self.machines),
            "weeks": self.weeks.iter().map(|(week, repository, sum)| json!([week, repository, sum.to_json()])).collect::<Vec<_>>(),
            "slower": self.slower.iter().map(|one| json!([one.name.repository, one.name.file, one.name.job, one.machine, one.before_ms, one.now_ms, one.before_runs, one.now_runs, one.noise_ms])).collect::<Vec<_>>(),
        })
    }

    /// The jobs of [`Jobs::to_json`]; `None` for a value that is none.
    #[must_use]
    pub fn of_json(value: &Value) -> Option<Jobs> {
        fn list<T>(value: &Value, most: usize, read: impl Fn(&Value) -> Option<T>) -> Option<Vec<T>> {
            value.as_array()?.iter().take(most).map(read).collect()
        }
        let text = |value: &Value, at: usize| value.get(at)?.as_str().map(|text| text.chars().filter(|c| !c.is_control()).take(300).collect::<String>());
        let number = |value: &Value, at: usize| value.get(at)?.as_u64();
        let hour = |value: &Value| value.as_u64().and_then(|hour| u32::try_from(hour).ok());
        let name = |value: &Value| Some(Name { repository: text(value, 0)?, file: text(value, 1)?, job: text(value, 2)? });
        let named = |value: &Value| Some((text(value, 0)?, Sum::of_json(value.get(1)?)?));
        if value["format"] != 1 {
            return None;
        }
        Some(Jobs {
            from: hour(&value["from"])?,
            to: hour(&value["to"])?,
            all: Sum::of_json(&value["all"])?,
            days: list(&value["days"], 2_000, |day| if day.is_null() { Some(None) } else { Sum::of_json(day).map(Some) })?,
            jobs: list(&value["jobs"], ROWS, |row| Some((name(row)?, Sum::of_json(row.get(3)?)?)))?,
            repositories: list(&value["repositories"], ROWS, named)?,
            machines: list(&value["machines"], ROWS, named)?,
            weeks: list(&value["weeks"], ROWS, |row| Some((hour(row.get(0)?)?, text(row, 1)?, Sum::of_json(row.get(2)?)?)))?,
            slower: list(&value["slower"], ROWS, |row| {
                Some(Slower { name: name(row)?, machine: text(row, 3)?, before_ms: number(row, 4)?, now_ms: number(row, 5)?, before_runs: number(row, 6)?, now_runs: number(row, 7)?, noise_ms: number(row, 8)? })
            })?,
        })
    }

    /// The repositories in the weeks they ran.
    #[must_use]
    pub fn repositories_of_weeks(&self) -> BTreeSet<&str> {
        self.weeks.iter().map(|(_, repository, _)| repository.as_str()).collect()
    }

    /// The jobs as CSV, one line for each. Times are in milliseconds, empty where nobody measured.
    #[must_use]
    pub fn csv(&self) -> String {
        let mut out = String::from("repository,file,job,runs,passed,failed,unfinished,run_ms,mean_ms,median_ms,p95_ms,wait_p95_ms,cpu_ms,peak_bytes,cache_hits,cache_asks\r\n");
        let maybe = |value: Option<u64>| value.map_or_else(String::new, |value| value.to_string());
        for (name, sum) in &self.jobs {
            let texts = [&name.repository, &name.file, &name.job].map(|text| super::view::field(text));
            let numbers = [
                sum.runs.to_string(),
                sum.passed.to_string(),
                sum.failed.to_string(),
                sum.unfinished().to_string(),
                sum.run_ms.to_string(),
                maybe(sum.mean_ms()),
                maybe(sum.half_ms),
                maybe(sum.most_ms),
                maybe(sum.wait_ms),
                maybe(sum.cpu_ms),
                maybe(sum.peak_bytes),
                sum.cache_hits.to_string(),
                sum.cache_asks.to_string(),
            ];
            out.push_str(&format!("{},{}\r\n", texts.join(","), numbers.join(",")));
        }
        out
    }
}

/// The date of an hour, `2026-12-21`.
#[must_use]
pub fn date_text(hour: u32) -> String {
    let (year, month, day) = date_of(hour);
    format!("{year:04}-{month:02}-{day:02}")
}
