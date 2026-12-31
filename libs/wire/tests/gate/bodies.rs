//! What a header says about the body behind it, and a body of many documents.

use azlin_contract::native::{RequestPrefix, Verb};
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId, RestoreEpoch};
use azlin_wire::{
    bad::Bad,
    body::BodyLength,
    frame::{frame, room, FRAME_PREFIX_BYTES},
    head::Header,
    ids::{HeadNumber, RecordNumber, TreeHash},
    limits::{
        HEAD_MOST, LOG_ENDS_BODY_MOST, NODE_ORDER_FILE_MOST, NODE_ORDER_MOST, PROOF_MOST,
        RECORDS_BODY_MOST, REFRESH_ANSWER_MOST,
    },
    question::{Answer, Ask, Question},
    refuse::{
        Conflict, Forbidden, HowEnded, LogNames, Lost, Missing, NotFound, ObjectNames, ProofSent,
        Refusal, Revoked, WhatRevoked, WhyForbidden,
    },
    values::{List, OrderFileLength, OrderLength, Seconds, Setting, Switch, TreePlace, TreeRows},
    verbs::*,
};

use crate::{
    memory::taken_by,
    samples::{head_hash, head_now, heads::set_back, place, questions, region, space, time, NOW},
};

/// A row of two documents as it lies in a stream, and what a reader makes of it.
#[test]
fn a_row_of_documents_is_read_one_by_one() {
    let row = [
        ReplicaHas {
            index: azlin_regbase::LogIndex::new(7),
        },
        ReplicaHas {
            index: azlin_regbase::LogIndex::new(70_000),
        },
    ];
    let stream = row
        .iter()
        .map(|one| frame(one).unwrap())
        .collect::<Vec<_>>()
        .concat();
    let (mut rest, mut read) = (&stream[..], Vec::new());
    while let Some((prefix, behind)) = rest.split_first_chunk::<FRAME_PREFIX_BYTES>() {
        let length = room::<ReplicaHas>(*prefix).unwrap();
        let (document, behind) = behind.split_at(length);
        read.push(ReplicaHas::decode(document).unwrap());
        rest = behind;
    }
    assert_eq!(read, row);
    assert!(rest.is_empty());
}

#[test]
fn a_document_that_is_too_long_is_refused_at_its_length() {
    let most = u32::try_from(ReplicaHas::MOST).unwrap();
    assert_eq!(room::<ReplicaHas>(most.to_be_bytes()), Ok(most as usize));
    for length in [most + 1, u32::MAX] {
        let (taken, answer) = taken_by(|| room::<ReplicaHas>(length.to_be_bytes()));
        let too_long = Bad::TooLong {
            bytes: u64::from(length),
            most: u64::from(most),
        };
        assert_eq!(answer, Err(too_long));
        assert_eq!(taken, 0);
    }
}

/// Somebody who reads a `watch` like the body of a pack would wait for its end for days.
#[test]
fn a_row_of_documents_is_never_read_as_one_body() {
    let watch = WatchAnswer {
        alive: Seconds::new(30).unwrap(),
    };
    assert_eq!(
        Answer::body(&watch),
        BodyLength::Frames {
            each: WatchNews::MOST
        }
    );
    for length in [0, 1, WatchNews::MOST] {
        assert_eq!(Answer::body(&watch).fits(length), Err(Bad::Body));
    }
}

