//! Add drive > Other storage, drawn: the field for an `azlin://` text, and the question before the storage is used: who runs it, where it
//! is and the fingerprint of its key. The steps are [`Picker`]'s (libs/storage-client, `first`), the same as in the other apps. The page
//! reads top to bottom on a phone: every row wraps, and nothing has a fixed width.

use azcloud_kit::operators::{check_name, skeleton};
use azlin_client::{
    first::{Event, Fault, Met, NotRead, Picker, Step},
    NoMap, NoStart, NotDone, Trouble,
};
use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, Phrase, Text};

pub(crate) const PAGE: AzString = AzString::from_const_str("__azdrive_storage");
pub(crate) const ADDRESS: AzString = AzString::from_const_str("__azdrive_storage_address");
pub(crate) const CONNECT: AzString = AzString::from_const_str("__azdrive_storage_connect");
pub(crate) const YES: AzString = AzString::from_const_str("__azdrive_storage_yes");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_storage_problem");

/// What the app does with a press: it gives the event to its [`Picker`] and starts the work.
pub(crate) type Does = fn(&mut RefAny, &mut CallbackInfo, Event) -> Update;

/// What a button carries.
struct Press {
    app: RefAny,
    does: Does,
    event: Event,
}

/// What the field carries.
struct Field {
    app: RefAny,
    does: Does,
}

const SMALL: &str = "font-size: 12px; opacity: 0.75; margin-top: 2px;";

fn words(text: &str, css: &str) -> Dom {
    Dom::create_span_with_text(AzString::from(text)).with_css(css)
}

fn label(key: &str, css: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(key)).with_css(css)
}

