//! The bytes of the orders and the answers.

use std::fmt::Debug;

use azlin_cluster_map::fixture;
use azlin_cluster_map::map::Rule;
use azlin_contract::{DriveAccess, ReadOnlyWhy};
use azlin_creds::{certify, OwnDevice, SeedSigner};
use azlin_erasure::Went;
use azlin_keys::{Epoch, UnixTime};
use azlin_regbase::{
    AsksFrom, ClientVersion, CredentialNonce, DayStart, HardwareChip, HardwareSignature, KeyEpoch,
    MemberId, MetaGroupId, Place, PolicyEpoch, SealedBlob, SignedBytes, SmallText, SpaceId,
    VoterId, Way,
};
use azlin_seams::{ChainSeq, Hash48, KeyId, RestoreEpoch};
use azlin_wire::values::{Envelope, List, Setting, Signatures, SpaceEntryBytes};
use azlin_wire::verbs::{
    Audience, KeyOf, LinkCreate, LinkKind, SpaceChange, SpaceEntry, WrapKind, WrappedKey,
};

use super::support::TODAY;
use crate::account::{
    AccountOutcome, AccountRefusal, AccountReply, AccountSweep, AccountWrite, EntitlementPut,
    InvitationOutcome, InvitationPut, InvitationSweep, KeyRevocationCmd, KeyRevocationOutcome,
    KeyRevocationReply, OperatorRowCmd,
};
use crate::canon::{from_slice, to_vec, Canon};
use crate::check::AccountSays;
use crate::devices::{BeginSweep, RevocationSweep};
use crate::dispatch::map::{MapCmd, MapRefused, MapReply, SentMap};
use crate::dispatch::sync::SyncSwept;
use crate::dispatch::team_log::due::{Contradicts, TeamsSettled};
use crate::dispatch::tick::{TickCmd, Ticked};
use crate::dispatch::{Answer, Broken, Command, Refresh, Stopped};
use crate::entries::LogOf;
use crate::erase::{EraseCmd, EraseRefused, EraseReply};
use crate::error::Invariant;
use crate::keys::{EpochPin, KeyCmd, KeyOutcome, KeyRefusal, KeySweep};
use crate::rows::{AccountState, AppScopes, Holds, KeyFailure, KeyKind};
use crate::session::{
    AttestationFacts, Grant, GrantFacts, Reaches, RefreshCmd, RefreshOutcome, RefreshRefusal,
    RefreshSubject, SsoFacts,
};
use crate::share_rows::example;
use crate::store::PageLimit;
use crate::testkit::{filler_signer, key_proof, public_point, signing_key, Fixture, SeededEntropy};

fn at(secs: u64) -> UnixTime {
    UnixTime::from_secs(TODAY + secs)
}

fn word(text: &str) -> SmallText {
    SmallText::new(text).expect("a short word")
}

fn signed(text: &str) -> SignedBytes {
    SignedBytes::from_slice(text.as_bytes()).expect("a short paper")
}

fn refresh(fx: &Fixture, subject: RefreshSubject) -> Command {
    Command::Refresh(Refresh {
        cmd: RefreshCmd {
            account: fx.account,
            subject,
            nonce: CredentialNonce::from_bytes([2; 16]),
            client: ClientVersion::new(1, 2, 3),
            restores: RestoreEpoch::new(4),
            sso: Some(SsoFacts {
                provider: word("example"),
                auth_time: at(5),
            }),
            attestation: Some(AttestationFacts {
                policy: word("signed_build"),
            }),
        },
        signs_with: filler_signer(6).id(),
    })
}

