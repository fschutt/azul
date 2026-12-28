//! `azci run-program --node NAME -- PROGRAM WORDS...`: a program that this machine built runs on another machine of the network, and its log and its exit
//! code are here.
//!
//! What goes along is the program, the files that `--with` names and the variables that `--var` names. Nothing of the environment of this machine and no
//! secret does. `cargo test --target x86_64-pc-windows-gnu` runs its tests there with
//! `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER="azci run-program --node NAME --"`, on an x86-64 and on an ARM64 machine alike.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    exe_ask::{self, Ability, Ask, FileSays, Kind},
    fsio::io_error,
    job::{Spec, Store},
    remote, runner,
};

const USAGE: &str = "usage: azci run-program --node NAME [--with PATH]... [--var NAME=VALUE]... [--ability dotnet] [--timeout T] [--out DIR] -- PROGRAM [WORDS]";
/// The most files that go along.
const MOST_FILES: usize = 10_000;

/// What the person asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Wanted {
    node: String,
    with: Vec<String>,
    variables: Vec<(String, String)>,
    abilities: Vec<Ability>,
    seconds: u64,
    out: Option<PathBuf>,
    program: PathBuf,
    words: Vec<String>,
}

fn parse(args: &[String]) -> Result<Wanted, String> {
    let mut wanted = Wanted { seconds: exe_ask::USUAL_SECONDS, ..Wanted::default() };
    let mut args = args.iter();
    loop {
        let mut value = || args.next().cloned().ok_or(USAGE);
        match value()?.as_str() {
            "--node" => wanted.node = value()?,
            "--with" => wanted.with.push(value()?),
            "--var" => {
                let pair = value()?;
                let (name, value) = pair.split_once('=').ok_or("--var needs NAME=VALUE")?;
                wanted.variables.push((name.to_string(), value.to_string()));
            }
            "--ability" => {
                let word = value()?;
                wanted.abilities.push(Ability::of(&word).ok_or_else(|| format!("{word:?} is no ability: azci knows dotnet, for PowerShell and other .NET programs"))?);
            }
            "--timeout" => wanted.seconds = crate::follow::parse_timeout(&value()?)?.0.as_secs(),
            "--out" => wanted.out = Some(PathBuf::from(value()?)),
            "--" => break,
            _ => return Err(USAGE.to_string()),
        }
    }
    wanted.program = PathBuf::from(args.next().ok_or(USAGE)?);
    wanted.words = args.cloned().collect();
    if wanted.node.is_empty() {
        return Err(USAGE.to_string());
    }
    Ok(wanted)
}

/// The files below `folder` that `--with` names, as paths below it. A link is refused, not followed.
fn files_with(folder: &Path, with: &[String]) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut todo: Vec<String> = with.iter().map(|path| path.trim_end_matches('/').strip_prefix("./").unwrap_or(path.trim_end_matches('/')).to_string()).collect();
    while let Some(name) = todo.pop() {
        if !exe_ask::is_plain_path(&name) {
            return Err(format!("{name:?}: --with takes a file or a folder below this folder, with a name that every system knows"));
        }
        let path = folder.join(&name);
        let kind = fs::symlink_metadata(&path).map_err(|e| io_error(&path, &e))?.file_type();
        if kind.is_dir() {
            for entry in fs::read_dir(&path).map_err(|e| io_error(&path, &e))? {
                let entry = entry.map_err(|e| io_error(&path, &e))?.file_name();
                todo.push(format!("{name}/{}", entry.to_str().ok_or_else(|| format!("{name}: a name in it is no text"))?));
            }
        } else if kind.is_file() {
            found.push(name);
        } else {
            return Err(format!("{name} is a link or no file, and only files go along"));
        }
        if found.len() > MOST_FILES {
            return Err(format!("--with names over {MOST_FILES} files"));
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// What the program is made for, or why it cannot go.
fn kind_of(program: &Path) -> Result<Kind, String> {
    match Kind::of_file(program)? {
        FileSays::Program(kind) => Ok(kind),
        FileSays::Library => Err(format!("{} is a library", program.display())),
        FileSays::Other => Err(format!("{} is no program for x86-64 or ARM64 with 64 bits", program.display())),
        FileSays::NoProgram => Err(format!("{} is no program that a system starts by itself (a script runs with azci run)", program.display())),
    }
}

/// Runs the program and ends with its exit code.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let wanted = parse(args)?;
    let kind = kind_of(&wanted.program)?;
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let name = wanted.program.file_name().and_then(|name| name.to_str()).ok_or("the name of the program is no text")?.to_string();
    let with = files_with(&here, &wanted.with)?;
    if with.iter().any(|there| there.eq_ignore_ascii_case(&name)) {
        return Err(format!("--with names a file {name}, and the program has that name"));
    }
    let ask = Ask { kind, program: name.clone(), words: wanted.words, variables: wanted.variables, abilities: wanted.abilities, seconds: wanted.seconds };
    ask.check()?;
    let spec = Spec { command: ask.to_command(), outputs: true, ..Spec::default() };
    let job = runner::prepare(store, &spec, crate::rights::Asked::Elsewhere, |work| {
        let program = work.join(&name);
        fs::copy(&wanted.program, &program).map_err(|e| io_error(&wanted.program, &e))?;
        runner::copy_files(&here, work, &with)
    })?;
    let sent: String = std::iter::once(&name).chain(&with).map(|name| format!("{name}\0")).collect();
    let out = wanted.out.map(|dir| std::path::absolute(dir).map(|dir| dir.display().to_string())).transpose().map_err(|e| format!("--out: {e}"))?;
    let record = remote::Record { node: wanted.node, out, ..remote::Record::default() };
    fs::write(job.dir.join("sent"), sent).and_then(|()| remote::write(&job, &record)).map_err(|e| runner::failed(&job, format!("the job folder: {e}")))?;
    remote::launch(store, &job, &[])?;
    eprintln!("AzCI: job {} on {}", job.code, record.node);
    crate::attach(&job)
}

#[cfg(test)]
#[path = "exe_send_test.rs"]
mod tests;
