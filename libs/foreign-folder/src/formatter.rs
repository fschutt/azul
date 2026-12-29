//! The text of a file through the formatter of its language.
//!
//! `rustfmt` is a small program of rustup that starts the real one, and it looks for `rust-toolchain.toml` from its folder upwards. That file can say
//! `path = "/Volumes/Share/project/tool"`, and then the program that starts comes from the project. So the formatter runs in a folder of ours, gets the text through its
//! input, and is told which version of Rust it is: the one that the person has set for all projects. What `rustfmt.toml` says about the layout of the text
//! counts. We copy it into our folder, and it can name no program.

use std::{
    ffi::OsString,
    fmt, io,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{Cap, Env, Input, NotStarted, Output, Program, Ran, Run, Time, Zeroizing, SYSTEM};

use crate::{own::OwnFolder, read::Folder};

/// The most bytes of a file with settings that are read.
const LARGEST_SETTINGS: u64 = 256 << 10;
/// The most that is kept of what a formatter says about an error.
const KEPT_ERRORS: usize = 64 << 10;
/// The names that rustfmt looks for in a folder, in its order.
static OF_RUSTFMT: [&str; 2] = [".rustfmt.toml", "rustfmt.toml"];

/// Which formatter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    /// `rustfmt`, for this edition of the language: `2021`.
    Rust { edition: String },
    /// `gofmt`, which has no settings.
    Go,
}

/// A text that is to be formatted.
#[derive(Clone, Debug)]
pub struct Job {
    pub tool: Tool,
    /// The file that the text is from. It is not opened: only the settings around it are read.
    pub file: PathBuf,
    pub text: Vec<u8>,
    /// The folders where programs are, as a terminal of the person has them. `None`: those of this process.
    pub path: Option<OsString>,
    pub time: Duration,
    /// The most bytes that the formatter may print. It is ended when it prints more.
    pub most: usize,
}

/// Why no formatter ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoRun {
    /// No folder of ours could be made.
    Folder(String),
    NotStarted(NotStarted),
}

impl fmt::Display for NoRun {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoRun::Folder(why) => write!(to, "the folder for the formatter: {why}"),
            NoRun::NotStarted(why) => why.fmt(to),
        }
    }
}

impl std::error::Error for NoRun {}

/// Runs the formatter to its end.
pub fn formatted(job: Job) -> Result<Ran, NoRun> {
    let folder = OwnFolder::new("azlin-format-").map_err(|e| NoRun::Folder(e.to_string()))?;
    let (program, words) = match &job.tool {
        Tool::Rust { edition } => ("rustfmt", vec!["--edition".to_string(), edition.clone()]),
        Tool::Go => ("gofmt", Vec::new()),
    };
    let mut run = Run::new(Program::usual(program), words, Env::ours(&[SYSTEM, &["RUSTUP_HOME", "CARGO_HOME"]]), Time::AtMost(job.time))
        .folder(folder.path())
        .input(Input::Bytes(Zeroizing::new(job.text)))
        .out(Output::Kept(Cap::first(job.most).ends_over()))
        .err(Output::Kept(Cap::first(KEPT_ERRORS)))
        .variable("NO_COLOR", "1")
        .variable("TERM", "dumb");
    if let Some(path) = job.path.as_deref().and_then(whole) {
        run = run.variable("PATH", path);
    }
    if matches!(job.tool, Tool::Rust { .. }) {
        settle_rust(&folder, &job.file).map_err(|e| NoRun::Folder(e.to_string()))?;
        // a version that is not on this machine is an error and no download
        run = run.variable("RUSTUP_AUTO_INSTALL", "0");
        if let Some(version) = version_of_the_person() {
            run = run.variable("RUSTUP_TOOLCHAIN", version);
        }
    }
    run.run().map_err(NoRun::NotStarted)
}

/// The folders of `PATH` that are whole ways. Any other one means a folder below the one that the program runs in.
fn whole(path: &std::ffi::OsStr) -> Option<OsString> {
    let folders = std::env::split_paths(path).filter(|folder| folder.is_absolute());
    std::env::join_paths(folders).ok().filter(|path| !path.is_empty())
}

/// Writes the two files that rustfmt would look for above our folder. The folder for temporary files can belong to all users of a machine, and one of them
/// could have put `/tmp/rust-toolchain.toml` there.
fn settle_rust(folder: &OwnFolder, file: &Path) -> io::Result<()> {
    folder.write("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n")?;
    folder.write("rustfmt.toml", layout_for(file).unwrap_or_default())
}

/// The settings for the layout: of the nearest folder above the file that has some, else those of the person.
fn layout_for(file: &Path) -> Option<Vec<u8>> {
    let in_folder = |folder: &Path| {
        let folder = Folder::open(folder).ok()?;
        OF_RUSTFMT.iter().find_map(|name| folder.bytes(name, LARGEST_SETTINGS).ok())
    };
    let above = file.ancestors().skip(1).filter(|folder| folder.is_absolute()).find_map(in_folder);
    above.or_else(|| {
        let home = std::env::home_dir()?;
        let own = match std::env::var_os("XDG_CONFIG_HOME") {
            Some(folder) if !cfg!(any(target_os = "macos", windows)) => PathBuf::from(folder),
            _ if cfg!(target_os = "macos") => home.join("Library/Application Support"),
            _ if cfg!(windows) => PathBuf::from(std::env::var_os("APPDATA")?),
            _ => home.join(".config"),
        };
        in_folder(&home).or_else(|| in_folder(&own.join("rustfmt")))
    })
}

/// The version of Rust that the person has set for all projects: a variable, or what `rustup default` has written. `None`: rustup is not on this machine,
/// and `rustfmt` is the real one.
fn version_of_the_person() -> Option<OsString> {
    if let Some(version) = std::env::var_os("RUSTUP_TOOLCHAIN").filter(|version| !version.is_empty()) {
        return Some(version);
    }
    let folder = std::env::var_os("RUSTUP_HOME").map(PathBuf::from).or_else(|| std::env::home_dir().map(|home| home.join(".rustup")))?;
    default_in(&Folder::open(&folder).ok()?.text("settings.toml", LARGEST_SETTINGS).ok()??).map(OsString::from)
}

/// `default_toolchain = "1.95.0-aarch64-apple-darwin"`
fn default_in(settings: &str) -> Option<String> {
    let line = settings.lines().take_while(|line| !line.trim_start().starts_with('[')).find_map(|line| line.trim_start().strip_prefix("default_toolchain"))?;
    let version = line.trim_start().strip_prefix('=')?.trim().trim_matches(['"', '\'']);
    let is_version = !version.is_empty() && version.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    is_version.then(|| version.to_string())
}

#[cfg(test)]
#[path = "formatter_test.rs"]
mod tests;
