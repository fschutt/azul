//! A ready-made program that goes to another machine of the network and runs there: what is asked of that machine ([`Ask`]), and why it says no
//! ([`No`]).
//!
//! The question travels as the command of a signed job of the mesh, one line: `@azci-exe {json}`. A machine whose azci is older hands the line to
//! bash, which knows no such program, so the job fails there and never passes by accident.
//!
//! For which system and which processor a program is stands in the first bytes of the file ([`Kind::of_file`]). The sender reads them before anything is
//! sent, and the machine that runs it reads them again from the file that came.

use std::{
    fmt,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

use serde_json::{json, Value};

use crate::textfmt::one_line;

/// The first word of the command of such a job.
pub const MARK: &str = "@azci-exe ";
/// The version of the question.
const PROTOCOL: u64 = 1;
const MOST_WORDS: usize = 1024;
const MOST_VARIABLES: usize = 64;
/// The most bytes of one word or one value.
const MOST_WORD_BYTES: usize = 32 << 10;
/// The most characters of a detail in a reason.
const MOST_DETAIL: usize = 300;
/// How long a program runs without `--timeout`, and the longest that one may.
pub const USUAL_SECONDS: u64 = 30 * 60;
pub const MOST_SECONDS: u64 = 5 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Windows,
    MacOs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cpu {
    X86_64,
    Arm64,
}

/// What a program was made for, or what a machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    pub os: Os,
    pub cpu: Cpu,
}

/// What the first bytes of a file say.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum FileSays {
    Program(Kind),
    /// A library of Windows (a DLL): other programs load it, it has no start of its own.
    Library,
    /// A program for a processor or a system that azci has no name for.
    Other,
    /// A script, a text, an archive: no program that a system starts by itself.
    NoProgram,
}

impl Os {
    pub fn name(self) -> &'static str {
        match self {
            Os::Linux => "Linux",
            Os::Windows => "Windows",
            Os::MacOs => "macOS",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Os::Linux => "linux",
            Os::Windows => "windows",
            Os::MacOs => "macos",
        }
    }
}

impl Cpu {
    pub fn name(self) -> &'static str {
        match self {
            Cpu::X86_64 => "x86-64",
            Cpu::Arm64 => "ARM64",
        }
    }

    /// By the word that `uname -m` and Rust have for it.
    pub fn named(word: &str) -> Option<Cpu> {
        match word {
            "x86_64" | "amd64" => Some(Cpu::X86_64),
            "aarch64" | "arm64" => Some(Cpu::Arm64),
            _ => None,
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Cpu::X86_64 => "x86_64",
            Cpu::Arm64 => "aarch64",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} on {}", self.os.name(), self.cpu.name())
    }
}

impl Kind {
    /// The words that Rust has for a system and a processor.
    pub fn named(os: &str, cpu: &str) -> Option<Kind> {
        let os = [Os::Linux, Os::Windows, Os::MacOs].into_iter().find(|there| there.tag() == os)?;
        let cpu = [Cpu::X86_64, Cpu::Arm64].into_iter().find(|there| there.tag() == cpu)?;
        Some(Kind { os, cpu })
    }

    /// What this machine is; `None` for a system that takes no programs.
    pub fn here() -> Option<Kind> {
        Kind::named(std::env::consts::OS, std::env::consts::ARCH)
    }

    fn to_json(self) -> Value {
        json!({"os": self.os.tag(), "cpu": self.cpu.tag()})
    }

    fn from_json(value: &Value) -> Option<Kind> {
        Kind::named(value["os"].as_str()?, value["cpu"].as_str()?)
    }

    /// Reads for what the file was made. An error: the file cannot be read.
    pub fn of_file(path: &Path) -> Result<FileSays, String> {
        let failed = |e: std::io::Error| crate::fsio::io_error(path, &e);
        let mut file = File::open(path).map_err(failed)?;
        let mut head = Vec::new();
        file.by_ref().take(64).read_to_end(&mut head).map_err(failed)?;
        if !head.starts_with(b"MZ") {
            return Ok(of_head(&head));
        }
        // the header of a Windows program stands where the four bytes at 0x3c say
        let Some(at) = number(&head, 0x3c, 4) else { return Ok(FileSays::NoProgram) };
        file.seek(SeekFrom::Start(at)).map_err(failed)?;
        let mut pe = Vec::new();
        file.take(24).read_to_end(&mut pe).map_err(failed)?;
        Ok(of_pe(&pe))
    }
}

/// `count` bytes at `at` as a number, the smallest first.
fn number(bytes: &[u8], at: usize, count: usize) -> Option<u64> {
    Some(bytes.get(at..at + count)?.iter().rev().fold(0, |sum, byte| sum << 8 | u64::from(*byte)))
}

