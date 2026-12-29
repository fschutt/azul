//! A drive's recovery as this computer keeps it (D51): when its recovery code was made and when
//! it was last typed back right (the setup's check, a drill), the drills' schedule, the trusted
//! contacts holding shares of the code, the other devices with the key - and the RECOVERY
//! HEALTH the drive's info panel shows from it:
//!
//! - green: two methods or more, the code checked within a year, and a code of 256 bits;
//! - yellow: one method, or the code last checked over a year ago, or a code of 128 bits (the
//!   older kind: it should be replaced);
//! - red: no checked method (a setup whose code was never typed back).
//!
//! The methods: the recovery code (once typed back right), trusted contacts (when at least two
//! of the three shares were handed over: two open the code), another device with the key, and
//! a passkey (later). DRILLS ask for the code again a week after it was made, three months
//! after, then every year; "Later" moves one a week, and they stop only when another offline
//! method exists (two printed shares) - never while the code is the only one.
//!
//! Plain data with the settings (`Settings::recovery`, `drive/view.json`), so it is tested
//! without the encryption feature; the flows are `recovery.rs`'s.

use azul_appkit::l10n::{Phrase, Text};
#[cfg(feature = "encryption")]
use azul_storage::crypto::keystate::{Read, RecoveryRecord, TokenFacts};
use serde::{Deserialize, Serialize};

/// A day in seconds.
pub const DAY: u64 = 86_400;
/// The drills: a week after the code was made, three months after it, then every year.
pub const FIRST_DRILL: u64 = 7 * DAY;
pub const SECOND_DRILL: u64 = 91 * DAY;
pub const YEARLY: u64 = 365 * DAY;
/// How far "Later" moves a drill.
pub const POSTPONE: u64 = 7 * DAY;
/// How long after the question of re-encrypting the files it is asked again, until it is done.
pub const REENCRYPT_REMIND: u64 = 7 * DAY;
/// Shares of a code that open it (of the three trusted contacts hold).
pub const SHARES_NEEDED: usize = 2;

/// A way back into a drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// The recovery code (the emergency kit).
    Code,
    /// Trusted contacts, two of three shares of the code.
    Contacts,
    /// Another device that has the drive's key.
    OtherDevice,
    /// A passkey whose PRF output wraps the drive key (designed, not built yet).
    Passkey,
}

/// The info panel's traffic light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Green,
    Yellow,
    Red,
}

/// How a trusted contact holds a share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareKind {
    /// Sealed to the contact's key, in their AzDrive.
    #[default]
    App,
    /// On paper (a QR code and its text), for someone without AzDrive.
    Printed,
}

/// A trusted contact of a drive.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrustedContact {
    /// What the owner calls them (on this computer only).
    pub name: String,
    pub kind: ShareKind,
    /// Which of the shares (1 to 3).
    pub index: u8,
    /// When it was handed over (sent, printed), seconds since 1970.
    pub handed: Option<u64>,
}

/// A share of someone else's recovery code this computer holds for them (a trusted contact's
/// side): sealed to a key of this computer's keyring.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HeldShare {
    /// The id of the key it is sealed to (the keyring entry's).
    pub key_id: String,
    /// Whose it is, in the owner's words (from inside the sealed share once it came).
    pub label: String,
    /// The sealed share's text; empty until the owner sent it.
    pub sealed: String,
    /// The id of the split it is of (public: every printed share shows it): one owner may seal the
    /// shares of several drives to the one key file they were sent. Empty before a share came.
    pub split: String,
    /// When the key was made, and when the share came (seconds since 1970).
    pub made: u64,
    pub received: Option<u64>,
}

/// The shares to answer a recovery with, as places in `held`: the newest first. After a new recovery
/// code the owner's older share opens nothing any more and bears the same words, so the one that came
/// last is the one to reach for; `true` marks it among those of one owner's words and key.
#[must_use]
pub fn answer_order(held: &[HeldShare]) -> Vec<(usize, bool)> {
    let mut order: Vec<usize> = (0..held.len()).filter(|&i| !held[i].sealed.is_empty()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((held[i].received.unwrap_or(0), i)));
    let same = |a: usize, b: usize| held[a].key_id == held[b].key_id && held[a].label == held[b].label;
    order
        .iter()
        .enumerate()
        .map(|(at, &i)| (i, !order[..at].iter().any(|&newer| same(newer, i))))
        .collect()
}

/// Keeps `share` (a share of a split, sealed to the key it names) among the `held`: in the place of the
/// same split's, which came before, or of the key that waits for its first share; else beside the
/// others. A share of another split is of another drive or of another code of the drive: it never
/// takes the place of one this computer holds, which may be all that opens its drive.
pub fn keep_held_share(held: &mut Vec<HeldShare>, share: HeldShare) {
    let same_key = |h: &HeldShare| h.key_id == share.key_id;
    let at = held
        .iter()
        .position(|h| same_key(h) && (h.sealed == share.sealed || h.split == share.split))
        .or_else(|| held.iter().position(|h| same_key(h) && h.sealed.is_empty()));
    match at {
        Some(at) => {
            let made = held[at].made;
            held[at] = HeldShare { made, ..share };
        }
        None => held.push(share),
    }
}

/// One drive's recovery.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoveryState {
    pub drive_id: String,
    /// When its recovery code was made (the setup, a rotation), seconds since 1970.
    pub code_made: Option<u64>,
    /// When the code was last typed back right (the setup's check, a drill); `None`: never.
    pub code_checked: Option<u64>,
    /// Drills passed since the code was made.
    pub drills_done: u32,
    /// "Later": the next drill waits until then.
    pub postponed_until: Option<u64>,
    /// The code's public recovery key (standard base64, what the token server holds too): a
    /// drill checks the code typed against it, offline.
    pub recovery_key: Option<String>,
    /// The code that was typed back right is the older kind, 26 characters (128 bits), which keeps
    /// about 64 bits against a quantum computer. A new code has 52 characters (256 bits). The
    /// drive is never green with an older code: its health asks for a new one.
    pub code_classic: bool,
    /// The id of the split the trusted contacts hold shares of (hex).
    pub contacts_set: Option<String>,
    pub contacts: Vec<TrustedContact>,
    /// Other devices with the drive's key, as last counted.
    pub other_devices: u32,
    /// The drills stopped (only with another offline method).
    pub drills_off: bool,
    /// The code's FINDABLE public key (no drive in it): what a computer that never had the
    /// drive looks it up by (POST /v1/recovery/lookup).
    pub findable_key: Option<String>,
    /// The drive's recovery keys at the token server, as last listed.
    pub server_keys: Vec<ServerKey>,
    /// When they were listed (seconds since 1970).
    pub keys_checked: Option<u64>,
    /// The further recovery codes (second kits) this computer added: their keys and wraps.
    pub extra_codes: Vec<ExtraCode>,
    /// Whether the token server knows the code: until it does, the code locks nothing down
    /// and finds nothing, so the health is red and no emergency kit is offered.
    pub registration: Registration,
    /// The drive held files before it was encrypted (the legacy plain drive that "Encrypt this
    /// drive" was pressed on): they move into the encryption once the sheet is done, and until
    /// the move has ended this stays - also across a restart that makes a new code for the sheet,
    /// and a kill before the move's journal has a line (AZ-K9).
    pub moves_files: bool,
    /// Since when the files wait for their re-encryption: a rotation made new keys (this time,
    /// seconds since 1970), and every file still holds the file key the old drive key wraps -
    /// whoever has that key and a copy of the data reads them - until the pass has been over all
    /// of them. `None`: nothing waits.
    pub reencrypt_due: Option<u64>,
    /// When the question of re-encrypting them was last asked (seconds since 1970).
    pub reencrypt_asked: Option<u64>,
}

