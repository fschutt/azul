//! Which processor a program is built for, and that azci starts none that is built for another one than the machine has.
//!
//! A Linux with `binfmt_misc` and qemu, and a Mac with Rosetta, run such a program without a word, many times slower, and with a result that says
//! nothing about the processor that was meant. So azci looks at the header of the program (ELF, Mach-O, PE) and compares it with the machine, whatever the
//! system would do with the program. Emulation is a choice that somebody wrote down ([`Emulation`]); then the program runs, and its result says "emulated".
//!
//! What is looked at, and how:
//!
//! - The programs that azci starts itself (`@linux`, `@macos`, the engine): their header, before the start. A script counts as the program of its first line.
//! - The programs that a step names by a path in its checkout (`./tool`), when the file is there before the step begins: their header, before the step.
//! - Every other program of a native job, also one that the step compiles or fetches and then starts: the box of the job has a list of such handlers of its
//!   own, and the list is empty (`own_jail_linux.rs`), so the kernel itself refuses the program. That needs Linux 6.7. An older one with a handler that
//!   would step in makes no box ([`closes_by_itself`]).
//! - A step in WASM starts no program of the machine.
//!
//! What azci cannot see: what a program does that emulates by itself (qemu started by a script that hides its name), what a runner of GitHub does with the
//! programs of `azci job --native` that a step finds on its PATH, and what a guest of `@linux qemu-system-...` runs inside.
//!
//! An azci that is built for another processor than the machine has would judge by the wrong one: [`itself`].

use std::{
    collections::BTreeSet,
    fmt, fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

use crate::{
    job::Store,
    plan::{arch_name, this_arch, this_os},
    shell,
    workflow::{Arch, Os},
};

/// The processors that a header can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cpu {
    X64,
    X86,
    Arm64,
    Arm32,
    /// One that azci does not run on, by its number in the header.
    Other(u32),
}

impl Cpu {
    fn of(arch: Arch) -> Option<Cpu> {
        match arch {
            Arch::X64 => Some(Cpu::X64),
            Arch::Arm64 => Some(Cpu::Arm64),
            Arch::Unknown => None,
        }
    }

    /// The machine of the network that has it; `None` for a processor that no member has.
    pub fn arch(self) -> Option<Arch> {
        match self {
            Cpu::X64 | Cpu::X86 => Some(Arch::X64),
            Cpu::Arm64 | Cpu::Arm32 => Some(Arch::Arm64),
            Cpu::Other(_) => None,
        }
    }

    /// Whether a machine with the processor `here` runs its programs without an emulator. The small one of the same family: the kernel decides, and it
    /// refuses the program when the processor has no such mode.
    fn runs_on(self, here: Cpu, system: Os) -> bool {
        self == here || (system != Os::Mac && matches!((self, here), (Cpu::X86, Cpu::X64) | (Cpu::Arm32, Cpu::Arm64)))
    }
}

impl fmt::Display for Cpu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cpu::X64 => f.write_str(arch_name(Arch::X64)),
            Cpu::X86 => f.write_str("x86 (32 bit)"),
            Cpu::Arm64 => f.write_str(arch_name(Arch::Arm64)),
            Cpu::Arm32 => f.write_str("arm (32 bit)"),
            Cpu::Other(number) => write!(f, "another processor (number {number})"),
        }
    }
}

/// What the first bytes of a file say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Header {
    /// A program for one of these processors: a Mac has files for several.
    Program(Vec<Cpu>),
    /// A script, and the program that reads it.
    Script(PathBuf),
    /// Something else, or a header that is cut.
    Nothing,
}

/// The bytes at the beginning of a file that are read.
const MOST_HEAD: u64 = 4096;
/// The most processors that one file of a Mac is read for.
const MOST_PARTS: usize = 16;
/// The most scripts that lead from one to the next, as in Linux.
const MOST_SCRIPTS: usize = 4;

fn number<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn of_mac(kind: u32) -> Cpu {
    match kind {
        0x0100_0007 => Cpu::X64,
        7 => Cpu::X86,
        0x0100_000c => Cpu::Arm64,
        12 => Cpu::Arm32,
        other => Cpu::Other(other),
    }
}

