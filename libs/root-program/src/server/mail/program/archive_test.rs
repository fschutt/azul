use flate2::{write::GzEncoder, Compression};

use super::*;

/// One entry of an archive.
pub(in crate::server::mail::program) fn entry_of(name: &str, kind: u8, content: &[u8]) -> Vec<u8> {
    let mut header = [0_u8; BLOCK];
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[100..108].copy_from_slice(b"0000755\0");
    header[124..136].copy_from_slice(format!("{:011o}\0", content.len()).as_bytes());
    header[148..156].copy_from_slice(b"        ");
    header[156] = kind;
    header[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut entry = header.to_vec();
    entry.extend_from_slice(content);
    entry.resize(entry.len().next_multiple_of(BLOCK), 0);
    entry
}

pub(in crate::server::mail::program) fn packed(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(&entries.concat()).unwrap();
    gz.write_all(&[0; 2 * BLOCK]).unwrap();
    gz.finish().unwrap()
}

fn unpacked(archive: &[u8]) -> Result<Vec<u8>, NoProgram> {
    let mut program = Vec::new();
    unpack(archive, &mut program).map(|()| program)
}

#[test]
fn the_program_comes_out() {
    let program = vec![7_u8; 70_000];
    for name in ["stalwart", "./stalwart", "stalwart-x86_64/stalwart"] {
        let archive = packed(&[entry_of("LICENSE", b'0', b"AGPL"), entry_of("a/", b'5', b""), entry_of(name, b'0', &program), entry_of("NOTICE", 0, &[1; 512])]);
        assert_eq!(unpacked(&archive), Ok(program.clone()), "{name}");
    }
}

#[test]
fn another_archive_gives_nothing() {
    let good = entry_of("stalwart", b'0', b"program");
    let mut wrong_sum = good.clone();
    wrong_sum[0] = b'S';
    let mut no_length = good.clone();
    no_length[124..136].copy_from_slice(b"-0000000001\0");
    for (what, entries) in [
        ("empty", vec![]),
        ("without the program", vec![entry_of("stalwart-cli", b'0', b"x")]),
        ("two programs", vec![good.clone(), entry_of("b/stalwart", b'0', b"other")]),
        ("a program of no bytes", vec![entry_of("stalwart", b'0', b"")]),
        ("a link", vec![entry_of("stalwart", b'2', b"")]),
        ("a link beside it", vec![good.clone(), entry_of("x", b'1', b"")]),
        ("a device", vec![good.clone(), entry_of("x", b'3', b"")]),
        ("a header that renames the next entry", vec![entry_of("x", b'x', b"20 path=/etc/shadow\n"), good.clone()]),
        ("a changed header", vec![wrong_sum]),
        ("a length that is no number", vec![no_length]),
        ("more entries than an archive of ours has", (0..80).map(|_| entry_of("x", b'0', b"")).chain([good.clone()]).collect()),
    ] {
        assert_eq!(unpacked(&packed(&entries)), Err(NoProgram::Archive), "{what}");
    }
    let whole = packed(&[good]);
    assert_eq!(unpacked(&whole[..whole.len() / 2]), Err(NoProgram::Archive), "cut off");
    assert_eq!(unpacked(b"no gz at all"), Err(NoProgram::Archive));
}

/// A length of 8 GB in the header is refused before a byte of it is read.
#[test]
fn a_bomb_is_refused() {
    let mut header = entry_of("stalwart", b'0', b"");
    header[124..136].copy_from_slice(b"77777777777\0");
    header[148..156].copy_from_slice(b"        ");
    let sum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut program = Vec::new();
    assert_eq!(unpack(&packed(&[header])[..], &mut program), Err(NoProgram::Archive));
    assert!(program.is_empty());
}

#[test]
fn a_full_disk_has_its_own_answer() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(unpack(&packed(&[entry_of("stalwart", b'0', b"program")])[..], &mut Full), Err(NoProgram::NoRoom));
}
