//! The secrets of a job from the program that holds the keyring. The AzCI of the install script has no window and so no system
//! keyring. AzWorkspace has one, and it keeps the secrets of jobs in it. So this AzCI asks AzWorkspace for the secrets a job names:
//!
//! 1. AzWorkspace writes the path of its program into `keeper` in the node folder ([`note`]), each time a secret is saved there.
//! 2. `azci run --secret NAME` starts that program with [`VERB`], and gives it the names and the scopes on its stdin ([`ask`]).
//! 3. AzWorkspace makes the same checks AzCI makes (an agent needs a person at the terminal), reads the values and writes them to
//!    its stdout, which is a pipe to AzCI ([`serve`]). They are on no command line, in no variable and in no file.
//!
//! The note and the program must belong to the user (the program may belong to root), and no other account may write them.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azlin_secrets::{Keyring, Zeroizing};
use serde_json::{json, Value};

use crate::{
    private,
    secrets::{self, Values, Wanted},
};

/// The verb of AzWorkspace that answers [`ask`].
pub const VERB: &str = "ci-secrets";
/// The note with the path of the program, in the node folder.
const NOTE_FILE: &str = "keeper";
/// The most of the note and of a request that is read, and the most entries of one list of a request.
const MOST_NOTE_BYTES: u64 = 4096;
const MOST_REQUEST_BYTES: u64 = 256 * 1024;
const MOST_NAMES: usize = 1024;

/// Notes in the node folder `root` that `program` holds the keyring. A note that says so already stays.
///
/// # Errors
///
/// The path is not absolute or not text, or the note cannot be written.
pub fn note(root: &Path, program: &Path) -> Result<(), String> {
    let text = program.to_str().filter(|_| program.is_absolute()).ok_or("the path of the program is not usable")?;
    let file = root.join(NOTE_FILE);
    if std::fs::read_to_string(&file).is_ok_and(|now| now == text) {
        return Ok(());
    }
    private::make_folder(root).map_err(|e| format!("{}: {e}", root.display()))?;
    private::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))
}

/// Whether the program may be trusted with the question: a file of this user or of root that no other account can write. `note` was
/// checked to belong to this user, so its owner is the user.
fn check_program(program: &Path, note: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(program).map_err(|e| format!("{}: {e}. Open AzWorkspace once, then Runners, Stores", program.display()))?;
    if !meta.is_file() || !program.is_absolute() {
        return Err(format!("{} is no program", program.display()));
    }
    #[cfg(not(unix))]
    let _ = note;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let me = std::fs::metadata(note).map_err(|e| format!("{}: {e}", note.display()))?.uid();
        if meta.mode() & 0o022 != 0 || (meta.uid() != 0 && meta.uid() != me) {
            return Err(format!("{}: another account can change this program, so it gets no question about secrets", program.display()));
        }
    }
    Ok(())
}

/// The program the note names; `None` when there is no note.
fn program_in(root: &Path) -> Result<Option<PathBuf>, String> {
    let note = root.join(NOTE_FILE);
    let Some(file) = private::open_checked(&note)? else { return Ok(None) };
    let mut text = String::new();
    file.take(MOST_NOTE_BYTES).read_to_string(&mut text).map_err(|e| format!("{NOTE_FILE}: {e}"))?;
    let program = PathBuf::from(text.trim());
    check_program(&program, &note)?;
    Ok(Some(program))
}

fn request_of(wanted: &Wanted, runner: &str) -> Value {
    json!({
        "v": 1,
        "runner": runner,
        "names": wanted.names,
        "repository": wanted.repository,
        "environment": wanted.environment,
        "store": wanted.store,
        "read_by_tools": wanted.read_by_tools,
    })
}

fn wanted_of(request: &Value) -> Result<(Wanted, String), String> {
    if request["v"] != 1 {
        return Err("this question about secrets is not one this version answers: update AzWorkspace".to_string());
    }
    let list = |key: &str| request[key].as_array().map(Vec::as_slice).unwrap_or_default();
    if list("names").len() > MOST_NAMES || list("read_by_tools").len() > MOST_NAMES {
        return Err(format!("a job names at most {MOST_NAMES} secrets"));
    }
    let text = |key: &str| request[key].as_str().map(str::to_string);
    let pair = |entry: &Value| Some((entry[0].as_str()?.to_string(), entry[1].as_str()?.to_string()));
    let wanted = Wanted {
        names: list("names").iter().filter_map(Value::as_str).map(str::to_string).collect(),
        repository: text("repository"),
        environment: text("environment"),
        store: text("store"),
        read_by_tools: list("read_by_tools").iter().filter_map(pair).collect(),
    };
    Ok((wanted, text("runner").unwrap_or_default()))
}

/// The secrets of a job on `runner`, from the program the note in `root` names. What that program says goes to the terminal.
///
/// # Errors
///
/// No program is noted, it may not be trusted, or it gave no secrets (it has said why).
pub fn ask(root: &Path, wanted: &Wanted, runner: &str) -> Result<Values, String> {
    let program = program_in(root)?.ok_or("this AzCI has no system keyring. Save the secret in AzWorkspace: open Runners, then Stores")?;
    let failed = |e: std::io::Error| format!("{}: {e}", program.display());
    let mut child = Command::new(&program).arg(VERB).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(failed)?;
    if let Some(mut stdin) = child.stdin.take() {
        // a program that ended early is told by its exit code
        let _ = stdin.write_all(request_of(wanted, runner).to_string().as_bytes());
    }
    let mut packed = Zeroizing::new(Vec::new());
    if let Some(stdout) = child.stdout.take() {
        stdout.take(secrets::LARGEST_PACK as u64).read_to_end(&mut packed).map_err(failed)?;
    }
    let ended = child.wait().map_err(failed)?;
    if !ended.success() {
        return Err("AzWorkspace gave no secrets, see above".to_string());
    }
    secrets::unpack(&packed)
}

/// Answers the question on `input` with the values on `output`: what AzWorkspace runs for [`VERB`]. `refused` is asked for each
/// secret with the runner and the name, and says why that runner does not get it. One refusal and the job gets none.
///
/// # Errors
///
/// In words: the question cannot be read, an agent asked and no person said yes, a secret is not there, or the runner may not have it.
pub fn serve(root: &Path, keyring: Box<dyn Keyring>, refused: &dyn Fn(&str, &str) -> Option<String>, input: impl Read, mut output: impl Write) -> Result<(), String> {
    let mut text = String::new();
    input.take(MOST_REQUEST_BYTES).read_to_string(&mut text).map_err(|e| format!("the question about secrets: {e}"))?;
    let request: Value = serde_json::from_str(&text).map_err(|_| "this program answers AzCI, which writes its question to stdin".to_string())?;
    let (wanted, runner) = wanted_of(&request)?;
    let values = secrets::for_job_with(root, keyring, &wanted, &runner)?;
    if let Some(why) = values.keys().find_map(|name| refused(&runner, name)) {
        return Err(why);
    }
    let packed = Zeroizing::new(secrets::pack(&values));
    output.write_all(&packed).and_then(|()| output.flush()).map_err(|e| format!("the answer about secrets: {e}"))
}

#[cfg(test)]
#[path = "keeper_test.rs"]
mod tests;
