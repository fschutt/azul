//! A place in a list, what a device remembers of a paper, and the form in which both are written.

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_content::PackName;
use azlin_regbase::written::hash_of_something;
use azlin_regbase::{
    Again, Beside, CosignedBy, DeviceId, EndOfList, EntryRead, FirstHad, Fits, Kept, Known,
    LeaderTime, MemberId, Named, NotRead, ObjectClass, ObjectName, PasskeyId, Place, ReadList,
    RecordNumber, RecordPlace, RepositoryName, Waiting, Way, WhichPaper, Written,
};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

use crate::common::hex;

const LIMITS: Limits = Limits {
    max_input: 4096,
    max_depth: 6,
    max_items: 16,
    max_total_items: 64,
    max_text: 2048,
};

fn bytes_of(thing: &impl Written) -> String {
    hex(&encode(&thing.to_value(), &LIMITS).unwrap())
}

/// The value of these hexadecimal digits, read back as a `T`.
fn read<T: Written>(text: &str) -> Result<T, NotRead> {
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect();
    T::from_value(&decode(&bytes, &LIMITS).unwrap())
}

fn place(seq: u64, hash: u8, restores: u64) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: Hash48::from_bytes([hash; 48]),
        restores: RestoreEpoch::new(restores),
    }
}

/// The bytes are written here by hand: a map of three, the number, 48 bytes, the number of the restore.
#[test]
fn a_place_is_a_map_of_three() {
    let bytes = format!("a3011818025830{}0302", "aa".repeat(48));
    assert_eq!(bytes_of(&place(24, 0xaa, 2)), bytes);
    assert_eq!(read::<Place>(&bytes), Ok(place(24, 0xaa, 2)));
    let refused = [
        (
            "no restore",
            format!("a2011818025830{}", "aa".repeat(48)),
            NotRead::Fields,
        ),
        (
            "one field more",
            format!("a4011818025830{}03020400", "aa".repeat(48)),
            NotRead::Fields,
        ),
        (
            "zeros",
            format!("a3011818025830{}0302", "00".repeat(48)),
            NotRead::NotAllowed,
        ),
        (
            "a short hash",
            format!("a301181802582f{}0302", "aa".repeat(47)),
            NotRead::OverLimit,
        ),
        ("a list", "83010203".to_string(), NotRead::OtherKind),
    ];
    for (what, bytes, why) in refused {
        assert_eq!(read::<Place>(&bytes), Err(why), "{what}");
    }
}

#[test]
fn a_record_place_is_a_map_of_two() {
    let at = RecordPlace {
        number: RecordNumber::new(3).unwrap(),
        running: Hash48::from_bytes([0xbb; 48]),
    };
    let bytes = format!("a20103025830{}", "bb".repeat(48));
    assert_eq!(bytes_of(&at), bytes);
    assert_eq!(read::<RecordPlace>(&bytes), Ok(at));
    let first = format!("a20100025830{}", "bb".repeat(48));
    assert_eq!(
        read::<RecordPlace>(&first),
        Err(NotRead::OverLimit),
        "the first record has the number 1"
    );
}

/// Every answer in both orders. The number of the restore is asked first: after a restore the number 40 can
/// stand for another entry.
#[test]
fn two_places_have_six_answers() {
    let here = place(40, 1, 2);
    for (other, one_way, back) in [
        (place(40, 1, 2), Beside::Same, Beside::Same),
        (place(40, 9, 2), Beside::OtherHash, Beside::OtherHash),
        (place(41, 9, 2), Beside::Before, Beside::After),
        (
            place(39, 1, 3),
            Beside::EarlierRestore,
            Beside::LaterRestore,
        ),
        (
            place(40, 1, 3),
            Beside::EarlierRestore,
            Beside::LaterRestore,
        ),
        (
            place(99, 9, 1),
            Beside::LaterRestore,
            Beside::EarlierRestore,
        ),
    ] {
        assert_eq!(here.beside(&other), one_way, "{other:?}");
        assert_eq!(other.beside(&here), back, "{other:?}");
    }
}

/// A list that was set back once, to entry 45, and has 60 entries now. Entry n has the hash n.
struct SetBack {
    restores: u64,
    kept: Kept,
}