/// Orders of every kind that is not empty so far, and each way to ask for a credential.
fn orders() -> Vec<Command> {
    let fx = Fixture::personal();
    let key = signing_key(1);
    let proof = |from| key_proof(&from, &fx.account, 9, &key);
    let of_the_phone = |last, attempt| {
        proof(AsksFrom::Device {
            device: fx.device,
            last,
            attempt,
        })
    };
    let last = Some(CredentialNonce::from_bytes([4; 16]));
    let its_chip = HardwareSignature::from_bytes([7; HardwareSignature::LEN]);
    let app = MemberId::from_bytes([8; 16]);
    let mut orders: Vec<Command> = [
        RefreshSubject::Device {
            device: fx.device,
            proof: of_the_phone(None, 1),
            last: None,
            attempt: 1,
        },
        RefreshSubject::Device {
            device: fx.device,
            proof: of_the_phone(last, 3).with_hardware(its_chip),
            last,
            attempt: 3,
        },
        RefreshSubject::App {
            member: app,
            proof: proof(AsksFrom::App(app)),
        },
        RefreshSubject::Recovering {
            member: fx.owner,
            way: Way::Code,
            proof: proof(AsksFrom::Recovery(fx.owner)),
        },
    ]
    .into_iter()
    .map(|subject| refresh(&fx, subject))
    .collect();
    orders.extend(key_orders().into_iter().map(Command::GroupKey));
    orders.extend([
        Command::Entitlement(EntitlementPut {
            account: fx.account,
            signed: signed("paid until June"),
        }),
        Command::Invitation(InvitationPut {
            secret_hash: Hash48::from_bytes([7; 48]),
            signed: signed("for the first who shows it"),
        }),
        Command::Operator(OperatorRowCmd {
            signed: signed("lock this account"),
        }),
        Command::KeyRevocation(KeyRevocationCmd {
            signed: signed("this key is over"),
        }),
        Command::Tick(TickCmd {
            limit: PageLimit::MAX,
        }),
        Command::Erase(EraseCmd::Begin {
            account: fx.account,
            order: Place {
                seq: ChainSeq::new(41),
                hash: Hash48::from_bytes([0x41; 48]),
                restores: RestoreEpoch::ZERO,
            },
        }),
        Command::Erase(EraseCmd::GoOn {
            account: fx.account,
        }),
        Command::Map(MapCmd::First {
            issuer: fixture::issuer(),
            map: map(),
        }),
        Command::Map(MapCmd::Next(map())),
        Command::Map(MapCmd::Keys(map().keys)),
    ]);
    orders
}

/// A signed map of one server.
fn map() -> SentMap {
    let key = fixture::map_key(1);
    let map = fixture::grid(1, 1, 1, Rule::ONE_SERVER, fixture::even);
    SentMap {
        row: key.sign(&map).expect("a signature"),
        keys: vec![
            fixture::vouched(&key, 5),
            fixture::vouched(&fixture::map_key(2), 9),
        ],
    }
}

fn key_orders() -> Vec<KeyCmd> {
    let epoch = KeyEpoch::new(5);
    let identity = SeedSigner::new(signing_key(2));
    let next = signing_key(3);
    let cert = certify(
        &identity,
        MetaGroupId::FIRST,
        epoch,
        next.public().clone(),
        at(0),
        at(86_400),
        &mut SeededEntropy::new(11),
    )
    .expect("a certificate for a day");
    let blob = SealedBlob::from_slice(&[12; 40]).expect("a short blob");
    let sealed = vec![
        (VoterId::new(1), blob.clone()),
        (VoterId::new(2), blob.clone()),
    ];
    let proof = cert.identity_sig.clone();
    let seen = EpochPin {
        given_out: epoch,
        signs_from: KeyEpoch::new(4),
    };
    vec![
        KeyCmd::InstallIdentity {
            epoch,
            public: next.public().clone(),
            proof: proof.clone(),
            sealed: sealed.clone(),
            seen,
        },
        KeyCmd::StageCredential { cert, sealed, seen },
        KeyCmd::ProbeOk { epoch, proof },
        KeyCmd::ProbeFailed {
            epoch,
            why: KeyFailure::VARIANTS[0],
        },
        KeyCmd::Activate { epoch },
        KeyCmd::Reseal {
            kind: KeyKind::Credential,
            epoch,
            voter: VoterId::new(3),
            blob,
        },
        KeyCmd::Retire { epoch },
    ]
}

fn granted(fx: &Fixture, reaches: Reaches, own: Vec<OwnDevice>) -> RefreshOutcome {
    RefreshOutcome::Granted(Grant {
        facts: GrantFacts {
            account: fx.account,
            member: fx.owner,
            device: Some(fx.device),
            policy_epoch: PolicyEpoch::new(4),
            issued_at: at(10),
            expires_at: at(3_610),
            nonce: CredentialNonce::from_bytes([5; 16]),
            reaches,
            sso: Some(SsoFacts {
                provider: word("example"),
                auth_time: at(5),
            }),
            holder: filler_signer(6).id(),
            hardware: Some(public_point(HardwareChip::ALL[0])),
            place: Place {
                seq: ChainSeq::new(58),
                hash: Hash48::from_bytes([9; 48]),
                restores: RestoreEpoch::new(1),
            },
        },
        own,
        access: DriveAccess::ReadOnly(ReadOnlyWhy::Unpaid),
    })
}

