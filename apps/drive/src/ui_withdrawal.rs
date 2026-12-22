//! "Vertrag widerrufen", drawn: the orders of a drive when there are several, the one that is withdrawn from with the field for
//! the name and "Widerruf bestätigen", then the confirmation with its PDF. What the buttons do is [`crate::withdrawal`]'s.
//! Every row wraps, so the page reads top to bottom on a phone.

use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType},
    dialog::FileDialog,
    pdf::Pdf,
    prelude::*,
    str::String as AzString,
    url::Url,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t, t_args, Arg, Text};

use crate::{
    paper::{block, A4},
    ui_dialogs::on_cancel_popup,
    with_state,
    withdrawal::{self, WithdrawalEvent, WithdrawalPage},
    DriveState, Popup,
};
use azcloud_kit::azlin_contract::WithdrawalView;

pub(crate) const PAGE: AzString = AzString::from_const_str("__azdrive_withdraw");
pub(crate) const NAME: AzString = AzString::from_const_str("__azdrive_withdraw_name");
pub(crate) const CONFIRM: AzString = AzString::from_const_str("__azdrive_withdraw_confirm");
pub(crate) const SAVE: AzString = AzString::from_const_str("__azdrive_withdraw_save");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_withdraw_problem");

const ROW: &str = "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; margin-top: 8px;";
const NAME_OF_ROW: &str = "min-width: 170px; opacity: 0.75;";

/// What a button does.
#[derive(Clone)]
enum Does {
    Event(WithdrawalEvent),
    /// The confirmation as a PDF.
    Save,
    /// The confirmation in the person's own mail program.
    Mail,
}

/// What a button carries.
struct Press {
    app: RefAny,
    does: Does,
}

fn words(text: impl Into<AzString>, css: &str) -> Dom {
    Dom::create_span_with_text(text.into()).with_css(css)
}

fn button(app: &RefAny, text: &str, kind: ButtonType, does: Does, busy: bool) -> Dom {
    let press = RefAny::new(Press { app: app.clone(), does });
    let mut button = Button::with_type(l10n::label(text), kind).with_on_click(press, on_press as ButtonOnClickCallbackType);
    if busy {
        button = button.with_disabled(l10n::label("azdrive-add-wait-step"));
    }
    button.dom().with_css("margin-left: 6px; margin-top: 4px;")
}

fn close(app: &RefAny) -> Dom {
    Button::create(l10n::label("azdrive-withdraw-close"))
        .with_on_click(app.clone(), on_cancel_popup as ButtonOnClickCallbackType)
        .dom()
        .with_css("margin-left: 6px; margin-top: 4px;")
}

fn foot(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; flex-wrap: wrap; margin-top: 16px;")
        .with_children(DomVec::from(children))
}

