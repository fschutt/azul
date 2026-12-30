//! When AzDrive reads a drive's keys from the keychain, and the two tiers of its secrets.
//!
//! The start reads the drives file only, never a drive's keys. A drive's keyring entry (an S3
//! drive's keys, an Azlin drive's session, a data source's secret settings) is read the first
//! time something needs it - its folder opened, a sync pass, a transfer - and kept for the
//! session in its slot, as text that is zeroed when it is dropped: by the user's Lock and when
//! the window closes ([`wipe`]).
//!
//! Who reads decides whether the keychain may ask - and whether anything is read at all:
//! - The START reads nothing. The keyring's gate is closed ([`crate::keyrings`]): no drive's keys
//!   are read, not even quietly. A drive whose keys are in the keychain waits for the user: the
//!   source list shows it locked, its sync says so, and the bar over the content offers Unlock.
//!   Its timers - the sync's poll and watch - find it waiting and read nothing either, so no
//!   prompt ever comes from a start or a timer.
//! - What the user does - opening the drive, Unlock, "Unlock drives", "Sync now" - opens the
//!   gate and may ask. One round reads every drive that waits, and the user's first "No" ends it:
//!   never one prompt per drive.
//! - After the gate opened, what the window does by itself - the sync's poll and watch timers -
//!   reads QUIETLY (azul's `*_quietly_in` ops, which never show a prompt), every drive it wants in
//!   one round ([`Unlocks`]). An entry the keychain hands over only after asking (a build it does
//!   not trust yet, a locked keychain) makes the drive wait for the user, and no timer reads it
//!   again. The background look at the checkouts, the periods and the recovery registrations reads
//!   quietly too (`Keyrings::background`).
//!
//! The two tiers of AzDrive's secrets, the interim rule until the key vault (a key bound to
//! this computer's hardware) replaces it:
//! - SILENT: the per-drive entries background sync needs are plain keychain items, readable
//!   while the user is logged in, without a biometric access control (`DeviceUnlocked`: the
//!   level that never shows a sheet). A signed, installed AzDrive syncs without a prompt.
//! - GATED: Touch ID or the computer's password are asked only before an action that reveals
//!   or changes keys - a new recovery code, another device added, new keys after a hack, a
//!   drive removed ([`crate::presence`]).
//!
//! Debug builds and the test or dev profiles never reach the system keychain: azul's keyring
//! keeps their secrets in memory - or, in a libazul built with the cargo feature `test-hooks`
//! (E2E and test builds only), in the file `AZ_KEYRING_FILE` names (`AZ_KEYRING=system` asks for
//! the keychain). A shipped libazul reads none of those switches.
//!
//! On stdout, for scripts: `AZDRIVE_KEYS_ROUND quiet|asking <count>`, `AZDRIVE_KEYS_OPEN <drive
//! id>`, `AZDRIVE_KEYS_WAIT <drive id>` (its keys need the user), `AZDRIVE_LOCKED <drive id>`,
//! `AZDRIVE_SPACE_CLOSED <drive id>` (the account of a space did not open).

#[cfg(feature = "encryption")]
use std::collections::BTreeMap;
use std::{collections::BTreeSet, sync::atomic::Ordering};

use azcloud_kit::{operators::OperatorProblem, CloudError, Zeroizing};
use azul::{
    callbacks::ButtonOnClickCallbackType,
    error::KeyringResult,
    prelude::*,
    shells::ShellEmptyState,
    str::String as AzString,
};
use azul_appkit::l10n::{label, t_phrase, t_text, Phrase, Text};
use azul_storage::{config, keyring::{read_entries, Asking, KeyringError}};
use crate::{ids, jobs::Job, keyrings::Keyrings, spawn, with_state, DriveState, Slot};

// ==== The rounds ====

/// The drives whose keys are wanted, read now, or waiting for the user. One round reads at a
/// time; the window's state, on the UI thread.
#[derive(Debug, Default)]
pub(crate) struct Unlocks {
    /// Set while the window's start or a timer asks for several drives: their quiet reads are
    /// gathered and read in one round when it ends ([`flush`]), not one round each.
    pub gathering: bool,
    /// The drives the next quiet round reads.
    wanted: BTreeSet<String>,
    /// The drives of the round running now (quiet, or the user's).
    reading: BTreeSet<String>,
    /// Whether a round runs.
    running: bool,
    /// The drives whose keys the keychain hands over only after asking the user (a quiet read
    /// met a prompt, the user said no, the user locked it): they wait for Unlock, and no quiet
    /// round reads them.
    waiting: BTreeSet<String>,
    /// The drives whose keys are not on this computer.
    gone: BTreeSet<String>,
    /// The drives that wait only because the card of their storage operator is not here.
    no_card: BTreeSet<String>,
    /// The drives of a space that did not open, although nobody has to unlock them: why.
    #[cfg(feature = "encryption")]
    closed: BTreeMap<String, crate::accounts::NotOpen>,
    /// The person pressed Unlock while a round ran.
    pressed: bool,
}

