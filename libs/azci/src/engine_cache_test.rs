use super::*;
use crate::scratch::Scratch;

static KEY: &str = "AB00000000000000000000000000000000000000000000000000000000000001.bin";
static OTHER: &str = "AB00000000000000000000000000000000000000000000000000000000000002.bin";

fn place_of(name: &str) -> Scratch {
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-engine-cache-{name}-{}", std::process::id())));
    fs::create_dir_all(&*folder).unwrap();
    folder
}

fn module(cache: &Path, file: &str, text: &str) -> PathBuf {
    let path = cache.join("compiled").join("cranelift-x").join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn a_job_sees_the_shared_modules_and_what_it_writes_stays_with_it() {
    let place = place_of("own");
    let (shared, own) = (place.join("shared"), place.join("own"));
    let first = module(&shared, KEY, "shared");
    open(&own, &shared).unwrap();
    let seen = own.join("cache/compiled/cranelift-x").join(KEY);
    assert_eq!(fs::read(&seen).unwrap(), b"shared");
    assert!(fs::symlink_metadata(&seen).unwrap().is_symlink());
    // what an engine does when it compiles: it puts a file of its own in the place of the link, and adds another module
    fs::remove_file(&seen).unwrap();
    fs::write(&seen, "own").unwrap();
    module(&own.join("cache"), OTHER, "own");
    // the next step
    open(&own, &shared).unwrap();
    assert_eq!(fs::read(&seen).unwrap(), b"own");
    assert_eq!(fs::read(&first).unwrap(), b"shared");
    assert_eq!(modules_in(&shared).unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn azci_makes_nothing_through_a_link_that_a_step_put_there() {
    let place = place_of("link");
    let (shared, own, victim) = (place.join("shared"), place.join("own"), place.join("victim"));
    module(&shared, KEY, "shared");
    fs::create_dir_all(&victim).unwrap();
    for planted in ["cache", "cache/compiled", "cache/compiled/cranelift-x", "tmp"] {
        let _ = fs::remove_dir_all(&own);
        open(&own, &shared).unwrap();
        fs::remove_dir_all(own.join(planted)).unwrap();
        std::os::unix::fs::symlink(&victim, own.join(planted)).unwrap();
        assert!(open(&own, &shared).unwrap_err().contains("something else in the place"), "{planted}");
        assert_eq!(fs::read_dir(&victim).unwrap().count(), 0, "{planted}");
    }
}

#[cfg(unix)]
#[test]
fn only_files_that_the_engine_made_are_adopted_and_none_is_replaced() {
    let place = place_of("adopt");
    let (shared, own) = (place.join("shared"), place.join("own"));
    let first = module(&shared, KEY, "shared");
    module(&own.join("cache"), KEY, "another one");
    module(&own.join("cache"), OTHER, "new");
    module(&own.join("cache"), "no-module.bin", "x");
    std::os::unix::fs::symlink("/etc/hosts", own.join("cache/compiled/cranelift-x").join(KEY.replace("AB", "CD"))).unwrap();
    adopt(&own, &shared).unwrap();
    assert_eq!(fs::read(&first).unwrap(), b"shared");
    let mut there: Vec<String> = modules_in(&shared).unwrap().into_iter().map(|(_, file, _)| file).collect();
    there.sort();
    assert_eq!(there, [KEY, OTHER]);
}

/// Two engines of a person, and the folder of his own Wasmer beside them: a file with the name of a module of `bash` in that folder is seen by no job.
#[cfg(unix)]
#[test]
fn a_module_comes_from_the_folder_of_azci_and_of_the_same_engine_only() {
    let place = place_of("whose");
    let store = Store { root: place.join("store") };
    let engines = ["a", "b"].map(|name| {
        let program = place.join(name);
        fs::write(&program, name.repeat(9)).unwrap();
        crate::engine::WasmerChild::new(program)
    });
    let [first, second] = engines.each_ref().map(|engine| shared(&store, engine).unwrap());
    assert_ne!(first, second);
    assert_eq!(first, shared(&store, &engines[0]).unwrap());
    assert!(first.starts_with(store.root.join("engine")) && second.starts_with(store.root.join("engine")));
    module(&second, KEY, "of the other engine");
    open(&place.join("own"), &first).unwrap();
    assert_eq!(modules_in(&place.join("own/cache")).unwrap().len(), 0);
    // another build under the same name is another engine
    fs::write(place.join("a"), "a newer build").unwrap();
    assert_ne!(shared(&store, &engines[0]).unwrap(), first);
}
