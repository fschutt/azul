//! The real mail server: IMAP over TLS (rustls with the pure-Rust RustCrypto provider and the
//! Mozilla roots, as azul's own HTTP client has it) or, to a test server on this computer, over
//! plain TCP. The `imap` crate speaks the protocol over that stream. Everything here blocks: it
//! runs on the sync's azul Thread, never in a callback.
//!
//! Folders are opened with `EXAMINE` (read-only `SELECT`) and bodies fetched with
//! `BODY.PEEK[]`, so syncing changes nothing on the server: no flag, no `\Recent`.

use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::Duration,
};

use azmail_core::tls::TlsMemory;

use crate::{
    account::{Account, Secret, Security},
    auth::{self, AuthMethod, ServerCaps},
    folders::ServerMailbox,
    sync::{uid_set, IdleEvent, MailSource, MessageMeta, Selected, SyncError, UidFlags},
};

/// How long connecting may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long one read or write may take (a big batch of bodies streams in the meantime).
const IO_TIMEOUT: Duration = Duration::from_secs(120);

/// The connection under the IMAP session.
pub enum Transport {
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
    Plain(TcpStream),
}

impl Read for Transport {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Transport::Tls(stream) => stream.read(buf),
            Transport::Plain(stream) => stream.read(buf),
        }
    }
}

impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Transport::Tls(stream) => stream.write(buf),
            Transport::Plain(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Transport::Tls(stream) => stream.flush(),
            Transport::Plain(stream) => stream.flush(),
        }
    }
}

impl imap::extensions::idle::SetReadTimeout for Transport {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> imap::error::Result<()> {
        let tcp = match self {
            Transport::Tls(stream) => &stream.sock,
            Transport::Plain(tcp) => &*tcp,
        };
        tcp.set_read_timeout(timeout).map_err(imap::Error::Io)
    }
}

/// A SASL response (`AUTHENTICATE PLAIN` / `XOAUTH2`) for the `imap` crate. It holds the
/// secret: no `Debug`, and its bytes are overwritten when it is dropped.
struct Sasl(Vec<u8>);

impl imap::Authenticator for Sasl {
    type Response = Vec<u8>;

    fn process(&self, challenge: &[u8]) -> Vec<u8> {
        auth::answer(challenge, &self.0)
    }
}

impl Drop for Sasl {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&self.0);
    }
}

/// What the server offers beyond the base protocol, asked once per session.
#[derive(Debug, Clone, Copy)]
struct Features {
    /// RFC 6851: `UID MOVE`.
    move_: bool,
    /// RFC 4315: `UID EXPUNGE`, which expunges the named UIDs only.
    uidplus: bool,
    /// RFC 2177: `IDLE`.
    idle: bool,
}

/// A signed-in IMAP session.
pub struct ImapSource {
    session: imap::Session<Transport>,
    features: Option<Features>,
}

impl ImapSource {
    /// Connects to the account's IMAP server and signs in. `roots` are the roots TLS trusts
    /// (PEM: the app's set, `azul_appkit::ui::trusted_roots_pem`; `None`: the Mozilla roots),
    /// `extra_ca` a PEM certificate to trust besides them (the test server's; headless runs
    /// only).
    pub fn connect(
        account: &Account,
        secret: &Secret,
        roots: Option<&[String]>,
        extra_ca: Option<&Path>,
    ) -> Result<ImapSource, SyncError> {
        ImapSource::connect_remembering(account, secret, roots, extra_ca, &TlsMemory::new())
    }