impl Unlocks {
    /// Drive `drive_id`'s keys are wanted by the window's own work: the next quiet round reads
    /// them - unless they are read now, or wait for the user.
    pub fn want(&mut self, drive_id: &str) {
        if !self.waiting.contains(drive_id) && !self.reading.contains(drive_id) && !self.stays_closed(drive_id) {
            self.wanted.insert(drive_id.to_string());
        }
    }

    /// The drives of the quiet round that starts now, unless one runs, the window gathers, or
    /// none is wanted.
    pub fn next_round(&mut self) -> Option<Vec<String>> {
        if self.gathering || self.running || self.wanted.is_empty() {
            return None;
        }
        let drives: Vec<String> = std::mem::take(&mut self.wanted).into_iter().collect();
        self.begin(&drives);
        Some(drives)
    }

    /// "Unlock drives": every drive that waits, in a round that may ask - unless one runs.
    pub fn user_round(&mut self) -> Option<Vec<String>> {
        if self.running || self.waiting.is_empty() {
            return None;
        }
        let drives: Vec<String> = self.waiting.iter().cloned().collect();
        self.begin(&drives);
        Some(drives)
    }

    fn begin(&mut self, drives: &[String]) {
        self.running = true;
        self.reading = drives.iter().cloned().collect();
        // asked again: what an earlier look said counts no more
        self.gone.retain(|drive| !self.reading.contains(drive));
    }

    /// Whether trying to open drive `drive_id` again would not help, so no timer does it. The person can still press Unlock or "Try again".
    #[cfg(feature = "encryption")]
    fn stays_closed(&self, drive_id: &str) -> bool {
        matches!(self.closed.get(drive_id), Some(crate::accounts::NotOpen::Stays(_)))
    }

    #[cfg(not(feature = "encryption"))]
    fn stays_closed(&self, _drive_id: &str) -> bool {
        false
    }

    /// Drive `drive_id` did not open, and unlocking would not help.
    #[cfg(feature = "encryption")]
    pub fn did_not_open(&mut self, drive_id: &str, why: crate::accounts::NotOpen) {
        self.waiting.remove(drive_id);
        self.wanted.remove(drive_id);
        self.closed.insert(drive_id.to_string(), why);
    }

    /// Why drive `drive_id` did not open, for the person.
    #[must_use]
    pub fn why_closed(&self, drive_id: &str) -> Option<&Text> {
        #[cfg(feature = "encryption")]
        {
            self.closed.get(drive_id).and_then(crate::accounts::NotOpen::text)
        }
        #[cfg(not(feature = "encryption"))]
        {
            let _none = drive_id;
            None
        }
    }

    /// The round answered.
    pub fn round_ended(&mut self) {
        self.running = false;
        self.reading.clear();
    }

    /// Whether a round reads drive `drive_id`'s keys now.
    pub fn is_reading(&self, drive_id: &str) -> bool {
        self.reading.contains(drive_id)
    }

    /// Drive `drive_id`'s keys are handed over only after asking: it waits for the user.
    pub fn needs_user(&mut self, drive_id: &str) {
        self.opens_anew(drive_id);
        self.wanted.remove(drive_id);
        self.gone.remove(drive_id);
        self.waiting.insert(drive_id.to_string());
    }

    /// The user locked drive `drive_id`: it waits for Unlock.
    pub fn lock(&mut self, drive_id: &str) {
        self.no_card.remove(drive_id);
        self.needs_user(drive_id);
    }

    /// The card of the storage operator of drive `drive_id` is not on this computer (any more): the drive stops until it is.
    pub fn card_is_gone(&mut self, drive_id: &str) {
        self.needs_user(drive_id);
        self.no_card.insert(drive_id.to_string());
    }

    /// The card is here (again): the drive waits no more, unless the person locked it or the keychain wants to ask.
    pub fn card_is_back(&mut self, drive_id: &str) {
        if self.no_card.remove(drive_id) {
            self.waiting.remove(drive_id);
        }
    }

    /// Whether drive `drive_id` waits only for the card of its storage operator.
    pub fn waits_for_card(&self, drive_id: &str) -> bool {
        self.no_card.contains(drive_id)
    }

