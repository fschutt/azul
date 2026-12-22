//! The files only the operator opens: the secrets repo's and the servers' daily exports of the control
//! database, sealed to the operator's identities.
//!
//! An identity is a strong box key ([`crate::keys::BoxKey`]: P-384 with ML-KEM-1024), its public
//! half a text that starts with `s3:`. Before 2026-12-22 it was an age X25519 identity (`age1...`).
//! While one person of a repo still has only an age key, its files stay age files, which everybody
//! opens; once every recipient names a strong key they are written in the form below. A line of the
//! recipients names one person: the strong key, the age key, or during the change both.
//!
//! ```text
//! file     = header || nonce[16] || STREAM(HKDF-SHA256(ikm = file key, salt = nonce, info))
//! header   = "azlin-sealed/1\n"
//!            for each recipient: "-> s3 " b64(suite 3 envelope of the file key) "\n"
//!            "---\n"
//! file key = 32 random bytes
//! info     = "azlin-sealed/1 payload" || SHA-256(header)
//! STREAM   = age's payload stream ([`crate::age`]): 64 KiB chunks of ChaCha20-Poly1305
//! ```
//! The key of the payload depends on the whole header: a file whose recipients somebody changed
//! does not open. A file says nothing about who sealed it, as an age file did not: what is read from
//! one is checked by whoever reads it.

use crate::age::{self, AgeError, NONCE};
use crate::keys::{self, BoxKey, KeyError};

/// The first line of a sealed file.
pub const MAGIC: &str = "azlin-sealed/1\n";
/// The most recipients one file has.
pub const MAX_RECIPIENTS: usize = 32;
/// The most bytes a header has: [`MAX_RECIPIENTS`] envelopes and their marks.
const MAX_HEADER: usize = MAX_RECIPIENTS * 4096;
/// What the envelope of a file key is bound to.
const CONTEXT: &[u8] = b"azlin sealed file v1";
const INFO: &[u8] = b"azlin-sealed/1 payload";
const STANZA: &str = "-> s3 ";
const END: &str = "---\n";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FileError {
    #[error("{0}")]
    Age(#[from] AgeError),
    #[error("{0:?} is no recipient: {1}")]
    Recipient(String, String),
    #[error("{newer} has no age key and {older} has no strong one yet: `azctl secrets rotate identity` on every computer of this repo first")]
    Mixed { newer: String, older: String },
    #[error("more than {MAX_RECIPIENTS} recipients")]
    Many,
    #[error("no recipient to seal to")]
    None,
    #[error("the file is damaged or no sealed file")]
    Malformed,
    #[error("the file is not sealed to this identity")]
    NotYours,
}

/// Who a file is sealed to: every one of them in one form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recipients {
    /// The 32 bytes of each age key ([`age::parse_recipient`]).
    Age(Vec<[u8; 32]>),
    /// The strong public keys.
    Strong(Vec<String>),
}

/// The first characters of a key, to name it in a sentence.
fn short(key: &str) -> String {
    key.chars().take(24).collect()
}

impl Recipients {
    /// The recipients of `lines` (one person each, its keys separated by spaces); a line that is
    /// empty or a comment is none. The first that does not read is the error.
    pub fn parse<'a>(lines: impl Iterator<Item = &'a str>) -> Result<Recipients, FileError> {
        let (mut old, mut strong) = (Vec::new(), Vec::new());
        // the persons with one form alone
        let (mut only_old, mut only_strong) = (None, None);
        for line in lines.map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (mut has_old, mut has_strong) = (false, false);
            for key in line.split_whitespace() {
                if keys::is_strong(key) {
                    keys::check_strong(key)
                        .map_err(|e| FileError::Recipient(short(key), e.to_string()))?;
                    has_strong = true;
                    if !strong.iter().any(|k| k == key) {
                        strong.push(key.to_string());
                    }
                } else {
                    let k = age::parse_recipient(key)?;
                    has_old = true;
                    if !old.contains(&k) {
                        old.push(k);
                    }
                }
            }
            if !has_strong {
                only_old.get_or_insert_with(|| short(line));
            }
            if !has_old {
                only_strong.get_or_insert_with(|| short(line));
            }
        }
        if old.len().max(strong.len()) > MAX_RECIPIENTS {
            return Err(FileError::Many);
        }
        match (only_old, only_strong) {
            (Some(older), Some(newer)) => Err(FileError::Mixed { newer, older }),
            (Some(_), None) => Ok(Recipients::Age(old)),
            (None, _) => Ok(Recipients::Strong(strong)),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Recipients::Age(k) => k.len(),
            Recipients::Strong(k) => k.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A short name of the set, order and repeats aside: the first 8 hex digits of the SHA-256 of
    /// its sorted keys.
    pub fn digest(&self) -> String {
        let mut all: Vec<&[u8]> = match self {
            Recipients::Age(k) => k.iter().map(|k| &k[..]).collect(),
            Recipients::Strong(k) => k.iter().map(|k| k.as_bytes()).collect(),
        };
        all.sort_unstable();
        all.dedup();
        crate::hex(&crate::sha256(&all.concat()))
            .chars()
            .take(8)
            .collect()
    }

    /// `plain` sealed to all of them: a sealed file, or a binary age file while they are age keys.
    pub fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, FileError> {
        match self {
            Recipients::Age(k) => Ok(age::encrypt(k, plain)?),
            Recipients::Strong(k) => seal(k, plain),
        }
    }
}

