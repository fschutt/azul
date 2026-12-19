//! The command line at the window's foot (the frame's footer). It stands only while the folder has a git repository (its chip), a remote
//! (the repository's button) or a command has run (the buttons of its output); with none of them the window ends with its pane. Above it
//! stands the output of the last command and the notice. The kit's search and command bar (`azul_appkit::command_bar`) is in the band of
//! the File tab, and how the folder stands is at the end of its crumb line.
//!
//! The bar searches by default. What is typed is searched for in the open folder and everything below it, while it is typed.
//! The search view takes the folder's place. Escape ends it.
//!
//! A `/` as the first character lists the commands (`bar_commands`):
//!
//! - `/go <path>` goes to a place, a folder of this computer or a folder relative to the open one. Examples: `/go Home/Documents`,
//!   `/go ~/Pictures`, `/go /usr/share`, `/go ..`. An absolute path starts with a slash too, so it needs the command in front.
//! - `/sh <line>` runs the line in the user's login shell, with the user's rights, in the folder the view shows. A plain `cd` moves the
//!   folder view.
//! - The window's commands (`/options`, `/new window`, `/about`, `/add drive`, `/exit`), the items' commands and the git shortcuts
//!   (`/status`, `/log`, `/git`, `/switch`), `/clear` and `/terminal`. The kit adds `/help` and `/shortcuts`.
//!
//! A shell line runs on a PTY through azlin-termkit, the plumbing of AzTerm and AzCode. Programs colour and behave as in a terminal.
//! The output streams into a small pane above the line. It is azul's TerminalView: colours, selection, copy, and keys when the pane is
//! clicked, for a program that asks something. Ctrl+C or Stop interrupts. A second Stop ends the program.
//! The arrow keys bring back earlier lines. They are kept per profile in the data tree (`drive/command-history.txt`).
//! When a command ends, the folder is listed again and the git chip looks again.
//!
//! A program that takes the whole screen (an editor, a pager) is named before it runs. If one switches to the alternate screen anyway,
//! it is ended at once. Both cases offer "Open in Terminal". A cloud folder has no folder on this computer to run in: the line says so
//! and runs nothing. A search, `/go` and the window's commands work there as anywhere.
//!
//! On stdout, for scripts: `AZDRIVE_CLI_RUN <program>`, `AZDRIVE_CLI_DONE <code or ->`, `AZDRIVE_CLI_STOPPED`,
//! `AZDRIVE_CLI_FULL_SCREEN <program>`, `AZDRIVE_CLI_COMMAND <name>`, `AZDRIVE_CLI_SEARCH <query>`, `AZDRIVE_CLI_PATH <place>` and the
//! kit's `AZAPP_COMMAND <name>`. The line itself is never printed, because it may hold a secret.

use std::{path::PathBuf, sync::atomic::Ordering};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, TerminalViewDataSourceCallbackType, TerminalViewOnEventCallbackType, TimerCallbackInfo,
        TimerCallbackReturn,
    },
    dom::{AttributeType, ClipboardContent, VirtualKeyCode},
    misc::TransientAnchor,
    option::{OptionString, OptionU8Vec},
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::{StringVec, StyledTextRunVec},
    widgets::{
        Button, ButtonType, TerminalGridSize, TerminalScreen, TerminalView, TerminalViewEvent,
    },
};
use azul_appkit::{
    command_bar::{attach_shortcut, focus_bar, put_text},
    command_bar_rules::{BarState, History, Mode, DEFAULT_MAX_HISTORY},
    l10n::{label, t, t_args, t_text, Arg, Phrase, Text},
};
use azul_storage::{config::DriveLocation, Drive, LocalDrive};
use azul_termkit::{
    pane,
    session::{Session, SpawnOptions},
    vt::GridSize,
};

use crate::{
    actions::{self, Action},
    browse::{self, Place},
    command_line::{self, invocation, needs_terminal, resolve_cd, shell_line, CdTarget, Platform, ShellLine},
    look::themed,
    ui_git, with_state, DriveState, HOME_ID,
};

/// The bar's root (its window key handler hangs here).
const BAR_ID: &str = "__azdrive_command_bar";
/// The output's TerminalView.
const OUTPUT_ID: &str = "__azdrive_command_bar_output";
/// The history's file in the data tree.
const HISTORY_KEY: &str = "drive/command-history.txt";
/// Lines of output a command keeps.
const SCROLLBACK: usize = 5_000;
/// The output pane's height (px).
const OUTPUT_PX: f32 = 190.0;
/// The line on a desktop and on a phone, the output's head and a notice (px): what the folder view gives up, for its estimate of the
/// rows in view.
const LINE_PX: f32 = 36.0;
const LINE_PHONE_PX: f32 = 46.0;
const HEAD_PX: f32 = 24.0;
const NOTICE_PX: f32 = 30.0;
/// The output's text size (px).
const FONT_PX: f32 = 12.0;