    /// [`ImapSource::connect`] whose TLS starts with the key exchange group `memory` holds for the
    /// server: the program keeps one [`TlsMemory`] for the life of the app, so the second
    /// connection to a server without the first hybrid group does not pay the retry again.
    ///
    /// # Errors
    ///
    /// As [`ImapSource::connect`].
    pub fn connect_remembering(
        account: &Account,
        secret: &Secret,
        roots: Option<&[String]>,
        extra_ca: Option<&Path>,
        memory: &TlsMemory,
    ) -> Result<ImapSource, SyncError> {
        let host = account
            .imap
            .host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let tcp = connect_tcp(host, account.imap.port)?;
        let transport = match account.security {
            Security::Tls => Transport::Tls(Box::new(tls_stream_remembering(
                host, tcp, roots, extra_ca, memory,
            )?)),
            Security::Plain => Transport::Plain(tcp),
            Security::StartTls => Transport::Tls(Box::new(starttls_stream(
                tcp, host, roots, extra_ca, memory,
            )?)),
        };
        let mut client = imap::Client::new(transport);
        // With TLS, the handshake happens here, on the first read. STARTTLS has read the greeting.
        if account.security != Security::StartTls {
            client.read_greeting().map_err(|e| {
                // A host that took none of the hybrid groups is told with its name and the groups.
                let words = azmail_core::tls::describe_error(memory, host, &e);
                SyncError::Connect(format!("{host}:{}: {words}", account.imap.port))
            })?;
        }
        let capabilities = client.capabilities().map_err(|e| {
            if account.security == Security::StartTls {
                // The handshake of the upgraded connection happens on this first read.
                SyncError::Connect(format!("TLS to {host}: {}", azmail_core::tls::describe_error(memory, host, &e)))
            } else {
                SyncError::Protocol(format!("CAPABILITY: {e}"))
            }
        })?;
        let caps = ServerCaps {
            auth_plain: capabilities.has_str("AUTH=PLAIN"),
            auth_xoauth2: capabilities.has_str("AUTH=XOAUTH2"),
            login_disabled: capabilities.has_str("LOGINDISABLED"),
        };
        drop(capabilities);
        let user = account.username.as_str();
        let session = match auth::choose(account.auth, caps).map_err(SyncError::Auth)? {
            AuthMethod::Plain => {
                client.authenticate("PLAIN", &Sasl(auth::plain_response(user, secret.expose())))
            }
            AuthMethod::Xoauth2 => client.authenticate(
                "XOAUTH2",
                // A grant's access token (renewed before the sync), or a pasted token.
                &Sasl(auth::xoauth2_response(user, &crate::oauth::access_token(secret.expose()))),
            ),
            AuthMethod::Login => client.login(user, secret.expose()),
        }
        .map_err(|(e, _client)| SyncError::Auth(e.to_string()))?;
        Ok(ImapSource {
            session,
            features: None,
        })
    }

    /// What the signed-in server offers (asked on first use).
    fn features(&mut self) -> Result<Features, SyncError> {
        if let Some(features) = self.features {
            return Ok(features);
        }
        let capabilities = self
            .session
            .capabilities()
            .map_err(protocol("CAPABILITY"))?;
        let features = Features {
            move_: capabilities.has_str("MOVE"),
            uidplus: capabilities.has_str("UIDPLUS"),
            idle: capabilities.has_str("IDLE"),
        };
        self.features = Some(features);
        Ok(features)
    }

    /// Says goodbye to the server (errors do not matter any more).
    pub fn logout(mut self) {
        let _ = self.session.logout();
    }
}

