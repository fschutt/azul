use azul_storage::testing::TempDir;

use super::*;
use crate::relay::store::secret_write;

const APP: &str = "blog.example.org";

#[test]
fn a_program_is_old_as_soon_as_one_of_its_secrets_is_another() {
    let dir = TempDir::new("given");
    let root = dir.path().join("r");
    let set = |name: &str, value: &str| secret_write(&root.join("secrets"), APP, name, value.as_bytes()).map(drop).unwrap();
    let (key, token) = ("APP_KEY".to_string(), "TOKEN".to_string());
    let names = [&key, &token];
    let stands = |version: u64| look(&Store::new(&root), APP, version, Mark::of(&Store::new(&root), APP, &names).as_ref());
    set("APP_KEY", "one");
    assert_eq!(Mark::of(&Store::new(&root), APP, &names), None, "one is not set yet");
    set("TOKEN", "two");
    assert_eq!(stands(1), Given::NotKnown, "an earlier proxy started it");
    note(&Store::new(&root), APP, 1, Mark::of(&Store::new(&root), APP, &names).as_ref());
    note(&Store::new(&root), APP, 2, Mark::of(&Store::new(&root), APP, &names).as_ref());
    assert_eq!([stands(1), stands(2), stands(3)], [Given::Same, Given::Same, Given::NotKnown]);
    set("TOKEN", "two\n");
    assert_eq!(stands(1), Given::Same, "the end of a line is no part of a value");
    set("TOKEN", "three");
    assert_eq!([stands(1), stands(2)], [Given::Old, Given::Old]);
    note(&Store::new(&root), APP, 2, Mark::of(&Store::new(&root), APP, &names).as_ref());
    assert_eq!([stands(1), stands(2)], [Given::Old, Given::Same]);
    // One that is taken away stops no program that has it.
    std::fs::remove_file(root.join("secrets").join(APP).join("TOKEN")).unwrap();
    assert_eq!(stands(1), Given::NotKnown);
    let note = std::fs::read_to_string(root.join("secrets/.given").join(APP)).unwrap();
    assert!(!note.contains("one") && !note.contains("three"), "{note}");
}

/// The owner sets a secret while a program is started, after its value was read: the program runs with the one before, so it is old at the next look.
#[test]
fn a_secret_that_is_set_while_the_program_starts_reaches_it_with_another_start() {
    let dir = TempDir::new("given");
    let root = dir.path().join("r");
    let set = |value: &str| secret_write(&root.join("secrets"), APP, "TOKEN", value.as_bytes()).map(drop).unwrap();
    let token = "TOKEN".to_string();
    let in_the_files = || Mark::of(&Store::new(&root), APP, &[&token]);
    for spelled in ["one", "one\n", " one\u{a0}"] {
        set(spelled);
        assert_eq!(in_the_files(), Some(Mark::of_values([("TOKEN", "one")].into_iter())), "{spelled:?}: the program gets it without what is around it");
    }
    let got = Mark::of_values([("TOKEN", "one")].into_iter());
    set("two");
    note(&Store::new(&root), APP, 1, Some(&got));
    assert_eq!(look(&Store::new(&root), APP, 1, in_the_files().as_ref()), Given::Old);
    note(&Store::new(&root), APP, 1, Some(&Mark::of_values([("TOKEN", "two")].into_iter())));
    assert_eq!(look(&Store::new(&root), APP, 1, in_the_files().as_ref()), Given::Same);
}
