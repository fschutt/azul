//! Opening an account, letting a device in and taking one out, as far as the devices do it: each entry goes through
//! the check that every server and every device makes (`azlin_teamlog::admit`), with real keys and real signatures.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use azlin_client::enroll::{
    arrived, shown, Arrived, NewAccount, NewDevice, NoEntry, NoKeys, NoLock, NotLetIn,
    OtherAccount, OwnDevice, SeenCode, Shown, Standing, TakeOut, TooOld, Whom, CODE_LIFE, IN_TIME,
};
use azlin_keys::EntropyError;
use azlin_regbase::{document_verifier, EntryRead, Kept, Place, ReadList};
use azlin_seams::{
    signing_input, sim::Rng, AccountId, AccountKind, ChainSeq, DeviceId, Entropy, Hash48,
    RestoreEpoch, Span, Stamp,
};
use azlin_teamlog::{
    admit, apply, entry_hash, verify_signatures, DecodedEntry, FakeDecoder, Op, RawEntry, Refusal,
    Signer, TeamState, TrustedKeys, Which, Wipe, TEAM_LOG_DOMAIN,
};

/// Random bytes that are the same in each run.
struct Drawn(Rng);

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill_bytes(out);
        Ok(())
    }
}

fn drawn(seed: u64) -> Drawn {
    Drawn(Rng::new(seed))
}

fn at(seconds: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + seconds)
}

/// The log of one account, as a device reads it.
struct Log {
    state: TeamState,
    decoder: FakeDecoder,
    ent: Drawn,
    entries: u32,
}

impl Log {
    fn empty(account: AccountId) -> Log {
        Log {
            state: TeamState::empty(account, AccountKind::Personal),
            decoder: FakeDecoder::new(),
            ent: drawn(99),
            entries: 0,
        }
    }

    /// Signs the entry with the keys of `device` and lets the log take it.
    fn take(&mut self, entry: DecodedEntry, device: &OwnDevice) -> Result<(), Refusal> {
        self.entries += 1;
        let canonical = format!("{}: {entry:?}", self.entries).into_bytes();
        let key = device.signing_key().unwrap();
        let sig = key
            .sign(&TEAM_LOG_DOMAIN, &canonical, &mut self.ent)
            .unwrap();
        let preimage = signing_input(&TEAM_LOG_DOMAIN, &canonical);
        self.decoder.register(canonical, entry.clone());
        let now = entry.at;
        let raw = RawEntry {
            account: entry.account,
            seq: entry.seq,
            prev: entry.prev,
            hash: entry_hash(&preimage),
            at: entry.at,
            epoch: entry.epoch,
            signer: entry.signer,
            op: entry.op,
            sig: sig.as_bytes().to_vec(),
            cosigs: Vec::new(),
            passkeys: Vec::new(),
            preimage,
            sealed: None,
        };
        let proposal = verify_signatures(
            &self.state,
            &raw,
            &document_verifier(),
            &TrustedKeys::none(),
            &self.decoder,
        )?;
        let admitted = admit(&self.state, &proposal, now)?;
        assert!(apply(&mut self.state, admitted).applied);
        Ok(())
    }

    /// `by` takes out the device with this id.
    fn take_out(&mut self, device: DeviceId, by: &OwnDevice, now: Stamp) {
        let head = self.state.head().unwrap();
        let entry = DecodedEntry {
            account: self.state.account(),
            seq: head.seq.next().unwrap(),
            prev: head.hash,
            at: now,
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(by.id()),
            op: Op::DeviceRemove {
                which: Which::One { device },
                wipe: Wipe::Keep,
            },
        };
        self.take(entry, by).unwrap();
    }
}

/// Anna's account, opened on her phone.
fn anna() -> (NewAccount, Log) {
    let new = NewAccount::draw(at(0), &mut drawn(1)).unwrap();
    let mut log = Log::empty(new.account());
    log.take(new.genesis(), new.first_device()).unwrap();
    (new, log)
}

fn laptop(now: Instant) -> NewDevice {
    NewDevice::draw(None, now, &mut drawn(2)).unwrap()
}

const NOTE: Hash48 = Hash48::from_bytes([5; 48]);

#[test]
fn the_first_entry_of_a_new_account_is_taken() {
    let (new, log) = anna();
    let device = log.state.device(&new.first_device().id()).unwrap();
    assert_eq!(device.member, new.member());
    assert_eq!(device.keys, *new.first_device().public());
    // The key that signs is the one that the log names.
    let signs = new.first_device().signing_key().unwrap();
    assert_eq!(signs.public(), device.keys.signer());
}

