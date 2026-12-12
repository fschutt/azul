//! The sealed stream: the round trip at every size, and every way a stream is refused.

use crate::{
    entropy::{OsEntropy, Seeded},
    error::DropError,
    keys::{DropPublic, DropSecret},
    stream::{
        envelope_len, open_all, parse_word, peek, seal_all, Frame, StreamMeta, StreamOpener,
        StreamSealer, DEFAULT_CHUNK_LOG2, FLAG_DEFLATE, HEAD_LEN, MIN_CHUNK_LOG2, PEEK_LEN,
        WORD_LEN,
    },
    suite::SUITE_HYBRID_1024,
};

const ACCEPT: [u16; 1] = [SUITE_HYBRID_1024];

fn pair(seed: &[u8]) -> (DropSecret, DropPublic) {
    DropSecret::generate(&mut Seeded::new(seed)).unwrap()
}

fn meta() -> StreamMeta {
    StreamMeta::new(
        "postgres-shop@db1",
        1_765_300_000,
        "postgres",
        "pgdump",
        "pg_dump (PostgreSQL) 16.4",
        "db1",
    )
}

fn data(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i * 31 + i / 7) % 251) as u8)
        .collect()
}

/// The frames of a stream as (word, sealed) pairs, after the head and the envelope.
fn frames(stream: &[u8]) -> Vec<(usize, bool, Vec<u8>)> {
    let length = envelope_len(&stream[HEAD_LEN..HEAD_LEN + 2]).unwrap();
    let mut at = HEAD_LEN + 2 + length;
    let mut out = Vec::new();
    while at < stream.len() {
        let mut word = [0u8; WORD_LEN];
        word.copy_from_slice(&stream[at..at + WORD_LEN]);
        let (len, last) = parse_word(word);
        out.push((len, last, stream[at + WORD_LEN..at + WORD_LEN + len].to_vec()));
        at += WORD_LEN + len;
    }
    out
}

fn rebuild(stream: &[u8], frames: &[(usize, bool, Vec<u8>)]) -> Vec<u8> {
    let length = envelope_len(&stream[HEAD_LEN..HEAD_LEN + 2]).unwrap();
    let mut out = stream[..HEAD_LEN + 2 + length].to_vec();
    for (_, last, sealed) in frames {
        let mut word = (sealed.len() as u32).to_be_bytes();
        if *last {
            word[0] |= 0x80;
        }
        out.extend_from_slice(&word);
        out.extend_from_slice(sealed);
    }
    out
}

#[test]
fn a_stream_opens_to_its_data_at_every_size_with_and_without_deflate() {
    let (secret, public) = pair(b"stream-1");
    for deflate in [false, true] {
        for len in [0usize, 1, 4095, 4096, 4097, 20_000, 100_000] {
            let plain = data(len);
            let stream = seal_all(&public, &meta(), deflate, MIN_CHUNK_LOG2, &plain, &mut OsEntropy)
                .unwrap();
            let opened = open_all(&secret, &ACCEPT, &stream).unwrap();
            assert_eq!(opened.plain, plain, "deflate {deflate}, length {len}");
            assert_eq!(opened.trailer.bytes, len as u64);
            assert_eq!(opened.meta, meta());
        }
    }
}

#[test]
fn a_stream_of_the_default_chunk_size_has_one_frame_per_mebibyte_and_a_trailer() {
    let (secret, public) = pair(b"stream-2");
    let plain = data((1 << DEFAULT_CHUNK_LOG2) * 2 + 5);
    let stream = seal_all(&public, &meta(), false, DEFAULT_CHUNK_LOG2, &plain, &mut OsEntropy)
        .unwrap();
    let all = frames(&stream);
    assert_eq!(all.len(), 4, "three data frames and the trailer");
    assert!(all[3].1 && !all[0].1 && !all[1].1 && !all[2].1);
    assert_eq!(open_all(&secret, &ACCEPT, &stream).unwrap().plain, plain);
}

#[test]
fn the_same_seed_gives_the_same_bytes_and_another_seed_does_not() {
    let (_, public) = pair(b"stream-3");
    let plain = data(10_000);
    let a = seal_all(&public, &meta(), true, MIN_CHUNK_LOG2, &plain, &mut Seeded::new(b"x")).unwrap();
    let b = seal_all(&public, &meta(), true, MIN_CHUNK_LOG2, &plain, &mut Seeded::new(b"x")).unwrap();
    let c = seal_all(&public, &meta(), true, MIN_CHUNK_LOG2, &plain, &mut Seeded::new(b"y")).unwrap();
    assert_eq!(a, b);
    assert_ne!(a, c);
}

