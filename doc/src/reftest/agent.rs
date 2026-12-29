//! Runs `claude` on the prompt files of a series, for `autoreview` and `autodoc`.
//!
//! Beside the prompt `0007.md` stand the files that say how far it is: `0007.md.taken` and `0007.md.progress` while the agent works, `0007.md.result` with
//! everything that it prints, and at the end `0007.md.done` or `0007.md.failed`.

use std::{
    cell::Cell,
    ffi::OsStr,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use azlin_run_program::{End, Env, Input, Output, Program, Run, Stop, Time, Zeroizing};

use crate::spec::executor::{self, AgentResult, SHUTDOWN_REQUESTED};

/// How often the progress is told.
const EVERY: Duration = Duration::from_secs(2);

/// One prompt file and how the agent works on it.
pub struct Job<'a> {
    pub folder: &'a Path,
    pub slot: usize,
    pub prompt: &'a Path,
    pub timeout: Duration,
    /// The arguments of `claude`: they say what the agent may do.
    pub words: &'a [String],
    /// The kind of run, for the `.done` file, for example `MIDLEVEL_FIXES`.
    pub action: &'a str,
    pub on_error: OnError,
}

/// What an exit code other than 0 means.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OnError {
    Failed,
    /// The agent has done its work when it printed a result: `claude` often ends with the code 1 after it shortened its context.
    ResultCounts,
}

/// Runs the agent. After a good end `accept` has the last word: its error makes the run a failure, and its text goes into the `.done` file.
pub fn run(job: &Job, accept: &dyn Fn() -> Result<String, String>, on_progress: &dyn Fn(&str)) -> AgentResult {
    let error = work(job, accept, on_progress).err();
    AgentResult { success: error.is_none(), patches: 0, error }
}

fn work(job: &Job, accept: &dyn Fn() -> Result<String, String>, on_progress: &dyn Fn(&str)) -> Result<(), String> {
    let beside = |end: &str| job.prompt.with_extension(format!("md.{end}"));
    let (taken, progress, result) = (beside("taken"), beside("progress"), beside("result"));
    let prompt = fs::read_to_string(job.prompt).map_err(|e| format!("{}: {e}", job.prompt.display()))?;
    let ran = claude(
        job.folder,
        job.words,
        &prompt,
        &result,
        job.timeout,
        |number| executor::write_taken_file(&taken, job.slot, number),
        &|line| {
            on_progress(line);
            write(&progress, line);
        },
    );
    remove(&taken);
    remove(&progress);
    let (end, took) = ran?;

    let slot_and_time = format!("slot={}\nelapsed_secs={}", job.slot, took.as_secs());
    let failed = |why: &str, output: &str| {
        write(&beside("failed"), &format!("{why}\n{slot_and_time}\n\n--- AGENT OUTPUT ---\n{output}"));
        Err(why.to_string())
    };
    let output = executor::extract_result_text(&result);
    let is_good = match end {
        End::Code(0) => true,
        End::Stopped => return Err("Shutdown requested".to_string()),
        End::OverTime(_) => return failed(&format!("claude {end}"), &fs::read_to_string(&result).unwrap_or(output)),
        End::Code(_) | End::Signal(_) | End::NotKnown(_) | End::Quiet(_) | End::TooMuch => {
            job.on_error == OnError::ResultCounts && !output.trim().is_empty()
        }
    };
    if !is_good {
        return failed(&format!("claude {end}"), &output);
    }
    match accept() {
        Ok(note) => {
            write(&beside("done"), &format!("action={}\n{slot_and_time}\n{note}\n\n--- AGENT OUTPUT ---\n{output}", job.action));
            Ok(())
        }
        Err(why) => failed(&why, &output),
    }
}

/// Runs `claude` in `folder` with `prompt` as its input, until its end, the time limit or Ctrl+C. What it prints goes into the file `result`.
///
/// `begun` gets its number; an error from it ends the agent. `progress` hears every two seconds how long it works and what it does, for example
/// `3:07 | Edit url.rs`.
pub fn claude(
    folder: &Path,
    words: impl IntoIterator<Item = impl AsRef<OsStr>>,
    prompt: &str,
    result: &Path,
    timeout: Duration,
    begun: impl FnOnce(u32) -> Result<(), String>,
    progress: &dyn Fn(&str),
) -> Result<(End, Duration), String> {
    let of_result = |e: std::io::Error| format!("{}: {e}", result.display());
    let out = fs::File::create(result).map_err(of_result)?;
    let err = out.try_clone().map_err(of_result)?;
    let agent = Env::WholeOfThePerson { because: "the agent works with the login and the tools of the person" };
    let running = Run::new(Program::on_path("claude"), words, agent, Time::AtMost(timeout))
        .without(crate::settings::CLAUDECODE)
        .folder(folder)
        .input(Input::Bytes(Zeroizing::new(prompt.as_bytes().to_vec())))
        .out(Output::File(out))
        .err(Output::File(err))
        .start()
        .map_err(|e| e.to_string())?;
    let began = Instant::now();
    if let Some(number) = running.number() {
        begun(number)?;
    }
    let told = Cell::new(None::<Instant>);
    let ran = running.wait_until(&|| {
        if SHUTDOWN_REQUESTED.load(Ordering::Relaxed) {
            return Stop::Now;
        }
        if told.get().is_none_or(|at| at.elapsed() >= EVERY) {
            let doing = executor::read_stream_json_activity(result);
            let doing = if doing.is_empty() { "working..." } else { &doing };
            let seconds = began.elapsed().as_secs();
            progress(&format!("{}:{:02} | {doing}", seconds / 60, seconds % 60));
            told.set(Some(Instant::now()));
        }
        Stop::GoOn
    });
    Ok((ran.end, began.elapsed()))
}

/// The files beside the prompt are for the person who looks at the series. The agent works on when one cannot be written.
fn write(path: &PathBuf, text: &str) {
    if let Err(e) = fs::write(path, text) {
        eprintln!("{}: {e}", path.display());
    }
}

fn remove(path: &PathBuf) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {} // drop: it was never written, for example when the agent did not start
        Err(e) => eprintln!("{}: {e}", path.display()),
    }
}