/// The bar's strip at the leaf's foot.
const BAR: &str = themed!(
    "display: flex; flex-direction: column; flex-shrink: 0; font-size: 12px;",
    "border-top: 1px solid #D5DBE3; background: #F7F9FB;",
    "border-top: 1px solid #3A3A3A; background: #1F1F1F;",
    "border-top: 1px solid #DAD5C8; background: #F4F1EA;",
    "border-top: 1px solid #333333; background: #191919;",
);
/// The bar's root while nothing stands in it: a column that takes no room (no padding, no border, no ground).
const BAR_EMPTY: &str = "display: flex; flex-direction: column; flex-shrink: 0;";
/// The line's row: the git chip, the repository button, the buttons of the output.
const LINE_ROW: &str =
    "display: flex; flex-direction: row; align-items: center; padding: 3px 8px; min-height: 22px;";
/// The output pane: its head over the TerminalView.
const OUTPUT: &str = themed!(
    "display: flex; flex-direction: column; flex-shrink: 0;",
    "border-bottom: 1px solid #E1E6EC;",
    "border-bottom: 1px solid #333333;",
    "border-bottom: 1px solid #E2DDD0;",
    "border-bottom: 1px solid #2C2C2C;",
);
const OUTPUT_HEAD: &str = "display: flex; flex-direction: row; align-items: center; \
                           padding: 0px 8px; min-height: 24px; font-size: 11px; opacity: 0.85;";
/// A sentence over the line (a refusal, a hint).
const NOTICE: &str = themed!(
    "display: flex; flex-direction: row; align-items: center; padding: 4px 10px; \
     line-height: 1.35;",
    "background: #FFF7E0;",
    "background: #3A3220;",
    "background: #F6EBD2;",
    "background: #3A3220;",
);

/// What a run is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunState {
    /// The program runs.
    Running,
    /// It ended by itself: its exit code (`None`: a signal ended it).
    Ended(Option<i32>),
    /// The user stopped it, or it took the whole screen and was ended.
    Stopped,
}

/// The command running, or the last one's output.
pub(crate) struct Run {
    /// What was run (shown in the output's head; never printed).
    pub line: String,
    /// The folder it ran in.
    pub cwd: PathBuf,
    /// Its PTY and screen (a recording once it was stopped).
    pub session: Session,
    pub state: RunState,
    /// Ctrl+C was sent once: the next Stop ends the program.
    pub interrupted: bool,
}

/// A program that ended with `exit` and left `output` on its screen (lines end in `\n`): what a saved scene shows again. No program runs.
#[must_use]
pub(crate) fn recorded_run(line: &str, cwd: PathBuf, output: &str, exit: Option<i32>) -> Run {
    let screen = output.replace("\r\n", "\n").replace('\n', "\r\n");
    Run {
        line: line.to_string(),
        cwd,
        session: Session::replay(screen.as_bytes(), GridSize::new(120, 10), SCROLLBACK),
        state: RunState::Ended(exit),
        interrupted: false,
    }
}

/// A sentence over the line, and whether "Open in Terminal" goes with it.
pub(crate) struct Notice {
    pub text: Text,
    pub open_terminal: bool,
}

/// Where the history file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HistoryFile {
    /// Not read yet (it is read when the bar first opens).
    #[default]
    Unread,
    /// Being read: lines run meanwhile join it when it arrives.
    Reading,
    /// Read: every line run is written back.
    Read,
}

/// The command bar's state: the kit's bar and what the shell commands keep.
pub(crate) struct CommandBar {
    /// The kit's bar: its text, the popup's rows, the history of the lines run.
    pub bar: BarState,
    pub history_file: HistoryFile,
    /// A write of the history file runs; `history_dirty` asks for one more after it.
    pub history_writing: bool,
    pub history_dirty: bool,
    pub run: Option<Run>,
    /// The output pane shows (while there is a run).
    pub output_open: bool,
    pub notice: Option<Notice>,
    /// The output timer runs (while a program does).
    pub ticking: bool,
    /// Ticks in a row with new output ([`pane::renders_now`]).
    pub streak: u32,
}

