//! Anna invites Bob into her account and shares a space with him. Every entry here is a real one, signed with real keys, and each
//! change goes through the rules by which every server and every device goes.

mod common;

use std::{collections::BTreeSet, sync::Arc};

use azlin_chain::Restores;
use azlin_client::{
    enroll::{
        withdraw, Compared, Inside, Invitation, InvitationStands, InvitedAs, NewAccount,
        NewInvitation, NewPerson, NoAnswer, NoEntry, NoInvitation, NoKeys, NotComing, NotWelcome,
        NotWithdrawn, OtherAnswer, OwnDevice, PersonStands, SeenAnswer, Welcome,
    },
    first::{AzlinText, StorageAddress},
    new_keys::{
        names::{EntryNames, Name},
        Files, JustRead, NextSpaceKey, NoNewKey, Outcome, ReadSoFar, Why,
    },
    signed_in::{
        orders::NoOrder, BadList, MemberList, NewSpace, NoSpaceKey, OpensWith, RightChange,
        RightStands, SharedAs, SharedWith, SpaceKeys, TeamLog, Who,
    },
    SpaceEnds,
};
use azlin_cluster_map::{fixture, names::LinkId};
use azlin_content::{
    pack::{rebuild_entries, PackBuilder, PackGeometry, Padding, SealKey, SealedPack},
    seal_chunk, CompressPolicy, KChunk, PackClass, StoredOnly,
};
use azlin_keys::{
    strong::{recovery::WayForm, space::SpaceKey, KeyBundle, StrongKeys},
    EntropyError,
};
use azlin_regbase::SealPublic;
use azlin_seams::{
    sim::Rng, AccountKind, ChainSeq, Entropy, Epoch, GroupId, KeyId, MemberId, Secret, Stamp,
};
use azlin_space_log::UpTo;
use azlin_spaces::{
    write_entry, EntryText, Grantee, SpaceKind, SpaceOp, Takes, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{
    canonical_of, entry_bytes, DecodedEntry, Op, Role, Signer, TrustedKeys, TEAM_LOG_DOMAIN,
};
use azlin_wire::{
    values::{List as Row, Setting, Signatures, SpaceEntryBytes, TeamEntryBytes},
    verbs::{Adding, SpaceEntry, SpaceRow, TeamChange, TeamEntry, TeamRow, WrapKind, WrappedKey},
};
use common::SPACE;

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

/// The names with which somebody opens an account. Her device has none here.
fn called(person: &str) -> EntryNames {
    EntryNames::Person {
        name: Name::new(person).unwrap(),
        mail: None,
        device: None,
    }
}

fn at(seconds: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + seconds)
}

const A_DAY: u64 = 24 * 60 * 60;

/// The space has no file yet, and no log.
const NO_FILES: Files<'static> = Files {
    read: ReadSoFar {
        files: UpTo::Nothing,
        logs: &[],
    },
    ends: &SpaceEnds::NoLog,
};

/// Anna's account, with everything that the servers have of it.
struct Account {
    anna: NewAccount,
    team: Vec<TeamRow>,
    space: Vec<SpaceRow>,
    wraps: Vec<WrappedKey>,
}

impl Account {
    fn new(kind: AccountKind) -> Account {
        let anna = NewAccount::draw(kind, &called("Anna"), at(0), &mut drawn(1)).unwrap();
        let first = anna.first_change(WayForm::ForTests, &mut drawn(2)).unwrap();
        let mut account = Account {
            anna,
            team: Vec::new(),
            space: Vec::new(),
            wraps: Vec::new(),
        };
        account.takes(&first, at(0)).unwrap();
        account
    }

    /// The same, and Anna has made the space "Plans".
    fn with_plans() -> Account {
        let mut account = Account::new(AccountKind::Family);
        let (log, now) = (account.log(at(10)), at(10));
        let kind = SpaceKind::Shared;
        let new = NewSpace::make(SPACE, kind, &log, account.phone(), now, &mut drawn(3)).unwrap();
        account
            .wraps
            .extend_from_slice(new.change().keys.as_slice());
        account.space.push(SpaceRow {
            seq: ChainSeq::MIN,
            time: now,
            entry: new.change().entry.clone(),
        });
        account
    }

    fn phone(&self) -> &OwnDevice {
        self.anna.first_device()
    }

    /// Takes the whole change, or nothing of it.
    fn takes(&mut self, change: &TeamChange, time: Stamp) -> Result<(), BadList> {
        let before = self.team.len();
        for entry in change.entries.as_slice() {
            let seq = ChainSeq::new(self.team.len() as u64 + 1);
            let entry = entry.clone();
            self.team.push(TeamRow { seq, time, entry });
        }
        let mut log = TeamLog::new(self.anna.account(), TrustedKeys::none());
        if let Err(why) = log.take(&self.team, time) {
            self.team.truncate(before);
            return Err(why);
        }
        self.wraps.extend_from_slice(change.keys.as_slice());
        Ok(())
    }

