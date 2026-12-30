//! The proofs that are given out again, over the real log of a company with real signatures.
//!
//! Which entries make a proof has its tests in the registry (`azlin_registry::dispatch::proof`), and whether a device believes it in
//! `azlin_guest_proof`.

use std::sync::atomic::{AtomicUsize, Ordering};

use azlin_chain::{ChainId, Head};
use azlin_creds::{certify, SeedSigner};
use azlin_guest_proof::testkit::{device, member, Company, Servers};
use azlin_regbase::{CredentialNonce, KeyEpoch, PolicyEpoch, SignedBytes};
use azlin_registry::check::{Known, Reach};
use azlin_registry::entries::{EntryKey, EntryRow};
use azlin_registry::rows::{KeyEpochRow, KeyKind, KeyState};
use azlin_registry::space_rows::{SpaceFact, SpaceRowOf};
use azlin_registry::testkit::{FaultyRead, Fixture, FIRST_KEY};
use azlin_registry::{Change, DeviceRow, DeviceState, MemRegistry};
use azlin_seams::{ChainSeq, Epoch, Hash48};
use azlin_spaces::{HistoryMode, LockRule, SpaceKind, SpaceRow};
use azlin_teamlog::Role;
use azlin_wire::values::Setting;
use futures::future::join_all;

use super::super::allowed::Right;
use super::super::test_bed::{log_place, Bed, Fault, Random};
use super::*;
use crate::s3d::meta::registry::checks::Checker;

const ALICE: u8 = 1;
const BOB: u8 = 2;
/// Alice's second device. It was stolen.
const PHONE: u8 = 11;

/// The rows of a server that has read the log of the company.
struct Rows {
    registry: Mutex<MemRegistry>,
    checker: Checker,
    /// Which read of each look fails. 0: none.
    fails: AtomicUsize,
}

impl Looks for Rows {
    async fn look<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, MetaError> {
        // the other questions go on meanwhile, as they do on a server
        tokio::task::yield_now().await;
        let registry = held(&self.registry).clone();
        let registry = FaultyRead::new(registry, self.fails.load(Ordering::SeqCst));
        let read = rows(&registry, &self.checker.checks());
        read.map_err(|why| MetaError::Unread(why.to_string()))
    }
}

/// Alice's company after her phone was taken out, and a server that has read all of it.
struct Office {
    company: Company,
    bed: Bed,
    key: Change,
    rows: Rows,
    proofs: Arc<Proofs>,
}

impl Office {
    fn new() -> Office {
        let mut company = Company::new(1);
        company.lets_in(ALICE, BOB, Role::Member, &[]);
        company.gets_a_device(ALICE, PHONE);
        company.takes_out_device(ALICE, PHONE);
        let bed = Bed::new();
        let office = Office {
            key: key_row(&bed.desk.signs),
            company,
            bed,
            rows: Rows {
                registry: Mutex::new(MemRegistry::new()),
                checker: Checker::new(),
                fails: AtomicUsize::new(0),
            },
            proofs: Arc::new(Proofs::new()),
        };
        office.reads_on(&[]);
        office.after(0);
        office
    }

    /// The server reads what the company has written, which key signs, and these rows.
    fn reads_on(&self, more: &[Change]) {
        let mut registry = MemRegistry::new();
        registry.seed(&log_rows(&self.company));
        registry.seed(std::slice::from_ref(&self.key));
        registry.seed(more);
        *held(&self.rows.registry) = registry;
    }

    /// The clock of the server shows so many seconds after the last entry.
    fn after(&self, seconds: u64) {
        self.bed.desk.around().now = self.company.now().as_secs() + seconds;
    }

    async fn asks(&self, who: Who, about: About) -> Read<Ended> {
        let whether = whether(who, about);
        let proof = self.proofs.of_an_end(&self.bed.desk, &self.rows, &whether);
        proof.await
    }

    fn who(&self, person: u8, with: u8) -> Who {
        Who {
            account: self.company.account(),
            member: member(person),
            device: Some(device(with)),
        }
    }

