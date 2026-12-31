//! The calls that are one question each: what goes out and as whom, and what counts as an answer.

mod common;

use std::sync::Arc;

use azlin_chain::{LogRecordEnd, Signed, SignedEnds, TeamHead};
use azlin_client::{
    Claimed, Client, Handed, LeftNote, Lost, NoWord, NotDone, OlderHeads, Prices, SpaceEnds,
    Teller, WrapsLeft,
};
use azlin_cluster_map::prices::SignedPrices;
use azlin_content::{pack::pack_name, PackId, PackName};
use azlin_contract::native::Verb;
use azlin_regbase::{LeaderTime, LogName, MemberId, Place, RecordNumber, RecordPlace};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId, RestoreEpoch, SpaceId, Span};
use azlin_spaces::TableName;
use azlin_sync_node::{HoldOn, LockKind, Order};
use azlin_wire::{
    body::Body,
    head::Header,
    ids::{
        Again, DropId, HeadHash, HeadNumber, Named, ObjectName, PricesNumber, RequestId, TreeHash,
    },
    refuse::{Forbidden, Missing, NotFound, WhyForbidden},
    values::{
        DeviceKeys, Envelope, EvidenceBytes, HeadBytes, List, ObjectLength, Setting, Signatures,
        Switch, TeamEntryBytes, Told, TreePlace, TreeRows, WhyNotKnown,
    },
    verbs::{
        Adding, CalledDamaged, DeviceEnrollBegin, DeviceEnrollBeginAnswer, DropReceipts, Dropped,
        EnrollWay, Enrolled, Enrollment, EntitlementPutAnswer, EntitlementTaken, EntryAdded,
        Evidence, EvidenceKind, GuestPlace, GuestPlaces, HeadListAnswer, Heads, Healths, HeldThing,
        HoldSetAnswer, KeptHeads, KeyOf, KeysAddAnswer, KeysOf, LinkEnded, LinkRevoke,
        LinkRevokeAnswer, LockGetAnswer, LockSetAnswer, LogGetAnswer, LogPage, MayLose,
        MissingWrap, MissingWraps, NewWraps, ObjectHealth, ObjectVerifyAnswer, ObjectVerifyBody,
        Ordered, Outcomes, PastHead, Pieces, PriceListAnswer, PriceTable, PushRegister,
        PushRegisterAnswer, Reach, RequestUpload, RequestUploadAnswer, Rest, RestoreAsOf,
        RestoreAsOfAnswer, RestoreOf, RestoreSigned, Restored, RestoredRow, Restoring, RightProof,
        SignUp, SignedRestore, SpaceKeyGetAnswer, Survived, TeamChange, TeamEntry, TeamLogAppend,
        WrapAdded, WrapKind, WrappedKey, WrappedKeys, WrapsAdded, Writer,
    },
};
use azul_testroom::Room;
use bytes::Bytes;
use common::{
    device::{settings, Device, Shared},
    group::{earlier, first_entry, later, Group, NOW},
    person::{ACCOUNT, DEVICE},
    storage::{Fate, Storage},
    OTHER_SPACE, SPACE,
};

const ANNA: u8 = 1;

/// An app that is signed in, beside so many servers.
struct App {
    storage: Storage,
    client: Client,
    _folder: Room,
}

impl App {
    async fn beside(servers: usize) -> App {
        let storage = Storage::start(servers);
        let folder = Room::new("client");
        let client = Client::start(settings(&storage, &folder)).await.unwrap();
        client.sign_in(Arc::new(storage.person().clone()));
        App {
            storage,
            client,
            _folder: folder,
        }
    }

    fn hears(&self, verb: Verb, fates: impl IntoIterator<Item = Fate>) {
        for fate in fates {
            self.storage.state().fate(verb, fate);
        }
    }

    /// Which server was asked each time.
    fn asked(&self, verb: Verb) -> Vec<usize> {
        let state = self.storage.state();
        let asked = state.asked.iter().filter(|(_, of)| *of == verb);
        asked.map(|(node, _)| *node).collect()
    }
}

/// What a caller sees of an answer that nobody has signed.
fn shown<T: Clone>(answer: Result<Claimed<T>, NotDone>) -> Result<T, NotDone> {
    answer.map(|told| told.to_show().clone())
}

fn time() -> LeaderTime {
    LeaderTime::from_secs(NOW.as_secs())
}

fn objects(numbers: &[u8]) -> Vec<Named> {
    let object = |number: &u8| Named {
        name: ObjectName::Pack {
            id: PackId::from_bytes([*number; 16]),
        },
        hash: PackName::from_bytes([*number; 32]),
    };
    numbers.iter().map(object).collect()
}

fn record(number: u64) -> RecordPlace {
    RecordPlace {
        number: RecordNumber::new(number).unwrap(),
        running: Hash48::from_bytes([9; 48]),
    }
}

