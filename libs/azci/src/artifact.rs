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

/// One feature of a CPU, with the name that each system gives it. The scripts of the install source read this table and
/// `BASELINES` from here (`libs/azci-tools/worker/make-baselines.mjs`), so the flags exist once.
struct Feature {
    /// The flag in `/proc/cpuinfo` on Linux.
    linux: &'static str,
    /// The word in the output of `sysctl machdep.cpu.features machdep.cpu.leaf7_features machdep.cpu.extfeatures` on an Intel Mac.
    mac: &'static str,
    /// The number for `IsProcessorFeaturePresent` on Windows, or 0 when Windows has no call for the feature (the check for a
    /// baseline then leaves the feature out, and the run of the program after the download decides). Only the generator of the
    /// install scripts reads it.
    #[allow(dead_code)]
    windows: u32,
}

static FEATURES: [Feature; 22] = [
    Feature { linux: "sse2", mac: "SSE2", windows: 10 },
    Feature { linux: "pni", mac: "SSE3", windows: 13 },
    Feature { linux: "cx16", mac: "CX16", windows: 14 },
    Feature { linux: "xsave", mac: "XSAVE", windows: 17 },
    Feature { linux: "ssse3", mac: "SSSE3", windows: 36 },
    Feature { linux: "sse4_1", mac: "SSE4.1", windows: 37 },
    Feature { linux: "sse4_2", mac: "SSE4.2", windows: 38 },
    Feature { linux: "avx", mac: "AVX1.0", windows: 39 },
    Feature { linux: "avx2", mac: "AVX2", windows: 40 },
    Feature { linux: "avx512f", mac: "AVX512F", windows: 41 },
    Feature { linux: "popcnt", mac: "POPCNT", windows: 0 },
    Feature { linux: "lahf_lm", mac: "LAHF", windows: 0 },
    Feature { linux: "bmi1", mac: "BMI1", windows: 0 },
    Feature { linux: "bmi2", mac: "BMI2", windows: 0 },
    Feature { linux: "fma", mac: "FMA", windows: 0 },
    Feature { linux: "abm", mac: "LZCNT", windows: 0 },
    Feature { linux: "movbe", mac: "MOVBE", windows: 0 },
    Feature { linux: "f16c", mac: "F16C", windows: 0 },
    Feature { linux: "avx512bw", mac: "AVX512BW", windows: 0 },
    Feature { linux: "avx512cd", mac: "AVX512CD", windows: 0 },
    Feature { linux: "avx512dq", mac: "AVX512DQ", windows: 0 },
    Feature { linux: "avx512vl", mac: "AVX512VL", windows: 0 },
];

/// A named CPU baseline and what a CPU must have to run code compiled for it, as the flags
/// that Linux shows in `/proc/cpuinfo` (each one is a `linux` name of `FEATURES`).
struct Baseline {
    name: &'static str,
    /// `x86_64` or `aarch64`, as `std::env::consts::ARCH` says.
    arch: &'static str,
    needs: &'static [&'static str],
}