impl Header {
    /// Reads the beginning of a file.
    pub fn of(bytes: &[u8]) -> Header {
        Header::elf(bytes).or_else(|| Header::mac(bytes)).or_else(|| Header::windows(bytes)).map(Header::Program).or_else(|| Header::script(bytes)).unwrap_or(Header::Nothing)
    }

    fn elf(bytes: &[u8]) -> Option<Vec<Cpu>> {
        bytes.strip_prefix(b"\x7fELF")?;
        let kind = number::<2>(bytes, 18)?;
        let kind = if bytes.get(5) == Some(&2) { u16::from_be_bytes(kind) } else { u16::from_le_bytes(kind) };
        Some(vec![match kind {
            62 => Cpu::X64,
            3 => Cpu::X86,
            183 => Cpu::Arm64,
            40 => Cpu::Arm32,
            other => Cpu::Other(u32::from(other)),
        }])
    }

    fn mac(bytes: &[u8]) -> Option<Vec<Cpu>> {
        match number::<4>(bytes, 0)? {
            [0xcf | 0xce, 0xfa, 0xed, 0xfe] => Some(vec![of_mac(u32::from_le_bytes(number(bytes, 4)?))]),
            // several in one file: the number of them, then rows of 20 or 32 bytes. A class of Java begins with the same four bytes and its version
            // comes next, which is 45 or more
            [0xca, 0xfe, 0xba, last @ (0xbe | 0xbf)] => {
                let count = u32::from_be_bytes(number(bytes, 4)?) as usize;
                let row = if last == 0xbe { 20 } else { 32 };
                (1..=MOST_PARTS).contains(&count).then(|| (0..count).filter_map(|at| number(bytes, 8 + at * row).map(|kind| of_mac(u32::from_be_bytes(kind)))).collect())
            }
            _ => None,
        }
    }

    fn windows(bytes: &[u8]) -> Option<Vec<Cpu>> {
        bytes.strip_prefix(b"MZ")?;
        let at = u32::from_le_bytes(number(bytes, 0x3c)?) as usize;
        if number::<4>(bytes, at)? != *b"PE\0\0" {
            return None;
        }
        Some(vec![match u16::from_le_bytes(number(bytes, at.checked_add(4)?)?) {
            0x8664 => Cpu::X64,
            0x014c => Cpu::X86,
            0xaa64 => Cpu::Arm64,
            0x01c0 | 0x01c4 => Cpu::Arm32,
            other => Cpu::Other(u32::from(other)),
        }])
    }

    fn script(bytes: &[u8]) -> Option<Header> {
        let line = bytes.strip_prefix(b"#!")?.split(|byte| *byte == b'\n').next()?;
        let program = std::str::from_utf8(line).ok()?.split_whitespace().next()?;
        program.starts_with('/').then(|| Header::Script(PathBuf::from(program)))
    }
}

/// The beginning of a file. The file is opened once and what it is comes from the handle, so what was looked at is what is read. The open does not
/// wait for a pipe or a device, and the look at the handle then leaves it out.
fn head(path: &Path) -> Option<Vec<u8>> {
    let mut how = fs::OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, libc::O_NONBLOCK | libc::O_NOCTTY);
    let file = how.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MOST_HEAD).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

// ---------------------------------------------------------------------------------------------------------------
// the handlers of Linux

/// Where Linux shows its handlers for programs that it does not run itself.
pub const HANDLERS: &str = "/proc/sys/fs/binfmt_misc";
const MOST_HANDLERS: usize = 500;

/// One handler: the programs whose beginning fits go to its interpreter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handler {
    pub name: String,
    pub interpreter: String,
    offset: usize,
    magic: Vec<u8>,
    mask: Vec<u8>,
}

fn bytes_of(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if digits.len() % 2 != 0 || digits.len() > 512 {
        return None;
    }
    digits.chunks(2).map(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()).collect()
}

impl Handler {
    /// The text of one of its files; `None` for one that is switched off, goes by the end of a name, or is none.
    fn parse(name: &str, text: &str) -> Option<Handler> {
        let mut lines = text.lines();
        if lines.next()?.trim() != "enabled" {
            return None;
        }
        let mut out = Handler { name: name.to_string(), interpreter: String::new(), offset: 0, magic: Vec::new(), mask: Vec::new() };
        for (key, value) in lines.filter_map(|line| line.split_once(' ')) {
            match key {
                "interpreter" => out.interpreter = value.trim().to_string(),
                "offset" => out.offset = value.trim().parse().ok()?,
                "magic" => out.magic = bytes_of(value.trim())?,
                "mask" => out.mask = bytes_of(value.trim())?,
                _ => {}
            }
        }
        (!out.magic.is_empty()).then_some(out)
    }

