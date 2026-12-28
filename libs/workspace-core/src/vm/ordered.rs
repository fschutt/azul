//! The servers that an earlier version of the app ordered itself, and the one thing the app still
//! does with them: it deletes one when the person asks. Nothing in this app starts a bill any more:
//! a person makes a server on the page of the provider ([`super::vendors`]).
//!
//! **The rules (they are tests, not wishes):**
//!
//! 1. Nothing is deleted without a [`ConfirmedDelete`]. The only way to make one is
//!    [`ConfirmedDelete::press`], which takes what the screen showed ([`ShownDelete`]) and refuses
//!    when that is not what the list says.
//! 2. Only a server of the list ([`VmJournal`]) can be deleted, that is, one an earlier version
//!    made. A server that was added by its address is ended on the page of its provider.
//! 3. `Deleting` is written before the call. A lost answer is not taken for a deletion.
//! 4. "The provider knows no such server" counts as deleted only when the answer of the delete
//!    before was lost, and that is written after it was lost, never before the call: a token of
//!    another project gives the same answer.
//! 5. Where the app cannot ask the provider (no token is kept, or the number of the server was
//!    never known), the person ends the server on the page of the provider and says so here
//!    ([`VmJournal::gone`]). The list never forgets a server that may still cost money by itself.
//!
//! The list holds no secret. The token is read from the keyring for the call ([`super::token`]).

use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};

use super::{
    model::{Deleted, ProviderId},
    remove::{NotDeleted, Remover},
};
use crate::{
    accounts_here::{folder_of, read_folders},
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    registrar::{FileJournal, JournalStore, Money},
    words::{Outcome, Words},
};

/// The name of the file in the folder of a workspace.
pub const JOURNAL_FILE: &str = "vm-orders.json";
/// The list keeps at most this many orders; the oldest finished ones go first.
pub const MAX_JOURNAL_ORDERS: usize = 200;
/// The layout of the file.
pub const JOURNAL_VERSION: u8 = 1;

/// Where an order stands in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VmState {
    /// The order was written and the call was made (or about to be): nobody knows more.
    Sent,
    /// The provider took it.
    Pending,
    /// The answer was lost.
    Unknown,
    /// The server was up.
    Ready,
    /// The provider said no. Nothing was made.
    Failed,
    /// The person looked at the account and said it did not go through.
    Dismissed,
    /// The delete was asked and is not confirmed yet.
    Deleting,
    /// The server is gone.
    Deleted,
}

impl VmState {
    /// A server that may exist and be billed.
    #[must_use]
    pub const fn bills(self) -> bool {
        match self {
            VmState::Sent | VmState::Pending | VmState::Unknown | VmState::Ready | VmState::Deleting => true,
            VmState::Failed | VmState::Dismissed | VmState::Deleted => false,
        }
    }
}

/// How the server of an order ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The app can ask the provider: the number of the server is known.
    AtProvider,
    /// Only the person can: the app never learned the number of the server.
    ByHand,
    /// There is nothing that could cost money.
    Over,
}

/// One order of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmIntent {
    /// A counter: one more than the largest before.
    pub seq: u64,
    pub provider: ProviderId,
    /// The server's name at the provider.
    pub name: String,
    pub region: String,
    pub size: String,
    /// The monthly price the person confirmed.
    pub price: Money,
    pub currency: String,
    /// Seconds since 1970 when it was ordered.
    pub at: i64,
    pub state: VmState,
    #[serde(default)]
    pub server_id: Option<String>,
    /// The key that was registered at the provider for this server.
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub ipv4: Option<String>,
    /// The answer of the last delete was lost: the provider may have done it. Only then "there is no such server" means that it is gone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delete_lost: bool,
}

impl VmIntent {
    /// How the server of this order ends.
    #[must_use]
    pub const fn ending(&self) -> Ending {
        match (self.state.bills(), &self.server_id) {
            (false, _) => Ending::Over,
            (true, Some(_)) => Ending::AtProvider,
            (true, None) => Ending::ByHand,
        }
    }
}

/// The file: the header, the orders, and the receipts of the version that ordered, kept as they are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmJournalFile {
    pub header: Header,
    pub intents: Vec<VmIntent>,
    #[serde(default)]
    pub receipts: Vec<serde_json::Value>,
}

impl VmJournalFile {
    /// An empty list.
    #[must_use]
    pub fn new() -> VmJournalFile {
        VmJournalFile { header: Header::plain(RecordKind::File, JOURNAL_VERSION), intents: Vec::new(), receipts: Vec::new() }
    }

    /// The providers with a server that the app may still have to delete.
    #[must_use]
    pub fn providers_in_use(&self) -> Vec<ProviderId> {
        let mut used: Vec<ProviderId> = self.intents.iter().filter(|i| i.ending() == Ending::AtProvider).map(|i| i.provider).collect();
        used.sort_unstable();
        used.dedup();
        used
    }
}

impl Default for VmJournalFile {
    fn default() -> VmJournalFile {
        VmJournalFile::new()
    }
}

