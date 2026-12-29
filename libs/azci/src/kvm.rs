//! Which commands need `/dev/kvm`, what a machine says about it, and `azci kvm test`.
//!
//! A command of a job is only read here: a job that needs `/dev/kvm` goes to a node that says `kvm = true`, and it is not run in
//! WebAssembly. The one program azci starts in this file is the self-test of `azci kvm test`: `qemu-system-x86_64` with a fixed
//! list of words that no flag of azci changes, and the `kill` that ends its process group.

use std::{
    ffi::{OsStr, OsString},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

use crate::{
    job::Store,
    shell::{self, Kind, Shell},
};

/// A note that names the device holds these words: `Finding.kvm` and the reason `kernel` are read from them.
pub const MARK: &str = "needs /dev/kvm";

/// What a command needs that a guest of WebAssembly cannot give it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// The device `/dev/kvm`: only a node with `kvm = true` can take the job.
    Kvm,
    /// A feature of the kernel (a loop device, a module): a real host with root.
    Kernel,
}

/// One program of a command that needs something of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub program: String,
    pub want: Want,
    /// One sentence for `azci check` and `azci plan`.
    pub note: String,
    /// The program itself is the reason (`qemu-kvm`): it needs no other finding that says it is a tool that is missing.
    pub replaces: bool,
}

/// Programs that start a guest with KVM whatever words follow them.
static KVM_PROGRAMS: [(&str, &str); 8] = [
    ("qemu-kvm", "qemu with KVM"),
    ("kvm", "qemu with KVM"),
    ("kvm-ok", "the test for KVM"),
    ("firecracker", "a Firecracker micro VM"),
    ("cloud-hypervisor", "a Cloud Hypervisor guest"),
    ("crosvm", "a crosvm guest"),
    ("virsh", "libvirt starts the guest in its daemon, and a KVM guest"),
    ("virt-install", "libvirt starts the guest in its daemon, and a KVM guest"),
];

/// Programs that need a feature of the kernel and root, with no KVM.
static KERNEL_PROGRAMS: [(&str, &str); 6] = [
    ("qemu-nbd", "it attaches an image to the nbd module of the kernel"),
    ("losetup", "loop devices belong to the kernel"),
    ("modprobe", "kernel modules belong to the host"),
    ("insmod", "kernel modules belong to the host"),
    ("rmmod", "kernel modules belong to the host"),
    ("nbd-client", "it attaches a network disk to the kernel"),
];

/// Words of `qemu-system-*` that name what the guest starts from: an optical disk, a disk, a floppy, a kernel.
static BOOT_OPTIONS: [&str; 10] = ["-cdrom", "-hda", "-hdb", "-hdc", "-hdd", "-fda", "-fdb", "-drive", "-blockdev", "-kernel"];

/// Endings of the files of a guest's disk or installer: a word that ends in one of them is a guest to start.
static IMAGE_SUFFIXES: [&str; 9] = [".iso", ".img", ".qcow2", ".qcow", ".raw", ".vmdk", ".vdi", ".vhd", ".vhdx"];

/// Shells whose `-c` takes a script: the script is read too.
static SHELLS: [&str; 5] = ["bash", "sh", "zsh", "dash", "ksh"];

/// `bash -c 'sh -c ...'` is read this many levels deep, and no deeper.
pub const DEEPEST_INLINE: usize = 8;
/// More findings in one command are not listed.
const MOST_FOUND: usize = 16;

/// The programs of a command that need `/dev/kvm` or the kernel of the host. The command is only read.
pub fn needs(command: &shell::Command) -> Vec<Found> {
    let mut found = Vec::new();
    collect(command, 0, &mut found);
    found
}

/// Whether a step line starts a guest: only a runner with `/dev/kvm` can take it.
pub fn wants_device(line: &str) -> bool {
    needs_in_script(line, 0).iter().any(|found| found.want == Want::Kvm)
}

/// Whether the answer of `azci __facts` says `kvm=yes`.
pub fn yes_in_facts(text: &str) -> bool {
    text.lines().any(|line| line.trim() == "kvm=yes")
}

