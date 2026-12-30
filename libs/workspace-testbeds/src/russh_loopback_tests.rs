//! The SSH client of the phones against a real SSH server on the loopback: a `russh` server in a
//! thread of the test, with its own host key and a list of keys it lets in. Every call of the client
//! is a real connection with a real key exchange, so what the tests see is what a phone sees: the
//! host key it reads and pins, the post-quantum exchange it offers first, the sign-in with a key that
//! is only in memory, a script on the standard input of `sh -s`, a copied file, and the refusals.
//!
//! The server only plays the part of a shell: it does not run anything. It writes down what it was
//! sent, and answers with a fixed text and the exit code the test asked for. (A real OpenSSH server
//! answering this client is the run `azworkspace-vmtest --russh` of the CI job.)

use std::{
    borrow::Cow,
    collections::HashMap,
    fs,
    net::SocketAddr,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use azul_storage::testing::TempDir;
use azworkspace_core::{
    limits::Limits,
    policy::peer_rule,
    ssh::{check_host_key, pin, HostKeyRecord, HostTrust, SshTransport, Target},
    ssh_keys::{blob_of_line, generate},
    ssh_russh::RusshSsh,
    stalwart_plan::Secret,
};
use russh::{
    keys::ssh_key::{private::Ed25519Keypair, HashAlg, PrivateKey},
    kex,
    server::{self, Auth, ChannelOpenHandle, Msg, Server, Session, VerifiedPublicKey},
    Channel, ChannelId, Preferred,
};

const NOW: u64 = 1_800_000_000;

/// What the server was sent.
#[derive(Default)]
struct Log {
    /// The signatures it verified (a sign-in that got as far as the key).
    sign_ins: usize,
    /// The text of every `sh -s` it was given on the standard input.
    scripts: Vec<String>,
    /// Every file it was given: the path and the bytes.
    uploads: Vec<(String, Vec<u8>)>,
}

/// What the fake shell answers to `sh -s`.
#[derive(Clone)]
enum Reply {
    /// A line on the standard output, a line on the standard error and the exit code.
    Echo { code: u32 },
    /// Nothing, ever.
    Silent,
    /// This many bytes on the standard output.
    Flood(usize),
    /// The key opens only the program for orders, and that is what answers.
    OnlyOrders,
}

#[derive(Clone)]
struct Behaviour {
    user: String,
    /// The public key blobs it lets in.
    authorized: Vec<Vec<u8>>,
    reply: Reply,
    log: Arc<Mutex<Log>>,
}

struct Serve(Behaviour);

impl Server for Serve {
    type Handler = Conn;

    fn new_client(&mut self, _peer: Option<SocketAddr>) -> Conn {
        Conn { behaviour: self.0.clone(), channels: HashMap::new(), commands: HashMap::new(), input: HashMap::new() }
    }
}

struct Conn {
    behaviour: Behaviour,
    channels: HashMap<ChannelId, Channel<Msg>>,
    commands: HashMap<ChannelId, String>,
    input: HashMap<ChannelId, Vec<u8>>,
}

fn finish(session: &mut Session, channel: ChannelId, code: u32) -> Result<(), russh::Error> {
    session.exit_status_request(channel, code)?;
    session.eof(channel)?;
    session.close(channel)
}

impl server::Handler for Conn {
    type Error = russh::Error;

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        self.behaviour.log.lock().unwrap_or_else(PoisonError::into_inner).sign_ins += 1;
        let blob = key.public_key.to_bytes().unwrap_or_default();
        Ok(if user == self.behaviour.user && self.behaviour.authorized.contains(&blob) { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_session(&mut self, channel: Channel<Msg>, reply: ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(&mut self, channel: ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        self.commands.insert(channel, String::from_utf8_lossy(data).into_owned());
        session.channel_success(channel)?;
        Ok(())
    }

    async fn data(&mut self, channel: ChannelId, data: &[u8], _session: &mut Session) -> Result<(), Self::Error> {
        self.input.entry(channel).or_default().extend_from_slice(data);
        Ok(())
    }

    async fn channel_eof(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        let command = self.commands.remove(&channel).unwrap_or_default();
        let input = self.input.remove(&channel).unwrap_or_default();
        let mut log = self.behaviour.log.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(path) = command.strip_prefix("umask 077 && cat > ") {
            log.uploads.push((path.to_string(), input));
            return finish(session, channel, 0);
        }
        if command == "sh -s" {
            log.scripts.push(String::from_utf8_lossy(&input).into_owned());
            match &self.behaviour.reply {
                Reply::Echo { code } => {
                    session.data(channel, format!("script of {} bytes\n", input.len()).into_bytes())?;
                    session.extended_data(channel, 1, b"a warning\n".to_vec())?;
                    return finish(session, channel, *code);
                }
                Reply::Flood(count) => {
                    session.data(channel, vec![b'x'; *count])?;
                    return finish(session, channel, 0);
                }
                Reply::OnlyOrders => {
                    session.data(channel, b"AZANSWER1 {\"refused\":{\"unreadable\":\"envelope\"}}\n".to_vec())?;
                    return finish(session, channel, 0);
                }
                Reply::Silent => {}
            }
        }
        Ok(())
    }
}

/// A server on the loopback with a host key of its own.
struct TestServer {
    addr: SocketAddr,
    host_key: PrivateKey,
    log: Arc<Mutex<Log>>,
    stop: Option<server::RunningServerHandle>,
}

impl TestServer {
    /// `seed` makes the host key (two servers with two seeds show two keys). `kex_only`: the exchanges
    /// the server offers (`None`: everything this build has).
    fn start(seed: u8, authorized: &[String], reply: Reply, kex_only: Option<Vec<kex::Name>>) -> TestServer {
        TestServer::start_with_keys(vec![PrivateKey::from(Ed25519Keypair::from_seed(&[seed; 32]))], authorized, reply, kex_only)
    }

    /// A server with these host keys; the first one is the key [`TestServer::fingerprint`] names.
    fn start_with_keys(keys: Vec<PrivateKey>, authorized: &[String], reply: Reply, kex_only: Option<Vec<kex::Name>>) -> TestServer {
        let host_key = keys[0].clone();
        let log = Arc::new(Mutex::new(Log::default()));
        let behaviour = Behaviour {
            user: "deploy".to_string(),
            authorized: authorized.iter().map(|line| blob_of_line(line).unwrap()).collect(),
            reply,
            log: log.clone(),
        };
        let defaults = server::Config::default();
        let preferred = match kex_only {
            Some(names) => Preferred { kex: Cow::Owned(names), ..Preferred::default() },
            None => Preferred::default(),
        };
        let config = server::Config {
            keys,
            auth_rejection_time: Duration::from_millis(1),
            auth_rejection_time_initial: Some(Duration::from_millis(1)),
            preferred,
            ..defaults
        };
        let (told, hear) = mpsc::channel();
        thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let mut serve = Serve(behaviour);
                let running = serve.run_on_socket(Arc::new(config), &listener);
                told.send((addr, running.handle())).unwrap();
                let _ = running.await;
            });
        });
        let (addr, stop) = hear.recv_timeout(Duration::from_secs(10)).expect("the server did not start");
        TestServer { addr, host_key, log, stop: Some(stop) }
    }

    fn port(&self) -> u16 {
        self.addr.port()
    }

    /// `SHA256:...`, as `ssh-keygen -l` shows it.
    fn fingerprint(&self) -> String {
        self.host_key.public_key().fingerprint(HashAlg::Sha256).to_string()
    }

    /// The line `known_hosts` holds for this server.
    fn known_hosts_line(&self) -> String {
        format!("[127.0.0.1]:{} {}\n", self.port(), self.host_key.public_key().to_openssh().unwrap())
    }

    fn sign_ins(&self) -> usize {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).sign_ins
    }

    fn scripts(&self) -> Vec<String> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).scripts.clone()
    }

    fn uploads(&self) -> Vec<(String, Vec<u8>)> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner).uploads.clone()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.shutdown("the test is over".to_string());
        }
    }
}

