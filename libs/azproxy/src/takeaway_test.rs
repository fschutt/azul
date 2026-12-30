use azul_storage::testing::TempDir;

use super::*;

pub(super) static HOST: &str = "shop.example.org";

pub(super) fn write(root: &Path, path: &str, text: &str) {
    let path = if path.is_empty() { root.to_path_buf() } else { root.join(path) };
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Where the runner has the files of the network that the server of these tests is in.
pub(super) fn apps(runner: &Path) -> PathBuf {
    crate::runner_says::home_in(runner, &Store::new("/"))
}

/// A server with one website that has everything, and one that was taken away before.
pub(super) fn server() -> (TempDir, PathBuf, PathBuf) {
    let dir = TempDir::new("azproxy-takeaway");
    let (root, runner) = (dir.path().join("azproxy"), dir.path().join("azrun"));
    let site = Store::new(root.join("sites").join(HOST));
    let [v1, v2, v4, v5] = [1, 2, 4, 5].map(|number| format!("{number:020}-{}", "ab".repeat(32)));
    write(site.root(), &format!("versions/{v1}/index.html"), "old");
    write(site.root(), &format!("versions/{v2}/{SIGNED_FILE}"), "signed");
    write(&site.bundle_file(), "", "");
    write(&crate::visitor::journal::file(&site), "", "");
    write(&crate::visitor::access::file(&site), "", "people");
    for (name, value) in [("APP_KEY", "a"), ("DB_PASSWORD", "b"), (crate::outside::settings::FILE, "c")] {
        write(&root, &format!("secrets/{HOST}/{name}"), value);
    }
    write(&root, "secrets/.made/x", "note");
    let apps = apps(&runner);
    write(&apps, &format!("mounts/{HOST}/uploads/2026/a.jpg"), "picture");
    write(&apps, &format!("mounts/{HOST}/data.sqlite"), "database");
    write(&apps, &format!("old/{HOST}/a.jpg"), "before");
    write(&root, &format!("sites/.removed/blog.example.org-1700000000/versions/{v4}/index.html"), "blog");
    write(&root, &format!("sites/.removed/blog.example.org-1700000000-2/versions/{v5}/index.html"), "newer blog");
    (dir, root, runner)
}

#[test]
fn a_removed_folder_names_its_host() {
    assert_eq!(host_of_removed("a-b.example.org-1700000000"), Some(("a-b.example.org", 1_700_000_000, 0)));
    assert_eq!(host_of_removed("a.example.org-1700000000-2"), Some(("a.example.org", 1_700_000_000, 2)));
    assert_eq!(host_of_removed("a.example.org"), None);
}

#[test]
fn the_list_has_every_website_with_what_is_kept_and_what_goes() {
    let (_dir, root, runner) = server();
    let listing = look(&Store::new(&root), Some(&runner), None).unwrap();
    let hosts: Vec<(&str, Standing)> = listing.sites.iter().map(|site| (site.host.as_str(), site.standing)).collect();
    assert_eq!(hosts, [("blog.example.org", Standing::TakenAway), (HOST, Standing::Here)]);
    assert_eq!(listing.sites[0].version.map(|(number, _)| number), Some(5), "the newest of the removed folders");
    let shop = &listing.sites[1];
    assert_eq!(shop.version.map(|(number, _)| number), Some(2));
    assert_eq!(shop.data.iter().map(|(name, amount)| (name.as_str(), amount.files)).collect::<Vec<_>>(), [("data.sqlite", 1), ("uploads", 1)]);
    assert_eq!((shop.replaced.files, shop.keys.clone(), shop.certificate), (1, vec!["APP_KEY".to_string()], true));
    assert!(shop.passwords.contains(&"DB_PASSWORD".to_string()) && shop.passwords.len() == 2, "{shop:?}");
    assert!(shop.access && !listing.sites[0].access && shop.kept_text().contains("the settings of the sign-in"), "{}", shop.kept_text());
    assert_eq!(Listing::parse(&listing.to_json().to_string()), Some(listing.clone()));
    assert_eq!(look(&Store::new(&root), Some(&runner), Some(HOST)).unwrap().sites.len(), 1);
}

#[test]
fn a_link_and_a_folder_of_nobody_end_the_list() {
    let (_dir, root, runner) = server();
    write(&apps(&runner), "mounts/Not A Site/file", "x");
    assert_eq!(look(&Store::new(&root), Some(&runner), None).unwrap_err().code, "unknown-folder");
    let (dir, root, runner) = server();
    fs::rename(apps(&runner).join("mounts"), dir.path().join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("elsewhere"), apps(&runner).join("mounts")).unwrap();
    assert_eq!(look(&Store::new(&root), Some(&runner), None).unwrap_err().code, "link");
}

#[test]
fn only_what_opens_a_door_elsewhere_goes_with_a_website() {
    let (_dir, root, _) = server();
    fs::rename(root.join("sites").join(HOST), root.join(format!("sites/.removed/{HOST}-1800000000"))).unwrap();
    let gone = doors(&Store::new(&root), HOST).unwrap();
    assert!(gone.iter().all(|path| path.exists()), "{gone:?}");
    let ends: Vec<&str> = gone.iter().filter_map(|path| path.file_name()?.to_str()).collect();
    assert!(ends.contains(&"DB_PASSWORD") && !ends.contains(&"APP_KEY") && gone.len() == 3, "{gone:?}");
    assert!(doors(&Store::new(&root), "blog.example.org").unwrap().is_empty());
}

/// What an older folder of the site called the password of its relay can be a key of the app by now: the list and the removal read the same folder.
#[test]
fn the_newest_settings_of_the_relay_say_which_name_is_a_password() {
    let (_dir, root, runner) = server();
    let relay = |folder: &str, name: &str| write(&root, &format!("sites/{folder}/relay/config.toml"), &format!("secret_name = \"{name}\"\n"));
    for name in ["OLD_WORD", "NEW_WORD"] {
        write(&root, &format!("secrets/{HOST}/{name}"), "x");
    }
    relay(&format!(".removed/{HOST}-1700000000"), "OLD_WORD");
    relay(HOST, "NEW_WORD");
    assert!(Store::new(root.join("sites").join(HOST)).relay_dir().join("config.toml").is_file());
    let shop = look(&Store::new(&root), Some(&runner), Some(HOST)).unwrap().sites.remove(0);
    assert!(shop.passwords.contains(&"NEW_WORD".to_string()) && shop.keys.contains(&"OLD_WORD".to_string()), "{shop:?}");
    fs::rename(root.join("sites").join(HOST), root.join(format!("sites/.removed/{HOST}-1800000000"))).unwrap();
    let gone: Vec<String> = doors(&Store::new(&root), HOST).unwrap().iter().filter_map(|path| Some(path.file_name()?.to_str()?.to_string())).collect();
    assert!(gone.contains(&"NEW_WORD".to_string()) && !gone.contains(&"OLD_WORD".to_string()), "{gone:?}");
}
