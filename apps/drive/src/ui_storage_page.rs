//! Add drive > Other storage, drawn, after the storage is connected: a new account or one that is there, the paper of a new account, and the
//! code with which this computer comes into an account. What the buttons do is [`crate::storage_page`]'s, and the page before it is
//! [`crate::ui_storage_pick`]'s.

use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    l10n::{self, t_text, Phrase, Text},
};
use azlin_client::first::Event;

use crate::{
    add_flow, camera, code_squares,
    pay_page::{PayEvent, Step as PayStep},
    paper::{paper_pdf, print_copy, save_private, Saved},
    storage_page::{paper, Found, StorageEvent, StoragePage, Then},
    ui_add_drive::everywhere,
    with_state, DriveState, Popup,
};

pub(crate) const PAGE: AzString = AzString::from_const_str("__azdrive_storage_account");
pub(crate) const NEW: AzString = AzString::from_const_str("__azdrive_storage_new");
pub(crate) const NAME: AzString = AzString::from_const_str("__azdrive_storage_name");
pub(crate) const NAMED: AzString = AzString::from_const_str("__azdrive_storage_named");
pub(crate) const JOIN: AzString = AzString::from_const_str("__azdrive_storage_join");
pub(crate) const AGAIN: AzString = AzString::from_const_str("__azdrive_storage_again");
pub(crate) const PRINT: AzString = AzString::from_const_str("__azdrive_storage_print");
pub(crate) const SAVE: AzString = AzString::from_const_str("__azdrive_storage_save");
pub(crate) const OPEN: AzString = AzString::from_const_str("__azdrive_storage_open");
pub(crate) const CODE: AzString = AzString::from_const_str("__azdrive_storage_code");
pub(crate) const WORDS: AzString = AzString::from_const_str("__azdrive_storage_words");
pub(crate) const COPY: AzString = AzString::from_const_str("__azdrive_storage_copy");
pub(crate) const LINE: AzString = AzString::from_const_str("__azdrive_storage_line");
pub(crate) const CONTINUE: AzString = AzString::from_const_str("__azdrive_storage_continue");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_storage_problem");

/// What a button does.
#[derive(Clone)]
enum Does {
    Page(StorageEvent),
    Print,
    Save,
    CopyCode,
}

struct Press {
    app: RefAny,
    does: Does,
}

/// A line of text on a page of the account.
pub(crate) fn words(text: &str, css: &str) -> Dom {
    Dom::create_span_with_text(AzString::from(text)).with_css(css)
}

fn label(key: &str, css: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(key)).with_css(css)
}

/// The buttons at the end of a page.
pub(crate) fn foot(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; justify-content: flex-end; flex-wrap: wrap; margin-top: 12px;")
        .with_children(DomVec::from(children))
}

/// The six words, large: a person compares them with the other screen.
pub(crate) fn six_words(text: &str) -> Dom {
    words(text, "font-size: 18px; font-weight: bold; margin-top: 10px; user-select: text;")
}

fn button(app: &RefAny, key: &str, kind: ButtonType, does: Does, why_not: Option<&str>) -> Dom {
    let press = RefAny::new(Press { app: app.clone(), does });
    let mut button = Button::with_type(l10n::label(key), kind).with_on_click(press, on_press as ButtonOnClickCallbackType);
    if let Some(why) = why_not {
        button = button.with_disabled(l10n::label(why));
    }
    button.dom().with_css("margin-left: 6px; margin-top: 4px;")
}

