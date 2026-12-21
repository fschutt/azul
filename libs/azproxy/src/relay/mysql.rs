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
    time::Duration,
};

use azul_crypto::compat::sha256;
use rustls::{
    pki_types::{pem::PemObject, CertificateDer, ServerName},
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
};
use zeroize::Zeroizing;

use super::backend::{BackendKind, BindValue, Column, QueryResult, RelayError, SqlBackend, TlsMode};

/// Maximum single MySQL packet payload (16 MiB - 1).
const MAX_PACKET_LEN: usize = 0x00FF_FFFF;
/// Maximum reassembled multi-packet message (32 MiB).
const MAX_MESSAGE_LEN: usize = 32 * 1024 * 1024;
/// Maximum AuthSwitchRequest rounds before aborting handshake.
const MAX_AUTH_SWITCHES: usize = 3;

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
const COM_QUERY: u8 = 0x03;
const COM_PING: u8 = 0x0E;
const COM_STMT_PREPARE: u8 = 0x16;
const COM_STMT_EXECUTE: u8 = 0x17;
const COM_STMT_CLOSE: u8 = 0x19;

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
    Closed,
}

impl Read for WireStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            WireStream::Plain(s) => s.read(buf),
            WireStream::Tls(s) => s.read(buf),
            WireStream::Closed => Err(io::Error::new(io::ErrorKind::NotConnected, "stream closed")),
        }
    }
}

impl Write for WireStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            WireStream::Plain(s) => s.write(buf),
            WireStream::Tls(s) => s.write(buf),
            WireStream::Closed => Err(io::Error::new(io::ErrorKind::NotConnected, "stream closed")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            WireStream::Plain(s) => s.flush(),
            WireStream::Tls(s) => s.flush(),
            WireStream::Closed => Ok(()),
        }
    }
}

impl WireStream {
    fn is_tls(&self) -> bool {
        matches!(self, WireStream::Tls(_))
    }

    fn into_plain(self) -> Result<TcpStream, RelayError> {
        match self {
            WireStream::Plain(tcp) => Ok(tcp),
            WireStream::Tls(_) => Err(RelayError::Tls("TLS already active".to_string())),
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
    let pem = fs::read(path).map_err(|e| RelayError::Tls(format!("cannot read CA file: {e}")))?;
    let mut store = RootCertStore::empty();
    let mut loaded = 0usize;
    for item in CertificateDer::pem_slice_iter(&pem) {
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

fn build_tls_config(tls: &TlsMode) -> Result<Arc<ClientConfig>, RelayError> {
    let roots = match tls {
        TlsMode::Disabled => return Err(RelayError::Tls("TLS requested while disabled".to_string())),
        TlsMode::VerifySystem => load_system_roots()?,
        TlsMode::VerifyCa(path) => load_ca_certs(path)?,
    };
    let provider = Arc::new(rustls_rustcrypto::provider());
    let config = ClientConfig::builder_with_provider(provider)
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
pub(crate) fn scramble_native_password(password: &[u8], salt: &[u8]) -> Vec<u8> {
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
        "mysql_native_password" | "" => Ok(scramble_native_password(password, salt)),
        "caching_sha2_password" => Ok(scramble_caching_sha2(password, salt)),
        _ => Err(RelayError::Auth("unsupported MySQL authentication plugin".to_string())),
    }
}

fn read_u16_le(data: &[u8], pos: &mut usize) -> Result<u16, RelayError> {
    let end = pos.checked_add(2).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Backend("truncated MySQL u16".to_string()))?;
    let val = u16::from_le_bytes([data[*pos], data[*pos + 1]]);
    *pos = end;
    Ok(val)
}

fn read_u32_le(data: &[u8], pos: &mut usize) -> Result<u32, RelayError> {
    let end = pos.checked_add(4).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Backend("truncated MySQL u32".to_string()))?;
    let val = u32::from_le_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]]);
    *pos = end;
    Ok(val)
}

fn read_u64_le(data: &[u8], pos: &mut usize) -> Result<u64, RelayError> {
    let end = pos.checked_add(8).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Backend("truncated MySQL u64".to_string()))?;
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
    let rest = data.get(*pos..).ok_or_else(|| RelayError::Backend("truncated MySQL string".to_string()))?;
    let nul = rest.iter().position(|b| *b == 0).ok_or_else(|| RelayError::Backend("unterminated MySQL string".to_string()))?;
    let slice = &rest[..nul];
    *pos += nul + 1;
    Ok(slice)
}