impl ReadList for SetBack {
    fn restores(&self) -> RestoreEpoch {
        RestoreEpoch::new(self.restores)
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        match seq.get() {
            13 => EntryRead::NotKnown,
            number if number <= 60 => {
                EntryRead::Hash(Hash48::from_bytes([u8::try_from(number).unwrap(); 48]))
            }
            _ => EntryRead::NotReadYet,
        }
    }

    fn kept_since(&self, _restores: RestoreEpoch) -> Kept {
        self.kept
    }
}

#[test]
fn a_place_fits_a_list_or_says_what_is_missing() {
    let list = SetBack {
        restores: 1,
        kept: Kept::UpTo(ChainSeq::new(45)),
    };
    for (what, place, answer) in [
        ("read", place(50, 50, 1), Fits::Same),
        ("invented", place(50, 51, 1), Fits::OtherHash),
        ("ahead", place(61, 61, 1), Fits::NotReadYet),
        ("damaged", place(13, 13, 1), Fits::NotKnown),
        ("before the restore and kept", place(45, 45, 0), Fits::Same),
        (
            "before the restore, invented",
            place(40, 41, 0),
            Fits::OtherHash,
        ),
        ("taken away", place(46, 46, 0), Fits::LostWithRestore),
        ("a restore nobody told", place(50, 50, 2), Fits::NotReadYet),
    ] {
        assert_eq!(place.fits(&list), answer, "{what}");
    }
    let nothing_left = SetBack {
        restores: 1,
        kept: Kept::Nothing,
    };
    assert_eq!(place(0, 0, 0).fits(&nothing_left), Fits::LostWithRestore);
    let not_known = SetBack {
        restores: 1,
        kept: Kept::NotKnown,
    };
    assert_eq!(
        place(40, 40, 0).fits(&not_known),
        Fits::NotKnown,
        "a record of a restore that cannot be read decides nothing"
    );
}

/// The computer of the operator is lost, the new one signs price list 7 a second time.
#[test]
fn two_papers_with_one_number_are_a_conflict() {
    let paper = |number: u32, hash: u8| Known {
        number,
        hash: Hash48::from_bytes([hash; 48]),
    };
    let known = paper(7, 1);
    for (shown, one_way, back) in [
        (paper(7, 1), WhichPaper::Same, WhichPaper::Same),
        (
            paper(7, 2),
            WhichPaper::TwoWithOneNumber,
            WhichPaper::TwoWithOneNumber,
        ),
        (paper(8, 1), WhichPaper::Newer, WhichPaper::Older),
        (paper(6, 2), WhichPaper::Older, WhichPaper::Newer),
    ] {
        assert_eq!(known.when_shown(&shown), one_way, "{shown:?}");
        assert_eq!(shown.when_shown(&known), back, "{shown:?}");
    }
}

/// The bytes of each case, by hand: a list that begins with the number of the case.
#[test]
fn the_name_of_an_object_is_written_as_a_case() {
    let name = RepositoryName::parse("log/00000000000000a7-3f9c").unwrap();
    let repository = ObjectName::Repository { name };
    let bytes = format!("82027819{}", hex(b"log/00000000000000a7-3f9c"));
    assert_eq!(bytes_of(&repository), bytes);
    assert_eq!(read::<ObjectName>(&bytes), Ok(repository.clone()));
    let named = Named {
        name: repository,
        hash: PackName::from_bytes([0xcc; 32]),
    };
    let bytes = format!("a201{bytes}025820{}", "cc".repeat(32));
    assert_eq!(bytes_of(&named), bytes);
    assert_eq!(read::<Named>(&bytes), Ok(named));

    for (what, bytes, why) in [
        (
            "a case that nobody knows",
            "820440".to_string(),
            NotRead::UnknownCase,
        ),
        (
            "a part too many",
            format!("830262{}01", hex(b"ab")),
            NotRead::Fields,
        ),
        (
            "a way out of the folder",
            format!("820264{}", hex(b"../a")),
            NotRead::NotAllowed,
        ),
        (
            "a capital letter",
            format!("820262{}", hex(b"Ab")),
            NotRead::NotAllowed,
        ),
    ] {
        assert_eq!(read::<ObjectName>(&bytes), Err(why), "{what}");
    }
}

