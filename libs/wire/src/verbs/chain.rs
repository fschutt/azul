//! The two signed logs, the team log of an account and the chain of each space: `team_log_append`, `team_log_get`, `space_create`, `space_key_rotate`,
//! `space_history_set`, `space_chain_get`, `grant_set`, `grant_revoke`, the wrapped keys that go with their entries, `space_key_get`, and
//! those that come later, `keys_add`.
//!
//! What an entry says stands in its signed bytes, and `azlin_teamlog` and `azlin_spaces` read them. Nothing of it is said a second time in a
//! header, because then the two could differ.

use std::collections::BTreeSet;

use azlin_chain::{Signed, SignedEnds, SpaceHead, TeamHead};
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{AccountId, LeaderTime, MemberId, SpaceId, UserGroupId};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{Again, Cosigner, PasskeyProof, Place, RequestId, Voucher},
    limits::{
        COSIGNERS_MOST, DAMAGED_MOST, ENVELOPES_MOST, FIRST_CHANGE_MOST, GUESTS_MOST,
        LOG_ENDS_BODY_MOST, PROOF_MOST, TEAM_CHANGE_ENTRIES_MOST,
    },
    question::{Answer, Ask},
    values::{
        EntryCount, Envelope, List, Rows, SealedNames, SealedNote, Setting, Signatures,
        SpaceEntryBytes, TeamEntryBytes,
    },
    verbs::data::{paired, Rest},
};

// ---- entries ----

header! {
    /// An entry of the chain of a space.
    SpaceEntry {
        /// What `signatures` and `cosigners` sign.
        1 must entry: SpaceEntryBytes,
        2 must signatures: Signatures,
        3 must cosigners: List<Cosigner, 0, COSIGNERS_MOST>,
        /// The passkeys, for an entry that needs a person at the keyboard, such as a lock that nobody can take back.
        4 must passkeys: List<PasskeyProof, 0, COSIGNERS_MOST>,
    }
}

header! {
    /// An entry of the team log.
    TeamEntry {
        /// What `signatures` and `cosigners` sign.
        1 must entry: TeamEntryBytes,
        2 must signatures: Signatures,
        3 must cosigners: List<Cosigner, 0, COSIGNERS_MOST>,
        /// The passkeys, for an entry that needs them. Each signs the hash of `entry`.
        4 must passkeys: List<PasskeyProof, 0, COSIGNERS_MOST>,
        /// The names in the entry, for the members only. The hash of `entry` is bound into the seal.
        5 must names: Setting<SealedNames>,
    }
}

// ---- wrapped keys ----

words! {
    /// Which key is wrapped, and to whom. The answer to `space_key_get` goes by the order of these numbers. The number 8 stays free: it was the key of a
    /// file request, which comes with its proof now ([`KeysOf::Request`]).
    WrapKind {
        /// The key of a person, wrapped to one of his devices.
        1 MemberKey,
        /// The key of a group, wrapped to a member.
        2 GroupKey,
        /// The key of a space, wrapped to a member or to a group.
        3 SpaceKey,
        /// The key of a managed member, wrapped to the recovery key of the company.
        4 Escrow,
        /// The older key of a space or of a person, wrapped to the next one of the same.
        5 Older,
        /// The key of the names in the team log, wrapped to a member.
        6 Names,
        /// The key of a person, wrapped to one of his ways back: his printed code, or his contacts.
        7 Recovery,
    }
}

choice! {
    /// Whose key it is.
    #[derive(Copy, PartialOrd, Ord)]
    KeyOf {
        1 Member { member: MemberId },
        2 Group { group: UserGroupId },
        3 Space { space: SpaceId },
        /// The key of the names in the team log.
        4 Names,
    }
}

header! {
    /// One wrapped key.
    WrappedKey {
        1 must kind: WrapKind,
        /// Which key, by its number. A key whose number no signed entry names is refused by every device.
        2 must epoch: Epoch,
        /// The key to which it is wrapped.
        3 must recipient: KeyId,
        /// Whose key. The number and the recipient do not say it. Example: Bob is in two groups, both get key 7 in one change, and both are wrapped to him.
        /// Nobody signs this field, so the node compares it with the entries that the wrap came with.
        4 must of: KeyOf,
        5 must envelope: Envelope,
    }
}

