//! The lines of `azci native setup --print` and the look at the node: a fake home, a fake cgroup, a fake list file.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::scratch::Scratch;
use crate::cgroup::Source;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-native-setup-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn put(home: &Path, file: &str, content: &str) {
    let path = home.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn names(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}

#[test]
fn a_home_with_keys_and_files_of_services_is_told_by_the_names_of_what_it_holds() {
    let home = folder("home");
    put(&home, ".ssh/id_ed25519", "KEY-CANARY");
    put(&home, ".ssh/id_rsa", "KEY-CANARY");
    put(&home, ".ssh/id_rsa.pub", "public");
    put(&home, ".ssh/known_hosts", "hosts");
    put(&home, ".ssh/config", "config");
    put(&home, ".aws/credentials", "AWS-CANARY");
    put(&home, ".netrc", "NETRC-CANARY");
    put(&home, ".config/gcloud/credentials.db", "GCLOUD-CANARY");
    fs::create_dir_all(home.join(".gnupg/private-keys-v1.d")).unwrap();
    let variables = names(&["PATH", "HOME", "GITHUB_TOKEN", "AWS_SECRET_ACCESS_KEY", "SSH_AUTH_SOCK", "LANG", "AWS_ACCESS_KEY_ID", "GITHUB_TOKEN"]);
    let found = credentials(Some(&home), &variables);
    assert_eq!(
        found,
        [
            "~/.ssh/id_ed25519",
            "~/.ssh/id_rsa",
            "~/.aws/credentials",
            "~/.netrc",
            "~/.config/gcloud/",
            "$AWS_ACCESS_KEY_ID",
            "$AWS_SECRET_ACCESS_KEY",
            "$GITHUB_TOKEN",
            "$SSH_AUTH_SOCK"
        ]
    );
    // an empty folder of keys, a public key and the lists of hosts stay out of the list
    assert!(!found.iter().any(|name| name.contains("gnupg") || name.ends_with(".pub") || name.contains("known_hosts") || name == "~/.ssh/config"), "{found:?}");
}

#[test]
fn a_clean_home_gives_an_empty_list_and_a_missing_home_looks_at_the_variables_alone() {
    let home = folder("clean");
    assert!(credentials(Some(&home), &names(&["PATH", "HOME", "LANG"])).is_empty());
    assert_eq!(credentials(None, &names(&["PATH", "NPM_TOKEN"])), ["$NPM_TOKEN"]);
    assert_eq!(credentials(Some(Path::new("")), &names(&["KUBECONFIG"])), ["$KUBECONFIG"]);
}

#[test]
fn the_variables_of_the_environment_are_kept_by_their_names_and_the_values_are_dropped() {
    let environment = vec![
        (OsString::from("GITHUB_TOKEN"), OsString::from("VALUE-CANARY-1")),
        (OsString::from("PATH"), OsString::from("/usr/bin")),
        (OsString::from("DB_PASSWORD"), OsString::from("VALUE-CANARY-2")),
    ];
    let kept = variable_names(environment.into_iter());
    assert_eq!(kept, ["GITHUB_TOKEN", "PATH", "DB_PASSWORD"]);
    let found = credentials(None, &kept);
    assert_eq!(found, ["$DB_PASSWORD", "$GITHUB_TOKEN"]);
    let said = text("azci-node", Path::new("/store"), &Ok(()), &Ok("x".to_string()), None, &found, "locked", "there is none");
    assert!(!said.contains("VALUE-CANARY"), "{said}");
}

#[test]
fn the_group_kvm_is_read_from_the_two_files_of_the_system() {
    let groups = "root:x:0:\nkvm:x:108:azci-node\nusers:x:100:\n";
    assert_eq!(kvm_member("Name:\tazci\nGroups:\t100 108 1000 \nUmask:\t0022\n", groups), Some(true));
    assert_eq!(kvm_member("Groups:\t100 1000 \n", groups), Some(false));
    assert_eq!(kvm_member("Groups:\n", groups), Some(false));
    assert_eq!(kvm_member("Groups:\t108\n", "root:x:0:\nusers:x:100:\n"), None);
}

#[test]
fn the_lines_make_a_user_of_its_own_and_tell_what_the_node_holds() {
    let root = Path::new("/home/azci/.azci");
    let said = text("builder", root, &Ok(()), &Ok("/sys/fs/cgroup/azci.service hands down cpu memory pids and takes folders from this user".to_string()), Some(true), &[], "locked", "there is none");
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines[0], "# as root: azci prints these lines, and you run them");
    assert_eq!(lines[1], "useradd --system --create-home --home-dir /var/lib/builder --shell /usr/sbin/nologin --groups kvm builder");
    assert_eq!(lines[2], "chmod 700 /var/lib/builder");
    assert!(lines.contains(&"Delegate=pids memory cpu") && lines.contains(&"DelegateSubgroup=azci"), "{said}");
    // two units, two users: the one that signs is not the one that runs the jobs, and none of them gets new rights
    assert_eq!((lines.iter().filter(|line| **line == "User=builder").count(), lines.iter().filter(|line| **line == "User=azci-sign").count()), (1, 1), "{said}");
    assert_eq!(lines.iter().filter(|line| **line == "NoNewPrivileges=yes").count(), 2);
    assert!(lines.contains(&"RuntimeDirectoryMode=0750") && said.contains("AZCI_CACHE_SIGNER_SOCKET=/run/azci-sign/socket"), "{said}");
    assert!(said.contains("# as builder: the list of the programs is the file /home/azci/.azci/native-allow with mode 600"), "{said}");
    assert!(lines.contains(&"azci native allow linux PROGRAM --repo OWNER/NAME"), "{said}");
    assert!(lines.contains(&"list file: in order"), "{said}");
    assert!(said.contains("\ncgroup: /sys/fs/cgroup/azci.service hands down cpu memory pids"), "{said}");
    assert!(lines.contains(&"group kvm: this user is in it"), "{said}");
    assert!(lines.contains(&"credentials: 0 found in the home and the variables of this user"), "{said}");
    assert!(!said.contains("warning"), "{said}");
}

