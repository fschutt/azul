//! A certificate authority for one run of azci.
//!
//! Every connection of a guest ends at a door of azci on this machine (`door.rs` of azci). The door shows a certificate for the name that the
//! guest asked for, signed by an authority that is made when the run begins and is gone when it ends. Its key is in the memory of that one
//! process: it is written to no file, and only the guest is told to trust its certificate.
//!
//! The door takes a classical key exchange too: the connection does not leave this machine, and the programs in a guest have the TLS they were
//! built with. What azci sends on to a host goes through [`crate::ClientTls`], with its rules.

use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::TcpStream,
    sync::{Arc, Mutex, PoisonError},
};

use azul_crypto::{
    compat::{es256_signature_to_der, Es256Key},
    hash::sha256_parts,
    rng::OsRng,
    Rng,
};
use rustls::{
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    ServerConfig, ServerConnection, StreamOwned,
};

/// The longest name a certificate is made for.
const LONGEST_NAME: usize = 253;
/// More names than this are not kept: the certificates of the older ones are made again.
const MOST_NAMES: usize = 512;
/// A guest whose clock is a little behind still takes the certificate.
const BEFORE_S: u64 = 24 * 3600;

static EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
static P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
static ECDSA_WITH_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
static COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
static SUBJECT_KEY: &[u8] = &[0x55, 0x1d, 0x0e];
static KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
static ALTERNATIVE_NAME: &[u8] = &[0x55, 0x1d, 0x11];
static BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
static AUTHORITY_KEY: &[u8] = &[0x55, 0x1d, 0x23];
static EXTENDED_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
static SERVER_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];

/// The authority of one run, and the one key that its door shows for every name.
pub struct RunCa {
    key: Es256Key,
    door: Es256Key,
    certificate: Vec<u8>,
    subject: String,
    until: u64,
    from: u64,
    made: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

/// The connection of a guest, as the door reads and writes it.
pub struct Inside(StreamOwned<ServerConnection, TcpStream>);

impl Inside {
    /// Ends the handshake.
    ///
    /// # Errors
    ///
    /// What the program of the guest said against the certificate; empty when it only went away.
    pub fn shake(&mut self) -> Result<(), String> {
        while self.0.conn.is_handshaking() {
            if let Err(why) = self.0.conn.complete_io(&mut self.0.sock) {
                return Err(if why.get_ref().is_some_and(|inner| inner.is::<rustls::Error>()) { why.to_string() } else { String::new() });
            }
        }
        Ok(())
    }

    /// Says that nothing more comes, so that the guest does not take the end for a cut.
    pub fn finish(mut self) {
        self.0.conn.send_close_notify();
        let _ = self.0.flush();
    }
}

impl Read for Inside {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.0.read(into)
    }
}

impl Write for Inside {
    fn write(&mut self, from: &[u8]) -> io::Result<usize> {
        self.0.write(from)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl std::fmt::Debug for RunCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunCa").field("subject", &self.subject).field("until", &self.until).finish_non_exhaustive()
    }
}

/// One DER element. What is put into one here is far below 64 KiB.
fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let bytes = body.len().to_be_bytes();
    match body.len() {
        0..=0x7f => out.push(body.len() as u8),
        _ => {
            let digits: Vec<u8> = bytes.into_iter().skip_while(|byte| *byte == 0).collect();
            out.push(0x80 | digits.len() as u8);
            out.extend(digits);
        }
    }
    out.extend_from_slice(body);
    out
}

fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}

fn oid(body: &[u8]) -> Vec<u8> {
    tlv(0x06, body)
}

/// `CN=<name>`.
fn name(common_name: &str) -> Vec<u8> {
    seq(&[tlv(0x31, &seq(&[oid(COMMON_NAME), tlv(0x0c, common_name.as_bytes())]))])
}

fn extension(id: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let mut parts = vec![oid(id)];
    if critical {
        parts.push(tlv(0x01, &[0xff]));
    }
    parts.push(tlv(0x04, value));
    seq(&parts)
}

