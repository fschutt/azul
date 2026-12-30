//! The first steps of the service on Linux: they give the runner a range of users, one for each site.
//!
//! The unit starts `azrun as-service azrun serve ...` as root, with four rights ([`crate::unit`]). Before the program reads a setting, a file of a site or a
//! message, and while it has one thread, [`begin`] does this:
//!
//! 1. It looks up the user `azrun` in `/etc/passwd`, for example 998. The range follows from that number: [`Numbers::of`].
//! 2. It makes a user namespace: a part of the kernel's bookkeeping in which only the users exist that are written into it. Here these are the user `azrun`
//!    and the numbers of the range. Root of the machine is none of them, so no call leads back to it.
//! 3. It becomes the user `azrun` and gives away every right but five ([`KEPT`]). They count for the users of the namespace only.
//!
//! From then on the runner can start an app as the user of its site and end it again. A step that fails ends the start: the service is down, and the log
//! says at which step.
//!
//! The steps are made once more by `azrun print-unit`, in a process that ends after them, when the unit is written ([`fits`]): a system that has no user
//! namespaces gets the unit without a range, and the state of the runner says "one user for all sites".

#![cfg_attr(target_os = "linux", allow(unsafe_code))]

use std::fmt;

/// The word before the name of the user in the unit.
pub static WORD: &str = "as-service";
/// The first number of the first range. systemd's list of users (UIDS-GIDS.md) has no program for the numbers from here up to 2 147 352 575.
const BASE: u32 = 1_900_000_000;
/// The numbers of one range, one for each site that a server ever had.
pub const COUNT: u32 = 65_536;
/// The users of services have small numbers; a larger one would give a range that systemd uses.
const MOST_SERVICE: u32 = 3_000;

/// The first and the last number of all ranges together.
pub const OF_SITES: (u32, u32) = (BASE, BASE + MOST_SERVICE * COUNT - 1);

/// Whether a number is one that some runner gives to a site.
#[must_use]
pub const fn is_of_a_site(number: u32) -> bool {
    number >= OF_SITES.0 && number <= OF_SITES.1
}

/// The words of `azrun` that may begin with a range.
static MAY_BEGIN: [&str; 2] = ["serve", "give-back"];

/// The users of one runner. Inside and outside of the namespace the numbers are the same, so `ls -l` shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Numbers {
    /// The user of the runner and its group.
    pub user: u32,
    pub group: u32,
    /// The first number of the range.
    pub first: u32,
    pub count: u32,
}

/// Why there is no range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoRange {
    /// The system does not do it, for example a container without the right for it.
    Forbidden(String),
    /// It cannot be done as it is asked for, and a person has to change something.
    Wrong(String),
}

impl fmt::Display for NoRange {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoRange::Forbidden(why) => write!(out, "this system gives azrun no range of users: {why}"),
            NoRange::Wrong(why) => out.write_str(why),
        }
    }
}

/// What the system says about its users.
pub struct Files {
    pub passwd: String,
    pub group: String,
    pub subuid: String,
    pub subgid: String,
}

impl Files {
    /// # Errors
    ///
    /// A sentence for a file that cannot be read. A system without `/etc/subuid` has given nobody a range.
    #[cfg(target_os = "linux")]
    fn here() -> Result<Files, NoRange> {
        let read = |path: &str| std::fs::read_to_string(path).map_err(|error| (error.kind(), NoRange::Wrong(format!("{path}: {error}"))));
        let or_none = |path: &str| match read(path) {
            Err((std::io::ErrorKind::NotFound, _)) => Ok(String::new()),
            read => read.map_err(|(_, why)| why),
        };
        Ok(Files { passwd: read("/etc/passwd").map_err(|(_, why)| why)?, group: read("/etc/group").map_err(|(_, why)| why)?, subuid: or_none("/etc/subuid")?, subgid: or_none("/etc/subgid")? })
    }
}

impl Numbers {
    /// The range for the runner whose user has this number: another one for each user of the machine, so two runners never share one.
    fn of(user: u32, group: u32) -> Result<Numbers, NoRange> {
        if user == 0 || group == 0 {
            return Err(NoRange::Wrong("azrun is not started for root: it needs a user of its own".to_string()));
        }
        if user >= MOST_SERVICE {
            return Err(NoRange::Wrong(format!("the user of azrun has the number {user}, and the range for its sites needs one below {MOST_SERVICE}, as useradd --system gives it")));
        }
        Ok(Numbers { user, group, first: BASE + user * COUNT, count: COUNT })
    }

