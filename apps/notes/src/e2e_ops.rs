//! The debug server's op that fills the library with the sample notes: a phone has no command line, so
//! the scenario files of a phone (and of a desktop window that is not started with `--sample`) ask for
//! the sample through this op. It exists only where the debug server does: a shipped build has no
//! server to call it.

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    error::CustomE2eOpResult,
    json::Json,
    prelude::*,
    str::String as AzString,
    time::{Duration, SystemTimeDiff},
    widgets::SidebarState,
};

use crate::{jobs, store::Job, AppState, Overlay, Sheet};

/// The op that fills the library with the sample notes.
pub const OP_NAME: &str = "aznotes_load_sample";

/// The op that writes `count` generated notes (at most `sample::MANY_MAX`) into the library, for the scenarios
/// that look at thousands of notes.
pub const MANY_OP_NAME: &str = "aznotes_load_many";

/// The op that writes one pinned note of `paragraphs` paragraphs (at most `sample::LONG_MAX`) and opens it, for
/// the scenarios that look at a very long page.
pub const LONG_OP_NAME: &str = "aznotes_load_long";

/// The op that reports what the window holds (the pages, the open page, the shown section, the notice, the
/// sidebar, the sheet), so that a scenario asserts the state and not only the words on the screen.
pub const STATE_OP_NAME: &str = "aznotes_state";

/// The op that shows a tab of the ribbon (0 File, 1 Home, 2 Insert, 3 View), as a tap on its header does. A phone's
/// headers are icons a script can tap only where the strip puts them; the op does not depend on that.
pub const SHOW_TAB_OP_NAME: &str = "aznotes_show_tab";

/// The op that lets a scenario try the spelling without a download: "Download" then gives the small word list of the tests.
pub const SPELLING_OP_NAME: &str = "aznotes_spelling_sample";

/// The op that delivers three files to the app as the system would (`sample::ARRIVALS`: a Markdown
/// note, a text list, a picture named like a note), through the same function the drop, File's
/// "Import a file" and the system's open handler use.
pub const ARRIVE_OP_NAME: &str = "aznotes_arrive_files";

/// The op that writes the same three files into a folder the scenario names and delivers nothing: the scenario then plays the system with
/// the engine's `simulate_open` (its `files` are paths that exist), and the app's open handler does the rest.
pub const STAGE_OP_NAME: &str = "aznotes_stage_files";

/// The op that writes a small Google Takeout into the data folder and opens the import window on it, as File's "Import from another service" and
/// a choice of that folder do.
pub const IMPORT_OP_NAME: &str = "aznotes_import_sample";

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for (name, summary, description, args) in [
        (
            SPELLING_OP_NAME,
            "the spelling without a download",
            "From here on Download in the spelling of the settings gives a small word list written for the tests; nothing is fetched and no file is written.",
            "[]",
        ),
        (
            OP_NAME,
            "write the sample notes into the library and read it",
            "Writes the notes of the sample library that do not exist yet (the same files --sample writes) and loads the library: the first page opens.",
            "[]",
        ),
        (
            MANY_OP_NAME,
            "write a library of generated notes and read it",
            "Writes `count` generated notes (at most 20000) in eight notebooks, one in twenty pinned, and loads the library.",
            "[{\"name\":\"count\",\"type\":\"integer\"}]",
        ),
        (
            STATE_OP_NAME,
            "what the window holds: the pages, the open page, the shown section, the notice, the sidebar, the sheet",
            "Answers one JSON object: loaded, pages, pinned, trash, open_title, open_blank, scope, notice, phone, sidebar (expanded, rail or handle), overlay (none, new_notebook, link, confirm_delete, rename_notebook or confirm_trash_notebook), sheet (none, page, file or notebook). A scenario reads one with assert_response and a path such as result.pages.",
            "[]",
        ),
        (
            SHOW_TAB_OP_NAME,
            "show a tab of the ribbon (0 File, 1 Home, 2 Insert, 3 View)",
            "index: the tab, as a tap on its header shows it. The band shows only while it is not folded (toggle_tab_content).",
            "[{\"name\":\"index\",\"type\":\"integer\"}]",
        ),
        (
            LONG_OP_NAME,
            "write one very long page and read the library",
            "Writes one pinned page of `paragraphs` paragraphs (at most 100000) into the notebook Long and loads the library: the long page opens first.",
            "[{\"name\":\"paragraphs\",\"type\":\"integer\"}]",
        ),
        (
            ARRIVE_OP_NAME,
            "deliver a Markdown note, a text list and a picture to the app as files that arrive",
            "Writes three files into <data>/arrivals and hands them to the app as a drop does: the two text files become pages (the last one opens), the picture is refused and the status line says why.",
            "[]",
        ),
        (
            IMPORT_OP_NAME,
            "open the import window on a small Google Takeout",
            "Writes a Takeout with two Keep notes, one in Keep's trash and a task list into <data>/arrivals and reads it in the import window (azlin-import). aznotes_state says in `import` where the window is: closed, choose, busy, preview N, done N.",
            "[]",
        ),
        (
            STAGE_OP_NAME,
            "write a Markdown note, a text list and a picture into a folder, to be opened with simulate_open",
            "Writes 'Trip plan.md', 'shopping.txt' and 'picture.md' (the bytes of a picture) into the folder `folder` (made if it is not there) and delivers nothing.",
            "[{\"name\":\"folder\",\"type\":\"string\"}]",
        ),
    ] {
        let def = format!(
            "{{\"name\":\"{name}\",\"summary\":\"{summary}\",\"description\":\"{description}\",\"args\":{args},\"examples\":[]}}"
        );
        let json = Json::parse(AzString::from(def.as_str()))
            .into_result()
            .unwrap_or_else(|_| Json::null());
        config.add_e2e_command(AzString::from(name), json, on_op);
    }
}

