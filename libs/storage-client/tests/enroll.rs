//! Opening an account, letting a device in and taking one out, as far as the devices do it: each change goes through
//! the check that every server and every device makes (`azlin_teamlog::admit`), with real keys and real signatures.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use azlin_chain::ChainRefusal;
use azlin_client::{
    enroll::{
        arrived, lock_without_new_key, missing_wraps, new_ways, paper_text, person_key, shown,
        take_app_out, Arrived, BadNote, DeviceNote, Foreknown, Inside, NewAccount, NewApp,
        NewDevice, NewWays, NoEntry, NoKeys, NoLock, NoPaper, NoPersonKey, NotLetIn, OldDevices,
        OtherAccount, OwnDevice, Paper, Renewed, SeenCode, Shown, SignOut, SpaceNote, Standing,
        TakeOut, TooOld, WayBack, WayStanding, Whom, WithKey, CODE_LIFE, IN_TIME,
    },
    first::{AccountAddress, AzlinText},
    new_keys::names::{EntryNames, Name, Names, NoNames},
    signed_in::{OpensWith, TeamLog},
};
use azlin_keys::{
    strong::{
        person::{open_person_key, KeyWrap, PersonKey, WrapName},
        recovery::{StrongCode, WayForm, WayOwner},
        KeyBundle, StrongEnvelope, StrongKeys, StrongPublic,
    },
    EntropyError,
};
use azlin_policy::Policy as Rules;
use azlin_regbase::{
    document_verifier, sign_key_proof, verify_key_proof, AsksFrom, CosignedBy, Cosigner, EntryRead,
    Exporter, Kept, Place, ProofError, ProofKeys, ReadList, SealPublic,
};
use azlin_seams::{
    sim::Rng, AccountId, AccountKind, ChainSeq, Entropy, Epoch, Hash48, KeyId, MemberKind,
    RestoreEpoch, SpaceId, Span, Stamp,
};
use azlin_sync_node::{Served, Version};
use azlin_teamlog::{
    admit, apply, canonical_of, entry_bytes, read_entry, settle, verify_signatures, BadChange,
    DecodedEntry, EntryCodec, EntryDecoder, KeyStands, MemberState, Op, Refusal, Role, SentEntry,
    Signer, TeamState, TrustedKeys, Wipe, TEAM_LOG_DOMAIN,
};
use azlin_wire::{
    values::{List, SealedNote, Setting, Signatures, TeamEntryBytes},
    verbs::{KeyOf, MissingWrap, TeamChange, TeamEntry, TeamRow, WrapKind, WrappedKey},
};
use azul_crypto::policy::Policy;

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

fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

/// The names with which somebody opens an account. Her device has none here.
fn called(person: &str) -> EntryNames {
    EntryNames::Person {
        name: name(person),
        mail: None,
        device: None,
    }
}

fn at(seconds: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + seconds)
}

fn policy() -> Policy {
    Policy::strongest().at(at(0).as_secs())
}

/// A device that does not know what the server has. It makes every envelope again.
const NOTHING: &BTreeSet<WrapName> = &BTreeSet::new();

/// The storage of one account: the log, the wrapped keys, and the note of the newest device.
struct Server {
    log: TeamState,
    /// The same log, as a device has read it that asks each time when something new is in it.
    read: TeamLog,
    keys: Vec<WrappedKey>,
    /// The hash of the note, as the newest `device_add` names it.
    named: Option<Hash48>,
    note: Option<SealedNote>,
}

impl Server {
    fn empty(account: AccountId) -> Server {
        Server {
            log: TeamState::empty(account),
            read: TeamLog::new(account, TrustedKeys::none()),
            keys: Vec::new(),
            named: None,
            note: None,
        }
    }

    /// Takes the whole change, or nothing of it.
    fn take(&mut self, change: &TeamChange, now: Stamp) -> Result<(), Refusal> {
        let mut log = self.log.clone();
        let mut named = self.named;
        let mut rows = Vec::new();
        for entry in change.entries.as_slice() {
            let along = entry.cosigners.as_slice().iter();
            let raw = read_entry(SentEntry {
                entry: entry.entry.as_bytes().to_vec(),
                signatures: entry.signatures.as_bytes().to_vec(),
                cosigners: along
                    .map(|of| (of.by, of.signatures.as_bytes().to_vec()))
                    .collect(),
                passkeys: Vec::new(),
                names: match &entry.names {
                    Setting::Is(sealed) => Some(sealed.as_bytes().to_vec()),
                    Setting::Unset => None,
                },
            })
            .unwrap();
            if let Op::DeviceAdd { note, .. } = &raw.op {
                named = *note;
            }
            let trusted = TrustedKeys::none();
            let proposal =
                verify_signatures(&log, &raw, &document_verifier(), &trusted, &EntryCodec)?;
            let admitted = admit(&log, &proposal, now)?;
            assert!(apply(&mut log, admitted).applied);
            rows.push(TeamRow {
                seq: raw.seq,
                time: now,
                entry: entry.clone(),
            });
        }
        self.read.take(&rows, now).unwrap();
        self.log = log;
        self.named = named;
        for key in change.keys.as_slice() {
            // An envelope that lies there already stays as it is.
            if self.keys.iter().all(|old| old.place() != key.place()) {
                self.keys.push(key.clone());
            }
        }
        if let Setting::Is(note) = &change.note {
            self.note = Some(note.clone());
        }
        Ok(())
    }

    fn place(&self) -> Place {
        let head = self.log.head().unwrap();
        Place {
            seq: head.seq,
            hash: head.hash,
            restores: RestoreEpoch::ZERO,
        }
    }

    /// The next entry of the log with an order of an administrator.
    fn next(&self, by: &OwnDevice, op: Op, now: Stamp) -> DecodedEntry {
        DecodedEntry {
            account: self.log.account(),
            seq: self.log.tip().next_seq().unwrap(),
            prev: self.place().hash,
            at: now,
            epoch: RestoreEpoch::ZERO,
            signer: Signer::Device(by.id()),
            op,
            names: None,
        }
    }

    /// What `me` tells a device that it lets in now.
    fn note_of_today(&self) -> DeviceNote {
        DeviceNote {
            team: self.place(),
            spaces: vec![
                SpaceNote {
                    space: SpaceId::from_bytes([1; 16]),
                    chain: Place {
                        seq: ChainSeq::new(4),
                        hash: Hash48::from_bytes([4; 48]),
                        restores: RestoreEpoch::ZERO,
                    },
                    files: Some(Served {
                        version: Version::new(900).unwrap(),
                        restore_epoch: RestoreEpoch::ZERO,
                        value_hash: Hash48::from_bytes([9; 48]),
                    }),
                },
                SpaceNote {
                    space: SpaceId::from_bytes([2; 16]),
                    chain: self.place(),
                    files: None,
                },
            ],
        }
    }

