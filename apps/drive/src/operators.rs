//! Add drive > Storage operators: the operators of this computer beside Azlin, a new one from a link, a QR code's text
//! or a file, and the test cluster of this computer in one press.
//!
//! The page's state and what its buttons do ([`OperatorsPage::on`]), the work a worker thread does for it
//! ([`OperatorWork::run`]), and where a drive's requests go ([`way_of`]). The rules - what a card is, which one is
//! refused, whose a drive token is - are azlin-cloud-kit's (`operators`); nothing here decides them again. A card is shown
//! with its name, its address and its fingerprint before it is added, and nothing is added without the press.

use std::{io::Read as _, path::PathBuf};

use azcloud_kit::{
    operators::{
        fetch_card, link_trust, test_cluster, Adding, Listed, Operator, OperatorLink, OperatorProblem, OperatorStore,
        LINK_PREFIX, MAX_CARD_BYTES,
    },
    CloudError,
};
use azul_appkit::l10n::{Phrase, Text};
use azul_storage::{config::DriveEntry, operator::OperatorTrust, Transport};

/// One operator of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub id: String,
    pub name: String,
    /// The address, or empty when its card is missing.
    pub address: String,
    pub fingerprint: String,
    pub test: bool,
}

impl Row {
    fn of(listed: &Listed) -> Row {
        Row {
            id: listed.pin.id.clone(),
            name: listed.pin.name.clone(),
            address: listed.card.as_ref().map(|card| card.token_server().to_string()).unwrap_or_default(),
            fingerprint: azcloud_kit::operators::fingerprint(&listed.pin.id),
            test: listed.pin.test,
        }
    }
}

/// What the page shows.
#[derive(Debug, Default)]
pub(crate) struct OperatorsPage {
    pub rows: Vec<Row>,
    /// The link typed or pasted.
    pub typed: String,
    /// A card that waits for the person's word.
    pub offered: Option<(Operator, Adding)>,
    /// The operator whose removal waits for the person's word, with the names of its drives here.
    pub leaving: Option<(Row, Vec<String>)>,
    pub error: Text,
    pub busy: bool,
}

/// What the person does on the page.
#[derive(Debug, Clone)]
pub(crate) enum OperatorEvent {
    /// The page opens.
    Open,
    Typed(String),
    /// Look up the link.
    Look,
    /// A card's file was chosen, or dropped on the page.
    File(PathBuf),
    /// "Use the test cluster": the address offered.
    UseTest(String),
    /// Add the card that is shown.
    Add,
    /// Remove this operator; the names of its drives on this computer.
    Remove(String, Vec<String>),
    /// Yes to the removal.
    RemoveNow,
    /// Not now: back to the list.
    Back,
}

/// What a worker thread does for the page. The keyring and the network are asked here and never on the UI thread.
#[derive(Debug)]
pub(crate) enum OperatorWork {
    List,
    Fetch(OperatorLink),
    ReadFile(PathBuf),
    Test(String),
    Add(Box<Operator>),
    Remove(String),
}

/// What came of it.
#[derive(Debug)]
pub(crate) enum OperatorDone {
    Listed(Vec<Row>),
    /// A card to show, and what adding it would do.
    Offered(Box<Operator>, Adding),
    Failed(Text),
}

fn failed(why: &CloudError) -> OperatorDone {
    OperatorDone::Failed(Text::from(Phrase::new("azdrive-operators-failed").arg("why", why.to_string())))
}

impl OperatorsPage {
    /// Takes `event`; the work it starts, if any. While work is under way only typing counts.
    pub(crate) fn on(&mut self, event: OperatorEvent) -> Option<OperatorWork> {
        if let OperatorEvent::Typed(text) = event {
            self.typed = text;
            return None;
        }
        if self.busy {
            return None;
        }
        self.error = Text::default();
        let work = match event {
            OperatorEvent::Typed(_) => None,
            OperatorEvent::Open => Some(OperatorWork::List),
            OperatorEvent::Look => match OperatorLink::read(&self.typed) {
                Ok(link) => Some(OperatorWork::Fetch(link)),
                Err(_) => {
                    self.error = Text::from(Phrase::new("azdrive-operators-no-link").arg("start", LINK_PREFIX));
                    None
                }
            },
            OperatorEvent::File(path) => Some(OperatorWork::ReadFile(path)),
            OperatorEvent::UseTest(address) => Some(OperatorWork::Test(address)),
            OperatorEvent::Add => self.offered.take().map(|(operator, _)| OperatorWork::Add(Box::new(operator))),
            OperatorEvent::Remove(id, drives) => {
                self.leaving = self.rows.iter().find(|row| row.id == id).cloned().map(|row| (row, drives));
                None
            }
            OperatorEvent::RemoveNow => self.leaving.take().map(|(row, _)| OperatorWork::Remove(row.id)),
            OperatorEvent::Back => {
                self.offered = None;
                self.leaving = None;
                None
            }
        };
        self.busy = work.is_some();
        work
    }