    /// The person pressed Unlock while a round runs: `true`, and an asking round follows it.
    pub fn after_this_round(&mut self) -> bool {
        self.pressed = self.running;
        self.running
    }

    /// What an earlier try to open drive `drive_id` said counts no more.
    fn opens_anew(&mut self, drive_id: &str) {
        #[cfg(feature = "encryption")]
        self.closed.remove(drive_id);
        #[cfg(not(feature = "encryption"))]
        let _none = drive_id;
    }

    /// Drive `drive_id` opened (or left the window): it waits no more.
    pub fn unlocked(&mut self, drive_id: &str) {
        self.opens_anew(drive_id);
        self.no_card.remove(drive_id);
        self.waiting.remove(drive_id);
        self.wanted.remove(drive_id);
        self.gone.remove(drive_id);
    }

    /// The keyring has nothing of drive `drive_id`: Unlock would not help.
    pub fn keys_gone(&mut self, drive_id: &str) {
        self.waiting.remove(drive_id);
        self.wanted.remove(drive_id);
        self.gone.insert(drive_id.to_string());
    }

    /// Whether the keys of drive `drive_id` are not on this computer.
    pub fn are_keys_gone(&self, drive_id: &str) -> bool {
        self.gone.contains(drive_id)
    }

    /// Whether drive `drive_id` waits for the user's Unlock.
    pub fn waits_for_user(&self, drive_id: &str) -> bool {
        self.waiting.contains(drive_id)
    }

    /// The drives that wait for the user, by id.
    pub fn waiting(&self) -> Vec<String> {
        self.waiting.iter().cloned().collect()
    }
}

/// What a read of a drive's keyring entry came to. Never printed: it may hold the keys.
pub(crate) enum Read {
    /// The entry's text: the drive's keys, its session or its secret settings.
    Secret(Zeroizing<String>),
    /// The keyring has no entry for the drive.
    Missing,
    /// A quiet read met an entry the keychain hands over only after asking the user.
    NeedsUser,
    /// The user refused the system's prompt.
    Refused,
    /// There is no keyring on this system.
    Unavailable,
    /// The keyring failed (an error, an entry that is no text).
    Failed,
    /// The drive is one of a storage operator that this computer cannot ask.
    NoOperator(OperatorProblem),
    /// The drive of a space, open.
    #[cfg(feature = "encryption")]
    Space(Box<crate::accounts::OpenSpace>),
    /// The drive of a space, and why it is not open.
    #[cfg(feature = "encryption")]
    NoSpace(crate::accounts::NotOpen),
}

impl Read {
    /// The answer of a round's read; `asking`: whether the read could ask the user (a refusal
    /// is theirs then, else the keychain's need to ask).
    pub fn of_answer(answer: Result<Option<String>, KeyringError>, asking: Asking) -> Self {
        match answer {
            Ok(Some(text)) => Read::Secret(Zeroizing::new(text)),
            Ok(None) => Read::Missing,
            // A gate that is closed (the person has not asked for anything yet) is the same as a
            // keychain that would have to ask: the drive waits for the user.
            Err(KeyringError::Deferred | KeyringError::NotAsked) => Read::NeedsUser,
            Err(KeyringError::Denied) if asking == Asking::Never => Read::NeedsUser,
            Err(KeyringError::Denied | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut) => Read::Refused,
            Err(KeyringError::Unavailable) => Read::Unavailable,
            Err(KeyringError::Failed(_)) => Read::Failed,
        }
    }

    /// The answer of the window's own read (`CallbackInfo::keyring_get_in`, which may ask).
    pub fn of_result(result: &KeyringResult) -> Self {
        match result {
            KeyringResult::Retrieved(secret) => {
                Read::Secret(Zeroizing::new(secret.as_str().to_string()))
            }
            KeyringResult::NotFound => Read::Missing,
            // The system refused, the user said no, or the keychain would have to ask (a quiet
            // read met a dialog): the drive waits for the user's own action.
            KeyringResult::Denied
            | KeyringResult::WouldPrompt
            | KeyringResult::Cancelled
            | KeyringResult::Failed
            | KeyringResult::LockedOut => Read::Refused,
            KeyringResult::Unavailable => Read::Unavailable,
            _ => Read::Failed,
        }
    }

    /// What went wrong, as a key of the resources.
    pub fn problem(&self) -> &'static str {
        match self {
            Read::Missing => "azdrive-keyring-not-found",
            Read::NeedsUser | Read::Refused => "azdrive-keyring-denied",
            Read::Unavailable => "azdrive-keyring-unavailable",
            Read::Secret(_) | Read::Failed | Read::NoOperator(_) => "azdrive-keyring-failed",
            // Both are answered with words of their own.
            #[cfg(feature = "encryption")]
            Read::Space(_) | Read::NoSpace(_) => "azdrive-keyring-failed",
        }
    }
}

