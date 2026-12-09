//! The key of a connection lives in the agent of the transport and in no file: the real `ssh-agent`
//! and `ssh-add` of the computer, started by `AgentSsh`, hold it; the folder of the agent holds
//! only a socket and the public line; dropping the transport stops the agent and removes the
//! folder. (A real login through the agent is the run of `azworkspace-vmtest --key-in-memory`.)

#![cfg(unix)]

use std::{fs, path::Path, process::Command};

use azworkspace_core::{
    ssh::OpenSsh,
    ssh_agent::AgentSsh,
    ssh_keys::{blob_of_line, generate},
    stalwart_plan::Secret,
};

/// What `ssh-add -l` says for the agent at `socket`.
fn listed(socket: &Path) -> String {
    let out = Command::new("ssh-add").arg("-l").env("SSH_AUTH_SOCK", socket).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn the_agent_holds_the_key_and_no_file_does_and_it_is_gone_after_the_drop() {
    let pair = generate("agent-test").unwrap();
    let key = Secret::new(&pair.private_pem);
    let transport = AgentSsh::start(OpenSsh::default(), None, &key, "ssh-agent", "ssh-add").unwrap();
    let socket = transport.socket().to_path_buf();
    let dir = socket.parent().unwrap().to_path_buf();

    assert!(listed(&socket).contains(&pair.fingerprint), "the agent lists the key of the pair");

    // the folder holds the socket and the public line, nothing else, and not the key
    let mut names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["agent".to_string(), "key.pub".to_string()]);
    let public = fs::read_to_string(dir.join("key.pub")).unwrap();
    assert_eq!(blob_of_line(&public).unwrap(), blob_of_line(&pair.public_line).unwrap());
    assert!(!public.contains("PRIVATE"));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700, "only the user can enter the folder");

    drop(transport);
    assert!(!dir.exists(), "the folder of the agent is removed with the transport");
    assert!(!listed(&socket).contains(&pair.fingerprint), "the agent is gone");
}

#[test]
fn a_key_the_agent_refuses_is_the_words_of_an_unusable_key_and_leaves_no_folder() {
    // a parent of its own: the other tests make their agent folders in the temporary folder at the same time
    let parent = std::env::temp_dir().join(format!("azworkspace-testbeds-agent-refused-{}", std::process::id()));
    fs::create_dir_all(&parent).unwrap();
    let error = AgentSsh::start_in(&parent, OpenSsh::default(), None, &Secret::new("this is not a key\n"), "ssh-agent", "ssh-add").unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-key-unusable");
    assert!(!format!("{error:?}").contains("this is not a key"));
    let left: Vec<_> = fs::read_dir(&parent).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(left.is_empty(), "a refused key leaves no folder behind: {left:?}");
    fs::remove_dir(&parent).unwrap();
}

#[test]
fn a_computer_without_the_agent_program_says_so() {
    let pair = generate("none").unwrap();
    let error = AgentSsh::start(OpenSsh::default(), None, &Secret::new(&pair.private_pem), "no-such-agent-program", "ssh-add").unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-agent-unavailable");
}
