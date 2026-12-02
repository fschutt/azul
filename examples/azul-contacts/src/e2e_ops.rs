//! The debug server's ops of AzContacts: a phone has no command line (`--sample`), a scenario file
//! cannot long-press a row it cannot find by coordinates. They exist only where the debug server
//! does: a shipped build has no server to call them.
//!
//! - `azcontacts_load_sample`: fills an EMPTY address book with the sample contacts (the same 300
//!   `--sample` writes, their files too), reads it and selects the first contact;
//! - `azcontacts_open_sheet` (`index`: the place in the list, 0 the first): selects that contact and
//!   opens its quick-action sheet, as a long press on its row does on a phone.

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff};

use crate::{
    ui::{self, ContactsApp},
    ui_sheet::Sheet,
};

/// The op that loads the sample.
pub const LOAD_SAMPLE: &str = "azcontacts_load_sample";
/// The op that opens a contact's sheet.
pub const OPEN_SHEET: &str = "azcontacts_open_sheet";

/// The definition the server lists for an op: its name, what it does and its arguments (`args` is
/// the JSON of the argument list).
fn definition(name: &str, summary: &str, description: &str, args: &str) -> Json {
    let text = format!(
        "{{\"name\":\"{name}\",\"summary\":\"{summary}\",\"description\":\"{description}\",\"args\":{args},\"examples\":[]}}"
    );
    Json::parse(AzString::from(text.as_str())).into_result().unwrap_or_else(|_| Json::null())
}

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    config.add_e2e_command(
        AzString::from(LOAD_SAMPLE),
        definition(
            LOAD_SAMPLE,
            "fill an empty address book with the sample contacts",
            "Writes the 300 contacts of the sample (the same files --sample writes) and reads them: the first \
             contact is selected. An address book that has contacts is left as it is.",
            "[]",
        ),
        on_op,
    );
    config.add_e2e_command(
        AzString::from(OPEN_SHEET),
        definition(
            OPEN_SHEET,
            "open the quick-action sheet of a contact (a phone's long press)",
            "index: the place of the contact in the list (0 is the first). The contact is selected and its sheet \
             opens; on a desktop layout the sheet draws nothing.",
            r#"[{"name":"index","type":"number"}]"#,
        ),
        on_op,
    );
}

/// The place in the list the op's arguments ask for (none: 0).
fn index_of(args: &str) -> usize {
    Json::parse(AzString::from(args))
        .into_result()
        .ok()
        .and_then(|json| json.get_key("index").into_option())
        .and_then(|value| value.as_int().into_option())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    let reply = |json: &str| CustomE2eOpResult {
        handled: true,
        json: AzString::from(json),
    };
    let app = data.clone();
    let answer = {
        let Some(mut guard) = data.downcast_mut::<ContactsApp>() else {
            return reply("{\"success\":false,\"error\":\"no app state\"}");
        };
        let s = &mut *guard;
        match name.as_str() {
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
                    None => "{\"success\":false,\"error\":\"no such contact\"}".to_string(),
                }
            }
            _ => return CustomE2eOpResult { handled: false, json: AzString::from("") },
        }
    };
    // The window is built again, now that it has the contacts (or the sheet).
    let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
    reply(&answer)
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

#[cfg(test)]
#[path = "e2e_ops_test.rs"]
mod e2e_ops_test;