fn locks(names: Vec<Named>) -> Order {
    Order::Lock {
        names,
        kind: LockKind::Governance,
        until: later(Span::days(300)),
    }
}

fn outcomes(outcomes: &[Ordered]) -> Vec<u8> {
    let outcomes = List::new(outcomes.to_vec()).unwrap();
    Outcomes { outcomes }.encode().unwrap()
}

/// Anna locks two contracts for a year. The answer has one outcome for each, in the order of the record. When a server sends one or three, nobody
/// can say which contract is locked. The order may have been carried out, so this is "not known" and never "refused".
#[tokio::test(flavor = "multi_thread")]
async fn each_object_of_an_order_has_its_own_outcome() {
    let storage = Storage::start(1);
    let anna = Device::new(&storage, &Shared::default(), ANNA).await;
    let again = Again::Now;
    let hears = |verb, fate| storage.state().fate(verb, fate);
    let lock = anna.orders(locks(objects(&[1, 2])));
    let says = |all: &[Ordered]| Fate::says_with(LockSetAnswer { again }, &outcomes(all));
    let all = [Ordered::Now, Ordered::NotThere];
    hears(Verb::LockSet, says(&all));
    let told = shown(anna.client.lock(&lock).await);
    assert_eq!(told, Ok(all.to_vec()));
    let not_known = Err(NotDone::Unknown(Lost::Odd));
    for other in [&all[..1], &[Ordered::Now; 3]] {
        hears(Verb::LockSet, says(other));
        assert_eq!(shown(anna.client.lock(&lock).await), not_known);
    }
    hears(
        Verb::LockSet,
        Fate::says_with(LockSetAnswer { again }, b"no list"),
    );
    assert_eq!(shown(anna.client.lock(&lock).await), not_known);

    // A hold on the whole space and an order that takes another one back name no object, and have one outcome.
    let whole = Order::Hold {
        on: HoldOn::Space,
        why: vec![1],
    };
    let two = Order::Hold {
        on: HoldOn::Objects {
            names: objects(&[1, 2]),
        },
        why: vec![1],
    };
    let ends = Order::HoldEnd { hold: record(4) };
    let stops = || Order::Stop { order: record(5) };
    for (order, count) in [(whole, 1), (two, 2), (ends, 1), (stops(), 1)] {
        let order = anna.orders(order);
        let all = vec![Ordered::Now; count];
        for (said, told) in [(count, Ok(all)), (count + 1, not_known.clone())] {
            let body = outcomes(&vec![Ordered::Now; said]);
            hears(
                Verb::HoldSet,
                Fate::says_with(HoldSetAnswer { again }, &body),
            );
            assert_eq!(shown(anna.client.hold(&order).await), told);
        }
    }
    hears(Verb::LockSet, says(&[Ordered::WithoutEffect]));
    let stopped = shown(anna.client.lock(&anna.orders(stops())).await);
    assert_eq!(stopped, Ok(vec![Ordered::WithoutEffect]));
    anna.client.stop().await;
}

/// `Client::delete` takes only objects of which the device has shown that its files do not need them. A program that signs a `Delete` and gives it
/// to `Client::lock` does not get around that: the order stays on this device.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_goes_out_by_its_own_call_only() {
    let storage = Storage::start(1);
    let anna = Device::new(&storage, &Shared::default(), ANNA).await;
    let names = || objects(&[1]);
    let deletes = || Order::Delete { names: names() };
    let back = || Order::Back { names: names() };
    let holds = Order::Hold {
        on: HoldOn::Space,
        why: vec![1],
    };
    let ends = Order::HoldEnd { hold: record(4) };
    for order in [deletes(), back(), holds, ends] {
        let told = shown(anna.client.lock(&anna.orders(order)).await);
        assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
    }
    let erases = Order::Erase { names: names() };
    for order in [deletes(), back(), locks(names()), erases] {
        let told = shown(anna.client.hold(&anna.orders(order)).await);
        assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
    }
    let state = storage.state();
    let asked = [Verb::LockSet, Verb::HoldSet].map(|verb| state.count(verb));
    assert_eq!(asked, [0, 0]);
    drop(state);
    anna.client.stop().await;
}

