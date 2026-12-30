//! Somebody who ran a server with others is removed, against a real server: its own sshd and journal, and `azlin-root` as root. Ignored: a person names a
//! computer that is meant for it.
//!
//! ```text
//! AZ_ACCESS_SERVER=root@HOST:22 AZ_ACCESS_KEY=FILE AZ_ACCESS_WORK=DIR AZ_ACCESS_PROGRAM=AZLIN-ROOT \
//!     cargo test -p azlin-workspace-testbeds --features real-sshd-tests --lib removed_person_test -- --test-threads 1
//! ```
//!
//! FILE is the private key of root there, with FILE.pub beside it, and it opens a shell. DIR has the owner of the trial and what it remembers of the
//! server, as for `azworkspace-vmorders`: a new folder on a new server, the same folder on a server that has an owner already. AZLIN-ROOT is the program
//! for the processor of the server.
//!
//! The person who goes has everything that an admin of a server has: a key of SSH, a signing key in the list of the server, and connections that are open
//! while they are removed. The mail server has a test of its own in `libs/root-program/src/server/mail/live_test.rs`.

use std::{
    fs,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    time::Duration,
};

use azlin_orders::{
    frame::{self, Looked},
    prove, read_answer, seal,
    send::{Account, Command, Known, Login, Sender, Sent},
    Act, Ended, Entry, Keys, Line, NoAnswer, Number, OsRng, Proof, PublicKey, Refusal, Role, Zeroizing,
};
use azlin_root::{Done, No, Order};
use azul_crypto::sig::SigningKeys;
use azul_storage::testing::TempDir;
use azworkspace_core::{
    access::model::{Ref, RefKind},
    orders::ToServer,
    server_orders::{signers::Signers, OwnedServer},
    ssh::{check_host_key, pin, HostTrust, OpenSsh, Reached, SshTransport as _, Target},
    ssh_keys::generate,
    words::Words,
};

use crate::owner::{new_keys, Owner, LIMIT};

static SIGNS_IN: Command = Command::fixed("echo signed in");

/// What the server does with a sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Door {
    Open,
    Shut,
}

/// The server, and the computer that stays.
struct Server {
    owner: Owner,
    ssh: OpenSsh,
    target: Target,
    /// The public line of the SSH key that stays.
    own: String,
}

/// What Clara has on her laptop.
struct Clara {
    _folder: TempDir,
    target: Target,
    /// The public line of her SSH key.
    line: String,
    keys: SigningKeys,
}

/// A connection of the program `ssh` that stays open.
struct Open {
    ssh: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn new() -> Server {
        let word = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let place = word("AZ_ACCESS_SERVER");
        let (user, rest) = place.split_once('@').expect("AZ_ACCESS_SERVER is USER@HOST:PORT");
        let (host, port) = rest.rsplit_once(':').expect("AZ_ACCESS_SERVER is USER@HOST:PORT");
        let (key_path, work) = (PathBuf::from(word("AZ_ACCESS_KEY")), PathBuf::from(word("AZ_ACCESS_WORK")));
        let mut public = key_path.clone().into_os_string();
        public.push(".pub");
        let own = fs::read_to_string(public).unwrap();
        let owner = Owner::of(&work, Path::new(&word("AZ_ACCESS_PROGRAM"))).unwrap();
        let target = Target { host: host.to_string(), port: port.parse().unwrap(), user: user.to_string(), key_path, known_hosts: work.join("known_hosts") };
        let ssh = OpenSsh::default();
        match check_host_key(&ssh, &target.known_hosts, &target.host, target.port).unwrap() {
            HostTrust::Pinned { .. } => {}
            HostTrust::New(key) => pin(&target.known_hosts, &key).unwrap(),
            HostTrust::Changed { .. } => panic!("the host key is another one than before"),
        }
        Server { owner, ssh, target, own }
    }

