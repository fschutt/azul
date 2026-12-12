//! The compile loop's plain part: which tool runs what in which folder, the list of places a run found (the
//! next and the previous error, as Emacs' `next-error`), the lines of output with their links. No window and
//! no process in it: [`crate::procrun`] runs the process, [`crate::commands`] and [`crate::panel`] show it.
//!
//! The tools are the owner's cargo chords (`cargo-process`) and the Go ones for his services: `cargo check`
//! from the nearest `Cargo.toml`, `go build ./...` from the nearest `go.mod`.

use crate::diagnostics::{Problem, Severity as ProblemSeverity};
use azul_codeindex::diag::{Event, Format, LineParser, Severity};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// The most places a run lists (the rest are counted).
pub const MAX_ITEMS: usize = 5000;
/// The most lines of output a run keeps (the oldest go, and the count says so).
pub const MAX_LINES: usize = 20_000;
/// A line of output is cut to this many characters.
pub const MAX_LINE_CHARS: usize = 2000;
/// The most folders walked up from a file to find its project.
pub const MAX_DEPTH: usize = 64;

/// What a run of a tool is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    CargoCheck,
    CargoBuild,
    CargoRun,
    CargoTest,
    CargoClippy,
    CargoFmt,
    CargoBench,
    CargoDoc,
    CargoClean,
    CargoUpdate,
    GoBuild,
    GoVet,
    GoTest,
    GoRun,
    GoLint,
    GoFmt,
}

/// The tools' order in the palette.
pub static TOOLS: [Tool; 16] = [
    Tool::CargoCheck,
    Tool::CargoBuild,
    Tool::CargoRun,
    Tool::CargoTest,
    Tool::CargoClippy,
    Tool::CargoFmt,
    Tool::CargoBench,
    Tool::CargoDoc,
    Tool::CargoClean,
    Tool::CargoUpdate,
    Tool::GoBuild,
    Tool::GoVet,
    Tool::GoTest,
    Tool::GoRun,
    Tool::GoLint,
    Tool::GoFmt,
];

/// How a tool's output is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// `--message-format=json` lines of cargo.
    CargoJson,
    /// The plain text of `cargo test` and `cargo run`: the places of rustc's messages and of panics.
    CargoTestText,
    /// `file:line:col: message` lines (go build, go vet, golangci-lint).
    GoText,
    /// `go test` output.
    GoTest,
    /// Shown as it is; a place in a line (`-->`, `file:line`) is still a link.
    Plain,
}

