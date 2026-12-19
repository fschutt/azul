//! The ssh-agent protocol (draft-ietf-sshm-ssh-agent), the part AzWorkspace's own agent speaks:
//! the frames, the requests it answers (the list of keys, a signature, the `session-bind` and
//! `query` extensions) and the ones it refuses (a client may not add, remove or lock keys: only the
//! app manages the keys).
//!
//! Pure bytes in, bytes out: no socket, no key. What a signature is for is read from the data to
//! sign: a user sign-in (the session id it belongs to and the user name), a file signature
//! (`SSHSIG` with its namespace, as `git` asks for), or something unknown.

/// A message longer than this is refused, as OpenSSH's agent refuses it.
pub const MAX_MESSAGE: usize = 256 * 1024;
/// Keys listed in one answer at most.
pub const MAX_IDENTITIES: usize = 1024;
/// Bindings one connection remembers at most (one per hop of a forwarded agent).
pub const MAX_BINDS: usize = 16;

pub const FAILURE: u8 = 5;
pub const SUCCESS: u8 = 6;
pub const REQUEST_IDENTITIES: u8 = 11;
pub const IDENTITIES_ANSWER: u8 = 12;
pub const SIGN_REQUEST: u8 = 13;
pub const SIGN_RESPONSE: u8 = 14;
pub const EXTENSION: u8 = 27;
pub const EXTENSION_FAILURE: u8 = 28;

/// The extension by which OpenSSH 8.9 and newer tell the agent which host a session is with.
pub const SESSION_BIND: &str = "session-bind@openssh.com";
/// The extension that asks which extensions the agent knows.
pub const QUERY: &str = "query";

/// A request of a client, read from one frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// The public keys the agent offers.
    Identities,
    /// A signature with the key `key` (its public blob) over `data`.
    Sign { key: Vec<u8>, data: Vec<u8>, flags: u32 },
    /// The host key of a session and its signature over the session id.
    Bind(Bind),
    /// The list of extensions.
    Query,
    /// An extension the agent does not know.
    UnknownExtension(String),
    /// Add, remove, lock, unlock or a smartcard: refused, only the app manages the keys.
    Refused(u8),
    /// A message type the protocol does not have.
    Unknown(u8),
}

/// A `session-bind@openssh.com`: the host key, the session id (the exchange hash), the host's
/// signature over the session id, and whether the binding is for a forwarded agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bind {
    pub host_key: Vec<u8>,
    pub session_id: Vec<u8>,
    pub signature: Vec<u8>,
    pub forwarding: bool,
}

/// Why a frame could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// The length says more than [`MAX_MESSAGE`] or zero.
    TooLong,
    /// The body ends inside a field.
    Short,
}

/// Reads the bytes of an SSH message: `uint32`, `string`, `bool`.
pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { rest: bytes }
    }

    pub fn u8(&mut self) -> Option<u8> {
        let (&first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(first)
    }

    pub fn u32(&mut self) -> Option<u32> {
        let head = self.rest.get(..4)?;
        let value = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        self.rest = self.rest.get(4..)?;
        Some(value)
    }

    pub fn string(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.u32()?).ok()?;
        let value = self.rest.get(..len)?;
        self.rest = self.rest.get(len..)?;
        Some(value)
    }

    pub fn bool(&mut self) -> Option<bool> {
        self.u8().map(|b| b != 0)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }
}

/// Appends an SSH `string`.
pub fn put_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// The length of the next frame from its 4 bytes of length, or the error that closes the
/// connection.
///
/// # Errors
///
/// [`FrameError::TooLong`] for zero or more than [`MAX_MESSAGE`].
pub fn frame_len(head: [u8; 4]) -> Result<usize, FrameError> {
    let len = usize::try_from(u32::from_be_bytes(head)).map_err(|_| FrameError::TooLong)?;
    if len == 0 || len > MAX_MESSAGE {
        return Err(FrameError::TooLong);
    }
    Ok(len)
}

/// Reads the request in the body of a frame (the bytes after the length).
///
/// # Errors
///
/// [`FrameError::Short`] when a field runs past the end.
pub fn parse(body: &[u8]) -> Result<Request, FrameError> {
    let mut r = Reader::new(body);
    let kind = r.u8().ok_or(FrameError::Short)?;
    Ok(match kind {
        REQUEST_IDENTITIES => Request::Identities,
        SIGN_REQUEST => {
            let key = r.string().ok_or(FrameError::Short)?.to_vec();
            let data = r.string().ok_or(FrameError::Short)?.to_vec();
            let flags = r.u32().ok_or(FrameError::Short)?;
            Request::Sign { key, data, flags }
        }
        EXTENSION => {
            let name = String::from_utf8_lossy(r.string().ok_or(FrameError::Short)?).into_owned();
            match name.as_str() {
                SESSION_BIND => {
                    let host_key = r.string().ok_or(FrameError::Short)?.to_vec();
                    let session_id = r.string().ok_or(FrameError::Short)?.to_vec();
                    let signature = r.string().ok_or(FrameError::Short)?.to_vec();
                    let forwarding = r.bool().ok_or(FrameError::Short)?;
                    Request::Bind(Bind { host_key, session_id, signature, forwarding })
                }
                QUERY => Request::Query,
                _ => Request::UnknownExtension(name),
            }
        }
        // add, remove, remove all, smartcard add/remove, lock, unlock, add constrained
        17..=26 => Request::Refused(kind),
        other => Request::Unknown(other),
    })
}