    fn order<T>(&self, orders: impl FnOnce(&OwnedServer<'_>, &mut Known) -> Result<T, Words>) -> T {
        self.owner.order(&self.ssh, &self.target, orders).unwrap_or_else(|words| panic!("{words}"))
    }

    /// Gives one order over the connection of `target`, signed with `keys`.
    fn give<T>(&self, target: &Target, keys: &SigningKeys, order: impl FnOnce(&Sender<'_, ToServer<'_>>) -> T) -> T {
        let way = ToServer { ssh: &self.ssh, target, limit: LIMIT };
        order(&Sender { way: &way, login: Login::of(&target.user), keys, name: "Clara, laptop" })
    }

    fn door(&self, target: &Target) -> Door {
        match self.ssh.start(target, SIGNS_IN, Zeroizing::new(Vec::new()), LIMIT) {
            Reached::Ran { code: 0, printed } if String::from_utf8_lossy(&printed).trim() == "signed in" => Door::Open,
            Reached::NotStarted(_) => Door::Shut,
            other => panic!("neither open nor shut: {other:?}"),
        }
    }

    /// The list of the computers that may give orders.
    fn listed(&self, known: &mut Known) -> Keys {
        match self.give(&self.target, self.owner.keys(), |sender| sender.frame::<Order>(known, frame::Order::Look, &[], &mut OsRng)) {
            Sent::Ended(Ended::Done(frame::Done::Looked(Looked { keys, .. }))) => keys,
            other => panic!("{other:?}"),
        }
    }

    /// Lets Clara in with both of her keys, as an admin.
    fn let_in(&self, clara: &Clara) {
        self.order(|server, known| {
            server.let_key_in(known, &clara.line, &self.own, &mut OsRng)?;
            let was = self.listed(known);
            let mut lines: Vec<Line> = was.entries().iter().cloned().map(|entry| Line { entry, proof: Proof::WasThere }).collect();
            lines.push(clara.proven(known));
            let set = self.give(&self.target, self.owner.keys(), |sender| sender.set_keys::<Order>(known, &was, lines, &mut OsRng));
            assert_eq!(set, Sent::Ended(Ended::Done(frame::Done::KeysSet)));
            Ok(())
        });
    }
}

impl Clara {
    fn new(server: &Server) -> Clara {
        let folder = TempDir::new("removed-person");
        let pair = generate("clara@laptop").unwrap();
        let key_path = folder.path().join("clara");
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&key_path).unwrap();
        file.write_all(pair.private_pem.as_bytes()).unwrap();
        let target = Target { key_path, ..server.target.clone() };
        Clara { _folder: folder, target, line: pair.public_line, keys: new_keys(&mut OsRng).unwrap() }
    }

    fn key(&self) -> PublicKey {
        PublicKey::of(&self.keys.verify_keys())
    }

    /// Her line for the list of the server, with the proof that she has the private key.
    fn proven(&self, known: &Known) -> Line {
        let proof = Proof::Signed(prove(known.server, Role::Admin, &self.keys, &mut OsRng).unwrap());
        Line { entry: Entry { name: "Clara, laptop".into(), role: Role::Admin, key: self.key() }, proof }
    }

    /// An order that she signs now, with a number that is still good when all others of this test are carried out.
    fn signs(&self, known: &Known, ahead: u64) -> Zeroizing<Vec<u8>> {
        seal(&self.keys, known.server, Number::new(known.last.get() + ahead), &Act::Own(Order::LookAround), &mut OsRng).unwrap()
    }
}

