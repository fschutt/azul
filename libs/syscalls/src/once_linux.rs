//! The start of a program that starts no other one ([`crate::once`]): the filter and the `execve` in one step between fork and exec.

use std::{
    ffi::{CString, OsStr},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
    process::Command,
};

use crate::{
    compiled_once,
    linux::{ready_by, Ear, Ready},
    Signals, Who, Word,
};

impl Word {
    /// A new one, from the random numbers of the kernel.
    fn new() -> io::Result<Word> {
        let mut word = [0u32; 3];
        let size = size_of_val(&word);
        loop {
            // SAFETY: the kernel writes at most `size` bytes into `word`, and every number is allowed there.
            let got = unsafe { libc::getrandom(word.as_mut_ptr().cast(), size, 0) };
            if usize::try_from(got) == Ok(size) {
                return Ok(Word(word));
            }
            let why = io::Error::last_os_error();
            if got >= 0 {
                return Err(io::Error::other("the kernel gave fewer random numbers than asked for"));
            }
            if why.kind() != io::ErrorKind::Interrupted {
                return Err(why);
            }
        }
    }
}

/// Texts with a zero byte behind each one, and the list of their addresses with a null at its end.
struct Texts {
    addresses: Vec<*const libc::c_char>,
    _texts: Vec<CString>,
}

// SAFETY: the addresses are those of the texts beside them, which nobody changes. A `CString` that is moved leaves its bytes where they are.
unsafe impl Send for Texts {}
// SAFETY: as above, all of it is only read.
unsafe impl Sync for Texts {}

impl Texts {
    fn of(texts: impl Iterator<Item = Vec<u8>>) -> io::Result<Texts> {
        let texts = texts.map(CString::new).collect::<Result<Vec<_>, _>>()?;
        Ok(Texts { addresses: texts.iter().map(|text| text.as_ptr()).chain([std::ptr::null()]).collect(), _texts: texts })
    }
}

/// The filter for a process that starts one program, made ready before the fork. It cannot be entered without that program: [`ReadyOnce::start_of`].
pub struct ReadyOnce {
    ready: Ready,
    word: Word,
}

/// As [`crate::linux::ready`], for a program that starts no other one.
///
/// # Errors
///
/// As [`crate::linux::install`], and the error of the kernel when it has no random numbers.
pub fn ready_once(who: Who, signals: Signals) -> io::Result<(ReadyOnce, Ear)> {
    let word = Word::new()?;
    let (ready, ear) = ready_by(who, signals, |machine, told| compiled_once(machine, who, told, word))?;
    Ok((ReadyOnce { ready, word }, ear))
}

impl ReadyOnce {
    /// The start of the program that `command` names, for its last step before the exec. Call it when nobody changes `command` any more.
    ///
    /// The program gets the variables that `command` names and none of this process. `Command` puts them in place after the last step only, which this start
    /// never reaches: with the list as it stands at that moment the program would get every secret in the environment of this process.
    ///
    /// `first_word` is the name that the program sees as its own (`CommandExt::arg0`). `Command` does not tell it, so it is named here again.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a program without a `/`: nobody looks through `PATH` for it. The same for a text with a zero byte in it.
    pub fn start_of(self, command: &Command, first_word: Option<&OsStr>) -> io::Result<Begin> {
        let program = command.get_program();
        if !program.as_bytes().contains(&b'/') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} is a name and no path", Path::new(program).display())));
        }
        let words = [first_word.unwrap_or(program)].into_iter().chain(command.get_args());
        let variables = command.get_envs().filter_map(|(name, value)| Some([name.as_bytes(), b"=", value?.as_bytes()].concat()));
        Ok(Begin {
            ready: self.ready,
            word: self.word,
            file: CString::new(program.as_bytes())?,
            words: Texts::of(words.map(|word| word.as_bytes().to_vec()))?,
            variables: Texts::of(variables)?,
        })
    }
}

/// The filter and the program that begins behind it.
pub struct Begin {
    ready: Ready,
    word: Word,
    file: CString,
    words: Texts,
    variables: Texts,
}

impl Begin {
    /// Puts the filter on this thread and becomes the program. It comes back only with the reason why not, and the process has to end then. Runs between fork
    /// and exec, after `PR_SET_NO_NEW_PRIVS`: it takes no memory and only calls the system.
    #[must_use]
    pub fn begin(&self) -> io::Error {
        if let Err(why) = self.ready.enter() {
            return why;
        }
        let [one, two, three] = self.word.0.map(libc::c_ulong::from);
        // SAFETY: `self` holds the text and the two lists, and each list ends with a null. The last three arguments are numbers that only the filter reads.
        unsafe { libc::syscall(libc::SYS_execve, self.file.as_ptr(), self.words.addresses.as_ptr(), self.variables.addresses.as_ptr(), one, two, three) };
        io::Error::last_os_error()
    }
}

#[cfg(test)]
#[path = "once_linux_test.rs"]
mod tests;
