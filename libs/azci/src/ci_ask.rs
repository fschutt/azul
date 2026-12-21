//! A job of a workflow run that goes to another machine: what is asked of that machine ([`Ask`]), what it answers ([`Answer`]), and
//! the one place that decides whether an answer counts ([`judge`]).
//!
//! The question travels as the command of a signed job of the mesh, one line: `@azci-ci {json}`. A machine whose azci is older than
//! this hands the line to bash, which knows no such program, so the job fails there and never passes by accident.
//!
//! The answer is the file `result.json` of the folder that comes back, beside the artifacts:
//!
//! ```text
//! <work folder of the job here>/result.json    {"v":1,"ask":"<digest of the question>","exit":0,"report":{..},"artifacts":[..],"files":[..]}
//!                               art/<artifact>/...
//! ```
//!
//! The rule of [`judge`]: a job passed when the other machine says `passed` with exit 0, and the answer is there, answers THIS
//! question, says exit 0, holds a report that says the job ran, and names exactly the files that arrived, each with its digest. Anything
//! else is no pass, and the reason says what was missing.

use std::{
    collections::BTreeMap,
    fs,
    path::Path,
};

use serde_json::{json, Value};

use crate::fsio::io_error;

/// The first word of the command of such a job.
pub const MARK: &str = "@azci-ci ";
/// The version of the question and the answer. A machine tells the one it knows, and a run sends jobs to machines of the same one.
pub const PROTOCOL: u64 = 1;
/// The folder of the tree that carries what the jobs before it uploaded: `<GIVEN>/<number of the need>/<artifact>/...`.
pub const GIVEN: &str = ".azci-given";
/// The name of the answer, and of the folder of the artifacts beside it.
pub const RESULT: &str = "result.json";
pub const ART: &str = "art";
/// The most bytes of an answer that are read.
pub const MOST_RESULT_BYTES: u64 = 32 << 20;
/// The most files of the artifacts of one job, one less than what a machine of the mesh sends back (the answer is a file too).
pub const MOST_ART_FILES: usize = 19_999;
/// The most tools, needs, artifacts and variables of one question.
const MOST_NAMES: usize = 256;

/// A job this one waited for, and the artifacts of it that come along.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Need {
    pub id: String,
    /// The names of its artifacts: the folders of `<GIVEN>/<number>`. A name with no file has an empty folder.
    pub artifacts: Vec<String>,
}

/// What is asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    /// The code of the run and which try of the job this is: two questions of one run are never the same text.
    pub run: String,
    pub attempt: u32,
    /// The workflow file as a path below the checkout, the job in it, and the cell of its matrix.
    pub file: String,
    pub key: String,
    pub id: String,
    pub tools: Vec<String>,
    pub no_cache: bool,
    pub bust: Vec<String>,
    /// `GITHUB_SHA` and the others, as the machine that starts the run has them.
    pub variables: Vec<(String, String)>,
    pub needs: Vec<Need>,
    /// The names of the secrets that come sealed beside the job. The values are never part of the question.
    pub secrets: Vec<String>,
}

/// Whether the command of a job is such a question.
pub fn is_ask(command: &str) -> bool {
    command.starts_with(MARK)
}

/// The digest that an answer names: the one of the whole command.
pub fn digest_of(command: &str) -> String {
    crate::dircache::hex_of(command.as_bytes())
}

fn texts(value: &Value, key: &str) -> Result<Vec<String>, String> {
    let list = value.get(key).and_then(Value::as_array).ok_or_else(|| format!("the workflow job has no {key}"))?;
    if list.len() > MOST_NAMES {
        return Err(format!("the workflow job names {} {key}; the most is {MOST_NAMES}", list.len()));
    }
    list.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("the workflow job has {key} that are no text"))).collect()
}

impl Ask {
    pub fn to_command(&self) -> String {
        let value = json!({
            "v": PROTOCOL, "run": self.run, "attempt": self.attempt, "file": self.file, "key": self.key, "id": self.id, "tools": self.tools,
            "no_cache": self.no_cache, "bust": self.bust, "variables": self.variables.iter().map(|(n, v)| json!([n, v])).collect::<Vec<_>>(),
            "needs": self.needs.iter().map(|n| json!({"id": n.id, "artifacts": n.artifacts})).collect::<Vec<_>>(), "secrets": self.secrets,
        });
        format!("{MARK}{value}")
    }

