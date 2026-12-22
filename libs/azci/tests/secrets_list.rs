//! The program itself: a job for another machine asks AzWorkspace for its secrets, and when the list says no, nothing is sent. The same
//! file runs against the build with a window (the default features) and the one of the install script (`--no-default-features`).
//!
//! The ssh here is a script that writes down what it was called with, so nothing leaves this computer.
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const VALUE: &str = "the-value-nobody-reads";

struct World(PathBuf);

impl World {
    /// A computer with the ssh nodes `box` and `local`, and an AzWorkspace that lets no machine see `GH_TOKEN`.
    fn new(name: &str) -> World {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("secrets-list-{name}-{}", std::process::id()));
        let world = World(home.clone());
        for folder in ["", "node", "nodes", "bin", "user", "src"] {
            fs::create_dir_all(home.join(folder)).unwrap();
            fs::set_permissions(home.join(folder), fs::Permissions::from_mode(0o700)).unwrap();
        }
        for node in ["box", "local"] {
            world.file(&format!("nodes/{node}"), &format!("login=ci@192.0.2.1\nport=22\nkey={}\n", home.join("key").display()), 0o600);
        }
        // a split takes its files from a checkout
        assert!(Command::new("git").args(["init", "-q"]).current_dir(home.join("src")).status().unwrap().success());
        world.file("key", "no key\n", 0o600);
        world.file("src/steps.txt", "true\n", 0o600);
        world.file("workspace.json", "{}", 0o600);
        world.file("bin/ssh", &format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 255\n", home.join("ssh.txt").display()), 0o700);
        let says = "cat >> \"$(dirname \"$0\")/asked.txt\"\necho 'AzWorkspace: box may not see the secret GH_TOKEN' >&2\nexit 1\n";
        world.file("AzWorkspace", &format!("#!/bin/sh\n{says}"), 0o700);
        world.file("node/keeper", home.join("AzWorkspace").to_str().unwrap(), 0o600);
        world
    }

    fn file(&self, name: &str, text: &str, mode: u32) {
        fs::write(self.0.join(name), text).unwrap();
        fs::set_permissions(self.0.join(name), fs::Permissions::from_mode(mode)).unwrap();
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap_or_default()
    }

    /// Whether ssh was called for a node. azci also asks ssh what it can do (`ssh -Q kex`), which reaches nobody.
    fn reached_a_machine(&self) -> bool {
        self.text("ssh.txt").contains("192.0.2.1")
    }

    fn azci(&self, words: &[&str]) -> Output {
        let path = format!("{}:{}", self.0.join("bin").display(), std::env::var("PATH").unwrap_or_default());
        Command::new(env!("CARGO_BIN_EXE_azci"))
            .args(words)
            .current_dir(self.0.join("src"))
            .env("AZCI_HOME", &self.0)
            .env("HOME", self.0.join("user"))
            .env("PATH", path)
            .env("AZCI_UPDATE_HINT", "off")
            .env_remove("AZCI_NODE_HOME")
            .output()
            .unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn said(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

#[test]
fn a_job_for_another_machine_stops_before_it_starts_and_the_secret_is_named() {
    for (name, words) in [
        ("run", &["run", "--node", "box", "--secret", "GH_TOKEN", "--", "true"][..]),
        ("split", &["split", "--node", "box", "--secret", "GH_TOKEN", "steps.txt"][..]),
    ] {
        let world = World::new(name);
        let out = world.azci(words);
        let text = said(&out);
        assert!(!out.status.success(), "{name}: {text}");
        assert!(text.contains("box may not see the secret GH_TOKEN") && !text.contains(VALUE), "{name}: {text}");
        assert!(world.text("asked.txt").contains("\"runner\":\"box\""), "{name}: AzWorkspace was asked for this machine: {}", world.text("asked.txt"));
        assert!(!world.reached_a_machine(), "{name}: something was sent: {}", world.text("ssh.txt"));
    }
}

#[test]
fn a_machine_that_is_called_local_is_not_taken_for_this_one() {
    let world = World::new("local");
    let out = world.azci(&["run", "--node", "local", "--secret", "GH_TOKEN", "--", "true"]);
    let text = said(&out);
    assert!(!out.status.success() && text.contains("another name"), "{text}");
    assert!(world.text("asked.txt").is_empty() && !world.reached_a_machine(), "{}", world.text("ssh.txt"));
}