/// A time as DER: with two digits for the year until 2049, with four after it.
fn time(at: u64) -> Vec<u8> {
    let (days, rest) = ((at / 86_400) as i64, at % 86_400);
    // the civil date of a day (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let tail = format!("{month:02}{day:02}{:02}{:02}{:02}Z", rest / 3600, rest / 60 % 60, rest % 60);
    if year < 2050 {
        tlv(0x17, format!("{:02}{tail}", year.rem_euclid(100)).as_bytes())
    } else {
        tlv(0x18, format!("{year:04}{tail}").as_bytes())
    }
}

/// The public key as a `SubjectPublicKeyInfo`.
fn public_info(key: &Es256Key) -> Vec<u8> {
    let mut bits = vec![0u8];
    bits.extend_from_slice(key.public_sec1());
    seq(&[seq(&[oid(EC_PUBLIC_KEY), oid(P256)]), tlv(0x03, &bits)])
}

/// The name of a key inside a certificate.
fn key_id(key: &Es256Key) -> Vec<u8> {
    sha256_parts(&[key.public_sec1()])[..20].to_vec()
}

/// Whether a certificate can be made for the name: letters, digits, hyphens and dots, with at least one letter.
fn is_name(host: &str) -> bool {
    let label = |part: &str| !part.is_empty() && part.len() <= 63 && !part.starts_with('-') && !part.ends_with('-') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    host.len() <= LONGEST_NAME && host.split('.').all(label) && host.bytes().any(|b| b.is_ascii_alphabetic())
}

impl RunCa {
    /// A new authority, `subject` its name, that is good for `seconds` from `now` on.
    ///
    /// # Errors
    ///
    /// When the system has no random numbers.
    pub fn new(subject: &str, now: u64, seconds: u64) -> Result<RunCa, String> {
        let make = || Es256Key::generate(&mut OsRng).map_err(|why| format!("no key for the authority of the run: {why:?}"));
        let (key, door) = (make()?, make()?);
        let mut ca = RunCa { key, door, certificate: Vec::new(), subject: subject.chars().filter(|c| !c.is_control()).take(64).collect(), from: now.saturating_sub(BEFORE_S), until: now.saturating_add(seconds), made: Mutex::default() };
        let extensions = [
            // an authority that signs no other authority
            extension(BASIC_CONSTRAINTS, true, &seq(&[tlv(0x01, &[0xff]), tlv(0x02, &[0])])),
            extension(KEY_USAGE, true, &tlv(0x03, &[0x01, 0x06])),
            extension(SUBJECT_KEY, false, &tlv(0x04, &key_id(&ca.key))),
        ];
        ca.certificate = ca.signed(&ca.subject, &ca.key, &extensions)?;
        Ok(ca)
    }

    fn signed(&self, subject: &str, key: &Es256Key, extensions: &[Vec<u8>]) -> Result<Vec<u8>, String> {
        let mut serial = [0u8; 16];
        OsRng.fill(&mut serial).map_err(|_| "no random numbers for a certificate".to_string())?;
        // a positive number whose first byte is not zero
        serial[0] = serial[0] & 0x7f | 0x40;
        let algorithm = seq(&[oid(ECDSA_WITH_SHA256)]);
        let body = seq(&[
            tlv(0xa0, &tlv(0x02, &[0x02])),
            tlv(0x02, &serial),
            algorithm.clone(),
            name(&self.subject),
            seq(&[time(self.from), time(self.until)]),
            name(subject),
            public_info(key),
            tlv(0xa3, &seq(extensions)),
        ]);
        let signature = self.key.sign(&body).ok().and_then(|bytes| es256_signature_to_der(&bytes)).ok_or("a certificate could not be signed")?;
        let mut bits = vec![0u8];
        bits.extend(signature);
        Ok(seq(&[body, algorithm, tlv(0x03, &bits)]))
    }

    /// The certificate of the authority, for the programs in the guest.
    #[must_use]
    pub fn pem(&self) -> String {
        let text = base64(&self.certificate);
        let lines: Vec<&str> = text.as_bytes().chunks(64).map(|line| std::str::from_utf8(line).unwrap_or_default()).collect();
        format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
    }

