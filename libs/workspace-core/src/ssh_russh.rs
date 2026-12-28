//! The SSH client of the phones: pure Rust, behind the same seam as the computer's OpenSSH.
//!
//! A phone has no `ssh`, `scp` or `ssh-keyscan`. [`RusshSsh`] is an [`SshTransport`] built on the
//! `russh` crate (feature `russh`, off by default: a computer uses its own OpenSSH). It does what
//! the OpenSSH transports do and under the same rules:
//!
//! - The key is in memory. [`RusshSsh::new`] takes the private key as a [`Secret`] (the app reads it
//!   from the key store, see [`crate::key_store`]), decodes it once and keeps only the decoded key,
//!   which zeroes itself when it is dropped. No file is written, no argument or environment variable
//!   holds it. The transport signs in with Ed25519 keys (the keys the app makes) and with the
//!   post-quantum hybrid keys `ssh-mldsa44-ed25519` (ML-DSA-44 and Ed25519, OpenSSH 10.6). A key of
//!   another type, or one with a passphrase, is `azworkspace-ssh-key-unusable`.
//! - The key exchange is the post-quantum rule of [`choose_kex`]: the client offers the strong
//!   exchanges this build has first (ML-KEM 768 with X25519, then sntrup761x25519-sha512), and a
//!   server that offers none of them is refused with a diagnostic that names what it offers. A [`PeerRule`] of the server adds exchanges, as it does
//!   for OpenSSH. The OpenSSH extensions that protect the key exchange itself (strict key exchange)
//!   stay in the list. [`Output::kex`] says which exchange the connection used.
//! - The host key is checked against the workspace's own `known_hosts` BEFORE the client signs in:
//!   the server's key must be byte for byte one of the keys pinned for `host:port`. A server with no
//!   pinned key, or another key, is `azworkspace-ssh-host-key-changed`, and nothing is sent to it.
//!   [`SshTransport::scan_host_key`] reads what the server shows and ends the connection there.
//! - A command is a script on the standard input of `sh -s`; a copied file goes to the standard input
//!   of `cat` (the same files the OpenSSH transport copies with `scp`: a program the user chose).
//! - Every failure is the words of the OpenSSH transports: the text of the failure is classified by
//!   [`classify_ssh_failure`], so the page shows one message per cause on every platform.
//!
//! Ed25519 and `ssh-mldsa44-ed25519` host keys are read (russh is built without RSA and ECDSA:
//! smaller, and no Marvin timing channel). Every OpenSSH server has an Ed25519 host key unless its
//! owner removed it. The client asks for Ed25519 first, so a server pinned by that key keeps showing
//! it; when a key pinned for the server is a `ssh-mldsa44-ed25519` key, the client asks for that one
//! first ([`host_key_order`]).
//!
//! The transport is synchronous, like the seam: each call builds a small single-threaded runtime,
//! runs the connection on it and drops it. It must not be called from inside another `tokio` runtime.

