//! The walls of an app on a Mac: a profile for `sandbox-exec`, which every Mac has. The kernel holds the engine to it from its first line on, and nothing
//! puts it off again.
//!
//! - **Starts:** the engine, once. It cannot split itself in two, so no program of an app is there when the app has gone.
//! - **Files:** those of [`Walls`], the libraries of the system, the certificates of the system.
//! - **Ports:** it listens on its own one, on 127.0.0.1 only, and connects to its doors on this machine. An app that asks for all addresses (`0.0.0.0`) is
//!   refused by the system and does not start: its command has to say 127.0.0.1, for example `php -S 127.0.0.1:${PORT}`.
//! - **The system:** no service of macOS is asked, no other process looked at, and only the own one gets signals.
//!
//! What Linux has and a Mac has not: a list of single system calls, and a cap of the kernel for the memory of an app.
//!
//! **What no profile closes:** by its number every process tells the words of its line and its environment to every other one of the same user (`KERN_PROCARGS2`);
//! the sandbox is not asked, not even with `(deny sysctl*)`. Three things stand against that:
//!
//! - Neither of the two holds a secret: an app gets all its variables through a file in a folder of its own ([`crate::engine::line`]).
//! - macOS leaves the environment out for a program that is signed with the flag `restrict`. Ours are for a Mac; azrun says it when its own flag is missing
//!   ([`crate::sys_mac::restricted`]), and has a program behind the walls look at a second azrun ([`peek`]). The line of the program is shown all the same.
//! - The kernel keeps both from another user. As a service azrun has a user for itself; by hand the other programs of the person stay open to an app
//!   that got out of its engine.
//!
//! Which program file a process of the same user runs can be asked by its number too, and stays open.
//!
//! Apple calls `sandbox-exec` deprecated and promises nothing for the language of the profiles. So the runner believes no profile: it tries one when it
//! starts ([`prove`]), with a program that wants what an app must not have, and without that proof no app starts.
//!
//! Paths go in as parameters and not into the text, so no name of a folder can write a rule.

use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::{fs, io, path::Path, process::Command};

use crate::walls::Walls;

#[cfg(target_os = "macos")]
static PROGRAM: &str = "/usr/bin/sandbox-exec";

/// Everything is closed, and each line opens one thing that an engine needs. There is no `(import "system.sb")`: that text of Apple opens some thirty
/// services of macOS, the lists of users and whatever the next macOS adds to it.
static START: &str = r#"(version 1)
(deny default)
; the libraries of macOS, which the loader maps before the first line of the program
(allow file-read* file-map-executable
  (subpath "/usr/lib") (subpath "/System/Library/Frameworks") (subpath "/System/Library/PrivateFrameworks")
  (subpath "/System/Cryptexes/OS") (subpath "/System/Volumes/Preboot/Cryptexes/OS"))
; the loader opens the root to find them, and the version of macOS stands in a file
(allow file-read* (literal "/") (literal "/System/Library/CoreServices/SystemVersion.plist"))
(allow file-read* (literal "/dev/random") (literal "/dev/urandom"))
(allow file-read* file-write-data (literal "/dev/null") (literal "/dev/zero"))
; the time of day where the server stands, the names of this machine, the certificates
(allow file-read* (subpath "/private/var/db/timezone") (subpath "/usr/share/zoneinfo") (literal "/private/etc/localtime"))
(allow file-read* (literal "/private/etc/hosts") (subpath "/private/etc/ssl"))
; whether a file is there, its size and its times, but not what it holds
(allow file-read-metadata)
; the processors, the memory, the version of the kernel
(allow sysctl-read (sysctl-name-prefix "hw.") (sysctl-name-prefix "machdep.cpu.") (sysctl-name-prefix "vm.")
  (sysctl-name "kern.osrelease") (sysctl-name "kern.osversion") (sysctl-name "kern.osproductversion") (sysctl-name "kern.ostype") (sysctl-name "kern.version")
  (sysctl-name "kern.argmax") (sysctl-name "kern.maxfilesperproc") (sysctl-name "kern.usrstack64") (sysctl-name "kern.bootargs") (sysctl-name "kern.secure_kernel"))
