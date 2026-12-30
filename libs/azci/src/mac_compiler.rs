//! Whether the compiler of this Mac makes a program at all. `azci check` compiles one small C and one small C++ program when a workflow has a job for a Mac,
//! with the tools and the two variables that such a job gets, and starts neither of them.
//!
//! An update of the developer tools can leave an old folder with a part of the C++ headers behind. The compiler looks there first and not in the SDK, so
//! every C++ file ends with "'iostream' file not found". A job would say that only after minutes; the check says it at once, with the line that fixes it.

use std::{fmt, fs, path::{Path, PathBuf}, process::{Command, Stdio}, time::Duration};

use crate::{
    mac_user::Tools,
    system::{run_limited_how, Ended},
};

/// For one compile. The first one after a start of the Mac reads the tools from the disk.
static LIMIT: Duration = Duration::from_secs(30);
static GRACE: Duration = Duration::from_secs(1);
/// How much of what the compiler says is told.
const LONGEST: usize = 200;

/// The programs that are compiled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    C,
    Cxx,
    /// The same C++ program, with the headers of the SDK named by hand: when only this one is made, another folder hides them.
    CxxByHand,
}

/// What came of one of them.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Made {
    Yes,
    /// What the compiler said first.
    No(String),
    NoCompiler,
    /// It took too long, or the system did not start it.
    NoAnswer(String),
}

/// Why a job that compiles would fail on this Mac.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Fault {
    NoTools,
    C(String),
    Cxx(String),
    /// This folder hides the C++ headers of the SDK.
    Hidden(PathBuf),
    NotTried(String),
}

impl Fault {
    /// The sentence for the person, with the command that fixes it.
    fn told(&self, tools: &Tools) -> String {
        let again = tools.made_new();
        match self {
            Fault::NoTools => "the compiler: this Mac has no developer tools. Install them: xcode-select --install".to_string(),
            Fault::C(why) => format!("the compiler: clang makes no C program on this Mac ({why}). Set the developer tools up again: {again}"),
            Fault::Cxx(why) => format!("the compiler: clang++ makes no C++ program on this Mac ({why}). Set the developer tools up again: {again}"),
            Fault::Hidden(folder) => {
                let folder = folder.display();
                format!("the compiler: clang++ makes no C++ program on this Mac, because an old folder hides the headers of the SDK. Move it away: sudo mv {folder} {folder}.old")
            }
            Fault::NotTried(why) => format!("the compiler of this Mac was not tried: {why}"),
        }
    }
}

/// Asks for the programs one after the other. `hides` is the folder where the compiler looks for C++ headers before it looks in the SDK.
fn judge(make: &dyn Fn(Source) -> Made, hides: &Path) -> Option<Fault> {
    match make(Source::C) {
        Made::Yes => {}
        Made::No(why) => return Some(Fault::C(why)),
        Made::NoCompiler => return Some(Fault::NoTools),
        Made::NoAnswer(why) => return Some(Fault::NotTried(why)),
    }
    let why = match make(Source::Cxx) {
        Made::Yes => return None,
        Made::No(why) => why,
        Made::NoCompiler => return Some(Fault::NoTools),
        Made::NoAnswer(why) => return Some(Fault::NotTried(why)),
    };
    Some(match make(Source::CxxByHand) {
        Made::Yes => Fault::Hidden(hides.to_path_buf()),
        Made::No(_) | Made::NoCompiler | Made::NoAnswer(_) => Fault::Cxx(why),
    })
}

/// The first error among the lines of the compiler. It names the file that was compiled, which is one of azci and is left out.
/// Example: `/tmp/x/one.cc:1:10: fatal error: 'iostream' file not found` is told as `'iostream' file not found`.
fn first_error(said: &str) -> String {
    let line = said.lines().find(|line| line.contains("error:")).or_else(|| said.lines().find(|line| !line.trim().is_empty())).unwrap_or("it says no reason");
    line.rsplit_once("error:").map_or(line, |(_, why)| why).trim().chars().take(LONGEST).collect()
}

/// The folder of the two programs. It goes when they are made.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        // drop: two small programs in the folder for temporary files, which macOS empties
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Compiles one of the programs in `folder`.
fn make(tools: &Tools, folder: &Path, source: Source) -> Made {
    let (compiler, file, text) = match source {
        Source::C => ("clang", "one.c", "#include <stdio.h>\nint main(void) { return puts(\"\") < 0; }\n"),
        Source::Cxx | Source::CxxByHand => ("clang++", "one.cc", "#include <iostream>\nint main() { std::cout << 1; }\n"),
    };
    let Some(compiler) = tools.programs().into_iter().map(|programs| programs.join(compiler)).find(|path| path.is_file()) else { return Made::NoCompiler };
    let (file, heard) = (folder.join(file), folder.join("said"));
    let ready = fs::write(&file, text).and_then(|()| fs::File::create(&heard));
    let said = match ready {
        Ok(said) => said,
        Err(e) => return Made::NoAnswer(format!("{}: {e}", folder.display())),
    };
    let mut command = Command::new(&compiler);
    command.env_clear().env("PATH", "/usr/bin:/bin").env("TMPDIR", folder).envs(tools.variables()).current_dir(folder);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(said);
    match source {
        Source::C | Source::Cxx => {}
        Source::CxxByHand => {
            command.args(["-nostdinc++", "-isystem"]).arg(tools.sdk().join("usr/include/c++/v1"));
        }
    }
    command.arg("-o").arg(folder.join("one")).arg(&file);
    match run_limited_how(&mut command, LIMIT, GRACE) {
        Ok(Ended::Code(0)) => Made::Yes,
        Ok(Ended::Limit) => Made::NoAnswer(format!("{} took longer than {} seconds", compiler.display(), LIMIT.as_secs())),
        Ok(Ended::Code(_) | Ended::Signal(_) | Ended::Unknown) => Made::No(match fs::read_to_string(&heard) {
            Ok(said) => first_error(&said),
            Err(e) => format!("what it said cannot be read: {e}"),
        }),
        Err(e) => Made::NoAnswer(format!("{}: {e}", compiler.display())),
    }
}

/// What is wrong with the compiler of this Mac, as a sentence with the command that fixes it.
pub fn fault_here() -> Option<String> {
    let tools = Tools::here();
    // a name with random numbers, and a name that is taken is refused: whoever made such a folder could have put links into it
    let made = crate::door_secrets::word("azci-compiler-").and_then(|name| {
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display())).map(|()| Folder(path))
    });
    let found = match made {
        Ok(folder) => judge(&|source| make(&tools, &folder.0, source), &tools.first_headers()),
        Err(why) => Some(Fault::NotTried(why)),
    };
    found.map(|fault| fault.told(&tools))
}

#[cfg(test)]
#[path = "mac_compiler_test.rs"]
mod tests;
