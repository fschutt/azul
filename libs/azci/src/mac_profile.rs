//! The sandbox profile of a native job on a Mac: a text for `sandbox-exec`, which every Mac has. The kernel holds the first program of the job to it and
//! everything that this one starts, and nobody can put it off again.
//!
//! It begins with what every program on a Mac needs (`azlin_syscalls::profile_mac`), and adds what a job is for: the programs of the system and of the
//! developer tools to be run, the folder of the job to be written, and one port of this machine when the job has a door. Each line names a path, a name or
//! a number. Paths go in as parameters and not into the text, so no name of a folder can write a rule. The last rule that fits counts.
//!
//! Apple calls `sandbox-exec` deprecated and has no written promise for the language of these profiles. So azci never trusts that a profile holds: each
//! job begins with a try of it (`mac_box.rs`).

use std::{ffi::OsString, path::{Path, PathBuf}, process::Command};

use azlin_syscalls::profile_mac::{SOCKETS, START, other_names, rule_of_another_name};

pub static PROGRAM: &str = "/usr/bin/sandbox-exec";

/// The door of the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Closed,
    /// The port of this machine where the door of the job listens.
    Door(u16),
}

/// What a job reaches. All are real paths: the kernel compares those.
#[derive(Clone, Debug)]
pub struct Reach {
    /// The folder of the job.
    pub job: PathBuf,
    /// Two folders in it that azci has open or goes back to: the files of the job and its home. The job writes in them, and they keep their places.
    pub files: PathBuf,
    pub home: PathBuf,
    /// A folder in it that the job reads and does not write.
    pub seen: PathBuf,
    /// The developer tools that this Mac has chosen.
    pub tools: PathBuf,
    /// The folders for temporary files that macOS gives the user of the job. Empty when the job runs as the person: those are the person's.
    pub temporary: Vec<PathBuf>,
    pub net: Net,
}

/// What a job gets after the common beginning. A service of macOS that a tool turns out to need goes into [`SERVICES`].
///
/// What is refused though each program asks for it, and goes on without (macOS 15.5, `true`, `cat`, the shells, `date`, `sw_vers`): the terminal
/// (`/dev/tty`), the port over which a debugger listens (`mach-task-special-port-set`), the services for logs, notes and settings (`logd`,
/// `notification_center`, `cfprefsd`) with their shared memory, the probe of dtrace, `kern.bootargs`, `kern.osvariant_status`, `/dev/autofs_nowait`,
/// the file `.CFUserTextEncoding` of the person, and the question whether the loader may let the kernel link the libraries (the loader does it itself then).
static JOB: &str = r#"
; the programs of the system and of the developer tools. A set-id program does not start in a sandbox
(allow process-fork)
(allow process-exec* file-read* file-test-existence file-map-executable
  (subpath "/bin") (subpath "/sbin") (subpath "/usr/bin") (subpath "/usr/sbin") (subpath "/usr/libexec")
  (subpath "/Library/Developer/CommandLineTools") (subpath (param "TOOLS")))
; what Apple put on the sealed part of the disk, where nobody can change a file: a program loads its own library from there. perl without it ends by
; signal 6: "Library not loaded: /System/Library/Perl/5.34/darwin-thread-multi-2level/CORE/libperl.dylib"
(allow file-read* file-test-existence file-map-executable (subpath "/System/Library"))
(allow file-read* file-test-existence (subpath "/usr/share"))
; these folders lie on the other part, though their names say it otherwise (macOS lists them in /usr/share/firmlinks): caches, voices, models
(deny process-exec* file-read* file-test-existence file-map-executable
  (subpath "/System/Library/Caches") (subpath "/System/Library/Speech") (subpath "/System/Library/Assets") (subpath "/System/Library/AssetsV2")
  (subpath "/System/Library/PreinstalledAssets") (subpath "/System/Library/PreinstalledAssetsV2")
  (subpath "/System/Library/CoreServices/CoreTypes.bundle/Contents/Library") (subpath "/usr/libexec/cups") (subpath "/usr/share/snmp"))
; what these programs read: texts of all languages and time zones, the settings of the shells, which shell is `sh`, which developer tools are chosen
(allow file-read* file-test-existence
  (subpath "/private/etc/ssl") (subpath "/private/var/select")
  (subpath "/private/var/db/timezone") (subpath "/var/db/timezone") (literal "/private/etc/localtime") (literal "/etc/localtime")
  (literal "/private/etc/hosts") (literal "/private/etc/shells") (literal "/private/etc/bashrc") (literal "/private/etc/profile")
  (literal "/private/etc/zshenv") (literal "/private/etc/zprofile") (literal "/private/etc/zshrc") (literal "/private/etc/paths") (subpath "/private/etc/paths.d")
  (literal "/private/var/db/xcode_select_link") (literal "/dev/fd"))