use std::{
    borrow::Cow,
    fmt,
    fs::File,
    future::Future,
    io::Read,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use russh::{
    client::{self, AuthResult, Handler},
    kex,
    keys::{
        ssh_key::{Algorithm, PrivateKey},
        PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
    },
    AlgorithmKind, ChannelMsg, Disconnect, MethodKind, Names, Preferred,
};
use tokio::io::AsyncWriteExt;
use zeroize::Zeroizing;

use crate::{
    limits::Limits,
    policy::{choose_kex, KexList, PeerRule},
    ssh::{classify_ssh_failure, known_host_name, pinned_blobs, plain_lines, valid_host, valid_remote_path, validate, HostKey, LetIn, Offers, Output, SignInWay, SshTransport, Target},
    ssh_keys::fingerprint_of_line,
    ssh_password::{asked_for, Asked, Dialog, PasswordWay, Reply},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// How long the connection and the key exchange may take, as `ConnectTimeout=15` does for OpenSSH.
const CONNECT_SECONDS: u64 = 15;
/// How long reading the host key may take at most.
const SCAN_SECONDS: u64 = 20;
/// The bytes of a copied file that go into one packet write.
const COPY_CHUNK: usize = 32 * 1024;

/// What the connection saw of the server: shared between the handler (in the connection's own task)
/// and the call that waits for it.
#[derive(Default)]
struct Seen {
    key: Option<PublicKey>,
    kex: Option<String>,
}

/// The client's handler: it decides about the host key and notes the key exchange.
struct HostCheck {
    /// The keys pinned for the server, as blobs. `None`: reading the key only (nothing is trusted, the
    /// connection ends after the key is seen).
    pinned: Option<Vec<Vec<u8>>>,
    seen: Arc<Mutex<Seen>>,
}

impl Handler for HostCheck {
    type Error = russh::Error;

    async fn check_server_key(&mut self, server_public_key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        // a certificate is never offered (the client does not ask for one): refuse it if it comes
        let PublicKeyOrCertificate::PublicKey { key, .. } = server_public_key else { return Ok(false) };
        let known = match &self.pinned {
            Some(pinned) => key.to_bytes().is_ok_and(|blob| pinned.contains(&blob)),
            None => false,
        };
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).key = Some(key.clone());
        Ok(known)
    }

    async fn kex_done(&mut self, _shared_secret: Option<&[u8]>, names: &Names, _session: &mut client::Session) -> Result<(), Self::Error> {
        let name: &str = names.kex.as_ref();
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).kex = Some(name.to_string());
        Ok(())
    }
}

/// Why a connection did not run the command: the text OpenSSH would have printed, classified into
/// words by [`classify_ssh_failure`].
struct Fail(String);

impl Fail {
    fn into_words(self, target: &Target) -> Words {
        classify_ssh_failure(&self.0, target)
    }
}

fn fail_of(error: &russh::Error) -> Fail {
    Fail(match error {
        russh::Error::NoCommonAlgo { kind: AlgorithmKind::Kex, theirs, .. } => {
            let offer: Vec<&str> = theirs.iter().map(String::as_str).filter(|n| !n.starts_with("ext-info") && !n.starts_with("kex-strict")).collect();
            format!("no matching key exchange method found. Their offer: {}", offer.join(","))
        }
        russh::Error::UnknownKey => "Host key verification failed.".to_string(),
        other => format!("{other} {other:?}"),
    })
}

/// What OpenSSH prints for a password that has to be changed first.
const EXPIRED: &str = "Your password has expired.";
/// The rounds of questions of one sign-in: a password, then the old one and the new one twice, and some to spare.
const QUESTIONS_MAX: usize = 8;

/// How a sign-in with a password ended.
enum LetInBy {
    Password,
    /// The server wanted a new password and took it.
    NewPassword,
    /// The password is right, and the server wants a new one before it lets anybody in.
    WantsNewPassword,
    Nobody,
}