/// One line the server sent on `tcp` (its end, `\r\n`, included). One byte at a time: the answers
/// before `STARTTLS` are a few lines, and nothing of the encrypted conversation may be read ahead.
fn plain_line(tcp: &mut TcpStream) -> std::io::Result<String> {
    let mut line = Vec::new();
    let mut byte = [0_u8; 1];
    while !line.ends_with(b"\n") {
        if line.len() > 8192 {
            return Err(std::io::Error::other("the server's line is longer than 8 KiB"));
        }
        if tcp.read(&mut byte)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        line.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

/// Sends the tagged command `tag command` on `tcp` and returns the untagged lines the server
/// answered and its tagged answer (`OK`, `NO` or `BAD` with its text).
fn plain_command(
    tcp: &mut TcpStream,
    tag: &str,
    command: &str,
) -> std::io::Result<(Vec<String>, String)> {
    tcp.write_all(format!("{tag} {command}\r\n").as_bytes())?;
    tcp.flush()?;
    let mut untagged = Vec::new();
    loop {
        let line = plain_line(tcp)?;
        match line.strip_prefix(&format!("{tag} ")) {
            Some(done) => return Ok((untagged, done.trim_end().to_string())),
            None => untagged.push(line),
        }
    }
}

/// The TLS stream of a connection that starts in the clear and is encrypted by `STARTTLS` (RFC
/// 2595): the greeting and the capabilities are read here, `STARTTLS` is asked for, and the
/// handshake follows. A server that does not offer it is no connection - the password never goes
/// over the open wire. The server says nothing new on the encrypted connection: the next word is
/// the client's.
fn starttls_stream(
    mut tcp: TcpStream,
    host: &str,
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
    memory: &TlsMemory,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, SyncError> {
    let connect = |e: std::io::Error| SyncError::Connect(format!("{host}: {e}"));
    let greeting = plain_line(&mut tcp).map_err(connect)?;
    if !greeting.starts_with("* OK") && !greeting.starts_with("* PREAUTH") {
        return Err(SyncError::Connect(format!(
            "{host}: not an IMAP server (it greeted with {:?})",
            greeting.trim_end()
        )));
    }
    let (untagged, answer) = plain_command(&mut tcp, "az1", "CAPABILITY").map_err(connect)?;
    let offered = untagged.iter().any(|line| {
        line.to_ascii_uppercase()
            .split_whitespace()
            .any(|word| word == "STARTTLS")
    });
    if !answer.starts_with("OK") || !offered {
        return Err(SyncError::Connect(format!(
            "{host} does not offer STARTTLS: AzMail signs in only over an encrypted connection"
        )));
    }
    let (_, answer) = plain_command(&mut tcp, "az2", "STARTTLS").map_err(connect)?;
    if !answer.starts_with("OK") {
        return Err(SyncError::Connect(format!("{host}: STARTTLS refused: {answer}")));
    }
    tls_stream_remembering(host, tcp, roots, extra_ca, memory)
}

/// A TCP connection to `host:port`, trying each address in turn.
pub(crate) fn connect_tcp(host: &str, port: u16) -> Result<TcpStream, SyncError> {
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|e| SyncError::Connect(format!("{host}: {e}")))?;
    let mut last = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(tcp) => {
                let _ = tcp.set_read_timeout(Some(IO_TIMEOUT));
                let _ = tcp.set_write_timeout(Some(IO_TIMEOUT));
                return Ok(tcp);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(SyncError::Connect(match last {
        Some(e) => format!("{host}:{port}: {e}"),
        None => format!("{host}: no address"),
    }))
}

/// The TLS stream to `host` over `tcp`, verified against `roots` (the Mozilla roots for
/// `None`) and `extra_ca`: azlin-mail-core's configuration, the one its SMTP clients use too.
pub(crate) fn tls_stream(
    host: &str,
    tcp: TcpStream,
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, SyncError> {
    tls_stream_remembering(host, tcp, roots, extra_ca, &TlsMemory::new())
}

/// [`tls_stream`] whose handshake starts with the group `memory` holds for `host`.
pub(crate) fn tls_stream_remembering(
    host: &str,
    tcp: TcpStream,
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
    memory: &TlsMemory,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, SyncError> {
    let tls_error = |e: String| SyncError::Connect(format!("TLS to {host}: {e}"));
    let config = azmail_core::tls::client_config_remembering(host, roots, extra_ca, memory)
        .map_err(tls_error)?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|e| tls_error(e.to_string()))?;
    let connection = rustls::ClientConnection::new(config, name)
        .map_err(|e| tls_error(e.to_string()))?;
    Ok(rustls::StreamOwned::new(connection, tcp))
}

/// A LIST attribute as the server wrote it (`\Junk`, `\HasChildren`, ...).
fn attribute_text(attribute: &imap_proto::NameAttribute<'_>) -> String {
    use imap_proto::NameAttribute as A;
    match attribute {
        A::NoInferiors => String::from("\\Noinferiors"),
        A::NoSelect => String::from("\\Noselect"),
        A::Marked => String::from("\\Marked"),
        A::Unmarked => String::from("\\Unmarked"),
        A::All => String::from("\\All"),
        A::Archive => String::from("\\Archive"),
        A::Drafts => String::from("\\Drafts"),
        A::Flagged => String::from("\\Flagged"),
        A::Junk => String::from("\\Junk"),
        A::Sent => String::from("\\Sent"),
        A::Trash => String::from("\\Trash"),
        A::Extension(name) => name.to_string(),
        _ => String::new(),
    }
}

fn protocol(command: &'static str) -> impl Fn(imap::Error) -> SyncError {
    move |e| SyncError::Protocol(format!("{command}: {e}"))
}

impl MailSource for ImapSource {
    fn close(&mut self) {
        // collapse-ok: the sync is over; a server that does not answer LOGOUT has nothing left to say.
        let _ = self.session.logout();
    }

    fn list(&mut self) -> Result<Vec<ServerMailbox>, SyncError> {
        let names = self
            .session
            .list(Some(""), Some("*"))
            .map_err(protocol("LIST"))?;
        Ok(names
            .iter()
            .map(|name| ServerMailbox {
                name: name.name().to_string(),
                delimiter: name.delimiter().map(str::to_string),
                attributes: name.attributes().iter().map(attribute_text).collect(),
            })
            .collect())
    }

    fn select(&mut self, server_name: &str) -> Result<Selected, SyncError> {
        let mailbox = self
            .session
            .examine(server_name)
            .map_err(protocol("EXAMINE"))?;
        Ok(selected_of(&mailbox))
    }

    fn select_rw(&mut self, server_name: &str) -> Result<Selected, SyncError> {
        let mailbox = self
            .session
            .select(server_name)
            .map_err(protocol("SELECT"))?;
        Ok(selected_of(&mailbox))
    }

    fn search_from(&mut self, first: u32) -> Result<Vec<u32>, SyncError> {
        let found = self
            .session
            .uid_search(format!("UID {first}:*"))
            .map_err(protocol("UID SEARCH"))?;
        Ok(found.into_iter().collect())
    }

    fn fetch_meta(&mut self, uids: &[u32]) -> Result<Vec<MessageMeta>, SyncError> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let fetches = self
            .session
            .uid_fetch(uid_set(uids), "(UID FLAGS RFC822.SIZE INTERNALDATE)")
            .map_err(protocol("UID FETCH"))?;
        Ok(fetches
            .iter()
            .filter_map(|fetch| {
                Some(MessageMeta {
                    uid: fetch.uid?,
                    size: fetch.size.map(u64::from),
                    flags: fetch.flags().iter().map(|flag| flag.to_string()).collect(),
                    internal_date: fetch.internal_date().map(|date| date.timestamp()),
                })
            })
            .collect())
    }

    fn fetch_bodies(&mut self, uids: &[u32]) -> Result<Vec<(u32, Vec<u8>)>, SyncError> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let fetches = self
            .session
            .uid_fetch(uid_set(uids), "(UID BODY.PEEK[])")
            .map_err(protocol("UID FETCH"))?;
        Ok(fetches
            .iter()
            .filter_map(|fetch| Some((fetch.uid?, fetch.body()?.to_vec())))
            .collect())
    }

    fn all_flags(&mut self, exists: u32) -> Result<Option<UidFlags>, SyncError> {
        // An empty folder has no message to ask about (and a server may not like the question).
        if exists == 0 {
            return Ok(Some(Vec::new()));
        }
        let fetches = self
            .session
            .uid_fetch("1:*", "(UID FLAGS)")
            .map_err(protocol("UID FETCH"))?;
        Ok(Some(
            fetches
                .iter()
                .filter_map(|fetch| Some((fetch.uid?, visible_flags(fetch.flags()))))
                .collect(),
        ))
    }

    fn store_flags(&mut self, uids: &[u32], flag: &str, on: bool) -> Result<(), SyncError> {
        if uids.is_empty() {
            return Ok(());
        }
        let sign = if on { '+' } else { '-' };
        self.session
            .uid_store(uid_set(uids), format!("{sign}FLAGS.SILENT ({flag})"))
            .map_err(protocol("UID STORE"))?;
        Ok(())
    }

    fn move_messages(&mut self, uids: &[u32], to_server_name: &str) -> Result<(), SyncError> {
        if uids.is_empty() {
            return Ok(());
        }
        let set = uid_set(uids);
        let features = self.features()?;
        if features.move_ {
            return self
                .session
                .uid_mv(&set, to_server_name)
                .map_err(protocol("UID MOVE"));
        }
        self.session
            .uid_copy(&set, quoted(to_server_name))
            .map_err(protocol("UID COPY"))?;
        self.delete_messages(uids)
    }

    fn delete_messages(&mut self, uids: &[u32]) -> Result<(), SyncError> {
        if uids.is_empty() {
            return Ok(());
        }
        let set = uid_set(uids);
        self.session
            .uid_store(&set, "+FLAGS.SILENT (\\Deleted)")
            .map_err(protocol("UID STORE"))?;
        if self.features()?.uidplus {
            self.session
                .uid_expunge(&set)
                .map_err(protocol("UID EXPUNGE"))?;
        } else {
            self.session.expunge().map_err(protocol("EXPUNGE"))?;
        }
        Ok(())
    }

    fn search_text(&mut self, words: &[&str]) -> Result<Option<Vec<u32>>, SyncError> {
        if words.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let terms: Vec<String> = words.iter().map(|word| format!("TEXT {}", quoted(word))).collect();
        let found = self
            .session
            .uid_search(format!("CHARSET UTF-8 {}", terms.join(" ")))
            .map_err(protocol("UID SEARCH"))?;
        Ok(Some(found.into_iter().collect()))
    }

    fn create_folder(&mut self, server_name: &str) -> Result<(), SyncError> {
        self.session.create(server_name).map_err(protocol("CREATE"))
    }

    fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), SyncError> {
        self.session.rename(from, to).map_err(protocol("RENAME"))
    }

    fn delete_folder(&mut self, server_name: &str) -> Result<(), SyncError> {
        self.session.delete(server_name).map_err(protocol("DELETE"))
    }

    fn copy_messages(&mut self, uids: &[u32], to_server_name: &str) -> Result<(), SyncError> {
        if uids.is_empty() {
            return Ok(());
        }
        self.session
            .uid_copy(uid_set(uids), quoted(to_server_name))
            .map_err(protocol("UID COPY"))
    }

    fn search_since(&mut self, since: &str) -> Result<Option<Vec<u32>>, SyncError> {
        let found = self
            .session
            .uid_search(format!("SINCE {since}"))
            .map_err(protocol("UID SEARCH"))?;
        Ok(Some(found.into_iter().collect()))
    }

    fn idle_wait(&mut self, slice: Duration) -> Result<IdleEvent, SyncError> {
        if !self.features()?.idle {
            return Ok(IdleEvent::Unsupported);
        }
        use imap::types::UnsolicitedResponse as Said;
        // The wait ends at a new message, an expunge or a flag; anything else the server says in
        // between (a recent count, a status) keeps it waiting. No keep-alive: the caller looks at its
        // own stop signal between two slices.
        let outcome = self
            .session
            .idle()
            .timeout(slice)
            .keepalive(false)
            .wait_while(|response| !matches!(response, Said::Exists(_) | Said::Expunge(_) | Said::Fetch { .. }))
            .map_err(protocol("IDLE"))?;
        Ok(match outcome {
            imap::extensions::idle::WaitOutcome::MailboxChanged => IdleEvent::Changed,
            imap::extensions::idle::WaitOutcome::TimedOut => IdleEvent::Quiet,
        })
    }

    fn append(
        &mut self,
        server_name: &str,
        bytes: &[u8],
        flags: &[&str],
        internal_date: Option<i64>,
    ) -> Result<(), SyncError> {
        // The imap crate writes the name between quotes as it is.
        if server_name.contains(['"', '\\', '\r', '\n']) {
            return Err(SyncError::Protocol(format!(
                "APPEND: the folder name {server_name:?} cannot be sent"
            )));
        }
        let mut command = self.session.append(server_name, bytes);
        command.flags(flags.iter().map(|flag| imap::types::Flag::from(*flag)));
        if let Some(date) = internal_date.and_then(|secs| chrono::DateTime::from_timestamp(secs, 0)) {
            command.internal_date(date.fixed_offset());
        }
        command.finish().map_err(protocol("APPEND"))?;
        Ok(())
    }
}

/// What `SELECT` and `EXAMINE` told.
fn selected_of(mailbox: &imap::types::Mailbox) -> Selected {
    Selected {
        uidvalidity: mailbox.uid_validity.unwrap_or(0),
        uid_next: mailbox.uid_next,
        exists: mailbox.exists,
    }
}

/// The flags a message carries for good: every one but `\Recent`, which is the session's.
fn visible_flags(flags: &[imap::types::Flag<'_>]) -> Vec<String> {
    flags
        .iter()
        .filter(|flag| !matches!(flag, imap::types::Flag::Recent))
        .map(|flag| flag.to_string())
        .collect()
}

/// A mailbox name as an IMAP quoted string.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}