    /// The team log, read to its end with a head that was signed at that time.
    fn log(&self, signed: Stamp) -> TeamLog {
        let mut log = TeamLog::new(self.anna.account(), TrustedKeys::none());
        log.take(&self.team, signed).unwrap();
        log
    }

    fn list(&self, signed: Stamp) -> MemberList {
        let log = self.log(signed);
        let mut list = MemberList::new(SPACE, &log);
        list.take(&self.space, &log, signed).unwrap();
        list
    }

    /// What Anna's phone does with everything that it has read.
    fn inside<T>(&self, now: Stamp, does: impl FnOnce(&Inside<'_>) -> T) -> T {
        does(&Inside::of(&self.log(now), self.phone(), now).unwrap())
    }

    /// Anna's phone writes this order into the log.
    fn orders(&mut self, op: Op, now: Stamp) {
        let place = self.log(now).place().unwrap();
        let bytes = entry_bytes(&DecodedEntry {
            account: self.anna.account(),
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            at: now,
            epoch: place.restores,
            signer: Signer::Device(self.phone().id()),
            op,
            names: None,
        });
        let bytes = bytes.unwrap();
        let key = self.phone().signing_key().unwrap();
        let text = canonical_of(&bytes).unwrap();
        let signatures = key.sign(&TEAM_LOG_DOMAIN, text, &mut drawn(6)).unwrap();
        let entry = TeamEntry {
            entry: TeamEntryBytes::new(bytes).unwrap(),
            signatures: Signatures::new(signatures.as_bytes().to_vec()).unwrap(),
            cosigners: Row::new(Vec::new()).unwrap(),
            passkeys: Row::new(Vec::new()).unwrap(),
            names: Setting::Unset,
        };
        let change = TeamChange {
            entries: Row::new(vec![entry]).unwrap(),
            keys: Row::new(Vec::new()).unwrap(),
            note: Setting::Unset,
        };
        self.takes(&change, now).unwrap();
    }

    /// Anna invites somebody, and gets the line for him.
    fn invites(&mut self, seed: u64, now: Stamp) -> (NewInvitation, String) {
        let none = BTreeSet::new();
        let new = NewInvitation::draw(InvitedAs::Member, none, &mut drawn(seed)).unwrap();
        let change = self.inside(now, |inside| {
            new.change(inside, &mut drawn(seed + 1)).unwrap()
        });
        self.takes(&change, now).unwrap();
        let line = new.invitation(&self.log(now).at(now)).unwrap();
        (new, line.line(storage()).unwrap().to_string())
    }

    /// Anna's phone signs beside the entry of this answer.
    fn welcomes(&self, answer: &Compared, now: Stamp) -> Result<Welcome, NotWelcome> {
        self.inside(now, |inside| answer.welcome(inside, &mut drawn(12)))
    }

    /// Bob is invited, reads his words aloud, and comes in.
    fn with_bob(&mut self, now: Stamp) -> NewPerson {
        let (_, line) = self.invites(20, now);
        let bob = opens_the_line(&line, 30);
        let welcome = self.welcomes(&compared(&bob), now).unwrap();
        self.takes(&comes_in(&bob, &welcome).unwrap(), now).unwrap();
        bob
    }

    /// Reads both lists, and lets a device of Anna do something with them at once.
    fn reads<T>(&self, now: Stamp, does: impl FnOnce(&JustRead<'_>) -> T) -> T {
        let (log, list) = (self.log(now), self.list(now));
        let restores = Arc::new(Restores::new());
        does(&JustRead::of(&log, &list, restores, self.phone(), now).unwrap())
    }

    /// What Anna's phone sends when she gives this right.
    fn gives(&self, to: SharedWith, role: SharedAs, now: Stamp) -> Result<RightChange, NoOrder> {
        let keys = self.opens(self.anna.member(), self.anna.person(), now);
        self.reads(now, |lists| {
            RightChange::gives(lists, &keys, to, role, &mut drawn(13))
        })
    }

    /// The entry for the member list, signed by this device, and the keys beside it.
    fn space_takes(
        &mut self,
        change: &RightChange,
        by: &OwnDevice,
        now: Stamp,
    ) -> Result<(), BadList> {
        let place = self.list(now).place().unwrap();
        let text = EntryText {
            space: SPACE,
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            epoch: place.restores,
            signer: by.id(),
            team: self.log(now).place().unwrap(),
            op: change.op.clone(),
        };
        let written = write_entry(&text).unwrap();
        let key = by.signing_key().unwrap();
        let signatures = key.sign(&SPACE_CHAIN_DOMAIN, &written, &mut drawn(14));
        let row = SpaceRow {
            seq: text.seq,
            time: now,
            entry: SpaceEntry {
                entry: SpaceEntryBytes::new(text.preimage().unwrap()).unwrap(),
                signatures: Signatures::new(signatures.unwrap().as_bytes().to_vec()).unwrap(),
                cosigners: Row::new(Vec::new()).unwrap(),
                passkeys: Row::new(Vec::new()).unwrap(),
            },
        };
        let (log, mut list) = (self.log(now), self.list(now));
        list.take(std::slice::from_ref(&row), &log, now)?;
        self.space.push(row);
        self.wraps.extend_from_slice(&change.keys);
        Ok(())
    }

    /// Anna takes "Plans" away from somebody.
    fn ends(&mut self, whom: SharedWith, now: Stamp) {
        let end = self.reads(now, |lists| {
            RightChange::ends(lists, whom, &mut drawn(16)).unwrap()
        });
        assert!(end.keys.is_empty());
        assert_eq!(end.needs, Takes::AtOnce);
        let phone = same(self.phone());
        self.space_takes(&end, &phone, now).unwrap();
    }

    /// Anna shares "Plans" with somebody.
    fn shares(&mut self, to: SharedWith, role: SharedAs, now: Stamp) {
        let change = self.gives(to, role, now).unwrap();
        let phone = same(self.phone());
        self.space_takes(&change, &phone, now).unwrap();
    }

    /// Anna's phone makes the key that the space needs now.
    fn makes_the_next_key(&mut self, now: Stamp) {
        let keys = self.opens(self.anna.member(), self.anna.person(), now);
        let next = self.reads(now, |lists| {
            let due = lists.space_key_due().unwrap();
            let why = Why::Due(due.first().expect("a key is due").reason);
            NextSpaceKey::make(lists, &keys, why, &NO_FILES, &mut drawn(15)).unwrap()
        });
        let seq = ChainSeq::new(self.space.len() as u64 + 1);
        let entry = next.change().entry.clone();
        self.space.push(SpaceRow {
            seq,
            time: now,
            entry,
        });
        self.wraps.extend_from_slice(next.change().keys.as_slice());
        assert_eq!(next.outcome(&self.list(now)), Outcome::Counts);
    }

    /// The keys of the space that somebody opens who has everything that the servers have.
    fn opens(&self, member: MemberId, person: &KeyBundle, now: Stamp) -> SpaceKeys {
        let person = OpensWith::new(member, [person]).unwrap();
        SpaceKeys::open(self.list(now).state(), &person, &self.wraps, now).unwrap()
    }

    fn opens_as(&self, person: &NewPerson, now: Stamp) -> SpaceKeys {
        self.opens(person.invitation().member, person.person(), now)
    }

    /// The role in which somebody writes and reads in the space.
    fn role_of(&self, whom: SharedWith, now: Stamp) -> RightStands {
        let who = Who::new(
            &self.log(now),
            &self.list(now),
            Arc::new(Restores::new()),
            now,
        );
        RightStands::of(who.unwrap().list().state(), whom)
    }
}

/// The same device once more, for a call that changes the account.
fn same(device: &OwnDevice) -> OwnDevice {
    OwnDevice::from_secret_bytes(&device.to_secret_bytes()).unwrap()
}

fn storage() -> StorageAddress {
    let server = "203.0.113.7:12611".parse().unwrap();
    StorageAddress::new(server, LinkId::from_bytes([0xa1; 48]), fixture::root().id()).unwrap()
}

/// What the program of somebody makes of a line that he has pasted.
fn read(line: &str) -> Invitation {
    let Ok(AzlinText::Person(line)) = AzlinText::read(line) else {
        panic!("{line}");
    };
    Invitation::read(&line).unwrap()
}

fn opens_the_line(line: &str, seed: u64) -> NewPerson {
    NewPerson::draw(read(line), &mut drawn(seed)).unwrap()
}

/// The answer as Anna pastes it.
fn seen(person: &NewPerson) -> SeenAnswer {
    let text = person.answer().unwrap().squares().unwrap().join("\n");
    SeenAnswer::from_text(&text).unwrap()
}

/// And she has compared the words.
fn compared(person: &NewPerson) -> Compared {
    seen(person).same_words()
}

/// The line of Anna's phone comes over a chat, and Bob's program makes his entries.
fn comes_in(bob: &NewPerson, welcome: &Welcome) -> Result<TeamChange, NotComing> {
    let text = welcome.squares().unwrap().join("\n");
    let welcome = Welcome::from_text(&text).unwrap();
    bob.change(&welcome, WayForm::ForTests, &mut drawn(40))
}

fn with(person: &NewPerson) -> SharedWith {
    SharedWith::Member(person.invitation().member)
}

fn sealing(key: &SpaceKey) -> SealKey {
    SealKey {
        epoch: key.epoch,
        key: key.k_seal(),
    }
}

/// A file of the space, sealed with its newest key as the servers have it.
fn file(keys: &SpaceKeys, plain: &[u8]) -> SealedPack {
    let cut = KChunk::from_secret(Secret::from_bytes([3; 32]));
    let policy = CompressPolicy::plan();
    let (meta, blob) = seal_chunk(&SPACE, &cut, plain, &StoredOnly, policy).unwrap();
    let key = sealing(keys.newest().unwrap());
    let geometry = PackGeometry::default();
    let mut pack = PackBuilder::new(SPACE, PackClass::Content, key, geometry, Padding::None);
    pack.add(meta.id, &blob).unwrap();
    pack.finish(true, &mut drawn(50)).unwrap()
}

/// Whether somebody finds his way in this file with this key.
fn opens_file(file: &SealedPack, key: &SpaceKey) -> bool {
    rebuild_entries(file.bytes(), &SPACE, &sealing(key)).is_ok_and(|found| found.len() == 1)
}

fn second() -> Epoch {
    Epoch::FIRST.next().unwrap()
}

/// From the line in the mail to the file.
#[test]
fn a_second_person_opens_a_file_in_a_shared_space() {
    let mut account = Account::with_plans();
    let (_, line) = account.invites(20, at(100));
    let bob = opens_the_line(&line, 30);
    let asks = bob.invitation();
    assert_eq!(asks.account, account.anna.account());
    assert_eq!((asks.role, asks.company), (InvitedAs::Member, None));

    let anna = (account.anna.member(), account.phone().id());
    let stands =
        |account: &Account, now: Stamp| bob.stands(&account.log(now).at(now), &anna.1, now);
    assert_eq!(stands(&account, at(110)), PersonStands::NotThere);
    let welcome = account.welcomes(&compared(&bob), at(120)).unwrap();
    let change = comes_in(&bob, &welcome).unwrap();
    assert_eq!(
        bob.ask().adding,
        Adding::Invited {
            account: account.anna.account(),
            member: asks.member,
        }
    );
    account.takes(&change, at(130)).unwrap();
    let is_in = PersonStands::In {
        role: Role::Member,
        let_in_by: Some(anna.0),
    };
    assert_eq!(stands(&account, at(140)), is_in);

    // He is in the team, and the space is not his yet.
    let mails = file(
        &account.opens(anna.0, account.anna.person(), at(150)),
        b"the plan",
    );
    let none = NoSpaceKey::NotGiven {
        epoch: Epoch::FIRST,
    };
    assert_eq!(account.opens_as(&bob, at(150)).newest().err(), Some(none));
    assert_eq!(account.role_of(with(&bob), at(150)), RightStands::NotThere);

    account.shares(with(&bob), SharedAs::Editor, at(160));
    let counts = RightStands::Counts(SharedAs::Editor);
    assert_eq!(account.role_of(with(&bob), at(161)), counts);
    let keys = account.opens_as(&bob, at(161));
    assert!(opens_file(&mails, keys.newest().unwrap()));

    // And Anna opens what he writes.
    let his = file(&keys, b"another plan");
    let hers = account.opens(anna.0, account.anna.person(), at(170));
    assert!(opens_file(&his, hers.newest().unwrap()));
}

#[test]
fn an_invitation_is_good_once() {
    let mut account = Account::new(AccountKind::Family);
    let (new, line) = account.invites(20, at(100));
    let (bob, mallory) = (opens_the_line(&line, 30), opens_the_line(&line, 31));
    // Anna is careless and says yes to both, one after the other, before either is in.
    let for_bob = account.welcomes(&compared(&bob), at(110)).unwrap();
    let for_mallory = account.welcomes(&compared(&mallory), at(110)).unwrap();
    // Neither can use what is for the other one.
    assert_eq!(
        comes_in(&mallory, &for_bob).err(),
        Some(NotComing::OtherPerson)
    );

    account
        .takes(&comes_in(&bob, &for_bob).unwrap(), at(120))
        .unwrap();
    let refused = account.takes(&comes_in(&mallory, &for_mallory).unwrap(), at(121));
    assert!(refused.is_err(), "the servers do not take the second one");
    let team = account.log(at(122)).at(at(122));
    assert_eq!(
        InvitationStands::of(&team, &new.member()),
        InvitationStands::Joined
    );
    assert_eq!(
        mallory.stands(&team, &account.phone().id(), at(122)),
        PersonStands::OtherKeys
    );

    // From now on Anna's own computer says no.
    assert_eq!(
        account.welcomes(&compared(&mallory), at(130)).err(),
        Some(NotWelcome::NotOpen(InvitationStands::Joined))
    );
    // And nobody takes somebody out who is in as if he had never come.
    let out = account.inside(at(130), |inside| {
        withdraw(inside, &new.member(), &mut drawn(41))
    });
    assert_eq!(
        out.err(),
        Some(NotWithdrawn::NotOpen(InvitationStands::Joined))
    );
}

/// Bob is out of "Plans". The files from before he has anyway. What Anna writes from then on he cannot read, also when a server helps
/// him and hands him everything that it has.
#[test]
fn who_was_taken_out_reads_no_new_file() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    account.shares(with(&bob), SharedAs::Editor, at(110));
    let his = account.opens_as(&bob, at(111));
    let anna = account.anna.member();
    let before = file(&his, b"the old plan");

    account.ends(with(&bob), at(200));
    assert_eq!(account.role_of(with(&bob), at(201)), RightStands::NotThere);
    account.makes_the_next_key(at(210));

    let hers = account.opens(anna, account.anna.person(), at(220));
    assert_eq!(hers.newest().unwrap().epoch, second());
    let after = file(&hers, b"the new plan");
    let now = account.opens_as(&bob, at(220));
    let missed = NoSpaceKey::NotGiven { epoch: second() };
    assert_eq!(now.newest().err(), Some(missed));
    let old_key = his.newest().unwrap();
    assert!(opens_file(&before, old_key));
    assert!(!opens_file(&after, old_key));
    assert!(opens_file(&after, hers.newest().unwrap()));
    // No envelope for him is among the new ones.
    let of_him = StrongKeys::from_bundle(bob.person()).unwrap();
    let of_him = KeyId::of_kem(&of_him.public().unwrap().kem);
    let newest = |wrap: &&WrappedKey| wrap.kind == WrapKind::SpaceKey && wrap.epoch == second();
    let mut newest = account.wraps.iter().filter(newest);
    assert!(newest.all(|wrap| wrap.recipient != of_him));
}

/// Bob leaves the team, and nobody touches the list of the space. His right ends with him, and the space needs a new key.
#[test]
fn who_leaves_the_team_leaves_its_spaces() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    account.shares(with(&bob), SharedAs::Editor, at(110));
    let member = bob.invitation().member;
    account.orders(Op::MemberRemove { member }, at(200));
    account.makes_the_next_key(at(210));
    let missed = NoSpaceKey::NotGiven { epoch: second() };
    let now = account.opens_as(&bob, at(220));
    assert_eq!(now.newest().err(), Some(missed));
    let phone = account.phone().id();
    let team = account.log(at(220)).at(at(220));
    assert_eq!(bob.stands(&team, &phone, at(220)), PersonStands::Out);
}

