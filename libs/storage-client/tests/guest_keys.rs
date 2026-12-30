//! Anna shares "Plans" with Carol, who has an account of her own. Anna's phone may not read Carol's log, so the servers show it which key
//! is Carol's, with the entry that Carol's own device has signed. Every entry here is a real one, and the proof is the one that a server
//! makes.

mod common;

use std::{collections::BTreeSet, sync::Arc};

use azlin_chain::{Restores, TeamHead};
use azlin_client::{
    enroll::{NewAccount, OwnDevice},
    new_keys::{
        names::{EntryNames, Name},
        Files, JustRead, NextSpaceKey, NoNewKey, Outcome, ReadSoFar, Why,
    },
    signed_in::{read_guest_keys, MemberList, NewSpace, OpensWith, SpaceKeys, TeamLog},
    Client, SpaceEnds,
};
use azlin_contract::native::Verb;
use azlin_guest_proof::show;
use azlin_keys::{
    strong::{recovery::WayForm, KeyBundle, StrongKeys},
    EntropyError,
};
use azlin_known::Read;
use azlin_regbase::Place;
use azlin_seams::{sim::Rng, AccountKind, ChainSeq, Entropy, Epoch, KeyId, MemberId, Span, Stamp};
use azlin_space_log::UpTo;
use azlin_spaces::{
    write_entry, EntryText, GrantRole, GrantTo, Payer, SpaceKind, SpaceOp, SPACE_CHAIN_DOMAIN,
};
use azlin_teamlog::TrustedKeys;
use azlin_wire::{
    body::Body,
    refuse::{Missing, NotFound},
    values::{List as Row, Signatures, SpaceEntryBytes},
    verbs::{
        MemberGetAnswer, MissingWrap, SpaceEntry, SpaceRow, TeamRow, WhoIs, WrapKind, WrappedKey,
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

/// Anna shares the space with Carol without a passkey, and that waits for a day. By now it counts.
fn two_days_ago() -> Stamp {
    earlier(Span::days(2))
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
    fn opened_by(name: &str, seed: u64) -> Account {
        let who = EntryNames::Person {
            name: Name::new(name).unwrap(),
            mail: None,
            device: None,
        };
        let (kind, time) = (AccountKind::Personal, two_days_ago());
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

    fn place(&self) -> Place {
        self.log(NOW).place().unwrap()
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
        let mut state = storage.state();
        let head = state.group.sign(TeamHead {
            account: self.new.account(),
            place: self.place(),
            state: rows.root(),
            signed: NOW,
        });
        let answer = MemberGetAnswer { head };
        let says = Fate::says_with(answer, &proof.write().unwrap());
        state.fate(Verb::MemberGet, says);
    }
}

/// "Plans" as the servers have it, and the two people in it.
struct Plans {
    anna: Account,
    carol: Account,
    rows: Vec<SpaceRow>,
    wraps: Vec<WrappedKey>,
}

impl Plans {
    /// Anna makes the space and shares it with Carol.
    fn new() -> Plans {
        let (anna, carol) = (
            Account::opened_by("Anna", 1),
            Account::opened_by("Carol", 3),
        );
        let (time, kind) = (two_days_ago(), SpaceKind::Shared);
        let log = anna.log(time);
        let new = NewSpace::make(SPACE, kind, &log, anna.phone(), time, &mut drawn(5)).unwrap();
        let mut plans = Plans {
            rows: vec![SpaceRow {
                seq: ChainSeq::MIN,
                time,
                entry: new.change().entry.clone(),
            }],
            wraps: new.change().keys.as_slice().to_vec(),
            anna,
            carol,
        };
        let place = plans.list(time).place().unwrap();
        let her_log = plans.carol.log(time);
        let text = EntryText {
            space: SPACE,
            seq: place.seq.next().unwrap(),
            prev: place.hash,
            epoch: place.restores,
            signer: plans.anna.phone().id(),
            team: log.place().unwrap(),
            op: SpaceOp::Grant {
                to: GrantTo::Guest {
                    account: plans.carol.new.account(),
                    member: plans.carol.member(),
                    first_entry: her_log.at(time).genesis_hash().unwrap(),
                    log: her_log.place().unwrap(),
                },
                role: GrantRole::Editor,
                cap_bytes: None,
                payer: Payer::Owner,
            },
        };
        let written = write_entry(&text).unwrap();
        let key = plans.anna.phone().signing_key().unwrap();
        let signatures = key.sign(&SPACE_CHAIN_DOMAIN, &written, &mut drawn(6));
        let signatures = signatures.unwrap().as_bytes().to_vec();
        let entry = SpaceEntry {
            entry: SpaceEntryBytes::new(text.preimage().unwrap()).unwrap(),
            signatures: Signatures::new(signatures).unwrap(),
            cosigners: Row::new(Vec::new()).unwrap(),
            passkeys: Row::new(Vec::new()).unwrap(),
        };
        plans.takes(entry, time);
        plans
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

    fn next_key(&self, list: &MemberList) -> Result<NextSpaceKey, NoNewKey> {
        let keys = self.opens(&self.anna);
        self.reads(list, |lists| {
            NextSpaceKey::make(lists, &keys, Why::Wanted, &NO_FILES, &mut drawn(7))
        })
    }

    /// The servers take the new key.
    fn have(&mut self, next: &NextSpaceKey) {
        self.takes(next.change().entry.clone(), NOW);
        self.wraps.extend_from_slice(next.change().keys.as_slice());
        assert_eq!(next.outcome(&self.list(NOW)), Outcome::Counts);
    }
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
    let mut plans = Plans::new();
    assert!(plans.opens(&plans.carol).newest().is_err());

    let mut list = plans.list(NOW);
    plans.carol.shows_her(&storage);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    let next = plans.next_key(&list).unwrap();
    let both = [&plans.anna, &plans.carol].map(|of| key_of(of.new.person()));
    assert_eq!(whom(&next), BTreeSet::from(both));
    // She was shown a moment ago, so nobody asks for her again.
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    assert_eq!(storage.state().count(Verb::MemberGet), 1);

    plans.have(&next);
    let hers = plans.opens(&plans.carol);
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
    let mut plans = Plans::new();
    let mut list = plans.list(NOW);
    let nobody = NotFound {
        what: Missing::Person,
    };
    let refused = Fate::Refused(nobody.into());
    storage.state().fate(Verb::MemberGet, refused);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    let next = plans.next_key(&list).unwrap();
    let (annas, carols) = (
        key_of(plans.anna.new.person()),
        key_of(plans.carol.new.person()),
    );
    assert_eq!(whom(&next), BTreeSet::from([annas]));
    plans.have(&next);
    assert!(plans.opens(&plans.carol).newest().is_err());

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
    plans.carol.shows_her(&storage);
    read_guest_keys(&client, &mut list, NOW).await.unwrap();
    let given = gives(&list);
    assert_eq!(given.len(), 1);
    plans.wraps.extend(given);
    let hers = plans.opens(&plans.carol);
    assert_eq!(hers.newest().unwrap().key_id(), next.key().key_id());
    client.stop().await;
}
