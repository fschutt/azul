//! Films in fragments, and films that say what cannot be. The films with a table (`stbl`) are
//! tested in `demux`.

use std::io::Cursor;

use super::{read_film, Film};
use crate::desktop::extra::byte_source::Wait;
use crate::desktop::extra::video_codec::demux::{
    demux_mp4_h264,
    demux_tests::{access_unit, content_of, twelve_frames, with_number},
    H264Index,
};

/// A box: its length, its name, its content.
fn a_box(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
    [&(content.len() as u32 + 8).to_be_bytes()[..], name, content].concat()
}

fn numbers(numbers: &[u32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_be_bytes()).collect()
}

/// A fragment (`moof`) with one `traf`: the content of its `tfhd` and of its `trun`s.
fn fragment(tfhd: &[u32], runs: &[&[u32]]) -> Vec<u8> {
    let runs = runs
        .iter()
        .flat_map(|run| a_box(b"trun", &numbers(run)))
        .collect::<Vec<u8>>();
    let traf = a_box(b"traf", &[a_box(b"tfhd", &numbers(tfhd)), runs].concat());
    a_box(b"moof", &[a_box(b"mfhd", &numbers(&[0, 1])), traf].concat())
}

fn film(file: &[u8]) -> Result<Film, String> {
    read_film(Cursor::new(file), file.len() as u64)
}

fn why(file: &[u8]) -> String {
    film(file)
        .map(|film| film.samples.len())
        .expect_err("refused")
}

/// An access unit as it stands in an MP4: a length in front of each of its parts. Of the
/// encoder's `access_unit` only the picture, the parameter sets are in the index.
fn picture(n: u8) -> Vec<u8> {
    vec![0, 0, 0, 5, 0x41, 0x9a, 0x02, n, n]
}

/// A film that goes on in two fragments. The first has two runs and says where its pictures are,
/// the second says how long each of its pictures is.
///
/// Mutation: every picture of a fragment read from its beginning, as the crate mp4 did.
#[test]
fn the_pictures_of_a_fragment_are_found_one_behind_the_other() {
    let start = twelve_frames();
    let timescale = film(&start).expect("a film").timescale;
    let tick = timescale / 25;
    // default-base-is-moof, a duration and a size for all; the pictures begin behind the box
    let tfhd = [0x02_0018, 1, tick, 9];
    // 0x05: an offset, and flags for the first picture alone (it is a keyframe)
    let one = |offset: u32| fragment(&tfhd, &[&[0x05, 2, offset, 0], &[0x400, 1, 0x0001_0000]]);
    let first = one(one(0).len() as u32 + 8);
    // 0x601: an offset, a size and flags for each; the offset counts from the file's fragment
    let two = |offset: u32| {
        fragment(
            &[0x02_0008, 1, tick],
            &[&[0x601, 2, offset, 9, 0x0001_0000, 9, 0x0001_0000]],
        )
    };
    let second = two(two(0).len() as u32 + 8);
    let file = [
        start,
        first,
        a_box(b"mdat", &[picture(12), picture(13), picture(14)].concat()),
        second,
        a_box(b"mdat", &[picture(15), picture(16)].concat()),
    ]
    .concat();

    let index = H264Index::read(Cursor::new(&file[..]), file.len() as u64).expect("a film");
    assert_eq!(
        index.samples.len(),
        17,
        "the 12 of the index and the 5 of the fragments"
    );
    for i in 12..17_u8 {
        let sample = index.samples[usize::from(i)];
        assert!(
            (sample.pts_ms - 40.0 * f64::from(i)).abs() < 0.01,
            "picture {i} at {}",
            sample.pts_ms
        );
        // a run without flags of its own for the second picture: nothing says that it needs others
        assert_eq!(sample.is_keyframe, i < 14, "picture {i}");
        let chunk = index
            .chunk(&&file[..], usize::from(i), Wait::Yes)
            .expect("its bytes are here");
        assert!(
            chunk.annexb.ends_with(&access_unit(false, i)),
            "picture {i}: {:?}",
            chunk.annexb
        );
    }
    assert_eq!(demux_mp4_h264(&file).map(|film| film.chunks.len()), Ok(17));

    // cut off inside the second fragment, as a recording is when the power goes
    let cut = file.len() - 40 - 26;
    assert_eq!(film(&file[..cut]).map(|film| film.samples.len()), Ok(15));
}

