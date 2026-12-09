//! The debug server's ops of AzCode: what a scenario file needs to drive the editor and to read what it holds,
//! so that it asserts the state and not only the words on the screen. They exist only where the debug server
//! does: a shipped build has no server to call them.
//!
//! `azcode_state` answers what the window holds. `azcode_command` runs a command by its name (the ids of the
//! keymaps: `go-to-definition`, `cargo-check`). `azcode_open` opens a file of the folder, `azcode_caret` puts
//! the caret, `azcode_set_text` replaces the text of the file in front, `azcode_pick` picks a row of the list of
//! places in the palette. `azcode_wait_index`, `azcode_wait_run` and `azcode_wait_format` answer `pending` until
//! the code index is ready, the tool has ended, the formatter is done.

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    error::CustomE2eOpResult,
    json::Json,
    prelude::*,
    str::String as AzString,
    time::{Duration, SystemTimeDiff},
};

use crate::{
    actions::{self, Action},
    app::{AppState, PaletteKind},
    buffer::Pos,
    commands, navigate, palette,
};

/// The op that reports what the window holds.
pub const STATE_OP: &str = "azcode_state";
/// The op that runs a command by its name.
pub const COMMAND_OP: &str = "azcode_command";
/// The op that opens a file of the folder by its key.
pub const OPEN_OP: &str = "azcode_open";
/// The op that puts the caret of the file in front (lines and columns count from 0).
pub const CARET_OP: &str = "azcode_caret";
/// The op that replaces the text of the file in front.
pub const SET_TEXT_OP: &str = "azcode_set_text";
/// The op that types into the field of the palette.
pub const QUERY_OP: &str = "azcode_query";
/// The op that picks row `index` of the list of places in the palette.
pub const PICK_OP: &str = "azcode_pick";
/// The op that waits for the code index (also while the sample's files are being written).
pub const WAIT_INDEX_OP: &str = "azcode_wait_index";
/// The op that waits for the tool of the Compile tab to end.
pub const WAIT_RUN_OP: &str = "azcode_wait_run";
/// The op that waits for the formatters to be done.
pub const WAIT_FORMAT_OP: &str = "azcode_wait_format";

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for (name, summary, description, args) in [
        (
            STATE_OP,
            "what the window holds: the folder, the file in front and its caret, the palette, the code index, the run",
            "Answers one JSON object: workspace, file, line, column, lines, dirty, text_first_line, line_text (the text of the caret's line), notice, palette (none, files, commands, buffers, places or symbols), rows (the places listed), first_row, index (none, opening or ready), index_done, index_total, back, tabs, run (none, running or ended), run_exit, run_errors, run_warnings, run_command, problems.",
            "[]",
        ),
        (
            COMMAND_OP,
            "run a command by its name",
            "command: a command id of the keymaps (go-to-definition, navigate-back, go-to-symbol, cargo-check, format-file). The same as the key, the menu or the palette runs.",
            "[{\"name\":\"command\",\"type\":\"string\"}]",
        ),
        (
            OPEN_OP,
            "open a file of the folder",
            "key: the file's key in the folder (src/main.rs).",
            "[{\"name\":\"key\",\"type\":\"string\"}]",
        ),
        (
            CARET_OP,
            "put the caret of the file in front",
            "line and column count from 0 (the column in bytes of the line).",
            "[{\"name\":\"line\",\"type\":\"integer\"},{\"name\":\"column\",\"type\":\"integer\"}]",
        ),
        (
            SET_TEXT_OP,
            "replace the text of the file in front",
            "text: the new text, one undo step; the file is not saved.",
            "[{\"name\":\"text\",\"type\":\"string\"}]",
        ),
        (
            QUERY_OP,
            "type into the field of the palette",
            "text: what the field holds afterwards, as if it were typed (the folder's symbols follow it).",
            "[{\"name\":\"text\",\"type\":\"string\"}]",
        ),
        (
            PICK_OP,
            "pick a row of the list of places in the palette",
            "index: the row of the list as the palette was given it (the first row is 0).",
            "[{\"name\":\"index\",\"type\":\"integer\"}]",
        ),
        (
            WAIT_INDEX_OP,
            "wait until the code index is ready",
            "Answers pending while the index is being opened, an error when no folder is open.",
            "[]",
        ),
        (
            WAIT_RUN_OP,
            "wait until the tool of the Compile tab has ended",
            "Answers pending while it runs, an error when none was started.",
            "[]",
        ),
        (
            WAIT_FORMAT_OP,
            "wait until the formatters are done",
            "Answers pending while a formatter runs.",
            "[]",
        ),
    ] {
        let def = format!(
            "{{\"name\":\"{name}\",\"summary\":\"{summary}\",\"description\":\"{description}\",\"args\":{args},\"examples\":[]}}"
        );
        let json = Json::parse(AzString::from(def.as_str())).into_result().unwrap_or_else(|_| Json::null());
        config.add_e2e_command(AzString::from(name), json, on_op);
    }
}

fn answer(json: &serde_json::Value) -> CustomE2eOpResult {
    CustomE2eOpResult { handled: true, json: AzString::from(json.to_string()) }
}

fn fail(why: &str) -> CustomE2eOpResult {
    answer(&serde_json::json!({ "success": false, "error": why }))
}

fn pending() -> CustomE2eOpResult {
    answer(&serde_json::json!({ "success": true, "pending": true }))
}

/// The arguments of an op as JSON (none: null).
fn args_of(args: &AzString) -> serde_json::Value {
    serde_json::from_str(args.as_str()).unwrap_or(serde_json::Value::Null)
}

