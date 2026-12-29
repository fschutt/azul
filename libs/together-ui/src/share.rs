//! The Share sheet of a document, the same in every program: who has it open, the links and what they allow, and the
//! field for a link somebody sent.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, ModalOnCloseCallbackType, RefAny, TextInputOnTextInputCallbackType, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{Modal, ModalState, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azlin_together::{invite::Invite, Right};
use azul_appkit::{
    l10n::{label, t},
    pieces::{block, button, column, flex_row, primary, text},
};

use crate::{
    doc::{LiveDoc, PersonHere, Says},
    editor::color,
};

/// The ids of the sheet, for scenarios and for the screen reader.
pub const SHEET: &str = "share-sheet";
pub const COPY_EDIT: &str = "share-copy-edit";
pub const COPY_READ: &str = "share-copy-read";
pub const STOP_EDIT: &str = "share-stop-edit";
pub const STOP_READ: &str = "share-stop-read";
pub const JOIN_FIELD: &str = "share-join-field";
pub const JOIN: &str = "share-join";
pub const NAME_FIELD: &str = "share-name";

/// What a button of the sheet asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Copy(Right),
    Stop(Right),
    Join,
    Close,
}

/// What the sheet holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Share {
    pub open: bool,
    /// The link in the field.
    pub typed: String,
    /// What the others see this person as.
    pub name: String,
    /// The key of the sentence under the buttons.
    pub said: Option<&'static str>,
}

/// Whose document the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// It shows none: the sheet only opens the document of a link.
    NoDocument,
    /// One of this device, where its links are made.
    Own,
    /// One that came by a link: only its host makes links.
    Guest,
}

/// A program with a Share sheet.
pub trait ShareHost: Sized + 'static {
    fn share(&mut self) -> &mut Share;
    fn act(&mut self, info: &mut CallbackInfo, app: &RefAny, act: Act) -> Update;
}

struct Click {
    app: RefAny,
    act: Act,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Link,
    Name,
}

struct Typed {
    app: RefAny,
    field: Field,
}

extern "C" fn on_click<S: ShareHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<Click>().map(|c| (c.app.clone(), c.act.clone())) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut host) = app.downcast_mut::<S>() else { return Update::DoNothing };
    host.act(&mut info, &handle, act)
}

