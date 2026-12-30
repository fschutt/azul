use super::*;

const FATSECT: u32 = 0xFFFF_FFFD;

/// A compound file of the given sector size (`shift` 9 or 12) that holds `streams` (under the root): the small ones in the mini stream,
/// the others in sectors of their own. Written from the specification, so that the tests need no file of anybody else.
pub(crate) fn compound(shift: u32, streams: &[(&str, &[u8])]) -> Vec<u8> {
    let ssize = 1usize << shift;
    let per_sector = ssize / 4;
    let mut sectors: Vec<Vec<u8>> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();
    let alloc = |data: &[u8], sectors: &mut Vec<Vec<u8>>, fat: &mut Vec<u32>| -> (u32, u32) {
        if data.is_empty() {
            return (END_OF_CHAIN, 0);
        }
        let first = sectors.len() as u32;
        let count = data.len().div_ceil(ssize);
        for i in 0..count {
            let mut sector = data[i * ssize..data.len().min((i + 1) * ssize)].to_vec();
            sector.resize(ssize, 0);
            sectors.push(sector);
            fat.push(if i + 1 == count { END_OF_CHAIN } else { first + i as u32 + 1 });
        }
        (first, count as u32)
    };
    // the small streams share the mini stream
    let mut mini_stream = Vec::new();
    let mut mini_fat: Vec<u32> = Vec::new();
    let mut placed: Vec<(u32, usize)> = Vec::new();
    for (_, data) in streams {
        if data.len() < 4096 && !data.is_empty() {
            let first = (mini_stream.len() / 64) as u32;
            let count = data.len().div_ceil(64);
            for i in 0..count {
                mini_fat.push(if i + 1 == count { END_OF_CHAIN } else { first + i as u32 + 1 });
            }
            mini_stream.extend_from_slice(data);
            mini_stream.resize(mini_stream.len().next_multiple_of(64), 0);
            placed.push((first, data.len()));
        } else {
            placed.push((u32::MAX, data.len()));
        }
    }
    let mini_fat_bytes: Vec<u8> = mini_fat.iter().flat_map(|e| e.to_le_bytes()).collect();
    let (first_mini_fat, mini_fat_count) = alloc(&mini_fat_bytes, &mut sectors, &mut fat);
    let (root_start, _) = alloc(&mini_stream, &mut sectors, &mut fat);
    let mut starts = Vec::new();
    for (i, (_, data)) in streams.iter().enumerate() {
        starts.push(if placed[i].0 == u32::MAX { alloc(data, &mut sectors, &mut fat).0 } else { placed[i].0 });
    }
    // the directory: the root, then the streams, chained through the right sibling
    let mut directory = Vec::new();
    let mut entry = |name: &str, kind: u8, child: u32, right: u32, start: u32, size: u64| {
        let mut raw = vec![0u8; 128];
        for (i, unit) in name.encode_utf16().enumerate() {
            raw[2 * i..2 * i + 2].copy_from_slice(&unit.to_le_bytes());
        }
        raw[0x40..0x42].copy_from_slice(&(((name.encode_utf16().count() + 1) * 2) as u16).to_le_bytes());
        raw[0x42] = kind;
        raw[0x43] = 1;
        raw[0x44..0x48].copy_from_slice(&FREE.to_le_bytes());
        raw[0x48..0x4C].copy_from_slice(&right.to_le_bytes());
        raw[0x4C..0x50].copy_from_slice(&child.to_le_bytes());
        raw[0x74..0x78].copy_from_slice(&start.to_le_bytes());
        raw[0x78..0x80].copy_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&raw);
    };
    entry("Root Entry", 5, if streams.is_empty() { FREE } else { 1 }, FREE, if mini_stream.is_empty() { END_OF_CHAIN } else { root_start }, mini_stream.len() as u64);
    for (i, (name, data)) in streams.iter().enumerate() {
        let right = if i + 1 < streams.len() { i as u32 + 2 } else { FREE };
        entry(name, 2, FREE, right, if data.is_empty() { END_OF_CHAIN } else { starts[i] }, data.len() as u64);
    }
    directory.resize(directory.len().next_multiple_of(ssize), 0);
    let (first_dir, _) = alloc(&directory, &mut sectors, &mut fat);
    // the FAT: its own sectors are in it as well
    let mut fat_count = 1;
    while (sectors.len() + fat_count).div_ceil(per_sector) > fat_count {
        fat_count += 1;
    }
    let first_fat = sectors.len() as u32;
    fat.extend(std::iter::repeat_n(FATSECT, fat_count));
    fat.resize(fat_count * per_sector, FREE);
    let fat_bytes: Vec<u8> = fat.iter().flat_map(|e| e.to_le_bytes()).collect();
    for chunk in fat_bytes.chunks(ssize) {
        sectors.push(chunk.to_vec());
    }
    let mut header = vec![0u8; 512];
    header[..8].copy_from_slice(&SIGNATURE);
    header[0x18..0x1A].copy_from_slice(&0x3Eu16.to_le_bytes());
    header[0x1A..0x1C].copy_from_slice(&(if shift == 9 { 3u16 } else { 4 }).to_le_bytes());
    header[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
    header[0x1E..0x20].copy_from_slice(&(shift as u16).to_le_bytes());
    header[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
    header[0x2C..0x30].copy_from_slice(&(fat_count as u32).to_le_bytes());
    header[0x30..0x34].copy_from_slice(&first_dir.to_le_bytes());
    header[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes());
    header[0x3C..0x40].copy_from_slice(&first_mini_fat.to_le_bytes());
    header[0x40..0x44].copy_from_slice(&mini_fat_count.to_le_bytes());
    header[0x44..0x48].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
    for i in 0..109 {
        let id = if i < fat_count { first_fat + i as u32 } else { FREE };
        header[0x4C + 4 * i..0x50 + 4 * i].copy_from_slice(&id.to_le_bytes());
    }
    header.resize(ssize, 0);
    let mut file = header;
    for sector in sectors {
        file.extend_from_slice(&sector);
    }
    file
}

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

#[test]
fn a_small_stream_and_a_large_one_are_found_and_read_back_whole() {
    for shift in [9, 12] {
        let small = pattern(1_500, 1);
        let large = pattern(10_000, 2);
        let file = compound(shift, &[("Small", &small), ("Big", &large)]);
        let pieces = find(&file, "Small").unwrap().expect("the small stream");
        assert_eq!((pieces.len(), pieces.read(&file, usize::MAX)), (1_500, small.clone()), "shift {shift}");
        let pieces = find(&file, "Big").unwrap().expect("the large stream");
        assert_eq!((pieces.len(), pieces.read(&file, usize::MAX)), (10_000, large.clone()), "shift {shift}");
        assert_eq!(pieces.read(&file, 100), large[..100].to_vec(), "the head of the stream");
        assert_eq!(find(&file, "big").unwrap().map(|p| p.len()), Some(10_000), "names are compared without regard to case");
        assert_eq!(find(&file, "Nothing").unwrap(), None);
    }
}

#[test]
fn a_stream_of_exactly_the_edge_sizes_is_read_back() {
    for len in [1, 63, 64, 65, 511, 512, 513, 4_095, 4_096, 4_097] {
        let data = pattern(len, 7);
        let file = compound(9, &[("A", &data)]);
        let pieces = find(&file, "A").unwrap().expect("found");
        assert_eq!(pieces.read(&file, usize::MAX), data, "length {len}");
    }
}

#[test]
fn a_stream_is_written_back_in_the_sectors_it_came_from_and_nothing_else_changes() {
    for shift in [9, 12] {
        let small = pattern(900, 3);
        let large = pattern(9_000, 4);
        let file = compound(shift, &[("Small", &small), ("Big", &large)]);
        for (name, old) in [("Small", &small), ("Big", &large)] {
            let pieces = find(&file, name).unwrap().expect("found");
            let new = pattern(old.len(), 99);
            let mut changed = file.clone();
            pieces.write(&mut changed, &new);
            assert_eq!(changed.len(), file.len());
            assert_eq!(find(&changed, name).unwrap().unwrap().read(&changed, usize::MAX), new, "{name} at shift {shift}");
            let other = if name == "Small" { "Big" } else { "Small" };
            let other_old = if name == "Small" { &large } else { &small };
            assert_eq!(&find(&changed, other).unwrap().unwrap().read(&changed, usize::MAX), other_old, "the other stream stays");
            let differing = file.iter().zip(&changed).filter(|(a, b)| a != b).count();
            assert!(differing <= old.len(), "only the bytes of the stream changed: {differing} of {}", old.len());
        }
    }
}

#[test]
fn a_file_with_no_streams_has_none_to_find() {
    let file = compound(9, &[]);
    assert_eq!(find(&file, "Workbook").unwrap(), None);
}

#[test]
fn a_chain_that_loops_or_leaves_the_file_is_an_error_and_not_a_loop() {
    let large = pattern(9_000, 5);
    let file = compound(9, &[("Big", &large)]);
    let fat_at = |file: &[u8]| {
        let sector = u32::from_le_bytes(file[0x4C..0x50].try_into().unwrap()) as usize;
        (sector + 1) * 512
    };
    // every entry of the FAT points at the first sector: a loop
    let mut looped = file.clone();
    let at = fat_at(&looped);
    for i in 0..128 {
        looped[at + 4 * i..at + 4 * i + 4].copy_from_slice(&0u32.to_le_bytes());
    }
    assert!(find(&looped, "Big").is_err());
    // the stream says it is longer than the file
    let mut long = file.clone();
    let dir = u32::from_le_bytes(long[0x30..0x34].try_into().unwrap()) as usize;
    let entry = (dir + 1) * 512 + 128;
    long[entry + 0x78..entry + 0x80].copy_from_slice(&(1u64 << 40).to_le_bytes());
    assert!(find(&long, "Big").is_err());
    // the first sector of the stream is past the end of the file
    let mut gone = file.clone();
    gone[entry + 0x74..entry + 0x78].copy_from_slice(&0x00FF_FFF0u32.to_le_bytes());
    assert!(find(&gone, "Big").is_err());
    // the header lies about the sector size and about the length of the FAT
    for (at, value) in [(0x1Eusize, 40u16), (0x1E, 0), (0x20, 7), (0x1C, 0)] {
        let mut bent = file.clone();
        bent[at..at + 2].copy_from_slice(&value.to_le_bytes());
        assert!(find(&bent, "Big").is_err(), "header byte {at:#x} = {value}");
    }
    let mut many = file.clone();
    many[0x2C..0x30].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(find(&many, "Big").is_err());
}

#[test]
fn a_file_cut_anywhere_or_bent_anywhere_is_a_result_and_never_a_panic() {
    let file = compound(9, &[("Small", &pattern(700, 1)), ("Big", &pattern(6_000, 2))]);
    for len in (0..file.len()).step_by(37) {
        let _ = find(&file[..len], "Big");
    }
    for at in (0..file.len().min(2_048)).step_by(3) {
        for value in [0u8, 0xFF, 0x80] {
            let mut bent = file.clone();
            bent[at] = value;
            if let Ok(Some(pieces)) = find(&bent, "Big") {
                let _ = pieces.read(&bent, usize::MAX);
            }
            let _ = find(&bent, "Small");
        }
    }
}

#[cfg(feature = "calamine")]
#[test]
fn a_file_made_for_one_stream_holds_it_whole() {
    // shorter than a sector, a whole one, one byte more, and so long that the table of sectors has a second sector
    for len in [1usize, 4096, 4097, 5 << 20] {
        let data = pattern(len, 3);
        let file = holding("Workbook", data.clone()).expect("fits");
        assert_eq!(file.len() % 4096, 0);
        let read = find(&file, "Workbook").expect("a compound file").expect("the stream").read(&file, usize::MAX);
        assert_eq!(read[..len], data[..], "{len}");
        assert!(read[len..].iter().all(|b| *b == 0), "{len}: only zeros behind it");
        assert_eq!(read.len(), len.max(4096));
        assert_eq!(find(&file, "Other"), Ok(None));
    }
}