    /// Whether a file that begins with `head` goes to it.
    fn takes(&self, head: &[u8]) -> bool {
        let mask = |at: usize| self.mask.get(at).copied().unwrap_or(0xff);
        self.magic.iter().enumerate().all(|(at, wanted)| self.offset.checked_add(at).and_then(|place| head.get(place)).is_some_and(|byte| byte & mask(at) == wanted & mask(at)))
    }

    /// Whether it is there for programs of Linux: its magic is the beginning of an ELF file.
    pub fn is_for_programs(&self) -> bool {
        self.offset == 0 && self.magic.starts_with(b"\x7fELF")
    }
}

/// The handlers of a folder that are switched on; none when the system has no such folder.
pub fn handlers(folder: &Path) -> Vec<Handler> {
    // the two files of the kernel itself have no such text, and `register` cannot be read
    let files = fs::read_dir(folder).into_iter().flatten().flatten().take(MOST_HANDLERS).filter(|entry| entry.file_name() != "register");
    let mut all: Vec<Handler> = files.filter_map(|entry| Handler::parse(&entry.file_name().to_string_lossy(), &crate::fsio::read_text_capped(&entry.path(), 16 << 10).ok()?)).collect();
    all.sort_by(|one, other| one.name.cmp(&other.name));
    all
}

/// The names of the handlers of this machine that run programs of other processors by an emulator, for the list of the machines. Those of Python, LLVM or
/// Java are for files that no processor runs, and are none of them.
pub fn emulators() -> Vec<String> {
    named_well(handlers(Path::new(HANDLERS)).into_iter().filter(Handler::is_for_programs).map(|handler| handler.name))
}

