//! The first sign-in with a password against a real sshd. Ignored: it needs `/usr/sbin/sshd`, `cc` and libpam. It needs no root: the bed
//! (`testbeds/ssh_password`) gives an sshd that runs as this user a login with a password of its own, all in a folder of the test.
//!
//! `cargo test -p azlin-workspace-core --lib ssh_password_live_test -- --ignored`

use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    key_store::MemoryKeyStore,
    ssh::{pin, HostKey, Output, SignInWay},
    ssh_keys::{generate, KeyPair},
    ssh_russh::RusshSsh,
};

const FIRST: &str = "from-the-e-mail-1";
const PASSWORD_ONLY: &str = "PasswordAuthentication yes\nKbdInteractiveAuthentication no\n";
const QUESTIONS_ONLY: &str = "PasswordAuthentication no\nKbdInteractiveAuthentication yes\n";

fn testbed(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testbeds/ssh_password").join(name)
}

struct Bed {
    dir: TempDir,
    sshd: Child,
    target: Target,
    key: KeyPair,
    store: MemoryKeyStore,
}

impl Drop for Bed {
    fn drop(&mut self) {
        // drop: a server that ended already is what is wanted
        let _ = (self.sshd.kill(), self.sshd.wait());
    }
}

/// The scripts of the app with the paths of the bed.
#[derive(Clone)]
struct Way {
    ssh: std::sync::Arc<dyn PasswordWay>,
    swaps: Vec<(String, String)>,
}

impl SshTransport for Way {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.ssh.scan_host_key(host, port)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        let script = self.swaps.iter().fold(script.to_string(), |script, (from, to)| script.replace(from, to));
        assert!(!script.contains("$HOME") && !script.contains("/etc/"), "the bed leaves the machine alone: {script}");
        self.ssh.run(target, &script, timeout)
    }

    fn offers(&self, target: &Target) -> Outcome<Offers> {
        self.ssh.offers(target)
    }
}

impl PasswordWay for Way {
    fn again_with(&self, password: &Secret) -> Box<dyn PasswordWay> {
        Box::new(Way { ssh: self.ssh.again_with(password).into(), swaps: self.swaps.clone() })
    }

    fn renew(&self, target: &Target, new: &Secret, timeout: Duration) -> Outcome<()> {
        self.ssh.renew(target, new, timeout)
    }
}