/// A whole frame: the length and the body.
#[must_use]
pub fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 4);
    put_string(&mut out, body);
    out
}

/// `SSH_AGENT_FAILURE`.
#[must_use]
pub fn failure() -> Vec<u8> {
    frame(&[FAILURE])
}

/// `SSH_AGENT_SUCCESS`.
#[must_use]
pub fn success() -> Vec<u8> {
    frame(&[SUCCESS])
}

/// The answer to an extension the agent does not know.
#[must_use]
pub fn extension_failure() -> Vec<u8> {
    frame(&[EXTENSION_FAILURE])
}

/// The answer to `query`: success and the names of the extensions.
#[must_use]
pub fn query_answer() -> Vec<u8> {
    let mut body = vec![SUCCESS];
    put_string(&mut body, QUERY.as_bytes());
    put_string(&mut body, SESSION_BIND.as_bytes());
    frame(&body)
}

/// The list of keys: each public blob with its comment. Capped at [`MAX_IDENTITIES`].
#[must_use]
pub fn identities_answer(keys: &[(Vec<u8>, String)]) -> Vec<u8> {
    let keys = keys.get(..keys.len().min(MAX_IDENTITIES)).unwrap_or_default();
    let mut body = vec![IDENTITIES_ANSWER];
    body.extend_from_slice(&u32::try_from(keys.len()).unwrap_or(0).to_be_bytes());
    for (blob, comment) in keys {
        put_string(&mut body, blob);
        put_string(&mut body, comment.as_bytes());
    }
    frame(&body)
}

/// A signature (the SSH encoding: the algorithm name and the signature bytes).
#[must_use]
pub fn sign_answer(signature: &[u8]) -> Vec<u8> {
    let mut body = vec![SIGN_RESPONSE];
    put_string(&mut body, signature);
    frame(&body)
}

/// What a signature is asked for, as read from the data to sign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A sign-in (`SSH_MSG_USERAUTH_REQUEST`, method `publickey`) in the session `session_id` as
    /// `user`, with the key blob the request names.
    SignIn { session_id: Vec<u8>, user: String, key: Vec<u8> },
    /// A file signature (`ssh-keygen -Y sign`, which git uses) in `namespace`.
    File { namespace: String },
    /// Data of no known shape.
    Unknown,
}

const USERAUTH_REQUEST: u8 = 50;
const SSHSIG_MAGIC: &[u8] = b"SSHSIG";
/// Longest user name or namespace kept for showing.
const MAX_NAME: usize = 256;

fn short_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes.get(..bytes.len().min(MAX_NAME)).unwrap_or_default());
    text.chars().filter(|c| !c.is_control()).collect()
}

/// Reads what the data of a sign request is for.
#[must_use]
pub fn purpose(data: &[u8]) -> Purpose {
    if let Some(rest) = data.strip_prefix(SSHSIG_MAGIC) {
        let mut r = Reader::new(rest);
        return match r.string() {
            Some(namespace) => Purpose::File { namespace: short_text(namespace) },
            None => Purpose::Unknown,
        };
    }
    let mut r = Reader::new(data);
    let sign_in = (|| {
        let session_id = r.string()?.to_vec();
        if r.u8()? != USERAUTH_REQUEST {
            return None;
        }
        let user = short_text(r.string()?);
        let _service = r.string()?;
        if r.string()? != b"publickey" {
            return None;
        }
        if !r.bool()? {
            return None;
        }
        let _algorithm = r.string()?;
        let key = r.string()?.to_vec();
        Some(Purpose::SignIn { session_id, user, key })
    })();
    sign_in.unwrap_or(Purpose::Unknown)
}

/// The host a sign request goes to, as far as the agent can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// A sign-in in a session whose host key was bound and checked: the host key blob, the user,
    /// and whether the session came through a forwarded agent (another hop).
    Host { host_key: Vec<u8>, user: String, forwarded: bool },
    /// A file signature in a namespace (`git`, `file`).
    File { namespace: String },
    /// No binding for the session (an old client, or a client that is not OpenSSH), or data of
    /// no known shape.
    Unknown,
}

/// The bindings one connection got, checked: only a binding whose signature verified is kept.
#[derive(Clone, Debug, Default)]
pub struct Bindings {
    binds: Vec<Bind>,
}

impl Bindings {
    /// Keeps a checked binding. More than [`MAX_BINDS`] fails, as OpenSSH fails.
    pub fn push(&mut self, bind: Bind) -> bool {
        if self.binds.len() >= MAX_BINDS {
            return false;
        }
        self.binds.push(bind);
        true
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.binds.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.binds.is_empty()
    }

    /// Where a sign request goes: for a sign-in, the last binding of the connection when its
    /// session id is the one the data names. A sign-in for another session than the last bound
    /// one is `Unknown` (it may be replayed from elsewhere). Any earlier binding marked as
    /// forwarding makes the destination `forwarded`.
    #[must_use]
    pub fn destination(&self, purpose: &Purpose) -> Destination {
        match purpose {
            Purpose::File { namespace } => Destination::File { namespace: namespace.clone() },
            Purpose::Unknown => Destination::Unknown,
            Purpose::SignIn { session_id, user, .. } => match self.binds.last() {
                Some(last) if &last.session_id == session_id => Destination::Host {
                    host_key: last.host_key.clone(),
                    user: user.clone(),
                    forwarded: self.binds.iter().any(|b| b.forwarding),
                },
                _ => Destination::Unknown,
            },
        }
    }
}

#[cfg(test)]
#[path = "ssh_agent_proto_test.rs"]
mod ssh_agent_proto_test;