extern "C" fn on_typed<S: ShareHost>(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some((mut app, field)) = data.downcast_ref::<Typed>().map(|c| (c.app.clone(), c.field)) {
        if let Some(mut host) = app.downcast_mut::<S>() {
            let words = state.get_text().as_str().to_string();
            match field {
                Field::Link => host.share().typed = words,
                Field::Name => host.share().name = words,
            }
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

extern "C" fn on_close<S: ShareHost>(mut data: RefAny, mut info: CallbackInfo, _state: ModalState) -> Update {
    let app = data.clone();
    let Some(mut host) = data.downcast_mut::<S>() else { return Update::DoNothing };
    host.act(&mut info, &app, Act::Close)
}

fn act_button<S: ShareHost>(words: &str, id: &str, first: bool, app: &RefAny, act: Act) -> Dom {
    let data = RefAny::new(Click { app: app.clone(), act });
    let call = on_click::<S> as ButtonOnClickCallbackType;
    let made = if first { primary(&t(words), id.into(), &data, call) } else { button(&t(words), id.into(), &data, call) };
    block("margin-left: 8px;", made)
}

fn input<S: ShareHost>(app: &RefAny, field: Field, value: &str, name: &str, id: &str) -> Dom {
    TextInput::create()
        .with_text(value)
        .with_accessibility_name(label(name))
        .with_on_text_input(RefAny::new(Typed { app: app.clone(), field }), on_typed::<S> as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(id)
        .with_css("flex-grow: 1; min-width: 0px;")
}

fn heading(key: &str) -> Dom {
    block("padding: 14px 0px 4px 0px; font-weight: bold;", text(t(key)))
}

/// The key of what the window says about a document that is open with others; `None`: nothing to say.
#[must_use]
pub const fn state_key(says: Says) -> Option<&'static str> {
    match says {
        Says::Opening => Some("azshare-state-opening"),
        Says::Offline => Some("azshare-state-offline"),
        Says::Over => Some("azshare-state-over"),
        Says::NotKept => Some("azshare-state-not-kept"),
        Says::NotTaken => Some("azshare-state-not-taken"),
        Says::ReadOnly => Some("azshare-state-read-only"),
        Says::Live => None,
    }
}

/// The name of somebody with what is special about them.
#[must_use]
pub fn person_words(p: &PersonHere) -> String {
    if p.guest { format!("{} ({})", p.name, t("azshare-guest")) } else { p.name.clone() }
}

fn person_row(p: &PersonHere) -> Dom {
    let c = color(p);
    let dot = format!("width: 10px; height: 10px; border-radius: 5px; margin-right: 8px; background: #{:02x}{:02x}{:02x};", c.r, c.g, c.b);
    let right = if p.right >= Right::Edit { "azshare-may-edit" } else { "azshare-may-read" };
    flex_row(
        "align-items: center; padding: 3px 0px;",
        vec![
            Dom::create_div().with_css(dot),
            block("flex-grow: 1;", text(person_words(p))),
            block("opacity: 0.7;", text(t(right))),
        ],
    )
}

/// The sheet, over the window of the program.
#[must_use]
pub fn sheet<S: ShareHost>(share: &Share, live: Option<&LiveDoc>, whose: Whose, app: &RefAny) -> Dom {
    let makes_links = match whose {
        Whose::Own => true,
        Whose::NoDocument | Whose::Guest => false,
    };
    let mut rows = Vec::new();
    if let Some(key) = live.and_then(|l| state_key(l.says())) {
        rows.push(block("padding: 6px 0px;", text(t(key))));
    }
    if makes_links {
        rows.push(heading("azshare-link"));
        let link = |right: Right, words: &str, copy: &str, stop: &str| {
            flex_row(
                "align-items: center; padding: 4px 0px;",
                vec![
                    block("flex-grow: 1;", text(t(words))),
                    act_button::<S>("azshare-copy", copy, true, app, Act::Copy(right)),
                    act_button::<S>("azshare-stop", stop, false, app, Act::Stop(right)),
                ],
            )
        };
        rows.push(link(Right::Edit, "azshare-may-edit", COPY_EDIT, STOP_EDIT));
        rows.push(link(Right::Read, "azshare-may-read", COPY_READ, STOP_READ));
        rows.push(block("padding: 4px 0px; opacity: 0.7;", text(t(share.said.unwrap_or("azshare-while-open")))));
    }
    if let Some(live) = live {
        rows.push(heading("azshare-people"));
        if live.people().is_empty() {
            rows.push(block("padding: 3px 0px; opacity: 0.7;", text(t("azshare-nobody"))));
        }
        rows.extend(live.people().iter().map(person_row));
    }
    rows.push(heading("azshare-your-name"));
    rows.push(input::<S>(app, Field::Name, &share.name, "azshare-your-name", NAME_FIELD));
    rows.push(heading("azshare-join"));
    rows.push(flex_row(
        "align-items: center;",
        vec![
            input::<S>(app, Field::Link, &share.typed, "azshare-join-label", JOIN_FIELD),
            act_button::<S>("azshare-join-button", JOIN, false, app, Act::Join),
        ],
    ));
    if !makes_links {
        if let Some(key) = share.said {
            rows.push(block("padding: 4px 0px;", text(t(key))));
        }
    }
    Modal::create(column("min-width: 280px; padding: 4px 4px 12px 4px;", rows))
        .with_title(label("azshare-title"))
        .with_open(true)
        .with_on_close(app.clone(), on_close::<S> as ModalOnCloseCallbackType)
        .dom()
        .with_id(AzString::from(SHEET))
}

/// The invitation in the field, or the sentence that says it is none.
///
/// # Errors
///
/// The key of that sentence.
pub fn typed_link(share: &Share) -> Result<Invite, &'static str> {
    Invite::read(&share.typed).ok_or("azshare-no-link")
}

/// The sheet's words in English.
pub const EN: &str = include_str!("../resources/en.ftl");
/// The sheet's words in German.
pub const DE: &str = include_str!("../resources/de.ftl");