/// "The disk of the server failed" stays that. It does not become "nothing is locked", and a list of three healths for two objects is no answer.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_server_cannot_say_about_an_object_is_not_good_news() {
    let app = App::beside(1).await;
    let lock = Told::NotKnown(WhyNotKnown::Failed);
    let says = Fate::says(LockGetAnswer { lock: lock.clone() });
    app.hears(Verb::LockGet, [says]);
    let told = app.client.lock_now(SPACE, HeldThing::Space).await;
    assert_eq!(shown(told), Ok(lock));

    let names = objects(&[1, 2]).into_iter().map(|object| object.name);
    let of = ObjectVerifyBody {
        names: List::new(names.collect()).unwrap(),
    };
    let says = |all: &[ObjectHealth]| {
        let outcomes = List::new(all.to_vec()).unwrap();
        let body = Healths { outcomes }.encode().unwrap();
        Fate::says_with(ObjectVerifyAnswer {}, &body)
    };
    let all = [ObjectHealth::Lost, ObjectHealth::NotThere];
    app.hears(Verb::ObjectVerify, [says(&all)]);
    let told = shown(app.client.health(SPACE, &of).await);
    assert_eq!(told, Ok(all.to_vec()));
    app.hears(Verb::ObjectVerify, [says(&[ObjectHealth::NotThere; 3])]);
    let told = shown(app.client.health(SPACE, &of).await);
    assert_eq!(told, Err(NotDone::NoAnswer(Lost::Odd)));
    app.client.stop().await;
}

fn wrap(epoch: u32, recipient: u8) -> WrappedKey {
    WrappedKey {
        kind: WrapKind::SpaceKey,
        epoch: Epoch::new(epoch).unwrap(),
        recipient: KeyId::from_bytes([recipient; 32]),
        of: KeyOf::Space { space: SPACE },
        envelope: Envelope::new(vec![0xe0]).unwrap(),
    }
}

fn wraps(keys: &[WrappedKey], rest: Rest) -> Fate {
    let keys = List::new(keys.to_vec()).unwrap();
    let body = WrappedKeys { keys }.write().unwrap();
    Fate::says_with(SpaceKeyGetAnswer { rest }, &body)
}

/// Key 7 is wrapped to Bob and to a group of his, and the first part ends between the two. A server that begins again from the front, one with an older
/// key than the device asked for, and one that says "more" after an empty part do not go on. Then the next server is asked for the same part.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_of_keys_is_whole_or_no_list() {
    let app = App::beside(3).await;
    let of = KeysOf::Space { space: SPACE };
    let from = Epoch::new(7).unwrap();
    let all = [wrap(7, 1), wrap(7, 2), wrap(8, 1)];
    let first = || wraps(&all[..1], Rest::More);
    let second = || wraps(&all[1..], Rest::End);
    app.hears(Verb::SpaceKeyGet, [first(), second()]);
    assert_eq!(app.client.wrapped_keys(of, from).await, Ok(all.to_vec()));

    let again = || wraps(&all, Rest::End);
    let older = || wraps(&[wrap(6, 3)], Rest::End);
    let empty = || wraps(&[], Rest::More);
    for odd in [again(), older(), empty()] {
        app.hears(Verb::SpaceKeyGet, [first(), odd, second()]);
        assert_eq!(app.client.wrapped_keys(of, from).await, Ok(all.to_vec()));
        let asked = app.asked(Verb::SpaceKeyGet);
        let [.., odd, good] = asked[..] else {
            panic!("{asked:?}");
        };
        assert_ne!(odd, good, "the one that did not go on");
    }

    // All of them do it. Half of the list is not handed out as the list.
    let before = app.asked(Verb::SpaceKeyGet).len();
    app.hears(Verb::SpaceKeyGet, [first(), empty(), empty(), empty()]);
    let told = app.client.wrapped_keys(of, from).await;
    assert_eq!(told, Err(NotDone::NoAnswer(Lost::Odd)));
    assert_eq!(app.asked(Verb::SpaceKeyGet).len(), before + 4);
    app.client.stop().await;
}

/// The note and the list of those who miss a key are other documents. Whoever asks for them as a list of keys is told so before anything goes out.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_no_list_of_keys_has_a_call_of_its_own() {
    let app = App::beside(1).await;
    let of = KeyOf::Space { space: SPACE };
    let key = Epoch::new(7).unwrap();
    for no_list in [KeysOf::Note, KeysOf::Missing { of }] {
        let told = app.client.wrapped_keys(no_list, Epoch::FIRST).await;
        assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
    }
    assert!(app.asked(Verb::SpaceKeyGet).is_empty());

    let bob = MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient: KeyId::from_bytes([2; 32]),
    };
    let wraps = List::new(vec![bob]).unwrap();
    let body = MissingWraps { wraps }.write().unwrap();
    let rest = Rest::End;
    let says = Fate::says_with(SpaceKeyGetAnswer { rest }, &body);
    app.hears(Verb::SpaceKeyGet, [says]);
    let told = shown(app.client.missing_keys(of, key).await);
    assert_eq!(told, Ok(vec![bob]));
    app.client.stop().await;
}