    /// What a device does with the log that it has read at this moment.
    fn inside<'a>(&self, me: &'a OwnDevice, person: &'a KeyBundle, now: Stamp) -> WithKey<'a> {
        let mut read = self.read.clone();
        read.take(&[], now).unwrap();
        WithKey::of(&read, me, person, NOTHING, now).unwrap()
    }

    fn key_of(&self, me: &OwnDevice, now: Stamp) -> Result<KeyBundle, NoPersonKey> {
        person_key(&self.log, me, &self.keys, now)
    }

    /// The key of the person, opened with the code on the paper and with no device of hers.
    fn key_by_paper(&self, new: &NewAccount, now: Stamp) -> KeyBundle {
        let way = way_of(owner_of(new), new.paper());
        way.person_key(&self.log, &self.keys, now).unwrap()
    }

    /// Nobody asks for a while, and the clock goes on.
    fn waits_until(&mut self, now: Stamp) {
        settle(&mut self.log, now);
    }
}

fn owner_of(new: &NewAccount) -> WayOwner {
    WayOwner {
        account: new.account(),
        member: new.member(),
    }
}

fn way_of(owner: WayOwner, code: &StrongCode) -> WayBack {
    WayBack::by_code(&owner, code, WayForm::ForTests, at(0)).unwrap()
}

/// Both public halves of the key of a person. Two keys are the same one when these are.
fn public_of(key: &KeyBundle) -> StrongPublic {
    StrongKeys::from_bundle(key).unwrap().public().unwrap()
}

fn strong(keys: &azlin_teamlog::PublicKeys) -> StrongPublic {
    StrongPublic::from_bytes(&keys.columns().to_bytes()).unwrap()
}

/// Anna's account, opened on her phone.
fn anna() -> (NewAccount, Server) {
    let new =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
    let mut server = Server::empty(new.account());
    server.take(&first_change(&new), at(0)).unwrap();
    (new, server)
}

fn first_change(new: &NewAccount) -> TeamChange {
    new.first_change(WayForm::ForTests, &mut drawn(5)).unwrap()
}

fn laptop(now: Instant) -> NewDevice {
    NewDevice::draw(None, now, &mut drawn(2)).unwrap()
}

/// Anna's phone lets this device in, after she has compared the words.
fn let_in(server: &mut Server, new: &NewAccount, device: &NewDevice, now: Stamp) {
    let vouched = SeenCode::new(device.code(Instant::now()).unwrap()).same_words();
    let inside = server.inside(new.first_device(), new.person(), now);
    let change = vouched
        .let_in(&inside, &server.note_of_today(), &mut drawn(7))
        .unwrap();
    server.take(&change, now).unwrap();
}

/// The first entry of a change, as whoever reads it sees it.
fn first_entry(change: &TeamChange) -> DecodedEntry {
    let entry = change.entries.as_slice().first().unwrap();
    EntryCodec
        .decode(canonical_of(entry.entry.as_bytes()).unwrap())
        .unwrap()
}

/// A change with this one entry, signed by `by`.
fn signed(entry: &DecodedEntry, by: &OwnDevice) -> TeamChange {
    signed_along(entry, by, &[])
}

/// The same, and the devices of `along` sign it too.
fn signed_along(entry: &DecodedEntry, by: &OwnDevice, along: &[&OwnDevice]) -> TeamChange {
    let bytes = entry_bytes(entry).unwrap();
    let text = canonical_of(&bytes).unwrap();
    let signed_by = |device: &OwnDevice| {
        let key = device.signing_key().unwrap();
        key.sign(&TEAM_LOG_DOMAIN, text, &mut drawn(99)).unwrap()
    };
    let signatures = signed_by(by);
    let along = along.iter().map(|device| Cosigner {
        by: CosignedBy::Device {
            device: device.id(),
        },
        signatures: signed_by(device),
    });
    TeamChange {
        entries: List::new(vec![TeamEntry {
            entry: TeamEntryBytes::new(bytes.clone()).unwrap(),
            signatures: Signatures::new(signatures.as_bytes().to_vec()).unwrap(),
            cosigners: List::new(along.collect()).unwrap(),
            passkeys: List::new(Vec::new()).unwrap(),
            names: Setting::Unset,
        }])
        .unwrap(),
        keys: List::new(Vec::new()).unwrap(),
        note: Setting::Unset,
    }
}

#[test]
fn a_new_account_with_one_device_signs_in() {
    let (new, server) = anna();
    let phone = new.first_device();
    let row = server.log.device(&phone.id()).unwrap();
    assert_eq!(row.member, new.member());

    // What the phone signs for its first credential is good with the key in the log, on this connection alone.
    let here = Exporter::from_bytes([1; Exporter::LEN]);
    let elsewhere = Exporter::from_bytes([2; Exporter::LEN]);
    let key = phone.signing_key().unwrap();
    let (account, id) = (new.account(), phone.id());
    let refresh = AsksFrom::Device {
        device: id,
        last: None,
        attempt: 1,
    };
    let ent = &mut drawn(8);
    let proof = sign_key_proof(&refresh, &account, &here, &key, ent).unwrap();
    let keys = ProofKeys {
        public: row.keys.signer(),
        hardware: None,
    };
    let check = |on| verify_key_proof(&refresh, &account, on, &keys, &proof);
    assert_eq!(check(&here), Ok(()));
    assert_eq!(check(&elsewhere), Err(ProofError::Bad));

    // The key of the person is there for the phone and for the paper, and it is the one in the log.
    let public = public_of(new.person());
    assert_eq!(public_of(&server.key_of(phone, at(1)).unwrap()), public);
    assert_eq!(public_of(&server.key_by_paper(&new, at(1))), public);
}

#[test]
fn nobody_else_opens_this_account() {
    let new =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
    let thief = NewAccount::draw(
        AccountKind::Personal,
        &called("Mallory"),
        at(0),
        &mut drawn(3),
    )
    .unwrap();
    let mut server = Server::empty(new.account());
    let theirs = first_change(&thief);
    assert_eq!(
        server.take(&theirs, at(0)),
        Err(Refusal::Chain(ChainRefusal::WrongChain))
    );
    // He has seen the number, and puts it above his own first entry.
    let mut entry = first_entry(&theirs);
    entry.account = new.account();
    assert_eq!(
        server.take(&signed(&entry, thief.first_device()), at(0)),
        Err(Refusal::NotItsNumber)
    );
    assert_eq!(server.take(&first_change(&new), at(0)), Ok(()));
}