/// The page, below the dialog's own Back.
pub(crate) fn page(p: &StoragePage, app: &RefAny) -> Dom {
    let busy = p.busy.then_some("azdrive-add-wait-step");
    let mut lines = match &p.then {
        Then::Picking => vec![crate::ui_storage_pick::page(&p.picker, app, on_pick)],
        Then::Ask => {
            let is_here = matches!(p.found, Found::Account(_));
            let new = if is_here { ButtonType::Default } else { ButtonType::Primary };
            let mut buttons = vec![
                button(app, "azdrive-storage-have-account", ButtonType::Default, Does::Page(StorageEvent::Join), busy).with_id(JOIN),
                button(app, "azdrive-storage-new-account", new, Does::Page(StorageEvent::NewAccount), busy).with_id(NEW),
            ];
            if is_here {
                buttons.push(button(app, "azdrive-storage-again-drives", ButtonType::Primary, Does::Page(StorageEvent::Again), busy).with_id(AGAIN));
            }
            vec![words(p.drive_name(), "font-weight: bold; margin-top: 8px;"), foot(buttons)]
        }
        Then::Naming { name } => vec![
            label("azdrive-storage-name", "font-size: 12px; opacity: 0.75; margin-top: 8px; margin-bottom: 4px;"),
            TextInput::create()
                .with_text(AzString::from(name.as_str()))
                .with_accessibility_name(l10n::label("azdrive-storage-name"))
                .with_on_text_input(app.clone(), on_name as TextInputOnTextInputCallbackType)
                .dom()
                .with_id(NAME),
            foot(vec![
                button(app, "azdrive-add-back", ButtonType::Default, Does::Page(StorageEvent::Back), busy),
                button(app, "azdrive-storage-continue", ButtonType::Primary, Does::Page(StorageEvent::Named), busy).with_id(NAMED),
            ]),
        ],
        Then::Paper { kept, .. } => {
            let first = busy.or((!kept).then_some("azdrive-storage-paper-first"));
            vec![
                label("azdrive-storage-paper-why", "margin-top: 8px;"),
                foot(vec![
                    button(app, "azdrive-kit-print", ButtonType::Default, Does::Print, busy).with_id(PRINT),
                    button(app, "azdrive-kit-save-pdf", ButtonType::Default, Does::Save, busy).with_id(SAVE),
                ]),
                foot(vec![
                    button(app, "azdrive-add-back", ButtonType::Default, Does::Page(StorageEvent::Back), busy),
                    button(app, "azdrive-storage-open-account", ButtonType::Primary, Does::Page(StorageEvent::Open), first).with_id(OPEN),
                ]),
            ]
        }
        Then::Paying(paying) => {
            let mut lines = vec![crate::ui_pay_page::page(paying, app, on_pay)];
            // The servers did not open it at the first try.
            if matches!(paying.step, PayStep::Opening) && !paying.busy {
                lines.push(foot(vec![
                    button(app, "azdrive-storage-open-account", ButtonType::Primary, Does::Page(StorageEvent::Open), busy).with_id(OPEN),
                ]));
            }
            lines
        }
        Then::Joining { shown, line } => {
            let mut buttons = vec![button(app, "azdrive-add-back", ButtonType::Default, Does::Page(StorageEvent::Back), busy)];
            if let Some(key) = p.lens.button() {
                buttons.push(button(app, key, ButtonType::Default, Does::Page(StorageEvent::Camera), busy).with_id(camera::BUTTON));
            }
            buttons.push(button(app, "azdrive-storage-continue", ButtonType::Primary, Does::Page(StorageEvent::Continue), busy).with_id(CONTINUE));
            vec![
                label("azdrive-storage-join-how", "margin-top: 8px;"),
                // First the other computer reads these squares, and then this one reads its square: never both at a time.
                camera::picture(&p.lens, app).unwrap_or_else(|| code_squares::in_turn(&shown.code, app).with_id(CODE)),
                six_words(&shown.words).with_id(WORDS),
                foot(vec![button(app, "azdrive-storage-copy-code", ButtonType::Default, Does::CopyCode, None).with_id(COPY)]),
                label("azdrive-storage-line", "font-size: 12px; opacity: 0.75; margin-top: 16px; margin-bottom: 4px;"),
                TextInput::create()
                    .with_text(AzString::from(line.as_str()))
                    .with_placeholder(AzString::from("azlin://…"))
                    .with_accessibility_name(l10n::label("azdrive-storage-line"))
                    .with_on_text_input(app.clone(), on_line as TextInputOnTextInputCallbackType)
                    .dom()
                    .with_id(LINE),
                foot(buttons),
            ]
        }
    };
    if !p.note.is_empty() {
        lines.push(words(&t_text(&p.note), "margin-top: 8px;"));
    }
    if !p.error.is_empty() {
        lines.push(words(&t_text(&p.error), "color: system:danger; margin-top: 8px;").with_id(PROBLEM));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_children(DomVec::from(lines))
        .with_id(PAGE)
}

fn does(app: &mut RefAny, info: &mut CallbackInfo, event: StorageEvent) -> Update {
    everywhere(with_state(app, info, |info, app, s| add_flow::storage(info, app, s, event)))
}

fn on_pick(app: &mut RefAny, info: &mut CallbackInfo, event: Event) -> Update {
    does(app, info, StorageEvent::Pick(event))
}

fn on_pay(app: &mut RefAny, info: &mut CallbackInfo, event: PayEvent) -> Update {
    does(app, info, StorageEvent::Pay(event))
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, press)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.does.clone())) else {
        return Update::DoNothing;
    };
    match press {
        Does::Page(event) => does(&mut app, &mut info, event),
        Does::Print => keep_paper(&mut app, &mut info, true),
        Does::Save => keep_paper(&mut app, &mut info, false),
        Does::CopyCode => {
            let code = app.downcast_ref::<DriveState>().and_then(|s| match &page_of(&s)?.then {
                Then::Joining { shown, .. } => Some(shown.code.clone()),
                Then::Picking | Then::Ask | Then::Naming { .. } | Then::Paper { .. } | Then::Paying(_) => None,
            });
            // The code is public: whoever has it can let this computer into his own account, and no more.
            if let Some(code) = code {
                copy_text(&mut info, &code);
            }
            Update::DoNothing
        }
    }
}

