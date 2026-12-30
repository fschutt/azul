use std::{os::unix::process::CommandExt as _, process::Output};

use super::*;
use crate::{Internet, Local, Sockets};

/// Tells the test program that it is the program that was started, and what it tries.
static INSIDE: &str = "AZLIN_SYSCALLS_ONCE_INSIDE";
/// A variable of the process that starts the program. Cargo gives it to every test.
static OF_OURS: &str = "CARGO_MANIFEST_DIR";

/// The program behind the filter. It says what it was given, and whether it can start another one.
#[test]
fn the_program_that_was_started() {
    if std::env::var_os(INSIDE).is_none() {
        return;
    }
    println!("GOT name {}", std::env::args().next().unwrap());
    std::env::vars().for_each(|(name, _)| println!("GOT variable {name}"));
    let own = CString::new("/proc/self/exe").unwrap();
    // The list of words lies where no program has memory: an open call ends with EFAULT, a closed one with ENOSYS, and this process goes on.
    // SAFETY: the name lives until the call returns, and the kernel says EFAULT for the other address.
    let done = unsafe { libc::syscall(libc::SYS_execve, own.as_ptr(), 8usize, 0usize, 0u64, 0u64, 0u64) };
    println!("GOT start {done} {}", io::Error::last_os_error().raw_os_error().unwrap());
}

fn command() -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["once_linux::tests::the_program_that_was_started", "--exact", "--nocapture", "--test-threads", "1"]).env_clear().env(INSIDE, "x");
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    command
}

/// Starts it and drops the watch, so that the kernel answers the refused calls by itself.
fn started(mut command: Command, first_word: Option<&'static str>) -> io::Result<Output> {
    let who = Who::CiEngine(Sockets { local: Local::Closed, internet: Internet::Closed });
    let (ready, ear) = ready_once(who, Signals::ByFilter)?;
    let begin = ready.start_of(&command, first_word.map(OsStr::new))?;
    // SAFETY: the closure makes calls of the system and nothing else.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            Err(begin.begin())
        });
    }
    let child = command.spawn()?;
    drop(ear);
    child.wait_with_output()
}

fn lines(out: &Output) -> Vec<String> {
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let got: Vec<String> = text.lines().filter_map(|line| Some(line.split_once("GOT ")?.1.to_string())).collect();
    assert!(got.len() > 2, "{text}\n{}", String::from_utf8_lossy(&out.stderr));
    got
}

#[test]
fn the_program_begins_with_its_own_name_and_variables_and_starts_no_other_one() {
    assert!(std::env::var_os(OF_OURS).is_some(), "the test needs a variable that the program must not get");
    let got = lines(&started(command(), Some("another-name")).unwrap());
    assert_eq!(got, ["name another-name".to_string(), format!("variable {INSIDE}"), format!("start -1 {}", libc::ENOSYS)]);
    // without another name it has its path
    let got = lines(&started(command(), None).unwrap());
    assert_eq!(got[0], format!("name {}", std::env::current_exe().unwrap().display()));
    // the control: the same program without the filter may start another one
    let got = lines(&command().output().unwrap());
    assert_eq!(got.last().unwrap(), &format!("start -1 {}", libc::EFAULT));
}

/// `Command` does not say whether its list was emptied, so a caller that forgets it gets a program with too few variables, and never with ours.
#[test]
fn a_command_that_keeps_our_variables_does_not_hand_them_on() {
    let mut keeps = Command::new(std::env::current_exe().unwrap());
    keeps.args(["once_linux::tests::the_program_that_was_started", "--exact", "--nocapture", "--test-threads", "1"]).env(INSIDE, "x");
    keeps.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let got = lines(&started(keeps, None).unwrap());
    assert!(!got.contains(&format!("variable {OF_OURS}")), "{got:?}");
}

#[test]
fn a_program_that_is_not_there_is_an_error_of_the_start() {
    let why = started(Command::new("/nowhere/program"), None).unwrap_err();
    assert_eq!(why.raw_os_error(), Some(libc::ENOENT), "{why}");
    // nobody looks through PATH
    assert_eq!(started(Command::new("true"), None).unwrap_err().kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn each_start_has_a_word_of_its_own() {
    assert_ne!(Word::new().unwrap().0, Word::new().unwrap().0);
}