impl Default for CommandBar {
    fn default() -> Self {
        CommandBar {
            bar: BarState::default(),
            history_file: HistoryFile::Unread,
            history_writing: false,
            history_dirty: false,
            run: None,
            output_open: false,
            notice: None,
            ticking: false,
            streak: 0,
        }
    }
}

impl CommandBar {
    /// A program runs.
    pub(crate) fn running(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.state == RunState::Running)
    }
}

/// Whether the line stands at the foot of the window: the folder has a git repository (its chip), a remote the page can show (its button)
/// or a command has run (the buttons of its output). With none of them the window ends with its pane.
pub(crate) fn line_stands(s: &DriveState) -> bool {
    s.git.repo.is_some() || crate::forge_place::can_open(s) || s.command_bar.run.is_some()
}

/// The style of the bar's root: the strip with its border and ground while something stands in it, else a column that takes no room.
fn root_css(has_content: bool) -> &'static str {
    if has_content {
        BAR
    } else {
        BAR_EMPTY
    }
}

/// The height the line takes from the window now (px).
pub(crate) fn height(s: &DriveState) -> f32 {
    let bar = &s.command_bar;
    let line = match (line_stands(s), s.phone) {
        (false, _) => 0.0,
        (true, true) => LINE_PHONE_PX,
        (true, false) => LINE_PX,
    };
    let output = if bar.output_open && bar.run.is_some() {
        OUTPUT_PX + HEAD_PX
    } else {
        0.0
    };
    let notice = if bar.notice.is_some() { NOTICE_PX } else { 0.0 };
    line + output + notice
}

/// Shows `text` over the line.
pub(crate) fn say(s: &mut DriveState, text: Text) {
    s.command_bar.notice = Some(Notice {
        text,
        open_terminal: false,
    });
}

/// Why the open folder takes no command.
pub(crate) fn why_not(s: &DriveState) -> Text {
    match s.current_drive() {
        Some(_) => Text::key("azdrive-cli-why-cloud"),
        None => Text::key("azdrive-cli-why-no-folder"),
    }
}

// ==== Running ====

/// Runs `line` in the open folder's shell (a typed line, a micro-action's, the switcher's
/// `git switch`). One program at a time; a full-screen one is refused with "Open in Terminal".
pub(crate) fn run_line(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, line: &str) {
    let Some(cwd) = ui_git::local_folder(s) else {
        let why = why_not(s);
        say(s, why);
        return;
    };
    if s.command_bar.running() {
        say(s, Text::key("azdrive-cli-busy"));
        return;
    }
    if let Some(program) = needs_terminal(line) {
        println!("AZDRIVE_CLI_FULL_SCREEN {program}");
        s.command_bar.notice = Some(Notice {
            text: Phrase::new("azdrive-cli-needs-terminal")
                .arg("program", program)
                .into(),
            open_terminal: true,
        });
        return;
    }
    let shell = if cfg!(windows) {
        std::env::var("COMSPEC").ok()
    } else {
        std::env::var("SHELL").ok()
    };
    let run = invocation(line, &cwd, shell.as_deref(), Platform::this());
    let spawned = Session::spawn_with(
        "AzDrive",
        Some((run.program, run.args)),
        Some(run.cwd),
        GridSize::new(120, 10),
        SCROLLBACK,
        SpawnOptions {
            env: run.env,
            drain_on_exit: true,
        },
    );
    match spawned {
        Ok(session) => {
            println!("AZDRIVE_CLI_RUN {}", program_of(line));
            let bar = &mut s.command_bar;
            bar.run = Some(Run {
                line: line.to_string(),
                cwd,
                session,
                state: RunState::Running,
                interrupted: false,
            });
            bar.output_open = true;
            bar.notice = None;
            bar.streak = 0;
            start_ticking(info, app, s);
        }
        Err(e) => say(
            s,
            Phrase::new("azdrive-cli-spawn-failed")
                .arg("detail", e.to_string())
                .into(),
        ),
    }
}

/// The program a line starts with, for the markers and the full-screen notice.
fn program_of(line: &str) -> String {
    line.split_whitespace()
        .next()
        .map(command_line::program_name)
        .unwrap_or_default()
        .to_string()
}

/// The folder `~` means in the command line and in the prompt of the output: the folder the Home drive shows (`--home`, else the user's
/// home folder), so a window that shows another folder as its home also calls it `~`.
#[must_use]
fn tilde_home(s: &DriveState) -> Option<PathBuf> {
    let drive_root = s.slot_index(HOME_ID).and_then(|index| s.local_root(index));
    home_of(drive_root, pane::home_dir())
}