/// `text` for the clipboard of the system.
pub(crate) fn copy_text(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
}

fn page_of(s: &DriveState) -> Option<&StoragePage> {
    match s.popup.as_ref()? {
        Popup::AddDrive(d) => Some(&d.storage),
        _ => None,
    }
}

/// Prints or saves the paper. Only what went well lets the person open the account.
fn keep_paper(app: &mut RefAny, info: &mut CallbackInfo, print: bool) -> Update {
    let made = {
        let Some(s) = app.downcast_ref::<DriveState>() else {
            return Update::DoNothing;
        };
        page_of(&s).and_then(|p| match &p.then {
            Then::Paper { text, .. } => {
                let paper = paper(text, p.drive_name());
                Some((paper.file_name.clone(), paper_pdf(info, &paper)))
            }
            Then::Picking | Then::Ask | Then::Naming { .. } | Then::Paying(_) | Then::Joining { .. } => None,
        })
    };
    let Some((name, bytes)) = made else {
        return Update::DoNothing;
    };
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(why) => return kept(app, info, Err(Text::from(why))),
    };
    if print {
        let opened = print_copy(&name, &bytes).and_then(|path| azul_appkit::files::open_file(&path));
        let said = opened.map(|()| Text::key("azdrive-kit-print-open"));
        kept(app, info, said.map_err(|why| Text::from(Phrase::new("azdrive-kit-print-failed").arg("why", why))))
    } else {
        save_private("azdrive-kit-save-pdf", &name, bytes, app.clone(), on_saved);
        Update::DoNothing
    }
}

fn on_saved(info: &mut CallbackInfo, mut app: RefAny, saved: Saved) -> Update {
    let said = if saved.ok {
        Ok(Text::from(Phrase::new("azdrive-kit-saved").arg("name", saved.name)))
    } else {
        Err(Text::key("azdrive-kit-not-saved"))
    };
    kept(&mut app, info, said)
}

/// What became of the paper is said.
fn kept(app: &mut RefAny, info: &mut CallbackInfo, said: Result<Text, Text>) -> Update {
    everywhere(with_state(app, info, |info, app, s| {
        let is_kept = said.is_ok();
        if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
            d.storage.note = said.unwrap_or_else(|why| why);
        }
        if is_kept {
            add_flow::storage(info, app, s, StorageEvent::PaperKept);
        }
    }))
}

extern "C" fn on_line(data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    typed(data, StorageEvent::Line(state.get_text().as_str().to_string()))
}

extern "C" fn on_name(data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    typed(data, StorageEvent::Name(state.get_text().as_str().to_string()))
}

fn typed(mut data: RefAny, event: StorageEvent) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(Popup::AddDrive(d)) = s.popup.as_mut() {
            // Typing starts no work.
            let _none = d.storage.on(event, &std::collections::BTreeMap::new());
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}