/// Somebody else has changed the team between Anna's signature and Bob's entry, so the place is taken. Anna's computer signs again for
/// the answer whose words she has compared, and for no other one.
#[test]
fn a_second_signature_is_for_the_same_answer_only() {
    let mut account = Account::new(AccountKind::Family);
    let (_, line) = account.invites(20, at(100));
    let bob = opens_the_line(&line, 30);
    let first = compared(&bob);
    let mark = first.mark();
    let welcome = account.welcomes(&first, at(110)).unwrap();
    let group = GroupId::from_bytes([0x61; 16]);
    let parent = None;
    account.orders(Op::GroupCreate { group, parent }, at(115));
    let change = comes_in(&bob, &welcome).unwrap();
    assert!(
        account.takes(&change, at(120)).is_err(),
        "the place is taken"
    );

    // Mallory has read the mail with the line, and sends his own answer in the place of Bob's.
    let mallory = opens_the_line(&line, 31);
    assert_ne!(seen(&mallory).answer().words(), first.answer().words());
    assert_eq!(seen(&mallory).compared_before(&mark), Err(OtherAnswer));

    let again = seen(&bob).compared_before(&mark).unwrap();
    assert_eq!(again.answer().words(), bob.answer().unwrap().words());
    let welcome = account.welcomes(&again, at(130)).unwrap();
    account
        .takes(&comes_in(&bob, &welcome).unwrap(), at(140))
        .unwrap();
}