    /// The proof for the phone.
    async fn phone(&self) -> RightProof {
        shown(self.asks(self.who(ALICE, PHONE), About::Account).await)
    }
}

fn whether(who: Who, about: About) -> Whether {
    Whether {
        asker: Asker::Known(Box::new(Known {
            who,
            nonce: CredentialNonce::from_bytes([1; 16]),
            signed_with: FIRST_KEY,
            rules: PolicyEpoch::new(1),
            place: log_place(1),
            reach: Reach::AllOfThePerson,
            since: LeaderTime::from_secs(0),
            until: LeaderTime::from_secs(u64::from(u32::MAX)),
            signed_in: None,
        })),
        right: Right::Read,
        about,
    }
}

fn shown(read: Read<Ended>) -> RightProof {
    match read {
        Read::Known(ended) => RightProof::decode(&ended.proof).expect("a proof"),
        Read::NotThere => panic!("this server cannot show it"),
        Read::NotKnown(why) => panic!("not known: {why:?}"),
    }
}

/// The time at which the group signed the head of the proof. A proof that is given out again has the time of the first question.
fn made_at(proof: &RightProof) -> u64 {
    proof.team_head.told().signed.as_secs()
}

/// The team log of the company with its mark.
fn log_rows(company: &Company) -> Vec<Change> {
    let account = company.account();
    let mut mark = None;
    let mut rows = Vec::new();
    for (sent, entry) in company.log() {
        let row = EntryRow {
            account,
            key: EntryKey {
                log: LogOf::Team,
                seq: entry.seq,
            },
            time: entry.at,
            hash: entry.hash,
            entry: sent.encode().expect("a short entry"),
        };
        mark = Some(LogMark::after(mark.as_ref(), &row, None));
        rows.push(Change::AddEntry(row));
    }
    rows.extend(mark.map(Change::PutLogMark));
    rows
}

/// The key of these servers, with the certificate that the group gave it.
pub(crate) fn key_row(servers: &Servers) -> Change {
    let identity = SeedSigner::generate(&mut Random).expect("a key");
    let from = LeaderTime::from_secs(0);
    let until = LeaderTime::from_secs(30 * 86_400);
    let epoch = KeyEpoch::new(5);
    let certificate = certify(
        &identity,
        MetaGroupId::FIRST,
        epoch,
        servers.key().clone(),
        from,
        until,
        &mut Random,
    );
    let bytes = certificate.expect("a certificate").encode().expect("short");
    Change::PutKeyEpoch(KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch,
        public: servers.key().clone(),
        cert: Some(SignedBytes::new(bytes).expect("a short certificate")),
        not_before: from,
        not_after: until,
        state: KeyState::Active,
        failure: None,
        sealed: Vec::new(),
    })
}

fn a_space(number: u8) -> About {
    About::Space(SpaceId::from_bytes([number; 16]))
}

/// RED when the phone gets the entries without the signed end of the log or without the certificate: it closes then and does not know why.
#[tokio::test]
async fn the_proof_goes_out_with_the_signed_head_and_its_certificate() {
    let office = Office::new();
    let ended = office.asks(office.who(ALICE, PHONE), About::Account).await;
    let Read::Known(ended) = ended else {
        panic!("no proof: {ended:?}");
    };
    let place = office.company.place();
    assert_eq!(ended.how, HowEnded::ByEntry { place });
    let sent = RightProof::decode(&ended.proof).expect("a proof");
    let head = sent.team_head.told();
    assert_eq!(
        (head.account, head.place),
        (office.company.account(), place)
    );
    assert_eq!(sent.team_head, office.bed.desk.signs.sign(*head));
    assert_eq!(sent.space_head, Setting::Unset);
    let Change::PutKeyEpoch(row) = &office.key else {
        panic!("another row");
    };
    let certificate = row.cert.as_ref().expect("a certificate");
    assert_eq!(sent.certificate.as_bytes(), certificate.as_bytes());
}

