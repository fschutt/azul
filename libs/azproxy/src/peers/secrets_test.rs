use azul_storage::testing::TempDir;

use super::*;

const APP: &str = "blog.example.org";

fn put(root: &std::path::Path, name: &str, value: &str, made: bool) -> Secret {
    fs::create_dir_all(folder(&Store::new(root), APP)).unwrap();
    fs::write(folder(&Store::new(root), APP).join(name), value).unwrap();
    if made {
        mark_made(&Store::new(root), APP, name, value);
    }
    Secret::read(&Store::new(root), APP, name).unwrap()
}

#[test]
fn a_secret_that_a_server_made_travels_with_its_date() {
    let dir = TempDir::new("secrets");
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    assert_eq!(Secret::read(&Store::new(&a), APP, "WP_SECRET"), None);
    let mut secret = put(&a, "WP_SECRET", "one", true);
    assert!(secret.made > 1_700_000_000);
    secret.made = 1_700_000_000;
    let got = Secret::parse(&secret.to_text(), "WP_SECRET", 1_700_000_100).unwrap();
    assert_eq!(got, secret);
    got.keep(&Store::new(&b), APP).unwrap();
    assert_eq!(Secret::read(&Store::new(&b), APP, "WP_SECRET").unwrap(), secret);
    assert!(!format!("{secret:?}").contains("one"), "a value is never printed");
}

#[test]
fn each_secret_of_an_app_goes_by_itself() {
    let dir = TempDir::new("secrets");
    put(dir.path(), "WP_SECRET", "made", true);
    put(dir.path(), "SMTP_PASSWORD", "hunter2", false);
    let names = ["WP_SECRET", "SMTP_PASSWORD", "NOT_THERE"].map(str::to_string);
    let told: Vec<Told> = Secret::all(&Store::new(dir.path()), APP, &names).iter().map(Secret::told).collect();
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
    set.drop_made(&Store::new(dir.path()), APP);
    assert!(Secret::read(&Store::new(dir.path()), APP, "WP_SECRET").is_some(), "what a person set is never taken away");
}

#[test]
fn the_note_that_another_server_has_a_secret_stays_until_it_is_taken_away() {
    let dir = TempDir::new("secrets");
    assert_eq!(elsewhere(&Store::new(dir.path()), APP, "SMTP_PASSWORD").unwrap(), None);
    note_elsewhere(&Store::new(dir.path()), APP, "SMTP_PASSWORD", Some("abc"));
    note_elsewhere(&Store::new(dir.path()), APP, "SMTP_PASSWORD", Some("abc"));
    assert_eq!(elsewhere(&Store::new(dir.path()), APP, "SMTP_PASSWORD").unwrap().as_deref(), Some("abc"));
    note_elsewhere(&Store::new(dir.path()), APP, "SMTP_PASSWORD", None);
    note_elsewhere(&Store::new(dir.path()), APP, "SMTP_PASSWORD", None);
    assert_eq!(elsewhere(&Store::new(dir.path()), APP, "SMTP_PASSWORD").unwrap(), None);
}

#[test]
fn an_answer_that_is_not_for_this_secret_is_none() {
    assert!(Secret::parse("5 WP_SECRET 6f\n", "WP_SECRET", 10).is_some());
    let far = format!("{} WP_SECRET 6f\n", u64::MAX);
    for bad in ["", "x WP_SECRET 6f\n", &far, "0 WP_SECRET 6f\n", "86411 WP_SECRET 6f\n", "5 OTHER 6f\n", "5 WP_SECRET zz\n", "5 WP_SECRET 0a\n", "5 WP_SECRET \n", "5 WP_SECRET 6f 1\n", "5 WP_SECRET 6f"] {
        assert_eq!(Secret::parse(bad, "WP_SECRET", 10), None, "{bad:?}");
    }
}