impl Tool {
    /// Its id: what the keymap and the palette name it by (`cargo-check`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Tool::CargoCheck => "cargo-check",
            Tool::CargoBuild => "cargo-build",
            Tool::CargoRun => "cargo-run",
            Tool::CargoTest => "cargo-test",
            Tool::CargoClippy => "cargo-clippy",
            Tool::CargoFmt => "cargo-fmt",
            Tool::CargoBench => "cargo-bench",
            Tool::CargoDoc => "cargo-doc",
            Tool::CargoClean => "cargo-clean",
            Tool::CargoUpdate => "cargo-update",
            Tool::GoBuild => "go-build",
            Tool::GoVet => "go-vet",
            Tool::GoTest => "go-test",
            Tool::GoRun => "go-run",
            Tool::GoLint => "go-lint",
            Tool::GoFmt => "go-fmt",
        }
    }

    /// The program and its arguments.
    #[must_use]
    pub const fn argv(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Tool::CargoCheck => ("cargo", &["check", "--message-format=json"]),
            Tool::CargoBuild => ("cargo", &["build", "--message-format=json"]),
            Tool::CargoRun => ("cargo", &["run"]),
            Tool::CargoTest => ("cargo", &["test"]),
            Tool::CargoClippy => ("cargo", &["clippy", "--message-format=json"]),
            Tool::CargoFmt => ("cargo", &["fmt"]),
            Tool::CargoBench => ("cargo", &["bench"]),
            Tool::CargoDoc => ("cargo", &["doc"]),
            Tool::CargoClean => ("cargo", &["clean"]),
            Tool::CargoUpdate => ("cargo", &["update"]),
            Tool::GoBuild => ("go", &["build", "./..."]),
            Tool::GoVet => ("go", &["vet", "./..."]),
            Tool::GoTest => ("go", &["test", "./..."]),
            Tool::GoRun => ("go", &["run", "."]),
            Tool::GoLint => ("golangci-lint", &["run", "./..."]),
            Tool::GoFmt => ("gofmt", &["-l", "-w", "."]),
        }
    }

    /// The file that marks the folder the tool runs in.
    #[must_use]
    pub const fn marker(self) -> &'static str {
        match self {
            Tool::CargoCheck
            | Tool::CargoBuild
            | Tool::CargoRun
            | Tool::CargoTest
            | Tool::CargoClippy
            | Tool::CargoFmt
            | Tool::CargoBench
            | Tool::CargoDoc
            | Tool::CargoClean
            | Tool::CargoUpdate => "Cargo.toml",
            Tool::GoBuild | Tool::GoVet | Tool::GoTest | Tool::GoRun | Tool::GoLint | Tool::GoFmt => "go.mod",
        }
    }

    /// How its output is read.
    #[must_use]
    pub const fn reading(self) -> Reading {
        match self {
            Tool::CargoCheck | Tool::CargoBuild | Tool::CargoClippy => Reading::CargoJson,
            Tool::CargoRun | Tool::CargoTest => Reading::CargoTestText,
            Tool::GoBuild | Tool::GoVet | Tool::GoLint => Reading::GoText,
            Tool::GoTest => Reading::GoTest,
            Tool::CargoFmt | Tool::CargoBench | Tool::CargoDoc | Tool::CargoClean | Tool::CargoUpdate | Tool::GoRun | Tool::GoFmt => {
                Reading::Plain
            }
        }
    }

    /// The tool of id `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Tool> {
        TOOLS.iter().copied().find(|t| t.name() == name.trim())
    }

    /// The command line as it is shown (`cargo check --message-format=json`).
    #[must_use]
    pub fn command_line(self) -> String {
        let (program, args) = self.argv();
        let mut line = program.to_string();
        for arg in args {
            line.push(' ');
            line.push_str(arg);
        }
        line
    }
}

/// The nearest folder at or above `start` that holds a file called `marker` (`start` is a file or a folder);
/// `None` when no folder up to [`MAX_DEPTH`] levels does.
#[must_use]
pub fn project_root(start: &Path, marker: &str) -> Option<PathBuf> {
    let mut folder = if start.is_dir() { Some(start) } else { start.parent() };
    for _ in 0..MAX_DEPTH {
        let here = folder?;
        if here.join(marker).is_file() {
            return Some(here.to_path_buf());
        }
        folder = here.parent();
    }
    None
}

/// `file` (as a tool printed it: `./main.go`, `../lib/src/a.rs`, or absolute) on the folder `folder`, with the
/// `.` and `..` parts taken out of the path, so that the same file is always the same path.
#[must_use]
pub fn join_normalized(folder: &Path, file: &str) -> PathBuf {
    use std::path::Component;
    let joined = folder.join(file);
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// A place a line of output names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub file: String,
    /// Counted from 1.
    pub line: usize,
    /// Counted from 1, 0 when the line names no column.
    pub column: usize,
}

/// Whether `text` can be the path of a source file in a line of output.
fn looks_like_path(text: &str) -> bool {
    !text.is_empty()
        && !text.contains("://")
        && (text.contains('/') || text.contains('\\') || text.contains('.'))
        && text.chars().any(char::is_alphabetic)
}