/// A server, a client that holds a made key in memory, and a folder for the client's `known_hosts`.
struct Fixture {
    dir: TempDir,
    server: TestServer,
    key: Secret,
    public_line: String,
    ssh: RusshSsh,
    target: Target,
}

fn fixture(reply: Reply, kex_only: Option<Vec<kex::Name>>) -> Fixture {
    let pair = generate("loopback").unwrap();
    let key = Secret::new(&pair.private_pem);
    let server = TestServer::start(7, std::slice::from_ref(&pair.public_line), reply, kex_only);
    let dir = TempDir::new("russh-loopback");
    let ssh = RusshSsh::new(&key, None, NOW).unwrap();
    let target = Target {
        host: "127.0.0.1".to_string(),
        port: server.port(),
        user: "deploy".to_string(),
        key_path: PathBuf::new(),
        known_hosts: dir.path().join("known_hosts"),
    };
    Fixture { dir, server, key, public_line: pair.public_line, ssh, target }
}

impl Fixture {
    /// The server's key is pinned, as the user's confirmation does.
    fn pinned(self) -> Fixture {
        fs::write(&self.target.known_hosts, self.server.known_hosts_line()).unwrap();
        self
    }
}

const SCRIPT: &str = "set -eu\necho hello from the phone\nexit 7\n";

