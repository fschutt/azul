//! Pure-std MySQL / MariaDB v10 wire client (`#![forbid(unsafe_code)]`, zero `ring`, zero `tokio`).
//!
//! Supports:
//! - Initial Handshake v10 parsing (capabilities, scramble salt, auth plugin name)
//! - `SSLRequest` + TLS upgrade via `rustls` and `rustls-rustcrypto-azul`
//! - `mysql_native_password` (RFC 3174 SHA-1 double-hash scramble) and `caching_sha2_password` (SHA-256 fast-auth + TLS-only full auth)
//! - `COM_QUERY` (text protocol resultsets, OK/ERR/EOF packets)
//! - `COM_STMT_PREPARE` / `COM_STMT_EXECUTE` / `COM_STMT_CLOSE` (binary protocol for `Null`/`Int`/`Float`/`Text`/`Blob`)
//! - `COM_PING` health check and `COM_QUIT` on drop.

use std::{
    fs,
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azlin_tls::ClientTls;
use azul_crypto::compat::sha256;
use rustls::{
    pki_types::{pem::PemObject, CertificateDer, ServerName},
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
};
use zeroize::Zeroizing;

use super::{
    backend::{BackendKind, BindValue, Column, ExecCtx, QueryResult, RelayError, ServerLink, SqlBackend, TlsMode, Transaction},
    dialect::{self, Server},
};
use crate::{
    peers::pipe::{self, Pipe},
    sqlgate::allowlist::Kind,
};

/// Maximum single MySQL packet payload (16 MiB - 1).
const MAX_PACKET_LEN: usize = 0x00FF_FFFF;
/// Maximum reassembled multi-packet message (32 MiB).
const MAX_MESSAGE_LEN: usize = 32 * 1024 * 1024;
/// Maximum AuthSwitchRequest rounds before aborting handshake.
const MAX_AUTH_SWITCHES: usize = 3;
/// The most columns of a result: the limit of the server itself.
const MAX_COLUMNS: u64 = 4096;
/// How much is read ahead at once.
const AHEAD_BYTES: usize = 16 * 1024;
/// The most bytes of one answer that is held in memory.
const MAX_ANSWER_BYTES: usize = 16 * 1024 * 1024;

pub(super) const SERVER_STATUS_IN_TRANS: u16 = 0x0001;
pub(super) const SERVER_MORE_RESULTS_EXISTS: u16 = 0x0008;

// Capability flags (MySQL protocol v10).
const CLIENT_LONG_PASSWORD: u32 = 1 << 0;
const CLIENT_FOUND_ROWS: u32 = 1 << 1;
const CLIENT_LONG_FLAG: u32 = 1 << 2;
const CLIENT_CONNECT_WITH_DB: u32 = 1 << 3;
const CLIENT_PROTOCOL_41: u32 = 1 << 9;
const CLIENT_SSL: u32 = 1 << 11;
const CLIENT_TRANSACTIONS: u32 = 1 << 13;
const CLIENT_SECURE_CONNECTION: u32 = 1 << 15;
const CLIENT_MULTI_RESULTS: u32 = 1 << 17;
const CLIENT_PLUGIN_AUTH: u32 = 1 << 19;
const CLIENT_DEPRECATE_EOF: u32 = 1 << 24;

// Commands.
const COM_QUIT: u8 = 0x01;
const COM_INIT_DB: u8 = 0x02;
const COM_QUERY: u8 = 0x03;
const COM_PING: u8 = 0x0E;
const COM_STMT_PREPARE: u8 = 0x16;
const COM_STMT_EXECUTE: u8 = 0x17;
const COM_STMT_CLOSE: u8 = 0x19;
const COM_RESET_CONNECTION: u8 = 0x1F;

// Column types.
const MYSQL_TYPE_DECIMAL: u8 = 0x00;
const MYSQL_TYPE_TINY: u8 = 0x01;
const MYSQL_TYPE_SHORT: u8 = 0x02;
const MYSQL_TYPE_LONG: u8 = 0x03;
const MYSQL_TYPE_FLOAT: u8 = 0x04;
const MYSQL_TYPE_DOUBLE: u8 = 0x05;
const MYSQL_TYPE_NULL: u8 = 0x06;
const MYSQL_TYPE_TIMESTAMP: u8 = 0x07;
const MYSQL_TYPE_LONGLONG: u8 = 0x08;
const MYSQL_TYPE_INT24: u8 = 0x09;
const MYSQL_TYPE_DATE: u8 = 0x0A;
const MYSQL_TYPE_TIME: u8 = 0x0B;
const MYSQL_TYPE_DATETIME: u8 = 0x0C;
const MYSQL_TYPE_YEAR: u8 = 0x0D;
const MYSQL_TYPE_VARCHAR: u8 = 0x0F;
const MYSQL_TYPE_BIT: u8 = 0x10;
const MYSQL_TYPE_JSON: u8 = 0xF5;
const MYSQL_TYPE_NEWDECIMAL: u8 = 0xF6;
const MYSQL_TYPE_ENUM: u8 = 0xF7;
const MYSQL_TYPE_SET: u8 = 0xF8;
const MYSQL_TYPE_TINY_BLOB: u8 = 0xF9;
const MYSQL_TYPE_MEDIUM_BLOB: u8 = 0xFA;
const MYSQL_TYPE_LONG_BLOB: u8 = 0xFB;
const MYSQL_TYPE_BLOB: u8 = 0xFC;
const MYSQL_TYPE_VAR_STRING: u8 = 0xFD;
const MYSQL_TYPE_STRING: u8 = 0xFE;
const MYSQL_TYPE_GEOMETRY: u8 = 0xFF;

const UNSIGNED_FLAG: u16 = 0x0020;

/// utf8mb4_general_ci collation id.
const CHARSET_UTF8MB4: u8 = 45;

/// Standard system CA bundle paths probed for [`TlsMode::VerifySystem`].
const SYSTEM_CA_PATHS: [&str; 6] = [
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/cert.pem",
    "/etc/ssl/ca-bundle.pem",
    "/usr/local/etc/openssl@3/cert.pem",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
];

enum WireStream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
    /// The database of another server of the network, over the link between the servers.
    Link(Box<Pipe>),
    Closed,
}

impl Read for WireStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            WireStream::Plain(s) => s.read(buf),
            WireStream::Tls(s) => s.read(buf),
            WireStream::Link(s) => s.read(buf),
            WireStream::Closed => Err(io::Error::new(io::ErrorKind::NotConnected, "stream closed")),
        }
    }
}

impl Write for WireStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            WireStream::Plain(s) => s.write(buf),
            WireStream::Tls(s) => s.write(buf),
            WireStream::Link(s) => s.write(buf),
            WireStream::Closed => Err(io::Error::new(io::ErrorKind::NotConnected, "stream closed")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            WireStream::Plain(s) => s.flush(),
            WireStream::Tls(s) => s.flush(),
            WireStream::Link(s) => s.flush(),
            WireStream::Closed => Ok(()),
        }
    }
}

impl WireStream {
    /// Whether nobody on the way can read what is sent: under TLS, or over the link between two servers.
    fn is_sealed(&self) -> bool {
        matches!(self, WireStream::Tls(_) | WireStream::Link(_))
    }

    fn set_read_timeout(&self, time: Duration) -> Result<(), RelayError> {
        let time = Some(time.max(Duration::from_millis(1)));
        match self {
            WireStream::Plain(s) => s.set_read_timeout(time),
            WireStream::Tls(s) => s.sock.set_read_timeout(time),
            WireStream::Link(s) => {
                s.set_read_time(time.unwrap_or_default());
                Ok(())
            }
            WireStream::Closed => Ok(()),
        }
        .map_err(map_io_err)
    }

    fn into_plain(self) -> Result<TcpStream, RelayError> {
        match self {
            WireStream::Plain(tcp) => Ok(tcp),
            WireStream::Tls(_) | WireStream::Link(_) => Err(RelayError::Tls("TLS already active".to_string())),
            WireStream::Closed => Err(RelayError::Io("stream already closed".to_string())),
        }
    }
}

fn map_io_err(err: io::Error) -> RelayError {
    if matches!(err.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) {
        RelayError::Timeout("MySQL connection timed out".to_string())
    } else {
        RelayError::Io(format!("MySQL I/O error: {err}"))
    }
}

/// Why the TLS handshake with the database failed, in a sentence that says what to do.
fn tls_failure(host: &str, error: &io::Error) -> RelayError {
    let text = error.to_string();
    let why = if text.contains("UnknownIssuer") {
        "its certificate is signed by an authority this server does not know: give the certificate of that authority (--ca FILE)"
    } else if text.contains("NotValidForName") || text.contains("not valid for name") {
        "its certificate is for another name than this host"
    } else if text.contains("Expired") || text.contains("certificate expired") {
        "its certificate has run out"
    } else if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) {
        "it does not answer the TLS handshake"
    } else {
        return RelayError::Tls(format!("no TLS with {host}: {}", sanitize_err_msg(&text)));
    };
    RelayError::Tls(format!("no TLS with {host}: {why}"))
}

fn sanitize_err_msg(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(160));
    for ch in raw.chars() {
        if out.len() + ch.len_utf8() > 160 {
            break;
        }
        out.push(if ch.is_control() { ' ' } else { ch });
    }
    out.trim().to_string()
}

