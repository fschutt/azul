//! The parsers of the compilers' output, one line at a time.
//!
//! AzCode starts the process and feeds the lines to a `LineParser`. The parser gives back events:
//! a `Text` for every line the output pane shows, a `Diagnostic` for every finding, and one `Done`
//! with the counts. The library never starts a process.
//!
//! Positions are the ones the tool printed: `line` and `column` are 1-based, and `column` is a byte
//! column (rustc counts characters, so the parser converts them with the source line that rustc
//! sends along). A position the tool did not give is 0. The end of a range is the position after
//! the last byte, 1-based, as rustc gives it. Most Go tools give no end: then both end fields are 0.
//!
//! The formats:
//! - `CargoJson`: the stdout of `cargo check/build/clippy --message-format=json`, line by line.
//!   A `compiler-message` is one `Diagnostic` at its primary span. Its children (notes and helps)
//!   stay in `rendered`. The stderr lines of cargo come out as `Text`.
//! - `CargoTestText`: the plain text of `cargo test` and `cargo run`. A panic (`thread 'x' panicked
//!   at file:line:col:` and its message) is one `Diagnostic` with source `test` and the test name as
//!   code. The plain text diagnostics of rustc (`error[E0308]: msg` and ` --> file:l:c`) are
//!   diagnostics with source `rustc` or `clippy`. All other lines are `Text`. In `CargoJson` the
//!   lines that are not JSON are checked for panics in the same way.
//! - `GoText`: `go build` and `go vet`. `# pkg` headers and tab lines are handled.
//! - `GoTestText`: the plain output of `go test` (also with `-v`).
//! - `GolangciJson`: the JSON of `golangci-lint run --out-format json`. It is read in `finish`.
//!
//! The caps: a `Text` is cut after `MAX_TEXT_CHARS` characters, a JSON line over
//! `MAX_JSON_LINE_BYTES` is not parsed, and at most `MAX_DIAGNOSTICS` diagnostics are returned per
//! run. The rest is only counted in `Done`. Nothing in this module panics on bad input.

use crate::json::{self, Json};
use std::borrow::Cow;

/// The most diagnostics one `LineParser` returns. More are counted in `Done` only.
pub const MAX_DIAGNOSTICS: usize = 5000;
/// The longest `Text` (characters). A longer line is cut and ends with `…`.
pub const MAX_TEXT_CHARS: usize = 4000;
/// The longest JSON line (bytes) that is parsed. A longer line is passed on as cut `Text`.
pub const MAX_JSON_LINE_BYTES: usize = 1024 * 1024;
/// The most bytes a message grows to by continuation lines.
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// The most lines a panic keeps in `rendered`.
const MAX_PANIC_LINES: usize = 200;
/// The most test names the Go test parser remembers.
const MAX_TEST_NAMES: usize = 2000;
/// The most test logs held back per test (Go test with `-v`).
const MAX_HELD_LOGS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
    Note,
    Help,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    /// The path as the tool printed it, relative to the working directory of the run. Empty when
    /// the finding has no location.
    pub file: String,
    /// 1-based, 0 when unknown.
    pub line: u32,
    /// 1-based byte column, 0 when unknown.
    pub column: u32,
    /// 0 when the tool gives no end.
    pub end_line: u32,
    /// 1-based byte column after the last byte, 0 when unknown.
    pub end_column: u32,
    /// The error code or lint name (`E0308`, `clippy::needless_return`, `errcheck`). For a test
    /// failure the test name, for a panic `panic`. Empty when there is none.
    pub code: String,
    pub message: String,
    /// What a terminal shows for this finding.
    pub rendered: String,
    /// `rustc`, `clippy`, `go`, `vet`, `golangci` or `test`.
    pub source: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    CargoJson,
    GoText,
    GolangciJson,
    GoTestText,
    /// Plain `cargo test` or `cargo run` output (no JSON).
    CargoTestText,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A line for the output pane.
    Text(String),
    Diagnostic(Diagnostic),
    /// The end. The counts include the diagnostics that were over the cap.
    Done { errors: usize, warnings: usize },
}

/// A diagnostic that waits for continuation lines.
struct Pending {
    diag: Diagnostic,
    /// `Some(indent)` for a test failure line (go test), `None` for a build line.
    test_indent: Option<usize>,
}

/// A panic of a Go test run, while its lines are read.
struct PanicState {
    message: String,
    lines: Vec<String>,
    in_stack: bool,
    frame: Option<(String, u32)>,
    test_func: Option<String>,
    last_func: Option<String>,
}

/// A panic of a Rust test run (or program), while its message lines are read.
struct CargoPanic {
    code: String,
    file: String,
    line: u32,
    column: u32,
    header: String,
    message: Vec<String>,
    /// The old form `panicked at 'msg', file:l:c`: the location comes after the message.
    old: bool,
}

/// A rustc diagnostic in plain text, while its lines are read.
struct RustText {
    severity: Severity,
    code: String,
    source: &'static str,
    message: String,
    file: String,
    line: u32,
    column: u32,
    end_column: u32,
    /// The column of the ` --> ` line, in characters.
    char_column: u32,
    has_location: bool,
    refined: bool,
    source_line: Option<String>,
    lines: Vec<String>,
}

/// Feeds on the lines of one run. Make one per run.
pub struct LineParser {
    format: Format,
    errors: usize,
    warnings: usize,
    emitted: usize,
    finished: bool,
    pending: Option<Pending>,
    // go test
    current_test: Option<String>,
    failed: Vec<String>,
    located: Vec<String>,
    held: Vec<(String, Vec<Diagnostic>)>,
    panic: Option<PanicState>,
    // golangci
    json_started: bool,
    json_buf: String,
    json_over: bool,
    // cargo test text
    cpanic: Option<CargoPanic>,
    csection: Option<String>,
    rtext: Option<RustText>,
}

