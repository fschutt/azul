//! One header or more of each kind, with small values that a person can find again in the bytes. Here are the first verbs and the refusals, in the
//! files beside it the others.

pub mod chain;
mod devices;
mod durability;
pub mod heads;
mod links;
pub mod logs;
pub mod papers;
pub mod region;
mod requests;
mod shards;
pub mod team;
mod watch;

use azlin_chain::TimeQuestion;
use azlin_content::{PackId, PackName};
use azlin_contract::native::Status;
use azlin_regbase::{
    AccountId, AccountKind, ClientVersion, DeviceId, Features, LeaderTime, LogIndex, MemberId,
    SignatureSet, SmallText, SpaceId, UserGroupId,
};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId, RestoreEpoch};
use azlin_wire::{
    bad::Bad,
    head::Header,
    ids::{
        HardwareSignature, HeadHash, HeadNumber, LogName, MapEpoch, MapHash, MapMark, NodeId,
        ObjectName, PasskeyDocument, PasskeyId, PasskeySignature, PricesNumber, RepositoryName,
        RequestId, TreeHash, UploadId,
    },
    question::{Ask, Question},
    refuse::*,
    shape::Field,
    values::*,
    verbs::*,
};

/// A header, whichever type it has.
pub struct Row {
    /// Its line in `golden.txt`: the verb or the status, and what it is.
    pub name: String,
    /// The name of its type.
    pub document: &'static str,
    pub bytes: Vec<u8>,
    pub fields: &'static [Field],
    pub most: u64,
    /// Reads bytes as this type and writes again what it read.
    pub again: fn(&[u8]) -> Result<Vec<u8>, Bad>,
}

fn row<H: Header>(name: String, header: &H) -> Row {
    fn again<H: Header>(bytes: &[u8]) -> Result<Vec<u8>, Bad> {
        H::decode(bytes).map(|header| header.encode().expect("what was read can be written"))
    }
    Row {
        name,
        document: H::NAME,
        bytes: header.encode().unwrap(),
        fields: H::FIELDS,
        most: H::MOST,
        again: again::<H>,
    }
}

pub fn space() -> SpaceId {
    SpaceId::from_bytes([1; 16])
}

pub fn node() -> NodeId {
    NodeId::from_bytes([2; 48])
}

/// The hash of a pack, and the id that belongs to it.
pub fn pack() -> (PackName, PackId) {
    (PackName::from_bytes([3; 32]), PackId::from_bytes([3; 16]))
}

pub fn upload() -> UploadId {
    UploadId::from_bytes([4; 16])
}

pub fn head_hash() -> HeadHash {
    HeadHash::from_bytes([5; 48])
}

/// A name in the repository.
pub const LOG: &str = "log/a7-3f9c";

pub fn repository(name: &str) -> ObjectName {
    ObjectName::Repository {
        name: RepositoryName::parse(name).unwrap(),
    }
}

/// The map with this number.
pub fn map(number: u64) -> MapMark {
    MapMark::new(
        MapEpoch::new(number).unwrap(),
        MapHash::from_bytes([0x21; 48]),
    )
    .unwrap()
}

/// The entry with this number, in a list that one restore has brought back.
pub fn place(seq: u64) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: Hash48::from_bytes([0x17; 48]),
        restores: RestoreEpoch::new(1),
    }
}

/// A set of two signatures. Nobody made them: it has the form of a set, and no key verifies it.
pub fn signature_set() -> SignatureSet {
    SignatureSet::from_bytes(&crate::bytes::signature_set(0x22)).unwrap()
}

pub fn passkey() -> PasskeyProof {
    PasskeyProof {
        passkey: PasskeyId::new(vec![0x25]).unwrap(),
        client_data: PasskeyDocument::new(vec![0x7b, 0x7d]).unwrap(),
        authenticator_data: PasskeyDocument::new(vec![0x31]).unwrap(),
        signature: PasskeySignature::new(vec![0x32]).unwrap(),
    }
}

fn features(names: &[&str]) -> Features {
    Features::new(
        names
            .iter()
            .map(|name| SmallText::new(name).unwrap())
            .collect(),
    )
    .unwrap()
}

pub fn time(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(seconds)
}

/// The time at which most samples happen.
pub const NOW: u64 = 1_798_520_400;

pub fn account() -> AccountId {
    AccountId::from_bytes([0x11; 16])
}

pub fn member() -> MemberId {
    MemberId::from_bytes([0x12; 16])
}

