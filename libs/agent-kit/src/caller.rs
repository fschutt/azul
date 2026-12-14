//! Who calls a program. A shell of Claude Code has `CLAUDECODE`, `CLAUDE_CODE_ENTRYPOINT` and `CLAUDE_CODE_SESSION_ID` set (read by name
//! on 2026-12-14). When one of them is, the caller is an agent, and an agent pays in tokens for every call and every line.
//!
//! Only the names of the markers are looked for. The one value that is read is the session id, and it is used for the name of a small folder
//! ([`crate::sessions`]), never printed and never sent anywhere.

/// Variables that only the shell of an agent has. Other agents are added when their documentation names a variable: a guess would call a
/// person an agent.
static MARKERS: [&str; 3] = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SESSION_ID"];
/// The variable that holds the id of the session.
const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";
/// A session id longer than this is cut: it is only the name of a folder after its digest.
pub const LONGEST_SESSION: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    Person,
    /// `session`: the id the agent runs under, when it tells one.
    Agent { session: Option<String> },
}

impl Caller {
    pub fn is_agent(&self) -> bool {
        matches!(self, Caller::Agent { .. })
    }

    pub fn session(&self) -> Option<&str> {
        match self {
            Caller::Agent { session } => session.as_deref(),
            Caller::Person => None,
        }
    }
}

/// Who calls, from the variables `var` gives. A marker only has to be set. `override_var` is the variable of the program that decides:
/// `<PROGRAM>_AGENT=off` makes the caller a person, `on` an agent without a session; any other value decides nothing.
pub fn detect(override_var: &str, var: &dyn Fn(&str) -> Option<String>) -> Caller {
    match var(override_var).as_deref() {
        Some("off" | "0" | "no") => return Caller::Person,
        Some("on" | "1" | "yes") => return Caller::Agent { session: session_of(var) },
        _ => {}
    }
    if MARKERS.iter().any(|name| var(name).is_some()) {
        Caller::Agent { session: session_of(var) }
    } else {
        Caller::Person
    }
}

fn session_of(var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let id: String = var(SESSION_VAR)?.trim().chars().take(LONGEST_SESSION).collect();
    (!id.is_empty()).then_some(id)
}

/// The caller of this process.
pub fn from_env(override_var: &str) -> Caller {
    detect(override_var, &|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
}

#[cfg(test)]
#[path = "caller_test.rs"]
mod tests;
