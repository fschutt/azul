use azlin_cbor::Value;
use azlin_compress::{
    segment::{Segment, SegmentEncoder},
    transform::{forward, Forward},
    Kind, Options,
};

use super::*;

const PHOTO: &[u8] = include_bytes!("../../compress/tests/fixtures/baseline.jpg");

fn length(bytes: &[u8]) -> ChunkLen {
    ChunkLen::from_len(bytes.len()).unwrap()
}

/// The pieces of a photo as a drive stores them, and how they were made.
fn stored_photo() -> (Vec<u8>, TransformRef) {
    let Forward::Applied(made) = forward(PHOTO, Kind::Jpeg, &Options::upload()) else {
        panic!("the photo has a smaller form")
    };
    let (id, version) = made.id.bytes();
    let transform = TransformRef {
        id: u16::from_be_bytes([id, version]),
        out_len: FileSize::new(made.bytes.len() as u64),
        params: Value::Null,
    };
    (made.bytes.to_vec(), transform)
}

#[test]
fn a_piece_comes_back_from_each_codec() {
    let text = "a line that is there many times\n"
        .repeat(2000)
        .into_bytes();
    let unpacker = Unpacker::default();
    let mut codecs = Vec::new();
    // zstd for data, brotli or zstd for text: the encoder chooses.
    for kind in [Kind::Text, Kind::Binary] {
        let mut encoder = SegmentEncoder::new(kind, Some(text.len() as u64), &Options::idle());
        let Segment::Compressed { codec, data } = encoder.encode(&text).unwrap() else {
            panic!("a repeated line gets smaller")
        };
        let codec = Codec::from_byte(codec.byte()).unwrap();
        codecs.push(codec);
        let plain = unpacker.decompress(codec, &data, length(&text)).unwrap();
        assert!(*plain == text, "{codec:?}");
        assert!(
            unpacker
                .decompress(codec, &data, length(&text[1..]))
                .is_err(),
            "a piece with more bytes than the list says"
        );
        assert_eq!(
            unpacker
                .decompress(codec, &data[..data.len() / 2], length(&text))
                .unwrap_err(),
            CodecError::Damaged
        );
    }
    assert!(!codecs.contains(&Codec::Stored));
    let stored = unpacker.decompress(Codec::Stored, &text, length(&text));
    assert!(*stored.unwrap() == text);
}

#[test]
fn a_photo_comes_back_as_it_was() {
    let (pieces, transform) = stored_photo();
    let unpacker = Unpacker::default();
    let size = FileSize::new(PHOTO.len() as u64);
    assert!(pieces.len() < PHOTO.len());
    assert!(*unpacker.undo(&transform, &pieces, size).unwrap() == PHOTO);
}

#[test]
fn a_photo_with_changed_pieces_or_another_size_is_refused() {
    let (pieces, transform) = stored_photo();
    let unpacker = Unpacker::default();
    let size = |more: isize| FileSize::new(PHOTO.len().checked_add_signed(more).unwrap() as u64);
    for wrong in [-1, 1] {
        assert_eq!(
            unpacker.undo(&transform, &pieces, size(wrong)),
            Err(Unreadable::Changed)
        );
    }
    let half = &pieces[..pieces.len() / 2];
    assert_eq!(
        unpacker.undo(&transform, half, size(0)),
        Err(Unreadable::Changed)
    );
    let newer = TransformRef {
        id: transform.id + 1,
        ..transform
    };
    assert_eq!(
        unpacker.undo(&newer, &pieces, size(0)),
        Err(Unreadable::NotInThisProgram)
    );
}