/// The signature is for the keys that Anna has seen. Bob's computer cannot put others into the entry, and nobody else can.
#[test]
fn an_entry_with_other_keys_than_the_answer_is_refused() {
    let mut account = Account::new(AccountKind::Family);
    let (_, line) = account.invites(20, at(100));
    let bob = opens_the_line(&line, 30);
    let mallory = opens_the_line(&line, 31);
    let mut welcome = account.welcomes(&compared(&bob), at(110)).unwrap();
    welcome.device = mallory.first_device().id();
    let change = comes_in(&mallory, &welcome).unwrap();
    assert!(account.takes(&change, at(120)).is_err());
}

#[test]
fn an_answer_without_an_open_invitation_of_this_account_gets_no_signature() {
    let mut account = Account::new(AccountKind::Family);
    let (new, line) = account.invites(20, at(100));
    let bob = opens_the_line(&line, 30);
    let why = |account: &Account, asks: Invitation| {
        let person = NewPerson::draw(asks, &mut drawn(32)).unwrap();
        account.welcomes(&compared(&person), at(110)).err()
    };
    let right = bob.invitation().clone();
    assert_eq!(why(&account, right.clone()), None);

    let mut other = right.clone();
    other.account = azlin_seams::AccountId::from_bytes([9; 16]);
    assert_eq!(why(&account, other), Some(NotWelcome::OtherAccount));
    let mut other = right.clone();
    other.secret.0[0] ^= 1;
    assert_eq!(why(&account, other), Some(NotWelcome::OtherInvitation));
    let mut other = right.clone();
    other.member = MemberId::from_bytes([9; 16]);
    let not_there = NotWelcome::NotOpen(InvitationStands::NotThere);
    assert_eq!(why(&account, other), Some(not_there));
    // Somebody has made a line that says "guest" out of the one for a member, or that names a company.
    let mut other = right.clone();
    other.role = InvitedAs::Guest;
    assert_eq!(why(&account, other), Some(NotWelcome::Changed));
    let mut other = right.clone();
    other.company = Some(KeyId::from_bytes([9; 32]));
    assert_eq!(why(&account, other), Some(NotWelcome::Changed));

    // Anna has taken the invitation back.
    let out = account.inside(at(120), |inside| {
        withdraw(inside, &new.member(), &mut drawn(41)).unwrap()
    });
    account.takes(&out, at(120)).unwrap();
    let not_open = NotWelcome::NotOpen(InvitationStands::Out);
    assert_eq!(
        account.welcomes(&compared(&bob), at(130)).err(),
        Some(not_open)
    );
}

