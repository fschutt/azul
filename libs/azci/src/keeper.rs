//! The secrets of a job from the program that holds the keyring. The AzCI of the install script has no window and so no system
//! keyring. AzWorkspace has one, and it keeps the secrets of jobs in it. So this AzCI asks AzWorkspace for the secrets a job names:
//!
//! 1. AzWorkspace writes the path of its program into `keeper` in the node folder ([`note`]), each time a secret is saved there.
//! 2. `azci run --secret NAME` starts that program with [`VERB`], and gives it the names and the scopes on its stdin ([`ask`]).
//! 3. AzWorkspace asks the person at the computer, with the names and what they are for, reads the values and writes them to
//!    its stdout, which is a pipe to AzCI ([`serve`]). They are on no command line, in no variable and in no file.
//!
//! A computer with a workspace gives no secret to a machine outside its network. So an AzCI with a window, which reads its own keyring for
//! the jobs on this computer, asks AzWorkspace too when a job goes to another machine ([`has_a_workspace`]).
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

pub use crate::secrets::For;

/// The verb of AzWorkspace that answers [`ask`].
pub const VERB: &str = "ci-secrets";
/// The note with the path of the program, in the node folder.
const NOTE_FILE: &str = "keeper";
/// The files in the folder above the node folder that a computer with a workspace has: the one of AzWorkspace, the name it has after
/// AzWorkspace put a damaged one aside, and the signed file of the team.
pub static WORKSPACE_FILES: [&str; 3] = ["workspace.json", "workspace.json.broken", "team.json"];
/// How AzWorkspace begins the line that says why it gave nothing.
pub const SAYS: &str = "AzWorkspace: ";
/// The version of the question. AzCI and AzWorkspace of one release speak the same one.
const VERSION: u64 = 2;
/// The most of what AzWorkspace says that is kept.
const MOST_SAID_BYTES: u64 = 64 * 1024;
/// The most of the note and of a request that is read, and the most entries of one list of a request.
const MOST_NOTE_BYTES: u64 = 4096;
const MOST_REQUEST_BYTES: u64 = 256 * 1024;
const MOST_NAMES: usize = 1024;

/// Whether this computer has a workspace. One that cannot be looked at counts: then AzWorkspace has to say what is in it.
pub fn has_a_workspace(root: &Path) -> bool {
    let is_missing = |file: PathBuf| std::fs::symlink_metadata(file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    root.parent().is_some_and(|above| WORKSPACE_FILES.iter().any(|name| !is_missing(above.join(name))))
}

/// Whether the secrets of this computer are with AzWorkspace: it has a workspace, or AzWorkspace has left its note.
pub fn gives_secrets(root: &Path) -> bool {
    has_a_workspace(root) || std::fs::symlink_metadata(root.join(NOTE_FILE)).is_ok()
}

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
    let purpose = match &wanted.purpose {
        For::NotSaid => Value::Null,
        For::Command { line, folder } => json!({"command": line, "folder": folder.display().to_string()}),
        For::Workflow { what, repository } => json!({"workflow": what, "repository": repository}),
    };
    json!({
        "v": VERSION,
        "for": purpose,
        "runner": runner,
        "names": wanted.names,
        "repository": wanted.repository,
        "environment": wanted.environment,
        "store": wanted.store,
        "read_by_tools": wanted.read_by_tools,
    })
}

fn wanted_of(request: &Value) -> Result<(Wanted, String), String> {
    if request["v"] != VERSION {
        return Err("this question about secrets is not one this version answers: update AzWorkspace".to_string());
    }
    let list = |key: &str| request[key].as_array().map(Vec::as_slice).unwrap_or_default();
    if list("names").len() > MOST_NAMES || list("read_by_tools").len() > MOST_NAMES {
        return Err(format!("a job names at most {MOST_NAMES} secrets"));
    }
    let text = |key: &str| request[key].as_str().map(str::to_string);
    let said = |key: &str| request["for"][key].as_str().map(str::to_string);
    // the person reads them in one line with the rest of the question. A command is shown in quotes, with every sign that is not seen written out
    let one_line = |key: &str| said(key).map(|text| crate::textfmt::one_line(&text, usize::MAX));
    let purpose = match (said("command"), one_line("folder"), one_line("workflow"), one_line("repository")) {
        (Some(line), Some(folder), None, None) => For::Command { line, folder: PathBuf::from(folder) },
        (None, None, Some(what), Some(repository)) => For::Workflow { what, repository },
        (None, None, None, None) if request["for"].is_null() => For::NotSaid,
        // half of it, or two of them at once
        _ => return Err("this question about secrets does not say what they are for".to_string()),
    };
    let pair = |entry: &Value| Some((entry[0].as_str()?.to_string(), entry[1].as_str()?.to_string()));
    let wanted = Wanted {
        names: list("names").iter().filter_map(Value::as_str).map(str::to_string).collect(),
        repository: text("repository"),
        environment: text("environment"),
        store: text("store"),
        read_by_tools: list("read_by_tools").iter().filter_map(pair).collect(),
        purpose,
        ..Wanted::default()
    };
    Ok((wanted, text("runner").unwrap_or_default()))
}

/// Why AzWorkspace gave nothing: the last line that says so, else the last line there is.
fn reason_in(said: &str) -> String {
    let lines = || said.lines().map(str::trim).filter(|line| !line.is_empty());
    let last = lines().rev().find_map(|line| line.strip_prefix(SAYS)).or_else(|| lines().last());
    format!("{SAYS}{}", last.unwrap_or("it gave no secrets and did not say why"))
}

