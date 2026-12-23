//! What the jobs of this machine cost: for each day, repository and job how often it ran, how long it ran and waited, the time of the
//! processors, the memory, the cache and the result. Only sums are kept, in the folder `stats` of the store (`azlin_metrics::tally` has the
//! format): no line about a run, no branch, no commit and no name of a person.
//!
//! `azci job` counts here, because every job goes through it, on the machine that started a run and on the ones that help. It counts the
//! start before the first step and the end after the last, so a run that is stopped or lost with its machine is seen as one that never ended.
//! `azci stats` shows the sums ([`crate::stats_cmd`]). The machines of a network hand them to each other (`mesh/net/stats_net.rs`), and the
//! folder belongs to that network: when the machine goes into another one, the sums of before are put aside ([`with_shelf`]).

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use azlin_metrics::tally::{
    book::Book,
    cell::{day_of, hour_of, Key, ServerId, Span},
    jobs::{self, End, Ended, Name},
    shelf::{self, Shelf},
};
use azul_crypto::{rng::OsRng, Rng};

use crate::{
    clock::{now_ms, now_s},
    end::Verdict,
    follow, fsio,
    job::{Job, Store},
    job_run::Report,
    metrics::{self, Record},
};

/// The variable in which `azci run` tells a job since when it could have started, in milliseconds since 1970.
pub static READY_VARIABLE: &str = "AZCI_READY_MS";
static MACHINE_FILE: &str = "machine.txt";
static MACHINE_HEADER: &str = "azci-machine 1";
/// How long a job waits for its turn in the folder. After that it is not counted: counting is no reason to hold a job up.
const TURN_TIME: Duration = Duration::from_secs(2);
/// The same for the exchange with the other machines, which has time.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
const EXCHANGE_TIME: Duration = Duration::from_secs(10);
/// A job that says it waited longer than this has a clock that jumped.
const MOST_WAIT: Duration = Duration::from_secs(7 * 86_400);

/// The folder of the sums.
#[must_use]
pub fn folder(store: &Store) -> PathBuf {
    store.root.join("stats")
}

/// This machine in the sums: a number that stays, and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub id: ServerId,
    /// The name in the list of its network, else the one of the system.
    pub name: String,
    /// The id of the network the folder belongs to; empty before the first one.
    pub network: String,
}

fn random() -> Result<[u8; 8], String> {
    let mut out = [0u8; 8];
    OsRng.fill(&mut out).map_err(|_| "this machine gives no random numbers".to_string())?;
    Ok(out)
}

/// Runs `work` alone in the folder of the sums, after waiting at most `wait` for the others.
fn alone<T>(dir: &Path, wait: Duration, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    crate::private::make_folder(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _held = fsio::lock_file_for(&dir.join("stats.lock"), wait)?.ok_or_else(|| format!("{}: another program is busy there", dir.display()))?;
    work()
}

fn write_machine(dir: &Path, machine: &Machine) -> Result<(), String> {
    let name: String = machine.name.chars().filter(|c| !c.is_control()).collect();
    // It has to survive a power cut: without it nothing is counted any more.
    fsio::write_private(&dir.join(MACHINE_FILE), format!("{MACHINE_HEADER}\nid {}\nnetwork {}\nname {name}\n", machine.id.text(), machine.network))
}

/// Puts the sums of another network aside. The members of `network` never saw them, and for them the machines in there would be some that are
/// gone, whose sums everybody hands on. What was counted before the first network goes along. The caller holds the lock.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
fn belong(dir: &Path, network: &str) -> Result<(), String> {
    let mut machine = machine(dir)?;
    if machine.network == network {
        return Ok(());
    }
    if !machine.network.is_empty() {
        let aside = dir.join(format!("left-{}", machine.network.chars().filter(char::is_ascii_alphanumeric).take(12).collect::<String>()));
        crate::private::make_folder(&aside).map_err(|e| format!("{}: {e}", aside.display()))?;
        for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(".azn") || name.contains(".broken") || ["shelf.txt", "peers.txt"].contains(&name.as_str()) {
                fs::rename(entry.path(), aside.join(&name)).map_err(|e| format!("{}: {e}", entry.path().display()))?;
            }
        }
    }
    machine.network = network.to_string();
    write_machine(dir, &machine)
}

