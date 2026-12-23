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
//! - `aztasks_state` says what the window holds as JSON (`state_json`: the view and layout, the board's column and the
//!   month's picked day, how many tasks, the selected one, the sheet and the sidebar): a scenario checks the STATE it
//!   drove the window into with `assert_response` and a path (`result.board_column`), not only the words on the screen.

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff, widgets::SidebarState};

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
/// The state op's name.
pub const STATE_OP: &str = "aztasks_state";
/// The tab op's name.
pub const SHOW_TAB_OP: &str = "aztasks_show_tab";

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
    let state = format!(
        "{{\"name\":\"{STATE_OP}\",\"summary\":\"what the window holds: the view, the layout, the selection, the sheet\",\
         \"description\":\"Answers one JSON object: view, layout (list, board or month), phone, board_column (todo, doing or done), \
         month (yyyy-mm), month_day (the picked day or null), listed_day (the day a phone's month lists), tasks, open, \
         flagged, selected (id, title, list, flagged, done, started, due: or null), sheet (none, task or file), sidebar \
         (expanded, rail or handle), notice. A scenario reads one with assert_response and a path such as result.board_column.\",\
         \"args\":[],\"examples\":[]}}"
    );
    let show_tab = format!(
        "{{\"name\":\"{SHOW_TAB_OP}\",\"summary\":\"show a tab of the ribbon (0 File, 1 Home, 2 View)\",\
         \"description\":\"index: the tab, as a tap on its header shows it. A phone's headers are icons a script can tap only \
         where the strip puts them; the op does not depend on that. The band shows only while it is not folded.\",\
         \"args\":[{{\"name\":\"index\",\"type\":\"integer\"}}],\"examples\":[]}}"
    );
    for (name, def) in [(OP_NAME, sample), (LAYOUT_OP, layout), (STATE_OP, state), (SHOW_TAB_OP, show_tab)] {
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

/// `aztasks_state`: the window's state as one JSON object (a reading changes nothing: the window is not built again).
#[must_use]
pub(crate) fn state_json(s: &Tasks) -> String {
    use serde_json::json;
    let today = state::now().date();
    let in_list = matches!(s.view, View::List(_));
    let in_scheduled = matches!(s.view, View::Smart(Smart::Scheduled));
    let layout = match nav::layout_now(in_list, in_scheduled, s.board, s.planned_month) {
        Layout::List => "list",
        Layout::Board => "board",
        Layout::Month => "month",
    };
    let column = views::Column::ALL[s.board_column.min(views::Column::ALL.len() - 1)].key();
    let selected = s.selected_task().map_or(serde_json::Value::Null, |t| {
        json!({
            "id": t.id,
            "title": t.title,
            "list": t.list,
            "list_name": s.list_name(&t.list),
            "flagged": t.flagged,
            "done": t.is_done(),
            "started": t.started.is_some(),
            "due": t.due.map(crate::model::format_date),
        })
    });
    json!({
        "success": true,
        "view": s.view.name(),
        "layout": layout,
        "phone": s.phone,
        "board_column": column,
        "month": s.month.format("%Y-%m").to_string(),
        "month_day": s.month_day.map(crate::model::format_date),
        "listed_day": crate::model::format_date(views::day_listed(s.month, s.month_day, today)),
        "tasks": s.tasks.len(),
        "open": s.tasks.iter().filter(|t| !t.is_done()).count(),
        "flagged": s.tasks.iter().filter(|t| !t.is_done() && t.flagged).count(),
        "selected": selected,
        "sheet": match &s.sheet {
            None => "none",
            Some(state::Sheet::Task(_)) => "task",
            Some(state::Sheet::File) => "file",
            Some(state::Sheet::MoveTo(_)) => "move",
        },
        "sidebar": match s.sidebar {
            SidebarState::Expanded => "expanded",
            SidebarState::Rail => "rail",
            SidebarState::Handle => "handle",
        },
        "notice": s.notice,
    })
    .to_string()
}

fn state_op(mut data: RefAny) -> CustomE2eOpResult {
    let json = match data.downcast_ref::<Tasks>() {
        Some(s) => state_json(&s),
        None => "{\"success\":false,\"error\":\"no app state\"}".to_string(),
    };
    CustomE2eOpResult {
        handled: true,
        json: AzString::from(json.as_str()),
    }
}

extern "C" fn on_op(data: RefAny, info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    match name.as_str() {
        OP_NAME => load_sample(data, info),
        LAYOUT_OP => show_layout(data, info, args.as_str()),
        STATE_OP => state_op(data),
        SHOW_TAB_OP => show_tab(data, info, args.as_str()),
        _ => CustomE2eOpResult {
            handled: false,
            json: AzString::from(""),
        },
    }
}

/// `aztasks_show_tab`: the ribbon tab the argument `index` names, the window built again.
fn show_tab(mut data: RefAny, mut info: CallbackInfo, args: &str) -> CustomE2eOpResult {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Tasks>() else {
        return CustomE2eOpResult {
            handled: true,
            json: AzString::from("{\"success\":false,\"error\":\"no app state\"}"),
        };
    };
    let index = Json::parse(AzString::from(args))
        .into_result()
        .ok()
        .and_then(|json| json.get_key(AzString::from("index")).into_option())
        .and_then(|value| value.as_int().into_option())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
        .min(2);
    // File is its pages: the tab is chosen the way a click chooses it
    crate::ui_ribbon::choose_tab(&mut guard, index);
    let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
    CustomE2eOpResult {
        handled: true,
        json: AzString::from(format!("{{\"success\":true,\"tab\":{index}}}").as_str()),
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
    let did = match nav::sample_step(s.reading.is_over(), s.tasks.len()) {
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