impl WrapKind {
    /// Whether a key of this kind can belong to `of`. Nobody signs `of`: a key of a space that says it is Anna's would be kept as one of hers, and
    /// whoever looks for the key of the space would not find it.
    fn fits(self, of: KeyOf) -> bool {
        match self {
            WrapKind::MemberKey | WrapKind::Escrow | WrapKind::Recovery => {
                matches!(of, KeyOf::Member { .. })
            }
            WrapKind::GroupKey => matches!(of, KeyOf::Group { .. }),
            WrapKind::SpaceKey => matches!(of, KeyOf::Space { .. }),
            WrapKind::Older => matches!(of, KeyOf::Member { .. } | KeyOf::Space { .. }),
            WrapKind::Names => matches!(of, KeyOf::Names),
        }
    }
}

/// The one rule for the wraps that a change brings: the kind of each fits to whose key it is, and no wrap is there twice. Of two wraps of one key to
/// one recipient the server would keep one, and the sender would not know which.
fn wraps_once(keys: &[WrappedKey]) -> Result<(), Bad> {
    places_once(keys.iter().map(WrappedKey::at))
}

/// The same rule for the places alone.
fn places_once(wraps: impl Iterator<Item = WrapAt>) -> Result<(), Bad> {
    let mut places = BTreeSet::new();
    for wrap in wraps {
        if !wrap.place.kind.fits(wrap.of) {
            return Err(Bad::NotAllowed { field: "of" });
        }
        if !places.insert(wrap) {
            return Err(Bad::NotAllowed { field: "keys" });
        }
    }
    Ok(())
}

// ---- the answers that these verbs have together ----

header! {
    /// The entry stands in its list. The one before it could not have been another: otherwise the answer is `conflict` with
    /// [`crate::refuse::Lost::Entry`]. Of several entries in one [`TeamChange`] it is the last one.
    EntryAdded {
        1 must seq: ChainSeq,
        2 must hash: Hash48,
        3 must time: LeaderTime,
        /// `Already` when the same bytes stood at this place before.
        4 must again: Again,
    }
}

impl Answer for EntryAdded {}

header! {
    /// One entry of the team log, as the metadata group took it.
    TeamRow {
        1 must seq: ChainSeq,
        2 must time: LeaderTime,
        3 must entry: TeamEntry,
    }
}

header! {
    /// One entry of the chain of a space, as the metadata group took it.
    SpaceRow {
        1 must seq: ChainSeq,
        2 must time: LeaderTime,
        3 must entry: SpaceEntry,
    }
}

// ---- the team log ----

choice! {
    /// As whom somebody writes into the team log. The node looks it up before it reads the body.
    #[derive(Copy)]
    Adding {
        /// He has a credential of the account.
        1 Member,
        /// He has an open invitation, and this is his first entry.
        2 Invited { account: AccountId, member: MemberId },
        /// The account has no entry yet. `voucher` is the secret that came with the payment, when somebody paid before the account was there.
        3 First { account: AccountId, voucher: Setting<Voucher> },
        /// He proved a way back with `session_refresh`, and this entry brings his new device.
        4 Recovering,
    }
}

header! {
    /// Adds entries to the team log of the account. The body is a [`TeamChange`].
    TeamLogAppend {
        1 must adding: Adding,
    }
}

header! {
    /// The body of `team_log_append` and of `device_remove`: entries, and the keys that belong to them. All of it counts together or not at all.
    /// Example: a member is added to a group, and the key of the group is wrapped to him.
    TeamChange {
        /// In the order in which they follow each other. Each counts at its own time.
        1 must entries: List<TeamEntry, 1, TEAM_CHANGE_ENTRIES_MOST>,
        2 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
        /// For a device that is let in. The entry names its hash.
        3 must note: Setting<SealedNote>,
    }
}

impl Body for TeamChange {
    fn check(&self) -> Result<(), Bad> {
        wraps_once(self.keys.as_slice())
    }
}

impl Ask for TeamLogAppend {
    const VERB: Verb = Verb::TeamLogAppend;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        match self.adding {
            Adding::Member => Right::Signed,
            Adding::Invited { .. } | Adding::First { .. } => Right::Joining,
            Adding::Recovering => Right::Recovering,
        }
    }

    fn body(&self) -> BodyLength {
        match self.adding {
            Adding::Member | Adding::Recovering => BodyLength::UpTo(TeamChange::MOST),
            Adding::Invited { .. } | Adding::First { .. } => BodyLength::UpTo(FIRST_CHANGE_MOST),
        }
    }
}