fn answers() -> Vec<Answer> {
    let fx = Fixture::personal();
    let refused = [
        RefreshRefusal::Unauthorized,
        RefreshRefusal::DevicePending {
            hold_until: Some(at(60)),
        },
        RefreshRefusal::AccountBanned {
            until: DayStart::of(at(0)),
        },
        RefreshRefusal::ClientTooOld {
            min: ClientVersion::new(2, 0, 0),
        },
    ];
    let broken = Broken::from(Invariant::new("entry_not_next"));
    let stopped = [
        Stopped::NoSuchAccount,
        Stopped::Account(AccountSays::ReadOnly(ReadOnlyWhy::Closing)),
        Stopped::Account(AccountSays::Banned),
        Stopped::Account(AccountSays::Closed),
        Stopped::AnotherKeyIsActive,
        Stopped::Contradiction(broken.clone()),
        Stopped::TimeNotAgreed,
    ];
    let accounts = [
        AccountOutcome::Done(AccountReply {
            account: fx.account,
            write: AccountWrite::Updated,
            state: AccountState::ReadOnly,
            holds: Holds::empty()
                .with(ReadOnlyWhy::Unpaid)
                .expect("a reason that can be held"),
        }),
        AccountOutcome::Stale { current: 7 },
        AccountOutcome::Refused(AccountRefusal::NoSuchAccount),
    ];
    let own = |twice_on| OwnDevice {
        device: fx.device,
        last_seen: DayStart::of(at(0)),
        twice_on,
    };
    let own = vec![own(Some(DayStart::of(at(0)))), own(None)];
    let apps = AppScopes::new(b"ci\n".to_vec()).expect("a short name");
    let mut answers = vec![
        Answer::Refresh(granted(&fx, Reaches::AllOfThePerson, own)),
        Answer::Refresh(granted(&fx, Reaches::Apps(apps), Vec::new())),
        Answer::Refresh(granted(&fx, Reaches::Recovering, Vec::new())),
    ];
    answers.extend(
        refused
            .into_iter()
            .map(|why| Answer::Refresh(RefreshOutcome::Refused(why))),
    );
    answers.push(Answer::Refresh(RefreshOutcome::NotTheNewest { attempt: 3 }));
    answers.extend(stopped.into_iter().map(Answer::Stopped));
    answers.extend(
        [
            MapReply::Taken,
            MapReply::Settled,
            MapReply::Same,
            MapReply::KeysTaken,
        ]
        .into_iter()
        .chain(MapRefused::VARIANTS.map(MapReply::Refused))
        .map(Answer::Map),
    );
    answers.extend(accounts.into_iter().map(Answer::Account));
    answers.extend(
        [
            InvitationOutcome::Open,
            InvitationOutcome::Already,
            InvitationOutcome::Refused(AccountRefusal::InvitationOver),
        ]
        .map(Answer::Invitation),
    );
    answers.extend(
        [EraseReply::Begun, EraseReply::Went(Went::Gone)]
            .into_iter()
            .chain(EraseRefused::VARIANTS.map(EraseReply::Refused))
            .map(Answer::Erase),
    );
    answers.extend([
        Answer::KeyRevocation(KeyRevocationOutcome::Done(KeyRevocationReply {
            key: filler_signer(1).id(),
            write: AccountWrite::Unchanged,
        })),
        Answer::KeyRevocation(KeyRevocationOutcome::Refused(AccountRefusal::NoSuchKey)),
        Answer::GroupKey(KeyOutcome::Done),
        Answer::GroupKey(KeyOutcome::Stale),
        Answer::GroupKey(KeyOutcome::Refused(KeyRefusal::NoSuchEpoch)),
        Answer::Tick(Ticked {
            teams: Ok(TeamsSettled {
                settled: 9,
                contradictions: vec![Contradicts {
                    account: fx.account,
                    log: LogOf::Team,
                    broken: broken.clone(),
                }],
                more: true,
            }),
            begins: Ok(BeginSweep {
                expired: 2,
                more: true,
            }),
            revocations: Err(broken),
            invitations: Ok(InvitationSweep {
                gone: 11,
                more: true,
            }),
            accounts: Ok(AccountSweep {
                stepped: 7,
                purge_due: vec![fx.account],
            }),
            keys: Ok(KeySweep {
                retired: vec![(KeyKind::Credential, KeyEpoch::new(8))],
            }),
            sync: Ok(SyncSwept {
                heads: 12,
                objects: 13,
                orders: 14,
                without_effect: 18,
                records: 15,
                later: 16,
                lost: 17,
            }),
        }),
    ]);
    answers
}

/// A value longer than this is not changed at every place: that is a long signature, and its own
/// tests do it.
const SHORT: usize = 1_000;

/// Reads the value again, and then its bytes with one mistake at a time.
fn has_one_form<T: Canon + PartialEq + Debug>(value: &T) {
    let bytes = to_vec(value);
    assert_eq!(from_slice::<T>(&bytes).as_ref(), Ok(value));
    for end in 0..bytes.len() {
        let cut = from_slice::<T>(&bytes[..end]);
        assert!(cut.is_err(), "{end} bytes are read as {cut:?}");
    }
    let longer = [bytes.as_slice(), &[0]].concat();
    assert!(from_slice::<T>(&longer).is_err(), "{value:?}");
    if bytes.len() > SHORT {
        return;
    }
    for place in 0..bytes.len() {
        for bit in 0..8 {
            let mut changed = bytes.clone();
            changed[place] ^= 1 << bit;
            // It may be another value, and then this is the one form of that one.
            if let Ok(other) = from_slice::<T>(&changed) {
                assert_ne!(&other, value, "byte {place}, bit {bit}");
                assert_eq!(to_vec(&other), changed, "byte {place}, bit {bit}");
            }
        }
    }
}

