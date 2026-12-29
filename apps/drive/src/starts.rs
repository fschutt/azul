//! The programs that AzDrive starts for the person: a terminal in a folder, a second window of its own, AzWorkspace, and the printer.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver},
    time::Duration,
};

use azlin_run_program::{Cap, End, Env, NotStarted, Output, Program, Ran, Run, Time, Why, SYSTEM};

/// Starts a program that the person works in, and that lives on when AzDrive is closed. The answer gives its end, when that comes.
pub(crate) fn opens(program: Program, words: impl IntoIterator<Item = impl AsRef<OsStr>>, folder: Option<&Path>) -> Result<Receiver<End>, NotStarted> {
    let env = Env::WholeOfThePerson { because: "it is a window that the person opens to work in" };
    let mut run = Run::new(program, words, env, Time::NoLimit { because: "the person closes it" });
    if let Some(folder) = folder {
        run = run.folder(folder);
    }
    let (say, end) = channel();
    // drop: whoever does not want to know the end has dropped the other side
    run.leave(move |ended| drop(say.send(ended)))?;
    Ok(end)
}

/// The terminals of Linux, the one that the person chose first. `ptyxis` and `kgx` may be open already, and then a new window has to be told its folder.
static TERMINALS: [(&str, Option<&str>); 12] = [
    ("xdg-terminal-exec", None),
    ("x-terminal-emulator", None),
    ("ptyxis", Some("--working-directory")),
    ("kgx", Some("--working-directory")),
    ("gnome-terminal", None),
    ("konsole", None),
    ("xfce4-terminal", None),
    ("alacritty", None),
    ("kitty", None),
    ("foot", None),
    ("wezterm", None),
    ("xterm", None),
];

/// Why there is no terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoTerminal {
    /// None of the known ones is on this computer.
    NotFound,
    Failed(NotStarted),
}

/// The system's terminal in `folder`: Terminal on macOS, a new console on Windows, the terminal of the desktop elsewhere.
pub(crate) fn terminal(folder: &Path) -> Result<(), NoTerminal> {
    let one = |program: Program, words: &[&OsStr]| opens(program, words, Some(folder)).map(drop);
    if cfg!(target_os = "macos") {
        return one(Program::file("/usr/bin/open"), &[OsStr::new("-a"), OsStr::new("Terminal"), folder.as_os_str()]).map_err(NoTerminal::Failed);
    }
    if cfg!(windows) {
        return one(Program::on_path("cmd"), &["/C", "start", "cmd"].map(OsStr::new)).map_err(NoTerminal::Failed);
    }
    first_there(|name, option| {
        let words: Vec<&OsStr> = option.map_or_else(Vec::new, |option| vec![OsStr::new(option), folder.as_os_str()]);
        one(Program::on_path(name), &words)
    })
}

/// Starts the first of [`TERMINALS`] that is on this computer.
fn first_there(start: impl Fn(&'static str, Option<&'static str>) -> Result<(), NotStarted>) -> Result<(), NoTerminal> {
    for (name, option) in TERMINALS {
        match start(name, option) {
            Err(NotStarted { why: Why::NoSuchProgram, .. }) => {}
            started => return started.map_err(NoTerminal::Failed),
        }
    }
    Err(NoTerminal::NotFound)
}

/// The script of Windows that prints a file with the app that opens it. The path comes in a variable: in the text of the script a file with the name
/// `x;calc.exe` would start the calculator.
static WINDOWS_PRINT: [&str; 4] = ["-NoProfile", "-NonInteractive", "-Command", "Start-Process -Verb Print -FilePath $env:AZDRIVE_PRINT_FILE"];

/// How long the printing system may take to accept the files.
const ACCEPT: Duration = Duration::from_secs(120);

/// Hands `files` to the default printer and waits until the printing system has them. The answer says how many, or why it refused, for example
/// "lp: Error - No default destination available."
pub(crate) fn print(files: &[PathBuf]) -> Result<usize, String> {
    let accepted = |run: Run| {
        let ran: Ran = run.err(Output::Kept(Cap::last(4096))).run().map_err(|not| not.to_string())?;
        let said = ran.err.text();
        match said.trim() {
            _ if ran.went_well() => Ok(()),
            "" => Err(ran.end.to_string()),
            said => Err(said.to_string()),
        }
    };
    if cfg!(windows) {
        for file in files {
            let env = Env::ours(&[SYSTEM, &["PSModulePath"]]);
            accepted(Run::new(Program::on_path("powershell"), WINDOWS_PRINT, env, Time::AtMost(ACCEPT)).variable("AZDRIVE_PRINT_FILE", file))?;
        }
    } else {
        let env = Env::ours(&[SYSTEM, &["CUPS_SERVER", "CUPS_USER", "IPP_PORT", "LPDEST", "PRINTER"]]);
        accepted(Run::new(Program::usual("lp"), files, env, Time::AtMost(ACCEPT)))?;
    }
    Ok(files.len())
}

#[cfg(test)]
#[path = "starts_test.rs"]
mod starts_test;
