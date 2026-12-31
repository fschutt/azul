//! A person confirms an order with a passkey (feature `azul`).
//!
//! The dialog of the system shows the domain and nothing else. So the window says first what she confirms, and asks the system only when she
//! presses the button below it. Whoever signs the order knows nothing of windows: it gives a [`PasskeyQuestion`] and gets a [`PasskeyAnswer`].
//!
//! *Example.* Anna makes Bob an admin. The app keeps an [`Ask`] in its state, implements [`PasskeyHost`] and puts the [`piece`] into its page or dialog:
//!
//! ```rust,ignore
//! // the job has signed the order, and it asks for her passkey
//! let what = vec!["Bob Weber becomes an admin".to_string()];
//! s.ask = Some(Ask::new(what, confirming.question().clone(), Some("tomorrow, 14:00".to_string())));
//! // in the layout
//! if let Some(ask) = &s.ask { page.add_child(passkey::piece::<AppState>(ask, &app)); }
//! // impl PasskeyHost for AppState: `confirmed` starts the job that sends the order with her answer
//! // when that job says that the answer is good for nothing any more
//! ask.over(AskAgain::SomebodyElse);
//! ```
//!
//! There are three ways not to have a yes, and each needs other words: she said no, none of her passkeys is on this device, and the system has none at all.
//! Linux is the last of them. An order that can wait may go out without a passkey then, and she has to press a button for that too.
//!
//! [`make`] sets up a new passkey. It shows only the dialog of the system.

use azul::{
    callbacks::{ButtonOnClickCallbackType, ResumeCallbackType},
    passkey::{
        Passkey, PasskeyAssertion, PasskeyCreateOptions, PasskeyGetOptions, PasskeyRegistration, PasskeyStatus,
        PasskeyUserVerification,
    },
    prelude::*,
    str::String as AzString,
    task::RequestId,
    vec::U8Vec,
    widgets::{Button, ButtonType},
};
use azlin_webauthn::{AskAgain, NewPasskeyAnswer, NewPasskeyQuestion, NotConfirmed, PasskeyAnswer, PasskeyQuestion};

use crate::l10n::{label, t, t_args, Arg};

/// The DOM id of the lines that say what is confirmed.
pub const WHAT_ID: &str = "__azpasskey_what";
/// The DOM id of the line that says why there is no yes.
pub const NOTE_ID: &str = "__azpasskey_note";
/// The DOM id of the button that asks the system.
pub const CONFIRM_ID: &str = "__azpasskey_confirm";
/// The DOM id of the button that sends the order without a passkey.
pub const WITHOUT_ID: &str = "__azpasskey_without";
/// The DOM id of the button that shows the order again after somebody else was faster.
pub const AGAIN_ID: &str = "__azpasskey_again";
/// The DOM id of the Cancel button.
pub const CANCEL_ID: &str = "__azpasskey_cancel";

// ---- the system ----

/// A question that the system shows now. The dialog closes when this is dropped, and then nobody hears of an answer.
#[derive(Debug)]
#[must_use = "the dialog of the system closes when this is dropped"]
pub struct Running(RequestId);

impl Drop for Running {
    fn drop(&mut self) {
        // `false`: it had ended already.
        let _was_running = Passkey::cancel(self.0);
    }
}

/// What the app does with an answer. It gets its state as a callback does.
type Then<T> = Box<dyn FnOnce(&mut RefAny, &mut CallbackInfo, Result<T, NotConfirmed>) -> Update>;

struct Waits<T> {
    app: RefAny,
    /// Taken by the answer: there is one.
    then: Option<Then<T>>,
}

fn waits<T: 'static>(app: &RefAny, then: Then<T>) -> RefAny {
    RefAny::new(Waits { app: app.clone(), then: Some(then) })
}

fn resumes<T: 'static>(mut data: RefAny, mut info: CallbackInfo, answer: Result<T, NotConfirmed>) -> Update {
    let waiting = data.downcast_mut::<Waits<T>>().and_then(|mut waits| Some((waits.app.clone(), waits.then.take()?)));
    match waiting {
        Some((mut app, then)) => then(&mut app, &mut info, answer),
        None => Update::DoNothing,
    }
}

