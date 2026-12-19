//! AzWorkspace's own ssh-agent: a Unix socket that `ssh`, `git` and `scp` reach through
//! `IdentityAgent` (or `SSH_AUTH_SOCK`), signing with keys the app read from the keyring. It is not
//! russh's agent server: that one keeps the keys clients add and cannot tell who asks.
//!
//! - Answered: the list of keys, a signature, `session-bind@openssh.com` (the host's signature over
//!   the session id is checked, so the agent learns which host a sign-in goes to) and `query`.
//! - Refused: adding, removing and locking keys. Only the app manages the keys.
//! - Every sign request is decided by the key's policy ([`crate::ssh_agent_policy`]); a question
//!   goes to the [`Asker`] (the app's sheet), and the verdict goes into the signature log with the
//!   program that asked ([`crate::ssh_agent_peer`]).
//!
//! One thread per connection, blocking I/O, at most [`MAX_CONNECTIONS`] at once. The socket's
//! folder is 0700 and the socket 0600: only the person's programs reach it.

use std::{
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};

use russh::keys::{
    signature::{Signer, Verifier},
    ssh_key::{encoding::Encode, PrivateKey, PublicKey, Signature},
};

use crate::{
    key_store::{load, KeyStore},
    ssh_agent_peer::peer_of,
    ssh_agent_policy::{decide, destination_key, Answer, Grants, KeyPolicy, LogLine, Peer, SignLog, Verdict},
    ssh_agent_proto::{self as proto, Bind, Bindings, Destination, Purpose, Request},
    ssh_keys::{fingerprint, KeyRef},
    words::{Outcome, Words},
};

/// Connections served at once at most; more wait in the listen queue.
pub const MAX_CONNECTIONS: usize = 64;
/// A connection that sends nothing for this long is closed.
pub const IDLE: Duration = Duration::from_secs(600);

/// The keys the agent signs with.
pub trait Vault: Send + Sync {
    /// Each key's public blob and comment.
    fn identities(&self) -> Vec<(Vec<u8>, String)>;
    /// The fingerprint and the policy of the key with this public blob, if the vault holds it.
    fn policy(&self, key: &[u8]) -> Option<(String, KeyPolicy)>;
    /// The SSH signature (algorithm and bytes) over `data`, or `None` when the key cannot sign.
    fn sign(&self, key: &[u8], data: &[u8]) -> Option<Vec<u8>>;
}

/// What the person is asked: who wants which key for where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub key: String,
    pub comment: String,
    pub dest: Destination,
    pub dest_key: String,
    pub peer: Peer,
    /// How long the question waits, in seconds ([`KeyPolicy::wait_seconds`]).
    pub wait_seconds: u32,
    /// What it becomes when nobody answers ([`KeyPolicy::unanswered_answer`]).
    pub unanswered: Answer,
}

/// The person, asked. The app shows a sheet; a test answers at once.
pub trait Asker: Send + Sync {
    fn ask(&self, question: &Question) -> Answer;
}

/// The agent: the keys, the person, the grants, the log and the clock.
pub struct Agent {
    pub vault: Arc<dyn Vault>,
    pub asker: Arc<dyn Asker>,
    pub log: Option<SignLog>,
    pub grants: Mutex<Grants>,
    /// Seconds since 1970.
    pub now: Box<dyn Fn() -> u64 + Send + Sync>,
}

/// Whether a binding's signature is the host key's over the session id. A host key type the
/// build cannot check (RSA) is no binding: its sign-ins have an unknown destination.
#[must_use]
pub fn bind_holds(bind: &Bind) -> bool {
    let Ok(host) = PublicKey::from_bytes(&bind.host_key) else { return false };
    let Ok(signature) = Signature::try_from(bind.signature.as_slice()) else { return false };
    host.verify(&bind.session_id, &signature).is_ok()
}

impl Agent {
    /// The answer to one request on a connection with these bindings, from this program.
    pub fn answer(&self, request: Request, binds: &mut Bindings, peer: &Peer) -> Vec<u8> {
        match request {
            Request::Identities => proto::identities_answer(&self.vault.identities()),
            Request::Query => proto::query_answer(),
            Request::Bind(bind) => {
                if bind_holds(&bind) && binds.push(bind) {
                    proto::success()
                } else {
                    proto::failure()
                }
            }
            Request::UnknownExtension(_) => proto::extension_failure(),
            Request::Refused(_) | Request::Unknown(_) => proto::failure(),
            Request::Sign { key, data, .. } => self.sign(&key, &data, binds, peer),
        }
    }