/// The secrets of a job on `runner`, from the program the note in `root` names. What that program says goes to the terminal.
///
/// # Errors
///
/// No program is noted, it may not be trusted, or it gave no secrets, with the reason it said: a secret that the machine may not see is
/// named there.
pub fn ask(root: &Path, wanted: &Wanted, runner: &str) -> Result<Values, String> {
    let program = program_in(root)?.ok_or("AzWorkspace hands out the secrets of this job. Open it once: Runners, then Stores")?;
    let failed = |e: std::io::Error| format!("{}: {e}", program.display());
    let mut child = Command::new(&program).arg(VERB).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(failed)?;
    // read beside the values, to its end: a program that cannot write there would stop
    let said = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = (&mut pipe).take(MOST_SAID_BYTES).read_to_end(&mut text);
            let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            crate::terminal::plain(&String::from_utf8_lossy(&text))
        })
    });
    if let Some(mut stdin) = child.stdin.take() {
        // a program that ended early is told by its exit code
        let _ = stdin.write_all(request_of(wanted, runner).to_string().as_bytes());
    }
    let mut packed = Zeroizing::new(Vec::new());
    if let Some(stdout) = child.stdout.take() {
        stdout.take(secrets::LARGEST_PACK as u64).read_to_end(&mut packed).map_err(failed)?;
    }
    let ended = child.wait().map_err(failed)?;
    let said = said.and_then(|thread| thread.join().ok()).unwrap_or_default();
    if !ended.success() {
        return Err(reason_in(&said));
    }
    said.lines().for_each(|line| eprintln!("{line}"));
    secrets::unpack(&packed)
}

/// The program that asks, as the system names it. What the secrets are for is its own word: every program of the account can write "ci:push" there.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Asker {
    Program(PathBuf),
    /// The system does not say, or that process has ended.
    NotKnown,
}

impl Asker {
    /// The program that started this process.
    pub fn of_this_process() -> Asker {
        #[cfg(unix)]
        return program_of(std::os::unix::process::parent_id()).map_or(Asker::NotKnown, Asker::Program);
        #[cfg(not(unix))]
        Asker::NotKnown
    }
}

impl std::fmt::Display for Asker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Asker::Program(program) => f.write_str(&crate::textfmt::one_line(&program.display().to_string(), usize::MAX)),
            Asker::NotKnown => f.write_str("a program that this computer does not name"),
        }
    }
}

/// The program that the process with this number runs.
#[cfg(all(unix, not(target_os = "macos")))]
fn program_of(process: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{process}/exe")).ok()
}

#[cfg(target_os = "macos")]
fn program_of(process: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let process = i32::try_from(process).ok()?;
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the call writes at most as many bytes as it is told, and the buffer has them
    let length = unsafe { libc::proc_pidpath(process, path.as_mut_ptr().cast(), path.len() as u32) };
    path.truncate(usize::try_from(length).ok().filter(|length| *length > 0)?);
    Some(PathBuf::from(std::ffi::OsString::from_vec(path)))
}

/// The question of a run, as [`ask`] writes it.
pub struct Question {
    wanted: Wanted,
    runner: String,
}

impl Question {
    /// # Errors
    ///
    /// In words: it cannot be read.
    pub fn read(input: impl Read) -> Result<Question, String> {
        let mut text = String::new();
        input.take(MOST_REQUEST_BYTES).read_to_string(&mut text).map_err(|e| format!("the question about secrets: {e}"))?;
        let request: Value = serde_json::from_str(&text).map_err(|_| "this program answers AzCI, which writes its question to stdin".to_string())?;
        let (wanted, runner) = wanted_of(&request)?;
        Ok(Question { wanted, runner })
    }

    /// What a person reads of it before he says yes: the names. None: the job gets no secret.
    pub fn told(&self) -> Vec<String> {
        let tools = self.wanted.read_by_tools.iter().map(|(name, _)| name).filter(|_| self.wanted.store.is_some());
        self.wanted.names.iter().chain(tools).map(|name| crate::terminal::plain(name)).collect()
    }

    /// The names with the repository, the environment and the store that they are looked for in, on one line.
    pub fn asked(&self) -> String {
        let tools: Vec<String> = self.wanted.read_by_tools.iter().filter(|_| self.wanted.store.is_some()).map(|(name, _)| name.clone()).collect();
        secrets::asked_for(&self.wanted, &tools)
    }

    /// What the secrets are for.
    pub fn purpose(&self) -> &For {
        &self.wanted.purpose
    }
}

/// Answers `question` with the values on `output`: what AzWorkspace runs for [`VERB`], after the person showed himself. `refused` is asked for
/// each secret with the runner and the name, and says why that runner does not get it. One refusal and the job gets none.
///
/// # Errors
///
/// In words: an agent asked and no person said yes, a secret is not there, or the runner may not have it.
pub fn serve(root: &Path, keyring: Box<dyn Keyring>, refused: &dyn Fn(&str, &str) -> Option<String>, question: &Question, mut output: impl Write) -> Result<(), String> {
    let Question { wanted, runner } = question;
    let values = secrets::for_job_with(root, keyring, wanted, runner)?;
    if let Some(why) = values.keys().find_map(|name| refused(runner, name)) {
        return Err(why);
    }
    let packed = Zeroizing::new(secrets::pack(&values));
    output.write_all(&packed).and_then(|()| output.flush()).map_err(|e| format!("the answer about secrets: {e}"))
}

#[cfg(test)]
#[path = "keeper_test.rs"]
mod tests;
