//! What a start of AzPdf does. No window, no libazul call: a function from the arguments and the two facts about the machine to
//! the action, so that a test can walk every case.
//!
//! The rule of azlin-start-mode decides when there are no arguments or when the first argument is `gui`. Every other start goes
//! the way it always went: the export switches write a page without a window, the window switches (`--screen`, `--size`,
//! `--theme` and the rest) and the bare words (the PDF to open) open the window with them.

use azlin_start_mode::{decide, Start, NO_DISPLAY};

use crate::model::{parse_export, ExportRequest};

/// What a start does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Open the window with these switches and files (the word `gui` is already taken off).
    Window(Vec<String>),
    /// Print the short help on stdout and end with the code 0. `reason` adds the line that says why no window opens.
    Help { reason: bool },
    /// Write one page without a window, or print why the switches are malformed.
    Export(Result<ExportRequest, String>),
    /// The word `gui` was given where no window can open: print the reason on stderr and end with its code.
    NoWindow,
}

/// The word of the first argument that always asks for the window.
static GUI_WORD: &str = "gui";

/// The action for these arguments (without the program name), whether a person is at a terminal, and whether a window can open.
pub fn start_of(args: &[String], terminal: bool, display: bool) -> Action {
    let first = args.first().map(String::as_str);
    if first.is_some() && first != Some(GUI_WORD) {
        return other_start(args);
    }
    let rest = args.get(1..).unwrap_or_default();
    if asks_for_help(rest) {
        return Action::Help { reason: false };
    }
    match decide(first, terminal, display) {
        Start::Window => Action::Window(rest.to_vec()),
        Start::Help => Action::Help { reason: false },
        Start::HelpNoDisplay => Action::Help { reason: true },
        Start::WindowNoDisplay => Action::NoWindow,
        Start::Cli => other_start(args),
    }
}

/// The action for this machine: [`start_of`] with the terminal and the display of the process.
pub fn start_here(args: &[String]) -> Action {
    start_of(args, azlin_start_mode::terminal_here(), azlin_start_mode::display_here())
}

/// A start with a first argument other than `gui`: an export, the help, or the window with what was given.
fn other_start(args: &[String]) -> Action {
    if let Some(request) = parse_export(args) {
        return Action::Export(request);
    }
    if asks_for_help(args) {
        return Action::Help { reason: false };
    }
    Action::Window(args.to_vec())
}

/// Whether `-h` or `--help` is among the arguments.
fn asks_for_help(args: &[String]) -> bool {
    args.iter().any(|a| a == "-h" || a == "--help")
}

/// The short help of AzPdf. `reason` ends it with the line that says why no window opens.
pub fn help_text(reason: bool) -> String {
    let mut text = String::from(
        "AzPdf shows PDF files and writes their pages as pictures.
AzPdf gui opens the window.

  AzPdf                           prints this help
  AzPdf --help                    prints this help
  AzPdf gui                       opens the window
  AzPdf gui FILE                  opens the window with FILE
  AzPdf FILE                      opens the window with FILE
  AzPdf --screen NAME [FILE]      opens the window on the screen NAME (viewer)
  AzPdf --size WxH [FILE]         opens the window WxH pixels large
  AzPdf --theme NAME [FILE]       opens the window in the theme NAME
  AzPdf --export-png OUT FILE     writes a page of FILE as a PNG picture
  AzPdf --export-svg OUT FILE     writes a page of FILE as an SVG file
  AzPdf --export-filled OUT FILE  writes FILE with its form fields filled in

The exports take these words before FILE:
  --page N                        the page to write, 1 for the first page
  --width PX                      the width of the PNG picture (816 by default)
  --set NAME=VALUE                fills the form field NAME (--export-filled)

The window takes these words before FILE:
  --mode NAME                     system, light or dark
  --language NAME                 system, en or de
  --category NAME                 the settings category that opens first
  --shot PNG                      writes a picture of the window to PNG and ends
  --shot-delay-ms MS              the wait before the picture (1500 by default)
  --sample                        fills an empty data folder with sample data
  --data-dir DIR                  the data folder of this run",
    );
    if reason {
        text.push_str("\n\n");
        text.push_str(NO_DISPLAY);
    }
    text
}

#[cfg(test)]
#[path = "start_test.rs"]
mod tests;
