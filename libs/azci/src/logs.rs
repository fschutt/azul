//! `azci logs CODE [-f|--follow] [--tail N] [--since DURATION] [--timestamps]`: the output of a job, as `kubectl logs` gives
//! the output of a pod. The whole log by default; `--tail N` the last N lines; `--since 10m` the lines of the last ten minutes;
//! `--timestamps` puts the time before each line; `-f` follows the log until the job ends.
//!
//! The log is the raw output of the job. The supervisor notes how long the log is once a second (`log.times`, see
//! [`crate::job::Job::mark_log`]), so a line has the time of the second in which it was seen, not more exact.

use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    thread,
    time::Duration,
};

use crate::{
    agent,
    bench::iso_time,
    job::{now_ms, Job, Store},
};

pub const USAGE: &str = "usage: azci logs CODE [-f|--follow] [--tail N] [--since DURATION] [--timestamps]";

const HELP: &str = "usage: azci logs CODE [-f|--follow] [--tail N] [--since DURATION] [--timestamps]

Prints the output of a job. CODE is the code `azci run` printed, like abc-defg-hij.
  -f, --follow    keep printing what the job writes, until the job ends
  --tail N        only the last N lines
  --since 10m     only the lines of the last 10 minutes (90s, 30m, 2h or 1d)
  --timestamps    the time (UTC) before each line, to the second";

/// How much of a log is read into memory when the lines are picked: the end of a larger one.
const MOST_READ: u64 = 64 << 20;
/// How often a followed log is looked at.
const LOOK: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub follow: bool,
    pub tail: Option<usize>,
    pub since_ms: Option<u64>,
    pub timestamps: bool,
}

impl Options {
    /// No flag: the whole log as it is.
    fn plain(&self) -> bool {
        *self == Options::default()
    }
}

/// `90s`, `30m`, `2h`, `1d`, or seconds, in milliseconds.
pub fn parse_since(text: &str) -> Result<u64, String> {
    let bad = || format!("--since {text:?} is not a time: write 90s, 30m, 2h or 1d");
    let (digits, unit) = match text.chars().last() {
        Some(c) if c.is_ascii_digit() => (text, 1u64),
        Some('s') => (&text[..text.len() - 1], 1),
        Some('m') => (&text[..text.len() - 1], 60),
        Some('h') => (&text[..text.len() - 1], 3600),
        Some('d') => (&text[..text.len() - 1], 86_400),
        _ => return Err(bad()),
    };
    let count: u64 = digits.parse().map_err(|_| bad())?;
    Ok(count.saturating_mul(unit).saturating_mul(1000))
}

/// The code and the options of `azci logs`.
pub fn parse(args: &[String]) -> Result<(String, Options), String> {
    let mut options = Options::default();
    let mut code: Option<String> = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |name: &str| inline.clone().or_else(|| it.next().cloned()).ok_or_else(|| format!("{name} needs a value\n{USAGE}"));
        match flag {
            "-f" | "--follow" => options.follow = true,
            "--timestamps" => options.timestamps = true,
            "--tail" => {
                let text = value("--tail")?;
                options.tail = Some(text.parse().map_err(|_| format!("--tail {text:?} is not a number of lines\n{USAGE}"))?);
            }
            "--since" => options.since_ms = Some(parse_since(&value("--since")?)?),
            "-n" => return Err(format!("-n is not an option of azci logs. Use --tail N: azci logs CODE --tail N\n{USAGE}")),
            other if other.starts_with('-') => return Err(format!("unknown option {other}\n{USAGE}")),
            name => {
                if code.replace(name.to_string()).is_some() {
                    return Err(format!("one job at a time: {name:?} is a second code\n{USAGE}"));
                }
            }
        }
    }
    let code = code.ok_or_else(|| format!("which job? give its code, see `azci status`\n{USAGE}"))?;
    Ok((code, options))
}

/// One line of a log with the time it was seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Without the end of line.
    pub text: Vec<u8>,
    pub at_ms: u64,
}

