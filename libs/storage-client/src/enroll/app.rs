//! A program that comes into the account, with a key of its own.
//!
//! Example: the mail server of `anna@example.org` stores a copy of each mail. Anna's laptop makes a key for it, writes it
//! into the team log as an app, and gives the key to the server. The server signs in with this key. It has no key that
//! opens a file: what it may do says a grant in the list of a space.
//!
//! The log has the same two entries for an app as for a person: an invitation, and the entry with which the invited one
//! comes in. The second one names a first device and is signed by it. An app needs no device, so the laptop draws one,
//! signs with it, and forgets it. The laptop signs beside it, as whoever has invited somebody does.

use std::collections::BTreeSet;

use azlin_keys::strong::{
    person::WrapName, sign_of, wrap, KeyBundle, Signer as SealedBy, StrongPublic, Target,
};
use azlin_regbase::DocumentKey;
use azlin_seams::{Entropy, KeyId, MemberId, MemberKind};
use azlin_teamlog::{
    invite_hash, AppSpec, InviteSecret, Op, PublicKeys, Role, Signer, TeamState, TooLong,
};
use azlin_wire::{
    values::{Envelope, List, Setting},
    verbs::{KeyOf, TeamChange, WrapKind, WrappedKey},
};
use azul_crypto::policy::Policy;

use super::{
    entry::{Inside, NoEntry, Signed},
    own_keys::{document_key, public_of, NoKeys, OwnDevice},
    person::{key_in, only_entries, strong_of},
};

/// A program that is in no account yet: its number and its keys.
///
/// The keys are here and nowhere else. The program gets [`NewApp::signing_key`] and keeps it.
pub struct NewApp {
    member: MemberId,
    keys: KeyBundle,
    public: PublicKeys,
}

impl NewApp {
    /// Draws a number and keys.
    ///
    /// # Errors
    ///
    /// No random numbers.
    pub fn draw(ent: &mut dyn Entropy) -> Result<NewApp, NoKeys> {
        let member = MemberId::generate(ent)?;
        let keys = KeyBundle::generate(ent)?;
        let public = public_of(&keys)?;
        Ok(NewApp {
            member,
            keys,
            public,
        })
    }

    /// Under which number the log has it.
    #[must_use]
    pub const fn member(&self) -> MemberId {
        self.member
    }

    /// The key with which the program signs in.
    ///
    /// # Errors
    ///
    /// The seeds make no key. That does not happen with seeds that were drawn.
    pub fn signing_key(&self) -> Result<DocumentKey, NoKeys> {
        document_key(&sign_of(&self.keys.signer())?)
    }

    /// The public keys to which something can be sealed for it.
    ///
    /// # Errors
    ///
    /// As for [`NewApp::signing_key`].
    pub fn public(&self) -> Result<StrongPublic, NoKeys> {
        strong_of(&self.public)
    }

    /// The change that lets it in, as a plain member who may do nothing yet. The device that makes it belongs to an owner or
    /// an admin.
    ///
    /// # Errors
    ///
    /// The person of this device may invite nobody ([`NoEntry::Refused`]), or this device is not in the account.
    pub fn let_in(
        &self,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NoEntry> {
        let mut secret = [0; 32];
        ent.fill(&mut secret).map_err(NoKeys::from)?;
        let secret = InviteSecret(secret);
        let invitation = Op::MemberInvite {
            member: self.member,
            kind: MemberKind::App,
            role: Role::Member,
            invite_hash: invite_hash(&secret),
            groups: BTreeSet::new(),
            app: Some(AppSpec {
                scopes: BTreeSet::new(),
                expires_at: None,
            }),
        };
        let invited = inside.sign(vec![invitation], ent)?;

        let first = OwnDevice::draw(ent)?;
        let joins = Op::MemberJoin {
            member: self.member,
            device: first.id(),
            member_keys: self.public.clone(),
            device_keys: first.public().clone(),
            secret,
        };
        let joined = Signed::with_another(
            &invited.after,
            (Signer::Device(first.id()), &first.signing_key()?),
            (inside.me.id(), &inside.me.signing_key()?),
            inside.now,
            joins,
            ent,
        )?;
        // Once more as one change, for the rules that look at all entries together.
        let entries = invited.entries.into_iter().chain(joined.entries);
        let signed = Signed::tried(&inside.log, entries.collect(), inside.now)?;
        let key = self.for_its_device(&signed.after, &first, inside, ent)?;
        Ok(TeamChange {
            entries: List::new(signed.entries).ok_or(TooLong)?,
            keys: List::new(vec![key]).ok_or(TooLong)?,
            note: Setting::Unset,
        })
    }

    /// The keys of the app, sealed to its first device. The servers take nobody whose device gets no key, for a person would
    /// have lost his files with that. Here nobody can open it: the device is forgotten when the change is made.
    fn for_its_device(
        &self,
        after: &TeamState,
        first: &OwnDevice,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<WrappedKey, NoEntry> {
        let key = key_in(after, &self.member)?;
        let to = strong_of(first.public())?.kem;
        let recipient = KeyId::of_kem(&to);
        let name = WrapName::Key {
            epoch: key.epoch,
            to: recipient,
        };
        let by = inside.me.strong()?;
        let envelope = wrap(
            &Policy::strongest().at(inside.now.as_secs()),
            &Target {
                to: &to,
                ctx: &key.ctx(&self.member, &name),
            },
            self.keys.to_plaintext().expose(),
            &SealedBy {
                device: &inside.me.id(),
                keys: &by,
            },
            ent,
        )
        .map_err(NoKeys::from)?;
        Ok(WrappedKey {
            kind: WrapKind::MemberKey,
            epoch: key.epoch,
            recipient,
            of: KeyOf::Member {
                member: self.member,
            },
            envelope: Envelope::new(envelope.to_bytes()).ok_or(TooLong)?,
        })
    }
}

/// The change that takes a program out of the account. The servers refuse its key from then on.
///
/// Example: the mail server gets a new key, because somebody has seen the old one.
///
/// # Errors
///
/// `app` is a person or stands nowhere in the log ([`NoEntry::NotIn`]), or the person of this device may not take it out.
pub fn take_app_out(
    inside: &Inside<'_>,
    app: &MemberId,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let row = inside.log.member(app).ok_or(NoEntry::NotIn)?;
    match row.kind {
        MemberKind::App => {}
        MemberKind::Person => return Err(NoEntry::NotIn),
    }
    let out = Op::MemberRemove { member: *app };
    Ok(only_entries(inside.sign(vec![out], ent)?.entries)?)
}

impl std::fmt::Debug for NewApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NewApp({}, ***)", self.member)
    }
}
