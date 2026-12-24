use super::*;
use crate::testkit::Scratch;

#[test]
fn an_app_reads_the_code_of_the_store_and_changes_only_what_is_its_own() {
    let scratch = Scratch::new("compiled");
    let (store, one, two) = (scratch.path().join("store"), scratch.path().join("one"), scratch.path().join("two"));
    let kind = store.join("compiled/cranelift-v26");
    fs::create_dir_all(&kind).unwrap();
    fs::write(kind.join("AB.bin"), "the runtime").unwrap();
    fs::write(kind.join(".tmpX1"), "half").unwrap();
    link(&store, &one).unwrap();
    link(&store, &two).unwrap();
    let of = |own: &Path| own.join("compiled/cranelift-v26/AB.bin");
    assert_eq!(fs::read_to_string(of(&one)).unwrap(), "the runtime");
    assert_eq!(fs::read_dir(one.join("compiled/cranelift-v26")).unwrap().count(), 1, "nothing that is not whole");
    // The engine writes beside the name and then takes it, as it does for a package that says it has the same hash.
    let fresh = one.join("compiled/cranelift-v26/.tmpY2");
    fs::write(&fresh, "of the app").unwrap();
    fs::rename(&fresh, of(&one)).unwrap();
    assert_eq!([&one, &two].map(|own| fs::read_to_string(of(own)).unwrap()), ["of the app", "the runtime"]);
    assert_eq!(fs::read_to_string(kind.join("AB.bin")).unwrap(), "the runtime");
}