/// At most 16 names that can stand in a command line. They come from another machine, and end up in one that a person runs as root.
pub fn named_well(names: impl Iterator<Item = String>) -> Vec<String> {
    let is_plain = |name: &String| !name.is_empty() && name.len() <= 64 && !name.starts_with(['-', '.']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    names.filter(is_plain).take(16).collect()
}

/// What a machine with such handlers is told, with the line that takes them away; `None` for one without.
pub fn emulates_line(names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let off: Vec<String> = names.iter().map(|name| format!("echo -1 > {HANDLERS}/{name}")).collect();
    Some(format!("programs of other processors run emulated there, many times slower ({}). To remove it: sudo sh -c 'apt-get remove -y qemu-user-static; apt-get remove -y qemu-user-binfmt; {}'", names.join(", "), off.join("; ")))
}

/// Whether a box without a list of its own can still be sure that nothing in it is emulated: this machine has no handler for programs of another
/// processor. The error is for an older Linux that has one.
#[cfg(any(target_os = "linux", test))]
pub fn closes_by_itself(folder: &Path) -> Result<(), String> {
    match handlers(folder).into_iter().find(Handler::is_for_programs) {
        None => Ok(()),
        Some(handler) => Err(format!(
            "{} would run programs of another processor in the box without a word (binfmt_misc: {}), and only Linux 6.7 and later let azci switch it off for one box. The administrator switches it off: echo -1 | sudo tee {}/{}",
            crate::terminal::plain(&handler.interpreter), crate::terminal::plain(&handler.name), folder.display(), crate::terminal::plain(&handler.name)
        )),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the machine

/// What a program is compared with.
#[derive(Clone, Debug)]
pub struct Machine {
    pub system: Os,
    pub arch: Arch,
    /// Where the handlers of the system stand.
    pub handlers: PathBuf,
}

impl Machine {
    pub fn here() -> Machine {
        Machine { system: this_os(), arch: this_arch(), handlers: PathBuf::from(HANDLERS) }
    }

    /// Whether the program that begins with `head` is one that this machine runs itself; else the processor that it is for.
    fn foreign(&self, cpus: &[Cpu], head: &[u8]) -> Option<Cpu> {
        let here = Cpu::of(self.arch)?;
        let own = cpus.iter().find(|cpu| cpu.runs_on(here, self.system));
        match own {
            // a program of the small processor of the family can go to a handler all the same
            Some(cpu) if *cpu != here && handlers(&self.handlers).iter().any(|handler| handler.takes(head)) => Some(*cpu),
            Some(_) => None,
            None => cpus.first().copied(),
        }
    }

    /// Looks at the program at `path` before it is started. A script is judged by the program that reads it. What has no such header is not judged: the
    /// system says what it thinks of it.
    pub fn check(&self, path: &Path) -> Result<(), Foreign> {
        let mut at = path.to_path_buf();
        for _ in 0..=MOST_SCRIPTS {
            let Some(bytes) = head(&at) else { return Ok(()) };
            match Header::of(&bytes) {
                Header::Program(cpus) => {
                    return self.foreign(&cpus, &bytes).map_or(Ok(()), |cpu| Err(Foreign { program: path.display().to_string(), cpu, here: self.arch }));
                }
                Header::Script(next) => at = next,
                Header::Nothing => return Ok(()),
            }
        }
        Ok(())
    }

    /// What the programs that a script names by their path in the checkout mean for its step. `below`: the folder in it where the step begins.
    pub fn check_script(&self, script: &str, checkout: &Path, below: &Path, wanted: &Emulation) -> Result<Runs, Foreign> {
        let mut runs = Runs::Itself;
        for command in shell::commands(script, shell::Shell::Bash) {
            let name = shell::unquote(&command.program);
            if let Some(emulator) = emulator_in(name).or_else(|| command.wrappers.iter().find_map(|word| emulator_in(shell::unquote(word)))) {
                runs = Runs::Emulated(emulator);
                continue;
            }
            let Some(path) = in_checkout(name, checkout, below) else { continue };
            match self.check(&path) {
                Ok(()) => {}
                Err(foreign) if wanted.allows(foreign.cpu) => runs = Runs::Emulated(foreign.cpu.to_string()),
                Err(foreign) => return Err(Foreign { program: name.to_string(), ..foreign }),
            }
        }
        Ok(runs)
    }

    /// The program that a line of the log says could not run, when its header says that it is for another processor. The kernel refused it in the middle of
    /// a step, and the shell says only that its format is wrong.
    pub fn refused_in(&self, log: &[String], checkout: &Path, below: &Path) -> Option<Foreign> {
        log.iter().rev().find_map(|line| {
            let said = [": cannot execute binary file", ": Exec format error"].iter().find_map(|words| line.split_once(words))?.0;
            let name = said.rsplit(": ").next()?.trim();
            let path = in_checkout(name, checkout, below)?;
            self.check(&path).err().map(|foreign| Foreign { program: crate::terminal::plain(name), ..foreign })
        })
    }
}

/// The file that a program with a `/` in its name is, when it lies in the checkout. Neither `..` nor a link leads out of it.
fn in_checkout(name: &str, checkout: &Path, below: &Path) -> Option<PathBuf> {
    if !name.contains('/') || name.contains(['$', '`']) {
        return None;
    }
    let inside = Path::new(name).strip_prefix(".").unwrap_or(Path::new(name));
    if !inside.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    let (path, top) = (fs::canonicalize(checkout.join(below).join(inside)).ok()?, fs::canonicalize(checkout).ok()?);
    path.starts_with(top).then_some(path)
}

/// A program for another processor than the machine has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreign {
    pub program: String,
    pub cpu: Cpu,
    pub here: Arch,
}

impl fmt::Display for Foreign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is a program for {}, and this machine is {}: azci starts it only where it runs without an emulator", self.program, self.cpu, arch_name(self.here))
    }
}

impl std::error::Error for Foreign {}

impl Foreign {
    /// The sentence with the member of the network that has the processor. It asks the members, so only an answer that is a refusal has it.
    pub fn with_member(&self, store: &Store) -> String {
        match self.cpu.arch() {
            Some(arch) => format!("{self}. {}", who_has(store, arch)),
            None => self.to_string(),
        }
    }
}

/// The members of the network that have the processor `arch`, as a sentence.
pub fn who_has(store: &Store, arch: Arch) -> String {
    named(crate::plan::members_of(store).into_iter().filter_map(|(name, report)| report.map(|report| (name, report.arch))), arch)
}