/// The lines of `window`, which starts `base` bytes into the log. A line is as old as the first mark that says the log was
/// longer than the end of the line; a line that no mark covers is `fallback_ms` old. `marks` are (bytes, ms), the bytes rising.
pub fn lines_of(window: &[u8], base: u64, marks: &[(u64, u64)], fallback_ms: u64) -> Vec<Line> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while from < window.len() {
        let end = window[from..].iter().position(|b| *b == b'\n').map_or(window.len(), |at| from + at + 1);
        let text = window[from..end].strip_suffix(b"\n").unwrap_or(&window[from..end]);
        let at = marks.partition_point(|(bytes, _)| *bytes < base + end as u64);
        let at_ms = marks.get(at).map_or(fallback_ms, |(_, ms)| *ms);
        out.push(Line { text: text.strip_suffix(b"\r").unwrap_or(text).to_vec(), at_ms });
        from = end;
    }
    out
}

/// The lines the options ask for: those since the time, then the last N of them.
pub fn pick(lines: Vec<Line>, options: &Options, now: u64) -> Vec<Line> {
    let mut lines: Vec<Line> = match options.since_ms {
        Some(since) => lines.into_iter().filter(|l| l.at_ms >= now.saturating_sub(since)).collect(),
        None => lines,
    };
    if let Some(count) = options.tail {
        let drop = lines.len().saturating_sub(count);
        lines.drain(..drop);
    }
    lines
}

/// A line as it is printed.
pub fn render(line: &Line, timestamps: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if timestamps {
        out.extend_from_slice(iso_time(line.at_ms).as_bytes());
        out.push(b' ');
    }
    out.extend_from_slice(&line.text);
    out.push(b'\n');
    out
}

/// The end of the log, from `from`, at most [`MOST_READ`] bytes of it: the bytes and the place they start at.
fn read_from(job: &Job, from: u64) -> (Vec<u8>, u64) {
    let Ok(mut file) = fs::File::open(job.log_path()) else { return (Vec::new(), from) };
    let length = file.metadata().map_or(0, |m| m.len());
    let start = from.max(length.saturating_sub(MOST_READ));
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_ok() {
        let _ = file.take(MOST_READ).read_to_end(&mut bytes);
    }
    (bytes, start)
}

/// Prints what the options ask for of the log of `job`. With `--follow` this returns when the job has ended.
pub fn show(job: &Job, options: &Options, out: &mut dyn Write) -> io::Result<()> {
    let (window, base) = read_from(job, 0);
    if base > 0 {
        eprintln!("AzCI: the log is larger than {} MiB: the end of it is read", MOST_READ >> 20);
    }
    // a followed log that is still written leaves its last line, if it is half written, for the next look
    let usable = if options.follow && !job.state().status.is_final() { window.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1) } else { window.len() };
    let first = pick(lines_of(&window[..usable], base, &job.log_marks(), now_ms()), options, now_ms());
    for line in &first {
        out.write_all(&render(line, options.timestamps))?;
    }
    out.flush()?;
    if !options.follow {
        return Ok(());
    }
    let mut at = base + usable as u64;
    loop {
        let ended = job.state().status.is_final();
        let (more, start) = read_from(job, at);
        let whole = if ended { more.len() } else { more.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1) };
        if whole > 0 {
            let fallback = now_ms();
            let tail = Options { follow: false, tail: None, since_ms: None, timestamps: options.timestamps };
            for line in pick(lines_of(&more[..whole], start, &job.log_marks(), fallback), &tail, fallback) {
                out.write_all(&render(&line, options.timestamps))?;
            }
            out.flush()?;
            at = start + whole as u64;
        }
        if ended {
            return Ok(());
        }
        thread::sleep(LOOK);
    }
}

/// `azci logs`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(0);
    }
    let (name, options) = parse(args)?;
    let job = store.job_named(&name)?;
    if options.plain() && agent::caller().is_agent() {
        let text = fs::read_to_string(job.log_path()).map_err(|e| e.to_string())?;
        let _ = write!(io::stdout(), "{}", agent::log_for_agent(&text, &job.log_path().display().to_string()));
        return Ok(0);
    }
    if options.plain() {
        let mut file = fs::File::open(job.log_path()).map_err(|e| e.to_string())?;
        let _ = io::copy(&mut file, &mut io::stdout());
        return Ok(0);
    }
    let mut stdout = io::stdout().lock();
    match show(&job, &options, &mut stdout) {
        Ok(()) => Ok(0),
        // the reader went away (a pipe to head)
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(0),
        Err(e) => Err(format!("logs: {e}")),
    }
}

#[cfg(test)]
#[path = "logs_test.rs"]
mod tests;
