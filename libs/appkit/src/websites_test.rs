use azul_storage::testing::TempDir;

use super::*;

#[test]
fn a_folder_is_known_after_its_deploy_and_no_more_when_its_page_is_gone() {
    let dir = TempDir::new("appkit-websites");
    let azlin = dir.path();
    let garden = Path::new("/home/ada/garden");
    assert_eq!(host_of(azlin, garden), None);
    forget(azlin, "garden.example").unwrap();
    assert!(!azlin.join(FILE).exists(), "nothing to forget writes no file");

    remember(azlin, garden, "garden.example").unwrap();
    remember(azlin, Path::new("/home/ada/blog"), "blog.example").unwrap();
    assert_eq!(host_of(azlin, garden).as_deref(), Some("garden.example"));
    assert_eq!(host_of(azlin, Path::new("/home/ada")), None, "the folder above it is another one");

    // the newest deploy counts, and the page has one folder
    remember(azlin, garden, "shop.example").unwrap();
    assert_eq!(host_of(azlin, garden).as_deref(), Some("shop.example"));
    remember(azlin, Path::new("/home/ada/shop"), "shop.example").unwrap();
    assert_eq!(host_of(azlin, garden).as_deref(), Some("garden.example"));

    forget(azlin, "garden.example").unwrap();
    assert_eq!(host_of(azlin, garden), None);
    assert_eq!(read(azlin).len(), 2);
}

#[test]
fn the_list_has_an_end_and_a_broken_one_is_empty() {
    let dir = TempDir::new("appkit-websites-many");
    let azlin = dir.path();
    let list: Vec<Website> = (0..MOST + 9).map(|nr| Website { folder: PathBuf::from(format!("/sites/{nr}")), host: format!("{nr}.example") }).collect();
    write_json(&azlin.join(FILE), &list).unwrap();
    assert_eq!(read(azlin).len(), MOST);
    remember(azlin, Path::new("/sites/new"), "new.example").unwrap();
    let kept = read(azlin);
    assert_eq!((kept.len(), kept[0].host.as_str()), (MOST, "new.example"));

    std::fs::write(azlin.join(FILE), "{ not a list").unwrap();
    assert_eq!(read(azlin), []);
    remember(azlin, Path::new("/sites/new"), "new.example").unwrap();
    assert_eq!(read(azlin).len(), 1);
}
