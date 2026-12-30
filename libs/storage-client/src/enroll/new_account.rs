//! A new account with its first device.
//!
//! The first device draws everything: its own keys, the keys of the person, the code for the paper, and 16 random
//! bytes. The number of the account is a hash over the key of the device and these bytes, so nobody else can send the
//! first entry of this account.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use azlin_keys::strong::{
    names::NamesKey,
    person::{make_missing, Older, Person, PersonDevice, PersonKey},
    recovery::{
        SetNumber, StandingWays, StrongCode, WayForm, WayKeys, WayOwner, WayPublic, WaySet,
    },
    KeyBundle, Signer as SealedBy,
};
use azlin_policy::Policy as Rules;
use azlin_seams::{
    AccountId, AccountKind, Entropy, Epoch, Hash48, MemberId, RestoreEpoch, Secret, Stamp,
};
use azlin_teamlog::{
    account_number, canonical_of, names_hash, AccountRandom, DecodedEntry, EntryCodec,
    EntryDecoder, Op, PublicKeys, Signer, TooLong,
};
use azlin_wire::{
    ids::Voucher,
    values::{SealedNames, Setting},
    verbs::{Adding, TeamChange, TeamLogAppend},
};
use azul_crypto::policy::Policy;
use zeroize::Zeroizing;

use super::{
    entry::{sign_all, NoEntry, Order, Spot},
    own_keys::{behind_hash, public_of, read_seeds, with_hash, Kept, NoKeys, OwnDevice, SEEDS},
    person::{all_wrapped, change_with, strong_of, way_for_log},
};
use crate::new_keys::names::{names_key_for, EntryNames};

/// The letters of a code, with the hyphens between its 13 groups.
const PAPER: usize = 13 * 4 + 12;

/// The bytes of the key of the names.
const NAMES: usize = 32;

/// The domain of the hash over what is kept.
const KEPT_DOMAIN: &str = "azlin-new-account-kept-v1";

/// The bytes that say how long the sealed names are.
const LENGTH: usize = 4;

/// What is kept, without the sealed names and the first entry at its end: the length of both differs.
const BEFORE_NAMES: usize = OwnDevice::KEPT + SEEDS + PAPER + NAMES + LENGTH;

/// An account that is not open yet, or of which this device does not know whether it is.
///
/// The program keeps it on the disk **before** it sends anything ([`NewAccount::to_secret_bytes`]). Example: the
/// first entry reaches the server, and the train goes into a tunnel before the answer comes. With the same account in
/// its hands the program asks again and hears "already". Without it the program would open a second account, and the
/// person would have paid for one that nobody has the keys of.
///
/// The code for the paper is in it too. Once the account is open and the person has the paper, the program forgets
/// what it kept.
pub struct NewAccount {
    account: AccountId,
    first: OwnDevice,
    member: MemberId,
    person: KeyBundle,
    person_public: PublicKeys,
    /// The time that stands in the first entries. It is kept, because the same entries have to come out again.
    at: Stamp,
    /// The order of the first entry, for the same reason: a newer version of the program can begin with other rules.
    genesis: Op,
    /// The names in the first entry and the hash that it signs, also for this reason: the same names sealed again have other bytes.
    sealed: (SealedNames, Hash48),
    paper: StrongCode,
    /// The key of the names in the log. The first entry says its id.
    names: NamesKey,
}

/// What nobody but this device knows.
struct Drawn {
    person: KeyBundle,
    random: AccountRandom,
    paper: StrongCode,
    names: Secret<NAMES>,
}