/// The baselines the artifacts of the store and the files of the install source are made for. Of one architecture the rows are
/// in order, the best first.
///
/// The three levels of x86_64 are the levels of the x86-64 psABI, which `-C target-cpu=x86-64-v2` (and v3, v4) make rustc and
/// LLVM build for:
/// - `x86-64-v2` is SSE2, SSE3 (`pni`), SSSE3, SSE4.1, SSE4.2, POPCNT, CMPXCHG16B (`cx16`) and LAHF/SAHF (`lahf_lm`). It is the
///   floor: a CPU without one of these takes no file.
/// - `x86-64-v3` is v2 and AVX, AVX2, BMI1, BMI2, F16C, FMA, LZCNT (`abm`), MOVBE and XSAVE.
/// - `x86-64-v4` is v3 and AVX-512 F, BW, CD, DQ and VL.
///
/// `armv8-neon` is Advanced SIMD only, which every 64-bit Arm machine has, so the Apple chips and every armv8.2-a machine
/// and newer take it. It is not called armv8.2-a because the code uses nothing of 8.2.
static BASELINES: [Baseline; 4] = [
    Baseline {
        name: "x86-64-v4",
        arch: "x86_64",
        needs: &[
            "sse2", "pni", "ssse3", "sse4_1", "sse4_2", "popcnt", "cx16", "lahf_lm", "avx", "avx2", "bmi1", "bmi2", "f16c", "fma", "abm", "movbe",
            "xsave", "avx512f", "avx512bw", "avx512cd", "avx512dq", "avx512vl",
        ],
    },
    Baseline {
        name: "x86-64-v3",
        arch: "x86_64",
        needs: &[
            "sse2", "pni", "ssse3", "sse4_1", "sse4_2", "popcnt", "cx16", "lahf_lm", "avx", "avx2", "bmi1", "bmi2", "f16c", "fma", "abm", "movbe",
            "xsave",
        ],
    },
    Baseline { name: "x86-64-v2", arch: "x86_64", needs: &["sse2", "pni", "ssse3", "sse4_1", "sse4_2", "popcnt", "cx16", "lahf_lm"] },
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
        let apple_silicon = target == "aarch64-apple-darwin";
        let has = |flag: &str| apple_silicon || flags.iter().any(|f| f == flag);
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

/// The flags in the text of `/proc/cpuinfo`: the line `flags` on x86 or `Features` on arm, of the first processor that has one.
pub fn flags_of_cpuinfo(text: &str) -> Vec<String> {
    for line in text.lines().take(4096) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if matches!(name.trim(), "flags" | "Features") {
            return value.split_whitespace().map(str::to_string).collect();
        }
    }
    Vec::new()
}

/// The flags in the words that an Intel Mac gives (`sysctl -n machdep.cpu.features machdep.cpu.leaf7_features
/// machdep.cpu.extfeatures`), in the names of Linux. A word of no feature in the table is left out.
pub fn flags_of_sysctl(text: &str) -> Vec<String> {
    text.split_whitespace().filter_map(|word| FEATURES.iter().find(|f| f.mac == word)).map(|f| f.linux.to_string()).collect()
}

/// The flags of the first processor: `/proc/cpuinfo` on Linux, `sysctl` on an Intel Mac. No flags on a system that has neither (an
/// Apple silicon Mac needs no flags).
fn cpu_flags() -> Vec<String> {
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        let asked = std::process::Command::new("sysctl").args(["-n", "machdep.cpu.features", "machdep.cpu.leaf7_features", "machdep.cpu.extfeatures"]).output();
        return asked.map(|out| flags_of_sysctl(&String::from_utf8_lossy(&out.stdout))).unwrap_or_default();
    }
    let Ok(file) = fs::File::open("/proc/cpuinfo") else {
        return Vec::new();
    };
    let lines: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).take(4096).collect();
    flags_of_cpuinfo(&lines.join("\n"))
}

/// The kinds of release file that a machine takes, the best first. A file for x86_64 is made for one baseline, and its kind is the
/// target and the baseline (`x86_64-unknown-linux-musl-x86-64-v3`). The last kind is the target alone: a file that every machine of
/// it runs, which is every arm64 file. A machine that does not tell its CPU asks for the lowest baseline of x86_64 only, and the run
/// of the new file before the swap shows whether it fits.
#[cfg(feature = "mesh")]
pub fn release_kinds(target: &str, baselines: &[&str]) -> Vec<String> {
    let mut kinds = Vec::new();
    if let Some(arch) = target.split('-').next().filter(|arch| *arch == "x86_64") {
        match baselines {
            [] => kinds.extend(BASELINES.iter().rfind(|b| b.arch == arch).map(|b| format!("{target}-{}", b.name))),
            _ => kinds.extend(baselines.iter().map(|b| format!("{target}-{b}"))),
        }
    }
    kinds.push(target.to_string());
    kinds
}

/// The target of a release kind and its baseline: `x86_64-unknown-linux-musl-x86-64-v2` is (`x86_64-unknown-linux-musl`,
/// `Some("x86-64-v2")`), and a target alone is (the target, `None`).
#[cfg(feature = "mesh")]
pub fn split_kind(kind: &str) -> (&str, Option<&'static str>) {
    for baseline in BASELINES.iter().filter(|b| b.arch == "x86_64") {
        if let Some(target) = kind.strip_suffix(baseline.name).and_then(|rest| rest.strip_suffix('-')) {
            return (target, Some(baseline.name));
        }
    }
    (kind, None)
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
