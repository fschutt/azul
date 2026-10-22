//! AzCtl's command line and where its azctl comes from - plain Rust, no azul types.
//!
//! The switches: azul-appkit's (`--screen`, `--size`, `--theme`, `--mode`, `--shot`,
//! `--data-dir`, ...) plus AzCtl's own `--azctl <path>` (the azctl binary to drive) and
//! `--env <dev|trial|live>` (the environment for this run), taken out before the kit parses
//! the rest (azul-maps' pattern).
//!
//! The azctl binary, first match wins ([`find_azctl`]): `--azctl`, else `AZCTL_BIN`, else the
//! path set on the Settings page, else `azctl` beside the AzCtl executable (its folder, or an app
//! bundle's `Contents/Resources`; never AzCtl itself on a case-blind disk), else `azctl` on
//! `PATH`, else the azul-apps repository's own build - `iso/target/release/azctl`, then
//! `iso/target/debug/azctl` - where the repository is the folder holding `iso/PLAN.md` above the
//! AzCtl executable or the current folder.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use azul_appkit::{args::help, AppArgs};

/// The environments azctl knows.
pub const ENVS: [&str; 3] = ["dev", "trial", "live"];

/// The variable naming the azctl binary.
pub const AZCTL_VAR: &str = "AZCTL_BIN";

/// The settings key of the azctl binary set on the Settings page.
pub const AZCTL_KEY: &str = "azctl";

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
    let mut text = help(&crate::SPEC);
    text.push_str(
        "\nAZCTL:\n    --azctl <PATH>           The azctl binary to drive (else AZCTL_BIN, else azctl \
         on\n                             PATH, else the repository's iso/target/{release,debug}/\
         azctl)\n    --env <ENV>              dev | trial | live for this run (else the setting, \
         else\n                             azctl's default environment)\n",
    );
    text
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
    let argv: Vec<String> = argv.into_iter().map(Into::into).collect();
    if argv.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(Args {
            help: true,
            ..Args::default()
        });
    }
    let mut azctl = None;
    let mut env = None;
    let mut rest = Vec::with_capacity(argv.len());
    let mut it = argv.into_iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n == "--azctl" || n == "--env" => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        match name.as_str() {
            "--azctl" => {
                let value = match inline {
                    Some(v) => v,
                    None => it.next().unwrap_or_default(),
                };
                if value.trim().is_empty() {
                    return Err("--azctl needs the path of an azctl binary".to_string());
                }
                azctl = Some(PathBuf::from(value));
            }
            "--env" => {
                let value = match inline {
                    Some(v) => v,
                    None => it.next().unwrap_or_default(),
                };
                let value = value.trim().to_string();
                if !ENVS.contains(&value.as_str()) {
                    return Err(format!(
                        "--env: expected {}, got {value:?}",
                        ENVS.join(" | ")
                    ));
                }
                env = Some(value);
            }
            _ => rest.push(arg),
        }
    }
    Ok(Args {
        azctl,
        env,
        help: false,
        kit: AppArgs::parse(&crate::SPEC, rest)?,
    })
}

/// Which rule found the azctl binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// `--azctl`.
    Flag,
    /// `AZCTL_BIN`.
    EnvVar,
    /// The path set on the Settings page.
    Setting,
    /// `azctl` beside the AzCtl executable ([`beside_candidates`]).
    Beside,
    /// `azctl` on `PATH`.
    Path,
    /// The azul-apps repository's build (`iso/target/{release,debug}/azctl`).
    Repo,
    /// None of them.
    None,
}