/// The header says whether there is a body, and how long it is at most. A reader that waits for one that never comes hangs, and one that expects
/// none takes it for the next question.
#[test]
fn the_state_in_a_header_says_which_body_follows() {
    let has = |body: BodyLength| body != BodyLength::None;
    for (caller, body) in [(Caller::Stranger, false), (Caller::Known, true)] {
        let Some(Question::Hello(hello)) = questions().into_iter().next() else {
            panic!("the first sample is `hello`")
        };
        assert_eq!(has(Ask::body(&Hello { caller, ..hello })), body);
    }
    for (list, body) in [
        (PriceTable::None, false),
        (
            PriceTable::Signed {
                number: azlin_wire::ids::PricesNumber::FIRST,
            },
            true,
        ),
    ] {
        let answer = PriceListAnswer {
            sign_up: SignUp::Paid,
            list,
        };
        assert_eq!(has(Answer::body(&answer)), body);
    }
    let kept = [
        (ShardKept::Stored, true),
        (ShardKept::NotHere, false),
        (ShardKept::Full, false),
        (ShardKept::AnotherIsThere, false),
    ];
    for (kept, body) in kept {
        assert_eq!(
            has(Answer::body(&ShardPutAnswer { kept })),
            body,
            "{kept:?}"
        );
        assert_eq!(
            has(Answer::body(&ShardForwardAnswer { kept })),
            body,
            "{kept:?}"
        );
    }
    let pieces = Pieces::Home {
        may_lose: MayLose::TwoServers,
    };
    for (outcome, body) in [
        (Dropped::Now { pieces }, true),
        (Dropped::Already { pieces }, true),
        (Dropped::IdTaken, false),
        (Dropped::Over, false),
        (Dropped::NoFirst, false),
        (Dropped::TakenOut, false),
    ] {
        assert_eq!(
            has(Answer::body(&RequestUploadAnswer { outcome })),
            body,
            "{outcome:?}"
        );
    }
    for (outcome, body) in [
        (LinkOpened::Open, BodyLength::UpTo(OpenLink::MOST)),
        (LinkOpened::Face, BodyLength::UpTo(LinkFace::MOST)),
        (LinkOpened::Password, BodyLength::None),
        (LinkOpened::Ended, BodyLength::None),
    ] {
        let answer = LinkResolveAnswer { outcome };
        assert_eq!(Answer::body(&answer), body, "{answer:?}");
    }
    let page = |page| Answer::body(&LogGetAnswer { page });
    let through = RecordNumber::FIRST;
    assert_eq!(
        page(LogPage::Records { rest: Rest::End }),
        BodyLength::UpTo(RECORDS_BODY_MOST)
    );
    assert_eq!(page(LogPage::InPacks { through }), BodyLength::None);
    assert_eq!(page(LogPage::Ends), BodyLength::UpTo(LOG_ENDS_BODY_MOST));
    assert_eq!(page(LogPage::NoEnds), BodyLength::None);
    assert_eq!(page(LogPage::Guests), BodyLength::UpTo(GuestPlaces::MOST));
    assert_eq!(page(LogPage::NoGuests), BodyLength::None);
}

#[test]
fn a_refusal_has_the_body_that_the_client_needs_next() {
    let conflict = |with| Refusal::from(Conflict { with }).body();
    assert_eq!(
        conflict(Lost::Head { head: head_now() }),
        BodyLength::UpTo(HEAD_MOST)
    );
    assert_eq!(
        conflict(Lost::Head {
            head: HeadNow::Never {
                restores: RestoreEpoch::ZERO,
            }
        }),
        BodyLength::None
    );
    assert_eq!(conflict(Lost::NoObject), BodyLength::None);
    let no_wrap = Lost::NoWrap {
        of: KeyOf::Names,
        place: WrapPlace {
            epoch: Epoch::FIRST,
            kind: WrapKind::Names,
            recipient: KeyId::from_bytes([1; 32]),
        },
    };
    assert_eq!(conflict(no_wrap), BodyLength::None);
    assert_eq!(conflict(Lost::Ends), BodyLength::UpTo(LogNames::MOST));
    let not_found = |what| Refusal::from(NotFound { what }).body();
    assert_eq!(
        not_found(Missing::Object),
        BodyLength::UpTo(ObjectNames::MOST)
    );
    assert_eq!(not_found(Missing::Space), BodyLength::None);
    let forbidden = |why| Refusal::from(Forbidden { why }).body();
    assert_eq!(
        forbidden(WhyForbidden::Refresh),
        BodyLength::UpTo(REFRESH_ANSWER_MOST)
    );
    assert_eq!(forbidden(WhyForbidden::Role), BodyLength::None);
    // A right that has ended comes with the signed entry that ended it. Without one the device deletes nothing.
    let how = HowEnded::ByEntry { place: place(9) };
    assert_eq!(
        forbidden(WhyForbidden::Ended { how }),
        BodyLength::UpTo(PROOF_MOST)
    );
    // A server that cannot show the entry says so in the header, and the device still learns that it is out.
    let what = WhatRevoked::Device;
    let revoked = |proof| Refusal::from(Revoked { what, proof }).body();
    assert_eq!(revoked(ProofSent::Follows), BodyLength::UpTo(PROOF_MOST));
    assert_eq!(revoked(ProofSent::NotHere), BodyLength::None);
}

