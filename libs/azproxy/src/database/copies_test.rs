//! The copies: from a pretended source, and between two proxies of one process over their link.

use std::cell::RefCell;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::HOST,
    peers::{
        channel::Channel,
        hub_tests::{node, start},
    },
    relay::{
        backend::BackendKind,
        store::{relay_dir_for, save_config, RelayConfig, RelayMode},
    },
};

const SITE: &str = "wp.example.org";

fn name(day: usize) -> String {
    format!("2026-12-{day:02}T023000Z.sql.gz")
}

fn sha(bytes: &[u8]) -> String {
    let mut hash = Hasher::new(HashAlg::Sha256);
    hash.update(bytes);
    hex(&hash.finalize().bytes)
}

/// The backups of a server, by name; it counts what is asked for.
#[derive(Default)]
struct Shelf {
    files: BTreeMap<String, Vec<u8>>,
    /// The hash of a file is said wrong.
    lies: Option<String>,
    asked: RefCell<Vec<String>>,
}

impl Shelf {
    fn with(days: &[usize]) -> Shelf {
        Shelf { files: days.iter().map(|day| (name(*day), format!("backup {day}").into_bytes())).collect(), ..Shelf::default() }
    }
}

impl Source for Shelf {
    fn list(&self) -> io::Result<String> {
        Ok(self.files.iter().map(|(name, bytes)| format!("{name} {} {}\n", bytes.len(), if self.lies.as_ref() == Some(name) { "00".repeat(32) } else { sha(bytes) })).collect())
    }

    fn file(&self, name: &str) -> io::Result<Box<dyn Read + '_>> {
        self.asked.borrow_mut().push(name.to_string());
        self.files.get(name).map(|bytes| Box::new(bytes.as_slice()) as Box<dyn Read + '_>).ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

fn plenty(_: &Path) -> Option<u64> {
    Some(u64::MAX)
}

fn names(root: &Path) -> Vec<String> {
    held(root, SITE).into_iter().map(|one| one.name).collect()
}

#[test]
fn the_newest_seven_come_once_and_older_ones_go_only_when_newer_ones_are_here() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    let shelf = Shelf::with(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(round(root, SITE, &shelf, &plenty), Ok(7));
    assert_eq!(names(root), (2..=8).rev().map(name).collect::<Vec<_>>());
    assert_eq!(shelf.asked.borrow()[0], name(8), "the newest first");
    assert_eq!(round(root, SITE, &shelf, &plenty), Ok(0));
    // The other server has older ones itself, as it does after four weeks: it is one row, and the oldest copy goes.
    let later = Shelf::with(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(round(root, SITE, &later, &plenty), Ok(1));
    assert_eq!(names(root), (3..=9).rev().map(name).collect::<Vec<_>>());
    assert!(!root.join("copies").join(SITE).join(name(2)).exists());
}

#[test]
fn a_server_that_lost_its_backups_takes_no_copy_away() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    round(root, SITE, &Shelf::with(&[1, 2, 3, 4, 5, 6, 7]), &plenty).unwrap();
    assert_eq!(round(root, SITE, &Shelf::default(), &plenty), Ok(0));
    assert_eq!(names(root).len(), 7);
    // It was set up again under its name, and begins with an empty database: night after night, the copies of the one that was lost stay.
    for last in 20..=29 {
        round(root, SITE, &Shelf::with(&(20..=last).collect::<Vec<_>>()), &plenty).unwrap();
        for day in 1..=7 {
            assert!(names(root).contains(&name(day)), "the copy of day {day} went on day {last}");
        }
    }
    // Of the new ones the newest seven stay as before; its own older ones go.
    assert_eq!(names(root).len(), 14);
    assert!(!names(root).contains(&name(22)) && names(root).contains(&name(23)));
}

#[test]
fn a_copy_is_never_replaced_by_a_file_of_the_same_name() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    round(root, SITE, &Shelf::with(&[1, 2]), &plenty).unwrap();
    // The file was damaged on the other server, and its list has the hash of the damaged one.
    let mut damaged = Shelf::with(&[1, 2]);
    damaged.files.insert(name(2), b"damagd 2".to_vec());
    assert_eq!(round(root, SITE, &damaged, &plenty), Ok(0));
    assert_eq!(fs::read(root.join("copies").join(SITE).join(name(2))).unwrap(), b"backup 2");
}

#[test]
fn a_file_that_is_not_the_one_of_the_list_is_not_kept() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    let shelf = Shelf { lies: Some(name(2)), ..Shelf::with(&[1, 2]) };
    assert!(round(root, SITE, &shelf, &plenty).unwrap_err().contains("not the file"));
    let left: Vec<_> = fs::read_dir(root.join("copies").join(SITE)).unwrap().flatten().collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_disk_that_is_nearly_full_takes_no_copy() {
    let dir = TempDir::new("copies");
    let shelf = Shelf::with(&[1]);
    assert!(round(dir.path(), SITE, &shelf, &|_| Some(FREE_LEAST)).unwrap_err().contains("nearly full"));
    assert!(shelf.asked.borrow().is_empty());
}

#[test]
fn the_copies_of_one_site_go_and_the_others_stay() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    round(root, SITE, &Shelf::with(&[1, 2]), &plenty).unwrap();
    round(root, "other.example.org", &Shelf::with(&[3]), &plenty).unwrap();
    assert_eq!((forget(root, SITE, None), forget(root, SITE, None)), (Ok(Vec::new()), Ok(Vec::new())));
    assert!(names(root).is_empty() && held(root, "other.example.org").len() == 1);
    for bad in ["", "..", "../copies", "."] {
        assert!(forget(root, bad, None).is_err(), "{bad:?}");
    }
    assert_eq!(held(root, "other.example.org").len(), 1);
}