/// `path:line:column` or `path:line` as one word (a trailing colon is left off).
fn parse_location(word: &str) -> Option<Location> {
    let word = word.trim_end_matches([':', ',', ')']).trim_start_matches('(');
    let (rest, last) = word.rsplit_once(':')?;
    let last_number: usize = last.parse().ok()?;
    if let Some((path, middle)) = rest.rsplit_once(':') {
        if let Ok(line) = middle.parse::<usize>() {
            if line > 0 && looks_like_path(path) {
                return Some(Location { file: path.to_string(), line, column: last_number });
            }
        }
    }
    // `path:line` alone: the word before it must not itself end in `:number` (that is a line of 0 above).
    let numbered = rest.rsplit_once(':').is_some_and(|(_, n)| n.parse::<usize>().is_ok());
    (last_number > 0 && !numbered && looks_like_path(rest)).then(|| Location { file: rest.to_string(), line: last_number, column: 0 })
}

/// The place a line of output names, if it names one: rustc's ` --> src/main.rs:12:5`, Go's
/// `./main.go:12:5: message`, a panic's `at src/lib.rs:7:9`, a stack's `/path/file.go:30 +0x1d`.
#[must_use]
pub fn locate(line: &str) -> Option<Location> {
    line.split_whitespace().find_map(parse_location)
}

/// How bad a place is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    /// A hit of a search, or a note.
    Info,
}

/// One place a run found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub file: String,
    /// Counted from 0, as the editor counts.
    pub line: usize,
    pub column: usize,
    pub level: Level,
    pub text: String,
}

/// Which place of the list a key goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Walk {
    First,
    Previous,
    Next,
}

/// What a step through the list did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The list has no place.
    Empty,
    /// The step went past the last (or before the first): the place stays.
    NoMore,
    /// The place `index` is now the current one.
    At(usize),
}

/// The places of the last run, and the one the keys are at (`next-error`).
#[derive(Debug, Clone, Default)]
pub struct Results {
    items: Vec<Item>,
    cursor: Option<usize>,
    dropped: usize,
}

impl Results {
    /// A list of `items` (the first [`MAX_ITEMS`]; the rest are counted) with the keys at `cursor` (when it
    /// names one of them).
    pub fn from_items(items: impl IntoIterator<Item = Item>, cursor: Option<usize>) -> Results {
        let mut results = Results::default();
        for item in items {
            results.push(item);
        }
        results.cursor = cursor.filter(|c| *c < results.items.len());
        results
    }

    /// A place added; one past [`MAX_ITEMS`] is counted and left out.
    pub fn push(&mut self, item: Item) {
        if self.items.len() >= MAX_ITEMS {
            self.dropped = self.dropped.saturating_add(1);
        } else {
            self.items.push(item);
        }
    }

    /// The places, in the order the run printed them.
    #[must_use]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// How many places the cap left out.
    #[must_use]
    pub const fn dropped(&self) -> usize {
        self.dropped
    }

    /// The place the keys are at.
    #[must_use]
    pub fn current(&self) -> Option<&Item> {
        self.cursor.and_then(|i| self.items.get(i))
    }

    /// The index of the place the keys are at.
    #[must_use]
    pub const fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    /// Goes to the place `walk` names.
    pub fn walk(&mut self, walk: Walk) -> Step {
        match walk {
            Walk::First => self.first(),
            Walk::Previous => self.step(false),
            Walk::Next => self.step(true),
        }
    }

    /// The first place (`first-error`).
    pub fn first(&mut self) -> Step {
        if self.items.is_empty() {
            return Step::Empty;
        }
        self.cursor = Some(0);
        Step::At(0)
    }

    /// The next place (`next-error`), or the previous. With none current, the first (or the last, going back).
    pub fn step(&mut self, forward: bool) -> Step {
        if self.items.is_empty() {
            return Step::Empty;
        }
        let last = self.items.len() - 1;
        let next = match (self.cursor, forward) {
            (None, true) => 0,
            (None, false) => last,
            (Some(i), true) if i >= last => return Step::NoMore,
            (Some(i), true) => i + 1,
            (Some(0), false) => return Step::NoMore,
            (Some(i), false) => i - 1,
        };
        self.cursor = Some(next);
        Step::At(next)
    }

