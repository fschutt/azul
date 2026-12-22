//! The debug server's ops of AzContacts: a phone has no command line (`--sample`), a scenario file
//! cannot long-press a row it cannot find by coordinates, cannot hand the app a file the way the
//! system does and cannot read what the window holds besides the words on it. They exist only where
//! the debug server does: a shipped build has no server to call them.
//!
//! - `azcontacts_load_sample`: fills an EMPTY address book with the sample contacts (the same 300
//!   `--sample` writes, their files too), reads it and selects the first contact;
//! - `azcontacts_open_sheet` (`index`: the place in the list, 0 the first): selects that contact and
//!   opens its quick-action sheet, as a long press on its row does on a phone;
//! - `azcontacts_show_tab` (`index`: 0 File, 1 Home, 2 Share, 3 View): shows that ribbon tab, as a
//!   tap on its header does (a phone's headers are icons: a scenario has no text to tap them by);
//! - `azcontacts_arrive_file` (`name`: `friends.vcf`, `outlook.csv`, `picture.vcf` or `notes.txt`):
//!   writes that sample file under `<data>/arrivals` and hands it to the app as a drop does (the one
//!   function the drop, File's Import and the system's open handler use); the op answers `pending`
//!   while the import preview reads the file on its thread, so the step after it sees the preview;
//! - `azcontacts_state`: what the window holds, as JSON (`snapshot.rs`): the book, the list, the
//!   selected contact, the screen, the sidebar, the sheet, the notice.

use azul::{
    error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff,
    widgets::SidebarState,
};

use crate::{
    arrive,
    nav::{self, Shown},
    snapshot::{quoted, Snapshot},
    ui::{self, ContactsApp, Reading},
    ui_ribbon,
    ui_sheet::Sheet,
};

/// The op that loads the sample.
pub const LOAD_SAMPLE: &str = "azcontacts_load_sample";
/// The op that opens a contact's sheet.
pub const OPEN_SHEET: &str = "azcontacts_open_sheet";
/// The op that shows a ribbon tab.
pub const SHOW_TAB: &str = "azcontacts_show_tab";
/// The op that delivers a sample file.
pub const ARRIVE_FILE: &str = "azcontacts_arrive_file";
/// The op that writes the sample files into a folder the scenario names (the scenario then plays the system's "Open with" with the engine's
/// `simulate_open`).
pub const STAGE_FILES: &str = "azcontacts_stage_files";
/// The op that reports the window's state.
pub const STATE: &str = "azcontacts_state";

/// What the server lists of an op: its name, what it does, and its arguments (`args` is the JSON of
/// the list). No quote or backslash stands in these texts: they go into the definition as they are.
struct Op {
    name: &'static str,
    summary: &'static str,
    description: &'static str,
    args: &'static str,
}

/// The ops, in the order the server lists them.
static OPS: [Op; 6] = [
    Op {
        name: LOAD_SAMPLE,
        summary: "fill an empty address book with the sample contacts",
        description: "Writes the 300 contacts of the sample (the same files --sample writes) and reads them: the first \
                      contact is selected. An address book that has contacts is left as it is.",
        args: "[]",
    },
    Op {
        name: OPEN_SHEET,
        summary: "open the quick-action sheet of a contact (a phone's long press)",
        description: "index: the place of the contact in the list (0 is the first). The contact is selected and its \
                      sheet opens; on a desktop layout the sheet draws nothing.",
        args: r#"[{"name":"index","type":"number"}]"#,
    },
    Op {
        name: SHOW_TAB,
        summary: "show a tab of the ribbon (0 File, 1 Home, 2 Share, 3 View)",
        description: "index: the tab, as a tap on its header shows it. A phone's headers are icons with no text a \
                      scenario can tap them by.",
        args: r#"[{"name":"index","type":"number"}]"#,
    },
    Op {
        name: ARRIVE_FILE,
        summary: "hand the app a sample file as a drop on the window does",
        description: "name: friends.vcf (three people, two new and one possible duplicate), outlook.csv (a CSV with \
                      five columns, two people), picture.vcf (a picture with a contacts file's name) or notes.txt (a \
                      text file that is no contacts file). The file is written under arrivals in the data folder \
                      and arrives like a dropped one: a contacts file opens as the import preview, a file that is \
                      none is named in the status line.",
        args: r#"[{"name":"name","type":"string"}]"#,
    },
    Op {
        name: STAGE_FILES,
        summary: "write the sample files into a folder, to be opened with simulate_open",
        description: "folder: where to write friends.vcf (three people, two new and one possible duplicate), outlook.csv, picture.vcf \
                      (a picture with a contacts file's name) and notes.txt (a text file that is no contacts file); the folder is made \
                      if it is not there. Nothing is delivered: the scenario's simulate_open names the files, and the app's open handler \
                      does what the system's Open with does.",
        args: r#"[{"name":"folder","type":"string"}]"#,
    },
    Op {
        name: STATE,
        summary: "what the window holds: the book, the list, the selection, the screen, the sidebar, the sheet",
        description: "Answers one JSON object: contacts, favorites, duplicates, listed, shown, group, query, sort, \
                      selected (the shown name), selected_row (the place among the list's rows, letters included), \
                      reading (card, edit, import or merge), preview, preview_open, sidebar, sheet, tab, notice, \
                      confirm_delete, import_rows, import_problems, import_field (the text of the import screen's file field), merge_pairs, settings, writes_in_flight (the batches \
                      of writes still on their way to the drive), phone. A scenario reads one with assert_response \
                      and a path such as result.reading.",
        args: "[]",
    },
];

