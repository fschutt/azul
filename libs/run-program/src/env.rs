//! Which variables a program gets.
//!
//! ```no_run
//! # use std::time::Duration;
//! # use azlin_run_program::{Env, Program, Run, Time, NETWORK, SSH, SYSTEM};
//! // git finds the home of the person, the agent with the keys and the proxy. A GITHUB_TOKEN in our own environment stays here.
//! let fetch = Run::new(Program::on_path("git"), ["fetch"], Env::ours(&[SYSTEM, NETWORK, SSH]), Time::AtMost(Duration::from_secs(600)));
//! ```

use crate::{find::full_paths, variables::Variables};

/// Which variables a program gets. Each start says it: our own environment can hold a token, for example `GITHUB_TOKEN` in a CI job, and a program that
/// gets it can pass it on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Env {
    /// None. [`Program::OnPath`](crate::Program::OnPath) is still looked for in the folders of our own `PATH`.
    Empty,
    /// These and no others. [`Env::ours`] takes them from our own environment by name.
    Named(Variables),
    /// Every variable of this process, and the reason why that is right here. For a program that the person opened to work in, for example a terminal
    /// or an editor.
    WholeOfThePerson { because: &'static str },
}

impl Env {
    /// Those of our own variables that stand in these lists and are set. The lists of this module can be mixed with one of the caller:
    /// `Env::ours(&[SYSTEM, &["JAVA_HOME"]])`.
    ///
    /// `PATH` is passed on without its empty and relative parts. They mean the folder that the program is started in, and a repository of a stranger
    /// can hold a file with the name `ssh`, which `git` would start.
    #[must_use]
    pub fn ours(lists: &[&[&str]]) -> Env {
        Env::read_with(lists, &|name| std::env::var_os(name))
    }

    /// As [`Env::ours`], and `value` says what each name has. For an app that runs several commands at once, each with its own variables.
    #[must_use]
    pub fn read_with(lists: &[&[&str]], value: &dyn Fn(&str) -> Option<OsString>) -> Env {
        let mut variables = Variables::none();
        for name in lists.iter().copied().flatten() {
            let value = value(name);
            if let Some(value) = if *name == "PATH" { value.and_then(|path| full_paths(&path)) } else { value } {
                // drop: an environment holds this name and value, so the system can hold them
                let _ = variables.set(name, value);
            }
        }
        Env::Named(variables)
    }
}

/// Where programs and the folders of the person are, the language, and on Windows the folders of the system. Most programs need these.
pub static SYSTEM: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "TMP", "TEMP", "TZ", "LANG", "LANGUAGE", "LC_ALL", "LC_COLLATE", "LC_CTYPE", "LC_MESSAGES",
    "LC_MONETARY", "LC_NUMERIC", "LC_TIME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "APPDATA", "CommonProgramFiles",
    "CommonProgramFiles(x86)", "COMPUTERNAME", "ComSpec", "HOMEDRIVE", "HOMEPATH", "LOCALAPPDATA", "NUMBER_OF_PROCESSORS", "OS", "PATHEXT",
    "PROCESSOR_ARCHITECTURE", "ProgramData", "ProgramFiles", "ProgramFiles(x86)", "PUBLIC", "SystemDrive", "SystemRoot", "USERDOMAIN", "USERNAME",
    "USERPROFILE", "windir",
];

/// How a program finds the screen, the sound and the other programs of a Linux desktop.
pub static DESKTOP: &[&str] = &[
    "DBUS_SESSION_BUS_ADDRESS", "DESKTOP_SESSION", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "I3SOCK", "KDE_FULL_SESSION", "KDE_SESSION_VERSION",
    "PIPEWIRE_REMOTE", "PIPEWIRE_RUNTIME_DIR", "PULSE_SERVER", "SWAYSOCK", "WAYLAND_DISPLAY", "XAUTHORITY", "XDG_CONFIG_DIRS", "XDG_CURRENT_DESKTOP",
    "XDG_DATA_DIRS", "XDG_RUNTIME_DIR", "XDG_SESSION_TYPE",
];

/// The proxy of a company and the certificates that it trusts. The address of a proxy can hold a password, so only a program that talks to the network
/// gets these.
pub static NETWORK: &[&str] = &[
    "ALL_PROXY", "CURL_CA_BUNDLE", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY", "SSL_CERT_DIR", "SSL_CERT_FILE", "all_proxy", "http_proxy", "https_proxy",
    "no_proxy",
];

/// The agent that signs with the keys of the person, and the window that asks for a passphrase.
pub static SSH: &[&str] = &["SSH_AGENT_PID", "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", "SSH_AUTH_SOCK"];

/// What a person sets for git. `GIT_DIR` and `GIT_INDEX_FILE` are not here: they name another repository than the folder that git is started in.
pub static GIT: &[&str] = &[
    "EMAIL", "GIT_ASKPASS", "GIT_AUTHOR_EMAIL", "GIT_AUTHOR_NAME", "GIT_COMMITTER_EMAIL", "GIT_COMMITTER_NAME", "GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM",
    "GIT_CONFIG_SYSTEM", "GIT_EXEC_PATH", "GIT_PROXY_COMMAND", "GIT_SSH", "GIT_SSH_COMMAND", "GIT_SSH_VARIANT", "GIT_SSL_CAINFO", "GIT_SSL_CAPATH",
    "GIT_TEMPLATE_DIR", "GNUPGHOME",
];

#[cfg(test)]
#[path = "env_test.rs"]
mod tests;
