//! The peak memory and the time of every rustc call. With `AZCI_RUSTC_MEASURE=<file>` the compiler
//! wrapper appends one JSON line to the file for each compile: the crate, its kind, the profile, the
//! flags that matter for memory, the files of the crates it reads (`--extern`), when it started and how
//! long it took, and `ru_maxrss` of the compiler. The wrapper does not change what rustc is given.
//!
//! The peak comes from the system's `time` program (`/usr/bin/time -f %M` on Linux, `-l` on macOS), which
//! reports the `wait4` figure of the child. That figure is the largest process of the call: the compiler,
//! or the linker it starts, if that is bigger. Without a `time` program the lines have no peak and say so.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

use crate::rustc_cache::items_of;

/// What a command line of rustc says about the compile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Describe {
    pub crate_name: String,
    /// `lib`, `rlib`, `bin`, `proc-macro`, `cdylib`, `staticlib`, several joined by a comma, `build-script`
    /// for the build script of a package, `test` for a test harness.
    pub kind: String,
    /// The folder name of the cargo profile: `debug`, `release`, `e2e-dll`, ...
    pub profile: String,
    pub target: String,
    pub opt_level: String,
    pub debuginfo: String,
    pub lto: String,
    pub codegen_units: String,
    pub emit: String,
    /// `-C extra-filename`: with the crate name it names the files this call writes.
    pub extra: String,
    /// The files of the crates it reads, without the folder and the extension (`libserde-0a1b2c3d`).
    pub externs: Vec<String>,
}

/// The cargo profile, from the folder rustc writes to: `target/<profile>/deps`, `target/<triple>/<profile>/deps`
/// or the folder of a build script (`.../<profile>/build/<package>-<hash>`).
pub fn profile_of(out_dir: &str) -> String {
    let parts: Vec<&str> = out_dir.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    for (i, part) in parts.iter().enumerate().rev() {
        if i > 0 && matches!(*part, "deps" | "build" | "examples") {
            return parts[i - 1].to_string();
        }
    }
    String::new()
}

fn stem(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(name, _)| name).to_string()
}

/// Reads a command line of rustc (the arguments after the compiler). `None`: it is no compile of a crate
/// (`-vV`, `--print`).
pub fn describe(args: &[String]) -> Option<Describe> {
    let items = items_of(args).ok()?;
    let mut d = Describe::default();
    let (mut types, mut out_dir) = (Vec::new(), String::new());
    let mut test = false;
    for item in &items {
        let value = item.value.as_deref().unwrap_or("");
        match item.flag.as_str() {
            "--crate-name" => d.crate_name = value.to_string(),
            "--crate-type" => types.extend(value.split(',').map(str::to_string)),
            "--emit" => d.emit = value.to_string(),
            "--out-dir" => out_dir = value.to_string(),
            "--target" => d.target = value.to_string(),
            "--test" => test = true,
            "--print" => return None,
            "--extern" => {
                if let Some((_, path)) = value.split_once('=') {
                    d.externs.push(stem(path));
                }
            }
            "-C" | "--codegen" => match value.split_once('=') {
                Some(("opt-level", v)) => d.opt_level = v.to_string(),
                Some(("debuginfo", v)) => d.debuginfo = v.to_string(),
                Some(("lto", v)) => d.lto = v.to_string(),
                Some(("codegen-units", v)) => d.codegen_units = v.to_string(),
                Some(("extra-filename", v)) => d.extra = v.to_string(),
                None if value == "lto" => d.lto = "yes".to_string(),
                _ => {}
            },
            _ => {}
        }
    }
    if d.crate_name.is_empty() {
        return None;
    }
    d.profile = profile_of(&out_dir);
    d.kind = if d.crate_name == "build_script_build" {
        "build-script".to_string()
    } else if test {
        "test".to_string()
    } else {
        types.join(",")
    };
    d.externs.sort();
    d.externs.dedup();
    Some(d)
}