fn load_ca_certs(path: &Path) -> Result<RootCertStore, RelayError> {
    read_roots(&fs::read(path).map_err(|e| RelayError::Tls(format!("cannot read CA file: {e}")))?)
}

/// Checks that `pem` holds the certificates of an authority.
///
/// # Errors
///
/// [`RelayError::Tls`] with what is wrong with it.
pub fn check_ca(pem: &[u8]) -> Result<(), RelayError> {
    read_roots(pem).map(|_| ())
}

fn read_roots(pem: &[u8]) -> Result<RootCertStore, RelayError> {
    let mut store = RootCertStore::empty();
    let mut loaded = 0usize;
    for item in CertificateDer::pem_slice_iter(pem) {
        let cert = item.map_err(|_| RelayError::Tls("invalid PEM certificate in CA file".to_string()))?;
        store.add(cert).map_err(|_| RelayError::Tls("rejected CA certificate".to_string()))?;
        loaded += 1;
    }
    if loaded == 0 {
        return Err(RelayError::Tls("CA file contains no certificates".to_string()));
    }
    Ok(store)
}

fn load_system_roots() -> Result<RootCertStore, RelayError> {
    for candidate in SYSTEM_CA_PATHS {
        let path = Path::new(candidate);
        if path.is_file() {
            if let Ok(store) = load_ca_certs(path) {
                return Ok(store);
            }
        }
    }
    Err(RelayError::Tls("no system CA certificate bundle found; specify tls = verify-ca:PATH".to_string()))
}

/// Why a database gets an allowance of the TLS policy: it is another company's server, which the owner entered, and few of them take a
/// post-quantum key exchange yet. The post-quantum groups are offered first all the same, and each use of the allowance is in the log.
pub(crate) static WHY_CLASSICAL: &str = "the owner of the site entered this database, and it may not take a post-quantum key exchange yet";

/// The TLS of a connection to `host`, a server of somebody else that the owner named; `why` says what it is, for the log of the policy.
pub(crate) fn build_tls_config(tls: &TlsMode, host: &str, why: &str) -> Result<Arc<ClientConfig>, RelayError> {
    let roots = match tls {
        TlsMode::Disabled | TlsMode::Plaintext | TlsMode::Link(_) => return Err(RelayError::Tls("TLS is off for this database".to_string())),
        TlsMode::VerifySystem => load_system_roots()?,
        TlsMode::VerifyCa(path) => load_ca_certs(path)?,
    };
    let policy = ClientTls::strict().allowing(host, why, "azproxy relay", azlin_tls::unix_now()).map_err(|_| RelayError::BadConfig("the host of the database is no name for a TLS rule".to_string()))?;
    let config = ClientConfig::builder_with_provider(policy.provider_for(host))
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .map_err(|e| RelayError::Tls(format!("TLS provider rejected protocol versions: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// FIPS 180-4 / RFC 3174 SHA-1 used solely for the legacy MySQL `mysql_native_password` wire handshake.
/// Zero dependencies, zero `unsafe`.
pub(crate) fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in msg.chunks_exact(64) {
        for i in 0..16 {
            let base = i * 4;
            w[i] = u32::from_be_bytes([chunk[base], chunk[base + 1], chunk[base + 2], chunk[base + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Computes `mysql_native_password` scramble: `SHA1(pw) XOR SHA1(salt || SHA1(SHA1(pw)))`.
#[must_use]
pub(crate) fn native_scramble(password: &[u8], salt: &[u8]) -> Vec<u8> {
    if password.is_empty() {
        return Vec::new();
    }
    let stage1 = sha1_digest(password);
    let stage2 = sha1_digest(&stage1);
    let mut combined = Vec::with_capacity(salt.len() + stage2.len());
    combined.extend_from_slice(salt);
    combined.extend_from_slice(&stage2);
    let stage3 = sha1_digest(&combined);
    stage1.iter().zip(stage3.iter()).map(|(a, b)| a ^ b).collect()
}

/// Computes `caching_sha2_password` scramble: `SHA256(pw) XOR SHA256(SHA256(SHA256(pw)) || salt)`.
#[must_use]
pub(crate) fn scramble_caching_sha2(password: &[u8], salt: &[u8]) -> Vec<u8> {
    if password.is_empty() {
        return Vec::new();
    }
    let stage1 = sha256(password);
    let stage2 = sha256(&stage1);
    let mut combined = Vec::with_capacity(stage2.len() + salt.len());
    combined.extend_from_slice(&stage2);
    combined.extend_from_slice(salt);
    let stage3 = sha256(&combined);
    stage1.iter().zip(stage3.iter()).map(|(a, b)| a ^ b).collect()
}

fn auth_response_for(plugin: &str, password: &[u8], salt: &[u8]) -> Result<Vec<u8>, RelayError> {
    match plugin {
        "mysql_native_password" | "" => Ok(native_scramble(password, salt)),
        "caching_sha2_password" => Ok(scramble_caching_sha2(password, salt)),
        _ => Err(RelayError::Auth("unsupported MySQL authentication plugin".to_string())),
    }
}

fn read_u16_le(data: &[u8], pos: &mut usize) -> Result<u16, RelayError> {
    let end = pos.checked_add(2).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Protocol("truncated MySQL u16".to_string()))?;
    let val = u16::from_le_bytes([data[*pos], data[*pos + 1]]);
    *pos = end;
    Ok(val)
}

fn read_u32_le(data: &[u8], pos: &mut usize) -> Result<u32, RelayError> {
    let end = pos.checked_add(4).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Protocol("truncated MySQL u32".to_string()))?;
    let val = u32::from_le_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]);
    *pos = end;
    Ok(val)
}

fn read_u64_le(data: &[u8], pos: &mut usize) -> Result<u64, RelayError> {
    let end = pos.checked_add(8).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Protocol("truncated MySQL u64".to_string()))?;
    let val = u64::from_le_bytes([
        data[*pos],
        data[*pos + 1],
        data[*pos + 2],
        data[*pos + 3],
        data[*pos + 4],
        data[*pos + 5],
        data[*pos + 6],
        data[*pos + 7],
    ]);
    *pos = end;
    Ok(val)
}

fn read_nul_bytes<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8], RelayError> {
    let rest = data.get(*pos..).ok_or_else(|| RelayError::Protocol("truncated MySQL string".to_string()))?;
    let nul = rest.iter().position(|b| *b == 0).ok_or_else(|| RelayError::Protocol("unterminated MySQL string".to_string()))?;
    let slice = &rest[..nul];
    *pos += nul + 1;
    Ok(slice)
}

fn read_lenenc_int(data: &[u8], pos: &mut usize) -> Result<u64, RelayError> {
    let first = *data.get(*pos).ok_or_else(|| RelayError::Protocol("truncated MySQL length-encoded int".to_string()))?;
    *pos += 1;
    match first {
        0..=0xFA => Ok(u64::from(first)),
        0xFC => read_u16_le(data, pos).map(u64::from),
        0xFD => {
            let end = pos.checked_add(3).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Protocol("truncated MySQL 3-byte int".to_string()))?;
            let val = u32::from_le_bytes([data[*pos], data[*pos + 1], data[*pos + 2], 0]);
            *pos = end;
            Ok(u64::from(val))
        }
        0xFE => read_u64_le(data, pos),
        _ => Err(RelayError::Protocol("invalid MySQL length-encoded integer prefix".to_string())),
    }
}

fn read_lenenc_bytes<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8], RelayError> {
    let len = read_lenenc_int(data, pos)? as usize;
    let end = pos.checked_add(len).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Protocol("truncated MySQL length-encoded bytes".to_string()))?;
    let slice = &data[*pos..end];
    *pos = end;
    Ok(slice)
}

/// A number with its length in front, from bytes that the peer sent; `None` when there is none.
pub(super) fn lenenc(data: &[u8], pos: &mut usize) -> Option<u64> {
    read_lenenc_int(data, pos).ok()
}

/// A text that ends with a zero, or with the end of the bytes.
pub(super) fn read_nul_text(data: &[u8], pos: &mut usize) -> Option<String> {
    let rest = data.get(*pos..)?;
    let len = rest.iter().position(|byte| *byte == 0).unwrap_or(rest.len());
    *pos += (len + 1).min(rest.len());
    std::str::from_utf8(&rest[..len]).ok().map(str::to_string)
}

fn write_lenenc_int(out: &mut Vec<u8>, val: u64) {
    if val < 251 {
        out.push(val as u8);
    } else if val <= 0xFFFF {
        out.push(0xFC);
        out.extend_from_slice(&(val as u16).to_le_bytes());
    } else if val <= 0x00FF_FFFF {
        out.push(0xFD);
        let b = (val as u32).to_le_bytes();
        out.extend_from_slice(&b[..3]);
    } else {
        out.push(0xFE);
        out.extend_from_slice(&val.to_le_bytes());
    }
}