/// The stolen phone asks for its files, for a space, and for spaces that do not exist. RED when a proof is made for each of these: the thief
/// then keeps this server busy with 32 signatures per question.
#[tokio::test]
async fn a_device_that_is_out_gets_one_proof_for_all_it_asks() {
    let office = Office::new();
    let first = office.phone().await;
    for (seconds, about) in [(1, About::Account), (2, a_space(7)), (3, a_space(8))] {
        office.after(seconds);
        let again = office.asks(office.who(ALICE, PHONE), about).await;
        assert_eq!(shown(again), first, "after {seconds} seconds");
    }
}

/// RED when each of the questions that come in the same moment makes the proof. The clock goes on while they wait, so each proof that is made
/// has a time of its own.
#[tokio::test]
async fn questions_that_come_together_share_one_proof() {
    let office = Office::new();
    let ask = |number: u64| {
        let office = &office;
        async move {
            for _ in 0..number {
                tokio::task::yield_now().await;
            }
            office.after(number);
            office.phone().await
        }
    };
    let all = join_all((0..8).map(ask)).await;
    assert!(all.iter().all(|proof| proof == &all[0]));
}

/// The company goes on, and the group signs only the end of the log as it is now. RED when the entries of before go out with the end of
/// before: a device that has read further takes them for a lie.
#[tokio::test]
async fn a_log_that_has_moved_needs_a_new_proof() {
    let mut office = Office::new();
    let before = office.phone().await;
    office.company.makes_group(1, None);
    office.reads_on(&[]);
    office.after(0);
    let after = office.phone().await;
    assert_eq!(after.team, before.team);
    assert_eq!(after.team_head.told().place, office.company.place());
}

/// The files of the phone are to go now. The row says so and the log does not move. RED when the phone gets the proof of before.
#[tokio::test]
async fn a_row_of_the_device_that_has_changed_needs_a_new_proof() {
    let office = Office::new();
    let before = office.phone().await;
    let row = DeviceRow {
        wipe_requested_at: Some(DayStart::of(office.company.now())),
        ..Fixture::new().device_row(
            office.company.account(),
            member(ALICE),
            device(PHONE),
            DeviceState::Revoked,
        )
    };
    office.reads_on(&[Change::PutDevice(row)]);
    office.after(1);
    match office.asks(office.who(ALICE, PHONE), About::Account).await {
        Read::Known(after) => assert_ne!(made_at(&shown(Read::Known(after))), made_at(&before)),
        // the entry says "keep", and whoever orders more has to sign it
        Read::NotThere => {}
        Read::NotKnown(why) => panic!("not known: {why:?}"),
    }
}

/// The key of the group was stolen, and the operator has taken it back. RED when the phone still gets what this key signed a minute ago.
#[tokio::test]
async fn a_proof_of_a_key_that_was_taken_back_is_not_given_out() {
    let mut office = Office::new();
    let _proof = office.phone().await;
    if let Change::PutKeyEpoch(row) = &mut office.key {
        row.state = KeyState::Revoked;
    }
    office.reads_on(&[]);
    let whose = Whose {
        who: office.who(ALICE, PHONE),
        space: None,
    };
    let registry = held(&office.rows.registry).clone();
    let now = Store::now(&office.bed.desk);
    let again = office.proofs.find(&registry, whose.who, whose.space, now);
    assert!(again.expect("the rows").is_none());
}

/// RED when a proof stays for ever, or when a clock that was set back keeps one.
#[tokio::test]
async fn a_proof_is_given_out_again_for_some_minutes() {
    let office = Office::new();
    let old = KEPT_FOR.as_secs();
    let start = office.company.now().as_secs();
    for (asked, made) in [(10, 10), (10 + old - 1, 10), (10 + old, 10 + old), (11, 11)] {
        office.after(asked);
        let proof = office.phone().await;
        assert_eq!(made_at(&proof), start + made, "after {asked} seconds");
    }
}