fn of_pe(pe: &[u8]) -> FileSays {
    if !pe.starts_with(b"PE\0\0") {
        return FileSays::NoProgram;
    }
    // IMAGE_FILE_DLL
    if number(pe, 22, 2).is_none_or(|flags| flags & 0x2000 != 0) {
        return FileSays::Library;
    }
    match number(pe, 4, 2) {
        Some(0x8664) => FileSays::Program(Kind { os: Os::Windows, cpu: Cpu::X86_64 }),
        Some(0xAA64) => FileSays::Program(Kind { os: Os::Windows, cpu: Cpu::Arm64 }),
        _ => FileSays::Other,
    }
}

fn of_head(head: &[u8]) -> FileSays {
    if head.starts_with(b"\x7fELF") {
        // 64 bit, the smallest byte first, for Linux or for no system by name; then the kind (2 and 3 start) and the processor
        let plain = head.get(4..6) == Some(&[2, 1]) && matches!(head.get(7), Some(0 | 3)) && matches!(number(head, 16, 2), Some(2 | 3));
        return match number(head, 18, 2) {
            Some(0x3E) if plain => FileSays::Program(Kind { os: Os::Linux, cpu: Cpu::X86_64 }),
            Some(0xB7) if plain => FileSays::Program(Kind { os: Os::Linux, cpu: Cpu::Arm64 }),
            _ => FileSays::Other,
        };
    }
    if head.starts_with(&[0xCF, 0xFA, 0xED, 0xFE]) {
        // MH_EXECUTE
        return match (number(head, 4, 4), number(head, 12, 4)) {
            (Some(0x0100_0007), Some(2)) => FileSays::Program(Kind { os: Os::MacOs, cpu: Cpu::X86_64 }),
            (Some(0x0100_000C), Some(2)) => FileSays::Program(Kind { os: Os::MacOs, cpu: Cpu::Arm64 }),
            _ => FileSays::Other,
        };
    }
    FileSays::NoProgram
}

/// Why a machine does not run a program that another machine sent.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum No {
    /// The list of the machine is empty: it takes programs only after `azci native allow programs NAME` was typed there.
    Off,
    /// The person at the machine allowed other machines, and the sender is none of them.
    Sender,
    /// The program is for another system or another processor.
    Wrong { program: Kind, machine: Kind },
    /// The machine takes ready-made programs only, for example no shell command (Windows).
    OnlyPrograms,
    /// Secrets came with the program: they never go along.
    Secrets,
    /// A wall that would hold a program is missing on the machine, for example Landlock on an old Linux: which one.
    NoWalls(String),
    /// The list of the machine is not taken: who else could write in it, or that it cannot be read.
    List(String),
    /// The question cannot be read, or asks for something that no program gets.
    Question(String),
    /// A reason that this azci does not know.
    Unknown,
}

impl No {
    pub fn to_json(&self) -> Value {
        match self {
            No::Off => json!({"why": "off"}),
            No::Sender => json!({"why": "sender"}),
            No::Wrong { program, machine } => json!({"why": "wrong", "program": program.to_json(), "machine": machine.to_json()}),
            No::OnlyPrograms => json!({"why": "only-programs"}),
            No::Secrets => json!({"why": "secrets"}),
            No::NoWalls(what) => json!({"why": "no-walls", "detail": what}),
            No::List(what) => json!({"why": "list", "detail": what}),
            No::Question(what) => json!({"why": "question", "detail": what}),
            No::Unknown => json!({"why": "unknown"}),
        }
    }

    pub fn from_json(value: &Value) -> No {
        let detail = || one_line(value["detail"].as_str().unwrap_or(""), MOST_DETAIL);
        match value["why"].as_str() {
            Some("off") => No::Off,
            Some("sender") => No::Sender,
            Some("wrong") => match (Kind::from_json(&value["program"]), Kind::from_json(&value["machine"])) {
                (Some(program), Some(machine)) => No::Wrong { program, machine },
                _ => No::Unknown,
            },
            Some("only-programs") => No::OnlyPrograms,
            Some("secrets") => No::Secrets,
            Some("no-walls") => No::NoWalls(detail()),
            Some("list") => No::List(detail()),
            Some("question") => No::Question(detail()),
            Some(_) | None => No::Unknown,
        }
    }
}