/// Gives this machine the id and the name it has in its network, so that the others know whose sums these are. What it counted before keeps the
/// id of before: to the others that is a machine that is gone, and they take its sums from this one.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub(crate) fn name_machine(dir: &Path, own: &Machine) -> Result<(), String> {
    alone(dir, EXCHANGE_TIME, || {
        belong(dir, &own.network)?;
        if machine(dir)? == *own { Ok(()) } else { write_machine(dir, own) }
    })
}

/// Does `work` on the folder of the sums, alone, for the exchange in the network with the id `network`.
#[cfg_attr(not(feature = "mesh"), allow(dead_code))]
pub(crate) fn with_shelf(dir: &Path, network: &str, work: &mut dyn FnMut(&mut Shelf)) -> Result<(), String> {
    alone(dir, EXCHANGE_TIME, || {
        belong(dir, network)?;
        work(&mut Shelf::open(dir, random()?).map_err(|refusal| format!("{}: {refusal}", dir.display()))?);
        Ok(())
    })
}

/// Reads who this machine is, or makes it up once. The caller holds the lock of the folder.
fn machine(dir: &Path) -> Result<Machine, String> {
    let file = dir.join(MACHINE_FILE);
    let of_system = || crate::system::host_name().unwrap_or_else(|| "this machine".to_string());
    if file.exists() {
        let text = fsio::read_text_capped(&file, 4096)?;
        let rest = text.strip_prefix(MACHINE_HEADER).unwrap_or("");
        let line = |word: &str| rest.lines().find_map(|line| line.strip_prefix(word)).map(str::trim).unwrap_or("").to_string();
        let id = ServerId::parse(&line("id ")).ok_or_else(|| format!("{}: this is no file of this kind", file.display()))?;
        return Ok(Machine { id, name: Some(line("name ")).filter(|name| !name.is_empty()).unwrap_or_else(of_system), network: line("network ") });
    }
    let made = Machine { id: ServerId(random()?), name: String::new(), network: String::new() };
    write_machine(dir, &made)?;
    Ok(Machine { name: of_system(), ..made })
}

/// The name of the repository of a checkout: what the forge calls it, else the end of the address of `origin`, else the name of the folder.
fn repository_of(get: &dyn Fn(&str) -> Option<String>, root: &Path) -> String {
    if let Some(name) = get("GITHUB_REPOSITORY").filter(|name| !name.is_empty()) {
        return name;
    }
    // A job that another machine sent has its files here and no history of them: the folder says nothing.
    if get(crate::ci_box::SENDER).is_some() {
        return "-".to_string();
    }
    let asked = Command::new("git").arg("-C").arg(root).args(["remote", "get-url", "origin"]).output();
    let origin = asked.ok().filter(|out| out.status.success()).map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
    origin.as_deref().and_then(name_in).unwrap_or_else(|| root.file_name().map_or_else(|| "checkout".to_string(), |name| name.to_string_lossy().into_owned()))
}

