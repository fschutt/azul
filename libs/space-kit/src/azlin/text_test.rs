use azlin_seams::Secret;

use super::*;

fn key(epoch: u32) -> SealKey {
    SealKey { epoch: Epoch::new(epoch).expect("a key number"), key: Secret::from_bytes([9; 32]) }
}

fn place() -> SealedFor {
    SealedFor {
        space: SpaceId::from_bytes([1; 16]),
        log: LogName::from_bytes([2; 16]),
        member: MemberId::from_bytes([3; 16]),
        device: DeviceId::from_bytes([4; 16]),
    }
}

fn words(text: &str) -> Words {
    Words { id: MessageId([5; 16]), stands: Stands::RightBehind, at: 1_800_000_000, text: text.to_string() }
}

#[test]
fn what_was_sealed_comes_out_again() {
    for text in ["", "yes", "Grüße aus dem Zug", &"x".repeat(TEXT_MOST)] {
        let sealed = words(text).seal(&key(1), &place()).expect("it fits");
        assert_eq!(Words::open(&sealed, &key(1), &place()), Ok(words(text)));
        assert!(sealed.len() <= RECORD, "a message with {} bytes does not fit into a record", text.len());
    }
}

#[test]
fn a_text_that_is_too_long_is_refused_and_not_cut() {
    let long = "x".repeat(TEXT_MOST + 1);
    assert!(matches!(words(&long).seal(&key(1), &place()), Err(azul_storage::DriveError::InvalidConfig(_))));
}

#[test]
fn the_server_sees_the_same_length_for_yes_and_for_no_thanks() {
    let length = |text: &str| words(text).seal(&key(1), &place()).expect("it fits").len();
    assert_eq!(length("yes"), length("no, thanks"));
    assert_eq!(length("yes"), STEP + SEAL);
}

#[test]
fn sealed_words_open_only_at_the_place_that_they_were_written_for() {
    let sealed = words("I agree").seal(&key(1), &place()).expect("it fits");
    let others = [
        SealedFor { space: SpaceId::from_bytes([9; 16]), ..place() },
        SealedFor { log: LogName::from_bytes([9; 16]), ..place() },
        SealedFor { member: MemberId::from_bytes([9; 16]), ..place() },
        SealedFor { device: DeviceId::from_bytes([9; 16]), ..place() },
    ];
    for other in others {
        assert_eq!(Words::open(&sealed, &key(1), &other), Err(NoWords::DoesNotOpen), "{other:?}");
    }
    assert_eq!(Words::open(&sealed, &key(2), &place()), Err(NoWords::DoesNotOpen), "the same key under another number");
}

/// Seals bytes that no program of today would write.
fn seal_plain(plain: &[u8]) -> Vec<u8> {
    let beside = place().beside(Epoch::FIRST);
    aead_seal(AeadAlg::XChaCha20Poly1305, &[9; 32], &beside, plain, &Limits::default(), &mut OsRng).expect("it seals")
}

#[test]
fn a_message_of_a_newer_program_is_told_apart_from_a_damaged_one() {
    let mut plain = vec![0; STEP];
    plain[0] = 2;
    assert_eq!(Words::open(&seal_plain(&plain), &key(1), &place()), Err(NoWords::Newer { form: 2 }));
    assert_eq!(Words::open(&seal_plain(&[]), &key(1), &place()), Err(NoWords::NoMessage));
}

#[test]
fn a_message_has_one_form() {
    let sealed = words("yes").seal(&key(1), &place()).expect("it fits");
    let good = aead_open(AeadAlg::XChaCha20Poly1305, &[9; 32], &place().beside(Epoch::FIRST), &sealed, &Limits::default()).expect("it opens").to_vec();
    assert_eq!(Words::open(&seal_plain(&good), &key(1), &place()), Ok(words("yes")));
    let change = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut plain = good.clone();
        change(&mut plain);
        Words::open(&seal_plain(&plain), &key(1), &place())
    };
    let bad = Err(NoWords::NoMessage);
    assert_eq!(change(&|plain| plain[1] = 3), bad, "a kind that there is not");
    assert_eq!(change(&|plain| plain[STEP - 1] = 1), bad, "something hidden behind the words");
    assert_eq!(change(&|plain| plain.resize(2 * STEP, 0)), bad, "more zeros than needed");
    assert_eq!(change(&|plain| plain.truncate(HEAD + 1)), bad, "cut off");
    assert_eq!(change(&|plain| plain[HEAD - 4] = 200), bad, "longer than it is");
    assert_eq!(change(&|plain| plain[HEAD] = 0xff), bad, "no letters");
}
