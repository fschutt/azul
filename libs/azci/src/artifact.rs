//! Which compiled module of the tool store a machine may take. A row of the table `artifacts`
//! says for what it was compiled: a target (the triple) and a named CPU baseline. A machine takes
//! the artifact of its own target, at the best baseline its CPU has, and no other: an x86_64
//! node never takes an arm64 artifact and the other way round, and an artifact for a CPU
//! that is better than this one is not taken. Whatever the machine cannot tell is a reason to
//! take the generic baseline of its architecture or none.

use std::{
    fs,
    io::{BufRead, BufReader},
};

use crate::replicate::{field, Row};

/// A named CPU baseline and what a CPU must have to run code compiled for it, as the flags
/// that Linux shows in `/proc/cpuinfo`.
struct Baseline {
    name: &'static str,
    /// `x86_64` or `aarch64`, as `std::env::consts::ARCH` says.
    arch: &'static str,
    needs: &'static [&'static str],
}

/// The baselines, the best of each architecture first.
static BASELINES: [Baseline; 5] = [
    Baseline {
        name: "x86-64-v3",
        arch: "x86_64",
        needs: &["avx", "avx2", "bmi1", "bmi2", "f16c", "fma", "abm", "movbe", "xsave"],
    },
    Baseline {
        name: "x86-64-v2",
        arch: "x86_64",
        needs: &["cx16", "lahf_lm", "popcnt", "sse4_1", "sse4_2", "ssse3"],
    },
    Baseline { name: "x86-64", arch: "x86_64", needs: &[] },
    // armv8.2-a: the instructions of v8.1 that Linux shows (CRC, LSE atomics, RDM) on top of
    // Advanced SIMD. PAN, LOR and VH are not shown, they come with those.
    Baseline {
        name: "armv8.2-a",
        arch: "aarch64",
        needs: &["asimd", "crc32", "atomics", "asimdrdm"],
    },
    Baseline { name: "armv8-a", arch: "aarch64", needs: &[] },
];

/// A machine as an artifact sees it: its target, and the baselines it can run, the best first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub target: &'static str,
    pub baselines: Vec<&'static str>,
}

impl Machine {
    /// A machine with this target and these CPU flags. `flags` empty (a machine that does not
    /// tell) takes the generic baseline only. Apple silicon needs no flags: every one of its
    /// chips is newer than armv8.2-a.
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

/// What a caller asks for: one compiled module, by the columns of the key that are not the
/// machine's.
#[derive(Clone, Copy, Debug)]
pub struct Want<'a> {
    pub module: &'a str,
    pub engine: &'a str,
    pub patch_set: &'a str,
    pub compiler: &'a str,
    pub settings: &'a str,
}

/// The row of the artifact for this machine: the key equal in every column but `cpu`, the
/// target the machine's, and of the baselines it runs the best one.
pub fn choose<'a>(rows: &'a [Row], want: &Want, machine: &Machine) -> Option<&'a Row> {
    let same = |row: &Row| {
        field(row, "module") == want.module
            && field(row, "engine") == want.engine
            && field(row, "patch_set") == want.patch_set
            && field(row, "compiler") == want.compiler
            && field(row, "settings") == want.settings
            && field(row, "target") == machine.target
    };
    let rank = |row: &Row| machine.baselines.iter().position(|b| *b == field(row, "cpu"));
    rows.iter()
        .filter(|row| same(row))
        .filter_map(|row| rank(row).map(|at| (at, field(row, "digest"), row)))
        .min_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)))
        .map(|(_, _, row)| row)
}

#[cfg(test)]
#[path = "artifact_test.rs"]
mod tests;