/// The owner and the name at the end of an address: `https://user:key@host/acme/shop.git` and `git@host:acme/shop` are `acme/shop`. Nothing else
/// of it is kept: an address can hold a key. Of a checkout on a disk only its own folder is named, because the one above it is often called
/// like a person.
fn name_in(address: &str) -> Option<String> {
    let address = address.split(['?', '#']).next()?;
    let (path, is_remote) = match address.split_once("://") {
        Some((kind, rest)) if !kind.eq_ignore_ascii_case("file") => (rest.split_once('/')?.1, true),
        Some((_, rest)) => (rest, false),
        // One letter before the colon is a drive and no host.
        None => match address.split_once(':') {
            Some((host, path)) if host.len() > 1 && !host.contains(['/', '\\']) => (path, !path.starts_with('/')),
            _ => (address, false),
        },
    };
    let parts: Vec<&str> = path.trim_end_matches(['/', '\\']).trim_end_matches(".git").split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    let is_disk = !is_remote || parts.iter().any(|part| ["home", "Users"].contains(part));
    let end: Vec<&str> = parts[parts.len().saturating_sub(if is_disk { 1 } else { 2 })..].iter().copied().filter(|part| !part.contains(['@', ':', '~'])).collect();
    (!end.is_empty()).then(|| end.join("/"))
}

/// What the measurements of the steps of a job say: the processor time of all, and the memory of the largest. `None` for steps nobody
/// measured.
#[must_use]
pub fn usage(store: &Store, job: &Job) -> (Option<u64>, Option<u64>) {
    let mut cpu: Option<u64> = None;
    let mut peak: Option<u64> = None;
    for step in follow::read_steps(job).into_iter().filter_map(|line| line.job) {
        let Ok(text) = fsio::read_text_capped(&store.job_at(step).dir.join("metrics"), metrics::MOST_RING_BYTES) else { continue };
        let samples = text.lines().filter_map(metrics::parse_line).filter_map(|(_, record)| match record {
            Record::Sample(sample) => Some(sample),
            Record::Event(_) | Record::Gap { .. } => None,
        });
        // The counters are totals since the step began: the last sample has all of them.
        let (mut last, mut most) = (None, 0);
        for sample in samples {
            last = Some(sample.cpu_user_ms.saturating_add(sample.cpu_sys_ms));
            most = most.max(sample.rss_peak_kb).max(sample.rss_kb);
        }
        if let Some(used) = last {
            cpu = Some(cpu.unwrap_or(0).saturating_add(used));
            peak = Some(peak.unwrap_or(0).max(most.saturating_mul(1024)));
        }
    }
    (cpu, peak)
}

/// The moment a job could have started, in milliseconds since 1970: when the last job it needs ended, or its run began. `run` is the folder of
/// the run, `reports` are the files the needed jobs wrote at their end. Empty when the disk does not say: then nothing is known of the wait.
#[must_use]
pub fn ready_text(run: &Path, reports: &[PathBuf]) -> String {
    let ms = |at: std::io::Result<std::time::SystemTime>| at.ok()?.duration_since(std::time::UNIX_EPOCH).ok().and_then(|since| u64::try_from(since.as_millis()).ok());
    let began = fs::metadata(run).ok().and_then(|meta| ms(meta.created()));
    let ended = reports.iter().filter_map(|file| ms(fs::metadata(file).ok()?.modified())).max();
    began.max(ended).map_or_else(String::new, |ms| ms.to_string())
}

/// A run that is being counted.
pub struct Counting {
    dir: PathBuf,
    /// The day it began on.
    day: u32,
    subject: String,
    began: Instant,
    wait_ms: Option<u64>,
    usage: (Option<u64>, Option<u64>),
    /// Whether the end is counted.
    is_over: bool,
}

/// Counts the start of a job. Counting never stops a job: what goes wrong is one line on the error output.
#[must_use]
pub fn begin(store: &Store, root: &Path, file: &str, job: &str) -> Counting {
    let get = |name: &str| std::env::var(name).ok();
    let file = Path::new(file).file_name().map_or_else(|| file.to_string(), |name| name.to_string_lossy().into_owned());
    let subject = Name { repository: repository_of(&get, root), file, job: job.to_string() }.subject();
    let waited = get(READY_VARIABLE).and_then(|text| text.parse::<u64>().ok()).and_then(|ready| now_ms().checked_sub(ready));
    let counting = Counting {
        dir: folder(store),
        day: day_of(hour_of(now_s())),
        subject,
        began: Instant::now(),
        wait_ms: waited.filter(|wait| u128::from(*wait) <= MOST_WAIT.as_millis()),
        usage: (None, None),
        is_over: false,
    };
    counting.add(&jobs::begin);
    counting
}