/// The Home drive's folder when it has one, else the user's home folder.
#[must_use]
fn home_of(drive_root: Option<PathBuf>, user_home: Option<PathBuf>) -> Option<PathBuf> {
    drive_root.or(user_home)
}

/// The folder of this computer a line names by its path - from the root, from `~`, or with a
/// drive letter - when there is such a folder; `None` for anything else (a command, a file).
#[must_use]
pub(crate) fn typed_folder(line: &str, home: Option<&std::path::Path>) -> Option<PathBuf> {
    let line = line.trim();
    let drive_letter = {
        let bytes = line.as_bytes();
        bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
    };
    if !(line.starts_with('/') || line.starts_with('~') || drive_letter) {
        return None;
    }
    match resolve_cd(std::path::Path::new("/"), line, home)? {
        CdTarget::Folder(folder) if folder.is_dir() => Some(folder),
        _ => None,
    }
}

/// `/go <path>`: a place (`Home/Documents`, `This PC`), a folder of this computer by its path (`~/Pictures`, `/usr/share`), or a folder
/// relative to the open one (`..`, `src`).
pub(crate) fn go_command(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, path: &str) {
    println!("AZDRIVE_CLI_PATH {path}");
    if let Some(place) = browse::parse_path(path, &s.drive_names()) {
        crate::go(info, app, s, place, true);
        return;
    }
    if let Some(folder) = typed_folder(path, tilde_home(s).as_deref()) {
        go_to_folder(info, app, s, &folder);
        return;
    }
    change_folder(info, app, s, path);
}

/// `/sh <line>`: a plain `cd` moves the folder view, anything else runs in the shell.
pub(crate) fn shell_command(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, text: &str) {
    match shell_line(text) {
        ShellLine::ChangeFolder(target) => change_folder(info, app, s, &target),
        ShellLine::Run(line) => run_line(info, app, s, &line),
    }
}

/// The output pane empties (`/clear`), unless a program still writes to it.
pub(crate) fn clear_output(s: &mut DriveState) {
    if s.command_bar.running() {
        say(s, Text::key("azdrive-cli-busy"));
    } else {
        let bar = &mut s.command_bar;
        bar.run = None;
        bar.output_open = false;
        bar.notice = None;
    }
}

/// The sidebar's Help row: the bar lists every command.
pub(crate) fn show_help(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    put_text::<DriveState>(info, s, "/");
    let _ = focus_bar::<DriveState>(s, info, app);
}

/// Ctrl+F, the Search buttons: the bar takes the keyboard.
pub(crate) fn start_search(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let _ = focus_bar::<DriveState>(s, info, app);
}

/// The bar shows `query` as a search: a saved search run again, a recent search chosen, a tab that comes back with its search. The
/// search itself is the caller's.
pub(crate) fn show_search(info: &mut CallbackInfo, s: &mut DriveState, query: &str) {
    put_text::<DriveState>(info, s, query);
}

/// The search ended: the bar empties when it held a search (a command typed there is left alone).
pub(crate) fn clear_search(info: &mut CallbackInfo, s: &mut DriveState) {
    let bar = &s.command_bar.bar;
    if bar.mode() == Mode::Search && !bar.text().is_empty() {
        put_text::<DriveState>(info, s, "");
    }
}

/// `cd <target>` moves the folder view: to the folder of a drive of this computer that holds
/// it, or Back for `cd -`.
fn change_folder(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, target: &str) {
    let Some(cwd) = ui_git::local_folder(s) else {
        let why = why_not(s);
        say(s, why);
        return;
    };
    let home = tilde_home(s);
    match resolve_cd(&cwd, target, home.as_deref()) {
        None => say(s, Text::key("azdrive-cli-cd-no-home")),
        Some(CdTarget::Back) => {
            actions::run_command(info, app, s, crate::keys::Command::Back);
        }
        Some(CdTarget::Folder(folder)) => {
            if !folder.is_dir() {
                say(
                    s,
                    Phrase::new("azdrive-cli-cd-missing")
                        .arg("folder", folder.display().to_string())
                        .into(),
                );
                return;
            }
            go_to_folder(info, app, s, &folder);
        }
    }
}

/// The folder view goes to `folder` of this computer: to the drive that holds it, or - for a
/// folder in none - a sentence says how to add it.
fn go_to_folder(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, folder: &std::path::Path) {
    let roots: Vec<(String, PathBuf)> = s
        .slots
        .iter()
        .filter_map(|slot| match &slot.entry.location {
            DriveLocation::Local { root } => Some((slot.entry.id.clone(), PathBuf::from(root))),
            _ => None,
        })
        .collect();
    match crate::picker::place_of_path(folder, &roots) {
        Some((drive, prefix)) => {
            s.command_bar.notice = None;
            crate::go(info, app, s, Place::folder(&drive, &prefix), true);
        }
        None => say(
            s,
            Phrase::new("azdrive-cli-cd-outside")
                .arg("folder", folder.display().to_string())
                .into(),
        ),
    }
}