/// The list: reads and writes the file, one change at a time. The bytes live in a
/// [`JournalStore`]: a file in the app, a map in a test.
pub struct VmJournal<'a> {
    store: &'a dyn JournalStore,
    /// Held from the reading of the file to its writing: two workers of the window share one list.
    lock: Option<&'a Mutex<()>>,
}

impl<'a> VmJournal<'a> {
    /// A list over `store`.
    #[must_use]
    pub fn new(store: &'a dyn JournalStore) -> VmJournal<'a> {
        VmJournal { store, lock: None }
    }

    /// The same for a list that several workers change: each change holds `lock`.
    #[must_use]
    pub fn with_lock(self, lock: &'a Mutex<()>) -> VmJournal<'a> {
        VmJournal { lock: Some(lock), ..self }
    }

    fn hold(&self) -> Option<MutexGuard<'a, ()>> {
        self.lock.map(|lock| lock.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The list as saved. An empty store is an empty list. A file that cannot be read is an ERROR,
    /// never an empty list: servers that cost money would vanish from the screen.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-journal-unreadable`, or the header is not a list of this version.
    pub fn read(&self) -> Outcome<VmJournalFile> {
        let unreadable = || Words::new("azworkspace-vm-journal-unreadable");
        let loaded = self.store.load().map_err(|_| unreadable())?;
        let Some(bytes) = loaded else { return Ok(VmJournalFile::new()) };
        let file: VmJournalFile = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
        file.header.accepted(RecordKind::File, JOURNAL_VERSION, &[SUITE_PLAIN]).map_err(|_| unreadable())?;
        Ok(file)
    }

    fn write(&self, file: &mut VmJournalFile) -> Outcome<()> {
        while file.intents.len() > MAX_JOURNAL_ORDERS {
            match file.intents.iter().position(|i| !i.state.bills()) {
                Some(at) => {
                    file.intents.remove(at);
                }
                None => break,
            }
        }
        let bytes = serde_json::to_vec_pretty(file).map_err(|_| Words::new("azworkspace-vm-journal-write"))?;
        self.store.save(&bytes).map_err(|_| Words::new("azworkspace-vm-journal-write"))
    }

    /// Changes order `seq` with `change`, and saves.
    fn change(&self, seq: u64, change: impl FnOnce(&mut VmIntent)) -> Outcome<VmIntent> {
        let _held = self.hold();
        let mut file = self.read()?;
        let Some(intent) = file.intents.iter_mut().find(|i| i.seq == seq) else {
            return Err(Words::new("azworkspace-vm-journal-unreadable"));
        };
        change(intent);
        let after = intent.clone();
        self.write(&mut file)?;
        Ok(after)
    }

    /// The person looked at the account and there is no such server: the order is closed. An order that is over stays as it is.
    ///
    /// # Errors
    ///
    /// The list cannot be read or saved, or has no such order.
    pub fn gone(&self, seq: u64) -> Outcome<()> {
        self.change(seq, |i| {
            if i.state.bills() {
                i.state = VmState::Deleted;
            }
        })
        .map(|_| ())
    }

    /// The order `seq`.
    ///
    /// # Errors
    ///
    /// The list cannot be read or has no such order.
    pub fn intent(&self, seq: u64) -> Outcome<VmIntent> {
        self.read()?.intents.into_iter().find(|i| i.seq == seq).ok_or_else(|| Words::new("azworkspace-vm-journal-unreadable"))
    }
}

/// The lists of every account of this computer whose workspaces are in `home`.
///
/// # Errors
///
/// `azworkspace-vm-journal-unreadable` when a single one of them, or the folder of the accounts, cannot be read.
pub fn lists_in(home: &Path) -> Outcome<Vec<VmJournalFile>> {
    let mut folders_of = vec![home.to_path_buf()];
    let ids = read_folders(home).map_err(|_| Words::new("azworkspace-vm-journal-unreadable"))?;
    folders_of.extend(ids.iter().map(|id| folder_of(home, id)));
    folders_of.iter().map(|folder| VmJournal::new(&FileJournal::new(&folder.join(JOURNAL_FILE))).read()).collect()
}

/// What the confirmation screen of a delete shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownDelete {
    pub provider: String,
    pub name: String,
    /// The IPv4 address, or empty while it is not known.
    pub address: String,
}

/// A delete: this server of the list. It is not a deletion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteOrder {
    intent: VmIntent,
}

impl DeleteOrder {
    /// A delete of the server of `intent`.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-delete-no-server` when nothing of the order can cost money any more.
    pub fn from_intent(intent: &VmIntent) -> Outcome<DeleteOrder> {
        match intent.ending() {
            Ending::AtProvider | Ending::ByHand => Ok(DeleteOrder { intent: intent.clone() }),
            Ending::Over => Err(Words::new("azworkspace-vm-delete-no-server").arg("name", &intent.name)),
        }
    }

    /// What the confirmation screen shows.
    #[must_use]
    pub fn shown(&self) -> ShownDelete {
        ShownDelete { provider: self.intent.provider.display().to_string(), name: self.intent.name.clone(), address: self.intent.ipv4.clone().unwrap_or_default() }
    }

