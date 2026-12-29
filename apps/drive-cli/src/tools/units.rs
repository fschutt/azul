//! The text of what `azdrive hook install` writes: a systemd service and timer, a file of
//! `/etc/cron.d`, a block of a user's crontab, and the job file. Pure functions: a test reads the
//! text, nothing is written here.
//!
//! Everything that azdrive writes carries a marker with the job name, `azdrive-hook v1 job=NAME`.
//! The commands change or remove a file or a block only when its marker is there. A file of the same
//! name without the marker belongs to somebody else and is never touched.

use std::path::Path;

use super::{
    exit::{self, Failure},
    schedule::Schedule,
};

/// The word that tells that azdrive wrote a file or a block.
pub static MARKER: &str = "azdrive-hook v1";
/// The most characters of a job name.
pub const JOB_CHARS_MAX: usize = 48;

/// Where a hook runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// For the whole computer; needs root.
    System,
    /// For one user.
    User,
}

impl Scope {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Scope::System => "system",
            Scope::User => "user",
        }
    }
}

/// A job name is a part of a file name and of a unit name: letters, digits, `_` and `-`.
#[must_use]
pub fn valid_job(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= JOB_CHARS_MAX
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// `azdrive-hook v1 job=nightly`
#[must_use]
pub fn job_marker(job: &str) -> String {
    format!("{MARKER} job={job}")
}

/// `azdrive-hook v1 job=nightly scope=system`
#[must_use]
pub fn marker(job: &str, scope: Scope) -> String {
    format!("{MARKER} job={job} scope={}", scope.word())
}

/// Whether the text carries the marker of this job in its first lines.
#[must_use]
pub fn is_marked(text: &str, job: &str) -> bool {
    let wanted = format!("{MARKER} job={job}");
    text.lines().take(8).any(|line| {
        line.find(&wanted)
            .is_some_and(|at| line.get(at + wanted.len()..).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ') || rest.starts_with("-->")))
    })
}

/// The job name of the marker in the first lines of a text.
#[must_use]
pub fn marked_job(text: &str) -> Option<String> {
    text.lines().take(8).find_map(|line| {
        let at = line.find(MARKER)?;
        let rest = line.get(at + MARKER.len()..)?.trim_start();
        let name = rest.strip_prefix("job=")?.split([' ', '\t']).next()?;
        let name = name.trim_end_matches("-->");
        valid_job(name).then(|| name.to_string())
    })
}

/// What the text of the units needs to know.
pub struct UnitInput<'a> {
    pub job: &'a str,
    pub scope: Scope,
    pub exe: &'a Path,
    pub schedule: &'a Schedule,
    /// Where the job file, the login and the keys are, as the job sees them.
    pub config_dir: &'a Path,
    /// Where the job keeps its status and its work folders.
    pub state_dir: &'a Path,
    /// The `PATH` the job gets: the one of the install.
    pub path_var: Option<&'a str>,
    /// The user the job runs as (system scope).
    pub run_as: Option<&'a str>,
}

fn control_free(what: &str, text: &str) -> Result<(), Failure> {
    if text.chars().any(char::is_control) {
        return Err(Failure::usage(format!("{what} holds a control character")));
    }
    Ok(())
}

/// A word of a systemd `ExecStart=`: quoted when it needs it, with `%` and `$` doubled.
fn systemd_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '=' | ',' | ':' | '@'));
    if plain {
        return text.to_string();
    }
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

/// The `PATH` entries that a scheduler can carry: absolute, and nothing a shell would read.
#[must_use]
pub fn usable_path(path_var: &str) -> Option<String> {
    let kept: Vec<&str> = path_var
        .split(':')
        .filter(|entry| {
            entry.starts_with('/')
                && !entry.is_empty()
                && entry
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '@'))
        })
        .collect();
    (!kept.is_empty()).then(|| kept.join(":"))
}

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

/// Where the job file of the input is.
fn job_path_text(input: &UnitInput<'_>) -> String {
    path_text(&input.config_dir.join("jobs").join(format!("{}.job", input.job)))
}