/// Whether a drive's recovery code is registered at its token server.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum Registration {
    /// Not known: a code from before AzDrive kept this; the token server's list of the drive's
    /// keys tells ([`RecoveryState::keys_listed`]).
    #[default]
    Unknown,
    /// Asked for and not answered yet: the request, signed while the code was shown, sent
    /// again at every start and with the daily look.
    Pending(PendingRegistration),
    /// The token server has it (or the drive has no token server: the bucket's wrap is all).
    Registered,
    /// The token server does not have it and never will from this request: a new code is
    /// needed.
    Missing,
}

/// A recovery code's registration, made while the code was at hand: its public key, the
/// replacement's signature by the code before (none for a drive's first code) and the findable
/// key with its signature by the code's drive key. No secret: each signature allows only this
/// change, and only with a drive token.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PendingRegistration {
    pub public_key: String,
    pub replace: Option<Signed>,
    pub findable: Option<FindableSigned>,
    /// The key is set already: only the findable one is left.
    pub key_set: bool,
}

/// A request's nonce and its signature.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Signed {
    pub nonce: String,
    pub signature: String,
}

/// The findable key and its signed request.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FindableSigned {
    pub public: String,
    pub signed: Signed,
}

/// What the token server answered a registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationAnswer {
    /// Everything it asked for is there (`findable`: the findable key's public half).
    Done { findable: Option<String> },
    /// The key is set, the findable key not (`last`: it never will be with this request).
    KeySetOnly { last: bool },
    /// Nothing changed (`last`: the request is refused for good).
    NotSet { last: bool },
}

/// The registrations to send again (a start, the daily look): each drive's that is pending.
#[must_use]
pub fn registrations_to_retry(states: &[RecoveryState]) -> Vec<(String, PendingRegistration)> {
    states
        .iter()
        .filter_map(|state| match &state.registration {
            Registration::Pending(pending) => Some((state.drive_id.clone(), pending.clone())),
            _ => None,
        })
        .collect()
}

/// One of a drive's recovery keys at the token server (public halves only).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerKey {
    pub key_id: String,
    pub label: String,
    pub recovery_pubkey: String,
    pub created_at: Option<u64>,
    pub verified: bool,
}

/// A further recovery code (a second kit): its key at the token server and its wrap's file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtraCode {
    pub key_id: String,
    pub file: String,
    pub made: u64,
}

/// A recovery this computer started for a drive it never had (by the kit's lookup, or two
/// shares): the drive is handed over when its 48-hour notice ends, and "Finish" adds it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PendingRecovery {
    pub drive_id: String,
    pub token_url: String,
    /// The lockdown's end (seconds since 1970).
    pub until: Option<u64>,
    pub started: u64,
}

/// Which of a code's two keys the drive has: the drive's own (derived with its id) or the
/// findable one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeKey {
    Drive,
    Findable,
}

/// The label of a code's findable key at the token server.
pub const FINDABLE_LABEL: &str = "recovery code (finds the drive)";

/// The settings' part: each drive's recovery, and the shares held for others.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoverySettings {
    pub drives: Vec<RecoveryState>,
    pub held: Vec<HeldShare>,
    /// Recoveries of drives this computer never had, until they are finished.
    pub pending: Vec<PendingRecovery>,
}

/// What the key permit's judge asks of a drive's recovery record. A registration that was never recorded
/// (a code from before AzDrive kept the answer) is "never recorded", which a removal does not take for
/// "registered": the token server may not know the code, and a code it cannot find is no way back in
/// (X-KEYSTATE-6: the settings let it pass and the table did not; there is one answer now, the table's).
#[cfg(feature = "encryption")]
impl RecoveryRecord for RecoveryState {
    fn code_checked(&self) -> Read<u64> {
        self.code_checked.map_or(Read::Absent, Read::Found)
    }

    fn code_registered(&self) -> Read<bool> {
        match self.registration {
            Registration::Registered => Read::Found(true),
            Registration::Pending(_) | Registration::Missing => Read::Found(false),
            Registration::Unknown => Read::Absent,
        }
    }
}

impl RecoveryState {
    /// A key change or a new code is about to replace the drive's recovery wrap: the code that was
    /// typed back right is no witness any more, whatever comes of the call. The wrap may be
    /// replaced before the new code is shown or recorded, and a stop in between (a failed answer,
    /// a kill) leaves a wrap whose code nobody holds while this flag says the old paper was
    /// checked: it would pass every drill and let the drive's keys go with a removal. So the check
    /// is forgotten here, before the job starts; a code is checked again after its sheet
    /// ([`RecoveryState::setup_verified`]).
    ///
    /// The code's public key goes with it (X-DELTA-KEYS3-1): a drill compares the typed code with
    /// THAT key, offline, and a drill that passes is a check. A key that stays is a witness for a
    /// code the wrap may not hold any more - a rotation killed after its wrap was replaced left the
    /// old paper's key in the settings, the next drill passed the old paper, and once the rotation's
    /// last keyring entry was gone a removal of the drive erased the only copy of the new key. With
    /// no key the drill asks the bucket's wrap ([`crate::recovery::DrillAnswer::AskTheBucket`]),
    /// which holds the code of the key the drive has now, whatever the settings say.
    pub fn wrap_may_change(&mut self) {
        self.code_checked = None;
        self.recovery_key = None;
    }

    #[must_use]
    pub fn new(drive_id: &str) -> RecoveryState {
        RecoveryState {
            drive_id: drive_id.to_string(),
            ..RecoveryState::default()
        }
    }

    /// A new recovery code (the setup, a rotation): made `now`, not checked yet, its recovery
    /// key `recovery_key`. The drills count from it again, and the shares trusted contacts hold
    /// of the old code no longer open anything.
    pub fn code_made(&mut self, now: u64, recovery_key: Option<String>) {
        self.code_made = Some(now);
        self.code_checked = None;
        self.drills_done = 0;
        self.postponed_until = None;
        self.recovery_key = recovery_key;
        self.contacts_set = None;
        self.contacts.clear();
        self.drills_off = false;
        // a new code is of 256 bits
        self.code_classic = false;
        // a new code: the further codes' wraps went with the old key, the findable key is the
        // new code's (set by whoever registers it)
        self.extra_codes.clear();
        self.findable_key = None;
        self.registration = Registration::Unknown;
    }

    /// A key change removed every other computer and invite from the drive: the count of the
    /// other devices that hold the key (a method of getting back in, until "Count again") is
    /// none now. It stayed at what it was, and a drive whose only other way in was a computer
    /// the key change locked out showed green on the strength of that computer
    /// (X-DELTA-AZDRIVE-KEYS-27).
    pub fn keys_changed(&mut self) {
        self.other_devices = 0;
    }

