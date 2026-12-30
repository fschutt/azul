//! The page of an app on which a person connects a storage that is not built in: what it shows ([`Picker`]) and what its buttons
//! start ([`Contact`]). Each app draws it in its own way, and the steps are the same everywhere.
//!
//! ```text
//! Choose ---Connect--> Meeting ---an answer--> Asking ---Yes--> Keeping ---> Connected
//!    ^                    |                       |                |
//!    +----Back, or it failed with a reason--------+----------------+
//! ```
//!
//! **Nothing starts by itself.** A text that the system hands to the app, because somebody has clicked on it in a mail, only fills the
//! field ([`Event::Opened`]). The person sees the address and presses the button. After that she sees who runs the storage and presses
//! once more. Before the second press nothing is kept and nobody can sign in there.

use std::{fmt, sync::Arc};

use azlin_cluster_map::address::{
    AccountNumber, App, AzlinText, InvitedAddress, NotRead, PersonAddress, StorageAddress,
};

use super::{
    contact::{begin, Begun, Met, Stranger},
    way::Way,
};
use crate::{
    client::{Client, NoStart},
    fault::NotDone,
    settings::ClientSettings,
};

/// Where the page is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The field for the text, and the button.
    Choose,
    /// The servers are asked who runs the storage.
    Meeting(StorageAddress),
    /// The question: the name of the operator, the short form of his root key, and two buttons.
    Asking(StorageAddress, Met),
    /// The person has said yes, and the list is written down.
    Keeping(StorageAddress, Met),
    /// The app has the storage. [`Contact::client`] gives the client.
    Connected(StorageAddress),
}

/// Why the page is back at its field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The text is none of ours, or not whole.
    Text(NotRead),
    /// The text is for a meeting, for example. That is no storage.
    OtherApp(App),
    /// The folder on this device cannot be used.
    NoStart(NoStart),
    /// The storage did not answer, or what answered is not this storage.
    NotDone(NotDone),
    /// The storage calls itself by a name that belongs to somebody else ([`Contact::new`]).
    PosesAs(String),
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Text(why) => why.fmt(out),
            Fault::OtherApp(app) => {
                write!(out, "the text is for {}, not for a storage", app.word())
            }
            Fault::NoStart(why) => why.fmt(out),
            Fault::NotDone(why) => why.fmt(out),
            Fault::PosesAs(name) => {
                write!(
                    out,
                    "the storage calls itself {name}, and it is another one"
                )
            }
        }
    }
}

impl std::error::Error for Fault {}

/// What the person does.
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    /// The text in the field.
    Typed(String),
    /// The system has opened a text with this app.
    Opened(String),
    /// The button beside the field.
    Connect,
    /// Yes, this is the storage that I mean.
    Yes,
    /// Back to the field.
    Back,
}

/// Of a text only its length: it can be an invitation, and then whoever reads it in a log has the account.
impl fmt::Debug for Event {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Typed(text) => write!(out, "Typed({} bytes)", text.len()),
            Event::Opened(text) => write!(out, "Opened({} bytes)", text.len()),
            Event::Connect => out.write_str("Connect"),
            Event::Yes => out.write_str("Yes"),
            Event::Back => out.write_str("Back"),
        }
    }
}

/// One press of "Connect". The number tells two questions to the same storage apart: the person went back and pressed again, and the
/// answer to the first one is still on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Question {
    number: u64,
    address: StorageAddress,
}

impl Question {
    #[must_use]
    pub const fn address(&self) -> StorageAddress {
        self.address
    }
}

/// What a button starts. The program gives it to [`Contact::run`] on a task of its own, and the answer to [`Picker::done`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Work {
    Meet(Question),
    Keep(Question, Met),
    /// The person went back: nobody is asked any more.
    Leave,
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Met(Question, Met),
    /// The storage is on this device now, or was before.
    Connected(Question),
    Failed(Question, Fault),
    /// Of [`Work::Leave`].
    Left,
}

/// The state of the page.
pub struct Picker {
    typed: String,
    step: Step,
    fault: Option<Fault>,
    /// What else the text said that the person has connected with.
    names: Names,
    /// How often somebody has pressed "Connect".
    asked: u64,
}

/// Of the text in the field only its length, as for [`Event`].
impl fmt::Debug for Picker {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "Picker({:?}, {} bytes typed)",
            self.step,
            self.typed.len()
        )
    }
}

impl Default for Picker {
    fn default() -> Picker {
        Picker::new()
    }
}