fn table(rows: Vec<(&'static str, String)>) -> Vec<Dom> {
    rows.into_iter()
        .map(|(key, value)| {
            Dom::create_div()
                .with_css(ROW)
                .with_child(words(l10n::label(key), NAME_OF_ROW))
                .with_child(words(value, ""))
        })
        .collect()
}

/// The orders to choose from, when there is more than one.
fn list(p: &WithdrawalPage, app: &RefAny) -> Vec<Dom> {
    if p.orders.is_empty() {
        let says = if p.busy { "azdrive-withdraw-looking" } else { "azdrive-withdraw-none" };
        return vec![words(l10n::label(says), "margin-top: 8px;")];
    }
    p.orders
        .iter()
        .enumerate()
        .map(|(at, order)| {
            let what = t_args(
                "azdrive-withdraw-contract-says",
                &[
                    ("tier", Arg::from(order.view.tier.as_str())),
                    ("months", Arg::from(order.view.months)),
                    ("order", Arg::from(order.view.checkout_id.as_str())),
                ],
            );
            let press = if order.view.withdrawn.is_some() { "azdrive-withdraw-show" } else { "azdrive-withdraw-choose" };
            Dom::create_div()
                .with_css(ROW)
                .with_child(words(what.clone(), "flex-grow: 1; min-width: 200px;"))
                .with_child(
                    button(app, press, ButtonType::Default, Does::Event(WithdrawalEvent::Choose(at)), p.busy)
                        .with_accessibility_info(SmallAriaInfo::label(format!("{}: {what}", t(press))).to_full_info()),
                )
        })
        .collect()
}

/// The page's title and body.
pub(crate) fn dialog_parts(p: &WithdrawalPage, app: &RefAny) -> (String, Dom) {
    let mut children = Vec::new();
    let mut title = "azdrive-withdraw-title";
    let mut buttons = vec![close(app)];
    match p.order().map(|order| &order.view) {
        None => children.extend(list(p, app)),
        Some(view) if view.withdrawn.is_some() => {
            title = "azdrive-withdraw-done-title";
            children.push(words(l10n::label("azdrive-withdraw-declaration"), "margin-top: 8px;"));
            children.extend(table(withdrawal::confirmation(p, view)));
            children.push(words(l10n::label("azdrive-withdraw-drive-says"), "margin-top: 12px;"));
            buttons.push(button(app, "azdrive-withdraw-mail", ButtonType::Default, Does::Mail, p.busy));
            buttons.push(button(app, "azdrive-receipts-save", ButtonType::Primary, Does::Save, p.busy).with_id(SAVE));
        }
        Some(view) => {
            children.extend(table(withdrawal::lines(p, view)));
            children.push(words(l10n::label("azdrive-withdraw-drive-says"), "margin-top: 12px;"));
            if view.name_asked {
                children.push(words(l10n::label("azdrive-withdraw-name"), "margin-top: 16px; margin-bottom: 4px; opacity: 0.75;"));
                children.push(
                    TextInput::create()
                        .with_text(AzString::from(p.name.as_str()))
                        .with_on_text_input(app.clone(), on_name as TextInputOnTextInputCallbackType)
                        .dom()
                        .with_id(NAME)
                        .with_accessibility_info(SmallAriaInfo::label(t("azdrive-withdraw-name")).to_full_info()),
                );
            }
            if p.orders.len() > 1 {
                buttons.push(button(app, "azdrive-add-back", ButtonType::Default, Does::Event(WithdrawalEvent::Back), p.busy));
            }
            buttons.push(
                button(app, "azdrive-withdraw-confirm", ButtonType::Danger, Does::Event(WithdrawalEvent::Confirm), p.busy)
                    .with_id(CONFIRM),
            );
        }
    }
    let error = p.error.said();
    if !error.is_empty() {
        children.push(words(error, "color: system:danger; margin-top: 8px;").with_id(PROBLEM));
    }
    children.push(foot(buttons));
    let body = Dom::create_div()
        .with_id(PAGE)
        .with_css("display: flex; flex-direction: column;")
        .with_children(DomVec::from(children));
    (t(title), body)
}

/// The confirmation on paper: black on white whatever mode the window is in.
pub(crate) fn confirmation_dom(p: &WithdrawalPage, view: &WithdrawalView) -> Dom {
    let mut body = Dom::create_body().with_css(
        "margin: 0px; padding: 56px; background: #ffffff; color: #000000; font-family: sans-serif; font-size: 13px; \
         display: flex; flex-direction: column;",
    );
    body.add_child(block(&t("azdrive-withdraw-done-title"), "font-size: 26px; font-weight: bold;"));
    body.add_child(block(&t("azdrive-withdraw-declaration"), "margin-top: 14px;"));
    for (key, value) in withdrawal::confirmation(p, view) {
        body.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; margin-top: 8px;")
                .with_child(block(&format!("{}:", t(key)), "width: 190px; flex-shrink: 0; font-weight: bold;"))
                .with_child(block(&value, "flex-grow: 1;")),
        );
    }
    body.add_child(block(&t("azdrive-withdraw-drive-says"), "margin-top: 18px;"));
    body
}

/// `made` of the confirmation the page shows, if it shows one.
fn of_confirmation<T>(app: &mut RefAny, made: impl FnOnce(&WithdrawalPage, &WithdrawalView) -> T) -> Option<T> {
    let s = app.downcast_ref::<DriveState>()?;
    let Some(Popup::Withdrawal(page)) = s.popup.as_ref() else {
        return None;
    };
    let order = page.order().filter(|order| order.view.withdrawn.is_some())?;
    Some(made(page, &order.view))
}

/// Asks where the PDF goes and writes it there.
fn save(app: &mut RefAny, info: &mut CallbackInfo) -> Update {
    let made = of_confirmation(app, |page, view| {
        let bytes = Pdf::create().from_dom_in_callback(*info, confirmation_dom(page, view), A4.0, A4.1);
        (withdrawal::file_name(view), bytes.as_ref().to_vec())
    });
    let Some((name, bytes)) = made else {
        return Update::DoNothing;
    };
    let note = if bytes.is_empty() {
        Text::key("azdrive-kit-no-pdf")
    } else if FileDialog::save_bytes(name.as_str(), "application/pdf", bytes) {
        l10n::Phrase::new("azdrive-kit-saved").arg("name", name.as_str()).into()
    } else {
        Text::key("azdrive-kit-not-saved")
    };
    with_state(app, info, |_info, _app, s| s.info(note))
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, does)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does.clone())) else {
        return Update::DoNothing;
    };
    match does {
        Does::Save => save(&mut app, &mut info),
        Does::Mail => {
            let link = of_confirmation(&mut app, withdrawal::mail_link);
            let opened = link.is_some_and(|link| Url::parse(link.as_str()).into_result().is_ok_and(|url| url.open()));
            if opened {
                return Update::DoNothing;
            }
            with_state(&mut app, &mut info, |_info, _app, s| s.info(Text::key("azdrive-withdraw-no-mail")))
        }
        Does::Event(event) => with_state(&mut app, &mut info, |info, app, s| crate::withdrawal_flow(info, app, s, event)),
    }
}

extern "C" fn on_name(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(Popup::Withdrawal(page)) = s.popup.as_mut() {
            let _none = page.on(WithdrawalEvent::Name(state.get_text().as_str().to_string()));
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}