#[test]
fn nobody_else_sends_the_first_entry_of_this_account() {
    let new = NewAccount::draw(at(0), &mut drawn(1)).unwrap();
    let thief = NewAccount::draw(at(0), &mut drawn(3)).unwrap();
    // He has seen the number, and puts it above his own first entry.
    let mut entry = thief.genesis();
    entry.account = new.account();
    let mut log = Log::empty(new.account());
    assert_eq!(
        log.take(entry, thief.first_device()),
        Err(Refusal::NotItsNumber)
    );
    assert_eq!(log.take(new.genesis(), new.first_device()), Ok(()));
}

#[test]
fn an_account_that_was_kept_sends_the_same_entry_again() {
    let new = NewAccount::draw(at(0), &mut drawn(1)).unwrap();
    let kept = new.to_secret_bytes();
    let again = NewAccount::from_secret_bytes(kept.expose()).unwrap();
    assert_eq!(again.account(), new.account());
    assert_eq!(again.genesis(), new.genesis());
    assert_eq!(again.person().public(), new.person().public());
    assert!(again.paper().ct_eq(&new.paper()));
}

#[test]
fn a_damaged_file_opens_no_account() {
    let new = NewAccount::draw(at(0), &mut drawn(1)).unwrap();
    let kept = new.to_secret_bytes();
    for place in 0..kept.expose().len() {
        let mut other = *kept.expose();
        other[place] ^= 1;
        let why = if place == 0 {
            NoKeys::Newer
        } else {
            NoKeys::Damaged
        };
        let read = NewAccount::from_secret_bytes(&other);
        assert_eq!(read.err(), Some(why), "the byte {place}");
    }
    let bytes = kept.expose();
    let shorter = NewAccount::from_secret_bytes(&bytes[..bytes.len() - 1]);
    assert_eq!(shorter.err(), Some(NoKeys::Damaged));
    let longer = NewAccount::from_secret_bytes(&[bytes.as_slice(), &[0]].concat());
    assert_eq!(longer.err(), Some(NoKeys::Damaged));
    assert_eq!(
        NewAccount::from_secret_bytes(&[]).err(),
        Some(NoKeys::Damaged)
    );
}

#[test]
fn a_laptop_comes_in_through_the_phone() {
    let (new, mut log) = anna();
    let phone = new.first_device();
    let now = Instant::now();
    let laptop = laptop(now);
    let standing = |log: &Log| laptop.standing(&log.state, &new.account(), at(60));
    assert_eq!(standing(&log), Ok(Standing::NotThere));

    // What the phone reads is the text on the screen of the laptop.
    let text = laptop.code(now).unwrap().squares().unwrap().join("\n");
    let seen = SeenCode::from_text(&text).unwrap();
    assert_eq!(*seen.code(), laptop.code(now).unwrap());
    let entry = seen
        .same_words()
        .let_in(&log.state, &phone.id(), NOTE, at(60))
        .unwrap();
    log.take(entry, phone).unwrap();
    let member = new.member();
    assert_eq!(standing(&log), Ok(Standing::In { member }));

    log.take_out(laptop.own().id(), phone, at(120));
    assert_eq!(standing(&log), Ok(Standing::Out));
}

#[test]
fn a_laptop_is_not_in_when_the_entry_has_the_keys_of_somebody_else() {
    let (new, mut log) = anna();
    let now = Instant::now();
    let laptop = laptop(now);
    let thief = NewDevice::draw(None, now, &mut drawn(3)).unwrap();
    // He shows the phone a code with the laptop's id and his own keys.
    let mut code = thief.code(now).unwrap();
    code.device = laptop.own().id();
    let entry = SeenCode::new(code)
        .same_words()
        .let_in(&log.state, &new.first_device().id(), NOTE, at(60))
        .unwrap();
    log.take(entry, new.first_device()).unwrap();
    assert_eq!(
        laptop.standing(&log.state, &new.account(), at(60)),
        Ok(Standing::OtherKeys)
    );
}

#[test]
fn the_log_of_another_account_says_nothing() {
    let (new, _) = anna();
    let other = NewAccount::draw(at(0), &mut drawn(3)).unwrap();
    let mut log = Log::empty(other.account());
    log.take(other.genesis(), other.first_device()).unwrap();
    assert_eq!(
        laptop(Instant::now()).standing(&log.state, &new.account(), at(60)),
        Err(OtherAccount)
    );
}