; the same files by the names that programs write. /etc and /var are links, and macOS asks for the path as it was written before it follows one
(allow file-test-existence
  (subpath "/etc/ssl") (subpath "/var/select") (literal "/etc/hosts") (literal "/etc/shells") (literal "/etc/bashrc") (literal "/etc/profile")
  (literal "/etc/zshenv") (literal "/etc/zprofile") (literal "/etc/zshrc") (literal "/etc/paths") (subpath "/etc/paths.d") (literal "/var/db/xcode_select_link"))
; that the folders above these are there. What else lies in them is not told
(allow file-read-metadata file-test-existence
  (path-ancestors (param "JOB")) (path-ancestors (param "TOOLS")) (path-ancestors "/Library/Developer/CommandLineTools")
  (path-ancestors "/usr/bin") (path-ancestors "/private/etc/ssl") (path-ancestors "/private/var/select") (path-ancestors "/private/var/db/timezone") (path-ancestors "/dev/fd"))
; a second handle of an open file, with which a shell writes into one, and whether a handle may write. Without the first zsh says "cannot duplicate fd 1:
; operation not permitted", without the second ssh-keygen says "Unable to save public key to ./k.pub: Operation not permitted". The last one changes
; whether a handle waits: rustc without it says "failed to create jobserver: Operation not permitted"
(allow system-fcntl (fcntl-command F_DUPFD F_DUPFD_CLOEXEC F_GETFL F_SETFL))
; what a program of the job asks for its own files: `File::sync_all` of Rust and `File.Sync` of Go (F_FULLFSYNC), and the locks of sqlite on a part of a file.
; Refused, a test that writes a database fails
(allow system-fcntl (fcntl-command F_FULLFSYNC F_GETLK F_SETLK F_SETLKW))
; to go back to its own user, which is all that a program without rights can do with it. codesign without it ends by signal 6: "UNIX error exception: 1"
(allow syscall-unix (syscall-number SYS_seteuid))
; the programs of the job, and no other one
(allow process-info* signal (target same-sandbox))
; node and java write code and run it
(allow dynamic-code-generation)
"#;

/// What a job may do in a folder of its own.
static OWN: &str = "process-exec* file-read* file-write* file-test-existence file-map-executable file-lock file-link file-clone";

/// The services of macOS that a job may ask, each with the message that showed the need. All others are closed. How a need is shown: the tools of a job run
/// once in a form of this profile that allows all and reports what no line names (`(allow (with report) default)`), then each such thing is refused.
/// The first text is the name of the service, the second says which tool needs it and what the system said without it.
///
/// `opendirectoryd.libinfo` tells the accounts of this Mac, as `/etc/passwd` does on Linux: name, number, groups, home folder and shell of each, no password.
/// On a Mac that belongs to the directory of a company, the system also asks the server of that directory for a name.
static SERVICES: &[(&str, &str)] = &[(
    "com.apple.system.opendirectoryd.libinfo",
    "without this service (mach-lookup refused) id -un knows no name, and ssh-keygen ends with \"No user exists for uid 501\"",
)];

/// What no rule before it opens again.
static LAST: &str = "(deny file-write-setugid)\n";

/// The other names of the folders for temporary files.
fn others(reach: &Reach) -> Vec<PathBuf> {
    reach.temporary.iter().flat_map(|folder| other_names(folder, folder)).collect()
}

