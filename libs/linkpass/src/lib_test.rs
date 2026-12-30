use azul_crypto::rng::testing::SeqRng;

use super::*;

/// A small cost: these tests are about the record, not about the strength of the hash.
const CHEAP: KdfCost = KdfCost {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
};

fn set(password: &str, url_key: &[u8; 32]) -> (Record, Answer) {
    let mut rng = SeqRng::counting(3, 64);
    register(&Policy::strongest(), password, url_key, CHEAP, &mut rng).unwrap()
}

fn try_with(record: &Record, password: &str, url_key: &[u8; 32]) -> Answer {
    answer(&Policy::strongest(), password, url_key, &record.challenge()).unwrap()
}

#[test]
fn the_right_password_and_the_right_url_open() {
    let (record, made) = set("apfel baum", &[1; 32]);
    let again = try_with(&record, "apfel baum", &[1; 32]);
    assert!(record.verify(&again.proof));
    assert_eq!(made.open_key, again.open_key);
    assert_ne!(again.proof, again.open_key);
}

#[test]
fn a_wrong_password_or_another_url_does_not() {
    let (record, made) = set("apfel baum", &[1; 32]);
    for (password, url) in [
        ("apfel baun", [1; 32]),
        ("", [1; 32]),
        ("apfel baum", [2; 32]),
    ] {
        let other = try_with(&record, password, &url);
        assert!(!record.verify(&other.proof));
        assert_ne!(made.open_key, other.open_key);
    }
    // What the server keeps is not what it is shown.
    assert!(!record.verify(&record.stored));
}

#[test]
fn a_record_reads_back_and_a_cut_one_does_not() {
    let (record, _) = set("apfel baum", &[1; 32]);
    let bytes = record.to_bytes();
    assert_eq!(bytes.len(), RECORD_LEN);
    assert_eq!(Record::from_bytes(&bytes).unwrap(), record);
    for len in 0..bytes.len() {
        assert_eq!(Record::from_bytes(&bytes[..len]), Err(PassError::Record));
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(Record::from_bytes(&longer), Err(PassError::Record));
    let mut newer = bytes;
    newer[0] = 2;
    assert_eq!(Record::from_bytes(&newer), Err(PassError::Record));
}

#[test]
fn a_password_over_the_caps_and_a_cost_over_the_caps_are_refused() {
    let mut rng = SeqRng::counting(3, 64);
    let policy = Policy::strongest();
    assert_eq!(
        register(&policy, "abc", &[1; 32], CHEAP, &mut rng).err(),
        Some(PassError::Length)
    );
    let (record, _) = set("apfel baum", &[1; 32]);
    let long = "x".repeat(PASSWORD_MAX + 1);
    assert_eq!(
        answer(&policy, &long, &[1; 32], &record.challenge()).err(),
        Some(PassError::Length)
    );
    // A server that asks for all the memory of the device gets an error.
    let greedy = Challenge {
        salt: [0; 16],
        cost: KdfCost {
            memory_kib: u32::MAX,
            passes: 1,
            lanes: 1,
        },
    };
    assert!(matches!(
        answer(&policy, "apfel baum", &[1; 32], &greedy),
        Err(PassError::Crypto(_))
    ));
}

#[test]
fn five_wrong_passwords_close_the_link_for_the_rest_of_the_hour() {
    let mut ledger = GuessLedger::default();
    for _ in 0..GUESSES_PER_HOUR {
        assert_eq!(ledger.admit(10_000), Ok(()));
        ledger.count(false);
    }
    assert_eq!(ledger.admit(10_600), Err(3000));
    ledger.count(true);
    assert_eq!(ledger.admit(13_599), Err(1));
    assert_eq!(ledger.admit(13_600), Ok(()));
    assert_eq!(ledger.wrong, 0);
}

/// The servers answer for a link that is not there as for one that is, and the same each time.
#[test]
fn a_link_that_is_not_there_looks_like_one_with_a_password() {
    let nobody = Record::of_nobody(&[7; 32], b"abcdefghijkl").unwrap();
    assert_eq!(
        nobody,
        Record::of_nobody(&[7; 32], b"abcdefghijkl").unwrap()
    );
    let other = Record::of_nobody(&[7; 32], b"abcdefghijkm").unwrap();
    assert_ne!(nobody.challenge().salt, other.challenge().salt);
    // whoever has no key of the servers cannot work it out
    let guessed = Record::of_nobody(&[0; 32], b"abcdefghijkl").unwrap();
    assert_ne!(nobody.challenge().salt, guessed.challenge().salt);
    let mut rng = SeqRng::counting(3, 64);
    let (real, _) = register(
        &Policy::strongest(),
        "apfel baum",
        &[1; 32],
        COST_LINK,
        &mut rng,
    )
    .unwrap();
    assert_eq!(nobody.challenge().cost, real.challenge().cost);
    assert_eq!(nobody.to_bytes().len(), real.to_bytes().len());
    let answer = try_with(&nobody, "apfel baum", &[1; 32]);
    assert!(!nobody.verify(&answer.proof));
    assert!(!nobody.verify(&nobody.stored));
}

/// What a visitor gets has the salt and the cost, and nothing of the record behind them.
#[test]
fn a_challenge_has_one_form() {
    let challenge = Challenge {
        salt: [9; 16],
        cost: COST_LINK,
    };
    let bytes = challenge.to_bytes();
    let mut by_hand = vec![1];
    by_hand.extend_from_slice(&[9; 16]);
    by_hand.extend_from_slice(&[0, 2, 0, 0, 0, 0, 0, 3, 0, 0, 0, 4]);
    assert_eq!(bytes.to_vec(), by_hand);
    assert_eq!(Challenge::from_bytes(&bytes), Ok(challenge));
    let longer = [&bytes[..], &[0]].concat();
    let mut newer = bytes;
    newer[0] = 2;
    for wrong in [&bytes[..28], &longer, &newer, &[]] {
        assert_eq!(Challenge::from_bytes(wrong), Err(PassError::Record));
    }
}