impl LineParser {
    pub fn new(format: Format) -> LineParser {
        LineParser {
            format,
            errors: 0,
            warnings: 0,
            emitted: 0,
            finished: false,
            pending: None,
            current_test: None,
            failed: Vec::new(),
            located: Vec::new(),
            held: Vec::new(),
            panic: None,
            json_started: false,
            json_buf: String::new(),
            json_over: false,
            cpanic: None,
            csection: None,
            rtext: None,
        }
    }

    /// Takes one line (without its line break) of the stdout or the stderr of the process.
    pub fn push_line(&mut self, line: &str, is_stderr: bool) -> Vec<Event> {
        let mut out = Vec::new();
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        match self.format {
            Format::CargoJson => self.cargo_line(line, is_stderr, &mut out),
            Format::GoText => {
                let clean = strip_ansi(line);
                self.go_line(&clean, &mut out);
            }
            Format::GoTestText => {
                let clean = strip_ansi(line);
                self.gotest_line(&clean, &mut out);
            }
            Format::GolangciJson => self.golangci_line(line, is_stderr, &mut out),
            Format::CargoTestText => {
                let clean = strip_ansi(line);
                out.push(Event::Text(cut(&clean)));
                self.rust_test_text(&clean, &mut out, true);
            }
        }
        out
    }

    /// Ends the run. It gives the diagnostics that waited for more lines and then `Done`.
    /// `exit_code` is the code of the process. The counts come from the lines, not from the code.
    /// A second call gives `Done` again.
    pub fn finish(&mut self, exit_code: Option<i32>) -> Vec<Event> {
        let _ = exit_code;
        let mut out = Vec::new();
        if !self.finished {
            self.finished = true;
            match self.format {
                Format::CargoJson | Format::CargoTestText => {
                    self.finish_cpanic(&mut out);
                    self.flush_rust_text(&mut out);
                }
                Format::GoText => self.flush_pending(&mut out),
                Format::GoTestText => self.gotest_finish(&mut out),
                Format::GolangciJson => self.golangci_finish(&mut out),
            }
        }
        out.push(Event::Done { errors: self.errors, warnings: self.warnings });
        out
    }

    /// Counts a diagnostic. Gives true when it is under the cap and was added to `out`.
    fn emit(&mut self, d: Diagnostic, out: &mut Vec<Event>) -> bool {
        match d.severity {
            Severity::Error => self.errors += 1,
            Severity::Warning => self.warnings += 1,
            Severity::Note | Severity::Help => {}
        }
        if self.emitted < MAX_DIAGNOSTICS {
            self.emitted += 1;
            out.push(Event::Diagnostic(d));
            true
        } else {
            false
        }
    }

    fn flush_pending(&mut self, out: &mut Vec<Event>) {
        if let Some(p) = self.pending.take() {
            if p.test_indent.is_some() {
                self.settle_test_log(p.diag, out);
            } else {
                self.emit(p.diag, out);
            }
        }
    }

    // ---------------------------------------------------------------- cargo json

    fn cargo_line(&mut self, line: &str, is_stderr: bool, out: &mut Vec<Event>) {
        let t = line.trim();
        if is_stderr || !t.starts_with('{') || t.len() > MAX_JSON_LINE_BYTES {
            self.cargo_other_line(line, out);
            return;
        }
        let doc = match json::parse(t) {
            Ok(doc) => doc,
            Err(_) => {
                self.cargo_other_line(line, out);
                return;
            }
        };
        match doc.get_str("reason") {
            Some("compiler-message") => match doc.get("message") {
                Some(msg) => self.cargo_message(msg, out),
                None => out.push(Event::Text(cut(line))),
            },
            Some("compiler-artifact") | Some("build-finished") | Some("build-script-executed") => {}
            _ => out.push(Event::Text(cut(line))),
        }
    }

    /// A line of a `CargoJson` run that is not a cargo message: text, and maybe a test panic.
    fn cargo_other_line(&mut self, line: &str, out: &mut Vec<Event>) {
        out.push(Event::Text(cut(line)));
        let clean = strip_ansi(line);
        self.rust_test_text(&clean, out, false);
    }

    fn cargo_message(&mut self, msg: &Json, out: &mut Vec<Event>) {
        let message = msg.get_str("message").unwrap_or("");
        let rendered = match msg.get_str("rendered") {
            Some(r) if !r.trim().is_empty() => r.trim_end_matches('\n').to_owned(),
            _ => message.to_owned(),
        };
        let spans = msg.get_arr("spans").unwrap_or(&[]);
        let severity = match rustc_severity(msg.get_str("level").unwrap_or("")) {
            Some(s) => s,
            None => {
                // A failure note ("For more information about this error ..."): text only.
                push_rendered(&rendered, out);
                return;
            }
        };
        if spans.is_empty() && is_summary_message(message) {
            push_rendered(&rendered, out);
            return;
        }
        let code = msg.get("code").and_then(|c| c.get_str("code")).unwrap_or("");
        let source = if code.starts_with("clippy::") { "clippy" } else { "rustc" };
        let loc = rustc_location(spans).or_else(|| {
            msg.get_arr("children")
                .unwrap_or(&[])
                .iter()
                .find_map(|child| rustc_location(child.get_arr("spans").unwrap_or(&[])))
        });
        let (file, line, column, end_line, end_column) = match loc {
            Some(l) => (l.file, l.line, l.column, l.end_line, l.end_column),
            None => (String::new(), 0, 0, 0, 0),
        };
        let diag = Diagnostic {
            severity,
            file,
            line,
            column,
            end_line,
            end_column,
            code: code.to_owned(),
            message: cap_message(message),
            rendered: rendered.clone(),
            source,
        };
        if self.emit(diag, out) {
            push_rendered(&rendered, out);
        }
    }

    // ---------------------------------------------------------------- cargo test text

