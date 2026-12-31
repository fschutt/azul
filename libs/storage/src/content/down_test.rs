use azlin_content::{
    index::{PackChange, Safe},
    pack::SealedPack,
    prune::{Became, Listed, Takes},
    ChunkLen, Full, PackId, PackName, PackOffset, PackSummary,
};
use azlin_keys::SpaceId;

use super::*;
use crate::{
    content::{
        places,
        shared_test::{noise, offline, put_long_film, put_pointer, store_of, Computer, Lab, MIB},
        ContentKeys, Judges, NewFiles, PackShelf,
    },
    crypto::{azl1::WriteOptions, codec::Compression},
    ByteRange, Drive,
};

const JPEG: &[u8] = include_bytes!("../../../compress/tests/fixtures/baseline.jpg");

fn file_of(computer: &Computer, path: &str) -> Arc<ChunkedFile> {
    Arc::clone(computer.entry(path).unwrap().chunks().unwrap())
}

fn piece(pack: u8, offset: u32, stored: u32) -> ChunkRef {
    ChunkRef {
        full: Full::from_bytes([pack; 32]),
        raw_len: ChunkLen::new(100).unwrap(),
        pack: PackId::from_bytes([pack; 16]),
        offset: PackOffset::new(offset),
        stored_len: ChunkLen::new(stored).unwrap(),
    }
}

#[test]
fn each_part_of_a_file_comes_back() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = noise(1, 6 * MIB);
    laptop.put("film.mp4", &film).unwrap();
    let file = file_of(&laptop, "film.mp4");
    let pieces = store_of(&laptop).chunks_of("film.mp4", &file).unwrap();
    let first = pieces[0].raw_len.as_usize();
    let phone = lab.computer("phone");
    for part in [0..1, 0..100, first - 1..first + 1, first..first + 1, first - 5_000..first + MIB, film.len() - 1..film.len(), 0..film.len()] {
        let range = ByteRange::new(part.start as u64, Some(part.end as u64 - 1));
        assert_eq!(phone.get_range("film.mp4", range).unwrap(), &film[part.clone()], "{part:?}");
    }
    let rest = phone.get_range("film.mp4", ByteRange::new(film.len() as u64 - 10, None)).unwrap();
    assert_eq!(rest, &film[film.len() - 10..]);
}

#[test]
fn a_small_part_of_a_film_reads_one_or_two_chunks() {
    let lab = Lab::new();
    lab.computer("laptop").put("film.mp4", &noise(1, 30 * MIB)).unwrap();
    let phone = lab.computer("phone");
    phone.get_range("film.mp4", ByteRange::new(17 * MIB as u64, Some(17 * MIB as u64 + 999))).unwrap();
    let read = lab.shop.bytes_read();
    assert!(read <= 2 * 4 * MIB as u64 + 1_000, "{read}");
    // The next part comes from memory.
    phone.get_range("film.mp4", ByteRange::new(17 * MIB as u64 + 1_000, Some(17 * MIB as u64 + 1_009))).unwrap();
    assert!(lab.shop.bytes_read() - read <= 4 * MIB as u64 + 1_000);
}

#[test]
fn a_reader_gives_the_file_in_parts_of_any_length() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = noise(1, 11 * MIB);
    laptop.put("film.mp4", &film).unwrap();
    laptop.put("empty.txt", b"").unwrap();
    for size in [777, MIB + 1, 20 * MIB] {
        let mut reader = laptop.open_reader("film.mp4").unwrap();
        let mut back = Vec::new();
        let mut part = vec![0; size];
        loop {
            match reader.read(&mut part).unwrap() {
                0 => break,
                len => back.extend_from_slice(&part[..len]),
            }
        }
        assert!(back == film, "in parts of {size}");
    }
    let mut empty = Vec::new();
    laptop.open_reader("empty.txt").unwrap().read_to_end(&mut empty).unwrap();
    assert!(empty.is_empty());
}