/// The server was lost, set up again, and its new empty database is removed with its backups: the copies of the lost one stay.
#[test]
fn the_copies_of_a_database_that_was_lost_stay_when_the_new_one_goes() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    round(root, SITE, &Shelf::with(&[1, 2, 3]), &plenty).unwrap();
    round(root, SITE, &Shelf::with(&[20, 21]), &plenty).unwrap();
    let left = forget(root, SITE, Some(&name(20))).unwrap();
    assert_eq!(left.iter().map(|copy| copy.name.clone()).collect::<Vec<_>>(), [name(3), name(2), name(1)]);
    assert_eq!(names(root), [name(3), name(2), name(1)]);
    assert!(!root.join("copies").join(SITE).join(name(20)).exists());
}

#[test]
fn many_backups_of_one_day_push_no_other_day_out() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    round(root, SITE, &Shelf::with(&[1, 2, 3, 4, 5, 6, 7]), &plenty).unwrap();
    let mut shelf = Shelf::with(&[1, 2, 3, 4, 5, 6, 7]);
    for hour in 10..20 {
        shelf.files.insert(format!("2026-12-07T{hour}0000Z.sql.gz"), format!("pressed at {hour}").into_bytes());
    }
    assert_eq!(round(root, SITE, &shelf, &plenty), Ok(10));
    assert!((1..=7).all(|day| names(root).contains(&name(day))) && names(root).len() == 17);
}

#[test]
fn a_copy_that_was_cut_or_taken_away_counts_as_none() {
    let dir = TempDir::new("copies");
    let root = dir.path();
    let shelf = Shelf::with(&[1, 2]);
    round(root, SITE, &shelf, &plenty).unwrap();
    fs::write(root.join("copies").join(SITE).join(name(2)), "x").unwrap();
    assert_eq!(names(root), [name(1)]);
    assert_eq!(round(root, SITE, &shelf, &plenty), Ok(1), "it comes again");
    assert_eq!(names(root).len(), 2);
}

/// `say` answers on one end of a link of its own; returns the first words and the bytes that the other end got.
fn over_a_link(say: impl FnOnce(&mut Channel) -> io::Result<()> + Send) -> (String, Vec<u8>) {
    let (mut asks, mut answers) = crate::peers::channel::tests::pair();
    thread::scope(|scope| {
        scope.spawn(move || say(&mut answers));
        let soon = || Instant::now() + Duration::from_secs(20);
        let (_, first) = asks.receive(soon()).unwrap();
        let mut bytes = Vec::new();
        while let Ok((Kind::Data, piece)) = asks.receive(soon()) {
            bytes.extend_from_slice(&piece);
        }
        (String::from_utf8(first).unwrap(), bytes)
    })
}

#[test]
fn a_server_hands_out_the_backups_of_a_database_that_it_lends_and_no_other_file() {
    let dir = TempDir::new("copies");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", false, ""));
    start(&mut [&mut a, &mut b]);
    let base = dir.path().join("base");
    let folder = base.join("backups").join(HOST);
    fs::create_dir_all(&folder).unwrap();
    let whole = vec![7u8; 3 * PIECE + 5];
    fs::write(folder.join(name(1)), &whole).unwrap();
    fs::write(folder.join("index"), format!("{} {} {}\n", name(1), whole.len(), sha(&whole))).unwrap();
    fs::write(base.join("secret"), "nobody's business").unwrap();
    let list = |hub: &Hub, site: &str| over_a_link(|channel| list_from(hub, channel, &base, site));
    let file = |hub: &Hub, name: &str| over_a_link(|channel| file_from(hub, channel, &base, HOST, name));
    assert!(list(a.hub(), HOST).0.starts_with("refused"), "nothing is lent yet");
    let config = RelayConfig { site: HOST.to_string(), engine: BackendKind::MySql, mode: RelayMode::Text, address: Some("mysql://u@127.0.0.1:3306/d".to_string()), tls: TlsMode::Disabled, lend: true, ..RelayConfig::default() };
    save_config(&relay_dir_for(a.store.root(), HOST), &config).unwrap();
    let (word, text) = list(a.hub(), HOST);
    assert_eq!((word.as_str(), Backup::list(&String::from_utf8(text).unwrap()).len()), ("ok", 1));
    assert_eq!(file(a.hub(), &name(1)), ("ok".to_string(), whole));
    for bad in ["../../secret", "index", "", &name(2)] {
        assert_eq!(file(a.hub(), bad), ("refused it has no such backup".to_string(), Vec::new()), "{bad:?}");
    }
    assert!(list(a.hub(), "../x").0.starts_with("refused"));
}

#[test]
fn a_server_looks_for_the_backups_of_the_sites_whose_database_is_elsewhere() {
    let dir = TempDir::new("copies");
    let store = Store::new(dir.path().join("r"));
    for (site, tls) in [("a.example.org", "link:vps1"), ("b.example.org", "disabled"), ("c.example.org", "verify-system")] {
        let folder = store.ensure_site(site).unwrap().relay_dir();
        save_config(&folder, &RelayConfig { tls: TlsMode::parse(tls).unwrap(), ..RelayConfig::default() }).unwrap();
    }
    assert_eq!(elsewhere(&store), [("a.example.org".to_string(), "vps1".to_string())]);
}