/// Ctrl+C or Stop: the program is interrupted; a second Stop ends it (its PTY closes, it gets
/// SIGHUP).
fn stop(s: &mut DriveState) {
    let Some(run) = s.command_bar.run.as_mut() else {
        return;
    };
    if run.state != RunState::Running {
        return;
    }
    if run.interrupted {
        // Ending the session closes the PTY; the screen so far stays in a recording.
        let screen = screen_text(&run.session);
        run.session = Session::replay(screen.as_bytes(), GridSize::new(120, 10), SCROLLBACK);
        run.state = RunState::Stopped;
        println!("AZDRIVE_CLI_STOPPED");
    } else {
        run.session.write(vec![0x03]);
        run.interrupted = true;
    }
}

/// The window's second close: the program is interrupted and ended with its terminal.
pub(crate) fn end_run(s: &mut DriveState) {
    stop(s);
    stop(s);
}

/// The text of a session's screen, line by line (what stays of a program that was ended).
pub(crate) fn screen_text(session: &Session) -> String {
    let term = session.term.lock();
    let screen = azul_termkit::vt::screen(&*term, false);
    drop(term);
    screen
        .lines
        .as_slice()
        .iter()
        .map(|line| {
            line.runs
                .as_slice()
                .iter()
                .map(|run| run.text.as_str().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// The output timer, once (it ends itself when the program has ended).
fn start_ticking(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.command_bar.ticking {
        return;
    }
    s.command_bar.ticking = true;
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_tick, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(16))),
    );
}

/// What a tick found.
enum Tick {
    /// Nothing to do: the timer ends.
    Idle,
    /// New output to draw (or none).
    Output(bool),
    /// The program took the whole screen: it is ended and named.
    FullScreen(String),
    /// The program ended.
    Ended(Option<i32>),
}

/// Every 16 ms while a program runs: its new output re-renders the TerminalView alone (every
/// other tick in a flood, `pane::renders_now`); a program on the alternate screen is ended
/// and named; an ended one is noted, the folder listed again and the git chip asked again.
extern "C" fn on_tick(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut callback_info = info.callback_info;
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<DriveState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let s = &mut *guard;
    let bar = &mut s.command_bar;
    let tick = match bar.run.as_mut() {
        Some(run) if run.state == RunState::Running => {
            let signals = run.session.signals.clone();
            if run.session.alternate_screen() {
                Tick::FullScreen(program_of(&run.line))
            } else if signals.finished() {
                // Not `exited`: the child's exit comes before its last output is read.
                Tick::Ended(signals.exit_code())
            } else {
                Tick::Output(signals.dirty.load(Ordering::Acquire))
            }
        }
        _ => Tick::Idle,
    };
    match tick {
        Tick::Idle => {
            bar.ticking = false;
            TimerCallbackReturn::terminate_unchanged()
        }
        Tick::FullScreen(program) => {
            println!("AZDRIVE_CLI_FULL_SCREEN {program}");
            if let Some(run) = bar.run.as_mut() {
                // Ending the session closes the PTY (SIGHUP): nothing was edited yet.
                run.session = Session::replay(b"", GridSize::new(120, 10), SCROLLBACK);
                run.state = RunState::Stopped;
            }
            bar.output_open = false;
            bar.ticking = false;
            bar.notice = Some(Notice {
                text: Phrase::new("azdrive-cli-needs-terminal")
                    .arg("program", program)
                    .into(),
                open_terminal: true,
            });
            TimerCallbackReturn::terminate_and_refresh_dom()
        }
        Tick::Ended(code) => {
            println!(
                "AZDRIVE_CLI_DONE {}",
                code.map_or_else(|| String::from("-"), |c| c.to_string())
            );
            if let Some(run) = bar.run.as_mut() {
                run.state = RunState::Ended(code);
            }
            bar.ticking = false;
            // What the command changed: the folder's rows and (in `refresh`) the git chip.
            crate::refresh(&mut callback_info, &app, s);
            TimerCallbackReturn::terminate_and_refresh_dom()
        }
        Tick::Output(dirty) => {
            bar.streak = if dirty { bar.streak.saturating_add(1) } else { 0 };
            let render = dirty && pane::renders_now(bar.streak);
            if render {
                if let Some(run) = bar.run.as_ref() {
                    let _ = run.session.signals.take_dirty();
                }
            }
            drop(guard);
            if render {
                pane::rerender(&mut callback_info, OUTPUT_ID);
            }
            TimerCallbackReturn::continue_unchanged()
        }
    }
}

// ==== The output's view ====

/// The TerminalView's data callback: the run's screen for the grid the view has room for.
extern "C" fn output_screen(mut data: RefAny, size: TerminalGridSize) -> TerminalScreen {
    let Some(mut s) = data.downcast_mut::<DriveState>() else {
        return TerminalScreen::empty();
    };
    match s.command_bar.run.as_mut() {
        Some(run) => pane::screen_for(&mut run.session, size, !cfg!(target_os = "macos")),
        None => TerminalScreen::empty(),
    }
}

/// The TerminalView's actions: keys to the program (the pane was clicked), the scroll, the
/// selection, the copy.
extern "C" fn on_output_event(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: TerminalViewEvent,
) -> Update {
    let copied = {
        let Some(mut s) = data.downcast_mut::<DriveState>() else {
            return Update::DoNothing;
        };
        let Some(run) = s.command_bar.run.as_mut() else {
            return Update::DoNothing;
        };
        pane::apply_event(&mut run.session, &event)
    };
    if let Some(text) = copied {
        info.set_clipboard_content(ClipboardContent {
            plain_text: AzString::from(text.as_str()),
            styled_runs: StyledTextRunVec::create(),
            html: OptionString::None,
            files: StringVec::create(),
            image: OptionU8Vec::None,
            link: OptionString::None,
            concealed: false,
        });
    }
    Update::DoNothing
}

// ==== The bar ====

/// A button of the bar: its words, icon and tooltip (a sentence), what it does.
fn bar_button(app: &RefAny, key: &str, icon: &str, tip: &str, act: BarAct, disabled: Option<String>) -> Dom {
    let mut button = Button::with_type(label(key), ButtonType::Default)
        .with_icon(AzString::from(icon))
        .with_on_click(
            RefAny::new(ActRef {
                app: app.clone(),
                act,
            }),
            on_bar_button as ButtonOnClickCallbackType,
        );
    if let Some(why) = disabled {
        button = button.with_disabled(AzString::from(why));
    }
    button
        .dom()
        .with_css("margin-left: 6px; flex-shrink: 0;")
        .with_attribute(AttributeType::Title(AzString::from(tip)))
}

/// What a bar button does.
#[derive(Clone, Copy)]
enum BarAct {
    Stop,
    ToggleOutput,
    OpenTerminal,
    DismissNotice,
}

struct ActRef {
    app: RefAny,
    act: BarAct,
}

extern "C" fn on_bar_button(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, act)) = data
        .downcast_ref::<ActRef>()
        .map(|r| (r.app.clone(), r.act))
    else {
        return Update::DoNothing;
    };
    info.stop_propagation();
    with_state(&mut app, &mut info, |info, app, s| match act {
        BarAct::Stop => stop(s),
        BarAct::ToggleOutput => s.command_bar.output_open = !s.command_bar.output_open,
        BarAct::OpenTerminal => {
            actions::run_action(info, app, s, Action::OpenTerminal { azterm: false });
        }
        BarAct::DismissNotice => s.command_bar.notice = None,
    })
}