#[test]
fn a_photo_that_was_changed_as_a_whole_comes_back_in_parts() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop").with_options(WriteOptions {
        compression: Compression::Unhurried,
        ..WriteOptions::default()
    });
    laptop.put("a.jpg", JPEG).unwrap();
    assert!(file_of(&laptop, "a.jpg").pointer().transform.is_some(), "it was changed");
    let phone = lab.computer("phone");
    assert_eq!(phone.get("a.jpg").unwrap(), JPEG);
    assert_eq!(phone.head("a.jpg").unwrap().size, JPEG.len() as u64);
    let middle = JPEG.len() as u64 / 2;
    let part = phone.get_range("a.jpg", ByteRange::new(middle, Some(middle + 99))).unwrap();
    assert_eq!(part, &JPEG[JPEG.len() / 2..JPEG.len() / 2 + 100]);
    let mut back = Vec::new();
    phone.open_reader("a.jpg").unwrap().read_to_end(&mut back).unwrap();
    assert_eq!(back, JPEG);
}

/// A pack has a broken byte, and nobody has the chunk a second time.
#[test]
fn a_file_whose_only_pack_is_damaged_is_an_error_with_its_name() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("a.bin", &noise(1, 200_000)).unwrap();
    laptop.put("b.bin", &noise(2, 200_000)).unwrap();
    let packs = lab.shop.stored();
    lab.shop.damage(&packs[0]);
    lab.bucket().delete(&packs[1]).unwrap();
    let phone = lab.computer("phone");
    for path in ["a.bin", "b.bin"] {
        let why = phone.get(path).unwrap_err();
        assert!(matches!(&why, DriveError::Corrupt { key, .. } if key == path), "{why}");
        let mut out = Vec::new();
        assert!(phone.open_reader(path).unwrap().read_to_end(&mut out).is_err());
        let range = phone.get_range(path, ByteRange::new(0, Some(9)));
        assert!(range.is_err(), "{path}");
    }
}

#[test]
fn a_storage_that_does_not_answer_is_no_damage() {
    /// A shelf without a connection.
    struct Away(Arc<dyn PackShelf>);
    impl PackShelf for Away {
        fn keys(&self, note: Option<&[u8]>) -> Result<ContentKeys, DriveError> {
            self.0.keys(note)
        }
        fn note(&self, there: Option<&[u8]>) -> Result<Option<Vec<u8>>, DriveError> {
            self.0.note(there)
        }
        fn store(
            &self,
            _space: SpaceId,
            _pack: &SealedPack,
        ) -> Result<Box<dyn Safe + Send>, DriveError> {
            Err(offline())
        }
        fn stored_before(
            &self,
            _space: SpaceId,
            _pack: &PackSummary,
        ) -> Result<Option<Box<dyn Safe + Send>>, DriveError> {
            Err(offline())
        }
        fn read(&self, _space: SpaceId, _pack: PackId, _part: Range<u64>) -> Result<Vec<u8>, DriveError> {
            Err(offline())
        }
        fn goes_with_the_entry(&self, _change: &PackChange) -> Result<(), DriveError> {
            Ok(())
        }
        fn takes(&self) -> Result<Takes, DriveError> {
            self.0.takes()
        }
        fn judge(&self) -> Judges {
            self.0.judge()
        }
        fn listed(&self, _space: SpaceId) -> Result<Vec<Listed>, DriveError> {
            Err(offline())
        }
        fn delete(&self, _space: SpaceId, _packs: &[PackName]) -> Option<Vec<Became>> {
            None
        }
    }
    let lab = Lab::new();
    lab.computer("laptop").put("a.bin", &noise(1, 200_000)).unwrap();
    let phone = lab.computer_with("phone", NewFiles::Chunks, None, Arc::new(Away(lab.own_shelf())));
    let why = phone.get("a.bin").unwrap_err();
    assert!(matches!(why, DriveError::Transport(_)), "{why}");
}