    /// The part of the cargo output that is not JSON: the panics of tests and, with `rustc_text`,
    /// the plain text diagnostics of rustc.
    fn rust_test_text(&mut self, line: &str, out: &mut Vec<Event>, rustc_text: bool) {
        if self.cpanic.is_some() && self.cpanic_line(line, out) {
            return;
        }
        if let Some(name) = line.strip_prefix("---- ").and_then(|r| r.strip_suffix(" stdout ----")) {
            self.flush_rust_text(out);
            self.csection = Some(name.to_owned());
            return;
        }
        if line == "failures:" || line.starts_with("test result:") {
            self.flush_rust_text(out);
            self.csection = None;
            return;
        }
        let is_test_line = line.starts_with("test ") && line.contains(" ... ");
        if is_test_line || line.starts_with("running ") {
            self.flush_rust_text(out);
        }
        // With --nocapture the panic follows `test a::b ... ` on the same line.
        let candidate = if is_test_line { line.split_once(" ... ").map(|(_, tail)| tail).unwrap_or(line) } else { line };
        if let Some((thread, rest)) = parse_panic_header(candidate) {
            self.start_cpanic(thread, rest, candidate, out);
            return;
        }
        if is_test_line {
            return;
        }
        if rustc_text {
            self.rust_text_line(line, out);
        }
    }

    fn start_cpanic(&mut self, thread: &str, rest: &str, header: &str, out: &mut Vec<Event>) {
        self.flush_rust_text(out);
        self.finish_cpanic(out);
        let code = match &self.csection {
            Some(s) => s.clone(),
            None if thread == "main" || thread == "<unnamed>" => String::new(),
            None => thread.to_owned(),
        };
        let mut p = CargoPanic {
            code,
            file: String::new(),
            line: 0,
            column: 0,
            header: header.to_owned(),
            message: Vec::new(),
            old: false,
        };
        if let Some((f, l, c)) = rest.strip_suffix(':').and_then(parse_loc) {
            p.file = f.to_owned();
            p.line = l;
            p.column = c;
            self.cpanic = Some(p);
        } else if let Some(after) = rest.strip_prefix('\'') {
            if let Some((msg, f, l, c)) = split_old_panic(after) {
                p.message.push(msg.to_owned());
                p.file = f.to_owned();
                p.line = l;
                p.column = c;
                self.cpanic = Some(p);
                self.finish_cpanic(out);
            } else {
                p.message.push(after.to_owned());
                p.old = true;
                self.cpanic = Some(p);
            }
        } else if let Some((f, l, c)) = parse_loc(rest) {
            p.file = f.to_owned();
            p.line = l;
            p.column = c;
            self.cpanic = Some(p);
            self.finish_cpanic(out);
        }
    }

    /// Reads a line while a panic is open. Gives true when the line was used up by the panic.
    fn cpanic_line(&mut self, line: &str, out: &mut Vec<Event>) -> bool {
        // 0 = keep reading, 1 = finish (line used), 2 = finish (line goes on), 3 = drop (line goes on)
        let mut step = 0;
        if let Some(p) = self.cpanic.as_mut() {
            if p.old {
                if let Some((msg, f, l, c)) = split_old_panic(line) {
                    p.message.push(msg.to_owned());
                    p.file = f.to_owned();
                    p.line = l;
                    p.column = c;
                    step = 1;
                } else if p.message.len() >= MAX_PANIC_LINES {
                    step = 3;
                } else {
                    p.message.push(line.to_owned());
                }
            } else if line.is_empty() {
                step = 1;
            } else if line.starts_with("note: run with")
                || line.starts_with("stack backtrace:")
                || line.starts_with("---- ")
                || line == "failures:"
                || line.starts_with("test result:")
                || parse_panic_header(line).is_some()
                || p.message.len() >= MAX_PANIC_LINES
            {
                step = 2;
            } else {
                p.message.push(line.to_owned());
            }
        }
        match step {
            1 => {
                self.finish_cpanic(out);
                true
            }
            2 => {
                self.finish_cpanic(out);
                false
            }
            3 => {
                self.cpanic = None;
                false
            }
            _ => true,
        }
    }

    fn finish_cpanic(&mut self, out: &mut Vec<Event>) {
        let p = match self.cpanic.take() {
            Some(p) => p,
            None => return,
        };
        let message = p.message.join("\n");
        let message = message.trim_end();
        let mut rendered = p.header;
        if !message.is_empty() {
            rendered.push('\n');
            rendered.push_str(message);
        }
        let diag = Diagnostic {
            severity: Severity::Error,
            file: p.file,
            line: p.line,
            column: p.column,
            end_line: 0,
            end_column: 0,
            code: p.code,
            message: cap_message(message),
            rendered,
            source: "test",
        };
        self.emit(diag, out);
    }

    /// A line of plain rustc output. A new header ends the diagnostic before it.
    fn rust_text_line(&mut self, line: &str, out: &mut Vec<Event>) {
        if line.trim().is_empty() {
            self.flush_rust_text(out);
            return;
        }
        if let Some((severity, code, message)) = parse_rustc_header(line) {
            match severity {
                Severity::Error | Severity::Warning => {
                    self.flush_rust_text(out);
                    if is_closing_text(message) {
                        return;
                    }
                    self.rtext = Some(RustText {
                        severity,
                        code: code.to_owned(),
                        source: if code.starts_with("clippy::") { "clippy" } else { "rustc" },
                        message: cap_message(message),
                        file: String::new(),
                        line: 0,
                        column: 0,
                        end_column: 0,
                        char_column: 0,
                        has_location: false,
                        refined: false,
                        source_line: None,
                        lines: vec![line.to_owned()],
                    });
                }
                Severity::Note | Severity::Help => {
                    if let Some(r) = self.rtext.as_mut() {
                        r.add_line(line);
                    }
                }
            }
            return;
        }
        if let Some(r) = self.rtext.as_mut() {
            r.add_line(line);
        }
    }