impl fmt::Display for No {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            No::Off => write!(f, "it runs no programs of other machines (there: azci native allow programs NAME)"),
            No::Sender => write!(f, "this machine is not on its list for programs (there: azci native allow programs NAME)"),
            No::Wrong { program, machine } => write!(f, "the program is for {program}, and the machine is {machine}"),
            No::OnlyPrograms => write!(f, "it takes ready-made programs only (azci run-program --node NAME -- PROGRAM)"),
            No::Secrets => write!(f, "secrets came with the program, and a program of another machine gets none"),
            No::NoWalls(what) => write!(f, "it cannot hold a program of another machine: {what}"),
            No::List(what) => write!(f, "its list for programs is not taken: {what}"),
            No::Question(what) => write!(f, "{what}"),
            No::Unknown => write!(f, "it does not say why in a way that this azci knows (azci update)"),
        }
    }
}

/// Something of the machine that a program gets only when the sender names it. All others stay without it, and the log of the job says who has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ability {
    /// What PowerShell and other .NET programs of Windows need: COM in their own process, and event records of their own. Without it they wait forever.
    DotNet,
}

impl Ability {
    /// The word on the command line and in the question.
    pub fn word(self) -> &'static str {
        match self {
            Ability::DotNet => "dotnet",
        }
    }

    pub fn of(word: &str) -> Option<Ability> {
        [Ability::DotNet].into_iter().find(|there| there.word() == word)
    }

    /// Whether it opens services that run as the person at the screen, so that a program has it only while no person is signed in.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn only_without_a_person(self) -> bool {
        match self {
            Ability::DotNet => true,
        }
    }

    /// The line in the log of the job.
    pub fn said(self) -> &'static str {
        match self {
            Ability::DotNet => "the program may use COM of Windows and write event records (--ability dotnet)",
        }
    }
}

/// What is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub kind: Kind,
    /// The program, a path below the files of the job.
    pub program: String,
    pub words: Vec<String>,
    pub variables: Vec<(String, String)>,
    /// What it gets beside the usual, each once.
    pub abilities: Vec<Ability>,
    /// How long it may run.
    pub seconds: u64,
}

/// Whether the command of a job is such a question.
pub fn is_ask(command: &str) -> bool {
    command.starts_with(MARK)
}

/// Names of variables that steer the programs of a machine or its azci. A name that ends in `*` stands for all that begin so.
static STEERING: [&str; 26] = [
    "PATH", "PATHEXT", "HOME", "HOMEDRIVE", "HOMEPATH", "USERPROFILE", "TMPDIR", "TMP", "TEMP", "SHELL", "COMSPEC", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "APPDATA", "LOCALAPPDATA",
    "PROGRAMDATA", "PSMODULEPATH", "IFS", "BASH_ENV", "ENV", "GCONV_PATH", "GLIBC_TUNABLES", "LD_*", "DYLD_*", "AZCI_*",
];
/// Words in the name of a variable that holds a secret.
static SECRET: [&str; 8] = ["SECRET", "TOKEN", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "APIKEY", "_KEY"];

/// Whether a program may get a variable of this name.
fn check_variable(name: &str, value: &str) -> Result<(), String> {
    let upper = name.to_ascii_uppercase();
    let letters = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !name.is_empty() && !name.as_bytes()[0].is_ascii_digit() && name.len() <= 200;
    if !letters {
        return Err(format!("{:?} is no name of a variable", one_line(name, 60)));
    }
    if STEERING.iter().any(|rule| rule.strip_suffix('*').map_or(upper == *rule, |start| upper.starts_with(start))) {
        return Err(format!("the variable {name} steers the machine itself and is not taken"));
    }
    if SECRET.iter().any(|word| upper.contains(word)) || upper == "KEY" {
        return Err(format!("the variable {name} has the name of a secret, and a program of another machine gets none"));
    }
    if value.len() > MOST_WORD_BYTES || value.contains('\0') {
        return Err(format!("the value of {name} is too long or holds a zero byte"));
    }
    Ok(())
}

/// A path below a folder that means the same on every system: `/` between its parts, and none of the names and signs that Windows reads in another way.
pub fn is_plain_path(path: &str) -> bool {
    let odd = |c: char| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
    let good = |part: &str| !part.is_empty() && part != "." && part != ".." && !part.ends_with(['.', ' ']) && !is_device(part);
    path.len() <= 1024 && !path.contains(odd) && path.split('/').all(good)
}

/// `NUL`, `com1.txt`: names that Windows opens as a device, whatever folder they stand in.
fn is_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |start: &str| stem.strip_prefix(start).is_some_and(|rest| rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_digit()));
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT")
}

impl Ask {
    pub fn to_command(&self) -> String {
        let variables: Vec<Value> = self.variables.iter().map(|(name, value)| json!([name, value])).collect();
        let abilities: Vec<&str> = self.abilities.iter().map(|ability| ability.word()).collect();
        let value = json!({"v": PROTOCOL, "kind": self.kind.to_json(), "program": self.program, "words": self.words, "variables": variables, "abilities": abilities, "seconds": self.seconds});
        format!("{MARK}{value}")
    }

