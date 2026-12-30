//! A new account with its first device.
//!
//! The first device draws everything: its own keys, the keys of the person, the code for the paper, and 16 random
//! bytes. The number of the account is a hash over the key of the device and these bytes, so nobody else can send the
//! first entry of this account.

use std::fmt;

use azlin_keys::{
    member::KeyBundle,
    strong::recovery::{StrongCode, CODE_BYTES},
};
use azlin_seams::{
    hash48, AccountId, ChainSeq, Entropy, Hash48, MemberId, RestoreEpoch, Secret, Stamp,
};
use azlin_teamlog::{account_number, AccountRandom, DecodedEntry, Op, PublicKeys, Signer};

use super::own_keys::{public_of, read_seeds, take, Kept, NoKeys, OwnDevice, SEEDS};

/// The form of the bytes that are kept.
const FORM: u8 = 1;

/// The bytes of the time in what is kept.
const TIME: usize = 8;

/// The domain of the hash over what is kept.
const KEPT_DOMAIN: &str = "azlin-new-account-kept-v1";

/// The bytes behind the form and the hash.
const BODY: usize =
    OwnDevice::KEPT + MemberId::LEN + SEEDS + AccountRandom::LEN + TIME + CODE_BYTES;

/// The bytes that [`NewAccount::to_secret_bytes`] gives: the form, a hash over the rest, the rest.
pub const KEPT_ACCOUNT: usize = 1 + HASH + BODY;

/// The bytes of a hash.
const HASH: usize = 48;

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
    paper: Secret<CODE_BYTES>,
}

impl NewAccount {
    /// Draws a new account.
    ///
    /// # Errors
    ///
    /// No random numbers.
    pub fn draw(at: Stamp, ent: &mut dyn Entropy) -> Result<NewAccount, NoKeys> {
        let first = OwnDevice::draw(ent)?;
        let member = MemberId::generate(ent)?;
        let person = KeyBundle::generate(ent)?;
        let random = AccountRandom::draw(ent)?;
        let paper = Secret::generate(ent)?;
        NewAccount::of(first, member, person, random, at, paper)
    }

    fn of(
        first: OwnDevice,
        member: MemberId,
        person: KeyBundle,
        random: AccountRandom,
        at: Stamp,
        paper: Secret<CODE_BYTES>,
    ) -> Result<NewAccount, NoKeys> {
        Ok(NewAccount {
            account: account_number(first.public().signer(), &random),
            person_public: public_of(&person)?,
            first,
            member,
            person,
            random,
            at,
            paper,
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
    pub fn paper(&self) -> StrongCode {
        StrongCode::from_secret(self.paper.duplicate())
    }

    /// The first entry of the team log. It is the same one each time.
    #[must_use]
    pub fn genesis(&self) -> DecodedEntry {
        DecodedEntry {
            account: self.account,
            seq: ChainSeq::MIN,
            prev: Hash48::ZERO,
            at: self.at,
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(self.first.id()),
            op: Op::Genesis {
                owner: self.member,
                device: self.first.id(),
                member_keys: self.person_public.clone(),
                device_keys: self.first.public().clone(),
                random: self.random,
            },
        }
    }

    /// What the program keeps until the account is open. Whoever has these bytes has the account: they belong into
    /// the keyring of the system or into a file that only this person reads.
    #[must_use]
    pub fn to_secret_bytes(&self) -> Secret<KEPT_ACCOUNT> {
        let mut body = Kept::<BODY>::new();
        self.first.write(&mut body);
        body.put(self.member.as_bytes());
        body.put(self.person.to_plaintext().expose());
        body.put(self.random.as_bytes());
        body.put(&self.at.as_secs().to_be_bytes());
        body.put(self.paper.expose());
        let body = body.done();
        let mut kept = Kept::new();
        kept.put(&[FORM]);
        kept.put(hash48(KEPT_DOMAIN, &[body.expose()]).as_bytes());
        kept.put(body.expose());
        kept.done()
    }

    /// Reads what was kept.
    ///
    /// # Errors
    ///
    /// The bytes are not what [`NewAccount::to_secret_bytes`] wrote. One wrong bit is noticed: with other keys than
    /// the ones in the log the person would have an account that she cannot open.
    pub fn from_secret_bytes(kept: &[u8]) -> Result<NewAccount, NoKeys> {
        let mut rest = kept;
        let [form] = take(&mut rest)?;
        if form != FORM {
            return Err(NoKeys::Newer);
        }
        let hash: [u8; HASH] = take(&mut rest)?;
        if hash48(KEPT_DOMAIN, &[rest]).as_bytes() != &hash {
            return Err(NoKeys::Damaged);
        }
        let first = OwnDevice::read(&mut rest)?;
        let member = MemberId::from_bytes(take(&mut rest)?);
        let person = read_seeds(&mut rest)?;
        let random = AccountRandom::from_bytes(take(&mut rest)?);
        let at = Stamp::from_secs(u64::from_be_bytes(take(&mut rest)?));
        let paper = Secret::from_slice(rest).ok_or(NoKeys::Damaged)?;
        NewAccount::of(first, member, person, random, at, paper)
    }
}

impl fmt::Debug for NewAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NewAccount({}, ***)", self.account)
    }
}