/// The same for a script text: the commands that stand in it, `bash -c` read `depth` levels in.
pub fn needs_in_script(script: &str, depth: usize) -> Vec<Found> {
    let mut found = Vec::new();
    for command in shell::commands(script, Shell::Bash) {
        collect(&command, depth, &mut found);
    }
    found
}

fn collect(command: &shell::Command, depth: usize, found: &mut Vec<Found>) {
    if command.kind != Kind::Program || found.len() >= MOST_FOUND {
        return;
    }
    // `@linux [--until-line TEXT] [--timeout SECONDS] PROGRAM WORDS` runs the program on a node that listed it: the program is read
    if command.program == crate::native_linux::MARK {
        if let Some(inner) = linux_inner(command) {
            collect(&inner, depth, found);
        }
        return;
    }
    let name = shell::program_base(&command.program);
    if let Some(script) = inline_script(name, &command.args) {
        if depth < DEEPEST_INLINE {
            for inner in shell::commands(&script, Shell::Bash) {
                collect(&inner, depth + 1, found);
            }
        }
        return;
    }
    let mut by_program = false;
    if let Some((_, why)) = KVM_PROGRAMS.iter().find(|(program, _)| *program == name) {
        by_program = true;
        found.push(Found {
            program: name.to_string(),
            want: Want::Kvm,
            note: format!("{name}: {why} {MARK}: only a node with kvm = true runs it"),
            replaces: true,
        });
    } else if name.starts_with("qemu-system-") {
        let flag = kvm_flag(&command.args).map(|flag| format!("{name} {flag}"));
        // a guest that starts from an iso, a disk or a kernel runs on KVM unless the step says tcg
        let guest = || boot_word(&command.args).filter(|_| !names_tcg(&command.args)).map(|word| format!("{name} starts a guest ({word})"));
        if let Some(what) = flag.or_else(guest) {
            by_program = true;
            found.push(Found {
                program: name.to_string(),
                want: Want::Kvm,
                note: format!("{what} {MARK}: only a node with kvm = true runs it"),
                replaces: true,
            });
        }
    } else if let Some((_, why)) = KERNEL_PROGRAMS.iter().find(|(program, _)| *program == name) {
        found.push(Found {
            program: name.to_string(),
            want: Want::Kernel,
            note: format!("{name}: {why}, so it needs a real host"),
            replaces: true,
        });
    }
    if !by_program && command.args.iter().any(|arg| plain(arg).contains("/dev/kvm")) {
        found.push(Found {
            program: name.to_string(),
            want: Want::Kvm,
            note: format!("{name} uses /dev/kvm, so it {MARK}: only a node with kvm = true runs it"),
            replaces: false,
        });
    }
}

/// The command that a `@linux` step runs: its program and the words after it. `None` when the step names no program.
fn linux_inner(command: &shell::Command) -> Option<shell::Command> {
    let mut at = 0;
    while matches!(command.args.get(at).map(String::as_str), Some("--until-line" | "--timeout")) {
        at += 2;
    }
    let program = command.args.get(at)?.clone();
    Some(shell::Command { program, kind: Kind::Program, args: command.args[at + 1..].to_vec(), env: command.env.clone(), wrappers: command.wrappers.clone() })
}

/// A word of a command without its quotes.
fn plain(word: &str) -> String {
    word.chars().filter(|c| !matches!(c, '\'' | '"')).collect()
}

/// The text between the quotes of a word as written.
fn unquote(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return raw[1..raw.len() - 1].to_string();
    }
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        return raw[1..raw.len() - 1].replace("\\\"", "\"");
    }
    raw.to_string()
}