#[test]
fn the_plain_text_is_not_in_the_stream_and_deflate_makes_text_smaller() {
    let (_, public) = pair(b"stream-4");
    let plain = b"INSERT INTO t VALUES (1, 'hello hello hello hello hello');\n".repeat(2000);
    let sealed = seal_all(&public, &meta(), false, DEFAULT_CHUNK_LOG2, &plain, &mut OsEntropy).unwrap();
    let packed = seal_all(&public, &meta(), true, DEFAULT_CHUNK_LOG2, &plain, &mut OsEntropy).unwrap();
    assert!(!sealed.windows(16).any(|w| w == &plain[..16]), "no plain run in the stream");
    assert!(packed.len() * 4 < sealed.len(), "{} against {}", packed.len(), sealed.len());
}

#[test]
fn a_stream_that_ends_before_its_trailer_is_cut() {
    let (secret, public) = pair(b"stream-5");
    let stream = seal_all(&public, &meta(), false, MIN_CHUNK_LOG2, &data(20_000), &mut OsEntropy).unwrap();
    let mut all = frames(&stream);
    all.pop();
    assert_eq!(
        open_all(&secret, &ACCEPT, &rebuild(&stream, &all)).unwrap_err(),
        DropError::Truncated,
        "the last frame is missing"
    );
    assert_eq!(
        open_all(&secret, &ACCEPT, &stream[..stream.len() - 1]).unwrap_err(),
        DropError::Truncated,
        "one byte short"
    );
    assert_eq!(
        open_all(&secret, &ACCEPT, &stream[..HEAD_LEN + 5]).unwrap_err(),
        DropError::Truncated,
        "inside the envelope"
    );
}

#[test]
fn a_dropped_a_repeated_or_a_reordered_chunk_fails() {
    let (secret, public) = pair(b"stream-6");
    let stream = seal_all(&public, &meta(), false, MIN_CHUNK_LOG2, &data(20_000), &mut OsEntropy).unwrap();
    let all = frames(&stream);
    assert!(all.len() >= 5);
    let mut dropped = all.clone();
    dropped.remove(1);
    let mut repeated = all.clone();
    repeated.insert(1, all[0].clone());
    let mut swapped = all.clone();
    swapped.swap(1, 2);
    for (what, frames) in [("dropped", dropped), ("repeated", repeated), ("swapped", swapped)] {
        assert_eq!(
            open_all(&secret, &ACCEPT, &rebuild(&stream, &frames)).unwrap_err(),
            DropError::Auth,
            "{what}"
        );
    }
}

#[test]
fn a_changed_byte_anywhere_fails() {
    let (secret, public) = pair(b"stream-7");
    let stream = seal_all(&public, &meta(), true, MIN_CHUNK_LOG2, &data(9000), &mut OsEntropy).unwrap();
    for at in [0usize, 4, 5, 6, 7, 8, 12, HEAD_LEN + 2 + 200, stream.len() / 2, stream.len() - 1] {
        let mut bad = stream.clone();
        bad[at] ^= 0x01;
        assert!(open_all(&secret, &ACCEPT, &bad).is_err(), "byte {at}");
    }
}

#[test]
fn the_flags_and_the_chunk_size_are_bound_to_the_frames() {
    let (secret, public) = pair(b"stream-8");
    let stream = seal_all(&public, &meta(), false, MIN_CHUNK_LOG2, &data(9000), &mut OsEntropy).unwrap();
    let mut other = stream.clone();
    other[6] = MIN_CHUNK_LOG2 + 1;
    assert_eq!(open_all(&secret, &ACCEPT, &other).unwrap_err(), DropError::Auth);
    let mut flagged = stream.clone();
    flagged[5] = FLAG_DEFLATE;
    assert_eq!(open_all(&secret, &ACCEPT, &flagged).unwrap_err(), DropError::Auth);
    let mut unknown = stream.clone();
    unknown[5] = 0x80;
    assert_eq!(open_all(&secret, &ACCEPT, &unknown).unwrap_err(), DropError::UnknownFlags(0x80));
}

#[test]
fn another_key_does_not_open_and_says_so() {
    let (_, public) = pair(b"stream-9");
    let (other, _) = pair(b"stream-9b");
    let stream = seal_all(&public, &meta(), false, MIN_CHUNK_LOG2, &data(100), &mut OsEntropy).unwrap();
    assert_eq!(open_all(&other, &ACCEPT, &stream).unwrap_err(), DropError::WrongKey);
}

#[test]
fn a_suite_the_caller_did_not_list_is_refused() {
    let (secret, public) = pair(b"stream-10");
    let stream = seal_all(&public, &meta(), false, MIN_CHUNK_LOG2, &data(100), &mut OsEntropy).unwrap();
    assert_eq!(
        open_all(&secret, &[], &stream).unwrap_err(),
        DropError::Refused(SUITE_HYBRID_1024)
    );
}