/// 50,000 fragments with one picture each. The crate mp4 walked through all of them for each
/// picture (2.5 billion steps, several times).
///
/// Mutation: a picture looked for from the first fragment on.
#[test]
fn a_film_in_many_fragments_is_walked_through_once() {
    let one = [
        fragment(&[0x02_0010, 1, 9], &[&[0x01, 1, 0]]),
        a_box(b"mdat", &picture(1)),
    ]
    .concat();
    let file = [twelve_frames(), one.repeat(50_000)].concat();
    let samples = film(&file).expect("a film").samples;
    assert_eq!(samples.len(), 50_012);
    assert!(samples[12..]
        .windows(2)
        .all(|pair| pair[1].offset - pair[0].offset == one.len() as u64));
}

/// A fragment of 40 bytes names 4 billion pictures and has no field for any of them, so nothing
/// in it is too short. The crate mp4 counted through them all.
///
/// Mutation: the pictures of a run not compared with the length of the file.
#[test]
fn a_run_of_billions_of_pictures_without_a_field_is_refused() {
    let refused = |fragments: &[Vec<u8>]| why(&[twelve_frames(), fragments.concat()].concat());
    let run = |count: u32| fragment(&[0x10, 1, 1], &[&[0, count]]);
    let billions = refused(&[run(u32::MAX)]);
    assert!(billions.contains("names 4294967295 pictures"), "{billions}");
    // a little in each fragment, and of a track that is not even shown
    let some = twelve_frames().len() as u32 / 8;
    let other = fragment(&[0x10, 7, 1], &[&[0, some]]);
    let together = refused(&[other.clone(), other.clone(), other]);
    assert!(
        together.contains(&format!("names {} pictures", 3 * some)),
        "{together}"
    );
    // with a field for each picture the box is too short for them
    let short = refused(&[fragment(&[0, 1], &[&[0x200, 3, 9, 9]])]);
    assert!(short.contains("ends 0 bytes into a field of 4"), "{short}");
    // no length anywhere: there is no telling where the second picture is
    let unknown = refused(&[fragment(&[0, 1], &[&[0, 2]])]);
    assert!(unknown.contains("does not say how long"), "{unknown}");
}

/// A box in the index that is shorter than its own header, or as long as "up to the end": the
/// crate mp4 stood still at the second one for ever.
///
/// Mutation: the length of a box not compared with its header.
#[test]
fn a_box_that_leads_nowhere_ends_the_reading() {
    let unknown = |size: u32| [&size.to_be_bytes()[..], b"abcd"].concat();
    assert_eq!(
        why(&a_box(b"moov", &unknown(0))),
        "no H.264/AVC video track in MP4"
    );
    for size in 2..8 {
        assert!(
            why(&a_box(b"moov", &unknown(size))).contains("shorter than its own header"),
            "{size}"
        );
    }
    assert!(why(&a_box(b"moov", &unknown(9))).contains("a box of 9 bytes in one with 8 left"));
    // 64 bits: 15 is less than such a header, and all of them set is no reason to overflow
    for size in [15, u64::MAX] {
        let long = [&1u32.to_be_bytes()[..], b"abcd", &size.to_be_bytes()].concat();
        assert!(why(&a_box(b"moov", &long)).contains("a box of"));
        assert!(!why(&long).is_empty());
    }
    assert_eq!(why(b""), "the MP4 has no index (moov)");
}

/// Every table of the index says that it has 4 billion entries.
///
/// Mutation: the number of entries taken before the bytes are compared with it.
#[test]
fn a_table_that_names_more_entries_than_it_has_is_refused() {
    let file = twelve_frames();
    let count_of = [
        (b"stts", 4),
        (b"stsc", 4),
        (b"stsz", 8),
        (b"stss", 4),
        (b"co64", 4),
    ];
    for (name, behind) in count_of {
        let at = content_of(&file, name) + behind;
        let why = why(&with_number(file.clone(), at, u32::MAX));
        assert!(why.contains("names 4294967295 entries"), "{name:?}: {why}");
    }
}
