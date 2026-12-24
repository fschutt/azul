//! Add drive > Storage operators, drawn: the operators of this computer, the field for a link and a card's file; a card's
//! question before it is added, and the question before an operator goes. What the buttons do is [`crate::operators`]'s.
//! The page reads top to bottom on a phone: every row wraps, nothing has a fixed width, and each button says its operator
//! to a screen reader.

use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType},
    dialog::{FileDialog, FileOpenResult},
    dom::{AccessibilityInfo, AccessibilityRole},
    option::OptionFileTypeList,
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t_args, Arg};
use azcloud_kit::operators::Adding;

use crate::{
    add_flow::{self, AddEvent},
    operators::{OperatorEvent, OperatorsPage, Row},
    ui_add_drive::everywhere,
    with_state, DriveState, Popup,
};

pub(crate) const PAGE: AzString = AzString::from_const_str("__azdrive_operators");
pub(crate) const LINK: AzString = AzString::from_const_str("__azdrive_operators_link");
pub(crate) const LOOK: AzString = AzString::from_const_str("__azdrive_operators_look");
pub(crate) const FILE: AzString = AzString::from_const_str("__azdrive_operators_file");
pub(crate) const ADD: AzString = AzString::from_const_str("__azdrive_operators_add");
pub(crate) const REMOVE_NOW: AzString = AzString::from_const_str("__azdrive_operators_remove_now");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_operators_problem");

/// What a button does.
#[derive(Clone)]
enum Does {
    /// The page's own work.
    Page(OperatorEvent),
    /// The system's dialog for a card's file: its answer is the page's work.
    PickFile,
    /// "New drive" at this operator.
    NewDrive(String),
}

/// What a button carries.
struct Press {
    app: RefAny,
    does: Does,
}

/// What the file dialog carries.
struct PickRef {
    app: RefAny,
}

const SMALL: &str = "font-size: 12px; opacity: 0.75; margin-top: 2px;";
const ROW: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; margin-top: 8px;";

fn words(text: AzString, css: &str) -> Dom {
    Dom::create_span_with_text(text).with_css(css)
}

fn stack(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_children(DomVec::from(children))
}

/// A button; `why_not`: the key of what keeps it off.
fn button(app: &RefAny, text: &str, kind: ButtonType, does: Does, why_not: Option<&str>) -> Dom {
    let press = RefAny::new(Press { app: app.clone(), does });
    let mut button =
        Button::with_type(l10n::label(text), kind).with_on_click(press, on_press as ButtonOnClickCallbackType);
    if let Some(why) = why_not {
        button = button.with_disabled(l10n::label(why));
    }
    button.dom().with_css("margin-left: 6px; margin-top: 4px;")
}

/// "TEST Test cluster", so a test operator is never taken for a real one.
pub(crate) fn name_of(name: &str, test: bool) -> String {
    if test {
        t_args("azdrive-operators-test-name", &[("name", Arg::from(name))])
    } else {
        name.to_string()
    }
}

fn row(app: &RefAny, row: &Row, busy: Option<&str>) -> Dom {
    let no_card = row.address.is_empty().then_some("azdrive-operators-no-card");
    let address = match no_card {
        Some(key) => l10n::label(key),
        None => AzString::from(row.address.as_str()),
    };
    let named = |key: &str| {
        let says = t_args(key, &[("name", Arg::from(row.name.as_str()))]);
        AccessibilityInfo::named(AzString::from(says), AccessibilityRole::PushButton)
    };
    let new_drive = Does::NewDrive(row.id.clone());
    let remove = Does::Page(OperatorEvent::Remove(row.id.clone()));
    Dom::create_div()
        .with_css(ROW)
        .with_child(
            stack(vec![
                words(AzString::from(name_of(&row.name, row.test)), "font-weight: bold;"),
                words(address, SMALL),
                words(AzString::from(row.fingerprint.as_str()), SMALL),
            ])
            .with_css("flex-grow: 1; min-width: 180px;"),
        )
        .with_child(
            button(app, "azdrive-operators-new-drive", ButtonType::Default, new_drive, busy.or(no_card))
                .with_accessibility_info(named("azdrive-operators-new-drive-name")),
        )
        .with_child(
            button(app, "azdrive-operators-remove", ButtonType::Default, remove, busy)
                .with_accessibility_info(named("azdrive-operators-remove-name")),
        )
}

