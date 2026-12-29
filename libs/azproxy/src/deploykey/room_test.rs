use std::{sync::mpsc, time::Duration};

use azlin_sdt::sdtfile::{self, OpenOptions};

use super::*;
use crate::{
    deploykey::{
        bed::{roomy, Bed, CLOSED, NOW},
        list::May,
        take::{take_in, tickets},
        ticket::Do,
    },
    fixtures::{authored, container_with, SITE},
};

/// The settings of a server that has less room than it should keep, whatever disk the test runs on.
pub(crate) fn full() -> Limits {
    Limits { free_disk_mb: u64::MAX / MIB, ..Limits::default() }
}

fn folders(site: &Store) -> usize {
    fs::read_dir(site.versions_dir()).unwrap().count()
}

#[test]
fn a_version_of_a_key_is_not_unpacked_on_a_full_disk_and_one_of_the_owner_is() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let before = folders(&bed.site);
    for (what, version) in [(Do::Preview, 2), (Do::Ask, 3), (Do::Live, 4)] {
        let (path, signed) = bed.package(&secret, what, version, CLOSED);
        let refused = take_in(&bed.site, &full(), NOW, &path, &signed).unwrap_err();
        assert_eq!((refused.code.as_str(), refused.exit), (NO_ROOM, exit::REFUSED), "{}", refused.message);
        assert_eq!((folders(&bed.site), tickets(&bed.site).len(), bed.live()), (before, 0, 1), "nothing is unpacked, and nothing stays");
    }
    // The same file again, when there is room.
    let (path, signed) = bed.package(&secret, Do::Live, 5, CLOSED);
    assert!(take_in(&bed.site, &full(), NOW, &path, &signed).is_err());
    assert!(take_in(&bed.site, &roomy(), NOW, &path, &signed).is_ok());
    // The owner puts a repaired version there, full or not.
    let (bytes, _) = container_with(&bed.publisher, &authored(CLOSED), SITE, 9, &[("index.html", b"<h1>repaired</h1>")]);
    let path = bed.dir.path().join("repair.sdt");
    fs::write(&path, bytes).unwrap();
    crate::push::accept(&bed.site, &full(), NOW, &path, crate::push::Put::AsSet).unwrap();
    assert_eq!(bed.live(), 9);
}

#[test]
fn the_unpacked_size_counts_and_not_the_one_of_the_package() {
    let bed = Bed::new();
    let zeros = vec![b' '; 900 * 1024];
    let files: Vec<(String, &[u8])> = (0..20).map(|at| (format!("{at}.txt"), zeros.as_slice())).chain([("index.html".to_string(), b"<h1>x</h1>".as_slice())]).collect();
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), *bytes)).collect();
    let (bytes, _) = container_with(&bed.publisher, &authored(CLOSED), SITE, 2, &files);
    let options = OpenOptions { limits: azlin_sdt::Limits::default(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: None };
    let size = unpacked(&sdtfile::open(&bytes, &options).unwrap());
    let all = 20 * 900 * 1024;
    // The files, the package that stays beside them, and the blocks; the description and the signature are files too.
    let package = bytes.len() as u64;
    assert!(size > all + package && size < all + package + 23 * BESIDE + 64 * 1024, "{size}");
}

#[test]
fn two_versions_do_not_count_the_same_room() {
    let bed = Bed::new();
    // With 0 nobody would look at the disk at all.
    let little = Limits { free_disk_mb: 1, ..Limits::default() };
    let first = take(&bed.site, 1, &little).unwrap();
    std::thread::scope(|scope| {
        let (sender, second) = mpsc::channel();
        let (site, little) = (&bed.site, &little);
        scope.spawn(move || sender.send(take(site, 1, little).is_ok()).unwrap());
        assert!(second.recv_timeout(Duration::from_millis(300)).is_err(), "the second waits until the first is on the disk");
        drop(first);
        assert_eq!(second.recv_timeout(Duration::from_secs(20)), Ok(true));
    });
    // One that has no room holds nobody up.
    assert_eq!(take(&bed.site, 1, &full()).unwrap_err().code, NO_ROOM);
    assert!(take(&bed.site, 1, &little).is_ok());
}

#[test]
fn the_owner_reads_that_the_disk_is_nearly_full() {
    let bed = Bed::new();
    assert_eq!(problem(&bed.proxy, &Limits { free_disk_mb: 1, ..Limits::default() }), None);
    let said = problem(&bed.proxy, &full()).unwrap();
    assert!(said.contains(" GiB of the disk are free, below ") && said.contains("deploy keys take nothing until there is room"), "{said}");
    let status = |mb: u64| {
        let mut out = Vec::new();
        let limits = Limits { free_disk_mb: mb, ..Limits::default() };
        crate::commands::status(&bed.proxy, &crate::config::Config::default(), &limits, NOW, None, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    assert!(status(u64::MAX / MIB).contains("disk          PROBLEM: "));
    assert!(status(1).contains(" GiB free (deploy keys leave 0.0 GiB"), "{}", status(1));
    // With 0 nobody looks, and a disk that does not say how full it is stops no key.
    let off = Limits { free_disk_mb: 0, ..Limits::default() };
    assert!(check(&bed.site, u64::MAX, &off).is_ok() && problem(&bed.proxy, &off).is_none());
}