/// The window's own key: Cmd+B (Ctrl+B elsewhere) opens the quick switcher, Ctrl+C stops a running program. The bar's own shortcut
/// (Ctrl or Cmd and F) is the kit's.
extern "C" fn on_window_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(code) = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option()
    else {
        return Update::DoNothing;
    };
    let m = info.get_key_modifiers();
    if code == VirtualKeyCode::B && m.primary_down() && !m.alt && !m.shift {
        return with_state(&mut data, &mut info, |info, app, s| {
            if s.git.info().is_some_and(|found| !found.bare()) {
                ui_git::open_switcher(info, app, s, String::new());
            }
        });
    }
    if code == VirtualKeyCode::C && m.ctrl && !m.alt && !m.shift {
        let running = data
            .downcast_ref::<DriveState>()
            .is_some_and(|s| s.command_bar.running());
        if running {
            info.stop_propagation();
            return with_state(&mut data, &mut info, |_info, _app, s| stop(s));
        }
    }
    Update::DoNothing
}

/// The foot of the window: the output of a command and a notice over the line, and the line itself - the git chip of the folder, the
/// button of its repository and, while a command has run, the buttons for its output ([`line_stands`]). How the place stands
/// ([`crate::ui_status`]) is at the end of the crumb line of the band ([`crate::ui_location::band`]), where the bar of the window is.
/// The root (it holds the window's key handler) is there in every state; with nothing in it, it takes no room.
pub(crate) fn footer(s: &DriveState, app: &RefAny) -> Dom {
    let bar = &s.command_bar;
    let line = line_stands(s);
    let mut root = attach_shortcut::<DriveState>(
        Dom::create_div()
            .with_id(BAR_ID)
            .with_css(root_css(line || bar.notice.is_some()))
            .with_callback(
                EventFilter::Window(WindowEventFilter::VirtualKeyDown),
                app.clone(),
                on_window_key,
            ),
        app,
    );
    if let (true, Some(run)) = (bar.output_open, bar.run.as_ref()) {
        root.add_child(output_pane(app, run, tilde_home(s).as_deref()));
    }
    if let Some(notice) = &bar.notice {
        root.add_child(notice_row(app, notice));
    }
    if line {
        root.add_child(line_row(s, app));
    }
    root
}