fn read_lenenc_int(data: &[u8], pos: &mut usize) -> Result<u64, RelayError> {
    let first = *data.get(*pos).ok_or_else(|| RelayError::Backend("truncated MySQL length-encoded int".to_string()))?;
    *pos += 1;
    match first {
        0..=0xFA => Ok(u64::from(first)),
        0xFC => read_u16_le(data, pos).map(u64::from),
        0xFD => {
            let end = pos.checked_add(3).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Backend("truncated MySQL 3-byte int".to_string()))?;
            let val = u32::from_le_bytes([data[*pos], data[*pos + 1], data[*pos + 2], 0]);
            *pos = end;
            Ok(u64::from(val))
        }
        0xFE => read_u64_le(data, pos),
        _ => Err(RelayError::Backend("invalid MySQL length-encoded integer prefix".to_string())),
    }
}

fn read_lenenc_bytes<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8], RelayError> {
    let len = read_lenenc_int(data, pos)? as usize;
    let end = pos.checked_add(len).filter(|e| *e <= data.len()).ok_or_else(|| RelayError::Backend("truncated MySQL length-encoded bytes".to_string()))?;
    let slice = &data[*pos..end];
    *pos = end;
    Ok(slice)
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
    capabilities: u32,
    salt: Vec<u8>,
    plugin: String,
}