/// The definition the server lists for an op.
fn definition(op: &Op) -> Json {
    let text = format!(
        "{{\"name\":\"{}\",\"summary\":\"{}\",\"description\":\"{}\",\"args\":{},\"examples\":[]}}",
        op.name, op.summary, op.description, op.args
    );
    Json::parse(AzString::from(text.as_str())).into_result().unwrap_or_else(|_| Json::null())
}

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for op in &OPS {
        config.add_e2e_command(AzString::from(op.name), definition(op), on_op);
    }
}

/// The argument `key` of an op, as the JSON value the server passed (none: the text is no JSON, or
/// holds no such key).
fn argument(args: &str, key: &str) -> Option<Json> {
    Json::parse(AzString::from(args)).into_result().ok()?.get_key(key).into_option()
}

/// The number argument `key` (none, or no number, or a negative one: 0).
fn number_of(args: &str, key: &str) -> usize {
    argument(args, key)
        .and_then(|value| value.as_int().into_option())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

/// The place in the list the op's arguments ask for (none: 0).
fn index_of(args: &str) -> usize {
    number_of(args, "index")
}

/// The text argument `key` (none: empty).
fn text_of(args: &str, key: &str) -> String {
    argument(args, key)
        .and_then(|value| value.as_string().into_option())
        .map(|text| text.as_str().to_string())
        .unwrap_or_default()
}

/// How the state op says the sidebar stands.
const fn sidebar_word(state: SidebarState) -> &'static str {
    match state {
        SidebarState::Expanded => "expanded",
        SidebarState::Rail => "rail",
        SidebarState::Handle => "handle",
    }
}

/// The state of the window, as `azcontacts_state` answers it.
pub(crate) fn snapshot_of(s: &ContactsApp) -> Snapshot {
    let list = s.list();
    let selected = s.selected_index();
    let (shown, group) = match &s.shown {
        Shown::All => ("all", String::new()),
        Shown::Favorites => ("favorites", String::new()),
        Shown::Recent => ("recent", String::new()),
        Shown::Group(name) => ("group", name.clone()),
    };
    let (import_rows, import_problems, import_field) = match &s.reading {
        Reading::Import(st) => (st.rows.len(), st.problems.len(), ui::import_field_text(st)),
        _ => (0, 0, String::new()),
    };
    Snapshot {
        phone: s.phone,
        contacts: s.book.len(),
        favorites: s.book.iter().filter(|c| c.favorite).count(),
        duplicates: s.duplicates().len(),
        listed: list.view.len(),
        shown,
        group,
        query: s.query.clone(),
        sort: s.sort.key(),
        selected: selected.map(|i| ui::shown_name(&s.book[i])).unwrap_or_default(),
        selected_row: selected.and_then(|i| nav::row_of(&list.rows, i)),
        reading: match &s.reading {
            Reading::Card => "card",
            Reading::Edit(_) => "edit",
            Reading::Import(_) => "import",
            Reading::Merge(_) => "merge",
        },
        preview: crate::ui_preview::shows(matches!(s.reading, Reading::Card), s.loaded, !s.book.is_empty()),
        preview_open: s.preview_open,
        sidebar: sidebar_word(s.sidebar),
        sheet: match (&s.sheet, s.confirm_delete) {
            (_, true) if s.phone => "question",
            (Some(Sheet::Contact(_)), _) => "contact",
            (Some(Sheet::File), _) => "file",
            (None, _) => "none",
        },
        tab: s.ribbon_tab,
        notice: s.notice.clone(),
        confirm_delete: s.confirm_delete,
        import_rows,
        import_problems,
        import_field,
        merge_pairs: match &s.reading {
            Reading::Merge(st) => st.pairs.len(),
            _ => 0,
        },
        settings: azul_appkit::ui::settings_open(&s.kit),
        writes_in_flight: s.queue.pending() + s.queue.in_flight(),
    }
}

