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
    let stands = |version: u64| look(&root, APP, version, Mark::of(&root, APP, &names).as_ref());
    set("APP_KEY", "one");
    assert_eq!(Mark::of(&root, APP, &names), None, "one is not set yet");
    set("TOKEN", "two");
    assert_eq!(stands(1), Given::NotKnown, "an earlier proxy started it");
    note(&root, APP, 1, Mark::of(&root, APP, &names).as_ref());
    note(&root, APP, 2, Mark::of(&root, APP, &names).as_ref());
    assert_eq!([stands(1), stands(2), stands(3)], [Given::Same, Given::Same, Given::NotKnown]);
    set("TOKEN", "two\n");
    assert_eq!(stands(1), Given::Same, "the end of a line is no part of a value");
    set("TOKEN", "three");
    assert_eq!([stands(1), stands(2)], [Given::Old, Given::Old]);
    note(&root, APP, 2, Mark::of(&root, APP, &names).as_ref());
    assert_eq!([stands(1), stands(2)], [Given::Old, Given::Same]);
    // One that is taken away stops no program that has it.
    std::fs::remove_file(root.join("secrets").join(APP).join("TOKEN")).unwrap();
    assert_eq!(stands(1), Given::NotKnown);
    let note = std::fs::read_to_string(root.join("secrets/.given").join(APP)).unwrap();
    assert!(!note.contains("one") && !note.contains("three"), "{note}");
}