#[test]
fn data_after_the_trailer_is_refused() {
    let (secret, public) = pair(b"stream-11");
    let stream = seal_all(&public, &meta(), false, MIN_CHUNK_LOG2, &data(100), &mut OsEntropy).unwrap();
    let mut more = stream.clone();
    more.extend_from_slice(&[0, 0, 0, 16]);
    more.extend_from_slice(&[0u8; 16]);
    assert_eq!(
        open_all(&secret, &ACCEPT, &more).unwrap_err(),
        DropError::BadRecord("data-after-end")
    );
    let mut opener = {
        let length = envelope_len(&stream[HEAD_LEN..HEAD_LEN + 2]).unwrap();
        StreamOpener::new(&secret, &ACCEPT, &stream[..HEAD_LEN], &stream[HEAD_LEN + 2..HEAD_LEN + 2 + length]).unwrap()
    };
    let mut out = Vec::new();
    for (_, last, sealed) in frames(&stream) {
        opener.open_frame(&sealed, last, &mut out).unwrap();
    }
    assert!(opener.end_of_input().is_ok());
    assert_eq!(
        opener.open_frame(&[0u8; 32], false, &mut out).unwrap_err(),
        DropError::BadRecord("data-after-end")
    );
}

#[test]
fn the_envelope_names_the_suite_and_the_key_and_a_peek_needs_no_secret() {
    let (_, public) = pair(b"stream-12");
    let stream = seal_all(&public, &meta(), true, MIN_CHUNK_LOG2, &data(100), &mut OsEntropy).unwrap();
    let seen = peek(&stream[..PEEK_LEN]).unwrap();
    assert_eq!(seen.suite, SUITE_HYBRID_1024);
    assert_eq!(seen.key_id, public.key_id());
    assert_eq!(seen.flags, FLAG_DEFLATE);
    assert_eq!(seen.chunk_log2, MIN_CHUNK_LOG2);
    assert_eq!(peek(&stream[..PEEK_LEN - 1]).unwrap_err(), DropError::Truncated);
    assert_eq!(peek(&[0u8; PEEK_LEN]).unwrap_err(), DropError::BadMagic);
    assert!(peek(b"AZX\x01\x01 a drop and not a stream, long enough to read").is_err());
}

#[test]
fn a_chunk_over_the_size_is_refused_and_the_size_is_held_in_range() {
    let (_, public) = pair(b"stream-13");
    let (mut sealer, _) = StreamSealer::start(&public, &meta(), false, 3, &mut OsEntropy).unwrap();
    assert_eq!(sealer.chunk_size(), 1 << MIN_CHUNK_LOG2, "a size below the least is raised");
    let too_big = vec![0u8; sealer.chunk_size() + 1];
    assert_eq!(
        sealer.seal_chunk(&too_big).unwrap_err(),
        DropError::TooLarge { max: 1 << MIN_CHUNK_LOG2 }
    );
    assert!(sealer.seal_chunk(&[]).unwrap().is_empty(), "an empty chunk is no frame");
    let (_, public) = pair(b"stream-13b");
    let (sealer, _) = StreamSealer::start(&public, &meta(), false, 60, &mut OsEntropy).unwrap();
    assert_eq!(sealer.chunk_size(), 1 << 24, "a size above the most is lowered");
}

#[test]
fn metadata_is_cut_and_cleaned_and_a_failing_random_source_seals_nothing() {
    let long = "x".repeat(1000);
    let m = StreamMeta::new(&long, 5, "pg\nsql", "k", "t\u{7}", "h");
    assert_eq!(m.set.chars().count(), 200);
    assert_eq!(m.engine, "pgsql");
    assert_eq!(m.tool, "t");
    let (_, public) = pair(b"stream-15");
    for budget in [0usize, 47, 48 + 31] {
        let mut ent = Seeded::failing_after(b"f", budget);
        assert_eq!(
            StreamSealer::start(&public, &m, false, MIN_CHUNK_LOG2, &mut ent).err(),
            Some(DropError::Entropy),
            "budget {budget}"
        );
    }
}

#[test]
fn a_frame_the_reader_is_given_is_capped_before_it_is_opened() {
    let (secret, public) = pair(b"stream-16");
    let stream = seal_all(&public, &meta(), false, MIN_CHUNK_LOG2, &data(100), &mut OsEntropy).unwrap();
    let length = envelope_len(&stream[HEAD_LEN..HEAD_LEN + 2]).unwrap();
    let mut opener = StreamOpener::new(&secret, &ACCEPT, &stream[..HEAD_LEN], &stream[HEAD_LEN + 2..HEAD_LEN + 2 + length]).unwrap();
    let max = opener.max_frame_len();
    let mut out = Vec::new();
    assert_eq!(
        opener.open_frame(&vec![0u8; max + 1], false, &mut out).unwrap_err(),
        DropError::TooLarge { max }
    );
    assert_eq!(envelope_len(&[0x7f, 0xff]).unwrap_err(), DropError::TooLarge { max: 16 * 1024 });
    assert_eq!(envelope_len(&[0, 3]).unwrap_err(), DropError::Truncated);
    let first = frames(&stream).remove(0);
    assert_eq!(
        opener.open_frame(&first.2, first.1, &mut out).unwrap(),
        Frame::Data(100)
    );
}
