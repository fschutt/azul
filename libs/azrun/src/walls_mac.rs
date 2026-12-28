//! The walls of an app on a Mac: a profile for `sandbox-exec`, which every Mac has. The kernel holds the engine to it from its first line on, and nothing
//! puts it off again.
//!
//! - **Starts:** the engine, once. It cannot split itself in two, so no program of an app is there when the app has gone.
//! - **Files:** those of [`Walls`], the libraries of the system, the certificates of the system.
//! - **Ports:** it listens on its own one and connects to its doors on this machine. A profile knows no other addresses than "this machine" and "all", so an
//!   app that listens on all addresses is seen on the network; the engine then takes connections of the runner only ([`crate::ways`]).
//! - **The system:** no service of macOS is asked, no other process looked at, and only the own one gets signals.
//!
//! What Linux has and a Mac has not: a list of single system calls, and a cap of the kernel for the memory of an app.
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

/// The last rule that fits counts: what the base of Apple opens and an app must not have is closed below it.
static START: &str = r#"(version 1)
(deny default)
(import "system.sb")
(deny mach-lookup)
(deny mach-register)
(deny network-outbound (literal "/private/var/run/syslog"))
(deny file-write* (prefix "/cores/"))
(deny file-read* (literal "/private/etc/master.passwd"))
(deny sysctl-read (sysctl-name-prefix "kern.proc"))
(allow process-info* (target self))
(allow signal (target self))
(allow file-read-metadata)
(allow file-read* (literal "/private/etc/hosts") (literal "/private/etc/localtime") (subpath "/private/etc/ssl"))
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
        text.push_str(&format!("(allow network-bind network-inbound (local tcp \"*:{port}\"))\n"));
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

#[cfg(test)]
#[path = "walls_mac_test.rs"]
mod tests;
