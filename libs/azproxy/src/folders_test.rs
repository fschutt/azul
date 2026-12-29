use azul_storage::testing::TempDir;

use super::*;

fn bench() -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-folders");
    let home = Home::new(dir.path().join("home"));
    (dir, home)
}

fn binding(host: &str, network: &str, folder: &Path, staging: Staging) -> Binding {
    Binding { host: host.to_string(), network: network.to_string(), folder: folder.to_path_buf(), staging }
}

#[test]
fn a_folder_is_remembered_for_its_site_and_read_back() {
    let (dir, home) = bench();
    assert_eq!(read(&home, "a.test").unwrap(), None);
    let one = binding("a.test", "main", &dir.path().join("site"), Staging::New);
    write(&home, &one).unwrap();
    assert_eq!(read(&home, "a.test").unwrap(), Some(one.clone()));
    write(&home, &Binding { staging: Staging::Staged, ..one.clone() }).unwrap();
    assert_eq!(read(&home, "a.test").unwrap().unwrap().staging, Staging::Staged, "a second write replaces the first");
    assert_eq!(std::fs::read_to_string(home.folder_file("a.test")).unwrap(), format!("azproxy-folder 1\nnetwork main\nmode staged\nfolder {}\n", dir.path().join("site").display()));
    write(&home, &Binding { staging: Staging::Auto, ..one }).unwrap();
    assert_eq!(read(&home, "a.test").unwrap().unwrap().staging, Staging::Auto);
}

#[test]
fn the_sites_of_a_folder_are_found_by_the_folder_whichever_way_it_is_written() {
    let (dir, home) = bench();
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    write(&home, &binding("b.test", "main", &site, Staging::New)).unwrap();
    write(&home, &binding("a.test", "other", &normal(&site), Staging::Staged)).unwrap();
    write(&home, &binding("c.test", "main", &dir.path().join("elsewhere"), Staging::New)).unwrap();
    let found = of_folder(&home, &site.join("..").join("site")).unwrap();
    assert_eq!(found.iter().map(|one| one.host.as_str()).collect::<Vec<_>>(), ["a.test", "b.test"]);
    assert!(of_folder(&home, &dir.path().join("none")).unwrap().is_empty());
    let (_other, empty) = bench();
    assert!(of_folder(&empty, &site).unwrap().is_empty(), "a computer that remembers nothing finds nothing");
}

#[test]
fn the_folder_of_a_bare_file_name_is_the_one_you_are_in() {
    let parent = Path::new("site.sdt").parent().unwrap();
    assert_eq!(normal(parent), std::env::current_dir().unwrap().canonicalize().unwrap());
}

#[test]
fn the_sites_of_a_network_are_found_by_its_name_sorted_by_host() {
    let (dir, home) = bench();
    let site = dir.path().join("site");
    write(&home, &binding("b.test", "main", &site, Staging::New)).unwrap();
    write(&home, &binding("a.test", "main", &site, Staging::Staged)).unwrap();
    write(&home, &binding("c.test", "apps", &site, Staging::Auto)).unwrap();
    let found = of_network(&home, "main").unwrap();
    assert_eq!(found.iter().map(|one| one.host.as_str()).collect::<Vec<_>>(), ["a.test", "b.test"]);
    assert_eq!(of_network(&home, "apps").unwrap().len(), 1);
    assert!(of_network(&home, "other").unwrap().is_empty());
    let (_other, empty) = bench();
    assert!(of_network(&empty, "main").unwrap().is_empty(), "a computer that remembers no site finds none");
}

#[test]
fn a_file_that_is_not_what_is_written_is_a_config_failure_and_does_not_stop_the_search_for_a_folder() {
    let (dir, home) = bench();
    let site = dir.path().join("site");
    write(&home, &binding("good.test", "main", &site, Staging::New)).unwrap();
    for text in ["", "azproxy-folder 2\n", "azproxy-folder 1\nnetwork \nmode new\nfolder /x\n", "azproxy-folder 1\nnetwork main\nmode maybe\nfolder /x\n", "azproxy-folder 1\nnetwork main\nmode new\nfolder relative\n", "azproxy-folder 1\nnetwork main\nmode new\nfolder /x\nmore\n"] {
        std::fs::write(home.folder_file("bad.test"), text).unwrap();
        assert_eq!(read(&home, "bad.test").unwrap_err().exit, 78, "{text:?}");
        assert_eq!(of_folder(&home, &site).unwrap().len(), 1, "{text:?}");
        let found = remembered(&home).unwrap();
        assert!(found.sites.len() == 1 && found.more == 0 && found.unread.len() == 1 && found.unread[0].contains("bad.test"), "{text:?}: {found:?}");
    }
}

#[test]
fn a_folder_with_a_control_character_in_its_name_is_not_remembered() {
    let (_dir, home) = bench();
    let refused = write(&home, &binding("a.test", "main", Path::new("/srv/bad\nname"), Staging::New)).unwrap_err();
    assert_eq!(refused.exit, 64);
    assert!(!home.folder_file("a.test").exists());
}
