use azul_storage::testing::TempDir;

use super::*;
use crate::{certs::join_bundle, pki};

/// A state folder as the first version left it: every item of the list, with a file in it, and a key.
fn old_layout(dir: &TempDir, hosts: Option<&[&str]>) -> Store {
    let proxy = Store::new(dir.path().join("state"));
    perm::make_private_dir(proxy.root()).unwrap();
    std::fs::write(proxy.bridge_key_file(), b"key").unwrap();
    for name in OLD_ITEMS {
        let path = proxy.root().join(name);
        match name {
            "place.txt" | "drive.json" => std::fs::write(&path, name).unwrap(),
            "tls" => {
                std::fs::create_dir_all(&path).unwrap();
                if let Some(hosts) = hosts {
                    let made = pki::make(hosts, pki::LONG, 1);
                    std::fs::write(path.join("bundle.pem"), join_bundle(&made.chain_pem, &made.key_pem)).unwrap();
                }
            }
            _ => {
                std::fs::create_dir_all(path.join("inner")).unwrap();
                std::fs::write(path.join("inner").join("file"), name).unwrap();
            }
        }
    }
    proxy
}

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

#[test]
fn a_proxy_of_the_first_version_moves_everything_into_the_site_its_certificate_names() {
    let dir = TempDir::new("azproxy-migrate");
    let proxy = old_layout(&dir, Some(&["example.test"]));
    assert!(has_old_layout(&proxy));
    let done = run(&proxy).unwrap().unwrap();
    assert_eq!(done.host, "example.test");
    assert_eq!(done.moved, names(&OLD_ITEMS));
    assert!(done.left.is_empty());
    let site = proxy.site("example.test").unwrap();
    for name in OLD_ITEMS {
        assert!(!proxy.root().join(name).exists(), "{name} is still in the folder of the proxy");
        assert!(site.root().join(name).exists(), "{name} is not in the folder of the site");
    }
    assert_eq!(std::fs::read(site.root().join("versions").join("inner").join("file")).unwrap(), b"versions");
    assert!(site.bundle_file().is_file());
    assert_eq!(std::fs::read(proxy.bridge_key_file()).unwrap(), b"key", "the key of the proxy stays where it is");
    assert_eq!(proxy.site_names(), ["example.test"]);
    assert!(!has_old_layout(&proxy));
    assert_eq!(run(&proxy).unwrap(), None, "a second run finds nothing to move");
}

#[test]
fn the_first_exact_name_of_the_certificate_is_the_host_and_a_wildcard_is_not() {
    let dir = TempDir::new("azproxy-migrate");
    let proxy = old_layout(&dir, Some(&["*.pages.test", "www.pages.test", "other.test"]));
    assert_eq!(run(&proxy).unwrap().unwrap().host, "www.pages.test");
}

#[test]
fn a_proxy_without_a_certificate_or_with_one_that_is_no_certificate_gets_the_site_localhost() {
    let dir = TempDir::new("azproxy-migrate");
    let proxy = old_layout(&dir, None);
    assert_eq!(run(&proxy).unwrap().unwrap().host, NO_HOST);
    assert!(proxy.site(NO_HOST).unwrap().place_file().is_file());

    let dir = TempDir::new("azproxy-migrate");
    let proxy = old_layout(&dir, None);
    std::fs::write(proxy.root().join("tls").join("bundle.pem"), b"this is not a certificate").unwrap();
    assert_eq!(run(&proxy).unwrap().unwrap().host, NO_HOST);
}

#[test]
fn a_move_that_stopped_is_finished_by_the_next_run_with_the_same_host() {
    let dir = TempDir::new("azproxy-migrate");
    let proxy = old_layout(&dir, Some(&["example.test"]));
    // The first run got as far as the first three items and stopped.
    let site = proxy.site("example.test").unwrap();
    perm::make_private_dir(&proxy.sites_dir()).unwrap();
    perm::make_private_dir(site.root()).unwrap();
    for name in &OLD_ITEMS[..3] {
        std::fs::rename(proxy.root().join(name), site.root().join(name)).unwrap();
    }
    assert!(has_old_layout(&proxy));
    let done = run(&proxy).unwrap().unwrap();
    assert_eq!(done.host, "example.test", "the certificate is the last item, so it is still there to say the host");
    assert_eq!(done.moved, names(&OLD_ITEMS[3..]));
    assert!(!has_old_layout(&proxy));
    assert_eq!(proxy.site_names(), ["example.test"], "no second site was made");
}

#[test]
fn an_empty_folder_of_the_site_is_replaced_and_a_name_that_both_places_have_is_left_and_said() {
    let dir = TempDir::new("azproxy-migrate");
    let proxy = old_layout(&dir, Some(&["example.test"]));
    let site = proxy.site("example.test").unwrap();
    perm::make_private_dir(&proxy.sites_dir()).unwrap();
    // `site.ensure()` of an earlier command made these two empty; `place.txt` has content that must not be lost.
    std::fs::create_dir_all(site.state_dir()).unwrap();
    std::fs::create_dir_all(site.incoming_dir()).unwrap();
    std::fs::write(site.place_file(), "the newer place").unwrap();
    let done = run(&proxy).unwrap().unwrap();
    assert_eq!(done.left, names(&["place.txt"]));
    assert_eq!(done.moved, names(&["drive.json", "state", "incoming", "versions", "tls"]));
    assert_eq!(std::fs::read(site.place_file()).unwrap(), b"the newer place", "the file of the site is not touched");
    assert_eq!(std::fs::read(proxy.root().join("place.txt")).unwrap(), b"place.txt", "and the old one is left where it was");
    assert!(site.state_dir().join("inner").join("file").is_file(), "the empty folder was replaced by the old one");
    assert!(has_old_layout(&proxy), "the name that was left is still there, so the next start says it again");
}

#[test]
fn a_folder_with_none_of_the_items_is_not_an_old_layout_and_nothing_is_made() {
    let dir = TempDir::new("azproxy-migrate");
    let proxy = Store::new(dir.path().join("state"));
    perm::make_private_dir(proxy.root()).unwrap();
    std::fs::write(proxy.bridge_key_file(), b"key").unwrap();
    std::fs::create_dir_all(proxy.sites_dir().join("a.test")).unwrap();
    assert!(!has_old_layout(&proxy));
    assert_eq!(run(&proxy).unwrap(), None);
    assert_eq!(proxy.site_names(), ["a.test"]);
    let missing = Store::new(dir.path().join("nothing-here"));
    assert!(!has_old_layout(&missing));
    assert_eq!(run(&missing).unwrap(), None);
    assert!(!missing.root().exists());
}