fn write_lenenc_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    write_lenenc_int(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

#[derive(Debug)]
struct HandshakeV10 {
    version: String,
    /// The number of the connection at the server.
    number: u32,
    capabilities: u32,
    salt: Vec<u8>,
    plugin: String,
}

fn parse_handshake_v10(pkt: &[u8]) -> Result<HandshakeV10, RelayError> {
    if pkt.is_empty() {
        return Err(RelayError::Protocol("empty MySQL handshake packet".to_string()));
    }
    if pkt[0] == 0xFF {
        return Err(parse_err_packet(pkt, true));
    }
    if pkt[0] != 10 {
        return Err(RelayError::Protocol("unsupported MySQL handshake protocol version".to_string()));
    }
    let mut pos = 1;
    let version = String::from_utf8_lossy(read_nul_bytes(pkt, &mut pos)?).chars().filter(|c| !c.is_control()).take(64).collect();
    let number = read_u32_le(pkt, &mut pos)?;
    if pos + 8 > pkt.len() {
        return Err(RelayError::Protocol("truncated MySQL handshake salt part 1".to_string()));
    }
    let mut salt = pkt[pos..pos + 8].to_vec();
    pos += 8;
    // filler
    if pos >= pkt.len() {
        return Err(RelayError::Protocol("truncated MySQL handshake filler".to_string()));
    }
    pos += 1;
    let cap_low = u32::from(read_u16_le(pkt, &mut pos)?);
    let mut capabilities = cap_low;
    let mut auth_data_len = 0usize;
    if pos < pkt.len() {
        // charset (1), status_flags (2), cap_high (2), auth_plugin_data_len (1), reserved (10)
        if pos + 16 > pkt.len() {
            return Err(RelayError::Protocol("truncated MySQL handshake capabilities".to_string()));
        }
        pos += 1 + 2;
        let cap_high = u32::from(read_u16_le(pkt, &mut pos)?);
        capabilities |= cap_high << 16;
        auth_data_len = pkt[pos] as usize;
        pos += 1 + 10;
    }
    if (capabilities & CLIENT_SECURE_CONNECTION) != 0 {
        let take = auth_data_len.saturating_sub(8).max(13);
        if pos + take > pkt.len() {
            return Err(RelayError::Protocol("truncated MySQL handshake salt part 2".to_string()));
        }
        let part2 = &pkt[pos..pos + take];
        pos += take;
        // Strip trailing NUL byte typical of 20-byte scramble + NUL (13 bytes).
        let trimmed = match part2.iter().position(|b| *b == 0) {
            Some(nul) => &part2[..nul],
            None => part2,
        };
        salt.extend_from_slice(trimmed);
    }
    let plugin = if (capabilities & CLIENT_PLUGIN_AUTH) != 0 && pos < pkt.len() {
        let rest = &pkt[pos..];
        let name_bytes = match rest.iter().position(|b| *b == 0) {
            Some(nul) => &rest[..nul],
            None => rest,
        };
        String::from_utf8_lossy(name_bytes).to_string()
    } else {
        "mysql_native_password".to_string()
    };
    Ok(HandshakeV10 { version, number, capabilities, salt, plugin })
}

fn parse_err_packet(pkt: &[u8], protocol_41: bool) -> RelayError {
    if pkt.len() < 3 {
        return RelayError::Protocol("a MySQL error packet that is cut".to_string());
    }
    let code = u16::from_le_bytes([pkt[1], pkt[2]]);
    let msg_start = if protocol_41 && pkt.len() >= 9 && pkt[3] == b'#' { 9 } else { 3 };
    let raw_msg = String::from_utf8_lossy(pkt.get(msg_start..).unwrap_or(&[]));
    let msg = sanitize_err_msg(&raw_msg);
    if matches!(code, 1044 | 1045 | 1698 | 1251) {
        RelayError::Auth(match code {
            1044 => "the user of the database has no right to this database (MySQL error 1044)".to_string(),
            _ => format!("the database refuses the user or the password (MySQL error {code})"),
        })
    } else if msg.is_empty() {
        RelayError::Backend(format!("MySQL error {code}"))
    } else {
        RelayError::Backend(format!("MySQL error {code}: {msg}"))
    }
}

/// The rows a statement changed, the id it made, and the status flags of the server.
fn parse_ok_packet(pkt: &[u8]) -> Result<(u64, Option<u64>, u16), RelayError> {
    let mut pos = 1;
    let affected = read_lenenc_int(pkt, &mut pos)?;
    let last_insert = read_lenenc_int(pkt, &mut pos)?;
    let status = read_u16_le(pkt, &mut pos)?;
    Ok((affected, (last_insert > 0).then_some(last_insert), status))
}

/// The status flags of the packet that ends the rows: an EOF packet, or an OK packet that starts with 0xFE.
fn end_status(pkt: &[u8], deprecate_eof: bool) -> Result<u16, RelayError> {
    if deprecate_eof && pkt.len() >= 7 {
        return parse_ok_packet(pkt).map(|(_, _, status)| status);
    }
    let mut pos = 3;
    read_u16_le(pkt, &mut pos)
}

#[derive(Clone, Debug)]
struct ColumnDef {
    name: String,
    /// The name of the column in its table; empty for an expression.
    org_name: String,
    col_type: u8,
    flags: u16,
    /// The digits after the point of a time.
    decimals: u8,
}

fn sql_type_name(col_type: u8) -> &'static str {
    match col_type {
        MYSQL_TYPE_DECIMAL | MYSQL_TYPE_NEWDECIMAL => "DECIMAL",
        MYSQL_TYPE_TINY => "TINYINT",
        MYSQL_TYPE_SHORT => "SMALLINT",
        MYSQL_TYPE_LONG => "INT",
        MYSQL_TYPE_INT24 => "MEDIUMINT",
        MYSQL_TYPE_LONGLONG => "BIGINT",
        MYSQL_TYPE_FLOAT => "FLOAT",
        MYSQL_TYPE_DOUBLE => "DOUBLE",
        MYSQL_TYPE_NULL => "NULL",
        MYSQL_TYPE_TIMESTAMP => "TIMESTAMP",
        MYSQL_TYPE_DATE => "DATE",
        MYSQL_TYPE_TIME => "TIME",
        MYSQL_TYPE_DATETIME => "DATETIME",
        MYSQL_TYPE_YEAR => "YEAR",
        MYSQL_TYPE_VARCHAR | MYSQL_TYPE_VAR_STRING => "VARCHAR",
        MYSQL_TYPE_STRING => "CHAR",
        MYSQL_TYPE_BIT => "BIT",
        MYSQL_TYPE_JSON => "JSON",
        MYSQL_TYPE_ENUM => "ENUM",
        MYSQL_TYPE_SET => "SET",
        MYSQL_TYPE_TINY_BLOB | MYSQL_TYPE_BLOB | MYSQL_TYPE_MEDIUM_BLOB | MYSQL_TYPE_LONG_BLOB => "BLOB",
        MYSQL_TYPE_GEOMETRY => "GEOMETRY",
        _ => "UNKNOWN",
    }
}

fn parse_column_def(pkt: &[u8]) -> Result<ColumnDef, RelayError> {
    let mut pos = 0;
    let _catalog = read_lenenc_bytes(pkt, &mut pos)?;
    let _schema = read_lenenc_bytes(pkt, &mut pos)?;
    let _table = read_lenenc_bytes(pkt, &mut pos)?;
    let _org_table = read_lenenc_bytes(pkt, &mut pos)?;
    let name_bytes = read_lenenc_bytes(pkt, &mut pos)?;
    let org_name = read_lenenc_bytes(pkt, &mut pos)?;
    let _fixed_len = read_lenenc_int(pkt, &mut pos)?;
    let _charset = read_u16_le(pkt, &mut pos)?;
    let _col_len = read_u32_le(pkt, &mut pos)?;
    let col_type = *pkt.get(pos).ok_or_else(|| RelayError::Protocol("truncated MySQL column type".to_string()))?;
    pos += 1;
    let flags = read_u16_le(pkt, &mut pos)?;
    let decimals = pkt.get(pos).copied().unwrap_or(0);
    Ok(ColumnDef { name: String::from_utf8_lossy(name_bytes).to_string(), org_name: String::from_utf8_lossy(org_name).to_string(), col_type, flags, decimals })
}

/// The part of a second as the text form of the same column has it: `DATETIME(3)` has three digits, also when they are 0.
fn fraction(decimals: u8, micros: u32) -> String {
    match decimals {
        1..=6 => format!(".{micros:06}")[..usize::from(decimals) + 1].to_string(),
        _ if micros == 0 => String::new(),
        _ => format!(".{micros:06}"),
    }
}

fn is_eof_packet(pkt: &[u8], deprecate_eof: bool) -> bool {
    if deprecate_eof {
        // A row whose first cell is 16 MiB or more starts with 0xFE too: it is never shorter than a whole packet.
        pkt.first() == Some(&0xFE) && pkt.len() < MAX_PACKET_LEN
    } else {
        pkt.first() == Some(&0xFE) && pkt.len() < 9
    }
}

fn decode_text_cell(col: &ColumnDef, bytes: &[u8]) -> BindValue {
    match col.col_type {
        MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_LONG | MYSQL_TYPE_INT24 | MYSQL_TYPE_LONGLONG | MYSQL_TYPE_YEAR => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                if let Ok(n) = s.parse::<i64>() {
                    return BindValue::Int(n);
                }
            }
            BindValue::Text(String::from_utf8_lossy(bytes).to_string())
        }
        MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                if let Ok(f) = s.parse::<f64>() {
                    return BindValue::Float(f);
                }
            }
            BindValue::Text(String::from_utf8_lossy(bytes).to_string())
        }
        MYSQL_TYPE_TINY_BLOB | MYSQL_TYPE_BLOB | MYSQL_TYPE_MEDIUM_BLOB | MYSQL_TYPE_LONG_BLOB | MYSQL_TYPE_BIT | MYSQL_TYPE_GEOMETRY => {
            match std::str::from_utf8(bytes) {
                Ok(s) => BindValue::Text(s.to_string()),
                Err(_) => BindValue::Blob(bytes.to_vec()),
            }
        }
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => BindValue::Text(s.to_string()),
            Err(_) => BindValue::Blob(bytes.to_vec()),
        },
    }
}

