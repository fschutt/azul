use super::*;

#[test]
fn a_file_is_told_from_another_one_in_its_place() {
    let folder = std::env::temp_dir().join(format!("azos-fs-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let (one, two) = (folder.join("one"), folder.join("two"));
    fs::write(&one, "1").unwrap();
    fs::write(&two, "2").unwrap();
    let open = File::open(&one).unwrap();
    assert_eq!(identity(&one).unwrap(), identity_of(&open).unwrap());
    assert_ne!(identity(&one).unwrap(), identity(&two).unwrap());
    assert!(identity(&folder).is_ok() && identity(&folder.join("three")).is_err());
    assert!(free(&folder).unwrap() > 0);
    lend(&one, &folder.join("lent")).unwrap();
    assert_eq!(fs::read_to_string(folder.join("lent")).unwrap(), "1");
    drop(open);
    fs::remove_dir_all(&folder).unwrap();
}