    /// The sentence of the confirmation screen: what the app is about to do, or, for `Ending::ByHand`, what the person does.
    #[must_use]
    pub fn confirm_words(&self, how: Ending) -> Words {
        let shown = self.shown();
        match how {
            Ending::AtProvider => Words::new("azworkspace-vm-delete-confirm").arg("name", &shown.name).arg("provider", &shown.provider).arg("address", &shown.address),
            Ending::ByHand | Ending::Over => by_hand_words(&shown.name, &shown.provider),
        }
    }
}

/// A delete the person confirmed, with the provider, the name and the address on the screen.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfirmedDelete {
    order: DeleteOrder,
}

impl ConfirmedDelete {
    /// The person pressed the button of the delete screen, which showed `shown`.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-end-mismatch`.
    pub fn press(order: &DeleteOrder, shown: &ShownDelete) -> Outcome<ConfirmedDelete> {
        if *shown != order.shown() {
            return Err(Words::new("azworkspace-vm-end-mismatch").arg("name", &order.intent.name));
        }
        Ok(ConfirmedDelete { order: order.clone() })
    }
}

/// The person deletes the server `name` on the page of `provider` and says so in the app.
fn by_hand_words(name: &str, provider: &str) -> Words {
    Words::new("azworkspace-vm-end-by-hand").arg("name", name).arg("provider", provider)
}

/// What a delete came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deletion {
    /// The server is gone.
    Deleted,
    /// The provider knows no such server with this token, and nothing says that an earlier delete did it: a token of another project or
    /// account gives the same answer. The order stays as it was, and the person looks at the account.
    NotKnown(Words),
    /// The app cannot do it: no token is kept, the provider does not take the one that is, or the number of the server was never known.
    /// The person ends the server on the page of the provider and says so here.
    ByHand(Words),
    /// Nothing was sent: the order is not in the list, or the list cannot be saved.
    Refused(Words),
    /// The provider said no, or its answer is not known. The person may try again.
    Failed(Words),
}

impl Deletion {
    /// The app cannot ask `provider` about the server `name`.
    #[must_use]
    pub fn by_hand(provider: ProviderId, name: &str) -> Deletion {
        Deletion::ByHand(by_hand_words(name, provider.display()))
    }
}

/// Deletes the server of a confirmed delete, and the key that was registered for it. Only a server
/// of the list can be deleted. The state `Deleting` is written before the call. A server the
/// provider does not know counts as deleted only when the answer of the delete before was lost.
#[must_use]
pub fn delete(at: &dyn Remover, confirmed: ConfirmedDelete, journal: &VmJournal<'_>) -> Deletion {
    let wanted = confirmed.order.intent;
    let file = match journal.read() {
        Ok(file) => file,
        Err(words) => return Deletion::Refused(words),
    };
    let ours = file.intents.iter().find(|i| i.seq == wanted.seq && i.name == wanted.name && i.server_id == wanted.server_id && i.provider == wanted.provider && i.provider == at.id());
    let Some(ours) = ours else {
        return Deletion::Refused(Words::new("azworkspace-vm-delete-not-ours").arg("name", &wanted.name));
    };
    let Some(id) = ours.server_id.clone() else {
        return Deletion::by_hand(ours.provider, &ours.name);
    };
    if ours.state == VmState::Deleted {
        return Deletion::Deleted;
    }
    let (key_id, before, lost) = (ours.key_id.clone(), ours.state, ours.delete_lost);
    // what is written now holds when the answer never comes
    if let Err(words) = journal.change(ours.seq, |i| i.state = VmState::Deleting) {
        return Deletion::Refused(words);
    }
    match at.delete(&id, key_id.as_deref()) {
        Ok(Deleted::AlreadyGone) if !lost => {
            // drop: the list says `Deleting`, which keeps the server in it and lets nothing count as deleted
            let _ = journal.change(wanted.seq, |i| i.state = before);
            Deletion::NotKnown(Words::new("azworkspace-vm-end-not-known").arg("name", &ours.name).arg("provider", ours.provider.display()))
        }
        Ok(Deleted::Done | Deleted::AlreadyGone) => {
            // drop: the list says `Deleting` and keeps the server; the person closes it with the next try
            let _ = journal.change(wanted.seq, |i| i.state = VmState::Deleted);
            Deletion::Deleted
        }
        Err(NotDeleted::Refused(words)) => {
            // drop: the list says `Deleting` then, which keeps the server in it
            let _ = journal.change(wanted.seq, |i| (i.state, i.delete_lost) = (before, false));
            Deletion::Failed(words)
        }
        Err(NotDeleted::ByHand(words)) => {
            // drop: the list says `Deleting` then, which keeps the server in it
            let _ = journal.change(wanted.seq, |i| (i.state, i.delete_lost) = (before, false));
            Deletion::ByHand(words)
        }
        Err(NotDeleted::NoAnswer(words)) => {
            // drop: without the mark the next try asks the person instead of taking the server for deleted
            let _ = journal.change(wanted.seq, |i| i.delete_lost = true);
            Deletion::Failed(words)
        }
    }
}

#[cfg(test)]
#[path = "ordered_test.rs"]
mod ordered_test;