/// The script of `bash -c 'script'`, `sh -lc "script"`, `bash -o pipefail -c script`.
fn inline_script(name: &str, args: &[String]) -> Option<String> {
    if !SHELLS.contains(&name) {
        return None;
    }
    let mut at = 0;
    while at < args.len() {
        let arg = args[at].as_str();
        if arg == "-o" || arg == "+o" {
            at += 2;
        } else if arg.starts_with("--") && arg.len() > 2 {
            at += 1;
        } else if arg.starts_with('-') && arg.len() > 1 && arg[1..].chars().all(|c| c.is_ascii_alphabetic()) {
            if arg[1..].contains('c') {
                return args.get(at + 1).map(|script| unquote(script));
            }
            at += 1;
        } else {
            return None;
        }
    }
    None
}

fn accel_is_kvm(value: &str) -> bool {
    value == "kvm" || value.starts_with("kvm,") || value.starts_with("kvm:")
}

/// The words of a `qemu-system-*` command that ask for KVM: `-enable-kvm`, `-accel kvm`, `accel=kvm`, `-cpu host`.
fn kvm_flag(args: &[String]) -> Option<String> {
    let words: Vec<String> = args.iter().map(|arg| plain(arg)).collect();
    for (at, word) in words.iter().enumerate() {
        let next = words.get(at + 1).map_or("", String::as_str);
        let accel = word.strip_prefix("-accel=").or_else(|| word.strip_prefix("--accel="));
        let hit = matches!(word.as_str(), "-enable-kvm" | "--enable-kvm")
            || (matches!(word.as_str(), "-accel" | "--accel") && accel_is_kvm(next))
            || accel.is_some_and(accel_is_kvm)
            || (matches!(word.as_str(), "-cpu" | "--cpu") && (next == "host" || next.starts_with("host,")))
            || word.contains("accel=kvm");
        if hit {
            return Some(if matches!(word.as_str(), "-accel" | "--accel" | "-cpu" | "--cpu") {
                format!("{word} {next}")
            } else {
                word.clone()
            });
        }
    }
    None
}

/// The word of a `qemu-system-*` command that names what the guest starts from: `-cdrom`, `-drive`, `-kernel`, or a file of an image
/// format (`install.iso`, `disk.qcow2`, `file=boot.img,format=raw`).
fn boot_word(args: &[String]) -> Option<String> {
    for arg in args {
        let word = plain(arg);
        let option = word.strip_prefix("--").map_or_else(|| word.clone(), |rest| format!("-{rest}"));
        if BOOT_OPTIONS.contains(&option.as_str()) {
            return Some(word);
        }
        let lower = word.to_ascii_lowercase();
        if lower.split([',', '=', ':']).any(|piece| IMAGE_SUFFIXES.iter().any(|suffix| piece.ends_with(*suffix))) {
            return Some(word);
        }
    }
    None
}

/// Whether the words of a `qemu-system-*` command choose the emulator: `-accel tcg`, `-accel=tcg`, `-machine q35,accel=tcg`.
fn names_tcg(args: &[String]) -> bool {
    let words: Vec<String> = args.iter().map(|arg| plain(arg)).collect();
    words.iter().enumerate().any(|(at, word)| {
        let next = words.get(at + 1).map_or("", String::as_str);
        let accel = word.strip_prefix("-accel=").or_else(|| word.strip_prefix("--accel="));
        (matches!(word.as_str(), "-accel" | "--accel") && next.starts_with("tcg")) || accel.is_some_and(|value| value.starts_with("tcg")) || word.contains("accel=tcg")
    })
}

/// The sentence `azci run` gives for a command that needs `/dev/kvm`; `None` for any other. `probe` is asked only for a command
/// that needs the device.
pub fn refusal(command: &str, probe: impl FnOnce() -> Probe) -> Option<String> {
    // a native step runs on the node that listed its program: the node judges it
    if crate::native_linux::is_step(command) {
        return None;
    }
    let found = needs_in_script(command, 0).into_iter().find(|f| f.want == Want::Kvm)?;
    Some(format!(
        "{} {MARK}: it runs natively on a node with /dev/kvm; it is not run in WebAssembly. This machine: {}. `azci kvm test` measures it.",
        found.program,
        probe().why
    ))
}

// ---------------------------------------------------------------------------------------------
// what a machine says about /dev/kvm

