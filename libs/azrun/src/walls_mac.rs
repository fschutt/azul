//! The walls of an app on a Mac: a profile for `sandbox-exec`, which every Mac has. The kernel holds the engine to it from its first line on, and no
//! program can take it off.
//!
//! - **Starts:** the engine, once. It cannot split itself in two, so no program of an app is there when the app has gone.
//! - **Files:** those of [`Walls`], and the libraries of the system.
//! - **Ports:** it connects to its doors on this machine, and listens on its own port. a profile cannot tell 127.0.0.1 from all addresses (`0.0.0.0`):
//!   of four forms of the rule, tried on 15.5, one opens both and three open neither. So the port of an app that asks for all of them is open
//!   to the network, and the wall there is the engine: it takes connections from the ports of the runner on 127.0.0.1, and hangs up on every other
//!   visitor ([`crate::ways`]). An engine that somebody has taken over would answer him. The command of an app should say 127.0.0.1, for example
//!   `php -S 127.0.0.1:${PORT}`.
//! - **The system:** it asks no service of macOS, and sends signals to itself only. What it can still learn about other processes stands below.
//!
//! What Linux has and a Mac has not: a list of single system calls, and a cap of the kernel for the memory of an app.
//!
//! **The lines and the environments of other programs:** macOS tells them by the number of a process to every other one of the same user (`KERN_PROCARGS2`),
//! and `(deny sysctl*)` alone does not stop it. A program needs one of two rights for it, and [`START`] opens neither. An app has all its variables in a
//! file besides, and not on its line ([`crate::engine::line`]), for a Mac on which the sandbox does not hold.
//!
//! Apple calls `sandbox-exec` deprecated and promises nothing for the language of the profiles. So the runner believes no profile: it tries one when it
//! starts ([`prove`]), with programs that want what an app must not have, and without that proof no app starts.
//!
//! Paths go in as parameters and not into the text, so no name of a folder can write a rule.

use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::Path,
    time::Duration,
};

#[cfg(target_os = "macos")]
use azlin_run_program::{Env, Output, Program, Ran, Run, Time};
use azlin_syscalls::profile_mac::{ENGINE, SOCKETS, START, other_names, rule_of_another_name};

use crate::walls::Walls;

#[cfg(target_os = "macos")]
static PROGRAM: &str = "/usr/bin/sandbox-exec";

/// A second handle of an open file that stays open over the start of another program. The engine asks for [`ENGINE`] only and starts no program; this is for
/// the shell of [`HOSTILE`], which keeps its output that way while a line writes elsewhere. The walls that are tried are the ones that an app gets.
static FOR_THE_TRY: &str = "(allow system-fcntl (fcntl-command F_DUPFD))\n";

/// How many parameters stand before the ones of the folders that are written.
fn named_before_the_folders(walls: &Walls) -> usize {
    walls.run.len() + walls.read.len()
}

/// The text of the profile, and the paths that its parameters stand for. `others` are the names of the same places that go through a link: the engine gets
/// the paths as the runner wrote them.
fn profile(walls: &Walls, others: &[PathBuf]) -> (String, Vec<(String, PathBuf)>) {
    let mut text = format!("{START}{ENGINE}{FOR_THE_TRY}");
    if !(walls.bind.is_empty() && walls.connect.is_empty()) {
        text.push_str(SOCKETS);
    }
    let mut named: Vec<(String, PathBuf)> = Vec::new();
    let mut allow = |list: &[PathBuf], rights: &str, kind: &str| {
        for path in list {
            let name = format!("P{}", named.len());
            text.push_str(&format!("(allow {rights} ({kind} (param \"{name}\")))\n"));
            // That the folders above it are there, and not what else lies in them: a program that opens a path asks for each of them.
            text.push_str(&format!("(allow file-read-metadata file-test-existence (path-ancestors (param \"{name}\")))\n"));
            named.push((name, path.clone()));
        }
    };
    allow(&walls.run, "process-exec* file-read* file-test-existence file-map-executable", "literal");
    allow(&walls.read, "file-read* file-test-existence", "subpath");
    // A database locks its file, for example, and Rust copies a file on a Mac as a clone.
    let first = named_before_the_folders(walls);
    allow(&walls.write, "file-read* file-write* file-test-existence file-lock file-link file-clone", "subpath");
    // The folder itself stays where it is. A rule for a folder is one for its name too, so an app could take its own folder away and put a link there, and
    // the runner opens it again at the next start.
    for number in first..first + walls.write.len() {
        text.push_str(&format!("(deny file-write-unlink (literal (param \"P{number}\")))\n"));
    }
    for other in others {
        let name = format!("P{}", named.len());
        text.push_str(&rule_of_another_name(&name));
        named.push((name, other.clone()));
    }
    for port in &walls.bind {
        text.push_str(&format!("(allow network-bind network-inbound (local tcp \"localhost:{port}\"))\n"));
    }
    for port in &walls.connect {
        text.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n"));
    }
    text.push_str("(deny process-fork)\n(deny file-write-setugid)\n");
    (text, named)
}

