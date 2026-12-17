use super::*;
use crate::scratch::{Held, Scratch};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

/// A file that stands for the `wasmer` program: a shell script.
#[cfg(unix)]
fn fake(name: &str, script: &str) -> Held<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-engine-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("wasmer");
    fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    Held::new(file, Scratch::new(folder))
}

#[cfg(unix)]
#[test]
fn the_version_is_the_first_answer_of_the_engine_and_none_when_it_does_not_run() {
    let version = fake("version", "echo 'wasmer 7.6.0'");
    let engine = WasmerChild::new(version.to_path_buf());
    assert_eq!(engine.version().as_deref(), Some("wasmer 7.6.0"));
    let failing = fake("broken", "echo 'no'; exit 3");
    let broken = WasmerChild::new(failing.to_path_buf());
    assert_eq!(broken.version(), None);
    assert_eq!(WasmerChild::new("/there/is/no/wasmer").version(), None);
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
    assert!(without.has("quantum").unwrap_err().contains("unknown engine feature"));
    assert!(WasmerChild::new("/there/is/no/wasmer").has("napi").is_err());
}

#[test]
fn the_command_is_the_program_with_the_arguments_and_nothing_else() {
    let engine = WasmerChild::new("/opt/wasmer/bin/wasmer");
    let command = engine.command(&["run".to_string(), "--cranelift".to_string(), "wasmer/bash".to_string()]);
    assert_eq!(command.get_program(), "/opt/wasmer/bin/wasmer");
    let args: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args, ["run", "--cranelift", "wasmer/bash"]);
    assert_eq!(command.get_envs().count(), 0);
    assert_eq!(engine.program(), Path::new("/opt/wasmer/bin/wasmer"));
}