/// The places the probe reads. A test points them at files of its own.
#[derive(Clone, Debug)]
pub struct Places {
    pub device: PathBuf,
    pub cpuinfo: PathBuf,
    pub status: PathBuf,
}

impl Places {
    pub fn real() -> Places {
        Places { device: PathBuf::from("/dev/kvm"), cpuinfo: PathBuf::from("/proc/cpuinfo"), status: PathBuf::from("/proc/self/status") }
    }
}

/// What this machine says about `/dev/kvm`. Every field is read from the machine, none is assumed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    /// The device is there.
    pub device: bool,
    /// This user opens it for reading and writing. `None`: there is no device.
    pub opens: Option<bool>,
    /// The CPU shows `vmx` or `svm`. `None`: the flags are not known (another system, or an Arm CPU).
    pub cpu: Option<bool>,
    /// The CPU shows the flag `hypervisor`: this machine is a guest. `None`: not known.
    pub hypervisor: Option<bool>,
    /// This user is in the group of the device. `None`: not known.
    pub in_group: Option<bool>,
    pub usable: bool,
    /// One sentence that says why.
    pub why: String,
}

/// The probe of this machine.
pub fn probe() -> Probe {
    probe_at(&Places::real())
}

pub fn probe_at(places: &Places) -> Probe {
    let device = places.device.exists();
    let opened = device.then(|| fs::OpenOptions::new().read(true).write(true).open(&places.device));
    let opens = opened.as_ref().map(|r| r.is_ok());
    let cpuinfo = fs::read_to_string(&places.cpuinfo).unwrap_or_default();
    let flags: Option<Vec<&str>> = cpuinfo
        .lines()
        .find(|line| line.starts_with("flags"))
        .and_then(|line| line.split_once(':'))
        .map(|(_, words)| words.split_whitespace().collect());
    let cpu = flags.as_ref().map(|f| f.iter().any(|w| matches!(*w, "vmx" | "svm")));
    let hypervisor = flags.as_ref().map(|f| f.contains(&"hypervisor"));
    let status = fs::read_to_string(&places.status).unwrap_or_default();
    let in_group = if device { in_group_of(&places.device, &status) } else { None };
    let usable = opens == Some(true);
    let why = if !device {
        match (cpu, hypervisor) {
            (Some(false), Some(true)) => "there is no /dev/kvm: this machine is itself a virtual machine, and its host does not pass the virtualisation of the CPU on (nested virtualisation is off)".to_string(),
            (Some(false), _) => "there is no /dev/kvm: the CPU shows no vmx or svm flag".to_string(),
            (Some(true), _) => "there is no /dev/kvm: the CPU has vmx or svm, so the module kvm_intel or kvm_amd is not loaded, or the firmware turned virtualisation off".to_string(),
            (None, _) => "there is no /dev/kvm on this machine".to_string(),
        }
    } else {
        match opened {
            Some(Ok(_)) => "/dev/kvm opens for reading and writing by this user".to_string(),
            Some(Err(e)) if e.kind() == std::io::ErrorKind::PermissionDenied && in_group == Some(false) => {
                "/dev/kvm is there and this user is not in its group: add the user to the group kvm (`azci kvm setup --print` shows how)".to_string()
            }
            Some(Err(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => "/dev/kvm is there and this user may not open it".to_string(),
            Some(Err(e)) => format!("/dev/kvm is there and does not open ({:?})", e.kind()),
            None => "there is no /dev/kvm on this machine".to_string(),
        }
    };
    Probe { device, opens, cpu, hypervisor, in_group, usable, why }
}

/// Whether the user of the process is in the group of the device, from the `Gid:` and `Groups:` lines of the status file.
#[cfg(unix)]
fn in_group_of(device: &Path, status: &str) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let gid = fs::metadata(device).ok()?.gid();
    let ids = |key: &str| -> Vec<u32> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .map(|rest| rest.split_whitespace().filter_map(|w| w.parse().ok()).collect())
            .unwrap_or_default()
    };
    let (groups, own) = (ids("Groups:"), ids("Gid:"));
    if groups.is_empty() && own.is_empty() {
        return None;
    }
    Some(groups.contains(&gid) || own.contains(&gid))
}