/// A round of reads for a worker thread: the drives, and whether it may ask the user.
pub(crate) struct KeysRound {
    pub asking: Asking,
    pub drives: Vec<String>,
    /// The drives of the round that are spaces, and where they are.
    #[cfg(feature = "encryption")]
    pub spaces: BTreeMap<String, crate::accounts::SpacePlace>,
}

impl KeysRound {
    /// The round for `drives` of the window.
    fn of(s: &DriveState, asking: Asking, drives: Vec<String>) -> KeysRound {
        #[cfg(feature = "encryption")]
        let place = |id: &String| {
            let (account, space) = s.slots[s.slot_index(id)?].entry.space()?;
            let place = crate::accounts::SpacePlace { account: account.to_string(), space: space.to_string() };
            Some((id.clone(), place))
        };
        #[cfg(not(feature = "encryption"))]
        let _none = s;
        KeysRound {
            asking,
            #[cfg(feature = "encryption")]
            spaces: drives.iter().filter_map(place).collect(),
            drives,
        }
    }
}

/// What a round read: each drive's answer, in the round's order.
pub(crate) struct KeysRead {
    pub asking: Asking,
    pub reads: Vec<(String, Read)>,
}

/// Runs on a worker thread: every drive's entry of the namespace the Azlin apps share, one
/// after the other - quietly, or asking until the user's first "No". The spaces come after them: their
/// accounts sign in, which takes a moment.
pub(crate) fn read_round(round: KeysRound, keyrings: &Keyrings) -> KeysRead {
    let asking = round.asking;
    let keyring = keyrings.store(asking);
    #[cfg(feature = "encryption")]
    let (spaces, drives): (Vec<String>, Vec<String>) =
        round.drives.into_iter().partition(|id| round.spaces.contains_key(id));
    #[cfg(not(feature = "encryption"))]
    let drives = round.drives;
    let keys: Vec<String> = drives.iter().map(|id| config::keyring_key(id)).collect();
    let answers = read_entries(keyring.as_ref(), &keys, asking);
    #[cfg_attr(not(feature = "encryption"), allow(unused_mut))]
    let mut reads: Vec<(String, Read)> = drives
        .into_iter()
        .zip(answers)
        .map(|(drive_id, (_, answer))| (drive_id, with_operator(Read::of_answer(answer, asking), keyrings, asking)))
        .collect();
    #[cfg(feature = "encryption")]
    for id in spaces {
        // The person said no: nobody asks again in this round.
        let read = if reads.iter().any(|(_, read)| matches!(read, Read::Refused)) {
            Read::Refused
        } else {
            read_space(&round.spaces[&id], keyrings, &keyring)
        };
        reads.push((id, read));
    }
    KeysRead { asking, reads }
}

/// Opens the drive of a space. `keyring` is the one of the round: it may ask, or it never does.
#[cfg(feature = "encryption")]
fn read_space(
    place: &crate::accounts::SpacePlace,
    keyrings: &Keyrings,
    keyring: &std::sync::Arc<dyn azul_storage::keyring::KeyringStore>,
) -> Read {
    use crate::accounts::NotOpen;
    let device_name = azcloud_kit::sync::session::device_name();
    match keyrings.accounts().drive(place, &device_name, keyring) {
        Ok(space) => Read::Space(Box::new(space)),
        Err(NotOpen::NeedsUser) => Read::NeedsUser,
        Err(NotOpen::Refused) => Read::Refused,
        Err(why @ (NotOpen::Later(_) | NotOpen::Stays(_))) => Read::NoSpace(why),
    }
}

/// Whether the keychain said that it has to ask the person first.
fn must_ask(why: &CloudError, asking: Asking) -> bool {
    match why.root() {
        CloudError::Keyring(KeyringError::Deferred | KeyringError::NotAsked) => true,
        CloudError::Keyring(KeyringError::Denied) => asking == Asking::Never,
        _ => false,
    }
}

