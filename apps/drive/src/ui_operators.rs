//! Add drive > Storage operators, drawn: the operators of this computer, the field for a link, a card's file, the test
//! cluster; a card's question before it is added, and the question before an operator with drives here goes. What the
//! buttons do is [`crate::operators`]'s. The page reads top to bottom on a phone: every row wraps, nothing has a fixed
//! width, and each button says its operator to a screen reader.

use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType},
    dialog::{FileDialog, FileOpenResult},
    option::OptionFileTypeList,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t, t_args, Arg};

use crate::{
    add_flow,
    operators::{OperatorEvent, OperatorsPage, Row},
    ui_add_drive::everywhere,
    with_state, DriveState, Popup,
};
use azcloud_kit::operators::Adding;

pub(crate) const PAGE: AzString = AzString::from_const_str("__azdrive_operators");
pub(crate) const LINK: AzString = AzString::from_const_str("__azdrive_operators_link");
pub(crate) const LOOK: AzString = AzString::from_const_str("__azdrive_operators_look");
pub(crate) const FILE: AzString = AzString::from_const_str("__azdrive_operators_file");
pub(crate) const TEST: AzString = AzString::from_const_str("__azdrive_operators_test");
pub(crate) const ADD: AzString = AzString::from_const_str("__azdrive_operators_add");
pub(crate) const REMOVE_NOW: AzString = AzString::from_const_str("__azdrive_operators_remove_now");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_operators_problem");