#[cfg(not(unix))]
fn in_group_of(_: &Path, _: &str) -> Option<bool> {
    None
}

/// The two lines `azci __facts` adds: a node says whether it can take a job that needs `/dev/kvm`.
pub fn facts_lines(probe: &Probe) -> String {
    format!("kvm={}\nkvm_why={}\n", if probe.usable { "yes" } else { "no" }, crate::textfmt::one_line(&probe.why, 300))
}

// ---------------------------------------------------------------------------------------------
// the self-test

/// The word the guest writes to its serial port.
pub const MARKER: &str = "AZCI-KVM-OK";
/// Seconds to the marker.
pub const BOOT_LIMIT: Duration = Duration::from_secs(10);
/// How often the serial file is looked at.
const POLL: Duration = Duration::from_millis(25);
/// Of the serial file and the error output of qemu, this many bytes are read.
const MOST_READ: u64 = 64 << 10;
/// A line of qemu that is shown is cut to this many bytes.
const MOST_LINE: usize = 200;
/// The program of the self-test.
const QEMU: &str = "qemu-system-x86_64";

/// The code of the boot sector, loaded at 0x7C00: it writes the text after it to the serial port 0x3F8 and halts.
///
/// ```text
/// 7C00  FA           cli
/// 7C01  31 C0        xor ax, ax
/// 7C03  8E D8        mov ds, ax
/// 7C05  BA F8 03     mov dx, 0x03F8
/// 7C08  BE 16 7C     mov si, 0x7C16        ; the text
/// 7C0B  AC           lodsb                 ; next:
/// 7C0C  08 C0        or al, al
/// 7C0E  74 03        jz done
/// 7C10  EE           out dx, al
/// 7C11  EB F8        jmp next
/// 7C13  F4           hlt                   ; done:
/// 7C14  EB FD        jmp done
/// 7C16  "AZCI-KVM-OK\n", 0
/// ```
const CODE: [u8; 22] = [
    0xFA, 0x31, 0xC0, 0x8E, 0xD8, 0xBA, 0xF8, 0x03, 0xBE, 0x16, 0x7C, 0xAC, 0x08, 0xC0, 0x74, 0x03, 0xEE, 0xEB, 0xF8, 0xF4, 0xEB, 0xFD,
];
const TEXT: &[u8] = b"AZCI-KVM-OK\n\0";

const fn boot_sector() -> [u8; 512] {
    let mut sector = [0u8; 512];
    let mut at = 0;
    while at < CODE.len() {
        sector[at] = CODE[at];
        at += 1;
    }
    let mut text = 0;
    while text < TEXT.len() {
        sector[CODE.len() + text] = TEXT[text];
        text += 1;
    }
    sector[510] = 0x55;
    sector[511] = 0xAA;
    sector
}

/// The 512 bytes the guest boots from.
pub static BOOT_SECTOR: [u8; 512] = boot_sector();

/// The words of qemu. `accel` is `kvm` for the self-test; the unit test boots the same sector with `tcg`. No flag of azci reaches
/// this list.
pub fn guest_argv(accel: &str, serial: &Path, boot: &Path) -> Vec<OsString> {
    let mut argv: Vec<OsString> = ["-accel", accel, "-machine", "pc", "-m", "16", "-display", "none", "-monitor", "none", "-no-reboot", "-serial"]
        .iter()
        .map(OsString::from)
        .collect();
    let mut file = OsString::from("file:");
    file.push(serial);
    argv.push(file);
    argv.push(OsString::from("-drive"));
    let mut drive = OsString::from("format=raw,file=");
    drive.push(boot);
    argv.push(drive);
    argv
}

/// How the boot of the guest ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Boot {
    /// The marker showed in the serial file `ms` milliseconds after qemu was started.
    Booted { ms: u64 },
    NotRun(String),
    Failed(String),
}