    /// The numbers for the user `name`, when nobody else on the machine has one of them.
    ///
    /// # Errors
    ///
    /// A sentence that names the file and the line that has a number of the range.
    pub fn find(name: &str, files: &Files) -> Result<Numbers, NoRange> {
        let entry = files.passwd.lines().find_map(|line| {
            let mut fields = line.split(':');
            (fields.next() == Some(name)).then(|| Some((fields.nth(1)?.parse().ok()?, fields.next()?.parse().ok()?)))
        });
        let (user, group) = entry.flatten().ok_or_else(|| NoRange::Wrong(format!("/etc/passwd has no user {name:?}")))?;
        let found = Numbers::of(user, group)?;
        for (file, text) in [("/etc/passwd", &files.passwd), ("/etc/group", &files.group)] {
            let taken = text.lines().find(|line| line.split(':').nth(2).and_then(|number| number.parse().ok()).is_some_and(|number| found.has(number)));
            if let Some(line) = taken {
                return Err(found.taken(file, line));
            }
        }
        for (file, text) in [("/etc/subuid", &files.subuid), ("/etc/subgid", &files.subgid)] {
            let taken = text.lines().find(|line| {
                let mut fields = line.split(':').skip(1).map(|field| field.trim().parse::<u64>());
                match (fields.next(), fields.next()) {
                    (Some(Ok(first)), Some(Ok(count))) => first < u64::from(found.first) + u64::from(found.count) && first.saturating_add(count) > u64::from(found.first),
                    _ => false,
                }
            });
            if let Some(line) = taken {
                return Err(found.taken(file, line));
            }
        }
        Ok(found)
    }

    fn taken(self, file: &str, line: &str) -> NoRange {
        // only the name: the rest of a line may be long, and it is no news to the reader
        let name = line.split(':').next().unwrap_or("");
        NoRange::Wrong(format!("the numbers {} to {} are for the sites of azrun, and {file} gives some of them to {name:?}: give {name:?} other ones", self.first, self.first + self.count - 1))
    }

    /// Whether a number is one of a site.
    #[must_use]
    pub const fn has(self, number: u32) -> bool {
        number >= self.first && number - self.first < self.count
    }

    /// What is written into the namespace: each number means itself.
    fn map(self, own: u32) -> String {
        format!("{own} {own} 1\n{} {} {}\n", self.first, self.first, self.count)
    }
}

/// What the runner began as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Began {
    /// With a range of users.
    With(Numbers),
    /// As the user that started it.
    AsOne,
}

/// The words of a start with a range: the name of the user, and the words after it.
fn asked(args: &[String]) -> Option<(&str, &[String])> {
    match args {
        [word, name, rest @ ..] if word == WORD => Some((name, rest)),
        _ => None,
    }
}

/// Makes the range when the unit asks for it, and gives the words that are left. Call it first in `main`.
///
/// # Errors
///
/// The step that failed. The program has to end then.
pub fn begin(args: &[String]) -> Result<(Began, &[String]), String> {
    let Some((name, rest)) = asked(args) else { return Ok((Began::AsOne, args)) };
    if !rest.first().is_some_and(|word| MAY_BEGIN.contains(&word.as_str())) {
        return Err(format!("{WORD} is for the service: after the name of the user comes {}", MAY_BEGIN.join(" or ")));
    }
    enter_as(name).map(|numbers| (Began::With(numbers), rest)).map_err(|why| why.to_string())
}

#[cfg(target_os = "linux")]
fn enter_as(name: &str) -> Result<Numbers, NoRange> {
    let numbers = Numbers::find(name, &Files::here()?)?;
    linux::enter(numbers).map(|()| numbers)
}

#[cfg(not(target_os = "linux"))]
fn enter_as(_name: &str) -> Result<Numbers, NoRange> {
    Err(NoRange::Forbidden("only Linux has it".to_string()))
}