pub fn device() -> DeviceId {
    DeviceId::from_bytes([0x13; 16])
}

fn group() -> UserGroupId {
    UserGroupId::from_bytes([0x14; 16])
}

fn key() -> KeyId {
    KeyId::from_bytes([0x15; 32])
}

fn request() -> RequestId {
    RequestId::from_bytes([0x16; 16])
}

pub fn log() -> LogName {
    LogName::from_bytes([8; 16])
}

pub fn signatures() -> Signatures {
    Signatures::new(vec![0xa0]).unwrap()
}

fn envelope() -> Envelope {
    Envelope::new(vec![0xe0, 0xe1]).unwrap()
}

fn public_key() -> PublicKey {
    PublicKey::new(vec![0xb0, 0xb1, 0xb2]).unwrap()
}

pub fn list<T, const LEAST: u32, const MOST: u32>(values: Vec<T>) -> List<T, LEAST, MOST> {
    List::new(values).unwrap()
}

pub fn head_now() -> HeadNow {
    HeadNow::At {
        number: HeadNumber::new(6).unwrap(),
        hash: head_hash(),
        restores: RestoreEpoch::new(1),
    }
}

/// A restore with five rows, of which a member gets those of one space.
fn restore() -> SignedRestore {
    let hash = |byte| TreeHash::from_bytes([byte; 48]);
    let row = |row, place, path| RestoredRow {
        row,
        place: TreePlace::new(place).unwrap(),
        path: list(path),
        before: RestoreEpoch::ZERO,
    };
    SignedRestore {
        number: RestoreEpoch::new(1),
        time: time(NOW),
        of: RestoreOf::Storage,
        rows: TreeRows::new(5).unwrap(),
        root: hash(0x50),
        signed: list(vec![RestoreSigned {
            key: Hash48::from_bytes([0x58; 48]),
            signatures: signatures(),
        }]),
        shown: list(vec![
            row(
                Survived::TeamLog {
                    account: account(),
                    seq: ChainSeq::new(6),
                    hash: Hash48::from_bytes([0x17; 48]),
                },
                0,
                vec![hash(0x51), hash(0x52), hash(0x53)],
            ),
            row(
                Survived::SpaceChain {
                    space: space(),
                    seq: ChainSeq::new(2),
                    hash: Hash48::from_bytes([0x17; 48]),
                },
                2,
                vec![hash(0x54), hash(0x55), hash(0x53)],
            ),
            row(
                Survived::SpaceLog {
                    space: space(),
                    number: HeadNumber::new(6).unwrap(),
                    hash: Hash48::from_bytes([0x57; 48]),
                },
                4,
                vec![hash(0x56)],
            ),
        ]),
    }
}

/// Every question with an answer of each form, and the bodies that are written like headers.
#[derive(Default)]
struct Rows {
    headers: Vec<Row>,
    questions: Vec<Question>,
}

impl Rows {
    fn ask<Q: Ask>(&mut self, question: Q)
    where
        Question: From<Q>,
    {
        self.ask_too("", question);
    }

    /// Another form of a question.
    fn ask_too<Q: Ask>(&mut self, form: &str, question: Q)
    where
        Question: From<Q>,
    {
        self.add(Q::VERB.name(), &format!("question{form}"), &question);
        self.questions.push(question.into());
    }

    fn answer<Q: Ask>(&mut self, form: &str, answer: &Q::Answer) {
        self.add(Q::VERB.name(), &format!("answer{form}"), answer);
    }

    fn add<H: Header>(&mut self, name: &str, what: &str, header: &H) {
        self.headers.push(row(format!("{name} {what}"), header));
    }
}

fn of_the_verbs() -> Rows {
    let mut rows = Rows::default();
    session(&mut rows);
    data(&mut rows);
    spaces(&mut rows);
    heads::rows(&mut rows);
    chain::rows(&mut rows);
    logs::rows(&mut rows);
    shards::rows(&mut rows);
    devices::rows(&mut rows);
    team::rows(&mut rows);
    watch::rows(&mut rows);
    links::rows(&mut rows);
    papers::rows(&mut rows);
    requests::rows(&mut rows);
    durability::rows(&mut rows);
    region::rows(&mut rows);
    rows
}

pub fn questions() -> Vec<Question> {
    of_the_verbs().questions
}