/// Each change of a link brings what belongs to it: options, the files of a new version, or everything for a new key.
#[test]
fn each_change_of_a_link_has_its_own_body() {
    let Some(Question::LinkUpdate(update)) = questions()
        .into_iter()
        .find(|question| question.verb() == Verb::LinkUpdate)
    else {
        panic!("another question")
    };
    let LinkUpdating::Rotate { manifest, .. } = &update.change else {
        panic!("the sample gives the link a new key")
    };
    let manifest = manifest.clone();
    assert_eq!(Ask::body(&update), BodyLength::UpTo(LinkParts::MOST));
    let body = |change| {
        Ask::body(&LinkUpdate {
            link: update.link,
            seen: update.seen,
            change,
        })
    };
    assert_eq!(
        body(LinkUpdating::Options),
        BodyLength::UpTo(LinkChanges::MOST)
    );
    assert_eq!(
        body(LinkUpdating::Repoint { manifest }),
        BodyLength::UpTo(LinkGrants::MOST)
    );
    assert_eq!(body(LinkUpdating::Pause), BodyLength::None);
}

/// A client that forgets a setting gets a refusal, and not a link that never ends.
#[test]
fn a_setting_without_a_value_is_said() {
    use azlin_wire::head::Worth;
    let unset: Setting<Switch> = Setting::Unset;
    assert_ne!(unset.to_value(), Setting::Is(Switch::Off).to_value());
    let empty = azlin_cbor::Value::Array(vec![]);
    assert_eq!(
        Setting::<Switch>::from_value(&empty, "expires"),
        Err(Bad::OtherKind { field: "expires" })
    );
}

/// An order says which head is there. When it changes nothing any more, somebody who kept it cannot use it a second time.
#[test]
fn an_order_is_signed_with_the_head_that_it_replaces() {
    let order = |number| PromoteOrder {
        head: Expected::Head {
            number: HeadNumber::new(number).unwrap(),
            hash: head_hash(),
        },
        ..region::order()
    };
    assert_ne!(order(6).encode().unwrap(), order(7).encode().unwrap());
    // Somebody who was an admin once cannot date an order back: it names the place up to which he had read the team log.
    let earlier = PromoteOrder {
        team: place(8),
        ..order(6)
    };
    assert_ne!(order(6).encode().unwrap(), earlier.encode().unwrap());
    let later = PromoteOrder {
        time: time(NOW + 1),
        ..order(6)
    };
    assert_ne!(order(6).encode().unwrap(), later.encode().unwrap());
    assert!(PROMOTE_ORDER_V2.is_wellformed());
}

/// Somebody who was removed is no member again after a restore of one space: the record cannot say anything about the list of the members.
#[test]
fn a_restore_of_one_space_has_the_row_of_its_log_and_no_other() {
    let hash = Hash48::from_bytes([0x57; 48]);
    let number = |number| HeadNumber::new(number).unwrap();
    let set_back_to = |from| RestoreAsOf {
        space: space(),
        what: Restoring::SetBack {
            now: number(6),
            hash: head_hash(),
            from: number(from),
            without_the_gone: Switch::Off,
        },
    };
    let ask = set_back_to(4);
    let good = set_back();
    assert_eq!(
        ask.entry(&good),
        Ok(RestoredEntry {
            number: number(4),
            hash,
            before: RestoreEpoch::new(1),
        })
    );

    let with = |rows, shown: Vec<Survived>| SignedRestore {
        rows: TreeRows::new(rows).unwrap(),
        shown: List::new(
            shown
                .into_iter()
                .map(|row| RestoredRow {
                    row,
                    ..good.shown.as_slice()[0].clone()
                })
                .collect(),
        )
        .unwrap(),
        ..good.clone()
    };
    let log = |space| Survived::SpaceLog {
        space,
        number: number(4),
        hash,
    };
    let members = Survived::SpaceChain {
        space: space(),
        seq: ChainSeq::new(2),
        hash,
    };
    for (what, record) in [
        ("no row", with(1, vec![])),
        ("the members", with(1, vec![members])),
        (
            "the members beside it",
            with(2, vec![members, log(space())]),
        ),
        ("a row that is not shown", with(2, vec![log(space())])),
        (
            "an empty log",
            with(1, vec![Survived::EmptyLog { space: space() }]),
        ),
        (
            "another space",
            with(1, vec![log(SpaceId::from_bytes([9; 16]))]),
        ),
    ] {
        assert_eq!(
            ask.entry(&record),
            Err(Bad::NotAllowed { field: "shown" }),
            "{what}"
        );
    }
    let other = SpaceId::from_bytes([9; 16]);
    for of in [RestoreOf::Storage, RestoreOf::Space { space: other }] {
        let record = SignedRestore { of, ..good.clone() };
        assert_eq!(
            ask.entry(&record),
            Err(Bad::NotAllowed { field: "of" }),
            "{of:?}"
        );
    }
    assert_eq!(Ask::check(&ask), Ok(()));
    assert_eq!(
        Ask::check(&set_back_to(6)),
        Err(Bad::NotAllowed { field: "from" }),
        "the head that is there is no former one"
    );
}

