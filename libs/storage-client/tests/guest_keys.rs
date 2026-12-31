//! Anna shares "Plans" with Carol, who has an account of her own. Anna's phone may not read Carol's log, so the servers show it which key
//! is Carol's, with the entry that Carol's own device has signed. That Carol has left her company comes in the same way. Every entry here is
//! a real one, and the proof is the one that a server makes.

mod common;

use std::{collections::BTreeSet, sync::Arc};

use azlin_chain::{Restores, TeamHead};
use azlin_client::{
    enroll::{NewAccount, OwnDevice},
    new_keys::{
        due_in_space,
        names::{EntryNames, Name},
        Files, JustRead, NextSpaceKey, NoNewKey, Outcome, ReadSoFar, Why,
    },
    signed_in::{read_guest_keys, MemberList, NewSpace, OpensWith, SpaceKeys, TeamLog, Who},
    Client, SpaceEnds,
};
use azlin_contract::native::Verb;
use azlin_guest_proof::{
    show,
    testkit::{member, Company},
    KeyNow,
};
use azlin_keys::{
    strong::{recovery::WayForm, KeyBundle, StrongKeys},
    EntropyError,
};
use azlin_known::Read;
use azlin_seams::{sim::Rng, AccountKind, ChainSeq, Entropy, Epoch, KeyId, MemberId, Span, Stamp};
use azlin_space_log::UpTo;
use azlin_spaces::{
    write_entry, DueReason, EntryText, GrantRole, GrantTo, HistoryMode, Payer, SpaceKind, SpaceOp,
    TableName, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::{Role, TrustedKeys};
use azlin_wire::{
    body::Body,
    refuse::{Missing, NotFound},
    values::{List as Row, Setting, Signatures, SpaceEntryBytes},
    verbs::{
        GuestPlace, GuestPlaces, LogGetAnswer, LogPage, MemberGetAnswer, MemberProof, MissingWrap,
        SpaceEntry, SpaceRow, TeamRow, WhoIs, WrapKind, WrappedKey,
    },
};
use azul_testroom::Room;
use common::{
    device::settings,
    group::{earlier, NOW},
    storage::{Fate, Storage},
    SPACE,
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

/// The space has no file yet, and no log.
const NO_FILES: Files<'static> = Files {
    read: ReadSoFar {
        files: UpTo::Nothing,
        logs: &[],
    },
    ends: &SpaceEnds::NoLog,
};

/// Anna shares a space without a passkey, and that waits for a day. What she has done before yesterday counts by now.
fn days_ago(days: u64) -> Stamp {
    earlier(Span::days(days))
}

/// What a server answers now when somebody asks for a person of another account.
fn shows(storage: &Storage, head: TeamHead, proof: &MemberProof) {
    let mut state = storage.state();
    let head = state.group.sign(head);
    let says = Fate::says_with(MemberGetAnswer { head }, &proof.write().unwrap());
    state.fate(Verb::MemberGet, says);
}

fn key_of(person: &KeyBundle) -> KeyId {
    let keys = StrongKeys::from_bundle(person).unwrap();
    let key = keys.public().unwrap().kem;
    KeyId::of_sealing(key.suite, &key.bytes)
}

/// Somebody with an account of her own, and the log of it as the servers have it.
struct Account {
    new: NewAccount,
    team: Vec<TeamRow>,
}

impl Account {
    fn opened_by(name: &str, time: Stamp, seed: u64) -> Account {
        let who = EntryNames::Person {
            name: Name::new(name).unwrap(),
            mail: None,
            device: None,
        };
        let kind = AccountKind::Personal;
        let new = NewAccount::draw(kind, &who, time, &mut drawn(seed)).unwrap();
        let first = new.first_change(WayForm::ForTests, &mut drawn(seed + 1));
        let first = first.unwrap();
        let entries = first.entries.as_slice().iter().cloned();
        let team = (0..).zip(entries).map(|(seq, entry)| TeamRow {
            seq: ChainSeq::new(seq),
            time,
            entry,
        });
        Account {
            team: team.collect(),
            new,
        }
    }

    fn member(&self) -> MemberId {
        self.new.member()
    }

    fn phone(&self) -> &OwnDevice {
        self.new.first_device()
    }

    /// The log, read to its end with a head that was signed at that time.
    fn log(&self, signed: Stamp) -> TeamLog {
        let mut log = TeamLog::new(self.new.account(), TrustedKeys::none());
        log.take(&self.team, signed).unwrap();
        log
    }

    /// What a server answers now when somebody asks for the person of this account.
    fn shows_her(&self, storage: &Storage) {
        let team = self.log(NOW).at(NOW);
        let rows = team.rows().unwrap();
        let who = WhoIs::Member {
            member: self.member(),
        };
        let mut entry = |at: ChainSeq| {
            let row = self.team.iter().find(|row| row.seq == at);
            row.map(|row| row.entry.clone()).ok_or(())
        };
        let proof = show(&team, &rows, &who, NOW, &mut entry).unwrap();
        let head = TeamHead {
            account: self.new.account(),
            place: self.log(NOW).place().unwrap(),
            state: rows.root(),
            times: team.tip().times().unwrap(),
            signed: NOW,
        };
        shows(storage, head, &proof);
    }
}

/// "Plans" as the servers have it, and Anna, who has made it.
struct Plans {
    anna: Account,
    rows: Vec<SpaceRow>,
    wraps: Vec<WrappedKey>,
}

impl Plans {
    fn of_anna(time: Stamp) -> Plans {
        let anna = Account::opened_by("Anna", time, 1);
        let (log, kind) = (anna.log(time), SpaceKind::Shared);
        let new = NewSpace::make(SPACE, kind, &log, anna.phone(), time, &mut drawn(5)).unwrap();
        Plans {
            rows: vec![SpaceRow {
                seq: ChainSeq::MIN,
                time,
                entry: new.change().entry.clone(),
            }],
            wraps: new.change().keys.as_slice().to_vec(),
            anna,
        }
    }

    /// Anna shares the space with this guest.
    fn lets_in(&mut self, to: GrantTo, time: Stamp) {
        let grant = SpaceOp::Grant {
            to,
            role: GrantRole::Editor,
            cap_bytes: None,
            payer: Payer::Owner,
        };
        self.orders(grant, time);
    }

    /// Anna's phone signs this order, and the servers take it.
    fn orders(&mut self, op: SpaceOp, time: Stamp) {
        let place = self.list(time).place().unwrap();
        let text = EntryText {
            space: SPACE,
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            epoch: place.restores,
            signer: self.anna.phone().id(),
            team: self.anna.log(time).place().unwrap(),
            op,
        };
        let written = write_entry(&text).unwrap();
        let key = self.anna.phone().signing_key().unwrap();
        let signatures = key.sign(&SPACE_CHAIN_DOMAIN, &written, &mut drawn(6));
        let signatures = signatures.unwrap().as_bytes().to_vec();
        let entry = SpaceEntry {
            entry: SpaceEntryBytes::new(text.preimage().unwrap()).unwrap(),
            signatures: Signatures::new(signatures).unwrap(),
            cosigners: Row::new(Vec::new()).unwrap(),
            passkeys: Row::new(Vec::new()).unwrap(),
        };
        self.takes(entry, time);
    }

    fn takes(&mut self, entry: SpaceEntry, time: Stamp) {
        let seq = ChainSeq::new(self.rows.len() as u64);
        self.rows.push(SpaceRow { seq, time, entry });
    }

    /// The member list as Anna's phone reads it.
    fn list(&self, signed: Stamp) -> MemberList {
        let log = self.anna.log(signed);
        let mut list = MemberList::new(SPACE, &log);
        list.take(&self.rows, &log, signed).unwrap();
        list
    }

    /// The keys of the space that this person opens with everything that the servers have.
    fn opens(&self, whose: &Account) -> SpaceKeys {
        let person = OpensWith::new(whose.member(), [whose.new.person()]).unwrap();
        SpaceKeys::open(self.list(NOW).state(), &person, &self.wraps, NOW).unwrap()
    }

    /// Anna's phone does something by this list.
    fn reads<T>(&self, list: &MemberList, does: impl FnOnce(&JustRead<'_>) -> T) -> T {
        let (log, restores) = (self.anna.log(NOW), Arc::new(Restores::new()));
        does(&JustRead::of(&log, list, restores, self.anna.phone(), NOW).unwrap())
    }

    fn next_key(&self, list: &MemberList, why: Why) -> Result<NextSpaceKey, NoNewKey> {
        let keys = self.opens(&self.anna);
        self.reads(list, |lists| {
            NextSpaceKey::make(lists, &keys, why, &NO_FILES, &mut drawn(7))
        })
    }

    /// Why Anna's phone would make a new key now.
    async fn due(&self, client: &Client, list: &MemberList) -> Vec<DueReason> {
        let (log, restores) = (self.anna.log(NOW), Arc::new(Restores::new()));
        let lists = JustRead::of(&log, list, restores, self.anna.phone(), NOW).unwrap();
        let due = due_in_space(client, &lists).await.unwrap();
        due.into_iter().map(|due| due.reason).collect()
    }

    /// The servers take the new key.
    fn have(&mut self, next: &NextSpaceKey, time: Stamp) {
        self.takes(next.change().entry.clone(), time);
        self.wraps.extend_from_slice(next.change().keys.as_slice());
        assert_eq!(next.outcome(&self.list(NOW)), Outcome::Counts);
    }
}

/// Carol with an account of her own, and "Plans", which Anna shares with her.
fn shared_with_carol(history: HistoryMode) -> (Plans, Account) {
    let time = days_ago(2);
    let carol = Account::opened_by("Carol", time, 3);
    let log = carol.log(time);
    let guest = GrantTo::Guest {
        account: carol.new.account(),
        member: carol.member(),
        first_entry: log.at(time).genesis_hash().unwrap(),
        log: log.place().unwrap(),
    };
    let mut plans = Plans::of_anna(time);
    if history != HistoryMode::Full {
        plans.orders(SpaceOp::History { mode: history }, time);
    }
    plans.lets_in(guest, time);
    (plans, carol)
}

/// To whom the new key is sealed.
fn whom(next: &NextSpaceKey) -> BTreeSet<KeyId> {
    let wraps = next.change().keys.as_slice().iter();
    let wraps = wraps.filter(|wrap| wrap.kind == WrapKind::SpaceKey);
    wraps.map(|wrap| wrap.recipient).collect()
}

async fn annas_client(storage: &Storage, folder: &Room) -> Client {
    let client = Client::start(settings(storage, folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client
}

fn second() -> Epoch {
    Epoch::new(2).unwrap()
}

/// The next key goes to Carol too, and with it she reads what is older as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_opens_the_space() {
    let (storage, folder) = (Storage::start(1), Room::new("client"));
    let client = annas_client(&storage, &folder).await;
    let (mut plans, carol) = shared_with_carol(HistoryMode::Full);
    assert!(plans.opens(&carol).newest().is_err());

    let mut list = plans.list(NOW);
    carol.shows_her(&storage);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    let next = plans.next_key(&list, Why::Wanted).unwrap();
    let both = [&plans.anna, &carol].map(|of| key_of(of.new.person()));
    assert_eq!(whom(&next), BTreeSet::from(both));
    // She was shown a moment ago, so nobody asks for her again.
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    assert_eq!(storage.state().count(Verb::MemberGet), 1);

    plans.have(&next, NOW);
    let hers = plans.opens(&carol);
    let newest = hers.newest().unwrap();
    assert_eq!(
        (newest.epoch, newest.key_id()),
        (second(), next.key().key_id())
    );
    assert!(matches!(hers.numbered(Epoch::FIRST), Read::Known(_)));
    client.stop().await;
}

/// Somebody has broken into the server and does not want a new key, because he has the one of today. He says that he knows no Carol. The key is
/// made all the same, and Carol gets it when an honest server shows her.
#[tokio::test(flavor = "multi_thread")]
async fn a_space_with_a_guest_gets_a_new_key() {
    let (storage, folder) = (Storage::start(1), Room::new("client"));
    let client = annas_client(&storage, &folder).await;
    let (mut plans, carol) = shared_with_carol(HistoryMode::Full);
    let mut list = plans.list(NOW);
    let nobody = NotFound {
        what: Missing::Person,
    };
    let refused = Fate::Refused(nobody.into());
    storage.state().fate(Verb::MemberGet, refused);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    let next = plans.next_key(&list, Why::Wanted).unwrap();
    let (annas, carols) = (key_of(plans.anna.new.person()), key_of(carol.new.person()));
    assert_eq!(whom(&next), BTreeSet::from([annas]));
    plans.have(&next, NOW);
    assert!(plans.opens(&carol).newest().is_err());

    let missing = MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient: carols,
    };
    let keys = plans.opens(&plans.anna);
    let gives = |list: &MemberList| {
        plans.reads(list, |lists| {
            let parts = lists.space_keys_for_others(&keys, &[missing], &mut drawn(8));
            let parts = parts.unwrap().into_iter();
            parts
                .flat_map(|part| part.keys.into_vec())
                .collect::<Vec<_>>()
        })
    };
    // A server names a key that is missing. Nobody seals to it as long as nobody has signed that it is Carol's.
    let mut list = plans.list(NOW);
    assert_eq!(gives(&list), []);
    show_table(&storage, Setting::Unset);
    carol.shows_her(&storage);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    let given = gives(&list);
    assert_eq!(given.len(), 1);
    plans.wraps.extend(given);
    let hers = plans.opens(&carol);
    assert_eq!(hers.newest().unwrap().key_id(), next.key().key_id());
    client.stop().await;
}

/// Whoever comes into this space later does not read what is older. So key 1 is not for Carol, and her computer neither says that it is missing nor
/// asks for it every time.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_key_that_is_not_for_a_guest_is_not_missing() {
    let (storage, folder) = (Storage::start(1), Room::new("client"));
    let client = annas_client(&storage, &folder).await;
    let (mut plans, carol) = shared_with_carol(HistoryMode::Forward);
    let mut list = plans.list(NOW);
    carol.shows_her(&storage);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    let next = plans.next_key(&list, Why::Wanted).unwrap();
    plans.have(&next, NOW);

    let hers = plans.opens(&carol);
    assert_eq!(hers.newest().unwrap().key_id(), next.key().key_id());
    assert!(matches!(hers.numbered(Epoch::FIRST), Read::NotThere));
    assert_eq!(hers.missing_from(), None);
    client.stop().await;
}

/// Carol's number in the company where she works.
const CAROL: u8 = 3;

fn waits_until(company: &mut Company, then: Stamp) {
    company.waits(then.as_secs() - company.now().as_secs());
}

/// Every server says now that Carol stands in her company as she does here.
fn shows_carol(storage: &Storage, company: &Company) {
    let mut company = company.clone();
    waits_until(&mut company, NOW);
    let root = company.settled().rows().unwrap().root();
    let who = WhoIs::Member {
        member: member(CAROL),
    };
    let proof = company.shows(&who).unwrap();
    // A phone that does not take the answer of one server asks two more.
    for _ in 0..3 {
        shows(storage, company.head_with(root), &proof);
    }
}

/// Anna's phone reads the list, and the servers show it how Carol stands in her company now.
async fn reads_with_carol(
    client: &Client,
    storage: &Storage,
    plans: &Plans,
    company: &Company,
) -> MemberList {
    shows_carol(storage, company);
    let mut list = plans.list(NOW);
    read_guest_keys(client, &mut list, NOW).await.unwrap();
    list
}

/// Whom Anna lets in: Carol, as she stands in her company now.
fn carol_of(company: &Company) -> GrantTo {
    GrantTo::Guest {
        account: company.account(),
        member: member(CAROL),
        first_entry: company.first_entry(),
        log: company.place(),
    }
}

/// The table that goes along with a new key. The entry of the key names it.
fn table_of(next: &NextSpaceKey) -> &GuestPlaces {
    match &next.change().guests {
        Setting::Is(table) => table,
        Setting::Unset => panic!("a space with a guest, and no table"),
    }
}

/// Every server has this table for the newest key, or says that it has none.
fn show_table(storage: &Storage, table: Setting<&GuestPlaces>) {
    let mut state = storage.state();
    state.no_more_fates();
    for _ in 0..9 {
        let says = match table {
            Setting::Is(table) => {
                let page = LogPage::Guests;
                Fate::says_with(LogGetAnswer { page }, &table.write().unwrap())
            }
            Setting::Unset => Fate::says(LogGetAnswer {
                page: LogPage::NoGuests,
            }),
        };
        state.fate(Verb::LogGet, says);
    }
}

/// Carol leaves her company after key 2 was made. No list that Anna reads says so, and the table of key 2 ends before that entry. So key 3
/// is due. Its table names the entry, and no other key comes because of her, although Carol still stands in the list of "Plans". A server
/// that hides the table changes neither.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_who_left_her_company_makes_the_next_key_due_once() {
    let (storage, folder) = (Storage::start(1), Room::new("client"));
    let client = annas_client(&storage, &folder).await;
    let mut company = Company::new(2);
    waits_until(&mut company, days_ago(30));
    company.lets_in(1, CAROL, Role::Member, &[]);
    let mut plans = Plans::of_anna(days_ago(20));
    plans.lets_in(carol_of(&company), days_ago(20));
    let ends_at = |company: &Company| {
        vec![GuestPlace {
            account: company.account(),
            place: company.place(),
        }]
    };

    let list = reads_with_carol(&client, &storage, &plans, &company).await;
    assert_eq!(plans.due(&client, &list).await, []);
    let second = plans.next_key(&list, Why::Wanted).unwrap();
    let table = table_of(&second);
    assert_eq!(table.places.as_slice(), ends_at(&company));
    assert_eq!(whom(&second).len(), 2);
    plans.have(&second, days_ago(10));
    let list = plans.list(NOW);
    let state = list.state();
    let named = &state
        .epoch_record(state.key_epoch().unwrap())
        .unwrap()
        .guests;
    assert_eq!(*named, Some(TableName::of(&table.write().unwrap())));

    waits_until(&mut company, days_ago(8));
    company.takes_out(CAROL);
    show_table(&storage, Setting::Unset);
    let list = reads_with_carol(&client, &storage, &plans, &company).await;
    let carol_left = DueReason::Member {
        account: company.account(),
        member: member(CAROL),
    };
    for shown in [Setting::Is(table), Setting::Unset] {
        show_table(&storage, shown);
        assert_eq!(plans.due(&client, &list).await, [carol_left]);
    }

    let third = plans.next_key(&list, Why::Due(carol_left)).unwrap();
    assert_eq!(
        whom(&third),
        BTreeSet::from([key_of(plans.anna.new.person())])
    );
    let table = table_of(&third);
    assert_eq!(table.places.as_slice(), ends_at(&company));
    plans.have(&third, NOW);
    show_table(&storage, Setting::Unset);
    let list = reads_with_carol(&client, &storage, &plans, &company).await;
    for shown in [Setting::Is(table), Setting::Unset] {
        show_table(&storage, shown);
        assert_eq!(plans.due(&client, &list).await, []);
    }
    client.stop().await;
}

