//! AzCtl's command line and where its azctl comes from - plain Rust, no azul types.
//!
//! The switches: azul-appkit's (`--screen`, `--size`, `--theme`, `--mode`, `--shot`,
//! `--data-dir`, ...) plus AzCtl's own `--azctl <path>` (the azctl binary to drive) and
//! `--env <dev|trial|live>` (the environment for this run), taken out before the kit parses
//! the rest (azul-maps' pattern).
//!
//! The azctl binary, first match wins ([`find_azctl`]): `--azctl`, else `AZCTL_BIN`, else
//! `azctl` on `PATH`, else the azul-apps repository's own build - `iso/target/release/azctl`,
//! then `iso/target/debug/azctl` - where the repository is the folder holding `iso/PLAN.md`
//! above the AzCtl executable or the current folder.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use azul_appkit::AppArgs;

/// The environments azctl knows.
pub const ENVS: [&str; 3] = ["dev", "trial", "live"];

/// The variable naming the azctl binary.
pub const AZCTL_VAR: &str = "AZCTL_BIN";

/// azctl's file name on this platform.
pub const AZCTL_NAME: &str = if cfg!(windows) { "azctl.exe" } else { "azctl" };

/// What the command line asked for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Args {
    /// `--azctl <path>`.
    pub azctl: Option<PathBuf>,
    /// `--env <dev|trial|live>`.
    pub env: Option<String>,
    /// `-h` / `--help`.
    pub help: bool,
    /// azul-appkit's switches.
    pub kit: AppArgs,
}

/// The usage text: appkit's, then AzCtl's own switches.
#[must_use]
pub fn usage() -> String {
    todo!()
}

/// Reads `argv` (without the program name).
///
/// # Errors
/// What is wrong with the command line.
pub fn parse<I, S>(argv: I) -> Result<Args, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let _ = argv.into_iter().map(Into::into).collect::<Vec<String>>();
    todo!()
}

/// Which rule found the azctl binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// `--azctl`.
    Flag,
    /// `AZCTL_BIN`.
    EnvVar,
    /// `azctl` on `PATH`.
    Path,
    /// The azul-apps repository's build (`iso/target/{release,debug}/azctl`).
    Repo,
    /// None of them.
    None,
}

impl Rule {
    /// What the Settings page says about the rule.
    #[must_use]
    pub fn describe(self) -> &'static str {
        todo!()
    }
}

/// The lookup's answer: the binary (if any), the rule that found it, every place tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub path: Option<PathBuf>,
    pub rule: Rule,
    pub tried: Vec<PathBuf>,
}

/// What the lookup reads, handed in so the rules are tested without the machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct LookupInputs<'a> {
    /// `--azctl`.
    pub flag: Option<&'a Path>,
    /// `AZCTL_BIN`.
    pub env_var: Option<&'a str>,
    /// `PATH`.
    pub path_var: Option<&'a OsStr>,
    /// The AzCtl executable.
    pub exe: Option<&'a Path>,
    /// The current folder.
    pub cwd: Option<&'a Path>,
}

/// The folder holding `iso/PLAN.md` at or above `start` (the azul-apps repository).
#[must_use]
pub fn repo_root(start: &Path, exists: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let _ = (start, exists);
    todo!()
}

/// The azctl binary by the rules above; `is_file` says whether a path is a file.
#[must_use]
pub fn find_azctl(inputs: &LookupInputs<'_>, is_file: &dyn Fn(&Path) -> bool) -> Lookup {
    let _ = (inputs, is_file);
    todo!()
}

/// [`find_azctl`] on this machine.
#[must_use]
pub fn lookup_now(flag: Option<&Path>) -> Lookup {
    let env_var = std::env::var(AZCTL_VAR).ok();
    let path_var = std::env::var_os("PATH");
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    find_azctl(
        &LookupInputs {
            flag,
            env_var: env_var.as_deref(),
            path_var: path_var.as_deref(),
            exe: exe.as_deref(),
            cwd: cwd.as_deref(),
        },
        &|p: &Path| p.is_file(),
    )
}

#[cfg(test)]
#[path = "tests/args_tests.rs"]
mod tests;
