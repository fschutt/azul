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
    commands,
    diagnostics::Severity,
    palette,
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
/// The op that opens a folder as the workspace (a path starting with `$` names an environment variable).
pub const OPEN_FOLDER_OP: &str = "azcode_open_folder";
/// The op that searches the folder for a text, as the side bar's search does.
pub const SEARCH_OP: &str = "azcode_search";
/// The op that waits for the search of the folder to end.
pub const WAIT_SEARCH_OP: &str = "azcode_wait_search";
/// The op that waits for the code index (also while the sample's files are being written).
pub const WAIT_INDEX_OP: &str = "azcode_wait_index";
/// The op that waits for the tool of the Compile tab to end.
pub const WAIT_RUN_OP: &str = "azcode_wait_run";
/// The op that waits for the formatters to be done.
pub const WAIT_FORMAT_OP: &str = "azcode_wait_format";
/// The op that writes a file in the workspace's folder (a `.git/config` for the Repository page's scenario).
pub const WRITE_OP: &str = "azcode_write";
/// The op that waits for the Repository page's jobs to come back.
pub const WAIT_REPO_OP: &str = "azcode_wait_repo";

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for (name, summary, description, args) in [
        (
            STATE_OP,
            "what the window holds: the folder, the file in front and its caret, the palette, the code index, the run",
            "Answers one JSON object: workspace, file, line, column, lines, dirty, text_first_line, line_text (the text of the caret's line), notice, palette (none, files, commands, buffers, places or symbols), rows (the places listed), first_row, index (none, opening or ready), index_done, index_total, back, tabs, run (none, running or ended), run_exit, run_errors, run_warnings, run_command, problems, popup (none, completion or hover), popup_rows, popup_selected, popup_text (the selected name, or the signature of the card), frames, frame_work_us, layout_us (the last frame's timings), search (running or idle), search_hits, search_files, repo (none, why:<id>, loading, loaded, problem or ask), repo_remote (host/owner/name), repo_jobs.",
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
            OPEN_FOLDER_OP,
            "open a folder as the workspace",
            "path: a folder; a path that starts with $ names an environment variable (a runner's $GITHUB_WORKSPACE).",
            "[{\"name\":\"path\",\"type\":\"string\"}]",
        ),
        (
            SEARCH_OP,
            "search the folder for a text",
            "text: the query, as typed into the search of the side bar.",
            "[{\"name\":\"text\",\"type\":\"string\"}]",
        ),
        (
            WAIT_SEARCH_OP,
            "wait until the search of the folder has ended",
            "Answers pending while it runs.",
            "[]",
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
        (
            WRITE_OP,
            "write a file in the workspace's folder",
            "key: the file's path below the folder (.git/config); text: its content. Folders on the way are made. A path outside the folder is refused.",
            "[{\"name\":\"key\",\"type\":\"string\"},{\"name\":\"text\",\"type\":\"string\"}]",
        ),
        (
            WAIT_REPO_OP,
            "wait until the Repository page's jobs are back",
            "Answers pending while a job of the page runs on its thread (the answer's repo is then loaded or problem).",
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

/// `text` written to `key` below the workspace's folder (a scenario makes a `.git/config` of its own).
fn write_in_folder(st: &AppState, key: &str, text: &str) -> Result<(), String> {
    let Some(folder) = st.workspace.as_ref().map(|w| w.root.folder()) else {
        return Err("no folder is open".to_string());
    };
    if key.is_empty() || key.starts_with('/') || key.contains('\\') || key.split('/').any(|s| s == "..") {
        return Err(format!("{key} is not a path below the folder"));
    }
    let path = folder.join(key);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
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
fn state_json(st: &AppState, info: &CallbackInfo) -> serde_json::Value {
    let frames = info.get_frame_timings();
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
    // The gutter marks of the file in front: how many lines are marked, and the mark of the caret's line.
    let (marked, line_mark) = st
        .tabs
        .active()
        .and_then(|doc| {
            let (_, head) = doc.selection();
            doc.with_text(|t| {
                let mark = match t.marks.at(u32::try_from(head.line).unwrap_or(u32::MAX)) {
                    None => "",
                    Some(Severity::Error) => "error",
                    Some(Severity::Warning) => "warning",
                    Some(Severity::Info) => "info",
                };
                (t.marks.len(), mark)
            })
        })
        .unwrap_or((0, ""));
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
    let mut state = serde_json::json!({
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
        "panes": if st.other_pane().is_some() { 2 } else { 1 },
        "other_file": st.other_pane().map(|(_, d)| d.key.clone()).unwrap_or_default(),
        "other_right": st.other_pane().is_some_and(|(p, _)| p.other_right),
        "run": run_state,
        "run_exit": run.and_then(|r| r.exit),
        "run_errors": run.map_or(0, |r| r.results.errors()),
        "run_warnings": run.map_or(0, |r| r.results.warnings()),
        "run_command": run.map(|r| r.command.clone()).unwrap_or_default(),
        "problems": st.diag.problems().len(),
        "marked_lines": marked,
        "line_mark": line_mark,
        "popup": st.popup.kind(),
        "popup_rows": st.popup.rows(),
        "popup_selected": st.popup.selected(),
        "popup_text": st.popup.text(),
        "frames": frames.frame_count,
        "frame_work_us": frames.frame_work_us,
        "layout_us": frames.layout_us,
    });
    // The rest in a second object: one `json!` of every field is past the macro's recursion limit.
    let more = serde_json::json!({
        "search": if st.search.running { "running" } else { "idle" },
        "search_hits": st.search.hit_count(),
        "search_files": st.search.results.len(),
        "repo": st.repo.status(st.tabs.active().map(|d| d.ident.as_str())),
        "repo_remote": st.repo.remote(),
        "repo_jobs": st.repo.jobs,
    });
    if let (Some(all), serde_json::Value::Object(more)) = (state.as_object_mut(), more) {
        all.extend(more);
    }
    state
}

/// The state as the answer; it is on stdout too (`AZCODE_STATE {...}`), for the audit's log.
fn state_answer(st: &AppState, info: &CallbackInfo) -> CustomE2eOpResult {
    let json = state_json(st, info);
    println!("AZCODE_STATE {json}");
    answer(&json)
}

/// The window is built again once, after an op changed what it shows.
extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    let op = name.as_str();
    if ![
        STATE_OP, COMMAND_OP, OPEN_OP, CARET_OP, SET_TEXT_OP, QUERY_OP, PICK_OP, WAIT_INDEX_OP, WAIT_RUN_OP, WAIT_FORMAT_OP, OPEN_FOLDER_OP,
        SEARCH_OP, WAIT_SEARCH_OP, WRITE_OP, WAIT_REPO_OP,
    ].contains(&op) {
        return CustomE2eOpResult { handled: false, json: AzString::from("") };
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return fail("no app state");
    };
    let st = &mut *guard;
    let args = args_of(&args);
    let result = match op {
        STATE_OP => return state_answer(st, &info),
        WAIT_INDEX_OP => {
            return if st.code.ready().is_some() {
                state_answer(st, &info)
            } else if st.code.busy() || st.sample {
                pending()
            } else {
                fail("no code index: no folder is open")
            };
        }
        WAIT_RUN_OP => {
            // A tool that waits for the files to be written has not started yet: the run before it is not the answer.
            if st.compile.pending.is_some() {
                return pending();
            }
            return match st.compile.run.as_ref() {
                None => fail("no tool was started"),
                Some(r) if r.running => pending(),
                Some(_) => state_answer(st, &info),
            };
        }
        WAIT_SEARCH_OP => {
            return if st.search.running { pending() } else { state_answer(st, &info) };
        }
        WAIT_FORMAT_OP => {
            return if st.format.jobs.is_empty() { state_answer(st, &info) } else { pending() };
        }
        WAIT_REPO_OP => {
            return if st.repo.jobs == 0 { state_answer(st, &info) } else { pending() };
        }
        WRITE_OP => write_in_folder(st, text_of(&args, "key"), text_of(&args, "text")),
        COMMAND_OP => match Action::from_name(text_of(&args, "command")) {
            Some(action) => {
                let began = std::time::Instant::now();
                actions::run(st, &mut info, &app, action);
                println!("AZCODE_TIMING command {:.2} name={}", crate::timing::millis(began), action.name());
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
        OPEN_FOLDER_OP => {
            let asked = text_of(&args, "path");
            let path = match asked.strip_prefix('$') {
                Some(name) => std::env::var(name).unwrap_or_default(),
                None => asked.to_string(),
            };
            if path.is_empty() || !std::path::Path::new(&path).is_dir() {
                Err(format!("no folder at {asked}"))
            } else {
                commands::open_workspace(st, &mut info, &app, commands::folder_root(std::path::Path::new(&path)));
                Ok(())
            }
        }
        SEARCH_OP => {
            st.search.query = text_of(&args, "text").to_string();
            commands::search_folder(st, &mut info, &app);
            Ok(())
        }
        QUERY_OP => {
            let began = std::time::Instant::now();
            palette::typed(st, &mut info, text_of(&args, "text").to_string());
            println!("AZCODE_TIMING query {:.2} text={} rows={}", crate::timing::millis(began), text_of(&args, "text"), st.places.len());
            Ok(())
        }
        _ => {
            // PICK_OP
            if st.palette.is_some() {
                palette::run_row(st, &mut info, &app, number_of(&args, "index"));
                Ok(())
            } else {
                Err("no palette is showing".to_string())
            }
        }
    };
    match result {
        Ok(()) => {
            // What the op changed shows in the next frame.
            let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
                .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
            info.add_timer(TimerId::unique(), timer);
            state_answer(st, &info)
        }
        Err(why) => fail(&why),
    }
}