#[test]
fn the_words_have_their_numbers() {
    for (at, class) in (1u64..).zip(ObjectClass::ALL.iter().copied()) {
        assert_eq!(class.to_value(), Value::Uint(at));
        assert_eq!(ObjectClass::from_value(&Value::Uint(at)), Ok(class));
    }
    assert_eq!(ObjectClass::ALL.len(), 4);
    assert_eq!(
        ObjectClass::from_value(&Value::Uint(5)),
        Err(NotRead::UnknownCase)
    );
    assert_eq!(
        (bytes_of(&Again::Now), bytes_of(&Again::Already)),
        ("01".into(), "02".into())
    );
    assert_eq!(read::<Again>("03"), Err(NotRead::UnknownCase));
    assert_eq!(
        (bytes_of(&Way::Code), bytes_of(&Way::Contacts)),
        ("01".into(), "02".into())
    );
    assert_eq!(read::<Way>("00"), Err(NotRead::UnknownCase));
}

/// A way back in stands beside a device, and the two cases cannot be taken for each other.
#[test]
fn a_cosigner_is_a_device_or_a_way() {
    let device = CosignedBy::Device {
        device: DeviceId::from_bytes([5; 16]),
    };
    let way = CosignedBy::Recovery {
        member: MemberId::from_bytes([5; 16]),
        way: Way::Code,
    };
    let id = "05".repeat(16);
    assert_eq!(bytes_of(&device), format!("820150{id}"));
    assert_eq!(bytes_of(&way), format!("830250{id}01"));
    assert_eq!(read::<CosignedBy>(&format!("820150{id}")), Ok(device));
    assert_eq!(read::<CosignedBy>(&format!("830250{id}01")), Ok(way));
    assert_eq!(
        read::<CosignedBy>(&format!("820250{id}")),
        Err(NotRead::Fields),
        "a recovery without its way"
    );
}

/// Hostile lengths: the longest id of a passkey is taken, one byte more is refused, and so is none.
#[test]
fn a_passkey_id_has_an_end() {
    let of = |length: usize| PasskeyId::from_value(&Value::Bytes(vec![1; length]));
    assert_eq!(of(PasskeyId::MOST).unwrap().as_bytes().len(), 1023);
    assert_eq!(of(PasskeyId::MOST + 1), Err(NotRead::OverLimit));
    assert_eq!(of(0), Err(NotRead::OverLimit));
}

#[test]
fn a_hash_of_zeros_names_nothing() {
    let value = |byte: u8| Value::Bytes(vec![byte; 48]);
    assert_eq!(hash_of_something(&value(0)), Err(NotRead::NotAllowed));
    assert_eq!(
        hash_of_something(&value(1)),
        Ok(Hash48::from_bytes([1; 48]))
    );
}

/// Eve names entry 9,000 of a list that has 40. Anna's phone has the message since 1,000, and waits for a head that was signed
/// later. The heads before it say nothing: the entry could have come after them.
#[test]
fn an_invented_place_does_not_keep_anybody_waiting_for_ever() {
    let head = |last, signed_at| EndOfList {
        last,
        signed_at: LeaderTime::from_secs(signed_at),
    };
    let since = FirstHad::At(LeaderTime::from_secs(1_000));
    let invented = place(9_000, 7, 2);
    let end = place(40, 1, 2);
    for early in [0, 999, 1_000] {
        let newest = head(end, early);
        assert_eq!(invented.waiting(since, &newest), Waiting::GoesOn, "{early}");
    }
    let later = head(end, 1_001);
    let answers = [
        ("behind the end", invented, Waiting::OtherHash),
        ("one behind it", place(41, 7, 2), Waiting::OtherHash),
        ("a restore nobody knows", place(3, 7, 3), Waiting::OtherHash),
        ("another last entry", place(40, 7, 2), Waiting::OtherHash),
        // these are there, or a restore took them away: reading on says which
        ("the last entry", end, Waiting::GoesOn),
        ("one before it", place(39, 7, 2), Waiting::GoesOn),
        ("before the restore", place(9_000, 7, 1), Waiting::GoesOn),
    ];
    for (what, place, says) in answers {
        assert_eq!(place.waiting(since, &later), says, "{what}");
        // a phone that had no signed time does not call anybody a liar
        assert_eq!(
            place.waiting(FirstHad::NotKnown, &later),
            Waiting::GoesOn,
            "{what}"
        );
    }
}