#[test]
fn every_order_has_one_form() {
    orders().iter().for_each(has_one_form);
}

#[test]
fn every_answer_has_one_form() {
    answers().iter().for_each(has_one_form);
    has_one_form(&RevocationSweep {
        pruned: 3,
        more: true,
    });
}

#[test]
fn an_order_stands_in_the_log_with_these_bytes() {
    // The numbers are never given out again, also after an order is gone.
    let tick = Command::Tick(TickCmd {
        limit: PageLimit::ONE,
    });
    assert_eq!(to_vec(&tick), [14, 0, 0, 0, 0, 0, 0, 0, 1]);
    let stopped = Answer::Stopped(Stopped::AnotherKeyIsActive);
    assert_eq!(to_vec(&stopped), [0, 3]);
    assert!(from_slice::<Command>(&[0]).is_err());
    assert!(from_slice::<Command>(&[18]).is_err());
}

#[test]
fn a_tick_with_no_rows_or_too_many_is_no_order() {
    for rows in [0, PageLimit::MAX.get() as u64 + 1, u64::MAX] {
        let bytes = [[14].as_slice(), &rows.to_be_bytes()].concat();
        assert!(from_slice::<Command>(&bytes).is_err(), "{rows} rows");
    }
}

#[test]
fn an_order_says_which_account_it_is_about() {
    let fx = Fixture::personal();
    for order in orders() {
        let expected = match &order {
            Command::Refresh(_) | Command::Entitlement(_) => Some(fx.account),
            _ => None,
        };
        assert_eq!(order.account(), expected, "{:?}", order.kind());
    }
}

/// The key of a space for somebody.
fn wrapped(to: u8) -> WrappedKey {
    WrappedKey {
        kind: WrapKind::SpaceKey,
        epoch: Epoch::FIRST,
        recipient: KeyId::from_bytes([to; 32]),
        of: KeyOf::Space {
            space: SpaceId::from_bytes([5; 16]),
        },
        envelope: Envelope::new(vec![1, 2, 3]).expect("a few bytes"),
    }
}

/// The server that somebody asks has compared the fields of a body with each other. The servers of the group do
/// it again, because an order is only as good as the server that sent it.
#[test]
fn a_body_that_contradicts_itself_is_no_order() {
    let change = |keys| SpaceChange {
        entry: SpaceEntry {
            entry: SpaceEntryBytes::new(vec![1; 8]).expect("a short entry"),
            signatures: Signatures::new(vec![2; 40]).expect("a few bytes"),
            cosigners: List::new(Vec::new()).expect("nobody"),
            passkeys: List::new(Vec::new()).expect("nobody"),
        },
        keys: List::new(keys).expect("two keys"),
        ends: Setting::Unset,
        guests: Setting::Unset,
    };
    let reads = |keys| from_slice::<SpaceChange>(&to_vec(&change(keys)));
    let good = vec![wrapped(1), wrapped(2)];
    assert_eq!(reads(good.clone()), Ok(change(good)));
    // one key for one person two times: which of the two counts?
    assert!(reads(vec![wrapped(1), wrapped(1)]).is_err());
}

/// The same for a question: each kind of message is read by the reader that does the most for it.
#[test]
fn a_question_that_contradicts_itself_is_no_order() {
    use crate::canon::{Reader, Writer};
    use crate::dispatch::bytes::put_message;
    use crate::dispatch::bytes::reading::{AsBody, AsHeader, AsQuestion, Of};
    let people = |people: [u8; 2]| {
        let people = people.map(|n| MemberId::from_bytes([n; 16])).to_vec();
        LinkCreate {
            link: example::link_id(8),
            space: SpaceId::from_bytes([2; 16]),
            kind: LinkKind::Selection,
            manifest: example::object(9),
            options: example::none_set(Audience::People {
                people: List::new(people).expect("two people"),
            }),
            request: Setting::Unset,
            comments: Setting::Unset,
        }
    };
    #[allow(clippy::needless_borrow)]
    let reads = |question: LinkCreate| {
        let mut w = Writer::new();
        put_message(&question, &mut w);
        let bytes = w.into_bytes();
        (&&&Of::<LinkCreate>::new()).read_from(&mut Reader::new(&bytes))
    };
    assert_eq!(reads(people([5, 6])), Ok(people([5, 6])));
    assert!(reads(people([6, 5])).is_err(), "a list has one order");
    assert!(reads(people([5, 5])).is_err(), "and names nobody twice");
}