/// Bob wants to send his invoice to a request of another department, and asks who made it. One server sends bytes that are no proof, so the next one is
/// asked. Its proof can be read and does not show it. That is found out only by the check, which says that it doubts the answer, and the next question goes
/// to another server.
#[tokio::test(flavor = "multi_thread")]
async fn who_made_a_request_is_asked_at_another_server() {
    let app = App::beside(3).await;
    let group = Arc::clone(&app.storage.state().group);
    let entry = TeamEntry {
        entry: TeamEntryBytes::new(vec![1, 2]).unwrap(),
        signatures: Signatures::new(vec![3]).unwrap(),
        cosigners: List::new(Vec::new()).unwrap(),
        passkeys: List::new(Vec::new()).unwrap(),
        names: Setting::Unset,
    };
    let shown = RightProof {
        team: List::new(vec![entry]).unwrap(),
        space: List::new(Vec::new()).unwrap(),
        team_head: group.sign(TeamHead {
            account: ACCOUNT,
            place: first_entry(),
            state: Hash48::from_bytes([7; 48]),
            times: Hash48::from_bytes([2; 48]),
            signed: NOW,
        }),
        space_head: Setting::Unset,
        certificate: group.certificate(),
    };
    let rest = Rest::End;
    let proof = || Fate::says_with(SpaceKeyGetAnswer { rest }, &shown.write().unwrap());
    let rubbish = Fate::says_with(SpaceKeyGetAnswer { rest }, b"no proof");
    app.hears(Verb::SpaceKeyGet, [rubbish, proof(), proof()]);
    let request = RequestId::from_bytes([6; 16]);
    let mut teller = Teller::default();
    for _ in 0..2 {
        let ask = app.client.who_made_request_by(SPACE, request, &mut teller);
        assert_eq!(ask.await.unwrap().to_show(), &shown);
        teller.doubt();
    }
    let mut asked = app.asked(Verb::SpaceKeyGet);
    asked.sort_unstable();
    assert_eq!(asked, [0, 1, 2]);
    app.client.stop().await;
}

/// Only `not_found` means that nobody has left a note. A server that refuses for another reason has not said so, and the new device asks again.
#[tokio::test(flavor = "multi_thread")]
async fn a_note_that_was_not_shown_is_not_a_missing_one() {
    let app = App::beside(1).await;
    let rest = Rest::End;
    let nothing = NotFound {
        what: Missing::Object,
    };
    let not_you = Forbidden {
        why: WhyForbidden::Role,
    };
    let fates = [
        Fate::says_with(SpaceKeyGetAnswer { rest }, b"sealed"),
        Fate::Refused(nothing.into()),
        Fate::Refused(not_you.into()),
        Fate::says(SpaceKeyGetAnswer { rest }),
    ];
    app.hears(Verb::SpaceKeyGet, fates);
    let Ok(LeftNote::Here(note)) = app.client.note().await else {
        panic!("the note is there");
    };
    assert_eq!(note.as_bytes(), b"sealed");
    assert_eq!(app.client.note().await, Ok(LeftNote::NotThere));
    let refused = app.client.note().await;
    assert!(matches!(refused, Err(NotDone::Refused(_))), "{refused:?}");
    // A note without a byte is none.
    let empty = app.client.note().await;
    assert_eq!(empty, Err(NotDone::NoAnswer(Lost::Odd)));
    app.client.stop().await;
}

/// A device leaves a key for two people and says that one of its own does not open. A server that answers for one of the two leaves it open who has
/// the key, and the wraps may be there: the device has to look again.
#[tokio::test(flavor = "multi_thread")]
async fn each_wrap_that_was_left_has_its_own_outcome() {
    let app = App::beside(1).await;
    let (bob, dora, own) = (wrap(7, 2), wrap(7, 3), wrap(6, 1).at());
    let left = NewWraps {
        keys: List::new(vec![bob.clone(), dora.clone()]).unwrap(),
        damaged: List::new(vec![own]).unwrap(),
    };
    let says = |outcomes: &[WrapAdded], damaged: &[CalledDamaged]| {
        let body = WrapsAdded {
            outcomes: List::new(outcomes.to_vec()).unwrap(),
            damaged: List::new(damaged.to_vec()).unwrap(),
        };
        Fate::says_with(KeysAddAnswer {}, &body.encode().unwrap())
    };
    let (stored, there) = (WrapAdded::Stored, WrapAdded::AlreadyThere);
    let noted = CalledDamaged::Noted;
    app.hears(Verb::KeysAdd, [says(&[stored, there], &[noted])]);
    let added = vec![(bob, stored), (dora, there)];
    let damaged = vec![(own, noted)];
    let told = shown(app.client.add_keys(&left).await);
    assert_eq!(told, Ok(WrapsLeft { added, damaged }));

    let odd = [
        says(&[stored], &[noted]),
        says(&[stored, there], &[]),
        says(&[stored, there], &[noted, noted]),
        Fate::says_with(KeysAddAnswer {}, b"no list"),
    ];
    for odd in odd {
        app.hears(Verb::KeysAdd, [odd]);
        let told = shown(app.client.add_keys(&left).await);
        assert_eq!(told, Err(NotDone::Unknown(Lost::Odd)));
    }

    // A wrap that stands there twice does not go out.
    let before = app.asked(Verb::KeysAdd).len();
    let twice = NewWraps {
        keys: List::new(vec![wrap(7, 2), wrap(7, 2)]).unwrap(),
        damaged: List::new(Vec::new()).unwrap(),
    };
    let told = shown(app.client.add_keys(&twice).await);
    assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
    assert_eq!(app.asked(Verb::KeysAdd).len(), before);
    app.client.stop().await;
}