impl NewAccount {
    /// Draws a new account, with the usual rules for this kind of account. `who` are the names of the person and of this device
    /// ([`EntryNames::Person`]). They are sealed, and no server reads them.
    ///
    /// # Errors
    ///
    /// No random numbers, or `who` are not the names of a person.
    pub fn draw(
        kind: AccountKind,
        who: &EntryNames,
        at: Stamp,
        ent: &mut dyn Entropy,
    ) -> Result<NewAccount, NoEntry> {
        let first = OwnDevice::draw(ent)?;
        let member = MemberId::generate(ent).map_err(NoKeys::from)?;
        let drawn = Drawn {
            person: KeyBundle::generate(ent).map_err(NoKeys::from)?,
            random: AccountRandom::draw(ent).map_err(NoKeys::from)?,
            paper: StrongCode::generate(ent).map_err(NoKeys::from)?,
            names: Secret::generate(ent).map_err(NoKeys::from)?,
        };
        let rules = Rules::defaults(kind);
        NewAccount::of(first, member, drawn, at, rules, |key, genesis| {
            who.seal(key, genesis, ent).map_err(NoEntry::from)
        })
    }

    /// `sealed` gives the names that go beside the first entry, and their hash.
    fn of<E: From<NoKeys>>(
        first: OwnDevice,
        member: MemberId,
        drawn: Drawn,
        at: Stamp,
        rules: Rules,
        sealed: impl FnOnce(&NamesKey, &Op) -> Result<(SealedNames, Hash48), E>,
    ) -> Result<NewAccount, E> {
        let Drawn {
            person,
            random,
            paper,
            names,
        } = drawn;
        let account = account_number(first.public().signer(), &random);
        let names = NamesKey::of(&account, names);
        let person_public = public_of(&person)?;
        let genesis = Op::Genesis {
            owner: member,
            device: first.id(),
            member_keys: person_public.clone(),
            device_keys: first.public().clone(),
            random,
            policy: rules,
            names_key: names.id(),
        };
        Ok(NewAccount {
            account,
            sealed: sealed(&names, &genesis)?,
            person_public,
            first,
            member,
            person,
            at,
            genesis,
            paper,
            names,
        })
    }

    /// The same account, beginning with the usual rules for an account of `kind`. Its number, its keys, its paper and the sealed
    /// names stay as they are, because none of them is made from the rules.
    ///
    /// Example: Anna opens an account for herself and prints the paper. Then she uses the invitation of her company, and that is one for a team.
    /// The servers refuse her first entry, because the rules of a private person are softer than those of a team, and they say which kind it has to
    /// be. The app sends the same account with the rules of a team, and the paper in her drawer still opens it.
    ///
    /// The kind comes from a server, and a server may lie. When it names a kind with softer rules than the one that the person has chosen,
    /// the app asks her before it calls this. Otherwise one server could make the account of a company one in which nobody writes down who did
    /// what.
    ///
    /// The app keeps the changed account on the disk ([`NewAccount::to_secret_bytes`]) before it sends it, as it did with the first one.
    /// When the servers have an earlier first entry after all, they refuse this one, as in [`NewAccount::first_change_at`].
    #[must_use]
    pub fn with_rules_of(mut self, kind: AccountKind) -> NewAccount {
        // The first entry of an account is always this one, and no other order has these rules.
        if let Op::Genesis { policy, .. } = &mut self.genesis {
            *policy = Rules::defaults(kind);
        }
        self
    }

    #[must_use]
    pub const fn account(&self) -> AccountId {
        self.account
    }

    /// The person who opens the account, and who will be its owner.
    #[must_use]
    pub const fn member(&self) -> MemberId {
        self.member
    }

    #[must_use]
    pub const fn first_device(&self) -> &OwnDevice {
        &self.first
    }

    /// The keys of the person. Everything that she can open is sealed to them.
    #[must_use]
    pub const fn person(&self) -> &KeyBundle {
        &self.person
    }

    /// The code that she prints or writes down. Whoever has it can take over the account in two days.
    #[must_use]
    pub const fn paper(&self) -> &StrongCode {
        &self.paper
    }

    /// The question that goes with [`NewAccount::first_change`]. `voucher` is the secret that came with the payment or the
    /// invitation. A storage that is free asks for none.
    #[must_use]
    pub const fn ask(&self, voucher: Setting<Voucher>) -> TeamLogAppend {
        TeamLogAppend {
            adding: Adding::First {
                account: self.account,
                voucher,
            },
        }
    }