/// What a button carries: the app and what it does. `None`: the file picker, whose answer is the event.
struct Press {
    app: RefAny,
    event: Option<OperatorEvent>,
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

fn button(app: &RefAny, text: AzString, kind: ButtonType, event: Option<OperatorEvent>, busy: bool) -> Dom {
    let press = RefAny::new(Press { app: app.clone(), event });
    let mut button = Button::with_type(text, kind).with_on_click(press, on_press as ButtonOnClickCallbackType);
    if busy {
        button = button.with_disabled(l10n::label("azdrive-add-wait-step"));
    }
    button.dom().with_css("margin-left: 6px; margin-top: 4px;")
}

fn key(name: &str) -> AzString {
    l10n::label(name)
}

/// "TEST Test cluster", so a test operator is never taken for a real one.
fn name_of(name: &str, test: bool) -> AzString {
    if test {
        AzString::from(t_args("azdrive-operators-test-name", &[("name", Arg::from(name))]))
    } else {
        AzString::from(name)
    }
}

fn row(app: &RefAny, row: &Row, drives: Vec<String>, busy: bool) -> Dom {
    let address = if row.address.is_empty() { key("azdrive-operators-no-card") } else { AzString::from(row.address.as_str()) };
    let says = t_args("azdrive-operators-remove-name", &[("name", Arg::from(row.name.as_str()))]);
    let remove = OperatorEvent::Remove(row.id.clone(), drives);
    Dom::create_div()
        .with_css(ROW)
        .with_child(
            stack(vec![
                words(name_of(&row.name, row.test), "font-weight: bold;"),
                words(address, SMALL),
                words(AzString::from(row.fingerprint.as_str()), SMALL),
            ])
            .with_css("flex-grow: 1; min-width: 180px;"),
        )
        .with_child(
            button(app, key("azdrive-operators-remove"), ButtonType::Default, Some(remove), busy)
                .with_accessibility_info(SmallAriaInfo::label(says).to_full_info()),
        )
}

/// The question before a card is added: its name, its address and its fingerprint, in this order.
fn question(p: &OperatorsPage, app: &RefAny) -> Option<Dom> {
    let (card, adding) = p.offered.as_ref()?;
    let ask = match adding {
        Adding::New => "azdrive-operators-ask-new",
        Adding::Newer => "azdrive-operators-ask-newer",
        Adding::Same => "azdrive-operators-have",
    };
    let mut lines = vec![
        words(name_of(card.name(), card.is_test()), "font-weight: bold; margin-top: 8px;"),
        words(AzString::from(card.token_server()), SMALL),
        words(AzString::from(card.fingerprint()), "font-family: monospace; font-size: 15px; margin-top: 6px;"),
        words(AzString::from(card.contact()), SMALL),
        words(key(ask), "margin-top: 8px;"),
    ];
    let mut buttons = vec![button(app, key("azdrive-add-back"), ButtonType::Default, Some(OperatorEvent::Back), p.busy)];
    if *adding != Adding::Same {
        let add = key("azdrive-operators-add");
        buttons.push(button(app, add, ButtonType::Primary, Some(OperatorEvent::Add), p.busy).with_id(ADD));
    }
    lines.push(foot(buttons));
    Some(stack(lines))
}

/// The question before an operator goes: its drives here stop.
fn farewell(p: &OperatorsPage, app: &RefAny) -> Option<Dom> {
    let (row, drives) = p.leaving.as_ref()?;
    let name = ("name", Arg::from(row.name.as_str()));
    let ask = if drives.is_empty() {
        t_args("azdrive-operators-ask-remove", &[name])
    } else {
        t_args("azdrive-operators-ask-remove-drives", &[name, ("drives", Arg::from(drives.join(", ")))])
    };
    let buttons = vec![
        button(app, key("azdrive-add-back"), ButtonType::Default, Some(OperatorEvent::Back), p.busy),
        button(app, key("azdrive-operators-remove"), ButtonType::Danger, Some(OperatorEvent::RemoveNow), p.busy)
            .with_id(REMOVE_NOW),
    ];
    Some(stack(vec![words(AzString::from(ask), "margin-top: 8px;"), foot(buttons)]))
}

fn foot(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; flex-wrap: wrap; margin-top: 12px;")
        .with_children(DomVec::from(children))
}

/// The page. `drives_of`: the names of the drives here that are an operator's; `test`: the test cluster to offer.
pub(crate) fn page(p: &OperatorsPage, drives_of: &dyn Fn(&str) -> Vec<String>, test: &str, app: &RefAny) -> Dom {
    if let Some(asking) = question(p, app).or_else(|| farewell(p, app)) {
        return asking.with_id(PAGE);
    }
    let mut children = vec![Dom::create_div().with_css(ROW).with_child(stack(vec![
        words(AzString::from("Azlin"), "font-weight: bold;"),
        words(key("azdrive-operators-built-in"), SMALL),
    ]))];
    children.extend(p.rows.iter().map(|r| row(app, r, drives_of(&r.id), p.busy)));
    let field = TextInput::create()
        .with_text(AzString::from(p.typed.as_str()))
        .with_placeholder(AzString::from("azlin-operator:token.example.com#…"))
        .with_on_text_input(app.clone(), on_link as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(LINK)
        .with_accessibility_info(SmallAriaInfo::label(t("azdrive-operators-link")).to_full_info());
    children.push(words(key("azdrive-operators-link"), "font-size: 12px; opacity: 0.75; margin-top: 16px; margin-bottom: 4px;"));
    children.push(field);
    let error = p.error.said();
    if !error.is_empty() {
        children.push(words(AzString::from(error), "color: system:danger; margin-top: 8px;").with_id(PROBLEM));
    }
    let mut buttons = vec![
        button(app, key("azdrive-operators-file"), ButtonType::Default, None, p.busy).with_id(FILE),
        button(app, key("azdrive-operators-look"), ButtonType::Primary, Some(OperatorEvent::Look), p.busy).with_id(LOOK),
    ];
    if !p.rows.iter().any(|row| row.test) {
        let use_test = Some(OperatorEvent::UseTest(test.to_string()));
        buttons.insert(0, button(app, key("azdrive-operators-use-test"), ButtonType::Default, use_test, p.busy).with_id(TEST));
    }
    children.push(foot(buttons));
    stack(children).with_id(PAGE)
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, event)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.event.clone())) else {
        return Update::DoNothing;
    };
    let event = match event {
        Some(event) => event,
        None => {
            let picked = FileDialog::open_file(
                AzString::from(t("azdrive-operators-file")),
                AzString::from(""),
                OptionFileTypeList::None,
            );
            let FileOpenResult::Picked(path) = picked else {
                return Update::DoNothing;
            };
            OperatorEvent::File(path.as_str().into())
        }
    };
    everywhere(with_state(&mut app, &mut info, |info, app, s| add_flow::operators(info, app, s, event)))
}

extern "C" fn on_link(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
            let _none = d.operators.on(OperatorEvent::Typed(state.get_text().as_str().to_string()));
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}
