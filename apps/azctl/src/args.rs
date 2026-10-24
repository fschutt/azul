//! AzCtl's command line - plain Rust, no azul types.
//!
//! The switches: azul-appkit's (`--screen`, `--size`, `--theme`, `--mode`, `--shot`,
//! `--data-dir`, ...) plus AzCtl's own `--env <dev|trial|live>` (the environment for this run),
//! taken out before the kit parses the rest (azul-maps' pattern).
//!
//! AzCtl links azctl, so there is no azctl binary to find. `AzCtl --cli <azctl arguments>`
//! ([`cli_args`]) runs one azctl command without a window: the commands AzCtl runs start AzCtl
//! that way for what must outlive them (the local environment's servers, the scheduled jobs).

use azul_appkit::{args::help, AppArgs};

/// The environments azctl knows.
pub const ENVS: [&str; 3] = ["dev", "trial", "live"];

/// The first argument that makes AzCtl run one azctl command instead of opening its window.
pub const CLI_SWITCH: &str = "--cli";

/// What the command line asked for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Args {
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
        "\nAZCTL:\n    --env <ENV>              dev | trial | live for this run (else the setting, \
         else\n                             dev)\n    --cli <ARGS>...          One azctl command \
         without a window (the first switch only)\n",
    );
    text
}

/// The azctl arguments of `AzCtl --cli <args>` (`argv` with the program name), `None` for a
/// window. Only the first argument counts: a window's switches never turn into a command.
#[must_use]
pub fn cli_args(argv: &[String]) -> Option<Vec<String>> {
    match argv.get(1) {
        Some(first) if first == CLI_SWITCH => Some(argv[2..].to_vec()),
        _ => None,
    }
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
    let mut env = None;
    let mut rest = Vec::with_capacity(argv.len());
    let mut it = argv.into_iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n == "--env" => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        if name == "--env" {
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
        } else {
            rest.push(arg);
        }
    }
    Ok(Args {
        env,
        help: false,
        kit: AppArgs::parse(&crate::SPEC, rest)?,
    })
}

#[cfg(test)]
#[path = "tests/args_tests.rs"]
mod tests;