pub fn rows() -> Vec<Row> {
    let mut rows = of_the_verbs().headers;
    rows.extend(refusals().iter().map(|refusal| {
        fn of<H: Header>(status: Status, header: &H) -> Row {
            row(format!("{} refusal", status.name()), header)
        }
        let status = refusal.status();
        match refusal {
            Refusal::Conflict(header) => of(status, header),
            Refusal::MapStale(header) => of(status, header),
            Refusal::Overloaded(header) => of(status, header),
            Refusal::Lagging(header) => of(status, header),
            Refusal::RetryAfter(header) => of(status, header),
            Refusal::NotReady(header) => of(status, header),
            Refusal::NotFound(header) => of(status, header),
            Refusal::Forbidden(header) => of(status, header),
            Refusal::UnsupportedVerb(header) => of(status, header),
            Refusal::BadRequest(header) => of(status, header),
            Refusal::NotSealed(header) => of(status, header),
            Refusal::Revoked(header) => of(status, header),
            Refusal::QuotaExceeded(header) => of(status, header),
            Refusal::Locked(header) => of(status, header),
            Refusal::ClientTooOld(header) => of(status, header),
        }
    }));
    rows.extend(beside_the_refusals());
    rows
}

fn session(rows: &mut Rows) {
    rows.ask(Hello {
        client: ClientVersion::new(0, 9, 300),
        platform: Platform::Linux,
        features: features(&["lock", "delta"]),
        map: HasMap::Map { map: map(24) },
        caller: Caller::Known,
    });
    rows.answer::<Hello>(
        "",
        &HelloAnswer {
            features: features(&["delta"]),
            limits: NodeLimits::of_the_contract(),
            map: map(25),
            load: Load::Free,
            smallest: ClientVersion::new(0, 9, 0),
            stand: Setting::Is(place(9)),
        },
    );
    let credential = || CredentialBytes::new(vec![0xc0, 0xc1]).unwrap();
    let hardware = Hardware::P256 {
        signature: HardwareSignature::from_bytes([7; 64]),
    };
    rows.add(
        "hello",
        "body of a link",
        &HelloBody {
            credential: credential(),
            proof: Proof::None,
        },
    );
    rows.add(
        "hello",
        "body of a device",
        &HelloBody {
            credential: credential(),
            proof: Proof::Key {
                public: public_key(),
                signatures: signatures(),
            },
        },
    );
    rows.add(
        "hello",
        "body of a device with a key in its chip",
        &HelloBody {
            credential: credential(),
            proof: Proof::KeyAndHardware {
                public: public_key(),
                signatures: signatures(),
                hardware,
            },
        },
    );

    rows.ask(Ping {
        nonce: TimeQuestion::from_bytes([0x23; 32]),
    });
    rows.answer::<Ping>(
        "",
        &PingAnswer {
            load: Load::Busy,
            says: NodeSays::Alive,
            // Whoever is not known gets no time, because each answer costs a signature.
            time: Told::NotThere,
        },
    );
    rows.answer::<Ping>(
        " to the operator",
        &PingAnswer {
            load: Load::Busy,
            says: NodeSays::Operator {
                node: node(),
                map: HasMap::Never,
                release: SmallText::new("0.3.1").unwrap(),
                uptime: Uptime::new(90_000).unwrap(),
                health: Health::Weak,
                last: Told::Known(LastApplied {
                    index: LogIndex::new(70_000),
                    time: time(1_798_520_399),
                }),
            },
            time: Told::Known(papers::signed_time()),
        },
    );

    rows.ask(MapGet { has: HasMap::Never });
    rows.answer::<MapGet>(
        "",
        &MapGetAnswer {
            map: map(25),
            body: MapBody::Seeds,
        },
    );

    rows.ask(PriceList {});
    rows.answer::<PriceList>(
        "",
        &PriceListAnswer {
            sign_up: SignUp::Paid,
            list: PriceTable::Signed {
                number: PricesNumber::new(12).unwrap(),
            },
        },
    );

    rows.ask(SessionRefresh {});
    rows.answer::<SessionRefresh>("", &SessionRefreshAnswer {});
}