    /// The place `index` made the current one (a click on its row); `false` when there is none.
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.items.len() {
            self.cursor = Some(index);
            true
        } else {
            false
        }
    }

    /// How many places are errors.
    #[must_use]
    pub fn errors(&self) -> usize {
        self.items.iter().filter(|i| i.level == Level::Error).count()
    }

    /// How many places are warnings.
    #[must_use]
    pub fn warnings(&self) -> usize {
        self.items.iter().filter(|i| i.level == Level::Warning).count()
    }
}

/// How a line of output is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Plain,
    Error,
    Warning,
    /// `test result: ok`, `Finished`.
    Good,
}

/// How `text` is coloured: rustc's `error[E0308]:` and Go's `FAIL` red, `warning:` yellow, `test result: ok`
/// and `Finished` green.
#[must_use]
pub fn classify(text: &str) -> Class {
    let t = text.trim_start();
    if t.starts_with("error") || t.starts_with("FAIL") || t.starts_with("--- FAIL") || t.starts_with("panic:") {
        Class::Error
    } else if t.starts_with("warning") {
        Class::Warning
    } else if t.starts_with("test result: ok") || t.starts_with("Finished") || t.starts_with("ok ") || t.starts_with("--- PASS") {
        Class::Good
    } else {
        Class::Plain
    }
}

/// One line of a run's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub class: Class,
    /// The place the line names (a click opens it).
    pub link: Option<Location>,
}

/// `text` cut to [`MAX_LINE_CHARS`] characters with an ellipsis, control characters (but the tab) turned into
/// spaces: a terminal's colour codes are not printed.
#[must_use]
pub fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_LINE_CHARS + 4));
    let mut chars = text.chars().peekable();
    let mut count = 0;
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence: `ESC [ ... letter`.
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if count >= MAX_LINE_CHARS {
            out.push('\u{2026}');
            break;
        }
        out.push(if c == '\t' || !c.is_control() { c } else { ' ' });
        count += 1;
    }
    out
}

/// The lines of a run, the oldest first, capped at [`MAX_LINES`].
#[derive(Debug, Clone, Default)]
pub struct Lines {
    lines: VecDeque<Line>,
    dropped: usize,
}

impl Lines {
    /// A line added (tidied, coloured, its place found); the oldest go past the cap.
    pub fn push(&mut self, text: &str) {
        let text = tidy(text);
        let line = Line { class: classify(&text), link: locate(&text), text };
        self.lines.push_back(line);
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// The lines kept.
    pub fn iter(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter()
    }

    /// Line `index` of those kept.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&Line> {
        self.lines.get(index)
    }

    /// How many lines are kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether no line is kept.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// How many lines the cap let go of.
    #[must_use]
    pub const fn dropped(&self) -> usize {
        self.dropped
    }
}

/// One run of a tool: what it is, where it runs, what it printed, what it found.
#[derive(Debug, Clone)]
pub struct Run {
    pub tool: Tool,
    /// The folder it runs in.
    pub folder: PathBuf,
    /// Which run it is (a late answer of an older one is not taken in).
    pub generation: u64,
    pub lines: Lines,
    pub results: Results,
    /// It has not ended.
    pub running: bool,
    /// How it ended: the exit code, `None` while it runs or when it was stopped.
    pub exit: Option<i32>,
    /// Why it could not start (the program is not there).
    pub failure: Option<String>,
    /// The command line as it is shown (`cargo check --message-format=json`).
    pub command: String,
}

impl Run {
    /// A run that has just started.
    #[must_use]
    pub fn start(tool: Tool, folder: PathBuf, generation: u64) -> Run {
        Run {
            command: tool.command_line(),
            tool,
            folder,
            generation,
            lines: Lines::default(),
            results: Results::default(),
            running: true,
            exit: None,
            failure: None,
        }
    }
}

/// What reading a line of a tool's output gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    /// A line to show in the output.
    Text(String),
    /// A place the tool found.
    Place(Item),
}