/// The peak resident set, in kilobytes, from what `time` wrote. Linux (`-f %M`): a number on the last line,
/// after a line `Command exited with non-zero status N` if the program failed. macOS (`-l`): a line
/// `<bytes>  maximum resident set size`.
pub fn parse_peak_kb(text: &str, mac: bool) -> Option<u64> {
    if mac {
        let line = text.lines().find(|l| l.contains("maximum resident set size"))?;
        let bytes: u64 = line.split_whitespace().next()?.parse().ok()?;
        return Some(bytes / 1024);
    }
    text.lines().rev().map(str::trim).find(|l| !l.is_empty())?.parse().ok()
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// One measured compile: made before the compiler starts, finished when it is done.
pub struct Plan {
    file: PathBuf,
    time_file: PathBuf,
    time_program: Option<PathBuf>,
    mac: bool,
    describe: Describe,
    env: Vec<(String, String)>,
    added: Vec<String>,
    started: Instant,
    start_ms: u128,
}

impl Plan {
    /// A plan for the call `rest` (the arguments after the compiler), if `AZCI_RUSTC_MEASURE` names a file and the
    /// call compiles a crate.
    pub fn from_env(rest: &[String]) -> Option<Plan> {
        let file = std::env::var("AZCI_RUSTC_MEASURE").ok().filter(|f| !f.is_empty() && f != "0" && f != "off")?;
        let program = std::env::var("AZCI_TIME_PROGRAM")
            .ok()
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from("/usr/bin/time")).filter(|p| p.exists()));
        Plan::new(rest, Path::new(&file), program, crate::environment::variables())
    }

    pub fn new(rest: &[String], file: &Path, time_program: Option<PathBuf>, env: Vec<(String, String)>) -> Option<Plan> {
        let describe = describe(rest)?;
        let time_file = file.with_extension(format!("time{}", std::process::id()));
        Some(Plan {
            file: file.to_path_buf(),
            time_file,
            time_program,
            mac: cfg!(target_os = "macos"),
            describe,
            env,
            added: Vec::new(),
            started: Instant::now(),
            start_ms: now_ms(),
        })
    }

    /// The command to start: the compiler, behind `time` when there is one.
    pub fn command(&self, program: &str, rest: &[String], extra: &[String]) -> Command {
        let mut command = match &self.time_program {
            Some(time) => {
                let mut c = Command::new(time);
                if self.mac {
                    c.arg("-l");
                } else {
                    c.args(["-f", "%M"]);
                }
                c.arg("-o").arg(&self.time_file).arg(program);
                c
            }
            None => Command::new(program),
        };
        command.args(rest).args(extra);
        command
    }

    /// The flags added to this call at run time (see `rustc_flags.rs`): they go into the line.
    pub fn added(&mut self, flags: &[String]) {
        self.added = flags.to_vec();
    }

    fn variable(&self, name: &str) -> Option<String> {
        self.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    /// The line for the file.
    pub fn record(&self, exit: u8, peak_kb: Option<u64>) -> Value {
        let d = &self.describe;
        json!({
            "v": 1,
            "start_ms": self.start_ms as u64,
            "wall_ms": self.started.elapsed().as_millis() as u64,
            "crate": d.crate_name,
            "kind": d.kind,
            "profile": d.profile,
            "target": d.target,
            "opt": d.opt_level,
            "debuginfo": d.debuginfo,
            "lto": d.lto,
            "cgu": d.codegen_units,
            "emit": d.emit,
            "extra": d.extra,
            "externs": d.externs,
            "package": self.variable("CARGO_PKG_NAME"),
            "version": self.variable("CARGO_PKG_VERSION"),
            "primary": self.variable("CARGO_PRIMARY_PACKAGE").is_some(),
            "job": self.variable("GITHUB_JOB"),
            "label": self.variable("AZCI_MEASURE_LABEL"),
            "maxrss_kb": peak_kb,
            "peak": if self.time_program.is_some() { "time" } else { "none: no time program" },
            "added": self.added,
            "exit": exit,
            "pid": std::process::id(),
        })
    }

    /// Reads what `time` wrote and appends the line. A file that cannot be written is told on stderr, once
    /// per call, and the build goes on.
    pub fn finish(self, exit: u8) {
        let peak = if self.time_program.is_some() {
            fs::read_to_string(&self.time_file).ok().and_then(|text| parse_peak_kb(&text, self.mac))
        } else {
            None
        };
        let _ = fs::remove_file(&self.time_file);
        let line = self.record(exit, peak).to_string();
        if let Some(parent) = self.file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let written = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
            .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()));
        if let Err(why) = written {
            eprintln!("AzCI: measure: {}: {why}", self.file.display());
        }
    }
}

#[cfg(test)]
#[path = "rustc_measure_test.rs"]
mod tests;