/// The `.service` file of a job.
///
/// # Errors
///
/// A usage failure (64) for a value with a control character in it.
pub fn systemd_service(input: &UnitInput<'_>) -> Result<String, Failure> {
    for (what, text) in [
        ("the program path", path_text(input.exe)),
        ("the config folder", path_text(input.config_dir)),
        ("the state folder", path_text(input.state_dir)),
    ] {
        control_free(what, &text)?;
    }
    let mut out = String::new();
    out.push_str(&format!("# {}\n", marker(input.job, input.scope)));
    out.push_str(&format!("# Written by `azdrive hook install`. The job itself: {}\n", job_path_text(input)));
    let scope_flag = if input.scope == Scope::System { " --system" } else { " --user" };
    out.push_str(&format!("# Remove it with: azdrive hook uninstall {}{scope_flag}\n", input.job));
    out.push_str("[Unit]\n");
    out.push_str(&format!("Description=azdrive backup job {}\n", input.job));
    if input.scope == Scope::System {
        out.push_str("After=network-online.target\nWants=network-online.target\n");
    }
    out.push_str("\n[Service]\nType=oneshot\n");
    out.push_str(&format!(
        "ExecStart={} backup run {}\n",
        systemd_word(&path_text(input.exe)),
        systemd_word(input.job)
    ));
    if let Some(user) = input.run_as {
        out.push_str(&format!("User={}\n", systemd_word(user)));
    }
    out.push_str(&format!("Environment={}\n", systemd_word(&format!("AZDRIVE_CONFIG_DIR={}", path_text(input.config_dir)))));
    out.push_str(&format!("Environment={}\n", systemd_word(&format!("AZDRIVE_STATE_DIR={}", path_text(input.state_dir)))));
    if let Some(path) = input.path_var.and_then(usable_path) {
        out.push_str(&format!("Environment={}\n", systemd_word(&format!("PATH={path}"))));
    }
    if input.scope == Scope::System {
        out.push_str(&format!("StateDirectory=azdrive/{}\nStateDirectoryMode=0700\n", input.job));
    }
    out.push_str("Nice=10\nNoNewPrivileges=yes\n");
    Ok(out)
}

/// The `.timer` file of a job.
#[must_use]
pub fn systemd_timer(input: &UnitInput<'_>) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n", marker(input.job, input.scope)));
    out.push_str("# Written by `azdrive hook install`.\n");
    out.push_str("[Unit]\n");
    out.push_str(&format!("Description=azdrive backup job {} ({})\n", input.job, input.schedule.describe()));
    out.push_str("\n[Timer]\n");
    out.push_str(&format!("OnCalendar={}\n", input.schedule.on_calendar()));
    out.push_str("Persistent=true\n");
    out.push_str(&format!("Unit=azdrive-{}.service\n", input.job));
    out.push_str("\n[Install]\nWantedBy=timers.target\n");
    out
}

/// A word that a crontab line can carry without quoting: no space, no `%` (cron turns it into a
/// line break), nothing a shell reads.
fn cron_word(what: &str, text: &str) -> Result<String, Failure> {
    let ok = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '=' | ',' | ':' | '@'));
    if ok {
        Ok(text.to_string())
    } else {
        Err(Failure::new(
            exit::USAGE,
            "unsafe-path",
            format!(
                "{what} \"{text}\" has a space or a character that cron or a shell reads. Use a path without them (a symbolic link will do) with --exe"
            ),
        ))
    }
}

/// The line of a cron job, without the user column.
fn cron_command(input: &UnitInput<'_>) -> Result<String, Failure> {
    let exe = cron_word("the program path", &path_text(input.exe))?;
    let job = cron_word("the job name", input.job)?;
    // Quiet: cron mails every line a job prints. A failure is still printed, so it still arrives.
    Ok(format!("{exe} backup run {job} --quiet"))
}

/// The file `/etc/cron.d/azdrive-<job>`.
///
/// # Errors
///
/// A usage failure (64, `unsafe-path`) for a path that cron cannot carry.
pub fn cron_d(input: &UnitInput<'_>) -> Result<String, Failure> {
    let command = cron_command(input)?;
    let user = input.run_as.unwrap_or("root");
    let user = cron_word("the user name", user)?;
    let mut out = String::new();
    out.push_str(&format!("# {}\n", marker(input.job, input.scope)));
    out.push_str(&format!("# Written by `azdrive hook install`. The job itself: {}\n", job_path_text(input)));
    out.push_str(&format!("# Remove it with: azdrive hook uninstall {} --system\n", input.job));
    out.push_str("SHELL=/bin/sh\n");
    if let Some(path) = input.path_var.and_then(usable_path) {
        out.push_str(&format!("PATH={path}\n"));
    }
    out.push_str(&format!("AZDRIVE_CONFIG_DIR={}\n", cron_word("the config folder", &path_text(input.config_dir))?));
    out.push_str(&format!("AZDRIVE_STATE_DIR={}\n", cron_word("the state folder", &path_text(input.state_dir))?));
    out.push_str(&format!("{} {user} {command}\n", input.schedule.cron_fields()));
    Ok(out)
}