    /// The drive's keys were changed on another computer and this one took the new key (a recovery
    /// with a code from there, a join): everything this record holds of the code of the key before
    /// is that key's - the code's public key, when it was made and checked (a drill compared a typed
    /// code with the old key: it passed the dead paper and refused the live code), its
    /// registration, the findable key and what the token server listed of it, the kits' wraps, the
    /// shares the trusted contacts hold, the other computers counted. What is gone is asked again -
    /// a drill with no known key asks the bucket's wrap ([`crate::recovery::DrillAnswer`]) - and no
    /// code is owed: `code_made` goes too, so that the record is not read as a setup whose sheet was
    /// never passed ([`crate::encryption::setup_unfinished`]), which would make a new code for the
    /// drive (X-DELTA-KEYS2-5).
    pub fn drive_key_changed(&mut self) {
        self.code_made = None;
        self.code_checked = None;
        self.drills_done = 0;
        self.postponed_until = None;
        self.recovery_key = None;
        self.contacts_set = None;
        self.contacts.clear();
        self.drills_off = false;
        self.extra_codes.clear();
        self.findable_key = None;
        self.server_keys.clear();
        self.keys_checked = None;
        self.registration = Registration::Unknown;
        self.keys_changed();
    }

    /// One other computer was removed from the drive: it no longer counts as a way back in. (The
    /// count can only be too low, which shows less coverage than there is, and "Count again" sets
    /// it right.)
    pub fn device_removed(&mut self) {
        self.other_devices = self.other_devices.saturating_sub(1);
    }

    /// The encryption of a drive that held files began: they move in once the sheet is done.
    pub fn files_will_move(&mut self) {
        self.moves_files = true;
    }

    /// Every plaintext file was moved (or skipped, and said so): nothing is left to move.
    pub fn files_moved(&mut self) {
        self.moves_files = false;
    }

    /// A rotation made new keys `now`: the files wait for their re-encryption. The question that
    /// follows the rotation is the first time it is asked.
    pub fn reencrypt_wanted(&mut self, now: u64) {
        self.reencrypt_due = Some(now);
        self.reencrypt_asked = Some(now);
    }

    /// The question of re-encrypting the files is asked now.
    pub fn reencrypt_questioned(&mut self, now: u64) {
        self.reencrypt_asked = Some(now);
    }

    /// The pass over every file ended: nothing waits any more.
    pub fn reencrypted(&mut self) {
        self.reencrypt_due = None;
        self.reencrypt_asked = None;
    }

    /// Whether the question of re-encrypting the files is to be asked again at `now`: files wait,
    /// and it was not asked in the last [`REENCRYPT_REMIND`] seconds. A stamp from a clock that ran
    /// ahead is stale, not recent: the question is asked.
    #[must_use]
    pub fn reencrypt_ask_due(&self, now: u64) -> bool {
        self.reencrypt_due.is_some()
            && self
                .reencrypt_asked
                .is_none_or(|asked| asked > now || now - asked >= REENCRYPT_REMIND)
    }

    /// The new code's registration is sent: pending until the token server has it.
    pub fn registration_started(&mut self, pending: PendingRegistration) {
        self.registration = Registration::Pending(pending);
    }

    /// The drive has no token server: the code is all there is, nothing to register.
    pub fn nothing_to_register(&mut self) {
        self.registration = Registration::Registered;
    }

    /// The token server's answer to the registration of the code whose key is `public_key`
    /// (an answer for an older code changes nothing).
    pub fn registration_answered(&mut self, public_key: &str, answer: RegistrationAnswer) {
        let Registration::Pending(pending) = &mut self.registration else {
            return;
        };
        if pending.public_key != public_key {
            return;
        }
        match answer {
            RegistrationAnswer::Done { findable } => {
                if findable.is_some() {
                    self.findable_key = findable;
                }
                self.registration = Registration::Registered;
            }
            // the key locks the drive down already; the health page says the kit cannot find it
            RegistrationAnswer::KeySetOnly { last: true } => {
                self.registration = Registration::Registered;
            }
            RegistrationAnswer::KeySetOnly { last: false } => pending.key_set = true,
            RegistrationAnswer::NotSet { last: true } => self.registration = Registration::Missing,
            RegistrationAnswer::NotSet { last: false } => {}
        }
    }

    /// The token server listed the drive's recovery keys (their public halves): a code whose
    /// registration was never recorded is registered when its key is among them, else missing.
    pub fn keys_listed(&mut self, public_keys: &[String]) {
        if self.registration != Registration::Unknown {
            return;
        }
        let Some(key) = self.recovery_key.as_deref() else {
            return;
        };
        self.registration = if public_keys.iter().any(|listed| listed == key) {
            Registration::Registered
        } else {
            Registration::Missing
        };
    }

    /// Whether the token server is known to lack the code (pending or missing).
    #[must_use]
    pub fn code_unregistered(&self) -> bool {
        matches!(
            self.registration,
            Registration::Pending(_) | Registration::Missing
        )
    }

    /// The setup's check passed: the code was typed back right `now`.
    pub fn setup_verified(&mut self, now: u64) {
        self.code_checked = Some(now);
    }

    /// The code that was typed back right is of 128 bits (`classic`) or of 256 bits.
    pub fn code_typed(&mut self, classic: bool) {
        self.code_classic = classic;
    }

    /// A drill passed `now` (the code typed back right): the next one comes later.
    pub fn drill_passed(&mut self, now: u64) {
        self.code_checked = Some(now);
        self.drills_done = self.drills_done.saturating_add(1);
        self.postponed_until = None;
    }

    /// When the next drill is due: a week after the code was made, three months after it, then
    /// a year after the last check - or later when it was postponed. `None` for a code never
    /// checked (it needs a new code, not a drill).
    #[must_use]
    pub fn next_drill(&self) -> Option<u64> {
        let made = self.code_made?;
        let checked = self.code_checked?;
        let due = match self.drills_done {
            0 => made.saturating_add(FIRST_DRILL),
            1 => made.saturating_add(SECOND_DRILL),
            _ => checked.saturating_add(YEARLY),
        };
        Some(self.postponed_until.map_or(due, |later| due.max(later)))
    }

    /// Whether a drill is due `now`.
    #[must_use]
    pub fn drill_due(&self, now: u64) -> bool {
        if self.drills_off && self.may_stop_drills() {
            return false;
        }
        self.next_drill().is_some_and(|due| now >= due)
    }

    /// "Later": the drill asks again a week after `now`.
    pub fn postpone(&mut self, now: u64) {
        self.postponed_until = Some(now.saturating_add(POSTPONE));
    }

    /// Shares handed over (`kind`: of that kind only).
    fn shares_handed(&self, kind: Option<ShareKind>) -> usize {
        self.contacts
            .iter()
            .filter(|c| c.handed.is_some() && kind.is_none_or(|k| c.kind == k))
            .count()
    }

    /// Methods that need no device and no account: the checked code, and enough printed
    /// shares to open it.
    #[must_use]
    pub fn offline_methods(&self) -> usize {
        usize::from(self.code_checked.is_some())
            + usize::from(self.shares_handed(Some(ShareKind::Printed)) >= SHARES_NEEDED)
    }

    /// Whether the drills may stop: not while the code is the only offline method.
    #[must_use]
    pub fn may_stop_drills(&self) -> bool {
        self.offline_methods() >= 2
    }

    /// Stops the drills when they may stop (whether they did).
    pub fn stop_drills(&mut self) -> bool {
        self.drills_off = self.may_stop_drills();
        self.drills_off
    }

    /// The drive's methods: the code once checked, trusted contacts once enough shares to
    /// open it were handed over, other devices with the key.
    #[must_use]
    pub fn methods(&self) -> Vec<Method> {
        let mut methods = Vec::new();
        if self.code_checked.is_some() && !self.code_unregistered() {
            methods.push(Method::Code);
        }
        if self.shares_handed(None) >= SHARES_NEEDED {
            methods.push(Method::Contacts);
        }
        if self.other_devices > 0 {
            methods.push(Method::OtherDevice);
        }
        methods
    }