impl Open {
    fn new(target: &Target, command: &str) -> Open {
        let mut ssh = std::process::Command::new("ssh")
            .args(["-F", "none", "-T", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none", "-o", "BatchMode=yes", "-o", "LogLevel=ERROR", "-o", "StrictHostKeyChecking=yes"])
            .args(["-o", &format!("UserKnownHostsFile={}", target.known_hosts.display()), "-i", &target.key_path.display().to_string()])
            .args(["-p", &target.port.to_string(), &format!("{}@{}", target.user, target.host), command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (input, output) = (ssh.stdin.take(), BufReader::new(ssh.stdout.take().unwrap()));
        Open { ssh, input, output }
    }

    /// A connection over which half of this order has come.
    fn half(target: &Target, order: &[u8]) -> Open {
        let mut open = Open::new(target, &Command::order::<Order>(Login::of(&target.user)).text());
        let input = open.input.as_mut().unwrap();
        input.write_all(&order[..order.len() / 2]).unwrap();
        input.flush().unwrap();
        open
    }

    /// Sends the other half and reads the answer. `None`: the server closed the connection, and nobody answers.
    fn rest(mut self, order: &[u8]) -> Option<Ended<Done, No>> {
        let mut input = self.input.take().unwrap();
        // drop: a connection that is closed takes nothing, and then no answer comes either
        let _ = input.write_all(&order[order.len() / 2..]);
        drop(input);
        let mut printed = Vec::new();
        self.output.read_to_end(&mut printed).unwrap();
        match read_answer(&printed) {
            Ok(answer) => Some(answer),
            Err(NoAnswer::None) => None,
            Err(NoAnswer::Unreadable) => panic!("{}", String::from_utf8_lossy(&printed)),
        }
    }

    fn ends_soon(&mut self) -> bool {
        (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            self.ssh.try_wait().unwrap().is_some()
        })
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // drop: it ends with the test, and it may have ended already
        let _ = self.ssh.kill();
        let _ = self.ssh.wait();
    }
}

#[test]
#[cfg_attr(not(feature = "real-sshd-tests"), ignore = "needs a real server: AZ_ACCESS_SERVER")]
fn a_removed_person_has_no_ssh_and_gives_no_order() {
    let server = Server::new();
    let clara = Clara::new(&server);
    server.let_in(&clara);

    // Clara works: she signs in, she stays connected, and the server takes her orders
    assert_eq!((server.door(&server.target), server.door(&clara.target)), (Door::Open, Door::Open));
    let mut session = Open::new(&clara.target, "echo open; sleep 600");
    let mut first = String::new();
    session.output.read_line(&mut first).unwrap();
    assert_eq!(first, "open\n");
    let looks = |known: &mut Known, target: &Target| server.give(target, &clara.keys, |sender| sender.own(known, Order::LookAround, &[], &mut OsRng));
    let mut hers = server.order(|_, known| Ok(*known));
    assert!(matches!(looks(&mut hers, &clara.target), Sent::Ended(Ended::Done(Done::Around(_)))), "her order is carried out");

    // An order that she keeps for later, and two that are on their way while she is removed: one over her own connection, one over the connection of a
    // computer that stays.
    let known = server.order(|_, known| Ok(*known));
    let (kept, over_hers, over_ours) = (clara.signs(&known, 1000), clara.signs(&known, 1001), clara.signs(&known, 1002));
    let (on_hers, on_ours) = (Open::half(&clara.target, &over_hers), Open::half(&server.target, &over_ours));
    // the server has begun to read both, with the list in which she still is
    std::thread::sleep(Duration::from_secs(3));

    let key = |seen: &azworkspace_core::access::Seen| -> Ref {
        let print = azworkspace_core::ssh_keys::fingerprint_of_line(&clara.line).unwrap();
        seen.entries.iter().find(|entry| entry.item.kind == RefKind::SshKey && entry.item.id == print).expect("a look lists her key").item.clone()
    };
    let remove = || {
        server.order(|owned, known| {
            let (all, last) = (server.listed(known), frame::LastOrder::None);
            if all.entries().iter().any(|entry| entry.key == clara.key()) {
                let own = PublicKey::of(&server.owner.keys().verify_keys()).print();
                owned.take_out(known, &Signers::new(all, own, last), clara.key().print(), &mut OsRng)?;
            }
            let seen = owned.look_at_accounts(known, &server.own, &mut OsRng).map_err(|off| off.why)?;
            let taken = owned.take_from_accounts(known, &server.own, &[key(&seen)], &mut OsRng).map_err(|off| off.why)?;
            assert!(taken.gone.len() == 1 && taken.left.is_empty() && taken.open.is_none(), "{taken:?}");
            Ok(())
        });
    };
    remove();

    // no sign-in with the old key, and what was open is closed
    assert_eq!((server.door(&clara.target), server.door(&server.target)), (Door::Shut, Door::Open));
    assert!(session.ends_soon(), "her open session is ended");

    // no order: not with a new number, not the ones from before, and not over a connection that was open all the time
    let refused = || Some(Ended::Refused(Refusal::NotSigned));
    assert_eq!(on_hers.rest(&over_hers), None);
    assert_eq!(on_ours.rest(&over_ours), refused());
    assert_eq!(Open::half(&server.target, &kept).rest(&kept), refused());
    let mut theirs = known;
    assert_eq!(looks(&mut theirs, &server.target), Sent::Ended(Ended::Refused(Refusal::NotSigned)));
    // she cannot put herself back into the list
    let all = server.order(|_, known| Ok(server.listed(known)));
    let again: Vec<Line> = all.entries().iter().cloned().map(|entry| Line { entry, proof: Proof::WasThere }).chain([clara.proven(&known)]).collect();
    let set = server.give(&server.target, &clara.keys, |sender| sender.set_keys::<Order>(&mut theirs, &all, again, &mut OsRng));
    assert_eq!(set, Sent::Ended(Ended::Refused(Refusal::NotSigned)));

    // the key file comes back from a backup: a look finds the key, and it goes again
    let (kind, public) = clara.line.split_once(' ').map(|(kind, rest)| (kind, rest.split(' ').next().unwrap())).unwrap();
    let restored = server.ssh.start(&server.target, Command::let_key_in(Account::Own), Zeroizing::new(format!("{kind} {public}\n{public}\n\n").into_bytes()), LIMIT);
    assert!(matches!(&restored, Reached::Ran { code: 0, .. }), "{restored:?}");
    assert_eq!(server.door(&clara.target), Door::Open);
    remove();
    assert_eq!((server.door(&clara.target), server.door(&server.target)), (Door::Shut, Door::Open));
}