/// The line: the git chip of the folder (its switcher opens above the line), the button of the repository's page and the buttons of the
/// output of the command that has run.
fn line_row(s: &DriveState, app: &RefAny) -> Dom {
    let bar = &s.command_bar;
    let mut row = Dom::create_div().with_css(LINE_ROW);
    if let Some(chip) = ui_git::chip(s, app, TransientAnchor::Top) {
        row.add_child(
            Dom::create_div()
                .with_css("display: flex; align-items: center; flex-shrink: 0; margin-right: 8px;")
                .with_child(chip),
        );
    }
    if let Some(open) = crate::forge_place::open_button(s, app) {
        row.add_child(open);
    }
    if bar.running() {
        row.add_child(bar_button(
            app,
            "azdrive-cli-stop",
            "stop",
            &t("azdrive-cli-stop-tip"),
            BarAct::Stop,
            None,
        ));
    }
    if bar.run.is_some() {
        row.add_child(bar_button(
            app,
            if bar.output_open { "azdrive-cli-hide-output" } else { "azdrive-cli-show-output" },
            if bar.output_open { "expand_more" } else { "expand_less" },
            &t("azdrive-cli-output-tip"),
            BarAct::ToggleOutput,
            None,
        ));
    }
    row.add_child(ui_git::info_mark("azdrive-cli-info"));
    row
}

/// The box around the TerminalView. It is positioned: the view is absolute and fills the nearest positioned box,
/// which was the whole window when this box was not.
fn output_body_css() -> String {
    format!(
        "position: relative; display: flex; flex-direction: column; height: {OUTPUT_PX}px; min-height: 0px;"
    )
}

/// The output pane: what ran, where, how it went; the TerminalView of its output.
fn output_pane(app: &RefAny, run: &Run, home: Option<&std::path::Path>) -> Dom {
    let status = match run.state {
        RunState::Running => t("azdrive-cli-running"),
        RunState::Ended(Some(0)) => t("azdrive-cli-done"),
        RunState::Ended(Some(code)) => t_args("azdrive-cli-exit-code", &[("code", Arg::from(i64::from(code)))]),
        RunState::Ended(None) => t("azdrive-cli-ended"),
        RunState::Stopped => t("azdrive-cli-stopped"),
    };
    let mut head = Dom::create_div()
        .with_css(OUTPUT_HEAD)
        .with_child(
            Dom::create_div()
                .with_css(format!("font-family: monospace; {}", crate::look::CLIP))
                .with_child(Dom::create_span_with_text(AzString::from(format!(
                    "{} \u{276F} {}",
                    pane::tilde_folder(&run.cwd, home),
                    run.line
                )))),
        )
        .with_child(
            Dom::create_div()
                .with_css("margin-left: 10px; flex-shrink: 0;")
                .with_child(Dom::create_span_with_text(AzString::from(status))),
        );
    if run.state == RunState::Running {
        head.add_child(ui_git::info_mark("azdrive-cli-typing-info"));
    }
    let view = TerminalView::create()
        .with_data_source(app.clone(), output_screen as TerminalViewDataSourceCallbackType)
        .with_on_event(app.clone(), on_output_event as TerminalViewOnEventCallbackType)
        .with_font_size(FONT_PX)
        .with_accessibility_name(label("azdrive-cli-output"))
        .with_id(OUTPUT_ID)
        .dom();
    Dom::create_div()
        .with_css(OUTPUT)
        .with_child(head)
        .with_child(
            Dom::create_div()
                .with_css(output_body_css())
                .with_child(view),
        )
}