/// Carol is in the account too. She cannot let in whom Anna has invited: nobody has read six words to her.
#[test]
fn only_who_has_invited_somebody_lets_him_in() {
    let mut account = Account::new(AccountKind::Family);
    let carol = account.with_bob(at(50));
    let (_, line) = account.invites(60, at(100));
    let dora = opens_the_line(&line, 61);
    let inside = Inside::of(&account.log(at(110)), carol.first_device(), at(110)).unwrap();
    let refused = compared(&dora).welcome(&inside, &mut drawn(12));
    assert_eq!(
        refused.err(),
        Some(NotWelcome::InvitedBy(account.anna.member()))
    );

    // She is a member and invites nobody herself.
    let none = BTreeSet::new();
    let new = NewInvitation::draw(InvitedAs::Member, none, &mut drawn(62)).unwrap();
    let refused = new.change(&inside, &mut drawn(63));
    assert!(matches!(refused, Err(NoEntry::Refused(_))));
}

/// In a company the holders of its recovery key can open the files of the people in it. Bob hears of it before he comes in, and his key
/// goes to the key that he has been told of and to no other one.
#[test]
fn the_company_that_gets_the_key_is_the_one_in_the_invitation() {
    let mut account = Account::new(AccountKind::Business);
    let company = |seed: u64| {
        let keys = KeyBundle::generate(&mut drawn(seed)).unwrap();
        let public = StrongKeys::from_bundle(&keys).unwrap().public().unwrap();
        SealPublic::new(public.kem.suite, public.kem.bytes).unwrap()
    };
    let escrow_pub = company(70);
    let order = Op::EscrowSet {
        escrow_pub: escrow_pub.clone(),
        holders: BTreeSet::from([account.anna.member()]),
    };
    account.orders(order, at(10));
    let now = |seconds: u64| at(A_DAY + seconds);
    let (_, line) = account.invites(20, now(100));
    let bob = opens_the_line(&line, 30);
    let named = KeyId::of_sealing(escrow_pub.suite(), escrow_pub.keys());
    assert_eq!(bob.invitation().company, Some(named));

    let welcome = account.welcomes(&compared(&bob), now(110)).unwrap();
    for company in [None, Some(company(71))] {
        let other = Welcome {
            company,
            ..welcome.clone()
        };
        assert_eq!(comes_in(&bob, &other).err(), Some(NotComing::OtherCompany));
    }
    let change = comes_in(&bob, &welcome).unwrap();
    let keys = change.keys.as_slice().iter();
    let company: Vec<KeyId> = keys
        .filter(|key| key.kind == WrapKind::Escrow)
        .map(|key| key.recipient)
        .collect();
    assert_eq!(company, [named]);
    account.takes(&change, now(120)).unwrap();
}