/// Whether `data` starts as a sealed file does.
pub fn is_sealed_file(data: &[u8]) -> bool {
    data.starts_with(MAGIC.as_bytes())
}

fn payload_key(file_key: &[u8], nonce: &[u8; NONCE], header: &[u8]) -> [u8; 32] {
    let info = [INFO, &crate::sha256(header)[..]].concat();
    age::payload_key(file_key, nonce, &info)
}

fn seal(recipients: &[String], plain: &[u8]) -> Result<Vec<u8>, FileError> {
    if recipients.is_empty() {
        return Err(FileError::None);
    }
    if recipients.len() > MAX_RECIPIENTS {
        return Err(FileError::Many);
    }
    let mut file_key = zeroize::Zeroizing::new([0u8; 32]);
    crate::random_bytes(&mut file_key[..]);
    let mut nonce = [0u8; NONCE];
    crate::random_bytes(&mut nonce);
    let mut header = String::from(MAGIC);
    for r in recipients {
        let envelope = keys::seal_strong(r, CONTEXT, &file_key[..])
            .map_err(|e| FileError::Recipient(short(r), e.to_string()))?;
        header.push_str(&format!("{STANZA}{}\n", crate::b64(&envelope)));
    }
    header.push_str(END);
    let mut out = header.into_bytes();
    let key = payload_key(&file_key[..], &nonce, &out);
    out.extend_from_slice(&nonce);
    age::stream_seal(&key, &mut &plain[..], &mut out)?;
    Ok(out)
}

