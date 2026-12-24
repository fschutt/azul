use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{ssh::{HostKey, Output}, words::{Outcome, Words}};

use super::*;
use crate::scratch::Scratch;

/// Three machines behind one transport, told apart by their host.
struct Three;

impl SshTransport for Three {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        assert!(script.contains("__facts") && script.contains("__running"));
        assert!(timeout <= Duration::from_secs(60), "a machine that hangs does not hold the list");
        let out = |code: i32, stdout: &str| Ok(Output { code, stdout: stdout.to_string(), stderr: String::new(), truncated: false, ..Output::default() });
        match target.host.as_str() {
            "busy" => out(0, "azci=0.2.0\ntarget=x86_64-unknown-linux-musl\nproto=3\nAZ-RUNNING=2\n"),
            "old" => out(0, "azci=0.1.0\nproto=1\n"),
            "none" => out(127, ""),
            "changed" => Err(Words::new("azworkspace-ssh-host-key-changed")),
            _ => Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
        }
    }

    fn copy_file(&self, _: &Target, _: &Path, _: &str, _: Duration) -> Outcome<()> {
        panic!("a question copies nothing")
    }
}

#[test]
fn each_machine_says_for_itself_and_its_version_is_kept() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-install-ask-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("nodes")).unwrap();
    let dir = Scratch::new(dir);
    let names: Vec<String> = ["busy", "old", "none", "off", "changed", "nokey", "new"].iter().map(ToString::to_string).collect();
    for name in &names {
        std::fs::write(dir.join("nodes").join(name), format!("login=me@{name}\nport=22\nkey=/k\n")).unwrap();
    }
    // the host key of one of them was confirmed by nobody
    let known: String = names.iter().filter(|name| *name != "new").map(|name| format!("{name} ssh-ed25519 AAAA\n")).collect();
    std::fs::write(dir.join("known_hosts"), known).unwrap();
    let transport = |node: &node::Node| -> Result<Arc<dyn SshTransport>, Words> {
        assert_eq!(node.key, PathBuf::from("/k"));
        if node.name == "nokey" { Err(Words::new("azworkspace-connect-no-keychain")) } else { Ok(Arc::new(Three)) }
    };
    let mut asked = names.clone();
    asked.push("nobody".to_string());
    let said = ask(&dir, &asked, &transport);
    assert_eq!(said.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), asked);
    assert_eq!(said[0].1, Asked::Answers(Some(2)));
    assert_eq!(said[1].1, Asked::Answers(None), "an older azci does not say how many jobs run");
    assert_eq!(said[2].1, Asked::Not(Words::new("azworkspace-mesh-asked-no-azci")));
    assert_eq!(said[3].1, Asked::Silent);
    assert_eq!(said[4].1, Asked::Not(Words::new("azworkspace-ssh-host-key-changed")), "a changed host key is not a machine that is off");
    assert_eq!(said[5].1, Asked::Not(Words::new("azworkspace-connect-no-keychain")));
    assert_eq!(said[6].1, Asked::Unconfirmed, "nothing was sent to it");
    assert!(matches!(&said[7].1, Asked::Not(_)), "there is no such machine");
    let seen = update::load_seen(&Store { root: dir.to_path_buf() }).unwrap();
    assert_eq!(seen.get("busy").map(|s| s.reported.azci.as_str()), Some("0.2.0"));
    assert_eq!(seen.len(), 2);
    assert_eq!(ask(&dir, &[], &transport), Vec::new());
}
