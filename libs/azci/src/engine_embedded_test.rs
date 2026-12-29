use super::*;
use crate::scratch::{Held, Scratch};
use crate::engine::{select, Choice, WasmerChild, DEFAULT};
use crate::job::Engine as Backend;
use std::ffi::OsString;

/// A store folder that nothing else uses.
fn store(name: &str) -> Held<Store> {
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-embedded-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&folder).unwrap();
    Held::new(Store { root: folder.to_path_buf() }, folder)
}

#[test]
fn the_patch_set_of_the_manifest_is_the_one_of_the_commit_that_is_pinned() {
    let set = patch_set_of_manifest(MANIFEST).expect("tools.json lists the patches of the Wasmer of the store");
    assert_eq!(
        set, ENGINE_PATCH_SET,
        "tools.json has other patches than the commit of the fork that Cargo.toml pins: pin a commit that has them and name its set here"
    );
    assert!(set.starts_with("sha384:3d4710e0dcf0"));
}

#[test]
fn a_manifest_without_patches_or_with_a_wrong_digest_has_no_patch_set() {
    assert_eq!(patch_set_of_manifest("not json"), None);
    assert_eq!(patch_set_of_manifest(r#"{"tools":[{"name":"wasmer","version":"7.6.0","patches":[]}]}"#), None);
    assert_eq!(patch_set_of_manifest(r#"{"tools":[{"name":"wasmer","version":"7.6.0","patches":[{"sha384":"abc"}]}]}"#), None);
    let other = format!(r#"{{"tools":[{{"name":"wasmer","version":"1.0.0","patches":[{{"sha384":"{}"}}]}}]}}"#, "ab".repeat(48));
    assert_eq!(patch_set_of_manifest(&other), None);
}

#[test]
fn the_order_of_the_patches_is_part_of_the_set() {
    let (a, b) = ("ab".repeat(48), "cd".repeat(48));
    let make = |one: &str, two: &str| {
        format!(r#"{{"tools":[{{"name":"wasmer","version":"{WASMER_VERSION}","patches":[{{"sha384":"{one}"}},{{"sha384":"{two}"}}]}}]}}"#)
    };
    let first = patch_set_of_manifest(&make(&a, &b)).unwrap();
    let second = patch_set_of_manifest(&make(&b, &a)).unwrap();
    assert_ne!(first, second);
    assert_eq!(first, patch_set_of_manifest(&make(&a, &b)).unwrap());
}

#[test]
fn the_commit_in_the_manifest_of_the_crate_is_the_one_the_engine_names() {
    let manifest = include_str!("../Cargo.toml");
    let line = manifest.lines().find(|line| line.starts_with("wasmer-cli")).expect("Cargo.toml has the dependency on the fork");
    assert!(line.contains("https://github.com/fschutt/wasmer"), "{line}");
    assert!(line.contains(&format!("rev = \"{ENGINE_REV}\"")), "{line}");
    assert_eq!(ENGINE_REV.len(), 40);
    assert!(ENGINE_REV.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn the_cache_of_the_engine_is_named_by_version_patch_set_and_cpu_baseline() {
    assert_eq!(cache_name(ENGINE_PATCH_SET, "x86-64-v3"), format!("wasmer-7.6.0-{}-x86-64-v3", &ENGINE_PATCH_SET["sha384:".len()..][..12]));
    assert_eq!(cache_name("sha384:10fc0183c3235ecfd15a6b8e", "armv8-neon"), "wasmer-7.6.0-10fc0183c323-armv8-neon");
    assert_ne!(cache_name(ENGINE_PATCH_SET, "x86-64-v3"), cache_name(ENGINE_PATCH_SET, "armv8-neon"));
}

#[test]
fn a_process_is_the_engine_when_its_name_is_azci_wasmer() {
    let is = |name: &str| is_engine_call(Some(OsString::from(name).as_os_str()));
    assert!(is("azci-wasmer"));
    assert!(is("/home/user/.azci/engine/azci-wasmer"));
    assert!(!is("azci"));
    assert!(!is("/usr/bin/azci"));
    assert!(!is("azci-wasmer-old"));
    assert!(!is("wasmer"));
    assert!(!is_engine_call(None));
}

#[test]
fn without_a_choice_the_default_runs_a_named_one_wins_and_a_wrong_choice_is_an_error() {
    // a build with Wasmer inside runs it unless AZCI_ENGINE=binary; a build without keeps the binary of the store
    let default = if BUILT_IN { Choice::Embedded } else { Choice::Binary };
    assert_eq!(DEFAULT, default);
    assert_eq!(Choice::parse(None), Ok(default));
    assert_eq!(Choice::parse(Some("")), Ok(default));
    assert_eq!(Choice::parse(Some("  ")), Ok(default));
    assert_eq!(default.name(), if BUILT_IN { "embedded" } else { "binary" });
    assert_eq!(Choice::Binary.name(), "binary");
    assert_eq!(Choice::Embedded.name(), "embedded");
    assert_eq!(Choice::parse(Some("binary")), Ok(Choice::Binary));
    assert_eq!(Choice::parse(Some(" embedded ")), Ok(Choice::Embedded));
    assert!(Choice::parse(Some("llvm")).unwrap_err().contains("binary and embedded"));
}

#[test]
fn the_binary_choice_gives_the_wasmer_of_the_store_for_every_backend() {
    let store = store("binary");
    for backend in [Backend::Cranelift, Backend::Singlepass, Backend::Llvm, Backend::V8] {
        let engine = select(Choice::Binary, backend, PathBuf::from("/opt/wasmer/bin/wasmer"), &store).unwrap();
        assert_eq!(engine.program(), Path::new("/opt/wasmer/bin/wasmer"));
        assert_eq!(engine.cache_dir(), None);
    }
}

#[test]
fn the_default_choice_works_in_every_build_and_the_binary_one_is_always_there() {
    let store = store("default");
    let wasmer = PathBuf::from("/opt/wasmer/bin/wasmer");
    // a build with Wasmer inside gives the engine of this program and one without gives the binary of the store
    let engine = select(DEFAULT, Backend::Cranelift, wasmer.clone(), &store).unwrap();
    assert_eq!(engine.program() == wasmer, !BUILT_IN);
    // a job on a compiler that Wasmer inside has not is run by the binary of the store, with no refusal, in every build
    assert_eq!(select(DEFAULT, Backend::Llvm, wasmer.clone(), &store).unwrap().program(), wasmer);
    assert_eq!(select(Choice::Binary, Backend::Cranelift, wasmer.clone(), &store).unwrap().program(), wasmer);
}

#[cfg(not(all(feature = "embedded", panic = "unwind")))]
#[test]
fn a_build_without_wasmer_inside_refuses_the_embedded_choice_and_does_not_fall_back() {
    let store = store("refuse");
    let why = select(Choice::Embedded, Backend::Cranelift, PathBuf::from("/opt/wasmer/bin/wasmer"), &store).err().unwrap();
    assert!(why.contains("no Wasmer inside") || why.contains("aborts on a panic"), "{why}");
    assert!(!BUILT_IN);
    assert!(WasmerEmbedded::new(&store).is_err());
}

#[cfg(all(feature = "embedded", panic = "unwind", unix))]
#[test]
fn the_embedded_engine_runs_cranelift_and_singlepass_and_leaves_llvm_and_v8_to_the_binary() {
    let store = store("embedded");
    let wasmer = PathBuf::from("/opt/wasmer/bin/wasmer");
    for backend in [Backend::Cranelift, Backend::Singlepass] {
        let engine = select(Choice::Embedded, backend, wasmer.clone(), &store).unwrap();
        assert_ne!(engine.program(), wasmer);
        assert_eq!(engine.patch_set(&store).as_deref(), Some(ENGINE_PATCH_SET));
        let cache = engine.cache_dir().unwrap();
        assert!(cache.starts_with(store.root.join("engine")), "{}", cache.display());
        assert!(cache.file_name().unwrap().to_string_lossy().starts_with(&format!("wasmer-7.6.0-{}-", &ENGINE_PATCH_SET["sha384:".len()..][..12])));
        assert_eq!(engine.has("napi"), Ok(false));
        assert!(engine.has("quantum").is_err());
    }
    for backend in [Backend::Llvm, Backend::V8] {
        let engine = select(Choice::Embedded, backend, wasmer.clone(), &store).unwrap();
        assert_eq!(engine.program(), wasmer);
    }
}

#[cfg(all(feature = "embedded", panic = "unwind", unix))]
#[test]
fn the_command_of_the_embedded_engine_carries_the_arguments_and_its_own_cache() {
    let store = store("command");
    let engine = WasmerEmbedded::new(&store).unwrap();
    let reach = Reach { cache: Some("/own".into()), ..Reach::nothing(crate::engine_lock::Lock::Off) };
    let mut command = engine.command(&["run".to_string(), "--cranelift".to_string(), "wasmer/bash".to_string()], &reach).unwrap();
    let command = command.command();
    let args: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args, ["run", "--cranelift", "wasmer/bash"]);
    let cache = command.get_envs().find(|(name, _)| *name == "WASMER_CACHE_DIR").and_then(|(_, value)| value).unwrap();
    assert_eq!(Path::new(cache), Path::new("/own/cache"));
    assert!(command.get_envs().any(|(name, value)| name == "TZ" && value == Some("UTC".as_ref())), "the engine runs in UTC on every computer");
}

#[test]
fn the_binary_engine_has_no_cache_of_its_own_and_keeps_the_patch_set_of_its_file() {
    let store = store("child");
    let engine = WasmerChild::new("/somewhere/else/wasmer");
    assert_eq!(engine.cache_dir(), None);
    assert_eq!(engine.patch_set(&store), None);
}

#[test]
fn run_is_the_first_argument_that_makes_the_program_the_engine() {
    assert!(is_run_call(Some(OsString::from("__run").as_os_str())));
    assert!(!is_run_call(Some(OsString::from("run").as_os_str())));
    assert!(!is_run_call(Some(OsString::from("__supervise").as_os_str())));
    assert!(!is_run_call(None));
}