/// The block of a user's crontab, from its `BEGIN` line to its `END` line. A variable of a crontab
/// holds for every line below it, so the `PATH` goes in front of the command, not on a line of its
/// own.
///
/// # Errors
///
/// A usage failure (64, `unsafe-path`) for a path that cron cannot carry.
pub fn crontab_block(input: &UnitInput<'_>) -> Result<String, Failure> {
    let command = cron_command(input)?;
    let with_path = match input.path_var.and_then(usable_path) {
        Some(path) => format!("PATH={path} {command}"),
        None => command,
    };
    let mut out = String::new();
    out.push_str(&format!("# BEGIN {MARKER} job={}\n", input.job));
    out.push_str("# Written by `azdrive hook install`. Do not edit between BEGIN and END.\n");
    out.push_str(&format!("# Remove it with: azdrive hook uninstall {} --user\n", input.job));
    out.push_str(&format!("{} {with_path}\n", input.schedule.cron_fields()));
    out.push_str(&format!("# END {MARKER} job={}\n", input.job));
    Ok(out)
}

/// What a change of a crontab did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Updated,
    Unchanged,
}

fn block_range(lines: &[&str], job: &str) -> Result<Option<(usize, usize)>, Failure> {
    let begin = format!("# BEGIN {MARKER} job={job}");
    let end = format!("# END {MARKER} job={job}");
    let Some(from) = lines.iter().position(|l| l.trim_end() == begin) else {
        return Ok(None);
    };
    let to = lines
        .iter()
        .enumerate()
        .skip(from + 1)
        .find(|(_, l)| l.trim_end() == end)
        .map(|(i, _)| i)
        .ok_or_else(|| {
            Failure::config(
                "markers-broken",
                format!("the crontab has a line \"{begin}\" and no \"{end}\" after it. Mend or remove the lines by hand: crontab -e"),
            )
        })?;
    Ok(Some((from, to)))
}

/// The crontab with the block of the job added or replaced.
///
/// # Errors
///
/// A failure (78, `markers-broken`) for a block that has no end.
pub fn upsert_block(existing: &str, job: &str, block: &str) -> Result<(String, Change), Failure> {
    let lines: Vec<&str> = existing.lines().collect();
    let new_lines: Vec<&str> = block.lines().collect();
    match block_range(&lines, job)? {
        Some((from, to)) => {
            let old = lines.get(from..=to).unwrap_or(&[]);
            if old == new_lines.as_slice() {
                return Ok((existing.to_string(), Change::Unchanged));
            }
            let mut out: Vec<&str> = lines.get(..from).unwrap_or(&[]).to_vec();
            out.extend(new_lines);
            out.extend(lines.get(to + 1..).unwrap_or(&[]));
            Ok((format!("{}\n", out.join("\n")), Change::Updated))
        }
        None => {
            let mut text = existing.to_string();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(block);
            Ok((text, Change::Added))
        }
    }
}

/// The crontab without the block of the job, and whether there was one.
///
/// # Errors
///
/// A failure (78, `markers-broken`) for a block that has no end.
pub fn remove_block(existing: &str, job: &str) -> Result<(String, bool), Failure> {
    let lines: Vec<&str> = existing.lines().collect();
    match block_range(&lines, job)? {
        None => Ok((existing.to_string(), false)),
        Some((from, to)) => {
            let mut out: Vec<&str> = lines.get(..from).unwrap_or(&[]).to_vec();
            out.extend(lines.get(to + 1..).unwrap_or(&[]));
            let text = if out.is_empty() { String::new() } else { format!("{}\n", out.join("\n")) };
            Ok((text, true))
        }
    }
}

/// The block of the job in a crontab, as lines, and its time fields.
#[must_use]
pub fn block_schedule(existing: &str, job: &str) -> Option<String> {
    let lines: Vec<&str> = existing.lines().collect();
    let (from, to) = block_range(&lines, job).ok().flatten()?;
    lines.get(from + 1..to)?.iter().find(|l| !l.trim_start().starts_with('#')).map(|l| first_fields(l, 5))
}

