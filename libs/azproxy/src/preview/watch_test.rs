use azul_storage::testing::TempDir;

use super::*;

fn write(folder: &Path, path: &str, text: &str) {
    let at = folder.join(path);
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}

fn site_file(rest: &str) -> String {
    format!("{{\"format\": 3, \"site\": {{\"name\": \"W\", \"hosts\": [\"w.test\"], \"kind\": \"static\"}}{rest}}}")
}

#[test]
fn a_change_in_the_pages_or_the_site_file_is_seen_and_one_beside_them_is_not() {
    let dir = TempDir::new("azproxy-watch");
    write(dir.path(), "azproxy.json", &site_file(", \"package\": {\"root\": \"dist\", \"exclude\": [\"/drafts/*\", \"*.map\"]}"));
    write(dir.path(), "dist/index.html", "one");
    write(dir.path(), "dist/drafts/a.html", "one");
    let watched = Watched::new(dir.path());
    let mut before = watched.look();
    for (path, is_seen) in [("dist/index.html", true), ("dist/new/b.html", true), ("azproxy.json", true), ("dist/drafts/a.html", false), ("dist/app.js.map", false), ("src/main.ts", false), ("dist/.azproxy/browser/x.php", false)] {
        write(dir.path(), path, "a longer text than before");
        let after = watched.look();
        assert_eq!(after != before, is_seen, "{path}");
        before = after;
    }
    fs::remove_file(dir.path().join("dist/index.html")).unwrap();
    assert_ne!(watched.look(), before, "a file that goes is a change");
}

#[test]
fn a_site_file_that_is_broken_keeps_the_folder_of_before_and_a_good_one_moves_it() {
    let dir = TempDir::new("azproxy-watch");
    write(dir.path(), "azproxy.json", &site_file(", \"package\": {\"root\": \"dist\"}"));
    write(dir.path(), "dist/index.html", "one");
    let mut watched = Watched::new(dir.path());
    write(dir.path(), "azproxy.json", "{");
    watched.read_again();
    let before = watched.look();
    write(dir.path(), "dist/index.html", "three");
    assert_ne!(watched.look(), before);
    write(dir.path(), "azproxy.json", &site_file(", \"package\": {\"root\": \"out\"}"));
    watched.read_again();
    let before = watched.look();
    write(dir.path(), "out/index.html", "one");
    assert_ne!(watched.look(), before);
}

#[test]
fn a_file_is_watched_itself() {
    let dir = TempDir::new("azproxy-watch");
    write(dir.path(), "page.sdt", "one");
    let watched = Watched::new(&dir.path().join("page.sdt"));
    let before = watched.look();
    write(dir.path(), "beside.txt", "x");
    assert_eq!(watched.look(), before);
    write(dir.path(), "page.sdt", "three");
    assert_ne!(watched.look(), before);
    fs::remove_file(dir.path().join("page.sdt")).unwrap();
    assert_eq!(watched.look(), Look::default());
}

#[test]
fn a_build_is_packed_once_when_it_is_still_and_a_failed_one_is_not_tried_again() {
    let look = |size: u64| Look(BTreeMap::from([(PathBuf::from("a"), (size, None))]));
    let start = Instant::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    let mut rest = Rest::new(look(1));
    assert_eq!(rest.after(look(1), at(0)), Now::Same);
    assert_eq!(rest.after(look(2), at(1)), Now::Settling);
    assert_eq!(rest.after(look(3), at(2)), Now::Settling);
    assert_eq!(rest.after(look(3), at(3)), Now::Pack);
    rest.packs(look(3));
    assert_eq!(rest.after(look(3), at(4)), Now::Same);
    // One that never rests is packed all the same.
    assert_eq!(rest.after(look(4), at(10)), Now::Settling);
    assert_eq!(rest.after(look(5), at(12)), Now::Settling);
    assert_eq!(rest.after(look(6), at(15)), Now::Pack);
}
