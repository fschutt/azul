//! Realistic bounds for every kind of input and output of the forge layer. A value past its bound
//! is capped with a [`Note`] that says so; nothing here crashes on a long or a large input.

/// Accounts one person keeps. A dozen is a lot; 64 leaves room.
pub const MAX_ACCOUNTS: usize = 64;
/// Pin rules (`github.com/acme/* -> account`).
pub const MAX_PINS: usize = 256;
/// Remembered "this account worked for this repository" results.
pub const MAX_PROBES: usize = 1024;
/// Organisations or groups cached per account.
pub const MAX_ORGS: usize = 500;
/// A host name (DNS: 253).
pub const MAX_HOST_LEN: usize = 253;
/// A login (GitHub: 39, GitLab: 255).
pub const MAX_LOGIN_LEN: usize = 255;
/// A URL we build or accept from a `Link` header.
pub const MAX_URL_LEN: usize = 2048;
/// A glob pattern of a pin.
pub const MAX_PATTERN_LEN: usize = 512;
/// A path segment count of a repository path (GitLab subgroups nest; 20 is deeper than any real one).
pub const MAX_PATH_SEGMENTS: usize = 20;
/// Pages one list is followed for in one go (100 pages of 100 items).
pub const MAX_PAGES: usize = 100;
/// A document answer (JSON): 16 MiB.
pub const MAX_REPLY_BYTES: usize = 16 * 1024 * 1024;
/// What a child process may print on stdout before it is stopped.
pub const MAX_CLI_STDOUT: usize = 16 * 1024 * 1024;
/// What of a child's stderr is kept.
pub const MAX_CLI_STDERR: usize = 8 * 1024;
/// The longest a child process may run for one call, in seconds.
pub const CLI_TIMEOUT_SECS: u64 = 60;
/// A message a host sent, kept for a diagnostic.
pub const MAX_MESSAGE_LEN: usize = 300;
/// Header lines read from one answer.
pub const MAX_HEADERS: usize = 200;
/// A comment or issue body kept in the model (1 MiB).
pub const MAX_BODY_LEN: usize = 1024 * 1024;
/// A name inside a record (a tag, a file name, an identity id).
pub const MAX_NAME_IN_RECORD: usize = 1024;
/// A title.
pub const MAX_TITLE_LEN: usize = 1024;
/// One signature. ML-DSA-87 signs in 4,627 bytes and SLH-DSA-SHAKE-256s in 29,792; the cap leaves
/// room for a later set. Nothing in a record is a fixed-size array.
pub const MAX_SIGNATURE_BYTES: usize = 128 * 1024;
/// One public key (ML-DSA-87: 2,592 bytes).
pub const MAX_KEY_BYTES: usize = 128 * 1024;
/// A key id (the hex of 16 bytes today; room for a longer id).
pub const MAX_KEY_ID_LEN: usize = 256;
/// A digest (SHA-384: 48; the longest registered: 64).
pub const MAX_DIGEST_BYTES: usize = 1024;

// The caps stay above the largest known sizes. A later change that lowers one fails the build.
const _: () = assert!(MAX_SIGNATURE_BYTES >= 29_792);
const _: () = assert!(MAX_KEY_BYTES >= 2_592);
const _: () = assert!(MAX_DIGEST_BYTES >= 64);

/// A cap that was applied: what, the bound, and what was seen. A diagnostic for the UI's
/// "showing the newest 10,000" line; never an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub what: &'static str,
    pub limit: u64,
    pub seen: u64,
}

/// The notes of one operation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notes(pub Vec<Note>);

impl Notes {
    /// Records that `what` was capped at `limit` after `seen`.
    pub fn add(&mut self, what: &'static str, limit: u64, seen: u64) {
        self.0.push(Note { what, limit, seen });
    }

    /// Whether anything was capped.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// `text` cut to at most `max` bytes at a character boundary, and whether it was cut.
#[must_use]
pub fn cap_text(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text.get(..end).unwrap_or_default().to_string(), true)
}
