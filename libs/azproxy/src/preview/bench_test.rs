use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, keyset, SITE};

const NOW: u64 = 1_800_000_000;

fn folder(dir: &TempDir) -> PathBuf {
    let folder = dir.path().join("site");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("azproxy.json"), "{\"format\": 3, \"site\": {\"name\": \"Local\", \"hosts\": [\"local.test\"], \"kind\": \"static\"}}").unwrap();
    fs::write(folder.join("index.html"), b"<h1>local</h1>").unwrap();
    folder
}

fn bench(dir: &TempDir) -> Bench {
    Bench::in_folder(&dir.path().join("own"), NOW, &mut OsRng).unwrap()
}

#[test]
fn a_folder_is_taken_again_after_each_change_and_the_package_holds_no_script() {
    let dir = TempDir::new("azproxy-bench");
    let (folder, mut bench) = (folder(&dir), bench(&dir));
    let one = bench.take(&folder, NOW, &mut OsRng).unwrap();
    assert_eq!((one.site.version, one.site.files().len()), (NOW, 1));
    fs::write(folder.join("index.html"), b"<h1>changed</h1>").unwrap();
    // The clock of a computer can go back.
    let two = bench.take(&folder, NOW - 100, &mut OsRng).unwrap();
    assert_eq!(two.site.version, NOW + 1);
    let file = fs::read(dir.path().join("own/page.sdt")).unwrap();
    assert!(!file.windows(8).any(|part| part == b"_azl/pre"), "the script belongs to the answer");
    let page = two.site.get("index.html").unwrap();
    assert_eq!(page.size, 16, "the page as it is in the folder");
}

#[test]
fn a_file_of_another_publisher_is_shown_and_an_old_one_names_the_command_that_converts_it() {
    let dir = TempDir::new("azproxy-bench");
    let (folder, mut bench) = (folder(&dir), bench(&dir));
    bench.take(&folder, NOW, &mut OsRng).unwrap();
    let (bytes, _) = container(&keyset(), SITE, 1, &[("index.html", "x".as_bytes())]);
    let file = dir.path().join("other.sdt");
    fs::write(&file, bytes).unwrap();
    assert_eq!(bench.take(&file, NOW, &mut OsRng).unwrap().site.version, 1);
    assert_eq!(bench.take(&file, NOW, &mut OsRng).unwrap().site.version, 1, "the same file once more");
    let old = dir.path().join("old.sdt");
    fs::write(&old, [azlin_sdt::prelude::MAGIC.as_slice(), &[0u8; 64]].concat()).unwrap();
    let refused = bench.take(&old, NOW, &mut OsRng).unwrap_err();
    assert!(refused.exit == 2 && refused.message.contains("azproxy package OLD.sdt NEW.sdt --site HOST"), "{refused:?}");
    fs::remove_file(folder.join("azproxy.json")).unwrap();
    let refused = bench.take(&folder, NOW, &mut OsRng).unwrap_err();
    assert!(refused.exit == 2 && refused.message.contains("template init"), "{refused:?}");
}

/// The folder that a desktop program writes of itself (`AZ_BACKEND=App.sdt`).
#[test]
fn an_app_that_packed_itself_is_taken_with_the_count_of_its_idle_controls() {
    use azlin_sdt::{appdesc::IdleControl, appdesc_write::write_app_folder};
    let dir = TempDir::new("azproxy-bench");
    let mut app = crate::site::tests::lifted_app();
    let control = |name: &str| IdleControl { route: "/".to_string(), control: format!("button {name:?}"), callback: String::new() };
    app.idle_controls = vec![control("Save"), control("Open")];
    let folder = dir.path().join("App.sdt.folder");
    write_app_folder(&app, &folder, &azlin_sdt::Limits::default()).unwrap();
    let taken = bench(&dir).take(&folder, NOW, &mut OsRng).unwrap();
    assert_eq!(taken.site.meta.unwrap().web.idle_controls, 2);
}

#[test]
fn the_folder_of_a_preview_goes_at_its_end_and_one_that_was_left_goes_with_the_next() {
    let dir = TempDir::new("azproxy-own");
    let all = dir.path().join("all");
    let running = Own::make_in(&all, &mut OsRng).unwrap();
    let left = all.join("0123456789abcdef");
    fs::create_dir_all(left.join("state")).unwrap();
    let next = Own::make_in(&all, &mut OsRng).unwrap();
    assert!(running.dir().is_dir() && next.dir().is_dir() && !left.exists());
    let path = running.dir().to_path_buf();
    drop(running);
    assert!(!path.exists() && next.dir().is_dir());
}