    fn flush_rust_text(&mut self, out: &mut Vec<Event>) {
        if let Some(r) = self.rtext.take() {
            let diag = Diagnostic {
                severity: r.severity,
                file: r.file,
                line: r.line,
                column: r.column,
                end_line: if r.end_column > 0 { r.line } else { 0 },
                end_column: r.end_column,
                code: r.code,
                message: r.message,
                rendered: r.lines.join("\n"),
                source: r.source,
            };
            self.emit(diag, out);
        }
    }

    // ---------------------------------------------------------------- go build and vet

    fn go_line(&mut self, line: &str, out: &mut Vec<Event>) {
        out.push(Event::Text(cut(line)));
        if line.starts_with('\t') {
            if let Some(p) = self.pending.as_mut() {
                append_continuation(&mut p.diag, line.trim_start_matches('\t'));
            }
            return;
        }
        self.flush_pending(out);
        if let Some(d) = go_build_diagnostic(line) {
            self.pending = Some(Pending { diag: d, test_indent: None });
        }
    }

    // ---------------------------------------------------------------- go test

    fn gotest_line(&mut self, line: &str, out: &mut Vec<Event>) {
        out.push(Event::Text(cut(line)));
        if self.panic.is_some() && self.panic_line(line, out) {
            return;
        }
        if line.trim().is_empty() {
            self.flush_pending(out);
            return;
        }
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        // `=== RUN   TestName`
        if indent == 0 && trimmed.starts_with("=== ") {
            self.flush_pending(out);
            let mut words = trimmed[4..].split_whitespace();
            let verb = words.next().unwrap_or("");
            if let (true, Some(name)) = (matches!(verb, "RUN" | "NAME" | "CONT"), words.next()) {
                self.current_test = Some(name.to_owned());
            }
            return;
        }
        // `--- FAIL: TestName (0.00s)`
        if let Some(rest) = trimmed.strip_prefix("--- ") {
            self.flush_pending(out);
            if let Some((status, tail)) = rest.split_once(": ") {
                let name = tail.split_whitespace().next().unwrap_or("").to_owned();
                if !name.is_empty() {
                    if status == "FAIL" {
                        if self.failed.len() < MAX_TEST_NAMES && !self.failed.contains(&name) {
                            self.failed.push(name.clone());
                        }
                        self.release_held(&name, out);
                    } else {
                        self.drop_held(&name);
                    }
                    self.current_test = Some(name);
                }
            }
            return;
        }
        if indent > 0 {
            // A log or failure line of a test: `    file_test.go:42: message`.
            if let Some((path, l, c, rest)) = split_go_location(trimmed) {
                self.flush_pending(out);
                let name = self.current_test.clone().unwrap_or_default();
                let diag = Diagnostic {
                    severity: Severity::Error,
                    file: path.to_owned(),
                    line: l,
                    column: c,
                    end_line: 0,
                    end_column: 0,
                    code: name,
                    message: cap_message(rest),
                    rendered: trimmed.to_owned(),
                    source: "test",
                };
                self.pending = Some(Pending { diag, test_indent: Some(indent) });
            } else if let Some(p) = self.pending.as_mut() {
                if matches!(p.test_indent, Some(i) if indent > i) {
                    append_continuation(&mut p.diag, trimmed);
                }
            }
            return;
        }
        if line.starts_with('\t') {
            if let Some(p) = self.pending.as_mut() {
                if p.test_indent.is_none() {
                    append_continuation(&mut p.diag, line.trim_start_matches('\t'));
                }
            }
            return;
        }
        self.flush_pending(out);
        if let Some(rest) = line.strip_prefix("panic: ").or_else(|| line.strip_prefix("fatal error: ")) {
            let message = rest.strip_suffix(" [recovered]").unwrap_or(rest);
            self.panic = Some(PanicState {
                message: cap_message(message),
                lines: vec![line.to_owned()],
                in_stack: false,
                frame: None,
                test_func: None,
                last_func: None,
            });
            return;
        }
        if is_go_stream_marker(line) {
            if line.starts_with("FAIL") || line.starts_with("ok") || line.starts_with('?') {
                self.current_test = None;
            }
            return;
        }
        if let Some(d) = go_build_diagnostic(line) {
            self.pending = Some(Pending { diag: d, test_indent: None });
        }
    }

    /// Reads a line while a panic is open. Gives true when the line belongs to the panic.
    fn panic_line(&mut self, line: &str, out: &mut Vec<Event>) -> bool {
        let mut done = false;
        let mut consumed = true;
        if let Some(p) = self.panic.as_mut() {
            if p.in_stack {
                if line.is_empty() {
                    done = true;
                } else if let Some(frame_line) = line.strip_prefix('\t') {
                    push_capped(&mut p.lines, line);
                    if let Some((path, l)) = parse_go_frame(frame_line) {
                        if p.test_func.is_none() {
                            p.test_func = p.last_func.as_deref().and_then(go_test_func).map(str::to_owned);
                        }
                        if p.frame.is_none() && !is_go_std_frame(path) {
                            p.frame = Some((path.to_owned(), l));
                        }
                    }
                } else if !is_go_stream_marker(line) && (line.contains('(') || line.starts_with("created by ")) {
                    push_capped(&mut p.lines, line);
                    p.last_func = Some(line.to_owned());
                } else {
                    done = true;
                    consumed = false;
                }
            } else if line.is_empty() || line.starts_with('\t') || line.starts_with('[') {
                push_capped(&mut p.lines, line);
            } else if line.starts_with("goroutine ") && line.ends_with(':') {
                push_capped(&mut p.lines, line);
                p.in_stack = true;
            } else {
                done = true;
                consumed = false;
            }
        }
        if done {
            self.finish_panic(out);
        }
        consumed
    }

