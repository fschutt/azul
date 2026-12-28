//! Who started this process, and whether it starts it again.

/// Who is above this process.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Above {
    /// systemd, launchd or the service manager of Windows runs this process as a service and starts it again, when its settings say so.
    Manager,
    /// A shell, a script, the task scheduler of Windows, a container: nobody starts it again.
    Nobody,
}

/// What a manager says about the process it starts. Variables are inherited, so only those that name this very process count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub own: u32,
    /// `None` where the system does not tell it.
    pub parent: Option<u32>,
    /// `SYSTEMD_EXEC_PID` (systemd 248 and later): the process that systemd started.
    pub systemd_pid: Option<String>,
    /// `WATCHDOG_PID`: the process whose word the watchdog of systemd waits for.
    pub watchdog_pid: Option<String>,
    /// `INVOCATION_ID`: this process, or one above it, is a unit of systemd.
    pub invocation: bool,
    /// Whether the process above this one is called `systemd`.
    pub parent_is_systemd: bool,
    /// Windows: whether the process above this one is `services.exe`.
    pub parent_is_service_manager: bool,
    /// `XPC_SERVICE_NAME`: the label of a service of launchd; `0` in a terminal.
    pub launchd_label: Option<String>,
}

impl Facts {
    /// What is so for this process.
    #[must_use]
    pub fn here() -> Facts {
        let text = |name: &str| std::env::var(name).ok();
        #[cfg(unix)]
        let parent = Some(std::os::unix::process::parent_id());
        #[cfg(windows)]
        let (parent, named) = crate::above_windows::parent(std::process::id()).unzip();
        #[cfg(windows)]
        let parent_is_service_manager = named.is_some_and(|name| name.eq_ignore_ascii_case("services.exe"));
        #[cfg(not(windows))]
        let parent_is_service_manager = false;
        #[cfg(not(any(unix, windows)))]
        let parent = None;
        let name = parent.filter(|_| cfg!(target_os = "linux")).and_then(|pid| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok());
        Facts {
            own: std::process::id(),
            parent,
            systemd_pid: text("SYSTEMD_EXEC_PID"),
            watchdog_pid: text("WATCHDOG_PID"),
            invocation: std::env::var_os("INVOCATION_ID").is_some(),
            parent_is_systemd: name.is_some_and(|name| name.trim() == "systemd"),
            parent_is_service_manager,
            launchd_label: text("XPC_SERVICE_NAME"),
        }
    }
}

/// Whether a manager started this process as a service of its own.
pub fn above(facts: &Facts) -> Above {
    let is_own = |text: &Option<String>| text.as_deref().and_then(|text| text.parse().ok()) == Some(facts.own);
    if cfg!(target_os = "macos") {
        let labelled = facts.launchd_label.as_deref().is_some_and(|label| !label.is_empty() && label != "0");
        return if facts.parent == Some(1) && labelled { Above::Manager } else { Above::Nobody };
    }
    if cfg!(windows) && facts.parent_is_service_manager {
        return Above::Manager;
    }
    if cfg!(target_os = "linux") {
        if is_own(&facts.systemd_pid) || is_own(&facts.watchdog_pid) {
            return Above::Manager;
        }
        // A systemd before 248 names no process, and one without a watchdog neither.
        if facts.systemd_pid.is_none() && facts.invocation && facts.parent_is_systemd {
            return Above::Manager;
        }
    }
    Above::Nobody
}

#[cfg(test)]
#[path = "above_test.rs"]
mod tests;