    fn sign(&self, key: &[u8], data: &[u8], binds: &Bindings, peer: &Peer) -> Vec<u8> {
        let Some((fp, policy)) = self.vault.policy(key) else { return proto::failure() };
        let purpose = proto::purpose(data);
        // a sign-in names its key: it has to be the key asked for
        if let Purpose::SignIn { key: named, .. } = &purpose {
            if named.as_slice() != key {
                return proto::failure();
            }
        }
        let dest = binds.destination(&purpose);
        let dest_key = destination_key(&dest);
        let now = (self.now)();
        let decided = decide(&policy, &fp, &dest, &self.grants.lock().map(|g| g.clone()).unwrap_or_default(), now);
        let (verdict, asked) = match decided {
            Verdict::Ask => {
                let comment = self.vault.identities().into_iter().find(|(b, _)| b.as_slice() == key).map(|(_, c)| c).unwrap_or_default();
                let question = Question { key: fp.clone(), comment, dest: dest.clone(), dest_key: dest_key.clone(), peer: peer.clone(), wait_seconds: policy.wait_seconds(), unanswered: policy.unanswered_answer() };
                match self.asker.ask(&question) {
                    Answer::AllowOnce => (Verdict::Allow, true),
                    Answer::AllowForMinutes(minutes) => {
                        if let Ok(mut grants) = self.grants.lock() {
                            grants.grant(&fp, &dest_key, minutes, now);
                        }
                        (Verdict::Allow, true)
                    }
                    Answer::Deny => (Verdict::Deny, true),
                }
            }
            other => (other, false),
        };
        let signature = (verdict == Verdict::Allow).then(|| self.vault.sign(key, data)).flatten();
        let name = match &dest {
            Destination::Host { user, .. } => user.clone(),
            Destination::File { namespace } => namespace.clone(),
            Destination::Unknown => String::new(),
        };
        let logged = if verdict == Verdict::Allow && signature.is_none() { Verdict::Deny } else { verdict };
        if let Some(log) = &self.log {
            // a log that cannot be written does not stop the signature; the Keys page says so
            let _ = log.append(&LogLine { time: now, key: fp, dest: dest_key, name, peer: peer.clone(), verdict: logged, asked });
        }
        signature.map_or_else(proto::failure, |s| proto::sign_answer(&s))
    }

    /// Forgets the grants (Lock).
    pub fn forget_grants(&self) {
        if let Ok(mut grants) = self.grants.lock() {
            grants.clear();
        }
    }
}

/// Serves one connection until the client closes it, sends a bad frame or is idle too long.
pub fn connection(mut stream: UnixStream, agent: &Agent) {
    let peer = peer_of(&stream);
    let _ = stream.set_read_timeout(Some(IDLE));
    let mut binds = Bindings::default();
    loop {
        let mut head = [0u8; 4];
        if stream.read_exact(&mut head).is_err() {
            return;
        }
        let Ok(len) = proto::frame_len(head) else { return };
        let mut body = vec![0u8; len];
        if stream.read_exact(&mut body).is_err() {
            return;
        }
        let answer = match proto::parse(&body) {
            Ok(request) => agent.answer(request, &mut binds, &peer),
            Err(_) => proto::failure(),
        };
        if stream.write_all(&answer).is_err() {
            return;
        }
    }
}

/// Makes the socket at `path`: its folder 0700, an old socket there removed (a file that is not
/// a socket is left alone and is an error), the socket 0600.
///
/// # Errors
///
/// `azworkspace-agent-socket-failed` with the path and the reason.
pub fn bind_socket(path: &Path) -> Outcome<UnixListener> {
    let failed = |e: &dyn std::fmt::Display| Words::new("azworkspace-agent-socket-failed").arg("path", path.display().to_string()).arg("reason", e.to_string());
    let dir = path.parent().ok_or_else(|| failed(&"no folder"))?;
    std::fs::create_dir_all(dir).map_err(|e| failed(&e))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| failed(&e))?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_socket() {
            return Err(failed(&"a file that is not a socket is in the way"));
        }
        std::fs::remove_file(path).map_err(|e| failed(&e))?;
    }
    let listener = UnixListener::bind(path).map_err(|e| failed(&e))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| failed(&e))?;
    Ok(listener)
}

/// A running agent: stop it to close the socket.
pub struct Running {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Running {
    /// The socket's path (for `IdentityAgent`).
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stops accepting, waits for the accept loop and removes the socket. Open connections end
    /// with their client.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // wakes the accept loop
        let _ = UnixStream::connect(&self.path);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.halt();
        }
    }
}

