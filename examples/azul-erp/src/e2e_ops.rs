//! AzERP's ops for the scenario files and the debug server: a first start (no record, the register,
//! the window as it opens) and the form factor (a phone's layout or a desktop's, whatever the window
//! is). A phone has no command line for `--sample` and keeps its data folder between the files of one
//! run; a desktop host is no touch platform, so a narrow window stays a desktop's. The same file runs
//! on every platform. They exist only where the debug server does.

use azul::{
    error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString,
    time::SystemTimeDiff, widgets::FormFactor,
};

use crate::ui::{frame, with_erp};

/// Back to a first start: every record's file deleted, the register shown.
pub const OP_RESET: &str = "azerp_reset";
/// The form factor: `phone`, `desktop`, or `auto` (the window and the platform decide).
pub const OP_FORM: &str = "azerp_form";

/// The description `list_app_ops` shows for an op.
#[must_use]
pub fn op_def(name: &str, summary: &str, args: &serde_json::Value) -> String {
    serde_json::json!({
        "name": name,
        "summary": summary,
        "description": summary,
        "args": args,
        "examples": [],
    })
    .to_string()
}

/// Adds the ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    let ops = [
        (
            OP_RESET,
            "delete every record and show the register: a first start",
            serde_json::json!([]),
        ),
        (
            OP_FORM,
            "lay the window out as a phone's, a desktop's or as the platform decides",
            serde_json::json!([{ "name": "form", "type": "string" }]),
        ),
    ];
    for (name, summary, args) in &ops {
        let json = Json::parse(AzString::from(op_def(name, summary, args).as_str()))
            .into_result()
            .unwrap_or_else(|_| Json::null());
        config.add_e2e_command(AzString::from(*name), json, on_op);
    }
}

/// The form an `azerp_form` step names (`phone`, `desktop`; anything else: `auto`).
#[must_use]
pub fn form_asked(args: &str) -> FormFactor {
    let named = serde_json::from_str::<serde_json::Value>(args)
        .ok()
        .and_then(|v| {
            v.get("form")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        });
    frame::form_of(named.as_deref())
}

extern "C" fn on_op(
    mut data: RefAny,
    mut info: CallbackInfo,
    name: AzString,
    args: AzString,
) -> CustomE2eOpResult {
    let answer = |json: serde_json::Value| CustomE2eOpResult {
        handled: true,
        json: AzString::from(json.to_string().as_str()),
    };
    let result = match name.as_str() {
        OP_RESET => {
            let _ = with_erp(&mut data, &mut info, |s, _| s.fresh());
            answer(serde_json::json!({ "success": true }))
        }
        OP_FORM => {
            let form = form_asked(args.as_str());
            let _ = with_erp(&mut data, &mut info, |s, _| {
                s.form = form;
                s.sidebar = frame::initial_sidebar(form, frame::touch_platform());
            });
            answer(serde_json::json!({ "success": true }))
        }
        _ => {
            return CustomE2eOpResult {
                handled: false,
                json: AzString::from(""),
            }
        }
    };
    // The window is built again, now that the state has changed.
    let timer = Timer::create(data.clone(), on_rebuild, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
    result
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

#[cfg(test)]
#[path = "e2e_ops_test.rs"]
mod e2e_ops_test;