#[test]
fn the_host_key_the_server_shows_is_read_and_the_connection_ends_there() {
    let f = fixture(Reply::Echo { code: 0 }, None);
    let key = f.ssh.scan_host_key("127.0.0.1", f.server.port()).unwrap();
    assert_eq!(key.algorithm, "ssh-ed25519");
    assert_eq!(key.fingerprint, f.server.fingerprint());
    assert!(key.line.starts_with(&format!("[127.0.0.1]:{} ssh-ed25519 ", f.server.port())), "{}", key.line);
    assert!(HostKeyRecord::from_host_key(&key).unwrap().matches(&key));
    assert_eq!(f.server.sign_ins(), 0, "nothing was signed in: the client ended the connection at the key");
}

#[test]
fn a_new_server_is_new_until_the_user_confirms_and_then_it_is_pinned() {
    let f = fixture(Reply::Echo { code: 0 }, None);
    let port = f.server.port();
    let HostTrust::New(seen) = check_host_key(&f.ssh, &f.target.known_hosts, "127.0.0.1", port).unwrap() else { panic!("a new server was not new") };
    pin(&f.target.known_hosts, &seen).unwrap();
    match check_host_key(&f.ssh, &f.target.known_hosts, "127.0.0.1", port).unwrap() {
        HostTrust::Pinned { fingerprint } => assert_eq!(fingerprint, f.server.fingerprint()),
        other => panic!("{other:?}"),
    }
    // and the pinned key lets the sign-in through
    let output = f.ssh.run(&f.target, "echo ok\n", Duration::from_secs(20)).unwrap();
    assert_eq!(output.code, 0);
}

#[test]
fn a_script_goes_to_the_standard_input_the_exit_code_and_both_texts_come_back_and_the_exchange_is_post_quantum() {
    let f = fixture(Reply::Echo { code: 7 }, None).pinned();
    let output = f.ssh.run(&f.target, SCRIPT, Duration::from_secs(20)).unwrap();
    assert_eq!(output.code, 7);
    assert_eq!(output.stdout, format!("script of {} bytes\n", SCRIPT.len()));
    assert_eq!(output.stderr, "a warning\n");
    assert!(!output.truncated);
    assert_eq!(output.kex.as_deref(), Some("mlkem768x25519-sha256"), "the first exchange of the policy was used");
    assert_eq!(f.server.scripts(), vec![SCRIPT.to_string()], "the server read the whole script on its standard input");
    assert_eq!(f.server.sign_ins(), 1);
}

#[test]
fn a_script_that_met_the_program_for_orders_did_not_run() {
    let f = fixture(Reply::OnlyOrders, None).pinned();
    assert_eq!(f.ssh.run(&f.target, SCRIPT, Duration::from_secs(20)).unwrap_err().key, "azworkspace-ssh-only-orders");
}

#[test]
fn the_key_is_in_memory_and_in_no_file_of_the_client() {
    let f = fixture(Reply::Echo { code: 0 }, None).pinned();
    f.ssh.run(&f.target, SCRIPT, Duration::from_secs(20)).unwrap();
    let mut names: Vec<String> = fs::read_dir(f.dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["known_hosts".to_string()], "the client wrote nothing but the pinned key");
    let body: String = f.key.expose().lines().filter(|l| !l.starts_with("-----")).collect();
    assert!(!fs::read_to_string(&f.target.known_hosts).unwrap().contains(&body[..40]));
    assert!(!format!("{:?}", f.ssh).contains(&body[..40]));
}