/// Asks the system for a passkey. `then` hears the answer once, after this callback has ended, so the state of the app may be borrowed here.
///
/// The finger, the face or the PIN is always asked for. A passkey that only says "somebody has touched me" is no word of hers.
pub fn confirm(
    question: &PasskeyQuestion,
    app: &RefAny,
    then: impl FnOnce(&mut RefAny, &mut CallbackInfo, Result<PasskeyAnswer, NotConfirmed>) -> Update + 'static,
) -> Running {
    let mut options =
        PasskeyGetOptions::create(AzString::from(question.party.as_str()), U8Vec::from(question.challenge.clone()));
    options.allow_credentials = U8Vec::from(byte_list(&question.may_answer));
    options.user_verification = PasskeyUserVerification::Required;
    Running(Passkey::get(options, waits(app, Box::new(then)), on_answer as ResumeCallbackType))
}

/// Asks the system to make a new passkey. `then` hears the answer as for [`confirm`].
pub fn make(
    question: &NewPasskeyQuestion,
    app: &RefAny,
    then: impl FnOnce(&mut RefAny, &mut CallbackInfo, Result<NewPasskeyAnswer, NotConfirmed>) -> Update + 'static,
) -> Running {
    let mut options = PasskeyCreateOptions::create(
        AzString::from(question.party.as_str()),
        U8Vec::from(question.number.clone()),
        AzString::from(question.called.as_str()),
        U8Vec::from(question.challenge.clone()),
    );
    options.exclude_credentials = U8Vec::from(byte_list(&question.has));
    options.user_verification = PasskeyUserVerification::Required;
    Running(Passkey::create(options, waits(app, Box::new(then)), on_made as ResumeCallbackType))
}

/// The ids as azul takes them: before each of them stand two bytes with its length, the high one first.
fn byte_list(ids: &[Vec<u8>]) -> Vec<u8> {
    let mut list = Vec::new();
    for id in ids {
        // The longest id that WebAuthn knows has 1023 bytes. No passkey has a longer one, so none is missing here.
        if let Ok(len) = u16::try_from(id.len()) {
            list.extend_from_slice(&len.to_be_bytes());
            list.extend_from_slice(id);
        }
    }
    list
}

extern "C" fn on_answer(data: RefAny, info: CallbackInfo, result: RefAny) -> Update {
    let Some(said) = PasskeyAssertion::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    match asked(said.status, said.message.as_str()) {
        Some(Ok(())) => resumes(
            data,
            info,
            Ok(PasskeyAnswer {
                passkey: said.credential_id.as_slice().to_vec(),
                client_data: said.client_data_json.as_slice().to_vec(),
                auth_data: said.authenticator_data.as_slice().to_vec(),
                signature: said.signature.as_slice().to_vec(),
            }),
        ),
        Some(Err(why)) => resumes::<PasskeyAnswer>(data, info, Err(why)),
        None => Update::DoNothing,
    }
}

extern "C" fn on_made(data: RefAny, info: CallbackInfo, result: RefAny) -> Update {
    let Some(said) = PasskeyRegistration::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    match asked_for_a_new_one(said.status, said.message.as_str()) {
        Some(Ok(())) => resumes(
            data,
            info,
            Ok(NewPasskeyAnswer {
                passkey: said.credential_id.as_slice().to_vec(),
                key: said.public_key_spki.as_slice().to_vec(),
                algorithm: said.public_key_alg,
                client_data: said.client_data_json.as_slice().to_vec(),
                auth_data: said.authenticator_data.as_slice().to_vec(),
            }),
        ),
        Some(Err(why)) => resumes::<NewPasskeyAnswer>(data, info, Err(why)),
        None => Update::DoNothing,
    }
}

/// What the end of a question means. `None`: the app has closed the dialog by itself, and nobody waits for an answer.
fn asked(status: PasskeyStatus, message: &str) -> Option<Result<(), NotConfirmed>> {
    Some(match status {
        PasskeyStatus::Ok => Ok(()),
        PasskeyStatus::Abort => return None,
        PasskeyStatus::NotAllowed => Err(NotConfirmed::SaidNo),
        PasskeyStatus::TimedOut => Err(NotConfirmed::TimedOut),
        PasskeyStatus::NoPasskey => Err(NotConfirmed::NoneHere),
        PasskeyStatus::InvalidState => Err(NotConfirmed::HasOne),
        // The last one: nobody has set up a finger, a face or a PIN on this device.
        PasskeyStatus::NotAvailable | PasskeyStatus::NotSupported | PasskeyStatus::Constraint => Err(NotConfirmed::CannotAsk),
        PasskeyStatus::Security => Err(NotConfirmed::NotLetThrough),
        PasskeyStatus::Type | PasskeyStatus::Unknown => Err(NotConfirmed::Failed(message.to_string())),
    })
}

