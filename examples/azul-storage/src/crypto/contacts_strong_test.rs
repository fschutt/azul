//! The shares of a recovery code of 256 bits (32 bytes each, 52 symbols in the printed text) and
//! of a classic code of 128 bits (16 bytes, 26 symbols), which still combine (crypto audit
//! 2026-12-09, row CRYPTO-14). Every code in this file is a test code.

use super::*;

fn strong_code(from: u8) -> RecoveryCode {
    let mut bytes = [0u8; RECOVERY_CODE_STRONG_LEN];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = from.wrapping_add(i as u8).wrapping_mul(7);
    }
    RecoveryCode::from_strong_bytes(bytes)
}

fn classic_code(from: u8) -> RecoveryCode {
    RecoveryCode::from_bytes([from; RECOVERY_CODE_LEN])
}

/// The number of symbols of a text without its hyphens.
fn symbols(text: &str) -> usize {
    text.chars().filter(|c| *c != '-').count()
}

#[test]
fn the_shares_of_a_new_code_have_32_bytes_and_two_of_three_give_it_back() {
    let code = strong_code(1);
    let shares = CodeShare::split(&code).unwrap();
    assert_eq!(shares.len(), 3);
    for share in &shares {
        assert!(!share.is_classic());
        assert_eq!(share.to_bytes().len(), SHARE_BYTES_STRONG);
    }
    for (a, b) in [(0, 1), (0, 2), (1, 2), (2, 0)] {
        let back = CodeShare::combine(&[shares[a].clone(), shares[b].clone()]).unwrap();
        assert!(!back.is_classic());
        assert_eq!(back.as_bytes(), code.as_bytes());
    }
    assert!(CodeShare::combine(&shares[..1]).is_err(), "one share give nothing");
}

#[test]
fn the_shares_of_a_classic_code_still_have_16_bytes_and_combine() {
    let code = classic_code(0x42);
    let shares = CodeShare::split(&code).unwrap();
    for share in &shares {
        assert!(share.is_classic());
        assert_eq!(share.to_bytes().len(), SHARE_BYTES_CLASSIC);
    }
    let back = CodeShare::combine(&[shares[2].clone(), shares[0].clone()]).unwrap();
    assert!(back.is_classic());
    assert_eq!(back.as_bytes(), code.as_bytes());
}

#[test]
fn a_printed_share_of_a_new_code_has_52_symbols_and_reads_back_as_typed() {
    let code = strong_code(9);
    let shares = CodeShare::split(&code).unwrap();
    let text = shares[1].to_text();
    let (head, rest) = text.split_once('-').unwrap();
    assert_eq!(head, "S2");
    let (set, code_text) = rest.split_once('-').unwrap();
    assert_eq!(set.len(), 8, "the split's id: 8 hex digits");
    assert_eq!(symbols(code_text), 52, "{text:?}");
    // typed back in lower case, with spaces
    let typed = text.replace('-', " ").to_lowercase();
    let back = CodeShare::parse(&typed).expect("a typed share");
    assert_eq!(back, shares[1]);
    let other = CodeShare::parse(&shares[0].to_text()).unwrap();
    assert_eq!(CodeShare::combine(&[back, other]).unwrap().as_bytes(), code.as_bytes());
}

#[test]
fn a_printed_share_of_a_classic_code_has_26_symbols() {
    let shares = CodeShare::split(&classic_code(0x31)).unwrap();
    let text = shares[0].to_text();
    let (_, rest) = text.split_once('-').unwrap();
    let (_, code_text) = rest.split_once('-').unwrap();
    assert_eq!(symbols(code_text), 26, "{text:?}");
    assert_eq!(CodeShare::parse(&text).unwrap(), shares[0]);
}

#[test]
fn a_share_of_a_classic_code_and_one_of_a_new_code_never_combine() {
    let strong = CodeShare::split(&strong_code(3)).unwrap();
    let classic = CodeShare::split(&classic_code(0x55)).unwrap();
    assert!(CodeShare::combine(&[strong[0].clone(), classic[1].clone()]).is_err());
    assert!(CodeShare::combine(&[classic[0].clone(), strong[2].clone()]).is_err());
}

#[test]
fn the_bytes_of_a_share_have_one_of_the_two_lengths_and_no_other() {
    let strong = CodeShare::split(&strong_code(5)).unwrap().remove(0);
    let classic = CodeShare::split(&classic_code(6)).unwrap().remove(0);
    assert_eq!(CodeShare::from_bytes(&strong.to_bytes()).unwrap(), strong);
    assert_eq!(CodeShare::from_bytes(&classic.to_bytes()).unwrap(), classic);
    for len in [0usize, 1, 5, 20, 30, 36, 38, 39, 40, 100] {
        if len == SHARE_BYTES_CLASSIC || len == SHARE_BYTES_STRONG {
            continue;
        }
        let mut bytes = vec![1u8; len];
        if let Some(first) = bytes.first_mut() {
            *first = 1;
        }
        assert!(CodeShare::from_bytes(&bytes).is_err(), "{len} bytes");
    }
    // the number of a share is 1 to 3
    let mut bytes = strong.to_bytes().to_vec();
    bytes[0] = 4;
    assert!(CodeShare::from_bytes(&bytes).is_err());
}

#[test]
fn a_split_id_belongs_to_the_code_whatever_its_length() {
    let strong = strong_code(8);
    let shares = CodeShare::split(&strong).unwrap();
    assert!(shares.iter().all(|share| share.set_hex() == to_hex(&set_of(&strong)).to_ascii_uppercase()));
    assert_ne!(set_of(&strong), set_of(&classic_code(8)));
}