/// The question before a card is added: its name, its address and its fingerprint, in this order.
fn question(p: &OperatorsPage, app: &RefAny, busy: Option<&str>) -> Option<Dom> {
    let (card, adding) = p.offered.as_ref()?;
    let (ask, adds) = match adding {
        Adding::New => ("azdrive-operators-ask-new", true),
        Adding::Newer => ("azdrive-operators-ask-newer", true),
        Adding::Same => ("azdrive-operators-have", false),
    };
    let mut lines = vec![
        words(AzString::from(name_of(card.name(), card.is_test())), "font-weight: bold; margin-top: 8px;"),
        words(AzString::from(card.token_server()), SMALL),
        words(AzString::from(card.fingerprint()), "font-family: monospace; font-size: 15px; margin-top: 6px; user-select: text;"),
        words(AzString::from(card.contact()), SMALL),
        words(l10n::label(ask), "margin-top: 8px;"),
    ];
    let mut buttons = vec![button(app, "azdrive-add-back", ButtonType::Default, Does::Page(OperatorEvent::Back), busy)];
    if adds {
        let add = Does::Page(OperatorEvent::Add);
        buttons.push(button(app, "azdrive-operators-add", ButtonType::Primary, add, busy).with_id(ADD));
    }
    lines.push(foot(buttons));
    Some(stack(lines))
}

/// The question before an operator goes: its drives here stop.
fn farewell(p: &OperatorsPage, app: &RefAny, busy: Option<&str>) -> Option<Dom> {
    let (row, drives) = p.leaving.as_ref()?;
    let name = ("name", Arg::from(row.name.as_str()));
    let ask = if drives.is_empty() {
        t_args("azdrive-operators-ask-remove", &[name])
    } else {
        t_args("azdrive-operators-ask-remove-drives", &[name, ("drives", Arg::from(drives.join(", ")))])
    };
    let buttons = vec![
        button(app, "azdrive-add-back", ButtonType::Default, Does::Page(OperatorEvent::Back), busy),
        button(app, "azdrive-operators-remove", ButtonType::Danger, Does::Page(OperatorEvent::RemoveNow), busy)
            .with_id(REMOVE_NOW),
    ];
    Some(stack(vec![words(AzString::from(ask), "margin-top: 8px;"), foot(buttons)]))
}

fn foot(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; flex-wrap: wrap; margin-top: 12px;")
        .with_children(DomVec::from(children))
}

/// The page, below the dialog's own Back.
/// `ordering`: an order of the dialog is under way, and the seller stays what it is until it ends.
pub(crate) fn page(p: &OperatorsPage, ordering: bool, app: &RefAny) -> Dom {
    let busy = (p.busy || ordering).then_some("azdrive-add-wait-step");
    if let Some(asking) = question(p, app, busy).or_else(|| farewell(p, app, busy)) {
        return asking.with_id(PAGE);
    }
    let mut children = vec![Dom::create_div().with_css(ROW).with_child(stack(vec![
        words(AzString::from("Azlin"), "font-weight: bold;"),
        words(l10n::label("azdrive-operators-built-in"), SMALL),
    ]))];
    children.extend(p.rows.iter().map(|r| row(app, r, busy)));
    let field = TextInput::create()
        .with_text(AzString::from(p.typed.as_str()))
        .with_placeholder(AzString::from("azlin-operator:token.example.com#…"))
        .with_accessibility_name(l10n::label("azdrive-operators-link"))
        .with_on_text_input(app.clone(), on_link as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(LINK);
    let label = "font-size: 12px; opacity: 0.75; margin-top: 16px; margin-bottom: 4px;";
    children.push(words(l10n::label("azdrive-operators-link"), label));
    children.push(field);
    let error = l10n::t_text(&p.error);
    if !error.is_empty() {
        children.push(words(AzString::from(error), "color: system:danger; margin-top: 8px;").with_id(PROBLEM));
    }
    let look = Does::Page(OperatorEvent::Look);
    children.push(foot(vec![
        button(app, "azdrive-operators-file", ButtonType::Default, Does::PickFile, busy).with_id(FILE),
        button(app, "azdrive-operators-look", ButtonType::Primary, look, busy).with_id(LOOK),
    ]));
    stack(children).with_id(PAGE)
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, does)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does.clone())) else {
        return Update::DoNothing;
    };
    match does {
        Does::Page(event) => {
            everywhere(with_state(&mut app, &mut info, |info, app, s| add_flow::operators(info, app, s, event)))
        }
        Does::NewDrive(id) => {
            everywhere(with_state(&mut app, &mut info, |info, app, s| add_flow::event(info, app, s, AddEvent::BuyAt(id))))
        }
        Does::PickFile => {
            let _request = FileDialog::open_file(
                l10n::label("azdrive-operators-file"),
                OptionString::None,
                OptionFileTypeList::None,
                RefAny::new(PickRef { app }),
                on_file_picked,
            );
            Update::DoNothing
        }
    }
}

/// The system's dialog answered: the card in the file is shown.
extern "C" fn on_file_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let event = OperatorEvent::File(path.inner.as_str().into());
    let Some(mut app) = data.downcast_ref::<PickRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    everywhere(with_state(&mut app, &mut info, |info, app, s| add_flow::operators(info, app, s, event)))
}

extern "C" fn on_link(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
            // Typing starts no work.
            let _none = d.operators.on(OperatorEvent::Typed(state.get_text().as_str().to_string()), &[]);
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}
