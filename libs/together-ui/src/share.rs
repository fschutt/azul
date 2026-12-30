//! The Share sheet of a document, the same in every program: who has it open, the links and what they allow, and the
//! field for a link somebody sent. The sentences on the state of the document ([`state_words`]) stand in the sheet and in the window's status bar.

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, ModalOnCloseCallbackType, RefAny, TextInputOnTextInputCallbackType, Update},
    css::EventFilter,
    dom::Dom,
    str::String as AzString,
    widgets::{Modal, ModalState, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
    window::WindowEventFilter,
};
use azlin_together::{invite::Invite, Maker, Right};
use azul_appkit::{
    copying::{trouble, Copying},
    l10n::{label, short_date, t, t_args, Arg},
    pieces::{block, button, column, flex_row, primary, text},
};

use chrono::NaiveDate;

use crate::{
    doc::{Links, LiveDoc, PersonHere, Says, Source},
    editor::color,
};

/// The last day that is written behind a link (31 December 9999, seconds since 1970). The end of a link comes from another device, and a later one is none.
const LAST_DAY: u64 = 253_402_214_400;

/// The ids of the sheet, for scenarios and for the screen reader.
pub const SHEET: &str = "share-sheet";
pub const COPY_EDIT: &str = "share-copy-edit";
pub const COPY_READ: &str = "share-copy-read";
pub const STOP_EDIT: &str = "share-stop-edit";
pub const STOP_READ: &str = "share-stop-read";
pub const STOP_COMMENT: &str = "share-stop-comment";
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
    /// A link was copied and the clipboard has not answered yet: "Link copied" is said then.
    pub copying: Copying<()>,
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

/// The clipboard has answered the copy of a link: the sheet says that it is copied, or why it is not.
extern "C" fn on_copy_answer<S: ShareHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut host) = data.downcast_mut::<S>() else { return Update::DoNothing };
    let share = host.share();
    let Some(heard) = share.copying.heard(&mut info) else { return Update::DoNothing };
    share.said = Some(trouble(heard.answer).unwrap_or("azshare-copied"));
    Update::RefreshDom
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
        Says::NeedsUpdate => Some("azshare-state-needs-update"),
        Says::ReadOnly => Some("azshare-state-read-only"),
        Says::Live => None,
    }
}

/// Who made a copy, as the words behind "a copy from".
fn maker_words(from: &Maker) -> String {
    match from {
        Maker::Me => t("azshare-from-me"),
        Maker::Member(name) => name.clone(),
        Maker::Guest => t("azshare-from-guest"),
        Maker::Unknown => t("azshare-from-somebody"),
    }
}

/// The sentence on a text that is somebody's copy and was not compared with the saved changes: whose it is, and until when that is so.
fn copy_words(says: Says, source: &Source) -> Option<String> {
    let Source::Copy { from, percent } = source else { return None };
    let name = ("name", Arg::from(maker_words(from)));
    match says {
        // No text is here yet.
        Says::Opening => None,
        // This device reads nothing of it any more.
        Says::Over => Some(t_args("azshare-text-was-copy", &[name])),
        Says::Offline | Says::NotKept | Says::NotTaken | Says::NeedsUpdate | Says::ReadOnly | Says::Live => {
            Some(t_args("azshare-text-is-copy", &[name, ("percent", Arg::from(u32::from(*percent)))]))
        }
    }
}

/// What the window says about a document that is open with others, beside who is there. Empty: nothing.
#[must_use]
pub fn state_words(says: Says, source: &Source) -> Vec<String> {
    state_key(says).map(t).into_iter().chain(copy_words(says, source)).collect()
}

/// The window showed the copy of `from`, and it was another text than the saved changes. `kept_in`: some of it is not in the document, and lies there.
pub(crate) fn differs_words(from: &Maker, kept_in: Option<&std::path::Path>) -> String {
    let differs = t_args("azshare-text-differs", &[("name", Arg::from(maker_words(from)))]);
    let Some(at) = kept_in else { return differs };
    format!("{differs} {}", t_args("azshare-text-left-behind", &[("folder", Arg::from(at.display().to_string()))]))
}