words! {
    /// As whom somebody reads the team log.
    Reading {
        1 Member,
        /// He proved a way back with `session_refresh`, and has no device yet.
        2 Recovering,
    }
}

header! {
    /// Reads the team log of the account.
    TeamLogGet {
        1 must from: ChainSeq,
        2 must most: EntryCount,
        3 must reading: Reading,
    }
}

header! {
    /// A part of the team log. The body is a row of [`TeamRow`], one for each entry.
    TeamLogGetAnswer {
        1 must head: Signed<TeamHead>,
        /// How many entries follow. When fewer come, the answer broke off.
        2 must rows: Rows,
        3 must rest: Rest,
    }
}

impl Ask for TeamLogGet {
    const VERB: Verb = Verb::TeamLogGet;
    type Answer = TeamLogGetAnswer;

    fn right(&self) -> Right {
        match self.reading {
            Reading::Member => Right::Member,
            Reading::Recovering => Right::Recovering,
        }
    }
}

impl Answer for TeamLogGetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::Frames {
            each: TeamRow::MOST,
        }
    }

    fn check(&self) -> Result<(), Bad> {
        self.rest.check(self.rows)
    }
}

// ---- the chain of a space ----

header! {
    /// How far the author of a new key had read in the team log of a guest's account.
    #[derive(Copy)]
    GuestPlace {
        1 must account: AccountId,
        2 must place: Place,
    }
}

header! {
    /// The places in the team logs of all guests of a space, each account once and in order. It comes with a new key, in [`SpaceChange`], and goes back to a
    /// device as the body of `log_get` ([`crate::verbs::LogWanted::GuestsOfKey`]). Both times it is the same bytes, and the entry of the key names their
    /// hash.
    ///
    /// Example: Carol left her company with entry 40 of its team log. The newest key of the space "plans" was made when its author had read 38 entries of
    /// that log, so Carol has the key, and the space needs a new one.
    GuestPlaces {
        1 must places: List<GuestPlace, 1, GUESTS_MOST>,
    }
}

impl Body for GuestPlaces {
    fn check(&self) -> Result<(), Bad> {
        let places = self.places.as_slice();
        if places.is_sorted_by(|one, next| one.account < next.account) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "places" })
        }
    }
}

header! {
    /// The one body of all verbs that add an entry to the chain of a space: `space_create`, `space_key_rotate`, `space_history_set`, `grant_set`,
    /// `grant_revoke`, `retention_set`, `request_create`, `request_revoke`. Everything in it counts together or not at all.
    ///
    /// The verb is there for a person who reads a log of the server. What happens says the entry alone; that it is of the kind and of the space that
    /// the question names is asked in one place, by the node and by the device.
    SpaceChange {
        1 must entry: SpaceEntry,
        2 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
        /// How far each log of the space went when the key was made. The entry of a new key names the hash of this.
        3 must ends: Setting<Signed<SignedEnds>>,
        /// For a new key of a space with guests. The entry names the hash of this too. A space without guests has `Unset`, so there is one way to say it.
        4 must guests: Setting<GuestPlaces>,
    }
}

impl Body for SpaceChange {
    fn check(&self) -> Result<(), Bad> {
        wraps_once(self.keys.as_slice())?;
        if let Setting::Is(ends) = &self.ends {
            Body::check(ends)?;
        }
        match &self.guests {
            Setting::Is(guests) => guests.check(),
            Setting::Unset => Ok(()),
        }
    }
}

const _: () = assert!(
    <Signed<SignedEnds> as Header>::MOST <= LOG_ENDS_BODY_MOST,
    "the longest table of the ends does not fit into its limit"
);

header! {
    /// Makes a space. The body is a [`SpaceChange`] with the entry `space_create`, the first of its chain, and the first key.
    SpaceCreate {
        1 must space: SpaceId,
    }
}