/// `read` with the storage operator of its session read too ([`crate::way::KnownOperators`]): the window opens the drive
/// over the operator's transport and never waits for the keyring. An operator this computer cannot ask is the answer
/// then.
fn with_operator(read: Read, keyrings: &Keyrings, asking: Asking) -> Read {
    let Read::Secret(secret) = &read else {
        return read;
    };
    // The keys of an S3 bucket and the settings of a data source are no session: they have no operator. A session that is
    // damaged is said when the drive opens (`check_secret`).
    let session = azcloud_kit::AzlinSession::from_keyring_secret(secret.as_str());
    let operator = match session.as_ref().map(azcloud_kit::AzlinSession::operator) {
        Ok(Ok(Some(operator))) => operator,
        Ok(Ok(None) | Err(_)) | Err(_) => return read,
    };
    let keyring = match asking {
        Asking::User => keyrings.user(),
        Asking::Never => keyrings.background(),
    };
    match keyrings.operators().read(operator, keyring) {
        Ok(_) => read,
        // The keychain would have to ask the person for the card too: the drive waits for Unlock.
        Err(OperatorProblem::Unreadable(why)) if must_ask(&why, asking) => Read::NeedsUser,
        Err(why) => Read::NoOperator(why),
    }
}

// ==== The window's side ====

/// Drive `drive_id`'s keys are wanted by what the window does by itself (the place the start
/// shows, a sync's poll, a tree node that was open): they are read in the next quiet round once
/// the person has opened the keyring's gate. Before that nothing is read: the drive waits for the
/// person's Unlock.
pub(crate) fn by_window(s: &mut DriveState, drive_id: &str) {
    if s.keyrings.gate().is_open() {
        s.unlocks.want(drive_id);
    } else {
        wait_for_user(s, drive_id);
    }
}

/// Drive `drive_id` waits for the person's Unlock, and nothing is read: its open folder shows it
/// locked, its sync says so, and the bar over the content offers Unlock.
pub(crate) fn wait_for_user(s: &mut DriveState, drive_id: &str) {
    let Some(index) = s.slot_index(drive_id) else {
        return;
    };
    // A poll finds it waiting again and again: it is said once.
    let said = s.unlocks.waits_for_user(drive_id);
    s.unlocks.needs_user(drive_id);
    let is_current = s.current_drive() == Some(index);
    stopped(s, drive_id, is_current, false);
    if !said {
        println!("AZDRIVE_KEYS_WAIT {drive_id}");
        crate::sync_view::say_status(s, drive_id);
    }
}

/// Reads the keys of `drive_ids` quietly: in the round that starts now, or - while one runs or
/// the window gathers - in the next. Before the person opened the keyring's gate nothing is read:
/// the drives wait for Unlock ([`by_window`]).
pub(crate) fn read_quietly(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_ids: &[String],
) {
    for drive_id in drive_ids {
        by_window(s, drive_id);
    }
    flush(info, app, s);
}

/// Starts the quiet round of the drives wanted, unless one runs, the window gathers or the
/// keyring's gate is closed.
pub(crate) fn flush(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if !s.keyrings.gate().is_open() {
        return;
    }
    if let Some(drives) = s.unlocks.next_round() {
        println!("AZDRIVE_KEYS_ROUND quiet {}", drives.len());
        let round = KeysRound::of(s, Asking::Never, drives);
        spawn(info, app, s, Job::ReadKeys(round));
    }
}

/// "Unlock drives" (and Unlock of the one drive that waits): every drive that waits, in one
/// round that may ask.
pub(crate) fn unlock_waiting(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    // The person asked for it: the keyring's gate opens.
    s.open_keyring("unlock drives");
    if let Some(drives) = s.unlocks.user_round() {
        println!("AZDRIVE_KEYS_ROUND asking {}", drives.len());
        let round = KeysRound::of(s, Asking::User, drives);
        spawn(info, app, s, Job::ReadKeys(round));
    }
}

/// A round answered: each drive opens, waits for the user, or says what is wrong; the drives
/// wanted meanwhile are read next. After the user's "No" the drives the round did not read
/// any more wait again, without a word each.
pub(crate) fn round_read(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, read: KeysRead) {
    s.unlocks.round_ended();
    let by_user = read.asking == Asking::User;
    let mut refused = false;
    for (drive_id, answer) in read.reads {
        if refused && matches!(answer, Read::Refused) {
            s.unlocks.needs_user(&drive_id);
            crate::sync_view::say_status(s, &drive_id);
            continue;
        }
        refused |= matches!(answer, Read::Refused);
        answered(info, app, s, &drive_id, answer, by_user);
    }
    // A "No" to this round's prompt is the answer to an Unlock pressed before it, too.
    if std::mem::take(&mut s.unlocks.pressed) && !refused {
        unlock_waiting(info, app, s);
    }
    flush(info, app, s);
}

