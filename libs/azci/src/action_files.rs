//! What a step says to the steps after it: the files that `GITHUB_OUTPUT`, `GITHUB_ENV`, `GITHUB_PATH`, `GITHUB_STATE` and
//! `GITHUB_STEP_SUMMARY` name, and the older commands in its output (`::set-output name=x::y`).
//!
//! The files are in the folder of the job. A step can put anything there, also a link to a file of this machine, so a file is read only when no
//! link is on the way to it, and never more than a limit of it. A line that is not understood is an error, which fails the step as it does on
//! GitHub: a value that is lost without a word would turn an `if` of a later step.

use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::Path,
};

use crate::{fsio, step_place};

/// The files, below the folder of the job. The first three are the ones that the wrapper of a `run` step names.
pub static OUTPUT: &str = ".azci-github-output";
pub static ENV: &str = ".azci-github-env";
pub static PATH: &str = ".azci-github-path";
pub static STATE: &str = ".azci-job/state";
pub static SUMMARY: &str = ".azci-job/summary.md";
/// The values that a JavaScript action asked to blank, one JSON text in each line.
pub static MASKS: &str = ".azci-job/masks";
/// The programs that a step started and that are not in the guest.
pub static MISSING: &str = ".azci-job/missing-programs";

/// GitHub keeps at most 1 MiB of a file of outputs and of a summary; a file of variables may be larger.
const MOST_BYTES: u64 = 16 << 20;
/// The most names of one file.
const MOST_NAMES: usize = 10_000;
/// The most of a log that is read for commands.
const MOST_LOG: u64 = 1 << 30;
const LONGEST_LINE: u64 = 1 << 20;

/// `NAME=value` lines, and values of several lines between marks (`NAME<<MARK`, the lines, `MARK`). An error says the number of the line and not
/// its text: a key of several lines that was written without marks is the usual mistake.
pub fn pairs(text: &str) -> Result<Vec<(String, String)>, String> {
    let text = &crate::ci_secrets::foreign(text);
    let mut out = Vec::new();
    let mut lines = (1..).zip(text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)));
    while let Some((at, line)) = lines.next() {
        if line.is_empty() {
            continue;
        }
        if out.len() >= MOST_NAMES {
            return Err(format!("more than {MOST_NAMES} names"));
        }
        let (equals, mark) = (line.find('='), line.find("<<"));
        let several = match (equals, mark) {
            (Some(equals), Some(mark)) => mark < equals,
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (None, None) => return Err(format!("line {at} is not NAME=value")),
        };
        if !several {
            let (name, value) = line.split_once('=').unwrap_or((line, ""));
            if name.is_empty() {
                return Err(format!("line {at} has no name"));
            }
            out.push((name.to_string(), value.to_string()));
            continue;
        }
        let (name, end) = line.split_once("<<").unwrap_or((line, ""));
        if name.is_empty() || end.is_empty() {
            return Err(format!("line {at} is not NAME<<MARK"));
        }
        let mut value: Vec<&str> = Vec::new();
        loop {
            match lines.next() {
                Some((_, line)) if line == end => break,
                Some((_, line)) => value.push(line),
                None => return Err(format!("the value that begins in line {at} has no end")),
            }
        }
        out.push((name.to_string(), value.join("\n")));
    }
    Ok(out)
}

/// The text of a file that a step wrote, and the file is taken away: the next step starts with none. Empty when there is none.
pub fn take(work: &Path, file: &str) -> Result<String, String> {
    if let Some(link) = step_place::link_on_the_way(work, file) {
        return Err(format!("{} is a link", link.strip_prefix(work).unwrap_or(&link).display()));
    }
    let path = work.join(file);
    if fs::symlink_metadata(&path).is_err() {
        return Ok(String::new());
    }
    let text = fsio::read_text_capped_as(&path, file, MOST_BYTES);
    let gone = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
    gone.map_err(|e| format!("{file}: {e}"))?;
    text
}

/// Whether the folder that azci uses inside the folder of the job is a folder, and not something that a step put in its place.
pub fn folder_is_ours(work: &Path) -> Result<(), String> {
    let folder = work.join(".azci-job");
    match fs::symlink_metadata(&folder) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err("a step put something else in the place of the folder .azci-job".to_string()),
        Err(_) => fs::create_dir(&folder).map_err(|e| format!(".azci-job: {e}")),
    }
}

/// A command that a step printed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Output(String, String),
    State(String, String),
    Path(String),
    Mask(String),
    /// A command that GitHub refuses, which fails the step.
    Refused(String),
}

pub(crate) fn unescaped(text: &str) -> String {
    text.replace("%0D", "\r").replace("%0A", "\n").replace("%25", "%")
}

/// The command in one line of output; `stop` holds the word that ends a stretch without commands.
pub fn command(line: &str, stop: &mut Option<String>) -> Option<Said> {
    let text = line.trim_start().trim_end_matches(['\r', '\n']);
    let rest = text.strip_prefix("::")?;
    if let Some(word) = stop.as_ref() {
        if rest.trim_end().strip_suffix("::") == Some(word.as_str()) {
            *stop = None;
        }
        return None;
    }
    let (head, value) = rest.split_once("::")?;
    let (word, given) = head.split_once(' ').unwrap_or((head, ""));
    let name = || {
        given
            .split(',')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| key.trim() == "name")
            .map(|(_, name)| unescaped(&name.replace("%3A", ":").replace("%2C", ",")))
            .unwrap_or_default()
    };
    let value = unescaped(value);
    match word.to_ascii_lowercase().as_str() {
        "set-output" if !name().is_empty() => Some(Said::Output(name(), value)),
        "save-state" if !name().is_empty() => Some(Said::State(name(), value)),
        "set-output" | "save-state" => Some(Said::Refused(format!("the command {word} has no name"))),
        "add-path" => Some(Said::Path(value)),
        "add-mask" => Some(Said::Mask(value)),
        "set-env" => Some(Said::Refused("the command set-env is switched off, as on GitHub: write to the file GITHUB_ENV".to_string())),
        "stop-commands" => {
            *stop = Some(value);
            None
        }
        _ => None,
    }
}

/// The commands in a log, in their order.
pub fn commands_in(log: &Path) -> Vec<Said> {
    let Ok(file) = fs::File::open(log) else { return Vec::new() };
    let mut reader = BufReader::new(file.take(MOST_LOG));
    let (mut out, mut stop, mut line) = (Vec::new(), None, Vec::new());
    loop {
        line.clear();
        match reader.by_ref().take(LONGEST_LINE).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return out,
            Ok(_) if out.len() >= MOST_NAMES => return out,
            Ok(_) => {}
        }
        if line.trim_ascii_start().starts_with(b"::") {
            out.extend(command(&crate::ci_secrets::foreign(&String::from_utf8_lossy(&line)), &mut stop));
        }
    }
}

#[cfg(test)]
#[path = "action_files_test.rs"]
mod tests;