#[test]
fn a_key_the_server_does_not_know_is_a_failed_sign_in() {
    let f = fixture(Reply::Echo { code: 0 }, None).pinned();
    let other = generate("stranger").unwrap();
    let stranger = RusshSsh::new(&Secret::new(&other.private_pem), None, NOW).unwrap();
    let error = stranger.run(&f.target, SCRIPT, Duration::from_secs(20)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-auth-failed");
    assert!(f.server.scripts().is_empty(), "no command ran");
    // the user the server does not know is the same refusal
    let mut target = f.target.clone();
    target.user = "someone".to_string();
    assert_eq!(f.ssh.run(&target, SCRIPT, Duration::from_secs(20)).unwrap_err().key, "azworkspace-ssh-auth-failed");
    assert!(!f.public_line.is_empty());
}

#[test]
fn a_server_that_shows_another_key_than_the_pinned_one_is_refused_before_the_sign_in() {
    let confirmed = fixture(Reply::Echo { code: 0 }, None);
    // the server that was confirmed shows the key of seed 7; the one answering now shows the key of seed 9
    let pair = generate("loopback").unwrap();
    let impostor = TestServer::start(9, std::slice::from_ref(&pair.public_line), Reply::Echo { code: 0 }, None);
    let ssh = RusshSsh::new(&Secret::new(&pair.private_pem), None, NOW).unwrap();
    let dir = TempDir::new("russh-impostor");
    let known_hosts = dir.path().join("known_hosts");
    let line = confirmed.server.known_hosts_line();
    let key_part = line.split_once(' ').unwrap().1;
    fs::write(&known_hosts, format!("[127.0.0.1]:{} {key_part}", impostor.port())).unwrap();
    let target = Target { host: "127.0.0.1".to_string(), port: impostor.port(), user: "deploy".to_string(), key_path: PathBuf::new(), known_hosts };
    let error = ssh.run(&target, SCRIPT, Duration::from_secs(20)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-host-key-changed");
    assert_eq!(impostor.sign_ins(), 0, "the key was never offered to a server that is not the confirmed one");
    assert!(impostor.scripts().is_empty());
    let copied = ssh.copy_file(&target, &dir.path().join("known_hosts"), "/tmp/azlin-x", Duration::from_secs(20)).unwrap_err();
    assert_eq!(copied.key, "azworkspace-ssh-host-key-changed");
    assert_eq!(impostor.sign_ins(), 0);
}

#[test]
fn a_server_without_a_strong_exchange_is_refused_with_what_it_offers_and_a_rule_lets_it_through() {
    let weak = vec![kex::CURVE25519, kex::EXTENSION_SUPPORT_AS_SERVER, kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER];
    let f = fixture(Reply::Echo { code: 0 }, Some(weak)).pinned();
    let error = f.ssh.run(&f.target, SCRIPT, Duration::from_secs(20)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-kex-refused");
    assert!(error.get("offer").is_some_and(|offer| offer.contains("curve25519-sha256")), "{error:?}");
    assert_eq!(f.server.sign_ins(), 0);
    assert!(f.server.scripts().is_empty());

    // with a rule for this server, the weaker exchange is used, and the output says which
    let rule = peer_rule("127.0.0.1", &["curve25519-sha256".to_string()], "a test server without a strong exchange", "the test", NOW, &Limits::default()).unwrap();
    let allowed = RusshSsh::new(&f.key, Some(&rule), NOW).unwrap();
    let output = allowed.run(&f.target, SCRIPT, Duration::from_secs(20)).unwrap();
    assert_eq!(output.kex.as_deref(), Some("curve25519-sha256"));
    assert_eq!(f.server.scripts().len(), 1);
}

#[test]
fn a_file_is_copied_in_pieces_to_the_standard_input_of_cat() {
    let f = fixture(Reply::Echo { code: 0 }, None).pinned();
    // more than one piece of the copy and more than one packet
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let local = f.dir.path().join("program");
    fs::write(&local, &bytes).unwrap();
    f.ssh.copy_file(&f.target, &local, "/tmp/azlin-stage/azdrive", Duration::from_secs(60)).unwrap();
    let uploads = f.server.uploads();
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].0, "/tmp/azlin-stage/azdrive");
    assert!(uploads[0].1 == bytes, "the bytes of the file arrived unchanged ({} of {})", uploads[0].1.len(), bytes.len());
    assert!(f.server.scripts().is_empty());
}

#[test]
fn a_command_that_does_not_end_is_stopped_at_the_time() {
    let f = fixture(Reply::Silent, None).pinned();
    let started = Instant::now();
    let error = f.ssh.run(&f.target, SCRIPT, Duration::from_secs(2)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-timeout");
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    assert_eq!(f.server.scripts().len(), 1, "the script had been sent");
}

#[test]
fn the_output_of_a_command_is_cut_at_the_cap() {
    let mut f = fixture(Reply::Flood(5_000), None).pinned();
    f.ssh.limits.command_output_bytes = 1_000;
    let output = f.ssh.run(&f.target, SCRIPT, Duration::from_secs(20)).unwrap();
    assert_eq!(output.stdout.len(), 1_000);
    assert!(output.truncated);
    assert_eq!(output.code, 0);
}

#[test]
fn a_port_nobody_listens_on_is_a_refused_connection() {
    let f = fixture(Reply::Echo { code: 0 }, None).pinned();
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let mut target = f.target.clone();
    target.port = closed;
    fs::write(&target.known_hosts, format!("[127.0.0.1]:{closed} {}", f.server.known_hosts_line().split_once(' ').unwrap().1)).unwrap();
    let error = f.ssh.run(&target, SCRIPT, Duration::from_secs(20)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-refused", "{error:?}");
    let scan = f.ssh.scan_host_key("127.0.0.1", closed).unwrap_err();
    assert_eq!(scan.key, "azworkspace-ssh-unreachable");
}

/// Two `ssh-mldsa44-ed25519` keys as OpenSSH writes them (`ssh-keygen -t mldsa44-ed25519`, OpenSSH 10.6): the test keys of OpenSSH's
/// `regress/unittests/sshkey/testdata`, not keys of anyone.
const MLDSA_HOST: &str = include_str!("../../workspace-core/testdata/openssh_mldsa44_ed25519_1");
const MLDSA_USER: &str = include_str!("../../workspace-core/testdata/openssh_mldsa44_ed25519_2");

fn loopback_target(dir: &TempDir, port: u16) -> Target {
    Target { host: "127.0.0.1".to_string(), port, user: "deploy".to_string(), key_path: PathBuf::new(), known_hosts: dir.path().join("known_hosts") }
}

#[test]
fn a_post_quantum_hybrid_host_key_is_read_pinned_and_checked_and_a_hybrid_user_key_signs_in() {
    let host = PrivateKey::from_openssh(MLDSA_HOST).unwrap();
    let user_line = PrivateKey::from_openssh(MLDSA_USER).unwrap().public_key().to_openssh().unwrap();
    let server = TestServer::start_with_keys(vec![host], std::slice::from_ref(&user_line), Reply::Echo { code: 0 }, None);
    let ssh = RusshSsh::new(&Secret::new(MLDSA_USER), None, NOW).unwrap();
    assert!(ssh.public_line().starts_with("ssh-mldsa44-ed25519 "));
    let dir = TempDir::new("russh-mldsa");
    let target = loopback_target(&dir, server.port());
    // a server with only the hybrid key: the client reads it, and the user pins it
    let HostTrust::New(seen) = check_host_key(&ssh, &target.known_hosts, "127.0.0.1", server.port()).unwrap() else { panic!("a new server was not new") };
    assert_eq!(seen.algorithm, "ssh-mldsa44-ed25519");
    assert_eq!(seen.fingerprint, server.fingerprint());
    assert_eq!(server.sign_ins(), 0);
    pin(&target.known_hosts, &seen).unwrap();
    let output = ssh.run(&target, SCRIPT, Duration::from_secs(20)).unwrap();
    assert_eq!(output.code, 0);
    assert_eq!(output.kex.as_deref(), Some("mlkem768x25519-sha256"));
    assert_eq!((server.sign_ins(), server.scripts()), (1, vec![SCRIPT.to_string()]), "the hybrid user key signed in");
}

#[test]
fn a_server_with_both_host_keys_shows_the_one_that_was_pinned() {
    let ed = PrivateKey::from(Ed25519Keypair::from_seed(&[5; 32]));
    let hybrid = PrivateKey::from_openssh(MLDSA_HOST).unwrap();
    let pair = generate("loopback").unwrap();
    let server = TestServer::start_with_keys(vec![ed.clone(), hybrid.clone()], std::slice::from_ref(&pair.public_line), Reply::Echo { code: 0 }, None);
    let ssh = RusshSsh::new(&Secret::new(&pair.private_pem), None, NOW).unwrap();
    // read without a pin: the Ed25519 key, the key every OpenSSH of this computer can check as well
    assert_eq!(ssh.scan_host_key("127.0.0.1", server.port()).unwrap().algorithm, "ssh-ed25519");
    for (pinned, name) in [(&ed, "ed25519"), (&hybrid, "hybrid")] {
        let dir = TempDir::new(&format!("russh-both-{name}"));
        let target = loopback_target(&dir, server.port());
        fs::write(&target.known_hosts, format!("[127.0.0.1]:{} {}\n", server.port(), pinned.public_key().to_openssh().unwrap())).unwrap();
        let output = ssh.run(&target, SCRIPT, Duration::from_secs(20)).unwrap_or_else(|e| panic!("pinned {name}: {e:?}"));
        assert_eq!(output.code, 0, "pinned {name}");
    }
}