    /// The traffic light `now` (see the module documentation).
    #[must_use]
    pub fn health(&self, now: u64) -> Health {
        let methods = self.methods();
        if methods.is_empty() || self.code_unregistered() {
            return Health::Red;
        }
        let fresh = self
            .code_checked
            .is_some_and(|at| now.saturating_sub(at) <= YEARLY);
        if methods.len() >= 2 && fresh && !self.code_classic {
            Health::Green
        } else {
            Health::Yellow
        }
    }
}

impl Health {
    /// The light as a message's argument (`azdrive-health-line`'s `$health`).
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Health::Green => "green",
            Health::Yellow => "yellow",
            Health::Red => "red",
        }
    }
}

impl Method {
    /// The method as the methods list names it (a key of the resources).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Method::Code => "azdrive-method-code",
            Method::Contacts => "azdrive-method-contacts",
            Method::OtherDevice => "azdrive-method-device",
            Method::Passkey => "azdrive-method-passkey",
        }
    }
}

/// The recovery of `drive_id`, if this computer keeps one.
#[must_use]
pub fn state_of<'a>(states: &'a [RecoveryState], drive_id: &str) -> Option<&'a RecoveryState> {
    states.iter().find(|state| state.drive_id == drive_id)
}

/// What the settings say of a drive's recovery code, as the key permit's witness: the record is asked
/// ([`RecoveryRecord`] of its [`RecoveryState`]), and a drive with no record answers "never typed back,
/// never registered". The removal asks the key permit with it ([`crate::encryption::forget_job`]); the
/// proof of a removal is no longer made from the settings' word alone.
#[cfg(feature = "encryption")]
#[must_use]
pub fn token_facts(states: &[RecoveryState], drive_id: &str) -> TokenFacts {
    match state_of(states, drive_id) {
        Some(state) => TokenFacts::of(state),
        None => TokenFacts::no_record(),
    }
}

/// Whether the settings alone would let a removal at `now` take the drive's keys: the recovery code was
/// typed back right (not after `now`) and the token server knows it. What the confirm dialog says before
/// the button is pressed; the removal itself asks the key permit when it runs, which also looks at the
/// keyring and the vault.
#[cfg(feature = "encryption")]
#[must_use]
pub fn keys_may_go(states: &[RecoveryState], drive_id: &str, now: u64) -> bool {
    token_facts(states, drive_id).refusal(now).is_none()
}

/// The recovery of `drive_id`, made when there is none.
pub fn state_mut<'a>(states: &'a mut Vec<RecoveryState>, drive_id: &str) -> &'a mut RecoveryState {
    let index = match states.iter().position(|state| state.drive_id == drive_id) {
        Some(index) => index,
        None => {
            states.push(RecoveryState::new(drive_id));
            states.len() - 1
        }
    };
    &mut states[index]
}

/// A day as the info panel writes it (UTC): `2026-10-10`.
fn day(at: u64) -> String {
    let text = azul_storage::time::iso8601(at);
    text.get(..10).unwrap_or(&text).to_string()
}

impl RecoveryState {
    /// Which key of a typed code - its drive key `drive_public` or its findable key
    /// `findable_public` - is one of the drive's keys at the token server (as last listed;
    /// before any listing, the keys this computer registered); `None`: the code is not the
    /// drive's.
    #[must_use]
    pub fn signer_for(&self, drive_public: &str, findable_public: &str) -> Option<CodeKey> {
        let (drive, findable) = if self.keys_checked.is_some() {
            let listed =
                |public: &str| self.server_keys.iter().any(|k| k.recovery_pubkey == public);
            (listed(drive_public), listed(findable_public))
        } else {
            (
                self.recovery_key.as_deref() == Some(drive_public),
                self.findable_key.as_deref() == Some(findable_public),
            )
        };
        if drive {
            Some(CodeKey::Drive)
        } else if findable {
            Some(CodeKey::Findable)
        } else {
            None
        }
    }

    /// Whether the drive's keys (as last listed) lack a findable one - one labelled so, the
    /// stored findable key, a second kit's: a computer that never had the drive cannot find it
    /// from a kit then. Nothing listed yet: nothing known (`false`).
    #[must_use]
    pub fn findable_missing(&self) -> bool {
        if self.keys_checked.is_none() {
            return false;
        }
        !self.server_keys.iter().any(|k| {
            k.label == FINDABLE_LABEL
                || self.findable_key.as_deref() == Some(k.recovery_pubkey.as_str())
                || self.extra_code(&k.key_id).is_some()
        })
    }

    /// The further recovery code whose key is `key_id`, if this computer added it.
    #[must_use]
    pub fn extra_code(&self, key_id: &str) -> Option<&ExtraCode> {
        self.extra_codes.iter().find(|code| code.key_id == key_id)
    }
}

/// The pending recovery of `drive_id`, made (or its lockdown's end updated) - one per drive.
pub fn note_pending(
    pending: &mut Vec<PendingRecovery>,
    drive_id: &str,
    token_url: &str,
    until: Option<u64>,
    now: u64,
) {
    match pending.iter_mut().find(|p| p.drive_id == drive_id) {
        Some(known) => {
            known.until = until;
            known.token_url = token_url.to_string();
        }
        None => pending.push(PendingRecovery {
            drive_id: drive_id.to_string(),
            token_url: token_url.to_string(),
            until,
            started: now,
        }),
    }
}

/// The pending recovery of `drive_id` taken off the list (it was finished, or cancelled).
pub fn forget_pending(pending: &mut Vec<PendingRecovery>, drive_id: &str) {
    pending.retain(|p| p.drive_id != drive_id);
}

/// The info panel's line: `Green: 2 methods, the code checked on 2026-10-10`, then what to do
/// when it is not green; `None` for a drive this computer keeps no recovery of.
#[must_use]
pub fn health_line(states: &[RecoveryState], drive_id: &str, now: u64) -> Option<Text> {
    let state = state_of(states, drive_id)?;
    let health = state.health(now);
    let methods = state.methods().len();
    let line = Phrase::new("azdrive-health-line")
        .arg("health", health.word())
        .arg("methods", methods)
        .arg("checked", state.code_checked.map_or_else(|| String::from("never"), day));
    let advice = match health {
        Health::Green => None,
        Health::Yellow if state.code_classic => Some("azdrive-health-older-code"),
        Health::Yellow if methods < 2 => Some("azdrive-health-add-method"),
        Health::Yellow => Some("azdrive-health-check-code"),
        Health::Red if matches!(state.registration, Registration::Pending(_)) => {
            Some("azdrive-health-not-registered")
        }
        Health::Red => Some("azdrive-health-new-code"),
    };
    Some(match advice {
        Some(advice) => line.then(" - ").then(Text::key(advice)),
        None => line.into(),
    })
}

/// What a method's row in the methods list offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodAction {
    /// Check that it still works (a drill; two contacts' shares; ...).
    Test,
    /// Set it up.
    Add,
    /// Stop counting it.
    Remove,
    /// Count again (the other devices).
    CountAgain,
}

/// A method's row in Options > Drives: whether the drive has it, what it says, what it offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodRow {
    pub method: Method,
    pub present: bool,
    pub status: Text,
    pub actions: Vec<MethodAction>,
}

