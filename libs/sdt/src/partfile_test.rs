use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;

use super::*;

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    found.sort();
    found
}

#[test]
fn the_bytes_are_in_the_target_after_the_commit_and_no_part_file_is_left() {
    let dir = TempDir::new("sdt-part");
    let target = dir.path().join("page.sdt");
    let mut rng = SeqRng::counting(1, 64);
    let mut part = PartFile::create(&target, &mut rng).unwrap();
    assert!(part.part_path().file_name().unwrap().to_string_lossy().starts_with(".page.sdt.part-"));
    part.write_all(b"bytes").unwrap();
    assert!(!target.exists());
    part.commit().unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"bytes");
    assert_eq!(names(dir.path()), ["page.sdt"]);
}

#[test]
fn a_part_file_that_is_dropped_is_removed_and_the_old_target_stays() {
    let dir = TempDir::new("sdt-part");
    let target = dir.path().join("page.sdt");
    fs::write(&target, b"old").unwrap();
    let mut rng = SeqRng::counting(1, 64);
    let mut part = PartFile::create(&target, &mut rng).unwrap();
    part.write_all(b"new").unwrap();
    drop(part);
    assert_eq!(fs::read(&target).unwrap(), b"old");
    assert_eq!(names(dir.path()), ["page.sdt"]);
}

#[test]
fn an_existing_target_file_is_replaced_by_the_commit() {
    let dir = TempDir::new("sdt-part");
    let target = dir.path().join("page.sdt");
    fs::write(&target, b"old").unwrap();
    let mut rng = SeqRng::counting(1, 64);
    let mut part = PartFile::create(&target, &mut rng).unwrap();
    part.write_all(b"new").unwrap();
    part.commit().unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"new");
}

#[test]
fn a_file_at_the_part_name_is_never_written_through() {
    let dir = TempDir::new("sdt-part");
    let target = dir.path().join("page.sdt");
    let mut first = SeqRng::counting(1, 64);
    let squat = dir.path().join(format!(".page.sdt.part-{}", hex(&[1, 2, 3, 4, 5, 6, 7, 8])));
    fs::write(&squat, b"theirs").unwrap();
    let mut part = PartFile::create(&target, &mut first).unwrap();
    assert_ne!(part.part_path(), squat);
    part.write_all(b"mine").unwrap();
    part.commit().unwrap();
    assert_eq!(fs::read(&squat).unwrap(), b"theirs");
}

#[cfg(unix)]
#[test]
fn a_link_at_the_part_name_is_refused_not_followed() {
    let dir = TempDir::new("sdt-part");
    let target = dir.path().join("page.sdt");
    let victim = dir.path().join("victim.txt");
    fs::write(&victim, b"keep").unwrap();
    let link = dir.path().join(format!(".page.sdt.part-{}", hex(&[1, 2, 3, 4, 5, 6, 7, 8])));
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    let mut rng = SeqRng::counting(1, 8 * 8);
    let mut part = PartFile::create(&target, &mut rng).unwrap();
    part.write_all(b"mine").unwrap();
    part.commit().unwrap();
    assert_eq!(fs::read(&victim).unwrap(), b"keep");
}

#[test]
fn a_folder_that_does_not_exist_and_a_folder_as_target_are_named() {
    let dir = TempDir::new("sdt-part");
    let mut rng = SeqRng::counting(1, 64);
    let missing = PartFile::create(&dir.path().join("nope").join("page.sdt"), &mut rng).unwrap_err();
    assert_eq!(missing.code, "sdt-out-folder");
    assert!(missing.detail.contains("nope"), "{missing}");
    let folder = PartFile::create(dir.path(), &mut rng).unwrap_err();
    assert_eq!(folder.code, "sdt-out-kind");
}

#[test]
fn a_failing_random_source_is_an_error_not_a_guess() {
    let dir = TempDir::new("sdt-part");
    let mut rng = SeqRng::new(&[]);
    assert_eq!(PartFile::create(&dir.path().join("page.sdt"), &mut rng).unwrap_err().code, "sdt-rng");
}

#[test]
fn a_new_name_is_never_taken_from_a_file_that_came_in_between() {
    let dir = TempDir::new("sdt-partfile-new");
    let target = dir.path().join("azproxy.json");
    let mut part = PartFile::create(&target, &mut SeqRng::counting(1, 64)).unwrap();
    part.write_all(b"made").unwrap();
    fs::write(&target, "mine").unwrap();
    let error = part.commit_new().unwrap_err();
    assert_eq!((error.code, fs::read_to_string(&target).unwrap().as_str()), ("sdt-out-kind", "mine"));
    fs::remove_file(&target).unwrap();
    let mut part = PartFile::create(&target, &mut SeqRng::counting(1, 64)).unwrap();
    part.write_all(b"made").unwrap();
    part.commit_new().unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "made");
    let names: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["azproxy.json"], "no part file stays");
}

#[cfg(unix)]
#[test]
fn a_private_part_file_is_read_by_its_owner_alone_and_so_is_the_target() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("sdt-part");
    let target = dir.path().join("list.txt");
    let mut part = PartFile::create_private(&target, &mut SeqRng::counting(1, 64)).unwrap();
    part.write_all(b"mine").unwrap();
    assert_eq!(fs::metadata(part.part_path()).unwrap().permissions().mode() & 0o777, 0o600);
    part.commit().unwrap();
    assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
}