#[test]
fn an_account_that_was_kept_sends_the_same_entries_again() {
    let new =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
    let kept = new.to_secret_bytes().unwrap();
    let again = NewAccount::from_secret_bytes(&kept).unwrap();
    assert_eq!(again.account(), new.account());
    let entries = |account: &NewAccount, seed| {
        let change = account
            .first_change(WayForm::ForTests, &mut drawn(seed))
            .unwrap();
        let entries = change.entries.into_vec();
        entries
            .into_iter()
            .map(|entry| (entry.entry.as_bytes().to_vec(), entry.names))
            .collect::<Vec<_>>()
    };
    // The random numbers of the second time are others.
    assert_eq!(entries(&again, 11), entries(&new, 12));
    assert_eq!(public_of(again.person()), public_of(new.person()));
    assert!(again.paper().ct_eq(new.paper()));
}

/// Anna has drawn an account for herself and printed the paper, and then the invitation of her company comes. The account begins with
/// the rules of a team, and nothing that she has in her hands is worthless.
#[test]
fn an_account_that_was_drawn_for_a_person_begins_as_a_team_with_the_same_paper() {
    let person =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
    let kept = person.to_secret_bytes().unwrap();
    let team = NewAccount::from_secret_bytes(&kept)
        .unwrap()
        .with_rules_of(AccountKind::Team);
    // The app is closed before it has sent the account, and it goes on with what it wrote down.
    let team = NewAccount::from_secret_bytes(&team.to_secret_bytes().unwrap()).unwrap();
    assert_eq!(team.account(), person.account());
    assert_eq!(team.member(), person.member());
    assert_eq!(team.first_device().id(), person.first_device().id());
    assert!(team.paper().ct_eq(person.paper()));

    let mut server = Server::empty(person.account());
    server.take(&first_change(&team), at(0)).unwrap();
    // The two kinds differ in their rules. Otherwise the line below would say nothing.
    let rules = Rules::defaults(AccountKind::Team);
    assert_ne!(rules, Rules::defaults(AccountKind::Personal));
    assert_eq!(server.log.policy(), &rules);
    // The paper was printed, and the names were sealed, before the rules changed.
    let public = public_of(person.person());
    assert_eq!(public_of(&server.key_by_paper(&person, at(1))), public);
    let names = names_in(&server, &person);
    assert_eq!(names.person(&person.member()), Some(&name("Anna")));
}

/// The names as Anna reads them with what the servers have for her.
fn names_in(server: &Server, new: &NewAccount) -> Names {
    names_with(server, new, &server.keys)
}

fn names_with(server: &Server, new: &NewAccount, wraps: &[WrappedKey]) -> Names {
    let anna = OpensWith::new(new.member(), [new.person()]).unwrap();
    Names::read(&server.read, &anna, wraps, at(60))
}

/// Anna's phone opens the account, and later it lets her laptop in. Both names stand in the log, and whoever has no key
/// sees none of them.
#[test]
fn a_name_is_read_by_whoever_has_the_key_of_the_names() {
    let (new, mut server) = anna();
    let names = names_in(&server, &new);
    assert_eq!(names.person(&new.member()), Some(&name("Anna")));

    let laptop = laptop(Instant::now());
    let code = laptop.code(Instant::now()).unwrap();
    let vouched = SeenCode::new(code).same_words();
    let vouched = vouched.called(name("Anna's laptop"));
    let inside = server.inside(new.first_device(), new.person(), at(60));
    let change = vouched.let_in(
        &inside.with_names(&names),
        &server.note_of_today(),
        &mut drawn(7),
    );
    server.take(&change.unwrap(), at(60)).unwrap();
    let id = laptop.own().id();
    let anybody = names_with(&server, &new, &[]);
    assert_eq!(
        names_in(&server, &new).device(&id),
        Some(&name("Anna's laptop"))
    );
    assert_eq!(
        (anybody.person(&new.member()), anybody.device(&id)),
        (None, None)
    );
}

/// A device that nobody has given the key of the names yet lets another one in all the same. The names of another account count
/// for none: nobody in this one could open what is sealed with its key.
#[test]
fn a_device_without_the_key_of_the_names_lets_a_device_in_without_a_name() {
    let (new, server) = anna();
    let other =
        NewAccount::draw(AccountKind::Personal, &called("Eve"), at(0), &mut drawn(3)).unwrap();
    let mut of_other = Server::empty(other.account());
    of_other.take(&first_change(&other), at(0)).unwrap();
    let laptop = laptop(Instant::now());
    let code = laptop.code(Instant::now()).unwrap();
    let vouched = SeenCode::new(code).same_words();
    let vouched = vouched.called(name("Anna's laptop"));
    for names in [Names::default(), names_in(&of_other, &other)] {
        let inside = server.inside(new.first_device(), new.person(), at(60));
        let change = vouched.let_in(
            &inside.with_names(&names),
            &server.note_of_today(),
            &mut drawn(7),
        );
        let entry = change.unwrap().entries.into_vec().remove(0);
        assert_eq!(entry.names, Setting::Unset);
    }
}

#[test]
fn an_account_is_opened_by_a_person_and_not_by_a_group() {
    let group = EntryNames::Group {
        name: name("Sales"),
    };
    let refused = NewAccount::draw(AccountKind::Personal, &group, at(0), &mut drawn(1));
    assert_eq!(refused.err(), Some(NoEntry::Names(NoNames::OtherEntry)));
}

/// The clock of Anna's computer was a year ahead when she began. She sets it right, and the same paper opens the account.
#[test]
fn a_clock_that_was_wrong_at_the_beginning_costs_no_account() {
    let next_year = at(365 * 86_400);
    let ent = &mut drawn(1);
    let new = NewAccount::draw(AccountKind::Personal, &called("Anna"), next_year, ent).unwrap();
    let new = NewAccount::from_secret_bytes(&new.to_secret_bytes().unwrap()).unwrap();
    let mut server = Server::empty(new.account());
    let ahead = server.take(&first_change(&new), at(0));
    assert!(
        matches!(ahead, Err(Refusal::SignedAhead { .. })),
        "{ahead:?}"
    );

    let never = RestoreEpoch::ZERO;
    let change = new.first_change_at(at(0), never, WayForm::ForTests, &mut drawn(5));
    server.take(&change.unwrap(), at(0)).unwrap();
    let public = public_of(new.person());
    assert_eq!(public_of(&server.key_by_paper(&new, at(1))), public);
}

/// Changes each byte of what was kept, cuts it and adds to it, and reads it again.
fn no_damage_is_taken<T>(kept: &[u8], read: impl Fn(&[u8]) -> Result<T, NoKeys>) {
    assert!(read(kept).is_ok());
    for place in 0..kept.len() {
        let mut other = kept.to_vec();
        other[place] ^= 1;
        let why = if place == 0 {
            NoKeys::Newer
        } else {
            NoKeys::Damaged
        };
        assert_eq!(read(&other).err(), Some(why), "the byte {place}");
    }
    for other in [&kept[..kept.len() - 1], &[kept, &[0]].concat(), &[]] {
        assert_eq!(read(other).err(), Some(NoKeys::Damaged));
    }
}