impl Ask for SpaceCreate {
    const VERB: Verb = Verb::SpaceCreate;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

header! {
    /// Gives a space its next key. The body is a [`SpaceChange`] with the entry `space_rekey` and the new key, wrapped to everybody who stays. The entry
    /// names the last change of the files and the ends of the logs with the old key. When one of them is not the last any more, the answer is
    /// `conflict` with [`crate::refuse::Lost::Head`] or [`crate::refuse::Lost::Ends`], and the device makes the key again.
    ///
    /// The entry `log_end_add` comes this way too. It adds the end of one log that the entry of the key left out, and brings no key.
    SpaceKeyRotate {
        1 must space: SpaceId,
    }
}

impl Ask for SpaceKeyRotate {
    const VERB: Verb = Verb::SpaceKeyRotate;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

header! {
    /// Says whether somebody who joins gets the older keys of the space. The body is a [`SpaceChange`] with the entry `space_history`. It is a verb of
    /// its own: an app may be allowed to change the key of a space, and nothing else about it.
    SpaceHistorySet {
        1 must space: SpaceId,
    }
}

impl Ask for SpaceHistorySet {
    const VERB: Verb = Verb::SpaceHistorySet;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

header! {
    /// Lets a person, a group or somebody of another account into a space, or changes what he may do there. The body is a [`SpaceChange`] with the
    /// entry `space_grant` and the key of the space, wrapped to him.
    GrantSet {
        1 must space: SpaceId,
    }
}

impl Ask for GrantSet {
    const VERB: Verb = Verb::GrantSet;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

header! {
    /// Takes a right in a space back. The body is a [`SpaceChange`] with the entry `space_revoke`. A `space_key_rotate` follows, because the one who left
    /// still has the old key.
    ///
    /// The entry `stop` comes this way too: it stops an order that waits, for example a shorter `keep_set` that would count in 48 hours.
    GrantRevoke {
        1 must space: SpaceId,
    }
}

impl Ask for GrantRevoke {
    const VERB: Verb = Verb::GrantRevoke;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

header! {
    /// Reads the chain of a space: who may do what in it, and which keys count. Whoever may read the space may ask this, a guest and an app too. None of
    /// them can ask for the team log with it.
    SpaceChainGet {
        1 must space: SpaceId,
        2 must from: ChainSeq,
        3 must most: EntryCount,
    }
}

header! {
    /// A part of the chain of a space. The body is a row of [`SpaceRow`], one for each entry.
    SpaceChainGetAnswer {
        1 must head: Signed<SpaceHead>,
        /// How many entries follow. When fewer come, the answer broke off.
        2 must rows: Rows,
        3 must rest: Rest,
    }
}

impl Ask for SpaceChainGet {
    const VERB: Verb = Verb::SpaceChainGet;
    type Answer = SpaceChainGetAnswer;

    fn right(&self) -> Right {
        Right::Read
    }
}

impl Answer for SpaceChainGetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::Frames {
            each: SpaceRow::MOST,
        }
    }