/// What a command on the server did.
struct Finished {
    code: Option<u32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

/// What goes to the standard input of the command.
enum Input {
    Script(Zeroizing<Vec<u8>>),
    File(File),
}

/// Appends `data` to `kept` up to `max` bytes in all.
fn keep(kept: &mut Vec<u8>, data: &[u8], max: usize, truncated: &mut bool) {
    let room = max.saturating_sub(kept.len());
    if data.len() > room {
        *truncated = true;
    }
    kept.extend_from_slice(&data[..data.len().min(room)]);
}

/// The kinds of key the client signs in with: Ed25519, and the post-quantum hybrid of ML-DSA-44 and
/// Ed25519 (`ssh-mldsa44-ed25519`, draft-ietf-sshm-composite-sigs, OpenSSH 10.6).
pub static USER_KEYS: [Algorithm; 2] = [Algorithm::Ed25519, Algorithm::MlDsa44Ed25519];

/// The algorithm a key blob names (its first field), as the SSH protocol writes it.
pub(crate) fn blob_algorithm(blob: &[u8]) -> Option<&str> {
    let (length, rest) = blob.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
    std::str::from_utf8(rest.get(..length)?).ok()
}

/// The host key algorithms the client asks the server for, in order. Ed25519 comes first, then the
/// post-quantum hybrid `ssh-mldsa44-ed25519`: a server that was pinned by its Ed25519 key keeps
/// showing that key, and a server with only the hybrid key is read as well. When one of the keys
/// `pinned` for the server is a hybrid key, the hybrid comes first, so the server shows that key.
#[must_use]
pub fn host_key_order(pinned: Option<&[Vec<u8>]>) -> Vec<Algorithm> {
    let hybrid = Algorithm::MlDsa44Ed25519;
    let pinned_hybrid = pinned.is_some_and(|blobs| blobs.iter().any(|blob| blob_algorithm(blob) == Some(hybrid.as_str())));
    if pinned_hybrid {
        vec![hybrid, Algorithm::Ed25519]
    } else {
        vec![Algorithm::Ed25519, hybrid]
    }
}

/// The key exchanges this build of the client knows (never `none`), as OpenSSH names them.
#[must_use]
pub fn supported_kex() -> Vec<String> {
    kex::ALL_KEX_ALGORITHMS
        .iter()
        .map(|name| AsRef::<str>::as_ref(*name).to_string())
        .filter(|name| name != "none")
        .collect()
}

/// The SSH client of the phones: see the module.
pub struct RusshSsh {
    key: Arc<PrivateKey>,
    /// The key exchanges one connection offers, in order.
    pub kex: KexList,
    /// The caps (the output of a command, the host and user names).
    pub limits: Limits,
    /// The server's password for the one first sign-in of a server that has no key yet
    /// ([`RusshSsh::with_password`]): then the password signs in, not the key.
    password: Option<Arc<Secret>>,
}

impl fmt::Debug for RusshSsh {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RusshSsh").field("public_key", &self.public_line()).field("kex", &self.kex).finish_non_exhaustive()
    }
}

impl RusshSsh {
    /// A transport for one server with the post-quantum rule of [`choose_kex`]. `rule` is the
    /// server's exception, if it has one.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-local-no-pq-kex` when this build knows no strong exchange and no exception
    /// holds, or `azworkspace-ssh-key-unusable` when `key` is not an Ed25519 or `ssh-mldsa44-ed25519`
    /// key without a passphrase.
    pub fn new(key: &Secret, rule: Option<&PeerRule>, now: u64) -> Outcome<RusshSsh> {
        let kex = choose_kex(&supported_kex(), rule, now)?;
        RusshSsh::with_kex(key, kex)
    }

    /// A transport with the given key exchange list, for tools that choose their own.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-key-unusable`.
    pub fn with_kex(key: &Secret, kex: KexList) -> Outcome<RusshSsh> {
        let unusable = || Words::new("azworkspace-ssh-key-unusable");
        let decoded = PrivateKey::from_openssh(key.expose().as_bytes()).map_err(|_| unusable())?;
        if decoded.is_encrypted() || !USER_KEYS.contains(&decoded.algorithm()) {
            return Err(unusable());
        }
        Ok(RusshSsh { key: Arc::new(decoded), kex, limits: Limits::default(), password: None })
    }

    /// The same transport signing in with `password` instead of the key: for the first sign-in to
    /// a server that has only a password, to put the key there. A password method and then the
    /// keyboard-interactive one are tried (a server may offer either).
    #[must_use]
    pub fn with_password(mut self, password: Secret) -> RusshSsh {
        self.password = Some(Arc::new(password));
        self
    }

    /// The public half of the key as one line (`ssh-ed25519 AAAA...`): what the server's
    /// `authorized_keys` holds. Never the private key.
    #[must_use]
    pub fn public_line(&self) -> String {
        self.key.public_key().to_openssh().unwrap_or_default()
    }

