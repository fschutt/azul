use azul_crypto::rng::testing::SeqRng;
use azul_crypto::rng::OsRng;

use super::*;

/// Made up from one number, like every key here.
fn key(n: u8) -> (SigningKeys, PublicKeys) {
    let key = SigningKeys::from_bytes(SUITE_STRONG_1024, &[n; 64]).unwrap();
    let public = public_of(&key).unwrap();
    (key, public)
}

#[test]
fn any_two_shares_give_the_key_back_and_one_does_not() {
    let (payments, public) = key(1);
    let shares = split(&payments, &mut OsRng).unwrap();
    let texts: Vec<&str> = shares.iter().map(ShareText::expose).collect();
    for pair in [[0, 1], [2, 0], [1, 2]] {
        let back = combine(&pair.map(|at| texts[at]), &public).unwrap();
        assert_eq!(back.to_bytes(), payments.to_bytes());
    }
    assert!(combine(&texts, &public).is_ok());
    assert_eq!(
        combine(&texts[..1], &public).unwrap_err(),
        ShareError::TooFew
    );
    assert_eq!(combine(&[], &public).unwrap_err(), ShareError::TooFew);
    assert_eq!(
        combine(&[texts[0], texts[0]], &public).unwrap_err(),
        ShareError::Twice { nr: 2 }
    );
}

/// After a new split the old shares are of another set: with a new one they give some key, and that one is not handed out.
#[test]
fn shares_of_two_sets_give_no_key() {
    let (payments, public) = key(1);
    let old = split(&payments, &mut OsRng).unwrap();
    let new = split(&payments, &mut OsRng).unwrap();
    assert_eq!(
        combine(&[old[0].expose(), new[1].expose()], &public).unwrap_err(),
        ShareError::TwoSets
    );
    // two of the old ones still open it: new shares do not end them
    assert!(combine(&[old[0].expose(), old[1].expose()], &public).is_ok());
}

#[test]
fn a_share_of_another_key_or_with_a_wrong_letter_is_named() {
    let (payments, public) = key(1);
    let shares = split(&payments, &mut OsRng).unwrap();
    let other = split(&key(2).0, &mut OsRng).unwrap();
    assert_eq!(
        combine(&[shares[0].expose(), other[1].expose()], &public).unwrap_err(),
        ShareError::OtherKey { nr: 2 }
    );
    let share = shares[1].expose();
    for at in (0..share.len()).step_by(7) {
        let mut typed = share.as_bytes().to_vec();
        typed[at] = if typed[at] == b'x' { b'y' } else { b'x' };
        let typed = String::from_utf8(typed).unwrap();
        assert_eq!(
            combine(&[shares[0].expose(), &typed], &public).unwrap_err(),
            ShareError::Mistyped { nr: 2 },
            "place {at}"
        );
    }
}

/// When the random source fails, each share would be the key itself. No share is made then.
#[test]
fn without_random_bytes_no_share_is_made() {
    let refused = split(&key(1).0, &mut SeqRng::new(&[5; 10])).unwrap_err();
    assert_eq!(refused, ShareError::NotMade);
}

#[test]
fn a_share_is_not_printed() {
    let shares = split(&key(1).0, &mut OsRng).unwrap();
    assert_eq!(format!("{:?}", shares[0]), "ShareText(..)");
}