/// Drive `drive_id`'s keyring entry answered (a round's read, or the window's own read of one
/// drive); `by_user`: the user asked for it.
pub(crate) fn answered(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    read: Read,
    by_user: bool,
) {
    let Some(index) = s.slot_index(drive_id) else {
        // Removed meanwhile.
        return;
    };
    let name = s.slots[index].entry.name.clone();
    let is_current = s.current_drive() == Some(index);
    match read {
        Read::Secret(secret) => match crate::check_secret(&s.slots[index].entry, secret.as_str()) {
            Ok(()) => {
                s.slots[index].secret = Some(secret);
                opened(info, app, s, index, by_user);
            }
            Err(e) => {
                stopped(s, drive_id, is_current, true);
                s.error(
                    Phrase::new("azdrive-keyring-unreadable")
                        .arg("name", name.as_str())
                        .arg("detail", e),
                );
            }
        },
        Read::NeedsUser => {
            s.unlocks.needs_user(drive_id);
            stopped(s, drive_id, is_current, false);
            println!("AZDRIVE_KEYS_WAIT {drive_id}");
        }
        Read::NoOperator(why) => {
            // The card the round missed was added while it ran: the drive is read again. A card that cannot be read is
            // not asked for in a loop: the drive waits for the person.
            let added = match &why {
                OperatorProblem::NotAdded { id } | OperatorProblem::CardMissing { id, .. } => {
                    s.keyrings.operators().get(id).is_some()
                }
                OperatorProblem::Unreadable(_) => false,
            };
            if added {
                s.unlocks.unlocked(drive_id);
                s.unlocks.want(drive_id);
                return;
            }
            // The card is added on the page "Storage operators"; then the drive opens, or the person presses Unlock.
            s.unlocks.card_is_gone(drive_id);
            stopped(s, drive_id, is_current, false);
            println!("AZDRIVE_KEYS_NO_OPERATOR {drive_id}");
            s.error(crate::way::problem_text(&why));
        }
        #[cfg(feature = "encryption")]
        Read::Space(space) => {
            // The person pressed Lock while the worker opened it.
            if !s.keyrings.accounts().is_open(&space) {
                wait_for_user(s, drive_id);
                return;
            }
            let slot = &mut s.slots[index];
            slot.drive = Some(std::sync::Arc::clone(space.drive.files()) as std::sync::Arc<dyn azul_storage::Drive>);
            slot.auto = Some(std::sync::Arc::clone(space.drive.files()));
            slot.space = Some(space.drive);
            opened(info, app, s, index, by_user);
        }
        #[cfg(feature = "encryption")]
        Read::NoSpace(why) => {
            if by_user {
                // "Reading the keys of ..." is answered.
                s.clear_notice();
            }
            println!("AZDRIVE_SPACE_CLOSED {drive_id}");
            // The folder in view says why, and the line of a synced drive. A poll finds it again every minute, so there is a message only
            // for a press on another drive.
            if let Some(text) = why.text().filter(|_| by_user && !is_current) {
                s.error(text.clone());
            }
            s.unlocks.did_not_open(drive_id, why);
            stopped(s, drive_id, is_current, true);
        }
        problem => {
            if by_user {
                // "Reading the keys of ..." is answered.
                s.clear_notice();
            }
            if matches!(problem, Read::Refused) {
                s.unlocks.needs_user(drive_id);
            }
            stopped(s, drive_id, is_current, !matches!(problem, Read::Refused));
            let azlin = s.slots[index].entry.azlin().is_some();
            if matches!(problem, Read::Missing) {
                s.unlocks.keys_gone(drive_id);
                // the open folder of the drive says it, with the button that helps
                if is_current {
                    if !azlin {
                        crate::actions::open_drive_form(s, Some(index));
                    }
                    crate::sync_view::say_status(s, drive_id);
                    return;
                }
            }
            // A drive token cannot be typed in: a join code from another device of the drive
            // brings it back (Add a drive), else it is added again.
            let then = if azlin {
                "azdrive-keyring-token-gone"
            } else {
                "azdrive-keyring-enter-keys"
            };
            s.error(
                Phrase::new("azdrive-keyring-cannot-open")
                    .arg("name", name.as_str())
                    .then(" ")
                    .then(Text::key(problem.problem()))
                    .then(" ")
                    .then(Text::key(then)),
            );
        }
    }
    crate::sync_view::say_status(s, drive_id);
}

