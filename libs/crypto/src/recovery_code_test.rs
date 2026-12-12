//! The text of a 256-bit recovery code. The known answers come from an independent encoder: the
//! code as one big number, shifted left by four bits, cut into 52 pieces of five bits and mapped
//! to the Crockford alphabet `0123456789ABCDEFGHJKMNPQRSTVWXYZ`.

use super::*;

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn counting() -> [u8; CODE_BYTES] {
    let mut code = [0u8; CODE_BYTES];
    for (index, byte) in code.iter_mut().enumerate() {
        *byte = index as u8;
    }
    code
}

fn stepping() -> [u8; CODE_BYTES] {
    let mut code = [0u8; CODE_BYTES];
    for (index, byte) in code.iter_mut().enumerate() {
        *byte = ((index * 7 + 3) % 256) as u8;
    }
    code
}

/// The independent encoder: a string of 260 bits, cut by five.
fn encode_by_bits(code: &[u8; CODE_BYTES]) -> String {
    let mut bits = String::new();
    for byte in code {
        bits.push_str(&format!("{byte:08b}"));
    }
    bits.push_str("0000");
    let symbols: Vec<char> = bits
        .as_bytes()
        .chunks(5)
        .map(|chunk| {
            let value = chunk.iter().fold(0usize, |acc, bit| acc * 2 + usize::from(*bit - b'0'));
            char::from(ALPHABET[value])
        })
        .collect();
    symbols.chunks(4).map(|group| group.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

#[test]
fn the_text_of_known_codes_is_fixed() {
    assert_eq!(&**code_to_text(&[0u8; CODE_BYTES]), "0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000");
    assert_eq!(&**code_to_text(&[0xFFu8; CODE_BYTES]), "ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZG");
    assert_eq!(&**code_to_text(&counting()), "000G-40R4-0M30-E209-185G-R38E-1W81-24GK-2GAH-C5RR-34D1-P70X-3RFG");
    assert_eq!(&**code_to_text(&stepping()), "0C51-260Z-4RPK-8ET2-9585-EQK5-DHSQ-N0C8-HYB9-V95B-PAWW-1HYE-TQE0");
    // The first bit and the last bit of the code.
    let mut last = [0u8; CODE_BYTES];
    last[CODE_BYTES - 1] = 1;
    assert_eq!(&**code_to_text(&last), "0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-000G");
    let mut first = [0u8; CODE_BYTES];
    first[0] = 0x80;
    assert_eq!(&**code_to_text(&first), "G000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000");
}

#[test]
fn the_text_is_what_the_independent_encoder_gives_and_reads_back() {
    // A fixed sequence of 64 codes from a linear congruential generator.
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    for _ in 0..64 {
        let mut code = [0u8; CODE_BYTES];
        for byte in code.iter_mut() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *byte = (state >> 56) as u8;
        }
        let text = code_to_text(&code);
        assert_eq!(&**text, encode_by_bits(&code));
        assert_eq!(text.len(), CODE_SYMBOLS + CODE_SYMBOLS / GROUP_SYMBOLS - 1);
        assert_eq!(code_from_text(&text).expect("reads back").expose(), &code);
    }
}

#[test]
fn a_person_may_type_it_in_any_way() {
    let code = counting();
    let text = code_to_text(&code);
    let typed = text.to_lowercase().replace('-', " ");
    assert_eq!(code_from_text(&typed).expect("lower case, spaces").expose(), &code);
    let tight = text.replace('-', "");
    assert_eq!(code_from_text(&tight).expect("no hyphens").expose(), &code);
    // O is 0, I and L are 1.
    assert_eq!(code_from_text(&"O".repeat(CODE_SYMBOLS)).expect("zeros").expose(), &[0u8; CODE_BYTES]);
    let mut one = [0u8; CODE_BYTES];
    one[CODE_BYTES - 1] = 1;
    let ones = format!("{}{}", "0".repeat(CODE_SYMBOLS - 1), "G");
    assert_eq!(code_from_text(&ones).expect("a one bit").expose(), &one);
    // The last symbol stays 0 here: it may only be 0 or G, the rest of its bits are padding.
    let with_one = |symbol: &str| format!("{}0", symbol.repeat(CODE_SYMBOLS - 1));
    let digit_one = code_from_text(&with_one("1")).expect("reads");
    for variant in ["i", "l", "I", "L"] {
        assert_eq!(code_from_text(&with_one(variant)).expect("reads").expose(), digit_one.expose());
    }
}

#[test]
fn a_wrong_text_is_an_error_with_its_own_word() {
    let zeros = |n: usize| "0".repeat(n);
    assert_eq!(code_from_text(&zeros(51)).err(), Some(CryptoError::Malformed("code-length")));
    assert_eq!(code_from_text(&zeros(53)).err(), Some(CryptoError::Malformed("code-length")));
    assert_eq!(code_from_text("").err(), Some(CryptoError::Malformed("code-length")));
    // U is no symbol, and neither is a letter outside the alphabet or a character outside ASCII.
    for bad in ["U", "u", "\u{e9}", "#", "\u{660}"] {
        assert_eq!(code_from_text(&format!("{}{}", zeros(51), bad)).err(), Some(CryptoError::Malformed("code-character")), "{bad:?}");
    }
    // The last symbol holds one bit of the code and four padding bits: H is 17, Z is 31.
    assert_eq!(code_from_text(&format!("{}H", zeros(51))).err(), Some(CryptoError::Malformed("code-padding")));
    assert_eq!(code_from_text(&format!("{}Z", zeros(51))).err(), Some(CryptoError::Malformed("code-padding")));
    assert!(code_from_text(&format!("{}G", zeros(51))).is_ok());
}

#[test]
fn a_text_over_the_cap_is_refused_before_it_is_read() {
    let long = " ".repeat(TEXT_MAX + 1);
    assert_eq!(code_from_text(&long).err(), Some(CryptoError::TooLarge { what: "code-text", len: TEXT_MAX + 1, max: TEXT_MAX }));
    // At the cap the text is read: 52 symbols with spaces up to the limit.
    let text = code_to_text(&counting());
    let padded = format!("{}{}", &**text, " ".repeat(TEXT_MAX - text.len()));
    assert_eq!(padded.len(), TEXT_MAX);
    assert!(code_from_text(&padded).is_ok());
}