/// The first `n` words of a line, joined by one space.
#[must_use]
pub fn first_fields(line: &str, n: usize) -> String {
    line.split_whitespace().take(n).collect::<Vec<_>>().join(" ")
}

/// The text of a job file: the arguments, one per line, below the marker.
///
/// # Errors
///
/// A usage failure (64) for an argument that cannot be one line of a job file.
pub fn job_file(job: &str, args: &[String]) -> Result<String, Failure> {
    let mut out = format!("# {MARKER} job={job}\n# Written by `azdrive hook install`. One argument per line.\n");
    for arg in args {
        if arg.is_empty() || arg.contains(['\n', '\r']) || arg.trim_start().starts_with('#') || arg.trim().is_empty() {
            return Err(Failure::usage(format!(
                "the job cannot hold the argument \"{}\": a job file has one argument per line, and no empty one and none that starts with #",
                arg.chars().take(40).collect::<String>().replace(['\n', '\r'], " ")
            )));
        }
        out.push_str(arg);
        out.push('\n');
    }
    Ok(out)
}

/// What the label of every launchd job of azdrive starts with.
pub static LAUNCHD_PREFIX: &str = "io.azul.azdrive.";

/// The label of the launchd job of a job.
#[must_use]
pub fn launchd_label(job: &str) -> String {
    format!("{LAUNCHD_PREFIX}{job}")
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The property list of a launchd job: a `LaunchAgents` file for a user, a `LaunchDaemons` file
/// for the system.
///
/// # Errors
///
/// A usage failure (64) for a value with a control character in it.
pub fn launchd_plist(input: &UnitInput<'_>, log: &Path) -> Result<String, Failure> {
    for (what, text) in [
        ("the program path", path_text(input.exe)),
        ("the config folder", path_text(input.config_dir)),
        ("the state folder", path_text(input.state_dir)),
    ] {
        control_free(what, &text)?;
    }
    if input.job.contains("--") {
        // The marker is an XML comment, and a comment cannot hold two hyphens in a row.
        return Err(Failure::usage(format!(
            "\"{}\" has two hyphens in a row, which a launchd property list cannot carry. Use one hyphen or an underscore",
            input.job
        )));
    }
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!("<!-- {} -->\n", marker(input.job, input.scope)));
    out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    out.push_str("<plist version=\"1.0\">\n<dict>\n");
    out.push_str(&format!("\t<key>Label</key>\n\t<string>{}</string>\n", xml(&launchd_label(input.job))));
    out.push_str("\t<key>ProgramArguments</key>\n\t<array>\n");
    for word in [path_text(input.exe), "backup".to_string(), "run".to_string(), input.job.to_string()] {
        out.push_str(&format!("\t\t<string>{}</string>\n", xml(&word)));
    }
    out.push_str("\t</array>\n");
    out.push_str("\t<key>StartCalendarInterval</key>\n\t<dict>\n");
    for (key, value) in input.schedule.launchd_interval() {
        out.push_str(&format!("\t\t<key>{key}</key>\n\t\t<integer>{value}</integer>\n"));
    }
    out.push_str("\t</dict>\n");
    out.push_str("\t<key>EnvironmentVariables</key>\n\t<dict>\n");
    out.push_str(&format!("\t\t<key>AZDRIVE_CONFIG_DIR</key>\n\t\t<string>{}</string>\n", xml(&path_text(input.config_dir))));
    out.push_str(&format!("\t\t<key>AZDRIVE_STATE_DIR</key>\n\t\t<string>{}</string>\n", xml(&path_text(input.state_dir))));
    if let Some(path) = input.path_var.and_then(usable_path) {
        out.push_str(&format!("\t\t<key>PATH</key>\n\t\t<string>{}</string>\n", xml(&path)));
    }
    out.push_str("\t</dict>\n");
    if let Some(user) = input.run_as {
        out.push_str(&format!("\t<key>UserName</key>\n\t<string>{}</string>\n", xml(user)));
    }
    out.push_str(&format!("\t<key>StandardErrorPath</key>\n\t<string>{}</string>\n", xml(&path_text(log))));
    out.push_str(&format!("\t<key>StandardOutPath</key>\n\t<string>{}</string>\n", xml(&path_text(log))));
    out.push_str("\t<key>ProcessType</key>\n\t<string>Background</string>\n");
    out.push_str("\t<key>LowPriorityIO</key>\n\t<true/>\n");
    out.push_str("</dict>\n</plist>\n");
    Ok(out)
}