    /// The client's configuration for one connection; `pinned` are the host keys pinned for the
    /// server (none while only the key is read).
    fn config(&self, pinned: Option<&[Vec<u8>]>) -> Arc<client::Config> {
        let mut names: Vec<kex::Name> = self
            .kex
            .names
            .iter()
            .filter(|name| name.as_str() != "none")
            .filter_map(|name| kex::Name::try_from(name.as_str()).ok())
            .collect();
        if self.kex.then_default {
            names.extend(Preferred::DEFAULT.kex.iter().copied());
        }
        // the extensions that make the key exchange itself safe (strict key exchange) and that name the
        // key algorithms the server may use; the list is cut to the right half for a client when sent
        names.extend([
            kex::EXTENSION_SUPPORT_AS_CLIENT,
            kex::EXTENSION_SUPPORT_AS_SERVER,
            kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
            kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
        ]);
        let mut seen = Vec::new();
        names.retain(|name| {
            let new = !seen.contains(name);
            seen.push(*name);
            new
        });
        Arc::new(client::Config {
            keepalive_interval: Some(Duration::from_secs(15)),
            keepalive_max: 4,
            preferred: Preferred { kex: Cow::Owned(names), key: Cow::Owned(host_key_order(pinned)), ..Preferred::DEFAULT },
            ..client::Config::default()
        })
    }