/// How a phone that has read this list sees the key of Carol.
#[derive(Debug, PartialEq, Eq)]
enum HerKey {
    GetsTheNext,
    NotKnown,
    /// She has left.
    None,
}

fn her_key(plans: &Plans, list: &MemberList, company: &Company) -> HerKey {
    let who = Who::new(&plans.anna.log(NOW), list, Arc::default(), NOW).unwrap();
    match who.key_of_guest(&company.account(), &member(CAROL), NOW) {
        Read::Known(KeyNow::Good { .. }) => HerKey::GetsTheNext,
        Read::Known(KeyNow::Due) => panic!("none of her devices was taken out"),
        Read::NotKnown(_) => HerKey::NotKnown,
        Read::NotThere => HerKey::None,
    }
}

/// Carol has left her company, and whoever made key 2 has seen that entry. Now somebody has broken into the servers. They say again that she is
/// there, under a head of a moment ago that ends one entry too early. A new phone of Anna's has never heard of Carol. It reads the table of key 2
/// first, takes this answer from no server, and seals the next key to Anna alone.
///
/// The servers can also hide the table. That closes the space for nobody. As soon as one of them shows it, what the phone was told before counts no
/// more.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_who_was_removed_does_not_come_back_with_the_next_key() {
    let (storage, folder) = (Storage::start(1), Room::new("client"));
    let client = annas_client(&storage, &folder).await;
    let mut company = Company::new(2);
    waits_until(&mut company, days_ago(30));
    company.lets_in(1, CAROL, Role::Member, &[]);
    let mut plans = Plans::of_anna(days_ago(20));
    plans.lets_in(carol_of(&company), days_ago(20));
    let before = company.clone();
    waits_until(&mut company, days_ago(8));
    company.takes_out(CAROL);
    let list = reads_with_carol(&client, &storage, &plans, &company).await;
    let second = plans.next_key(&list, Why::Wanted).unwrap();
    let table = table_of(&second);
    plans.have(&second, NOW);

    show_table(&storage, Setting::Is(table));
    let list = reads_with_carol(&client, &storage, &plans, &before).await;
    assert_eq!(her_key(&plans, &list, &company), HerKey::NotKnown);
    let third = plans.next_key(&list, Why::Wanted).unwrap();
    let anna = key_of(plans.anna.new.person());
    assert_eq!(whom(&third), BTreeSet::from([anna]));
    // The table of key 3 says no less than that of key 2.
    assert_eq!(table_of(&third), table);

    show_table(&storage, Setting::Unset);
    let mut list = reads_with_carol(&client, &storage, &plans, &before).await;
    assert_eq!(her_key(&plans, &list, &company), HerKey::GetsTheNext);
    show_table(&storage, Setting::Is(table));
    shows_carol(&storage, &company);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    assert_eq!(her_key(&plans, &list, &company), HerKey::None);

    // The table was read, so nobody is asked for it a second time.
    let asked = storage.state().count(Verb::LogGet);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    assert_eq!(storage.state().count(Verb::LogGet), asked);
    client.stop().await;
}