impl Rule {
    /// The rule's word on the page: a key of the resources.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Rule::Flag => "azctl-rule-flag",
            Rule::EnvVar => "azctl-rule-env-var",
            Rule::Setting => "azctl-rule-setting",
            Rule::Beside => "azctl-rule-beside",
            Rule::Path => "azctl-rule-path",
            Rule::Repo => "azctl-rule-repo",
            Rule::None => "azctl-rule-none",
        }
    }

    /// The rule's word in `AZCTL_AZCTL` (the scripts read it).
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Rule::Flag => "the --azctl switch",
            Rule::EnvVar => "the AZCTL_BIN variable",
            Rule::Setting => "the path set on the Settings page",
            Rule::Beside => "next to AzCtl",
            Rule::Path => "azctl on PATH",
            Rule::Repo => "the repository's own build (iso/target)",
            Rule::None => {
                "not found: AzCtl looked next to itself, on PATH and in this repository's build; \
                 set its path on the Settings page"
            }
        }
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
    /// The path set on the Settings page.
    pub setting: Option<&'a Path>,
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
    let mut at = Some(start);
    while let Some(dir) = at {
        if exists(&dir.join("iso").join("PLAN.md")) {
            return Some(dir.to_path_buf());
        }
        at = dir.parent();
    }
    None
}

/// Where azctl may lie beside AzCtl (`exe`): AzCtl's own folder - unless AzCtl's name is azctl's
/// but for case, which on macOS and Windows makes that file AzCtl itself - and an app bundle's
/// `Contents/Resources`.
#[must_use]
pub fn beside_candidates(exe: &Path) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase());
    let mut out = Vec::new();
    if stem(exe) != stem(Path::new(AZCTL_NAME)) {
        out.push(dir.join(AZCTL_NAME));
    }
    if let Some(contents) = dir.parent() {
        out.push(contents.join("Resources").join(AZCTL_NAME));
    }
    out
}

/// The azctl binary by the rules above; `is_file` says whether a path is a file.
#[must_use]
pub fn find_azctl(inputs: &LookupInputs<'_>, is_file: &dyn Fn(&Path) -> bool) -> Lookup {
    let mut tried = Vec::new();
    if let Some(flag) = inputs.flag {
        tried.push(flag.to_path_buf());
        return Lookup {
            path: Some(flag.to_path_buf()),
            rule: Rule::Flag,
            tried,
        };
    }
    if let Some(var) = inputs.env_var.map(str::trim).filter(|v| !v.is_empty()) {
        tried.push(PathBuf::from(var));
        return Lookup {
            path: Some(PathBuf::from(var)),
            rule: Rule::EnvVar,
            tried,
        };
    }
    if let Some(setting) = inputs.setting.filter(|p| !p.as_os_str().is_empty()) {
        tried.push(setting.to_path_buf());
        if is_file(setting) {
            return Lookup {
                path: Some(setting.to_path_buf()),
                rule: Rule::Setting,
                tried,
            };
        }
    }
    for beside in inputs.exe.map(beside_candidates).unwrap_or_default() {
        tried.push(beside.clone());
        if is_file(&beside) {
            return Lookup {
                path: Some(beside),
                rule: Rule::Beside,
                tried,
            };
        }
    }
    if let Some(path_var) = inputs.path_var {
        for dir in std::env::split_paths(path_var) {
            let candidate = dir.join(AZCTL_NAME);
            tried.push(candidate.clone());
            if is_file(&candidate) {
                return Lookup {
                    path: Some(candidate),
                    rule: Rule::Path,
                    tried,
                };
            }
        }
    }
    let starts = [inputs.exe, inputs.cwd];
    let mut roots: Vec<PathBuf> = Vec::new();
    for start in starts.into_iter().flatten() {
        if let Some(root) = repo_root(start, &|p: &Path| is_file(p)) {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    for root in roots {
        for profile in ["release", "debug"] {
            let candidate = root.join("iso").join("target").join(profile).join(AZCTL_NAME);
            tried.push(candidate.clone());
            if is_file(&candidate) {
                return Lookup {
                    path: Some(candidate),
                    rule: Rule::Repo,
                    tried,
                };
            }
        }
    }
    Lookup {
        path: None,
        rule: Rule::None,
        tried,
    }
}

/// [`find_azctl`] on this machine; `setting` is the path set on the Settings page.
#[must_use]
pub fn lookup_now(flag: Option<&Path>, setting: Option<&Path>) -> Lookup {
    let env_var = std::env::var(AZCTL_VAR).ok();
    let path_var = std::env::var_os("PATH");
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    find_azctl(
        &LookupInputs {
            flag,
            env_var: env_var.as_deref(),
            setting,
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