/// A sentence over the line, with "Open in Terminal" when that is the way, and its close box.
fn notice_row(app: &RefAny, notice: &Notice) -> Dom {
    let mut row = Dom::create_div().with_css(NOTICE).with_child(
        Dom::create_div()
            .with_css("flex-grow: 1; min-width: 0px;")
            .with_child(Dom::create_span_with_text(AzString::from(t_text(&notice.text)))),
    );
    if notice.open_terminal {
        row.add_child(bar_button(
            app,
            "azdrive-cli-open-terminal",
            "open_in_new",
            &t("azdrive-cli-open-terminal-tip"),
            BarAct::OpenTerminal,
            None,
        ));
    }
    row.add_child(bar_button(
        app,
        "azdrive-cli-dismiss",
        "close",
        &t("azdrive-cli-dismiss-tip"),
        BarAct::DismissNotice,
        None,
    ));
    row
}

/// The bar's history is read once, when it is first used.
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    read_history(info, app, s);
}

// ==== The history file ====

/// A job for the history's worker thread.
enum HistoryJob {
    Read(LocalDrive),
    Write(LocalDrive, String),
}

struct HistoryInit {
    job: Option<HistoryJob>,
}

/// What the history's thread hands back: the file's text (a read), or `None` (a write ended).
struct HistoryDone {
    text: Option<String>,
}

/// Reads the history file once, on a worker thread (the first time the bar opens).
fn read_history(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.command_bar.history_file != HistoryFile::Unread {
        return;
    }
    let Some(drive) = s.settings_drive.clone() else {
        // No data tree (a `--shot` run): the history lives for the session only.
        s.command_bar.history_file = HistoryFile::Read;
        return;
    };
    s.command_bar.history_file = HistoryFile::Reading;
    spawn_history(info, app, HistoryJob::Read(drive));
}

/// Writes the history file (one write at a time; a line run meanwhile writes again after).
fn save_history(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let bar = &mut s.command_bar;
    if bar.history_file != HistoryFile::Read {
        // The lines run so far join the file's when it arrives, and are written then.
        return;
    }
    if bar.history_writing {
        bar.history_dirty = true;
        return;
    }
    let Some(drive) = s.settings_drive.clone() else {
        return;
    };
    let bar = &mut s.command_bar;
    bar.history_writing = true;
    bar.history_dirty = false;
    let text = bar.bar.history().to_text();
    spawn_history(info, app, HistoryJob::Write(drive, text));
}

fn spawn_history(info: &mut CallbackInfo, app: &RefAny, job: HistoryJob) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(HistoryInit { job: Some(job) }),
            app.clone(),
            history_thread,
        ),
    );
}

extern "C" fn history_thread(
    mut init: RefAny,
    mut sender: ThreadSender,
    _receiver: ThreadReceiver,
) {
    let Some(job) = init
        .downcast_mut::<HistoryInit>()
        .and_then(|mut init| init.job.take())
    else {
        return;
    };
    let done = match job {
        // No file yet (the first run) reads as an empty history.
        HistoryJob::Read(drive) => HistoryDone {
            text: Some(
                drive
                    .get(HISTORY_KEY)
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or_default(),
            ),
        },
        HistoryJob::Write(drive, text) => {
            if let Err(e) = drive.put(HISTORY_KEY, text.as_bytes()) {
                eprintln!("[azdrive] the command history could not be written: {e}");
            }
            HistoryDone { text: None }
        }
    };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_history_done,
        RefAny::new(done),
    )));
}

extern "C" fn on_history_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(text) = msg.downcast_mut::<HistoryDone>().map(|mut done| done.text.take()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match text {
        Some(text) => {
            // The file's lines first (those of the old bar made into `/sh` lines), then those run while it was read.
            let mut merged = History::from_text(&crate::ui_bar_host::migrate_history(&text), DEFAULT_MAX_HISTORY);
            let ran = s.command_bar.bar.history().entries().to_vec();
            for line in &ran {
                merged.push(line);
            }
            s.command_bar.bar.set_history(merged);
            s.command_bar.history_file = HistoryFile::Read;
            if !ran.is_empty() {
                save_history(&mut info, &handle, s);
            }
        }
        None => {
            s.command_bar.history_writing = false;
            if s.command_bar.history_dirty {
                save_history(&mut info, &handle, s);
            }
        }
    }
    Update::DoNothing
}

#[cfg(test)]
#[path = "ui_command_bar_test.rs"]
mod ui_command_bar_test;
