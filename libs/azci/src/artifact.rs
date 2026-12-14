//! Which compiled module of the tool store a machine may take. A row of the table `artifacts`
//! says for what it was compiled: a target (the triple) and a named CPU baseline. A machine takes
//! the artifact of its own target at a baseline its CPU has, and no other: an x86_64 node never
//! takes an arm64 artifact and the other way round, and an artifact for a CPU that is better than
//! this one is not taken. A machine that cannot tell its CPU takes none for x86_64.

use std::{
    fs,
    io::{BufRead, BufReader},
};

use crate::replicate::{field, Row};

/// The part of the key that says how the module was compiled, as the artifacts of the store have it: the optimisation
/// and the switches of the LLVM backend of the Wasmer of the store, the keys sorted. The one place that spells it.
pub const SETTINGS: &str = "m0-param=on;nan-canon=off;nonvolatile-memops=on;opt=aggressive";

/// The compilers of the artifacts of the store are named `llvm-` and the version of the LLVM that built them.
pub const COMPILER_FAMILY: &str = "llvm-";

/// A named CPU baseline and what a CPU must have to run code compiled for it, as the flags
/// that Linux shows in `/proc/cpuinfo`.
struct Baseline {
    name: &'static str,
    /// `x86_64` or `aarch64`, as `std::env::consts::ARCH` says.
    arch: &'static str,
    needs: &'static [&'static str],
}

/// The baselines the artifacts of the store are made for, one for each architecture.
///
/// `x86-64-v3` is the twelve features of the code that the compiler is allowed to use: SSE2, SSE3 (`pni`), SSSE3, SSE4.1,
/// SSE4.2, POPCNT, AVX, AVX2, BMI1, BMI2, FMA and LZCNT (`abm`). A CPU that lacks one of them takes no artifact.
///
/// `armv8-neon` is Advanced SIMD only, which every 64-bit Arm machine has, so the Apple chips and every armv8.2-a machine
/// and newer take it. It is not called armv8.2-a because the code uses nothing of 8.2.
static BASELINES: [Baseline; 2] = [
    Baseline {
        name: "x86-64-v3",
        arch: "x86_64",
        needs: &["sse2", "pni", "ssse3", "sse4_1", "sse4_2", "popcnt", "avx", "avx2", "bmi1", "bmi2", "fma", "abm"],
    },
    Baseline { name: "armv8-neon", arch: "aarch64", needs: &[] },
];

/// A machine as an artifact sees it: its target, and the baselines it can run, the best first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub target: &'static str,
    pub baselines: Vec<&'static str>,
}

impl Machine {
    /// A machine with this target and these CPU flags. `flags` empty (a machine that does not
    /// tell) runs no baseline of x86_64. Apple silicon needs no flags: every one of its chips has Advanced SIMD.
    pub fn new(target: &'static str, flags: &[String]) -> Option<Machine> {
        let arch = target.split('-').next()?;
        if !BASELINES.iter().any(|b| b.arch == arch) {
            return None;
        }
        let apple = target.ends_with("-apple-darwin");
        let has = |flag: &str| apple || flags.iter().any(|f| f == flag);
        let baselines = BASELINES
            .iter()
            .filter(|b| b.arch == arch && b.needs.iter().all(|flag| has(flag)))
            .map(|b| b.name)
            .collect();
        Some(Machine { target, baselines })
    }

    /// This machine. `None` for a system that has no pinned target (see `runtime::target`).
    pub fn here() -> Option<Machine> {
        let target = crate::runtime::target(std::env::consts::OS, std::env::consts::ARCH)?;
        Machine::new(target, &cpu_flags())
    }
}

/// The flags of the first processor in `/proc/cpuinfo` (`flags` on x86, `Features` on arm).
/// Nothing on a system that has no such file.
fn cpu_flags() -> Vec<String> {
    let Ok(file) = fs::File::open("/proc/cpuinfo") else {
        return Vec::new();
    };
    for line in BufReader::new(file).lines().map_while(Result::ok).take(4096) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if matches!(name.trim(), "flags" | "Features") {
            return value.split_whitespace().map(str::to_string).collect();
        }
    }
    Vec::new()
}

/// The compiler of the artifact asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compiler<'a> {
    /// This one, as the column says it.
    Exactly(&'a str),
    /// Of the compilers that start with this, the newest version.
    Newest(&'a str),
}

/// What a caller asks for: one compiled module, by the columns of the key that are not the
/// machine's.
#[derive(Clone, Copy, Debug)]
pub struct Want<'a> {
    pub module: &'a str,
    pub engine: &'a str,
    pub patch_set: &'a str,
    pub compiler: Compiler<'a>,
    pub settings: &'a str,
}

/// The numbers of a version, `llvm-23.1.8` is 23, 1, 8: what is not a number counts as 0.
fn version_of(compiler: &str) -> Vec<u64> {
    compiler
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// The row of the artifact for this machine: the key equal in every column but `cpu`, the
/// target the machine's, and of the baselines it runs the best one. Of two compilers that fit, the newer.
pub fn choose<'a>(rows: &'a [Row], want: &Want, machine: &Machine) -> Option<&'a Row> {
    let compiler_fits = |row: &Row| match want.compiler {
        Compiler::Exactly(compiler) => field(row, "compiler") == compiler,
        Compiler::Newest(family) => field(row, "compiler").starts_with(family),
    };
    let same = |row: &Row| {
        field(row, "module") == want.module
            && field(row, "engine") == want.engine
            && field(row, "patch_set") == want.patch_set
            && compiler_fits(row)
            && field(row, "settings") == want.settings
            && field(row, "target") == machine.target
    };
    let rank = |row: &Row| machine.baselines.iter().position(|b| *b == field(row, "cpu"));
    rows.iter()
        .filter(|row| same(row))
        .filter_map(|row| rank(row).map(|at| (at, std::cmp::Reverse(version_of(field(row, "compiler"))), field(row, "digest"), row)))
        .min_by(|a, b| (a.0, &a.1, a.2).cmp(&(b.0, &b.1, b.2)))
        .map(|(.., row)| row)
}

#[cfg(test)]
#[path = "artifact_test.rs"]
mod tests;
