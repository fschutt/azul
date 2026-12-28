use super::*;

fn mount(from: &str, how: How, layer: &str) -> Mount {
    let folder = std::env::temp_dir();
    Mount::of_a_machine(&folder, "/x", how).unwrap().moved(PathBuf::from(from), PathBuf::from(layer))
}

#[test]
fn folders_in_each_other_go_over_once() {
    let mounts = [mount("/job/files", How::Write, ""), mount("/job/files/.git", How::Read, ""), mount("/store/cache", How::Over, ""), mount("/clone/.git", How::Covered(0), "/own/cover-0"), mount("/job/files/sub", How::Write, "")];
    let shown = Shown::of(&mounts);
    let folders: Vec<&Path> = shown.places.iter().map(|place| place.folder.as_path()).collect();
    assert_eq!(folders, [Path::new("/clone/.git"), Path::new("/job/files"), Path::new("/own/cover-0"), Path::new("/store/cache")]);
    assert_eq!(shown.places[1].rules, [(PathBuf::new(), Way::Both), (PathBuf::from(".git"), Way::In), (PathBuf::from("sub"), Way::Both)]);
    for closed in [0, 2, 3] {
        assert!(shown.places[closed].rules.iter().all(|(_, way)| *way == Way::In), "{closed}");
    }
    assert_eq!(shown.inside(Path::new("/job/files/sub")).unwrap(), Path::new("/disk/places/1/sub"));
    assert!(shown.inside(Path::new("/job/filesystem")).is_err());
}

#[test]
fn a_machine_has_no_network_and_only_one_disk_that_it_writes() {
    let made = settings(3, Limits::small(), Some("ld-linux-x86-64.so.2"));
    assert!(made.get("network-interfaces").is_none() && made.get("balloon").is_none());
    let drives = made["drives"].as_array().unwrap();
    assert_eq!(drives.iter().filter(|one| one["is_read_only"] == false).count(), 1);
    assert_eq!(drives.last().unwrap()["path_on_host"], "/vm/disk");
    let line = made["boot-source"]["boot_args"].as_str().unwrap();
    assert!(line.contains("panic=-1") && line.ends_with("/programs/azci __machine"), "{line}");
}

#[test]
fn a_step_whose_machine_is_gone_has_not_passed() {
    let mut stream = Vec::new();
    vm_wire::put_part(&mut stream, &Part::Out(b"all tests passed".to_vec())).unwrap();
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    assert_eq!(followed(&mut stream.as_slice(), 3, &mut out, &mut errors), Answer::BoxGone);
    assert_eq!(out, b"all", "no more than the step may print");
    vm_wire::put_part(&mut stream, &Part::End(Answer::Passed)).unwrap();
    assert_eq!(followed(&mut stream.as_slice(), 0, &mut out, &mut errors), Answer::Passed);
}

#[test]
fn only_the_end_of_what_a_kernel_prints_is_kept() {
    let mut tail = Tail::default();
    (0..100).for_each(|_| tail.add(&[b'x'; 1000]));
    tail.add(b"\x1b[2Jpanic\n");
    assert_eq!(tail.0.len(), MOST_SAID);
    assert!(tail.text().ends_with("[2Jpanic\n") && !tail.text().contains('\x1b'));
}