/// The same for machines whose processors are known.
pub fn named(members: impl Iterator<Item = (String, Arch)>, arch: Arch) -> String {
    let all: Vec<String> = members.filter(|(_, has)| *has == arch).map(|(name, _)| name).collect();
    match all.as_slice() {
        [] => format!("No other machine of the network that answers is {}", arch_name(arch)),
        [one] => format!("The machine {one} of the network is {}", arch_name(arch)),
        many => format!("The machines {} of the network are {}", many.join(", "), arch_name(arch)),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// emulation that somebody asked for

/// How the programs of a step ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runs {
    Itself,
    /// By an emulator: its name, or the processor that is emulated.
    Emulated(String),
}

/// Where somebody wrote down that programs of another processor are to be emulated.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Word {
    /// `docker/setup-qemu-action` among the steps.
    Action,
    /// `emulate` in azci.json names the processor.
    File(Cpu),
}

/// The emulation that a job asks for. Empty: none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Emulation(BTreeSet<Word>);

/// The action that sets up the handlers of qemu.
pub const ACTION: &str = "docker/setup-qemu-action";

impl Emulation {
    /// What the actions of a job and the azci.json of its files say.
    pub fn of<'a>(mut actions: impl Iterator<Item = &'a str>, file: &BTreeSet<Arch>) -> Emulation {
        let action = actions.any(|action| action.split('@').next().is_some_and(|name| name.eq_ignore_ascii_case(ACTION)));
        Emulation(action.then_some(Word::Action).into_iter().chain(file.iter().filter_map(|arch| Cpu::of(*arch)).map(Word::File)).collect())
    }

    pub fn allows(&self, cpu: Cpu) -> bool {
        self.0.iter().any(|word| match word {
            Word::Action => true,
            Word::File(named) => *named == cpu,
        })
    }

    /// Whether the box of the job has no handlers. One whose job asks for emulation gets those of the machine.
    pub fn box_is_closed(&self) -> bool {
        self.0.is_empty()
    }
}

/// `qemu-aarch64`, `qemu-aarch64-static`: an emulator of one program that a step names itself. Not qemu that starts a whole machine, and none of the
/// tools that only have the name.
fn emulator_in(program: &str) -> Option<String> {
    let base = shell::program_base(program);
    let name = base.strip_prefix("qemu-")?;
    let known = ["aarch64", "aarch64_be", "arm", "armeb", "i386", "x86_64", "riscv32", "riscv64", "ppc64", "ppc64le", "s390x", "loongarch64", "mips", "mipsel", "mips64", "mips64el"];
    known.contains(&name.strip_suffix("-static").unwrap_or(name)).then(|| base.to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// azci itself

/// The variable by which a person says that this azci is to run emulated: for a test of a release on the machine that built it.
pub const EMULATED: &str = "AZCI_EMULATED";

/// The processor of the machine when this azci is built for another one, as far as the system says it: Linux 6.1 and later, and macOS. Windows is not asked.
fn under() -> Option<Arch> {
    match this_os() {
        // qemu answers `uname` for the program that it runs, and passes this file on as it is
        Os::Linux => crate::plan::arch_of(fs::read_to_string("/proc/sys/kernel/arch").ok()?.trim()),
        Os::Mac if this_arch() == Arch::X64 => {
            let said = std::process::Command::new("/usr/sbin/sysctl").args(["-in", "sysctl.proc_translated"]).stdin(std::process::Stdio::null()).output().ok()?;
            (said.stdout.trim_ascii() == b"1").then_some(Arch::Arm64)
        }
        Os::Mac | Os::Windows | Os::Unknown => None,
    }
}

/// Refuses to run jobs with an azci that is itself emulated: every program and every key of a cache would be of the wrong processor.
pub fn itself() -> Result<(), String> {
    if std::env::var(EMULATED).is_ok_and(|value| value == "1") {
        return Ok(());
    }
    itself_on(under())
}

fn itself_on(machine: Option<Arch>) -> Result<(), String> {
    match machine {
        Some(machine) if machine != this_arch() => {
            Err(format!("this azci is built for {}, and this machine is {}: install the azci for {}. {EMULATED}=1 runs this one all the same", arch_name(this_arch()), arch_name(machine), arch_name(machine)))
        }
        Some(_) | None => Ok(()),
    }
}

#[cfg(test)]
#[path = "processor_test.rs"]
mod tests;
