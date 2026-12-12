//! Flags that are added to the compile of named crates, at run time and without a change of the manifest.
//!
//! `AZCI_RUSTC_FLAGS` names them: `crate=flag,flag;crate=flag`. A flag has no comma and no space, so `-C opt-level=2` is
//! written `-Copt-level=2`. The flags come after the ones cargo passed, and rustc takes the last of two equal options.
//! A flag that starts with `-Z` needs the compiler to allow it: the child then runs with `RUSTC_BOOTSTRAP=1`.
//!
//! `AZCI_RUSTC_STDERR_DIR` names a folder. For a crate that got flags, the lines of `-Ztime-passes` (they start with `time:`) are
//! also written there (`<crate>.<pid>.stderr`, at most 4 MiB).
//!
//! The crate `*` is every crate. The word `!lto` is no flag: it drops the `-C lto` flags of the call, for a compiler that
//! refuses LTO (`without_lto`).
//!
//! A spec that is too long, a flag that is not valid and a flag that would change where the compiler writes or what it
//! compiles are not applied. Each is told on stderr once per call. The build goes on.

use std::path::PathBuf;

/// The longest spec read, in bytes.
pub const MOST_SPEC_BYTES: usize = 4096;
/// The most flags added to one crate.
pub const MOST_FLAGS: usize = 32;
/// The longest flag, in bytes.
pub const MOST_FLAG_BYTES: usize = 200;

/// Flags that name an output, an input or the crate itself: cargo owns them.
static FORBIDDEN: [&str; 12] = [
    "--out-dir",
    "--emit",
    "--crate-name",
    "--crate-type",
    "--extern",
    "--target",
    "--sysroot",
    "--print",
    "--error-format",
    "--json",
    "--cfg",
    "--test",
];

/// What was added to one compile.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Added {
    pub flags: Vec<String>,
    /// A `-Z` flag is among them.
    pub bootstrap: bool,
    /// The `-C lto` flags of the call are dropped (`!lto`).
    pub drop_lto: bool,
    /// Where the lines of `-Ztime-passes` are also written.
    pub stderr_dir: Option<PathBuf>,
    /// What was not applied, and why.
    pub notes: Vec<String>,
}

impl Added {
    /// The flags for the compile `rest` (the arguments after the compiler), from the environment.
    pub fn from_env(rest: &[String]) -> Added {
        let spec = std::env::var("AZCI_RUSTC_FLAGS").unwrap_or_default();
        let dir = std::env::var("AZCI_RUSTC_STDERR_DIR").ok().filter(|d| !d.is_empty()).map(PathBuf::from);
        let mut added = for_crate(&spec, crate_of(rest).as_deref().unwrap_or(""));
        if !added.flags.is_empty() {
            added.stderr_dir = dir;
        }
        added
    }

    /// The text for the key of a cache: the same compile with other flags is another entry.
    pub fn key_text(&self) -> String {
        let mut text: String = self.flags.iter().map(|f| format!("added {f}\n")).collect();
        if self.drop_lto {
            text.push_str("dropped lto\n");
        }
        text
    }
}

/// The arguments without the `-C lto` flags: `-C lto`, `-C lto=thin`, `-Clto`, `-Clto=fat` and `--codegen lto`.
pub fn without_lto(rest: &[String]) -> Vec<String> {
    let is_lto = |word: &str| word == "lto" || word.starts_with("lto=");
    let mut kept = Vec::with_capacity(rest.len());
    let mut at = 0;
    while at < rest.len() {
        let word = &rest[at];
        let together = word.strip_prefix("-Clto").or_else(|| word.strip_prefix("--codegen=lto")).is_some_and(|tail| tail.is_empty() || tail.starts_with('='));
        if together {
            at += 1;
        } else if (word == "-C" || word == "--codegen") && rest.get(at + 1).is_some_and(|next| is_lto(next)) {
            at += 2;
        } else {
            kept.push(word.clone());
            at += 1;
        }
    }
    kept
}

/// The call with the `-C lto` flags dropped, when `AZCI_RUSTC_FLAGS` says `!lto` for its crate. `None`: it is left as it is.
/// `call` is the compiler and its arguments.
pub fn dropped_lto(call: &[String]) -> Option<Vec<String>> {
    let added = Added::from_env(call.get(1..)?);
    dropped_lto_of(call, &added)
}

/// `dropped_lto` for flags that are given.
pub fn dropped_lto_of(call: &[String], added: &Added) -> Option<Vec<String>> {
    let (program, rest) = call.split_first()?;
    if !added.drop_lto {
        return None;
    }
    let mut changed = vec![program.clone()];
    changed.extend(without_lto(rest));
    Some(changed)
}

/// The name after `--crate-name`.
pub fn crate_of(rest: &[String]) -> Option<String> {
    let at = rest.iter().position(|a| a == "--crate-name")?;
    rest.get(at + 1).cloned()
}

/// A crate name as cargo writes it.
fn name_ok(name: &str) -> bool {
    name == "*"
        || (!name.is_empty() && name.len() <= 100 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Why a flag is not applied, or `None`.
pub fn refused(flag: &str) -> Option<String> {
    if !flag.starts_with('-') || flag == "-" {
        return Some(format!("`{}` is no flag", shown(flag)));
    }
    if flag.len() > MOST_FLAG_BYTES {
        return Some(format!("a flag of {} bytes (at most {MOST_FLAG_BYTES})", flag.len()));
    }
    if flag.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some(format!("`{}` has a space or a control character", shown(flag)));
    }
    let head = flag.split('=').next().unwrap_or(flag);
    // `-o <file>` and `-L <dir>` may be written together with their value
    let short = flag.starts_with("-o") || flag.starts_with("-L");
    if short || FORBIDDEN.contains(&head) {
        return Some(format!("`{}` names an output or an input, which cargo owns", shown(flag)));
    }
    None
}

fn shown(flag: &str) -> String {
    flag.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// The flags of `crate_name` in `spec`.
pub fn for_crate(spec: &str, crate_name: &str) -> Added {
    let mut added = Added::default();
    if spec.trim().is_empty() || crate_name.is_empty() {
        return added;
    }
    let spec = if spec.len() > MOST_SPEC_BYTES {
        added.notes.push(format!("the spec is {} bytes: only the first {MOST_SPEC_BYTES} are read", spec.len()));
        let mut end = MOST_SPEC_BYTES;
        while !spec.is_char_boundary(end) {
            end -= 1;
        }
        &spec[..end]
    } else {
        spec
    };
    for part in spec.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, flags)) = part.split_once('=') else {
            added.notes.push(format!("`{}` is no crate=flags", shown(part)));
            continue;
        };
        let name = name.trim();
        if !name_ok(name) {
            added.notes.push(format!("`{}` is no crate name", shown(name)));
            continue;
        }
        if name != crate_name && name != "*" {
            continue;
        }
        for flag in flags.split(',').map(str::trim).filter(|f| !f.is_empty()) {
            if flag == "!lto" {
                added.drop_lto = true;
                continue;
            }
            if added.flags.len() >= MOST_FLAGS {
                added.notes.push(format!("more than {MOST_FLAGS} flags for {name}: the rest is not applied"));
                break;
            }
            match refused(flag) {
                Some(why) => added.notes.push(format!("{name}: {why}")),
                None => added.flags.push(flag.to_string()),
            }
        }
    }
    added.bootstrap = added.flags.iter().any(|f| f.starts_with("-Z"));
    added
}

#[cfg(test)]
#[path = "rustc_flags_test.rs"]
mod tests;