/// The place at the start of a line (`./main.go:30:2: undefined: foo`), and what follows it.
fn place_at_start(line: &str) -> Option<(Location, &str)> {
    let trimmed = line.trim_start();
    let word = trimmed.split_whitespace().next()?;
    let location = parse_location(word)?;
    let rest = trimmed[word.len()..].trim_start();
    Some((location, rest))
}

/// Reads the lines of a tool into text and places. The parsers of the index read cargo's messages and the test
/// output of both languages; Go's `file:line:col: message` lines are places (errors) here; everything else is
/// text, its links found when it is shown.
pub struct Reader {
    reading: Reading,
    parser: Option<LineParser>,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader").field("reading", &self.reading).finish_non_exhaustive()
    }
}

/// The place a diagnostic names, when it names one and is an error or a warning.
fn place_of(d: &azul_codeindex::diag::Diagnostic) -> Option<Item> {
    let level = match d.severity {
        Severity::Error => Level::Error,
        Severity::Warning => Level::Warning,
        Severity::Note | Severity::Help => return None,
    };
    if d.file.is_empty() || d.line == 0 {
        return None;
    }
    Some(Item {
        file: d.file.clone(),
        line: usize::try_from(d.line).unwrap_or(usize::MAX).saturating_sub(1),
        column: usize::try_from(d.column).unwrap_or(usize::MAX).saturating_sub(1),
        level,
        text: tidy(d.message.lines().next().unwrap_or("")),
    })
}

impl Reader {
    /// A reader of `reading`.
    #[must_use]
    pub fn new(reading: Reading) -> Reader {
        let format = match reading {
            Reading::CargoJson => Some(Format::CargoJson),
            Reading::CargoTestText => Some(Format::CargoTestText),
            Reading::GoTest => Some(Format::GoTestText),
            Reading::GoText | Reading::Plain => None,
        };
        Reader { reading, parser: format.map(LineParser::new) }
    }

    fn from_events(events: Vec<Event>) -> Vec<Out> {
        let mut out = Vec::new();
        for event in events {
            match event {
                Event::Text(text) => out.push(Out::Text(text)),
                Event::Diagnostic(d) => out.extend(place_of(&d).map(Out::Place)),
                Event::Done { .. } => {}
            }
        }
        out
    }

    /// One line of the process (`stderr`: it came from the error stream).
    pub fn feed(&mut self, line: &str, stderr: bool) -> Vec<Out> {
        if let Some(parser) = self.parser.as_mut() {
            return Reader::from_events(parser.push_line(line, stderr));
        }
        if self.reading == Reading::GoText {
            if let Some((place, message)) = place_at_start(line) {
                let item = Item {
                    file: place.file,
                    line: place.line.saturating_sub(1),
                    column: place.column.saturating_sub(1),
                    level: Level::Error,
                    text: tidy(message),
                };
                return vec![Out::Text(line.to_string()), Out::Place(item)];
            }
        }
        vec![Out::Text(line.to_string())]
    }

    /// The process ended with `code`.
    pub fn finish(&mut self, code: Option<i32>) -> Vec<Out> {
        match self.parser.as_mut() {
            Some(parser) => Reader::from_events(parser.finish(code)),
            None => Vec::new(),
        }
    }
}

/// The file `file` of a run's output (`src/lib.rs`, `crates/a/src/lib.rs`, an absolute path) as a path on disk:
/// on the folder the tool ran in, else on the nearest folder above it that has the file (cargo prints the paths
/// of a workspace from its root, though the tool ran in a member's folder). The first when none has it.
#[must_use]
pub fn resolve_place(folder: &Path, file: &str) -> PathBuf {
    let first = join_normalized(folder, file);
    if first.exists() || Path::new(file).is_absolute() {
        return first;
    }
    let mut above = folder.parent();
    for _ in 0..MAX_DEPTH {
        let Some(dir) = above else {
            break;
        };
        let candidate = join_normalized(dir, file);
        if candidate.exists() {
            return candidate;
        }
        above = dir.parent();
    }
    first
}

