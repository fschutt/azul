//! A child process for tests. It does what its words say, one after the other, and ends with 0:
//!
//! ```text
//! child out here wait 30000             says `here`, waits half a minute
//! child err boom code 3                 says `boom` on its error output, ends with 3
//! child leave 30000 out {child} reap    starts itself once more, says the number of that child, waits for its end
//! ```
//!
//! `child stand-in FILE WORDS` makes a copy that has its words at its end: a stand-in for a program that gets words of its own, such as `git`. What it is
//! given does not change what it does, and can be written down with `args`.
//!
//! A text can hold `{pid}`, `{group}`, `{child}`, `{folder}`, `{args}` and `{env:NAME}`. They become its number, its group, the number of the child that it
//! started last, its folder, its arguments and a variable.

use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    time::{Duration, Instant},
};

/// The last bytes of a stand-in. Before them: the length of its words, and the words with a zero byte between two of them.
const MARK: &[u8; 16] = b"\0az-child-words\0";

#[cfg(unix)]
mod system {
    use std::os::raw::c_int;

    extern "C" {
        fn getpgrp() -> c_int;
        fn raise(signal: c_int) -> c_int;
        fn signal(signal: c_int, what: usize) -> usize;
        // `mode_t` has 16 bits on macOS and 32 on Linux: both are passed and returned in a register of 32
        fn umask(mask: u32) -> u32;
    }

    pub fn group() -> i64 {
        // SAFETY: it only answers with a number.
        i64::from(unsafe { getpgrp() })
    }

    /// Sends a signal to this process.
    pub fn send(number: i32) {
        // SAFETY: a number goes in and one comes out.
        unsafe { raise(number) };
    }

    /// SIGTERM is ignored from here on.
    pub fn be_deaf() {
        const SIGTERM: c_int = 15;
        const SIG_IGN: usize = 1;
        // SAFETY: SIG_IGN is a number that the system knows, and no function of ours is called.
        unsafe { signal(SIGTERM, SIG_IGN) };
    }

    pub fn mask() -> u32 {
        // SAFETY: the call sets the mask and answers with the one before; the second puts it back. The program has one thread.
        unsafe {
            let mask = umask(0);
            umask(mask);
            mask & 0o7777
        }
    }
}

#[cfg(not(unix))]
mod system {
    fn none() -> ! {
        panic!("only a Unix has this")
    }
    pub fn group() -> i64 {
        none()
    }
    pub fn send(_: i32) {
        none()
    }
    pub fn be_deaf() {
        none()
    }
    pub fn mask() -> u32 {
        none()
    }
}

/// The words at the end of this file, when it stands for another program.
fn words_of_a_stand_in(file: &Path) -> io::Result<Option<Vec<OsString>>> {
    let mut file = fs::File::open(file)?;
    let end = (MARK.len() + 8) as u64;
    if file.metadata()?.len() < end {
        return Ok(None);
    }
    file.seek(SeekFrom::End(-(end as i64)))?;
    let (mut length, mut mark) = ([0u8; 8], [0u8; 16]);
    file.read_exact(&mut length)?;
    file.read_exact(&mut mark)?;
    if &mark != MARK {
        return Ok(None);
    }
    let length = u64::from_le_bytes(length);
    file.seek(SeekFrom::End(-((end + length) as i64)))?;
    let mut text = vec![0; usize::try_from(length).map_err(io::Error::other)?];
    file.read_exact(&mut text)?;
    let text = String::from_utf8(text).map_err(io::Error::other)?;
    Ok(Some(if text.is_empty() { Vec::new() } else { text.split('\0').map(OsString::from).collect() }))
}

/// Copies this program and puts `words` at the end. This process alone has the new file open for writing. A test that wrote it itself could start another
/// child in the same moment, which would hold it open too, and Linux starts no file that somebody has open for writing.
fn make_a_stand_in(file: &Path, words: Vec<OsString>) -> io::Result<()> {
    let words: Vec<String> = words.into_iter().map(|word| word.into_string().expect("a text")).collect();
    assert!(!words.iter().any(|word| word.contains('\0')), "a word with a zero byte");
    let text = words.join("\0");
    place(&env::current_exe()?, file)?;
    let mut end = text.clone().into_bytes();
    end.extend((text.len() as u64).to_le_bytes());
    end.extend(MARK);
    fs::OpenOptions::new().append(true).open(file)?.write_all(&end)
}

