//! The debug server's op that fills the library with the sample notes: a phone has no command line, so
//! the scenario files of a phone (and of a desktop window that is not started with `--sample`) ask for
//! the sample through this op. It exists only where the debug server does: a shipped build has no
//! server to call it.

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString};

use crate::{jobs, store::Job, AppState};

/// The op that fills the library with the sample notes.
pub const OP_NAME: &str = "aznotes_load_sample";

/// The op that delivers three files to the app as the system would (`sample::ARRIVALS`: a Markdown
/// note, a text list, a picture named like a note), through the same function the drop, File's
/// "Open a file" and the system's open handler use.
pub const ARRIVE_OP_NAME: &str = "aznotes_arrive_files";

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for (name, summary, description) in [
        (
            OP_NAME,
            "write the sample notes into the library and read it",
            "Writes the notes of the sample library that do not exist yet (the same files --sample writes) and loads the library: the first page opens.",
        ),
        (
            ARRIVE_OP_NAME,
            "deliver a Markdown note, a text list and a picture to the app as files that arrive",
            "Writes three files into <data>/arrivals and hands them to the app as a drop does: the two text files become pages (the last one opens), the picture is refused and the status line says why.",
        ),
    ] {
        let def = format!(
            "{{\"name\":\"{name}\",\"summary\":\"{summary}\",\"description\":\"{description}\",\"args\":[],\"examples\":[]}}"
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

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, _args: AzString) -> CustomE2eOpResult {
    if name.as_str() != OP_NAME && name.as_str() != ARRIVE_OP_NAME {
        return CustomE2eOpResult { handled: false, json: AzString::from("") };
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return answer("{\"success\":false,\"error\":\"no app state\"}");
    };
    let state = &mut *guard;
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
    jobs::spawn(
        &mut info,
        &app,
        state,
        Job::Seed {
            files: crate::sample::sample_files(azul_storage::time::now_unix()),
        },
    );
    answer("{\"success\":true}")
}
