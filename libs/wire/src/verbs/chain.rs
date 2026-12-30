//! The two signed logs, the team log of an account and the chain of each space: `team_log_append`, `team_log_get`, `space_create`, `space_key_rotate`,
//! `space_history_set`, `space_chain_get`, `grant_set`, `grant_revoke`, and the wrapped keys that go with their entries, `space_key_get`.
//!
//! What an entry says stands in its signed bytes, and `azlin_teamlog` and `azlin_spaces` read them. Nothing of it is said a second time in a
//! header, because then the two could differ.

use azlin_chain::{Signed, SignedEnds, SpaceHead, TeamHead};
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{AccountId, LeaderTime, MemberId, SpaceId, UserGroupId};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{Again, Cosigner, PasskeyProof, Place, Voucher},
    limits::{
        COSIGNERS_MOST, ENVELOPES_MOST, FIRST_CHANGE_MOST, GUESTS_MOST, LOG_ENDS_BODY_MOST,
        TEAM_CHANGE_ENTRIES_MOST,
    },
    question::{Answer, Ask},
    values::{
        EntryCount, Envelope, List, Rows, SealedNames, SealedNote, Setting, Signatures,
        SpaceEntryBytes, TeamEntryBytes,
    },
    verbs::data::Rest,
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
    /// Which key is wrapped, and to whom. The answer to `space_key_get` goes by the order of these numbers.
    WrapKind {
        /// The key of a person, wrapped to one of his devices.
        1 MemberKey,
        /// The key of a group, wrapped to a member.
        2 GroupKey,
        /// The key of a space, wrapped to a member or to a group.
        3 SpaceKey,
        /// The key of a managed member, wrapped to the recovery key of the company.
        4 Escrow,
        /// The older key of a space, wrapped to the next one.
        5 Older,
        /// The key of the names in the team log, wrapped to a member.
        6 Names,
        /// The key of a person, wrapped to one of his ways back: his printed code, or his contacts.
        7 Recovery,
        /// The address of a file request, sealed to somebody who may only send files into the space.
        8 RequestAddress,
    }
}

choice! {
    /// Whose key it is.
    #[derive(Copy)]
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
        /// For a new key of a space with guests, each account once and in order. The entry names the hash of this too.
        4 must guests: Setting<List<GuestPlace, 0, GUESTS_MOST>>,
    }
}

impl Body for SpaceChange {
    fn check(&self) -> Result<(), Bad> {
        if let Setting::Is(ends) = &self.ends {
            Body::check(ends)?;
        }
        match &self.guests {
            Setting::Is(guests)
                if !guests
                    .as_slice()
                    .is_sorted_by(|one, next| one.account < next.account) =>
            {
                Err(Bad::NotAllowed { field: "guests" })
            }
            Setting::Is(_) | Setting::Unset => Ok(()),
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
        /// The oldest key that the device still needs.
        2 must from: Epoch,
        /// The last wrap of the part before this one. The number of its key alone would not do. Example: key 7 is wrapped to Bob and to two of his
        /// groups, and the part ends after the first. "After key 7" would leave two wraps out, and "from key 7" would bring the same part again.
        3 must after: Setting<WrapPlace>,
    }
}

header! {
    /// The body is a [`WrappedKeys`], and for [`KeysOf::Note`] a [`SealedNote`].
    SpaceKeyGetAnswer {
        /// Whether there are more. The next question names the last wrap of this part.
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
        self.rest.check_count(body.keys.as_slice().len())?;
        let first = body.keys.as_slice().first().map(WrappedKey::place);
        let old = match (asked.after, first) {
            (Setting::Is(after), Some(first)) => first <= after,
            (Setting::Unset, Some(first)) => first.epoch < asked.from,
            (_, None) => false,
        };
        if old {
            return Err(Bad::NotAllowed { field: "keys" });
        }
        Ok(match self.rest {
            Rest::End => None,
            Rest::More => body.keys.as_slice().last().map(WrappedKey::place),
        })
    }
}

header! {
    /// The body of the answer to `space_key_get`, in the order of [`WrapPlace`].
    WrappedKeys {
        1 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
    }
}

impl WrappedKey {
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

impl Ask for SpaceKeyGet {
    const VERB: Verb = Verb::SpaceKeyGet;
    type Answer = SpaceKeyGetAnswer;

    fn right(&self) -> Right {
        Right::Own
    }
}

impl Answer for SpaceKeyGetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(WrappedKeys::MOST)
    }
}