/// The text of the profile.
pub fn text(reach: &Reach) -> String {
    let mut text = format!("{START}{JOB}");
    for (name, needed) in SERVICES {
        text.push_str(&format!("; {needed}\n(allow mach-lookup (global-name \"{name}\"))\n"));
    }
    // the folder of the job and the ones for its temporary files. A socket can be a file in the first
    let temporary = || (0..reach.temporary.len()).map(|number| format!("TEMPORARY{number}"));
    std::iter::once("JOB".to_string()).chain(temporary()).for_each(|name| text.push_str(&format!("(allow {OWN} (subpath (param \"{name}\")))\n")));
    // macOS tells a program its folder for temporary files as `/var/folders/...`, which is a name of the same folder that goes through a link
    (0..others(reach).len()).for_each(|number| text.push_str(&rule_of_another_name(&format!("OTHER{number}"))));
    text.push_str("(allow network-bind network-inbound network-outbound (subpath (param \"JOB\")))\n");
    text.push_str(SOCKETS);
    // what azci puts there between two steps
    text.push_str("(deny file-write* (subpath (param \"SEEN\")))\n");
    // these folders keep their places. Without this rule a job gives its folder `files` another name and makes a link to ~/.ssh there, and a program that
    // azci then starts with the path goes through the link. To take a name away and to give it another one need this same right
    let stay: String = ["JOB", "FILES", "HOME"].map(str::to_string).into_iter().chain(temporary()).map(|name| format!(" (literal (param \"{name}\"))")).collect();
    text.push_str(&format!("(deny file-write-unlink{stay})\n"));
    match reach.net {
        Net::Closed => {}
        // a rule for an address knows the names `localhost` and `*` only
        Net::Door(port) => text.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n")),
    }
    text.push_str(LAST);
    text
}

/// The text of a job without a door, for the key of a try: when the text has changed since the last try, the try is made again.
pub fn text_of_a_job() -> String {
    text(&Reach { job: PathBuf::new(), files: PathBuf::new(), home: PathBuf::new(), seen: PathBuf::new(), tools: PathBuf::new(), temporary: Vec::new(), net: Net::Closed })
}

/// The words that start a program behind the profile. `sandbox-exec` becomes the program, so the number of the process is that of the program.
pub fn words(reach: &Reach) -> Vec<OsString> {
    let mut words: Vec<OsString> = vec![PROGRAM.into()];
    let mut named = |name: &str, path: &Path| {
        let mut word = OsString::from(format!("{name}="));
        word.push(path);
        words.extend(["-D".into(), word]);
    };
    named("JOB", &reach.job);
    named("FILES", &reach.files);
    named("HOME", &reach.home);
    named("SEEN", &reach.seen);
    named("TOOLS", &reach.tools);
    reach.temporary.iter().enumerate().for_each(|(number, folder)| named(&format!("TEMPORARY{number}"), folder));
    others(reach).iter().enumerate().for_each(|(number, folder)| named(&format!("OTHER{number}"), folder));
    words.extend(["-p".into(), text(reach).into()]);
    words
}

/// What the two programs get that open the folder of a job which ran as the person, so that it can be removed ([`cleaning`]).
///
/// `chflags -R` and `chmod -R` look at a name and then change it by the same name. A program of the job that goes on running puts a link there between the
/// two, for example to `~/.ssh/id_ed25519`, and without a profile the key of the person gets the rights that were meant for a file of the job. The kernel
/// compares a rule with where a file really lies, so behind this one the change ends in "Operation not permitted".
static CLEANING: &str = r#"
(allow process-exec* file-read* file-test-existence file-map-executable (literal "/usr/bin/chflags") (literal "/bin/chmod"))
; that the folders above these and above the job are there
(allow file-read-metadata file-test-existence (path-ancestors "/usr/bin/chflags") (path-ancestors "/bin/chmod") (path-ancestors (param "JOB")))
; the names in the folder of the job, and of each file its flags, its rights and its list of rights. For a flag macOS asks for the right to write as a
; whole, also when `file-write-flags` is open (15.5: "chflags deny(1) file-write*" for each file that nobody may change). So that is opened, and what
; changes the bytes, the names and the owner of a file is closed again
(allow file-read* file-test-existence file-write* (subpath (param "JOB")))
(deny file-write-create file-write-data file-write-owner file-write-unlink file-write-xattr (subpath (param "JOB")))
"#;

/// The text for the programs that open the folder of a job.
fn text_of_cleaning() -> String {
    format!("{START}{CLEANING}{LAST}")
}

/// The words before `/usr/bin/chflags` and `/bin/chmod` that open the folder of a job, for a job that ran as the person. `job` is a real path.
pub fn cleaning(job: &Path) -> Vec<OsString> {
    let mut named = OsString::from("JOB=");
    named.push(job);
    vec![PROGRAM.into(), "-D".into(), named, "-p".into(), text_of_cleaning().into()]
}

/// A command from its words.
pub fn command(words: &[OsString]) -> Option<Command> {
    let (first, rest) = words.split_first()?;
    let mut command = Command::new(first);
    command.args(rest);
    Some(command)
}

#[cfg(test)]
#[path = "mac_profile_test.rs"]
mod tests;
