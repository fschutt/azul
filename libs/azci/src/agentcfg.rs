//! The `[agent]` table of `ci.toml` in the AzCI folder: how long a job and a parked agent session may wait, how often azci looks at a job by
//! itself, and what it costs to keep the prompt cache of a parked session warm. Defaults are in [`DEFAULTS`]; every value is brought into its
//! range and the change is said. A flag of `azci run` overrides the value for one job.
//!
//! Only the file of the AzCI folder is read. The `.azlin/ci.toml` of a repository is NOT: what a repository says must not be able to start
//! sessions or spend tokens on this machine.
//!
//! Prices are not in the code. What a read of the prompt cache and a write of it cost, against the price of input, is for the owner to put in
//! `read_price` and `write_price` (any unit, only the ratio counts); nobody measured them here, so nothing is assumed.
//!
//! A resume costs at least one read of the cache of the session: it is not free. A keepalive (a small turn of the parked session now and then)
//! pays only when the reads it costs are less than the one write it saves; [`break_even`] and [`keepalive_check`] say so before a job starts.
//! Whether a session that is resumed hits the cache of the turns before it is not measured.

use std::{path::Path, time::Duration};

pub const MOST_RESUMES: u32 = 20;
pub const LEAST_CHECK_S: u64 = 60;
pub const LEAST_KEEPALIVE_S: u64 = 60;
/// A time of a job or of a session is at most a day.
pub const MOST_TIME_S: u64 = 24 * 3600;
pub const MOST_WAKES_PER_HOUR: u32 = 60;
/// The looks of all the watches of GitHub runs in one hour (`azci watch-github`), when the table says nothing: a look is one call of the
/// login of `gh`, which has 5000 an hour for every program that uses it.
pub const DEFAULT_WATCH_LOOKS_PER_HOUR: u32 = 120;
/// A table cannot give the watches more than an eighth of the 5000 calls an hour of the login.
pub const MOST_WATCH_LOOKS_PER_HOUR: u32 = 600;
/// A price is at most this, in the unit of the owner.
pub const MOST_PRICE: f64 = 1000.0;
/// The cache time that is the default of the API, and the longer one.
pub const CACHE_5M: Duration = Duration::from_secs(300);
pub const CACHE_1H: Duration = Duration::from_secs(3600);

static KEYS: [&str; 15] = [
    "job_timeout",
    "max_resumes",
    "wake_after",
    "check_every",
    "keepalive_every",
    "cache_ttl",
    "read_price",
    "write_price",
    "quiet_hours",
    "max_wakes_per_hour",
    "watch_looks_per_hour",
    "on_lost",
    "resume",
    "resume-command",
    "resume-run",
];

/// A name of a run is at most this long.
pub const MOST_RUN_BYTES: usize = 64;
/// `resume-command` has at most this many words, and each is at most [`MOST_WORD_BYTES`] long.
pub const MOST_COMMAND_WORDS: usize = 32;
pub const MOST_WORD_BYTES: usize = 1024;
/// What stands for the name of the run and for the text in `resume-command`.
pub const RUN_WORD: &str = "{run}";
pub const TEXT_WORD: &str = "{text}";

/// Is this a name of a run that may be put into a command line: letters, digits, `.`, `_` and `-`, at most 64 bytes, not beginning with `-`?
pub fn valid_run(name: &str) -> bool {
    !name.is_empty() && name.len() <= MOST_RUN_BYTES && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// What wakes the parked session of an agent: `claude --resume SESSION -p TEXT`, or the program of `resume-command`. Claude only when nothing
/// is set: whoever wrote something else down may have written limits with it, so a line that cannot be used wakes nobody.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Resume {
    #[default]
    Claude,
    Command,
    /// What is set cannot be used: [`Config::resume_fault`] says why.
    Nobody,
}

impl Resume {
    pub fn name(self) -> &'static str {
        match self {
            Resume::Claude => "claude",
            Resume::Command => "command",
            Resume::Nobody => "nobody",
        }
    }
}