    fn finish_panic(&mut self, out: &mut Vec<Event>) {
        let p = match self.panic.take() {
            Some(p) => p,
            None => return,
        };
        let (file, line) = p.frame.unwrap_or_default();
        // The test the panic belongs to: the one named in the stack, else the running one.
        let test = match (&p.test_func, &self.current_test) {
            (Some(f), Some(cur)) if cur == f || cur.starts_with(&format!("{}/", f)) => Some(cur.clone()),
            (Some(f), _) => Some(f.clone()),
            (None, cur) => cur.clone(),
        };
        if let Some(t) = test {
            self.note_located(&t);
        }
        let mut rendered = p.lines.join("\n");
        while rendered.ends_with('\n') {
            rendered.pop();
        }
        let diag = Diagnostic {
            severity: Severity::Error,
            file,
            line,
            column: 0,
            end_line: 0,
            end_column: 0,
            code: "panic".to_owned(),
            message: p.message,
            rendered,
            source: "test",
        };
        self.emit(diag, out);
    }

    fn note_located(&mut self, name: &str) {
        if !name.is_empty() && self.located.len() < MAX_TEST_NAMES {
            self.located.push(name.to_owned());
        }
    }

    /// A log line of a test was complete. A failed test (or an unknown one) gives it out. A test
    /// that is still running holds it back until its `--- FAIL` or `--- PASS` line.
    fn settle_test_log(&mut self, diag: Diagnostic, out: &mut Vec<Event>) {
        let name = diag.code.clone();
        if name.is_empty() || self.failed.contains(&name) {
            self.note_located(&name);
            self.emit(diag, out);
            return;
        }
        match self.held.iter_mut().find(|(n, _)| *n == name) {
            Some((_, logs)) => {
                if logs.len() < MAX_HELD_LOGS {
                    logs.push(diag);
                }
            }
            None => {
                if self.held.len() < MAX_TEST_NAMES {
                    self.held.push((name, vec![diag]));
                }
            }
        }
    }

    fn release_held(&mut self, name: &str, out: &mut Vec<Event>) {
        if let Some(pos) = self.held.iter().position(|(n, _)| n == name) {
            let (_, logs) = self.held.remove(pos);
            for d in logs {
                self.note_located(name);
                self.emit(d, out);
            }
        }
    }

    fn drop_held(&mut self, name: &str) {
        if let Some(pos) = self.held.iter().position(|(n, _)| n == name) {
            self.held.remove(pos);
        }
    }

    fn gotest_finish(&mut self, out: &mut Vec<Event>) {
        self.flush_pending(out);
        self.finish_panic(out);
        // Tests that never reached `--- PASS` or `--- FAIL` (the run was cut): give their logs.
        let held = std::mem::take(&mut self.held);
        for (name, logs) in held {
            for d in logs {
                self.note_located(&name);
                self.emit(d, out);
            }
        }
        // A failed test without a located finding (and without failed subtests) gets one entry
        // without a location, so that it does not vanish from the list.
        let failed = self.failed.clone();
        for name in &failed {
            let prefix = format!("{}/", name);
            let has_located = self.located.iter().any(|l| l == name || l.starts_with(&prefix));
            let has_sub = failed.iter().any(|f| f.starts_with(&prefix));
            if has_located || has_sub {
                continue;
            }
            let diag = Diagnostic {
                severity: Severity::Error,
                file: String::new(),
                line: 0,
                column: 0,
                end_line: 0,
                end_column: 0,
                code: name.clone(),
                message: String::new(),
                rendered: format!("--- FAIL: {}", name),
                source: "test",
            };
            self.emit(diag, out);
        }
    }

    // ---------------------------------------------------------------- golangci json

    fn golangci_line(&mut self, line: &str, is_stderr: bool, out: &mut Vec<Event>) {
        if is_stderr {
            out.push(Event::Text(cut(line)));
            return;
        }
        if !self.json_started {
            if line.trim_start().starts_with('{') {
                self.json_started = true;
            } else {
                out.push(Event::Text(cut(line)));
                return;
            }
        }
        if self.json_over {
            return;
        }
        if self.json_buf.len() + line.len() + 1 > json::MAX_INPUT_BYTES {
            self.json_over = true;
            return;
        }
        self.json_buf.push_str(line);
        self.json_buf.push('\n');
    }

    fn golangci_finish(&mut self, out: &mut Vec<Event>) {
        let buf = std::mem::take(&mut self.json_buf);
        if buf.is_empty() {
            return;
        }
        let doc = match json::parse_prefix(&buf) {
            Ok((doc, _)) => doc,
            Err(_) => {
                // Not a document: show what came, cut, so that the pane is not empty.
                for l in buf.lines().take(50) {
                    out.push(Event::Text(cut(l)));
                }
                return;
            }
        };
        for issue in doc.get_arr("Issues").unwrap_or(&[]) {
            let linter = issue.get_str("FromLinter").unwrap_or("");
            let text = issue.get_str("Text").unwrap_or("");
            let severity = match issue.get_str("Severity").unwrap_or("") {
                "error" => Severity::Error,
                "info" | "note" => Severity::Note,
                _ => Severity::Warning,
            };
            let pos = issue.get("Pos");
            let file = pos.and_then(|p| p.get_str("Filename")).unwrap_or("");
            let line = pos.and_then(|p| p.get_u64("Line")).map(clamp_u32).unwrap_or(0);
            let column = pos.and_then(|p| p.get_u64("Column")).map(clamp_u32).unwrap_or(0);
            let mut rendered = format!("{}:{}:{}: {} ({})", file, line, column, text, linter);
            for src in issue.get_arr("SourceLines").unwrap_or(&[]).iter().take(20) {
                if let Some(s) = src.as_str() {
                    rendered.push('\n');
                    rendered.push_str(s);
                }
            }
            let diag = Diagnostic {
                severity,
                file: file.to_owned(),
                line,
                column,
                end_line: 0,
                end_column: 0,
                code: linter.to_owned(),
                message: cap_message(text),
                rendered: rendered.clone(),
                source: "golangci",
            };
            if self.emit(diag, out) {
                push_rendered(&rendered, out);
            }
        }
    }
}