    fn check(&self) -> Result<(), Bad> {
        self.rest.check(self.rows)
    }
}

// ---- space_key_get ----

choice! {
    /// Which keys a device wants. It gets those that are wrapped to it, to its owner, or to a group in which he is.
    #[derive(Copy)]
    KeysOf {
        /// The key of its owner, and the key of the names in the team log.
        1 Owner,
        2 Space { space: SpaceId },
        3 Group { group: UserGroupId },
        /// The note for a new device, a [`SealedNote`]. It is no key: the body of the answer is the note alone, and `not_found` says that nobody
        /// left one.
        4 Note,
        /// Who should have this key and has no wrap of it yet, for somebody who may have the key himself. The body is a [`MissingWraps`]. `from` names the
        /// key, and when a newer one is there the answer is `conflict`. Example: a group has a new key, and nobody has wrapped it to Anna's new
        /// phone yet. It is the word of the server, so the device wraps only for people whom its own lists name.
        ///
        /// A wrap that somebody called damaged is missing too. It is named only to a device that may bring the next one ([`WrapAdded::AlreadyThere`]), so
        /// no other device tries it again and again.
        5 Missing { of: KeyOf },
        /// The key of a file request, with the proof that somebody who manages the space has made it. It is for those who may only send files to it and
        /// cannot read the list of the space. The body is a [`crate::verbs::RightProof`] of at most [`PROOF_MOST`] bytes, and its last entry of the space is the
        /// `request_set` of this request. `not_found` says that there is no such request, or that it is not open to the one who asks.
        ///
        /// Example: Bob may send files to the request "invoices". He asks this and checks that a manager signed the entry with the key. Then he seals
        /// his files to it. With a key that nobody vouches for, a hacked server could read them.
        6 Request { space: SpaceId, request: RequestId },
    }
}

header! {
    /// One wrap of the list that `space_key_get` gives, by the three values that the list goes by. No two wraps of one [`KeysOf`] have the same three.
    #[derive(Copy, PartialOrd, Ord)]
    WrapPlace {
        1 must epoch: Epoch,
        2 must kind: WrapKind,
        3 must recipient: KeyId,
    }
}

header! {
    /// Asks for wrapped keys.
    SpaceKeyGet {
        1 must of: KeysOf,
        /// The oldest key that the device still needs. [`KeysOf::Note`] and [`KeysOf::Request`] have no numbers, and there it is the first one.
        2 must from: Epoch,
        /// The last wrap of the part before this one. The number of its key alone would not do. Example: key 7 is wrapped to Bob and to two of his
        /// groups, and the part ends after the first. "After key 7" would leave two wraps out, and "from key 7" would bring the same part again.
        /// The note and the proof of a file request are no lists, and there it is `Unset`.
        3 must after: Setting<WrapPlace>,
    }
}

header! {
    /// The body is a [`WrappedKeys`], for [`KeysOf::Note`] a [`SealedNote`], for [`KeysOf::Missing`] a [`MissingWraps`], and for [`KeysOf::Request`]
    /// a [`crate::verbs::RightProof`].
    SpaceKeyGetAnswer {
        /// Whether there are more. The next question names the last wrap of this part. The note and the proof come whole, and after them stands `End`.
        1 must rest: Rest,
    }
}

impl SpaceKeyGetAnswer {
    /// The place that the next question names, out of the body of this answer. Nothing when this was the last part.
    ///
    /// # Errors
    ///
    /// The wraps are not in order, one of them stood in a part before, or more is to come after a part without any: the client would ask the same
    /// question for ever.
    pub fn next(&self, asked: &SpaceKeyGet, body: &WrappedKeys) -> Result<Option<WrapPlace>, Bad> {
        body.check()?;
        let keys = body.keys.as_slice();
        if keys.first().is_some_and(|first| first.epoch < asked.from) {
            return Err(Bad::NotAllowed { field: "keys" });
        }
        let places = keys.iter().map(WrappedKey::place);
        self.rest.next(places, asked.after(), "keys")
    }

    /// The same for the list of those who have no wrap.
    ///
    /// # Errors
    ///
    /// As for [`SpaceKeyGetAnswer::next`].
    pub fn next_missing(
        &self,
        asked: &SpaceKeyGet,
        body: &MissingWraps,
    ) -> Result<Option<WrapPlace>, Bad> {
        body.check()?;
        let places = body.wraps.as_slice().iter().map(|wrap| WrapPlace {
            epoch: asked.from,
            kind: wrap.kind,
            recipient: wrap.recipient,
        });
        self.rest.next(places, asked.after(), "wraps")
    }
}

impl SpaceKeyGet {
    /// The last wrap of the part before, when there was one.
    const fn after(&self) -> Option<WrapPlace> {
        match self.after {
            Setting::Unset => None,
            Setting::Is(after) => Some(after),
        }
    }
}

header! {
    /// The body of the answer to `space_key_get`, in the order of [`WrapPlace`].
    WrappedKeys {
        1 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
    }
}

header! {
    /// Where a wrap lies: whose key it is, and its place among the wraps of that key. No two wraps of an account have the same.
    #[derive(Copy, PartialOrd, Ord)]
    WrapAt {
        1 must of: KeyOf,
        2 must place: WrapPlace,
    }
}

impl WrappedKey {
    /// Where the wrap lies.
    #[must_use]
    pub const fn at(&self) -> WrapAt {
        WrapAt {
            of: self.of,
            place: self.place(),
        }
    }

    /// Where the wrap stands in the list.
    #[must_use]
    pub const fn place(&self) -> WrapPlace {
        WrapPlace {
            epoch: self.epoch,
            kind: self.kind,
            recipient: self.recipient,
        }
    }
}

impl Body for WrappedKeys {
    fn check(&self) -> Result<(), Bad> {
        let keys = self.keys.as_slice();
        if keys.is_sorted_by(|one, next| one.place() < next.place()) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "keys" })
        }
    }
}