/// The same for a new passkey. There "no passkey" means that nothing is there which could make one.
fn asked_for_a_new_one(status: PasskeyStatus, message: &str) -> Option<Result<(), NotConfirmed>> {
    match status {
        PasskeyStatus::NoPasskey => Some(Err(NotConfirmed::CannotAsk)),
        PasskeyStatus::Ok
        | PasskeyStatus::NotAllowed
        | PasskeyStatus::Abort
        | PasskeyStatus::InvalidState
        | PasskeyStatus::NotSupported
        | PasskeyStatus::Security
        | PasskeyStatus::Constraint
        | PasskeyStatus::Type
        | PasskeyStatus::Unknown
        | PasskeyStatus::NotAvailable
        | PasskeyStatus::TimedOut => asked(status, message),
    }
}

// ---- the words ----

/// Why nobody has confirmed, in the language of the window. The text of the system stays out of it, because it is in English and for us.
#[must_use]
pub fn not_confirmed(why: &NotConfirmed) -> String {
    t(match why {
        NotConfirmed::SaidNo => "kit-passkey-said-no",
        NotConfirmed::TimedOut => "kit-passkey-timed-out",
        NotConfirmed::NoneHere => "kit-passkey-none-here",
        NotConfirmed::HasOne => "kit-passkey-has-one",
        NotConfirmed::CannotAsk => "kit-passkey-cannot-ask",
        NotConfirmed::NotLetThrough => "kit-passkey-not-let-through",
        NotConfirmed::Failed(_) => "kit-passkey-failed",
    })
}

/// Why she is asked once more, in the language of the window.
#[must_use]
pub fn ask_again(why: AskAgain) -> String {
    t(match why {
        AskAgain::SomebodyElse => "kit-passkey-changed",
        AskAgain::TooOld => "kit-passkey-too-old",
        AskAgain::CameBack => "kit-passkey-came-back",
        AskAgain::TooLate => "kit-passkey-too-late",
    })
}

/// Whether the same question can end better on this device.
const fn may_try_again(why: &NotConfirmed) -> bool {
    match why {
        NotConfirmed::SaidNo | NotConfirmed::TimedOut | NotConfirmed::NoneHere | NotConfirmed::Failed(_) => true,
        NotConfirmed::HasOne | NotConfirmed::CannotAsk | NotConfirmed::NotLetThrough => false,
    }
}

// ---- the question in a window ----

/// An order that waits for the word of a person.
#[derive(Debug)]
pub struct Ask {
    what: Vec<String>,
    question: PasskeyQuestion,
    waits_until: Option<String>,
    stands: Stands,
}

#[derive(Debug)]
enum Stands {
    /// She reads what she confirms.
    Open,
    /// The dialog of the system is there.
    WithTheSystem(#[allow(dead_code, reason = "the dialog closes when it is dropped")] Running),
    /// She has said yes, or she wants it without a passkey, and the app sends it.
    Sent,
    /// Nobody has confirmed.
    Not(NotConfirmed),
    /// The passkey that answered is not in her account.
    AnotherPasskey,
    /// Her answer is good for nothing any more. The app makes the order again before she sees it.
    Over(AskAgain),
}

impl Ask {
    /// `what` says what she confirms, in the words of the app. The first line is the title: "Bob Weber becomes an admin". An order that changes more than
    /// one thing has a line for each below it: "New rules", "Links end after 30 days at the latest". `waits_until` is the time from which on the order
    /// counts without a passkey, as the app writes a time. `None`: the servers do not take it without one.
    #[must_use]
    pub const fn new(what: Vec<String>, question: PasskeyQuestion, waits_until: Option<String>) -> Self {
        Self { what, question, waits_until, stands: Stands::Open }
    }

    /// The passkey that answered does not stand in her account. The order still stands, and she can take another one.
    pub fn another_passkey(&mut self) {
        self.stands = Stands::AnotherPasskey;
    }

    /// Her answer came too late, and nothing was changed.
    pub fn over(&mut self, why: AskAgain) {
        self.stands = Stands::Over(why);
    }