    /// Runs `work` to its end on a runtime of its own.
    fn block_on<T>(&self, host: &str, work: impl Future<Output = T>) -> Outcome<T> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|_| Words::new("azworkspace-ssh-failed").arg("host", host))?;
        Ok(runtime.block_on(work))
    }

    /// Connects. A host key that is not a pinned one ends the connection before anything is said about a user.
    async fn connect(&self, target: &Target, pinned: Option<Vec<Vec<u8>>>, seen: Arc<Mutex<Seen>>) -> Result<client::Handle<HostCheck>, Fail> {
        let config = self.config(pinned.as_deref());
        let connecting = client::connect(config, (target.host.as_str(), target.port), HostCheck { pinned, seen });
        match tokio::time::timeout(Duration::from_secs(CONNECT_SECONDS), connecting).await {
            Err(_) => Err(Fail("Connection timed out".to_string())),
            Ok(Err(error)) => Err(fail_of(&error)),
            Ok(Ok(session)) => Ok(session),
        }
    }

    /// Connects, and (when `pinned` is given) signs in.
    async fn open(&self, target: &Target, pinned: Option<Vec<Vec<u8>>>, seen: Arc<Mutex<Seen>>) -> Result<client::Handle<HostCheck>, Fail> {
        let signing_in = pinned.is_some();
        let mut session = self.connect(target, pinned, seen).await?;
        if !signing_in {
            return Ok(session);
        }
        if let Some(password) = &self.password {
            return match RusshSsh::password_sign_in(&mut session, &target.user, password, None).await {
                Ok(LetInBy::Password | LetInBy::NewPassword) => Ok(session),
                Ok(LetInBy::Nobody) => Err(Fail("Permission denied (password).".to_string())),
                Ok(LetInBy::WantsNewPassword) => Err(Fail(EXPIRED.to_string())),
                Err(error) => Err(fail_of(&error)),
            };
        }
        match session.authenticate_publickey(target.user.clone(), PrivateKeyWithHashAlg::new(self.key.clone(), None)).await {
            Ok(result) if result.success() => Ok(session),
            Ok(_) => Err(Fail("Permission denied (publickey).".to_string())),
            Err(error) => Err(fail_of(&error)),
        }
    }

    /// Signs in with a password: the `password` method, then `keyboard-interactive`. A server that takes the password and wants a new one
    /// before it lets anybody in gets `new`; without one the sign-in ends there.
    async fn password_sign_in(session: &mut client::Handle<HostCheck>, user: &str, password: &Secret, new: Option<&Secret>) -> Result<LetInBy, russh::Error> {
        if session.authenticate_password(user, password.expose()).await?.success() {
            return Ok(LetInBy::Password);
        }
        let mut by = LetInBy::Password;
        let mut answer = session.authenticate_keyboard_interactive_start(user, None).await?;
        for _ in 0..QUESTIONS_MAX {
            match answer {
                client::KeyboardInteractiveAuthResponse::Success => return Ok(by),
                client::KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(LetInBy::Nobody),
                client::KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    let mut replies = Vec::with_capacity(prompts.len());
                    for prompt in &prompts {
                        replies.push(match (prompt.echo, asked_for(&prompt.prompt), new) {
                            (true, _, _) => String::new(),
                            (false, Asked::New, Some(new)) => {
                                by = LetInBy::NewPassword;
                                new.expose().to_string()
                            }
                            (false, Asked::New, None) => return Ok(LetInBy::WantsNewPassword),
                            (false, Asked::Current | Asked::Something, _) => password.expose().to_string(),
                        });
                    }
                    answer = session.authenticate_keyboard_interactive_respond(replies).await?;
                }
            }
        }
        Ok(LetInBy::Nobody)
    }

    /// Changes an expired password. Such a server accepts the old password, then starts `passwd` on the terminal instead of the command. This answers
    /// its questions: the old password once, the new one twice.
    async fn renew_on_terminal(session: &client::Handle<HostCheck>, user: &str, old: &Secret, new: &Secret) -> Result<(), Fail> {
        let mut channel = session.channel_open_session().await.map_err(|error| fail_of(&error))?;
        channel.request_pty(false, "vt100", 200, 24, 0, 0, &[]).await.map_err(|error| fail_of(&error))?;
        channel.exec(true, "exit 0").await.map_err(|error| fail_of(&error))?;
        let (mut dialog, mut code) = (Dialog::new(user), None);
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    let reply = match dialog.heard(&String::from_utf8_lossy(&data)) {
                        Reply::Wait => continue,
                        Reply::Old => old,
                        Reply::New => new,
                        Reply::GiveUp => break,
                    };
                    let line = Zeroizing::new(format!("{}\n", reply.expose()));
                    channel.data(line.as_bytes()).await.map_err(|error| fail_of(&error))?;
                }
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                _ => {}
            }
        }
        // the caller signs in with the new password: that is the proof, whatever the program said
        if code == Some(0) && dialog.gave_new() { Ok(()) } else { Err(Fail(EXPIRED.to_string())) }
    }

    /// Connects with the host key checked, and asks which ways to sign in there are.
    async fn ask_ways(&self, target: &Target, pinned: Vec<Vec<u8>>) -> Result<Offers, Fail> {
        let mut session = self.connect(target, Some(pinned), Arc::default()).await?;
        let answer = session.authenticate_none(target.user.clone()).await.map_err(|error| fail_of(&error))?;
        let _ = session.disconnect(Disconnect::ByApplication, "", "en").await;
        Ok(Offers::Ways(match answer {
            AuthResult::Success => vec![SignInWay::Nothing],
            AuthResult::Failure { remaining_methods, .. } => [(MethodKind::PublicKey, SignInWay::Key), (MethodKind::Password, SignInWay::Password), (MethodKind::KeyboardInteractive, SignInWay::Questions)]
                .into_iter()
                .filter(|(kind, _)| remaining_methods.contains(kind))
                .map(|(_, way)| way)
                .collect(),
        }))
    }

    /// Opens a session channel, runs `command` with `input` on its standard input and reads what it
    /// printed (cut at `max` bytes each) and its exit status. `sent` says the whole input was written.
    async fn exec(session: &client::Handle<HostCheck>, command: &str, input: Input, max: usize) -> Result<(Finished, bool), Fail> {
        let mut channel = session.channel_open_session().await.map_err(|error| fail_of(&error))?;
        channel.exec(true, command).await.map_err(|error| fail_of(&error))?;
        // the input is written by a task of its own: a command that prints before it has read everything
        // must not wait for a window that only opens when we read
        let mut writer = Box::pin(channel.make_writer());
        let mut writing = tokio::spawn(async move {
            let written = match input {
                Input::Script(bytes) => writer.write_all(&bytes).await.is_ok(),
                Input::File(mut file) => {
                    let mut chunk = vec![0u8; COPY_CHUNK];
                    loop {
                        match file.read(&mut chunk) {
                            Ok(0) => break true,
                            Ok(n) => {
                                if writer.write_all(&chunk[..n]).await.is_err() {
                                    break false;
                                }
                            }
                            Err(_) => break false,
                        }
                    }
                }
            };
            written && writer.shutdown().await.is_ok()
        });
        let mut finished = Finished { code: None, stdout: Vec::new(), stderr: Vec::new(), truncated: false };
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data } => keep(&mut finished.stdout, &data, max, &mut finished.truncated),
                ChannelMsg::ExtendedData { data, ext: 1 } => keep(&mut finished.stderr, &data, max, &mut finished.truncated),
                ChannelMsg::ExitStatus { exit_status } => finished.code = Some(exit_status),
                ChannelMsg::ExitSignal { .. } => finished.code = finished.code.or(Some(255)),
                ChannelMsg::Failure => return Err(Fail("exec request failed".to_string())),
                _ => {}
            }
        }
        // the command ended: the input was read to its end, or it never will be (a script that exits early)
        let sent = match tokio::time::timeout(Duration::from_secs(5), &mut writing).await {
            Ok(done) => done.unwrap_or(false),
            Err(_) => {
                writing.abort();
                false
            }
        };
        Ok((finished, sent))
    }

    /// One command on the server: connect, check the host key, sign in, run, disconnect.
    async fn command(&self, target: &Target, pinned: Vec<Vec<u8>>, seen: Arc<Mutex<Seen>>, command: &str, input: Input) -> Result<(Finished, bool), Fail> {
        let session = self.open(target, Some(pinned), seen).await?;
        let result = RusshSsh::exec(&session, command, input, self.limits.command_output_bytes).await;
        let _ = session.disconnect(Disconnect::ByApplication, "", "en").await; // drop: the look is over; a server that is gone already needs no goodbye
        result
    }

    /// The keys pinned for the server; none is the same refusal as another key.
    fn pinned(target: &Target) -> Result<Vec<Vec<u8>>, Words> {
        let pinned = pinned_blobs(&target.known_hosts, &target.host, target.port);
        if pinned.is_empty() {
            return Err(classify_ssh_failure("Host key verification failed.", target));
        }
        Ok(pinned)
    }
}