fn cc(args: &[&str]) {
    let out = Command::new("cc").args(args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

impl Bed {
    /// `first` stands before the folder that the app writes to, `last` after it: the first line of a setting counts for sshd.
    fn new(first: &str, last: &str) -> Bed {
        let dir = TempDir::new("ssh-password");
        let at = |name: &str| dir.path().join(name).display().to_string();
        for folder in ["ssh/sshd_config.d", "pam.d", "home/.ssh"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let source = testbed("bed.c").display().to_string();
        let here = format!("-DAZ_BED=\"{}\"", dir.path().display());
        cc(&["-shared", "-fPIC", "-fno-builtin", "-DMODULE", &here, "-o", &at("pam_bed.so"), &source, "-l:libpam.so.0"]);
        cc(&["-shared", "-fPIC", "-fno-builtin", &here, "-o", &at("preload.so"), &source, "-l:libpam.so.0"]);
        fs::write(dir.path().join("pam.d/bed"), ["auth", "account", "password", "session"].map(|kind| format!("{kind} required {}\n", at("pam_bed.so"))).concat()).unwrap();
        fs::copy(testbed("passwd"), dir.path().join("passwd")).unwrap();
        fs::write(dir.path().join("password"), format!("{FIRST}\n")).unwrap();
        fs::write(dir.path().join("language"), "en\n").unwrap();
        assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f", &at("ssh/host")]).status().unwrap().success());
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nPidFile {}\nAuthorizedKeysFile {}\nStrictModes no\nUsePAM yes\nLogLevel DEBUG1\n{first}Include {}/*.conf\n{last}",
            at("ssh/host"), at("pid"), at("home/.ssh/authorized_keys"), at("ssh/sshd_config.d")
        );
        fs::write(dir.path().join("ssh/sshd_config"), config).unwrap();
        script(&dir.path().join("sshd"), &format!("exec /usr/sbin/sshd -f {} \"$@\"", at("ssh/sshd_config")));
        script(&dir.path().join("chpasswd"), &format!("IFS=: read -r user password && printf '%s\\n' \"$password\" > {}", at("password")));
        let sshd = Command::new("/usr/sbin/sshd")
            .args(["-D", "-E", &at("log"), "-f", &at("ssh/sshd_config")])
            .env("LD_PRELOAD", at("preload.so"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap().trim().to_string();
        let target = Target { host: "127.0.0.1".to_string(), port, user, key_path: PathBuf::new(), known_hosts: dir.path().join("known_hosts") };
        let bed = Bed { dir, sshd, target, key: generate("bed").unwrap(), store: MemoryKeyStore::new() };
        pin(&bed.target.known_hosts, &bed.key_way().scan_host_key("127.0.0.1", port).unwrap()).unwrap();
        bed
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap_or_default().trim().to_string()
    }

    fn way(&self, ssh: RusshSsh) -> Way {
        let here = |name: &str| self.at(name).display().to_string();
        let swaps = [
            ("$HOME/.ssh".to_string(), here("home/.ssh")),
            ("SUDO='sudo -n'".to_string(), "SUDO=env".to_string()),
            ("SSHD=$(command -v sshd || echo /usr/sbin/sshd)".to_string(), format!("SSHD={}", here("sshd"))),
            ("CHPASSWD=$(command -v chpasswd || echo /usr/sbin/chpasswd)".to_string(), format!("CHPASSWD={}", here("chpasswd"))),
            ("systemctl reload ssh ".to_string(), format!("kill -HUP {} ", self.sshd.id())),
            ("/etc/ssh/".to_string(), format!("{}/", here("ssh"))),
        ];
        Way { ssh: std::sync::Arc::new(ssh), swaps: swaps.to_vec() }
    }

    fn key_way(&self) -> Way {
        self.way(RusshSsh::new(&Secret::new(&self.key.private_pem), None, 0).unwrap())
    }

    fn password_way(&self, password: &str) -> Way {
        self.way(RusshSsh::new(&Secret::new(&self.key.private_pem), None, 0).unwrap().with_password(Secret::new(password)))
    }

    fn log_in(&self, password: &str) -> Outcome<FirstIn> {
        first_login(&self.password_way(password), &self.key_way(), &self.store, &self.target, &self.key.public_line, &Limits::default())
    }

    fn takes(&self, password: &str) -> bool {
        self.password_way(password).run(&self.target, "exit 0\n", Duration::from_secs(20)).is_ok_and(|out| out.code == 0)
    }

    fn ways(&self) -> Vec<SignInWay> {
        match self.key_way().offers(&self.target).unwrap() {
            Offers::Ways(ways) => ways,
            Offers::NotSaid => panic!("this transport can tell"),
        }
    }

    fn turn_off(&self) -> Outcome<()> {
        turn_off_password(&self.key_way(), &self.target, &Limits::default())
    }

    /// The server takes the new password, it is in the key store, and the log of the bed is free of it.
    fn was_renewed(&self) {
        let kept = kept_password(&self.store, &self.target).unwrap();
        assert_eq!(self.read("password"), kept.expose(), "the server and the key store have the same one");
        assert!(!self.at("expired").exists() && !self.takes(FIRST) && self.takes(kept.expose()));
        assert!(!self.read("log").contains(kept.expose()) && !self.read("log").contains(FIRST));
        assert!(self.store.get(&format!("{}-next", password_name(&self.target))).unwrap().is_none());
    }
}

fn script(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn the_password_puts_the_key_there_and_then_passwords_go_off() {
    let bed = Bed::new("", PASSWORD_ONLY);
    assert_eq!(bed.log_in(FIRST).unwrap(), FirstIn::KeyAdded);
    assert_eq!(bed.ways(), [SignInWay::Key, SignInWay::Password]);
    bed.turn_off().unwrap();
    assert_eq!(bed.ways(), [SignInWay::Key]);
    assert!(!bed.takes(FIRST));
    turn_on_password(&bed.key_way(), &bed.target, &Limits::default()).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(bed.takes(FIRST), "the undo");
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn a_wrong_password_changes_nothing_and_a_server_without_passwords_says_so() {
    let bed = Bed::new("", PASSWORD_ONLY);
    assert_eq!(bed.log_in("wrong").unwrap_err().key, "azworkspace-ssh-password-refused");
    assert!(bed.read("home/.ssh/authorized_keys").is_empty());
    let bed = Bed::new("", "PasswordAuthentication no\nKbdInteractiveAuthentication no\n");
    assert_eq!(bed.log_in(FIRST).unwrap_err().key, "azworkspace-ssh-keys-only");
    // the person has put the key there: the password is not needed
    fs::write(bed.at("home/.ssh/authorized_keys"), format!("{}\n", bed.key.public_line)).unwrap();
    assert_eq!(bed.log_in(FIRST).unwrap(), FirstIn::KeyWasThere);
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn an_expired_password_gets_a_new_one_on_a_terminal_and_as_a_question() {
    for (last, language) in [(PASSWORD_ONLY, "en"), (PASSWORD_ONLY, "de"), (QUESTIONS_ONLY, "en")] {
        let bed = Bed::new("", last);
        fs::write(bed.at("expired"), "").unwrap();
        fs::write(bed.at("language"), language).unwrap();
        assert_eq!(bed.log_in(FIRST).unwrap(), FirstIn::Renewed, "{last} {language}: {}", bed.read("log"));
        bed.was_renewed();
        // the person types the one of the e-mail once more: the one in the key store opens the server
        fs::write(bed.at("home/.ssh/authorized_keys"), "").unwrap();
        assert_eq!(bed.log_in(FIRST).unwrap(), FirstIn::Renewed);
    }
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn a_new_password_that_the_server_refuses_is_not_kept() {
    let bed = Bed::new("", PASSWORD_ONLY);
    fs::write(bed.at("expired"), "").unwrap();
    fs::write(bed.at("refuses"), "").unwrap();
    assert_eq!(bed.log_in(FIRST).unwrap_err().key, "azworkspace-ssh-password-expired");
    assert_eq!(bed.read("password"), FIRST);
    assert!(kept_password(&bed.store, &bed.target).is_err());
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn a_server_that_asks_for_the_password_as_a_question_is_closed_too() {
    let bed = Bed::new("", QUESTIONS_ONLY);
    assert_eq!(bed.ways(), [SignInWay::Key, SignInWay::Questions]);
    assert_eq!(bed.log_in(FIRST).unwrap(), FirstIn::KeyAdded);
    bed.turn_off().unwrap();
    assert_eq!(bed.ways(), [SignInWay::Key]);
    // an earlier line of sshd_config keeps password questions on: the app reports that they are still on and removes its own file again
    let bed = Bed::new("KbdInteractiveAuthentication yes\n", PASSWORD_ONLY);
    assert_eq!(bed.log_in(FIRST).unwrap(), FirstIn::KeyAdded);
    assert_eq!(bed.turn_off().unwrap_err().key, "azworkspace-password-off-still-on");
    assert_eq!(fs::read_dir(bed.at("ssh/sshd_config.d")).unwrap().count(), 0);
    assert!(bed.takes(FIRST));
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn passwords_stay_on_while_the_key_does_not_work() {
    let bed = Bed::new("PubkeyAuthentication no\n", PASSWORD_ONLY);
    assert_eq!(bed.log_in(FIRST).unwrap_err().key, "azworkspace-ssh-auth-failed");
    assert!(bed.turn_off().is_err());
    assert_eq!(fs::read_dir(bed.at("ssh/sshd_config.d")).unwrap().count(), 0);
    assert!(bed.takes(FIRST));
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn no_password_goes_to_a_server_with_another_host_key() {
    let bed = Bed::new("", PASSWORD_ONLY);
    let other = generate("other").unwrap();
    fs::write(&bed.target.known_hosts, format!("[127.0.0.1]:{} {}\n", bed.target.port, bare(&other.public_line))).unwrap();
    assert_eq!(bed.log_in(FIRST).unwrap_err().key, "azworkspace-ssh-host-key-changed");
    // drop: whatever the ways are, the server is another one
    assert!(bed.key_way().offers(&bed.target).is_err());
    assert!(!bed.read("log").contains("userauth-request"), "nobody tried to sign in: {}", bed.read("log"));
}

/// A public line without its comment.
fn bare(line: &str) -> String {
    line.split_whitespace().take(2).collect::<Vec<&str>>().join(" ")
}

#[test]
#[ignore = "needs sshd, cc and libpam"]
fn the_mailed_password_is_replaced_over_the_key() {
    let bed = Bed::new("", PASSWORD_ONLY);
    assert_eq!(bed.log_in(FIRST).unwrap(), FirstIn::KeyAdded);
    new_password(&bed.key_way(), &bed.store, &bed.target, &Limits::default()).unwrap();
    bed.was_renewed();
}