/// Copies a program. Everybody may start the copy, whatever the umask of the test is.
fn place(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    #[cfg(unix)]
    fs::set_permissions(to, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(())
}

struct Doing {
    /// The words of the test that are left.
    words: std::vec::IntoIter<OsString>,
    /// What this program was given, when it stands for another one.
    args: Vec<OsString>,
    children: Vec<Child>,
}

impl Doing {
    fn word(&mut self) -> OsString {
        self.words.next().expect("a word is missing at the end")
    }

    fn text(&mut self) -> String {
        self.word().into_string().expect("a text")
    }

    fn path(&mut self) -> PathBuf {
        PathBuf::from(self.word())
    }

    fn number(&mut self) -> u64 {
        let text = self.text();
        text.parse().unwrap_or_else(|_| panic!("{text}: no number"))
    }

    fn time(&mut self) -> Duration {
        Duration::from_millis(self.number())
    }

    /// The next word with its places filled.
    fn filled(&mut self) -> String {
        let text = self.text();
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some((before, behind)) = rest.split_once('{') {
            out += before;
            let known = behind.split_once('}').and_then(|(name, behind)| Some((self.value(name)?, behind)));
            match known {
                Some((value, behind)) => {
                    out += &value;
                    rest = behind;
                }
                None => {
                    out.push('{');
                    rest = behind;
                }
            }
        }
        out + rest
    }

    fn value(&self, name: &str) -> Option<String> {
        Some(match name {
            "pid" => std::process::id().to_string(),
            "group" => system::group().to_string(),
            "child" => self.children.last().expect("no child was started").id().to_string(),
            "folder" => env::current_dir().expect("a folder").display().to_string(),
            "args" => self.args.iter().map(|word| word.to_string_lossy()).collect::<Vec<_>>().join(" "),
            _ => env::var(name.strip_prefix("env:")?).unwrap_or_default(),
        })
    }

    /// Does everything. The answer is the exit code.
    fn all(&mut self) -> io::Result<u8> {
        while let Some(word) = self.words.next() {
            match word.to_str().unwrap_or_default() {
                // out TEXT, err TEXT: a line on an output
                "out" => {
                    let text = self.filled();
                    writeln!(io::stdout(), "{text}")?;
                }
                "err" => {
                    let text = self.filled();
                    writeln!(io::stderr(), "{text}")?;
                }
                // fill NUMBER, fill-err NUMBER: so many letters `x`, without a line end
                "fill" => fill(&mut io::stdout().lock(), self.number())?,
                "fill-err" => fill(&mut io::stderr().lock(), self.number())?,
                // copy: its input to its output. swallow: reads its input to the end. keep FILE: its input into a file
                "copy" => pour(&mut io::stdin().lock(), &mut io::stdout().lock())?,
                "swallow" => pour(&mut io::stdin().lock(), &mut io::sink())?,
                "keep" => pour(&mut io::stdin().lock(), &mut fs::File::create(self.path())?)?,
                // cat FILE, cat-err FILE: a file to an output
                "cat" => pour(&mut fs::File::open(self.path())?, &mut io::stdout().lock())?,
                "cat-err" => pour(&mut fs::File::open(self.path())?, &mut io::stderr().lock())?,
                // write FILE TEXT, append FILE TEXT: a line in a file. The file of `write` is there with its whole text or not at all
                "write" => {
                    let (file, text) = (self.path(), self.filled());
                    let mut half = file.clone().into_os_string();
                    half.push(format!(".half-{}", std::process::id()));
                    fs::write(&half, text + "\n")?;
                    fs::rename(half, file)?;
                }
                "append" => {
                    let (file, text) = (self.path(), self.filled());
                    fs::OpenOptions::new().create(true).append(true).open(file)?.write_all((text + "\n").as_bytes())?;
                }
                // args FILE: what it was given, a line for each word
                "args" => {
                    let file = self.path();
                    fs::write(file, self.args.iter().map(|word| format!("{}\n", word.to_string_lossy())).collect::<String>())?;
                }
                // look PATH FILE: `there` or `not there` in the file, for example for `/dev/fd/9`
                "look" => {
                    let (path, file) = (self.path(), self.path());
                    fs::write(file, if path.exists() { "there\n" } else { "not there\n" })?;
                }
                // wait NUMBER: so many thousandths of a second. until FILE: until the file is there, at most two minutes
                "wait" => std::thread::sleep(self.time()),
                "until" => {
                    let (file, began) = (self.path(), Instant::now());
                    while !file.exists() {
                        if began.elapsed() > Duration::from_secs(120) {
                            return Err(io::Error::other(format!("{} did not come", file.display())));
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                // leave NUMBER: starts itself again to wait so long, with the same outputs. reap: waits until all of them have ended
                "leave" => {
                    let time = self.text();
                    self.children.push(Command::new(env::current_exe()?).args(["--words", "wait", &time]).stdin(Stdio::null()).spawn()?);
                }
                "reap" => {
                    for child in &mut self.children {
                        child.wait()?;
                    }
                }
                // hold NUMBER: takes so many megabytes of memory and keeps them until it ends
                "hold" => std::mem::forget(std::hint::black_box(vec![1u8; usize::try_from(self.number() << 20).map_err(io::Error::other)?])),
                // same ONE OTHER: ends with 1 when the two words are not the same bytes
                "same" => {
                    if self.word() != self.word() {
                        return Ok(1);
                    }
                }
                // asked WORD: ends with 0 when its first argument is another one
                "asked" => {
                    let word = self.word();
                    if self.args.first() != Some(&word) {
                        return Ok(0);
                    }
                }
                // time TEXT: does what the program `time` does with `-o FILE COMMAND...` among its arguments. The text goes into the file
                "time" => {
                    let text = self.filled();
                    let mut behind = self.args.iter().skip_while(|word| *word != "-o").skip(1);
                    let (file, program) = (behind.next().expect("a file behind -o"), behind.next().expect("a program"));
                    let ended = Command::new(program).args(behind).status()?;
                    fs::write(file, text + "\n")?;
                    return Ok(ended.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1));
                }
                // umask: says it, with four digits
                "umask" => writeln!(io::stdout(), "{:04o}", system::mask())?,
                // deaf: ignores the signal to end. signal NUMBER: sends one to itself
                "deaf" => system::be_deaf(),
                "signal" => system::send(i32::try_from(self.number()).map_err(io::Error::other)?),
                // code NUMBER: ends with it
                "code" => return u8::try_from(self.number()).map_err(io::Error::other),
                // place PROGRAM FILE: a copy of a program. stand-in FILE WORDS: see `make_a_stand_in`
                "place" => {
                    let (from, to) = (self.path(), self.path());
                    place(&from, &to)?;
                }
                "stand-in" => {
                    let file = self.path();
                    make_a_stand_in(&file, self.words.by_ref().collect())?;
                }
                // note WORD: it stands in the file of a stand-in and changes only its bytes. --: the end of the words
                "note" => drop(self.word()),
                "--" => return Ok(0),
                other => panic!("{other:?}: programs/child.rs does not know this word"),
            }
        }
        Ok(0)
    }
}

/// Everything that can be read goes to `to`.
fn pour(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    io::copy(from, to)?;
    to.flush()
}

fn fill(to: &mut impl Write, mut left: u64) -> io::Result<()> {
    let piece = [b'x'; 1 << 16];
    while left > 0 {
        let now = left.min(piece.len() as u64);
        to.write_all(&piece[..now as usize])?;
        left -= now;
    }
    to.flush()
}

fn main() -> ExitCode {
    let given: Vec<OsString> = env::args_os().skip(1).collect();
    // a stand-in that starts itself again says so, its own words count for the first one only
    let own = given.first().is_some_and(|word| word == "--words");
    let stands_in = if own { None } else { env::current_exe().and_then(|file| words_of_a_stand_in(&file)).expect("the file of this program") };
    let (words, args) = match stands_in {
        Some(words) => (words, given),
        None => (given.into_iter().skip(usize::from(own)).collect(), Vec::new()),
    };
    let mut doing = Doing { words: words.into_iter(), args, children: Vec::new() };
    match doing.all() {
        Ok(code) => ExitCode::from(code),
        // whoever read our output has gone
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