impl Counting {
    /// Takes what the steps used ([`usage`]).
    pub fn measured(&mut self, usage: (Option<u64>, Option<u64>)) {
        self.usage = usage;
    }

    /// Counts the end of the job.
    pub fn end(&mut self, report: &Report) {
        let hits = report.caches.iter().filter(|cache| cache.what.starts_with("hit") || cache.what.starts_with("restored")).count();
        let misses = report.caches.iter().filter(|cache| cache.what.starts_with("miss")).count();
        self.ended(&Ended {
            end: match report.verdict() {
                Verdict::Passed { .. } => End::Passed,
                // the sums know two ends, and a job that ran in part is not one that passed
                Verdict::Partly(_) | Verdict::Failed | Verdict::TimedOut | Verdict::NotRun | Verdict::Cancelled | Verdict::Lost => End::Failed,
            },
            run_ms: self.run_ms(),
            wait_ms: self.wait_ms,
            cpu_ms: self.usage.0,
            peak_bytes: self.usage.1,
            cache_hits: hits as u64,
            cache_asks: (hits + misses) as u64,
        });
    }

    /// From the clock that never jumps.
    fn run_ms(&self) -> u64 {
        u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn ended(&mut self, ended: &Ended) {
        self.is_over = true;
        self.add(&|cell| jobs::end(cell, ended));
    }

    fn add(&self, change: &dyn Fn(&mut azlin_metrics::tally::Cell)) {
        if let Err(why) = add(&self.dir, self.day, &self.subject, change) {
            eprintln!("AzCI: stats: this run is not counted: {why}");
        }
    }
}

/// A job that stops with an error before it has a report (no engine, a tool that cannot be fetched) failed.
impl Drop for Counting {
    fn drop(&mut self) {
        if !self.is_over {
            let run_ms = self.run_ms();
            self.ended(&Ended { end: End::Failed, run_ms, wait_ms: self.wait_ms, cpu_ms: None, peak_bytes: None, cache_hits: 0, cache_asks: 0 });
        }
    }
}

/// Changes the sums of one job on one day. Several jobs end at the same time: each has its turn.
pub(crate) fn add(dir: &Path, day: u32, subject: &str, change: &dyn Fn(&mut azlin_metrics::tally::Cell)) -> Result<(), String> {
    alone(dir, TURN_TIME, || {
        let machine = machine(dir)?;
        let mut shelf = Shelf::open(dir, random()?).map_err(|refusal| format!("{}: {refusal}", dir.display()))?;
        let key = Key { start: day, span: Span::Day, server: machine.id, subject: subject.to_string() };
        let held = shelf.read(day, day.saturating_add(24)).map_err(|refusal| refusal.to_string())?;
        let mut cell = held.cells.get(&key).map(|entry| entry.cell.clone()).unwrap_or_default();
        change(&mut cell);
        let mut book = Book::default();
        book.name(machine.id, now_s(), &machine.name);
        book.join(&key, &cell, 0);
        let now = hour_of(now_s());
        // What was counted always changes the cell.
        if shelf.put(&book, now).map_err(|refusal| refusal.to_string())?.changed == 0 {
            return Err("the folder of the sums is full".to_string());
        }
        shelf.tidy(now).map_err(|refusal| refusal.to_string())
    })
}

/// The sums from the hour `from` on, of this machine and the others whose sums are here.
pub fn read(dir: &Path, from: u32) -> Result<Book, String> {
    let (book, notes) = shelf::read(dir, from, u32::MAX).map_err(|refusal| format!("{}: {refusal}", dir.display()))?;
    for refusal in notes {
        eprintln!("AzCI: stats: a file in {} is left out: {refusal}", dir.display());
    }
    Ok(book)
}

#[cfg(test)]
#[path = "stats_test.rs"]
mod tests;
