use azul_storage::testing::TempDir;

use super::*;

const APP: &str = "blog.example.org";

fn names() -> Vec<String> {
    vec!["WP_SECRET".to_string(), "OTHER".to_string()]
}

fn put(root: &Path, name: &str, value: &str, made: bool) {
    fs::create_dir_all(folder(root, APP)).unwrap();
    fs::write(folder(root, APP).join(name), value).unwrap();
    if made {
        mark_made(root, APP, name, value);
    }
}

#[test]
fn secrets_that_a_server_made_travel_with_their_date() {
    let dir = TempDir::new("secrets");
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    assert_eq!(Held::read(&a, APP, &names()), None);
    put(&a, "WP_SECRET", "one", true);
    assert_eq!(Held::read(&a, APP, &names()), None, "one is missing");
    put(&a, "OTHER", "two", true);
    let mut held = Held::read(&a, APP, &names()).unwrap();
    assert!(held.made > 1_700_000_000);
    held.made = 1_700_000_000;
    let got = Held::parse(&held.to_text(), &names(), 1_700_000_100).unwrap();
    assert_eq!(got, held);
    got.keep(&b, APP).unwrap();
    assert_eq!(Held::read(&b, APP, &names()).unwrap(), held);
    assert!(!format!("{held:?}").contains("one"), "a value is never printed");
}

#[test]
fn the_ones_made_first_win_and_a_secret_that_was_set_never_gives_way() {
    let dir = TempDir::new("secrets");
    put(dir.path(), "WP_SECRET", "mine", true);
    put(dir.path(), "OTHER", "x", true);
    let held = Held::read(dir.path(), APP, &names()).unwrap();
    assert!(held.gives_way_to((held.made - 1, [9; 16])));
    assert!(!held.gives_way_to((0, [9; 16])), "one that a person set there says nothing about this one");
    assert!(!held.gives_way_to((held.made + 1, [0; 16])));
    assert!(!held.gives_way_to((0, held.digest())), "the same");
    // Set by hand after it was made: the mark is of the old value.
    put(dir.path(), "WP_SECRET", "set by hand", false);
    let held = Held::read(dir.path(), APP, &names()).unwrap();
    assert_eq!(held.made, 0);
    assert!(!held.gives_way_to((0, [0; 16])) && !held.gives_way_to((5, [0; 16])));
}

#[test]
fn an_answer_that_is_not_for_these_secrets_is_none() {
    let good = "made 5\nWP_SECRET 6f\nOTHER 70\n";
    assert!(Held::parse(good, &names(), 10).is_some());
    let far = format!("made {}\nWP_SECRET 6f\nOTHER 70\n", u64::MAX);
    for bad in ["", "made x\n", &far, "made 0\nWP_SECRET 6f\nOTHER 70\n", "made 86411\nWP_SECRET 6f\nOTHER 70\n", "made 5\nOTHER 70\nWP_SECRET 6f\n", "made 5\nWP_SECRET 6f\n", "made 5\nWP_SECRET zz\nOTHER 70\n", "made 5\nWP_SECRET 0a\nOTHER 70\n", "made 5\nWP_SECRET 6f\nOTHER 70\nMORE 71\n"] {
        assert_eq!(Held::parse(bad, &names(), 10), None, "{bad:?}");
    }
}