impl PasswordWay for RusshSsh {
    fn again_with(&self, password: &Secret) -> Box<dyn PasswordWay> {
        Box::new(RusshSsh { key: self.key.clone(), kex: self.kex.clone(), limits: self.limits.clone(), password: Some(Arc::new(password.clone())) })
    }

    fn renew(&self, target: &Target, new: &Secret, timeout: Duration) -> Outcome<()> {
        validate(target, &self.limits)?;
        let pinned = RusshSsh::pinned(target)?;
        let Some(old) = &self.password else { return Err(Words::new("azworkspace-ssh-auth-failed").arg("host", &target.host).arg("user", &target.user)) };
        let work = async {
            let mut session = self.connect(target, Some(pinned), Arc::default()).await?;
            match RusshSsh::password_sign_in(&mut session, &target.user, old, Some(new)).await.map_err(|error| fail_of(&error))? {
                LetInBy::NewPassword => Ok(()),
                LetInBy::Password => RusshSsh::renew_on_terminal(&session, &target.user, old, new).await,
                LetInBy::WantsNewPassword => Err(Fail(EXPIRED.to_string())),
                LetInBy::Nobody => Err(Fail("Permission denied (password).".to_string())),
            }
        };
        match self.block_on(&target.host, async { tokio::time::timeout(timeout, work).await })? {
            Err(_) => Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            Ok(done) => done.map_err(|fail| fail.into_words(target)),
        }
    }
}