#[test]
fn a_damaged_file_opens_no_account_and_no_device() {
    let new =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
    let kept = new.to_secret_bytes().unwrap();
    no_damage_is_taken(&kept, NewAccount::from_secret_bytes);
    let kept = new.first_device().to_secret_bytes();
    no_damage_is_taken(&kept, OwnDevice::from_secret_bytes);
}

#[test]
fn a_device_that_was_kept_signs_with_the_key_in_the_log() {
    let laptop = laptop(Instant::now());
    let public = laptop.own().public().clone();
    let own = laptop.into_own();
    let kept = own.to_secret_bytes();
    let again = OwnDevice::from_secret_bytes(&kept).unwrap();
    assert_eq!(again.id(), own.id());
    assert_eq!(*again.public(), public);
    assert_eq!(again.signing_key().unwrap().public(), public.signer());
}

#[test]
fn a_laptop_comes_in_through_the_phone() {
    let (new, mut server) = anna();
    let phone = new.first_device();
    let now = Instant::now();
    let laptop = laptop(now);
    let account = new.account();
    let standing = |server: &Server| laptop.standing(&server.log, &account, at(60));
    assert_eq!(standing(&server), Ok(Standing::NotThere));

    // What the phone reads is the text on the screen of the laptop.
    let text = laptop.code(now).unwrap().squares().unwrap().join("\n");
    let seen = SeenCode::from_text(&text).unwrap();
    assert_eq!(*seen.code(), laptop.code(now).unwrap());
    let note = server.note_of_today();
    let inside = server.inside(phone, new.person(), at(60));
    let change = seen
        .same_words()
        .let_in(&inside, &note, &mut drawn(7))
        .unwrap();
    server.take(&change, at(60)).unwrap();
    let member = new.member();
    assert_eq!(standing(&server), Ok(Standing::In { member }));

    // It has the key of the person, and it knows how far the lists went.
    let key = server.key_of(laptop.own(), at(61)).unwrap();
    assert_eq!(public_of(&key), public_of(new.person()));
    let (named, came) = (server.named.as_ref(), server.note.as_ref());
    assert_eq!(
        DeviceNote::open(&policy(), &account, laptop.own(), named, came),
        Ok(Foreknown::Places(note))
    );
}

#[test]
fn a_laptop_is_not_in_when_the_entry_has_the_keys_of_somebody_else() {
    let (new, mut server) = anna();
    let now = Instant::now();
    let laptop = laptop(now);
    let thief = NewDevice::draw(None, now, &mut drawn(3)).unwrap();
    // He shows the phone a code with the laptop's id and his own keys.
    let mut code = thief.code(now).unwrap();
    code.device = laptop.own().id();
    let inside = server.inside(new.first_device(), new.person(), at(60));
    let change = SeenCode::new(code)
        .same_words()
        .let_in(&inside, &server.note_of_today(), &mut drawn(7))
        .unwrap();
    server.take(&change, at(60)).unwrap();
    assert_eq!(
        laptop.standing(&server.log, &new.account(), at(60)),
        Ok(Standing::OtherKeys)
    );
}

#[test]
fn the_log_of_another_account_says_nothing() {
    let (new, _) = anna();
    let other = NewAccount::draw(
        AccountKind::Personal,
        &called("Mallory"),
        at(0),
        &mut drawn(3),
    )
    .unwrap();
    let mut server = Server::empty(other.account());
    server.take(&first_change(&other), at(0)).unwrap();
    assert_eq!(
        laptop(Instant::now()).standing(&server.log, &new.account(), at(60)),
        Err(OtherAccount)
    );
}

#[test]
fn a_note_that_a_server_changed_or_held_back_is_an_alarm() {
    let (new, mut server) = anna();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let named = server.named.unwrap();
    let note = server.note.clone().unwrap();
    let open = |own: &OwnDevice, named: Option<&Hash48>, came: Option<&SealedNote>| {
        DeviceNote::open(&policy(), &new.account(), own, named, came)
    };
    let own = laptop.own();
    assert_eq!(open(own, Some(&named), None), Err(BadNote::HeldBack));
    assert_eq!(open(own, None, Some(&note)), Err(BadNote::NobodyWroteIt));
    assert_eq!(open(own, None, None), Ok(Foreknown::Nothing));

    // The server knows the public key of the laptop, so it can seal a note of its own to it.
    let mut other = Server::empty(new.account());
    other.take(&first_change(&new), at(0)).unwrap();
    let vouched = SeenCode::new(laptop.code(Instant::now()).unwrap()).same_words();
    let older = DeviceNote {
        spaces: Vec::new(),
        ..other.note_of_today()
    };
    let inside = other.inside(new.first_device(), new.person(), at(60));
    let change = vouched.let_in(&inside, &older, &mut drawn(8)).unwrap();
    let Setting::Is(theirs) = change.note else {
        panic!("a device that comes in gets a note");
    };
    assert_eq!(
        open(own, Some(&named), Some(&theirs)),
        Err(BadNote::Changed)
    );

    // The note of another device, with its right hash.
    let third = NewDevice::draw(None, Instant::now(), &mut drawn(4)).unwrap();
    assert_eq!(
        open(third.own(), Some(&named), Some(&note)),
        Err(BadNote::Unreadable)
    );
}

#[test]
fn a_key_that_a_server_made_up_is_not_taken() {
    let (new, mut server) = anna();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let own = laptop.own();
    let right = std::mem::take(&mut server.keys);
    assert_eq!(
        server.key_of(own, at(61)).err(),
        Some(NoPersonKey::NotGiven)
    );

    // Mallory's laptop has an envelope of Mallory's phone. The server puts it under the name of Anna's.
    let mallory = NewAccount::draw(
        AccountKind::Personal,
        &called("Mallory"),
        at(0),
        &mut drawn(3),
    )
    .unwrap();
    let mut theirs = Server::empty(mallory.account());
    theirs.take(&first_change(&mallory), at(0)).unwrap();
    let_in(&mut theirs, &mallory, &laptop, at(60));
    let member = new.member();
    let renamed = theirs.keys.iter().map(|key| WrappedKey {
        of: KeyOf::Member { member },
        ..key.clone()
    });
    server.keys = renamed.collect();
    let taken = server.key_of(own, at(61));
    assert!(matches!(taken, Err(NoPersonKey::NotYours(_))), "{taken:?}");

    server.keys = right;
    assert!(server.key_of(own, at(61)).is_ok());
}