fn decode_binary_cell(col: &ColumnDef, pkt: &[u8], pos: &mut usize) -> Result<BindValue, RelayError> {
    let unsigned = (col.flags & UNSIGNED_FLAG) != 0;
    match col.col_type {
        MYSQL_TYPE_NULL => Ok(BindValue::Null),
        MYSQL_TYPE_TINY => {
            let b = *pkt.get(*pos).ok_or_else(|| RelayError::Protocol("truncated TINYINT".to_string()))?;
            *pos += 1;
            Ok(BindValue::Int(if unsigned { i64::from(b) } else { i64::from(b as i8) }))
        }
        MYSQL_TYPE_SHORT | MYSQL_TYPE_YEAR => {
            let v = read_u16_le(pkt, pos)?;
            Ok(BindValue::Int(if unsigned { i64::from(v) } else { i64::from(v as i16) }))
        }
        MYSQL_TYPE_LONG | MYSQL_TYPE_INT24 => {
            let v = read_u32_le(pkt, pos)?;
            Ok(BindValue::Int(if unsigned { i64::from(v) } else { i64::from(v as i32) }))
        }
        MYSQL_TYPE_LONGLONG => {
            let v = read_u64_le(pkt, pos)?;
            if unsigned && v > i64::MAX as u64 {
                Ok(BindValue::Text(v.to_string()))
            } else {
                Ok(BindValue::Int(v as i64))
            }
        }
        MYSQL_TYPE_FLOAT => {
            let bits = read_u32_le(pkt, pos)?;
            // The shortest text that is this number, as the text form of the column has it: 1.1 and not 1.100000023841858.
            let number = f32::from_bits(bits);
            Ok(BindValue::Float(number.to_string().parse().unwrap_or_else(|_| f64::from(number))))
        }
        MYSQL_TYPE_DOUBLE => {
            let bits = read_u64_le(pkt, pos)?;
            Ok(BindValue::Float(f64::from_bits(bits)))
        }
        MYSQL_TYPE_DATE | MYSQL_TYPE_DATETIME | MYSQL_TYPE_TIMESTAMP => {
            let len = *pkt.get(*pos).ok_or_else(|| RelayError::Protocol("truncated DATE/DATETIME".to_string()))? as usize;
            *pos += 1;
            if *pos + len > pkt.len() {
                return Err(RelayError::Protocol("truncated DATE/DATETIME payload".to_string()));
            }
            let d = &pkt[*pos..*pos + len];
            *pos += len;
            let none = if col.col_type == MYSQL_TYPE_DATE { String::new() } else { fraction(col.decimals, 0) };
            let midnight = if col.col_type == MYSQL_TYPE_DATE { String::new() } else { format!(" 00:00:00{none}") };
            let text = match len {
                // The binary protocol leaves out a time of midnight, and everything of the zero date.
                0 => format!("0000-00-00{midnight}"),
                4 => format!("{:04}-{:02}-{:02}{midnight}", u16::from_le_bytes([d[0], d[1]]), d[2], d[3]),
                7 => format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}{none}", u16::from_le_bytes([d[0], d[1]]), d[2], d[3], d[4], d[5], d[6]),
                11 => format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}{}",
                    u16::from_le_bytes([d[0], d[1]]),
                    d[2],
                    d[3],
                    d[4],
                    d[5],
                    d[6],
                    fraction(col.decimals, u32::from_le_bytes([d[7], d[8], d[9], d[10]]))
                ),
                _ => return Err(RelayError::Protocol("unexpected DATE/DATETIME length".to_string())),
            };
            Ok(BindValue::Text(text))
        }
        MYSQL_TYPE_TIME => {
            let len = *pkt.get(*pos).ok_or_else(|| RelayError::Protocol("truncated TIME".to_string()))? as usize;
            *pos += 1;
            if *pos + len > pkt.len() {
                return Err(RelayError::Protocol("truncated TIME payload".to_string()));
            }
            let d = &pkt[*pos..*pos + len];
            *pos += len;
            let text = match len {
                0 => format!("00:00:00{}", fraction(col.decimals, 0)),
                8 => {
                    let sign = if d[0] != 0 { "-" } else { "" };
                    let days = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
                    let hours = days.saturating_mul(24).saturating_add(u32::from(d[5]));
                    format!("{sign}{hours:02}:{:02}:{:02}{}", d[6], d[7], fraction(col.decimals, 0))
                }
                12 => {
                    let sign = if d[0] != 0 { "-" } else { "" };
                    let days = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
                    let hours = days.saturating_mul(24).saturating_add(u32::from(d[5]));
                    let micros = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
                    format!("{sign}{hours:02}:{:02}:{:02}{}", d[6], d[7], fraction(col.decimals, micros))
                }
                _ => return Err(RelayError::Protocol("unexpected TIME length".to_string())),
            };
            Ok(BindValue::Text(text))
        }
        _ => {
            let bytes = read_lenenc_bytes(pkt, pos)?;
            Ok(match std::str::from_utf8(bytes) {
                Ok(s) => BindValue::Text(s.to_string()),
                Err(_) => BindValue::Blob(bytes.to_vec()),
            })
        }
    }
}

/// What a connection tells the server at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Login {
    /// The capabilities on top of the ones every connection has.
    pub flags: u32,
    /// The collation of the session.
    pub charset: u8,
    /// Whether the server may end rows with an OK packet (CLIENT_DEPRECATE_EOF).
    pub deprecate_eof: bool,
}

/// The login of the connections of [`MySqlBackend`].
static OWN_LOGIN: Login = Login { flags: CLIENT_FOUND_ROWS, charset: CHARSET_UTF8MB4, deprecate_eof: true };

/// Where the database is and how a connection to it is made. One for all connections of a site: the authorities are read once, and TLS
/// sessions are resumed.
pub struct Dialer {
    host: String,
    port: u16,
    user: String,
    password: Zeroizing<String>,
    database: Option<String>,
    tls: Option<Arc<ClientConfig>>,
    /// The server of the network that has the database, when it is not reached by its address.
    link: Option<ServerLink>,
    timeout: Duration,
}

impl std::fmt::Debug for Dialer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dialer").field("host", &self.host).field("port", &self.port).field("tls", &self.tls.is_some()).finish_non_exhaustive()
    }
}

impl Dialer {
    /// # Errors
    ///
    /// [`RelayError::Tls`] when the authorities cannot be read, [`RelayError::BadConfig`] for a connection without TLS to another
    /// machine that nobody chose ([`TlsMode::Plaintext`]).
    #[allow(clippy::too_many_arguments)]
    pub fn new(host: &str, port: u16, user: &str, password: Zeroizing<String>, database: Option<&str>, tls: &TlsMode, timeout: Duration) -> Result<Dialer, RelayError> {
        let mut link = None;
        let tls = match tls {
            TlsMode::Link(_) if !super::backend::is_loopback_host(host) => {
                return Err(RelayError::BadConfig("a database on another server of the network is named by the loopback address of that server: 127.0.0.1".to_string()));
            }
            TlsMode::Link(to) => {
                link = Some(to.clone());
                None
            }
            TlsMode::Disabled if !super::backend::is_loopback_host(host) => {
                return Err(RelayError::BadConfig("TLS is off and the database is on another machine: set tls to verify-system, or to plaintext if the password and every row may cross the network unprotected".to_string()));
            }
            TlsMode::Disabled | TlsMode::Plaintext => None,
            mode => Some(build_tls_config(mode, host, WHY_CLASSICAL)?),
        };
        Ok(Dialer { host: host.to_string(), port, user: user.to_string(), password, database: database.map(str::to_string), tls, link, timeout })
    }

    /// The dialer of a configuration.
    ///
    /// # Errors
    ///
    /// As [`Dialer::new`], and for a configuration of another engine.
    pub fn of(config: &super::backend::BackendConfig) -> Result<Dialer, RelayError> {
        match config {
            super::backend::BackendConfig::MySql { host, port, user, password, database, tls, timeout } => Dialer::new(host, *port, user, password.clone(), database.as_deref(), tls, *timeout),
            _ => Err(RelayError::BadConfig("this database does not speak the MySQL protocol".to_string())),
        }
    }

    /// The name of the database.
    #[must_use]
    pub fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }

    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub(super) fn dial(&self, login: Login) -> Result<MySqlConn, RelayError> {
        MySqlConn::connect(self, login)
    }
}

pub(super) struct MySqlConn {
    stream: WireStream,
    /// Bytes that were read and not used yet.
    ahead: Vec<u8>,
    ahead_at: usize,
    /// The number the next packet from the server has to have.
    next_seq: u8,
    deprecate_eof: bool,
    /// What the server calls itself.
    version: String,
    /// The server was asked for its name, beside the greeting.
    asked: bool,
    /// The number of this connection at the server.
    number: u32,
    timeout: Duration,
    /// When the answer that is read now has to be there, and how many bytes it may still have.
    deadline: Instant,
    budget: usize,
    /// An answer was begun and not read to its end, or the server holds something open (a transaction): the connection is not used again.
    dirty: bool,
    closed: bool,
}

