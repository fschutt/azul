//! A test that cannot run on this computer says so by name, before it returns:
//!
//! ```ignore
//! leave_out(Needs::Ffmpeg, "there is none in /usr/bin");
//! return;
//! ```
//!
//! That is red, unless `may_leave_out.txt` beside this file has the need (no computer that runs our tests has it, with the reason) or AZ_MAY_LEAVE_OUT
//! names it for one run (`AZ_MAY_LEAVE_OUT=ffmpeg,iroh`). Then a line `need TAB test: why` goes into the file that AZ_LEFT_OUT names:
//! `own_ci.py tests` prints and counts them, and does not remember such a command as passed.
//!
//! A test file takes it with `#[path = "../../../scripts/ci/leave_out.rs"] mod leave_out;`. It is no crate, so that no crate gets a dependency for it.
#![allow(dead_code)]

use std::io::Write as _;

/// What a test can need that a computer may not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    /// The text of the private plan (AZLIN_PLAN_MD).
    Plan,
    /// A libazul with the iroh engine.
    Iroh,
    Ffmpeg,
    /// An encoder of the system for H.264 or Opus.
    Encoder,
    Node,
    Php,
    Perl,
    Python,
    Git,
    /// A git with the object format sha256 (2.29).
    GitSha256,
    CCompiler,
    /// `strace`, which only Linux has.
    Strace,
    Zig,
    Ruby,
    /// `luac`.
    Lua,
    /// `gofmt`.
    Go,
    Rustfmt,
    /// The generated bindings in target/codegen (`azul-doc codegen all`).
    Bindings,
    SshKeygen,
    /// The shell tools of a Linux server: bash, timeout, base64, openssl, getent, sha256sum, find, awk, a `date` with `-d`.
    ServerTools,
    Qemu,
    /// Landlock in the kernel, and for the ports its version 4.
    Landlock,
    /// A checkout whose path leaves room for a unix socket (about 104 bytes).
    ShortPath,
    /// A font of the system.
    Fonts,
    /// The road tiles of Berlin (AZUL_ROUTING_BERLIN).
    BerlinTiles,
    /// The mutation round (AZLIN_SIM_MUTATION=1 and the feature azlin-seams/mutants).
    MutationRound,
    /// The built azci and AzWorkspace (scripts/ci/workspace_ci_secrets.sh).
    BuiltPrograms,
    /// A libsql server or a Vault, with its address in the environment.
    SecretServers,
    /// The program `sqlite3`.
    Sqlite,
}

impl Needs {
    pub const ALL: [Needs; 29] = [
        Needs::Plan, Needs::Iroh, Needs::Ffmpeg, Needs::Encoder, Needs::Node, Needs::Php, Needs::Perl, Needs::Python, Needs::Git, Needs::GitSha256, Needs::CCompiler,
        Needs::Strace, Needs::Zig, Needs::Ruby, Needs::Lua, Needs::Go, Needs::Rustfmt, Needs::Bindings, Needs::SshKeygen, Needs::ServerTools, Needs::Qemu, Needs::Landlock, Needs::ShortPath, Needs::Fonts, Needs::BerlinTiles, Needs::MutationRound, Needs::BuiltPrograms,
        Needs::SecretServers, Needs::Sqlite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Needs::Plan => "plan",
            Needs::Iroh => "iroh",
            Needs::Ffmpeg => "ffmpeg",
            Needs::Encoder => "encoder",
            Needs::Node => "node",
            Needs::Php => "php",
            Needs::Perl => "perl",
            Needs::Python => "python",
            Needs::Git => "git",
            Needs::GitSha256 => "git-sha256",
            Needs::CCompiler => "c-compiler",
            Needs::Strace => "strace",
            Needs::Zig => "zig",
            Needs::Ruby => "ruby",
            Needs::Lua => "lua",
            Needs::Go => "go",
            Needs::Rustfmt => "rustfmt",
            Needs::Bindings => "bindings",
            Needs::SshKeygen => "ssh-keygen",
            Needs::ServerTools => "server-tools",
            Needs::Qemu => "qemu",
            Needs::Landlock => "landlock",
            Needs::ShortPath => "short-path",
            Needs::Fonts => "fonts",
            Needs::BerlinTiles => "berlin-tiles",
            Needs::MutationRound => "mutation-round",
            Needs::BuiltPrograms => "built-programs",
            Needs::SecretServers => "secret-servers",
            Needs::Sqlite => "sqlite",
        }
    }

    fn of(name: &str) -> Result<Needs, String> {
        Needs::ALL.into_iter().find(|need| need.name() == name).ok_or_else(|| format!("`{name}` is no need that a test can have (scripts/ci/leave_out.rs)"))
    }
}

/// `may_leave_out.txt`: `need | reason`, one on each line.
pub fn listed(text: &str) -> Result<Vec<Needs>, String> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#'));
    lines.map(|line| match line.split_once(" | ") {
        Some((name, reason)) if !reason.trim().is_empty() => Needs::of(name.trim()),
        _ => Err(format!("may_leave_out.txt: `{line}` has no reason")),
    }).collect()
}

/// Whether a test may leave itself out for `need`: the list and the value of AZ_MAY_LEAVE_OUT.
pub fn may(need: Needs, list: &str, environment: &str) -> Result<bool, String> {
    let named: Vec<Needs> = environment.split(',').map(str::trim).filter(|name| !name.is_empty()).map(Needs::of).collect::<Result<_, _>>()?;
    Ok(named.contains(&need) || listed(list)?.contains(&need))
}

/// This test cannot run here. Red, unless the need may be missing (see above). The caller returns after it.
#[track_caller]
pub fn leave_out(need: Needs, why: &str) {
    let test = std::thread::current().name().unwrap_or("a test").to_string();
    let environment = std::env::var("AZ_MAY_LEAVE_OUT").unwrap_or_default();
    match may(need, include_str!("may_leave_out.txt"), &environment) {
        Ok(true) => {}
        Ok(false) => panic!("this computer does not have what the test needs, {}: {why}. AZ_MAY_LEAVE_OUT={} lets such tests out, and the run names them", need.name(), need.name()),
        Err(wrong) => panic!("{wrong}"),
    }
    println!("LEFT OUT {test}: {}: {why}", need.name());
    if let Some(file) = std::env::var_os("AZ_LEFT_OUT") {
        let line = format!("{}\t{test}: {}\n", need.name(), why.replace(['\n', '\t'], " "));
        let written = std::fs::OpenOptions::new().append(true).create(true).open(&file).and_then(|mut list| list.write_all(line.as_bytes()));
        assert!(written.is_ok(), "{} (AZ_LEFT_OUT) cannot be written: {written:?}", file.to_string_lossy());
    }
}