/// The laptop is in the log, and the servers have no key for it. It could not come in with one when it had to wait.
#[test]
fn a_device_without_the_key_gets_it_from_another_one() {
    let (new, mut server) = anna();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let to = KeyId::of_kem(&laptop.own().strong().unwrap().public().unwrap().kem);
    server.keys.retain(|key| key.recipient != to);
    let without = server.key_of(laptop.own(), at(120)).err();
    assert_eq!(without, Some(NoPersonKey::NotGiven));

    let kind = WrapKind::MemberKey;
    let laptops = MissingWrap {
        kind,
        recipient: to,
    };
    let of_a_stranger = MissingWrap {
        kind,
        recipient: KeyId::from_bytes([7; 32]),
    };
    let ent = &mut drawn(9);
    let inside = server.inside(new.first_device(), new.person(), at(120));
    let none = missing_wraps(&inside, &[of_a_stranger], ent).unwrap();
    assert_eq!(none, None);
    let wraps = missing_wraps(&inside, &[of_a_stranger, laptops], ent).unwrap();
    let wraps = wraps.unwrap().keys.into_vec();
    assert_eq!(wraps.len(), 1);
    server.keys.extend(wraps);
    let key = server.key_of(laptop.own(), at(121)).unwrap();
    assert_eq!(public_of(&key), public_of(new.person()));
}

/// Somebody has found Anna's paper and brings his tablet in with it. It waits for two days, so that she can stop it. A
/// server that was broken into says to her phone that the tablet has no key yet, and the phone gives it none.
#[test]
fn a_device_that_waits_gets_no_key_whatever_a_server_asks_for() {
    const TWO_DAYS: u64 = 2 * 86_400;
    let (anna, mut server) = anna();
    let way = way_of(owner_of(&anna), anna.paper());
    let tablet = NewDevice::draw(None, Instant::now(), &mut drawn(3)).unwrap();
    let change = way
        .bring_in(
            &server.log,
            tablet.own(),
            OldDevices::Stay,
            at(60),
            &mut drawn(20),
        )
        .unwrap();
    server.take(&change, at(60)).unwrap();

    let missing = MissingWrap {
        kind: WrapKind::MemberKey,
        recipient: KeyId::of_kem(&strong(tablet.own().public()).kem),
    };
    let made = |server: &Server, now| {
        let inside = server.inside(anna.first_device(), anna.person(), now);
        let wraps = missing_wraps(&inside, &[missing], &mut drawn(9)).unwrap();
        wraps.map(|wraps| wraps.keys.as_slice().len())
    };
    server.waits_until(at(60 + TWO_DAYS - 1));
    assert_eq!(made(&server, at(60 + TWO_DAYS - 1)), None);

    // She did not stop it, so it is a device of hers like the others.
    server.waits_until(at(60 + TWO_DAYS));
    assert_eq!(made(&server, at(60 + TWO_DAYS)), Some(1));
}

/// Anna stops the tablet on her laptop, a minute before its two days are over. Her phone has read the log a minute before
/// that, and by its clock the tablet is in.
#[test]
fn a_phone_that_has_not_read_the_stop_gives_the_tablet_no_key() {
    const TWO_DAYS: u64 = 2 * 86_400;
    let (anna, mut server) = anna();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &anna, &laptop, at(30));
    let way = way_of(owner_of(&anna), anna.paper());
    let tablet = NewDevice::draw(None, Instant::now(), &mut drawn(3)).unwrap();
    let ent = &mut drawn(20);
    let change = way.bring_in(&server.log, tablet.own(), OldDevices::Stay, at(60), ent);
    server.take(&change.unwrap(), at(60)).unwrap();
    let missing = MissingWrap {
        kind: WrapKind::MemberKey,
        recipient: KeyId::of_kem(&strong(tablet.own().public()).kem),
    };
    let (phone, over) = (anna.first_device(), 60 + TWO_DAYS);
    let mut read = server.read.clone();
    read.take(&[], at(over - 120)).unwrap();

    let whom = Whom::One(tablet.own().id());
    let on_laptop = server.inside(laptop.own(), anna.person(), at(over - 60));
    let stop = TakeOut::make(&on_laptop, whom, Wipe::Keep, &mut drawn(21)).unwrap();
    server.take(stop.change(), at(over - 60)).unwrap();

    // What the phone has read is five minutes old, and that is good for a key. But it counts as of the time when it was
    // read, and then the tablet still had to wait.
    let inside = |now| WithKey::of(&read, phone, anna.person(), NOTHING, now);
    let now = inside(at(over + 180)).unwrap();
    let wraps = missing_wraps(&now, &[missing], &mut drawn(9));
    assert_eq!(wraps.unwrap(), None);
    // Ten minutes are the most.
    assert!(inside(at(over + 480)).is_ok());
    assert_eq!(inside(at(over + 481)).err(), Some(NoEntry::LogOld));
}

/// A phone that was away for an hour does nothing by the log from before. Somebody may be out since, or somebody new in.
#[test]
fn a_device_signs_nothing_behind_a_log_that_it_did_not_read_just_now() {
    let (new, server) = anna();
    let phone = new.first_device();
    let inside = |read: &TeamLog, now| WithKey::of(read, phone, new.person(), NOTHING, now).err();
    assert_eq!(inside(&server.read, at(600)), None);
    assert_eq!(inside(&server.read, at(3600)), Some(NoEntry::LogOld));
    let nothing_read = TeamLog::new(new.account(), TrustedKeys::none());
    assert_eq!(inside(&nothing_read, at(0)), Some(NoEntry::LogOld));

    // The entry has the time of this moment and not the one of the log. By that the laptop sees later whether a server
    // kept a removal back.
    let mut read = server.read.clone();
    read.take(&[], at(100)).unwrap();
    let now = WithKey::of(&read, phone, new.person(), NOTHING, at(400)).unwrap();
    let renewed = Renewed::make(&now, NewWays::AsBefore, &mut drawn(41)).unwrap();
    assert_eq!(first_entry(renewed.change()).at, at(400));
}

#[test]
fn a_device_that_is_out_lets_nobody_in() {
    let (new, mut server) = anna();
    let phone = new.first_device();
    let now = Instant::now();
    let laptop = laptop(now);
    let_in(&mut server, &new, &laptop, at(60));
    let inside = server.inside(laptop.own(), new.person(), at(120));
    let ent = &mut drawn(6);
    let out = TakeOut::make(&inside, Whom::One(phone.id()), Wipe::Keep, ent).unwrap();
    server.take(out.change(), at(120)).unwrap();

    let third = NewDevice::draw(None, now, &mut drawn(4)).unwrap();
    let vouched = SeenCode::new(third.code(now).unwrap()).same_words();
    let note = server.note_of_today();
    for nobody in [phone, third.own()] {
        let inside = server.inside(nobody, new.person(), at(180));
        assert_eq!(
            vouched.let_in(&inside, &note, &mut drawn(7)).err(),
            Some(NotLetIn::Entry(NoEntry::NotIn))
        );
    }
}