// -------------------------------------------------------------------- helpers

fn clamp_u32(n: u64) -> u32 {
    if n > u32::MAX as u64 {
        u32::MAX
    } else {
        n as u32
    }
}

/// The line cut to `MAX_TEXT_CHARS` characters (with `…` at the end when it was cut).
fn cut(line: &str) -> String {
    if line.len() <= MAX_TEXT_CHARS {
        return line.to_owned();
    }
    match line.char_indices().nth(MAX_TEXT_CHARS) {
        Some((i, _)) => {
            let mut s = line.get(..i).unwrap_or("").to_owned();
            s.push('\u{2026}');
            s
        }
        None => line.to_owned(),
    }
}

fn cap_message(message: &str) -> String {
    if message.len() <= MAX_MESSAGE_BYTES {
        return message.to_owned();
    }
    let mut end = MAX_MESSAGE_BYTES;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message.get(..end).unwrap_or("").to_owned()
}

fn push_capped(lines: &mut Vec<String>, line: &str) {
    if lines.len() < MAX_PANIC_LINES {
        lines.push(line.to_owned());
    }
}

fn push_rendered(rendered: &str, out: &mut Vec<Event>) {
    for l in rendered.split('\n') {
        out.push(Event::Text(cut(l)));
    }
}

fn append_continuation(diag: &mut Diagnostic, text: &str) {
    if diag.message.len() + text.len() + 1 > MAX_MESSAGE_BYTES {
        return;
    }
    diag.message.push('\n');
    diag.message.push_str(text);
    diag.rendered.push('\n');
    diag.rendered.push_str(text);
}

/// Removes the colour sequences of a terminal.
fn strip_ansi(line: &str) -> Cow<'_, str> {
    if !line.contains('\u{1b}') {
        return Cow::Borrowed(line);
    }
    let b = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    let mut seg = 0;
    while i < b.len() {
        if b[i] == 0x1b {
            out.push_str(line.get(seg..i).unwrap_or(""));
            i += 1;
            if b.get(i) == Some(&b'[') {
                i += 1;
                while let Some(&c) = b.get(i) {
                    i += 1;
                    if (0x40..=0x7e).contains(&c) {
                        break;
                    }
                }
            }
            seg = i;
        } else {
            i += 1;
        }
    }
    out.push_str(line.get(seg..).unwrap_or(""));
    Cow::Owned(out)
}

// -------------------------------------------------------------------- rust text