/// The methods list of a drive: the code, trusted contacts, other devices, a passkey (later).
#[must_use]
pub fn methods_list(state: &RecoveryState, _now: u64) -> Vec<MethodRow> {
    let code = match state.code_checked {
        Some(at) => {
            let checked = Text::from(Phrase::new("azdrive-method-code-checked").arg("on", day(at)));
            let status = if state.drills_off && state.may_stop_drills() {
                checked.then(", ").then(Text::key("azdrive-method-code-no-checks"))
            } else {
                match state.next_drill() {
                    Some(due) => checked
                        .then(", ")
                        .then(Phrase::new("azdrive-method-code-next").arg("on", day(due))),
                    None => checked,
                }
            };
            MethodRow {
                method: Method::Code,
                present: true,
                status,
                actions: vec![MethodAction::Test],
            }
        }
        None => MethodRow {
            method: Method::Code,
            present: false,
            status: Text::key("azdrive-method-code-never"),
            actions: vec![MethodAction::Test],
        },
    };
    let handed = state.shares_handed(None);
    let total = state.contacts.len();
    let contacts = if total == 0 {
        MethodRow {
            method: Method::Contacts,
            present: false,
            status: Text::key("azdrive-method-contacts-none"),
            actions: vec![MethodAction::Add],
        }
    } else {
        let names: Vec<&str> = state.contacts.iter().map(|c| c.name.as_str()).collect();
        let enough = handed >= SHARES_NEEDED;
        MethodRow {
            method: Method::Contacts,
            present: enough,
            status: Phrase::new(if enough {
                "azdrive-method-contacts-handed"
            } else {
                "azdrive-method-contacts-too-few"
            })
            .arg("handed", handed)
            .arg("total", total)
            .arg("names", names.join(", "))
            .into(),
            actions: if enough {
                vec![MethodAction::Test, MethodAction::Remove]
            } else {
                vec![MethodAction::Remove]
            },
        }
    };
    let devices = MethodRow {
        method: Method::OtherDevice,
        present: state.other_devices > 0,
        status: Phrase::new("azdrive-method-devices")
            .arg("count", state.other_devices)
            .into(),
        actions: vec![MethodAction::CountAgain, MethodAction::Add],
    };
    let passkey = MethodRow {
        method: Method::Passkey,
        present: false,
        status: Text::key("azdrive-method-passkey-later"),
        actions: Vec::new(),
    };
    vec![code, contacts, devices, passkey]
}