/// Bob is in the company. RED when he gets the proof about the phone, or any other one.
#[tokio::test]
async fn whoever_is_in_gets_no_proof() {
    let office = Office::new();
    let _phone = office.phone().await;
    for about in [About::Account, a_space(7)] {
        let bob = office.asks(office.who(BOB, BOB), about).await;
        assert!(matches!(bob, Read::NotThere), "{bob:?}");
    }
    let stranger = Whether {
        asker: Asker::Stranger,
        ..whether(office.who(ALICE, PHONE), About::Account)
    };
    let store = &office.bed.desk;
    let none = office.proofs.of_an_end(store, &office.rows, &stranger);
    let none = none.await;
    assert!(matches!(none, Read::NotThere), "{none:?}");
}

/// RED when a row that cannot be read is "nobody signed it", or when that stays after the disk is well again.
#[tokio::test]
async fn a_row_that_cannot_be_read_is_not_kept() {
    let office = Office::new();
    for read in 1..5 {
        office.rows.fails.store(read, Ordering::SeqCst);
        let none = office.asks(office.who(ALICE, PHONE), About::Account).await;
        assert!(matches!(none, Read::NotKnown(_)), "{read}: {none:?}");
    }
    office.rows.fails.store(0, Ordering::SeqCst);
    let _proof = office.phone().await;
}

/// The leader of the group is away, so nobody knows whether the log ends here. RED when this server says so all the same.
#[tokio::test]
async fn without_the_leader_there_is_no_proof() {
    let office = Office::new();
    office.bed.desk.around().fault = Some(Fault::NoRows);
    let none = office.asks(office.who(ALICE, PHONE), About::Account).await;
    assert!(matches!(none, Read::NotKnown(_)), "{none:?}");
}

/// RED when somebody who asks with many devices fills the memory of this server.
#[tokio::test]
async fn the_memory_has_an_end() {
    let office = Office::new();
    for number in 0..=u8::MAX {
        let whose = office.who(ALICE, number);
        let _none_or_one = office.asks(whose, a_space(7)).await;
        assert!(held(&office.proofs.kept).len() <= KEPT_MOST);
    }
}

/// The first row of a space. From it on the space belongs to this account.
fn begins(account: AccountId, space: SpaceId) -> Change {
    Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Now(SpaceRow {
            space,
            account,
            kind: SpaceKind::Shared,
            key_epoch: Epoch::FIRST,
            history: HistoryMode::Full,
            chain_head: Head {
                chain: ChainId::space(space),
                seq: ChainSeq::new(3),
                hash: Hash48::from_bytes([7; 48]),
            },
            created_by: member(ALICE),
            archived_at: None,
            history_days: None,
            new_objects: LockRule::None,
        }),
    })
}

/// The space that somebody lost belongs to another company, whose lists move by themselves. RED when a proof about the space stays although
/// one of the two lists has moved.
#[test]
fn a_proof_about_a_space_hangs_on_both_lists() {
    let office = Office::new();
    let mut registry = MemRegistry::new();
    let space = SpaceId::from_bytes([7; 16]);
    let owner = Company::new(2).account();
    registry.seed(&[begins(owner, space)]);
    let whose = Whose {
        who: office.who(BOB, BOB),
        space: Some(space),
    };
    let entry = |log, n: u8| {
        let row = EntryRow {
            account: owner,
            key: EntryKey {
                log,
                seq: ChainSeq::new(u64::from(n)),
            },
            time: LeaderTime::from_secs(1),
            hash: Hash48::from_bytes([n; 48]),
            entry: Vec::new(),
        };
        Change::PutLogMark(LogMark::after(None, &row, None))
    };
    let mut before = MadeFrom::read(&registry, &whose).expect("the rows");
    for (log, n) in [(LogOf::Team, 1), (LogOf::Space(space), 2)] {
        registry.seed(&[entry(log, n)]);
        let after = MadeFrom::read(&registry, &whose).expect("the rows");
        assert_ne!(after, before, "{log:?}");
        before = after;
    }
}