header! {
    /// Somebody who should have a key and has no wrap of it.
    #[derive(Copy, PartialOrd, Ord)]
    MissingWrap {
        1 must kind: WrapKind,
        2 must recipient: KeyId,
    }
}

header! {
    /// The body of the answer for [`KeysOf::Missing`], in the order of the kinds and the recipients.
    MissingWraps {
        1 must wraps: List<MissingWrap, 0, ENVELOPES_MOST>,
    }
}

const _: () = assert!(
    MissingWraps::MOST <= WrappedKeys::MOST
        && SealedNote::MOST as u64 <= WrappedKeys::MOST
        && PROOF_MOST <= WrappedKeys::MOST,
    "the answer to `space_key_get` has the limit of the longest one of its bodies"
);

impl Body for MissingWraps {
    fn check(&self) -> Result<(), Bad> {
        self.wraps.rises("wraps")
    }
}

impl Ask for SpaceKeyGet {
    const VERB: Verb = Verb::SpaceKeyGet;
    type Answer = SpaceKeyGetAnswer;

    fn right(&self) -> Right {
        Right::Own
    }

    fn check(&self) -> Result<(), Bad> {
        match (self.of, self.after()) {
            // The list is about one key.
            (KeysOf::Missing { .. }, Some(after)) if after.epoch != self.from => {
                Err(Bad::NotAllowed { field: "after" })
            }
            (KeysOf::Note | KeysOf::Request { .. }, Some(_)) => {
                Err(Bad::NotAllowed { field: "after" })
            }
            (KeysOf::Note | KeysOf::Request { .. }, None) if self.from != Epoch::FIRST => {
                Err(Bad::NotAllowed { field: "from" })
            }
            (
                KeysOf::Owner
                | KeysOf::Space { .. }
                | KeysOf::Group { .. }
                | KeysOf::Note
                | KeysOf::Missing { .. }
                | KeysOf::Request { .. },
                _,
            ) => Ok(()),
        }
    }
}

impl Answer for SpaceKeyGetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(WrappedKeys::MOST)
    }
}

// ---- keys_add ----

header! {
    /// Leaves wraps of keys that are there already, without an entry. The body is a [`NewWraps`].
    ///
    /// Example: Anna's laptop is stolen, and the group "sales" gets a new key while Anna's own key is due, so nobody can wrap it to her. An hour later
    /// her phone makes her new key, and from then on every member of the group can leave her a wrap with this message. It gives nobody a right:
    /// the node takes a wrap only for somebody who should have the key now, and from somebody who may have it himself.
    ///
    /// The same message says which wraps do not open. Example: a program on Mallory's laptop seals rubbish to Anna as "the key of sales". What lies there
    /// is not replaced, so nobody would hear that Anna has no key. Her phone calls the wrap damaged. The node notes it, and Anna is again in the
    /// list of those who miss the key ([`KeysOf::Missing`]). Who may then bring another one says [`WrapAdded::AlreadyThere`].
    KeysAdd {}
}

header! {
    /// The body of `keys_add`. The wraps may belong to several groups and spaces. One of the two lists may be empty.
    NewWraps {
        1 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
        /// Where wraps lie that do not open. Only the one to whom a wrap is sealed can say so: a device for its own, a person for his newest key, and
        /// for a group somebody who is in it, when the group may read the space.
        ///
        /// Nothing is taken away for it. Example: Mallory has Anna's laptop for an hour and calls the links to her older keys damaged. They still
        /// lie there when Anna comes back with her printed code, and she reads the files of last year.
        2 must damaged: List<WrapAt, 0, DAMAGED_MOST>,
    }
}

impl Body for NewWraps {
    /// No place stands in both lists: whoever calls a wrap damaged can never bring the next one with the same device ([`WrapAdded::AlreadyThere`]).
    fn check(&self) -> Result<(), Bad> {
        let (keys, damaged) = (self.keys.as_slice(), self.damaged.as_slice());
        if keys.is_empty() && damaged.is_empty() {
            return Err(Bad::NotAllowed { field: "keys" });
        }
        let places = keys.iter().map(WrappedKey::at);
        places_once(places.chain(damaged.iter().copied()))
    }
}

