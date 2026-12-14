//! The program that runs the guest of a job. Everything of AzCI that starts the engine or asks it something goes through
//! [`Runtime`]. There is one engine today, the `wasmer` command line in a child process of its own ([`WasmerChild`]). Another one,
//! Wasmer linked into this program and started as `azci __run <job>` in a child of its own, takes the place of [`Runtime::command`]
//! and nothing else of AzCI changes: the supervisor still has a process to watch, to kill and to measure, and the relays still read
//! its two streams.
//!
//! The name of the trait is not `Engine`: that is the choice of backend of a job (`job::Engine`, Cranelift, Singlepass, LLVM, V8).

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// What AzCI needs of the engine.
pub trait Runtime {
    /// What the engine says about itself, what `--version` prints (`wasmer 7.6.0`). `None` when it does not run.
    fn version(&self) -> Option<String>;
    /// Whether the engine knows a feature of its command line, by the name of the feature (`napi`). An error says why not.
    fn has(&self, feature: &str) -> Result<bool, String>;
    /// The process that runs the guest with these arguments (`run ...`, `package build ...`). The caller sets its streams and
    /// its environment and starts it.
    fn command(&self, args: &[String]) -> Command;
    /// The file of the engine, where its patch set and its cache of compiled modules are looked up beside it.
    fn program(&self) -> &Path;
}

/// The `wasmer` command line, started as a child process for each run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmerChild {
    program: PathBuf,
}

impl WasmerChild {
    pub fn new(program: impl Into<PathBuf>) -> WasmerChild {
        WasmerChild { program: program.into() }
    }
}

impl Runtime for WasmerChild {
    fn version(&self) -> Option<String> {
        let out = Command::new(&self.program)
            .arg("--version")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn has(&self, feature: &str) -> Result<bool, String> {
        match feature {
            "napi" => {
                let out = Command::new(&self.program)
                    .args(["run", "--help"])
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|e| format!("{}: {e}", self.program.display()))?;
                Ok(String::from_utf8_lossy(&out.stdout).contains("experimental-napi"))
            }
            other => Err(format!("unknown engine feature {other:?}")),
        }
    }

    fn command(&self, args: &[String]) -> Command {
        let mut command = Command::new(&self.program);
        command.args(args);
        command
    }

    fn program(&self) -> &Path {
        &self.program
    }
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod tests;