/// `{"success":false,"error":"..."}`.
fn failure(why: &str) -> String {
    format!("{{\"success\":false,\"error\":{}}}", quoted(why))
}

/// What the arguments of an op say about the try: the runner calls an op again, with `_attempt` one
/// higher, while it answers `"pending": true`.
fn attempt_of(args: &str) -> usize {
    number_of(args, "_attempt")
}

/// Whether the import preview still waits for the file it was asked to read (on a thread).
fn waits_for_file(s: &ContactsApp) -> bool {
    matches!(&s.reading, Reading::Import(st) if st.reading)
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    let reply = |json: &str| CustomE2eOpResult {
        handled: true,
        json: AzString::from(json),
    };
    let app = data.clone();
    // Whether the window is built again after the op: it has the contacts, the sheet, the tab or the
    // file only then.
    let mut rebuild = true;
    let answer = {
        let Some(mut guard) = data.downcast_mut::<ContactsApp>() else {
            return reply(&failure("no app state"));
        };
        let s = &mut *guard;
        match name.as_str() {
            // a reading changes nothing: no rebuild
            STATE => return reply(&snapshot_of(s).to_json()),
            LOAD_SAMPLE => {
                let loaded = ui::load_sample(s, &mut info, &app);
                s.loaded = true;
                if s.selected.is_none() {
                    let first = s.view().first().map(|&i| s.book[i].uid.clone());
                    s.select(first);
                }
                format!("{{\"success\":true,\"loaded\":{loaded},\"contacts\":{}}}", s.book.len())
            }
            OPEN_SHEET => {
                let view = s.view();
                match view.get(index_of(args.as_str())).map(|&i| s.book[i].uid.clone()) {
                    Some(uid) => {
                        s.select(Some(uid.clone()));
                        s.chose_selected();
                        s.sheet = Some(Sheet::Contact(uid));
                        "{\"success\":true}".to_string()
                    }
                    None => failure("no such contact"),
                }
            }
            SHOW_TAB => {
                s.ribbon_tab = index_of(args.as_str()).min(ui_ribbon::TAB_COUNT - 1);
                format!("{{\"success\":true,\"tab\":{}}}", s.ribbon_tab)
            }
            ARRIVE_FILE => {
                let file = text_of(args.as_str(), "name");
                let path = s.data_root.join(arrive::ARRIVALS_FOLDER).join(&file);
                // the first try hands the file over; the next ones only wait for its reading
                if attempt_of(args.as_str()) == 0 {
                    match arrive::write_sample_file(&s.data_root.join(arrive::ARRIVALS_FOLDER), &file) {
                        Ok(written) => ui::arrive_files(s, &mut info, &app, std::slice::from_ref(&written)),
                        Err(e) => return reply(&failure(&e.to_string())),
                    }
                } else {
                    rebuild = false;
                }
                if waits_for_file(s) {
                    "{\"success\":true,\"pending\":true}".to_string()
                } else {
                    format!("{{\"success\":true,\"path\":{}}}", quoted(&path.display().to_string()))
                }
            }
            STAGE_FILES => {
                rebuild = false;
                let folder = text_of(args.as_str(), "folder");
                if folder.trim().is_empty() {
                    return reply(&failure("the op needs a folder"));
                }
                let folder = std::path::PathBuf::from(folder);
                let mut written = 0;
                for (file, _) in &arrive::ARRIVALS {
                    match arrive::write_sample_file(&folder, file) {
                        Ok(_) => written += 1,
                        Err(e) => return reply(&failure(&e.to_string())),
                    }
                }
                format!("{{\"success\":true,\"files\":{written}}}")
            }
            _ => return CustomE2eOpResult { handled: false, json: AzString::from("") },
        }
    };
    if rebuild {
        let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
            .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
        info.add_timer(TimerId::unique(), timer);
    }
    reply(&answer)
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

#[cfg(test)]
#[path = "e2e_ops_test.rs"]
mod e2e_ops_test;