/// The words of `resume-command = ["PROGRAM", "send", "{run}", "{text}"]`: the program, then its arguments. No shell reads them. The name of
/// the run and the text each stand in one argument, once.
pub fn resume_command(value: &toml::Value) -> Result<Vec<String>, String> {
    let words: Option<Vec<String>> = value.as_array().and_then(|list| list.iter().map(|word| word.as_str().map(str::to_string)).collect());
    let words = words.ok_or("resume-command is a list of texts: [\"PROGRAM\", \"send\", \"{run}\", \"{text}\"]")?;
    let program = words.first().map_or("", String::as_str);
    if program.trim().is_empty() || program.contains(RUN_WORD) || program.contains(TEXT_WORD) {
        return Err("resume-command begins with the program, without {run} and {text}".to_string());
    }
    // `./wake` would be looked for in the folder the job was started in, where a repository can put one
    if program.contains(['/', '\\']) && !std::path::Path::new(program).is_absolute() {
        return Err("resume-command begins with a program of the PATH or a whole path".to_string());
    }
    if words.len() > MOST_COMMAND_WORDS || words.iter().any(|w| w.len() > MOST_WORD_BYTES || w.contains(char::is_control)) {
        return Err(format!("resume-command has at most {MOST_COMMAND_WORDS} words of at most {MOST_WORD_BYTES} bytes, without control characters"));
    }
    for wanted in [RUN_WORD, TEXT_WORD] {
        if words.iter().map(|w| w.matches(wanted).count()).sum::<usize>() != 1 {
            return Err(format!("resume-command has {wanted} in it once"));
        }
    }
    Ok(words)
}

/// The arguments of `resume-command` for one wake of `run`, a name that [`valid_run`] took. The text is put in last, so a `{run}` in it
/// arrives as it is.
pub fn fill_command(words: &[String], run: &str, text: &str) -> Vec<String> {
    words.iter().skip(1).map(|word| word.replacen(RUN_WORD, run, 1).replacen(TEXT_WORD, text, 1)).collect()
}

/// Is the first word of a `resume-command` a program that can be started: a file by its whole path, or a name on `path`?
pub fn program_is_there(program: &str, path: &std::ffi::OsStr) -> bool {
    // joined to a folder, a whole path stays what it is
    let there = |name: &str| crate::kvm::find_on_path(name, path).is_some();
    there(program) || (cfg!(windows) && there(&format!("{program}.exe")))
}

/// What happens to a job that was lost (nothing runs it any more): the session is resumed with the answer, or only a notification is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnLost {
    Resume,
    Notify,
}

/// Hours in which no session is started, as minutes after 00:00 UTC. `from` after `to` means the night over midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quiet {
    pub from: u32,
    pub to: u32,
}