    /// What the door answers a guest with that asks for `host`: HTTP/1.1, the certificate of that one name.
    ///
    /// # Errors
    ///
    /// For a text that is no name of a host.
    pub fn server(&self, host: &str) -> Result<Arc<ServerConfig>, String> {
        if !is_name(host) {
            return Err("that is no name of a host".to_string());
        }
        let extensions = [
            extension(BASIC_CONSTRAINTS, true, &seq(&[])),
            extension(KEY_USAGE, true, &tlv(0x03, &[0x07, 0x80])),
            extension(EXTENDED_USAGE, false, &seq(&[oid(SERVER_AUTH)])),
            extension(SUBJECT_KEY, false, &tlv(0x04, &key_id(&self.door))),
            extension(AUTHORITY_KEY, false, &seq(&[tlv(0x80, &key_id(&self.key))])),
            extension(ALTERNATIVE_NAME, false, &seq(&[tlv(0x82, host.to_ascii_lowercase().as_bytes())])),
        ];
        let leaf = self.signed("azci", &self.door, &extensions)?;
        let secret = self.door.secret();
        let private = seq(&[tlv(0x02, &[1]), tlv(0x04, secret.expose())]);
        let pkcs8 = seq(&[tlv(0x02, &[0]), seq(&[oid(EC_PUBLIC_KEY), oid(P256)]), tlv(0x04, &private)]);
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8));
        let mut config = ServerConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider_hybrid()))
            .with_safe_default_protocol_versions()
            .and_then(|builder| builder.with_no_client_auth().with_single_cert(vec![CertificateDer::from(leaf), CertificateDer::from(self.certificate.clone())], key))
            .map_err(|why| format!("the door has no certificate for {host}: {why}"))?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }

    /// The TLS side of a connection of a guest that asked for `host`. The handshake is made with the first read or write.
    ///
    /// # Errors
    ///
    /// As [`RunCa::server`].
    pub fn accept(&self, host: &str, stream: TcpStream) -> Result<Inside, String> {
        let name = host.to_ascii_lowercase();
        let known = self.made.lock().unwrap_or_else(PoisonError::into_inner).get(&name).cloned();
        let config = match known {
            Some(config) => config,
            None => {
                let config = self.server(&name)?;
                let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
                if made.len() >= MOST_NAMES {
                    made.clear();
                }
                made.insert(name, config.clone());
                config
            }
        };
        let connection = ServerConnection::new(config).map_err(|why| format!("the door cannot answer for {host}: {why}"))?;
        Ok(Inside(StreamOwned::new(connection, stream)))
    }
}

/// The side of a program in a guest that trusts one certificate and no other: azci tries its own door with it.
#[doc(hidden)]
pub struct Guest(StreamOwned<rustls::ClientConnection, TcpStream>);

impl Guest {
    /// Connects over `stream` to what says it is `host`.
    ///
    /// # Errors
    ///
    /// When the certificate or the name cannot be used, or the other side is not trusted.
    #[doc(hidden)]
    pub fn connect(pem: &str, host: &str, stream: TcpStream) -> Result<Guest, String> {
        use rustls::pki_types::{pem::PemObject, ServerName};
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from_pem_slice(pem.as_bytes()).map_err(|why| why.to_string())?).map_err(|why| why.to_string())?;
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider_hybrid())).with_safe_default_protocol_versions().map_err(|why| why.to_string())?.with_root_certificates(roots).with_no_client_auth();
        let name = ServerName::try_from(host.to_string()).map_err(|why| why.to_string())?;
        let mut connection = rustls::ClientConnection::new(Arc::new(config), name).map_err(|why| why.to_string())?;
        let mut stream = stream;
        while connection.is_handshaking() {
            connection.complete_io(&mut stream).map_err(|why| why.to_string())?;
        }
        Ok(Guest(StreamOwned::new(connection, stream)))
    }
}

impl Read for Guest {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.0.read(into)
    }
}

impl Write for Guest {
    fn write(&mut self, from: &[u8]) -> io::Result<usize> {
        self.0.write(from)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn base64(data: &[u8]) -> String {
    static ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let number = chunk.iter().enumerate().fold(0u32, |sum, (at, byte)| sum | u32::from(*byte) << (16 - 8 * at));
        for at in 0..4 {
            out.push(if at <= chunk.len() { char::from(ALPHABET[(number >> (18 - 6 * at) & 63) as usize]) } else { '=' });
        }
    }
    out
}

#[cfg(test)]
#[path = "run_ca_test.rs"]
mod tests;