/// Somebody without a space asks for a restore of the whole storage. A server that shows him the record of another one gets no entry out of him.
#[test]
fn the_record_that_somebody_without_a_space_gets_is_the_one_he_asked_for() {
    let hash = Hash48::from_bytes([0x57; 48]);
    let row = |row| RestoredRow {
        row,
        place: TreePlace::new(0).unwrap(),
        path: List::new(vec![]).unwrap(),
        before: RestoreEpoch::ZERO,
    };
    let (anna, carol) = (
        AccountId::from_bytes([0x11; 16]),
        AccountId::from_bytes([0x12; 16]),
    );
    let team = Survived::TeamLog {
        account: anna,
        seq: ChainSeq::new(6),
        hash,
    };
    let chain = Survived::SpaceChain {
        space: space(),
        seq: ChainSeq::new(2),
        hash,
    };
    let with = |number, shown: Vec<Survived>| SignedRestore {
        number: RestoreEpoch::new(number),
        of: RestoreOf::Storage,
        shown: List::new(shown.into_iter().map(row).collect()).unwrap(),
        ..set_back()
    };
    let asked = |number| RestoreGet {
        number,
        of: WhoseRow::Own,
    };
    let (newest, second) = (
        asked(Setting::Unset),
        asked(Setting::Is(RestoreEpoch::new(2))),
    );
    for ask in [&newest, &second] {
        assert_eq!(Ask::check(ask), Ok(()));
        let shown = Err(Bad::NotAllowed { field: "shown" });
        let own = ask.check_record(&with(2, vec![team]), Some(anna));
        assert_eq!(own, Ok(()), "a member");
        for not_hers in [Some(carol), None] {
            assert_eq!(ask.check_record(&with(2, vec![team]), not_hers), shown);
        }
        for asker in [Some(anna), None] {
            assert_eq!(ask.check_record(&with(2, vec![]), asker), Ok(()));
            assert_eq!(ask.check_record(&with(2, vec![chain]), asker), shown);
            assert_eq!(ask.check_record(&with(2, vec![team, team]), asker), shown);
            let of = Err(Bad::NotAllowed { field: "of" });
            let said = ask.check_record(&set_back(), asker);
            assert_eq!(said, of, "the one of a space");
        }
    }
    // Anna asks for the account of her guest, and her own row is no answer to that.
    let of_carol = RestoreGet {
        of: WhoseRow::InSpace {
            space: space(),
            account: carol,
        },
        ..asked(Setting::Unset)
    };
    let hers = Survived::TeamLog {
        account: carol,
        seq: ChainSeq::new(9),
        hash,
    };
    let said = |shown| of_carol.check_record(&with(2, shown), Some(anna));
    assert_eq!(said(vec![hers]), Ok(()));
    assert_eq!(said(vec![]), Ok(()));
    let shown = Err(Bad::NotAllowed { field: "shown" });
    assert_eq!(said(vec![team]), shown);
    assert_eq!(said(vec![hers, team]), shown);
    assert_eq!(newest.check_record(&with(3, vec![]), None), Ok(()));
    let number = Err(Bad::NotAllowed { field: "number" });
    assert_eq!(second.check_record(&with(3, vec![]), None), number);
    let none = asked(Setting::Is(RestoreEpoch::ZERO));
    assert_eq!(Ask::check(&none), number, "0 is no restore");
    for (found, body) in [
        (RestoreFound::Here, BodyLength::UpTo(SignedRestore::MOST)),
        (RestoreFound::NotThere, BodyLength::None),
    ] {
        assert_eq!(Answer::body(&RestoreGetAnswer { found }), body);
    }
}

