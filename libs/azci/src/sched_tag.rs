//! The phase of a process, told from its program and its flags when it is spawned: at the WASIX spawn boundary of a guest
//! (`proc_spawn`/`proc_exec` of the engine) and in the rustc wrapper of the native lane. No model: the words of the command say
//! it. What the words cannot place (a shell, an unknown program) is placed by an EMA of the runnable threads of the instance.
//!
//! The key of a command ([`command_key`]) holds the program and its flags but no path and no value of a flag, so that two
//! checkouts of one repository give the same key and no path of the user enters the statistics.

use crate::shell::program_base;

/// The four phases. A job's need of cores and memory changes with them: a link drops to one core while its memory rises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase {
    /// Fetching, cloning, unpacking: the cores are free for others.
    IoWait,
    /// One busy thread: a build script, one translation unit, the last crate of a build.
    SerialCpu,
    /// Many busy threads: cargo with crates to build, rustc with codegen units, a test binary.
    ParallelCpu,
    /// A linker, or a rustc that links (a binary, a cdylib, LTO): few cores, much memory.
    LinkMemHeavy,
}

impl Phase {
    pub const ALL: [Phase; 4] = [Phase::IoWait, Phase::SerialCpu, Phase::ParallelCpu, Phase::LinkMemHeavy];

    pub fn name(self) -> &'static str {
        match self {
            Phase::IoWait => "io_wait",
            Phase::SerialCpu => "serial_cpu",
            Phase::ParallelCpu => "parallel_cpu",
            Phase::LinkMemHeavy => "link_mem_heavy",
        }
    }
}

/// The value of a flag of rustc, written `-C name=value`, `-Cname=value` or `--flag value` / `--flag=value`.
fn values<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word == flag {
            if let Some(next) = words.next() {
                found.push(next.as_str());
            }
        } else if let Some(rest) = word.strip_prefix(flag) {
            found.push(rest.trim_start_matches('='));
        }
    }
    found
}

fn codegen<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    values(args, "-C").into_iter().rev().find_map(|v| {
        let rest = v.strip_prefix(name)?;
        if rest.is_empty() {
            Some("")
        } else {
            rest.strip_prefix('=')
        }
    })
}

fn rustc(args: &[String]) -> Phase {
    let types = values(args, "--crate-type");
    // a build script and a proc macro are small and run alone, also where they link
    let name = values(args, "--crate-name").into_iter().next().unwrap_or("");
    if name.starts_with("build_script_") || types.contains(&"proc-macro") {
        return Phase::SerialCpu;
    }
    let links = types.iter().any(|t| matches!(*t, "bin" | "cdylib" | "dylib" | "staticlib"));
    let lto = codegen(args, "lto").is_some_and(|v| !matches!(v, "off" | "no" | "n" | "false"));
    let emits = values(args, "--emit");
    let check = !emits.is_empty() && emits.iter().all(|e| !e.contains("link"));
    if (links || lto) && !check {
        return Phase::LinkMemHeavy;
    }
    // one codegen unit is one thread
    if codegen(args, "codegen-units") == Some("1") {
        return Phase::SerialCpu;
    }
    Phase::ParallelCpu
}

fn cargo(args: &[String]) -> Option<Phase> {
    let sub = args.iter().find(|a| !a.starts_with('-') && !a.starts_with('+'))?;
    Some(match sub.as_str() {
        "fetch" | "metadata" | "vendor" | "update" | "generate-lockfile" | "install" | "search" | "publish" | "package" => Phase::IoWait,
        "build" | "b" | "check" | "c" | "test" | "t" | "bench" | "doc" | "d" | "run" | "r" | "rustc" | "nextest" => Phase::ParallelCpu,
        _ => return None,
    })
}