/// The errors and the warnings `run` found, as the Problems list holds them, in the order the run printed them:
/// the file as `key_of` names it (a workspace key), or, for a place outside the workspace, by its path.
#[must_use]
pub fn problems_of(run: &Run, key_of: &dyn Fn(&Path) -> Option<String>) -> Vec<Problem> {
    run.results
        .items
        .iter()
        .filter_map(|item| {
            let severity = match item.level {
                Level::Error => ProblemSeverity::Error,
                Level::Warning => ProblemSeverity::Warning,
                Level::Info => return None,
            };
            let path = resolve_place(&run.folder, &item.file);
            let file = key_of(&path).unwrap_or_else(|| path.display().to_string());
            Some(Problem { severity, message: item.text.clone(), file: Some(file), line: Some(item.line), column: Some(item.column), from_run: true })
        })
        .collect()
}

/// The compile loop's state in the window.
#[derive(Debug)]
pub struct State {
    /// The run in the panel (the last one).
    pub run: Option<Run>,
    /// How the run's lines are read.
    pub reader: Reader,
    /// What `repeat-last-task` runs again.
    pub last: Option<(Tool, PathBuf)>,
    /// The run to start once the files are saved.
    pub pending: Option<(Tool, PathBuf)>,
    /// The number of the last run started.
    pub generation: u64,
    /// Set to stop the running process.
    pub cancel: Option<Arc<AtomicBool>>,
    /// The PATH of the user's shell, once asked.
    pub shell_path: Option<String>,
    /// The arguments the runs use in place of the tool's own (a test of one function, `cargo test -p x --lib
    /// a::b -- --exact`); `None` for the tool's own.
    pub args: Option<Vec<String>>,
}

impl Default for State {
    fn default() -> State {
        State {
            run: None,
            reader: Reader::new(Reading::Plain),
            last: None,
            pending: None,
            generation: 0,
            cancel: None,
            shell_path: None,
            args: None,
        }
    }
}

impl State {
    /// A run of `tool` in `folder` begins: the one before it is stopped, its output is dropped. Returns the new
    /// run's number and the flag that stops it.
    pub fn begin(&mut self, tool: Tool, folder: PathBuf) -> (u64, Arc<AtomicBool>) {
        self.stop();
        self.generation += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(Arc::clone(&cancel));
        self.reader = Reader::new(tool.reading());
        self.last = Some((tool, folder.clone()));
        let mut run = Run::start(tool, folder, self.generation);
        if let Some(args) = &self.args {
            run.command = std::iter::once(tool.argv().0).chain(args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
        }
        self.run = Some(run);
        (self.generation, cancel)
    }

    /// The running process is told to stop.
    pub fn stop(&mut self) {
        if let Some(flag) = self.cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Whether a run is in progress.
    #[must_use]
    pub fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.running)
    }

    /// Lines of run `generation` taken in (a late answer of an older run is let go).
    pub fn take_lines(&mut self, generation: u64, lines: &[(String, bool)]) {
        let Some(run) = self.run.as_mut().filter(|r| r.generation == generation) else {
            return;
        };
        for (text, stderr) in lines {
            for out in self.reader.feed(text, *stderr) {
                match out {
                    Out::Text(t) => run.lines.push(&t),
                    Out::Place(item) => run.results.push(item),
                }
            }
        }
    }

    /// Run `generation` ended: `code` is how, `failure` why it could not start.
    pub fn take_end(&mut self, generation: u64, code: Option<i32>, failure: Option<&str>) {
        let Some(run) = self.run.as_mut().filter(|r| r.generation == generation) else {
            return;
        };
        for out in self.reader.finish(code) {
            match out {
                Out::Text(t) => run.lines.push(&t),
                Out::Place(item) => run.results.push(item),
            }
        }
        if let Some(why) = failure {
            run.lines.push(why);
        }
        run.running = false;
        run.exit = code;
        run.failure = failure.map(str::to_string);
        self.cancel = None;
    }
}

#[cfg(test)]
#[path = "compile_test.rs"]
mod tests;

#[cfg(test)]
#[path = "compile_problems_test.rs"]
mod problems_tests;