    /// Reads a question from another machine: every part must be there and well formed, since the parts become arguments, folder names
    /// and variables here.
    pub fn parse(command: &str) -> Result<Ask, String> {
        let text = command.strip_prefix(MARK).ok_or("this is no workflow job")?;
        let value: Value = serde_json::from_str(text).map_err(|e| format!("the workflow job is no JSON: {e}"))?;
        if value.get("v").and_then(Value::as_u64) != Some(PROTOCOL) {
            return Err("the workflow job is of a version this AzCI does not read".to_string());
        }
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("the workflow job has no {key}"));
        let mut variables = Vec::new();
        for pair in value.get("variables").and_then(Value::as_array).ok_or("the workflow job has no variables")?.iter().take(MOST_NAMES) {
            let (name, held) = (pair.get(0).and_then(Value::as_str), pair.get(1).and_then(Value::as_str));
            let (Some(name), Some(held)) = (name, held) else { return Err("the workflow job has a variable that is no pair".to_string()) };
            // only what GitHub sets for a run: nothing that steers a program of this machine (PATH, LD_PRELOAD, AZCI_...)
            if !name.starts_with("GITHUB_") || !name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') || held.contains(char::is_control) {
                return Err(format!("the workflow job sets the variable {name:?}, which this machine does not take"));
            }
            variables.push((name.to_string(), held.to_string()));
        }
        let mut needs = Vec::new();
        for need in value.get("needs").and_then(Value::as_array).ok_or("the workflow job has no needs")? {
            if needs.len() >= MOST_NAMES {
                return Err(format!("the workflow job waits for more than {MOST_NAMES} jobs"));
            }
            let artifacts = texts(need, "artifacts")?;
            if let Some(bad) = artifacts.iter().find(|name| !is_folder_name(name)) {
                return Err(format!("the artifact name {bad:?} is not a folder name"));
            }
            needs.push(Need { id: need.get("id").and_then(Value::as_str).ok_or("a need has no id")?.to_string(), artifacts });
        }
        let ask = Ask {
            run: text("run")?,
            attempt: value.get("attempt").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or("the workflow job has no attempt")?,
            file: text("file")?,
            key: text("key")?,
            id: text("id")?,
            tools: texts(&value, "tools")?,
            no_cache: value.get("no_cache").and_then(Value::as_bool).ok_or("the workflow job has no no_cache")?,
            bust: texts(&value, "bust")?,
            variables,
            needs,
            secrets: texts(&value, "secrets")?,
        };
        if !is_plain(&ask.file) {
            return Err(format!("the workflow file {:?} is not a path below the checkout", ask.file));
        }
        // these become words of a command line: none of them may be read as an option
        for word in [&ask.file, &ask.key, &ask.id].into_iter().chain(&ask.tools).chain(&ask.bust) {
            if word.is_empty() || word.starts_with('-') || word.contains(char::is_control) {
                return Err(format!("the workflow job names {word:?}, which this machine does not take"));
            }
        }
        Ok(ask)
    }
}

/// A path below a folder: no root, no `..`, no empty part.
pub fn is_plain(path: &str) -> bool {
    // on Windows a backslash is a separator too, and a colon names a drive or a stream
    let foreign = cfg!(windows) && path.contains(['\\', ':']);
    !foreign && !path.is_empty() && !path.contains('\0') && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// One part of a path.
pub fn is_folder_name(name: &str) -> bool {
    is_plain(name) && !name.contains('/')
}

/// A file of the artifacts, as the answer names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    /// Below the folder of the artifacts, with `/`: `<artifact>/<path>`.
    pub path: String,
    pub bytes: u64,
    /// `sha384:<hex>`
    pub digest: String,
}

/// Every file below `root` with its digest, by path. An entry that is no plain file (a link, a pipe), a name that is no UTF-8, a folder
/// that cannot be read and a list over `most` files are errors: a list never leaves something out in silence.
pub fn rows_of(root: &Path, most: usize) -> Result<Vec<FileRow>, String> {
    let mut rows = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).map_err(|e| io_error(&folder, &e))? {
            let entry = entry.map_err(|e| io_error(&folder, &e))?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| io_error(&path, &e))?;
            if meta.is_dir() {
                folders.push(path);
                continue;
            }
            let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
            let name = relative.to_str().ok_or_else(|| format!("the file name {} is not UTF-8", relative.display()))?.replace('\\', "/");
            if !meta.is_file() {
                return Err(format!("{name} is no plain file: only files and folders are kept"));
            }
            if rows.len() >= most {
                return Err(format!("the artifacts have more than {most} files: put them in one archive"));
            }
            rows.push(FileRow { path: name, bytes: meta.len(), digest: crate::replicate::sha384_of(&path)? });
        }
    }
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(rows)
}

/// The names of the folders directly below `root`, sorted: the artifacts. A missing folder has none.
pub fn artifacts_in(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort();
    names
}

/// What comes back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// [`digest_of`] the question.
    pub ask: String,
    /// The exit code of `azci job`; `None` when a signal ended it or azci stopped it.
    pub exit: Option<i32>,
    /// Why the machine stopped the job, when it did (its time was over, the disk was full).
    pub stopped: String,
    /// The report of `azci job --json`.
    pub report: Value,
    pub artifacts: Vec<String>,
    pub files: Vec<FileRow>,
    /// How many bytes of log the job has there.
    pub log_bytes: u64,
}

impl Answer {
    pub fn to_text(&self) -> String {
        json!({
            "v": PROTOCOL, "ask": self.ask, "exit": self.exit, "stopped": self.stopped, "report": self.report, "artifacts": self.artifacts,
            "files": self.files.iter().map(|f| json!({"p": f.path, "s": f.bytes, "h": f.digest})).collect::<Vec<_>>(), "log_bytes": self.log_bytes,
        })
        .to_string()
    }

