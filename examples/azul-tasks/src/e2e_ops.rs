//! The debug server's ops. They exist only where the debug server does: a shipped build has no server to
//! call them.
//!
//! - `aztasks_load_sample` fills the task store with the sample lists and tasks: a phone has no command
//!   line (`--sample`), so the scenario files of a phone - and of a desktop window not started with
//!   `--sample` - ask for the sample through this op. It can run twice and after `--sample` (the host gate
//!   starts with it and the scenario files call the op too): it adds the sample to an empty store once, and
//!   does nothing where there are tasks already (`nav::sample_step`). Where the files are not read yet it
//!   asks the load to add it.
//! - `aztasks_show_layout` shows the list, the first list's board or Scheduled's planned month: a phone's
//!   ribbon has icons and no words, a scenario file cannot click View > Layout by name.

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff};

use crate::{
    chrome::{self, Command},
    jobs,
    nav::{self, Layout, SampleStep},
    state::{self, Tasks},
    views::{self, Smart, View},
};

/// The sample op's name.
pub const OP_NAME: &str = "aztasks_load_sample";
/// The layout op's name.
pub const LAYOUT_OP: &str = "aztasks_show_layout";

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    let sample = format!(
        "{{\"name\":\"{OP_NAME}\",\"summary\":\"fill the task store with the sample lists and tasks\",\
         \"description\":\"Adds the sample lists and tasks (what --sample adds) to an empty store, once: \
         with tasks in the store it adds nothing; before the files are read it asks the load to add them.\",\
         \"args\":[],\"examples\":[]}}"
    );
    let layout = format!(
        "{{\"name\":\"{LAYOUT_OP}\",\"summary\":\"show the list, the first list's board or the planned month\",\
         \"description\":\"layout: list (the view as a list), board (the first list of the navigation as a board) \
         or month (Scheduled as the planned month).\",\
         \"args\":[{{\"name\":\"layout\",\"type\":\"string\"}}],\"examples\":[]}}"
    );
    for (name, def) in [(OP_NAME, sample), (LAYOUT_OP, layout)] {
        let json = Json::parse(AzString::from(def.as_str()))
            .into_result()
            .unwrap_or_else(|_| Json::null());
        config.add_e2e_command(AzString::from(name), json, on_op);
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

extern "C" fn on_op(data: RefAny, info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    match name.as_str() {
        OP_NAME => load_sample(data, info),
        LAYOUT_OP => show_layout(data, info, args.as_str()),
        _ => CustomE2eOpResult {
            handled: false,
            json: AzString::from(""),
        },
    }
}

/// `aztasks_show_layout`: the view and the layout the argument names, the window built again.
fn show_layout(mut data: RefAny, mut info: CallbackInfo, args: &str) -> CustomE2eOpResult {
    let reply = |json: String| CustomE2eOpResult {
        handled: true,
        json: AzString::from(json.as_str()),
    };
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Tasks>() else {
        return reply("{\"success\":false,\"error\":\"no app state\"}".to_string());
    };
    let s = &mut *guard;
    let wanted = text_of(args, "layout");
    let layout = match wanted.as_str() {
        "list" => Layout::List,
        "board" => Layout::Board,
        "month" => Layout::Month,
        other => {
            return reply(format!("{{\"success\":false,\"error\":\"no layout named '{}'\"}}", other.replace(['"', '\\'], "")));
        }
    };
    match layout {
        Layout::List => {}
        Layout::Month => s.show(View::Smart(Smart::Scheduled)),
        Layout::Board => {
            let Some(first) = views::lists_in_nav_order(&s.lists).first().map(|&i| s.lists[i].id.clone()) else {
                return reply("{\"success\":false,\"error\":\"there is no list to show as a board\"}".to_string());
            };
            s.show(View::List(first));
        }
    }
    chrome::run(&mut info, &app, s, Command::Layout(layout));
    let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
    reply(format!("{{\"success\":true,\"layout\":\"{wanted}\"}}"))
}

/// `aztasks_load_sample`.
fn load_sample(mut data: RefAny, mut info: CallbackInfo) -> CustomE2eOpResult {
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