/// A socket on which everything ends at one time: a peer that sends one byte now and then does not hold it open.
struct Until<'a> {
    tcp: &'a mut TcpStream,
    deadline: Instant,
}

impl Until<'_> {
    fn left(&self) -> io::Result<Duration> {
        self.deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "the time is over"))
    }
}

impl Read for Until<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(Some(self.left()?))?;
        self.tcp.read(buf)
    }
}

impl Write for Until<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tcp.set_write_timeout(Some(self.left()?))?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

impl MySqlConn {
    pub(super) fn write_packet(&mut self, mut seq: u8, payload: &[u8]) -> Result<u8, RelayError> {
        // The header and the start of the payload leave in one write, so a small command is one segment.
        let mut offset = 0;
        loop {
            let chunk_len = (payload.len() - offset).min(MAX_PACKET_LEN);
            let size = u32::try_from(chunk_len).unwrap_or(0).to_le_bytes();
            let first = chunk_len.min(16 * 1024);
            let mut head = Vec::with_capacity(4 + first);
            head.extend_from_slice(&[size[0], size[1], size[2], seq]);
            head.extend_from_slice(&payload[offset..offset + first]);
            self.stream.write_all(&head).map_err(map_io_err)?;
            if chunk_len > first {
                self.stream.write_all(&payload[offset + first..offset + chunk_len]).map_err(map_io_err)?;
            }
            seq = seq.wrapping_add(1);
            offset += chunk_len;
            if chunk_len < MAX_PACKET_LEN {
                break;
            }
        }
        self.stream.flush().map_err(map_io_err)?;
        self.next_seq = seq;
        Ok(seq)
    }

    /// Reads into `buf` until it is full, by the deadline of the answer and within its bytes.
    pub(super) fn read_full(&mut self, buf: &mut [u8]) -> Result<(), RelayError> {
        self.budget = self.budget.checked_sub(buf.len()).ok_or_else(|| RelayError::Protocol("the answer of the database is over the cap of its bytes".to_string()))?;
        let mut done = 0;
        while done < buf.len() {
            if self.ahead_at < self.ahead.len() {
                let take = (self.ahead.len() - self.ahead_at).min(buf.len() - done);
                buf[done..done + take].copy_from_slice(&self.ahead[self.ahead_at..self.ahead_at + take]);
                self.ahead_at += take;
                done += take;
                continue;
            }
            let left = self.deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(|| RelayError::Timeout("the database did not answer in time".to_string()))?;
            self.stream.set_read_timeout(left)?;
            let rest = buf.len() - done;
            let read = if rest >= AHEAD_BYTES {
                let read = self.stream.read(&mut buf[done..]);
                if let Ok(count) = &read {
                    done += *count;
                }
                read
            } else {
                self.ahead.resize(AHEAD_BYTES, 0);
                self.ahead_at = 0;
                let read = self.stream.read(&mut self.ahead);
                self.ahead.truncate(read.as_ref().map_or(0, |count| *count));
                read
            };
            match read {
                Ok(0) => return Err(RelayError::Io("the database closed the connection".to_string())),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(map_io_err(error)),
            }
        }
        Ok(())
    }

    /// The length and the number of the next packet; a number that is not the next one is a failure.
    pub(super) fn read_header(&mut self) -> Result<(usize, u8), RelayError> {
        let mut header = [0u8; 4];
        self.read_full(&mut header)?;
        if header[3] != self.next_seq {
            return Err(RelayError::Protocol("a packet of the database is out of order".to_string()));
        }
        self.next_seq = self.next_seq.wrapping_add(1);
        Ok((usize::from(header[0]) | (usize::from(header[1]) << 8) | (usize::from(header[2]) << 16), header[3]))
    }

    pub(super) fn read_packet(&mut self) -> Result<(u8, Vec<u8>), RelayError> {
        let mut out = Vec::new();
        loop {
            let (len, seq) = self.read_header()?;
            if out.len().saturating_add(len) > MAX_MESSAGE_LEN {
                return Err(RelayError::Protocol("MySQL response exceeds maximum message cap".to_string()));
            }
            let start = out.len();
            out.resize(start + len, 0);
            let mut part = std::mem::take(&mut out);
            self.read_full(&mut part[start..])?;
            out = part;
            if len < MAX_PACKET_LEN {
                return Ok((seq, out));
            }
        }
    }

    /// Starts the time and the bytes of one answer; the connection counts as unusable until the answer was read to its end.
    pub(super) fn begin(&mut self, time: Duration, bytes: usize) {
        self.deadline = Instant::now() + time;
        self.budget = bytes;
        self.dirty = true;
    }

    /// The answer was read to its end, and the server said `status`. A further result that nobody reads, or a transaction that is still
    /// open, leaves the connection unusable.
    fn end(&mut self, status: u16) -> Result<(), RelayError> {
        if status & SERVER_MORE_RESULTS_EXISTS != 0 {
            return Err(RelayError::Protocol("the statement gives more than one result".to_string()));
        }
        self.dirty = status & SERVER_STATUS_IN_TRANS != 0;
        Ok(())
    }

    /// The answer that was begun is read to its end.
    pub(super) fn clean(&mut self) {
        self.dirty = false;
    }

    pub(super) fn number(&self) -> u32 {
        self.number
    }

