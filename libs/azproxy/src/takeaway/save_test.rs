use std::os::unix::fs::PermissionsExt as _;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    store::Store,
    takeaway::tests::{apps, server, HOST},
};

static NOW: u64 = 1_800_000_000;

fn read(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn everything_of_the_list_is_in_the_folder_and_no_password_is() {
    let (dir, root, runner) = server();
    std::os::unix::fs::symlink("/etc/passwd", apps(&runner).join(format!("mounts/{HOST}/uploads/link"))).unwrap();
    let kept = save(&Store::new(&root), Some(&runner), &dir.path().join("kept"), NOW).unwrap().unwrap();
    let shop = kept.join(HOST);
    assert_eq!(read(shop.join("site.sdt")), "signed");
    assert_eq!(read(shop.join("data/uploads/2026/a.jpg")), "picture");
    assert_eq!(read(shop.join("data/data.sqlite")), "database");
    assert_eq!(read(shop.join("replaced/a.jpg")), "before");
    assert_eq!(read(shop.join("keys/APP_KEY")), "a");
    assert!(shop.join("visitors.txt").is_file());
    assert_eq!(read(shop.join("access.txt")), "people");
    assert_eq!(fs::read_dir(shop.join("keys")).unwrap().count(), 1, "a password of another service is not kept");
    assert_eq!(read(kept.join("blog.example.org/version/index.html")), "newer blog");
    assert!(read(kept.join("not-kept.txt")).contains("link -> /etc/passwd") && !shop.join("data/uploads/link").exists());
    let how = read(kept.join("PUT-BACK.txt"));
    assert!(how.find("access.txt").unwrap() < how.find("azproxy deploy").unwrap(), "a closed website is never open: {how}");
    assert!(how.contains(HOST) && how.contains("DB_PASSWORD") && how.contains("azproxy deploy") && how.contains("blog.example.org/version holds"), "{how}");
    assert!(how.contains("scp USER@SERVER:"), "the files of a user's own service are his: {how}");
    assert_eq!(fs::metadata(dir.path().join("kept")).unwrap().permissions().mode() & 0o077, 0);
    // The originals are where they were, and a second save is a second folder.
    assert_eq!(read(apps(&runner).join(format!("mounts/{HOST}/uploads/2026/a.jpg"))), "picture");
    assert_ne!(save(&Store::new(&root), Some(&runner), &dir.path().join("kept"), NOW).unwrap().unwrap(), kept);
}

/// The folders of the services belong to their users, who can put a link in the place of any of them. RED when a command of the text opens a path there as root.
#[test]
fn whoever_puts_it_back_opens_no_folder_of_a_service_as_root() {
    let (dir, root, runner) = server();
    let listing = look(&Store::new(&root), Some(&runner), None).unwrap();
    let how = how_to(&Kept { base: Path::new("/var/lib/azproxy"), runner: Some(Path::new("/var/lib/azrun")), listing: &listing, whole: dir.path(), now: NOW }, dir.path(), false);
    let inside: Vec<&str> = how.lines().filter(|line| line.starts_with("  ") && line.contains("/var/lib/")).collect();
    assert!(inside.len() >= 9, "{how}");
    for line in inside {
        let last = line.rsplit(" | ").next().unwrap().trim_start().trim_start_matches("network=$(");
        assert!(last.starts_with("runuser -u azproxy -- ") || last.starts_with("runuser -u azrun -- "), "{line}");
        assert!(line.matches("/var/lib/").count() == last.matches("/var/lib/").count(), "{line}");
    }
}

/// What the text says is run, for a service of the user.
#[test]
fn the_commands_put_the_keys_the_files_and_the_people_back() {
    let (dir, root, runner) = server();
    let kept = save(&Store::new(&root), Some(&runner), &dir.path().join("kept"), NOW).unwrap().unwrap();
    let (new, new_runner) = (dir.path().join("new"), dir.path().join("new-runner"));
    let room = format!("networks/{}.1", "ab".repeat(16));
    fs::create_dir_all(new.join(&room)).unwrap();
    fs::create_dir_all(&new_runner).unwrap();
    std::os::unix::fs::symlink(&room, new.join("now")).unwrap();
    let listing = look(&Store::new(&root), Some(&runner), None).unwrap();
    let how = how_to(&Kept { base: &new, runner: Some(&new_runner), listing: &listing, whole: &kept, now: NOW }, &kept, false);
    let commands: Vec<&str> = how.lines().filter(|line| line.starts_with("  ") && line.contains(&dir.path().display().to_string()) && !line.contains("scp ")).collect();
    let ran = std::process::Command::new("sh").arg("-ec").arg(commands.join("\n")).current_dir(&kept).output().unwrap();
    assert!(ran.status.success(), "{commands:?}: {}", String::from_utf8_lossy(&ran.stderr));
    let site = Store::new(new.join(&room).join("sites").join(HOST));
    assert_eq!(read(new.join(&room).join(format!("secrets/{HOST}/APP_KEY"))), "a");
    assert_eq!(read(crate::visitor::access::file(&site)), "people");
    assert!(crate::visitor::journal::file(&site).is_file());
    assert_eq!(read(new_runner.join(&room).join(format!("mounts/{HOST}/data.sqlite"))), "database");
}

/// `site remove`, a new deploy, and then everything goes.
#[test]
fn the_people_of_a_website_that_came_again_are_kept_too() {
    let (dir, root, runner) = server();
    let before = Store::new(root.join(format!("sites/.removed/{HOST}-1700000000")));
    crate::takeaway::tests::write(&crate::visitor::journal::file(&before), "", "first visitors");
    let listing = look(&Store::new(&root), Some(&runner), None).unwrap();
    let shop = listing.sites.iter().find(|site| site.host == HOST).unwrap();
    assert!(shop.earlier == [format!("{HOST}-1700000000")] && shop.kept_text().contains("earlier times"), "{shop:?}");
    let kept = save(&Store::new(&root), Some(&runner), &dir.path().join("kept"), NOW).unwrap().unwrap();
    assert_eq!(read(kept.join(format!("{HOST}/earlier/{HOST}-1700000000/visitors.txt"))), "first visitors");
}

#[test]
fn the_kept_files_outlive_the_folders_they_came_from() {
    let (dir, root, runner) = server();
    let kept = save(&Store::new(&root), Some(&runner), &dir.path().join("kept"), NOW).unwrap().unwrap();
    fs::remove_dir_all(&root).unwrap();
    fs::remove_dir_all(&runner).unwrap();
    assert_eq!(read(kept.join(HOST).join("data/data.sqlite")), "database");
}

#[test]
fn a_folder_that_others_can_read_gets_nothing() {
    let (dir, root, runner) = server();
    let to = dir.path().join("kept");
    fs::create_dir(&to).unwrap();
    fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(save(&Store::new(&root), Some(&runner), &to, NOW).unwrap_err().code, "dir-too-open");
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
}

#[test]
fn a_server_without_a_website_gets_no_folder() {
    let (dir, _, _) = server();
    let to = dir.path().join("kept");
    assert_eq!(save(&Store::new(&dir.path().join("none")), None, &to, NOW).unwrap(), None);
    assert!(!to.exists());
}

/// The server went out of a network whose shop was never published anew.
#[test]
fn the_websites_of_a_network_from_before_are_kept_in_a_folder_with_its_name() {
    let dir = TempDir::new("azproxy-keep-before");
    let (root, runner) = (dir.path().join("azproxy"), dir.path().join("azrun"));
    let old = crate::store::rooms::Base::new(&root).begin(&mut azul_crypto::rng::OsRng).unwrap().store().clone();
    let from = old.room_name().unwrap();
    crate::takeaway::tests::write(old.room_root(), &format!("secrets/{HOST}/APP_KEY"), "old key");
    crate::takeaway::tests::write(&crate::runner_says::home_in(&runner, &old), &format!("mounts/{HOST}/uploads/a.jpg"), "old picture");
    crate::store::rooms::enter(&old, crate::store::rooms::Whose::Network([7; 16]), std::time::Duration::from_secs(5), &|_| Ok(())).unwrap();
    let now = crate::store::rooms::again(&old).unwrap();
    crate::takeaway::tests::write(now.room_root(), &format!("secrets/{HOST}/APP_KEY"), "new key");
    let listing = look(&now, Some(&runner), None).unwrap();
    assert_eq!(listing.sites.iter().map(|site| (site.host.as_str(), site.from)).collect::<Vec<_>>(), [(HOST, None), (HOST, Some(from))]);
    assert_eq!(Listing::parse(&listing.to_json().to_string()), Some(listing));
    let kept = save(&now, Some(&runner), &dir.path().join("kept"), NOW).unwrap().unwrap();
    assert_eq!(read(kept.join(HOST).join("keys/APP_KEY")), "new key");
    let before = kept.join(NETWORKS_BEFORE).join(from.to_string()).join(HOST);
    assert_eq!((read(before.join("keys/APP_KEY")), read(before.join("data/uploads/a.jpg"))), ("old key".to_string(), "old picture".to_string()));
    assert!(read(kept.join("PUT-BACK.txt")).contains(&format!("{NETWORKS_BEFORE}/{from}/{HOST}")));
}
