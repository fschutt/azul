//! The real seam over a scripted server: what the window says of an old build, of a source without a release and of a folder.

use std::{path::Path, sync::Mutex};

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::{
    ssh::{HostKey, Output, Target},
    words::Outcome,
};

use super::*;

/// A server that answers every script with the same text and counts the calls.
struct OneAnswer {
    key: HostKey,
    text: String,
    scripts: Mutex<Vec<String>>,
}

impl SshTransport for OneAnswer {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(self.key.clone())
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().unwrap().push(script.to_string());
        Ok(Output { stdout: self.text.clone(), ..Output::default() })
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

fn server(text: &str) -> Arc<OneAnswer> {
    let line = "203.0.113.7 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH".to_string();
    let fingerprint = azworkspace_core::ssh_keys::fingerprint_of_line(&line).unwrap();
    Arc::new(OneAnswer { key: HostKey { line, algorithm: "ssh-ed25519".to_string(), fingerprint }, text: text.to_string(), scripts: Mutex::default() })
}

/// The folder of a command line with one proxy, as `azproxy install` leaves it.
fn old_folder(dir: &TempDir, known_hosts: &str) -> PathBuf {
    let folder = dir.path().join("old/home");
    std::fs::create_dir_all(folder.join("proxies")).unwrap();
    std::fs::write(folder.join("proxies/vps1"), format!("azproxy-record 1\nlogin root@203.0.113.7\nssh-port 22\nkey /home/me/.ssh/key\nbind 127.0.0.1\nport 8080\nbridge-public {}\nversion azproxy_0.2.0\nlink {}\n", "04".repeat(32), "04".repeat(48))).unwrap();
    std::fs::create_dir_all(folder.join("networks")).unwrap();
    std::fs::write(folder.join("networks/mesh"), "azproxy-network 1\nepoch 0\nmember vps1\n").unwrap();
    std::fs::write(folder.join("known_hosts"), format!("{known_hosts}\n")).unwrap();
    folder
}

fn fleet(dir: &TempDir, ssh: Arc<OneAnswer>) -> AzproxyFleet {
    AzproxyFleet::at(dir.path().join("home"), Arc::new(MemoryKeyring::default()), ssh, ("/nonexistent/source".to_string(), String::new()))
}

#[test]
fn a_folder_comes_over_and_its_server_is_looked_at_with_the_key_that_was_confirmed() {
    let dir = TempDir::new("workspace-fleet");
    let ssh = server("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA=69184aed4751bca639196e7c66a11ddb98077ec609e1a59a5de5818623044862\nAZPROXY_VERSION=azproxy 0.2.0\nLIST=mesh 4\nSITE=wp.example.org\n");
    let folder = old_folder(&dir, &ssh.key.line);
    let real = fleet(&dir, ssh.clone());
    let taken = real.import(&folder.display().to_string()).unwrap();
    assert_eq!((taken.proxies[0].name.as_str(), taken.proxies[0].host_key.as_deref()), ("vps1", Some(ssh.key.fingerprint.as_str())));
    assert_eq!(taken.networks, [TakenNetwork { name: "mesh".to_string(), members: vec!["vps1".to_string()] }]);
    let looks = real.look(&["vps1".to_string()]);
    let seen = looks[0].1.as_ref().unwrap();
    assert_eq!((seen.nodes[0].version.as_str(), seen.nodes[0].standing), ("0.2.0", Standing::Unknown));
    assert_eq!((seen.lists.clone(), seen.sites.len()), (vec![("mesh".to_string(), 4)], 1));
}

#[test]
fn a_host_key_that_nobody_confirmed_stops_the_look_before_a_script_runs() {
    let dir = TempDir::new("workspace-fleet");
    let ssh = server("ARCH=x86_64\n");
    let real = fleet(&dir, ssh.clone());
    real.import(&old_folder(&dir, "").display().to_string()).unwrap();
    let looks = real.look(&["vps1".to_string()]);
    assert_eq!(looks[0].1, Err(FleetError::Refused(Words::new("azworkspace-fleet-host-key"))));
    assert!(ssh.scripts.lock().unwrap().is_empty());
}

#[test]
fn a_build_without_a_release_key_says_so_and_a_folder_that_is_none_is_refused() {
    let dir = TempDir::new("workspace-fleet");
    let real = fleet(&dir, server(""));
    assert_eq!(real.newest(), Err(FleetError::NoKey));
    assert_eq!(real.import(&dir.path().display().to_string()), Err(FleetError::Refused(Words::new("azworkspace-fleet-no-home"))));
}
