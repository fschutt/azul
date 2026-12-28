use super::*;

#[test]
fn it_begins_empty_and_holds_what_was_set() {
    let mut variables = Variables::none();
    assert_eq!(variables.iter().count(), 0);
    variables.set("PATH", "/bin").unwrap();
    variables.set("PATH", "/usr/bin").unwrap();
    assert_eq!(variables.iter().collect::<Vec<_>>(), [(OsStr::new("PATH"), OsStr::new("/usr/bin"))]);
    variables.remove("PATH");
    assert_eq!(variables.get("PATH"), None);
}

/// The rule of this crate: nothing in it can read the environment of its own process.
#[test]
fn no_file_of_this_crate_reads_the_environment_of_its_process() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut read = 0;
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with("_test.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        for word in ["env::", "environ", "getenv", "option_env"] {
            let found = text.lines().find(|line| line.contains(word) && !line.trim_start().starts_with("//"));
            assert_eq!(found, None, "{name}");
        }
        read += 1;
    }
    assert!(read >= 8, "{read} files");
}

#[test]
fn a_name_that_the_system_cannot_hold_is_refused() {
    let mut variables = Variables::none();
    for name in ["", "A=B", "A\0"] {
        assert_eq!(variables.set(name, "x"), Err(NotSet::BadName));
    }
    assert_eq!(variables.set("A", "x\0y"), Err(NotSet::BadValue));
    // inputs of an action have names like this one
    assert_eq!(variables.set("INPUT_FETCH-DEPTH", "1"), Ok(()));
}

#[test]
fn a_secret_becomes_a_variable_only_where_the_person_agreed() {
    let secret = Secret::new("hush".into());
    let mut variables = Variables::none();
    assert_eq!(variables.set_as_the_workflow_says("KEY", &secret, Readers::ProgramsOfTheUser(Agreed::No)), Err(NotSet::OthersCouldRead));
    assert_eq!(variables.iter().count(), 0);
    variables.set_as_the_workflow_says("KEY", &secret, Readers::ProgramsOfTheUser(Agreed::Yes)).unwrap();
    variables.set_as_the_workflow_says("OTHER", &secret, Readers::Nobody).unwrap();
    assert_eq!(variables.secrets().collect::<Vec<_>>(), ["KEY", "OTHER"]);
    variables.set("KEY", "plain").unwrap();
    assert_eq!(variables.secrets().collect::<Vec<_>>(), ["OTHER"]);
}

#[test]
fn nothing_prints_a_value() {
    let mut variables = Variables::none();
    let secret = Secret::new("hush".into());
    variables.set("PLAIN", "hush").unwrap();
    variables.set_as_the_workflow_says("KEY", &secret, Readers::Nobody).unwrap();
    assert!(!format!("{variables:?} {secret:?}").contains("hush"));
}

#[test]
fn names_that_look_like_a_secret() {
    for name in ["GITHUB_PAT", "RUNNER_X_KEY", "github_token", "MY_PASSPHRASE", "DB_PASS", "AWS_SECRET_ACCESS_KEY", "ssh-key", "NPM_AUTH", "MYSQL_PWD"] {
        assert_eq!(looks(name), Looks::LikeASecret, "{name}");
    }
    for name in ["PATH", "GITHUB_PATH", "PWD", "OLDPWD", "KEYBOARD", "COMPASS", "GITHUB_SHA", "RUNNER_TEMP"] {
        assert_eq!(looks(name), Looks::Plain, "{name}");
    }
}

#[cfg(unix)]
#[cfg(unix)]
#[test]
fn a_secret_lies_in_a_file_of_its_own_as_long_as_somebody_holds_it() {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::env::temp_dir().join(format!("walls-secret-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let secret = Secret::new("hush".into());
    let file = secret.file(&folder, "one").unwrap();
    assert_eq!(fs::read_to_string(file.path()).unwrap(), "hush");
    assert_eq!(fs::metadata(file.path()).unwrap().permissions().mode() & 0o777, 0o400);
    assert_eq!(secret.file(&folder, "one").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    std::os::unix::fs::symlink(folder.join("elsewhere"), folder.join("link")).unwrap();
    assert_eq!(secret.file(&folder, "link").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert!(!folder.join("elsewhere").exists());
    let path = file.path().to_path_buf();
    drop(file);
    assert!(!path.exists());
    fs::remove_file(folder.join("link")).unwrap();
    fs::remove_dir(folder).unwrap();
}