(allow process-info* (target self))
(allow signal (target self))
; the engine compiles, and shares the memory of a program that splits in two
(allow dynamic-code-generation)
(allow ipc-posix-shm* (ipc-posix-name-prefix "/wsm") (ipc-posix-name-prefix "wsm"))
"#;

/// The text of the profile, and the paths that its parameters stand for.
fn profile(walls: &Walls) -> (String, Vec<(String, PathBuf)>) {
    let mut text = START.to_string();
    let mut named: Vec<(String, PathBuf)> = Vec::new();
    let mut allow = |list: &[PathBuf], rights: &str, kind: &str| {
        for path in list {
            let name = format!("P{}", named.len());
            text.push_str(&format!("(allow {rights} ({kind} (param \"{name}\")))\n"));
            named.push((name, path.clone()));
        }
    };
    allow(&walls.run, "process-exec* file-read* file-map-executable", "literal");
    allow(&walls.read, "file-read*", "subpath");
    allow(&walls.write, "file-read* file-write*", "subpath");
    for port in &walls.bind {
        text.push_str(&format!("(allow network-bind network-inbound (local tcp \"localhost:{port}\"))\n"));
    }
    for port in &walls.connect {
        text.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n"));
    }
    text.push_str("(deny process-fork)\n(deny file-write-setugid)\n");
    (text, named)
}

/// The same walls with the real paths, which are the ones that the kernel compares.
#[cfg(target_os = "macos")]
fn real(walls: &Walls) -> io::Result<Walls> {
    let all = |list: &[PathBuf]| -> io::Result<Vec<PathBuf>> {
        list.iter().map(|path| fs::canonicalize(path).map_err(|error| io::Error::new(error.kind(), format!("the walls of the app: {}: {error}", path.display())))).collect()
    };
    Ok(Walls { run: all(&walls.run)?, read: all(&walls.read)?, write: all(&walls.write)?, bind: walls.bind.clone(), connect: walls.connect.clone() })
}

/// The program behind its walls. `sandbox-exec` becomes the program, so its number is that of the program.
///
/// # Errors
///
/// The error of the system for a path that is not there.
#[cfg(target_os = "macos")]
pub fn command(program: &Path, args: &[String], walls: &Walls) -> io::Result<Command> {
    let (text, named) = profile(&real(walls)?);
    let mut command = Command::new(PROGRAM);
    for (name, path) in &named {
        let mut word = std::ffi::OsString::from(format!("{name}="));
        word.push(path);
        command.arg("-D").arg(word);
    }
    // The rule for a program is one for its real path.
    command.arg("-p").arg(text).arg(fs::canonicalize(program)?).args(args);
    Ok(command)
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

/// Tries the walls with a program that wants out. `home` is the folder of the runner.
///
/// # Errors
///
/// A sentence that names what is missing or does not hold.
#[cfg(target_os = "macos")]
pub fn prove(home: &Path) -> Result<(), String> {
    if !Path::new(PROGRAM).is_file() {
        return Err(format!("{PROGRAM} is not there"));
    }
    let folder = home.join("walls-try");
    let say = |error: io::Error| format!("the walls cannot be tried in {}: {error}", folder.display());
    let clear = || match fs::remove_dir_all(&folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    clear().map_err(say)?;
    for (name, text) in [("own/mine", "x\n"), ("other/secret", "x\n")] {
        let file = folder.join(name);
        fs::create_dir_all(file.parent().unwrap_or(&folder)).and_then(|()| fs::write(&file, text)).map_err(say)?;
    }
    // Somebody listens there, so that a connection fails by the walls and by nothing else.
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).map_err(say)?;
    let port = listener.local_addr().map_err(say)?.port();
    let shell = PathBuf::from("/bin/bash");
    let own = folder.join("own");
    let walls = Walls { run: vec![shell.clone()], read: Vec::new(), write: vec![own.clone()], bind: Vec::new(), connect: Vec::new() };
    let words = ["-c".to_string(), HOSTILE.to_string(), "try".to_string(), folder.display().to_string(), port.to_string()];
    let ended = command(&shell, &words, &walls).and_then(|mut command| command.env_clear().current_dir(&own).stdin(std::process::Stdio::null()).output()).map_err(say)?;
    clear().map_err(say)?;
    judge(&String::from_utf8_lossy(&ended.stdout)).map_err(|why| match String::from_utf8_lossy(&ended.stderr).lines().next() {
        Some(line) => format!("{why} ({line})"),
        None => why,
    })
}

/// The word that this program is started with to be the one that is looked at, or the one that looks.
pub static TRY_WORD: &str = "walls-try";
/// Says to that program which of the two it is: [`WAITS`], or the number of the process to look at.
pub(crate) static TRY_ENV: &str = "AZRUN_WALLS_TRY";
static WAITS: &str = "waits";
/// Planted in the environment of the one that is looked at. It is no secret.
static PLANTED: (&str, &str) = ("AZRUN_WALLS_PLANTED", "a-word-that-nobody-should-see");
static SEEN: &str = "it was seen";
static NOT_SEEN: &str = "it was not seen";

/// Whether an app behind the walls reads the environment of another program of its user.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Peek {
    Open,
    Closed,
    /// Nobody knows, so it counts as open.
    NotTried(String),
}

