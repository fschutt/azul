//! A program that was built without the feature `pictures` (`default-features = false`): it knows the mark of a file
//! whose pictures or deflate streams were rewritten and says that it cannot open it. It never calls such a file
//! damaged, because the file is whole and AzDrive opens it. Of its own it writes none.
//!
//!     cargo test -p azlin-compress --no-default-features

use azlin_compress::{container::read_header, TransformId};

fn golden(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The files of `tests/golden` that hold a transform, and which one.
const REWRITTEN: [(&str, TransformId); 5] = [
    ("v1-jpeg", TransformId::Jpeg),
    ("v1-gzip", TransformId::Containers),
    ("v1-png", TransformId::Containers),
    ("v1-docx", TransformId::Containers),
    ("v1-pdf", TransformId::Containers),
];

#[test]
fn every_program_knows_the_mark_of_a_rewritten_file() {
    for (name, transform) in REWRITTEN {
        let bytes = golden(&format!("{name}.azc1"));
        assert_eq!(read_header(&mut &bytes[..]).unwrap().transform, transform, "{name}");
    }
}

#[cfg(not(feature = "pictures"))]
mod without_pictures {
    use azlin_compress::{
        container::read_header, decode, decode_member, encode, encode_member, plan,
        transform::{self, Forward},
        Error, Kind, Limits, Options, TransformId, MEMBER_CONTAINER,
    };

    use super::{golden, REWRITTEN};

    fn cannot_open(name: &str, answer: Result<(), Error>) {
        let error = answer.expect_err(name);
        assert!(matches!(error, Error::Unsupported(_)), "{name}: {error:?}");
        let sentence = error.to_string();
        assert!(sentence.starts_with("this program cannot open it: "), "{name}: {sentence}");
        assert!(!sentence.contains("damaged"), "{name}: {sentence}");
    }

    #[test]
    fn a_rewritten_file_is_known_and_said_to_be_one_this_program_cannot_open() {
        let limits = Limits::default();
        for (name, transform) in REWRITTEN {
            let bytes = golden(&format!("{name}.azc1"));
            cannot_open(name, decode(&bytes, &Options::default()).map(drop));
            cannot_open(
                name,
                transform::inverse_guarded(transform, &bytes, &mut Vec::new(), &limits, 1, None).map(drop),
            );
        }
        let record = golden("v1-member-jpeg.member");
        assert_eq!(record[0], MEMBER_CONTAINER);
        let len = golden("v1-member-jpeg.orig").len();
        cannot_open(
            "v1-member-jpeg",
            decode_member(record[0], &record[1..], len, &Options::default()).map(drop),
        );
    }

    #[test]
    fn every_other_file_opens_as_before() {
        for name in ["v1-stored", "v1-zstd", "v1-brotli", "v1-dictionary"] {
            let decoded = decode(&golden(&format!("{name}.azc1")), &Options::default()).unwrap();
            assert!(decoded[..] == golden(&format!("{name}.orig"))[..], "{name}");
        }
        let record = golden("v1-member-dictionary.member");
        let original = golden("v1-member-dictionary.orig");
        let decoded = decode_member(record[0], &record[1..], original.len(), &Options::default()).unwrap();
        assert!(decoded[..] == original[..]);
    }

    #[test]
    fn no_file_is_written_that_this_program_could_not_open() {
        for (name, _) in REWRITTEN {
            let original = golden(&format!("{name}.orig"));
            for options in [Options::upload(), Options::idle()] {
                assert_eq!(plan(&original, original.len() as u64, &options).transform, None, "{name}");
                let encoded = encode(&original, &options).unwrap();
                assert_eq!(encoded.report.transform, TransformId::None, "{name}");
                assert_eq!(read_header(&mut &encoded.bytes[..]).unwrap().transform, TransformId::None);
                assert!(decode(&encoded.bytes, &options).unwrap()[..] == original[..], "{name}");

                let member = encode_member(&original, &options).unwrap();
                assert_ne!(member.codec, MEMBER_CONTAINER, "{name}");
                let back = decode_member(member.codec, &member.data, original.len(), &options).unwrap();
                assert!(back[..] == original[..], "{name}");
            }
        }
        let photo = golden("v1-jpeg.orig");
        assert!(matches!(
            transform::forward(&photo, Kind::Jpeg, &Options::idle()),
            Forward::NotApplied(_)
        ));
    }
}