fn minutes_of(text: &str) -> Option<u32> {
    let (hours, minutes) = text.split_once(':')?;
    let (hours, minutes): (u32, u32) = (hours.trim().parse().ok()?, minutes.trim().parse().ok()?);
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

impl Quiet {
    /// `22:00-07:00`, UTC.
    pub fn parse(text: &str) -> Option<Quiet> {
        let (from, to) = text.split_once('-')?;
        let (from, to) = (minutes_of(from)?, minutes_of(to)?);
        (from != to).then_some(Quiet { from, to })
    }

    /// Is this time (milliseconds since 1970) inside the quiet hours?
    pub fn holds(&self, now_ms: u64) -> bool {
        let minute = ((now_ms / 60_000) % 1440) as u32;
        if self.from < self.to {
            minute >= self.from && minute < self.to
        } else {
            minute >= self.from || minute < self.to
        }
    }

    pub fn text(&self) -> String {
        format!("{:02}:{:02}-{:02}:{:02} UTC", self.from / 60, self.from % 60, self.to / 60, self.to % 60)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// A job is stopped after this long (event `timeout`).
    pub job_timeout: Option<Duration>,
    /// A job wakes its session at most this many times, the wake at its end included.
    pub max_resumes: u32,
    /// The latest time the session is woken although the job still runs.
    pub wake_after: Option<Duration>,
    /// How often azci looks at a job by itself (no tokens), and fires the `on-check` hooks. None: never.
    pub check_every: Option<Duration>,
    /// How often a parked session is given a small turn so that its cache does not lapse. None: never.
    pub keepalive_every: Option<Duration>,
    /// How long the cache of the session lives: `5m` or `1h`.
    pub cache_ttl: Duration,
    pub read_price: Option<f64>,
    pub write_price: Option<f64>,
    pub quiet: Option<Quiet>,
    /// Sessions that azci starts (wakes and keepalives, all jobs) in one hour at most.
    pub max_wakes_per_hour: u32,
    /// Looks at GitHub runs in one hour at most, all the watches together (one call of `gh` each).
    pub watch_looks_per_hour: u32,
    pub on_lost: OnLost,
    /// The program that wakes a parked session.
    pub resume: Resume,
    /// The program that wakes a run, with its arguments, for [`Resume::Command`].
    pub resume_command: Vec<String>,
    /// Why nobody is woken, for [`Resume::Nobody`]: one line.
    pub resume_fault: Option<String>,
    /// The fault is that the program is not found with the PATH of this process: another process may find it.
    pub resume_program_missing: bool,
    /// `resume-run` is there and is not the name of a run. It counts when neither the variable nor the flag names one.
    pub resume_run_wrong: bool,
    /// The run that is woken when neither `AZCI_RESUME_RUN` nor `--resume-run` names one.
    pub resume_run: Option<String>,
}

pub static DEFAULTS: Config = Config {
    job_timeout: None,
    max_resumes: 3,
    wake_after: None,
    check_every: Some(Duration::from_secs(600)),
    keepalive_every: None,
    cache_ttl: CACHE_5M,
    read_price: None,
    write_price: None,
    quiet: None,
    max_wakes_per_hour: 6,
    watch_looks_per_hour: DEFAULT_WATCH_LOOKS_PER_HOUR,
    on_lost: OnLost::Resume,
    resume: Resume::Claude,
    resume_command: Vec::new(),
    resume_fault: None,
    resume_program_missing: false,
    resume_run_wrong: false,
    resume_run: None,
};

impl Default for Config {
    fn default() -> Config {
        DEFAULTS.clone()
    }
}

/// `90s`, `30m`, `2h` or a number of seconds. 0 stays 0 (off); another value is brought into `least..=most` and the change is said.
pub fn time_value(what: &str, text: &str, least: u64, most: u64) -> Result<(u64, Option<String>), String> {
    let bad = || format!("{what}: {text:?} is not a time: write 90s, 30m or 2h, or a number of seconds");
    let wanted = crate::clock::parse_span(text, false).ok_or_else(bad)?;
    if wanted == 0 {
        return Ok((0, None));
    }
    let used = wanted.clamp(least, most);
    let note = (used != wanted).then(|| format!("{what}: {text} is out of range ({least} s to {most} s), it is taken as {used} s"));
    Ok((used, note))
}

/// A count brought into `least..=most`, with the note.
pub fn count_value(what: &str, wanted: i64, least: u32, most: u32) -> (u32, Option<String>) {
    let used = u32::try_from(wanted.max(0)).unwrap_or(u32::MAX).clamp(least, most);
    let note = (i64::from(used) != wanted).then(|| format!("{what} = {wanted} is out of range ({least} to {most}), it is taken as {used}"));
    (used, note)
}

/// Seconds as the shortest exact text: `90s`, `10m`, `2h`.
pub fn show_seconds(seconds: u64) -> String {
    if seconds != 0 && seconds % 3600 == 0 {
        format!("{}h", seconds / 3600)
    } else if seconds != 0 && seconds % 60 == 0 {
        format!("{}m", seconds / 60)
    } else {
        format!("{seconds}s")
    }
}

fn show_time(time: Option<Duration>) -> String {
    time.map_or_else(|| "off".to_string(), |t| show_seconds(t.as_secs()))
}

fn num(x: f64) -> String {
    let text = format!("{x:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn show_price(price: Option<f64>) -> String {
    price.map_or_else(|| "not set".to_string(), num)
}

impl Config {
    /// Applies the `[agent]` table of a file over what is set. What is wrong is brought right and said, one line each; a file that is no TOML
    /// is said and left alone.
    pub fn apply(&mut self, text: &str, name: &str) -> Vec<String> {
        let mut notes = Vec::new();
        let table: toml::Table = match text.parse() {
            Ok(table) => table,
            Err(why) => {
                self.wake_nobody(format!("{name} is not a TOML file that can be read"));
                return vec![format!("{name}: {why}")];
            }
        };
        let agent = match table.get("agent") {
            None => return notes,
            Some(toml::Value::Table(agent)) => agent,
            Some(_) => {
                self.wake_nobody(format!("agent in {name} is not a table"));
                return vec![format!("{name}: agent is not a table: write [agent]")];
            }
        };
        // why what is set for the wake cannot be used: the first reason counts, and it wins over what the other keys say
        let mut fault: Option<String> = None;
        for key in agent.keys() {
            if !KEYS.contains(&key.as_str()) {
                notes.push(format!("{name}: [agent] {key} is not a key of azci (they are {})", KEYS.join(", ")));
                if key.to_ascii_lowercase().starts_with("resume") {
                    fault.get_or_insert(format!("{key} is not a key of azci"));
                }
            }
        }
        let say = |notes: &mut Vec<String>, line: String| notes.push(format!("{name}: [agent] {line}"));
        // a time as seconds: the value is a number of seconds or a text like "30m"
        let time = |notes: &mut Vec<String>, key: &str, least: u64| -> Option<u64> {
            let value = agent.get(key)?;
            let text = match value {
                toml::Value::Integer(n) if *n >= 0 => n.to_string(),
                toml::Value::String(s) => s.trim().to_string(),
                _ => {
                    say(notes, format!("{key} is not a time: write \"90s\", \"30m\", \"2h\" or a number of seconds"));
                    return None;
                }
            };
            match time_value(key, &text, least, MOST_TIME_S) {
                Ok((seconds, note)) => {
                    if let Some(note) = note {
                        say(notes, note);
                    }
                    Some(seconds)
                }
                Err(why) => {
                    say(notes, why);
                    None
                }
            }
        };
        let some = |seconds: u64| (seconds > 0).then(|| Duration::from_secs(seconds));
        if let Some(seconds) = time(&mut notes, "job_timeout", 1) {
            self.job_timeout = some(seconds);
        }
        if let Some(seconds) = time(&mut notes, "wake_after", 1) {
            self.wake_after = some(seconds);
        }
        if let Some(seconds) = time(&mut notes, "check_every", LEAST_CHECK_S) {
            self.check_every = some(seconds);
        }
        if let Some(seconds) = time(&mut notes, "keepalive_every", LEAST_KEEPALIVE_S) {
            self.keepalive_every = some(seconds);
        }
        if let Some(seconds) = time(&mut notes, "cache_ttl", 1) {
            match seconds {
                300 => self.cache_ttl = CACHE_5M,
                3600 => self.cache_ttl = CACHE_1H,
                _ => say(&mut notes, format!("cache_ttl = {} is neither 5m nor 1h, the two cache times there are: it stays {}", show_seconds(seconds), show_seconds(self.cache_ttl.as_secs()))),
            }
        }
        if let Some(value) = agent.get("max_resumes") {
            match value.as_integer() {
                Some(n) => {
                    let (used, note) = count_value("max_resumes", n, 1, MOST_RESUMES);
                    self.max_resumes = used;
                    note.into_iter().for_each(|n| say(&mut notes, n));
                }
                None => say(&mut notes, "max_resumes is not a whole number".to_string()),
            }
        }
        if let Some(value) = agent.get("max_wakes_per_hour") {
            match value.as_integer() {
                Some(n) => {
                    let (used, note) = count_value("max_wakes_per_hour", n, 1, MOST_WAKES_PER_HOUR);
                    self.max_wakes_per_hour = used;
                    note.into_iter().for_each(|n| say(&mut notes, n));
                }
                None => say(&mut notes, "max_wakes_per_hour is not a whole number".to_string()),
            }
        }
        if let Some(value) = agent.get("watch_looks_per_hour") {
            match value.as_integer() {
                Some(n) => {
                    let (used, note) = count_value("watch_looks_per_hour", n, 1, MOST_WATCH_LOOKS_PER_HOUR);
                    self.watch_looks_per_hour = used;
                    note.into_iter().for_each(|n| say(&mut notes, n));
                }
                None => say(&mut notes, "watch_looks_per_hour is not a whole number".to_string()),
            }
        }
        for (key, into) in [("read_price", &mut self.read_price), ("write_price", &mut self.write_price)] {
            let Some(value) = agent.get(key) else { continue };
            let price = match value {
                toml::Value::Float(f) => Some(*f),
                toml::Value::Integer(n) => Some(*n as f64),
                _ => None,
            };
            match price.filter(|p| p.is_finite() && *p > 0.0 && *p <= MOST_PRICE) {
                Some(price) => *into = Some(price),
                None => say(&mut notes, format!("{key} must be a number above 0 and at most {MOST_PRICE}: it stays {}", show_price(*into))),
            }
        }
        if let Some(value) = agent.get("quiet_hours") {
            match value.as_str().and_then(Quiet::parse) {
                Some(quiet) => self.quiet = Some(quiet),
                None => say(&mut notes, "quiet_hours is not a time of day span: write \"22:00-07:00\" (UTC, the two times differ)".to_string()),
            }
        }
        if let Some(value) = agent.get("on_lost") {
            match value.as_str() {
                Some("resume") => self.on_lost = OnLost::Resume,
                Some("notify") => self.on_lost = OnLost::Notify,
                _ => say(&mut notes, "on_lost is \"resume\" or \"notify\"".to_string()),
            }
        }
        if let Some(value) = agent.get("resume") {
            if value.as_str() != Some(Resume::Claude.name()) {
                fault.get_or_insert("resume is set to a word that is not \"claude\"".to_string());
                say(&mut notes, "resume is \"claude\"; another program is named by resume-command = [\"PROGRAM\", \"send\", \"{run}\", \"{text}\"]".to_string());
            } else if agent.contains_key("resume-command") {
                say(&mut notes, "resume and resume-command are both set: resume-command is taken".to_string());
            }
        }
        if let Some(value) = agent.get("resume-command") {
            match resume_command(value) {
                Ok(words) => (self.resume, self.resume_command) = (Resume::Command, words),
                Err(why) => {
                    fault.get_or_insert(why.clone());
                    say(&mut notes, why);
                }
            }
        }
        if let Some(value) = agent.get("resume-run") {
            if !agent.contains_key("resume") && !agent.contains_key("resume-command") {
                let why = "resume-run names a run, and no resume-command says what wakes it";
                fault.get_or_insert(why.to_string());
                say(&mut notes, why.to_string());
            }
            match value.as_str().filter(|name| valid_run(name)) {
                Some(name) => self.resume_run = Some(name.to_string()),
                None => {
                    self.resume_run_wrong = true;
                    say(&mut notes, format!("resume-run is the name of a run: letters, digits, . _ and -, at most {MOST_RUN_BYTES} bytes, not beginning with -"));
                }
            }
        }
        if let Some(why) = fault {
            self.wake_nobody(why);
        }
        notes
    }

    pub fn wake_nobody(&mut self, why: String) {
        self.resume = Resume::Nobody;
        self.resume_command = Vec::new();
        self.resume_fault = Some(crate::textfmt::one_line(&why, 300));
    }

    /// The defaults, then the `[agent]` table of `ci.toml` in the AzCI folder `root`. The notes are for stderr.
    pub fn load(root: &Path) -> (Config, Vec<String>) {
        let mut config = Config::default();
        let file = root.join("ci.toml");
        let mut notes = match std::fs::read_to_string(&file) {
            Ok(text) => config.apply(&text, "ci.toml"),
            // a link to a file that is gone is there: somebody has set something
            Err(why) if why.kind() == std::io::ErrorKind::NotFound && std::fs::symlink_metadata(&file).is_err() => Vec::new(),
            Err(why) => {
                config.wake_nobody(format!("ci.toml cannot be read: {why}"));
                vec![format!("ci.toml: {why}")]
            }
        };
        if let Some(program) = config.resume_command.first().cloned() {
            if !program_is_there(&program, &std::env::var_os("PATH").unwrap_or_default()) {
                let why = format!("the program of resume-command is not found: {program}");
                notes.push(format!("ci.toml: [agent] {why}"));
                config.wake_nobody(why);
                config.resume_program_missing = true;
            }
        }
        (config, notes)
    }

    /// One line per value, for `azci hooks config`.
    pub fn describe(&self) -> Vec<String> {
        vec![
            format!("job_timeout = {}", show_time(self.job_timeout)),
            format!("max_resumes = {}", self.max_resumes),
            format!("wake_after = {}", show_time(self.wake_after)),
            format!("check_every = {}", show_time(self.check_every)),
            format!("keepalive_every = {}", show_time(self.keepalive_every)),
            format!("cache_ttl = {}", show_seconds(self.cache_ttl.as_secs())),
            format!("read_price = {}", show_price(self.read_price)),
            format!("write_price = {}", show_price(self.write_price)),
            format!("quiet_hours = {}", self.quiet.map_or_else(|| "off".to_string(), |q| q.text())),
            format!("max_wakes_per_hour = {}", self.max_wakes_per_hour),
            format!("watch_looks_per_hour = {}", self.watch_looks_per_hour),
            format!("on_lost = {}", if self.on_lost == OnLost::Notify { "notify" } else { "resume" }),
            match &self.resume_fault {
                Some(why) => format!("resume = nobody ({why})"),
                None => format!("resume = {}", self.resume.name()),
            },
            format!("resume-command = {}", if self.resume_command.is_empty() { "not set".to_string() } else { format!("{:?}", self.resume_command) }),
            format!("resume-run = {}", self.resume_run.as_deref().unwrap_or("not set")),
        ]
    }
}

/// What a keepalive costs against what it saves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Break {
    /// The reads of the cache: one for each keepalive, and the one of the wake at the end.
    pub reads: u64,
    pub cost: f64,
    /// What one write of the whole context costs: what a lapsed cache costs at the wake.
    pub write: f64,
}

impl Break {
    pub fn pays(&self) -> bool {
        self.cost < self.write
    }
}

/// A session that waits `wait` and is kept warm every `every` reads its cache `ceil(wait / every)` times; one that is not kept warm writes it once.
/// It pays when `(wait / every) * read < write`, which is `(wait / cache_ttl) * read_price < write_price` for a keepalive at the cache time.
pub fn break_even(wait: Duration, every: Duration, read: f64, write: f64) -> Break {
    let reads = wait.as_secs().div_ceil(every.as_secs().max(1)).max(1);
    Break { reads, cost: reads as f64 * read, write }
}

/// Is a keepalive every `every` for a session that waits `wait` allowed? Ok with a line for the owner (a warning when it was forced), or the
/// reason it is not.
pub fn keepalive_check(config: &Config, every: Duration, wait: Option<Duration>, forced: bool) -> Result<String, String> {
    if every >= config.cache_ttl {
        return Err(format!(
            "a keepalive every {} comes after the cache of {} has lapsed: it costs a read and saves nothing. Take about 80 percent of the cache time, {}",
            show_seconds(every.as_secs()),
            show_seconds(config.cache_ttl.as_secs()),
            show_seconds(config.cache_ttl.as_secs() / 5 * 4)
        ));
    }
    let short_cache = config.cache_ttl <= CACHE_5M;
    if short_cache && !forced {
        return Err(format!(
            "the cache time is {}: a keepalive every few minutes for the whole wait costs more than one lapse of the cache, nearly always. It is done only with --force-keepalive; [agent] cache_ttl = \"1h\" says that the 1 hour cache is used",
            show_seconds(config.cache_ttl.as_secs())
        ));
    }
    let warn = |why: String| format!("WARNING keepalive done only because of --force-keepalive: {why}");
    let Some(wait) = wait else {
        let why = "how long the session waits is not known: --wake-after or --job-timeout says it".to_string();
        return if forced { Ok(warn(why)) } else { Err(format!("{why}. Or --force-keepalive")) };
    };
    let (Some(read), Some(write)) = (config.read_price, config.write_price) else {
        let why = "the break-even cannot be computed: [agent] read_price and write_price in ci.toml are not set (they are not built in, nobody measured them)".to_string();
        return if forced { Ok(warn(why)) } else { Err(format!("{why}. Or --force-keepalive")) };
    };
    let b = break_even(wait, every, read, write);
    let line = format!(
        "keepalive: {} cache reads of {} each, {}, against one write of {} when it lapses: {}",
        b.reads,
        num(read),
        num(b.cost),
        num(b.write),
        if b.pays() { "it pays" } else { "it does NOT pay" }
    );
    match (b.pays() && !short_cache, forced) {
        (true, _) => Ok(line),
        (false, true) if short_cache => Ok(warn(format!("the cache time is {}; {line}", show_seconds(config.cache_ttl.as_secs())))),
        (false, true) => Ok(warn(line)),
        (false, false) => Err(format!("{line}. --force-keepalive does it anyway")),
    }
}

#[cfg(test)]
#[path = "agentcfg_test.rs"]
mod tests;