fn parse_handshake_v10(pkt: &[u8]) -> Result<HandshakeV10, RelayError> {
    if pkt.is_empty() {
        return Err(RelayError::Backend("empty MySQL handshake packet".to_string()));
    }
    if pkt[0] == 0xFF {
        return Err(parse_err_packet(pkt, true));
    }
    if pkt[0] != 10 {
        return Err(RelayError::Backend("unsupported MySQL handshake protocol version".to_string()));
    }
    let mut pos = 1;
    let _server_version = read_nul_bytes(pkt, &mut pos)?;
    let _conn_id = read_u32_le(pkt, &mut pos)?;
    if pos + 8 > pkt.len() {
        return Err(RelayError::Backend("truncated MySQL handshake salt part 1".to_string()));
    }
    let mut salt = pkt[pos..pos + 8].to_vec();
    pos += 8;
    // filler
    if pos >= pkt.len() {
        return Err(RelayError::Backend("truncated MySQL handshake filler".to_string()));
    }
    pos += 1;
    let cap_low = u32::from(read_u16_le(pkt, &mut pos)?);
    let mut capabilities = cap_low;
    let mut auth_data_len = 0usize;
    if pos < pkt.len() {
        // charset (1), status_flags (2), cap_high (2), auth_plugin_data_len (1), reserved (10)
        if pos + 16 > pkt.len() {
            return Err(RelayError::Backend("truncated MySQL handshake capabilities".to_string()));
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
            return Err(RelayError::Backend("truncated MySQL handshake salt part 2".to_string()));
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
    Ok(HandshakeV10 { capabilities, salt, plugin })
}

fn parse_err_packet(pkt: &[u8], protocol_41: bool) -> RelayError {
    if pkt.len() < 3 {
        return RelayError::Backend("MySQL error packet".to_string());
    }
    let code = u16::from_le_bytes([pkt[1], pkt[2]]);
    let msg_start = if protocol_41 && pkt.len() >= 9 && pkt[3] == b'#' { 9 } else { 3 };
    let raw_msg = String::from_utf8_lossy(pkt.get(msg_start..).unwrap_or(&[]));
    let msg = sanitize_err_msg(&raw_msg);
    if matches!(code, 1044 | 1045 | 1698 | 1251) {
        RelayError::Auth(format!("MySQL authentication failed (code {code})"))
    } else if msg.is_empty() {
        RelayError::Backend(format!("MySQL error {code}"))
    } else {
        RelayError::Backend(format!("MySQL error {code}: {msg}"))
    }
}

fn parse_ok_packet(pkt: &[u8]) -> Result<(u64, Option<u64>), RelayError> {
    let mut pos = 1;
    let affected = read_lenenc_int(pkt, &mut pos)?;
    let last_insert = read_lenenc_int(pkt, &mut pos)?;
    Ok((affected, (last_insert > 0).then_some(last_insert)))
}

#[derive(Clone, Debug)]
struct ColumnDef {
    name: String,
    col_type: u8,
    flags: u16,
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
    let _org_name = read_lenenc_bytes(pkt, &mut pos)?;
    let _fixed_len = read_lenenc_int(pkt, &mut pos)?;
    let _charset = read_u16_le(pkt, &mut pos)?;
    let _col_len = read_u32_le(pkt, &mut pos)?;
    let col_type = *pkt.get(pos).ok_or_else(|| RelayError::Backend("truncated MySQL column type".to_string()))?;
    pos += 1;
    let flags = read_u16_le(pkt, &mut pos)?;
    Ok(ColumnDef { name: String::from_utf8_lossy(name_bytes).to_string(), col_type, flags })
}

fn is_eof_packet(pkt: &[u8], deprecate_eof: bool) -> bool {
    if deprecate_eof {
        pkt.first() == Some(&0xFE)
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
            let b = *pkt.get(*pos).ok_or_else(|| RelayError::Backend("truncated TINYINT".to_string()))?;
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
            Ok(BindValue::Float(f64::from(f32::from_bits(bits))))
        }
        MYSQL_TYPE_DOUBLE => {
            let bits = read_u64_le(pkt, pos)?;
            Ok(BindValue::Float(f64::from_bits(bits)))
        }
        MYSQL_TYPE_DATE | MYSQL_TYPE_DATETIME | MYSQL_TYPE_TIMESTAMP => {
            let len = *pkt.get(*pos).ok_or_else(|| RelayError::Backend("truncated DATE/DATETIME".to_string()))? as usize;
            *pos += 1;
            if *pos + len > pkt.len() {
                return Err(RelayError::Backend("truncated DATE/DATETIME payload".to_string()));
            }
            let d = &pkt[*pos..*pos + len];
            *pos += len;
            let text = match len {
                0 => "0000-00-00".to_string(),
                4 => format!("{:04}-{:02}-{:02}", u16::from_le_bytes([d[0], d[1]]), d[2], d[3]),
                7 => format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", u16::from_le_bytes([d[0], d[1]]), d[2], d[3], d[4], d[5], d[6]),
                11 => format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:06}",
                    u16::from_le_bytes([d[0], d[1]]),
                    d[2],
                    d[3],
                    d[4],
                    d[5],
                    d[6],
                    u32::from_le_bytes([d[7], d[8], d[9], d[10]])
                ),
                _ => return Err(RelayError::Backend("unexpected DATE/DATETIME length".to_string())),
            };
            Ok(BindValue::Text(text))
        }
        MYSQL_TYPE_TIME => {
            let len = *pkt.get(*pos).ok_or_else(|| RelayError::Backend("truncated TIME".to_string()))? as usize;
            *pos += 1;
            if *pos + len > pkt.len() {
                return Err(RelayError::Backend("truncated TIME payload".to_string()));
            }
            let d = &pkt[*pos..*pos + len];
            *pos += len;
            let text = match len {
                0 => "00:00:00".to_string(),
                8 => {
                    let sign = if d[0] != 0 { "-" } else { "" };
                    let days = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
                    let hours = days.saturating_mul(24).saturating_add(u32::from(d[5]));
                    format!("{sign}{hours:02}:{:02}:{:02}", d[6], d[7])
                }
                12 => {
                    let sign = if d[0] != 0 { "-" } else { "" };
                    let days = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
                    let hours = days.saturating_mul(24).saturating_add(u32::from(d[5]));
                    let micros = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
                    format!("{sign}{hours:02}:{:02}:{:02}.{micros:06}", d[6], d[7])
                }
                _ => return Err(RelayError::Backend("unexpected TIME length".to_string())),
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

struct MySqlConn {
    stream: WireStream,
    deprecate_eof: bool,
    closed: bool,
}

impl MySqlConn {
    fn write_packet(&mut self, mut seq: u8, payload: &[u8]) -> Result<u8, RelayError> {
        let mut offset = 0;
        loop {
            let chunk_len = (payload.len() - offset).min(MAX_PACKET_LEN);
            let mut header = [0u8; 4];
            header[0] = (chunk_len & 0xFF) as u8;
            header[1] = ((chunk_len >> 8) & 0xFF) as u8;
            header[2] = ((chunk_len >> 16) & 0xFF) as u8;
            header[3] = seq;
            self.stream.write_all(&header).map_err(map_io_err)?;
            if chunk_len > 0 {
                self.stream.write_all(&payload[offset..offset + chunk_len]).map_err(map_io_err)?;
            }
            seq = seq.wrapping_add(1);
            offset += chunk_len;
            if chunk_len < MAX_PACKET_LEN {
                break;
            }
        }
        self.stream.flush().map_err(map_io_err)?;
        Ok(seq)
    }

    fn read_packet(&mut self) -> Result<(u8, Vec<u8>), RelayError> {
        let mut out = Vec::new();
        let mut last_seq;
        loop {
            let mut header = [0u8; 4];
            self.stream.read_exact(&mut header).map_err(map_io_err)?;
            let len = usize::from(header[0]) | (usize::from(header[1]) << 8) | (usize::from(header[2]) << 16);
            last_seq = header[3];
            if out.len().saturating_add(len) > MAX_MESSAGE_LEN {
                return Err(RelayError::Backend("MySQL response exceeds maximum message cap".to_string()));
            }
            let start = out.len();
            out.resize(start + len, 0);
            if len > 0 {
                self.stream.read_exact(&mut out[start..start + len]).map_err(map_io_err)?;
            }
            if len < MAX_PACKET_LEN {
                break;
            }
        }
        Ok((last_seq, out))
    }

    fn connect(
        host: &str,
        port: u16,
        user: &str,
        password: &Zeroizing<String>,
        database: Option<&str>,
        tls: &TlsMode,
        timeout: Duration,
    ) -> Result<MySqlConn, RelayError> {
        let addr = (host, port)
            .to_socket_addrs()
            .map_err(|_| RelayError::Io("cannot resolve MySQL host".to_string()))?
            .next()
            .ok_or_else(|| RelayError::Io("MySQL host resolved to no addresses".to_string()))?;
        let tcp = TcpStream::connect_timeout(&addr, timeout).map_err(map_io_err)?;
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));
        let _ = tcp.set_nodelay(true);

        let mut conn = MySqlConn { stream: WireStream::Plain(tcp), deprecate_eof: false, closed: false };
        let (srv_seq, hs_pkt) = conn.read_packet()?;
        let hs = parse_handshake_v10(&hs_pkt)?;
        let mut next_seq = srv_seq.wrapping_add(1);

        let mut client_caps = CLIENT_LONG_PASSWORD
            | CLIENT_FOUND_ROWS
            | CLIENT_LONG_FLAG
            | CLIENT_PROTOCOL_41
            | CLIENT_TRANSACTIONS
            | CLIENT_SECURE_CONNECTION
            | CLIENT_MULTI_RESULTS
            | CLIENT_PLUGIN_AUTH;
        if database.is_some() {
            client_caps |= CLIENT_CONNECT_WITH_DB;
        }
        if (hs.capabilities & CLIENT_DEPRECATE_EOF) != 0 {
            client_caps |= CLIENT_DEPRECATE_EOF;
            conn.deprecate_eof = true;
        }

        if !matches!(tls, TlsMode::Disabled) {
            if (hs.capabilities & CLIENT_SSL) == 0 {
                return Err(RelayError::Tls("MySQL server does not advertise TLS support".to_string()));
            }
            client_caps |= CLIENT_SSL;
            let mut ssl_req = Vec::with_capacity(32);
            ssl_req.extend_from_slice(&client_caps.to_le_bytes());
            ssl_req.extend_from_slice(&(MAX_PACKET_LEN as u32).to_le_bytes());
            ssl_req.push(CHARSET_UTF8MB4);
            ssl_req.extend_from_slice(&[0u8; 23]);
            next_seq = conn.write_packet(next_seq, &ssl_req)?;

            let tls_cfg = build_tls_config(tls)?;
            let server_name = ServerName::try_from(host.to_string()).map_err(|_| RelayError::Tls("invalid MySQL TLS server name".to_string()))?;
            let client_conn = ClientConnection::new(tls_cfg, server_name).map_err(|e| RelayError::Tls(format!("TLS client init failed: {e}")))?;
            let raw_tcp = std::mem::replace(&mut conn.stream, WireStream::Closed).into_plain()?;
            let mut tls_stream = StreamOwned::new(client_conn, raw_tcp);
            tls_stream.flush().map_err(|e| RelayError::Tls(format!("TLS handshake failed: {e}")))?;
            conn.stream = WireStream::Tls(Box::new(tls_stream));
        }

        let auth_plugin = if hs.plugin.is_empty() { "mysql_native_password".to_string() } else { hs.plugin };
        let auth_data = auth_response_for(&auth_plugin, password.as_bytes(), &hs.salt)?;

        let mut resp = Vec::with_capacity(128);
        resp.extend_from_slice(&client_caps.to_le_bytes());
        resp.extend_from_slice(&(MAX_PACKET_LEN as u32).to_le_bytes());
        resp.push(CHARSET_UTF8MB4);
        resp.extend_from_slice(&[0u8; 23]);
        resp.extend_from_slice(user.as_bytes());
        resp.push(0);
        write_lenenc_bytes(&mut resp, &auth_data);
        if let Some(db) = database {
            resp.extend_from_slice(db.as_bytes());
            resp.push(0);
        }
        resp.extend_from_slice(auth_plugin.as_bytes());
        resp.push(0);
        let _ = conn.write_packet(next_seq, &resp)?;

        conn.finish_auth(&auth_plugin, password.as_bytes())?;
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
                        if !self.stream.is_tls() {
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

    fn ping(&mut self) -> Result<(), RelayError> {
        let _ = self.write_packet(0, &[COM_PING])?;
        let (_, pkt) = self.read_packet()?;
        match pkt.first().copied() {
            Some(0x00) => Ok(()),
            Some(0xFF) => Err(parse_err_packet(&pkt, true)),
            _ => Err(RelayError::Backend("unexpected MySQL ping response".to_string())),
        }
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
                return Err(RelayError::Backend("expected EOF after MySQL column definitions".to_string()));
            }
        }
        Ok(cols)
    }

    fn com_query(&mut self, sql: &str, row_cap: usize) -> Result<QueryResult, RelayError> {
        let mut payload = Vec::with_capacity(1 + sql.len());
        payload.push(COM_QUERY);
        payload.extend_from_slice(sql.as_bytes());
        let _ = self.write_packet(0, &payload)?;

        let (_, first_pkt) = self.read_packet()?;
        match first_pkt.first().copied() {
            Some(0x00) => {
                let (affected, last_id) = parse_ok_packet(&first_pkt)?;
                Ok(QueryResult::empty_ok(affected, last_id))
            }
            Some(0xFF) => Err(parse_err_packet(&first_pkt, true)),
            Some(_) => {
                let mut pos = 0;
                let col_count = read_lenenc_int(&first_pkt, &mut pos)? as usize;
                let col_defs = self.read_columns(col_count)?;
                let columns: Vec<Column> = col_defs.iter().map(|c| Column { name: c.name.clone(), sql_type: sql_type_name(c.col_type).to_string() }).collect();
                let mut rows = Vec::new();
                let mut truncated = false;
                loop {
                    let (_, pkt) = self.read_packet()?;
                    if pkt.first() == Some(&0xFF) {
                        return Err(parse_err_packet(&pkt, true));
                    }
                    if is_eof_packet(&pkt, self.deprecate_eof) {
                        break;
                    }
                    if rows.len() >= row_cap {
                        truncated = true;
                        continue;
                    }
                    let mut rpos = 0;
                    let mut row = Vec::with_capacity(col_defs.len());
                    for col in &col_defs {
                        if pkt.get(rpos) == Some(&0xFB) {
                            rpos += 1;
                            row.push(BindValue::Null);
                        } else {
                            let bytes = read_lenenc_bytes(&pkt, &mut rpos)?;
                            row.push(decode_text_cell(col, bytes));
                        }
                    }
                    rows.push(row);
                }
                Ok(QueryResult { columns, rows, affected: 0, last_insert_id: None, truncated })
            }
            None => Err(RelayError::Backend("empty MySQL query reply".to_string())),
        }
    }

    fn com_stmt_execute(&mut self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let mut prep = Vec::with_capacity(1 + sql.len());
        prep.push(COM_STMT_PREPARE);
        prep.extend_from_slice(sql.as_bytes());
        let _ = self.write_packet(0, &prep)?;

        let (_, ok_pkt) = self.read_packet()?;
        match ok_pkt.first().copied() {
            Some(0x00) => {}
            Some(0xFF) => return Err(parse_err_packet(&ok_pkt, true)),
            _ => return Err(RelayError::Backend("unexpected COM_STMT_PREPARE reply".to_string())),
        }
        if ok_pkt.len() < 12 {
            return Err(RelayError::Backend("truncated COM_STMT_PREPARE_OK".to_string()));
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

        let result = (|| -> Result<QueryResult, RelayError> {
            if args.len() != num_params {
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
                        BindValue::Text(s) => write_lenenc_bytes(&mut exec, s.as_bytes()),
                        BindValue::Blob(b) => write_lenenc_bytes(&mut exec, b),
                    }
                }
            }
            let _ = self.write_packet(0, &exec)?;

            let (_, first_pkt) = self.read_packet()?;
            match first_pkt.first().copied() {
                Some(0x00) => {
                    let (affected, last_id) = parse_ok_packet(&first_pkt)?;
                    Ok(QueryResult::empty_ok(affected, last_id))
                }
                Some(0xFF) => Err(parse_err_packet(&first_pkt, true)),
                Some(_) => {
                    let mut cpos = 0;
                    let col_count = read_lenenc_int(&first_pkt, &mut cpos)? as usize;
                    let col_defs = self.read_columns(col_count)?;
                    let columns: Vec<Column> = col_defs.iter().map(|c| Column { name: c.name.clone(), sql_type: sql_type_name(c.col_type).to_string() }).collect();
                    let null_bitmap_len = (col_count + 7 + 2) / 8;
                    let mut rows = Vec::new();
                    let mut truncated = false;
                    loop {
                        let (_, pkt) = self.read_packet()?;
                        if pkt.first() == Some(&0xFF) {
                            return Err(parse_err_packet(&pkt, true));
                        }
                        if is_eof_packet(&pkt, self.deprecate_eof) {
                            break;
                        }
                        if pkt.first() != Some(&0x00) {
                            return Err(RelayError::Backend("expected binary row packet header 0x00".to_string()));
                        }
                        if rows.len() >= row_cap {
                            truncated = true;
                            continue;
                        }
                        let mut rpos = 1;
                        if rpos + null_bitmap_len > pkt.len() {
                            return Err(RelayError::Backend("truncated binary row null bitmap".to_string()));
                        }
                        let bitmap = &pkt[rpos..rpos + null_bitmap_len];
                        rpos += null_bitmap_len;
                        let mut row = Vec::with_capacity(col_defs.len());
                        for (col_idx, col) in col_defs.iter().enumerate() {
                            let bit_pos = col_idx + 2;
                            if (bitmap[bit_pos / 8] & (1 << (bit_pos % 8))) != 0 {
                                row.push(BindValue::Null);
                            } else {
                                row.push(decode_binary_cell(col, &pkt, &mut rpos)?);
                            }
                        }
                        rows.push(row);
                    }
                    Ok(QueryResult { columns, rows, affected: 0, last_insert_id: None, truncated })
                }
                None => Err(RelayError::Backend("empty COM_STMT_EXECUTE reply".to_string())),
            }
        })();

        // Always close the prepared statement server-side (COM_STMT_CLOSE has no reply).
        let mut close_pkt = [0u8; 5];
        close_pkt[0] = COM_STMT_CLOSE;
        close_pkt[1..5].copy_from_slice(&stmt_id.to_le_bytes());
        let _ = self.write_packet(0, &close_pkt);
        result
    }

    fn quit(&mut self) {
        if !self.closed {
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
    conn: Mutex<MySqlConn>,
}

impl std::fmt::Debug for MySqlBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MySqlBackend(..)")
    }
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
        let conn = MySqlConn::connect(host, port, user, &password, database, tls, timeout)?;
        Ok(MySqlBackend { conn: Mutex::new(conn) })
    }
}

impl SqlBackend for MySqlBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::MySql
    }

    fn check(&self) -> Result<(), RelayError> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        conn.ping()
    }

    fn execute(&self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let cap = row_cap.max(1);
        if args.is_empty() {
            conn.com_query(sql, cap)
        } else {
            conn.com_stmt_execute(sql, args, cap)
        }
    }
}