fn data(rows: &mut Rows) {
    let (hash, id) = pack();
    rows.ask(PackPut {
        space: space(),
        pack: id,
        length: ObjectLength::new(4_194_304).unwrap(),
        hash,
        map: map(25),
        class: ObjectClass::Pack,
    });
    rows.answer::<PackPut>(
        "",
        &PackPutAnswer {
            upload: upload(),
            kept: Kept::Enough,
        },
    );

    rows.ask(PackCommit {
        space: space(),
        upload: upload(),
        name: ObjectName::Pack { id },
    });
    rows.answer::<PackCommit>(
        "",
        &PackCommitAnswer {
            again: Again::Now,
            time: time(NOW),
            pieces: Pieces::Home {
                may_lose: MayLose::TwoServers,
            },
        },
    );
    rows.add(
        "pack_commit",
        "body of the answer",
        &PackReceipts {
            receipts: list(vec![papers::receipt()]),
        },
    );

    rows.ask(ObjectGet {
        space: space(),
        object: repository(LOG).into(),
        from: ReadBytes::new(0).unwrap(),
        much: HowMuch::Bytes {
            count: ReadLength::new(65_536).unwrap(),
        },
    });
    rows.answer::<ObjectGet>(
        "",
        &ObjectGetAnswer {
            whole: ReadLength::new(65_537).unwrap(),
            hash,
            length: ReadBytes::new(65_536).unwrap(),
        },
    );
    rows.add("object_get", "body of the answer for a restore", &restore());

    rows.ask(ObjectDelete { space: space() });
    rows.add("object_delete", "body", &logs::order());
    rows.answer::<ObjectDelete>("", &ObjectDeleteAnswer { again: Again::Now });
    rows.add(
        "object_delete",
        "body of the answer",
        &Deletions {
            outcomes: list(vec![
                Deleted::Gone,
                Deleted::NotThere,
                Deleted::Locked {
                    held: Held::Until {
                        time: time(1_800_000_000),
                    },
                },
                Deleted::Locked {
                    held: Held::LegalHold,
                },
                Deleted::NotKnown {
                    why: WhyNotKnown::Failed,
                },
                Deleted::Changed { hash },
                Deleted::StillNeeded { by: NeededBy::Link },
                Deleted::TooFresh { until: time(NOW) },
            ]),
        },
    );

    rows.ask(ObjectRestore { space: space() });
    rows.add("object_restore", "body", &logs::order());
    rows.answer::<ObjectRestore>(
        "",
        &ObjectRestoreAnswer {
            again: Again::Already,
        },
    );
    rows.add(
        "object_restore",
        "body of the answer",
        &Returns {
            outcomes: list(vec![
                Returned::There,
                Returned::Erased,
                Returned::NotThere,
                Returned::NotKnown {
                    why: WhyNotKnown::NoAnswer,
                },
            ]),
        },
    );

    rows.ask(PackCancel { upload: upload() });
    rows.answer::<PackCancel>(
        "",
        &PackCancelAnswer {
            outcome: Cancelled::Committed,
        },
    );

    rows.ask(ObjectList {
        space: space(),
        class: ObjectClass::Pack,
        which: WhichObjects::Hidden,
        after: After::Name {
            name: ObjectName::Pack { id },
        },
        most: Count::new(1000).unwrap(),
    });
    rows.answer::<ObjectList>("", &ObjectListAnswer { rest: Rest::More });
    rows.add(
        "object_list",
        "body of the answer",
        &Objects {
            objects: list(vec![
                Listed {
                    name: ObjectName::Pack { id },
                    length: ObjectLength::new(300).unwrap(),
                    hash,
                    time: time(NOW),
                    hidden_until: Setting::Is(time(NOW + 60)),
                    needed: Needed::Needed {
                        by: NeededBy::Record,
                    },
                },
                Listed {
                    name: ObjectName::Pack {
                        id: PackId::from_bytes([0x29; 16]),
                    },
                    length: ObjectLength::new(5).unwrap(),
                    hash: PackName::from_bytes([0x29; 32]),
                    time: time(NOW - 60),
                    hidden_until: Setting::Unset,
                    needed: Needed::Unnamed {
                        since: time(NOW - 60),
                    },
                },
            ]),
        },
    );
}

fn spaces(rows: &mut Rows) {
    rows.ask(HeadGet {
        space: space(),
        newest: Newest::Head {
            number: HeadNumber::new(5).unwrap(),
        },
    });
    rows.answer::<HeadGet>(
        "",
        &HeadGetAnswer {
            head: head_now(),
            seen: Seen::MaybeOld,
            signed: Setting::Unset,
        },
    );
    rows.answer::<HeadGet>(
        " without a head",
        &HeadGetAnswer {
            head: HeadNow::Never {
                restores: RestoreEpoch::new(1),
            },
            seen: Seen::Leader,
            signed: Setting::Is(papers::empty_space()),
        },
    );

    rows.ask(HeadSet {
        space: space(),
        expected: Expected::Head {
            number: HeadNumber::new(6).unwrap(),
            hash: head_hash(),
        },
        key_epoch: Epoch::new(3).unwrap(),
    });
    rows.add(
        "head_set",
        "body",
        &NewHead {
            entry: HeadBytes::new(vec![0xd0, 0xd1]).unwrap(),
            needs: list(vec![Named {
                name: ObjectName::Pack { id: pack().1 },
                hash: pack().0,
            }]),
            freed: list(vec![Named {
                name: repository(LOG),
                hash: pack().0,
            }]),
        },
    );
    rows.answer::<HeadSet>(
        "",
        &HeadSetAnswer {
            again: Again::Now,
            number: HeadNumber::new(7).unwrap(),
            hash: head_hash(),
            time: time(NOW),
            pieces: Pieces::NotHome {
                may_lose: MayLose::NoServer,
            },
        },
    );
}

