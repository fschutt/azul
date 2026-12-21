//! What a start of an Azlin program does when the program has a window and a command line. Every such program asks this crate and
//! none of them keeps a copy of the rule.
//!
//! The rule, in the order the first argument and the two facts about the machine are looked at:
//!
//! - No argument, and no display (Linux and the BSDs without `DISPLAY` and `WAYLAND_DISPLAY`; macOS and Windows always have one),
//!   at a terminal or not: the short help, which ends with the one line [`NO_DISPLAY`] that says why no window opens.
//! - No argument, a display, and a person at a terminal: the short help, no window. A terminal on stdin or on stdout counts; on
//!   Windows the console that a double click made does not.
//! - No argument, a display, and no terminal: the window.
//! - The first argument is `gui`: the window. Where no display is there to open it on, the one line [`NO_DISPLAY`] on stderr and
//!   the exit code [`EXIT_NO_DISPLAY`], never a crash.
//! - Any other first argument: the command line.
//!
//! On Windows a release program is a window program (scripts/app_bundle.py links it so), and none opens a console window. Started
//! from a terminal it writes to that terminal: [`terminal_here`] and [`print_help`] take the console of the program that started it
//! first. Output that goes into a file or a pipe needs none of this.
//!
//! The words `-h` and `--help` are no part of the rule: a program asks [`asks_for_help`] first, whatever the machine has, and prints
//! its help with [`print_help`] on stdout, then ends with the code 0. A wrong switch or a missing value is no help: the program
//! says it on stderr and ends with the code 2.
//!
//! [`decide`] holds the rule and is pure: it reads no environment and keeps no state. [`terminal_here`] and [`display_here`] read
//! the two facts, and [`decide_here`] glues the three. A program without a window compiled in never calls its window for
//! [`Start::Window`]; it decides that with its own feature, this crate only decides.
//!
//! The use in a `main`:
//!
//! ```text
//! match azlin_start_mode::decide_here(std::env::args().nth(1).as_deref()) {
//!     Start::Window => window(),
//!     Start::Cli => cli(),
//!     Start::WindowNoDisplay => { eprintln!("{NO_DISPLAY}"); std::process::exit(EXIT_NO_DISPLAY) }
//!     help @ (Start::Help | Start::HelpNoDisplay) => println!("{}", short_help(help == Start::HelpNoDisplay)),
//! }
//! ```

/// What a start does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// Open the window.
    Window,
    /// Print the short help, and end the program.
    Help,
    /// Print the short help, end it with the line [`NO_DISPLAY`], and end the program.
    HelpNoDisplay,
    /// Run the command line with the arguments given.
    Cli,
    /// The word `gui` was given but no window can open: print [`NO_DISPLAY`] on stderr and end with [`EXIT_NO_DISPLAY`].
    WindowNoDisplay,
}

/// The one line that says why no window opens.
pub static NO_DISPLAY: &str = "A window opens where DISPLAY or WAYLAND_DISPLAY is set.";

/// The exit code of a program that was asked for its window (`gui`) where none can open.
pub const EXIT_NO_DISPLAY: i32 = 2;

/// The exit code of a program that printed its help because it was asked to.
pub const EXIT_HELP: i32 = 0;

/// The word of the first argument that always asks for the window.
static GUI_WORD: &str = "gui";

/// Whether `-h` or `--help` is one of the arguments (without the program name): the start asks for the help.
pub fn asks_for_help<S: AsRef<str>>(args: &[S]) -> bool {
    #[cfg(windows)]
    take_console();     // the first question of every such start: what it prints from here on, a wrong switch too, reaches the terminal
    args.iter().any(|arg| matches!(arg.as_ref(), "-h" | "--help"))
}

/// Writes the help text to `out`, ended by one line end whatever line ends the text has. A reader that is gone
/// (`AzDrive --help | head -3`) is no error.
pub fn write_help(out: &mut dyn std::io::Write, text: &str) {
    let _ = writeln!(out, "{}", text.trim_end()).and_then(|()| out.flush());
}

/// Takes the console of the program that started this one, so that what is printed appears there. Windows only: a window program
/// starts without a console. Nothing happens when there is none to take, or when this process has one.
#[cfg(windows)]
fn take_console() {
    // SAFETY: the call takes a constant and no pointer; its failure (no console there, or one here already) is the answer "nothing to do".
    let _ = unsafe { windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS) };
}

/// Prints the help text on stdout. The caller ends the program with [`EXIT_HELP`].
pub fn print_help(text: &str) {
    #[cfg(windows)]
    take_console();
    write_help(&mut std::io::stdout().lock(), text);
}

/// The process creation flag `CREATE_NO_WINDOW` of Windows.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Marks `command` as a program that is started for its output (`git`, `ssh`, `tasklist`): on Windows no console window opens for
/// it. A window program has no console its children could share, so each console program it starts would get a new one on the screen
/// for as long as it runs, and closing that window would end it. Every such start in an app goes through this function; a terminal
/// that is opened FOR the person does not. Other systems have no such window.
pub fn no_console_window(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The rule. `first_arg` is the first argument after the program name, if there is one; `terminal` is whether a person is at a
/// shell ([`terminal_here`]); `display` is whether a window can open ([`display_here`]).
pub fn decide(first_arg: Option<&str>, terminal: bool, display: bool) -> Start {
    match first_arg {
        Some(word) if word == GUI_WORD => {
            if display {
                Start::Window
            } else {
                Start::WindowNoDisplay
            }
        }
        Some(_) => Start::Cli,
        None if !display => Start::HelpNoDisplay,
        None if terminal => Start::Help,
        None => Start::Window,
    }
}

/// Whether a window can open, from the environment that `get` reads. `needs_env` is true on the systems whose window is a display
/// server that a variable names (Linux and the BSDs); macOS and Windows always have one. An empty variable names none.
pub fn display_in(needs_env: bool, get: &dyn Fn(&str) -> Option<String>) -> bool {
    !needs_env || ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|name| get(name).is_some_and(|value| !value.is_empty()))
}

/// Whether a window can open on this machine.
pub fn display_here() -> bool {
    let needs_env = cfg!(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))));
    display_in(needs_env, &|name| std::env::var(name).ok())
}

/// A start from the file manager of Windows has a console of its own that nobody else uses: this process is the only one on it.
#[cfg(windows)]
fn alone_in_console() -> bool {
    let mut ids = [0u32; 2];
    // SAFETY: the buffer holds the two entries the call is told it has; the call writes no more.
    let count = unsafe { windows_sys::Win32::System::Console::GetConsoleProcessList(ids.as_mut_ptr(), 2) };
    count == 1
}

/// Whether a person is at a shell: a terminal on stdin or on stdout, and, on Windows, not the console that a double click made.
pub fn terminal_here() -> bool {
    use std::io::IsTerminal;
    #[cfg(windows)]
    take_console();
    let tty = std::io::stdin().is_terminal() || std::io::stdout().is_terminal();
    #[cfg(windows)]
    return tty && !alone_in_console();
    #[cfg(not(windows))]
    tty
}

/// The rule applied to this start: [`decide`] with [`terminal_here`] and [`display_here`].
pub fn decide_here(first_arg: Option<&str>) -> Start {
    decide(first_arg, terminal_here(), display_here())
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