/// A file cargo builds and runs: `target/<profile>/deps/<name>-<16 hex>` (a test binary) or `build/<crate>-<hex>/build-script-build`.
fn built_by_cargo(program: &str) -> Option<Phase> {
    let base = program.rsplit('/').next().unwrap_or(program);
    if base.starts_with("build-script-") {
        return Some(Phase::SerialCpu);
    }
    let (_, hash) = base.rsplit_once('-')?;
    (program.contains("/deps/") && hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(Phase::ParallelCpu)
}

/// The phase of a process from its argument vector (`argv[0]` first). `None`: the words do not say (a shell, an unknown program);
/// the EMA decides ([`phase_now`]).
pub fn tag(argv: &[String]) -> Option<Phase> {
    let program = argv.first()?;
    if let Some(phase) = built_by_cargo(program) {
        return Some(phase);
    }
    let base = program_base(program);
    let args = &argv[1..];
    match base {
        "rustc" | "rustc.wasm" => Some(rustc(args)),
        "cargo" | "cargo.wasm" => cargo(args),
        "ld" | "ld.lld" | "lld" | "ld64.lld" | "wasm-ld" | "ld.bfd" | "ld.gold" | "mold" | "wild" | "lld-link" => Some(Phase::LinkMemHeavy),
        "cc" | "gcc" | "clang" | "c++" | "g++" | "clang++" => {
            Some(if args.iter().any(|a| a == "-c" || a == "-E" || a == "-S") { Phase::SerialCpu } else { Phase::LinkMemHeavy })
        }
        "ar" | "ranlib" | "strip" | "objcopy" => Some(Phase::SerialCpu),
        "cargo-nextest" => Some(Phase::ParallelCpu),
        "git" | "curl" | "wget" | "tar" | "unzip" | "gzip" | "zstd" | "xz" | "apt" | "apt-get" | "rsync" | "cp" | "scp" => Some(Phase::IoWait),
        _ => None,
    }
}

/// A stable key of a command: the base of the program and the words that are flags or plain subcommands, without paths, values
/// with a `/` or `=` values. FNV-1a, 64 bits: the key is local to a node and needs no strength, only stability across builds.
pub fn command_key(argv: &[String]) -> u64 {
    fn feed(hash: u64, text: &str) -> u64 {
        text.bytes().chain(std::iter::once(0)).fold(hash, |h, byte| (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let Some(program) = argv.first() else { return hash };
    hash = feed(hash, program_base(program));
    for word in &argv[1..] {
        if word.contains('/') || word.contains('\\') {
            continue;
        }
        match word.split_once('=') {
            Some((flag, _)) if flag.starts_with('-') => hash = feed(hash, flag),
            Some(_) => {}
            None => hash = feed(hash, word),
        }
    }
    hash
}

/// The exponential moving average of the runnable threads of one instance, with a time constant in milliseconds. Samples come
/// at uneven times, so the weight of a sample follows the time since the last one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunnableEma {
    tau_ms: f32,
    value: Option<f32>,
    last_ms: u64,
}

impl RunnableEma {
    pub fn new(tau_ms: u32) -> RunnableEma {
        RunnableEma { tau_ms: tau_ms.max(1) as f32, value: None, last_ms: 0 }
    }

    pub fn update(&mut self, t_ms: u64, runnable: u32) -> f32 {
        let x = runnable as f32;
        let next = match self.value {
            None => x,
            Some(old) => {
                let dt = t_ms.saturating_sub(self.last_ms) as f32;
                let alpha = 1.0 - (-dt / self.tau_ms).exp();
                old + alpha * (x - old)
            }
        };
        self.value = Some(next);
        self.last_ms = t_ms;
        next
    }

    pub fn value(&self) -> Option<f32> {
        self.value
    }
}

/// The phase now: the tag of the process when it has one, the EMA otherwise. A link stays a link (its memory, not its threads,
/// matters). A parallel tag whose instance runs under one thread is the tail of a build: serial.
pub fn phase_now(tag: Option<Phase>, ema: Option<f32>) -> Phase {
    match (tag, ema) {
        (Some(Phase::ParallelCpu), Some(e)) if e < 1.0 => Phase::SerialCpu,
        (Some(phase), _) => phase,
        (None, Some(e)) if e < 0.5 => Phase::IoWait,
        (None, Some(e)) if e < 1.5 => Phase::SerialCpu,
        (None, Some(_)) => Phase::ParallelCpu,
        (None, None) => Phase::SerialCpu,
    }
}

#[cfg(test)]
#[path = "sched_tag_test.rs"]
mod tests;