/// A film of 1,024 chunks is 1 GB. This one has more, and its chunks are three short ones again and again.
#[test]
fn a_file_with_more_than_1_024_chunks_has_its_list_beside_it() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = put_long_film(&laptop, "film.mp4");
    let phone = lab.computer("phone");
    assert!(phone.get("film.mp4").unwrap() == film);
    let end = film.len();
    for part in [0..10, end / 2..end / 2 + 5_000, end - 3..end] {
        let range = ByteRange::new(part.start as u64, Some(part.end as u64 - 1));
        assert_eq!(phone.get_range("film.mp4", range).unwrap(), &film[part.clone()], "{part:?}");
    }
    let mut back = Vec::new();
    phone.open_reader("film.mp4").unwrap().read_to_end(&mut back).unwrap();
    assert!(back == film);
    assert_eq!(phone.index().chunks().unwrap().lists().unwrap().len(), 1);
    // The person sees the file, and not the list of its chunks.
    let names: Vec<String> = crate::ops::list_all(&phone, "").unwrap().into_iter().map(|object| object.key).collect();
    assert_eq!(names, ["0.bin", "1.bin", "2.bin", "film.mp4"]);

    // Without its list the film is damaged, and the other files are not.
    let list = phone.index().chunks().unwrap().lists().unwrap()[0];
    let gone = places::Note {
        path: places::of_list(&list),
        bytes: None,
    };
    let part = file_of(&laptop, "0.bin").pointer().duplicate();
    put_pointer(&laptop, "other.bin", part, Some(gone));
    let tablet = lab.computer("tablet");
    let why = tablet.get("film.mp4").unwrap_err();
    assert!(matches!(&why, DriveError::Corrupt { key, .. } if key == "film.mp4"), "{why}");
    assert_eq!(tablet.get("other.bin").unwrap(), noise(0, 1_000));
}

/// A member with bad intentions writes a pointer whose hash or whose length is not that of its chunks.
#[test]
fn a_pointer_with_another_hash_is_refused() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let bytes = noise(1, 5_000);
    laptop.put("0.bin", &bytes).unwrap();
    let mut false_one = file_of(&laptop, "0.bin").pointer().duplicate();
    false_one.blake3 = [1; 32];
    put_pointer(&laptop, "false.bin", false_one, None);
    let phone = lab.computer("phone");
    assert!(matches!(phone.get("false.bin"), Err(DriveError::Corrupt { .. })));
    let mut out = Vec::new();
    let why = phone.open_reader("false.bin").unwrap().read_to_end(&mut out).unwrap_err();
    assert!(why.to_string().contains("hash"), "{why}");
    assert_eq!(phone.get("0.bin").unwrap(), bytes);
}

#[test]
fn chunks_side_by_side_come_with_one_request() {
    let near = [piece(1, 100, 1_000), piece(1, 1_100, 1_000), piece(1, 2_200, 1_000)];
    let far = piece(1, 2_200 + 1_000 + 65_537, 1_000);
    let other = piece(2, 100, 1_000);
    let mut chunks: Vec<(&ChunkRef, ChunkLoc)> = near.iter().rev().map(|piece| (piece, own_place(piece))).collect();
    chunks.push((&other, own_place(&other)));
    chunks.push((&far, own_place(&far)));
    let requests = requests(chunks);
    let places: Vec<(PackId, Range<u64>, usize)> =
        requests.iter().map(|request| (request.chunks[0].1.pack, request.place.clone(), request.chunks.len())).collect();
    let one = PackId::from_bytes([1; 16]);
    let far = u64::from(far.offset.get());
    assert_eq!(places, [(one, 100..3_200, 3), (one, far..far + 1_000, 1), (PackId::from_bytes([2; 16]), 100..1_100, 1)]);
}

/// Places that somebody with bad intentions has written: they lie over each other, and one begins at the end of the numbers.
#[test]
fn places_over_each_other_make_no_wrong_request() {
    let pieces = [piece(1, 100, 1_000), piece(1, 200, 100), piece(1, 100, 5_000), piece(1, u32::MAX, 4_000_000)];
    let requests = requests(pieces.iter().map(|piece| (piece, own_place(piece))).collect());
    for request in &requests {
        for (_, place) in &request.chunks {
            let range = range_of(place);
            assert!(request.place.start <= range.start && range.end <= request.place.end, "{range:?} in {:?}", request.place);
        }
    }
    assert_eq!(requests.iter().map(|request| request.chunks.len()).sum::<usize>(), 4);
}

#[test]
fn windows_have_every_chunk_once() {
    let pieces: Vec<ChunkRef> = (0..10).map(|nth| piece(1, nth * 200, 141)).collect();
    for (size, count) in [(1, 10), (100, 10), (250, 5), (1_000, 1), (5_000, 1)] {
        let windows = windows(&pieces, size);
        assert_eq!(windows.len(), count, "{size}");
        assert_eq!(windows.iter().map(|window| window.len()).sum::<usize>(), 10);
    }
    assert!(windows(&[], 100).is_empty());
}
