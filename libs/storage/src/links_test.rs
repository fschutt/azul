//! What a member of a shared folder can do with a link in it, and what the person can still do with the links of their own.

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use super::{SharedFolders, LEADS_OUT};
use crate::{testing::TempDir, transfer::copy_object, ByteRange, Drive, DriveError, Limit, ListRequest, LocalDrive};

/// `home/` with the synced folder `home/Team`, and `private/` beside it, where no drive writes.
struct Bed {
    disk: TempDir,
}

impl Bed {
    fn new(name: &str) -> Bed {
        let disk = TempDir::new(&format!("links-{name}"));
        fs::create_dir_all(disk.path().join("home/Team/docs")).unwrap();
        fs::create_dir_all(disk.path().join("private/more")).unwrap();
        fs::write(disk.path().join("private/key.txt"), b"secret").unwrap();
        fs::write(disk.path().join("home/Team/docs/june.txt"), b"june").unwrap();
        Bed { disk }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.disk.path().join(name)
    }

    /// A link at `name` with the text `text`.
    fn link(&self, name: &str, text: impl AsRef<Path>) {
        symlink(text, self.at(name)).unwrap();
    }

    /// Links that a member can put into the folder `folder`, which is so many folders below the disk of the test.
    fn hostile(&self, folder: &str, depth: usize) {
        let up = "../".repeat(depth);
        self.link(&format!("{folder}/plans"), self.at("private"));
        self.link(&format!("{folder}/key.txt"), self.at("private/key.txt"));
        self.link(&format!("{folder}/climbs"), format!("{up}private"));
        self.link(&format!("{folder}/hop"), "docs");
        // `hop` is a link to `docs`, so the first `..` leaves `docs` and not the folder; the text says nothing about it
        self.link(&format!("{folder}/later"), format!("hop/{up}../private"));
        self.link(&format!("{folder}/twice"), "plans");
    }
}

fn leads_out<T: std::fmt::Debug>(result: Result<T, DriveError>) -> bool {
    matches!(&result, Err(DriveError::InvalidKey { reason, .. }) if *reason == LEADS_OUT)
}