words! {
    /// What is wrong with a wrap. The node finds it without a secret.
    WhyUnsound {
        1 Suite,
        /// It is sealed to another key than the one that it names.
        2 Recipient,
        /// It belongs to another account, space, group or number of a key.
        3 Context,
        /// It names a device that is not the sender's.
        4 Signer,
        5 Signature,
    }
}

choice! {
    /// What became of one wrap.
    #[derive(Copy)]
    WrapAdded {
        1 Stored,
        /// There is a wrap of this key to this recipient, and it stays. A thief with a device could otherwise replace the only good one.
        ///
        /// Only a wrap that was called damaged ([`NewWraps::damaged`]) makes room for another one, and not for one of any device:
        ///
        /// | the wrap is sealed to | who may bring the next one |
        /// |---|---|
        /// | a person or a device | another device than the one that called it damaged, if it may bring this wrap at all |
        /// | a group, and it is the key of a space | the same, and it has to be a device of a manager of the space |
        /// | a group, and it is the key of another group | the same, and it has to be a device of an admin |
        ///
        /// Example: Mallory may only read the space, through "sales". Her phone calls the wrap for "sales" damaged, though it is good, and her
        /// laptop brings rubbish for it. It hears `AlreadyThere`. Otherwise nobody in "sales" could open the space any more.
        ///
        /// For a day whoever sealed the damaged one brings no other: on the day of the word and on the next one the new wrap comes from no device of
        /// that person. When he had sealed it to himself, only the one device that did it waits. Example: Mallory's laptop seals rubbish to Anna, and
        /// Anna's phone calls it damaged. Without the wait Mallory's laptop could be the first again. It does not wait for good, because Mallory may be the only
        /// one who has this key, and a better version of the program can then bring a good wrap.
        2 AlreadyThere,
        /// No signed entry names this key, or there is a newer one.
        3 NotNewest,
        /// The recipient should not have this key, or the sender may not have it.
        4 NoClaim,
        /// The recipient lost a device and has not made a new key yet. A wrap to the old one could be opened with the lost device.
        5 KeyDue,
        6 Unsound { why: WhyUnsound },
    }
}

words! {
    /// What became of the word that a wrap is damaged.
    CalledDamaged {
        /// The node keeps the word beside the wrap. The wrap is still given out, until a new one has taken its place. Who may bring that one says
        /// [`WrapAdded::AlreadyThere`].
        1 Noted,
        /// It is sealed to somebody else. The node says this before it looks whether such a wrap is there, so nobody learns who has which key.
        2 NotYours,
        /// No wrap lies there.
        3 NotThere,
        /// A wrap of this place was called damaged three times today already. Tomorrow it can be said again.
        4 TooOften,
    }
}

header! {
    /// The body is a [`WrapsAdded`].
    KeysAddAnswer {}
}

header! {
    /// The body of the answer to `keys_add`: what became of each wrap, in the order in which they were sent.
    WrapsAdded {
        1 must outcomes: List<WrapAdded, 0, ENVELOPES_MOST>,
        /// The same for the wraps that were called damaged.
        2 must damaged: List<CalledDamaged, 0, DAMAGED_MOST>,
    }
}

impl WrapsAdded {
    /// Each new wrap with what became of it.
    ///
    /// # Errors
    ///
    /// The answer has another count than the question.
    pub fn pairs<'a>(
        &'a self,
        asked: &'a NewWraps,
    ) -> Result<Vec<(&'a WrappedKey, &'a WrapAdded)>, Bad> {
        paired(asked.keys.as_slice(), self.outcomes.as_slice())
    }

    /// Each place that was called damaged with the answer for it.
    ///
    /// # Errors
    ///
    /// As for [`WrapsAdded::pairs`].
    pub fn damaged_pairs<'a>(
        &'a self,
        asked: &'a NewWraps,
    ) -> Result<Vec<(&'a WrapAt, &'a CalledDamaged)>, Bad> {
        paired(asked.damaged.as_slice(), self.damaged.as_slice())
    }
}

impl Ask for KeysAdd {
    const VERB: Verb = Verb::KeysAdd;
    type Answer = KeysAddAnswer;

    fn right(&self) -> Right {
        Right::Own
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(NewWraps::MOST)
    }
}

impl Answer for KeysAddAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(WrapsAdded::MOST)
    }
}