    /// Everything that the first change of the log has: the first entry with the names, the first set of ways back, the key of
    /// the person, sealed to this device and to the paper, and the key of the names, sealed to the person. The account has a
    /// way back from its first moment, and each later device of the person reads the names.
    ///
    /// It is for a storage that was never set back to a copy ([`NewAccount::first_change_at`] is for every one).
    ///
    /// The bytes that are signed are the same each time, and so are their hashes: a server that has taken the change
    /// and is asked again answers "already". It takes about a second and 512 MB, because the keys of the paper are
    /// made slowly on purpose.
    ///
    /// # Errors
    ///
    /// No random numbers, or too little memory.
    pub fn first_change(
        &self,
        form: WayForm,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NoEntry> {
        self.first_change_at(self.at, RestoreEpoch::ZERO, form, ent)
    }

    /// The same with another time and another restore in the entries. The account, its keys and its paper stay the same.
    ///
    /// `after` is the newest restore of the whole storage, as the operator has signed it. It is zero only when the storage says that
    /// there was none. Example: the storage burned down in March and came back from a copy, and Anna opens her account in April. Since
    /// March the servers take only entries that name this restore, so without it they would never take her account.
    ///
    /// Example: the clock of Anna's computer was a year ahead when she pressed "New account", and the servers refuse an entry
    /// from next year. She sets the clock right and presses it again. The paper that she has printed must open the account then.
    ///
    /// When the servers have taken an earlier entry of this account and the answer got lost, they refuse this one, and whoever
    /// sends it signs in with the first device: that says whether the account is open. Nobody else can have opened it.
    ///
    /// # Errors
    ///
    /// As for [`NewAccount::first_change`].
    pub fn first_change_at(
        &self,
        at: Stamp,
        after: RestoreEpoch,
        form: WayForm,
        ent: &mut dyn Entropy,
    ) -> Result<TeamChange, NoEntry> {
        let policy = Policy::strongest().at(at.as_secs());
        let owner = WayOwner {
            account: self.account,
            member: self.member,
        };
        let paper = WayKeys::of_code(&policy, &self.paper, &owner, form).map_err(NoKeys::from)?;
        let paper = paper.public().map_err(NoKeys::from)?;
        let recovery = Op::RecoverySet {
            member: self.member,
            number: Epoch::FIRST,
            ways: BTreeMap::from([way_for_log(&paper)?]),
        };
        let entries = sign_all(
            Spot::first(self.account, after),
            (Signer::Device(self.first.id()), &self.first.signing_key()?),
            at,
            vec![
                Order::sealed(self.genesis.clone(), self.sealed.clone()),
                recovery.into(),
            ],
            ent,
        )?;
        let person = self.as_person(paper)?;
        let device = self.first.id();
        let keys = self.first.strong()?;
        let signer = SealedBy {
            device: &device,
            keys: &keys,
        };
        let envelopes = make_missing(
            &policy,
            &person,
            &self.person,
            Older::First,
            &BTreeSet::new(),
            &signer,
            ent,
        )
        .map_err(NoKeys::from)?;
        let mut keys = all_wrapped(envelopes, &person)?;
        // Without it nobody could ever read a name in this account, and the servers refuse the change.
        keys.push(names_key_for(
            &self.names,
            &self.person_public,
            &self.first,
            at,
            ent,
        )?);
        change_with(entries, keys, Setting::Unset)
    }

    /// The person as the log has her after the first change.
    fn as_person(&self, paper: WayPublic) -> Result<Person, NoKeys> {
        let first = WaySet::new(SetNumber(Epoch::FIRST.get()), vec![paper])?;
        Ok(Person {
            member: self.member,
            key: PersonKey {
                epoch: Epoch::FIRST,
                keys: strong_of(&self.person_public)?,
            },
            devices: vec![PersonDevice {
                device: self.first.id(),
                kem: strong_of(self.first.public())?.kem,
            }],
            ways: StandingWays::new(first, Vec::new())?,
            // A new account has no recovery key of a company yet.
            company: None,
        })
    }

    /// The bytes of the first entry, as they are kept on this computer. The time and the restore in the one that is sent can be others.
    fn first_entry(&self) -> Result<Vec<u8>, TooLong> {
        let signer = Signer::Device(self.first.id());
        let (_, hash) = &self.sealed;
        let spot = Spot::first(self.account, RestoreEpoch::ZERO);
        spot.entry(signer, self.at, self.genesis.clone(), Some(*hash))
    }

    /// What the program keeps until the account is open: the secrets, and behind them the sealed names and the first entry as it is signed.
    /// Whoever has these bytes has the account: they belong into the keyring of the system or into a file that only
    /// this person reads.
    ///
    /// # Errors
    ///
    /// The first entry is longer than an entry may be. That does not happen with rules that this program knows.
    pub fn to_secret_bytes(&self) -> Result<Zeroizing<Vec<u8>>, TooLong> {
        let entry = self.first_entry()?;
        let sealed = self.sealed.0.as_bytes();
        let length = u32::try_from(sealed.len()).map_err(|_| TooLong)?;
        let room = BEFORE_NAMES.saturating_add(sealed.len());
        let mut body = Kept::with_room(room.saturating_add(entry.len()));
        self.first.write(&mut body);
        body.put(self.person.to_plaintext().expose());
        body.put(self.paper.to_text().as_bytes());
        body.put(self.names.secret().expose());
        body.put(&length.to_be_bytes());
        body.put(sealed);
        body.put(&entry);
        Ok(with_hash(KEPT_DOMAIN, &body.done()))
    }

    /// Reads what was kept.
    ///
    /// # Errors
    ///
    /// The bytes are not what [`NewAccount::to_secret_bytes`] wrote. One wrong bit is noticed: with other keys than
    /// the ones in the log the person would have an account that she cannot open.
    pub fn from_secret_bytes(kept: &[u8]) -> Result<NewAccount, NoKeys> {
        let mut rest = behind_hash(KEPT_DOMAIN, kept)?;
        let first = OwnDevice::read(&mut rest)?;
        let person = read_seeds(&mut rest)?;
        let (paper, rest) = rest.split_at_checked(PAPER).ok_or(NoKeys::Damaged)?;
        let paper = std::str::from_utf8(paper).map_err(|_| NoKeys::Damaged)?;
        let paper = StrongCode::parse(paper)?;
        let (names, rest) = rest.split_at_checked(NAMES).ok_or(NoKeys::Damaged)?;
        let names = Secret::from_slice(names).ok_or(NoKeys::Damaged)?;
        let (length, rest) = rest.split_first_chunk::<LENGTH>().ok_or(NoKeys::Damaged)?;
        let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|_| NoKeys::Damaged)?;
        let (sealed, entry) = rest.split_at_checked(length).ok_or(NoKeys::Damaged)?;
        let hash = names_hash(sealed);
        let sealed = SealedNames::new(sealed.to_vec()).ok_or(NoKeys::Damaged)?;
        let text = canonical_of(entry).ok_or(NoKeys::Damaged)?;
        let DecodedEntry { at, op, .. } = EntryCodec.decode(text).map_err(|_| NoKeys::Damaged)?;
        let Op::Genesis {
            owner,
            random,
            policy,
            ..
        } = op
        else {
            return Err(NoKeys::Damaged);
        };
        let drawn = Drawn {
            person,
            random,
            paper,
            names,
        };
        let new = NewAccount::of(first, owner, drawn, at, policy, |_key, _genesis| {
            Ok::<_, NoKeys>((sealed, hash))
        })?;
        // The entry names the keys, the number of the account and the hash of the names too, and all of it has to fit what stands before.
        match new.first_entry() {
            Ok(again) if again == entry => Ok(new),
            Ok(_) | Err(TooLong) => Err(NoKeys::Damaged),
        }
    }
}

impl fmt::Debug for NewAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NewAccount({}, ***)", self.account)
    }
}
