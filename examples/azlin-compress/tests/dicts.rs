//! The shipped dictionaries: every one ever shipped is present, unchanged, under its id, and
//! small text files use their kind's dictionary when it wins.

mod common;

use azlin_compress::{
    decode, dict, encode, encode_member,
    segment::{Choice, Codec},
    Budget, Kind, Options,
};
use azul_crypto::hash::sha384;

/// Every dictionary ever shipped: id, kind, file, SHA-384 (`shasum -a 384 dicts/*.zdict`). A
/// line here is never changed or removed (segments written with it must stay decodable). The pins
/// were SHA-256 until the hash policy of the crypto audit (a pin is a public text: 192 bits).
const SHIPPED: &[(u16, Kind, &str, &str)] = &[
    (1, Kind::Json, "json-1.zdict", "7fa38309acad774352b10da88f574f4b93874f2a375bed1a516b9b252aa99c5a130e79842d56746dc77c0cb0b1c03175"),
    (2, Kind::Markup, "markup-1.zdict", "adcfae651f991e12302531f0806ecec1f05d731534d168d72e65abe158a819cbb5f732830c549a13d0b1dd2d46b6e2f4"),
    (3, Kind::Text, "text-1.zdict", "895aa8d1ec74ef555f8007c3b22a54526d4e53da72a2733de7bbd71bc4ebe9e9adc689b342f68ab95585caac31cef9c4"),
    (4, Kind::Code, "code-1.zdict", "d196b138d2d76eb083b38dc379da6a24264b4b5d1ddd49c2e8f51eac82e659315d444b9e268894a66839e1f1a3a43121"),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn every_dictionary_ever_shipped_is_there_unchanged() {
    for (id, kind, name, sha384_hex) in SHIPPED {
        let d = dict::by_id(*id).unwrap_or_else(|| panic!("dictionary {id} is missing"));
        assert_eq!((d.kind, d.name), (*kind, *name), "dictionary {id}");
        assert_eq!(hex(&sha384(d.bytes)), *sha384_hex, "dictionary {id} changed");
    }
    // Ids are unique; nothing ships that is not pinned above.
    let mut ids: Vec<u16> = dict::all().iter().map(|d| d.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), dict::all().len());
    assert_eq!(dict::all().len(), SHIPPED.len(), "a new dictionary needs its line in SHIPPED");
}

#[test]
fn csv_and_binary_have_no_dictionary_and_text_kinds_have_one() {
    assert_eq!(dict::for_kind(Kind::Json), Some(1));
    assert_eq!(dict::for_kind(Kind::Markup), Some(2));
    assert_eq!(dict::for_kind(Kind::Text), Some(3));
    assert_eq!(dict::for_kind(Kind::Code), Some(4));
    assert_eq!(dict::for_kind(Kind::Csv), None);
    assert_eq!(dict::for_kind(Kind::Binary), None);
}

#[test]
fn a_small_json_file_is_compressed_with_the_json_dictionary() {
    let input = common::settings_json();
    let options = Options {
        limits: azlin_compress::Limits {
            codec_time: Budget::UNLIMITED,
            ..Default::default()
        },
        ..Options::upload()
    };
    let with = encode(&input, &options).unwrap();
    assert_eq!(with.report.kind, Kind::Json);
    assert!(matches!(with.report.codec.first_choice, Some(Choice::ZstdDict(1, _))), "{:?}", with.report);
    assert_eq!(&decode(&with.bytes, &options).unwrap()[..], &input[..]);

    let without = encode(
        &input,
        &Options {
            dictionaries: false,
            ..options.clone()
        },
    )
    .unwrap();
    assert!(with.bytes.len() < without.bytes.len(), "{} vs {}", with.bytes.len(), without.bytes.len());

    let member = encode_member(&input, &options).unwrap();
    assert_eq!(member.codec, Codec::ZstdDict.byte());
    assert_eq!(&member.data[..2], &1u16.to_le_bytes());
}

#[test]
fn large_files_do_not_try_the_dictionary() {
    let mut rng = common::Rng::new(30);
    let input = common::json(&mut rng, 20_000);
    assert!(input.len() as u64 > azlin_compress::segment::DICTIONARY_MAX_LEN);
    let report = encode(&input, &Options::upload()).unwrap().report;
    assert!(!matches!(report.codec.first_choice, Some(Choice::ZstdDict(..))), "{report:?}");
}

/// A record of a few dozen bytes: plain zstd's frame costs more than it saves there, so the
/// trial fails, yet a dictionary (the kind's shipped one or brotli's built-in one) still makes
/// it smaller. The trial must not stop a small text file before the dictionaries are tried.
#[test]
fn a_tiny_json_record_plain_zstd_cannot_shrink_still_gets_a_dictionary() {
    let input = br#"{"id": 7, "name": "user7", "active": true, "score": 412, "tags": ["a", "b"]}"#;
    let plain = zstd::bulk::compress(input, 1).unwrap();
    assert!(plain.len() * 100 > input.len() * 95, "plain zstd saves 5 % here: {} of {}", plain.len(), input.len());
    let options = Options {
        limits: azlin_compress::Limits {
            codec_time: Budget::UNLIMITED,
            ..Default::default()
        },
        ..Options::upload()
    };
    let member = encode_member(input, &options).unwrap();
    assert!(
        member.codec == Codec::ZstdDict.byte() || member.codec == Codec::Brotli.byte(),
        "codec {}",
        member.codec
    );
    assert!(member.data.len() < input.len(), "{} of {}", member.data.len(), input.len());
    let report = encode(input, &options).unwrap().report;
    assert!(
        matches!(report.codec.first_choice, Some(Choice::ZstdDict(1, _) | Choice::Brotli(_))),
        "{report:?}"
    );
}