/// The servers have lost the time at 120, and three hours later Anna's phone is stolen. They write 120 beside the lock.
#[test]
fn a_stolen_phone_is_locked_while_the_time_stands_still() {
    let (new, mut server) = anna();
    let phone = new.first_device();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let (stands_still, now) = (at(120), at(120 + 3 * 3600));
    let mut read = server.read.clone();
    read.take(&[], stands_still).unwrap();

    // No new key is made by an old end of the log. Somebody could be out since.
    let with_key = WithKey::of(&read, laptop.own(), new.person(), NOTHING, now);
    assert_eq!(with_key.err(), Some(NoEntry::LogOld));

    let inside = Inside::of(&read, laptop.own(), now).unwrap();
    let whom = Whom::One(phone.id());
    let change = lock_without_new_key(&inside, whom, &mut drawn(6)).unwrap();
    assert!(change.keys.as_slice().is_empty());
    server.take(&change, stands_still).unwrap();
    assert!(!server.log.device_is_active_at(&phone.id(), stands_still));
    let key = |server: &Server| {
        let anna = server.log.member(&new.member()).unwrap();
        (anna.key_epoch, anna.key_stands)
    };
    let (before, stands) = key(&server);
    assert!(matches!(stands, KeyStands::Due { .. }), "{stands:?}");

    // When the servers know the time again, her laptop makes the key that is due.
    let inside = server.inside(laptop.own(), new.person(), now);
    let renewed = Renewed::make(&inside, NewWays::AsBefore, &mut drawn(41)).unwrap();
    server.take(renewed.change(), now).unwrap();
    assert_eq!(key(&server), (before.next().unwrap(), KeyStands::InUse));
}

