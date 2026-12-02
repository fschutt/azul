//! The debug server's op that fills the library with the sample notes: a phone has no command line, so
//! the scenario files of a phone (and of a desktop window that is not started with `--sample`) ask for
//! the sample through this op. It exists only where the debug server does: a shipped build has no
//! server to call it.

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString};

use crate::{jobs, store::Job, AppState};

/// The op's name.
pub const OP_NAME: &str = "aznotes_load_sample";

/// Adds the debug server's op to `config`.
pub fn register_ops(config: &mut AppConfig) {
    let def = format!(
        "{{\"name\":\"{OP_NAME}\",\"summary\":\"write the sample notes into the library and read it\",\
         \"description\":\"Writes the notes of the sample library that do not exist yet (the same files \
         --sample writes) and loads the library: the first page opens.\",\"args\":[],\"examples\":[]}}"
    );
    let json = Json::parse(AzString::from(def.as_str()))
        .into_result()
        .unwrap_or_else(|_| Json::null());
    config.add_e2e_command(AzString::from(OP_NAME), json, on_op);
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, _args: AzString) -> CustomE2eOpResult {
    if name.as_str() != OP_NAME {
        return CustomE2eOpResult { handled: false, json: AzString::from("") };
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return CustomE2eOpResult {
            handled: true,
            json: AzString::from("{\"success\":false,\"error\":\"no app state\"}"),
        };
    };
    let state = &mut *guard;
    jobs::spawn(
        &mut info,
        &app,
        state,
        Job::Seed {
            files: crate::sample::sample_files(azul_storage::time::now_unix()),
        },
    );
    CustomE2eOpResult {
        handled: true,
        json: AzString::from("{\"success\":true}"),
    }
}