    /// Waits up to `time` for the first byte of what comes next; false when there is none yet.
    pub(super) fn ready(&mut self, time: Duration) -> Result<bool, RelayError> {
        if self.ahead_at < self.ahead.len() {
            return Ok(true);
        }
        self.stream.set_read_timeout(time)?;
        self.ahead.resize(AHEAD_BYTES, 0);
        self.ahead_at = 0;
        let read = self.stream.read(&mut self.ahead);
        self.ahead.truncate(read.as_ref().map_or(0, |count| *count));
        match read {
            Ok(0) => Err(RelayError::Io("the database closed the connection".to_string())),
            Ok(_) => Ok(true),
            Err(error) if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => Ok(false),
            Err(error) => Err(map_io_err(error)),
        }
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// More time for an answer that goes on.
    pub(super) fn extend(&mut self, time: Duration) {
        self.deadline = Instant::now() + time;
    }

    /// Puts the session back to what it was after the login: a transaction is rolled back, variables, temporary tables, locks and
    /// prepared statements go.
    pub(super) fn reset_session(&mut self) -> Result<(), RelayError> {
        self.begin(self.timeout, MAX_PACKET_LEN);
        let _ = self.write_packet(0, &[COM_RESET_CONNECTION])?;
        let (_, pkt) = self.read_packet()?;
        match pkt.first().copied() {
            Some(0x00) => self.end(parse_ok_packet(&pkt)?.2),
            Some(0xFF) => Err(parse_err_packet(&pkt, true)),
            _ => Err(RelayError::Protocol("unexpected answer to a reset".to_string())),
        }
    }

    /// Makes `database` the one of the session. A reset leaves the one that was chosen last.
    pub(super) fn select_database(&mut self, database: &str) -> Result<(), RelayError> {
        self.begin(self.timeout, MAX_PACKET_LEN);
        let _ = self.write_packet(0, &[&[COM_INIT_DB][..], database.as_bytes()].concat())?;
        let (_, pkt) = self.read_packet()?;
        match pkt.first().copied() {
            Some(0x00) => self.end(parse_ok_packet(&pkt)?.2),
            Some(0xFF) => Err(parse_err_packet(&pkt, true)),
            _ => Err(RelayError::Protocol("unexpected answer to the choice of a database".to_string())),
        }
    }

    pub(super) fn version(&self) -> &str {
        &self.version
    }

    /// The kind of server that greeted.
    pub(super) fn server(&self) -> Server {
        Server::of(&self.version)
    }

    /// Whether the server refuses the writes of a session that is set `READ ONLY`. A gateway in front of a server may greet in another name,
    /// so the server is asked too, once for each connection.
    fn keeps_read_only(&mut self) -> Result<bool, RelayError> {
        if self.server().keeps_read_only() && !self.asked {
            let answer = self.com_query("SELECT VERSION(), @@version_comment", 1)?;
            self.heard(answer.rows.iter().flatten());
        }
        Ok(self.server().keeps_read_only())
    }

    /// Takes what the server says about itself; the kind stays the one it is when one of the names says it.
    fn heard<'a>(&mut self, said: impl Iterator<Item = &'a BindValue>) {
        self.asked = true;
        let text = |cell: &BindValue| match cell {
            BindValue::Text(text) => Some(text.clone()),
            BindValue::Blob(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        };
        let other = said.filter_map(text).find(|text| Server::of(text) != self.server());
        if let Some(other) = other.filter(|_| self.server() == Server::MySql) {
            self.version = other.chars().filter(|c| !c.is_control()).take(64).collect();
        }
    }

    /// Makes the session one that writes nothing: the server refuses it, or its user has no right to.
    ///
    /// # Errors
    ///
    /// The error of the server; [`RelayError::BadConfig`] for a user who may write on a server that does not keep `READ ONLY`.
    pub(super) fn only_read(&mut self) -> Result<(), RelayError> {
        if self.keeps_read_only()? {
            return self.com_query("SET SESSION TRANSACTION READ ONLY", 1).map(|_| ());
        }
        self.has_reading_rights()
    }

    /// As [`dialect::only_reads`].
    pub(super) fn has_reading_rights(&mut self) -> Result<(), RelayError> {
        dialect::only_reads(&mut |question| {
            let answer = self.com_query(question, 200)?;
            if answer.truncated {
                return Err(RelayError::BadConfig("the database user has more than 200 lines of rights: give it SELECT alone".to_string()));
            }
            dialect::lines(&answer.rows)
        })
    }

    pub(super) fn is_mariadb(&self) -> bool {
        self.version.contains("MariaDB")
    }

    fn tcp(dialer: &Dialer) -> Result<TcpStream, RelayError> {
        let addresses = (dialer.host.as_str(), dialer.port).to_socket_addrs().map_err(|_| RelayError::Io(format!("the name {} is not found", dialer.host)))?;
        // `localhost` is ::1 first on many machines and the server listens on 127.0.0.1: every address is tried.
        let mut last = RelayError::Io(format!("the name {} has no address", dialer.host));
        for address in addresses.take(8) {
            match TcpStream::connect_timeout(&address, dialer.timeout) {
                Ok(tcp) => return Ok(tcp),
                Err(error) => {
                    last = match error.kind() {
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => RelayError::Timeout(format!("{address} does not answer (a firewall, or the host does not take connections from outside)")),
                        io::ErrorKind::ConnectionRefused => RelayError::Io(format!("nothing listens on {address}")),
                        _ => RelayError::Io(format!("{address}: {error}")),
                    }
                }
            }
        }
        Err(last)
    }

    /// The way over the link between the servers. It is looked for anew each time: the list of the network changes without this relay.
    fn linked(link: &ServerLink, timeout: Duration) -> Result<WireStream, RelayError> {
        let (root, site) = link.place.as_ref().ok_or_else(|| RelayError::BadConfig("a database of another server of the network cannot be one of several servers".to_string()))?;
        let pipe = pipe::way(root, &link.server).map_err(RelayError::Io)?.open(site).map_err(|error| if error.kind() == io::ErrorKind::TimedOut { RelayError::Timeout(error.to_string()) } else { RelayError::Io(error.to_string()) })?;
        let _ = pipe.set_write_time(timeout);
        Ok(WireStream::Link(Box::new(pipe)))
    }

    fn connect(dialer: &Dialer, login: Login) -> Result<MySqlConn, RelayError> {
        let stream = if let Some(link) = &dialer.link {
            MySqlConn::linked(link, dialer.timeout)?
        } else {
            let tcp = MySqlConn::tcp(dialer)?;
            let _ = tcp.set_write_timeout(Some(dialer.timeout));
            let _ = tcp.set_nodelay(true);
            WireStream::Plain(tcp)
        };
        let mut conn = MySqlConn {
            stream,
            ahead: Vec::new(),
            ahead_at: 0,
            next_seq: 0,
            deprecate_eof: false,
            version: String::new(),
            asked: false,
            number: 0,
            timeout: dialer.timeout,
            deadline: Instant::now(),
            budget: 0,
            dirty: true,
            closed: false,
        };
        conn.begin(dialer.timeout, MAX_MESSAGE_LEN);
        let (_, hs_pkt) = conn.read_packet()?;
        let hs = parse_handshake_v10(&hs_pkt)?;
        conn.version = hs.version;
        conn.number = hs.number;
        let mut caps = CLIENT_LONG_PASSWORD | CLIENT_LONG_FLAG | CLIENT_PROTOCOL_41 | CLIENT_TRANSACTIONS | CLIENT_SECURE_CONNECTION | CLIENT_MULTI_RESULTS | CLIENT_PLUGIN_AUTH | login.flags;
        if dialer.database.is_some() {
            caps |= CLIENT_CONNECT_WITH_DB;
        }
        if login.deprecate_eof && (hs.capabilities & CLIENT_DEPRECATE_EOF) != 0 {
            caps |= CLIENT_DEPRECATE_EOF;
            conn.deprecate_eof = true;
        }
        let mut next_seq = conn.next_seq;
        let start = |caps: u32| {
            let mut head = Vec::with_capacity(128);
            head.extend_from_slice(&caps.to_le_bytes());
            head.extend_from_slice(&(MAX_PACKET_LEN as u32).to_le_bytes());
            head.push(login.charset);
            head.extend_from_slice(&[0u8; 23]);
            head
        };
        if let Some(tls) = &dialer.tls {
            if (hs.capabilities & CLIENT_SSL) == 0 {
                return Err(RelayError::Tls("the database offers no TLS: it has to be switched on there, or the connection is set to plaintext on purpose".to_string()));
            }
            caps |= CLIENT_SSL;
            next_seq = conn.write_packet(next_seq, &start(caps))?;
            // Nothing that came before the handshake may count as sent under TLS.
            if conn.ahead_at < conn.ahead.len() {
                return Err(RelayError::Protocol("the database sent bytes before the TLS handshake".to_string()));
            }
            let server_name = ServerName::try_from(dialer.host.clone()).map_err(|_| RelayError::Tls("the host is no name a certificate can have".to_string()))?;
            let client = ClientConnection::new(Arc::clone(tls), server_name).map_err(|e| RelayError::Tls(format!("TLS client init failed: {e}")))?;
            let tcp = std::mem::replace(&mut conn.stream, WireStream::Closed).into_plain()?;
            let mut stream = StreamOwned::new(client, tcp);
            while stream.conn.is_handshaking() {
                stream.conn.complete_io(&mut Until { tcp: &mut stream.sock, deadline: conn.deadline }).map_err(|error| tls_failure(&dialer.host, &error))?;
            }
            let _ = stream.sock.set_write_timeout(Some(dialer.timeout));
            conn.stream = WireStream::Tls(Box::new(stream));
        }
        let plugin = if hs.plugin.is_empty() { "mysql_native_password".to_string() } else { hs.plugin };
        // A plugin that this client does not know is answered with an empty reply: the server then names the one of the user.
        let auth = auth_response_for(&plugin, dialer.password.as_bytes(), &hs.salt).unwrap_or_default();
        let mut resp = start(caps);
        resp.extend_from_slice(dialer.user.as_bytes());
        resp.push(0);
        write_lenenc_bytes(&mut resp, &auth);
        if let Some(db) = &dialer.database {
            resp.extend_from_slice(db.as_bytes());
            resp.push(0);
        }
        resp.extend_from_slice(plugin.as_bytes());
        resp.push(0);
        let _ = conn.write_packet(next_seq, &resp)?;
        conn.finish_auth(&plugin, dialer.password.as_bytes())?;
        conn.dirty = false;
        Ok(conn)
    }

    fn finish_auth(&mut self, initial_plugin: &str, password: &[u8]) -> Result<(), RelayError> {
        let mut current_plugin = initial_plugin.to_string();
        let mut switches = 0usize;
        loop {
            let (srv_seq, pkt) = self.read_packet()?;
            let first = pkt.first().copied().ok_or_else(|| RelayError::Auth("empty MySQL auth reply".to_string()))?;
            match first {
                0x00 => return Ok(()),
                0xFF => return Err(parse_err_packet(&pkt, true)),
                0xFE => {
                    switches += 1;
                    if switches > MAX_AUTH_SWITCHES {
                        return Err(RelayError::Auth("too many MySQL auth plugin switches".to_string()));
                    }
                    let mut pos = 1;
                    let plugin_bytes = read_nul_bytes(&pkt, &mut pos)?;
                    current_plugin = String::from_utf8_lossy(plugin_bytes).to_string();
                    let salt_raw = pkt.get(pos..).unwrap_or(&[]);
                    let salt = match salt_raw.iter().position(|b| *b == 0) {
                        Some(nul) => &salt_raw[..nul],
                        None => salt_raw,
                    };
                    let reply = auth_response_for(&current_plugin, password, salt)?;
                    let _ = self.write_packet(srv_seq.wrapping_add(1), &reply)?;
                }
                0x01 if current_plugin == "caching_sha2_password" => match pkt.get(1).copied() {
                    Some(0x03) => {
                        // Fast auth succeeded; next packet is OK or ERR.
                    }
                    Some(0x04) => {
                        if !self.stream.is_sealed() {
                            return Err(RelayError::Tls("caching_sha2_password full auth requires TLS".to_string()));
                        }
                        let mut pw_nul = Zeroizing::new(Vec::with_capacity(password.len() + 1));
                        pw_nul.extend_from_slice(password);
                        pw_nul.push(0);
                        let _ = self.write_packet(srv_seq.wrapping_add(1), &pw_nul)?;
                    }
                    _ => return Err(RelayError::Auth("unexpected caching_sha2_password state".to_string())),
                },
                _ => return Err(RelayError::Auth("unexpected MySQL authentication response".to_string())),
            }
        }
    }

    pub(super) fn ping(&mut self) -> Result<(), RelayError> {
        self.begin(self.timeout, MAX_PACKET_LEN);
        let _ = self.write_packet(0, &[COM_PING])?;
        let (_, pkt) = self.read_packet()?;
        match pkt.first().copied() {
            Some(0x00) => {
                let (_, _, status) = parse_ok_packet(&pkt)?;
                self.end(status)
            }
            Some(0xFF) => Err(parse_err_packet(&pkt, true)),
            _ => Err(RelayError::Protocol("unexpected MySQL ping response".to_string())),
        }
    }

    /// A count of columns that a result can have.
    fn columns_of(pkt: &[u8]) -> Result<usize, RelayError> {
        let mut pos = 0;
        let count = read_lenenc_int(pkt, &mut pos)?;
        if count == 0 || count > MAX_COLUMNS || pos != pkt.len() {
            return Err(RelayError::Protocol("the database names a count of columns that no result has".to_string()));
        }
        usize::try_from(count).map_err(|_| RelayError::Protocol("a count of columns".to_string()))
    }

    fn read_columns(&mut self, count: usize) -> Result<Vec<ColumnDef>, RelayError> {
        let mut cols = Vec::with_capacity(count);
        for _ in 0..count {
            let (_, pkt) = self.read_packet()?;
            if pkt.first() == Some(&0xFF) {
                return Err(parse_err_packet(&pkt, true));
            }
            cols.push(parse_column_def(&pkt)?);
        }
        if !self.deprecate_eof {
            let (_, eof) = self.read_packet()?;
            if !is_eof_packet(&eof, false) {
                return Err(RelayError::Protocol("expected EOF after MySQL column definitions".to_string()));
            }
        }
        Ok(cols)
    }

    /// The answer to a query or to the run of a prepared statement: an OK, an error, or rows in the text or the binary form.
    fn read_result(&mut self, row_cap: usize, binary: bool) -> Result<QueryResult, RelayError> {
        let (_, first) = self.read_packet()?;
        match first.first().copied() {
            Some(0x00) => {
                let (affected, last_id, status) = parse_ok_packet(&first)?;
                self.end(status)?;
                return Ok(QueryResult::empty_ok(affected, last_id));
            }
            Some(0xFF) => {
                // An error packet is a whole answer. What the statement left open is not known, so the server is asked nothing more
                // than the next statement, which carries the status again.
                self.dirty = false;
                return Err(parse_err_packet(&first, true));
            }
            Some(0xFB) => return Err(RelayError::Protocol("the database asks for a file of this machine".to_string())),
            None => return Err(RelayError::Protocol("empty MySQL query reply".to_string())),
            Some(_) => {}
        }
        let count = MySqlConn::columns_of(&first)?;
        let cols = self.read_columns(count)?;
        let columns: Vec<Column> = cols.iter().map(|c| Column { name: c.name.clone(), org_name: c.org_name.clone(), sql_type: sql_type_name(c.col_type).to_string() }).collect();
        let bitmap_len = (count + 7 + 2) / 8;
        let mut rows = Vec::new();
        loop {
            let (_, pkt) = self.read_packet()?;
            if pkt.first() == Some(&0xFF) {
                self.dirty = false;
                return Err(parse_err_packet(&pkt, true));
            }
            if is_eof_packet(&pkt, self.deprecate_eof) {
                let status = end_status(&pkt, self.deprecate_eof)?;
                self.end(status)?;
                return Ok(QueryResult { columns, rows, affected: 0, last_insert_id: None, truncated: false, found: None });
            }
            if rows.len() >= row_cap {
                // The rest is not read: the connection stays marked as unusable and closes.
                return Ok(QueryResult { columns, rows, affected: 0, last_insert_id: None, truncated: true, found: None });
            }
            let mut row = Vec::with_capacity(count);
            let mut pos = 0;
            if binary {
                if pkt.first() != Some(&0x00) || pkt.len() < 1 + bitmap_len {
                    return Err(RelayError::Protocol("a binary row that is cut or has another start".to_string()));
                }
                let bitmap = &pkt[1..1 + bitmap_len];
                pos = 1 + bitmap_len;
                for (at, col) in cols.iter().enumerate() {
                    let bit = at + 2;
                    row.push(if bitmap[bit / 8] & (1 << (bit % 8)) != 0 { BindValue::Null } else { decode_binary_cell(col, &pkt, &mut pos)? });
                }
            } else {
                for col in &cols {
                    if pkt.get(pos) == Some(&0xFB) {
                        pos += 1;
                        row.push(BindValue::Null);
                    } else {
                        row.push(decode_text_cell(col, read_lenenc_bytes(&pkt, &mut pos)?));
                    }
                }
            }
            if pos != pkt.len() {
                return Err(RelayError::Protocol("a row is longer than its columns".to_string()));
            }
            rows.push(row);
        }
    }

    pub(super) fn com_query(&mut self, sql: &str, row_cap: usize) -> Result<QueryResult, RelayError> {
        self.begin(self.timeout, MAX_ANSWER_BYTES);
        let mut payload = Vec::with_capacity(1 + sql.len());
        payload.push(COM_QUERY);
        payload.extend_from_slice(sql.as_bytes());
        let _ = self.write_packet(0, &payload)?;
        self.read_result(row_cap, false)
    }

    /// Lets the server read `sql`; the number of the prepared statement and the count of its values.
    fn com_stmt_prepare(&mut self, sql: &str) -> Result<(u32, usize), RelayError> {
        self.begin(self.timeout, MAX_ANSWER_BYTES);
        let mut prep = Vec::with_capacity(1 + sql.len());
        prep.push(COM_STMT_PREPARE);
        prep.extend_from_slice(sql.as_bytes());
        let _ = self.write_packet(0, &prep)?;

        let (_, ok_pkt) = self.read_packet()?;
        match ok_pkt.first().copied() {
            Some(0x00) => {}
            Some(0xFF) => {
                self.dirty = false;
                return Err(parse_err_packet(&ok_pkt, true));
            }
            _ => return Err(RelayError::Protocol("unexpected COM_STMT_PREPARE reply".to_string())),
        }
        if ok_pkt.len() < 12 {
            return Err(RelayError::Protocol("truncated COM_STMT_PREPARE_OK".to_string()));
        }
        let mut pos = 1;
        let stmt_id = read_u32_le(&ok_pkt, &mut pos)?;
        let num_columns = read_u16_le(&ok_pkt, &mut pos)? as usize;
        let num_params = read_u16_le(&ok_pkt, &mut pos)? as usize;

        if num_params > 0 {
            let _ = self.read_columns(num_params)?;
        }
        if num_columns > 0 {
            let _ = self.read_columns(num_columns)?;
        }
        Ok((stmt_id, num_params))
    }

    /// The server drops a prepared statement; it does not answer.
    fn com_stmt_close(&mut self, stmt_id: u32) {
        let mut close_pkt = [0u8; 5];
        close_pkt[0] = COM_STMT_CLOSE;
        close_pkt[1..5].copy_from_slice(&stmt_id.to_le_bytes());
        if self.write_packet(0, &close_pkt).is_err() {
            self.dirty = true;
        }
    }

    fn com_stmt_execute(&mut self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let (stmt_id, num_params) = self.com_stmt_prepare(sql)?;
        let result = (|| -> Result<QueryResult, RelayError> {
            if args.len() != num_params {
                self.dirty = false;
                return Err(RelayError::BadRequest(format!("expected {num_params} arguments, got {}", args.len())));
            }
            let mut exec = Vec::with_capacity(32 + args.len() * 16);
            exec.push(COM_STMT_EXECUTE);
            exec.extend_from_slice(&stmt_id.to_le_bytes());
            exec.push(0); // CURSOR_TYPE_NO_CURSOR
            exec.extend_from_slice(&1u32.to_le_bytes()); // iteration_count = 1
            if num_params > 0 {
                let bitmap_len = (num_params + 7) / 8;
                let mut bitmap = vec![0u8; bitmap_len];
                for (i, arg) in args.iter().enumerate() {
                    if matches!(arg, BindValue::Null) {
                        bitmap[i / 8] |= 1 << (i % 8);
                    }
                }
                exec.extend_from_slice(&bitmap);
                exec.push(1); // new_params_bound_flag
                for arg in args {
                    let type_byte = match arg {
                        BindValue::Null => MYSQL_TYPE_NULL,
                        BindValue::Int(_) => MYSQL_TYPE_LONGLONG,
                        BindValue::Float(_) => MYSQL_TYPE_DOUBLE,
                        BindValue::Text(_) => MYSQL_TYPE_VAR_STRING,
                        BindValue::Decimal(_) => MYSQL_TYPE_NEWDECIMAL,
                        BindValue::Blob(_) => MYSQL_TYPE_BLOB,
                    };
                    exec.push(type_byte);
                    exec.push(0); // signed
                }
                for arg in args {
                    match arg {
                        BindValue::Null => {}
                        BindValue::Int(v) => exec.extend_from_slice(&v.to_le_bytes()),
                        BindValue::Float(v) => exec.extend_from_slice(&v.to_le_bytes()),
                        BindValue::Text(s) | BindValue::Decimal(s) => write_lenenc_bytes(&mut exec, s.as_bytes()),
                        BindValue::Blob(b) => write_lenenc_bytes(&mut exec, b),
                    }
                }
            }
            let _ = self.write_packet(0, &exec)?;

            self.read_result(row_cap, true)
        })();

        if !self.dirty {
            self.com_stmt_close(stmt_id);
        }
        result
    }

    /// Says goodbye, unless an answer is still on its way.
    fn quit(&mut self) {
        if !self.closed && !self.dirty {
            self.closed = true;
            let _ = self.write_packet(0, &[COM_QUIT]);
        }
    }
}

impl Drop for MySqlConn {
    fn drop(&mut self) {
        self.quit();
    }
}

/// Pure-std MySQL / MariaDB v10 backend wrapping one authenticated connection.
/// Wrap in [`super::backend::DbPool`] for concurrent multi-connection pooling.
pub struct MySqlBackend {
    conn: Mutex<Session>,
}

/// A connection and how its session is set.
struct Session {
    conn: MySqlConn,
    /// No statement may write here, whatever it is called.
    never_writes: bool,
    /// How the session is set now: the database refuses a write.
    read_only: bool,
    /// The statements are ones that visitors ask for.
    visitors: bool,
    /// When the rights of the user were last looked at, on a server that does not keep `READ ONLY`.
    looked: Instant,
}

/// How long the rights of a user count before they are asked for again, where they are what stops a write.
const RIGHTS_AGAIN: Duration = Duration::from_secs(60);

impl Session {
    /// Sets the session so that the database itself refuses a write (error 1792), or takes one. Where it would not, the setting is left alone
    /// and the user of the statements of visitors has no right to write at all, whatever a statement is approved as.
    fn set_read_only(&mut self, read_only: bool) -> Result<(), RelayError> {
        if !self.conn.server().keeps_read_only() {
            if self.visitors && self.looked.elapsed() >= RIGHTS_AGAIN {
                self.conn.has_reading_rights()?;
                self.looked = Instant::now();
            }
            return Ok(());
        }
        if self.read_only != read_only {
            self.conn.com_query(if read_only { "SET SESSION TRANSACTION READ ONLY" } else { "SET SESSION TRANSACTION READ WRITE" }, 1)?;
            self.read_only = read_only;
        }
        Ok(())
    }

