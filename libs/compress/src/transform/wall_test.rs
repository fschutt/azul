use std::path::PathBuf;

use azul_crypto::hash::blake3_256;

use super::{
    super::{
        inverse_guarded,
        marker::{Entered, Marker},
        records,
    },
    *,
};
use crate::{container, decode, segment::decode_segment};

/// A record stream whose decoder panics, and which no other test uses: a content that has stopped
/// the decoder is remembered by the whole process.
fn poison(mark: u8) -> Vec<u8> {
    vec![records::TAG_LITERAL, 3, 0, 0, 0, b'a', b'b', mark, 0xEE]
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azlin-wall-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn guarded(stream: &[u8], dir: Option<&std::path::Path>) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    inverse_guarded(
        TransformId::Jpeg,
        stream,
        &mut out,
        &Limits::default(),
        1,
        dir,
    )
    .map(|_| out)
}

fn literal(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![records::TAG_LITERAL];
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

/// F-01: a member of a drive writes a stream that makes a decoder panic. It is a damaged file, the
/// next file is read as ever, and the stream is not decoded a second time.
#[test]
fn a_stream_that_makes_the_decoder_panic_is_a_damaged_file() {
    let stream = poison(1);
    match guarded(&stream, None) {
        Err(Error::Damaged(why)) => assert!(why.contains("records.rs:"), "{why}"),
        other => panic!("{other:?}"),
    }
    match guarded(&stream, None) {
        Err(Error::Damaged(why)) => assert!(why.contains("before"), "{why}"),
        other => panic!("decoded again: {other:?}"),
    }
    let mut good = literal(b"another file");
    good.push(records::TAG_END);
    assert_eq!(guarded(&good, None).unwrap(), b"another file");
}

/// A panic is a verdict: the record says that all tries are over, so the next start of the program
/// refuses the stream and does not lose memory to it again. Other decoders than these may try it.
#[test]
fn the_next_start_of_the_program_knows_the_stream() {
    let (dir, stream) = (folder("record"), poison(2));
    assert!(guarded(&stream, Some(&dir)).is_err());
    let hash: String = blake3_256(&stream)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let record = std::fs::read_to_string(dir.join(format!("{hash}.decoding"))).unwrap();
    assert_eq!(record.trim(), format!("decoding 3 by {}", crate::transform::marker::DECODERS));
    assert!(matches!(
        Marker::enter_decoding(&dir, &stream),
        Entered::Left
    ));
    std::fs::write(dir.join(format!("{hash}.decoding")), "decoding 3 by 0\n").unwrap();
    assert!(matches!(
        Marker::enter_decoding(&dir, &stream),
        Entered::Clear(_)
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same bytes inside a container (a pack member): `decode` and `decode_to` run the same decoder.
#[test]
fn a_container_that_makes_the_decoder_panic_is_a_damaged_file() {
    let stream = poison(3);
    let mut bytes = container::MAGIC.to_vec();
    bytes.extend_from_slice(&[
        container::FORMAT_VERSION,
        0,
        super::super::TRANSFORM_JPEG,
        super::super::JPEG_VERSION,
    ]);
    bytes.extend_from_slice(&(1u32 << 20).to_le_bytes());
    bytes.extend_from_slice(&0u16.to_le_bytes());
    assert_eq!(
        container::read_header(&mut &bytes[..]).unwrap().transform,
        TransformId::Jpeg,
        "the header of this test is a real one"
    );
    let len = u32::try_from(stream.len()).unwrap().to_le_bytes();
    bytes.push(0);
    bytes.extend_from_slice(&len);
    bytes.extend_from_slice(&len);
    bytes.extend_from_slice(&stream);
    let options = Options::default();
    for expected in ["records.rs:", "before"] {
        match decode(&bytes, &options) {
            Err(Error::Damaged(why)) => assert!(why.contains(expected), "{why}"),
            other => panic!("{other:?}"),
        }
    }
    let mut out = Vec::new();
    assert!(matches!(
        container::decode_to(&bytes[..], &mut out, &options),
        Err(Error::Damaged(_))
    ));
}

/// What goes over the wall in pieces is the file, at every size around a piece.
#[test]
fn files_of_every_size_come_over_the_wall_whole() {
    // The pieces have 4, 16, 64 and then 256 KiB: every size around the end of one.
    let ends = [
        FIRST_PIECE,
        5 * FIRST_PIECE,
        21 * FIRST_PIECE,
        21 * FIRST_PIECE + PIECE,
    ];
    let around = ends.iter().flat_map(|end| [end - 1, *end, end + 1]);
    for len in around.chain([0, 1, 3 * PIECE + 7]) {
        let file: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
        let mut stream = Vec::new();
        for part in file.chunks(100_000) {
            stream.extend_from_slice(&literal(part));
        }
        stream.push(records::TAG_END);
        assert!(guarded(&stream, None).unwrap() == file, "{len} bytes");
        stream.push(0);
        assert!(
            guarded(&stream, None).is_err(),
            "a byte too many after {len}"
        );
    }
}

struct Full(usize);

impl Write for Full {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.0 < buf.len() {
            return Err(io::Error::other("the disk is full"));
        }
        self.0 -= buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The caller's own errors stay its own: neither says anything about the content.
#[test]
fn an_error_of_the_caller_is_told_as_it_is() {
    let mut stream = Vec::new();
    for _ in 0..40 {
        stream.extend_from_slice(&literal(&[7u8; 100_000]));
    }
    stream.push(records::TAG_END);
    let limits = Limits::default();
    let result = inverse_contained(
        TransformId::Jpeg,
        &mut &stream[..],
        &mut Full(1_000_000),
        &limits,
        1,
    );
    assert_eq!(result, Ok(Err(Error::Io(String::from("the disk is full")))));

    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("the network is gone"))
        }
    }
    let result = inverse_contained(TransformId::Jpeg, &mut Broken, &mut Vec::new(), &limits, 1);
    assert!(matches!(result, Ok(Err(_))), "{result:?}");
}

/// Too many stopped decoders are the state of this program, not damage of the next file.
#[test]
fn a_full_house_does_not_call_a_file_damaged() {
    assert!(matches!(error_of(Fault::Full), Error::Io(_)));
    assert!(matches!(
        error_of(Fault::Panicked(String::from("x.rs:1"))),
        Error::Damaged(_)
    ));
}

#[test]
fn brotli_comes_over_the_wall() {
    let text = b"a text a text a text a text a text a text".repeat(50);
    let mut stream = Vec::new();
    {
        let mut writer = brotli::CompressorWriter::new(&mut stream, 4096, 5, 16);
        writer.write_all(&text).unwrap();
    }
    assert_eq!(*decode_segment(2, &stream, text.len()).unwrap(), text);
    stream.truncate(stream.len() / 2);
    assert!(matches!(
        decode_segment(2, &stream, text.len()),
        Err(Error::Damaged(_))
    ));
}