impl SshTransport for RusshSsh {
    fn offers(&self, target: &Target) -> Outcome<Offers> {
        validate(target, &self.limits)?;
        let pinned = RusshSsh::pinned(target)?;
        match self.block_on(&target.host, async { tokio::time::timeout(Duration::from_secs(SCAN_SECONDS), self.ask_ways(target, pinned)).await })? {
            Err(_) => Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            Ok(done) => done.map_err(|fail| fail.into_words(target)),
        }
    }

    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        if !valid_host(host, &self.limits) {
            return Err(Words::new("azworkspace-ssh-host-invalid"));
        }
        let unreachable = || Words::new("azworkspace-ssh-unreachable").arg("host", host).arg("port", port);
        // the reading target: no user is signed in, and the key is not trusted: the connection ends at the key
        let target = Target { host: host.to_string(), port, user: "scan".to_string(), key_path: Default::default(), known_hosts: Default::default() };
        let seen = Arc::new(Mutex::new(Seen::default()));
        // a connection that ends at the key is the normal end; only the time matters
        self.block_on(host, async {
            let opening = self.open(&target, None, seen.clone());
            let _ = tokio::time::timeout(Duration::from_secs(SCAN_SECONDS), opening).await;
        })?;
        let key = seen.lock().unwrap_or_else(PoisonError::into_inner).key.take();
        let key = key.ok_or_else(unreachable)?;
        let openssh = key.to_openssh().map_err(|_| Words::new("azworkspace-ssh-key-invalid"))?;
        // `to_openssh` has no comment here: the line is `algorithm key`
        let line = format!("{} {}", known_host_name(host, port), openssh.trim());
        let fingerprint = fingerprint_of_line(&line)?;
        Ok(HostKey { line, algorithm: key.algorithm().to_string(), fingerprint })
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        validate(target, &self.limits)?;
        let pinned = RusshSsh::pinned(target)?;
        let seen = Arc::new(Mutex::new(Seen::default()));
        let input = Input::Script(Zeroizing::new(script.as_bytes().to_vec()));
        let ran = self.block_on(&target.host, async { tokio::time::timeout(timeout, self.command(target, pinned, seen.clone(), "sh -s", input)).await })?;
        let (finished, _) = match ran {
            Err(_) => return Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            Ok(Err(fail)) => return Err(fail.into_words(target)),
            Ok(Ok(done)) => done,
        };
        // a command that ended without a status was cut by the connection
        let Some(code) = finished.code else { return Err(classify_ssh_failure("Connection closed by remote host", target)) };
        let kex = seen.lock().unwrap_or_else(PoisonError::into_inner).kex.take();
        Ok(Output {
            code: i32::try_from(code).unwrap_or(255),
            stdout: plain_lines(&String::from_utf8_lossy(&finished.stdout)),
            stderr: plain_lines(&String::from_utf8_lossy(&finished.stderr)),
            truncated: finished.truncated,
            kex,
            let_in: if self.password.is_some() { LetIn::NotSaid } else { LetIn::OnlyKey },
        })
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        validate(target, &self.limits)?;
        let failed = || Words::new("azworkspace-ssh-copy-failed").arg("host", &target.host);
        if !valid_remote_path(remote) {
            return Err(failed());
        }
        let file = File::open(local).map_err(|_| failed())?;
        let pinned = RusshSsh::pinned(target)?;
        let seen = Arc::new(Mutex::new(Seen::default()));
        // the file is a program the user chose: the copy is private to the user until a later step installs it
        let command = format!("umask 077 && cat > {remote}");
        let ran = self.block_on(&target.host, async { tokio::time::timeout(timeout, self.command(target, pinned, seen, &command, Input::File(file))).await })?;
        match ran {
            Err(_) => Err(Words::new("azworkspace-ssh-timeout").arg("host", &target.host)),
            Ok(Err(fail)) => Err(match fail.into_words(target) {
                words if words.key == "azworkspace-ssh-failed" => failed(),
                words => words,
            }),
            Ok(Ok((finished, true))) if finished.code == Some(0) => Ok(()),
            Ok(Ok(_)) => Err(failed()),
        }
    }
}