    /// The order could not be sent. The app says why, and she can press the button again.
    pub fn not_sent(&mut self) {
        self.stands = Stands::Open;
    }

    /// The line below the order, when there is something to say.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        match &self.stands {
            Stands::Open | Stands::Sent => None,
            Stands::WithTheSystem(_) => Some(t("kit-passkey-waits")),
            Stands::Not(why) => Some(not_confirmed(why)),
            Stands::AnotherPasskey => Some(t("kit-passkey-another")),
            Stands::Over(why) => Some(ask_again(*why)),
        }
    }

    /// Whether the app is at work, or the system is.
    const fn is_busy(&self) -> bool {
        match self.stands {
            Stands::WithTheSystem(_) | Stands::Sent => true,
            Stands::Open | Stands::Not(_) | Stands::AnotherPasskey | Stands::Over(_) => false,
        }
    }

    /// The word on the button that asks the system. `None`: it would not help, or the order is made again first.
    const fn confirm_key(&self) -> Option<&'static str> {
        match &self.stands {
            Stands::Open | Stands::WithTheSystem(_) | Stands::Sent => Some("kit-passkey-confirm"),
            Stands::Not(why) if may_try_again(why) => Some("kit-passkey-try-again"),
            Stands::AnotherPasskey => Some("kit-passkey-try-again"),
            Stands::Not(_) | Stands::Over(_) => None,
        }
    }

    /// From when on it counts without a passkey, when she can still choose that.
    fn without(&self) -> Option<&str> {
        match self.stands {
            Stands::Over(_) => None,
            Stands::Open | Stands::WithTheSystem(_) | Stands::Sent | Stands::Not(_) | Stands::AnotherPasskey => {
                self.waits_until.as_deref()
            }
        }
    }

    /// Takes the answer of the system. The challenge says to which question it belongs: another order can stand here by now.
    fn hears(&mut self, challenge: &[u8], answer: Result<PasskeyAnswer, NotConfirmed>) -> Heard {
        if self.question.challenge != challenge || !matches!(self.stands, Stands::WithTheSystem(_)) {
            return Heard::ForAnother;
        }
        match answer {
            Ok(answer) => {
                self.stands = Stands::Sent;
                Heard::Yes(answer)
            }
            Err(why) => {
                if let NotConfirmed::Failed(says) = &why {
                    eprintln!("[azul-appkit] the system could not ask for a passkey: {says}");
                }
                self.stands = Stands::Not(why);
                Heard::No
            }
        }
    }
}

/// What an answer of the system changes.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Yes(PasskeyAnswer),
    No,
    /// It is for an order that does not stand here any more.
    ForAnother,
}

/// What an app does for the [`piece`].
pub trait PasskeyHost: 'static {
    /// The order that waits for her word, if there is one.
    fn passkey_ask(&mut self) -> Option<&mut Ask>;

    /// She has said yes. The app sends the order with this answer. Afterwards it takes the [`Ask`] away, or says what went wrong
    /// ([`Ask::another_passkey`], [`Ask::over`], [`Ask::not_sent`]).
    fn confirmed(&mut self, info: &mut CallbackInfo, app: &RefAny, answer: PasskeyAnswer) -> Update;

    /// She wants the order without a passkey, and it waits.
    fn without_passkey(&mut self, info: &mut CallbackInfo, app: &RefAny) -> Update;

    /// Her answer was good for nothing any more, and she wants to see the order again. The app signs it anew and puts another [`Ask`] here.
    fn show_again(&mut self, info: &mut CallbackInfo, app: &RefAny) -> Update;

    /// She does not want it. The app takes the [`Ask`] away.
    fn cancelled(&mut self, info: &mut CallbackInfo, app: &RefAny) -> Update;
}