/// What a finished op answers.
fn answer(json: &str) -> CustomE2eOpResult {
    CustomE2eOpResult {
        handled: true,
        json: AzString::from(json),
    }
}

/// The text argument `key` of an op (none: empty).
fn text_of(args: &str, key: &str) -> String {
    Json::parse(AzString::from(args))
        .into_result()
        .ok()
        .and_then(|json| json.get_key(key).into_option())
        .and_then(|value| value.as_string().into_option())
        .map(|text| text.as_str().to_string())
        .unwrap_or_default()
}

/// The number argument `key` of an op (none: 0).
fn number_of(args: &str, key: &str) -> usize {
    Json::parse(AzString::from(args))
        .into_result()
        .ok()
        .and_then(|json| json.get_key(key).into_option())
        .and_then(|value| value.as_int().into_option())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

/// What `aznotes_state` answers.
fn state_json(s: &AppState) -> String {
    let counts = s.library.counts();
    let open = s.open_note();
    let sidebar = match s.sidebar {
        SidebarState::Expanded => "expanded",
        SidebarState::Rail => "rail",
        SidebarState::Handle => "handle",
    };
    let overlay = match &s.overlay {
        Overlay::None => "none",
        Overlay::NewNotebook { .. } => "new_notebook",
        Overlay::Link { .. } => "link",
        Overlay::ConfirmDelete { .. } => "confirm_delete",
        Overlay::RenameNotebook { .. } => "rename_notebook",
        Overlay::ConfirmTrashNotebook { .. } => "confirm_trash_notebook",
    };
    let sheet = match &s.sheet {
        None => "none",
        Some(Sheet::Page(_)) => "page",
        Some(Sheet::File) => "file",
        Some(Sheet::Notebook(_)) => "notebook",
    };
    format!(
        "{{\"success\":true,\"loaded\":{},\"pages\":{},\"pinned\":{},\"trash\":{},\"open_title\":{:?},\"open_blank\":{},\"scope\":{:?},\"notice\":{:?},\"phone\":{},\"sidebar\":\"{sidebar}\",\"overlay\":\"{overlay}\",\"sheet\":\"{sheet}\",\"import\":{:?}}}",
        s.loaded,
        counts.all,
        counts.pinned,
        counts.trash,
        open.map_or("", |n| n.display_title()),
        open.is_some_and(|n| n.doc.is_blank()),
        s.query.scope.label(),
        s.notice,
        s.phone,
        s.importer.state(),
    )
}

/// `aznotes_stage_files`: the sample files, written into the folder the scenario names.
fn stage_files(args: &str) -> CustomE2eOpResult {
    let folder = text_of(args, "folder");
    if folder.trim().is_empty() {
        return answer("{\"success\":false,\"error\":\"the op needs a folder\"}");
    }
    match crate::sample::write_arrivals(std::path::Path::new(&folder)) {
        Ok(paths) => answer(&format!("{{\"success\":true,\"files\":{}}}", paths.len())),
        Err(e) => answer(&format!("{{\"success\":false,\"error\":{:?}}}", e.to_string())),
    }
}

/// The window is built again once, after an op changed what it shows.
extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    if name.as_str() == STAGE_OP_NAME {
        return stage_files(args.as_str());
    }
    if ![OP_NAME, IMPORT_OP_NAME, ARRIVE_OP_NAME, MANY_OP_NAME, LONG_OP_NAME, STATE_OP_NAME, SHOW_TAB_OP_NAME, SPELLING_OP_NAME].contains(&name.as_str()) {
        return CustomE2eOpResult { handled: false, json: AzString::from("") };
    }
    if name.as_str() == STATE_OP_NAME {
        return match data.downcast_ref::<AppState>() {
            Some(s) => answer(&state_json(&s)),
            None => answer("{\"success\":false,\"error\":\"no app state\"}"),
        };
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return answer("{\"success\":false,\"error\":\"no app state\"}");
    };
    let state = &mut *guard;
    if name.as_str() == SPELLING_OP_NAME {
        azul_appkit::spelling::use_sample(&state.spelling);
        return answer("{\"success\":true}");
    }
    if name.as_str() == SHOW_TAB_OP_NAME {
        // File is its page: the tab is chosen the way a click chooses it
        crate::ui_ribbon::choose_tab(state, number_of(args.as_str(), "index"));
        let tab = state.ribbon_tab;
        let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
            .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
        info.add_timer(TimerId::unique(), timer);
        return answer(&format!("{{\"success\":true,\"tab\":{tab}}}"));
    }
    if name.as_str() == IMPORT_OP_NAME {
        let dir = state.root.join(crate::sample::ARRIVALS_FOLDER);
        return match crate::sample::write_takeout(&dir) {
            Ok(folder) => {
                crate::import_other::open(&mut info, &app, state);
                state.importer.read(&mut info, vec![folder]);
                answer("{\"success\":true}")
            }
            Err(e) => answer(&format!("{{\"success\":false,\"error\":{:?}}}", e.to_string())),
        };
    }
    if name.as_str() == ARRIVE_OP_NAME {
        let dir = state.root.join(crate::sample::ARRIVALS_FOLDER);
        return match crate::sample::write_arrivals(&dir) {
            Ok(paths) => {
                jobs::open_text_files(&mut info, &app, state, &paths);
                answer("{\"success\":true}")
            }
            Err(e) => answer(&format!("{{\"success\":false,\"error\":{:?}}}", e.to_string())),
        };
    }
    if name.as_str() == LONG_OP_NAME {
        let asked = number_of(args.as_str(), "paragraphs");
        let paragraphs = asked.min(crate::sample::LONG_MAX);
        jobs::spawn(
            &mut info,
            &app,
            state,
            Job::Seed {
                files: vec![crate::sample::long_file(azul_storage::time::now_unix(), paragraphs)],
            },
        );
        return answer(&format!("{{\"success\":true,\"paragraphs\":{paragraphs},\"capped\":{}}}", asked > paragraphs));
    }
    if name.as_str() == MANY_OP_NAME {
        let asked = number_of(args.as_str(), "count");
        let count = asked.min(crate::sample::MANY_MAX);
        jobs::spawn(
            &mut info,
            &app,
            state,
            Job::Seed {
                files: crate::sample::many_files(azul_storage::time::now_unix(), count),
            },
        );
        return answer(&format!("{{\"success\":true,\"count\":{count},\"capped\":{}}}", asked > count));
    }
    jobs::spawn(
        &mut info,
        &app,
        state,
        Job::Seed {
            files: crate::sample::sample_files(azul_storage::time::now_unix(), &azul_appkit::l10n::locale()),
        },
    );
    answer("{\"success\":true}")
}