    pub fn parse(text: &str) -> Result<Answer, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| format!("the answer is no JSON: {e}"))?;
        if value.get("v").and_then(Value::as_u64) != Some(PROTOCOL) {
            return Err("the answer is of a version this AzCI does not read".to_string());
        }
        let mut files = Vec::new();
        for file in value.get("files").and_then(Value::as_array).ok_or("the answer has no files")? {
            let path = file.get("p").and_then(Value::as_str).filter(|p| is_plain(p)).ok_or("a file of the answer has no path")?;
            files.push(FileRow {
                path: path.to_string(),
                bytes: file.get("s").and_then(Value::as_u64).ok_or("a file of the answer has no size")?,
                digest: file.get("h").and_then(Value::as_str).ok_or("a file of the answer has no digest")?.to_string(),
            });
        }
        // `exit` is always there: a missing one is an answer that was cut, a null one a job that a signal ended
        let exit = match value.get("exit") {
            Some(Value::Null) => None,
            Some(number) => Some(number.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or("the exit code of the answer is no number")?),
            None => return Err("the answer has no exit code".to_string()),
        };
        Ok(Answer {
            ask: value.get("ask").and_then(Value::as_str).ok_or("the answer names no question")?.to_string(),
            exit,
            stopped: value.get("stopped").and_then(Value::as_str).unwrap_or("").to_string(),
            report: value.get("report").cloned().ok_or("the answer has no report")?,
            artifacts: texts(&value, "artifacts")?,
            files,
            log_bytes: value.get("log_bytes").and_then(Value::as_u64).ok_or("the answer has no size of the log")?,
        })
    }
}

/// The report of `azci job --json` in what it printed: the last JSON document of the text. `azci job` says a few lines before it.
pub fn report_in(text: &str) -> Value {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return value;
    }
    let start = if text.starts_with("{\n") { Some(0) } else { text.rfind("\n{\n").map(|at| at + 1) };
    start.and_then(|at| serde_json::from_str(&text[at..]).ok()).unwrap_or(Value::Null)
}

/// The results of a report that count as a pass, as `job_run::Report::result` words them.
static GOOD: [&str; 4] = ["passed", "assumed", "approximated", "assumed, approximated"];

/// Whether the report of a job with exit 0 says that the job passed. A job that says 0 and gives no report, or one that says another
/// thing, has no pass: something ended in a way nobody planned.
pub fn report_passes(report: &Value) -> Result<(), String> {
    let result = report.get("result").and_then(Value::as_str).ok_or("it gave no report of its steps")?;
    if !GOOD.contains(&result) {
        return Err(format!("its report says {result:?}"));
    }
    let steps = report.get("steps").and_then(Value::as_array).ok_or("its report has no steps")?;
    if let Some(step) = steps.iter().find(|s| s["state"] == "failed") {
        return Err(format!("its report has the failed step {}", step["n"]));
    }
    Ok(())
}

/// Reads and checks the answer in `folder` (where the files of the job arrived) to the question with the digest `ask`. `status` and
/// `exit` are what the other machine says of the job. An error is a job without a usable answer.
pub fn judge(ask: &str, status: &str, exit: Option<i32>, folder: &Path) -> Result<Answer, String> {
    let file = folder.join(RESULT);
    let art = folder.join(ART);
    for (path, what) in [(&file, "answer"), (&art, "folder of the artifacts")] {
        if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(format!("the {what} is a link"));
        }
    }
    let text = crate::fsio::read_text_capped_as(&file, "the answer", MOST_RESULT_BYTES).map_err(|why| format!("no answer came back ({why})"))?;
    let answer = Answer::parse(&text)?;
    if answer.ask != ask {
        return Err("the answer is to another question".to_string());
    }
    if (status == "passed") != (answer.exit == Some(0)) || (status == "passed" && exit != Some(0)) {
        return Err(format!("the machine says {status} and the answer says exit {}", answer.exit.map_or("none".to_string(), |e| e.to_string())));
    }
    // an artifact with no file in it has no folder in the transfer
    for name in &answer.artifacts {
        if !is_folder_name(name) {
            return Err(format!("the artifact name {name:?} is not a folder name"));
        }
        fs::create_dir_all(art.join(name)).map_err(|e| io_error(&art, &e))?;
    }
    let here: BTreeMap<String, FileRow> = if art.is_dir() { rows_of(&art, usize::MAX)?.into_iter().map(|row| (row.path.clone(), row)).collect() } else { BTreeMap::new() };
    for row in &answer.files {
        match here.get(&row.path) {
            None => return Err(format!("the file {} of an artifact did not arrive", row.path)),
            Some(found) if found != row => return Err(format!("the file {} of an artifact is not the one the job made", row.path)),
            Some(_) => {}
        }
    }
    if here.len() != answer.files.len() {
        return Err(format!("{} files arrived and the answer names {}", here.len(), answer.files.len()));
    }
    Ok(answer)
}

#[cfg(test)]
#[path = "ci_ask_test.rs"]
mod tests;
