use azul_storage::testing::TempDir;

use super::*;

const APP: &str = "blog.example.org";

fn put(root: &Path, name: &str, value: &str, made: bool) -> Secret {
    fs::create_dir_all(folder(root, APP)).unwrap();
    fs::write(folder(root, APP).join(name), value).unwrap();
    if made {
        mark_made(root, APP, name, value);
    }
    Secret::read(root, APP, name).unwrap()
}

#[test]
fn a_secret_that_a_server_made_travels_with_its_date() {
    let dir = TempDir::new("secrets");
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    assert_eq!(Secret::read(&a, APP, "WP_SECRET"), None);
    let mut secret = put(&a, "WP_SECRET", "one", true);
    assert!(secret.made > 1_700_000_000);
    secret.made = 1_700_000_000;
    let got = Secret::parse(&secret.to_text(), "WP_SECRET", 1_700_000_100).unwrap();
    assert_eq!(got, secret);
    got.keep(&b, APP).unwrap();
    assert_eq!(Secret::read(&b, APP, "WP_SECRET").unwrap(), secret);
    assert!(!format!("{secret:?}").contains("one"), "a value is never printed");
}

#[test]
fn what_an_azproxy_without_marks_made_gets_its_mark_once() {
    let dir = TempDir::new("secrets");
    let (root, made) = (dir.path(), "0123456789abcdef".repeat(4));
    let read = |name: &str| Secret::read(root, APP, name).unwrap().made > 0;
    for (name, value) in [("WP_SECRET", made.as_str()), ("SMTP_PASSWORD", "hunter2"), ("API_KEY", &made.to_uppercase()), ("DB_PASSWORD", &made)] {
        assert_eq!(put(root, name, value, false).made, 0);
    }
    mark_old_ones(root, |app, name| app == APP && name == "DB_PASSWORD");
    assert_eq!(["WP_SECRET", "SMTP_PASSWORD", "API_KEY", "DB_PASSWORD"].map(read), [true, false, false, false]);
    // From now on a value without a mark was set by a person, also one of that form.
    put(root, "WP_SECRET", &"fedcba9876543210".repeat(4), false);
    mark_old_ones(root, |_, _| false);
    assert_eq!(["WP_SECRET", "DB_PASSWORD"].map(read), [false, false]);
    // A new server has nothing to look at, and looks no second time.
    let new = dir.path().join("new");
    fs::create_dir(&new).unwrap();
    mark_old_ones(&new, |_, _| false);
    assert!(new.join("secrets/.looked").is_file());
}

#[test]
fn each_secret_of_an_app_goes_by_itself() {
    let dir = TempDir::new("secrets");
    put(dir.path(), "WP_SECRET", "made", true);
    put(dir.path(), "SMTP_PASSWORD", "hunter2", false);
    let names = ["WP_SECRET", "SMTP_PASSWORD", "NOT_THERE"].map(str::to_string);
    let told: Vec<Told> = Secret::all(dir.path(), APP, &names).iter().map(Secret::told).collect();
    assert_eq!(told.len(), 2);
    assert!(told[0].made.is_some() && told[1].made.is_none());
    assert_eq!(told[1].to_word(), "SMTP_PASSWORD", "nothing to guess the password from");
    for told in told {
        assert_eq!(Told::parse(&told.to_word()), Some(told));
    }
    for bad in ["", "A:1", "A:0:00000000000000000000000000000000", "A:1:zz", "A B", "../x", "A:1:00:2"] {
        assert_eq!(Told::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn the_one_made_first_wins_and_a_secret_that_was_set_never_gives_way() {
    let dir = TempDir::new("secrets");
    let mine = put(dir.path(), "WP_SECRET", "mine", true);
    assert!(mine.gives_way_to((mine.made - 1, [9; 16])));
    assert!(!mine.gives_way_to((mine.made + 1, [0; 16])));
    assert!(!mine.gives_way_to((mine.made - 1, mine.digest())), "the same");
    // Set by hand after it was made: the mark is of the old value.
    let set = put(dir.path(), "WP_SECRET", "set by hand", false);
    assert_eq!((set.made, set.told().made), (0, None));
    assert!(!set.gives_way_to((5, [0; 16])));
    set.drop_made(dir.path(), APP);
    assert!(Secret::read(dir.path(), APP, "WP_SECRET").is_some(), "what a person set is never taken away");
}

#[test]
fn the_note_that_another_server_has_a_secret_stays_until_it_is_taken_away() {
    let dir = TempDir::new("secrets");
    assert_eq!(elsewhere(dir.path(), APP, "SMTP_PASSWORD"), None);
    note_elsewhere(dir.path(), APP, "SMTP_PASSWORD", Some("abc"));
    note_elsewhere(dir.path(), APP, "SMTP_PASSWORD", Some("abc"));
    assert_eq!(elsewhere(dir.path(), APP, "SMTP_PASSWORD").as_deref(), Some("abc"));
    note_elsewhere(dir.path(), APP, "SMTP_PASSWORD", None);
    note_elsewhere(dir.path(), APP, "SMTP_PASSWORD", None);
    assert_eq!(elsewhere(dir.path(), APP, "SMTP_PASSWORD"), None);
}

#[test]
fn an_answer_that_is_not_for_this_secret_is_none() {
    assert!(Secret::parse("5 WP_SECRET 6f\n", "WP_SECRET", 10).is_some());
    let far = format!("{} WP_SECRET 6f\n", u64::MAX);
    for bad in ["", "x WP_SECRET 6f\n", &far, "0 WP_SECRET 6f\n", "86411 WP_SECRET 6f\n", "5 OTHER 6f\n", "5 WP_SECRET zz\n", "5 WP_SECRET 0a\n", "5 WP_SECRET \n", "5 WP_SECRET 6f 1\n", "5 WP_SECRET 6f"] {
        assert_eq!(Secret::parse(bad, "WP_SECRET", 10), None, "{bad:?}");
    }
}