fn number(number: u64) -> HeadNumber {
    HeadNumber::new(number).unwrap()
}

fn past(of: u64) -> PastHead {
    PastHead {
        number: number(of),
        time: time(),
        writer: Writer::Operator,
        restores: RestoreEpoch::ZERO,
        locked: Setting::Unset,
        restored: Setting::Unset,
        value: HeadBytes::new(vec![0xd0]).unwrap(),
    }
}

/// Somebody looks through the versions of a space. The heads 1 to 3 were deleted, and the answer says so. A page with a head that he did not ask for,
/// or one that ends nowhere, is no page.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_of_older_heads_belongs_to_the_question() {
    let app = App::beside(1).await;
    let kept = KeptHeads::From {
        oldest: number(4),
        newest: number(9),
    };
    let says = |heads: &[u64], rest| {
        let heads = List::new(heads.iter().copied().map(past).collect()).unwrap();
        let body = Heads { heads }.write().unwrap();
        Fate::says_with(HeadListAnswer { kept, rest }, &body)
    };
    let page = |heads: &[u64], next: Option<u64>| {
        Ok(OlderHeads {
            kept,
            heads: heads.iter().copied().map(past).collect(),
            next: next.map(number),
        })
    };
    let odd = || Err(NotDone::NoAnswer(Lost::Odd));
    let cases = [
        (1, says(&[4, 6], Rest::More), page(&[4, 6], Some(7))),
        (7, says(&[7, 9], Rest::End), page(&[7, 9], None)),
        (7, says(&[6, 9], Rest::End), odd()),
        (7, says(&[], Rest::More), odd()),
        (1, says(&[3], Rest::End), odd()),
    ];
    for (from, says, told) in cases {
        app.hears(Verb::HeadList, [says]);
        let page = shown(app.client.older_heads(SPACE, number(from)).await);
        assert_eq!(page, told);
    }

    let never = HeadListAnswer {
        kept: KeptHeads::Never,
        rest: Rest::End,
    };
    app.hears(Verb::HeadList, [Fate::says(never)]);
    let told = shown(app.client.older_heads(SPACE, number(1)).await).unwrap();
    assert_eq!(
        (told.kept, told.heads, told.next),
        (KeptHeads::Never, Vec::new(), None)
    );
    app.client.stop().await;
}

/// The record of a restore that sets one space back to its entry 4.
fn restore_of(space: SpaceId) -> SignedRestore {
    let hash = |byte| TreeHash::from_bytes([byte; 48]);
    let row = RestoredRow {
        row: Survived::SpaceLog {
            space,
            number: number(4),
            hash: Hash48::from_bytes([4; 48]),
        },
        place: TreePlace::new(0).unwrap(),
        path: List::new(Vec::new()).unwrap(),
        before: RestoreEpoch::ZERO,
    };
    SignedRestore {
        number: RestoreEpoch::new(1),
        time: time(),
        of: RestoreOf::Space { space },
        rows: TreeRows::new(1).unwrap(),
        root: hash(5),
        signed: List::new(vec![RestoreSigned {
            key: Hash48::from_bytes([6; 48]),
            signatures: Signatures::new(vec![7]).unwrap(),
        }])
        .unwrap(),
        shown: List::new(vec![row]).unwrap(),
    }
}

/// The operator wants the plans back as they were on Thursday, and takes the record of another space, or that of a whole storage. It goes to nobody.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_of_another_space_sets_nothing_back() {
    let app = App::beside(1).await;
    let set_back = Restoring::SetBack {
        now: number(9),
        hash: HeadHash::from_bytes([9; 48]),
        from: number(4),
        without_the_gone: Switch::Off,
    };
    let ask = |what| RestoreAsOf { space: SPACE, what };
    let whole = SignedRestore {
        of: RestoreOf::Storage,
        ..restore_of(SPACE)
    };
    for record in [restore_of(OTHER_SPACE), whole] {
        let told = shown(app.client.restore_as_of(ask(set_back), &record).await);
        assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
    }
    assert!(app.asked(Verb::RestoreAsOf).is_empty());

    let outcome = Restored::SetBack {
        again: Again::Now,
        number: number(10),
        hash: HeadHash::from_bytes([10; 48]),
        time: time(),
    };
    app.hears(
        Verb::RestoreAsOf,
        [Fate::says(RestoreAsOfAnswer { outcome })],
    );
    let record = restore_of(SPACE);
    let told = shown(app.client.restore_as_of(ask(set_back), &record).await);
    assert_eq!(told, Ok(outcome));
    assert_eq!(app.storage.person().was_asked(), 0, "nobody signs in");
    app.client.stop().await;
}