/// With a time that everybody agrees on, a lock without the new key behind it would leave the thief with a key that opens what is new.
#[test]
fn with_an_agreed_time_a_lock_still_needs_the_new_key() {
    let (new, mut server) = anna();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let inside = Inside::of(&server.read, laptop.own(), at(660)).unwrap();
    let whom = Whom::One(new.first_device().id());
    assert_eq!(
        lock_without_new_key(&inside, whom, &mut drawn(6)).err(),
        Some(NoLock::Entry(NoEntry::NoChange(
            BadChange::LockWithoutNewKey
        )))
    );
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
fn locking_everything_else_leaves_the_thief_with_a_dead_key() {
    let (new, mut server) = anna();
    let phone = new.first_device();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let member = new.member();
    let before = server.log.member(&member).unwrap().clone();

    // Anna has the laptop, and somebody has the phone.
    let inside = server.inside(laptop.own(), new.person(), at(120));
    let out = TakeOut::make(&inside, Whom::AllOthers, Wipe::Erase, &mut drawn(6)).unwrap();
    server.take(out.change(), at(120)).unwrap();
    assert!(!server.log.device_is_active_at(&phone.id(), at(120)));
    assert!(server.log.device_is_active_at(&laptop.own().id(), at(120)));

    // The next key is there for the laptop and the paper, and not for the phone.
    let after = server.log.member(&member).unwrap();
    assert_eq!(Some(after.key_epoch), before.key_epoch.next());
    let public = public_of(out.person());
    assert_ne!(public, public_of(new.person()));
    let on_laptop = server.key_of(laptop.own(), at(121)).unwrap();
    assert_eq!(public_of(&on_laptop), public);
    assert_eq!(public_of(&server.key_by_paper(&new, at(121))), public);
    let phone_key = KeyId::of_kem(&strong(phone.public()).kem);
    let newest = after.key_epoch;
    let for_phone = |key: &&WrappedKey| key.recipient == phone_key && key.epoch == newest;
    assert_eq!(server.keys.iter().find(for_phone), None);

    // What was sealed to the key before still opens: the next key opens that one.
    let mut keys = server.keys.iter();
    let link = keys.find(|key| key.kind == WrapKind::Older).unwrap();
    let envelope = StrongEnvelope::from_bytes(&policy(), link.envelope.as_bytes()).unwrap();
    let (epoch, to) = (link.epoch, link.recipient);
    let name = WrapName::Older { epoch, to };
    let link = KeyWrap { name, envelope };
    let named = PersonKey {
        epoch: Epoch::FIRST,
        keys: strong(before.keys.as_ref().unwrap()),
    };
    let next = StrongKeys::from_bundle(&on_laptop).unwrap();
    let older = open_person_key(&policy(), &link, &member, &named, next.kem_secret());
    assert_eq!(public_of(&older.unwrap()), public_of(new.person()));
}

/// The company opens the files of a managed person when he leaves, so his next key goes to it as well. Nobody else
/// shares a key with it, also when it has a key for that.
#[test]
fn the_next_key_of_a_managed_person_goes_to_the_company_and_that_of_nobody_else() {
    const ONE_DAY: u64 = 86_400;
    let (new, mut server) = anna();
    let (phone, member) = (new.first_device(), new.member());
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let company = KeyBundle::generate(&mut drawn(40)).unwrap();
    let company = StrongKeys::from_bundle(&company).unwrap();
    let seal = company.public().unwrap().kem;
    let to = KeyId::of_kem(&seal);
    let order = Op::EscrowSet {
        escrow_pub: SealPublic::new(seal.suite, seal.bytes).unwrap(),
        holders: BTreeSet::from([member]),
    };
    let entry = server.next(phone, order, at(60));
    server.take(&signed(&entry, phone), at(60)).unwrap();
    // It has no passkey, so it counts a day later.
    let now = at(60 + ONE_DAY);
    server.waits_until(now);
    assert!(server.log.escrow_pub().is_some());
    let for_company = |change: &TeamChange| -> Vec<WrappedKey> {
        let keys = change.keys.as_slice().iter();
        keys.filter(|key| key.kind == WrapKind::Escrow || key.recipient == to)
            .cloned()
            .collect()
    };

    // Anna is not managed: the key stays with her.
    let inside = server.inside(phone, new.person(), now);
    let hers = Renewed::make(&inside, NewWays::AsBefore, &mut drawn(41)).unwrap();
    assert_eq!(for_company(hers.change()), []);

    // She agrees to be managed: another device of hers signs along.
    let managed = true;
    let entry = server.next(phone, Op::MemberManaged { member, managed }, now);
    let agreed = signed_along(&entry, phone, &[laptop.own()]);
    server.take(&agreed, now).unwrap();
    let inside = server.inside(phone, new.person(), now);
    let out = TakeOut::make(&inside, Whom::AllOthers, Wipe::Keep, &mut drawn(42)).unwrap();
    let wraps = for_company(out.change());
    let [wrap] = wraps.as_slice() else {
        panic!("{} wraps for the company", wraps.len());
    };
    assert_eq!((wrap.kind, wrap.recipient), (WrapKind::Escrow, to));
    server.take(out.change(), now).unwrap();

    // It opens the key that counts from now on.
    let after = server.log.member(&member).unwrap();
    let named = PersonKey {
        epoch: after.key_epoch,
        keys: strong(after.keys.as_ref().unwrap()),
    };
    let envelope = StrongEnvelope::from_bytes(&policy(), wrap.envelope.as_bytes()).unwrap();
    let epoch = wrap.epoch;
    let name = WrapName::Key { epoch, to };
    let wrap = KeyWrap { name, envelope };
    let key = open_person_key(&policy(), &wrap, &member, &named, company.kem_secret()).unwrap();
    assert_eq!(public_of(&key), public_of(out.person()));
}

#[test]
fn a_device_takes_out_only_devices_of_its_person_and_not_itself() {
    let (new, server) = anna();
    let phone = new.first_device();
    let stranger = laptop(Instant::now());
    let make = |me: &OwnDevice, whom: Whom| {
        let inside = server.inside(me, new.person(), at(60));
        TakeOut::make(&inside, whom, Wipe::Keep, &mut drawn(6)).err()
    };
    let nobody = stranger.own();
    assert_eq!(make(phone, Whom::One(phone.id())), Some(NoLock::Itself));
    assert_eq!(make(phone, Whom::One(nobody.id())), Some(NoLock::NotYours));
    assert_eq!(
        make(nobody, Whom::AllOthers),
        Some(NoLock::Entry(NoEntry::NotIn))
    );
}

#[test]
fn a_device_that_signs_out_makes_no_new_key() {
    let (new, mut server) = anna();
    let laptop = laptop(Instant::now());
    let_in(&mut server, &new, &laptop, at(60));
    let mut read = server.read.clone();
    read.take(&[], at(120)).unwrap();
    // It needs no key of Anna for it, so a laptop that never got hers can sign out too.
    let inside = Inside::of(&read, laptop.own(), at(120)).unwrap();
    let out = SignOut::make(&inside, Wipe::Keep, &mut drawn(6)).unwrap();
    // It would know the next key of the person, so it makes none.
    assert_eq!(out.change().entries.as_slice().len(), 1);
    assert_eq!(out.change().keys.as_slice().len(), 0);

    server.take(out.change(), at(120)).unwrap();
    assert!(!server.log.device_is_active_at(&laptop.own().id(), at(120)));
    assert!(server
        .log
        .device_is_active_at(&new.first_device().id(), at(120)));
}

#[test]
fn signing_out_the_only_device_without_a_way_back_is_refused() {
    let new =
        NewAccount::draw(AccountKind::Personal, &called("Anna"), at(0), &mut drawn(1)).unwrap();
    let whole = first_change(&new);
    // The first entry alone: a server that kept the second one back says that this is the account.
    let genesis = whole.entries.as_slice().first().unwrap().clone();
    let alone = TeamChange {
        entries: List::new(vec![genesis]).unwrap(),
        keys: List::new(Vec::new()).unwrap(),
        note: Setting::Unset,
    };
    let sign_out = |change: &TeamChange| {
        let mut server = Server::empty(new.account());
        server.take(change, at(0)).unwrap();
        let inside = server.inside(new.first_device(), new.person(), at(60));
        SignOut::make(&inside, Wipe::Keep, &mut drawn(6)).err()
    };
    let last = NoEntry::Refused(Refusal::LastDevice);
    assert_eq!(sign_out(&alone), Some(last));
    // With the paper in a drawer she may.
    assert_eq!(sign_out(&whole), None);
}

fn address_of(new: &NewAccount) -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let text = format!(
        "azlin://203.0.113.7:12611/{key}?map={root}&account={}",
        new.account()
    );
    match AzlinText::read(&text).unwrap() {
        AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}

/// Anna opens her account on a laptop, prints the paper, and the laptop burns. The paper is all that she has.
#[test]
fn the_only_laptop_burns_and_the_paper_code_brings_a_new_one() {
    const TWO_DAYS: u64 = 2 * 86_400;
    let (anna, mut server) = anna();
    let printed = paper_text(&address_of(&anna), &anna.member(), anna.paper());
    let burned = anna.first_device().id();

    let paper = Paper::read(&printed).unwrap();
    assert_eq!(paper.owner(), owner_of(&anna));
    let way = way_of(paper.owner(), &paper.code);
    assert_eq!(way.standing(&server.log), WayStanding::Counts);
    let laptop = laptop(Instant::now()).into_own();
    let out = OldDevices::Out { wipe: Wipe::Keep };
    let ent = &mut drawn(20);
    let change = way
        .bring_in(&server.log, &laptop, out, at(60), ent)
        .unwrap();
    server.take(&change, at(60)).unwrap();

    // The old one is out at once. The new one waits, so that Anna hears of it if somebody else found her paper.
    assert!(!server.log.device_is_active_at(&burned, at(60)));
    let too_early = at(60 + TWO_DAYS - 1);
    server.waits_until(too_early);
    assert!(!server.log.device_is_active_at(&laptop.id(), too_early));
    let inside = server.inside(&laptop, anna.person(), too_early);
    let early = Renewed::make(&inside, NewWays::AsBefore, ent).err();
    assert_eq!(early, Some(NoEntry::NotIn));

    let now = at(60 + TWO_DAYS);
    server.waits_until(now);
    assert!(server.log.device_is_active_at(&laptop.id(), now));
    let key = way.person_key(&server.log, &server.keys, now).unwrap();
    assert_eq!(public_of(&key), public_of(anna.person()));

    // Whoever found the paper would have the key too. So the laptop makes the next one, and a new paper with it.
    let code = StrongCode::generate(ent).unwrap();
    let new_way = way_of(paper.owner(), &code);
    let ways = [new_way.public().unwrap()];
    let inside = server.inside(&laptop, &key, now);
    let renewed = Renewed::make(&inside, NewWays::These(&ways), ent).unwrap();
    server.take(renewed.change(), now).unwrap();
    assert_eq!(new_way.standing(&server.log), WayStanding::Counts);
    assert_eq!(way.standing(&server.log), WayStanding::NotKnown);
    let next = public_of(renewed.person());
    assert_ne!(next, public_of(&key));
    assert_eq!(public_of(&server.key_of(&laptop, now).unwrap()), next);
    let by_paper = new_way.person_key(&server.log, &server.keys, now).unwrap();
    assert_eq!(public_of(&by_paper), next);

    // The old paper brings nobody in any more.
    let thief = NewDevice::draw(None, Instant::now(), &mut drawn(3)).unwrap();
    let stay = OldDevices::Stay;
    let taken = way.bring_in(&server.log, thief.own(), stay, now, ent);
    assert!(matches!(taken, Err(NoEntry::Refused(_))), "{taken:?}");
}

/// One device alone can be a stolen one. So the new paper waits, and in that time both have to open the account.
#[test]
fn a_new_paper_of_one_device_waits_and_the_old_one_opens_until_then() {
    const THIRTY_DAYS: u64 = 30 * 86_400;
    let (anna, mut server) = anna();
    let phone = anna.first_device();
    let ent = &mut drawn(20);
    let old = way_of(owner_of(&anna), anna.paper());
    let new = way_of(owner_of(&anna), &StrongCode::generate(ent).unwrap());
    assert_eq!(new.standing(&server.log), WayStanding::NotKnown);

    let ways = [new.public().unwrap()];
    let inside = server.inside(phone, anna.person(), at(60));
    let change = new_ways(&inside, &ways, ent).unwrap();
    server.take(&change, at(60)).unwrap();
    let until = at(60 + THIRTY_DAYS);
    assert_eq!(new.standing(&server.log), WayStanding::Waits { until });
    assert_eq!(old.standing(&server.log), WayStanding::Counts);

    // The next key of the person, made on the way, is sealed to both.
    let inside = server.inside(phone, anna.person(), at(120));
    let renewed = Renewed::make(&inside, NewWays::AsBefore, ent).unwrap();
    server.take(renewed.change(), at(120)).unwrap();
    let next = public_of(renewed.person());
    let opened = |way: &WayBack, server: &Server, now| {
        way.person_key(&server.log, &server.keys, now)
            .map(|key| public_of(&key))
    };
    assert_eq!(opened(&old, &server, at(121)).as_ref(), Ok(&next));

    server.waits_until(until);
    assert_eq!(new.standing(&server.log), WayStanding::Counts);
    assert_eq!(old.standing(&server.log), WayStanding::NotKnown);
    assert_eq!(opened(&new, &server, until).as_ref(), Ok(&next));
}

#[test]
fn a_paper_reads_as_it_was_printed_and_a_damaged_one_says_what_is_wrong() {
    let (anna, _) = anna();
    let address = address_of(&anna);
    let text = paper_text(&address, &anna.member(), anna.paper());
    let read = Paper::read(&text).unwrap();
    assert_eq!((read.address, read.member), (address, anna.member()));
    assert!(read.code.ct_eq(anna.paper()));

    // Typed by hand: a line more, space around it, small letters.
    let lines: Vec<&str> = text.lines().collect();
    let [form, place, member, code] = lines[..] else {
        panic!("a paper has four lines");
    };
    let small = code.to_lowercase();
    let typed = format!("\r\n {form}\r\n\r\n{place} \r\n{member}\r\n  {small}\r\n");
    assert!(Paper::read(&typed).unwrap().code.ct_eq(anna.paper()));

    let why = |lines: &[&str]| Paper::read(&lines.join("\n")).err();
    assert_eq!(why(&[]), Some(NoPaper::OtherText));
    assert_eq!(why(&[place]), Some(NoPaper::OtherText));
    let newer = ["azlin-paper:2", place, member, code];
    assert_eq!(why(&newer), Some(NoPaper::Newer));
    assert_eq!(why(&[form, place, member]), Some(NoPaper::NotWhole));
    let longer = [form, place, member, code, "x"];
    assert_eq!(why(&longer), Some(NoPaper::NotWhole));
    let (storage, _) = place.split_once("&account=").unwrap();
    let without = [form, storage, member, code];
    assert_eq!(why(&without), Some(NoPaper::NoAccount));
    let web = [form, "https://example.org", member, code];
    assert!(matches!(why(&web), Some(NoPaper::Address(_))));
    let other = [form, place, "anna", code];
    assert_eq!(why(&other), Some(NoPaper::Member));
    let cut = [form, place, member, code.split_at(20).0];
    assert!(matches!(why(&cut), Some(NoPaper::Code(_))));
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

#[test]
fn a_mail_server_comes_into_the_account_with_a_key_of_its_own() {
    let (new, mut server) = anna();
    let app = NewApp::draw(&mut drawn(20)).unwrap();
    let inside = server.inside(new.first_device(), new.person(), at(60));
    let change = app.let_in(&inside, &mut drawn(21)).unwrap();
    server.take(&change, at(60)).unwrap();

    let row = server.log.member(&app.member()).unwrap();
    assert_eq!((row.kind, row.role), (MemberKind::App, Role::Member));
    let keys = row.keys.as_ref().unwrap();
    assert_eq!(strong(keys), app.public().unwrap());
    // The one that the server gets. With another one it could not sign in.
    assert_eq!(keys.signer(), app.signing_key().unwrap().public());

    // The storage asks for a key for each device of somebody who is new.
    let devices: Vec<KeyId> = server
        .log
        .devices_of(&app.member())
        .map(|device| KeyId::of_kem(&strong(&device.keys).kem))
        .collect();
    let sealed: Vec<KeyId> = change
        .keys
        .as_slice()
        .iter()
        .map(|key| key.recipient)
        .collect();
    assert_eq!((devices.len(), sealed), (1, devices));
}

#[test]
fn a_second_key_for_the_mail_server_makes_a_second_app() {
    let (new, mut server) = anna();
    let apps = [20, 30].map(|seed| NewApp::draw(&mut drawn(seed)).unwrap());
    for (app, seed) in apps.iter().zip([21, 31]) {
        let inside = server.inside(new.first_device(), new.person(), at(60));
        let change = app.let_in(&inside, &mut drawn(seed)).unwrap();
        server.take(&change, at(60)).unwrap();
    }
    let there = |app: &NewApp| server.log.member(&app.member()).is_some();
    assert!(apps.iter().all(there));

    // The same one twice is refused on this device: its number stands in the log.
    let inside = server.inside(new.first_device(), new.person(), at(61));
    let [first, _] = &apps;
    let again = first.let_in(&inside, &mut drawn(22));
    assert!(matches!(again, Err(NoEntry::Refused(Refusal::Invalid(_)))));
}

#[test]
fn a_program_goes_out_and_a_person_does_not_go_this_way() {
    let (new, mut server) = anna();
    let app = NewApp::draw(&mut drawn(20)).unwrap();
    let inside = server.inside(new.first_device(), new.person(), at(60));
    let change = app.let_in(&inside, &mut drawn(21)).unwrap();
    server.take(&change, at(60)).unwrap();

    let inside = server.inside(new.first_device(), new.person(), at(120));
    let anna = take_app_out(&inside, &new.member(), &mut drawn(22));
    assert!(matches!(anna, Err(NoEntry::NotIn)));
    let out = take_app_out(&inside, &app.member(), &mut drawn(23)).unwrap();
    server.take(&out, at(120)).unwrap();
    let row = server.log.member(&app.member()).unwrap();
    assert_eq!(row.state, MemberState::Removed);
}