impl Boot {
    fn state(&self) -> &'static str {
        match self {
            Boot::Booted { .. } => "booted",
            Boot::NotRun(_) => "not-run",
            Boot::Failed(_) => "failed",
        }
    }

    fn text(&self) -> String {
        match self {
            Boot::Booted { ms } => format!("{MARKER} after {ms} ms (from the start of qemu to the marker)"),
            Boot::NotRun(why) => format!("not run: {why}"),
            Boot::Failed(why) => format!("failed: {why}"),
        }
    }
}

/// What `azci kvm test` found.
#[derive(Clone, Debug)]
pub struct Report {
    pub probe: Probe,
    pub qemu: Option<PathBuf>,
    pub boot: Boot,
    /// Leftovers of an earlier test that were removed.
    pub swept: Vec<String>,
    /// The folder of the files, when `--keep` kept it.
    pub kept: Option<PathBuf>,
}

fn tri(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "not known",
    }
}

impl Report {
    /// 0 when the guest booted with KVM, 1 for anything else.
    pub fn code(&self) -> u8 {
        u8::from(!matches!(self.boot, Boot::Booted { .. }))
    }

    pub fn text(&self) -> String {
        let mut lines = vec!["azci kvm test: every line was measured on this machine just now".to_string()];
        lines.extend(self.swept.iter().cloned());
        let p = &self.probe;
        lines.push(format!("/dev/kvm: {}: {}", if p.usable { "usable" } else { "not usable" }, p.why));
        lines.push(format!("CPU with vmx or svm: {}", tri(p.cpu)));
        lines.push(format!("this machine is a guest: {}", tri(p.hypervisor)));
        lines.push(format!("{QEMU}: {}", self.qemu.as_ref().map_or("not found".to_string(), |q| q.display().to_string())));
        lines.push(format!("boot with KVM: {}", self.boot.text()));
        if let Some(kept) = &self.kept {
            lines.push(format!("kept: {}", kept.display()));
        }
        lines.join("\n")
    }

    pub fn json(&self) -> String {
        let p = &self.probe;
        let ms = match self.boot {
            Boot::Booted { ms } => json!(ms),
            _ => json!(null),
        };
        let why = match &self.boot {
            Boot::Booted { .. } => String::new(),
            Boot::NotRun(why) | Boot::Failed(why) => why.clone(),
        };
        let report = json!({
            "measured": true,
            "device": p.device,
            "opens": p.opens,
            "cpu_vmx_or_svm": p.cpu,
            "guest": p.hypervisor,
            "in_group": p.in_group,
            "usable": p.usable,
            "why": p.why,
            "qemu": self.qemu.as_ref().map(|q| q.display().to_string()),
            "boot": {"state": self.boot.state(), "ms": ms, "why": why},
            "swept": self.swept,
            "kept": self.kept.as_ref().map(|k| k.display().to_string()),
        });
        format!("{report:#}")
    }
}

/// The program `name` in the folders of `path`, if it is a file that can be run.
pub fn find_on_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path).map(|dir| dir.join(name)).find(|candidate| is_program(candidate))
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(path: &Path) -> bool {
    path.is_file()
}

/// The files of the test, in a folder of the store: never in the temporary folder of the system.
struct Folder {
    path: PathBuf,
    keep: bool,
}

