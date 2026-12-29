//! The signer of the cache as a process of its own, behind a unix socket.
//!
//! The process that holds the cache signing key (`azci cache pool-key --serve`) reads the key once and answers requests on a socket.
//! The azci process that needs a signature sends the entry and gets it back signed; the key stays in the signer. The folder of the
//! socket has mode 0700 (or a group that holds the azci user only), the socket file mode 0600, and a job (jailed, or another user)
//! reaches neither.
//!
//! One request per connection: a line `VERB LENGTH`, then LENGTH bytes. The verbs are `entry` (the body is the key, a line break, the
//! entry as JSON; the answer is the signed entry as JSON), `step` (the body is the text of a step entry; the answer is the signature in
//! hex), `id` (the key id) and `public` (the public keys in hex, for the list of keys a reader believes). The release key and the pool list are no verb: the signer holds no key that signs them. A body over [`MOST_REQUEST`] bytes, an
//! unknown verb or a line that is no request is answered with one line `err WHY` and the connection ends.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

use crate::{
    cache::Entry,
    cache_trust::{self, Signing, DOMAIN_STEP},
};

/// The most bytes a request body has.
pub const MOST_REQUEST: usize = 1 << 20;
/// The longest request line (a verb, a space and a number).
const MOST_LINE: usize = 32;

/// Reads one line of at most [`MOST_LINE`] bytes, without the line break.
fn read_line(input: &mut dyn Read) -> Result<String, String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        input.read_exact(&mut byte).map_err(|e| format!("the request ends early ({e})"))?;
        if byte[0] == b'\n' {
            break;
        }
        if line.len() >= MOST_LINE {
            return Err(format!("a request line is longer than {MOST_LINE} bytes"));
        }
        line.push(byte[0]);
    }
    String::from_utf8(line).map_err(|_| "a request line holds bytes that are no text".to_string())
}

fn refusal(why: &str) -> Vec<u8> {
    let one_line: String = why.chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
    format!("err {one_line}\n").into_bytes()
}

/// Answers one request read from `stream` with `signing`; the answer is written to `stream`. Returns the error line it sent, if any.
pub fn serve_one(signing: &Signing, stream: &mut (impl Read + Write)) -> Option<String> {
    let reply = match answer(signing, stream) {
        Ok(body) => {
            let mut out = format!("ok {}\n", body.len()).into_bytes();
            out.extend_from_slice(&body);
            out
        }
        Err(why) => refusal(&why),
    };
    let failed = reply.starts_with(b"err ").then(|| String::from_utf8_lossy(&reply[4..]).trim_end().to_string());
    let _ = stream.write_all(&reply);
    if failed.is_some() {
        drain(stream);
    }
    failed
}

/// Reads what the client still sends after a refusal, up to a limit, so that closing the connection leaves nothing unread (an unread byte
/// turns the close into a reset, and the client would lose the refusal line). The signer goes on with the next connection.
fn drain(stream: &mut impl Read) {
    let mut left = 2 * MOST_REQUEST;
    let mut chunk = [0u8; 8192];
    while left > 0 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => left = left.saturating_sub(n),
        }
    }
}

fn answer(signing: &Signing, stream: &mut dyn Read) -> Result<Vec<u8>, String> {
    let line = read_line(stream)?;
    let (verb, length) = line.split_once(' ').ok_or("a request is a verb and a length")?;
    let length: usize = length.parse().map_err(|_| "the length of a request is a number".to_string())?;
    if length > MOST_REQUEST {
        return Err(format!("a request of {length} bytes is refused (at most {MOST_REQUEST})"));
    }
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).map_err(|e| format!("the body ends early ({e})"))?;
    match verb {
        "entry" => {
            let text = String::from_utf8(body).map_err(|_| "the entry is no text".to_string())?;
            let (key, json) = text.split_once('\n').ok_or("an entry request is the key, a line break and the entry")?;
            let entry = Entry::parse(json)?;
            let signed = cache_trust::sign_entry(signing, key, &entry)?;
            Ok(signed.to_json().into_bytes())
        }
        "step" => cache_trust::sign_bytes(signing, DOMAIN_STEP, &body).map(String::into_bytes),
        "id" => Ok(signing.key_id().as_bytes().to_vec()),
        "public" => Ok(signing.public_hex().into_bytes()),
        other => Err(format!("{other}: a verb of the signer is entry, step, id or public")),
    }
}

/// Who may ask the signer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Askers {
    /// The user that it runs as.
    SameUser,
    /// The group of the folder of the socket: the azci that runs the jobs is another user then, and cannot read the key.
    Group,
}

