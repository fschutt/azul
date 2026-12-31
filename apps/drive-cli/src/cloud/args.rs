//! The command line of `azdrive cloud`: `--flag value`, `--flag=value` and switches anywhere, `--`
//! ends the flags, `-` alone is a positional argument (stdin). The flags are azcloud's, word for word;
//! the tools side of `azdrive` reads its own flags by its own table ([`crate::tools::args`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use anyhow::{anyhow, Result};
use azul_appkit_config::azlin_config::EndpointFlags;
use azcloud_kit::settings::Flags;

/// Flags that take a value.
pub(super) static VALUE_FLAGS: &[&str] = &[
    "--config",
    "--state-dir",
    "--data-dir",
    "--azlin-home",
    "--profile",
    "--token-url",
    "--s3-url",
    "--meet-url",
    "--relay",
    "--transport",
    "--iroh-node",
    "--iroh-addr",
    "--drive",
    "--tier",
    "--name",
    "--device-name",
    "--code-file",
    "--member",
    "--out",
    "--key",
    "--as-of",
    "--grace-hours",
    "--parallel",
    "--recovery-out",
    "--operator",
    "--storage",
    "--words",
    "--paper",
    "--contacts",
    "--cards-out",
    "--new-device-name",
    "--mail",
    "--as",
    "--invitation",
    "--domain",
    "--host",
];

/// Flags without a value.
pub(super) static SWITCHES: &[&str] = &[
    "--json",
    "--dry-run",
    "--azlin",
    "--yes",
    "--help",
    "-h",
    "--no-refresh",
    "--allow-plain-secrets",
    "--erase-old-versions",
    "--keep",
    "--go-on",
    "--clean",
    "--leave-uploads",
    "--closed",
    "--erase",
    "--end",
    "--lock-others",
];

/// The command line, parsed.
#[derive(Default)]
pub(super) struct Args {
    values: BTreeMap<String, Vec<String>>,
    switches: BTreeSet<String>,
    pub(super) positional: Vec<String>,
}

impl Args {
    /// `--flag value`, `--flag=value` and switches anywhere; `--` ends the
    /// flags; `-` alone is a positional argument (stdin).
    pub(super) fn parse(argv: &[String]) -> Result<Args, String> {
        let mut args = Args::default();
        let mut i = 0;
        let mut only_positional = false;
        while i < argv.len() {
            let arg = argv[i].clone();
            i += 1;
            if only_positional || !arg.starts_with('-') || arg == "-" {
                args.positional.push(arg);
                continue;
            }
            if arg == "--" {
                only_positional = true;
                continue;
            }
            // Every drive is encrypted as it is made: there is no plaintext one to ask for.
            if arg == "--plaintext" {
                return Err(String::from(
                    "--plaintext is gone: every drive is encrypted as it is made",
                ));
            }
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) if name.starts_with("--") => {
                    (name.to_string(), Some(value.to_string()))
                }
                _ => (arg.clone(), None),
            };
            if SWITCHES.contains(&name.as_str()) {
                if inline.is_some() {
                    return Err(format!("{name} takes no value"));
                }
                args.switches.insert(name);
                continue;
            }
            if !VALUE_FLAGS.contains(&name.as_str()) {
                return Err(format!("unknown flag {name}"));
            }
            let value = match inline {
                Some(value) => value,
                None => {
                    let value = argv
                        .get(i)
                        .cloned()
                        .ok_or_else(|| format!("{name} needs a value"))?;
                    i += 1;
                    value
                }
            };
            args.values.entry(name).or_default().push(value);
        }
        Ok(args)
    }

    pub(super) fn value(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .and_then(|v| v.last())
            .map(String::as_str)
    }

    pub(super) fn on(&self, name: &str) -> bool {
        self.switches.contains(name)
    }

    pub(super) fn path(&self, name: &str) -> Option<PathBuf> {
        self.value(name).map(PathBuf::from)
    }

    pub(super) fn string(&self, name: &str) -> Option<String> {
        self.value(name).map(String::from)
    }

    /// The settings' command-line layer.
    pub(super) fn flags(&self) -> Flags {
        Flags {
            endpoints: EndpointFlags {
                profile: self.string("--profile"),
                token: self.string("--token-url"),
                s3: self.string("--s3-url"),
                meet: self.string("--meet-url"),
                relay: self.string("--relay"),
            },
            config: self.path("--config"),
            state_dir: self.path("--state-dir"),
            data_dir: self.path("--data-dir"),
            azlin_home: self.path("--azlin-home"),
            transport: self.string("--transport"),
            iroh_node: self.string("--iroh-node"),
            iroh_addr: self.string("--iroh-addr"),
        }
    }

    /// The command's own arguments (after the command name).
    pub(super) fn rest(&self) -> &[String] {
        self.positional.get(1..).unwrap_or(&[])
    }

    pub(super) fn number<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>> {
        match self.value(name) {
            Some(raw) => raw
                .trim()
                .parse::<T>()
                .map(Some)
                .map_err(|_| anyhow!("{name} {raw:?} is not a number")),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
#[path = "args_test.rs"]
mod args_test;
