use azul_storage::testing::TempDir;

use super::{
    super::{
        bed::{app_version, ask, at, html, id, kept, rules, told},
        render::{page, Haste},
        rules::Again,
    },
    *,
};

const T: u64 = 1_800_000_000;

fn files(root: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(root.join("kept")).into_iter().flatten().flatten().flat_map(|folder| fs::read_dir(folder.path()).into_iter().flatten().flatten().map(|entry| entry.path())).collect();
    found.sort();
    found
}

#[test]
fn a_proxy_that_starts_again_has_its_pages_at_once() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let long = "<a href='/p?id=1'>x</a>".repeat(100);
    let app = {
        let long = long.clone();
        told(move |request, _| if request.target == "/calm" { html("calm") } else { format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: max-age=5\r\nX-A: b\r\nVary: User-Agent\r\n\r\n{long}").into_bytes() })
    };
    let before = kept(&site, rules(Again::Every(1000)));
    for name in ["/", "/p?id=1", "/calm"] {
        page(&before, &app, &id(&site, name), Class { phone: true, ..Class::default() }, Haste::Nobody, at(T));
    }
    write(&before, dir.path(), 100).unwrap();
    assert_eq!(files(dir.path()).len(), before.size().0);
    let after = kept(&site, rules(Again::Every(1000)));
    assert_eq!(load(&after, dir.path(), &site.root, T + 10), before.size().0);
    for (name, agent) in [("/", ""), ("/", "Mobile"), ("/p?id=1", ""), ("/calm", "")] {
        let get = |kept: &Kept| kept.copy_of(&id(&site, name), &super::super::ask::Ask { user_agent: agent, ..ask("/") }).unwrap();
        let (was, is) = (get(&before), get(&after));
        assert_eq!((&was.parts, was.digest, was.class, was.made.at, was.made.due), (&is.parts, is.digest, is.class, is.made.at, is.made.due), "{name}");
        assert_eq!(is.is_old(), name != "/calm", "nobody saw what was written meanwhile, and a page that goes by the clock goes on by it");
    }
    assert!(after.keeps(&site.root, "/p", "id=1").is_some(), "the names of the queries are known again");
    // What was read is not written again.
    write(&after, dir.path(), 100).unwrap();
    assert!(after.take_to_disk(100).is_empty());
}

#[test]
fn what_is_cut_or_changed_or_too_old_is_not_read_and_goes() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let app = told(|_, _| html(&"x".repeat(3_000)));
    let before = kept(&site, rules(Again::Every(1000)));
    for name in ["/a", "/b", "/c", "/d"] {
        page(&before, &app, &id(&site, name), Class::default(), Haste::Nobody, at(T));
    }
    write(&before, dir.path(), 100).unwrap();
    let all = files(dir.path());
    let bytes = fs::read(&all[0]).unwrap();
    fs::write(&all[0], &bytes[..bytes.len() / 2]).unwrap();
    let mut bytes = fs::read(&all[1]).unwrap();
    let at = bytes.len() - 100;
    bytes[at] ^= 1;
    fs::write(&all[1], &bytes).unwrap();
    fs::write(&all[2], b"").unwrap();
    let after = kept(&site, rules(Again::Every(1000)));
    assert_eq!(load(&after, dir.path(), &site.root, T + 10), 1);
    assert_eq!(files(dir.path()).len(), 1);
    let late = kept(&site, rules(Again::Every(1000)));
    assert_eq!(load(&late, dir.path(), &site.root, T + 100 * 86_400), 0, "the page of last year");
    assert!(files(dir.path()).is_empty());
}

/// `azproxy site remove` moves the folder of a site away. A page that is written a moment later must not make it again.
#[test]
fn the_folder_of_a_site_that_was_taken_away_is_not_made_again() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(1000)));
    page(&kept, &told(|_, _| html("x")), &id(&site, "/a"), Class::default(), Haste::Nobody, at(T));
    let gone = dir.path().join("gone");
    write(&kept, &gone, 100).unwrap();
    assert!(!gone.exists());
}

#[test]
fn what_the_disk_does_not_take_is_tried_again() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let kept = kept(&site, rules(Again::Every(1000)));
    for name in ["/a", "/b", "/c"] {
        page(&kept, &told(|_, _| html("x")), &id(&site, name), Class::default(), Haste::Nobody, at(T));
    }
    // A file stands where the folder belongs.
    let root = dir.path().join("site");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("kept"), b"").unwrap();
    assert!(write(&kept, &root, 100).is_err());
    fs::remove_file(root.join("kept")).unwrap();
    write(&kept, &root, 100).unwrap();
    assert_eq!(files(&root).len(), 3);
}

#[test]
fn a_page_that_goes_takes_its_file_with_it_and_a_version_its_folder() {
    let dir = TempDir::new("kept");
    let (one, two) = (app_version(&dir, 1), app_version(&dir, 2));
    let app = told(|_, count| if count == 1 { html("x") } else { b"HTTP/1.1 404 Not Found\r\n\r\n".to_vec() });
    let kept = kept(&one, rules(Again::Every(1000)));
    page(&kept, &app, &id(&one, "/a"), Class::default(), Haste::Nobody, at(T));
    write(&kept, dir.path(), 100).unwrap();
    assert_eq!(files(dir.path()).len(), 1);
    page(&kept, &app, &id(&one, "/a"), Class::default(), Haste::Nobody, at(T));
    write(&kept, dir.path(), 100).unwrap();
    assert!(files(dir.path()).is_empty());
    let folder = |site: &crate::site::Site| dir.path().join("kept").join(&hex(&site.root)[..32]);
    fs::create_dir_all(folder(&two)).unwrap();
    clean(dir.path(), &[two.root]);
    assert!(!folder(&one).exists() && folder(&two).exists());
}