/// Whether a folder that the system made for the signer (`RuntimeDirectory=` of its unit) is closed to everybody but its group.
#[cfg(unix)]
fn folder_for_a_group(folder: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let there = std::fs::metadata(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if there.uid() != crate::service::user_id() {
        return Err(format!("{}: the folder of the socket belongs to another user", folder.display()));
    }
    if there.mode() & 0o027 != 0 {
        return Err(format!("{}: mode {:o}; the folder of the socket is written by the signer alone and closed to others: 750", folder.display(), there.mode() & 0o777));
    }
    Ok(())
}

/// The signer that serves at `socket` until the process ends. For its own user the folder of the socket is made with mode 0700 and the socket file
/// gets mode 0600 before the first request is read; for a group the folder is there already, and the file gets 0660. An older socket file of the
/// same name is replaced.
#[cfg(unix)]
pub fn serve(socket: &Path, signing: &Signing, askers: Askers) -> Result<(), String> {
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};
    if let Some(folder) = socket.parent() {
        match askers {
            Askers::SameUser => crate::private::make_folder(folder).map_err(|e| format!("{}: {e}", folder.display()))?,
            Askers::Group => folder_for_a_group(folder)?,
        }
    }
    let mode = match askers {
        Askers::SameUser => 0o600,
        Askers::Group => 0o660,
    };
    if std::fs::symlink_metadata(socket).is_ok() {
        std::fs::remove_file(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    }
    let listener = UnixListener::bind(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(mode)).map_err(|e| format!("{}: {e}", socket.display()))?;
    crate::landlock::keep_memory_private();
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(10)));
        if let Some(line) = serve_one(signing, &mut stream) {
            eprintln!("AzCI: signer: refused a request: {line}");
        }
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn serve(_socket: &Path, _signing: &Signing, _askers: Askers) -> Result<(), String> {
    Err("the signer needs unix sockets".to_string())
}

/// The client: asks the signer at `socket`.
#[derive(Clone, Debug)]
pub struct Remote {
    socket: PathBuf,
}

impl Remote {
    pub fn new(socket: PathBuf) -> Remote {
        Remote { socket }
    }

    #[cfg(unix)]
    fn request(&self, verb: &str, body: &[u8]) -> Result<Vec<u8>, String> {
        use std::os::unix::net::UnixStream;
        if body.len() > MOST_REQUEST {
            return Err(format!("a request of {} bytes is over the limit of the signer ({MOST_REQUEST})", body.len()));
        }
        let mut stream = UnixStream::connect(&self.socket).map_err(|e| format!("the signer at {}: {e}", self.socket.display()))?;
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(30)));
        stream.write_all(format!("{verb} {}\n", body.len()).as_bytes()).map_err(|e| format!("the signer: {e}"))?;
        stream.write_all(body).map_err(|e| format!("the signer: {e}"))?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            stream.read_exact(&mut byte).map_err(|e| format!("the signer ended the answer early ({e})"))?;
            if byte[0] == b'\n' {
                break;
            }
            if head.len() > 512 {
                return Err("the answer of the signer has a line that is too long".to_string());
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).to_string();
        if let Some(why) = head.strip_prefix("err ") {
            return Err(format!("the signer refused: {why}"));
        }
        let length: usize = head.strip_prefix("ok ").and_then(|n| n.parse().ok()).ok_or("the answer of the signer is ok or err")?;
        if length > MOST_REQUEST {
            return Err(format!("an answer of {length} bytes is refused (at most {MOST_REQUEST})"));
        }
        let mut out = vec![0u8; length];
        stream.read_exact(&mut out).map_err(|e| format!("the signer ended the answer early ({e})"))?;
        Ok(out)
    }

    #[cfg(not(unix))]
    fn request(&self, _verb: &str, _body: &[u8]) -> Result<Vec<u8>, String> {
        Err("the signer needs unix sockets".to_string())
    }

    /// The entry signed for `key` by the signer.
    pub fn sign_entry(&self, key: &str, entry: &Entry) -> Result<Entry, String> {
        let body = format!("{key}\n{}", entry.to_json());
        let answer = self.request("entry", body.as_bytes())?;
        Entry::parse(&String::from_utf8(answer).map_err(|_| "the signer answered with bytes that are no text".to_string())?)
    }

    /// The key id of the signer.
    pub fn key_id(&self) -> Result<String, String> {
        String::from_utf8(self.request("id", b"")?).map_err(|_| "the signer answered with bytes that are no text".to_string())
    }

    /// The public keys of the signer.
    pub fn public_keys(&self) -> Result<azul_crypto::sig::VerifyKeys, String> {
        let hex = String::from_utf8(self.request("public", b"")?).map_err(|_| "the signer answered with bytes that are no text".to_string())?;
        cache_trust::release_key_from(Some(hex.trim())).map_err(|why| format!("the public keys of the signer: {why}"))
    }

    /// The signature (hex) the signer makes over the text of an entry of the step cache.
    pub fn sign_step(&self, text: &[u8]) -> Result<String, String> {
        String::from_utf8(self.request("step", text)?).map_err(|_| "the signer answered with bytes that are no text".to_string())
    }
}

/// Where the signer listens: the file named by `AZCI_CACHE_SIGNER_SOCKET`; `None` when no signer is set up (the key file is read here).
pub fn socket_path(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    get("AZCI_CACHE_SIGNER_SOCKET").filter(|v| !v.is_empty()).map(PathBuf::from)
}

#[cfg(all(test, unix))]
#[path = "cache_signer_test.rs"]
mod tests;