/// The page, below the dialog's own Back.
pub(crate) fn page(p: &Picker, app: &RefAny, does: Does) -> Dom {
    let press = |event: Event| RefAny::new(Press { app: app.clone(), does, event });
    let button = |key: &str, kind: ButtonType, event: Event, is_off: bool| {
        let mut button =
            Button::with_type(l10n::label(key), kind).with_on_click(press(event), on_press as ButtonOnClickCallbackType);
        if is_off {
            button = button.with_disabled(l10n::label("azdrive-add-wait-step"));
        }
        button.dom().with_css("margin-left: 6px; margin-top: 4px;")
    };
    let children = match p.step() {
        Step::Asking(address, met) | Step::Keeping(address, met) => {
            let waits = p.waits();
            let mut lines = question(met, &address.server().to_string());
            lines.push(foot(vec![
                button("azdrive-add-back", ButtonType::Default, Event::Back, waits),
                button("azdrive-storage-yes", ButtonType::Primary, Event::Yes, waits).with_id(YES),
            ]));
            lines
        }
        Step::Connected(address) => vec![
            label("azdrive-storage-connected", "margin-top: 8px;"),
            words(&address.server().to_string(), SMALL),
        ],
        Step::Choose | Step::Meeting(_) => {
            let waits = p.waits();
            let mut lines = field(p, app, does);
            let mut buttons = Vec::new();
            if waits {
                buttons.push(button("azdrive-add-back", ButtonType::Default, Event::Back, false));
            }
            buttons.push(button("azdrive-storage-connect", ButtonType::Primary, Event::Connect, waits).with_id(CONNECT));
            lines.push(foot(buttons));
            lines
        }
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_children(DomVec::from(children))
        .with_id(PAGE)
}

fn field(p: &Picker, app: &RefAny, does: Does) -> Vec<Dom> {
    let input = TextInput::create()
        .with_text(AzString::from(p.typed()))
        .with_placeholder(AzString::from("azlin://…"))
        .with_accessibility_name(l10n::label("azdrive-storage-address"))
        .with_on_text_input(RefAny::new(Field { app: app.clone(), does }), on_typed as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(ADDRESS);
    let mut lines = vec![label("azdrive-storage-address", "font-size: 12px; opacity: 0.75; margin-bottom: 4px;"), input];
    if let Some(fault) = p.fault() {
        let text = l10n::t_text(&words_of(fault));
        lines.push(words(&text, "color: system:danger; margin-top: 8px;").with_id(PROBLEM));
    }
    lines
}

/// Who runs it, where it is and the fingerprint, in this order.
fn question(met: &Met, address: &str) -> Vec<Dom> {
    vec![
        words(met.operator(), "font-weight: bold; margin-top: 8px;"),
        words(address, SMALL),
        words(&met.fingerprint(), "font-family: monospace; font-size: 15px; margin-top: 6px; user-select: text;"),
        label("azdrive-operators-ask-new", "margin-top: 8px;"),
    ]
}

fn foot(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; flex-wrap: wrap; margin-top: 12px;")
        .with_children(DomVec::from(children))
}

/// What the person reads when it did not work. Most reasons have one thing that she can do. For the others the log has the reason
/// (`storage_page`).
pub(crate) fn words_of(fault: &Fault) -> Text {
    Text::from(match fault {
        Fault::Text(NotRead::OtherText | NotRead::Unknown) => Phrase::new("azdrive-storage-no-address"),
        Fault::Text(
            NotRead::TooLong
            | NotRead::Broken
            | NotRead::Empty
            | NotRead::BadAddress
            | NotRead::NoKey
            | NotRead::NoRoot
            | NotRead::OddField,
        ) => Phrase::new("azdrive-storage-not-whole"),
        Fault::OtherApp(_) => Phrase::new("azdrive-storage-other-link"),
        Fault::NoStart(NoStart::Folder(Trouble::InUse)) => Phrase::new("azdrive-storage-in-use"),
        Fault::NoStart(NoStart::Folder(_) | NoStart::Map(_) | NoStart::Limit(_) | NoStart::Tls(_) | NoStart::NoRuntime) => {
            Phrase::new("azdrive-storage-again")
        }
        Fault::PosesAs(name) => Phrase::new("azdrive-storage-poses").arg("name", name.clone()),
        Fault::NotDone(why) => match why {
            NotDone::NoNode(_) | NotDone::NoAnswer(_) | NotDone::NoMapYet => Phrase::new("azdrive-storage-silent"),
            NotDone::Map(NoMap::NewerThanThisProgram { .. }) => Phrase::new("azdrive-storage-update"),
            NotDone::Map(
                NoMap::NotSigned
                | NoMap::OtherCluster { .. }
                | NoMap::Older { .. }
                | NoMap::Fork { .. }
                | NoMap::ReplacedKey { .. }
                | NoMap::Unreadable { .. },
            ) => Phrase::new("azdrive-storage-another"),
            NotDone::Refused(_)
            | NotDone::NoRightAnyMore
            | NotDone::Later { .. }
            | NotDone::Unknown(_)
            | NotDone::Stopped
            | NotDone::Disk(_) => Phrase::new("azdrive-storage-again"),
        },
    })
}

/// Whether a storage that is not built in may call itself `name`, for the `may_use` of [`azlin_client::first::Contact`]. Anybody can
/// give his storage any name, and people read the name first. So one that reads like Azlin, or like a storage that is on this computer
/// already (`taken`, with another key), is refused.
pub(crate) fn may_use(name: &str, taken: &[&str]) -> bool {
    let reads = skeleton(name);
    check_name(name).is_ok() && taken.iter().all(|other| skeleton(other) != reads)
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, does, event)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does, p.event.clone())) else {
        return Update::DoNothing;
    };
    does(&mut app, &mut info, event)
}

extern "C" fn on_typed(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some((mut app, does)) = data.downcast_ref::<Field>().map(|f| (f.app.clone(), f.does)) {
        // The field shows what was typed by itself, so the page is not drawn again for it.
        let _drawn = does(&mut app, &mut info, Event::Typed(state.get_text().as_str().to_string()));
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

#[cfg(test)]
#[path = "ui_storage_pick_test.rs"]
mod tests;
