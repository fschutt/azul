//! A file system that is not as the build made it is refused, and never followed to a wrong place on the disk.

use std::{
    fs::{self, File},
    io::ErrorKind,
};

use azlin_proto::node_json::MOST;

use super::{super::bed::esp::*, *};

const MOST_BYTES: u64 = MOST as u64;
/// The partition does not begin at the start of the disk.
const START: u64 = 1 << 20;

/// Looks for a file in this partition.
fn file(name: &str, esp: &Esp, path: &[&str], bytes: u64) -> io::Result<(Vec<Piece>, Vec<u8>)> {
    let bed = azlin_orders::testing::Bed::new(&format!("fat-{name}"), "azlin-node-setup");
    let disk = bed.at("/disk");
    fs::write(&disk, [&vec![0; START as usize][..], &esp.0].concat()).unwrap();
    let disk = File::open(disk).unwrap();
    Fat::at(&disk, START, esp.0.len() as u64)?.file(path, bytes)
}

fn why(name: &str, change: impl Fn(&mut Esp)) -> ErrorKind {
    let mut esp = Esp::new();
    change(&mut esp);
    file(name, &esp, &["azlin", "node.json"], MOST_BYTES)
        .unwrap_err()
        .kind()
}

fn at(cluster: u32) -> u64 {
    START + Esp::at(cluster) as u64
}

#[test]
fn a_file_is_found_with_all_its_pieces() {
    let esp = Esp::new();
    let node = file("node", &esp, &["azlin", "node.json"], MOST_BYTES).unwrap();
    assert_eq!(
        node,
        (vec![(at(10), 2048), (at(20), 2048)], vec![b' '; MOST])
    );
    let (pieces, menu) =
        file("menu", &esp, &["boot", "limine", "limine.conf"], MOST_BYTES).unwrap();
    assert_eq!(pieces, [(at(30), MOST_BYTES)]);
    assert!(menu.starts_with(LIMINE.as_bytes()));
    // a long name in two entries, and a file that ends inside of a cluster
    let old = file("old", &esp, &["AZLIN", "Node.json.before"], 5).unwrap();
    assert_eq!(old, (vec![(at(40), 5)], b"older".to_vec()));
}

#[test]
fn what_is_not_there_is_not_found() {
    let kind = |path: &[&str], bytes| file("none", &Esp::new(), path, bytes).unwrap_err().kind();
    assert_eq!(kind(&["azlin", "other"], MOST_BYTES), ErrorKind::NotFound);
    assert_eq!(
        kind(&["azlin", "node.json"], MOST_BYTES - 1),
        ErrorKind::InvalidData
    );
    assert_eq!(kind(&["azlin"], 0), ErrorKind::InvalidData);
    assert_eq!(kind(&[], 0), ErrorKind::InvalidData);
    assert_eq!(
        kind(&["azlin", "node.json", "x"], 0),
        ErrorKind::InvalidData
    );
}

#[test]
fn a_table_that_leads_astray_is_refused() {
    let broken = ErrorKind::InvalidData;
    // the file ends too early, goes on behind its end, goes round, or leaves the partition
    assert_eq!(why("early", |esp| esp.set(20, 0x0fff_ffff)), broken);
    assert_eq!(why("late", |esp| esp.set(23, 24)), broken);
    assert_eq!(why("round", |esp| esp.set(13, 10)), broken);
    assert_eq!(why("outside", |esp| esp.set(13, 0x0f00_0000)), broken);
    assert_eq!(why("free", |esp| esp.set(13, 0)), broken);
    // a folder that never ends
    assert_eq!(why("folder", |esp| esp.set(3, 3)), broken);
}

#[test]
fn another_file_system_is_refused() {
    let broken = ErrorKind::InvalidData;
    for (name, at, byte) in [
        ("kind", 82, b'X'),
        ("sectors", 12, 0x10),
        ("no-cluster", 13, 0),
        ("tables", 38, 0xff),
        ("too-long", 34, 0xff),
        ("mark", 510, 0),
        ("older", 22, 9),
    ] {
        assert_eq!(why(name, |esp| esp.0[at] = byte), broken, "{name}");
    }
}