/// The key of what somebody with this right may do.
const fn may_key(right: Right) -> &'static str {
    match right {
        Right::Read => "azshare-may-read",
        Right::Comment => "azshare-may-comment",
        Right::Edit | Right::Manage => "azshare-may-edit",
    }
}

/// The day `seconds` after 1970 where this device is.
fn day_of(seconds: u64) -> Option<NaiveDate> {
    let at = i64::try_from(seconds.min(LAST_DAY)).ok()?;
    Some(chrono::DateTime::from_timestamp(at, 0)?.with_timezone(&chrono::Local).date_naive())
}

/// Until when the links of one right open the document. `None`: until somebody turns them off, or there is none.
fn end_words(links: Links, today: NaiveDate) -> Option<String> {
    match links {
        Links::Missing | Links::UntilTurnedOff => None,
        Links::Until(until) if until > LAST_DAY => None,
        Links::Until(until) => Some(t_args("azshare-until", &[("date", Arg::from(short_date(day_of(until)?, today)))])),
        Links::Ending => Some(t("azshare-ending")),
    }
}

/// The rows of the links. Those that edit and those that read are made here, and always have one. One that comments is made elsewhere (nobody can comment in
/// these programs yet), and has a row as long as there is one: it opens the document like the others.
fn link_rows(links_of: impl Fn(Right) -> Links) -> Vec<(Right, Links)> {
    let all = [Right::Edit, Right::Comment, Right::Read].map(|right| (right, links_of(right)));
    all.into_iter().filter(|row| *row != (Right::Comment, Links::Missing)).collect()
}

fn link_row<S: ShareHost>(right: Right, links: Links, today: NaiveDate, app: &RefAny) -> Dom {
    let copy = |id: &str| act_button::<S>("azshare-copy", id, true, app, Act::Copy(right));
    let stop = |id: &str| act_button::<S>("azshare-stop", id, false, app, Act::Stop(right));
    let mut parts = vec![block("flex-grow: 1;", text(t(may_key(right))))];
    parts.extend(end_words(links, today).map(|end| block("opacity: 0.7;", text(end))));
    parts.extend(match right {
        Right::Read => vec![copy(COPY_READ), stop(STOP_READ)],
        Right::Comment => vec![stop(STOP_COMMENT)],
        Right::Edit | Right::Manage => vec![copy(COPY_EDIT), stop(STOP_EDIT)],
    });
    flex_row("align-items: center; padding: 4px 0px;", parts)
}

/// The name of somebody with what is special about them.
#[must_use]
pub fn person_words(p: &PersonHere) -> String {
    if p.guest { format!("{} ({})", p.name, t("azshare-guest")) } else { p.name.clone() }
}

fn person_row(p: &PersonHere) -> Dom {
    let c = color(p);
    let dot = format!("width: 10px; height: 10px; border-radius: 5px; margin-right: 8px; background: #{:02x}{:02x}{:02x};", c.r, c.g, c.b);
    flex_row(
        "align-items: center; padding: 3px 0px;",
        vec![
            Dom::create_div().with_css(dot),
            block("flex-grow: 1;", text(person_words(p))),
            block("opacity: 0.7;", text(t(may_key(p.right)))),
        ],
    )
}

/// The sheet, over the window of the program. `now` in milliseconds since 1970.
#[must_use]
pub fn sheet<S: ShareHost>(share: &Share, live: Option<&LiveDoc>, whose: Whose, now: u64, app: &RefAny) -> Dom {
    let makes_links = match whose {
        Whose::Own => true,
        Whose::NoDocument | Whose::Guest => false,
    };
    let mut rows = Vec::new();
    if let Some(live) = live {
        rows.extend(state_words(live.says(), &live.source()).into_iter().map(|words| block("padding: 6px 0px;", text(words))));
    }
    if makes_links {
        rows.push(heading("azshare-link"));
        let today = day_of(now / 1_000).unwrap_or_default();
        let links = link_rows(|right| live.map_or(Links::Missing, |live| live.links(right, now)));
        rows.extend(links.into_iter().map(|(right, links)| link_row::<S>(right, links, today, app)));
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
        .with_callback(EventFilter::Window(WindowEventFilter::CopyAnswered), app.clone(), on_copy_answer::<S>)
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

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;