    fn ask(&mut self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        if args.is_empty() { self.conn.com_query(sql, row_cap) } else { self.conn.com_stmt_execute(sql, args, row_cap) }
    }

    fn execute(&mut self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let said = dialect::of_visitor(self.conn.server(), sql);
        let mut result = self.ask(said.as_ref().map_or(sql, |said| &said.text), args, row_cap.max(1))?;
        // The server knows the number until the next statement of this connection. After an answer that was cut the connection is closed.
        if !result.truncated && !result.columns.is_empty() && counts_all(sql) {
            let answer = match said.and_then(|said| said.count) {
                // The rows are there; a list that cannot be counted (two columns of one name) has no number, and is an answer all the same.
                Some((count, values)) => match self.ask(&count, args.get(..values).unwrap_or(args), 1) {
                    Err(error) if !error.is_connection_error() => return Ok(result),
                    answer => answer?,
                },
                None => self.conn.com_query("SELECT FOUND_ROWS()", 1)?,
            };
            result.found = match answer.rows.into_iter().flatten().next() {
                Some(BindValue::Int(count)) => u64::try_from(count).ok(),
                _ => None,
            };
        }
        Ok(result)
    }
}

/// Whether a statement asks for the number of its rows without `LIMIT`.
fn counts_all(sql: &str) -> bool {
    static WORD: &str = "SQL_CALC_FOUND_ROWS";
    sql.as_bytes().windows(WORD.len()).any(|part| part.eq_ignore_ascii_case(WORD.as_bytes())) && crate::sqlgate::tokens::tokens(sql).iter().any(|token| token.is(&[WORD]))
}

/// The sql_mode of a session for visitors: the one of the server, always strict, so that a value that does not fit is an error and is not
/// cut and answered as saved. The modes that change how a text is read go, and so do the names that stand for several of them.
fn visitor_mode(server: &str) -> String {
    static GONE: [&str; 10] = ["ANSI_QUOTES", "NO_BACKSLASH_ESCAPES", "ANSI", "ORACLE", "MSSQL", "DB2", "MAXDB", "POSTGRESQL", "MYSQL323", "MYSQL40"];
    let mut modes: Vec<&str> = server.split(',').map(str::trim).filter(|mode| !mode.is_empty() && mode.bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_') && !GONE.contains(mode)).collect();
    for needed in ["STRICT_TRANS_TABLES", "NO_ENGINE_SUBSTITUTION"] {
        if !modes.contains(&needed) {
            modes.push(needed);
        }
    }
    modes.join(",")
}

impl std::fmt::Debug for MySqlBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MySqlBackend(..)")
    }
}