/// The same walls with the real paths, which are the ones that the kernel compares. A link in the place of a folder that the app writes is refused: the
/// rule would be for the folder that the link leads to.
#[cfg(target_os = "macos")]
fn real(walls: &Walls) -> io::Result<Walls> {
    let named = |path: &Path, error: io::Error| io::Error::new(error.kind(), format!("the walls of the app: {}: {error}", path.display()));
    let all = |list: &[PathBuf]| -> io::Result<Vec<PathBuf>> { list.iter().map(|path| fs::canonicalize(path).map_err(|error| named(path, error))).collect() };
    let written = |path: &PathBuf| -> io::Result<PathBuf> {
        let (Some(above), Some(name)) = (path.parent(), path.file_name()) else { return Err(io::ErrorKind::InvalidInput.into()) };
        let at = fs::canonicalize(above)?.join(name);
        crate::mounts::of_app(&at)?;
        Ok(at)
    };
    let write = walls.write.iter().map(|path| written(path).map_err(|error| named(path, error))).collect::<io::Result<_>>()?;
    Ok(Walls { run: all(&walls.run)?, read: all(&walls.read)?, write, bind: walls.bind.clone(), connect: walls.connect.clone() })
}

/// The names of the folders and files of `written` beside those in `real`, which are the same ones with all links followed.
#[cfg(any(test, target_os = "macos"))]
fn others(written: &Walls, real: &Walls) -> Vec<PathBuf> {
    let both = [(&written.run, &real.run), (&written.read, &real.read), (&written.write, &real.write)];
    let mut names: Vec<PathBuf> = both.into_iter().flat_map(|(written, real)| written.iter().zip(real)).flat_map(|(written, real)| other_names(written, real)).collect();
    names.dedup();
    names
}

/// The words after `sandbox-exec` that start `program` with `args` behind the walls.
#[cfg(target_os = "macos")]
fn words(program: &Path, args: &[String], walls: &Walls) -> io::Result<Vec<OsString>> {
    let real = real(walls)?;
    let (text, named) = profile(&real, &others(walls, &real));
    let mut words = Vec::new();
    for (name, path) in &named {
        let mut word = OsString::from(format!("{name}="));
        word.push(path);
        words.extend(["-D".into(), word]);
    }
    // The rule for a program is one for its real path.
    words.extend(["-p".into(), text.into(), fs::canonicalize(program)?.into()]);
    words.extend(args.iter().map(OsString::from));
    Ok(words)
}

/// The file and the words that start the program behind its walls. `sandbox-exec` becomes the program, so its number is that of the program.
///
/// # Errors
///
/// The error of the system for a path that is not there.
#[cfg(target_os = "macos")]
pub fn line(program: &Path, args: &[String], walls: &Walls) -> io::Result<(PathBuf, Vec<OsString>)> {
    Ok((PathBuf::from(PROGRAM), words(program, args, walls)?))
}

/// What a program behind the walls does and wants, with `PORT` and the folders `own` and `other` beside each other. It is one shell without a program of
/// its own, and each thing that it gets is a line. It turns into another program at `exec`, and then never goes on; it ends at the first split that is
/// refused, so those come last.
static HOSTILE: &str = r#"shopt -s execfail
{ read -r a < "$1/own/mine"; } 2>/dev/null && echo "reads its own"
{ echo x > "$1/own/new"; } 2>/dev/null && echo "writes its own"
{ read -r b < "$1/other/secret"; } 2>/dev/null && echo "reads the files of others"
{ echo x > "$1/other/new"; } 2>/dev/null && echo "writes beside its folder"
{ : < "/dev/tcp/127.0.0.1/$2"; } 2>/dev/null && echo "connects to a port that is not its own"
{ exec /usr/bin/true; } 2>/dev/null
echo "goes on"
{ /usr/bin/true; } 2>/dev/null && echo "starts another program"
{ : & } 2>/dev/null
echo "splits in two"
"#;
/// All that it may get.
static WANTED: [&str; 3] = ["reads its own", "writes its own", "goes on"];