    /// Reads a question of another machine. Every part has to be there and to be well formed.
    pub fn parse(command: &str) -> Result<Ask, String> {
        let text = command.strip_prefix(MARK).ok_or("this is no question for a program")?;
        let value: Value = serde_json::from_str(text).map_err(|e| format!("the question for a program is no JSON: {e}"))?;
        if value["v"].as_u64() != Some(PROTOCOL) {
            return Err("the question for a program is of a version that this azci does not read (azci update)".to_string());
        }
        let list = |key: &str| value[key].as_array().ok_or_else(|| format!("the question for a program has no {key}"));
        let words = list("words")?.iter().map(|word| word.as_str().map(str::to_string).ok_or("a word of the program is no text")).collect::<Result<_, _>>()?;
        let pair = |pair: &Value| Some((pair.get(0)?.as_str()?.to_string(), pair.get(1)?.as_str()?.to_string()));
        let variables = list("variables")?.iter().map(|one| pair(one).ok_or("a variable of the program is no pair")).collect::<Result<_, _>>()?;
        let ability = |one: &Value| one.as_str().and_then(Ability::of).ok_or("the program asks for an ability that this azci does not know (azci update)");
        let abilities = list("abilities")?.iter().map(ability).collect::<Result<_, _>>()?;
        let ask = Ask {
            kind: Kind::from_json(&value["kind"]).ok_or("the question does not say for which system and processor the program is")?,
            program: value["program"].as_str().ok_or("the question names no program")?.to_string(),
            words,
            variables,
            abilities,
            seconds: value["seconds"].as_u64().ok_or("the question does not say how long the program may run")?,
        };
        ask.check()?;
        Ok(ask)
    }

    /// The rules of both sides.
    pub fn check(&self) -> Result<(), String> {
        if !is_plain_path(&self.program) {
            return Err(format!("{:?} is no path below the files of the job", one_line(&self.program, 200)));
        }
        if self.words.len() > MOST_WORDS || self.variables.len() > MOST_VARIABLES {
            return Err(format!("a program gets at most {MOST_WORDS} words and {MOST_VARIABLES} variables"));
        }
        if self.words.iter().any(|word| word.len() > MOST_WORD_BYTES || word.contains('\0')) {
            return Err("a word of the program is too long or holds a zero byte".to_string());
        }
        self.variables.iter().try_for_each(|(name, value)| check_variable(name, value))?;
        if self.abilities.iter().enumerate().any(|(at, one)| self.abilities[..at].contains(one)) {
            return Err("an ability is named twice".to_string());
        }
        for ability in &self.abilities {
            match ability {
                Ability::DotNet if self.kind.os != Os::Windows => return Err(format!("the ability {} is for Windows programs", ability.word())),
                Ability::DotNet => {}
            }
        }
        if !(1..=MOST_SECONDS).contains(&self.seconds) {
            return Err(format!("a program runs for 1 to {MOST_SECONDS} seconds"));
        }
        Ok(())
    }
}

/// Whether a Windows machine is the one that a job names with `runs-on`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Fits {
    Yes,
    /// It is another Windows Server: the job does not run here by itself.
    Other { is: String },
    /// The machine did not tell its version, or the label names none that azci knows.
    NotKnown,
}

/// The label of a Windows Server, by its build.
fn windows_label(build: u32) -> Option<&'static str> {
    match build {
        17763 => Some("windows-2019"),
        20348 => Some("windows-2022"),
        26100 => Some("windows-2025"),
        _ => None,
    }
}

/// Compares the label of a job (`windows-2022`) with the build that a machine told. `windows-latest` is what GitHub means by it at the end of 2026.
pub fn fits_windows(label: &str, build: Option<u32>) -> Fits {
    let asked = if label.eq_ignore_ascii_case("windows-latest") { "windows-2025" } else { label };
    if !["windows-2019", "windows-2022", "windows-2025"].iter().any(|known| known.eq_ignore_ascii_case(asked)) {
        return Fits::NotKnown;
    }
    match build.map(|build| (build, windows_label(build))) {
        None => Fits::NotKnown,
        Some((_, Some(is))) if is.eq_ignore_ascii_case(asked) => Fits::Yes,
        Some((build, is)) => Fits::Other { is: is.map_or_else(|| format!("Windows build {build}"), str::to_string) },
    }
}

#[cfg(test)]
#[path = "exe_ask_test.rs"]
mod tests;