/// Opens a sealed file with one of its recipients' identities.
pub fn open(identity: &BoxKey, data: &[u8]) -> Result<Vec<u8>, FileError> {
    if !is_sealed_file(data) {
        return Err(FileError::Malformed);
    }
    let head = data.get(..data.len().min(MAX_HEADER)).unwrap_or(data);
    let mut at = MAGIC.len();
    let mut file_key = None;
    let mut stanzas = 0;
    loop {
        let rest = head.get(at..).ok_or(FileError::Malformed)?;
        if rest.starts_with(END.as_bytes()) {
            at += END.len();
            break;
        }
        let end = rest
            .iter()
            .position(|b| *b == b'\n')
            .ok_or(FileError::Malformed)?;
        let line = rest
            .get(..end)
            .and_then(|l| std::str::from_utf8(l).ok())
            .and_then(|l| l.strip_prefix(STANZA))
            .ok_or(FileError::Malformed)?;
        stanzas += 1;
        if stanzas > MAX_RECIPIENTS {
            return Err(FileError::Malformed);
        }
        if file_key.is_none() {
            let envelope = crate::b64_decode(line).ok_or(FileError::Malformed)?;
            match identity.open_strong(CONTEXT, &envelope) {
                Ok(k) => file_key = Some(k),
                // another recipient's
                Err(KeyError::Unseal) => {}
                Err(_) => return Err(FileError::NotYours),
            }
        }
        at += end + 1;
    }
    let file_key = file_key.ok_or(FileError::NotYours)?;
    if file_key.len() != 32 {
        return Err(FileError::Malformed);
    }
    let header = data.get(..at).ok_or(FileError::Malformed)?;
    let rest = data.get(at..).ok_or(FileError::Malformed)?;
    let (nonce, mut body) = rest
        .split_first_chunk::<NONCE>()
        .ok_or(FileError::Malformed)?;
    let key = payload_key(&file_key, nonce, header);
    let mut plain = Vec::new();
    age::stream_open(&key, &mut body, &mut plain)?;
    Ok(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGE: &str = "age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p";

    fn parse(lines: &[&str]) -> Result<Recipients, FileError> {
        Recipients::parse(lines.iter().copied())
    }

    #[test]
    fn every_recipient_opens_the_file_and_nobody_else_does() {
        let ids: Vec<BoxKey> = (0..3).map(|_| BoxKey::generate()).collect();
        let lines: Vec<String> = ids.iter().map(BoxKey::public_b64).collect();
        let to = Recipients::parse(lines.iter().map(String::as_str)).unwrap();
        for plain in [&b""[..], b"token: \"x\"\n", &vec![7u8; age::CHUNK * 2 + 1]] {
            let file = to.seal(plain).unwrap();
            assert!(is_sealed_file(&file));
            for id in &ids {
                assert_eq!(open(id, &file).unwrap(), plain);
            }
            for other in [BoxKey::generate(), BoxKey::generate_x25519()] {
                assert_eq!(open(&other, &file), Err(FileError::NotYours));
            }
            assert_ne!(to.seal(plain).unwrap(), file, "a new key for every file");
        }
    }

    /// Somebody who can write into the repo or the copy: a recipient taken out or added, a header
    /// of another file, a byte changed anywhere, a file cut short.
    #[test]
    fn a_changed_file_does_not_open() {
        let (a, b) = (BoxKey::generate(), BoxKey::generate());
        let both = parse(&[&a.public_b64(), &b.public_b64()]).unwrap();
        let alone = parse(&[&a.public_b64()]).unwrap();
        let file = both.seal(b"secret").unwrap();
        let end = |f: &[u8]| {
            let t = String::from_utf8_lossy(f);
            t.find(END).unwrap() + END.len()
        };
        let at = end(&file);
        // the second recipient's line taken out
        let first = file[MAGIC.len()..]
            .iter()
            .position(|c| *c == b'\n')
            .unwrap();
        let cut = [
            &file[..=MAGIC.len() + first],
            END.as_bytes(),
            &file[at..],
        ]
        .concat();
        assert!(open(&a, &cut).is_err());
        // the header of another file in front of this one's payload
        let other = alone.seal(b"other").unwrap();
        let mixed = [&other[..end(&other)], &file[at..]].concat();
        assert!(open(&a, &mixed).is_err());
        for i in [0, MAGIC.len() + 1, MAGIC.len() + 40, at - 2, at, at + 17, file.len() - 1] {
            let mut bent = file.clone();
            bent[i] ^= 1;
            assert!(open(&a, &bent).is_err(), "{i}");
        }
        for n in [0, MAGIC.len(), at - 1, at, at + NONCE, file.len() - 1] {
            assert!(open(&a, &file[..n]).is_err(), "{n}");
        }
        assert!(open(&a, &[&file[..], b"x"].concat()).is_err());
        // a header without an end is read to its limit and no further
        let endless = [MAGIC.as_bytes(), &vec![b'a'; MAX_HEADER * 2]].concat();
        assert_eq!(open(&a, &endless), Err(FileError::Malformed));
    }

    #[test]
    fn the_files_change_form_when_the_last_person_has_a_strong_key() {
        let (a, b) = (BoxKey::generate().public_b64(), BoxKey::generate().public_b64());
        let old = age::parse_recipient(AGE).unwrap();
        assert_eq!(parse(&[AGE]).unwrap(), Recipients::Age(vec![old]));
        // one person changed, the other did not: still age, to both of their age keys
        let second = "age1lggyhqrw2nlhcxprm67z43rta597azn8gknawjehu9d9dl0jq3yqqvfafg";
        let changed = format!("{AGE} {a}");
        let Recipients::Age(k) = parse(&["# the owner", &changed, "", second]).unwrap() else {
            panic!("an age file while one key is only age");
        };
        assert_eq!(k.len(), 2);
        assert!(parse(&[&changed]).unwrap() == Recipients::Strong(vec![a.clone()]));
        assert_eq!(
            parse(&[&changed, &b, &b]).unwrap(),
            Recipients::Strong(vec![a.clone(), b.clone()])
        );
        // somebody new without an age key beside somebody without a strong one: no file would open
        // for both, so nothing is written
        let e = parse(&[AGE, &b]).unwrap_err();
        assert!(matches!(e, FileError::Mixed { .. }), "{e}");
        assert!(parse(&["s3:AAAA"]).is_err());
        assert!(parse(&["nobody"]).is_err());
        assert!(parse(&[]).unwrap().is_empty());
        assert_eq!(parse(&[]).unwrap().seal(b"x"), Err(FileError::None));
        let many: Vec<String> = (0..=MAX_RECIPIENTS)
            .map(|_| BoxKey::generate().public_b64())
            .collect();
        assert_eq!(
            Recipients::parse(many.iter().map(String::as_str)),
            Err(FileError::Many)
        );
    }

    #[test]
    fn a_sets_name_does_not_depend_on_the_order() {
        let (a, b) = (BoxKey::generate().public_b64(), BoxKey::generate().public_b64());
        let ab = parse(&[&a, &b]).unwrap().digest();
        assert_eq!(parse(&[&b, &a, &b]).unwrap().digest(), ab);
        assert_ne!(parse(&[&a]).unwrap().digest(), ab);
        assert_eq!(ab.len(), 8);
    }
}