impl Picker {
    #[must_use]
    pub const fn new() -> Picker {
        Picker {
            typed: String::new(),
            step: Step::Choose,
            fault: None,
            names: Names::Storage,
            asked: 0,
        }
    }

    #[must_use]
    pub fn typed(&self) -> &str {
        &self.typed
    }

    #[must_use]
    pub const fn step(&self) -> &Step {
        &self.step
    }

    #[must_use]
    pub const fn fault(&self) -> Option<&Fault> {
        self.fault.as_ref()
    }

    /// The account in the text that the person has connected with. After [`Step::Connected`] the app asks there to be let in, as one more
    /// computer of somebody who has this account.
    #[must_use]
    pub const fn account(&self) -> Option<AccountNumber> {
        match self.names {
            Names::Account(account) => Some(account),
            Names::Storage | Names::Invited(_) | Names::Person(_) => None,
        }
    }

    /// The account of somebody else, and her invitation into it. After [`Step::Connected`] the app asks whether she wants to come in there
    /// ([`Invitation`](crate::enroll::Invitation)), and it opens no account for her.
    #[must_use]
    pub const fn person(&self) -> Option<&PersonAddress> {
        match &self.names {
            Names::Person(person) => Some(person),
            Names::Storage | Names::Account(_) | Names::Invited(_) => None,
        }
    }

    /// The text, when it was an invitation. Example: her brother runs the storage and has sent her a line with `&invite=` and `&kind=`. The
    /// app opens her account with the rules of that kind and shows the secret ([`crate::account`]), and she gets the plan that he has signed
    /// for her. Without the secret she would only get what the storage gives to everybody.
    ///
    /// An invitation into the account of somebody else is none of these. That one is in [`Picker::person`].
    #[must_use]
    pub const fn invitation(&self) -> Option<&InvitedAddress> {
        match &self.names {
            Names::Invited(invited) => Some(invited),
            Names::Storage | Names::Account(_) | Names::Person(_) => None,
        }
    }

    /// Whether the page waits for an answer, so that only "Back" does something.
    #[must_use]
    pub const fn waits(&self) -> bool {
        match self.step {
            Step::Meeting(_) | Step::Keeping(..) => true,
            Step::Choose | Step::Asking(..) | Step::Connected(_) => false,
        }
    }

    /// Takes what the person did, and says what to start. A press that does not belong to this step does nothing: the second one of
    /// a double click, for example.
    pub fn on(&mut self, event: Event) -> Option<Work> {
        match event {
            Event::Typed(text) => {
                if self.step == Step::Choose {
                    self.typed = text;
                    self.fault = None;
                }
                None
            }
            Event::Opened(text) => {
                // Another question stands open, or the person is connected. A click in a mail does not take that away.
                if self.step == Step::Choose {
                    self.fault = storage_in(&text).err();
                    self.typed = text;
                }
                None
            }
            Event::Connect => {
                if self.step != Step::Choose {
                    return None;
                }
                match storage_in(&self.typed) {
                    Ok((storage, names)) => {
                        self.fault = None;
                        self.names = names;
                        self.step = Step::Meeting(storage);
                        self.asked += 1;
                        Some(Work::Meet(self.question(storage)))
                    }
                    Err(why) => {
                        self.fault = Some(why);
                        None
                    }
                }
            }
            Event::Yes => match std::mem::replace(&mut self.step, Step::Choose) {
                Step::Asking(address, met) => {
                    self.step = Step::Keeping(address, met.clone());
                    Some(Work::Keep(self.question(address), met))
                }
                other @ (Step::Choose
                | Step::Meeting(_)
                | Step::Keeping(..)
                | Step::Connected(_)) => {
                    self.step = other;
                    None
                }
            },
            Event::Back => match self.step {
                Step::Meeting(_) | Step::Asking(..) => {
                    self.step = Step::Choose;
                    Some(Work::Leave)
                }
                // What was said yes to is being written: that takes a moment, and then the storage is there.
                Step::Choose | Step::Keeping(..) | Step::Connected(_) => None,
            },
        }
    }

    const fn question(&self, address: StorageAddress) -> Question {
        Question {
            number: self.asked,
            address,
        }
    }

    /// Takes what came of the work. An answer that nobody waits for any more changes nothing: the person went back, or asks another
    /// storage by now.
    pub fn done(&mut self, done: Done) {
        let asked = match self.step {
            Step::Meeting(address) | Step::Keeping(address, _) => self.question(address),
            Step::Choose | Step::Asking(..) | Step::Connected(_) => return,
        };
        match done {
            Done::Met(question, met) if question == asked => {
                self.step = Step::Asking(question.address, met);
            }
            Done::Connected(question) if question == asked => {
                self.typed.clear();
                self.step = Step::Connected(question.address);
            }
            Done::Failed(question, why) if question == asked => {
                self.fault = Some(why);
                self.step = Step::Choose;
            }
            Done::Met(..) | Done::Connected(_) | Done::Failed(..) | Done::Left => {}
        }
    }
}