/// Whether the service of the user `name` can begin with a range here, tried in a process that ends after it. Root asks this when it writes the unit.
///
/// # Errors
///
/// Why not.
#[cfg(target_os = "linux")]
pub fn fits(name: &str) -> Result<Numbers, NoRange> {
    let numbers = Numbers::find(name, &Files::here()?)?;
    linux::try_it(numbers).map(|()| numbers)
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        io::{self, Read, Write},
        os::fd::AsRawFd,
    };

    use super::{NoRange, Numbers};

    /// The rights that the runner keeps, by their numbers in `linux/capability.h`:
    ///
    /// - 0, `CAP_CHOWN`: gives a new folder to the user of its site.
    /// - 5, `CAP_KILL`: ends a process of a site.
    /// - 6 and 7, `CAP_SETGID` and `CAP_SETUID`: start a process as the user of its site.
    /// - 19, `CAP_SYS_PTRACE`: the watch over an engine takes a copy of a socket of the app, to connect it for the app ([`azlin_syscalls::ways`]), and the
    ///   kernel lets a process of another user do that only with this right. Whoever may become a user can look into its processes anyway, so it gives no
    ///   more than number 7.
    ///
    /// All five count inside of the namespace only, for its users. A program that the runner starts gets none of them: they are in no set that passes on,
    /// and the ceiling (the bounding set) is empty.
    const KEPT: [u32; 5] = [0, 5, 6, 7, 19];
    /// The writer of the two lists ends with 0, with the number of an error of the system, or with this: nobody told it to write.
    const NO_WORD: i32 = 252;
    /// It did not end by itself.
    const BROKEN: i32 = 253;

    fn done(what: &str, result: libc::c_long) -> Result<(), NoRange> {
        if result < 0 { Err(NoRange::Forbidden(format!("{what}: {}", io::Error::last_os_error()))) } else { Ok(()) }
    }

    fn pipe() -> Result<(io::PipeReader, io::PipeWriter), NoRange> {
        io::pipe().map_err(|error| NoRange::Forbidden(format!("a pipe: {error}")))
    }

    /// Splits off a process that does `work` and ends with the code that it gives.
    fn split(work: impl FnOnce() -> i32) -> Result<libc::pid_t, NoRange> {
        let threads = crate::sys::split::threads();
        if threads != 1 {
            return Err(NoRange::Wrong(format!("the range of users is made while azrun has one thread, and it has {threads}")));
        }
        // SAFETY: there is one thread, so the new process finds no lock closed. It does its work and ends without going on here.
        let child = unsafe { libc::fork() };
        if child == 0 {
            let code = work();
            // SAFETY: ends the process at once, so that nothing of the first one is done a second time.
            unsafe { libc::_exit(code) };
        }
        done("a second process", libc::c_long::from(child))?;
        Ok(child)
    }

    /// Waits for the end of `child`, and gives its code.
    fn ended(child: libc::pid_t) -> Result<i32, NoRange> {
        let mut status = 0;
        // SAFETY: the kernel writes one number.
        while unsafe { libc::waitpid(child, &raw mut status, 0) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(NoRange::Forbidden(format!("the second process: {error}")));
            }
        }
        Ok(if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { BROKEN })
    }

    /// The steps of [`enter`] in a process that ends after them.
    pub(super) fn try_it(numbers: Numbers) -> Result<(), NoRange> {
        let (mut hears, mut says) = pipe()?;
        let child = split(|| match enter(numbers) {
            Ok(()) => 0,
            Err(why) => {
                // drop: a reader that hears no sentence still has the code
                let _ = says.write_all(why.to_string().as_bytes());
                1
            }
        })?;
        drop(says);
        let mut why = String::new();
        // drop: a try whose sentence cannot be read did not pass all the same
        let _ = hears.read_to_string(&mut why);
        match ended(child)? {
            0 => Ok(()),
            code => Err(NoRange::Forbidden(if why.is_empty() { format!("the try ended with the code {code}") } else { why })),
        }
    }

    /// Writes the users of the namespace of the process `of`. The kernel takes each list in one write, and only once.
    fn write_lists(of: u32, numbers: Numbers) -> io::Result<()> {
        for (list, own) in [("gid_map", numbers.group), ("uid_map", numbers.user)] {
            let text = numbers.map(own);
            let wrote = std::fs::OpenOptions::new().write(true).open(format!("/proc/{of}/{list}"))?.write(text.as_bytes())?;
            if wrote != text.len() {
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
        }
        Ok(())
    }

    /// Step 2 and step 3 of the head of this file.
    pub(super) fn enter(numbers: Numbers) -> Result<(), NoRange> {
        // SAFETY: a plain question.
        if unsafe { libc::geteuid() } != 0 {
            return Err(NoRange::Forbidden("azrun was not started as root".to_string()));
        }
        // The lists are written from outside of the namespace, where root still has its rights. So the writer starts first and waits for one byte. This
        // process goes on as the runner, because its number is the one that the service manager knows.
        let (mut hears, mut says) = pipe()?;
        let own = std::process::id();
        let writer = split(|| {
            // SAFETY: closes the end of this process. With it open, the wait below would not end when the first process is gone.
            unsafe { libc::close(says.as_raw_fd()) };
            if hears.read_exact(&mut [0u8; 1]).is_err() {
                return NO_WORD;
            }
            write_lists(own, numbers).map_or_else(|error| error.raw_os_error().filter(|code| (1..NO_WORD).contains(code)).unwrap_or(libc::EIO), |()| 0)
        })?;
        // SAFETY: a plain number.
        let made = done("a user namespace", libc::c_long::from(unsafe { libc::unshare(libc::CLONE_NEWUSER) }));
        let told = if made.is_ok() { says.write_all(b"1") } else { Ok(()) };
        drop(says);
        let code = ended(writer)?;
        made?;
        told.map_err(|error| NoRange::Forbidden(format!("the word to the second process: {error}")))?;
        match code {
            0 => become_the_runner(numbers),
            NO_WORD | BROKEN => Err(NoRange::Forbidden(format!("the process that writes the users of the namespace ended with {code}"))),
            error => Err(NoRange::Forbidden(format!("the users of the namespace cannot be written: {}", io::Error::from_raw_os_error(error)))),
        }
    }

    fn prctl(what: &str, option: libc::c_int, argument: libc::c_ulong, second: libc::c_ulong) -> Result<(), NoRange> {
        // SAFETY: plain numbers.
        done(what, unsafe { libc::syscall(libc::SYS_prctl, option, argument, second, 0 as libc::c_ulong, 0 as libc::c_ulong) })
    }

    /// Becomes the user of the runner, with the rights of [`KEPT`] and no others, and proves that root is gone.
    fn become_the_runner(numbers: Numbers) -> Result<(), NoRange> {
        let (user, group) = (numbers.user, numbers.group);
        // The ceiling for this process and for all that it starts goes down to no right at all. What it holds already stays: the ceiling counts when a
        // program starts and when a right is added.
        for right in 0..64u32 {
            // SAFETY: a plain question. The kernel answers 1 for a right that is there, and with an error for a number that it does not know.
            if unsafe { libc::syscall(libc::SYS_prctl, libc::PR_CAPBSET_READ, libc::c_ulong::from(right), 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) } == 1 {
                prctl("the ceiling of the rights", libc::PR_CAPBSET_DROP, libc::c_ulong::from(right), 0)?;
            }
        }
        // The rights would go together with the user otherwise.
        prctl("the rights stay", libc::PR_SET_KEEPCAPS, 1, 0)?;
        crate::sys::become_user(user, group, &[group]).map_err(|error| NoRange::Forbidden(format!("the user of azrun: {error}")))?;
        prctl("no new rights", libc::PR_SET_NO_NEW_PRIVS, 1, 0)?;
        prctl("no rights for what it starts", libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL as libc::c_ulong, 0)?;
        crate::sys::rights(&KEPT).map_err(|error| NoRange::Forbidden(format!("the rights of azrun: {error}")))?;
        // Root is no user of the namespace, so both have to fail. The groups stay out of this: the runner needs its own one ([`crate::users`]).
        // SAFETY: plain numbers.
        if unsafe { libc::syscall(libc::SYS_setresuid, 0, 0, 0) == 0 || libc::syscall(libc::SYS_setresgid, 0, 0, 0) == 0 } {
            return Err(NoRange::Forbidden("root of the machine is still there".to_string()));
        }
        // SAFETY: plain questions.
        let now = unsafe { (libc::getuid(), libc::geteuid(), libc::getgid(), libc::getegid()) };
        if now != (user, user, group, group) {
            return Err(NoRange::Forbidden(format!("azrun is the user {} and not {user}", now.1)));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "range_test.rs"]
mod tests;