/// What a session of the pool is set to at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionRules {
    /// The database itself refuses every write. Without it, it refuses one of a statement that is approved as a read.
    pub read_only: bool,
    /// The statements are ones that visitors ask for: a server that does not keep `READ ONLY` runs them for a user with SELECT alone, and
    /// for nobody else. Statements of our own need no such wall.
    pub visitors: bool,
    /// The most rows the server gives, one more than the cap of the relay so that a cut is seen.
    pub row_limit: usize,
}

impl MySqlBackend {
    /// Connects and authenticates to a MySQL/MariaDB server.
    ///
    /// # Errors
    ///
    /// Returns a redacted [`RelayError`] if resolution, TCP, TLS, or authentication fails.
    pub fn connect(
        host: &str,
        port: u16,
        user: &str,
        password: Zeroizing<String>,
        database: Option<&str>,
        tls: &TlsMode,
        timeout: Duration,
    ) -> Result<MySqlBackend, RelayError> {
        let conn = Dialer::new(host, port, user, password, database, tls, timeout)?.dial(OWN_LOGIN)?;
        Ok(MySqlBackend { conn: Mutex::new(Session { conn, never_writes: false, read_only: false, visitors: false, looked: Instant::now() }) })
    }

    /// A connection with its session set: the sql_mode of [`visitor_mode`], utf8mb4, each statement its own transaction (a server can have
    /// that switched off, and a write would be rolled back when the connection closes), the limits of time and rows, and read only.
    ///
    /// # Errors
    ///
    /// As [`MySqlBackend::connect`]; a server that refuses the mode, the character set or read only; for visitors, a user who may write on a
    /// server that does not keep read only.
    pub fn open(dialer: &Dialer, rules: SessionRules) -> Result<MySqlBackend, RelayError> {
        let mut conn = dialer.dial(OWN_LOGIN)?;
        conn.com_query("SET NAMES utf8mb4", 1)?;
        let said: Vec<BindValue> = conn.com_query("SELECT @@SESSION.sql_mode, VERSION(), @@version_comment", 1)?.rows.into_iter().flatten().collect();
        conn.heard(said.iter().skip(1));
        let mode = match said.first() {
            Some(BindValue::Text(mode)) => visitor_mode(mode),
            _ => return Err(RelayError::Protocol("the database does not say its sql_mode".to_string())),
        };
        conn.com_query(&format!("SET SESSION autocommit=1, SESSION sql_mode='{mode}', SESSION sql_select_limit={}", rules.row_limit.saturating_add(1)), 1)?;
        let seconds = dialer.timeout.as_secs().max(1);
        // Named differently by the two servers, and missing in old ones: the deadline of the relay stands without it.
        let limit = if conn.is_mariadb() { format!("SET SESSION max_statement_time={seconds}") } else { format!("SET SESSION max_execution_time={}", seconds.saturating_mul(1000)) };
        match conn.com_query(&limit, 1) {
            Err(error) if error.is_connection_error() => return Err(error),
            _ => {}
        }
        if rules.visitors && !conn.server().keeps_read_only() {
            conn.has_reading_rights()?;
        }
        let mut session = Session { conn, never_writes: rules.read_only, read_only: false, visitors: rules.visitors, looked: Instant::now() };
        session.set_read_only(true)?;
        Ok(MySqlBackend { conn: Mutex::new(session) })
    }
}

impl SqlBackend for MySqlBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::MySql
    }

    fn check(&self) -> Result<(), RelayError> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner).conn.ping()
    }

    fn reusable(&self) -> bool {
        !self.conn.lock().unwrap_or_else(PoisonError::into_inner).conn.dirty
    }

    fn prepare(&self, sql: &str) -> Result<(), RelayError> {
        let mut session = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let said = dialect::of_visitor(session.conn.server(), sql);
        let (stmt_id, _) = session.conn.com_stmt_prepare(said.as_ref().map_or(sql, |said| &said.text))?;
        session.conn.clean();
        session.conn.com_stmt_close(stmt_id);
        Ok(())
    }

    fn execute(&self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        // Without a word about the statement it is one of our own.
        let mut session = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let read_only = session.never_writes;
        session.set_read_only(read_only)?;
        session.execute(sql, args, row_cap)
    }

    fn execute_in(&self, ctx: &ExecCtx<'_>, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let mut session = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let read_only = session.never_writes || ctx.kind != Kind::Write;
        session.set_read_only(read_only)?;
        session.execute(sql, args, row_cap)
    }

    fn into_transaction(self: Box<Self>) -> Result<Box<dyn Transaction>, RelayError> {
        let mut session = self.conn.into_inner().unwrap_or_else(PoisonError::into_inner);
        if session.never_writes {
            return Err(RelayError::Denied { code: "AZ_DENIED_TRANSACTION", message: "visitors do not write to this database, so there is nothing to save".to_string() });
        }
        session.set_read_only(false)?;
        // The time of a transaction is kept by the relay. Should that ever stand still, the database closes the connection by itself.
        session.conn.com_query("SET SESSION wait_timeout=15", 1)?;
        session.conn.com_query("START TRANSACTION", 1)?;
        Ok(Box::new(session))
    }
}

/// Inside a transaction that writes the server cannot be told that one statement only reads: the kind of the approved statement stands alone.
impl Transaction for Session {
    fn execute_in(&mut self, _ctx: &ExecCtx<'_>, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        self.execute(sql, args, row_cap)
    }

    fn end(mut self: Box<Self>, save: bool) -> Result<(), RelayError> {
        self.conn.com_query(if save { "COMMIT" } else { "ROLLBACK" }, 1).map(|_| ())
    }
}

#[cfg(test)]
#[path = "mysql_test.rs"]
mod tests;