/// Bob closes his laptop after he has sent the answer. The next day it goes on with the same keys, and with the same line it sends the
/// same entries.
#[test]
fn a_person_who_was_kept_comes_in_with_the_same_entries() {
    let mut account = Account::new(AccountKind::Family);
    let (_, line) = account.invites(20, at(100));
    let bob = opens_the_line(&line, 30);
    let kept = bob.to_secret_bytes();
    let again = NewPerson::from_secret_bytes(&kept).unwrap();
    assert_eq!(again.answer(), bob.answer());
    assert!(again.paper().ct_eq(bob.paper()));
    let welcome = account.welcomes(&compared(&bob), at(110)).unwrap();
    let entries = |bob: &NewPerson, seed| {
        let change = bob.change(&welcome, WayForm::ForTests, &mut drawn(seed));
        let entries = change.unwrap().entries.into_vec().into_iter();
        entries
            .map(|entry| entry.entry.as_bytes().to_vec())
            .collect::<Vec<_>>()
    };
    // The random numbers of the second time are others.
    assert_eq!(entries(&again, 11), entries(&bob, 12));

    for place in 0..kept.len() {
        let mut other = kept.to_vec();
        other[place] ^= 1;
        let why = if place == 0 {
            NoKeys::Newer
        } else {
            NoKeys::Damaged
        };
        let read = NewPerson::from_secret_bytes(&other);
        assert_eq!(read.err(), Some(why), "the byte {place}");
    }
    let short = NewPerson::from_secret_bytes(&kept[..kept.len() - 1]);
    assert_eq!(short.err(), Some(NoKeys::Damaged));
}