fn number_of(args: &serde_json::Value, key: &str) -> usize {
    args.get(key).and_then(serde_json::Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
}

fn text_of<'a>(args: &'a serde_json::Value, key: &str) -> &'a str {
    args.get(key).and_then(serde_json::Value::as_str).unwrap_or("")
}

/// What `azcode_state` answers.
fn state_json(st: &AppState) -> serde_json::Value {
    let (file, line, column, lines, dirty, first, line_text) = match st.tabs.active() {
        Some(doc) => {
            let (_, head) = doc.selection();
            (
                doc.key.clone(),
                head.line,
                head.column,
                doc.line_count,
                doc.dirty,
                doc.with_text(|t| t.buffer.line(0)).unwrap_or_default(),
                doc.with_text(|t| t.buffer.line(head.line)).unwrap_or_default(),
            )
        }
        None => (String::new(), 0, 0, 0, false, String::new(), String::new()),
    };
    let palette = match st.palette.as_ref().map(|p| p.kind) {
        None => "none",
        Some(PaletteKind::Files) => "files",
        Some(PaletteKind::Commands) => "commands",
        Some(PaletteKind::Buffers) => "buffers",
        Some(PaletteKind::Places) => "places",
        Some(PaletteKind::Symbols) => "symbols",
    };
    let (index, done, total) = match (st.code.ready().is_some(), st.code.opening) {
        (true, _) => ("ready", 0, 0),
        (false, Some(o)) => ("opening", o.done, o.total),
        (false, None) => ("none", 0, 0),
    };
    let run = st.compile.run.as_ref();
    let run_state = match run {
        None => "none",
        Some(r) if r.running => "running",
        Some(_) => "ended",
    };
    serde_json::json!({
        "success": true,
        "workspace": st.workspace.as_ref().map(|w| w.root.name.clone()).unwrap_or_default(),
        "file": file,
        "line": line,
        "column": column,
        "lines": lines,
        "dirty": dirty,
        "text_first_line": first,
        "line_text": line_text,
        "notice": st.notice,
        "palette": palette,
        "rows": st.places.len(),
        "first_row": st.places.first().map(|r| r.label.clone()).unwrap_or_default(),
        "index": index,
        "index_done": done,
        "index_total": total,
        "back": st.back.len(),
        "tabs": st.tabs.docs.len(),
        "run": run_state,
        "run_exit": run.and_then(|r| r.exit),
        "run_errors": run.map_or(0, |r| r.results.errors()),
        "run_warnings": run.map_or(0, |r| r.results.warnings()),
        "run_command": run.map(|r| r.command.clone()).unwrap_or_default(),
        "problems": st.diag.problems().len(),
    })
}

/// The window is built again once, after an op changed what it shows.
extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    let op = name.as_str();
    if ![STATE_OP, COMMAND_OP, OPEN_OP, CARET_OP, SET_TEXT_OP, QUERY_OP, PICK_OP, WAIT_INDEX_OP, WAIT_RUN_OP, WAIT_FORMAT_OP].contains(&op) {
        return CustomE2eOpResult { handled: false, json: AzString::from("") };
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return fail("no app state");
    };
    let st = &mut *guard;
    let args = args_of(&args);
    let result = match op {
        STATE_OP => return answer(&state_json(st)),
        WAIT_INDEX_OP => {
            return if st.code.ready().is_some() {
                answer(&state_json(st))
            } else if st.code.busy() || st.sample {
                pending()
            } else {
                fail("no code index: no folder is open")
            };
        }
        WAIT_RUN_OP => {
            return match st.compile.run.as_ref() {
                None => fail("no tool was started"),
                Some(r) if r.running => pending(),
                Some(_) => answer(&state_json(st)),
            };
        }
        WAIT_FORMAT_OP => {
            return if st.format.jobs.is_empty() { answer(&state_json(st)) } else { pending() };
        }
        COMMAND_OP => match Action::from_name(text_of(&args, "command")) {
            Some(action) => {
                actions::run(st, &mut info, &app, action);
                Ok(())
            }
            None => Err(format!("no command named {}", text_of(&args, "command"))),
        },
        OPEN_OP => {
            commands::open_file(st, &mut info, &app, text_of(&args, "key"));
            Ok(())
        }
        CARET_OP => match st.tabs.active_mut() {
            Some(doc) => {
                let at = Pos::new(number_of(&args, "line"), number_of(&args, "column"));
                doc.put_selection(at, at);
                Ok(())
            }
            None => Err("no file in front".to_string()),
        },
        SET_TEXT_OP => match st.tabs.active_mut() {
            Some(doc) => {
                doc.replace_text(text_of(&args, "text"));
                Ok(())
            }
            None => Err("no file in front".to_string()),
        },
        QUERY_OP => {
            palette::typed(st, &mut info, text_of(&args, "text").to_string());
            Ok(())
        }
        _ => {
            // PICK_OP
            if matches!(st.palette.as_ref().map(|p| p.kind), Some(PaletteKind::Places | PaletteKind::Symbols)) {
                st.palette = None;
                navigate::jump_to_row(st, &mut info, &app, number_of(&args, "index"));
                Ok(())
            } else {
                Err("no list of places is showing".to_string())
            }
        }
    };
    match result {
        Ok(()) => {
            // What the op changed shows in the next frame.
            let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
                .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
            info.add_timer(TimerId::unique(), timer);
            answer(&state_json(st))
        }
        Err(why) => fail(&why),
    }
}