impl RustText {
    /// Takes a line of the diagnostic: the location, the code of the lint, the source line and its
    /// underline (they give the byte column and the end of the range).
    fn add_line(&mut self, line: &str) {
        if self.lines.len() < MAX_PANIC_LINES {
            self.lines.push(line.to_owned());
        }
        let t = line.trim_start();
        if !self.has_location {
            if let Some(loc) = t.strip_prefix("--> ") {
                if let Some((f, l, c)) = parse_loc(loc.trim_end()) {
                    self.file = f.to_owned();
                    self.line = l;
                    self.column = c;
                    self.char_column = c;
                    self.has_location = true;
                }
            }
            return;
        }
        if self.code.is_empty() {
            if let Some(rest) = t.strip_prefix("= note: `#[") {
                if let Some((kind, after)) = rest.split_once('(') {
                    if matches!(kind, "warn" | "deny" | "forbid") {
                        if let Some(name) = after.split(')').next() {
                            self.code = name.to_owned();
                            if name.starts_with("clippy::") {
                                self.source = "clippy";
                            }
                        }
                    }
                }
            }
        }
        if self.refined {
            return;
        }
        if let Some((num, content)) = split_gutter(line) {
            match num {
                Some(n) if n == self.line && self.source_line.is_none() => {
                    self.column = byte_column(Some(content), self.char_column);
                    self.source_line = Some(content.to_owned());
                }
                None => {
                    if let Some(src) = &self.source_line {
                        if let Some(start) = content.chars().position(|c| c == '^') {
                            if start + 1 == self.char_column as usize {
                                let run = content.chars().skip(start).take_while(|c| *c == '^').count();
                                self.end_column = byte_column(Some(src), self.char_column + run as u32);
                                self.refined = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// `thread 'name' panicked at REST`. Gives the thread name and REST. A thread id after the name
/// (`thread 'main' (4242) panicked at`) is skipped.
fn parse_panic_header(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("thread '")?;
    let idx = rest.find(" panicked at ")?;
    let mut head = rest.get(..idx)?;
    if head.ends_with(')') {
        if let Some(open) = head.rfind(" (") {
            let id = head.get(open + 2..head.len() - 1)?;
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                head = head.get(..open)?;
            }
        }
    }
    let name = head.strip_suffix('\'')?;
    let after = rest.get(idx + " panicked at ".len()..)?;
    Some((name, after))
}

/// `path:line:col` (the path may hold colons, as `C:\x`).
fn parse_loc(text: &str) -> Option<(&str, u32, u32)> {
    let mut parts = text.rsplitn(3, ':');
    let col = parts.next()?;
    let line = parts.next()?;
    let path = parts.next()?;
    if path.is_empty() {
        return None;
    }
    let (c, ce) = read_digits(col.as_bytes(), 0)?;
    let (l, le) = read_digits(line.as_bytes(), 0)?;
    if ce != col.len() || le != line.len() {
        return None;
    }
    Some((path, l, c))
}

/// The end of the old panic form: `msg', path:line:col`. Gives the message and the location.
fn split_old_panic(text: &str) -> Option<(&str, &str, u32, u32)> {
    let mut end = text.len();
    loop {
        let pos = text.get(..end)?.rfind("', ")?;
        if let Some((f, l, c)) = parse_loc(text.get(pos + 3..)?.trim_end()) {
            return Some((text.get(..pos)?, f, l, c));
        }
        end = pos;
    }
}

/// The header of a plain rustc diagnostic: `error[E0308]: message`, `warning: message`.
fn parse_rustc_header(line: &str) -> Option<(Severity, &str, &str)> {
    let (severity, rest) = if let Some(r) = line.strip_prefix("error") {
        (Severity::Error, r)
    } else if let Some(r) = line.strip_prefix("warning") {
        (Severity::Warning, r)
    } else if let Some(r) = line.strip_prefix("note") {
        (Severity::Note, r)
    } else if let Some(r) = line.strip_prefix("help") {
        (Severity::Help, r)
    } else {
        return None;
    };
    let (code, rest) = match rest.strip_prefix('[') {
        Some(r) => {
            let end = r.find(']')?;
            (r.get(..end)?, r.get(end + 1..)?)
        }
        None => ("", rest),
    };
    if !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':') {
        return None;
    }
    let message = rest.strip_prefix(": ")?;
    Some((severity, code, message))
}

/// The closing lines of cargo's plain output are no findings: the summary of rustc, "could not
/// compile", "test failed, to rerun", "`pkg` (lib) generated 2 warnings".
fn is_closing_text(message: &str) -> bool {
    is_summary_message(message)
        || message.starts_with("test failed")
        || message.starts_with("process didn't exit successfully")
        || (message.starts_with('`') && message.contains(" generated "))
}

/// A line of a code snippet: `12 |     source` gives (Some(12), source), `   |   ^^^` gives
/// (None, "  ^^^").
fn split_gutter(line: &str) -> Option<(Option<u32>, &str)> {
    let t = line.trim_start_matches(' ');
    let digits = t.bytes().take_while(|b| b.is_ascii_digit()).count();
    let num = if digits > 0 { Some(t.get(..digits)?.parse::<u32>().ok()?) } else { None };
    let rest = t.get(digits..)?;
    let rest = if digits > 0 { rest.strip_prefix(' ')? } else { rest };
    let content = rest.strip_prefix('|')?;
    Some((num, content.strip_prefix(' ').unwrap_or(content)))
}

// -------------------------------------------------------------------- rustc

/// The severity of a rustc level. `None` for a failure note (it is text only).
fn rustc_severity(level: &str) -> Option<Severity> {
    if level.starts_with("error") {
        return Some(Severity::Error);
    }
    match level {
        "warning" => Some(Severity::Warning),
        "note" => Some(Severity::Note),
        "help" => Some(Severity::Help),
        "failure-note" => None,
        _ => Some(Severity::Note),
    }
}

/// The closing lines of a build: "aborting due to 2 previous errors", "3 warnings emitted".
fn is_summary_message(message: &str) -> bool {
    if message.starts_with("aborting due to") || message.starts_with("could not compile") {
        return true;
    }
    let mut words = message.split(' ');
    let first = words.next().unwrap_or("");
    if !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit()) {
        let rest = words.collect::<Vec<_>>().join(" ");
        return rest == "warning emitted" || rest == "warnings emitted" || rest.starts_with("warning emitted") || rest.starts_with("warnings emitted");
    }
    false
}

struct RustLoc {
    file: String,
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
}

/// The primary span (else the first) of a rustc message, as a location.
fn rustc_location(spans: &[Json]) -> Option<RustLoc> {
    let span = spans
        .iter()
        .find(|s| s.get_bool("is_primary") == Some(true))
        .or_else(|| spans.first())?;
    let file = span.get_str("file_name")?;
    let line = clamp_u32(span.get_u64("line_start").unwrap_or(0));
    let end_line = clamp_u32(span.get_u64("line_end").unwrap_or(0));
    let col_start = clamp_u32(span.get_u64("column_start").unwrap_or(0));
    let col_end = clamp_u32(span.get_u64("column_end").unwrap_or(0));
    let texts = span.get_arr("text");
    let first = texts.and_then(|t| t.first()).and_then(|t| t.get_str("text"));
    let last_index = end_line.saturating_sub(line) as usize;
    let last = texts.and_then(|t| t.get(last_index)).and_then(|t| t.get_str("text"));
    Some(RustLoc {
        file: file.to_owned(),
        line,
        column: byte_column(first, col_start),
        end_line,
        end_column: byte_column(last, col_end),
    })
}

/// Turns a 1-based column in characters into a 1-based column in bytes, using the source line.
/// Without the line the characters are taken as bytes. Column 0 stays 0.
fn byte_column(source_line: Option<&str>, col: u32) -> u32 {
    if col == 0 {
        return 0;
    }
    let want = (col - 1) as usize;
    match source_line {
        None => col,
        Some(t) => {
            let mut bytes = 0usize;
            let mut seen = 0usize;
            for ch in t.chars() {
                if seen == want {
                    break;
                }
                bytes += ch.len_utf8();
                seen += 1;
            }
            // A column behind the end of the line: the missing characters count as one byte each.
            bytes += want - seen;
            clamp_u32(bytes as u64 + 1)
        }
    }
}

// -------------------------------------------------------------------- go

/// The analyzers of `go vet`. A message that starts with `name: ` of one of them is a vet finding.
static VET_ANALYZERS: &[&str] = &[
    "appends", "asmdecl", "assign", "atomic", "atomicalign", "bools", "buildtag", "cgocall", "composites",
    "copylocks", "defers", "directive", "errorsas", "framepointer", "hostport", "httpresponse", "ifaceassert",
    "loopclosure", "lostcancel", "nilfunc", "printf", "shift", "sigchanyzer", "slog", "stdmethods", "stdversion",
    "stringintconv", "structtag", "testinggoroutine", "tests", "timeformat", "unmarshal", "unreachable",
    "unsafeptr", "unusedresult", "unusedwrite", "waitgroup",
];

/// Pieces of messages that only `go vet` prints. A guess for output without the `vet:` prefix.
static VET_SHAPES: &[&str] = &[
    "unreachable code",
    "self-assignment of",
    "composite literal uses unkeyed fields",
    "passes lock by value",
    "copies lock value",
    "captured by func literal",
    "the cancel function",
    "struct field tag",
    "possible misuse of unsafe.Pointer",
    "possible formatting directive",
    "has arg ",
    " of wrong type",
    "call has arguments but no formatting directives",
    "arg list ends with redundant newline",
    "suspect or:",
    "suspect and:",
    "redundant or:",
    "redundant and:",
    "format %",
];

/// Lines of the go tools that are not findings: headers, results, exit lines.
fn is_go_stream_marker(line: &str) -> bool {
    line.starts_with("--- ")
        || line.starts_with("=== ")
        || line.starts_with("FAIL")
        || line.starts_with("ok ")
        || line.starts_with("ok\t")
        || line.starts_with("PASS")
        || line.starts_with("exit status")
        || line.starts_with("? ")
        || line.starts_with("?\t")
        || line.starts_with("panic:")
        || line.starts_with("# ")
}

/// Reads `path:line:col: message` or `path:line: message`. Gives path, line, column (0 when the
/// tool gave none) and the message. The path may be `./file.go`, relative or absolute.
fn split_go_location(line: &str) -> Option<(&str, u32, u32, &str)> {
    let b = line.as_bytes();
    for (p, &c) in b.iter().enumerate() {
        if c != b':' || p == 0 {
            continue;
        }
        let path = match line.get(..p) {
            Some(path) => path,
            None => continue,
        };
        let (n1, e1) = match read_digits(b, p + 1) {
            Some(v) => v,
            None => continue,
        };
        if b.get(e1) != Some(&b':') {
            continue;
        }
        let (line_no, col, after) = match read_digits(b, e1 + 1) {
            Some((n2, e2)) if b.get(e2) == Some(&b':') => (n1, n2, e2 + 1),
            _ => (n1, 0, e1 + 1),
        };
        match b.get(after) {
            None | Some(&b' ') => {}
            Some(_) => continue,
        }
        if !go_path_ok(path) {
            continue;
        }
        let rest = line.get(after..).unwrap_or("");
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        return Some((path, line_no, col, rest));
    }
    None
}

fn read_digits(b: &[u8], from: usize) -> Option<(u32, usize)> {
    let mut i = from;
    let mut n: u64 = 0;
    while let Some(&c) = b.get(i) {
        if !c.is_ascii_digit() {
            break;
        }
        n = (n * 10 + (c - b'0') as u64).min(u32::MAX as u64);
        i += 1;
    }
    if i == from {
        None
    } else {
        Some((n as u32, i))
    }
}

fn go_path_ok(path: &str) -> bool {
    if path.starts_with(char::is_whitespace) {
        return false;
    }
    // A colon belongs to the path only as the drive of a Windows path (`C:\x\a.go`).
    let b = path.as_bytes();
    let drive = b.len() > 2 && b[1] == b':' && b[0].is_ascii_alphabetic();
    let body = if drive { path.get(2..).unwrap_or("") } else { path };
    if body.contains(':') {
        return false;
    }
    !path.contains(char::is_whitespace) || path.ends_with(".go")
}

/// A line of `go build`, `go vet` or the build part of `go test`. `None` when it is not a finding.
fn go_build_diagnostic(line: &str) -> Option<Diagnostic> {
    let (body, vet_prefix) = match line.strip_prefix("vet: ") {
        Some(b) => (b, true),
        None => (line, false),
    };
    let (path, l, c, rest) = split_go_location(body)?;
    let mut vet = vet_prefix;
    let mut code = "";
    let mut message = rest;
    if let Some((name, tail)) = rest.split_once(": ") {
        if VET_ANALYZERS.contains(&name) {
            code = name;
            message = tail;
            vet = true;
        }
    }
    if !vet && VET_SHAPES.iter().any(|s| rest.contains(s)) {
        vet = true;
    }
    Some(Diagnostic {
        severity: if vet { Severity::Warning } else { Severity::Error },
        file: path.to_owned(),
        line: l,
        column: c,
        end_line: 0,
        end_column: 0,
        code: code.to_owned(),
        message: cap_message(message),
        rendered: line.to_owned(),
        source: if vet { "vet" } else { "go" },
    })
}

/// The file and line of a stack line: `/path/file.go:123 +0x1d` (the tab is already removed).
fn parse_go_frame(frame: &str) -> Option<(&str, u32)> {
    let frame = frame.trim_start_matches('\t');
    let loc = match frame.rfind(" +0x") {
        Some(i) => frame.get(..i)?,
        None => frame,
    };
    let (path, digits) = loc.rsplit_once(':')?;
    if path.is_empty() {
        return None;
    }
    let (n, end) = read_digits(digits.as_bytes(), 0)?;
    if end != digits.len() {
        return None;
    }
    Some((path, n))
}

/// A frame of the Go runtime or of the testing package is not where the user's bug is.
fn is_go_std_frame(path: &str) -> bool {
    let p = path.replace('\\', "/");
    p.starts_with('<')
        || p.starts_with("runtime/")
        || p.starts_with("testing/")
        || ["/src/runtime/", "/src/testing/", "/src/reflect/", "/src/sync/", "/src/internal/"]
            .iter()
            .any(|d| p.contains(d))
}

/// The test function of a stack function line (`example.com/foo.TestIndex.func1(0xc0)` gives
/// `TestIndex`).
fn go_test_func(func_line: &str) -> Option<&str> {
    let head = func_line.split('(').next()?;
    let tail = head.rsplit('/').next()?;
    let mut parts = tail.split('.');
    parts.next()?;
    let name = parts.next()?;
    ["Test", "Benchmark", "Fuzz", "Example"].iter().any(|p| name.starts_with(p)).then_some(name)
}

#[cfg(test)]
#[path = "diag_test.rs"]
mod tests;