/// Whoever looks at the prices, brings a paper of the payment service, or lets a new device ask to be let in, does it as a stranger. The key of the
/// person is not used, also when he is signed in: a server does not learn who compares prices.
#[tokio::test(flavor = "multi_thread")]
async fn some_questions_are_asked_as_a_stranger() {
    let app = App::beside(1).await;
    let sign_up = SignUp::Paid;
    let number = PricesNumber::new(7).unwrap();
    let signed = SignedPrices::of(Vec::new(), &[]);
    let list = PriceTable::Signed { number };
    let fates = [
        Fate::says_with(
            PriceListAnswer { sign_up, list },
            &signed.to_bytes().unwrap(),
        ),
        Fate::says(PriceListAnswer {
            sign_up,
            list: PriceTable::None,
        }),
        Fate::says_with(PriceListAnswer { sign_up, list }, b"free for you"),
    ];
    app.hears(Verb::PriceList, fates);
    let prices = |lists| Ok(Prices { sign_up, lists });
    let told = shown(app.client.price_list().await);
    assert_eq!(told, prices(Some((number, signed))));
    assert_eq!(shown(app.client.price_list().await), prices(None));
    let told = shown(app.client.price_list().await);
    assert_eq!(told, Err(NotDone::NoAnswer(Lost::Odd)));

    let outcome = EntitlementTaken::Already;
    let says = Fate::says(EntitlementPutAnswer { outcome });
    app.hears(Verb::EntitlementPut, [says]);
    let told = shown(app.client.entitlement_put(vec![1, 2, 3]).await);
    assert_eq!(told, Ok(outcome));

    let ask = DeviceEnrollBegin {
        account: ACCOUNT,
        member: MemberId::from_bytes([3; 16]),
        device: DEVICE,
    };
    let evidence = Evidence {
        kind: EvidenceKind::Phrase,
        bytes: EvidenceBytes::new(vec![1]).unwrap(),
    };
    let enrollment = Enrollment {
        keys: DeviceKeys::new(vec![1]).unwrap(),
        chip: Setting::Unset,
        label: Setting::Unset,
        way: EnrollWay::OwnDevice,
        evidence: List::new(vec![evidence]).unwrap(),
    };
    let state = Enrolled::Waits;
    let says = Fate::says(DeviceEnrollBeginAnswer { state });
    app.hears(Verb::DeviceEnrollBegin, [says]);
    let told = shown(app.client.enroll_begin(ask, &enrollment).await);
    assert_eq!(told, Ok(state));
    assert_eq!(app.storage.person().was_asked(), 0);
    app.client.stop().await;
}

/// A token belongs to "through the push service" only. Beside "not at all" it would tell a server the address of a phone that asked to be left alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_token_goes_out_beside_push_only() {
    let app = App::beside(1).await;
    let reach = |reach| PushRegister { reach };
    let told = app.client.reached_by(reach(Reach::NoPush), b"token").await;
    assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
    assert!(app.asked(Verb::PushRegister).is_empty());
    app.hears(
        Verb::PushRegister,
        [
            Fate::says(PushRegisterAnswer {}),
            Fate::says(PushRegisterAnswer {}),
        ],
    );
    let told = app.client.reached_by(reach(Reach::Push), b"token").await;
    assert_eq!(told, Ok(()));
    let told = app.client.reached_by(reach(Reach::NoPush), b"").await;
    assert_eq!(told, Ok(()));
    app.client.stop().await;
}

/// Two links are ended, and the answer has one outcome. One of the two is still open, and nobody knows which.
#[tokio::test(flavor = "multi_thread")]
async fn each_link_that_was_ended_has_its_own_outcome() {
    let app = App::beside(1).await;
    let ask = || {
        let links = ["aaaaaaaaaaaa", "aaaaaaaaaaba"];
        let links = links.iter().map(|link| link.parse().unwrap()).collect();
        LinkRevoke {
            links: List::new(links).unwrap(),
        }
    };
    let says = |all: &[LinkEnded]| {
        let outcomes = List::new(all.to_vec()).unwrap();
        Fate::says(LinkRevokeAnswer { outcomes })
    };
    let all = [LinkEnded::Now, LinkEnded::NotAllowed];
    app.hears(Verb::LinkRevoke, [says(&all), says(&all[..1])]);
    let told = shown(app.client.link_revoke(ask()).await);
    assert_eq!(told, Ok(all.to_vec()));
    let told = shown(app.client.link_revoke(ask()).await);
    assert_eq!(told, Err(NotDone::Unknown(Lost::Odd)));
    app.client.stop().await;
}

