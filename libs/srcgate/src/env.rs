//! What code does with the environment of its process: the rules that `tests/env_gate.rs` (the engine and its tools) and
//! `tests/env_members_gate.rs` (every other package) share.

use crate::{find::Located, gate::Rule};

/// The names of the rules, as a finding shows them.
pub const READ: &str = "env-read";
pub const WRITE: &str = "env-write";
pub const DIR: &str = "env-dir";
pub const MAKER: &str = "process-env";

/// `env::var`, `env::var_os`, `env::vars` and `env::vars_os`: a call, a function value or an import.
#[must_use]
pub fn reads() -> Rule {
    Rule::new(
        READ,
        env_reads,
        &[
            "let a = std::env::var(\"X\");",
            "let b = std::env::var_os(\"X\");",
            "let c = std::env::vars();",
            "let d = std::env::vars_os();",
            "let e = [\"a\"].iter().map(std::env::var);",
            "use std::env::var;",
            "use std::env::{args, var_os};",
            "use std::env::{args, var_os as get};",
        ],
        &[
            "let v = env.var(\"X\");",
            "let var = |n: &str| None::<String>; var(\"X\");",
            "let a = std::env::args();",
            "let v = map.var_os(\"X\");",
            "let e = std::env::VarError::NotPresent;",
            "use std::env::{args, current_dir};",
            "use std::env::{args as var};",
            "let n = env!(\"CARGO_PKG_NAME\");",
            "let v = azul_css::env::NoEnv.var(\"X\");",
        ],
    )
}

/// `env::set_var` and `env::remove_var`.
#[must_use]
pub fn writes() -> Rule {
    Rule::new(
        WRITE,
        env_writes,
        &[
            "unsafe { std::env::set_var(\"X\", \"1\"); }",
            "unsafe { std::env::remove_var(\"X\"); }",
            "let f = std::env::set_var;",
            "use std::env::{remove_var, args};",
        ],
        &[
            "let mut m = Map::new(); m.set_var(\"X\", \"1\");",
            "custom::set_var(\"X\");",
            "fn set_var(name: &str) {}",
        ],
    )
}

/// `env::temp_dir`, `env::home_dir` and the crate `dirs`, which read variables such as `HOME` inside.
#[must_use]
pub fn folders() -> Rule {
    Rule::new(
        DIR,
        env_dirs,
        &[
            "let t = std::env::temp_dir();",
            "let h = std::env::home_dir();",
            "let c = dirs::config_dir();",
            "let c = Some(1).or_else(dirs::cache_dir);",
            "use dirs::{config_dir, home_dir};",
            "use std::env::{temp_dir};",
        ],
        &[
            "let t = scratch.temp_dir();",
            "let d = std::env::current_dir();",
            "let c = std::env::current_exe();",
            "let dirs = vec![1]; dirs.len();",
            "use dirs;",
        ],
    )
}

/// `ProcessEnv::new()`, `default()` and `of_a_tool()`: a reader of the live environment, made where a question is asked.
#[must_use]
pub fn readers() -> Rule {
    Rule::new(
        MAKER,
        process_env_makers,
        &[
            "let e = ProcessEnv::new();",
            "let e = crate::env::ProcessEnv::new();",
            "let e = &azul_dll::env::ProcessEnv::default();",
            "Self::from_lookup(&crate::env::ProcessEnv::of_a_tool())",
            "Self::from_lookup(&crate::env::ProcessEnv::new())",
        ],
        &[
            "let e = Self::new();",
            "let e = MapEnv::new();",
            "let e = ProcessEnvironment::new();",
            "impl ProcessEnv { pub fn new() -> Self { Self {} } }",
            "let e = ProcessEnv;",
            "let n = ProcessEnv::NAME;",
        ],
    )
}

/// Whether the tokens before index `i` are `env ::`.
fn after_env(t: &[Located], i: usize) -> bool {
    i >= 3
        && t[i - 1].tok.is_punct(':')
        && t[i - 2].tok.is_punct(':')
        && t[i - 3].tok.is_ident("env")
}

/// Every use of a member of the module `env` that is one of `names`: `env::name` (a call, a
/// function value or an import) and the names inside `env::{.., name, ..}`.
fn env_members(t: &[Located], names: &[&str]) -> Vec<usize> {
    let mut found = Vec::new();
    for (i, x) in t.iter().enumerate() {
        if x.tok.ident().is_some_and(|n| names.contains(&n)) && after_env(t, i) {
            found.push(x.line);
        }
        // `env::{a, b as c, d}`: the names at the top level of the group
        if x.tok.is_punct('{') && after_env(t, i) {
            let mut depth = 1;
            let mut j = i + 1;
            while j < t.len() && depth > 0 {
                if t[j].tok.is_punct('{') {
                    depth += 1;
                } else if t[j].tok.is_punct('}') {
                    depth -= 1;
                } else if depth == 1 && t[j].tok.ident().is_some_and(|n| names.contains(&n)) {
                    // not the alias after `as`
                    let aliased = j >= 1 && t[j - 1].tok.is_ident("as");
                    if !aliased {
                        found.push(t[j].line);
                    }
                }
                j += 1;
            }
        }
    }
    found
}

fn env_reads(t: &[Located]) -> Vec<usize> {
    env_members(t, &["var", "var_os", "vars", "vars_os"])
}

fn env_writes(t: &[Located]) -> Vec<usize> {
    env_members(t, &["set_var", "remove_var"])
}

/// `env::temp_dir`, `env::home_dir` and every member of the `dirs` crate: `dirs::config_dir` and
/// the names inside `dirs::{..}`.
fn env_dirs(t: &[Located]) -> Vec<usize> {
    let mut found = env_members(t, &["temp_dir", "home_dir"]);
    for (i, x) in t.iter().enumerate() {
        let after_dirs = i >= 3
            && t[i - 1].tok.is_punct(':')
            && t[i - 2].tok.is_punct(':')
            && t[i - 3].tok.is_ident("dirs");
        if !after_dirs {
            continue;
        }
        if x.tok.ident().is_some() {
            found.push(x.line);
        } else if x.tok.is_punct('{') {
            let mut depth = 1;
            let mut j = i + 1;
            while j < t.len() && depth > 0 {
                if t[j].tok.is_punct('{') {
                    depth += 1;
                } else if t[j].tok.is_punct('}') {
                    depth -= 1;
                } else if depth == 1
                    && t[j].tok.ident().is_some()
                    && !t[j].tok.is_ident("as")
                    && !(j >= 1 && t[j - 1].tok.is_ident("as"))
                {
                    found.push(t[j].line);
                }
                j += 1;
            }
        }
    }
    found
}

/// `ProcessEnv::new()`, `default()` and `of_a_tool()`, behind any path (`crate::env::ProcessEnv::new`):
/// a reader of the live process environment made where it is asked. `Self::new()`, `MapEnv::new()`
/// and the definition of the type are no construction of the process reader.
fn process_env_makers(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    for (i, x) in t.iter().enumerate() {
        if x.tok.is_ident("ProcessEnv")
            && t.get(i + 1).is_some_and(|n| n.tok.is_punct(':'))
            && t.get(i + 2).is_some_and(|n| n.tok.is_punct(':'))
            && t
                .get(i + 3)
                .is_some_and(|n| ["new", "default", "of_a_tool"].iter().any(|maker| n.tok.is_ident(maker)))
        {
            found.push(x.line);
        }
    }
    found
}
