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
    link(&store, &one, SiteUser::Runner).unwrap();
    link(&store, &two, SiteUser::Runner).unwrap();
    let kind_of = |run: &Path| engine::code_folder(run).join("compiled/cranelift-v26");
    let of = |run: &Path| kind_of(run).join("AB.bin");
    assert_eq!(fs::read_to_string(of(&one)).unwrap(), "the runtime");
    assert_eq!(fs::read_dir(kind_of(&one)).unwrap().count(), 1, "nothing that is not whole");
    // The engine writes beside the name and then takes it, as it does for a package that says it has the same hash.
    let fresh = kind_of(&one).join(".tmpY2");
    fs::write(&fresh, "of the app").unwrap();
    fs::rename(&fresh, of(&one)).unwrap();
    assert_eq!([&one, &two].map(|own| fs::read_to_string(of(own)).unwrap()), ["of the app", "the runtime"]);
    assert_eq!(fs::read_to_string(kind.join("AB.bin")).unwrap(), "the runtime");
}

/// The app of a version writes in the folder for compiled code. It can put a link there before the next start of the same version.
#[test]
fn a_link_in_the_folder_for_compiled_code_leads_the_runner_nowhere() {
    let scratch = Scratch::new("compiled");
    let (store, run, other) = (scratch.path().join("store"), scratch.path().join("run"), scratch.path().join("other-site"));
    fs::create_dir_all(store.join("compiled/kind")).unwrap();
    fs::write(store.join("compiled/kind/AB.bin"), "the runtime").unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::create_dir_all(mounts::own(&run)).unwrap();
    std::os::unix::fs::symlink(&other, engine::code_folder(&run)).unwrap();
    assert!(link(&store, &run, SiteUser::Runner).is_err());
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
}