/// Whoever opens an account has no credential yet, and neither has somebody with an invitation. Their first entry goes over a connection on which
/// nobody signs in. An entry of a member goes out under his name.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_entry_comes_from_a_stranger_and_the_others_from_a_member() {
    let app = App::beside(1).await;
    let entry = TeamEntry {
        entry: TeamEntryBytes::new(vec![1, 2]).unwrap(),
        signatures: Signatures::new(vec![3]).unwrap(),
        cosigners: List::new(Vec::new()).unwrap(),
        passkeys: List::new(Vec::new()).unwrap(),
        names: Setting::Unset,
    };
    let change = TeamChange {
        entries: List::new(vec![entry]).unwrap(),
        keys: List::new(Vec::new()).unwrap(),
        note: Setting::Unset,
    };
    let added = EntryAdded {
        seq: ChainSeq::MIN,
        hash: Hash48::from_bytes([1; 48]),
        time: time(),
        again: Again::Now,
    };
    let account = ACCOUNT;
    let first = Adding::First {
        account,
        voucher: Setting::Unset,
    };
    let invited = Adding::Invited {
        account,
        member: MemberId::from_bytes([3; 16]),
    };
    for (adding, signatures) in [(first, 0), (invited, 0), (Adding::Member, 1)] {
        app.hears(Verb::TeamLogAppend, [Fate::says(added.clone())]);
        let ask = TeamLogAppend { adding };
        let told = shown(app.client.add_to_team(ask, &change).await);
        assert_eq!(told, Ok(added.clone()));
        let was_asked = app.storage.person().was_asked();
        assert_eq!(was_asked, signatures, "{adding:?}");
    }
    app.client.stop().await;
}

/// A device makes a new key for a space and writes down where each log ends. A server shows it the signed table of another space: the signature is
/// good, and it says nothing about this one. The next server is asked.
#[tokio::test(flavor = "multi_thread")]
async fn the_ends_of_another_space_are_not_those_of_this_one() {
    let app = App::beside(2).await;
    let table = |space| -> Signed<SignedEnds> {
        let end = LogRecordEnd {
            log: LogName::from_bytes([7; 16]),
            end: record(4),
        };
        app.storage.state().group.sign(SignedEnds {
            account: ACCOUNT,
            space,
            at: NOW,
            ends: vec![end],
        })
    };
    let says = |ends: &Signed<SignedEnds>| {
        let page = LogPage::Ends;
        Fate::says_with(LogGetAnswer { page }, &ends.write().unwrap())
    };
    let (ours, other) = (table(SPACE), table(OTHER_SPACE));
    app.hears(Verb::LogGet, [says(&other), says(&ours)]);
    let told = app.client.log_ends(ACCOUNT, SPACE).await;
    assert_eq!(told, Ok(SpaceEnds::Signed(ours)));
    let asked = app.asked(Verb::LogGet);
    assert_ne!(asked[0], asked[1]);

    app.hears(Verb::LogGet, (0..9).map(|_| says(&other)));
    let told = app.client.log_ends(ACCOUNT, SPACE).await;
    let is_refused = matches!(told, Err(NotDone::NoWord(NoWord::Refused(_))));
    assert!(is_refused, "{told:?}");
    app.client.stop().await;
}

/// The group that signs gets a new key every 30 days. In March a device reads messages from before the key of January, and it cannot check the signature
/// under the table of that time any more. The entry of the key names the table. So the right one counts, and a server that shows another one is left.
#[tokio::test(flavor = "multi_thread")]
async fn the_ends_of_a_key_from_january_are_read_in_march() {
    let app = App::beside(2).await;
    let in_january = Group::default();
    let table = |last| -> Signed<SignedEnds> {
        let end = LogRecordEnd {
            log: LogName::from_bytes([7; 16]),
            end: record(last),
        };
        in_january.sign(SignedEnds {
            account: ACCOUNT,
            space: SPACE,
            at: earlier(Span::days(60)),
            ends: vec![end],
        })
    };
    let says = |ends: &Signed<SignedEnds>| {
        let page = LogPage::Ends;
        Fate::says_with(LogGetAnswer { page }, &ends.write().unwrap())
    };
    let (ours, shorter) = (table(4), table(3));
    let named = TableName::of(&ours.write().unwrap());
    let key = Epoch::new(2).unwrap();
    app.hears(Verb::LogGet, [says(&shorter), says(&ours)]);
    let told = app.client.log_ends_of_key(SPACE, key, &named).await;
    assert_eq!(told, Ok(Some(ours)));
    let asked = app.asked(Verb::LogGet);
    assert_ne!(asked[0], asked[1]);

    let page = LogPage::NoEnds;
    let hidden = Fate::says(LogGetAnswer { page });
    let shorter = (0..9).map(|_| says(&shorter));
    app.hears(Verb::LogGet, [hidden].into_iter().chain(shorter));
    let told = app.client.log_ends_of_key(SPACE, key, &named).await;
    assert_eq!(told, Ok(None));
    app.client.stop().await;
}