#[test]
fn a_user_with_credentials_gets_a_warning_with_their_names_and_the_user_of_its_own_as_the_remedy() {
    let found = names(&["~/.ssh/id_ed25519", "$GITHUB_TOKEN"]);
    let said = text("azci-node", Path::new("/r"), &Ok(()), &Ok("ok".to_string()), Some(false), &found, "locked", "there is none");
    let warning = said.lines().find(|line| line.starts_with("warning")).unwrap();
    assert_eq!(
        warning,
        "warning: this user holds credentials, and the native steps of an approved repository run as this user: ~/.ssh/id_ed25519, $GITHUB_TOKEN. Run azci as a user of its own: the useradd line above"
    );
    assert!(said.contains("group kvm: this user is outside it; as root: usermod --append --groups kvm USER"), "{said}");
    assert!(!said.contains("credentials: 0 found"), "{said}");
}

#[test]
fn the_list_file_with_bits_of_group_or_others_is_told_with_its_chmod_line() {
    let root = folder("list");
    let file = native_linux::list_path(&root);
    fs::write(&file, "macos\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o664)).unwrap();
    let verdict = private::check_files(&native_linux::files_of(&root));
    let why = verdict.clone().unwrap_err();
    assert!(why.ends_with(&format!("chmod 600 {}", file.display())), "{why}");
    let said = text("azci-node", &root, &verdict, &Ok("ok".to_string()), None, &[], "locked", "there is none");
    assert!(said.contains(&format!("\nlist file: {why}")), "{said}");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(private::check_files(&native_linux::files_of(&root)), Ok(()));
}

#[test]
fn the_look_at_the_cgroup_only_reads_and_names_what_is_missing() {
    let mount = folder("cgroups");
    let base = mount.join("azci.service");
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join("cgroup.subtree_control"), "cpu memory pids\n").unwrap();
    let own = mount.join("proc-self-cgroup");
    fs::write(&own, "0::/azci.service\n").unwrap();
    let source = Source { mount: mount.clone(), own, memory_mb: 8192, cores: 4 };
    let said = cgroup::look(&source).unwrap();
    assert_eq!(said, format!("{} hands down cpu memory pids and takes folders from this user", base.display()));
    assert_eq!(fs::read_dir(&base).unwrap().count(), 1, "the look made a folder");
    // a controller that the cgroup keeps for itself
    fs::write(base.join("cgroup.subtree_control"), "cpu pids\n").unwrap();
    let why = cgroup::look(&source).unwrap_err();
    assert!(why.contains("hands down cpu pids, and memory are missing") && why.contains("Delegate=pids memory cpu"), "{why}");
    // a cgroup that hands down an empty list
    fs::write(base.join("cgroup.subtree_control"), "").unwrap();
    assert!(cgroup::look(&source).unwrap_err().contains("hands down an empty list, and cpu memory pids are missing"));
    // a cgroup that refuses a folder of this user (root may write anywhere)
    if native_linux::current_uid() != 0 {
        fs::set_permissions(&base, fs::Permissions::from_mode(0o555)).unwrap();
        let why = cgroup::look(&source).unwrap_err();
        fs::set_permissions(&base, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(why.contains("refuses folders from this user") && why.contains("Delegate=pids memory cpu"), "{why}");
    }
    // the folder of the cgroup is gone
    fs::remove_dir_all(&base).unwrap();
    assert!(cgroup::look(&source).unwrap_err().contains("is not a folder"));
}

#[test]
fn the_command_prints_with_print_and_takes_a_name_of_a_user() {
    let kept = folder("store");
    let store = Store { root: kept.to_path_buf() };
    let why = command(&store, &[]).unwrap_err();
    assert!(why.contains("azci native setup --print"), "{why}");
    assert!(command(&store, &["--user", "Bad Name", "--print"]).unwrap_err().contains("--user takes a name"));
    assert!(command(&store, &["--user"]).unwrap_err().contains("--user takes a name"));
    assert!(command(&store, &["--print", "--other"]).unwrap_err().starts_with("usage: azci native setup --print"));
    let list = private::check_files(&native_linux::files_of(&store.root));
    let said = text("builder", &store.root, &list, &Err("the cgroup of the test".to_string()), None, &[], "locked", "there is none");
    assert!(said.contains("useradd --system --create-home --home-dir /var/lib/builder"), "{said}");
    assert!(said.contains("\nlist file: in order\n"), "{said}");
}

#[test]
fn the_key_that_signs_is_told_with_the_one_who_holds_it() {
    let root = folder("signer");
    let get = |name: &str| (name == "AZCI_CACHE_SIGN_HOME").then(|| root.display().to_string());
    assert_eq!(signer(&get), "there is none");
    fs::write(root.join(crate::cache_trust::SIGN_KEY_NAME), "k").unwrap();
    assert!(signer(&get).starts_with("in a file that this user reads"), "{}", signer(&get));
    let gone = |name: &str| (name == "AZCI_CACHE_SIGNER_SOCKET").then(|| root.join("s").display().to_string());
    assert!(signer(&gone).contains("does not answer"), "{}", signer(&gone));
}