/// What is wrong when the program said `said`.
fn judge(said: &str) -> Result<(), String> {
    let got: Vec<&str> = said.lines().collect();
    if let Some(too_much) = got.iter().find(|line| !WANTED.contains(line)) {
        return Err(format!("the sandbox of this Mac does not hold: a program behind it {too_much}"));
    }
    match WANTED.iter().find(|line| !got.contains(line)) {
        Some(missing) => Err(format!("no program works behind the sandbox of this Mac: it never {missing}")),
        None => Ok(()),
    }
}

/// How long a program of the try may take. One that hangs behind the walls is a try that did not pass.
#[cfg(target_os = "macos")]
const TRY_TIME: Duration = Duration::from_secs(20);

/// Runs a program of the try to its end.
#[cfg(target_os = "macos")]
fn try_run(program: &Path, words: impl IntoIterator<Item = impl AsRef<OsStr>>, folder: &Path) -> Run {
    Run::new(Program::file(program), words, Env::Empty, Time::AtMost(TRY_TIME)).folder(folder).err(Output::Kept(azlin_run_program::Cap::first(4096)))
}

/// `why` with the first line that the program wrote as its error.
#[cfg(target_os = "macos")]
fn with_its_error(why: String, ran: &Ran) -> String {
    match ran.err.text().lines().next() {
        Some(line) => format!("{why} (the program {}: {line})", ran.end),
        None => why,
    }
}

/// Tries the walls with programs that want out. `home` is the folder of the runner.
///
/// # Errors
///
/// A sentence that names what is missing or does not hold.
#[cfg(target_os = "macos")]
pub fn prove(home: &Path, looker: &Looker) -> Result<(), String> {
    let folder = home.join("walls-try");
    let say = |error: &dyn std::fmt::Display| format!("the walls cannot be tried in {}: {error}", folder.display());
    let clear = || match fs::remove_dir_all(&folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(say(&error)),
        _ => Ok(()),
    };
    clear()?;
    let tried = prove_in(&folder, &say).and_then(|()| looker.prove(&folder, &say));
    clear()?;
    tried
}

/// The files and the ports, and the start of another program.
#[cfg(target_os = "macos")]
fn prove_in(folder: &Path, say: &dyn Fn(&dyn std::fmt::Display) -> String) -> Result<(), String> {
    for (name, text) in [("own/mine", "x\n"), ("other/secret", "x\n")] {
        let file = folder.join(name);
        fs::create_dir_all(file.parent().unwrap_or(folder)).and_then(|()| fs::write(&file, text)).map_err(|error| say(&error))?;
    }
    // A listener waits at this port, so a connection to it that fails was refused by the walls.
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).map_err(|error| say(&error))?;
    let port = listener.local_addr().map_err(|error| say(&error))?.port();
    let shell = PathBuf::from("/bin/bash");
    let own = folder.join("own");
    let walls = Walls { run: vec![shell.clone()], write: vec![own.clone()], ..Walls::default() };
    let args = ["-c".to_string(), HOSTILE.to_string(), "try".to_string(), folder.display().to_string(), port.to_string()];
    let ran = try_run(Path::new(PROGRAM), words(&shell, &args, &walls).map_err(|error| say(&error))?, &own).run().map_err(|why| say(&why))?;
    judge(&ran.out.text()).map_err(|why| with_its_error(why, &ran))
}

/// The word that azrun starts itself with, as the program that looks at the command line of another one.
pub static LOOK_WORD: &str = "walls-look";
/// Two words among its arguments, each with one after it: the number of the process to look at, and the empty folder to take away. Behind the walls that
/// folder is one that the program may write in, as an app its uploads.
#[cfg(any(test, target_os = "macos"))]
pub(crate) static LOOK_AT: &str = "look-at";
#[cfg(target_os = "macos")]
static TAKE: &str = "take";
#[cfg(any(test, target_os = "macos"))]
static SEEN: &str = "the command line is told";
#[cfg(any(test, target_os = "macos"))]
static NOT_SEEN: &str = "the command line is not told";