/// Each of the three texts is pasted into the wrong field once, and cut off once.
#[test]
fn a_text_in_the_wrong_field_is_noticed() {
    let mut account = Account::new(AccountKind::Family);
    let (_, line) = account.invites(20, at(100));
    let bob = opens_the_line(&line, 30);
    let answer = bob.answer().unwrap().squares().unwrap();
    let welcome = account.welcomes(&compared(&bob), at(110)).unwrap();
    let back = welcome.squares().unwrap();
    let (whole_answer, whole_welcome) = (answer.join("\n"), back.join("\n"));
    assert_eq!(Welcome::from_text(&whole_welcome), Ok(welcome));
    let cut = (answer[1..].join("\n"), back[1..].join("\n"));
    for wrong in [line.as_str(), &whole_welcome, &cut.0, ""] {
        let read = SeenAnswer::from_text(wrong);
        assert!(matches!(read, Err(NoAnswer::Text(_))), "{read:?}");
    }
    for wrong in [line.as_str(), &whole_answer, &cut.1, ""] {
        let read = Welcome::from_text(wrong);
        assert!(matches!(read, Err(NoAnswer::Text(_))), "{read:?}");
    }

    let Ok(AzlinText::Person(line)) = AzlinText::read(&line) else {
        panic!("{line}");
    };
    let read = |bytes: Vec<u8>| {
        let invitation = azlin_client::first::PersonInvitation::new(bytes).unwrap();
        let account = line.account;
        Invitation::read(&azlin_client::first::PersonAddress {
            account,
            invitation,
        })
    };
    let bytes = line.invitation.bytes().to_vec();
    assert_eq!(read(bytes.clone()), Ok(bob.invitation().clone()));
    let with = |place: usize, byte: u8| {
        let mut other = bytes.clone();
        other[place] = byte;
        read(other)
    };
    assert_eq!(with(0, 2), Err(NoInvitation::Newer));
    // The role and the sign that a company follows.
    assert_eq!(with(17, 3), Err(NoInvitation::Damaged));
    assert_eq!(with(18, 1), Err(NoInvitation::Damaged));
    assert_eq!(with(18, 2), Err(NoInvitation::Damaged));
    let longer = [bytes.as_slice(), &[0]].concat();
    assert_eq!(read(longer), Err(NoInvitation::Damaged));
}

/// Bob becomes a manager, and Anna has used no passkey. The entry waits for a day, and the servers take no key with it.
#[test]
fn a_right_that_waits_is_shown_as_waiting() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    let change = account
        .gives(with(&bob), SharedAs::Manager, at(110))
        .unwrap();
    assert!(change.keys.is_empty());
    let until = at(110 + A_DAY);
    assert_eq!(change.needs, Takes::PasskeyOrWait { until });
    account.shares(with(&bob), SharedAs::Manager, at(110));
    let waits = RightStands::Waits {
        role: SharedAs::Manager,
        until,
        now: None,
    };
    assert_eq!(account.role_of(with(&bob), at(120)), waits);
    let none = NoSpaceKey::NotGiven {
        epoch: Epoch::FIRST,
    };
    assert_eq!(account.opens_as(&bob, at(120)).newest().err(), Some(none));

    // Anna gives him a smaller right that counts at once. It takes the place of the one that waited.
    account.shares(with(&bob), SharedAs::Viewer, at(130));
    assert!(account.opens_as(&bob, at(131)).newest().is_ok());
    let counts = RightStands::Counts(SharedAs::Viewer);
    for later in [at(131), at(131 + A_DAY)] {
        assert_eq!(account.role_of(with(&bob), later), counts);
    }
}

/// Bob would be a manager tomorrow, and Anna changes her mind today. He has nothing yet that could be taken away.
#[test]
fn a_right_that_waits_is_stopped() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    account.shares(with(&bob), SharedAs::Manager, at(110));
    account.ends(with(&bob), at(120));
    for later in [at(121), at(121 + A_DAY)] {
        assert_eq!(account.role_of(with(&bob), later), RightStands::NotThere);
    }
}

