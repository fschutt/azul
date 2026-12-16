//! What `azci` does when it is started with no arguments: a window when nobody is at a terminal (a double click, a launcher, a
//! desktop entry), the short help when somebody is, so that `azci` typed into a shell never opens a window by surprise.
//! `azci gui` always opens the window. Where no display is there to open it on (a Linux machine without DISPLAY and
//! WAYLAND_DISPLAY) the short help says why.

/// The two things a start without arguments can do.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    Window,
    Help,
}

/// The rule: a terminal on stdin or stdout means a person at a shell; only a start with neither and with a display opens the window.
pub fn start_of(terminal: bool, display: bool) -> Start {
    if terminal || !display {
        Start::Help
    } else {
        Start::Window
    }
}

/// The one line that says why no window opens.
pub static NO_DISPLAY: &str = "No window can open here: DISPLAY and WAYLAND_DISPLAY are not set.";

/// Whether a window can open. `needs_env` is true on the systems whose window is a display server that a variable names (Linux and the
/// BSDs); macOS and Windows always have one.
pub fn display_in(needs_env: bool, get: &dyn Fn(&str) -> Option<String>) -> bool {
    !needs_env || ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|name| get(name).is_some_and(|v| !v.is_empty()))
}

/// Whether a window can open on this machine.
pub fn display_here() -> bool {
    display_in(cfg!(all(unix, not(target_os = "macos"))), &|name| std::env::var(name).ok())
}

/// The short help of `azci` in a terminal.
pub fn short_help(display: bool) -> String {
    let mut text = String::from(
        "azci runs shell commands as CI jobs inside Wasmer (WASIX).
azci gui opens the window.

  azci run [--use PKG] -- '<cmd>'    runs a command as a job and prints its code
  azci status [CODE]                 the jobs of this machine, or one job
  azci wait CODE                     waits for the job to end
  azci logs CODE [-f]                the log of a job
  azci check FILE                    which jobs of a CI file azci can run
  azci help                          every word, with its options",
    );
    if !display {
        text.push_str("\n\n");
        text.push_str(NO_DISPLAY);
    }
    text
}

/// A start from the file manager of Windows has a console of its own that nobody else uses: this process is the only one on it.
#[cfg(windows)]
pub fn alone_in_console() -> bool {
    let mut ids = [0u32; 2];
    // SAFETY: the buffer holds the two entries the call is told it has; the call writes no more.
    let count = unsafe { windows_sys::Win32::System::Console::GetConsoleProcessList(ids.as_mut_ptr(), 2) };
    count == 1
}

/// Whether a person is at a shell: a terminal on stdin or stdout, and, on Windows, not the console that a double click made.
pub fn terminal_here() -> bool {
    use std::io::IsTerminal;
    let tty = std::io::stdin().is_terminal() || std::io::stdout().is_terminal();
    #[cfg(windows)]
    return tty && !alone_in_console();
    #[cfg(not(windows))]
    tty
}

#[cfg(test)]
#[path = "start_test.rs"]
mod tests;