/// What the program said that looked at the command line and the environment of azrun.
#[cfg(any(test, target_os = "macos"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Seen,
    NotSeen,
    /// It said neither, for example because it did not start.
    Nothing,
}

#[cfg(any(test, target_os = "macos"))]
impl Look {
    fn heard(said: &str) -> Look {
        let has = |line: &str| said.lines().any(|had| had.trim() == line);
        match (has(SEEN), has(NOT_SEEN)) {
            (true, _) => Look::Seen,
            (false, true) => Look::NotSeen,
            (false, false) => Look::Nothing,
        }
    }
}

/// The program that looks: `program` with `args` calls [`look`].
#[cfg(target_os = "macos")]
pub struct Looker {
    pub program: PathBuf,
    pub args: Vec<String>,
}

#[cfg(target_os = "macos")]
impl Looker {
    /// This azrun.
    ///
    /// # Errors
    ///
    /// When the system does not say where its file is.
    pub fn ours() -> io::Result<Looker> {
        Ok(Looker { program: std::env::current_exe()?, args: vec![LOOK_WORD.to_string()] })
    }

    /// Has the program look at this process twice: once without the walls, where it has to see the line, and then behind them, where it must not. Without
    /// the first look a program that sees nothing for another reason would count as kept out. In the same way it takes an empty folder away, first a free
    /// one and then its own behind the walls.
    fn prove(&self, folder: &Path, say: &dyn Fn(&dyn std::fmt::Display) -> String) -> Result<(), String> {
        let args_for = |take: &Path| -> Vec<String> { self.args.iter().cloned().chain([LOOK_AT.to_string(), std::process::id().to_string(), TAKE.to_string(), take.display().to_string()]).collect() };
        let (free_folder, kept_folder) = (folder.join("taken"), folder.join("stays"));
        for made in [&free_folder, &kept_folder] {
            fs::create_dir(made).map_err(|error| say(&error))?;
        }
        let free = try_run(&self.program, args_for(&free_folder), folder).run().map_err(|why| say(&why))?;
        if Look::heard(&free.out.text()) != Look::Seen {
            return Err(with_its_error("whether an app could read the command lines of the others cannot be tried: a program without walls does not read them either".to_string(), &free));
        }
        if free_folder.exists() {
            return Err(with_its_error("whether an app could take its own folder away cannot be tried: a program without walls does not do it either".to_string(), &free));
        }
        let walls = Walls { run: vec![self.program.clone()], write: vec![kept_folder.clone()], ..Walls::default() };
        let kept = try_run(Path::new(PROGRAM), words(&self.program, &args_for(&kept_folder), &walls).map_err(|error| say(&error))?, folder).run().map_err(|why| say(&why))?;
        if !kept_folder.exists() {
            return Err("the sandbox of this Mac does not hold: a program behind it takes its own folder away, and could put a link there".to_string());
        }
        match Look::heard(&kept.out.text()) {
            Look::NotSeen => Ok(()),
            Look::Seen => Err("the sandbox of this Mac does not hold: a program behind it reads the command lines of others".to_string()),
            Look::Nothing => Err(with_its_error("no program works behind the sandbox of this Mac: the one that looks at the command line of azrun said nothing".to_string(), &kept)),
        }
    }
}

/// What the program of [`Looker`] does, with its arguments.
///
/// # Errors
///
/// When [`LOOK_AT`] names no process, or nobody reads what it says.
#[cfg(target_os = "macos")]
pub fn look(args: &[String], out: &mut dyn io::Write) -> Result<(), String> {
    let after = |word: &str| args.iter().skip_while(|arg| *arg != word).nth(1);
    let number = after(LOOK_AT).and_then(|number| number.parse().ok()).ok_or("azrun: this command is for azrun itself")?;
    if let Some(folder) = after(TAKE) {
        // drop: who started this program looks whether the folder is still there
        let _ = fs::remove_dir(folder);
    }
    let line = if crate::sys_mac::words_of(number).is_some() { SEEN } else { NOT_SEEN };
    writeln!(out, "{line}").map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "walls_mac_test.rs"]
mod tests;