/// What a text names beside the storage.
#[derive(Clone, Debug)]
enum Names {
    /// Nothing else.
    Storage,
    Account(AccountNumber),
    /// The secret that opens an account of her own, and what kind of account it is.
    Invited(InvitedAddress),
    /// An account that is there, and the invitation into it.
    Person(PersonAddress),
}

fn storage_in(text: &str) -> Result<(StorageAddress, Names), Fault> {
    match AzlinText::read(text).map_err(Fault::Text)? {
        AzlinText::Storage(address) => Ok((address, Names::Storage)),
        AzlinText::Account(address) => Ok((address.storage, Names::Account(address.account))),
        AzlinText::Person(person) => Ok((person.account.storage, Names::Person(person))),
        AzlinText::Invited(invited) => Ok((invited.storage, Names::Invited(invited))),
        AzlinText::App(other) => Err(Fault::OtherApp(other.app())),
    }
}

/// How the settings for a new storage are made. The program gives each storage a folder of its own, by the root key for example.
pub type SettingsOf = Box<dyn Fn(&StorageAddress, Way) -> ClientSettings + Send + Sync>;

/// Whether a storage may use a name. The app knows which names belong to somebody: its own, and those of the storages that the person
/// has already. The root key says which storage it is.
pub type MayUse = Box<dyn Fn(&Met) -> bool + Send + Sync>;

/// Does the work of the page. The program keeps one as long as the page is open.
pub struct Contact {
    settings: SettingsOf,
    may_use: MayUse,
    stranger: Option<(Question, Stranger)>,
    client: Option<Arc<Client>>,
}

impl Contact {
    #[must_use]
    pub fn new(settings: SettingsOf, may_use: MayUse) -> Contact {
        Contact {
            settings,
            may_use,
            stranger: None,
            client: None,
        }
    }

    /// The client of the storage, after [`Done::Connected`].
    #[must_use]
    pub fn client(&self) -> Option<Arc<Client>> {
        self.client.clone()
    }

    /// Does one step. When the person goes back, the program drops the future of a [`Work::Meet`] that still runs and then runs
    /// [`Work::Leave`].
    pub async fn run(&mut self, work: Work) -> Done {
        let (question, done) = match work {
            Work::Meet(question) => (question, self.meet(question).await),
            Work::Keep(question, met) => (question, self.keep(question, met).await),
            Work::Leave => {
                self.leave().await;
                return Done::Left;
            }
        };
        done.unwrap_or_else(|why| Done::Failed(question, why))
    }

    async fn leave(&mut self) {
        if let Some((_, stranger)) = self.stranger.take() {
            stranger.stop().await;
        }
    }

    async fn meet(&mut self, question: Question) -> Result<Done, Fault> {
        // Of a question before this one. Its folder can be the same.
        self.leave().await;
        let address = question.address;
        let settings = (self.settings)(&address, Way::by_text(&address));
        let stranger = match begin(settings).await.map_err(Fault::NoStart)? {
            Begun::Known(client) => {
                self.client = Some(Arc::new(client));
                return Ok(Done::Connected(question));
            }
            Begun::Stranger(stranger) => stranger,
        };
        let (_, stranger) = self.stranger.insert((question, stranger));
        let met = match stranger.meet().await {
            Ok(met) => met,
            Err(why) => {
                self.leave().await;
                return Err(Fault::NotDone(why));
            }
        };
        if !(self.may_use)(&met) {
            self.leave().await;
            return Err(Fault::PosesAs(met.operator().to_string()));
        }
        Ok(Done::Met(question, met))
    }

    async fn keep(&mut self, question: Question, met: Met) -> Result<Done, Fault> {
        // Nobody was asked, or the person went back before.
        let (_, stranger) = self
            .stranger
            .take_if(|(asked, _)| *asked == question)
            .ok_or(Fault::NotDone(NotDone::Stopped))?;
        match stranger.accept(met).await {
            Ok(client) => {
                self.client = Some(Arc::new(client));
                Ok(Done::Connected(question))
            }
            Err(not) => {
                not.stranger.stop().await;
                Err(Fault::NotDone(not.why))
            }
        }
    }
}

#[cfg(test)]
#[path = "pick_test.rs"]
mod tests;