/// Nobody but the author of a key has signed how far he had read the logs of the guests' accounts: the entry of the key names the hash. A server
/// that shows an older table is left for the next one.
#[tokio::test(flavor = "multi_thread")]
async fn the_places_of_the_guests_have_to_be_those_that_the_key_names() {
    let app = App::beside(2).await;
    let table = |last| {
        let place = Place {
            seq: ChainSeq::new(last),
            hash: Hash48::from_bytes([3; 48]),
            restores: RestoreEpoch::ZERO,
        };
        let account = ACCOUNT;
        let places = List::new(vec![GuestPlace { account, place }]).unwrap();
        GuestPlaces { places }
    };
    let says = |table: &GuestPlaces| {
        let page = LogPage::Guests;
        Fate::says_with(LogGetAnswer { page }, &table.write().unwrap())
    };
    let (right, older) = (table(40), table(38));
    let named = TableName::of(&right.write().unwrap());
    let key = Epoch::new(2).unwrap();
    app.hears(Verb::LogGet, [says(&older), says(&right)]);
    let told = app.client.log_guests_of_key(SPACE, key, &named).await;
    assert_eq!(told, Ok(Some(right)));
    let asked = app.asked(Verb::LogGet);
    assert_ne!(asked[0], asked[1]);

    let page = LogPage::NoGuests;
    let hidden = Fate::says(LogGetAnswer { page });
    let older = (0..9).map(|_| says(&older));
    app.hears(Verb::LogGet, [hidden].into_iter().chain(older));
    let told = app.client.log_guests_of_key(SPACE, key, &named).await;
    assert_eq!(told, Ok(None));
    app.client.stop().await;
}

/// The log of orders has its own calls. An order that somebody hands in as a message stays on this device.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_is_no_message() {
    let storage = Storage::start(1);
    let anna = Device::new(&storage, &Shared::default(), ANNA).await;
    let order = anna.orders(locks(objects(&[1])));
    let told = shown(anna.client.append(&order).await);
    assert!(matches!(told, Err(NotDone::Refused(_))), "{told:?}");
    assert_eq!(storage.state().count(Verb::LogAppend), 0);
    anna.client.stop().await;
}

/// The server that takes mail in puts each mail into a file request and deletes it on its own disk as soon as the storage has it. "It is there" without
/// a receipt of enough servers is not enough for that, and neither is something that cannot be read. Then it keeps the mail and asks again later.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_in_a_request_is_stored_only_with_receipts() {
    let app = App::beside(1).await;
    let sealed = Bytes::from_static(b"a sealed mail");
    let ask = || RequestUpload {
        request: RequestId::from_bytes([1; 16]),
        drop: DropId::from_bytes([2; 16]),
        length: ObjectLength::new(sealed.len() as u64).unwrap(),
        hash: pack_name(&sealed),
        sender: Setting::Unset,
        first: Setting::Unset,
    };
    let may_lose = MayLose::OneServer;
    let pieces = Pieces::Home { may_lose };
    let receipts = List::new(Vec::new()).unwrap();
    let nobody = DropReceipts { receipts }.write().unwrap();
    let cases: [(Dropped, &[u8], Handed); 6] = [
        (Dropped::Now { pieces }, &nobody[..], Handed::TooFew),
        // In a storage with one server this is a file that lies there. The server names nobody, because the sender has only the address.
        (
            Dropped::Already {
                pieces: Pieces::Home {
                    may_lose: MayLose::NoServer,
                },
            },
            &nobody[..],
            Handed::TooFew,
        ),
        // A device has filed it, and no server has anything to sign for.
        (Dropped::TakenOut, b"", Handed::TakenOut),
        (Dropped::Already { pieces }, b"receipts", Handed::TooFew),
        (Dropped::IdTaken, b"", Handed::IdTaken),
        (Dropped::OtherSender, b"", Handed::OtherSender),
    ];
    for (outcome, body, handed) in cases {
        let says = Fate::says_with(RequestUploadAnswer { outcome }, body);
        app.hears(Verb::RequestUpload, [says]);
        let sealed = sealed.clone();
        let told = app.client.upload_to_request(SPACE, ask(), sealed).await;
        assert_eq!(told, Ok(handed));
    }
    app.client.stop().await;
}
