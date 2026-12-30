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
use azlin_seams::{AccountId, AccountKind, Entropy, Epoch, MemberId, Secret, Stamp};
use azlin_teamlog::{
    account_number, canonical_of, AccountRandom, DecodedEntry, EntryCodec, EntryDecoder, Op,
    PublicKeys, Signer, TooLong,
};
use azlin_wire::{
    ids::Voucher,
    values::Setting,
    verbs::{Adding, TeamChange, TeamLogAppend},
};
use azul_crypto::policy::Policy;
use zeroize::Zeroizing;

use super::{
    entry::{sign_all, NoEntry, Spot},
    own_keys::{behind_hash, public_of, read_seeds, with_hash, Kept, NoKeys, OwnDevice, SEEDS},
    person::{change_of, strong_of, way_for_log},
};

/// The letters of a code, with the hyphens between its 13 groups.
const PAPER: usize = 13 * 4 + 12;

/// The bytes of the key of the names.
const NAMES: usize = 32;

/// The domain of the hash over what is kept.
const KEPT_DOMAIN: &str = "azlin-new-account-kept-v1";

/// What is kept, without the first entry at its end: the length of an entry differs.
const BEFORE_ENTRY: usize = OwnDevice::KEPT + SEEDS + PAPER + NAMES;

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
    random: AccountRandom,
    /// The time that stands in the first entries. It is kept, because the same entries have to come out again.
    at: Stamp,
    /// The rules of the account, for the same reason: a newer version of the program can begin with others.
    rules: Rules,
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
    /// Draws a new account, with the usual rules for this kind of account.
    ///
    /// # Errors
    ///
    /// No random numbers.
    pub fn draw(kind: AccountKind, at: Stamp, ent: &mut dyn Entropy) -> Result<NewAccount, NoKeys> {
        let first = OwnDevice::draw(ent)?;
        let member = MemberId::generate(ent)?;
        let drawn = Drawn {
            person: KeyBundle::generate(ent)?,
            random: AccountRandom::draw(ent)?,
            paper: StrongCode::generate(ent)?,
            names: Secret::generate(ent)?,
        };
        NewAccount::of(first, member, drawn, at, Rules::defaults(kind))
    }

    fn of(
        first: OwnDevice,
        member: MemberId,
        drawn: Drawn,
        at: Stamp,
        rules: Rules,
    ) -> Result<NewAccount, NoKeys> {
        let Drawn {
            person,
            random,
            paper,
            names,
        } = drawn;
        let account = account_number(first.public().signer(), &random);
        Ok(NewAccount {
            account,
            names: NamesKey::of(&account, names),
            person_public: public_of(&person)?,
            first,
            member,
            person,
            random,
            at,
            paper,
            rules,
        })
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

    /// Everything that the first change of the log has: the first entry, the first set of ways back, and the key of the
    /// person, sealed to this device and to the paper. The account has a way back from its first moment.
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
        let policy = Policy::strongest().at(self.at.as_secs());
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
            Spot::first(self.account),
            (Signer::Device(self.first.id()), &self.first.signing_key()?),
            self.at,
            vec![self.genesis(), recovery],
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
        change_of(entries, envelopes, &person, Setting::Unset)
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

    /// The order of the first entry.
    fn genesis(&self) -> Op {
        Op::Genesis {
            owner: self.member,
            device: self.first.id(),
            member_keys: self.person_public.clone(),
            device_keys: self.first.public().clone(),
            random: self.random,
            policy: self.rules.clone(),
            names_key: self.names.id(),
        }
    }

    /// The bytes of the first entry that are signed.
    fn first_entry(&self) -> Result<Vec<u8>, TooLong> {
        let signer = Signer::Device(self.first.id());
        Spot::first(self.account).entry(signer, self.at, self.genesis())
    }

    /// What the program keeps until the account is open: the secrets, and behind them the first entry as it is signed.
    /// Whoever has these bytes has the account: they belong into the keyring of the system or into a file that only
    /// this person reads.
    ///
    /// # Errors
    ///
    /// The first entry is longer than an entry may be. That does not happen with rules that this program knows.
    pub fn to_secret_bytes(&self) -> Result<Zeroizing<Vec<u8>>, TooLong> {
        let entry = self.first_entry()?;
        let mut body = Kept::with_room(BEFORE_ENTRY.saturating_add(entry.len()));
        self.first.write(&mut body);
        body.put(self.person.to_plaintext().expose());
        body.put(self.paper.to_text().as_bytes());
        body.put(self.names.secret().expose());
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
        let (paper, entry) = rest.split_at_checked(PAPER).ok_or(NoKeys::Damaged)?;
        let paper = std::str::from_utf8(paper).map_err(|_| NoKeys::Damaged)?;
        let paper = StrongCode::parse(paper)?;
        let (names, entry) = entry.split_at_checked(NAMES).ok_or(NoKeys::Damaged)?;
        let names = Secret::from_slice(names).ok_or(NoKeys::Damaged)?;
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
        let new = NewAccount::of(first, owner, drawn, at, policy)?;
        // The entry names the keys and the number of the account too, and all of it has to fit the secrets.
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