/// A record that comes again with the signature of a newer key is the same one. One with another root under the same number is not.
#[test]
fn a_record_is_the_same_whoever_signed_it() {
    let first = set_back();
    let mut again = first.clone();
    again.signed = List::new(vec![RestoreSigned {
        key: Hash48::from_bytes([0x59; 48]),
        ..first.signed.as_slice()[0].clone()
    }])
    .unwrap();
    again.shown = List::new(vec![]).unwrap();
    assert!(first.says_the_same(&again));
    for other in [
        SignedRestore {
            root: TreeHash::from_bytes([0x51; 48]),
            ..first.clone()
        },
        SignedRestore {
            rows: TreeRows::new(2).unwrap(),
            ..first.clone()
        },
        SignedRestore {
            of: RestoreOf::Storage,
            ..first.clone()
        },
        SignedRestore {
            time: LeaderTime::from_secs(1),
            ..first.clone()
        },
        SignedRestore {
            number: RestoreEpoch::new(3),
            ..first.clone()
        },
    ] {
        assert!(!first.says_the_same(&other), "{other:?}");
    }
}

/// Anybody can bring an order, so the header says where it ends and the file begins, and no header can say a longer order than 64 KiB. A server that
/// reads the order first knows so how much that is.
#[test]
fn an_order_ends_where_its_file_begins() {
    let body = |order, file| {
        let (order, file) = (OrderLength::new(order), OrderFileLength::new(file));
        let what = OrderAsk::CarryOut {
            order: order?,
            file: file?,
        };
        let desk = OrderDesk::Store;
        Some(Ask::body(&NodeOrder { desk, what }))
    };
    assert_eq!(body(4000, 300), Some(BodyLength::Exactly(4300)));
    assert_eq!(body(4000, 0), Some(BodyLength::Exactly(4000)));
    assert_eq!(
        body(NODE_ORDER_MOST, NODE_ORDER_FILE_MOST),
        Some(BodyLength::Exactly(NODE_ORDER_MOST + NODE_ORDER_FILE_MOST))
    );
    assert_eq!(body(0, 300), None, "a file without an order");
    assert_eq!(body(NODE_ORDER_MOST + 1, 0), None);
    assert_eq!(body(4000, NODE_ORDER_FILE_MOST + 1), None);
}

/// The storage passes an order for the machine on and cannot see whether it is good. With a file behind it every stranger could make the storage hold
/// 3 MiB for each connection.
#[test]
fn no_file_follows_an_order_for_the_machine() {
    let check = |desk, file| {
        let (order, file) = (OrderLength::new(4000), OrderFileLength::new(file));
        let what = OrderAsk::CarryOut {
            order: order.unwrap(),
            file: file.unwrap(),
        };
        Ask::check(&NodeOrder { desk, what })
    };
    assert_eq!(check(OrderDesk::Store, 300), Ok(()));
    assert_eq!(check(OrderDesk::Machine, 0), Ok(()));
    let wrong = Err(Bad::NotAllowed { field: "file" });
    assert_eq!(check(OrderDesk::Machine, 1), wrong);
}

/// The bytes for a pack start behind the header, so the two are never mixed up: the prefix says where the header ends.
#[test]
fn a_question_with_a_body_ends_where_its_prefix_says() {
    for question in questions() {
        let stream = question.start().unwrap();
        let prefix = RequestPrefix::parse(&stream).unwrap();
        let header = question.encode().unwrap();
        assert_eq!(prefix.header_len as usize, header.len());
        assert!(stream.ends_with(&header), "{:?}", question.verb());
    }
}
