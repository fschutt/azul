//! The connection for orders, with a program in the place of `ssh` that writes down what it got and ends as the test says.

use std::{fs, os::unix::fs::PermissionsExt as _};

use azlin_orders::{answer_line, Act, Does, Ended, Number, OrderSet, Release, Role, Sealed, ServerId, Unsure, Zeroizing};
use azul_crypto::{
    rng::OsRng,
    sig::{default_suite, sig_keygen, SigningKeys},
};
use azul_storage::testing::TempDir;
use serde::{Deserialize, Serialize};

use super::*;
use crate::ssh::OpenSsh;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Orders {
    Name(String),
}

impl OrderSet for Orders {
    const NAME: &'static str = "toy";
    const VERSION: u32 = 1;
    const RELEASE: Release = Release::read("1.0.0").unwrap();
    type Done = ();
    type No = ();

    fn word(&self) -> &'static str {
        "name"
    }

    fn least(&self) -> Role {
        Role::Admin
    }

    fn does(&self) -> Does {
        Does::Changes
    }
}

struct Bed {
    dir: TempDir,
    ssh: OpenSsh,
    target: Target,
    keys: SigningKeys,
}

/// What ssh's own log says before the connection ends.
static LET_IN: &str = "debug1: Connecting to mail.example.org\nAuthenticated to mail.example.org ([203.0.113.7]:22) using \"publickey\".\n";
static SHUT_OUT: &str = "debug1: Connecting to mail.example.org\nroot@mail.example.org: Permission denied (publickey).\n";

impl Bed {
    fn new(name: &str, log: &str, printed: &str, code: i32) -> Bed {
        let dir = TempDir::new(name);
        let at = |file: &str| dir.path().join(file).display().to_string();
        fs::write(at("says"), log).unwrap();
        fs::write(at("prints"), printed).unwrap();
        let text = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nwhile [ $# -gt 1 ]; do if [ \"$1\" = -E ]; then cat '{}' > \"$2\"; fi; shift; done\necho \"$1\" > '{}'\ncat > '{}'\ncat '{}'\nexit {code}\n",
            at("args"),
            at("says"),
            at("command"),
            at("input"),
            at("prints"),
        );
        fs::write(at("ssh"), text).unwrap();
        fs::set_permissions(at("ssh"), fs::Permissions::from_mode(0o755)).unwrap();
        let target = Target { host: "mail.example.org".into(), port: 22, user: "root".into(), key_path: dir.path().join("id"), known_hosts: dir.path().join("known_hosts") };
        let ssh = OpenSsh { ssh: at("ssh"), ..OpenSsh::default() };
        Bed { dir, ssh, target, keys: sig_keygen(default_suite(false), &mut OsRng).unwrap().1 }
    }

    fn send(&self, order: Orders) -> (Sent<(), (), String>, Known) {
        let mut known = Known { server: ServerId([5; 32]), last: Number::new(41), changed: Number::NONE };
        let way = ToServer { ssh: &self.ssh, target: &self.target, limit: Duration::from_secs(20) };
        let sent = Sender { way: &way, login: Login::of(&self.target.user), keys: &self.keys, name: "Anna" }.own(&mut known, order, &[], &mut OsRng);
        let sent = match sent {
            Sent::Ended(ended) => Sent::Ended(ended),
            Sent::NotStarted(words) => Sent::NotStarted(words.key),
            Sent::NotSealed(why) => Sent::NotSealed(why),
            Sent::NoProgram => Sent::NoProgram,
            Sent::NoNumber => Sent::NoNumber,
        };
        (sent, known)
    }

    fn noted(&self, file: &str) -> Vec<u8> {
        fs::read(self.dir.path().join(file)).unwrap()
    }
}

#[test]
fn a_name_that_is_a_command_reaches_the_program_as_a_name() {
    let evil = "$(touch /tmp/x)'\"\n-rf";
    let done = answer_line(&Ended::<(), ()>::Done(())).unwrap();
    let bed = Bed::new("orders-name", LET_IN, &format!("Welcome!\n{done}"), 0);
    let (sent, known) = bed.send(Orders::Name(evil.to_string()));
    assert_eq!((sent, known.last), (Sent::Ended(Ended::Done(())), Number::new(42)));
    assert_eq!(bed.noted("command"), b"/usr/local/bin/toy order\n");
    assert!(!String::from_utf8(bed.noted("args")).unwrap().contains("touch"));

    let input = bed.noted("input");
    let checked = Sealed::read(&mut &input[..]).unwrap().check(&bed.keys.verify_keys()).unwrap();
    let head = checked.head().unwrap();
    assert_eq!((head.server, head.number), (known.server, known.last));
    let Act::Own(order) = checked.act::<Orders>(&head).unwrap() else { panic!("an order of the frame") };
    assert_eq!(order, Orders::Name(evil.to_string()));
}

#[test]
fn a_connection_that_broke_is_not_known_and_one_that_never_was_is_not_started() {
    let name = || Orders::Name("clara".to_string());
    let broke = Bed::new("orders-broke", LET_IN, "", 255);
    assert_eq!(broke.send(name()).0, Sent::Ended(Ended::NotKnown(Unsure::NoAnswer)));
    let shut_out = Bed::new("orders-shut-out", SHUT_OUT, "", 255);
    assert_eq!(shut_out.send(name()).0, Sent::NotStarted("azworkspace-ssh-auth-failed".to_string()));
    // without a log nobody can say that nothing was started
    let no_log = Bed::new("orders-no-log", "", "", 255);
    assert_eq!(no_log.send(name()).0, Sent::Ended(Ended::NotKnown(Unsure::NoAnswer)));
    // the program is not on the server
    let missing = Bed::new("orders-missing", LET_IN, "sh: toy: not found\n", 127);
    assert_eq!(missing.send(name()).0, Sent::NoProgram);
    let left = fs::read_dir(broke.dir.path()).unwrap().filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().ends_with(".log")).count();
    assert_eq!(left, 0, "the log of ssh is not kept");
}

#[test]
fn a_transport_without_orders_says_so() {
    struct Old;
    impl SshTransport for Old {
        fn scan_host_key(&self, _host: &str, _port: u16) -> crate::words::Outcome<crate::ssh::HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }
        fn run(&self, _target: &Target, _script: &str, _timeout: Duration) -> crate::words::Outcome<crate::ssh::Output> {
            panic!("an order went as a script")
        }
    }
    let bed = Bed::new("orders-old", "", "", 0);
    let way = ToServer { ssh: &Old, target: &bed.target, limit: Duration::from_secs(1) };
    let Reached::NotStarted(words) = way.start(Command::order::<Orders>(Login::Root), Input::of(Zeroizing::new(Vec::new()))) else { panic!("it was started") };
    assert_eq!(words.key, "azworkspace-ssh-orders-unsupported");
}