impl Peek {
    /// The line for the log of the runner.
    pub fn sentence(&self, restricted: Option<bool>) -> String {
        let after = "azrun gives an app no secret in either. What a person started as the same user is not closed to such an app: a server has a user for azrun alone";
        let flag = match restricted {
            Some(true) => "",
            Some(false) => "azrun is not signed with the flag `restrict`, as the released one is; ",
            None => "macOS does not say whether azrun is signed with the flag `restrict`; ",
        };
        let said = match self {
            Peek::Open => format!("an app that got out of its engine reads the command line and the environment of azrun; {after}"),
            Peek::Closed => format!("an app that got out of its engine does not read the environment of azrun, but the command lines; {after}"),
            Peek::NotTried(why) => format!("whether an app that got out of its engine reads the environments of other programs could not be tried ({why}), so take it that it does; {after}"),
        };
        format!("{flag}{said}")
    }

    /// What the program said that looked.
    fn heard(said: &str) -> Peek {
        let has = |line: &str| said.lines().any(|had| had.trim() == line);
        match (has(SEEN), has(NOT_SEEN)) {
            (true, _) => Peek::Open,
            (false, true) => Peek::Closed,
            (false, false) => Peek::NotTried("the program that looks said nothing".to_string()),
        }
    }
}

/// Has a program behind the walls look at another one with a planted word. Both are `program` with `args`, which calls [`tried`].
#[cfg(target_os = "macos")]
pub fn peek(program: &Path, args: &[String]) -> Peek {
    let try_it = || -> io::Result<Peek> {
        let mut other = Command::new(program).args(args).env_clear().env(TRY_ENV, WAITS).env(PLANTED.0, PLANTED.1).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
        let looked = (|| {
            // It is there with its environment when it says its first line.
            io::BufRead::read_line(&mut io::BufReader::new(other.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?), &mut String::new())?;
            // Without the walls it has to be seen, or the look proves nothing.
            let look = |mut command: Command| command.env_clear().env(TRY_ENV, other.id().to_string()).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().map(|done| Peek::heard(&String::from_utf8_lossy(&done.stdout)));
            let mut free = Command::new(program);
            free.args(args);
            match look(free)? {
                Peek::Open => look(command(program, args, &Walls { run: vec![program.to_path_buf()], ..Walls::default() })?),
                Peek::Closed => Ok(Peek::Closed),
                not => Ok(not),
            }
        })();
        // Its standard input ends, and it with it.
        drop(other.stdin.take());
        other.wait()?;
        looked
    };
    try_it().unwrap_or_else(|error| Peek::NotTried(error.to_string()))
}

/// The two programs of [`peek`]. `false` when [`TRY_ENV`] does not say which one this is.
#[cfg(target_os = "macos")]
pub fn tried(out: &mut dyn io::Write) -> bool {
    let Ok(which) = std::env::var(TRY_ENV) else { return false };
    if which == WAITS {
        // drop: a runner that is gone closes the standard input too
        let _ = writeln!(out, "waits").and_then(|()| out.flush());
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        return true;
    }
    let seen = which.parse().ok().and_then(crate::sys_mac::words_of).is_some_and(|words| words.windows(PLANTED.1.len()).any(|part| part == PLANTED.1.as_bytes()));
    let _ = writeln!(out, "{}", if seen { SEEN } else { NOT_SEEN });
    true
}

#[cfg(test)]
#[path = "walls_mac_test.rs"]
mod tests;
