use std::io::Cursor;

use super::*;
use crate::content::shared_test::noise;

const JPEG: &[u8] = include_bytes!("../../../compress/tests/fixtures/baseline.jpg");

/// The start of a file, with no limit on the time.
fn begun(bytes: &[u8], extension: Option<&str>, len: Option<u64>) -> (Start, Cursor<Vec<u8>>) {
    let mut source = Cursor::new(bytes.to_vec());
    let start = begin(&mut source, Compression::Unhurried, extension, len).unwrap();
    (start, source)
}

fn changed(bytes: &[u8]) -> Changed {
    match begun(bytes, Some("jpg"), Some(bytes.len() as u64)).0 {
        Start::Changed(changed) => changed,
        Start::AsItIs(_) => panic!("a photo is written in another way"),
    }
}

#[test]
fn a_photo_gets_smaller_and_comes_back() {
    let photo = changed(JPEG);
    assert!(photo.stream.len() < JPEG.len(), "{} of {}", photo.stream.len(), JPEG.len());
    assert_eq!((photo.size, photo.blake3), (JPEG.len() as u64, blake3_256(JPEG)));
    assert_eq!(photo.how.out_len, FileSize::new(photo.stream.len() as u64));
    let back = undo(&photo.how, &photo.stream, photo.size, "a.jpg").unwrap();
    assert_eq!(*back, JPEG);
}

/// Two may be changed at the same time. If the way back took a place while it had one, three files would wait for each other for ever.
#[test]
fn three_photos_at_a_time_come_through() {
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                let photo = changed(JPEG);
                assert_eq!(*undo(&photo.how, &photo.stream, photo.size, "a.jpg").unwrap(), JPEG);
            });
        }
    });
}

#[test]
fn the_start_of_another_file_is_not_lost() {
    for file in [Vec::new(), b"short".to_vec(), noise(1, 300_000), [b"%PDF-1.7 and no more".to_vec(), noise(2, 200_000)].concat()] {
        for len in [None, Some(file.len() as u64)] {
            let (start, mut rest) = begun(&file, None, len);
            let mut back = match start {
                Start::AsItIs(head) => head.to_vec(),
                Start::Changed(_) => panic!("{} bytes cannot be changed", file.len()),
            };
            rest.read_to_end(&mut back).unwrap();
            assert_eq!(back, file);
        }
    }
}

#[test]
fn a_photo_that_does_not_end_as_it_said_comes_through_as_it_is_or_whole() {
    // Its name and its length are wrong, because somebody writes into it at this moment.
    for len in [None, Some(10), Some(JPEG.len() as u64 * 3)] {
        let (start, mut rest) = begun(JPEG, Some("jpg"), len);
        match start {
            Start::AsItIs(head) => {
                let mut back = head.to_vec();
                rest.read_to_end(&mut back).unwrap();
                assert_eq!(back, JPEG);
            }
            Start::Changed(photo) => assert_eq!(*undo(&photo.how, &photo.stream, photo.size, "a.jpg").unwrap(), JPEG),
        }
    }
}

#[test]
fn a_stream_from_somebody_with_bad_intentions_is_refused() {
    let photo = changed(JPEG);
    let mut damaged = photo.stream.to_vec();
    let middle = damaged.len() / 2;
    damaged[middle] ^= 0x55;
    // It is refused, or it gives other bytes, which the hash of the file finds.
    if let Ok(other) = undo(&photo.how, &damaged, photo.size, "a.jpg") {
        assert_ne!(*other, JPEG);
    }
    for size in [0, 1, photo.size - 1, photo.size + 1] {
        assert!(undo(&photo.how, &photo.stream, size, "a.jpg").is_err(), "{size}");
    }
    let unknown = TransformRef {
        id: 0xfe01,
        out_len: photo.how.out_len,
        params: azlin_cbor::Value::Null,
    };
    let why = undo(&unknown, &photo.stream, photo.size, "a.jpg").unwrap_err();
    assert!(matches!(why, DriveError::Unsupported(_) | DriveError::Corrupt { .. }), "{why}");
}