impl Folder {
    fn make(root: &Path) -> Result<Folder, String> {
        let base = root.join("kvm-test");
        fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
        let pid = std::process::id();
        for n in 0..1000 {
            let path = base.join(format!("{pid}-{n}"));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Folder { path, keep: false }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
        Err(format!("{}: no free folder", base.display()))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if !self.keep {
            remove_files(&self.path);
        }
    }
}

/// Removes the files of a folder of the test and the folder. Only files directly in it; a folder inside it stays, and so does the folder.
fn remove_files(path: &Path) {
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
    let _ = fs::remove_dir(path);
}

/// The guest while it runs: when this is dropped, its whole process group is ended.
struct Guest {
    child: std::process::Child,
    ended: bool,
}

impl Guest {
    /// Ends the group once: a process number that is free again must not be signalled.
    fn end(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        crate::system::kill_own_group(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.end();
    }
}

/// The first `MOST_READ` bytes of a file as text, as far as there are any.
fn read_head(path: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(file) = fs::File::open(path) {
        let _ = file.take(MOST_READ).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A line of qemu for a report: no control characters, at most `MOST_LINE` bytes.
fn clean(line: &str) -> String {
    let mut out = String::new();
    for c in line.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > MOST_LINE {
            break;
        }
        out.push(c);
    }
    out
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(clean).unwrap_or_default()
}

/// Boots the sector in a folder of its own. `keep` leaves the files.
fn boot_in_folder(root: &Path, qemu: &Path, path: &OsStr, accel: &str, limit: Duration, keep: bool) -> (Boot, Option<PathBuf>) {
    let Some(text) = root.to_str() else {
        return (Boot::Failed("the folder of the store is not text".to_string()), None);
    };
    if text.contains(',') {
        return (Boot::Failed("the folder of the store has a comma in its name, and qemu reads a comma as the end of a word: set AZCI_HOME to a folder without one".to_string()), None);
    }
    if let Err(why) = crate::processor::Machine::here().check(qemu) {
        return (Boot::Failed(why.to_string()), None);
    }
    let mut folder = match Folder::make(root) {
        Ok(folder) => folder,
        Err(why) => return (Boot::Failed(why), None),
    };
    folder.keep = keep;
    let (boot, serial, stderr, owner) = (folder.path.join("boot.img"), folder.path.join("serial.txt"), folder.path.join("stderr.txt"), folder.path.join("owner"));
    if let Err(e) = fs::write(&boot, BOOT_SECTOR).and_then(|()| fs::write(&owner, format!("azci {}\n", std::process::id()))) {
        return (Boot::Failed(format!("{}: {e}", folder.path.display())), None);
    }
    let errors = match fs::File::create(&stderr) {
        Ok(file) => file,
        Err(e) => return (Boot::Failed(format!("{}: {e}", stderr.display())), None),
    };
    let mut process = std::process::Command::new(qemu);
    process.args(guest_argv(accel, &serial, &boot)).env_clear().env("PATH", path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(errors);
    // the guest and what it starts are one group: ending the group ends all of them
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        process.process_group(0);
    }
    let began = Instant::now();
    let child = match process.spawn() {
        Ok(child) => child,
        Err(e) => return (Boot::Failed(format!("{}: {e}", qemu.display())), None),
    };
    let mut guest = Guest { child, ended: false };
    let _ = fs::write(&owner, format!("azci {}\nqemu {}\n", std::process::id(), guest.child.id()));
    let outcome = loop {
        if read_head(&serial).contains(MARKER) {
            break Boot::Booted { ms: began.elapsed().as_millis() as u64 };
        }
        match guest.child.try_wait() {
            Ok(Some(status)) => {
                if read_head(&serial).contains(MARKER) {
                    break Boot::Booted { ms: began.elapsed().as_millis() as u64 };
                }
                let said = first_line(&read_head(&stderr));
                break Boot::Failed(if said.is_empty() { format!("qemu ended with {status} and said nothing") } else { format!("qemu ended with {status}: {said}") });
            }
            Ok(None) => {}
            Err(e) => break Boot::Failed(format!("qemu: {e}")),
        }
        if began.elapsed() >= limit {
            break Boot::Failed(format!("no marker in {} s", limit.as_secs()));
        }
        thread::sleep(POLL);
    };
    guest.end();
    let kept = keep.then(|| folder.path.clone());
    (outcome, kept)
}

/// Removes what a test left that an azci which is gone started: the folders of `kvm-test` whose owner is not running. A guest
/// that is still running there is ended first, and only when its command line still has the file of that folder in it.
pub fn sweep(root: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    // whether an azci runs is read from /proc: on another system nothing is judged gone
    if !cfg!(target_os = "linux") {
        return lines;
    }
    let base = root.join("kvm-test");
    for entry in fs::read_dir(&base).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_ours = name.split_once('-').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()));
        if !is_ours || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        let owner = read_head(&path.join("owner"));
        let pid_of = |key: &str| owner.lines().find_map(|l| l.strip_prefix(key)?.trim().parse::<u32>().ok());
        if pid_of("azci ").is_some_and(|pid| Path::new(&format!("/proc/{pid}")).exists()) {
            continue;
        }
        let mut said = format!("removed the leftovers {name} of a test whose azci is gone");
        if let Some(qemu) = pid_of("qemu ") {
            let line = fs::read(format!("/proc/{qemu}/cmdline")).unwrap_or_default();
            let boot = path.join("boot.img").to_string_lossy().into_owned();
            if String::from_utf8_lossy(&line).contains(boot.as_str()) {
                crate::system::kill_group(qemu);
                said.push_str(&format!(" and ended its guest (process {qemu})"));
            }
        }
        remove_files(&path);
        lines.push(said);
    }
    lines
}