/// Bob reads today and would be a manager tomorrow. One order takes both away.
#[test]
fn the_end_of_a_right_ends_the_one_that_waits_as_well() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    account.shares(with(&bob), SharedAs::Viewer, at(110));
    account.shares(with(&bob), SharedAs::Manager, at(120));
    let waits = RightStands::Waits {
        role: SharedAs::Manager,
        until: at(120 + A_DAY),
        now: Some(SharedAs::Viewer),
    };
    assert_eq!(account.role_of(with(&bob), at(121)), waits);
    account.ends(with(&bob), at(130));
    for later in [at(131), at(131 + A_DAY)] {
        assert_eq!(account.role_of(with(&bob), later), RightStands::NotThere);
    }
}

/// Without a manager nobody could let anybody in any more. Anna hears it before anything is sent.
#[test]
fn the_last_manager_does_not_go() {
    let account = Account::with_plans();
    let anna = SharedWith::Member(account.anna.member());
    let refused = account.reads(at(110), |lists| {
        RightChange::ends(lists, anna, &mut drawn(16)).err()
    });
    assert!(matches!(refused, Some(NoOrder::Refused(_))), "{refused:?}");
}

/// He has the key already, and the servers refuse an envelope that nobody needs.
#[test]
fn a_reader_who_may_write_from_now_on_gets_no_second_key() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    let first = account
        .gives(with(&bob), SharedAs::Viewer, at(110))
        .unwrap();
    assert_eq!(first.keys.len(), 1);
    account.shares(with(&bob), SharedAs::Viewer, at(110));
    let more = account
        .gives(with(&bob), SharedAs::Editor, at(120))
        .unwrap();
    assert!(more.keys.is_empty());
    account.shares(with(&bob), SharedAs::Editor, at(120));
    let counts = RightStands::Counts(SharedAs::Editor);
    assert_eq!(account.role_of(with(&bob), at(121)), counts);
}

/// Bob only reads "Plans". His program says no before it sends anything, and so do the servers.
#[test]
fn who_does_not_manage_a_space_shares_it_with_nobody() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    account.shares(with(&bob), SharedAs::Editor, at(110));
    let keys = account.opens_as(&bob, at(120));
    let (log, list, now) = (account.log(at(120)), account.list(at(120)), at(120));
    let restores = Arc::new(Restores::new());
    let lists = JustRead::of(&log, &list, restores, bob.first_device(), now).unwrap();
    let himself = RightChange::gives(&lists, &keys, with(&bob), SharedAs::Manager, &mut drawn(13));
    assert!(matches!(himself, Err(NoOrder::Refused(_))), "{himself:?}");
    let anna = SharedWith::Member(account.anna.member());
    let refused = RightChange::ends(&lists, anna, &mut drawn(16));
    assert!(matches!(refused, Err(NoOrder::Refused(_))), "{refused:?}");
    // A program that asks no rules gets no further.
    let end = RightChange {
        op: SpaceOp::Revoke {
            grantee: anna.grantee(),
        },
        keys: Vec::new(),
        needs: Takes::AtOnce,
    };
    let his = same(bob.first_device());
    assert!(account.space_takes(&end, &his, at(121)).is_err());
    assert!(matches!(
        account.role_of(anna, at(122)),
        RightStands::Counts(SharedAs::Manager)
    ));
}

/// The keys were opened yesterday, and somebody was taken out since. Whoever shared by them would give the wrong key away.
#[test]
fn nobody_shares_with_a_key_from_before() {
    let mut account = Account::with_plans();
    let bob = account.with_bob(at(100));
    account.shares(with(&bob), SharedAs::Editor, at(110));
    let old = account.opens(account.anna.member(), account.anna.person(), at(111));
    account.ends(with(&bob), at(200));
    account.makes_the_next_key(at(210));
    let refused = account.reads(at(220), |lists| {
        let ent = &mut drawn(13);
        RightChange::gives(lists, &old, with(&bob), SharedAs::Viewer, ent)
    });
    let missed = NoSpaceKey::NotGiven { epoch: second() };
    assert_eq!(
        refused.err(),
        Some(NoOrder::Lists(NoNewKey::NotMine(missed)))
    );
}

/// Whoever is in the group "leads" opens the space with the key of the group, so the entry brings no key when the group has none yet.
#[test]
fn a_group_without_a_key_comes_in_and_gets_the_key_later() {
    let mut account = Account::with_plans();
    let group = GroupId::from_bytes([0x61; 16]);
    let parent = None;
    account.orders(Op::GroupCreate { group, parent }, at(100));
    let leads = SharedWith::Group(group);
    let change = account.gives(leads, SharedAs::Editor, at(110)).unwrap();
    assert!(change.keys.is_empty());
    let SpaceOp::Grant { to, .. } = &change.op else {
        panic!("{change:?}");
    };
    assert_eq!(to.grantee(), Grantee::Group(group));
    account.shares(leads, SharedAs::Editor, at(110));
    let counts = RightStands::Counts(SharedAs::Editor);
    assert_eq!(account.role_of(leads, at(111)), counts);
}
