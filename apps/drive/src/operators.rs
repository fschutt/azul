//! Add drive > Storage operators: the operators of this computer beside Azlin, and a new one from a link, a QR code's text
//! or a file.
//!
//! The page's state and what its buttons do ([`OperatorsPage::on`]), and the work a worker thread does for it
//! ([`OperatorWork::run`]). The rules - what a card is, which one is refused, whose a drive token is - are
//! azlin-cloud-kit's (`operators`); nothing here decides them again. A card is shown with its name, its address and its
//! fingerprint before it is added, and nothing is added without the press. Where the requests of a drive go is
//! [`crate::way`]'s.

use std::{io::Read as _, path::PathBuf};

use azcloud_kit::{
    operators::{fetch_card, link_trust, Adding, Listed, Operator, OperatorLink, OperatorStore, LINK_PREFIX, MAX_CARD_BYTES},
    CloudError,
};
use azul_appkit::l10n::{Phrase, Text};
use azul_storage::{operator::OperatorTrust, Transport};

use crate::way::KnownOperators;

/// A storage operator as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub id: String,
    pub name: String,
    /// The address, or empty when its card is missing.
    pub address: String,
    pub fingerprint: String,
    /// Where the person asks about an order.
    pub contact: String,
    pub test: bool,
}

impl Row {
    fn of(listed: &Listed) -> Row {
        let card = |field: fn(&Operator) -> &str| listed.card.as_ref().map(|card| field(card).to_string()).unwrap_or_default();
        Row {
            id: listed.pin.id.clone(),
            name: listed.pin.name.clone(),
            address: card(Operator::token_server),
            fingerprint: azcloud_kit::operators::fingerprint(&listed.pin.id),
            contact: card(Operator::contact),
            test: listed.pin.test,
        }
    }

    /// The operator of a drive of this computer, whose card a worker read: for the drive's next months.
    pub(crate) fn of_drive(operator: &OperatorTrust) -> Row {
        Row {
            id: operator.id().to_string(),
            name: operator.name().to_string(),
            address: operator.token_server().to_string(),
            fingerprint: azcloud_kit::operators::fingerprint(operator.id()),
            contact: String::new(),
            test: operator.is_test(),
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
    /// The number of the work that runs, or ran last: its answer is this page's.
    pub serial: u64,
}

/// What the person does on the page.
#[derive(Debug, Clone)]
pub(crate) enum OperatorEvent {
    /// The page opens.
    Open,
    Typed(String),
    /// Look up the link.
    Look,
    /// A card's file was chosen.
    File(PathBuf),
    /// Add the card that is shown.
    Add,
    /// Remove this operator.
    Remove(String),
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
    Add(Box<Operator>),
    Remove(String),
}

/// What came of it.
#[derive(Debug)]
pub(crate) enum OperatorDone {
    Listed(Vec<Row>),
    /// A card to show, and what adding it would do.
    Offered(Box<Operator>, Adding),
    /// The operator `id` is on this computer: its drives here open again. The list after it, or why it could not be read.
    Added { id: String, rows: Result<Vec<Row>, Text> },
    /// The operator `id` is gone: its drives here stop. The list after it, or why it could not be read.
    Removed { id: String, rows: Result<Vec<Row>, Text> },
    Failed(Text),
}

fn failed(why: &CloudError) -> Text {
    Text::from(Phrase::new("azdrive-operators-failed").arg("why", why.to_string()))
}

impl OperatorsPage {
    /// Takes `event`; the work it starts, if any. While work is under way only typing counts. `drives`: the drives here
    /// that are an operator's, each with its operator's id and its name.
    pub(crate) fn on(&mut self, event: OperatorEvent, drives: &[(String, String)]) -> Option<OperatorWork> {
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
            OperatorEvent::Open => {
                self.offered = None;
                self.leaving = None;
                Some(OperatorWork::List)
            }
            OperatorEvent::Look => match OperatorLink::read(&self.typed) {
                Ok(link) => Some(OperatorWork::Fetch(link)),
                Err(_) => {
                    self.error = Text::from(Phrase::new("azdrive-operators-no-link").arg("start", LINK_PREFIX));
                    None
                }
            },
            OperatorEvent::File(path) => Some(OperatorWork::ReadFile(path)),
            OperatorEvent::Add => self.offered.take().map(|(operator, _)| OperatorWork::Add(Box::new(operator))),
            OperatorEvent::Remove(id) => {
                let named = drives.iter().filter(|(operator, _)| *operator == id).map(|(_, name)| name.clone()).collect();
                self.leaving = self.rows.iter().find(|row| row.id == id).cloned().map(|row| (row, named));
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
            OperatorDone::Listed(rows) => self.rows = rows,
            OperatorDone::Added { rows, .. } | OperatorDone::Removed { rows, .. } => {
                self.typed.clear();
                match rows {
                    Ok(rows) => self.rows = rows,
                    Err(why) => self.error = why,
                }
            }
            OperatorDone::Offered(operator, adding) => self.offered = Some((*operator, adding)),
            OperatorDone::Failed(why) => self.error = why,
        }
    }
}

/// Makes a transport for an operator's hosts (`AzulTransport::operator` in the app, a fake in the tests).
pub(crate) type TransportOf<'a> = &'a dyn Fn(&OperatorTrust) -> Box<dyn Transport>;

impl OperatorWork {
    /// Whether a close that cut it off would leave a change half done.
    pub(crate) const fn cuts_data(&self) -> bool {
        match self {
            OperatorWork::Add(_) | OperatorWork::Remove(_) => true,
            OperatorWork::List | OperatorWork::Fetch(_) | OperatorWork::ReadFile(_) => false,
        }
    }

    /// Does the work against `store`, and tells the window's list `known`. Blocking: the keyring may ask, the network may
    /// wait.
    pub(crate) fn run(self, store: &OperatorStore, known: &KnownOperators, transport_of: TransportOf<'_>) -> OperatorDone {
        self.try_run(store, known, transport_of).unwrap_or_else(|why| OperatorDone::Failed(failed(&why)))
    }

    fn try_run(
        self,
        store: &OperatorStore,
        known: &KnownOperators,
        transport_of: TransportOf<'_>,
    ) -> Result<OperatorDone, CloudError> {
        let offer = |operator: Operator| -> Result<OperatorDone, CloudError> {
            let adding = store.judge(&operator)?;
            Ok(OperatorDone::Offered(Box::new(operator), adding))
        };
        let fetch = |link: &OperatorLink| fetch_card(link, transport_of(&link_trust(link)?).as_ref());
        let rows = || -> Result<Vec<Row>, CloudError> {
            let listed = store.list()?;
            for card in listed.iter().filter_map(|listed| listed.card.as_ref()) {
                known.learn(card.trust());
            }
            Ok(listed.iter().map(Row::of).collect())
        };
        let unread = |why: CloudError| Text::from(Phrase::new("azdrive-operators-list-unread").arg("why", why.to_string()));
        match self {
            OperatorWork::List => Ok(OperatorDone::Listed(rows()?)),
            OperatorWork::Fetch(link) => offer(fetch(&link)?),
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
                offer(operator)
            }
            OperatorWork::Add(operator) => {
                store.add(&operator)?;
                known.learn(operator.trust());
                Ok(OperatorDone::Added { id: operator.id().to_string(), rows: rows().map_err(unread) })
            }
            OperatorWork::Remove(id) => {
                store.remove(&id)?;
                known.forget(&id);
                Ok(OperatorDone::Removed { rows: rows().map_err(unread), id })
            }
        }
    }
}

#[cfg(test)]
#[path = "operators_test.rs"]
mod operators_test;