/// Every call of `drive` with a key that goes over one of the [`Bed::hostile`] links in the folder `at` of the drive.
fn nothing_goes_out(bed: &Bed, drive: &LocalDrive, at: &str) {
    for link in ["plans", "climbs", "later", "twice"] {
        let link = format!("{at}{link}");
        let (file, folder, new) = (format!("{link}/key.txt"), format!("{link}/"), format!("{link}/new.txt"));
        assert!(leads_out(drive.list(&ListRequest::folder(&folder))), "{link}: a listing");
        assert!(leads_out(drive.list(&ListRequest::recursive(&folder))), "{link}: a listing of all below");
        assert!(leads_out(drive.get(&file)), "{link}: a read");
        assert!(leads_out(drive.get_limited(&file, Limit::new("test", 100))), "{link}: a read with a limit");
        assert!(leads_out(drive.get_range(&file, ByteRange { start: 0, end: None })), "{link}: a range");
        assert!(leads_out(drive.head(&file)), "{link}: the size");
        assert!(leads_out(drive.metadata(&file)), "{link}: the properties");
        assert_eq!(drive.local_path(&file), None, "{link}: a path for another program");
        assert_eq!(drive.local_path(&folder), None, "{link}: a folder for another program");
        assert!(leads_out(drive.copy(&file, &format!("{at}docs/copy.txt"))), "{link}: a copy");
        assert!(leads_out(drive.put(&new, b"x")), "{link}: a write");
        assert!(leads_out(drive.put_from(&new, &mut &b"x"[..])), "{link}: a streamed write");
        assert!(leads_out(drive.create_folder(&format!("{link}/new/"))), "{link}: a folder");
        assert!(leads_out(drive.rename(&file, &format!("{at}docs/moved.txt"))), "{link}: a rename out of it");
        assert!(leads_out(drive.rename(&format!("{at}docs/june.txt"), &new)), "{link}: a rename into it");
        assert!(leads_out(drive.delete(&file)), "{link}: a delete");
        assert!(leads_out(drive.delete_folder(&format!("{link}/more/"))), "{link}: a delete of a folder");
        assert!(leads_out(drive.remove_empty_folder(&format!("{link}/more/"))), "{link}: an empty folder");
    }
    let file = format!("{at}key.txt");
    assert!(leads_out(drive.get(&file)) && leads_out(drive.head(&file)), "the file itself is a link");
    assert_eq!(drive.local_path(&file), None);
    let bucket = LocalDrive::new(bed.at("bucket"));
    assert!(leads_out(copy_object(drive, &file, None, &bucket, "sent.txt", &mut |_| {})), "sent to another drive");
    let below: Vec<String> = drive.list(&ListRequest::recursive(at)).unwrap().objects.into_iter().map(|object| object.key).collect();
    assert_eq!(below, [format!("{at}docs/june.txt")], "what a copy or an archive of the folder takes");
    let mut private: Vec<_> = fs::read_dir(bed.at("private")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    private.sort();
    assert_eq!(private, ["key.txt", "more"]);
    assert_eq!(fs::read(bed.at("private/key.txt")).unwrap(), b"secret");
}

#[test]
fn a_link_of_a_member_in_the_data_tree_leads_nowhere_outside() {
    let bed = Bed::new("data");
    bed.hostile("home/Team", 2);
    nothing_goes_out(&bed, &LocalDrive::new(bed.at("home/Team")), "");
    nothing_goes_out(&bed, &LocalDrive::without_manifest(bed.at("home/Team")).links_inside(), "");
    // the manifest is the list that a sync goes by
    let drive = LocalDrive::new(bed.at("home/Team"));
    drive.refresh_manifest().unwrap();
    assert!(drive.manifest().unwrap().get("key.txt").is_none());
}

#[test]
fn a_link_in_the_data_tree_can_be_renamed_replaced_and_deleted() {
    let bed = Bed::new("itself");
    bed.hostile("home/Team", 2);
    let drive = LocalDrive::new(bed.at("home/Team"));
    let shown = drive.list(&ListRequest::folder("")).unwrap();
    assert!(shown.objects.iter().any(|object| object.key == "key.txt") && shown.folders.contains(&"plans/".to_string()), "the person sees what is there");
    drive.rename("key.txt", "docs/other.txt").unwrap();
    assert!(fs::symlink_metadata(bed.at("home/Team/docs/other.txt")).unwrap().file_type().is_symlink());
    drive.put("docs/other.txt", b"mine").unwrap();
    assert_eq!(drive.get("docs/other.txt").unwrap(), b"mine");
    drive.delete("plans").unwrap();
    assert!(fs::symlink_metadata(bed.at("home/Team/plans")).is_err());
    assert_eq!(fs::read(bed.at("private/key.txt")).unwrap(), b"secret");
}

#[test]
fn a_link_to_a_place_in_the_same_folder_is_followed() {
    let bed = Bed::new("inside");
    bed.link("home/Team/latest", "docs");
    bed.link("home/Team/docs/up", "../docs/june.txt");
    bed.link("home/Team/whole", bed.at("home/Team/docs"));
    bed.link("home/Team/again", "latest/../docs");
    let shared = SharedFolders::default();
    shared.set(vec![bed.at("home/Team")]);
    for (drive, at) in [(LocalDrive::new(bed.at("home/Team")), ""), (LocalDrive::without_manifest(bed.at("home")).beside(shared), "Team/")] {
        for file in ["latest/june.txt", "docs/up", "whole/june.txt", "again/june.txt", "latest/up"] {
            assert_eq!(drive.get(&format!("{at}{file}")).unwrap(), b"june", "{at}{file}");
        }
        assert_eq!(drive.list(&ListRequest::folder(&format!("{at}latest/"))).unwrap().objects.len(), 2);
        drive.put(&format!("{at}latest/new.txt"), b"new").unwrap();
        assert_eq!(fs::read(bed.at("home/Team/docs/new.txt")).unwrap(), b"new");
        drive.delete(&format!("{at}latest/new.txt")).unwrap();
    }
}

#[test]
fn a_circle_of_links_is_no_way() {
    let bed = Bed::new("circle");
    bed.link("home/Team/a", "b");
    bed.link("home/Team/b", "a");
    let drive = LocalDrive::new(bed.at("home/Team"));
    assert!(matches!(drive.get("a"), Err(DriveError::InvalidKey { .. })));
    assert!(matches!(drive.list(&ListRequest::folder("b/")), Err(DriveError::InvalidKey { .. })));
    drive.delete("a").unwrap();
}

/// Home has links of the person, and a synced folder with links of others.
#[test]
fn the_links_of_the_person_are_followed_and_those_in_a_synced_folder_are_not() {
    let bed = Bed::new("home");
    bed.hostile("home/Team", 2);
    // hers: to a place outside of home, to the synced folder, and to a folder in it
    bed.link("home/Mine", bed.at("private"));
    bed.link("home/short", "Team");
    fs::create_dir(bed.at("away")).unwrap();
    bed.link("away/deep", "../home/Team/docs");
    bed.link("home/far", bed.at("away/deep"));
    let shared = SharedFolders::default();
    let home = LocalDrive::without_manifest(bed.at("home")).beside(shared.clone());
    assert_eq!(home.get("Team/plans/key.txt").unwrap(), b"secret", "a folder that is not synced is hers");

    // it is synced from now on, and the drive was open before
    shared.set(vec![bed.at("home/Team")]);
    assert_eq!(home.get("Mine/key.txt").unwrap(), b"secret");
    assert_eq!(home.get("far/june.txt").unwrap(), b"june");
    home.put("Mine/new.txt", b"x").unwrap();
    home.delete("Mine/new.txt").unwrap();
    nothing_goes_out(&bed, &home, "Team/");
    for way in ["short/plans/key.txt", "short/key.txt", "short/later/key.txt"] {
        assert!(leads_out(home.get(way)), "{way}");
    }
    bed.link("home/Team/docs/out", bed.at("private"));
    assert!(leads_out(home.get("far/out/key.txt")), "over a link of hers that begins inside");

    // a drive on a folder inside the synced one, also when its own path is a link
    for root in ["home/Team", "home/Team/docs", "home/short"] {
        let drive = LocalDrive::without_manifest(bed.at(root)).beside(shared.clone());
        let way = if root.ends_with("docs") { "out/key.txt" } else { "plans/key.txt" };
        assert!(leads_out(drive.get(way)), "{root}");
    }
}

/// One folder of a drive in a folder of another one: the members of the inner one do not get the files of the outer one.
#[test]
fn a_link_leads_from_one_synced_folder_into_no_other() {
    let bed = Bed::new("two");
    fs::create_dir(bed.at("home/Team/guests")).unwrap();
    bed.link("home/Team/guests/docs", "../docs");
    let shared = SharedFolders::default();
    shared.set(vec![bed.at("home/Team"), bed.at("home/Team/guests")]);
    let home = LocalDrive::without_manifest(bed.at("home")).beside(shared);
    assert!(leads_out(home.get("Team/guests/docs/june.txt")));
    assert_eq!(home.get("Team/docs/june.txt").unwrap(), b"june");
}