/// Starts the agent on `path`.
///
/// # Errors
///
/// As [`bind_socket`].
pub fn start(path: &Path, agent: Arc<Agent>) -> Outcome<Running> {
    let listener = bind_socket(path)?;
    let stop = Arc::new(AtomicBool::new(false));
    let open = Arc::new(AtomicUsize::new(0));
    let flag = stop.clone();
    let thread = std::thread::Builder::new()
        .name("azlin-ssh-agent".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                if open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue; // dropped: the client sees the socket close and may retry
                }
                open.fetch_add(1, Ordering::SeqCst);
                let (agent, open) = (agent.clone(), open.clone());
                let spawned = std::thread::Builder::new().name("azlin-ssh-agent-conn".into()).spawn(move || {
                    connection(stream, &agent);
                    open.fetch_sub(1, Ordering::SeqCst);
                });
                if spawned.is_err() {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })
        .map_err(|e| Words::new("azworkspace-agent-socket-failed").arg("path", path.display().to_string()).arg("reason", e.to_string()))?;
    Ok(Running { path: path.to_path_buf(), stop, thread: Some(thread) })
}

/// A key the vault holds: decoded, in memory only.
struct Held {
    key: PrivateKey,
    blob: Vec<u8>,
    comment: String,
    fingerprint: String,
    policy: KeyPolicy,
}

/// The keys read from the key store when the person started the agent. Lock forgets them.
#[derive(Default)]
pub struct KeyVault {
    keys: Mutex<Vec<Held>>,
}

/// Keys a vault holds at most.
pub const MAX_VAULT_KEYS: usize = 256;

impl KeyVault {
    /// Reads `keys` (each with its policy) from `store`. A key that does not read is left out and
    /// its words returned; the others are held.
    #[must_use]
    pub fn load(store: &dyn KeyStore, keys: &[(KeyRef, KeyPolicy)]) -> (KeyVault, Vec<Words>) {
        let mut held = Vec::new();
        let mut problems = Vec::new();
        for (key, policy) in keys.iter().take(MAX_VAULT_KEYS) {
            match read_key(store, key) {
                Ok(private) => {
                    let blob = private.public_key().to_bytes().unwrap_or_default();
                    held.push(Held { fingerprint: fingerprint(&blob), blob, comment: key.label.clone(), key: private, policy: policy.clone() });
                }
                Err(words) => problems.push(words),
            }
        }
        (KeyVault { keys: Mutex::new(held) }, problems)
    }

    /// Reads `keys` again and holds them instead of the keys held now (a key was moved in).
    /// Returns the words of the keys that did not read.
    pub fn replace_from(&self, store: &dyn KeyStore, keys: &[(KeyRef, KeyPolicy)]) -> Vec<Words> {
        let (fresh, problems) = KeyVault::load(store, keys);
        let fresh = fresh.keys.into_inner().unwrap_or_default();
        if let Ok(mut mine) = self.keys.lock() {
            *mine = fresh;
        }
        problems
    }

    /// Forgets every key.
    pub fn lock(&self) {
        if let Ok(mut keys) = self.keys.lock() {
            keys.clear();
        }
    }

    /// How many keys are held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.keys.lock().map(|k| k.len()).unwrap_or(0)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Sets the policy of the key with this fingerprint.
    pub fn set_policy(&self, fingerprint: &str, policy: KeyPolicy) {
        if let Ok(mut keys) = self.keys.lock() {
            for held in keys.iter_mut().filter(|h| h.fingerprint == fingerprint) {
                held.policy = policy.clone();
            }
        }
    }
}

fn read_key(store: &dyn KeyStore, key: &KeyRef) -> Outcome<PrivateKey> {
    let name = key.store_name().ok_or_else(|| Words::new("azworkspace-agent-key-not-kept").arg("key", key.label.as_str()))?;
    let secret = load(store, &name)?;
    PrivateKey::from_openssh(secret.expose()).map_err(|_| Words::new("azworkspace-agent-key-unreadable").arg("key", key.label.as_str()))
}

impl Vault for KeyVault {
    fn identities(&self) -> Vec<(Vec<u8>, String)> {
        self.keys.lock().map(|k| k.iter().map(|h| (h.blob.clone(), h.comment.clone())).collect()).unwrap_or_default()
    }

    fn policy(&self, key: &[u8]) -> Option<(String, KeyPolicy)> {
        let keys = self.keys.lock().ok()?;
        keys.iter().find(|h| h.blob == key).map(|h| (h.fingerprint.clone(), h.policy.clone()))
    }

    fn sign(&self, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        let keys = self.keys.lock().ok()?;
        let held = keys.iter().find(|h| h.blob == key)?;
        let signature: Signature = held.key.try_sign(data).ok()?;
        signature.encode_vec().ok()
    }
}

#[cfg(test)]
#[path = "ssh_agent_server_test.rs"]
mod ssh_agent_server_test;
