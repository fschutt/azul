//! The ISO for one server, made of a small ISO that has the form of the released one.

use azlin_orders::OsRng;
use azlin_proto::iso_start::{a_node, stands_for_the_program};
use azul_crypto::{registry::SUITE_STRONG_1024, sig::sig_keygen};

use super::*;

/// An entry of a folder. `name` is as an ISO has it: capital letters, and the version of a file behind it.
fn entry(name: &[u8], sector: u32, bytes: u32, flags: u8) -> Vec<u8> {
    let mut entry = vec![0; (33 + name.len()).next_multiple_of(2)];
    entry[0] = u8::try_from(entry.len()).unwrap();
    entry[2..6].copy_from_slice(&sector.to_le_bytes());
    entry[6..10].copy_from_slice(&sector.to_be_bytes());
    entry[10..14].copy_from_slice(&bytes.to_le_bytes());
    entry[14..18].copy_from_slice(&bytes.to_be_bytes());
    entry[25] = flags;
    entry[32] = u8::try_from(name.len()).unwrap();
    entry[33..33 + name.len()].copy_from_slice(name);
    entry
}

/// Where the content of the file lies in the small ISO.
const PLACE: usize = 21;

/// An ISO with `AZLIN/START.CPI`, whose content is `start`. The other bytes are not zero, so that a change of them shows.
fn small(start: &[u8]) -> Vec<u8> {
    let mut iso = vec![0xa5; (PLACE + 40) * SECTOR];
    let one = u32::try_from(SECTOR).unwrap();
    let mut put = |sector: usize, content: &[Vec<u8>]| {
        let content = content.concat();
        let place = &mut iso[sector * SECTOR..(sector + 1) * SECTOR];
        place.fill(0);
        place[..content.len()].copy_from_slice(&content);
    };
    let own = |sector, bytes| [entry(&[0], sector, bytes, 2), entry(&[1], 18, 2 * one, 2)].concat();
    put(
        16,
        &[
            FIRST.to_vec(),
            vec![0; OUTERMOST - FIRST.len()],
            entry(&[0], 18, 2 * one, 2),
        ],
    );
    // the outermost folder goes over two sectors, and the folder that is looked for stands in the second one
    put(18, &[own(18, 2 * one), entry(b"BOOT.CAT;1", 60, 2048, 0)]);
    put(
        19,
        &[entry(b"AZLIN", 20, one, 2), entry(b"EFI", 60, one, 2)],
    );
    let length = u32::try_from(start.len()).unwrap();
    put(
        20,
        &[
            own(20, one),
            entry(b"SLOT_A", 60, one, 2),
            entry(b"START.CPI;1", u32::try_from(PLACE).unwrap(), length, 0),
        ],
    );
    let place = PLACE * SECTOR;
    iso[place..place + start.len()].copy_from_slice(start);
    iso
}

fn owner() -> Owner {
    let (public, _) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap();
    Owner {
        name: "Anna, laptop".into(),
        key: PublicKey::of(&public),
    }
}

fn times(bytes: &[u8], wanted: &[u8]) -> usize {
    bytes
        .windows(wanted.len())
        .filter(|window| *window == wanted)
        .count()
}

/// The settings of the server and its owner stand in the place that the release left for them, and nothing else of the release changes: whoever compares
/// the rest with it finds the same bytes. No key that is worth something later is in it, because the provider keeps the file.
#[test]
fn an_iso_carries_the_settings_of_its_one_server() {
    let released = small(&[0; LENGTH]);
    let (node, owner) = (a_node('a'), owner());
    let made = for_one_server(released.clone(), "v1.2.0", &node, &owner).unwrap();

    let place = PLACE * SECTOR..PLACE * SECTOR + LENGTH;
    assert_eq!(made.len(), released.len());
    assert!(made[..place.start] == released[..place.start]);
    assert!(made[place.end..] == released[place.end..]);
    let settings = node.to_file().unwrap();
    assert_eq!(times(&made[place.clone()], &settings), 1);
    assert_eq!(times(&made, node.join_code.expose().as_bytes()), 1);

    // the server compares the release in the claim with its own
    let begins = made
        .windows(8)
        .position(|window| window == b"AZCLAIM1")
        .unwrap();
    let claim = Claim::read(&mut &made[begins..]).unwrap();
    assert_eq!(claim.key, owner.key);
    assert_eq!(claim.program, Digest::of(&stands_for_the_program("1.2.0")));
    assert_ne!(claim.program, Digest::of(&stands_for_the_program("1.2.1")));

    // the ISO of one server does not become that of a second one: the first would be lost, or the second would get its code
    assert_eq!(
        for_one_server(made, "v1.2.0", &a_node('b'), &owner),
        Err(NoIso::HasSettings)
    );
}

/// What is no ISO, or one without the place, stays as it is, and the person hears why.
#[test]
fn another_file_gets_no_settings() {
    let make = |iso: Vec<u8>| for_one_server(iso, "v1.2.0", &a_node('a'), &owner());
    let good = small(&[0; LENGTH]);
    let changed = |at: usize, byte: u8| {
        let mut iso = good.clone();
        iso[at] = byte;
        iso
    };
    let name = |name: &[u8]| good.windows(name.len()).position(|w| w == name).unwrap();
    for (iso, why) in [
        (vec![], NoIso::Another),
        (vec![0; 20 * SECTOR], NoIso::Another),
        (good[..17 * SECTOR].to_vec(), NoIso::Another),
        // it was cut off in the middle of the place
        (good[..(PLACE + 3) * SECTOR].to_vec(), NoIso::Another),
        // ISOs from before there was a place, and one whose place is shorter
        (changed(name(b"AZLIN"), b'X'), NoIso::NoPlace),
        (changed(name(b"START.CPI"), b'X'), NoIso::NoPlace),
        (small(&[0; LENGTH - SECTOR]), NoIso::NoPlace),
        // an entry that is too short for what it has to say
        (changed(20 * SECTOR, 10), NoIso::Another),
        (changed((PLACE + 1) * SECTOR, 1), NoIso::HasSettings),
    ] {
        assert_eq!(make(iso).unwrap_err(), why);
    }
}

/// The file is for this account alone from its first byte on, and a file that is there already stays.
#[cfg(unix)]
#[test]
fn the_iso_is_a_new_file_that_nobody_else_can_open() {
    use std::os::unix::fs::PermissionsExt as _;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("server.iso");
    let file = new_private_file(&path).unwrap();
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
        new_private_file(&path).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
}
