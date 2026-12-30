//! The two signed logs, the team log of an account and the chain of each space: `team_log_append`, `team_log_get`, `space_create`, `space_key_rotate`,
//! `space_history_set`, `space_chain_get`, `grant_set`, `grant_revoke`, and the wrapped keys that go with their entries, `space_key_get`.
//!
//! What an entry says stands in its signed bytes, and `azlin_teamlog` and `azlin_spaces` read them. Nothing of it is said a second time in a
//! header, because then the two could differ.

use azlin_contract::native::Verb;
use azlin_regbase::{DeviceId, LeaderTime, SignerId, SpaceId, UserGroupId};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId, RestoreEpoch};

use crate::{
    bad::Bad,
    body::BodyLength,
    head::Header,
    limits::{COSIGNERS_MOST, ENVELOPES_MOST},
    question::{Answer, Ask},
    values::{
        EntryCount, Envelope, List, PasskeyDocument, PasskeySignature, Rows, SealedNames, Setting,
        Signatures, SpaceEntryBytes, TeamEntryBytes,
    },
    verbs::{data::Rest, space::Expected},
};

// ---- entries ----

header! {
    /// The signature of somebody else under the same bytes, where an entry needs more than one person.
    Cosigner {
        1 must device: DeviceId,
        2 must signatures: Signatures,
    }
}

header! {
    /// An entry of the chain of a space.
    SpaceEntry {
        /// What `signatures` and `cosigners` sign.
        1 must entry: SpaceEntryBytes,
        2 must signatures: Signatures,
        3 must cosigners: List<Cosigner, 0, COSIGNERS_MOST>,
    }
}

header! {
    /// A passkey says yes to an entry: what the browser or the phone signed, as `azlin_webauthn` checks it.
    PasskeyProof {
        1 must device: DeviceId,
        2 must client_data: PasskeyDocument,
        3 must authenticator_data: PasskeyDocument,
        4 must signature: PasskeySignature,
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
    /// Which key is wrapped, and to whom.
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
        4 must envelope: Envelope,
    }
}

// ---- the answers that these verbs have together ----

header! {
    /// The entry stands in its log. The one before it could not have been another: otherwise the answer is `conflict` with
    /// [`crate::refuse::Lost::Entry`].
    EntryAdded {
        1 must seq: ChainSeq,
        2 must hash: Hash48,
        3 must time: LeaderTime,
    }
}

impl Answer for EntryAdded {}

header! {
    /// The newest entry of a signed log, signed by the metadata group. A device gives a key to somebody only when it has one of these that is at most
    /// ten minutes old: a server that keeps the newest entries for itself cannot make it give the key to a member who was removed.
    SignedHead {
        1 must seq: ChainSeq,
        2 must hash: Hash48,
        /// The newest restore that brought back the metadata. A `restore_as_of` does not count here: its record has no row for a chain.
        3 must restores: RestoreEpoch,
        4 must signed: LeaderTime,
        5 must signer: SignerId,
        6 must signatures: Signatures,
    }
}

header! {
    /// A part of a signed log. The body is a row of [`TeamRow`] or [`SpaceRow`], one for each entry.
    EntriesAnswer {
        1 must head: SignedHead,
        /// How many entries follow. When fewer come, the answer broke off.
        2 must rows: Rows,
        3 must rest: Rest,
    }
}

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

impl Answer for EntriesAnswer {
    fn body(&self) -> BodyLength {
        const EACH: u64 = if TeamRow::MOST > SpaceRow::MOST {
            TeamRow::MOST
        } else {
            SpaceRow::MOST
        };
        BodyLength::Frames { each: EACH }
    }

    fn check(&self) -> Result<(), Bad> {
        self.rest.check(self.rows)
    }
}

// ---- the team log ----

header! {
    /// Adds an entry to the team log of the account. The body is a [`TeamChange`].
    TeamLogAppend {}
}

header! {
    /// The body of `team_log_append`: an entry, and the keys that belong to it. Both count together or not at all. Example: a member is added to a
    /// group, and the key of the group is wrapped to him.
    TeamChange {
        1 must entry: TeamEntry,
        2 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
    }
}

impl Ask for TeamLogAppend {
    const VERB: Verb = Verb::TeamLogAppend;
    type Answer = EntryAdded;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(TeamChange::MOST)
    }
}

header! {
    /// Reads the team log of the account.
    TeamLogGet {
        1 must from: ChainSeq,
        2 must most: EntryCount,
    }
}

impl Ask for TeamLogGet {
    const VERB: Verb = Verb::TeamLogGet;
    type Answer = EntriesAnswer;
}

// ---- the chain of a space ----

header! {
    /// The body of the verbs that add an entry to the chain of a space: the entry, and the keys that belong to it. Both count together or not at
    /// all.
    SpaceChange {
        1 must entry: SpaceEntry,
        2 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
    }
}

header! {
    /// Makes a space. The body is a [`SpaceChange`] with the entry `space_create`, the first of its chain, and the first key.
    SpaceCreate {
        1 must space: SpaceId,
    }
}

impl Ask for SpaceCreate {
    const VERB: Verb = Verb::SpaceCreate;
    type Answer = EntryAdded;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

header! {
    /// Gives a space its next key. The body is a [`SpaceChange`] with the entry `space_rekey` and the new key, wrapped to everybody who stays.
    SpaceKeyRotate {
        1 must space: SpaceId,
        /// The head of the space that is the last one with the old key. The node takes the entry only while this is still the head; otherwise it answers
        /// `conflict` with the head that is there, and the device tries again. So no honest change is ever stuck behind the new key, and a change
        /// after this one with the old key is refused.
        2 must last: Expected,
    }
}

impl Ask for SpaceKeyRotate {
    const VERB: Verb = Verb::SpaceKeyRotate;
    type Answer = EntryAdded;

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

impl Ask for SpaceChainGet {
    const VERB: Verb = Verb::SpaceChainGet;
    type Answer = EntriesAnswer;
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
    }
}

header! {
    /// Asks for wrapped keys.
    SpaceKeyGet {
        1 must of: KeysOf,
        /// The oldest key that the device still needs.
        2 must from: Epoch,
    }
}

header! {
    /// The body is a [`WrappedKeys`].
    SpaceKeyGetAnswer {
        /// The key that counts now.
        1 must newest: Epoch,
        /// Whether there are more. The next question begins after the last key of this answer.
        2 must rest: Rest,
    }
}

header! {
    /// The body of the answer to `space_key_get`.
    WrappedKeys {
        1 must keys: List<WrappedKey, 0, ENVELOPES_MOST>,
    }
}

impl Ask for SpaceKeyGet {
    const VERB: Verb = Verb::SpaceKeyGet;
    type Answer = SpaceKeyGetAnswer;
}

impl Answer for SpaceKeyGetAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(WrappedKeys::MOST)
    }
}