#[test]
fn a_device_that_is_out_lets_nobody_in() {
    let (new, mut log) = anna();
    let phone = new.first_device();
    let now = Instant::now();
    let laptop = laptop(now);
    let vouched = SeenCode::new(laptop.code(now).unwrap()).same_words();
    let entry = vouched
        .let_in(&log.state, &phone.id(), NOTE, at(60))
        .unwrap();
    log.take(entry, phone).unwrap();
    log.take_out(phone.id(), laptop.own(), at(120));

    let third = NewDevice::draw(None, now, &mut drawn(4)).unwrap();
    let vouched = SeenCode::new(third.code(now).unwrap()).same_words();
    for nobody in [phone.id(), third.own().id()] {
        assert_eq!(
            vouched.let_in(&log.state, &nobody, NOTE, at(180)),
            Err(NotLetIn::Entry(NoEntry::NotIn))
        );
    }
}

#[test]
fn a_code_is_too_old_after_a_quarter_of_an_hour() {
    let now = Instant::now();
    let laptop = laptop(now);
    assert!(laptop.code(now + CODE_LIFE).is_ok());
    let later = now + CODE_LIFE + Duration::from_secs(1);
    assert_eq!(laptop.code(later), Err(TooOld));
}

#[test]
fn locking_everything_else_brings_new_keys_for_the_person() {
    let (new, log) = anna();
    let phone = new.first_device().id();
    let ent = &mut drawn(6);
    let out = TakeOut::draw(
        &log.state,
        &phone,
        Whom::AllOthers,
        Wipe::Erase,
        at(60),
        ent,
    )
    .unwrap();
    let [remove, rekey] = out.orders();
    let member = new.member();
    assert_eq!(
        *remove,
        Op::DeviceRemove {
            which: Which::AllBut {
                member,
                device: phone
            },
            wipe: Wipe::Erase,
        }
    );
    let Op::MemberRekey {
        member: whose,
        keys,
    } = rekey
    else {
        panic!("the second order is {rekey:?}");
    };
    let before = log.state.member(&member).unwrap();
    assert_eq!(*whose, member);
    assert_eq!(Some(keys.epoch), before.key_epoch.next());
    assert_ne!(Some(&keys.keys), before.keys.as_ref());
}

#[test]
fn a_device_takes_out_only_devices_of_its_person_and_not_itself() {
    let (new, log) = anna();
    let phone = new.first_device().id();
    let stranger = DeviceId::from_bytes([9; 16]);
    let draw = |me: DeviceId, whom: Whom| {
        TakeOut::draw(&log.state, &me, whom, Wipe::Keep, at(60), &mut drawn(6)).err()
    };
    assert_eq!(draw(phone, Whom::One(phone)), Some(NoLock::Itself));
    assert_eq!(draw(phone, Whom::One(stranger)), Some(NoLock::NotYours));
    assert_eq!(draw(stranger, Whom::AllOthers), Some(NoLock::NotIn));
}

/// What a device has read: the hash of each entry by its number.
struct Read(BTreeMap<u64, Hash48>);

impl ReadList for Read {
    fn restores(&self) -> RestoreEpoch {
        RestoreEpoch::ZERO
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        self.0
            .get(&seq.get())
            .map_or(EntryRead::NotReadYet, |hash| EntryRead::Hash(*hash))
    }

    fn kept_since(&self, _: RestoreEpoch) -> Kept {
        Kept::NotKnown
    }
}

#[test]
fn a_server_that_says_done_and_does_nothing_is_noticed() {
    let mine = Hash48::from_bytes([1; 48]);
    let other = Hash48::from_bytes([2; 48]);
    let said = |hash| Place {
        seq: ChainSeq::new(7),
        hash,
        restores: RestoreEpoch::ZERO,
    };
    let read = |hash: Option<Hash48>| Read(hash.map(|hash| (7, hash)).into_iter().collect());
    assert_eq!(
        shown(&mine, &said(mine), &read(Some(mine))),
        Shown::InTheLog
    );
    // "Done", and the entry never comes.
    assert_eq!(shown(&mine, &said(mine), &read(None)), Shown::NotYet);
    // Another entry stands at the place that the server named.
    assert_eq!(
        shown(&mine, &said(mine), &read(Some(other))),
        Shown::NotThere
    );
    // The server names an entry that this device did not send, also one that is in the log.
    assert_eq!(
        shown(&mine, &said(other), &read(Some(other))),
        Shown::NotThere
    );
}

#[test]
fn a_removal_that_was_kept_back_is_told_to_the_person() {
    assert_eq!(arrived(at(0), at(0)), Arrived::InTime);
    assert_eq!(arrived(at(0), at(IN_TIME.as_secs())), Arrived::InTime);
    assert_eq!(
        arrived(at(0), at(IN_TIME.as_secs() + 1)),
        Arrived::Late(Span::secs(IN_TIME.as_secs() + 1))
    );
    // A stamp before the sending: the two times are both the servers', and differ by the way of one message.
    assert_eq!(arrived(at(5), at(0)), Arrived::InTime);
}