/// Drive `index` has its keys, and its slot keeps them for the session: its open folder is listed, the
/// tree's nodes that waited for it, and its sync goes on.
fn opened(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    index: usize,
    by_user: bool,
) {
    let drive_id = s.slots[index].entry.id.clone();
    s.unlocks.unlocked(&drive_id);
    println!("AZDRIVE_KEYS_OPEN {drive_id}");
    if by_user {
        // "Reading the keys of ..." is answered.
        s.clear_notice();
    }
    if s.current_drive() == Some(index) {
        crate::start_listing(info, app, s, false);
    }
    let pending: Vec<crate::TreeKey> = s
        .tree
        .pending
        .iter()
        .filter(|node| node.0 == drive_id)
        .cloned()
        .collect();
    s.tree.pending.retain(|node| node.0 != drive_id);
    for node in pending {
        crate::start_tree_listing(info, app, s, node);
    }
    let synced = s
        .settings
        .synced
        .iter()
        .any(|setup| setup.drive_id == drive_id && !setup.paused);
    if synced {
        crate::sync_jobs::request_pass(info, app, s, &drive_id);
    }
    crate::suspend::go_on(info, app, s);
}

/// Drive `drive_id` did not open now: its open folder waits for nothing (`failed`: the content
/// says it could not be read; else it shows the drive locked), nor do its tree nodes.
fn stopped(s: &mut DriveState, drive_id: &str, is_current: bool, failed: bool) {
    if is_current {
        s.loading = false;
        s.listing_done = true;
        s.listing_failed = failed;
    }
    s.tree.pending.retain(|node| node.0 != drive_id);
}

/// The user's Lock: drive `drive_id`'s keys leave this window's memory and it waits for
/// Unlock; its open folder shows it locked. A transfer or sync pass running on it ends with
/// the handle it holds.
pub(crate) fn lock(s: &mut DriveState, drive_id: &str) {
    let Some(index) = s.slot_index(drive_id) else {
        return;
    };
    if !s.slots[index].entry.needs_keyring() {
        return;
    }
    #[cfg(feature = "encryption")]
    if s.slots[index].space.is_some() {
        // The account closes under them, so they stop at a place where they can go on.
        crate::suspend::pause_transfers(s, drive_id);
    }
    wipe(&mut s.slots[index]);
    #[cfg(feature = "encryption")]
    close_accounts(s);
    s.unlocks.lock(drive_id);
    println!("AZDRIVE_LOCKED {drive_id}");
    if s.current_drive() == Some(index) {
        // A scan of the folder still running is cut off; its rows go.
        s.list_cancel.store(true, Ordering::SeqCst);
        s.list_serial += 1;
        s.entries.clear();
        s.loading = false;
        s.listing_done = true;
        s.listing_failed = false;
    }
    let name = s.slots[index].entry.name.clone();
    s.info(Phrase::new("azdrive-locked").arg("name", name.as_str()));
    crate::sync_view::say_status(s, drive_id);
}

/// Every drive's keys out of memory: the window closes.
pub(crate) fn wipe_all(s: &mut DriveState) {
    for slot in &mut s.slots {
        if slot.entry.needs_keyring() {
            wipe(slot);
        }
    }
    #[cfg(feature = "encryption")]
    close_accounts(s);
}

/// Closes the accounts of which no drive is open any more, and none is being opened. An account keeps the keys of this computer in memory, and
/// the connections to its servers.
#[cfg(feature = "encryption")]
pub(crate) fn close_accounts(s: &DriveState) {
    let used = s.slots.iter().filter(|slot| slot.space.is_some() || s.unlocks.is_reading(&slot.entry.id));
    let open = used.filter_map(|slot| slot.entry.space()).map(|(account, _)| account).collect();
    s.keyrings.accounts().keep_only(&open);
}

/// A drive's keys and the handles that hold them dropped: the text is zeroed as it goes, and
/// the drive is locked until its keys are read again.
pub(crate) fn wipe(slot: &mut Slot) {
    slot.secret = None;
    slot.drive = None;
    slot.azlin = None;
    #[cfg(feature = "encryption")]
    {
        slot.auto = None;
        // It holds the keys of the space and the connection of its account.
        slot.space = None;
        // The encrypted local copies sit below the gate on the same account: ObjectCache -> RetryingDrive ->
        // the bytes -> `Arc<AzlinAccount>`, which holds the drive token and the bucket's credentials and
        // refreshes them through the keyring's lock. A Lock that left it kept the old session alive until the
        // slot was dropped (X-DELTA-STRUCT3-15).
        slot.objects = None;
    }
}

/// The status line of a synced drive that waits for Unlock.
pub(crate) const WAIT_STATUS: &str = "azdrive-sync-status-locked";

/// Whether drive `drive_id` is locked and waits for the user's Unlock.
pub(crate) fn waits_for_user(s: &DriveState, drive_id: &str) -> bool {
    s.unlocks.waits_for_user(drive_id)
        && s.slot_index(drive_id).is_some_and(|index| s.slots[index].locked())
}

// ==== The DOM ====