/// One refusal of each status.
pub fn refusals() -> Vec<Refusal> {
    let wait = Wait::new(1500).unwrap();
    vec![
        Conflict {
            with: Lost::Head { head: head_now() },
        }
        .into(),
        MapStale { map: map(26) }.into(),
        Overloaded {
            others: List::new(vec![node()]).unwrap(),
        }
        .into(),
        Lagging {
            leader: Leader::Node { node: node() },
        }
        .into(),
        RetryAfter {
            wait,
            why: WhyWait::Uploads,
        }
        .into(),
        NotReady { wait }.into(),
        NotFound {
            what: Missing::Space,
        }
        .into(),
        Forbidden {
            why: WhyForbidden::NotProven,
        }
        .into(),
        UnsupportedVerb {}.into(),
        BadRequest {
            why: WhyBad::UnknownKey,
        }
        .into(),
        NotSealed {
            why: WhyNotSealed::NotRandom,
        }
        .into(),
        Revoked {
            what: WhatRevoked::Device,
            proof: ProofSent::Follows,
        }
        .into(),
        QuotaExceeded {
            line: QuotaLine::Storage,
            used: Amount::of(10_000_000_001),
            limit: Amount::of(10_000_000_000),
        }
        .into(),
        Locked {
            held: Held::LegalHold,
        }
        .into(),
        ClientTooOld {
            smallest: ClientVersion::new(1, 0, 0),
        }
        .into(),
    ]
}

/// Other forms of a refusal, and the bodies of refusals.
fn beside_the_refusals() -> Vec<Row> {
    let right = Conflict {
        with: Lost::Right {
            places: RightPlaces {
                team: place(9),
                space: Setting::Is(place(4)),
            },
        },
    };
    let ended = Forbidden {
        why: WhyForbidden::Ended {
            how: HowEnded::ByEntry { place: place(9) },
        },
    };
    let left_out = Conflict {
        with: Lost::NoWrap {
            of: KeyOf::Member { member: member() },
            place: WrapPlace {
                epoch: Epoch::new(3).unwrap(),
                kind: WrapKind::Escrow,
                recipient: key(),
            },
        },
    };
    let wrong = BadRequest {
        why: WhyBad::Wrap {
            epoch: Epoch::new(3).unwrap(),
            why: WhyUnsound::Signer,
        },
    };
    let logs = LogNames {
        logs: list(vec![log()]),
    };
    let names = ObjectNames {
        names: list(vec![ObjectName::Pack { id: pack().1 }]),
    };
    let of = |status: Status, what: &str| format!("{} {what}", status.name());
    vec![
        row(
            of(Status::Conflict, "refusal when the right has changed"),
            &right,
        ),
        row(
            of(Status::Conflict, "refusal of a change without a wrap"),
            &left_out,
        ),
        row(
            of(Status::BadRequest, "refusal of a wrap that does not hold"),
            &wrong,
        ),
        row(of(Status::Conflict, "body with the logs"), &logs),
        row(of(Status::NotFound, "body with the objects"), &names),
        row(
            of(Status::Forbidden, "refusal of a right that has ended"),
            &ended,
        ),
        row(
            of(Status::Forbidden, "refusal of a new account"),
            &Forbidden {
                why: WhyForbidden::NewAccount {
                    why: WhyNoAccount::SofterRules {
                        kind: AccountKind::Business,
                    },
                },
            },
        ),
        row(
            of(Status::Forbidden, "refusal of a rule for newer programs"),
            &Forbidden {
                why: WhyForbidden::NewerThanThis {
                    most: ClientVersion::new(1, 2, 3),
                },
            },
        ),
        row(
            of(Status::Forbidden, "body with the proof"),
            &papers::right_proof(),
        ),
    ]
}
