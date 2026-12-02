//! The debug server's op that fills the task store with the sample lists and tasks: a phone has no
//! command line (`--sample`), so the scenario files of a phone - and of a desktop window not started with
//! `--sample` - ask for the sample through this op. It exists only where the debug server does: a shipped
//! build has no server to call it.
//!
//! The op can run twice and after `--sample` (the host gate starts with it and the scenario files call
//! the op too): it adds the sample to an empty store once, and does nothing where there are tasks already
//! (`nav::sample_step`). Where the files are not read yet it asks the load to add it.

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff};

use crate::{
    jobs,
    nav::{self, SampleStep},
    state::{self, Tasks},
};

/// The op's name.
pub const OP_NAME: &str = "aztasks_load_sample";

/// Adds the debug server's op to `config`.
pub fn register_ops(config: &mut AppConfig) {
    let def = format!(
        "{{\"name\":\"{OP_NAME}\",\"summary\":\"fill the task store with the sample lists and tasks\",\
         \"description\":\"Adds the sample lists and tasks (what --sample adds) to an empty store, once: \
         with tasks in the store it adds nothing; before the files are read it asks the load to add them.\",\
         \"args\":[],\"examples\":[]}}"
    );
    let json = Json::parse(AzString::from(def.as_str()))
        .into_result()
        .unwrap_or_else(|_| Json::null());
    config.add_e2e_command(AzString::from(OP_NAME), json, on_op);
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, _args: AzString) -> CustomE2eOpResult {
    if name.as_str() != OP_NAME {
        return CustomE2eOpResult {
            handled: false,
            json: AzString::from(""),
        };
    }
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Tasks>() else {
        return CustomE2eOpResult {
            handled: true,
            json: AzString::from("{\"success\":false,\"error\":\"no app state\"}"),
        };
    };
    let s = &mut *guard;
    let did = match nav::sample_step(s.loaded, s.tasks.len()) {
        SampleStep::AfterLoad => {
            s.sample_requested = true;
            "after-load"
        }
        SampleStep::Add => {
            s.add_sample(state::now());
            // the sample is no news in a scenario's picture
            s.notice.clear();
            s.ensure_selection();
            s.sync_drafts();
            // the sample's one reminder is due at once: its banner shows as it does after `--sample`
            crate::check_reminders(&mut info, &app, s);
            jobs::pump(&mut info, &app, s);
            "added"
        }
        SampleStep::Skip => "skipped",
    };
    // The window is built again, now that it has the tasks.
    let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
    CustomE2eOpResult {
        handled: true,
        json: AzString::from(format!("{{\"success\":true,\"sample\":\"{did}\"}}").as_str()),
    }
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}