/// The whole self-test: the probe, qemu on `path`, the boot with KVM when there is a device, and the cleaning up.
pub fn self_test(root: &Path, path: &OsStr, places: &Places, keep: bool, limit: Duration) -> Report {
    let probe = probe_at(places);
    let swept = if cfg!(target_os = "linux") { sweep(root) } else { Vec::new() };
    let qemu = find_on_path(QEMU, path);
    let (boot, kept) = match &qemu {
        None => (Boot::NotRun(format!("{QEMU} not found: apt install qemu-system-x86")), None),
        Some(_) if !probe.device => (Boot::NotRun("no /dev/kvm on this machine".to_string()), None),
        Some(_) if !cfg!(unix) => (Boot::NotRun("the self-test runs on Linux".to_string()), None),
        Some(qemu) => boot_in_folder(root, qemu, path, "kvm", limit, keep),
    };
    Report { probe, qemu, boot, swept, kept }
}

// ---------------------------------------------------------------------------------------------
// the commands

const USAGE: &str = "usage: azci kvm VERB (`azci kvm --help` lists the verbs)";

/// A name of a user that the system takes for a new account.
pub fn valid_user(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// The lines that make a user for a node. azci prints them and never runs them.
pub fn setup_text(user: &str) -> String {
    format!(
        "# as root; azci does not run these lines\n\
         useradd --system --create-home --home-dir /var/lib/{user} --shell /usr/sbin/nologin --groups kvm {user}\n\
         chmod 700 /var/lib/{user}\n\
         # the node then runs as {user}: `azci kvm test` as that user says whether /dev/kvm is usable"
    )
}

/// The lines that take the user away again.
pub fn teardown_text(user: &str) -> String {
    format!(
        "# as root; azci does not run these lines\n\
         userdel --remove {user}"
    )
}

pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("test") => {
            let (mut json, mut keep) = (false, false);
            for flag in &args[1..] {
                match flag.as_str() {
                    "--json" => json = true,
                    "--keep" => keep = true,
                    _ => return Err(USAGE.to_string()),
                }
            }
            let path = std::env::var_os("PATH").unwrap_or_default();
            let report = self_test(&store.root, &path, &Places::real(), keep, BOOT_LIMIT);
            crate::say(&if json { report.json() } else { report.text() });
            Ok(report.code())
        }
        Some(verb @ ("setup" | "teardown")) => {
            let mut printing = false;
            let mut user = "azci-node".to_string();
            let mut rest = args[1..].iter();
            while let Some(flag) = rest.next() {
                match flag.as_str() {
                    "--print" => printing = true,
                    "--user" => {
                        user = rest.next().filter(|name| valid_user(name)).ok_or("--user takes a name of lower case letters, digits, _ and -")?.clone();
                    }
                    _ => return Err(USAGE.to_string()),
                }
            }
            if !printing {
                return Err(format!("azci never runs these lines: `azci kvm {verb} --print` shows them"));
            }
            crate::say(&if verb == "setup" { setup_text(&user) } else { teardown_text(&user) });
            Ok(0)
        }
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "kvm_test.rs"]
mod tests;