/// What she confirms, and the buttons for it. It goes into a page or a dialog of the app.
#[must_use]
pub fn piece<S: PasskeyHost>(ask: &Ask, app: &RefAny) -> Dom {
    let line = |text: &str, css: &str| Dom::create_div().with_css(css).with_child(Dom::create_span_with_text(AzString::from(text)));
    let mut what = Dom::create_div().with_css("display: flex; flex-direction: column;");
    for (at, says) in ask.what.iter().enumerate() {
        what.add_child(line(says, if at == 0 { "font-weight: bold;" } else { "margin-top: 4px;" }));
    }
    let mut piece = Dom::create_div()
        .with_css("display: flex; flex-direction: column; max-width: 480px;")
        .with_child(what.with_id(AzString::from(WHAT_ID)));
    if let Some(when) = ask.without() {
        let says = t_args("kit-passkey-without-when", &[("when", Arg::from(when))]);
        piece.add_child(line(&says, "margin-top: 6px;"));
    }
    if let Some(note) = ask.note() {
        piece.add_child(line(&note, "margin-top: 6px;").with_id(AzString::from(NOTE_ID)));
    }
    let button = |key: &str, kind: ButtonType, id: &str, does: ButtonOnClickCallbackType| {
        Button::with_type(label(key), kind).with_on_click(app.clone(), does).dom().with_css("margin-left: 6px; margin-top: 4px;").with_id(AzString::from(id))
    };
    let mut buttons = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-wrap: wrap; justify-content: flex-end; margin-top: 12px;")
        .with_child(button("kit-button-cancel", ButtonType::Secondary, CANCEL_ID, on_cancel::<S>));
    // While the system or the app is at work there is only Cancel.
    if !ask.is_busy() {
        if ask.without().is_some() {
            buttons.add_child(button("kit-passkey-without", ButtonType::Secondary, WITHOUT_ID, on_without::<S>));
        }
        if let Some(key) = ask.confirm_key() {
            buttons.add_child(button(key, ButtonType::Primary, CONFIRM_ID, on_confirm::<S>));
        }
        if let Stands::Over(_) = ask.stands {
            buttons.add_child(button("kit-passkey-show-again", ButtonType::Primary, AGAIN_ID, on_again::<S>));
        }
    }
    piece.add_child(buttons);
    piece
}

/// Runs `does` on the state of the app.
fn with_host<S: PasskeyHost>(data: &mut RefAny, does: impl FnOnce(&RefAny, &mut S) -> Update) -> Update {
    let app = data.clone();
    match data.downcast_mut::<S>() {
        Some(mut s) => does(&app, &mut s),
        None => Update::DoNothing,
    }
}

extern "C" fn on_confirm<S: PasskeyHost>(mut data: RefAny, _info: CallbackInfo) -> Update {
    with_host::<S>(&mut data, |app, s| {
        let Some(ask) = s.passkey_ask() else {
            return Update::DoNothing;
        };
        // Two presses in a row open one dialog.
        if ask.is_busy() || ask.confirm_key().is_none() {
            return Update::DoNothing;
        }
        let challenge = ask.question.challenge.clone();
        let asks = confirm(&ask.question, app, move |app, info, answer| answered::<S>(app, info, &challenge, answer));
        ask.stands = Stands::WithTheSystem(asks);
        Update::RefreshDom
    })
}

fn answered<S: PasskeyHost>(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    challenge: &[u8],
    answer: Result<PasskeyAnswer, NotConfirmed>,
) -> Update {
    with_host::<S>(data, |app, s| {
        let heard = s.passkey_ask().map(|ask| ask.hears(challenge, answer));
        match heard {
            Some(Heard::Yes(answer)) => s.confirmed(info, app, answer),
            Some(Heard::No) => Update::RefreshDom,
            Some(Heard::ForAnother) | None => Update::DoNothing,
        }
    })
}

extern "C" fn on_without<S: PasskeyHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_host::<S>(&mut data, |app, s| {
        let Some(ask) = s.passkey_ask() else {
            return Update::DoNothing;
        };
        if ask.is_busy() || ask.without().is_none() {
            return Update::DoNothing;
        }
        ask.stands = Stands::Sent;
        s.without_passkey(&mut info, app)
    })
}

extern "C" fn on_again<S: PasskeyHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_host::<S>(&mut data, |app, s| match s.passkey_ask() {
        Some(ask) if matches!(ask.stands, Stands::Over(_)) => {
            ask.stands = Stands::Sent;
            s.show_again(&mut info, app)
        }
        Some(_) | None => Update::DoNothing,
    })
}

extern "C" fn on_cancel<S: PasskeyHost>(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_host::<S>(&mut data, |app, s| match s.passkey_ask() {
        Some(_) => s.cancelled(&mut info, app),
        None => Update::DoNothing,
    })
}

#[cfg(test)]
#[path = "passkey_test.rs"]
mod passkey_test;