    /// Takes what came of the work.
    pub(crate) fn done(&mut self, done: OperatorDone) {
        self.busy = false;
        match done {
            OperatorDone::Listed(rows) => {
                self.rows = rows;
                self.typed.clear();
            }
            OperatorDone::Offered(operator, adding) => self.offered = Some((*operator, adding)),
            OperatorDone::Failed(why) => self.error = why,
        }
    }
}

/// Makes a transport for an operator's hosts (`AzulTransport::operator` in the app, a fake in the tests).
pub(crate) type TransportOf<'a> = &'a dyn Fn(&OperatorTrust) -> Box<dyn Transport>;

impl OperatorWork {
    /// Does the work against `store`. Blocking: the keyring may ask, the network may wait.
    pub(crate) fn run(self, store: &OperatorStore, transport_of: TransportOf<'_>) -> OperatorDone {
        self.try_run(store, transport_of).unwrap_or_else(|why| failed(&why))
    }

    fn try_run(self, store: &OperatorStore, transport_of: TransportOf<'_>) -> Result<OperatorDone, CloudError> {
        let offer = |operator: Operator| -> Result<OperatorDone, CloudError> {
            let adding = store.judge(&operator)?;
            Ok(OperatorDone::Offered(Box::new(operator), adding))
        };
        let fetch = |link: &OperatorLink| fetch_card(link, transport_of(&link_trust(link)?).as_ref());
        match self {
            OperatorWork::List => {}
            OperatorWork::Fetch(link) => return offer(fetch(&link)?),
            OperatorWork::ReadFile(path) => {
                let named = |e: std::io::Error| CloudError::Io(format!("{}: {e}", path.display()));
                let mut text = String::new();
                std::fs::File::open(&path)
                    .and_then(|file| file.take(MAX_CARD_BYTES as u64 + 1).read_to_string(&mut text))
                    .map_err(named)?;
                // A file may hold the link: what a QR code reader writes down.
                let refused = |e: azcloud_kit::operators::CardError| CloudError::failed(e.to_string());
                let operator = if text.trim_start().starts_with(LINK_PREFIX) {
                    fetch(&OperatorLink::read(&text).map_err(refused)?)?
                } else {
                    Operator::read(&text).map_err(refused)?
                };
                return offer(operator);
            }
            OperatorWork::Test(address) => {
                // One test cluster at a time, and one press: the card is this computer's own.
                for listed in store.list()?.iter().filter(|listed| listed.pin.test) {
                    if listed.card.as_ref().is_some_and(|card| card.token_server() == address) {
                        return Ok(OperatorDone::Listed(store.list()?.iter().map(Row::of).collect()));
                    }
                }
                let operator = test_cluster(&address)?;
                for listed in store.list()?.iter().filter(|listed| listed.pin.name == operator.name()) {
                    store.remove(&listed.pin.id)?;
                }
                store.add(&operator)?;
            }
            OperatorWork::Add(operator) => {
                store.add(&operator)?;
            }
            OperatorWork::Remove(id) => {
                store.remove(&id)?;
            }
        }
        Ok(OperatorDone::Listed(store.list()?.iter().map(Row::of).collect()))
    }
}

/// Where the requests of one drive go: the token server's address, and the operator whose transport carries them
/// (`None`: Azlin's own transport).
pub(crate) struct Way {
    pub token_url: String,
    pub operator: Option<Operator>,
}

/// The way of the drive `entry` for a run whose token server is `run`: what every job of AzDrive that talks to a token
/// server or a bucket asks for, on its worker thread. An operator that is not on this computer is a question for the
/// person ([`OperatorProblem`]) and never another server.
pub(crate) fn way_of(entry: &DriveEntry, run: &str, store: &OperatorStore) -> Result<Way, OperatorProblem> {
    match entry.operator() {
        None => Ok(Way { token_url: run.to_string(), operator: None }),
        Some(id) => {
            let operator = store.get(id)?;
            Ok(Way { token_url: operator.token_server().to_string(), operator: Some(operator) })
        }
    }
}

/// The question as the window words it, with the button that opens this page.
pub(crate) fn problem_text(problem: &OperatorProblem) -> Text {
    let mark = problem.fingerprint().unwrap_or_default();
    match problem {
        OperatorProblem::NotAdded { .. } => {
            Text::from(Phrase::new("azdrive-operators-not-added").arg("fingerprint", mark))
        }
        OperatorProblem::CardMissing { name, .. } => Text::from(
            Phrase::new("azdrive-operators-card-missing").arg("name", name.clone()).arg("fingerprint", mark),
        ),
        OperatorProblem::Unreadable(why) => {
            Text::from(Phrase::new("azdrive-operators-failed").arg("why", why.to_string()))
        }
    }
}

#[cfg(test)]
#[path = "operators_tests.rs"]
mod operators_tests;