/// The warning over the list when the drive has fewer than two methods (a key).
#[must_use]
pub fn methods_warning(state: &RecoveryState) -> Option<&'static str> {
    (state.methods().len() < 2).then_some("azdrive-methods-warning")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` in English.
    fn said(text: &Text) -> String {
        let _words = crate::l10n::in_english();
        azul_appkit::l10n::t_text(text)
    }

    const NOW: u64 = 1_790_000_000;

    /// A drive whose code was made at `NOW` and typed back at once (the setup's check).
    fn checked() -> RecoveryState {
        let mut state = RecoveryState::new("d_1");
        state.code_made(NOW, Some(String::from("key")));
        state.setup_verified(NOW);
        state
    }

    fn contact(name: &str, index: u8, kind: ShareKind) -> TrustedContact {
        TrustedContact {
            name: name.to_string(),
            kind,
            index,
            handed: Some(NOW),
        }
    }

    /// K6, LANE-AZ-2: "Remove drive" takes the drive's keys, and the paid months kept beside them,
    /// off the computer only with the evidence that its recovery code was typed back right once;
    /// before that they are the only way into the drive. A check stamped after `now` is none.
    #[cfg(feature = "encryption")]
    #[test]
    fn lane_az_2_a_removed_drives_keys_go_only_once_its_recovery_code_was_checked() {
        let never_made: Vec<RecoveryState> = Vec::new();
        assert!(
            !keys_may_go(&never_made, "d_1", NOW),
            "no record: keep the keys"
        );
        let mut made = RecoveryState::new("d_1");
        made.code_made(NOW, Some(String::from("key")));
        assert!(!keys_may_go(&[made], "d_1", NOW), "a code never typed back");
        let mut states = vec![checked(), RecoveryState::new("d_2")];
        states[0].registration = Registration::Registered;
        assert!(keys_may_go(&states, "d_1", NOW), "typed back at the setup");
        assert!(
            !keys_may_go(&states, "d_2", NOW),
            "another drive's state says nothing"
        );
        assert!(
            !keys_may_go(&states, "d_1", NOW - 1),
            "a check from the future is stale, not proof"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-8, X-KEYSTATE-6: a code the token server does not know (the registration is
    /// pending or missing, or was never recorded) is no method - the health is red - and so no evidence
    /// for a removal: the removal dropped the signed pending requests, which cannot be made again without
    /// the code. A registration that was never recorded used to pass here and not in the key permit's
    /// table; the settings answer what the table answers.
    #[cfg(feature = "encryption")]
    #[test]
    fn x_delta_azdrive_keys_8_a_code_the_token_server_does_not_know_is_no_proof_for_a_removal() {
        let mut state = checked();
        assert_eq!(state.registration, Registration::Unknown);
        assert!(
            !keys_may_go(&[state.clone()], "d_1", NOW),
            "registration never recorded: the token server may not know the code"
        );
        state.registration = Registration::Pending(PendingRegistration::default());
        assert!(state.code_unregistered());
        assert!(
            !keys_may_go(&[state.clone()], "d_1", NOW),
            "pending: the health is red, the proof must not be there"
        );
        state.registration = Registration::Missing;
        assert!(!keys_may_go(&[state.clone()], "d_1", NOW));
        state.registration = Registration::Registered;
        assert!(keys_may_go(&[state], "d_1", NOW));
    }

    /// X-DELTA-AZDRIVE-KEYS-2 and -7: a rotation is about to replace the recovery wrap. The code
    /// typed back right is no witness from then on (it would pass every drill and let a removal
    /// delete the keys after a rotation that stopped with the wrap replaced and the new code never
    /// seen): the check is forgotten when the job starts, and the proof with it.
    #[cfg(feature = "encryption")]
    #[test]
    fn x_delta_azdrive_keys_2_a_rotation_forgets_the_check_of_the_code_it_may_replace() {
        let mut state = checked();
        state.registration = Registration::Registered;
        assert!(keys_may_go(&[state.clone()], "d_1", NOW));
        assert_eq!(state.health(NOW), Health::Yellow, "one method: the code");
        state.recovery_key = Some(String::from("key of the code that was checked"));
        state.wrap_may_change();
        assert_eq!(state.code_checked, None);
        // X-DELTA-KEYS3-1: and the key the drill compares a typed code with.
        assert_eq!(state.recovery_key, None);
        assert!(!keys_may_go(&[state.clone()], "d_1", NOW));
        assert_eq!(state.health(NOW), Health::Red, "no checked method any more");
        // The code was made and is not checked: that is the state `setup_unfinished` reads as a
        // drive whose new code is to be made and shown (a stop after the wrap was replaced).
        assert!(state.code_made.is_some() && state.code_checked.is_none());
    }

    #[test]
    fn drills_come_a_week_then_three_months_then_every_year_after_the_code_is_made() {
        let mut state = checked();
        assert_eq!(state.next_drill(), Some(NOW + 7 * DAY));
        assert!(!state.drill_due(NOW + 7 * DAY - 1));
        assert!(state.drill_due(NOW + 7 * DAY));
        state.drill_passed(NOW + 8 * DAY);
        assert_eq!(
            state.next_drill(),
            Some(NOW + 91 * DAY),
            "three months after the code"
        );
        state.drill_passed(NOW + 92 * DAY);
        assert_eq!(
            state.next_drill(),
            Some(NOW + 92 * DAY + 365 * DAY),
            "then a year"
        );
        state.drill_passed(NOW + 500 * DAY);
        assert_eq!(state.next_drill(), Some(NOW + 500 * DAY + 365 * DAY));
        assert_eq!(state.code_checked, Some(NOW + 500 * DAY));
    }

    #[test]
    fn a_drill_is_postponed_but_not_stopped_while_the_code_is_the_only_offline_method() {
        let mut state = checked();
        let due = NOW + 7 * DAY;
        state.postpone(due);
        assert!(!state.drill_due(due), "later");
        assert!(
            state.drill_due(due + POSTPONE),
            "a week later it asks again"
        );
        assert!(
            !state.may_stop_drills(),
            "the code is the only offline method"
        );
        assert!(!state.stop_drills());
        assert!(state.drill_due(due + POSTPONE));
        state.contacts = vec![
            contact("Ada", 1, ShareKind::App),
            contact("Grace", 2, ShareKind::App),
        ];
        assert!(!state.may_stop_drills(), "shares in apps are not offline");
        state.contacts = vec![
            contact("Ada", 1, ShareKind::Printed),
            contact("Grace", 2, ShareKind::Printed),
        ];
        assert!(
            state.may_stop_drills(),
            "two printed shares are an offline method too"
        );
        assert!(state.stop_drills());
        assert!(!state.drill_due(due + 400 * DAY));
    }

    #[test]
    fn recovery_health_is_green_with_two_methods_and_the_code_checked_within_a_year() {
        let mut state = checked();
        state.other_devices = 1;
        assert_eq!(state.methods(), vec![Method::Code, Method::OtherDevice]);
        assert_eq!(state.health(NOW + 365 * DAY), Health::Green);
        let mut contacts = checked();
        contacts.contacts = vec![
            contact("Ada", 1, ShareKind::App),
            contact("Grace", 2, ShareKind::Printed),
            contact("Linus", 3, ShareKind::App),
        ];
        assert_eq!(contacts.methods(), vec![Method::Code, Method::Contacts]);
        assert_eq!(contacts.health(NOW), Health::Green);
    }

    /// CRYPTO-14: a code of 128 bits keeps about 64 bits against a quantum computer. A drive whose
    /// checked code is that kind is never green, and its advice is a new code.
    #[test]
    fn a_code_of_128_bits_keeps_the_drive_yellow_and_asks_for_a_new_code() {
        let mut state = checked();
        state.other_devices = 1;
        assert_eq!(state.health(NOW), Health::Green);
        state.code_typed(true);
        assert!(state.code_classic);
        assert_eq!(state.health(NOW), Health::Yellow, "two methods, checked, but the older code");
        assert_eq!(state.methods().len(), 2, "the methods are as they were");
        let line = said(&health_line(&[state.clone()], "d_1", NOW).expect("a line"));
        assert!(line.starts_with("Partly secured") && line.contains("the older, shorter kind"), "{line}");
        // a drive with one method says the older code first
        state.other_devices = 0;
        let line = said(&health_line(&[state.clone()], "d_1", NOW).expect("a line"));
        assert!(line.contains("the older, shorter kind"), "{line}");
        // a code typed back that has 256 bits clears it
        state.code_typed(false);
        state.other_devices = 1;
        assert_eq!(state.health(NOW), Health::Green);
    }

    #[test]
    fn a_new_code_clears_the_older_kind_and_a_record_from_before_reads_as_not_older() {
        let mut state = checked();
        state.code_typed(true);
        state.code_made(NOW + DAY, Some(String::from("new key")));
        assert!(!state.code_classic, "a new code has 256 bits");
        let old: RecoveryState =
            serde_json::from_str(r#"{"drive_id":"d_1","code_made":1,"code_checked":2}"#).unwrap();
        assert!(!old.code_classic, "a record without the field says nothing of the kind");
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("code_classic"), "{json}");
    }

    /// X-DELTA-AZDRIVE-KEYS-27: the count of the other devices that hold the key was set only by
    /// "Count again". A key change removes every other computer and invite, and "Remove device" one:
    /// the stale count kept a drive green on the strength of a computer that can no longer sign in.
    #[test]
    fn x_delta_azdrive_keys_27_a_key_change_and_a_removed_device_take_the_other_devices_out_of_the_count(
    ) {
        let mut state = checked();
        state.other_devices = 2;
        assert_eq!(state.health(NOW), Health::Green, "two methods");
        // one is removed: one is left, still a method
        state.device_removed();
        assert_eq!(state.other_devices, 1);
        assert_eq!(state.methods(), vec![Method::Code, Method::OtherDevice]);
        // the key change removes all of them, and makes a new code (checked again after its sheet)
        state.keys_changed();
        state.code_made(NOW + DAY, Some(String::from("new key")));
        state.setup_verified(NOW + DAY);
        assert_eq!(state.other_devices, 0);
        assert_eq!(
            state.methods(),
            vec![Method::Code],
            "the paper code is the one way back in"
        );
        assert_eq!(
            state.health(NOW + 2 * DAY),
            Health::Yellow,
            "one method: not green on the strength of a computer the key change locked out"
        );
        // the count never goes below none
        state.device_removed();
        assert_eq!(state.other_devices, 0);
    }

    #[test]
    fn recovery_health_is_yellow_with_one_method_or_an_old_check() {
        let state = checked();
        assert_eq!(state.methods(), vec![Method::Code]);
        assert_eq!(state.health(NOW), Health::Yellow, "one method");
        let mut old = checked();
        old.other_devices = 2;
        assert_eq!(
            old.health(NOW + 366 * DAY),
            Health::Yellow,
            "checked over a year ago"
        );
        let mut one_share = checked();
        one_share.other_devices = 1;
        one_share.contacts = vec![contact("Ada", 1, ShareKind::App)];
        assert_eq!(
            one_share.methods(),
            vec![Method::Code, Method::OtherDevice],
            "one share opens nothing"
        );
    }

    #[test]
    fn recovery_health_is_red_without_a_checked_method_and_an_unchecked_code_has_no_drills() {
        let mut state = RecoveryState::new("d_1");
        state.code_made(NOW, None);
        assert!(state.methods().is_empty(), "the setup did not finish");
        assert_eq!(state.health(NOW), Health::Red);
        assert_eq!(state.next_drill(), None, "it needs a new code, not a drill");
        assert!(
            health_line(&[], "d_1", NOW).is_none(),
            "a drive without a state"
        );
        let line = said(&health_line(&[state], "d_1", NOW).unwrap());
        assert!(line.starts_with("Not secured"), "{line}");
    }

    #[test]
    fn a_new_code_starts_the_drills_again_and_its_old_shares_no_longer_count() {
        let mut state = checked();
        state.contacts = vec![
            contact("Ada", 1, ShareKind::App),
            contact("Grace", 2, ShareKind::App),
        ];
        state.contacts_set = Some(String::from("0a0b0c0d"));
        state.drill_passed(NOW + 8 * DAY);
        state.code_made(NOW + 9 * DAY, Some(String::from("new key")));
        assert_eq!(state.code_checked, None);
        assert_eq!(state.drills_done, 0);
        assert!(state.contacts.is_empty() && state.contacts_set.is_none());
        assert_eq!(state.recovery_key.as_deref(), Some("new key"));
        state.setup_verified(NOW + 9 * DAY);
        assert_eq!(state.next_drill(), Some(NOW + 16 * DAY));
    }

    #[test]
    fn the_methods_list_shows_each_method_what_it_offers_and_warns_below_two() {
        let mut state = checked();
        let rows = methods_list(&state, NOW);
        assert_eq!(
            rows.iter().map(|row| row.method).collect::<Vec<_>>(),
            [
                Method::Code,
                Method::Contacts,
                Method::OtherDevice,
                Method::Passkey
            ]
        );
        assert!(rows[0].present, "{:?}", rows[0]);
        assert!(said(&rows[0].status).contains("Checked on"), "{}", rows[0].status);
        assert!(said(&rows[0].status).contains("next check"), "{}", rows[0].status);
        assert_eq!(rows[0].actions, [MethodAction::Test]);
        assert!(!rows[1].present);
        assert_eq!(rows[1].actions, [MethodAction::Add]);
        assert!(!rows[2].present);
        assert_eq!(
            rows[2].actions,
            [MethodAction::CountAgain, MethodAction::Add]
        );
        assert!(!rows[3].present && rows[3].actions.is_empty());
        assert!(said(&rows[3].status).contains("Not available yet"), "{}", rows[3].status);
        assert!(methods_warning(&state).is_some(), "one method");

        state.contacts = vec![
            contact("Ada", 1, ShareKind::App),
            contact("Grace", 2, ShareKind::Printed),
            TrustedContact {
                handed: None,
                ..contact("Linus", 3, ShareKind::App)
            },
        ];
        let rows = methods_list(&state, NOW);
        assert!(rows[1].present);
        assert!(said(&rows[1].status).contains("2 of 3"), "{}", rows[1].status);
        assert_eq!(rows[1].actions, [MethodAction::Test, MethodAction::Remove]);
        assert!(methods_warning(&state).is_none(), "two methods");

        state.contacts.truncate(1);
        let rows = methods_list(&state, NOW);
        assert!(!rows[1].present, "one share opens nothing");
        assert_eq!(rows[1].actions, [MethodAction::Remove]);

        state.other_devices = 2;
        let rows = methods_list(&state, NOW);
        assert!(
            rows[2].present && said(&rows[2].status).contains('2'),
            "{}",
            rows[2].status
        );

        let mut unchecked = RecoveryState::new("d_1");
        unchecked.code_made(NOW, None);
        let rows = methods_list(&unchecked, NOW);
        assert!(!rows[0].present);
        assert!(
            said(&rows[0].status).contains("another recovery code"),
            "{}",
            rows[0].status
        );
    }

    fn server_key(key_id: &str, label: &str, public: &str) -> ServerKey {
        ServerKey {
            key_id: key_id.to_string(),
            label: label.to_string(),
            recovery_pubkey: public.to_string(),
            created_at: Some(NOW),
            verified: true,
        }
    }

    #[test]
    fn a_typed_code_signs_with_whichever_of_its_two_keys_the_drive_has() {
        let mut state = checked();
        // Before any listing: the keys this computer registered.
        state.recovery_key = Some(String::from("DRIVE="));
        state.findable_key = Some(String::from("FIND="));
        assert_eq!(state.signer_for("DRIVE=", "FIND="), Some(CodeKey::Drive));
        assert_eq!(state.signer_for("OTHER=", "ELSE="), None);
        // Listed: the token server's keys decide.
        state.server_keys = vec![server_key("rk_2", FINDABLE_LABEL, "FIND=")];
        state.keys_checked = Some(NOW);
        assert_eq!(state.signer_for("DRIVE=", "FIND="), Some(CodeKey::Findable));
        state
            .server_keys
            .push(server_key("rk_1", "recovery code", "DRIVE="));
        assert_eq!(
            state.signer_for("DRIVE=", "FIND="),
            Some(CodeKey::Drive),
            "the drive's first"
        );
        // A second kit's key alone (only its findable key is registered).
        assert_eq!(
            state.signer_for("KIT2DRIVE=", "KIT2="),
            None,
            "not listed yet"
        );
        state
            .server_keys
            .push(server_key("rk_3", "second kit", "KIT2="));
        assert_eq!(
            state.signer_for("KIT2DRIVE=", "KIT2="),
            Some(CodeKey::Findable)
        );
    }

    #[test]
    fn a_drive_without_a_findable_key_cannot_be_found_from_its_kit() {
        let mut state = checked();
        assert!(!state.findable_missing(), "not listed yet: nothing known");
        state.server_keys = vec![server_key("rk_legacy", "recovery code", "DRIVE=")];
        state.keys_checked = Some(NOW);
        assert!(state.findable_missing());
        state
            .server_keys
            .push(server_key("rk_2", FINDABLE_LABEL, "FIND="));
        assert!(!state.findable_missing());
        state.server_keys = vec![server_key("rk_3", "second kit", "KIT2=")];
        state.findable_key = Some(String::from("KIT2="));
        assert!(
            !state.findable_missing(),
            "the stored findable key is listed"
        );
    }

    #[test]
    fn further_codes_and_pending_recoveries_are_kept_by_their_ids() {
        let mut state = checked();
        state.extra_codes.push(ExtraCode {
            key_id: String::from("rk_3"),
            file: String::from(".azlin/keys/recovery-0011223344556677.key"),
            made: NOW,
        });
        assert_eq!(
            state.extra_code("rk_3").map(|c| c.file.as_str()),
            Some(".azlin/keys/recovery-0011223344556677.key")
        );
        assert!(state.extra_code("rk_1").is_none());
        let mut pending = Vec::new();
        note_pending(
            &mut pending,
            "d_9",
            "http://127.0.0.1:1",
            Some(NOW + 48 * 3600),
            NOW,
        );
        note_pending(
            &mut pending,
            "d_9",
            "http://127.0.0.1:1",
            Some(NOW + 49 * 3600),
            NOW + 60,
        );
        assert_eq!(pending.len(), 1, "one per drive");
        assert_eq!(pending[0].until, Some(NOW + 49 * 3600));
        assert_eq!(pending[0].started, NOW, "started when it started");
        note_pending(&mut pending, "d_8", "http://127.0.0.1:1", None, NOW);
        forget_pending(&mut pending, "d_9");
        assert_eq!(
            pending
                .iter()
                .map(|p| p.drive_id.as_str())
                .collect::<Vec<_>>(),
            ["d_8"]
        );
        // A new code (a rotation) drops the further codes: their wraps went with it.
        state.code_made(NOW + 100, Some(String::from("NEW=")));
        assert!(state.extra_codes.is_empty() && state.findable_key.is_none());
    }

    #[test]
    fn each_drives_recovery_lives_in_the_settings_file() {
        let mut settings = crate::model::Settings::default();
        let state = state_mut(&mut settings.recovery.drives, "d_1");
        state.code_made(NOW, Some(String::from("key")));
        state.setup_verified(NOW);
        state_mut(&mut settings.recovery.drives, "d_2").other_devices = 3;
        assert_eq!(settings.recovery.drives.len(), 2);
        assert_eq!(
            state_mut(&mut settings.recovery.drives, "d_1").code_checked,
            Some(NOW)
        );
        let back = crate::model::Settings::from_json(&settings.to_json());
        assert_eq!(back.recovery, settings.recovery);
        assert_eq!(
            state_of(&back.recovery.drives, "d_2").map(|s| s.other_devices),
            Some(3)
        );
        let old = crate::model::Settings::from_json(r#"{"show_hidden": true}"#);
        assert!(
            old.show_hidden && old.recovery.drives.is_empty(),
            "a file from before"
        );
    }

    /// A registration signed while the code `key` was shown: the key replaced (signed by the
    /// code before) and the findable key added.
    fn pending(key: &str) -> PendingRegistration {
        PendingRegistration {
            public_key: key.to_string(),
            replace: Some(Signed {
                nonce: String::from("n1"),
                signature: String::from("s1"),
            }),
            findable: Some(FindableSigned {
                public: String::from("findable"),
                signed: Signed {
                    nonce: String::from("n2"),
                    signature: String::from("s2"),
                },
            }),
            key_set: false,
        }
    }

    #[test]
    fn a_failed_registration_is_kept_as_not_registered_and_asked_again_at_the_next_start() {
        let mut settings = crate::model::Settings::default();
        let state = state_mut(&mut settings.recovery.drives, "d_1");
        state.code_made(NOW, Some(String::from("key")));
        state.setup_verified(NOW);
        state.registration_started(pending("key"));
        state.registration_answered("key", RegistrationAnswer::NotSet { last: false });
        assert!(matches!(state.registration, Registration::Pending(_)));
        assert_eq!(state.health(NOW), Health::Red, "red until the server knows the code");
        assert!(!state.methods().contains(&Method::Code));
        // the settings file keeps it: the next start finds the request and sends it again
        let back = crate::model::Settings::from_json(&settings.to_json());
        let retry = registrations_to_retry(&back.recovery.drives);
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].0, "d_1");
        assert_eq!(retry[0].1, pending("key"));
    }

    #[test]
    fn a_registration_ends_registered_only_when_both_keys_are_at_the_token_server() {
        let mut state = checked();
        state.registration_started(pending("key"));
        state.registration_answered("key", RegistrationAnswer::KeySetOnly { last: false });
        let Registration::Pending(left) = &state.registration else {
            panic!("the findable key is still asked for: {:?}", state.registration);
        };
        assert!(left.key_set, "the set key is not sent again");
        // an answer for an older code changes nothing
        state.registration_answered("old", RegistrationAnswer::Done { findable: None });
        assert!(matches!(state.registration, Registration::Pending(_)));
        state.registration_answered(
            "key",
            RegistrationAnswer::Done {
                findable: Some(String::from("findable")),
            },
        );
        assert_eq!(state.registration, Registration::Registered);
        assert_eq!(state.findable_key.as_deref(), Some("findable"));
        assert!(registrations_to_retry(std::slice::from_ref(&state)).is_empty());
        assert_ne!(state.health(NOW), Health::Red);
    }

    #[test]
    fn a_refused_registration_needs_a_new_code_and_an_old_code_is_checked_against_the_server() {
        let mut state = checked();
        state.registration_started(pending("key"));
        state.registration_answered("key", RegistrationAnswer::NotSet { last: true });
        assert_eq!(state.registration, Registration::Missing);
        assert_eq!(state.health(NOW), Health::Red);
        assert!(registrations_to_retry(std::slice::from_ref(&state)).is_empty());
        // a code from before the registration was kept: the server's list tells
        let mut old = checked();
        assert_eq!(old.registration, Registration::Unknown);
        assert_ne!(old.health(NOW), Health::Red, "not red before the server was asked");
        old.keys_listed(&[String::from("other")]);
        assert_eq!(old.registration, Registration::Missing);
        let mut known = checked();
        known.keys_listed(&[String::from("key")]);
        assert_eq!(known.registration, Registration::Registered);
    }

    /// AZ-K18: after a rotation "Later" on "Re-encrypt every file?" left nothing that remembered:
    /// the files kept their old file keys for ever. Now a rotation marks them as waiting, the
    /// question comes back every week (also after a restart: the stamps are the settings'), a
    /// stamp from a clock that ran ahead does not silence it, and the finished pass ends it.
    #[test]
    fn az_k18_the_files_a_rotation_left_wait_and_the_question_comes_back_until_the_pass_is_done() {
        let mut state = RecoveryState::new("d_1");
        assert!(
            !state.reencrypt_ask_due(NOW),
            "nothing waits before a rotation"
        );

        state.reencrypt_wanted(NOW);
        assert_eq!(state.reencrypt_due, Some(NOW));
        assert!(
            !state.reencrypt_ask_due(NOW),
            "the rotation's own question was the first"
        );
        assert!(!state.reencrypt_ask_due(NOW + REENCRYPT_REMIND - 1));
        assert!(
            state.reencrypt_ask_due(NOW + REENCRYPT_REMIND),
            "a week later it is asked again"
        );

        state.reencrypt_questioned(NOW + REENCRYPT_REMIND);
        assert!(
            !state.reencrypt_ask_due(NOW + REENCRYPT_REMIND + DAY),
            "and not again at once"
        );
        assert!(state.reencrypt_ask_due(NOW + 2 * REENCRYPT_REMIND));
        assert!(
            state.reencrypt_ask_due(NOW),
            "a question stamped after now is from a clock that ran ahead: stale, asked again"
        );

        // It survives the settings file: the stamps are plain data.
        let kept: RecoveryState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(kept.reencrypt_due, Some(NOW));
        assert!(kept.reencrypt_ask_due(NOW + 2 * REENCRYPT_REMIND));
        // A file from before the field existed reads as nothing waiting.
        let old: RecoveryState = serde_json::from_str(r#"{"drive_id": "d_1"}"#).unwrap();
        assert!(old.reencrypt_due.is_none() && !old.reencrypt_ask_due(NOW));

        state.reencrypted();
        assert!(
            !state.reencrypt_ask_due(NOW + 100 * REENCRYPT_REMIND),
            "the pass ended it"
        );
        // A new rotation starts it again.
        state.reencrypt_wanted(NOW + 5 * DAY);
        assert!(state.reencrypt_due.is_some());
    }

    /// AZ-K9: a plain drive whose encryption was begun and stopped (a kill during the sheet, or
    /// during the move) left its plaintext files in the bucket, invisible in the encrypted view:
    /// the restart's new sheet was built as a new drive's ("nothing to move") and nothing resumed
    /// the move. The mark says the files still have to move; it survives a new code (a restart
    /// during the sheet) and the settings file, and only the move's end clears it.
    #[test]
    fn az_k9_the_mark_that_files_still_move_survives_a_new_code_and_a_restart() {
        let mut state = RecoveryState::new("d_1");
        assert!(
            !state.moves_files,
            "a drive made encrypted has nothing to move"
        );
        state.code_made(NOW, Some(String::from("key")));
        assert!(!state.moves_files);

        state.files_will_move();
        // A restart during the sheet makes a new code: the mark stays.
        state.code_made(NOW + 60, Some(String::from("key2")));
        assert!(state.moves_files, "a new code does not forget the files");
        let kept: RecoveryState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert!(kept.moves_files, "the settings file keeps it");
        let old: RecoveryState = serde_json::from_str(r#"{"drive_id": "d_1"}"#).unwrap();
        assert!(
            !old.moves_files,
            "a file from before the field has nothing to move"
        );

        state.files_moved();
        assert!(!state.moves_files, "the move's end clears it");
    }
}

#[cfg(test)]
#[path = "recovery_health_test.rs"]
mod recovery_health_test;
