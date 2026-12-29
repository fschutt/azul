use super::*;
use crate::scratch::{Held, Scratch};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

/// A file that stands for the `wasmer` program: a shell script.
#[cfg(unix)]
fn fake(name: &str, script: &str) -> Held<PathBuf> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-engine-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("wasmer");
    crate::scratch::write_exe(&file, &format!("#!/bin/sh\n{script}\n")).unwrap();
    Held::new(file, Scratch::new(folder))
}

#[cfg(unix)]
#[test]
fn the_version_is_the_first_answer_of_the_engine_and_one_that_does_not_run_says_why() {
    let version = fake("version", "echo 'wasmer 7.6.0'");
    let engine = WasmerChild::new(version.to_path_buf());
    assert_eq!(engine.version().as_deref(), Ok("wasmer 7.6.0"));
    let failing = fake("broken", "echo 'no home' >&2; exit 3");
    let broken = WasmerChild::new(failing.to_path_buf());
    assert!(broken.version().unwrap_err().ends_with("3: no home"), "{:?}", broken.version());
    assert!(WasmerChild::new("/there/is/no/wasmer").version().is_err());
}

#[cfg(unix)]
#[test]
fn a_feature_is_in_the_help_of_the_engine() {
    let napi = fake("napi", r#"case "$1" in run) echo '  --experimental-napi  node modules';; esac"#);
    let with = WasmerChild::new(napi.to_path_buf());
    assert_eq!(with.has("napi"), Ok(true));
    let plain = fake("no-napi", r#"case "$1" in run) echo '  --cranelift';; esac"#);
    let without = WasmerChild::new(plain.to_path_buf());
    assert_eq!(without.has("napi"), Ok(false));
    // mounts that the guest only reads: a flag of our patches
    assert_eq!(with.has("volume-ro"), Ok(false));
    let ours = fake("volume-ro", r#"case "$1" in run) echo '      --volume-ro <[HOST_DIR:]GUEST_DIR_RO>';; esac"#);
    assert_eq!(WasmerChild::new(ours.to_path_buf()).has("volume-ro"), Ok(true));
    assert!(without.has("quantum").unwrap_err().contains("unknown engine feature"));
    assert!(WasmerChild::new("/there/is/no/wasmer").has("napi").is_err());
}

#[test]
fn a_job_with_node_gets_the_engine_of_the_store_unless_somebody_chose() {
    let tools = |names: &[&str]| -> Vec<Used> { names.iter().map(|name| Used { name: name.to_string(), digest: String::new(), package: true }).collect() };
    let (node, none) = (tools(&["git", "node", "node-tools"]), tools(&["git", "node-quickjs"]));
    for nobody in [None, Some(""), Some(" ")] {
        assert_eq!(choice_for(nobody, Choice::Embedded, &node), Ok(Choice::Binary));
        assert_eq!(choice_for(nobody, Choice::Embedded, &none), Ok(Choice::Embedded));
        assert_eq!(choice_for(nobody, Choice::Binary, &none), Ok(Choice::Binary));
    }
    // who names one gets it, and the job says why node does not run on it
    assert_eq!(choice_for(Some("embedded"), Choice::Embedded, &node), Ok(Choice::Embedded));
    assert_eq!(choice_for(Some("binary"), Choice::Embedded, &none), Ok(Choice::Binary));
    assert!(choice_for(Some("other"), Choice::Embedded, &node).is_err());
}

#[test]
fn a_program_that_somebody_named_is_the_engine_unless_the_choice_says_another() {
    let of = |engine: Option<&str>, wasmer: Option<&str>| asked_by(engine.map(str::to_string), wasmer.map(Into::into));
    assert_eq!(of(None, Some("/opt/wasmer")).as_deref(), Some("binary"));
    assert_eq!(of(Some(" "), Some("/opt/wasmer")).as_deref(), Some("binary"));
    assert_eq!(of(Some("embedded"), Some("/opt/wasmer")).as_deref(), Some("embedded"));
    assert_eq!((of(None, Some("")), of(None, None)), (None, None));
}

#[test]
fn the_command_is_the_program_with_the_arguments_and_the_zone_utc() {
    let engine = WasmerChild::new("/opt/wasmer/bin/wasmer");
    let mut command = engine.command(&["run".to_string(), "--cranelift".to_string(), "wasmer/bash".to_string()], &Reach::nothing(Lock::Off)).unwrap();
    let command = command.command();
    assert_eq!(command.get_program(), "/opt/wasmer/bin/wasmer");
    let args: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args, ["run", "--cranelift", "wasmer/bash"]);
    // and the folder that it looks for first
    let envs = command.get_envs().map(|(name, value)| (name.to_str().unwrap(), value.and_then(std::ffi::OsStr::to_str).unwrap()));
    assert_eq!(envs.collect::<Vec<_>>(), [("TZ", "UTC"), ("WASMER_DIR", "/")]);
    assert_eq!(engine.program(), Path::new("/opt/wasmer/bin/wasmer"));
}