/// What the Unlock buttons carry.
struct UnlockRef {
    app: RefAny,
}

fn unlock_ref(app: &RefAny) -> RefAny {
    RefAny::new(UnlockRef { app: app.clone() })
}

/// Unlock / "Unlock drives": every drive that waits, in one round that may ask.
extern "C" fn on_unlock(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<UnlockRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, unlock_waiting)
}

/// "Try again": the drive in view did not open, for example because this computer was offline.
extern "C" fn on_try_again(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<UnlockRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        if let Some(index) = s.current_drive() {
            crate::unlock(info, app, s, index);
        }
    })
}

/// "Enter join code": the page of Add drive that takes one.
extern "C" fn on_enter_code(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<UnlockRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |_, _, s| crate::add_flow::open_for_code(s))
}

/// "Enter keys": the form of the drive in view.
extern "C" fn on_enter_keys(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut app) = data.downcast_ref::<UnlockRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |_, _, s| {
        if let Some(index) = s.current_drive() {
            crate::actions::open_drive_form(s, Some(index));
        }
    })
}

/// The bar over the content while drives wait for the user: which, and Unlock.
pub(crate) fn bar(s: &DriveState, app: &RefAny) -> Option<Dom> {
    let waiting: Vec<String> = s
        .unlocks
        .waiting()
        .into_iter()
        .filter(|id| waits_for_user(s, id))
        .collect();
    let (text, button) = match waiting.as_slice() {
        [] => return None,
        [one] => {
            let name = s
                .slot_index(one)
                .map(|index| s.slots[index].name())
                .unwrap_or_default();
            (
                Phrase::new("azdrive-unlock-bar-one").arg("name", name.as_str()),
                "azdrive-unlock",
            )
        }
        many => (
            Phrase::new("azdrive-unlock-bar-many").arg("count", many.len()),
            "azdrive-unlock-drives",
        ),
    };
    Some(
        Dom::create_div()
            .with_id(ids::UNLOCK_BAR)
            .with_css(
                "display: flex; flex-direction: row; align-items: center; padding: 8px 12px; \
                 background: #FFF4CE; color: #3B2E00;",
            )
            .with_child(
                Dom::create_div()
                    .with_css("flex-grow: 1; margin-right: 12px;")
                    .with_child(Dom::create_span_with_text(AzString::from(t_phrase(&text)))),
            )
            .with_child(
                Button::create(label(button))
                    .with_on_click(unlock_ref(app), on_unlock as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::UNLOCK_BUTTON),
            ),
    )
}

/// What the content shows for the open folder of a drive that waits for the user: that it is
/// locked, and Unlock.
pub(crate) fn locked_view(s: &DriveState, app: &RefAny) -> Option<Dom> {
    let index = s.current_drive()?;
    if s.unlocks.are_keys_gone(&s.slots[index].entry.id) && s.slots[index].locked() {
        let view = ShellEmptyState::create(label("azdrive-keys-gone")).with_icon(AzString::from("key_off"));
        // the keys of an Azlin drive cannot be typed in: another device of it makes a join code
        let view = if s.slots[index].entry.azlin().is_some() {
            view.with_detail(label("azdrive-keys-gone-detail"))
                .with_action_label(label("azdrive-keys-gone-enter"))
                .with_on_action(unlock_ref(app), on_enter_code as ButtonOnClickCallbackType)
        } else {
            view.with_action_label(label("azdrive-keys-gone-form"))
                .with_on_action(unlock_ref(app), on_enter_keys as ButtonOnClickCallbackType)
        };
        return Some(view.dom().with_id(ids::KEYS_GONE_VIEW));
    }
    if let Some(why) = s.unlocks.why_closed(&s.slots[index].entry.id).filter(|_| s.slots[index].locked()) {
        return Some(
            ShellEmptyState::create(label("azdrive-account-closed"))
                .with_icon(AzString::from("cloud_off"))
                .with_detail(AzString::from(t_text(why)))
                .with_action_label(label("azdrive-account-again"))
                .with_on_action(unlock_ref(app), on_try_again as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::CLOSED_VIEW),
        );
    }
    if !waits_for_user(s, &s.slots[index].entry.id) {
        return None;
    }
    Some(
        ShellEmptyState::create(label("azdrive-unlock-locked"))
            .with_icon(AzString::from("lock"))
            .with_detail(label("azdrive-unlock-locked-detail"))
            .with_action_label(label("azdrive-unlock"))
            .with_on_action(unlock_ref(app), on_unlock as ButtonOnClickCallbackType)
            .dom()
            .with_id(ids::UNLOCK_VIEW),
    )
}
