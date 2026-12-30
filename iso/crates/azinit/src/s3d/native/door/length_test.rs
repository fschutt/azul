use super::*;

const EACH: u64 = 300;

fn row() -> Measure {
    Measure::new(BodyLength::Frames { each: EACH })
}

/// Documents of these lengths, each with its length in front.
fn documents(lengths: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for length in lengths {
        bytes.extend(length.to_be_bytes());
        bytes.extend(vec![9; *length as usize]);
    }
    bytes
}

/// The network cuts the row wherever it likes, also in the middle of a length.
#[test]
fn a_row_is_followed_however_it_is_cut() {
    let bytes = documents(&[0, 1, 300, 17, 0]);
    for size in 1..=bytes.len() {
        let mut measure = row();
        let mut came = 0;
        for piece in bytes.chunks(size) {
            measure.piece(piece).unwrap();
            came += piece.len();
            let between = [0, 4, 9, 313, 334, 338].contains(&came);
            assert_eq!(measure.owes_nothing(), between, "{size}: {came}");
            assert_eq!(measure.end().is_ok(), between, "{size}: {came}");
        }
        assert_eq!(measure.end(), Ok(()));
    }
}

/// A row has more bytes than one of its documents may have, and that is no fault.
#[test]
fn a_row_goes_on_for_as_long_as_it_likes() {
    let mut measure = row();
    for _ in 0..10_000 {
        measure.piece(&documents(&[300])).unwrap();
    }
    assert_eq!(measure.end(), Ok(()));
}

#[test]
fn a_document_that_is_too_long_is_refused_at_its_length() {
    let mut measure = row();
    measure.piece(&documents(&[300])).unwrap();
    let too_long = Bad::TooLong {
        bytes: 301,
        most: EACH,
    };
    assert_eq!(measure.piece(&301u32.to_be_bytes()), Err(too_long));
}

#[test]
fn half_a_document_at_the_end_is_none() {
    for cut in [1, 3, 4, 5, 303] {
        let mut measure = row();
        measure.piece(&documents(&[300])[..cut]).unwrap();
        assert_eq!(measure.end(), Err(Bad::CutOff), "{cut}");
    }
}

#[test]
fn every_other_body_is_as_long_as_its_header_says() {
    let run = |length: BodyLength, pieces: &[usize]| {
        let mut measure = Measure::new(length);
        for bytes in pieces {
            assert!(!measure.owes_nothing());
            measure.piece(&vec![0; *bytes])?;
        }
        measure.end()
    };
    let too_long = |bytes, most| Err(Bad::TooLong { bytes, most });
    assert_eq!(run(BodyLength::Exactly(10), &[4, 6]), Ok(()));
    assert_eq!(run(BodyLength::Exactly(10), &[4, 5]), Err(Bad::CutOff));
    assert_eq!(run(BodyLength::Exactly(10), &[4, 7, 90]), too_long(11, 10));
    assert_eq!(run(BodyLength::UpTo(10), &[3]), Ok(()));
    assert_eq!(run(BodyLength::UpTo(10), &[]), Err(Bad::Body));
    assert_eq!(run(BodyLength::UpTo(10), &[11]), too_long(11, 10));
    assert_eq!(run(BodyLength::None, &[]), Ok(()));
    assert_eq!(run(BodyLength::None, &[1]), Err(Bad::Body));
}
