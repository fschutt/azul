//! Native Linux system style discovery.
//!
//! Resolution order:
//! 1. XDG Desktop Portal via raw D-Bus (`org.freedesktop.portal.Settings.Read`) for color-scheme
//!    and accent color across GNOME 42+, KDE Plasma 6, Sway, and Hyprland.
//! 2. Desktop-specific config/CLI probes (`kreadconfig`/INI for KDE, `gsettings` for GNOME forks,
//!    `xfconf` for XFCE, or Hyprland/Sway/i3/pywal configs).
//! 3. Built-in fallback (`defaults::gnome_adwaita_light()`).
//!
//! Uses a minimal inline D-Bus wire-protocol client over Unix sockets to avoid linking `zbus`.

use alloc::{boxed::Box, string::String};

use crate::desktop::{
    desktop_tools::{answer, Patience},
    platform_settings::PlatformEnv,
    shell2::common::style_discovery::DesktopAnswer,
};
use azul_css::{
    corety::{AzString, OptionF32, OptionString},
    dynamic_selector::{BoolCondition, OsFamily, OsVersion},
    props::basic::{
        color::{parse_css_color, ColorU, OptionColorU},
        pixel::{OptionPixelValue, PixelValue},
    },
    system::{
        defaults, DesktopEnvironment, Platform, ScrollbarTrackClick, ScrollbarVisibility,
        SubpixelType, SystemStyle, DarkLightMode, TitlebarButtonSide, TitlebarButtons, ToolbarStyle,
    },
};

// D-Bus wire-protocol helpers (minimal, read-only)

/// Write all of `buf` to a Unix socket with `MSG_NOSIGNAL` (`EPIPE` instead of `SIGPIPE`).
///
/// Azul may be loaded into host processes (such as CPython) where Rust's startup `SIG_IGN`
/// for `SIGPIPE` never ran, so `MSG_NOSIGNAL` prevents a dropped portal/D-Bus socket from killing
/// the host without mutating process-wide signal handlers.
fn send_all_nosignal(
    stream: &std::os::unix::net::UnixStream,
    mut buf: &[u8],
) -> std::io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let fd = stream.as_raw_fd();
    while !buf.is_empty() {
        let ret = unsafe {
            libc::send(
                fd,
                buf.as_ptr() as *const libc::c_void,
                buf.len(),
                libc::MSG_NOSIGNAL,
            )
        };
        if ret < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if ret == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "send returned 0",
            ));
        }
        buf = &buf[ret as usize..];
    }
    Ok(())
}

/// Read XDG Desktop Portal `org.freedesktop.appearance` settings.
///
/// Returns `(color_scheme, accent_color_rgb)` where `color_scheme` is
/// `0 = no preference, 1 = dark, 2 = light`, or `None` if unavailable.
///
/// Tried before desktop-specific probes because KDE, GNOME, XFCE, and wlroots compositors share
/// it; failure paths log so portal mismatches can be diagnosed.
fn query_xdg_portal(env: &PlatformEnv, patience: &Patience) -> Option<(u32, Option<(f64, f64, f64)>)> {
    match query_xdg_portal_inner(env, patience) {
        Ok(v) => Some(v),
        Err(e) => {
            crate::plog_debug!("system style: xdg-desktop-portal probe failed: {}", e);
            None
        }
    }
}

/// A connection to the session bus that has said `Hello`: the stream and the reader that frames what comes back.
///
/// The steps are the ones the one-shot probes need before their first call: the session bus address, EXTERNAL
/// authentication, `BEGIN` after the server's `OK`, `Hello` and its reply.
fn portal_connect<'a>(
    env: &PlatformEnv,
    patience: &'a Patience,
) -> Result<(std::os::unix::net::UnixStream, DBusReader<'a>), String> {
    use std::{os::unix::net::UnixStream, time::Duration};

    let bus_addr = env
        .dbus_session_bus_address
        .as_deref()
        .ok_or_else(|| "DBUS_SESSION_BUS_ADDRESS is not set".to_string())?;
    // "unix:path=/run/user/1000/bus", possibly with further comma-separated
    // parameters, and possibly `abstract=` instead of `path=`.
    let path = bus_addr
        .split(',')
        .find_map(|p| p.strip_prefix("unix:path=").or_else(|| p.strip_prefix("path=")))
        .ok_or_else(|| alloc::format!("no unix:path= in DBUS_SESSION_BUS_ADDRESS ({bus_addr})"))?;

    let mut stream =
        UnixStream::connect(path).map_err(|e| alloc::format!("connect {path}: {e}"))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| alloc::format!("set_write_timeout: {e}"))?;

    // SASL: NUL byte, EXTERNAL auth with hex-encoded UID; send BEGIN after server OK per spec.
    let uid = unsafe { libc_getuid() };
    let auth = alloc::format!("\0AUTH EXTERNAL {}\r\n", hex_encode_uid(uid));
    send_all_nosignal(&stream, auth.as_bytes()).map_err(|e| alloc::format!("send AUTH: {e}"))?;

    let mut sasl = DBusReader::new(patience);
    let line = sasl
        .read_line(&mut stream)
        .map_err(|e| alloc::format!("read AUTH reply: {e}"))?;
    if !line.starts_with("OK") {
        return Err(alloc::format!("AUTH EXTERNAL rejected: {}", line.trim()));
    }
    send_all_nosignal(&stream, b"BEGIN\r\n").map_err(|e| alloc::format!("send BEGIN: {e}"))?;

    // Hello is mandatory before other calls; its reply is typically followed by a NameAcquired
    // signal, so the framed reader filters by reply serial.
    let hello = build_dbus_method_call(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "Hello",
        &[],
        1,
    );
    send_all_nosignal(&stream, &hello).map_err(|e| alloc::format!("send Hello: {e}"))?;
    sasl.await_reply(&mut stream, 1)
        .map_err(|e| alloc::format!("Hello: {e}"))?;

    Ok((stream, sasl))
}

/// `Settings.Read(namespace, key)` of the settings portal: the body of the reply (`v` wrapping the setting's own `v`).
fn portal_read(
    reader: &mut DBusReader<'_>,
    stream: &mut std::os::unix::net::UnixStream,
    namespace: &str,
    key: &str,
    serial: u32,
) -> Result<Vec<u8>, String> {
    let msg = build_dbus_method_call(
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
        "Read",
        &[DValue::String(namespace), DValue::String(key)],
        serial,
    );
    send_all_nosignal(stream, &msg).map_err(|e| alloc::format!("send Read({key}): {e}"))?;
    reader
        .await_reply(stream, serial)
        .map_err(|e| alloc::format!("Read({key}): {e}"))
}

/// What the settings portal says of the contrast and the motion the user wants (`org.freedesktop.appearance`,
/// `contrast` and `reduced-motion`: 0 no preference, 1 more / reduce). `None` for a key the portal does not have (GNOME
/// before 46 and 50, Plasma before 6.6, a portal of wlroots) or no portal at all - never a guess.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PortalPreferences {
    pub contrast: Option<u32>,
    pub reduced_motion: Option<u32>,
}

/// One connection, two `Read`s; every failure is `None` of that key.
fn query_portal_preferences(env: &PlatformEnv, patience: &Patience) -> PortalPreferences {
    let Ok((mut stream, mut reader)) = portal_connect(env, patience) else {
        return PortalPreferences::default();
    };
    let mut ask = |key: &str, serial: u32| {
        portal_read(&mut reader, &mut stream, "org.freedesktop.appearance", key, serial)
            .ok()
            .and_then(|body| parse_nested_variant_u32(&body))
    };
    PortalPreferences {
        contrast: ask("contrast", 2),
        reduced_motion: ask("reduced-motion", 3),
    }
}

fn query_xdg_portal_inner(env: &PlatformEnv, patience: &Patience) -> Result<(u32, Option<(f64, f64, f64)>), String> {
    let (mut stream, mut sasl) = portal_connect(env, patience)?;
    // Settings.Read("org.freedesktop.appearance", ...)
    let read_setting = |reader: &mut DBusReader<'_>,
                        stream: &mut std::os::unix::net::UnixStream,
                        key: &str,
                        serial: u32| {
        portal_read(reader, stream, "org.freedesktop.appearance", key, serial)
    };

    let body = read_setting(&mut sasl, &mut stream, "color-scheme", 2)?;
    let color_scheme = parse_nested_variant_u32(&body)
        .ok_or_else(|| "color-scheme: body is not v<v<u>>".to_string())?;

    // accent-color is optional: a portal error here must not discard the color scheme.
    let accent = match read_setting(&mut sasl, &mut stream, "accent-color", 3) {
        Ok(body) => parse_nested_variant_rgb(&body),
        Err(e) => {
            crate::plog_debug!("system style: portal accent-color unavailable: {}", e);
            None
        }
    };

    Ok((color_scheme, accent))
}

// Minimal D-Bus wire reader

/// Buffered reader that frames the D-Bus stream into whole messages and matches replies by serial.
///
/// Each read waits as long as the patience lasts. A portal that has to be started first may take many seconds.
struct DBusReader<'a> {
    buf: Vec<u8>,
    patience: &'a Patience,
}

impl<'a> DBusReader<'a> {
    fn new(patience: &'a Patience) -> Self {
        Self { buf: Vec::new(), patience }
    }

    fn fill(&mut self, stream: &mut std::os::unix::net::UnixStream) -> Result<(), String> {
        use std::io::Read;
        let left = self.patience.left().ok_or("no answer in time")?;
        stream.set_read_timeout(Some(left)).map_err(|e| alloc::format!("set_read_timeout: {e}"))?;
        let mut chunk = [0u8; 4096];
        let n = stream.read(&mut chunk).map_err(|e| {
            if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) {
                self.patience.give_up();
            }
            alloc::format!("read: {e}")
        })?;
        if n == 0 {
            return Err("connection closed by the bus".to_string());
        }
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(())
    }

    /// One CRLF-terminated SASL line (the handshake is text, not messages).
    fn read_line(
        &mut self,
        stream: &mut std::os::unix::net::UnixStream,
    ) -> Result<String, String> {
        for _ in 0..16 {
            if let Some(pos) = self.buf.windows(2).position(|w| w == b"\r\n") {
                let line = String::from_utf8_lossy(&self.buf[..pos]).into_owned();
                self.buf.drain(..pos + 2);
                return Ok(line);
            }
            self.fill(stream)?;
        }
        Err("no CRLF in the SASL reply".to_string())
    }

    /// Total on-the-wire length of the message at the front of the buffer,
    /// or `None` while fewer than its bytes have arrived.
    fn framed_len(&self) -> Option<usize> {
        if self.buf.len() < 16 {
            return None;
        }
        // Only little-endian is produced by a local daemon on every target
        // azul builds for; a big-endian reply is reported rather than
        // mis-parsed.
        if self.buf[0] != b'l' {
            return Some(usize::MAX);
        }
        let body_len = u32::from_le_bytes(self.buf[4..8].try_into().ok()?) as usize;
        let fields_len = u32::from_le_bytes(self.buf[12..16].try_into().ok()?) as usize;
        let total = align_to(16 + fields_len, 8) + body_len;
        (self.buf.len() >= total).then_some(total)
    }

    /// Read messages until `METHOD_RETURN` matching `serial` arrives and return its body.
    /// Drops signals/unrelated traffic; `ERROR` replies report their error name.
    fn await_reply(
        &mut self,
        stream: &mut std::os::unix::net::UnixStream,
        serial: u32,
    ) -> Result<Vec<u8>, String> {
        for _ in 0..64 {
            let Some(total) = self.framed_len() else {
                self.fill(stream)?;
                continue;
            };
            if total == usize::MAX {
                return Err("big-endian D-Bus reply is not supported".to_string());
            }
            let msg: Vec<u8> = self.buf.drain(..total).collect();

            let msg_type = msg[1];
            let fields_len = u32::from_le_bytes(msg[12..16].try_into().unwrap()) as usize;
            let body_start = align_to(16 + fields_len, 8);
            let (reply_serial, error_name) = parse_header_fields(&msg[16..16 + fields_len]);

            if reply_serial != Some(serial) {
                continue; // NameAcquired, or a reply to something else.
            }
            // 2 = METHOD_RETURN, 3 = ERROR
            if msg_type == 3 {
                return Err(alloc::format!(
                    "bus returned an error: {}",
                    error_name.as_deref().unwrap_or("(unnamed)")
                ));
            }
            if msg_type != 2 {
                return Err(alloc::format!("unexpected message type {msg_type}"));
            }
            return Ok(msg[body_start..].to_vec());
        }
        Err("no reply after 64 messages".to_string())
    }
}

const fn align_to(n: usize, a: usize) -> usize {
    (n + a - 1) & !(a - 1)
}

/// Pull REPLY_SERIAL (field 5) and ERROR_NAME (field 4) out of the header
/// field array. Each entry is a `(byte, variant)` struct on an 8-byte
/// boundary; everything else is skipped by its signature.
fn parse_header_fields(fields: &[u8]) -> (Option<u32>, Option<String>) {
    let mut reply_serial = None;
    let mut error_name = None;
    let mut off = 0usize;
    while off + 4 <= fields.len() {
        off = align_to(off, 8);
        if off + 4 > fields.len() {
            break;
        }
        let code = fields[off];
        let sig_len = fields[off + 1] as usize;
        if off + 2 + sig_len + 1 > fields.len() {
            break;
        }
        let sig = &fields[off + 2..off + 2 + sig_len];
        off += 2 + sig_len + 1; // code, sig-len, sig, NUL
        match sig {
            b"u" => {
                off = align_to(off, 4);
                if off + 4 > fields.len() {
                    break;
                }
                let v = u32::from_le_bytes(fields[off..off + 4].try_into().unwrap());
                if code == 5 {
                    reply_serial = Some(v);
                }
                off += 4;
            }
            b"s" | b"o" | b"g" => {
                let (len_bytes, hdr) = if sig == b"g" { (1usize, 1usize) } else { (4, 4) };
                off = align_to(off, hdr);
                if off + len_bytes > fields.len() {
                    break;
                }
                let len = if len_bytes == 1 {
                    fields[off] as usize
                } else {
                    u32::from_le_bytes(fields[off..off + 4].try_into().unwrap()) as usize
                };
                off += len_bytes;
                if off + len > fields.len() {
                    break;
                }
                if code == 4 {
                    error_name = Some(String::from_utf8_lossy(&fields[off..off + len]).into_owned());
                }
                off += len + 1; // + NUL
            }
            _ => break, // an unknown field type makes the rest unparseable
        }
    }
    (reply_serial, error_name)
}

/// Step over a variant's signature, returning `(signature, offset of value)`.
fn read_variant_signature(body: &[u8], off: usize) -> Option<(Vec<u8>, usize)> {
    let sig_len = *body.get(off)? as usize;
    let sig = body.get(off + 1..off + 1 + sig_len)?.to_vec();
    Some((sig, off + 1 + sig_len + 1)) // + NUL
}

/// `Settings.Read` answers `v` wrapping the setting's own `v`. Unwrap both and
/// read the `u`.
fn parse_nested_variant_u32(body: &[u8]) -> Option<u32> {
    let (_outer, off) = read_variant_signature(body, 0)?;
    let (inner, off) = read_variant_signature(body, off)?;
    if inner != b"u" {
        return None;
    }
    let off = align_to(off, 4);
    Some(u32::from_le_bytes(body.get(off..off + 4)?.try_into().ok()?))
}

/// Parse a `(ddd)` accent color (components in `0.0..=1.0`).
fn parse_nested_variant_rgb(body: &[u8]) -> Option<(f64, f64, f64)> {
    let (_outer, off) = read_variant_signature(body, 0)?;
    let (inner, off) = read_variant_signature(body, off)?;
    if inner != b"(ddd)" {
        return None;
    }
    // A struct is 8-aligned, and so is each double inside it.
    let off = align_to(off, 8);
    let rd = |i: usize| -> Option<f64> {
        Some(f64::from_le_bytes(
            body.get(off + i * 8..off + i * 8 + 8)?.try_into().ok()?,
        ))
    };
    let (r, g, b) = (rd(0)?, rd(1)?, rd(2)?);
    if [r, g, b].iter().any(|c| !c.is_finite() || *c < 0.0 || *c > 1.0) {
        return None;
    }
    Some((r, g, b))
}

// ── Minimal D-Bus message builder ────────────────────────────────────────

/// Argument types supported by [`build_dbus_method_call`].
enum DValue<'a> {
    String(&'a str),
}

/// Build a little-endian D-Bus `METHOD_CALL` message with string arguments.
///
/// Encodes the 12-byte header, header fields (`PATH`, `INTERFACE`, `MEMBER`, `DESTINATION`,
/// and optional `SIGNATURE`), and 4-byte-aligned NUL-terminated body strings.
fn build_dbus_method_call(
    destination: &str,
    path: &str,
    interface: &str,
    method: &str,
    args: &[DValue<'_>],
    serial: u32,
) -> alloc::vec::Vec<u8> {
    // This is a simplified D-Bus message builder for method calls.
    // It only supports string arguments (sufficient for portal queries).
    let mut body = alloc::vec::Vec::new();
    let mut sig = String::new();
    for arg in args {
        match arg {
            DValue::String(s) => {
                sig.push('s');
                let bytes = s.as_bytes();
                // Align before each string rather than padding after it, so trailing pad bytes
                // are not counted in the declared body length.
                while body.len() % 4 != 0 {
                    body.push(0);
                }
                body.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                body.extend_from_slice(bytes);
                body.push(0); // NUL terminator
            }
        }
    }

    let mut header_fields = alloc::vec::Vec::new();
    // PATH (1)
    append_header_field(&mut header_fields, 1, 'o', path);
    // INTERFACE (2)
    append_header_field(&mut header_fields, 2, 's', interface);
    // MEMBER (3)
    append_header_field(&mut header_fields, 3, 's', method);
    // DESTINATION (6)
    append_header_field(&mut header_fields, 6, 's', destination);
    // Signature (8), if arguments are present
    if !sig.is_empty() {
        // Signature header field (code 8): variant carrying a signature ('g') value.
        // Layout: [8-byte aligned] u8 code(8), u8 var_sig_len(1), u8 'g', u8 NUL,
        // u8 body_sig_len, ...body_sig, u8 NUL.
        while header_fields.len() % 8 != 0 {
            header_fields.push(0);
        }
        header_fields.push(8); // field code
        header_fields.push(1); // variant signature length: 1 byte
        header_fields.push(b'g'); // variant signature: SIGNATURE type
        header_fields.push(0); // NUL terminator for variant signature
        let sig_bytes = sig.as_bytes();
        header_fields.push(sig_bytes.len() as u8);
        header_fields.extend_from_slice(sig_bytes);
        header_fields.push(0);
    }
    // The declared array length counts the field structs only, excluding the
    // trailing alignment padding before the 8-byte-aligned body.
    let header_fields_len = header_fields.len();
    while header_fields.len() % 8 != 0 {
        header_fields.push(0);
    }

    let mut msg = alloc::vec::Vec::new();
    // Fixed header: endianness(1) + type(1) + flags(1) + version(1)
    msg.push(b'l'); // little-endian
    msg.push(1); // METHOD_CALL
    msg.push(0); // flags
    msg.push(1); // protocol version
                 // body length (uint32)
    msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
    // serial (uint32)
    msg.extend_from_slice(&serial.to_le_bytes());
    // header fields array length (uint32) — unpadded, see above
    msg.extend_from_slice(&(header_fields_len as u32).to_le_bytes());
    // header fields
    msg.extend_from_slice(&header_fields);
    // Pad to 8-byte alignment before body
    while msg.len() % 8 != 0 {
        msg.push(0);
    }
    // body
    msg.extend_from_slice(&body);

    msg
}

/// Append an 8-byte-aligned D-Bus header field whose variant holds a string or object path.
fn append_header_field(buf: &mut alloc::vec::Vec<u8>, code: u8, sig: char, value: &str) {
    // Align to 8 bytes (start of struct)
    while buf.len() % 8 != 0 {
        buf.push(0);
    }
    buf.push(code);
    // variant signature
    buf.push(1); // sig length
    buf.push(sig as u8);
    buf.push(0); // NUL
                 // Pad to 4 bytes for the string/object-path value
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
    let bytes = value.as_bytes();
    buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(bytes);
    buf.push(0);
}

/// Extract a `uint32` color-scheme value (0..=2) from a D-Bus `variant(variant(uint32))` reply
/// by reading the trailing 4 bytes. Used by the theme watcher on already-framed messages
/// (recomputes the body offset from the message header).
fn parse_uint32_from_variant_response(data: &[u8]) -> Option<u32> {
    // Very simplified: scan backwards for a plausible uint32 value (0, 1, or 2)
    // in the response body.  A full parser is overkill for this single value.
    if data.len() < 16 {
        return None;
    }
    // Skip the 12-byte fixed header + header fields to find the body
    let body_len = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    let header_fields_len = u32::from_le_bytes(data[12..16].try_into().ok()?) as usize;
    let body_start = 16 + header_fields_len;
    // Align to 8
    let body_start = (body_start + 7) & !7;
    if body_start + body_len > data.len() {
        return None;
    }
    let body = &data[body_start..body_start + body_len];
    // The body is variant(variant(uint32)).  The uint32 is at the end.
    if body.len() >= 4 {
        let val = u32::from_le_bytes(body[body.len() - 4..].try_into().ok()?);
        if val <= 2 {
            return Some(val);
        }
    }
    None
}

extern "C" {
    fn getuid() -> u32;
}
unsafe fn libc_getuid() -> u32 {
    getuid()
}

/// Hex-encode a UID for D-Bus `AUTH EXTERNAL` (e.g. UID 1000 -> "31303030").
fn hex_encode_uid(uid: u32) -> String {
    let uid_str = alloc::format!("{}", uid);
    let mut hex = String::new();
    for b in uid_str.bytes() {
        hex.push_str(&alloc::format!("{:02x}", b));
    }
    hex
}

// ── GSettings / CLI fallback helpers ─────────────────────────────────────

/// The value of one key, without its quotes.
fn gsettings_get_raw(schema: &str, key: &str, patience: &Patience) -> Option<String> {
    answer("gsettings", &["get", schema, key], patience).map(|value| value.trim_matches('\'').to_string())
}

/// GSettings schema families matching GNOME's key names (GNOME, Cinnamon, MATE).
fn schema_family(gnome_schema: &str) -> Vec<String> {
    let mut out = vec![gnome_schema.to_string()];
    // `org.gnome.desktop.interface` -> `org.cinnamon.desktop.interface`
    if let Some(rest) = gnome_schema.strip_prefix("org.gnome.") {
        out.push(alloc::format!("org.cinnamon.{rest}"));
        // MATE flattened `desktop.` away: `org.mate.interface`, `org.mate.sound`.
        let mate_rest = rest.strip_prefix("desktop.").unwrap_or(rest);
        out.push(match mate_rest {
            // Marco is MATE's window manager; its prefs live under its own name.
            "wm.preferences" => "org.mate.Marco.general".to_string(),
            other => alloc::format!("org.mate.{other}"),
        });
    }
    out
}

/// Cached GSettings reader: spawns `gsettings list-recursively` once per schema and locks onto
/// the first responding family (GNOME, Cinnamon, or MATE) for the discovery pass.
struct Gsettings<'a> {
    patience: &'a Patience,
    /// 0 = not resolved yet, 1 = GNOME, 2 = Cinnamon, 3 = MATE, 4 = none of them (a bare KDE/Wayland session).
    family: core::cell::Cell<usize>,
    /// Cached keys per GNOME schema name (empty map avoids re-querying missing schemas).
    schemas: core::cell::RefCell<
        alloc::collections::BTreeMap<String, alloc::collections::BTreeMap<String, String>>,
    >,
}

impl<'a> Gsettings<'a> {
    fn new(patience: &'a Patience) -> Self {
        Self {
            patience,
            family: core::cell::Cell::new(0),
            schemas: core::cell::RefCell::new(alloc::collections::BTreeMap::new()),
        }
    }

    /// `gsettings list-recursively <schema>`: the keys of the schema, or `None` when the process did not answer
    /// (no `gsettings`, no such schema, no answer in time).
    fn list(&self, schema: &str) -> Option<alloc::collections::BTreeMap<String, String>> {
        answer("gsettings", &["list-recursively", schema], self.patience)
            .map(|listing| crate::desktop::shell2::common::style_discovery::parse_gsettings_listing(&listing))
    }

    /// Finds the family this desktop answers on; the interface schema it listed is kept for the questions about it.
    fn resolve_family(&self) {
        let interface = "org.gnome.desktop.interface";
        let mut found = 4; // none
        for (i, candidate) in schema_family(interface).iter().enumerate() {
            if let Some(keys) = self.list(candidate) {
                self.schemas.borrow_mut().insert(interface.to_owned(), keys);
                found = i + 1;
                break;
            }
        }
        self.family.set(found);
    }

    /// Read a setting by GNOME schema name, mapping to the detected Cinnamon or MATE family if active.
    fn get(&self, schema: &str, key: &str) -> Option<String> {
        if self.family.get() == 0 {
            self.resolve_family();
        }
        let family = self.family.get();
        if family == 4 {
            // No GSettings desktop at all (a bare KDE/Wayland session): asking would be one failed spawn per key.
            return None;
        }
        if !self.schemas.borrow().contains_key(schema) {
            let candidates = schema_family(schema);
            let idx = (family - 1).min(candidates.len() - 1);
            let keys = self.list(&candidates[idx]).unwrap_or_default();
            self.schemas.borrow_mut().insert(schema.to_owned(), keys);
        }
        self.schemas
            .borrow()
            .get(schema)
            .and_then(|keys| keys.get(key).cloned())
    }
}

/// Populate additional Linux-specific fields in `style` via `gsettings` CLI
/// queries and environment-variable fallbacks.
fn discover_linux_extras(
    style: &mut SystemStyle,
    env: &PlatformEnv,
    desktop_env: &DesktopEnvironment,
    gs: &Gsettings<'_>,
) {
    // Query the desktop's own store first so stale GNOME/KDE gsettings cannot override XFCE or KDE.
    let source = linux_settings_source(desktop_env);
    let de_answered = match source {
        LinuxSettingsSource::Xfconf => xfce_extras(style, gs.patience),
        LinuxSettingsSource::KdeConfig => kde_extras(style, env),
        _ => false,
    };

    // Only theme, icon, cursor, and button layout belong to the desktop-specific reader;
    // animation, sound, menu/toolbar hints, and caret blink continue via gsettings on all desktops.
    if !de_answered {
        discover_gsettings_appearance(style, gs);
    }

    apply_env_cursor_fallbacks(style, env);
    // The GTK config file is the floor under every desktop and every bare WM.
    gtk_ini_extras(style, env);

    discover_shared_behaviour(style, gs);
}

/// Icon, cursor, widget-theme, and titlebar-button settings from GNOME schemas
/// (used when a desktop lacks its own reader).
fn discover_gsettings_appearance(style: &mut SystemStyle, gs: &Gsettings<'_>) {
    // Icon theme
    if let Some(icon) = gs.get("org.gnome.desktop.interface", "icon-theme") {
        style.linux.icon_theme = OptionString::Some(icon.into());
    }
    // Cursor theme + size
    if let Some(cursor) = gs.get("org.gnome.desktop.interface", "cursor-theme") {
        style.linux.cursor_theme = OptionString::Some(cursor.into());
    }
    if let Some(size_s) = gs.get("org.gnome.desktop.interface", "cursor-size") {
        if let Ok(sz) = size_s.parse::<u32>() {
            style.linux.cursor_size = sz;
        }
    }
    // GTK theme
    if let Some(gtk) = gs.get("org.gnome.desktop.interface", "gtk-theme") {
        style.linux.gtk_theme = OptionString::Some(gtk.into());
    }
    // Button layout (`left:right`): the side holding `close` decides the button side
    // (e.g. `icon:minimize,maximize,close` has the icon left and controls on the right).
    if let Some(layout) = gs.get("org.gnome.desktop.wm.preferences", "button-layout") {
        style.metrics.titlebar.button_side = titlebar_side_from_layout(&layout);
        // Which buttons exist at all: a `:close`-only session must not get
        // minimize/maximize drawn into its titlebar.
        style.metrics.titlebar.buttons.has_close = layout.contains("close");
        style.metrics.titlebar.buttons.has_minimize = layout.contains("minimize");
        style.metrics.titlebar.buttons.has_maximize = layout.contains("maximize");
        style.linux.titlebar_button_layout = OptionString::Some(layout.into());
    }
}

/// Desktop-independent settings (animation, sound, menu/toolbar hints, caret blink),
/// queried via gsettings on all desktops.
fn discover_shared_behaviour(style: &mut SystemStyle, gs: &Gsettings<'_>) {
    // ── Animation metrics ────────────────────────────────────────────
    if let Some(anim_s) = gs.get("org.gnome.desktop.interface", "enable-animations") {
        let enabled = anim_s.trim() != "false";
        style.animation.animations_enabled = enabled;
        if !enabled {
            style.prefers_reduced_motion = BoolCondition::True;
            style.accessibility.prefers_reduced_motion = true;
        }
    }

    // ── Audio metrics ────────────────────────────────────────────────
    if let Some(ev) = gs.get("org.gnome.desktop.sound", "event-sounds") {
        style.audio.event_sounds_enabled = ev.trim() != "false";
    }
    if let Some(inp) = gs.get("org.gnome.desktop.sound", "input-feedback-sounds") {
        style.audio.input_feedback_sounds_enabled = inp.trim() != "false";
    }

    // Visual hints (deprecated in GNOME 3.28+, still respected by many GTK apps)
    if let Some(v) = gs.get("org.gnome.desktop.interface", "menus-have-icons") {
        style.visual_hints.show_menu_images = v.trim() != "false";
    }
    if let Some(v) = gs.get("org.gnome.desktop.interface", "buttons-have-icons") {
        style.visual_hints.show_button_images = v.trim() != "false";
    }
    if let Some(v) = gs.get("org.gnome.desktop.interface", "toolbar-style") {
        style.visual_hints.toolbar_style = match v.trim() {
            "text" => ToolbarStyle::TextOnly,
            "both" => ToolbarStyle::TextBelowIcon,
            "both-horiz" => ToolbarStyle::TextBesideIcon,
            _ => ToolbarStyle::IconsOnly,
        };
    }

    // ── Input extras (caret blink) ───────────────────────────────────
    if let Some(blink) = gs.get("org.gnome.desktop.interface", "cursor-blink") {
        if blink.trim() == "false" {
            style.input.caret_blink_rate_ms = 0;
        }
    }
    if let Some(blink_time) = gs.get("org.gnome.desktop.interface", "cursor-blink-time") {
        if let Ok(ms) = blink_time.trim().parse::<u32>() {
            style.input.caret_blink_rate_ms = ms;
        }
    }
}

// CLI-based desktop environment discovery

// KDE config files (read directly, no subprocess)

/// Parsed `[Group] key=value` INI file (`kdeglobals` and `.colors` scheme files),
/// read directly to avoid per-key `kreadconfig` subprocesses and work without Qt installed.
#[derive(Default)]
struct KdeIni {
    /// `(group, key) -> value`, in file order (later wins, like KConfig).
    entries: alloc::collections::BTreeMap<(String, String), String>,
}

impl KdeIni {
    fn parse(text: &str) -> Self {
        let mut out = Self::default();
        let mut group = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                // `[Colors:Header][Inactive]` has a trailing state qualifier; stop the base
                // group at the first `]` so qualified entries never overwrite plain groups.
                if let Some(end) = rest.find(']') {
                    let base = &rest[..end];
                    // Preserve state-qualified groups under `base|qualifier` (e.g.
                    // `Colors:Header|Inactive`) so unfocused CSD titlebar colors remain accessible.
                    let qualifier = rest[end + 1..]
                        .trim()
                        .trim_start_matches('[')
                        .trim_end_matches(']');
                    group = if qualifier.is_empty() {
                        base.to_string()
                    } else {
                        alloc::format!("{base}|{qualifier}")
                    };
                }
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                out.entries
                    .insert((group.clone(), k.trim().to_string()), v.trim().to_string());
            }
        }
        out
    }

    fn read(path: &str) -> Option<Self> {
        std::fs::read_to_string(path).ok().map(|t| Self::parse(&t))
    }

    fn get(&self, group: &str, key: &str) -> Option<&str> {
        self.entries
            .get(&(group.to_string(), key.to_string()))
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// An `r,g,b` triple, the color format used in KDE configs.
    fn color(&self, group: &str, key: &str) -> Option<ColorU> {
        let v = self.get(group, key)?;
        let p: Vec<&str> = v.split(',').collect();
        if p.len() < 3 {
            return None;
        }
        Some(ColorU::new_rgb(
            p[0].trim().parse().ok()?,
            p[1].trim().parse().ok()?,
            p[2].trim().parse().ok()?,
        ))
    }

    /// A KDE font spec: `Noto Sans,10,-1,5,50,0,0,0,0,0` -> (family, pt).
    fn font(&self, group: &str, key: &str) -> Option<(String, Option<f32>)> {
        let v = self.get(group, key)?;
        let mut parts = v.split(',');
        let family = parts.next()?.trim();
        if family.is_empty() {
            return None;
        }
        Some((
            family.to_string(),
            parts.next().and_then(|p| p.trim().parse::<f32>().ok()),
        ))
    }
}

/// KDE color sources: user `kdeglobals` first, then the `.colors` scheme file it names
/// (Plasma often writes only `ColorScheme=` in `kdeglobals` and stores colors in the scheme file).
fn kde_color_sources(env: &PlatformEnv) -> Vec<KdeIni> {
    let home = env.home().unwrap_or_default();
    let mut out = Vec::new();

    // The cursor theme lives in kcminputrc (`[Mouse] cursorTheme`), not in
    // kdeglobals — reading only kdeglobals found no cursor theme on any KDE
    // session. Pushed first so it is consulted like any other source.
    if let Some(ini) = KdeIni::read(&alloc::format!("{home}/.config/kcminputrc")) {
        out.push(ini);
    }

    let globals = KdeIni::read(&alloc::format!("{home}/.config/kdeglobals"));
    let scheme_name = globals
        .as_ref()
        .and_then(|g| g.get("General", "ColorScheme").map(String::from));
    if let Some(g) = globals {
        out.push(g);
    }

    if let Some(name) = scheme_name {
        // KConfig strips spaces from the scheme name when it looks for the
        // file ("Breeze Dark" -> BreezeDark.colors).
        let file = name.replace(' ', "");
        for dir in [
            alloc::format!("{home}/.local/share/color-schemes"),
            "/usr/share/color-schemes".to_string(),
            "/usr/local/share/color-schemes".to_string(),
        ] {
            if let Some(ini) = KdeIni::read(&alloc::format!("{dir}/{file}.colors")) {
                out.push(ini);
                break;
            }
        }
    }

    // System-wide defaults (lowest precedence), checked last so missing keys avoid spawning `kreadconfig`.
    for dir in env
        .xdg_config_dirs()
        .unwrap_or("/etc/xdg")
        .split(':')
        .map(String::from)
        .collect::<Vec<_>>()
    {
        if dir.is_empty() {
            continue;
        }
        if let Some(ini) = KdeIni::read(&alloc::format!("{dir}/kdeglobals")) {
            out.push(ini);
        }
    }
    out
}

/// Which store this desktop keeps its appearance settings in.
///
/// Selected strictly by the active desktop so stale schemas from another DE never override it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinuxSettingsSource {
    /// KDE Plasma: `kdeglobals` + the `*.colors` scheme files.
    KdeConfig,
    /// GNOME and forks sharing its keys under renamed schemas (Cinnamon, MATE, Unity, Budgie). See [`schema_family`].
    Gsettings,
    /// XFCE: xfconf (published via `xfsettingsd` as XSETTINGS, which GTK apps follow).
    Xfconf,
    /// LXQt: `~/.config/lxqt/lxqt.conf`.
    LxqtConfig,
    /// Tiling and riced sessions (Hyprland, Sway, i3, river, ...). They have
    /// no settings daemon of their own; the chain ends at the GTK config
    /// file and the environment, which is exactly what their users set.
    Riced,
}

/// The desktops whose settings live in GNOME's schemas under another name.
const GSETTINGS_DESKTOPS: &[&str] = &[
    "cinnamon",
    "mate",
    "unity",
    "budgie",
    "gnome-classic",
    "gnome-flashback",
    "pantheon",
];

/// Riced/tiling sessions - no settings daemon, so the GTK file and the
/// environment are the whole story.
const RICED_DESKTOPS: &[&str] = &[
    "hyprland",
    "sway",
    "i3",
    "river",
    "wayfire",
    "awesome",
    "bspwm",
    "dwm",
    "qtile",
    "xmonad",
    "openbox",
    "fluxbox",
    "icewm",
    "herbstluftwm",
    "spectrwm",
    "niri",
    "labwc",
    "none+i3",
];

/// Resolve the settings store from the active desktop rather than whichever store answers first.
pub(crate) fn linux_settings_source(de: &DesktopEnvironment) -> LinuxSettingsSource {
    match de {
        DesktopEnvironment::Kde => LinuxSettingsSource::KdeConfig,
        DesktopEnvironment::Gnome => LinuxSettingsSource::Gsettings,
        DesktopEnvironment::Other(name) => {
            let n = name.as_str().to_ascii_lowercase();
            if n.contains("xfce") {
                LinuxSettingsSource::Xfconf
            } else if n.contains("lxqt") {
                LinuxSettingsSource::LxqtConfig
            } else if GSETTINGS_DESKTOPS.iter().any(|d| n.contains(d)) {
                LinuxSettingsSource::Gsettings
            } else if RICED_DESKTOPS.iter().any(|d| n.contains(d)) {
                LinuxSettingsSource::Riced
            } else {
                // An unknown session still gets a native answer: the riced
                // chain ends at the GTK config file, which is where a user
                // on an unknown WM sets the theme.
                LinuxSettingsSource::Riced
            }
        }
    }
}

/// Return whether a GTK/Qt theme name indicates a dark theme (explicit "dark" marker).
pub(crate) fn theme_name_is_dark(name: &str) -> bool {
    name.to_ascii_lowercase().contains("dark")
}

/// Read one xfconf property. `xfconf-query` prints the bare value and exits
/// non-zero when the property does not exist.
fn xfconf_get(channel: &str, prop: &str, patience: &Patience) -> Option<String> {
    answer("xfconf-query", &["-c", channel, "-p", prop], patience).filter(|v| !v.is_empty() && !v.contains("does not exist"))
}

/// Parse xfwm4 single-letter button layout split by `|` (`O`=menu, `H`=hide, `M`=maximize,
/// `C`=close, `S`=shade, `T`=stick; stock `O|HMC` places controls on the right).
pub(crate) fn titlebar_from_xfwm_layout(layout: &str) -> (TitlebarButtonSide, TitlebarButtons) {
    let (left, _right) = layout.split_once('|').unwrap_or((layout, ""));
    let side = if left.contains('C') {
        TitlebarButtonSide::Left
    } else {
        TitlebarButtonSide::Right
    };
    let buttons = TitlebarButtons {
        has_close: layout.contains('C'),
        has_minimize: layout.contains('H'),
        has_maximize: layout.contains('M'),
        ..TitlebarButtons::default()
    };
    (side, buttons)
}

/// Parse KDE `kwinrc` button layout letters across `ButtonsOnLeft` / `ButtonsOnRight`
/// (`M`=menu, `I`=minimize, `A`=maximize, `X`=close; default `MS` / `HIAX`).
pub(crate) fn titlebar_from_kde_layout(
    left: &str,
    right: &str,
) -> (TitlebarButtonSide, TitlebarButtons) {
    let side = if left.contains('X') {
        TitlebarButtonSide::Left
    } else {
        TitlebarButtonSide::Right
    };
    let both = alloc::format!("{left}{right}");
    let buttons = TitlebarButtons {
        has_close: both.contains('X'),
        has_minimize: both.contains('I'),
        has_maximize: both.contains('A'),
        ..TitlebarButtons::default()
    };
    (side, buttons)
}

/// Discover KDE icon theme, cursor, widget style, and titlebar buttons from KDE config files.
///
/// Reads KDE's own config rather than GSettings so stale Cinnamon/GNOME schemas cannot mix into
/// a Plasma session. Returns `false` if KDE config yielded no values.
fn kde_extras(style: &mut SystemStyle, env: &PlatformEnv) -> bool {
    let sources = kde_color_sources(env);
    let get = |group: &str, key: &str| -> Option<String> {
        sources
            .iter()
            .find_map(|ini| ini.get(group, key))
            .map(String::from)
    };
    let mut answered = false;

    if let Some(icon) = get("Icons", "Theme") {
        style.linux.icon_theme = OptionString::Some(icon.into());
        answered = true;
    }
    if let Some(widget) = get("KDE", "widgetStyle") {
        style.linux.gtk_theme = OptionString::Some(widget.into());
        answered = true;
    }
    if let Some(cursor) = get("Mouse", "cursorTheme") {
        style.linux.cursor_theme = OptionString::Some(cursor.into());
        answered = true;
    }
    if let Some(sz) = get("Mouse", "cursorSize").and_then(|v| v.trim().parse::<u32>().ok()) {
        if sz > 0 {
            style.linux.cursor_size = sz;
        }
    }

    // kwinrc is a separate file from the color sources.
    let home = env.home().unwrap_or_default();
    if let Some(kwinrc) = KdeIni::read(&alloc::format!("{home}/.config/kwinrc")) {
        let deco = "org.kde.kdecoration2";
        // Plasma's defaults, used when the user never moved a button.
        let left = kwinrc.get(deco, "ButtonsOnLeft").unwrap_or("MS");
        let right = kwinrc.get(deco, "ButtonsOnRight").unwrap_or("HIAX");
        let (side, buttons) = titlebar_from_kde_layout(left, right);
        style.metrics.titlebar.button_side = side;
        style.metrics.titlebar.buttons = buttons;
        style.linux.titlebar_button_layout =
            OptionString::Some(alloc::format!("{left}|{right}").into());
        answered = true;
    }

    answered
}

/// Shared GTK config file (`gtk-3.0/settings.ini`), providing fallback defaults
/// for bare WMs or sessions whose daemon is unreachable.
fn gtk_settings_ini(env: &PlatformEnv) -> alloc::collections::BTreeMap<String, String> {
    let mut map = alloc::collections::BTreeMap::new();
    let home = env.home().unwrap_or_default();
    let candidates = [
        env.gtk_config_home().unwrap_or_default().to_string(),
        alloc::format!("{home}/.config/gtk-4.0/settings.ini"),
        alloc::format!("{home}/.config/gtk-3.0/settings.ini"),
    ];
    for path in candidates.iter().filter(|p| !p.is_empty()) {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                // First file wins: gtk-4.0 is more specific than gtk-3.0.
                map.entry(k.trim().to_string())
                    .or_insert_with(|| v.trim().to_string());
            }
        }
    }
    map
}

fn titlebar_side_from_layout(layout: &str) -> TitlebarButtonSide {
    let (left, _right) = layout.split_once(':').unwrap_or((layout, ""));
    if left.contains("close") {
        TitlebarButtonSide::Left
    } else {
        TitlebarButtonSide::Right
    }
}

/// XFCE settings store (`xfconf`), matching what `xfsettingsd` publishes via XSETTINGS.
/// Returns `Err` if `xfconf-query` is unavailable or fails.
fn discover_xfce_style(patience: &Patience) -> Result<SystemStyle, ()> {
    // The theme name is the probe: if xfconf cannot answer this, it is not
    // answering anything and a fallback is honest.
    let theme_name = xfconf_get("xsettings", "/Net/ThemeName", patience).ok_or(())?;

    // Prefer the window manager's theme (matching the titlebar) over `gtk-application-prefer-dark-theme`,
    // which may hold stale state from another session.
    let polarity_theme =
        xfconf_get("xfwm4", "/general/theme", patience).unwrap_or_else(|| theme_name.clone());

    let mut style = if theme_name_is_dark(&polarity_theme) {
        defaults::gnome_adwaita_dark()
    } else {
        defaults::gnome_adwaita_light()
    };

    if let Some(font) = xfconf_get("xsettings", "/Gtk/FontName", patience) {
        if let Some((name, size)) = parse_font_name_and_size(&font) {
            style.fonts.ui_font = OptionString::Some(name.into());
            style.fonts.ui_font_size = OptionF32::Some(size);
        } else {
            style.fonts.ui_font = OptionString::Some(font.into());
        }
    }
    if let Some(mono) = xfconf_get("xsettings", "/Gtk/MonospaceFontName", patience) {
        if let Some((name, size)) = parse_font_name_and_size(&mono) {
            style.fonts.monospace_font = OptionString::Some(name.into());
            style.fonts.monospace_font_size = OptionF32::Some(size);
        } else {
            style.fonts.monospace_font = OptionString::Some(mono.into());
        }
    }
    // The titlebar font is xfwm4's, not xsettings'.
    if let Some(title) = xfconf_get("xfwm4", "/general/title_font", patience) {
        if let Some((name, size)) = parse_font_name_and_size(&title) {
            style.fonts.title_font = OptionString::Some(name.into());
            style.fonts.title_font_size = OptionF32::Some(size);
        } else {
            style.fonts.title_font = OptionString::Some(title.into());
        }
    }

    Ok(style)
}

/// Discover XFCE icon theme, cursor, and titlebar buttons via xfconf.
/// Returns `false` if xfconf returned no values.
fn xfce_extras(style: &mut SystemStyle, patience: &Patience) -> bool {
    let mut answered = false;

    if let Some(icon) = xfconf_get("xsettings", "/Net/IconThemeName", patience) {
        style.linux.icon_theme = OptionString::Some(icon.into());
        answered = true;
    }
    if let Some(theme) = xfconf_get("xsettings", "/Net/ThemeName", patience) {
        style.linux.gtk_theme = OptionString::Some(theme.into());
        answered = true;
    }
    if let Some(cursor) = xfconf_get("xsettings", "/Gtk/CursorThemeName", patience) {
        style.linux.cursor_theme = OptionString::Some(cursor.into());
        answered = true;
    }
    if let Some(size) = xfconf_get("xsettings", "/Gtk/CursorThemeSize", patience) {
        if let Ok(sz) = size.parse::<u32>() {
            if sz > 0 {
                style.linux.cursor_size = sz;
            }
        }
    }
    if let Some(layout) = xfconf_get("xfwm4", "/general/button_layout", patience) {
        let (side, buttons) = titlebar_from_xfwm_layout(&layout);
        style.metrics.titlebar.button_side = side;
        style.metrics.titlebar.buttons = buttons;
        style.linux.titlebar_button_layout = OptionString::Some(layout.into());
        answered = true;
    }

    answered
}

/// `XCURSOR_THEME` / `XCURSOR_SIZE` - honoured by every Linux WM, and the
/// only cursor answer a bare tiling session gives.
fn apply_env_cursor_fallbacks(style: &mut SystemStyle, env: &PlatformEnv) {
    if style.linux.cursor_theme.is_none() {
        if let Some(t) = &env.xcursor_theme {
            style.linux.cursor_theme = OptionString::Some(t.clone().into());
        }
    }
    if style.linux.cursor_size == 0 {
        if let Some(s) = &env.xcursor_size {
            if let Ok(sz) = s.parse::<u32>() {
                style.linux.cursor_size = sz;
            }
        }
    }
}

/// Fallback GTK settings file floor for fields unanswered by earlier stores
/// (supports bare WMs such as Hyprland, Sway, or i3 without hardcoded Adwaita).
fn gtk_ini_extras(style: &mut SystemStyle, env: &PlatformEnv) {
    let ini = gtk_settings_ini(env);
    let gtk_ini_get = |key: &str| ini.get(key).cloned();
    if style.linux.icon_theme.is_none() {
        if let Some(v) = gtk_ini_get("gtk-icon-theme-name") {
            style.linux.icon_theme = OptionString::Some(v.into());
        }
    }
    if style.linux.gtk_theme.is_none() {
        if let Some(v) = gtk_ini_get("gtk-theme-name") {
            style.linux.gtk_theme = OptionString::Some(v.into());
        }
    }
    if style.linux.cursor_theme.is_none() {
        if let Some(v) = gtk_ini_get("gtk-cursor-theme-name") {
            style.linux.cursor_theme = OptionString::Some(v.into());
        }
    }
    if style.linux.cursor_size == 0 {
        if let Some(sz) = gtk_ini_get("gtk-cursor-theme-size").and_then(|v| v.parse::<u32>().ok()) {
            style.linux.cursor_size = sz;
        }
    }
    if style.fonts.ui_font.is_none() {
        if let Some(font) = gtk_ini_get("gtk-font-name") {
            if let Some((name, size)) = parse_font_name_and_size(&font) {
                style.fonts.ui_font = OptionString::Some(name.into());
                style.fonts.ui_font_size = OptionF32::Some(size);
            }
        }
    }
    if style.linux.titlebar_button_layout.is_none() {
        if let Some(layout) = gtk_ini_get("gtk-decoration-layout") {
            style.metrics.titlebar.button_side = titlebar_side_from_layout(&layout);
            style.metrics.titlebar.buttons.has_close = layout.contains("close");
            style.metrics.titlebar.buttons.has_minimize = layout.contains("minimize");
            style.metrics.titlebar.buttons.has_maximize = layout.contains("maximize");
            style.linux.titlebar_button_layout = OptionString::Some(layout.into());
        }
    }
}

fn discover_gnome_style(env: &PlatformEnv, gs: &Gsettings<'_>) -> Result<SystemStyle, ()> {
    // Check color-scheme first (GNOME 42+)
    let color_scheme =
        gs.get("org.gnome.desktop.interface", "color-scheme").unwrap_or_default();

    let is_dark = color_scheme.contains("prefer-dark")
        || gs.get("org.gnome.desktop.interface", "gtk-theme")
            .map(|t| t.to_lowercase().contains("dark"))
            .unwrap_or(false);

    let mut style = if is_dark {
        defaults::gnome_adwaita_dark()
    } else {
        defaults::gnome_adwaita_light()
    };

    // Font discovery
    if let Some(font_str) = gs.get("org.gnome.desktop.interface", "font-name") {
        // Format is typically "Cantarell 11" or "Ubuntu Regular 11"
        if let Some((name, size)) = parse_font_name_and_size(&font_str) {
            style.fonts.ui_font = OptionString::Some(name.into());
            style.fonts.ui_font_size = OptionF32::Some(size);
        } else {
            style.fonts.ui_font = OptionString::Some(font_str.into());
        }
    }

    if let Some(mono_str) = gs.get("org.gnome.desktop.interface", "monospace-font-name") {
        if let Some((name, size)) = parse_font_name_and_size(&mono_str) {
            style.fonts.monospace_font = OptionString::Some(name.into());
            style.fonts.monospace_font_size = OptionF32::Some(size);
        } else {
            style.fonts.monospace_font = OptionString::Some(mono_str.into());
        }
    }

    if let Some(title_str) = gs.get("org.gnome.desktop.wm.preferences", "titlebar-font") {
        if let Some((name, size)) = parse_font_name_and_size(&title_str) {
            style.fonts.title_font = OptionString::Some(name.into());
            style.fonts.title_font_size = OptionF32::Some(size);
        } else {
            style.fonts.title_font = OptionString::Some(title_str.into());
        }
    }

    // ── Text scaling ────────────────────────────────────────────────
    // GNOME's accessibility "Large Text" and every fractional-scaling setup express themselves in
    // `text-scaling-factor`, not in the font name. It is NOT multiplied into the sizes above any
    // more: it is the user's text scale (`SystemStyle::preferences`, read with the other
    // accessibility settings at the end of `discover`), which the layout applies to every font
    // size ONCE - a menu popup and a title bar included, so nothing is scaled twice.

    // Font rendering hints from desktop preferences rather than rasterizer defaults.
    if let Some(aa) = gs.get("org.gnome.desktop.interface", "font-antialiasing") {
        match aa.trim() {
            "none" => {
                style.text_rendering.font_smoothing_enabled = false;
                style.text_rendering.subpixel_type = SubpixelType::None;
            }
            "rgba" => {
                style.text_rendering.font_smoothing_enabled = true;
                // The subpixel order comes from its own key; default to RGB.
                style.text_rendering.subpixel_type = SubpixelType::Rgb;
            }
            // "grayscale" and anything unknown: smoothing on, no subpixel.
            _ => {
                style.text_rendering.font_smoothing_enabled = true;
                style.text_rendering.subpixel_type = SubpixelType::None;
            }
        }
    }
    if style.text_rendering.subpixel_type != SubpixelType::None {
        if let Some(order) = gs.get("org.gnome.desktop.interface", "font-rgba-order") {
            style.text_rendering.subpixel_type = match order.trim() {
                "bgr" => SubpixelType::Bgr,
                "vrgb" => SubpixelType::VRgb,
                "vbgr" => SubpixelType::VBgr,
                _ => SubpixelType::Rgb,
            };
        }
    }

    // Titlebar buttons: `button-layout` is `left:right` (e.g. `appmenu:minimize,maximize,close`).
    // Which side holds `close` decides the side, and only listed buttons are shown in CSD.
    if let Some(layout) = gs.get("org.gnome.desktop.wm.preferences", "button-layout") {
        style.metrics.titlebar.button_side = titlebar_side_from_layout(&layout);
        style.metrics.titlebar.buttons.has_close = layout.contains("close");
        style.metrics.titlebar.buttons.has_minimize = layout.contains("minimize");
        style.metrics.titlebar.buttons.has_maximize = layout.contains("maximize");
        style.linux.titlebar_button_layout = OptionString::Some(layout.into());
    }

    // ── Scrollbars ──────────────────────────────────────────────────

    // Overlay scrollbars (GNOME/Cinnamon/MATE) appear on hover and fade;
    // disabled means always-visible scrollbars that reserve layout space.
    if let Some(overlay) = gs.get("org.gnome.desktop.interface", "overlay-scrolling") {
        style.scrollbar_preferences.visibility = if overlay.trim() == "false" {
            ScrollbarVisibility::Always
        } else {
            ScrollbarVisibility::WhenScrolling
        };
    }

    // Track-click behavior (`gtk-primary-button-warps-slider`) lives in
    // `gtk-3.0/settings.ini` rather than GSettings; GTK defaults to warp.
    let gtk_ini = env
        .home()
        .and_then(|h| KdeIni::read(&alloc::format!("{h}/.config/gtk-3.0/settings.ini")));
    style.scrollbar_preferences.track_click = match gtk_ini
        .as_ref()
        .and_then(|i| i.get("Settings", "gtk-primary-button-warps-slider"))
    {
        Some(v) if matches!(v.trim(), "0" | "false") => ScrollbarTrackClick::PageUpDown,
        _ => ScrollbarTrackClick::JumpToPosition,
    };

    // Accent color (GNOME 47+)
    if let Some(accent) = gs.get("org.gnome.desktop.interface", "accent-color") {
        // GNOME accent-color is a named color like "blue", "teal", "green", etc.
        let color = match accent.trim() {
            "blue" => Some(ColorU::new_rgb(53, 132, 228)),
            "teal" => Some(ColorU::new_rgb(38, 162, 105)),
            "green" => Some(ColorU::new_rgb(46, 194, 82)),
            "yellow" => Some(ColorU::new_rgb(246, 211, 45)),
            "orange" => Some(ColorU::new_rgb(255, 120, 0)),
            "red" => Some(ColorU::new_rgb(237, 51, 59)),
            "pink" => Some(ColorU::new_rgb(220, 79, 133)),
            "purple" => Some(ColorU::new_rgb(145, 65, 172)),
            "slate" => Some(ColorU::new_rgb(111, 131, 150)),
            _ => None,
        };
        if let Some(c) = color {
            style.colors.accent = OptionColorU::Some(c);
        }
    }

    Ok(style)
}

/// Discover system style from KDE Plasma via `kreadconfig5` / `kreadconfig6`.
///
/// Queries kdeglobals for theme, fonts, and color scheme.
fn discover_kde_style(env: &PlatformEnv, gs: &Gsettings<'_>) -> Result<SystemStyle, ()> {
    // Parsed KDE config files in precedence order: `kcminputrc`, user `kdeglobals`,
    // named `.colors` scheme, and system defaults (avoids spawning `kreadconfig` per key).
    // Empty means non-KDE, falling through to GNOME/riced discovery.
    let sources = kde_color_sources(env);
    if sources.is_empty() {
        return Err(());
    }

    // One reader for every `r,g,b` value. Declared up here because dark/light
    // detection uses it too — the window background IS the answer, and reading
    // it is more reliable than any name.
    let read_kde_color = |group: &str, key: &str| -> Option<ColorU> {
        sources.iter().find_map(|src| src.color(group, key))
    };

    // Same shape for fonts and plain strings.
    let read_kde_font = |group: &str, key: &str| -> Option<(String, Option<f32>)> {
        sources.iter().find_map(|src| src.font(group, key))
    };
    let read_kde_str = |group: &str, key: &str| -> Option<String> {
        sources
            .iter()
            .find_map(|src| src.get(group, key))
            .map(String::from)
    };

    // Decide dark vs light from window background luminance when readable
    // (scheme names like "Nordic" or "Darkly" are unreliable); fall back to name matching.
    let color_scheme_name = read_kde_str("General", "ColorScheme").unwrap_or_default();
    let look_and_feel = read_kde_str("KDE", "LookAndFeelPackage").unwrap_or_default();

    let is_dark = match read_kde_color("Colors:Window", "BackgroundNormal") {
        // Rec. 601 luma, the same weighting the rest of the engine uses for
        // "is this surface dark?".
        Some(bg) => {
            let luma = 0.299 * f32::from(bg.r) + 0.587 * f32::from(bg.g) + 0.114 * f32::from(bg.b);
            luma < 128.0
        }
        None => {
            let name = color_scheme_name.to_lowercase();
            let laf = look_and_feel.to_lowercase();
            name.contains("dark") || laf.contains("dark")
        }
    };

    // Base on Breeze rather than Adwaita so unread or uncustomized fields keep KDE defaults.
    let mut style = if is_dark {
        defaults::kde_breeze_dark()
    } else {
        defaults::kde_breeze_light()
    };
    style.mode = if is_dark { DarkLightMode::Dark } else { DarkLightMode::Light };

    // ── Fonts ───────────────────────────────────────────────────────
    // KDE font spec: "Noto Sans,10,-1,5,50,0,0,0,0,0" (family, point size, …).
    if let Some((family, size)) = read_kde_font("General", "font") {
        style.fonts.ui_font = OptionString::Some(family.into());
        if let Some(sz) = size {
            style.fonts.ui_font_size = OptionF32::Some(sz);
        }
    }
    if let Some((family, size)) = read_kde_font("General", "fixed") {
        style.fonts.monospace_font = OptionString::Some(family.into());
        if let Some(sz) = size {
            style.fonts.monospace_font_size = OptionF32::Some(sz);
        }
    }

    // Menu font (configurable separately from the general UI font in Breeze).
    if let Some((family, size)) = read_kde_font("General", "menuFont") {
        style.fonts.menu_font = OptionString::Some(family.into());
        if let Some(sz) = size {
            style.fonts.menu_font_size = OptionF32::Some(sz);
        }
    }
    // Unset `menuFont`/`activeFont` falls back to the general font.
    if style.fonts.menu_font.is_none() {
        style.fonts.menu_font = style.fonts.ui_font.clone();
        style.fonts.menu_font_size = style.fonts.ui_font_size;
    }
    if style.fonts.title_font.is_none() {
        style.fonts.title_font = style.fonts.ui_font.clone();
        style.fonts.title_font_size = style.fonts.ui_font_size;
    }
    // A monospace family with no size is a half-answer: the fixed font is set
    // at the same point size as the UI font unless KDE said otherwise.
    if style.fonts.monospace_font_size.is_none() {
        style.fonts.monospace_font_size = style.fonts.ui_font_size;
    }

    // `smallestReadableFont` is Breeze's secondary/caption face.
    if let Some((family, size)) = read_kde_font("General", "smallestReadableFont") {
        style.fonts.small_font = OptionString::Some(family.into());
        if let Some(sz) = size {
            style.fonts.small_font_size = OptionF32::Some(sz);
        }
    }

    // The window title font (Breeze's `activeFont`), for CSD titlebars.
    if let Some((family, size)) = read_kde_font("WM", "activeFont") {
        style.fonts.title_font = OptionString::Some(family.into());
        if let Some(sz) = size {
            style.fonts.title_font_size = OptionF32::Some(sz);
        }
    }

    // Palette: read every Breeze color group so buttons, links, disabled text, and
    // selections do not fall through to Adwaita defaults.
    // Colors:View = content surfaces; Window = chrome; Button = controls; Selection = highlights.
    if let Some(c) = read_kde_color("Colors:Window", "BackgroundNormal") {
        style.colors.window_background = OptionColorU::Some(c);
        style.colors.under_page_background = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:View", "BackgroundNormal") {
        style.colors.background = OptionColorU::Some(c);
        // Colors:View is also the group every editable control is drawn in.
        style.colors.control_background = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:View", "ForegroundNormal") {
        style.colors.text = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:View", "ForegroundInactive") {
        style.colors.secondary_text = OptionColorU::Some(c);
        // Breeze greys a field's prompt with the view's inactive foreground.
        style.colors.placeholder_text = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:View", "ForegroundLink") {
        style.colors.link = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Button", "BackgroundNormal") {
        style.colors.button_face = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Button", "ForegroundNormal") {
        style.colors.button_text = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Button", "ForegroundInactive") {
        style.colors.disabled_text = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Selection", "BackgroundNormal") {
        style.colors.accent = OptionColorU::Some(c);
        style.colors.selection_background = OptionColorU::Some(c);
        // KDE has one selection group for items and text alike.
        style.colors.text_selection_background = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Selection", "ForegroundNormal") {
        style.colors.accent_text = OptionColorU::Some(c);
        style.colors.selection_text = OptionColorU::Some(c);
    }
    // An unfocused window's selection: Breeze dims it through ColorEffects,
    // but the inactive foreground is the closest value it publishes directly.
    if let Some(c) = read_kde_color("Colors:Window", "ForegroundInactive") {
        style.colors.selection_background_inactive = OptionColorU::Some(c);
    }
    // Selected text in a window without the keyboard, as KColorScheme makes it: the window's
    // background tinted with 40 % of the selection, under the window's ink.
    if let (Some(window), Some(selection)) = (
        read_kde_color("Colors:Window", "BackgroundNormal"),
        read_kde_color("Colors:Selection", "BackgroundNormal"),
    ) {
        style.colors.text_selection_background_inactive =
            OptionColorU::Some(window.interpolate(&selection, 0.4));
        style.colors.selection_text_inactive =
            read_kde_color("Colors:Window", "ForegroundNormal").into();
    }
    // Breeze draws separators in the window group's alternate background.
    if let Some(c) = read_kde_color("Colors:Window", "BackgroundAlternate") {
        style.colors.separator = OptionColorU::Some(c);
    }

    // Window decoration button side from `kwinrc` (`org.kde.kdecoration2`):
    // decided by which side holds `X` (close), since Plasma defaults `ButtonsOnLeft=M`
    // (app menu) and `ButtonsOnRight=IAX` (controls).
    let kwinrc = env
        .home()
        .and_then(|h| KdeIni::read(&alloc::format!("{h}/.config/kwinrc")));
    let deco = |key: &str| -> Option<String> {
        kwinrc
            .as_ref()
            .and_then(|k| k.get("org.kde.kdecoration2", key))
            .map(String::from)
    };
    let buttons_left = deco("ButtonsOnLeft").unwrap_or_default();
    let buttons_right = deco("ButtonsOnRight").unwrap_or_else(|| "IAX".to_string());
    // 'X' is close in KDE's button-letter alphabet.
    style.metrics.titlebar.button_side = if buttons_left.contains('X') {
        TitlebarButtonSide::Left
    } else {
        TitlebarButtonSide::Right
    };
    let all_buttons = alloc::format!("{buttons_left}{buttons_right}");
    style.metrics.titlebar.buttons.has_close = all_buttons.contains('X');
    style.metrics.titlebar.buttons.has_minimize = all_buttons.contains('I');
    style.metrics.titlebar.buttons.has_maximize = all_buttons.contains('A');
    style.linux.titlebar_button_layout =
        OptionString::Some(alloc::format!("{buttons_left}:{buttons_right}").into());

    // Scrollbars: Breeze scrollbars are always visible and reserve layout space
    // (Qt has no overlay-scrollbar setting, so avoid `Auto` defaulting to overlay).
    style.scrollbar_preferences.visibility = ScrollbarVisibility::Always;

    // Build scrollbar colors from the detected palette (window background groove,
    // muted foreground handle) so any user color scheme is honored.
    {
        use azul_css::props::style::scrollbar::ComputedScrollbarStyle;
        // Groove uses window surface; handle uses muted tone from the active color scheme.
        let groove = read_kde_color("Colors:Window", "BackgroundNormal")
            .or_else(|| style.colors.window_background.into_option());
        // Breeze `scrollBarHandleColor()` composites `WindowText` at 0.5 alpha over the
        // groove (full-alpha `ForegroundInactive` looks too heavy).
        let handle = read_kde_color("Colors:Window", "ForegroundNormal")
            .or_else(|| read_kde_color("Colors:Button", "ForegroundNormal"))
            .or_else(|| style.colors.text.into_option())
            .map(|c| ColorU { a: 128, ..c });
        if groove.is_some() || handle.is_some() {
            let width = style.scrollbar.as_deref().and_then(|s| s.width.clone());
            style.scrollbar = Some(Box::new(ComputedScrollbarStyle {
                width,
                thumb_color: handle,
                track_color: groove,
                // Breeze metrics (`breezemetrics.h`): 21 px groove (`ScrollBar_Extend`),
                // 6 px handle (`ScrollBar_SliderWidth`) with half-width radius.
                handle_width: Some(6.0),
                handle_radius: Some(3.0),
            }));
        }
    }

    // Track clicks jump to the clicked position by default (`ScrollbarLeftClickNavigatesByPage`
    // is opt-in, whereas the engine enum defaults to `PageUpDown`).
    style.scrollbar_preferences.track_click =
        match read_kde_str("KDE", "ScrollbarLeftClickNavigatesByPage") {
            Some(v) if v.trim().eq_ignore_ascii_case("true") => ScrollbarTrackClick::PageUpDown,
            _ => ScrollbarTrackClick::JumpToPosition,
        };

    // Titlebar colors (CSD): KDE stores active and state-qualified inactive header
    // palettes in `Colors:Header` so CSD titlebars match native windows.
    if let Some(c) = read_kde_color("Colors:Header", "BackgroundNormal") {
        style.metrics.titlebar.background_active = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Header|Inactive", "BackgroundNormal") {
        style.metrics.titlebar.background_inactive = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Header", "ForegroundNormal") {
        style.metrics.titlebar.text_active = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Header|Inactive", "ForegroundNormal")
        .or_else(|| read_kde_color("Colors:Header", "ForegroundInactive"))
    {
        style.metrics.titlebar.text_inactive = OptionColorU::Some(c);
    }
    // Breeze highlights hovered controls with decoration-hover color and close with negative (red).
    if let Some(c) = read_kde_color("Colors:Header", "DecorationHover")
        .or_else(|| read_kde_color("Colors:Window", "DecorationHover"))
    {
        style.metrics.titlebar.button_hover_background = OptionColorU::Some(c);
    }
    if let Some(c) = read_kde_color("Colors:Window", "ForegroundNegative")
        .or_else(|| read_kde_color("Colors:View", "ForegroundNegative"))
    {
        style.metrics.titlebar.close_button_hover_background = OptionColorU::Some(c);
    }

    // Behavior / motion: Plasma animation scale factor (0 = instant / reduced motion).
    if let Some(factor) = read_kde_str("KDE", "AnimationDurationFactor") {
        if let Ok(f) = factor.trim().parse::<f32>() {
            style.animation.animation_duration_factor = f;
            // the factor and the font DPI, as the typed preferences
            let kde = azul_css::accessibility_raw::RawKde {
                animation_duration_factor: Some(f),
                force_font_dpi: read_kde_str("General", "forceFontDPI")
                    .and_then(|dpi| dpi.trim().parse::<f32>().ok()),
            }
            .into_preferences();
            style.set_preferences(style.preferences.overlaid(&kde));
        }
    }

    // Icon and cursor themes from KDE config (KDE sessions often lack gsettings or carry stale GNOME values).
    if let Some(icon) = read_kde_str("Icons", "Theme") {
        style.linux.icon_theme = OptionString::Some(icon.into());
    }
    // kcminputrc `[Mouse]` first (where KDE actually writes it), kdeglobals
    // `[General]` second for the older spelling.
    if let Some(cursor) =
        read_kde_str("Mouse", "cursorTheme").or_else(|| read_kde_str("General", "cursorTheme"))
    {
        style.linux.cursor_theme = OptionString::Some(cursor.into());
    }
    if let Some(size) = read_kde_str("Mouse", "cursorSize").and_then(|v| v.parse::<u32>().ok()) {
        style.linux.cursor_size = size;
    }

    // The widget style (Breeze, Oxygen, Fusion, a third-party QStyle) — the
    // closest thing KDE has to GTK's theme name, and what tells a consumer
    // which look the rest of the session is wearing.
    if let Some(widget_style) = read_kde_str("KDE", "widgetStyle") {
        style.linux.gtk_theme = OptionString::Some(widget_style.into());
    }
    // A GTK theme name, when the session has one, is the better answer for
    // GTK-hosted chrome and overwrites the QStyle above.
    if let Some(gtk) = gs.get("org.gnome.desktop.interface", "gtk-theme") {
        style.linux.gtk_theme = OptionString::Some(gtk.into());
    }

    Ok(style)
}

/// Discover system style from "riced" desktops: Hyprland, Sway, i3, pywal.
///
/// Checks for pywal `colors.json`, parses Hyprland/Sway/i3 configs for
/// rounding, borders, and accent colors.  Falls back to gsettings for the
/// GTK font if available.
fn discover_riced_style(env: &PlatformEnv, gs: &Gsettings<'_>) -> Result<SystemStyle, ()> {
    let home = env.home().ok_or(())?;

    let is_hyprland = env.hyprland_instance_signature.is_some();
    let is_sway = env.swaysock.is_some();
    let is_i3 = env.i3sock.is_some();

    if !is_hyprland && !is_sway && !is_i3 {
        // Not a known riced WM
        return Err(());
    }

    let mut style = defaults::gnome_adwaita_dark();

    let de_name = if is_hyprland {
        "Hyprland"
    } else if is_sway {
        "Sway"
    } else {
        "i3"
    };
    style.platform = Platform::Linux(DesktopEnvironment::Other(AzString::from(de_name)));

    // ── pywal colors ────────────────────────────────────────────────
    let pywal_path = alloc::format!("{}/.cache/wal/colors.json", home);
    if let Ok(json_str) = std::fs::read_to_string(&pywal_path) {
        parse_pywal_colors(&json_str, &mut style);
    }

    // ── Hyprland config ─────────────────────────────────────────────
    if is_hyprland {
        let hypr_conf = alloc::format!("{}/.config/hypr/hyprland.conf", home);
        if let Ok(conf) = std::fs::read_to_string(&hypr_conf) {
            parse_hyprland_config(&conf, &mut style);
        }
    }

    // ── Sway config ─────────────────────────────────────────────────
    if is_sway {
        let sway_conf = alloc::format!("{}/.config/sway/config", home);
        if let Ok(conf) = std::fs::read_to_string(&sway_conf) {
            parse_sway_config(&conf, &mut style);
        }
    }

    // ── i3 config ───────────────────────────────────────────────────
    if is_i3 {
        let i3_conf = alloc::format!("{}/.config/i3/config", home);
        if let Ok(conf) = std::fs::read_to_string(&i3_conf) {
            parse_sway_config(&conf, &mut style); // i3 and sway share similar config syntax
        }
    }

    // ── GTK font fallback via gsettings ─────────────────────────────
    if style.fonts.ui_font.is_none() {
        if let Some(font_str) = gs.get("org.gnome.desktop.interface", "font-name") {
            if let Some((name, size)) = parse_font_name_and_size(&font_str) {
                style.fonts.ui_font = OptionString::Some(name.into());
                style.fonts.ui_font_size = OptionF32::Some(size);
            }
        }
    }

    Ok(style)
}

/// Parse pywal `colors.json` and apply to the style.
///
/// Expected format (simplified):
/// ```json
/// {
///   "special": { "background": "#1a1b26", "foreground": "#c0caf5", "cursor": "#c0caf5" },
///   "colors": { "color0": "#1a1b26", "color1": "#f7768e", ... "color15": "#c0caf5" }
/// }
/// ```
fn parse_pywal_colors(json_str: &str, style: &mut SystemStyle) {
    // Minimal JSON extraction — no serde needed for this flat structure
    fn extract_json_value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
        let pattern = alloc::format!("\"{}\"", key);
        let idx = json.find(&pattern)?;
        let after_key = &json[idx + pattern.len()..];
        // Skip whitespace and colon
        let after_colon = after_key.find(':').map(|i| &after_key[i + 1..])?;
        let trimmed = after_colon.trim_start();
        if trimmed.starts_with('"') {
            let start = 1;
            let end = trimmed[start..].find('"')?;
            Some(&trimmed[start..start + end])
        } else {
            None
        }
    }

    if let Some(bg) = extract_json_value(json_str, "background") {
        if let Ok(c) = parse_css_color(bg) {
            style.colors.window_background = OptionColorU::Some(c);
            style.mode = DarkLightMode::Dark; // pywal usually means dark
        }
    }

    if let Some(fg) = extract_json_value(json_str, "foreground") {
        if let Ok(c) = parse_css_color(fg) {
            style.colors.text = OptionColorU::Some(c);
        }
    }

    if let Some(cursor) = extract_json_value(json_str, "cursor") {
        if let Ok(c) = parse_css_color(cursor) {
            style.colors.accent = OptionColorU::Some(c);
        }
    }

    // Try color1 as an accent alternative if cursor wasn't useful
    if style.colors.accent.is_none() {
        if let Some(color1) = extract_json_value(json_str, "color1") {
            if let Ok(c) = parse_css_color(color1) {
                style.colors.accent = OptionColorU::Some(c);
            }
        }
    }
}

/// Parse Hyprland config for rounding, border_size, and `col.active_border`.
fn parse_hyprland_config(conf: &str, style: &mut SystemStyle) {
    for line in conf.lines() {
        let line = line.trim();
        // Skip comments
        if line.starts_with('#') {
            continue;
        }

        if let Some(val) = extract_config_value(line, "rounding") {
            if let Ok(px) = val.parse::<f32>() {
                style.metrics.corner_radius = OptionPixelValue::Some(PixelValue::from_metric(
                    azul_css::props::basic::length::SizeMetric::Px,
                    px,
                ));
            }
        }

        if let Some(val) = extract_config_value(line, "border_size") {
            if let Ok(px) = val.parse::<f32>() {
                style.focus_visuals.focus_border_width = OptionPixelValue::Some(
                    PixelValue::from_metric(azul_css::props::basic::length::SizeMetric::Px, px),
                );
            }
        }

        if let Some(val) = extract_config_value(line, "col.active_border") {
            // Hyprland colors: "rgba(33ccffee)" or "rgb(33ccff)"
            let color_str = val.trim();
            if let Some(hex) = color_str
                .strip_prefix("rgba(")
                .and_then(|s| s.strip_suffix(')'))
            {
                if let Ok(c) = parse_css_color(&alloc::format!("#{}", hex)) {
                    style.colors.accent = OptionColorU::Some(c);
                }
            } else if let Some(hex) = color_str
                .strip_prefix("rgb(")
                .and_then(|s| s.strip_suffix(')'))
            {
                if let Ok(c) = parse_css_color(&alloc::format!("#{}", hex)) {
                    style.colors.accent = OptionColorU::Some(c);
                }
            }
        }
    }
}

/// Parse Sway/i3 config for border-related settings and accent colors.
fn parse_sway_config(conf: &str, style: &mut SystemStyle) {
    for line in conf.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }

        // "default_border pixel 2"
        if line.starts_with("default_border") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 && parts[1] == "pixel" {
                if let Ok(px) = parts[2].parse::<f32>() {
                    style.focus_visuals.focus_border_width = OptionPixelValue::Some(
                        PixelValue::from_metric(azul_css::props::basic::length::SizeMetric::Px, px),
                    );
                }
            }
        }

        // "client.focused #4c7899 #285577 #ffffff #2e9ef4 #285577"
        if line.starts_with("client.focused ") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            // parts[1] = border, parts[2] = background, parts[3] = text, parts[4] = indicator
            if parts.len() >= 3 {
                if let Ok(c) = parse_css_color(parts[2]) {
                    style.colors.accent = OptionColorU::Some(c);
                }
            }
        }

        // "font pango:DejaVu Sans Mono 10"
        if line.starts_with("font ") {
            let rest = line.strip_prefix("font ").unwrap_or("");
            let rest = rest.strip_prefix("pango:").unwrap_or(rest);
            if let Some((name, size)) = parse_font_name_and_size(rest) {
                style.fonts.ui_font = OptionString::Some(name.into());
                style.fonts.ui_font_size = OptionF32::Some(size);
            }
        }
    }
}

/// Extract a value from a "key = value" or "key value" config line.
fn extract_config_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let line = line.trim();
    if !line.starts_with(key) {
        return None;
    }
    let after_key = &line[key.len()..];
    if after_key.is_empty() {
        return None;
    }
    // The character immediately after the key must be whitespace or '='
    // to avoid matching a longer keyword (e.g. "rounding_power" for "rounding").
    let first = after_key.as_bytes()[0];
    if first != b'=' && !first.is_ascii_whitespace() {
        return None;
    }
    let rest = after_key.trim_start();
    if rest.starts_with('=') {
        Some(rest[1..].trim())
    } else {
        // "key value" form (whitespace separator)
        Some(rest)
    }
}

// ── OS version detection ────────────────────────────────────────────────

/// Detect the Linux kernel version from `/proc/sys/kernel/osrelease` (avoiding a `uname -r` subprocess).
/// Returns `OsVersion::unknown()` on failure.
fn detect_linux_version() -> OsVersion {
    match std::fs::read_to_string("/proc/sys/kernel/osrelease") {
        Ok(release) => linux_version_of(&release),
        Err(_) => OsVersion::unknown(),
    }
}

/// The OS version a kernel release text names: "6.5.0-44-generic" is major 6, minor 5, encoded as
/// `major * 1000 + minor` to allow ordering; text with no such start is unknown.
pub(crate) fn linux_version_of(release: &str) -> OsVersion {
    let mut parts = release.trim().split('.');
    let major = parts.next().and_then(|part| part.parse::<u32>().ok());
    // "6.8-rc1" has a minor of 8: the digits at the start of the part
    let minor = parts.next().and_then(|part| {
        let digits = part.len() - part.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        part[..digits].parse::<u32>().ok()
    });
    match (major, minor) {
        (Some(major), Some(minor)) => OsVersion::new(OsFamily::Linux, major * 1000 + minor),
        _ => OsVersion::unknown(),
    }
}

// ── Accessibility queries ───────────────────────────────────────────────

/// What GNOME's settings say of the user's accessibility options: the text scaling factor ("Large
/// text" is 1.25), the animations, the high contrast, the pointer size, the screen reader and the
/// magnifier. A key the schema does not have (a KDE session, GNOME before the move of
/// `high-contrast` into `org.gnome.desktop.a11y.interface`) is `None`: unknown, not off.
fn read_gnome_raw(gs: &Gsettings<'_>, portal: PortalPreferences) -> azul_css::accessibility_raw::RawGnome {
    let flag = |schema: &str, key: &str| gs.get(schema, key).map(|value| value.trim() == "true");
    let number = |schema: &str, key: &str| -> Option<f32> {
        gs.get(schema, key).and_then(|value| value.trim().parse::<f32>().ok())
    };
    // `high-contrast`: its own schema since GNOME 3.x, the interface schema before, and a GTK theme
    // named "HighContrast" in any case.
    let high_contrast = flag("org.gnome.desktop.a11y.interface", "high-contrast")
        .or_else(|| flag("org.gnome.desktop.interface", "high-contrast"))
        .or_else(|| {
            gs.get("org.gnome.desktop.interface", "gtk-theme")
                .map(|theme| theme.contains("HighContrast"))
        });
    azul_css::accessibility_raw::RawGnome {
        text_scaling_factor: number("org.gnome.desktop.interface", "text-scaling-factor"),
        enable_animations: flag("org.gnome.desktop.interface", "enable-animations"),
        high_contrast,
        cursor_size: number("org.gnome.desktop.interface", "cursor-size")
            .map(|size| size.max(0.0) as u32),
        screen_reader: flag("org.gnome.desktop.a11y.applications", "screen-reader-enabled"),
        screen_magnifier: flag("org.gnome.desktop.a11y.applications", "screen-magnifier-enabled"),
        portal_contrast: portal.contrast,
        portal_reduced_motion: portal.reduced_motion,
        // GNOME 50's own key ('no-preference' | 'reduce'), and GNOME 46's "On/Off Shapes"
        reduced_motion_key: gs
            .get("org.gnome.desktop.a11y.interface", "reduced-motion")
            .map(|value| value.trim() == "reduce"),
        show_status_shapes: flag("org.gnome.desktop.a11y.interface", "show-status-shapes"),
    }
}

// ── Language detection ──────────────────────────────────────────────────

/// Detect the user's language from environment variables (`LANGUAGE` > `LANG` > `LC_ALL`).
/// Returns a BCP 47-style tag (e.g. `"en-US"`), falling back to `"en-US"` if unset.
fn detect_language_linux(env: &PlatformEnv) -> AzString {
    // LANGUAGE can contain a colon-separated list; take the first entry
    if let Some(lang) = env.language.as_deref() {
        let first = lang.split(':').next().unwrap_or("en_US");
        let first = first.split('.').next().unwrap_or("en_US");
        if !first.is_empty() {
            return AzString::from(first.replace('_', "-"));
        }
    }
    if let Some(lang) = env.lang.as_deref() {
        let lang = lang.split('.').next().unwrap_or("en_US");
        if !lang.is_empty() && lang != "C" && lang != "POSIX" {
            return AzString::from(lang.replace('_', "-"));
        }
    }
    if let Some(lang) = env.lc_all.as_deref() {
        let lang = lang.split('.').next().unwrap_or("en_US");
        if !lang.is_empty() && lang != "C" && lang != "POSIX" {
            return AzString::from(lang.replace('_', "-"));
        }
    }
    AzString::from_const_str("en-US")
}

/// The user's language as the environment names it, before an app exists: what `AppConfig::create`
/// puts in `system_style.language` (`App::create` discovers the whole style later, resolved
/// against the app's languages, from the same variables).
pub(crate) fn language_at_start(env: &PlatformEnv) -> azul_css::system::SystemLanguage {
    azul_css::system::SystemLanguage::resolve(detect_language_linux(env).as_str(), &[])
}

// ── App-specific stylesheet loading ─────────────────────────────────────

// ── Font parsing helper ─────────────────────────────────────────────────

/// Parse a font string like "Cantarell 11" or "Ubuntu Bold 12" into
/// (font_name, size).  The size is the last whitespace-separated token
/// that can be parsed as a float.
fn parse_font_name_and_size(s: &str) -> Option<(String, f32)> {
    let s = s.trim();
    if let Some(last_space) = s.rfind(' ') {
        let (name_part, size_part) = s.split_at(last_space);
        if let Ok(size) = size_part.trim().parse::<f32>() {
            // Some configs (e.g. Mint `Noto Sans,  10`) append size after a comma; keep only the family name.
            let name = name_part
                .split(',')
                .map(str::trim)
                .find(|part| !part.is_empty())
                .unwrap_or("")
                .to_string();
            if name.is_empty() {
                return None;
            }
            return Some((name, size));
        }
    }
    None
}

/// Copy `SystemFonts::title_font{,_size}` into `TitlebarMetrics::title_font{,_size,_weight}`.
///
/// Converts Pango font points (`SystemFonts`) to CSS pixels (`TitlebarMetrics`) at 96 dpi
/// (e.g. 10 pt -> 13.3 px).
fn adopt_desktop_titlebar_font(style: &mut SystemStyle) {
    use azul_css::{corety::OptionU16, props::basic::pixel::PT_TO_PX};

    let tm = &mut style.metrics.titlebar;
    if let OptionString::Some(family) = &style.fonts.title_font {
        tm.title_font_weight = OptionU16::Some(font_weight_from_family_name(family.as_str()));
        tm.title_font = OptionString::Some(family.clone());
    }
    if let OptionF32::Some(pt) = style.fonts.title_font_size {
        if pt.is_finite() && pt > 0.0 {
            tm.title_font_size = OptionF32::Some(pt * PT_TO_PX);
        }
    }
}

/// Infer CSS font weight from Pango style words in a title font string (e.g. "Medium", "Bold"),
/// defaulting to 400 when none is present.
fn font_weight_from_family_name(name: &str) -> u16 {
    let n = name.to_ascii_lowercase();
    // Longest first: "semibold" must not be read by the "bold" arm, nor
    // "extralight" by "light".
    for (word, weight) in [
        ("extrabold", 800u16),
        ("ultrabold", 800),
        ("semibold", 600),
        ("demibold", 600),
        ("extralight", 200),
        ("ultralight", 200),
        ("semilight", 350),
        ("black", 900),
        ("heavy", 900),
        ("bold", 700),
        ("medium", 500),
        ("light", 300),
        ("thin", 100),
    ] {
        if n.contains(word) {
            return weight;
        }
    }
    400
}

// ── Public entry point ───────────────────────────────────────────────────

/// Discover the Linux system style for a window that waits for it: half a second at most. A desktop that is slower is
/// [`DesktopAnswer::Late`]: the style holds what the files say, and the window's [`PreferenceWatcher`] brings the whole one.
///
/// Tries XDG Desktop Portal first (raw D-Bus), then CLI-based discovery
/// (KDE, GNOME, riced desktops), and finally hardcoded GNOME Adwaita defaults.
pub(crate) fn discover(
    known_languages: &[azul_css::system::SystemLanguage],
    env: &PlatformEnv,
) -> (SystemStyle, DesktopAnswer) {
    let patience = Patience::for_a_window();
    let style = discover_with(known_languages, env, &patience);
    if patience.ran_out() {
        crate::plog_info!("system style: the desktop has not answered yet, the window starts without it");
        return (style, DesktopAnswer::Late);
    }
    (style, DesktopAnswer::Whole)
}

fn discover_with(
    known_languages: &[azul_css::system::SystemLanguage],
    env: &PlatformEnv,
    patience: &Patience,
) -> SystemStyle {
    // Query session desktop once; subsequent discovery branches key on it.
    let desktop_env = azul_css::system::detect_linux_desktop_env(env);
    // The GSettings of this discovery: a schema is read with one process, on its first question.
    let gs = Gsettings::new(patience);

    // ── 1. Try XDG Desktop Portal (D-Bus) ───────────────────────────
    // Two fifths of the time at most: a portal that hangs leaves the desktop's own store its turn.
    let for_the_portal = patience.left().map_or(core::time::Duration::ZERO, |left| left * 2 / 5);
    let portal_result = query_xdg_portal(env, &patience.part(for_the_portal));

    if let Some((color_scheme, _)) = portal_result {
        crate::plog_debug!(
            "system style: xdg-desktop-portal color-scheme={}",
            color_scheme
        );
    } else {
        // Portal probe unavailable or rejected (e.g. the raw-D-Bus handshake) —
        // non-fatal. Visible only with AZ_LOG on.
        crate::plog_debug!(
            "system style: xdg-desktop-portal unavailable; falling back to CLI/defaults"
        );
    }

    // Portal results refine light/dark preference and accent color below rather than replacing
    // desktop-specific fonts, metrics, and palettes with GNOME Adwaita defaults.

    // CLI-based discovery: `AZ_RICING=force` prioritizes riced sources (Hyprland, pywal)
    // when `XDG_CURRENT_DESKTOP` still says `gnome`.
    let force_riced = matches!(
        azul_css::rice::installed_mode().unwrap_or_default(),
        azul_css::system::RicingMode::Force,
    );

    // Did the desktop's own store answer, or are we on built-in defaults?
    // The portal is only allowed to speak for the second case.
    let mut desktop_answered = false;
    let mut style = if force_riced {
        let found = discover_riced_style(env, &gs)
            .or_else(|_| discover_kde_style(env, &gs))
            .or_else(|_| discover_gnome_style(env, &gs));
        desktop_answered = found.is_ok();
        found.unwrap_or_else(|_| defaults::gnome_adwaita_light())
    } else {
        // Normal priority: KDE > GNOME > riced > defaults.
        // Prefer the active desktop's own store so stale configs from other DEs do not win.
        let found = match linux_settings_source(&desktop_env) {
            LinuxSettingsSource::KdeConfig => {
                discover_kde_style(env, &gs).or_else(|_| discover_gnome_style(env, &gs))
            }
            LinuxSettingsSource::Gsettings => {
                discover_gnome_style(env, &gs).or_else(|_| discover_kde_style(env, &gs))
            }
            LinuxSettingsSource::Xfconf => discover_xfce_style(patience)
                .or_else(|_| discover_gnome_style(env, &gs))
                .or_else(|_| discover_riced_style(env, &gs)),
            LinuxSettingsSource::LxqtConfig | LinuxSettingsSource::Riced => {
                discover_riced_style(env, &gs)
                    .or_else(|_| discover_gnome_style(env, &gs))
                    .or_else(|_| discover_kde_style(env, &gs))
            }
        };
        desktop_answered = found.is_ok();
        found.unwrap_or_else(|_| defaults::gnome_adwaita_light())
    };

    // Portal refines only fields not decided by the desktop store (on XFCE, the WM theme decides polarity).
    if let Some((color_scheme, accent_rgb)) = portal_result.filter(|_| !desktop_answered) {
        match color_scheme {
            1 if style.mode != DarkLightMode::Dark => {
                let fonts = style.fonts.clone();
                let linux = style.linux.clone();
                let metrics = style.metrics.clone();
                style = defaults::gnome_adwaita_dark();
                style.fonts = fonts;
                style.linux = linux;
                style.metrics = metrics;
            }
            2 if style.mode != DarkLightMode::Light => {
                let fonts = style.fonts.clone();
                let linux = style.linux.clone();
                let metrics = style.metrics.clone();
                style = defaults::gnome_adwaita_light();
                style.fonts = fonts;
                style.linux = linux;
                style.metrics = metrics;
            }
            _ => {}
        }
        if let Some((r, g, b)) = accent_rgb {
            style.colors.accent = OptionColorU::Some(ColorU::new_rgb(
                (r.clamp(0.0, 1.0) * 255.0) as u8,
                (g.clamp(0.0, 1.0) * 255.0) as u8,
                (b.clamp(0.0, 1.0) * 255.0) as u8,
            ));
        }
    }

    // ── 3. Fill in extras and metadata ──────────────────────────────
    discover_linux_extras(&mut style, env, &desktop_env, &gs);
    // The titlebar is the desktop's, and so is its type: whatever the store
    // above reported for the window title now reaches the metrics a CSD
    // titlebar is built from.
    adopt_desktop_titlebar_font(&mut style);
    style.platform = Platform::Linux(desktop_env.clone());
    style.language = azul_css::system::SystemLanguage::resolve(
        detect_language_linux(env).as_str(),
        known_languages,
    );
    style.os_version = detect_linux_version();

    // The user's accessibility settings: the text size, the animations, the contrast, the
    // pointer, the screen reader. The desktop's own answer (GNOME's gsettings; KDE's was read with
    // its other settings above) is laid over nothing: every option a desktop does not have stays
    // unknown.
    let portal = if portal_result.is_some() { query_portal_preferences(env, patience) } else { PortalPreferences::default() };
    let reported = style.preferences.overlaid(&read_gnome_raw(&gs, portal).into_preferences());
    style.set_preferences(reported);

    // The user's stylesheets (`~/.azul/css/<theme>/`, and the legacy
    // `$XDG_CONFIG_HOME/azul/styles/<exe>.css`) are not a system style: the
    // rice loader (`azul_css::rice`) reads them for every window.

    // `AZ_MODE=light|dark` overrides the resolved theme before `DISCOVERED_THEME` is recorded,
    // keeping the detected desktop palette family (e.g. Breeze Light on KDE).
    let kde_session = matches!(
        linux_settings_source(&desktop_env),
        LinuxSettingsSource::KdeConfig
    );
    azul_css::system::apply_env_mode_pin(
        &mut style,
        || {
            if kde_session {
                defaults::kde_breeze_light()
            } else {
                defaults::gnome_adwaita_light()
            }
        },
        || {
            if kde_session {
                defaults::kde_breeze_dark()
            } else {
                defaults::gnome_adwaita_dark()
            }
        },
    );

    // Record full detection's light/dark conclusion for portal-less sessions (see `effective_system_theme`).
    DISCOVERED_THEME.store(
        match style.mode {
            DarkLightMode::Dark => 1,
            DarkLightMode::Light => 2,
        },
        core::sync::atomic::Ordering::Relaxed,
    );

    style
}

// Runtime light/dark switching

/// Desktop light/dark preference last observed by the watcher (`0` = unset, `1` = dark, `2` = light).
/// Shared as a process-wide atomic so each window compares against its own `current_window_state.theme`.
static OBSERVED_COLOR_SCHEME: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

static THEME_WATCHER: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// Startup detection light/dark conclusion (`0` = unset, `1` = dark, `2` = light),
/// used when the portal reports no preference.
static DISCOVERED_THEME: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// The theme detection read from the desktop's own config at startup.
fn discovered_startup_theme() -> Option<DarkLightMode> {
    match DISCOVERED_THEME.load(core::sync::atomic::Ordering::Relaxed) {
        1 => Some(DarkLightMode::Dark),
        2 => Some(DarkLightMode::Light),
        _ => None,
    }
}

/// Effective window theme: live portal observation when present, otherwise the startup
/// detection result (supporting portal-less sessions and bare WMs).
fn effective_system_theme(observed: Option<DarkLightMode>, discovered: Option<DarkLightMode>) -> Option<DarkLightMode> {
    observed.or(discovered)
}

/// Map XDG `color-scheme` (`0` = no preference, `1` = dark, `2` = light) onto [`Theme`].
/// Yields `None` for no preference so startup detection can still supply the theme.
fn color_scheme_to_theme(scheme: u32) -> Option<DarkLightMode> {
    match scheme {
        1 => Some(DarkLightMode::Dark),
        2 => Some(DarkLightMode::Light),
        _ => None,
    }
}

/// Return the watcher-observed system theme via a relaxed atomic load
/// (D-Bus I/O runs on the background watcher thread).
pub(crate) fn observed_system_theme(env: &PlatformEnv) -> Option<DarkLightMode> {
    ensure_theme_watcher(env);
    match OBSERVED_COLOR_SCHEME.load(core::sync::atomic::Ordering::Relaxed) {
        1 => Some(DarkLightMode::Dark),
        2 => Some(DarkLightMode::Light),
        _ => None,
    }
}

/// Process-wide `eventfd` monitored by both Linux event loops so a theme change wakes
/// idle `poll(2)` loops without waiting for timers or input events.
static THEME_WAKE_FD: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(-1);

/// Eventfd to register in an event-loop backend's poll set, or `-1` if creation failed.
/// Starts the theme watcher as a side effect.
pub(crate) fn theme_wake_fd(env: &PlatformEnv) -> i32 {
    ensure_theme_watcher(env);
    THEME_WAKE_FD.load(core::sync::atomic::Ordering::Relaxed)
}

/// Drain the wake eventfd counter so `poll(2)` clears readiness;
/// callers re-read `observed_system_theme` as the source of truth.
pub(crate) fn drain_theme_wake() {
    let fd = THEME_WAKE_FD.load(core::sync::atomic::Ordering::Relaxed);
    if fd < 0 {
        return;
    }
    let mut n: u64 = 0;
    unsafe {
        libc::read(fd, core::ptr::addr_of_mut!(n).cast::<libc::c_void>(), 8);
    }
}

/// Publish a scheme the watcher just learned, and wake every parked loop.
fn publish_color_scheme(scheme: u32) {
    if color_scheme_to_theme(scheme).is_none() {
        return;
    }
    let previous = OBSERVED_COLOR_SCHEME.swap(scheme as u8, core::sync::atomic::Ordering::Relaxed);
    if previous == scheme as u8 {
        return;
    }
    wake_windows();
}

/// Wakes the loop of every window that waits for an event.
fn wake_windows() {
    let fd = THEME_WAKE_FD.load(core::sync::atomic::Ordering::Relaxed);
    if fd < 0 {
        return;
    }
    let one: u64 = 1;
    unsafe {
        libc::write(fd, core::ptr::addr_of!(one).cast::<libc::c_void>(), 8);
    }
}

/// Spawn the background theme watcher thread once per process.
///
/// Runs off the event-loop thread because D-Bus socket reads block. Subscribes to portal
/// `SettingChanged` signals (`org.freedesktop.portal.Settings`), with an initial and periodic
/// `Read` fallback for portals that do not emit signals.
fn ensure_theme_watcher(env: &PlatformEnv) {
    THEME_WATCHER.get_or_init(|| {
        // Created before spawning the thread so `theme_wake_fd()` never observes `-1` after return.
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        THEME_WAKE_FD.store(fd, core::sync::atomic::Ordering::Relaxed);

        // The bus the watcher connects to is the one the app read at its start.
        let bus_addr = env.dbus_session_bus_address.clone();
        let _ = std::thread::Builder::new()
            .name("azul-theme-watch".into())
            .spawn(move || {
                // Doubling backoff, so a session with no bus at all (a TTY
                // login, a container without DBUS_SESSION_BUS_ADDRESS) stops
                // retrying every two seconds forever.
                let mut backoff = core::time::Duration::from_secs(2);
                loop {
                    if watch_portal_color_scheme(bus_addr.as_deref()).is_some() {
                        // The connection lived and then ended: the bus went
                        // away or the portal restarted. Reconnect promptly.
                        backoff = core::time::Duration::from_secs(2);
                    } else {
                        backoff = (backoff * 2).min(core::time::Duration::from_secs(60));
                    }
                    std::thread::sleep(backoff);
                }
            });
    });
}

/// How long the watcher parks on the bus before re-`Read`ing as a backstop.
const PORTAL_BACKSTOP_INTERVAL: core::time::Duration = core::time::Duration::from_secs(30);

/// Subscribe to `org.freedesktop.portal.Settings.SettingChanged` and publish color-scheme
/// updates until disconnect. Returns `Some(())` if connected or `None` if connection failed.
fn watch_portal_color_scheme(bus_addr: Option<&str>) -> Option<()> {
    use std::{io::Read, os::unix::net::UnixStream};

    let path = bus_addr?.strip_prefix("unix:path=")?.split(',').next()?;
    let mut stream = UnixStream::connect(path).ok()?;
    stream
        .set_write_timeout(Some(core::time::Duration::from_secs(2)))
        .ok()?;
    // Read timeout also serves as the 30s backstop interval for polling `Read`.
    stream
        .set_read_timeout(Some(PORTAL_BACKSTOP_INTERVAL))
        .ok()?;

    let uid = unsafe { libc_getuid() };
    let auth_msg = alloc::format!("\0AUTH EXTERNAL {}\r\nBEGIN\r\n", hex_encode_uid(uid));
    send_all_nosignal(&stream, auth_msg.as_bytes()).ok()?;
    let mut auth_buf = [0u8; 256];
    let n = stream.read(&mut auth_buf).ok()?;
    if !core::str::from_utf8(&auth_buf[..n]).ok()?.contains("OK") {
        return None;
    }

    let mut serial: u32 = 1;
    let send_call = |stream: &UnixStream,
                     serial: &mut u32,
                     dest: &str,
                     path: &str,
                     iface: &str,
                     member: &str,
                     args: &[DValue<'_>]|
     -> Option<()> {
        let msg = build_dbus_method_call(dest, path, iface, member, args, *serial);
        *serial += 1;
        send_all_nosignal(stream, &msg).ok()
    };

    if send_call(
        &stream,
        &mut serial,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "Hello",
        &[],
    )
    .is_none()
    {
        return Some(());
    }

    // The match rule. Without it the bus delivers no broadcast signals at all —
    // signal subscription on D-Bus is opt-in per client, and this is the opt-in.
    if send_call(
        &stream,
        &mut serial,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "AddMatch",
        &[DValue::String(
            "type='signal',interface='org.freedesktop.portal.Settings',member='SettingChanged',\
             arg0='org.freedesktop.appearance'",
        )],
    )
    .is_none()
    {
        return Some(());
    }

    // Query the initial value since signals only report transitions, saving its serial
    // so replies are not confused with `Hello` or `AddMatch` responses.
    let read_color_scheme = |stream: &UnixStream, serial: &mut u32| -> Option<u32> {
        let sent = *serial;
        let msg = build_dbus_method_call(
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "Read",
            &[
                DValue::String("org.freedesktop.appearance"),
                DValue::String("color-scheme"),
            ],
            *serial,
        );
        *serial += 1;
        send_all_nosignal(stream, &msg).ok()?;
        Some(sent)
    };
    let mut outstanding_read = read_color_scheme(&stream, &mut serial);

    // Buffer unread bytes across socket reads so partial D-Bus messages stay intact.
    let mut pending: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            // The peer closed: the bus or the portal went away.
            Ok(0) => return Some(()),
            Ok(n) => pending.extend_from_slice(&chunk[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // Idle interval elapsed; poll `Read` for portals that do not emit `SettingChanged`.
                let Some(sent) = read_color_scheme(&stream, &mut serial) else {
                    return Some(());
                };
                outstanding_read = Some(sent);
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Some(()),
        }

        loop {
            let len = match dbus_message_len(&pending) {
                Some(len) => len,
                // Complete fixed header failed frame-length validation; drop and reconnect
                // rather than growing `pending`.
                None if pending.len() >= 16 => return Some(()),
                None => break,
            };
            if pending.len() < len {
                break;
            }
            let msg: alloc::vec::Vec<u8> = pending.drain(..len).collect();
            if let Some(scheme) = color_scheme_from_message(&msg, outstanding_read) {
                outstanding_read = None;
                publish_color_scheme(scheme);
            }
        }
    }
}

// Minimal D-Bus message reader (framing and supported message shapes)

/// Total wire length of the D-Bus message at `data[0]` from its 16-byte fixed header,
/// or `None` if more bytes are needed.
fn dbus_message_len(data: &[u8]) -> Option<usize> {
    if data.len() < 16 {
        return None;
    }
    let le = match data[0] {
        b'l' => true,
        b'B' => false,
        _ => return None,
    };
    let u32_at = |o: usize| -> u32 {
        let b: [u8; 4] = data[o..o + 4].try_into().unwrap_or([0; 4]);
        if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let body_len = u32_at(4) as usize;
    let fields_len = u32_at(12) as usize;
    // The spec's hard maximum message length. A length past it is a corrupt or
    // hostile header, not a big message, and refusing here is what keeps the
    // arithmetic below from overflowing.
    const MAX_MESSAGE_LEN: usize = 134_217_728;
    if body_len > MAX_MESSAGE_LEN || fields_len > MAX_MESSAGE_LEN {
        return None;
    }
    let body_start = (16 + fields_len).next_multiple_of(8);
    Some(body_start + body_len)
}

/// A cursor over one complete D-Bus message, aware of its byte order.
struct DbusMessage<'a> {
    data: &'a [u8],
    le: bool,
    pos: usize,
}

impl<'a> DbusMessage<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        let le = match *data.first()? {
            b'l' => true,
            b'B' => false,
            _ => return None,
        };
        Some(Self { data, le, pos: 0 })
    }

    fn align(&mut self, to: usize) {
        self.pos = self.pos.next_multiple_of(to);
    }

    fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    fn u32(&mut self) -> Option<u32> {
        self.align(4);
        let b: [u8; 4] = self.data.get(self.pos..self.pos + 4)?.try_into().ok()?;
        self.pos += 4;
        Some(if self.le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    /// A `s`/`o` value: 4-aligned u32 length, bytes, NUL.
    fn string(&mut self) -> Option<&'a str> {
        let len = self.u32()? as usize;
        let end = self.pos.checked_add(len)?;
        let s = core::str::from_utf8(self.data.get(self.pos..end)?).ok()?;
        self.pos = end.checked_add(1)?;
        Some(s)
    }

    /// A `g` value: single-byte length, bytes, NUL. Used for both the header
    /// fields' variant signatures and a variant's own.
    fn signature(&mut self) -> Option<&'a str> {
        let len = self.u8()? as usize;
        let end = self.pos.checked_add(len)?;
        let s = core::str::from_utf8(self.data.get(self.pos..end)?).ok()?;
        self.pos = end.checked_add(1)?;
        Some(s)
    }

    /// Advance past one header-field value of single-character type `ty` without
    /// desynchronizing the walk (returns `None` on unsupported types).
    fn skip_value(&mut self, sig: &str) -> Option<()> {
        match sig {
            "s" | "o" => {
                self.string()?;
            }
            "g" => {
                self.signature()?;
            }
            "u" => {
                self.u32()?;
            }
            _ => return None,
        }
        Some(())
    }
}

/// Extract a color-scheme value from a `SettingChanged` signal or a `Settings.Read` reply
/// matching `expect_reply_serial` (avoids misreading `Hello` or `AddMatch` replies).
fn color_scheme_from_message(msg: &[u8], expect_reply_serial: Option<u32>) -> Option<u32> {
    // Fixed header: [0] endianness, [1] type, [4..8] body length,
    // [12..16] header-field array length.
    let msg_type = *msg.get(1)?;
    const METHOD_RETURN: u8 = 2;
    const SIGNAL: u8 = 4;
    if msg_type != METHOD_RETURN && msg_type != SIGNAL {
        return None;
    }

    let mut cur = DbusMessage::new(msg)?;
    cur.pos = 12;
    let fields_len = cur.u32()? as usize;
    let fields_end = 16usize.checked_add(fields_len)?;
    let body_start = fields_end.checked_next_multiple_of(8)?;

    // Header fields are 8-byte-aligned `(BYTE code, VARIANT value)` structs; inspect codes 3
    // (`MEMBER`) and 5 (`REPLY_SERIAL`) and step over other fields by type.
    let mut member: Option<&str> = None;
    let mut reply_serial: Option<u32> = None;
    cur.pos = 16;
    while cur.pos < fields_end {
        cur.align(8);
        if cur.pos >= fields_end {
            break;
        }
        let code = cur.u8()?;
        let sig = cur.signature()?;
        match (code, sig) {
            (3, "s") => member = Some(cur.string()?),
            (5, "u") => reply_serial = Some(cur.u32()?),
            _ => cur.skip_value(sig)?,
        }
    }

    if msg_type == METHOD_RETURN {
        if expect_reply_serial.is_none() || reply_serial != expect_reply_serial {
            return None;
        }
        // `parse_uint32_from_variant_response` assumes little-endian framing; ignore big-endian replies.
        if !cur.le {
            return None;
        }
        return parse_uint32_from_variant_response(msg);
    }

    if member != Some("SettingChanged") {
        return None;
    }

    // Body: (s namespace, s key, v value).
    cur.pos = body_start;
    if cur.string()? != "org.freedesktop.appearance" {
        return None;
    }
    if cur.string()? != "color-scheme" {
        return None;
    }
    if cur.signature()? != "u" {
        return None;
    }
    cur.u32()
}

/// Adopt the watcher's theme into `common`, returning the re-discovered style on change
/// or `None` when unchanged.
///
/// Split from backend event pumping so X11/Wayland can handle redraws independently; returns the
/// style so `PlatformWindow::adopt_system_style` can choose restyle vs full rebuild.
pub(crate) fn adopt_observed_theme(
    common: &mut crate::desktop::shell2::common::event::CommonWindowState,
) -> Option<alloc::sync::Arc<SystemStyle>> {
    use azul_core::window::DarkLightMode;

    let theme = effective_system_theme(
        observed_system_theme(&common.app.settings().platform),
        discovered_startup_theme(),
    )?;
    let theme = match theme {
        DarkLightMode::Dark => DarkLightMode::Dark,
        DarkLightMode::Light => DarkLightMode::Light,
    };
    // Record the desktop's light/dark mode even when the app pins its mode, so switching back
    // to "follow system" immediately gets the current desktop mode.
    if common.desktop_theme() == theme {
        return None;
    }
    let window_theme = common.adopt_desktop_theme(theme);

    // The diff pipeline compares against previous_window_state to decide that a
    // ThemeChanged event fired; without this snapshot the event is never
    // determined and no callback runs.
    common.snapshot_window_state_baseline("linux.adopt_observed_theme");

    if let Some(window_theme) = window_theme {
        common.update_unsynced_state(|ws| ws.mode = window_theme);
    }

    // Re-discover the full style (colors, fonts, metrics) on theme switch, matching Windows
    // `WM_THEMECHANGED`, so `@theme` conditions and the system palette stay in sync.
    //
    Some(rediscovered_style_for(theme, &common.system_style, &common.app.settings().platform))
}

/// `style` as the watcher discovered it, in the language of the window: the watcher does not know the app's languages.
pub(crate) fn in_the_language_of(
    common: &crate::desktop::shell2::common::event::CommonWindowState,
    mut style: SystemStyle,
) -> alloc::sync::Arc<SystemStyle> {
    style.language = common.system_style.language.clone();
    alloc::sync::Arc::new(style)
}

/// Re-discovered style cached by theme so multi-window theme switches run discovery once
/// per transition rather than once per window.
///
/// `held` is the style of the window. Its language stays: it is the one that the app's known languages resolved at the start.
fn rediscovered_style_for(
    theme: azul_core::window::DarkLightMode,
    held: &SystemStyle,
    env: &PlatformEnv,
) -> alloc::sync::Arc<SystemStyle> {
    use std::sync::Mutex;

    static CACHE: Mutex<
        Option<(
            azul_core::window::DarkLightMode,
            alloc::sync::Arc<SystemStyle>,
        )>,
    > = Mutex::new(None);

    let mut guard = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((cached_theme, style)) = guard.as_ref() {
        if *cached_theme == theme {
            return alloc::sync::Arc::clone(style);
        }
    }
    match discover(core::slice::from_ref(&held.language), env) {
        (style, DesktopAnswer::Whole) => {
            let style = alloc::sync::Arc::new(style);
            *guard = Some((theme, alloc::sync::Arc::clone(&style)));
            style
        }
        // The desktop is slow: the colours of the mode, in the window's own fonts and sizes.
        (_, DesktopAnswer::Late) => alloc::sync::Arc::new(in_mode(held, theme)),
    }
}

/// `held` with the built-in colours of `mode`.
fn in_mode(held: &SystemStyle, mode: DarkLightMode) -> SystemStyle {
    let mut style = held.clone();
    style.colors = match mode {
        DarkLightMode::Dark => defaults::gnome_adwaita_dark().colors,
        DarkLightMode::Light => defaults::gnome_adwaita_light().colors,
    };
    style.mode = mode;
    style
}

/// Dump the discovered `SystemStyle` as text for verification against desktop settings
/// (`AZ_DUMP_SYSTEM_STYLE=1`).
#[must_use]
pub fn dump_discovered_style(env: &PlatformEnv) -> String {
    use core::fmt::Write;

    let patience = Patience::in_background();
    let s = discover_with(&[], env, &patience);
    let mut o = String::new();
    let c = |v: &OptionColorU| -> String {
        v.as_option().map_or_else(
            || "-".to_string(),
            |x| alloc::format!("#{:02x}{:02x}{:02x}", x.r, x.g, x.b),
        )
    };
    let f = |v: &OptionString| -> String {
        v.as_option()
            .map_or_else(|| "-".to_string(), |x| x.as_str().to_string())
    };
    let n = |v: OptionF32| -> String {
        v.into_option()
            .map_or_else(|| "-".to_string(), |x| alloc::format!("{x}"))
    };
    let px = |v: OptionPixelValue| -> String {
        v.into_option()
            .map_or_else(|| "-".to_string(), |x| alloc::format!("{x:?}"))
    };

    // Report which GSettings schema family actually responded rather than fell back.
    let resolved = linux_settings_source(&azul_css::system::detect_linux_desktop_env(env));
    let settings_source = match resolved {
        LinuxSettingsSource::KdeConfig => "kdeglobals".to_string(),
        LinuxSettingsSource::Xfconf => {
            if xfconf_get("xsettings", "/Net/ThemeName", &patience).is_some() {
                "xfconf".to_string()
            } else {
                "xfconf (no answer -> fallback)".to_string()
            }
        }
        LinuxSettingsSource::LxqtConfig => "lxqt".to_string(),
        LinuxSettingsSource::Riced => "riced/gtk-ini".to_string(),
        LinuxSettingsSource::Gsettings => {
            if gsettings_get_raw("org.gnome.desktop.interface", "font-name", &patience).is_some() {
                "gsettings:gnome".to_string()
            } else if gsettings_get_raw("org.cinnamon.desktop.interface", "font-name", &patience).is_some() {
                "gsettings:cinnamon".to_string()
            } else if gsettings_get_raw("org.mate.interface", "font-name", &patience).is_some() {
                "gsettings:mate".to_string()
            } else {
                "none".to_string()
            }
        }
    };
    let _ = writeln!(o, "platform            {:?}", s.platform);
    let _ = writeln!(o, "settings_source     {settings_source}");
    let _ = writeln!(
        o,
        "kde_config_files    {} source(s)",
        kde_color_sources(env).len()
    );
    let _ = writeln!(o, "mode                {:?}", s.mode);
    let _ = writeln!(o, "language            {}", s.language.id.as_str());
    let _ = writeln!(o, "-- fonts --");
    let _ = writeln!(
        o,
        "ui                  {} {}",
        f(&s.fonts.ui_font),
        n(s.fonts.ui_font_size)
    );
    let _ = writeln!(
        o,
        "menu                {} {}",
        f(&s.fonts.menu_font),
        n(s.fonts.menu_font_size)
    );
    let _ = writeln!(
        o,
        "title               {} {}",
        f(&s.fonts.title_font),
        n(s.fonts.title_font_size)
    );
    let _ = writeln!(
        o,
        "monospace           {} {}",
        f(&s.fonts.monospace_font),
        n(s.fonts.monospace_font_size)
    );
    let _ = writeln!(
        o,
        "small               {} {}",
        f(&s.fonts.small_font),
        n(s.fonts.small_font_size)
    );
    let _ = writeln!(o, "-- colors --");
    for (name, v) in [
        ("text", &s.colors.text),
        ("secondary_text", &s.colors.secondary_text),
        ("disabled_text", &s.colors.disabled_text),
        ("background", &s.colors.background),
        ("window_background", &s.colors.window_background),
        ("accent", &s.colors.accent),
        ("accent_text", &s.colors.accent_text),
        ("selection_background", &s.colors.selection_background),
        ("selection_text", &s.colors.selection_text),
        ("button_face", &s.colors.button_face),
        ("button_text", &s.colors.button_text),
        ("link", &s.colors.link),
        ("separator", &s.colors.separator),
    ] {
        let _ = writeln!(o, "{name:<20}{}", c(v));
    }
    let _ = writeln!(o, "-- metrics --");
    let _ = writeln!(o, "corner_radius       {}", px(s.metrics.corner_radius));
    let _ = writeln!(o, "border_width        {}", px(s.metrics.border_width));
    let _ = writeln!(
        o,
        "button_padding      {} / {}",
        px(s.metrics.button_padding_horizontal),
        px(s.metrics.button_padding_vertical)
    );
    let _ = writeln!(
        o,
        "titlebar_side       {:?}",
        s.metrics.titlebar.button_side
    );
    let _ = writeln!(
        o,
        "titlebar_colors     bg {} / {}   text {} / {}   hover {}   close-hover {}",
        c(&s.metrics.titlebar.background_active),
        c(&s.metrics.titlebar.background_inactive),
        c(&s.metrics.titlebar.text_active),
        c(&s.metrics.titlebar.text_inactive),
        c(&s.metrics.titlebar.button_hover_background),
        c(&s.metrics.titlebar.close_button_hover_background)
    );
    let _ = writeln!(
        o,
        "titlebar_buttons    close={} min={} max={}",
        s.metrics.titlebar.buttons.has_close,
        s.metrics.titlebar.buttons.has_minimize,
        s.metrics.titlebar.buttons.has_maximize
    );
    let _ = writeln!(o, "-- linux --");
    let _ = writeln!(o, "gtk/widget theme    {}", f(&s.linux.gtk_theme));
    let _ = writeln!(o, "icon_theme          {}", f(&s.linux.icon_theme));
    let _ = writeln!(
        o,
        "cursor              {} @{}",
        f(&s.linux.cursor_theme),
        s.linux.cursor_size
    );
    let _ = writeln!(
        o,
        "titlebar_layout     {}",
        f(&s.linux.titlebar_button_layout)
    );
    let _ = writeln!(o, "-- behaviour --");
    let _ = writeln!(
        o,
        "animations          enabled={} factor={}",
        s.animation.animations_enabled, s.animation.animation_duration_factor
    );
    let _ = writeln!(
        o,
        "reduced_motion      {:?}   high_contrast {:?}",
        s.prefers_reduced_motion, s.prefers_high_contrast
    );
    let _ = writeln!(
        o,
        "text_rendering      smoothing={} subpixel={:?}",
        s.text_rendering.font_smoothing_enabled, s.text_rendering.subpixel_type
    );
    let _ = writeln!(
        o,
        "scrollbars          {:?}, track_click {:?}",
        s.scrollbar_preferences.visibility, s.scrollbar_preferences.track_click
    );
    let _ = writeln!(
        o,
        "scrollbar_colors    thumb {} track {}",
        s.scrollbar
            .as_deref()
            .and_then(|sb| sb.thumb_color)
            .map_or_else(
                || "-".to_string(),
                |c| alloc::format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
            ),
        s.scrollbar
            .as_deref()
            .and_then(|sb| sb.track_color)
            .map_or_else(
                || "-".to_string(),
                |c| alloc::format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
            )
    );
    let _ = writeln!(o, "caret_blink_ms      {}", s.input.caret_blink_rate_ms);
    o
}

// ── The accessibility settings, read again and watched ───────────────────

/// The desktop's own answer to the accessibility questions, read now: GNOME's settings (and the settings portal's
/// `contrast` and `reduced-motion`) and, in a KDE session, the Plasma animation speed. Every option a desktop does not
/// have stays unknown. This is the read the discovery makes at the start ([`discover`]) without the rest of the style.
fn read_preferences(env: &PlatformEnv, patience: &Patience) -> azul_css::accessibility::AccessibilityPreferences {
    let desktop_env = azul_css::system::detect_linux_desktop_env(env);
    let mut preferences = if matches!(linux_settings_source(&desktop_env), LinuxSettingsSource::KdeConfig) {
        read_kde_preferences(env)
    } else {
        azul_css::accessibility::AccessibilityPreferences::default()
    };
    let gs = Gsettings::new(patience);
    preferences = preferences.overlaid(&read_gnome_raw(&gs, query_portal_preferences(env, patience)).into_preferences());
    preferences
}

/// Plasma's share of [`read_preferences`]: the animation speed (0 is instant: reduced motion) and the font DPI, from
/// the config files themselves (nothing is spawned).
fn read_kde_preferences(env: &PlatformEnv) -> azul_css::accessibility::AccessibilityPreferences {
    let sources = kde_color_sources(env);
    let read = |group: &str, key: &str| sources.iter().find_map(|source| source.get(group, key)).map(String::from);
    let Some(factor) = read("KDE", "AnimationDurationFactor").and_then(|value| value.trim().parse::<f32>().ok()) else {
        return azul_css::accessibility::AccessibilityPreferences::default();
    };
    azul_css::accessibility_raw::RawKde {
        animation_duration_factor: Some(factor),
        force_font_dpi: read("General", "forceFontDPI").and_then(|dpi| dpi.trim().parse::<f32>().ok()),
    }
    .into_preferences()
}

/// What announces a change of the settings, as D-Bus match rules of the session bus: the settings portal's
/// `SettingChanged` (every namespace: GNOME's schemas, the appearance keys, Plasma's `kdeglobals` groups), dconf's
/// `Notify` under the GNOME desktop schemas (the keys the portal does not export), KConfig's `ConfigChanged` and the
/// older `KGlobalSettings` signal of KDE.
const PREFERENCE_MATCH_RULES: [&str; 4] = [
    "type='signal',interface='org.freedesktop.portal.Settings',member='SettingChanged'",
    "type='signal',interface='ca.desrt.dconf.Writer',arg0path='/org/gnome/desktop/'",
    "type='signal',interface='org.kde.kconfig.notify',member='ConfigChanged'",
    "type='signal',interface='org.kde.KGlobalSettings',member='notifyChange'",
];

/// How long the bus stays quiet before an announcement is read: a Settings window writes several keys at once.
const PREFERENCE_SETTLE: core::time::Duration = core::time::Duration::from_millis(250);
/// The read nobody announced: a key no signal covers (a Plasma setting written without `--notify`).
const PREFERENCE_BACKSTOP: core::time::Duration = core::time::Duration::from_secs(120);

/// What a read of the settings found that the one before had not.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SettingsReport {
    /// The accessibility settings as they are now.
    pub(crate) preferences: azul_css::accessibility::AccessibilityPreferences,
    /// Whether the colours a person chooses moved.
    pub(crate) palette: PaletteNews,
}

/// Whether the accent or the selection colour of the desktop moved between two reads.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PaletteNews {
    /// They are what they were.
    Same,
    /// They moved, or the desktop had not answered when the app started: this is the whole style now.
    Moved(Box<SystemStyle>),
}

/// The colours a person chooses in the desktop's settings, as the desktop writes them: Plasma's selection pair and
/// accent, GNOME's accent. Two reads are compared, nobody reads the text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChosenColors(Vec<Option<String>>);

impl ChosenColors {
    fn read(env: &PlatformEnv, patience: &Patience) -> Self {
        let desktop_env = azul_css::system::detect_linux_desktop_env(env);
        if matches!(linux_settings_source(&desktop_env), LinuxSettingsSource::KdeConfig) {
            let sources = kde_color_sources(env);
            let read = |group: &str, key: &str| {
                sources.iter().find_map(|source| source.get(group, key)).map(String::from)
            };
            return Self(vec![
                read("Colors:Selection", "BackgroundNormal"),
                read("Colors:Selection", "ForegroundNormal"),
                read("General", "AccentColor"),
            ]);
        }
        Self(vec![Gsettings::new(patience).get("org.gnome.desktop.interface", "accent-color")])
    }
}

/// The desktop's accessibility settings and its accent, watched from a thread of the window's own and handed over through a channel.
/// No global state: the watcher belongs to the window that made it, and its thread ends with the window (a send to a
/// receiver that is gone fails, and the thread returns).
///
/// The window takes what changed in its next loop turn ([`Self::newest`]); a report wakes an idle window.
pub(crate) struct PreferenceWatcher {
    receiver: std::sync::mpsc::Receiver<SettingsReport>,
    /// The thread holds a `Weak` of this: when the window (and with it the watcher) is gone, the
    /// thread finds nobody at its next wake and ends, without waiting for a change to fail a send.
    _alive: std::sync::Arc<()>,
}

impl PreferenceWatcher {
    /// Starts watching. A thread that cannot be made leaves a watcher that never says anything (the settings are then
    /// read at the start only).
    #[must_use]
    pub(crate) fn start(env: &PlatformEnv, at_the_start: DesktopAnswer) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        let env = env.clone();
        let alive = std::sync::Arc::new(());
        let watching = std::sync::Arc::downgrade(&alive);
        if let Err(error) = std::thread::Builder::new()
            .name("azul-preferences".into())
            .spawn(move || watch_preferences(&env, at_the_start, &sender, &watching))
        {
            crate::plog_debug!("accessibility settings: no watcher thread: {}", error);
        }
        Self { receiver, _alive: alive }
    }

    /// The newest settings the watcher found that were not the ones before, if any arrived. Colours that moved in any
    /// of several reports moved.
    #[must_use]
    pub(crate) fn newest(&self) -> Option<SettingsReport> {
        self.receiver.try_iter().reduce(|before, now| SettingsReport {
            preferences: now.preferences,
            palette: match now.palette {
                PaletteNews::Same => before.palette,
                PaletteNews::Moved(style) => PaletteNews::Moved(style),
            },
        })
    }
}

/// How [`wait_for_announcements`] ended.
enum Wait {
    /// There is no session bus to connect to.
    NoBus,
    /// The bus closed the connection (it is restarting, or the session ends).
    Closed,
    /// The window is gone: nobody wants the settings any more.
    Stopped,
}

/// The thread: read, wait for an announcement or the backstop, read again, send what differs.
fn watch_preferences(
    env: &PlatformEnv,
    at_the_start: DesktopAnswer,
    sender: &std::sync::mpsc::Sender<SettingsReport>,
    window: &std::sync::Weak<()>,
) {
    let read = || {
        let patience = Patience::in_background();
        (read_preferences(env, &patience), ChosenColors::read(env, &patience))
    };
    let whole_style = || PaletteNews::Moved(Box::new(discover_with(&[], env, &Patience::in_background())));
    let mut sent = read();
    // `false`: the window is gone, nobody wants the report
    let tell = |report: SettingsReport| {
        let is_wanted = sender.send(report).is_ok();
        wake_windows();
        is_wanted
    };
    if at_the_start == DesktopAnswer::Late && !tell(SettingsReport { preferences: sent.0, palette: whole_style() }) {
        return;
    }
    let mut on_change = || {
        // the window is gone: nobody wants the settings, and the read is not made
        if window.strong_count() == 0 {
            return false;
        }
        let now = read();
        if now == sent {
            return true;
        }
        let palette = if now.1 == sent.1 { PaletteNews::Same } else { whole_style() };
        sent = now;
        tell(SettingsReport { preferences: sent.0, palette })
    };
    loop {
        match wait_for_announcements(env, &mut on_change) {
            Wait::Stopped => return,
            Wait::NoBus => {
                // no session bus (or it went away): the backstop alone, until it is back
                std::thread::sleep(PREFERENCE_BACKSTOP);
                if !on_change() {
                    return;
                }
            }
            Wait::Closed => std::thread::sleep(core::time::Duration::from_secs(5)),
        }
    }
}

/// Subscribes to [`PREFERENCE_MATCH_RULES`] and calls `on_change` once per burst of announcements (after
/// [`PREFERENCE_SETTLE`] of quiet) and once per [`PREFERENCE_BACKSTOP`] of silence; `on_change` answers whether to go on.
fn wait_for_announcements(env: &PlatformEnv, on_change: &mut dyn FnMut() -> bool) -> Wait {
    use std::io::Read;

    let patience = Patience::in_background();
    let Ok((mut stream, reader)) = portal_connect(env, &patience) else {
        return Wait::NoBus;
    };
    for (index, rule) in PREFERENCE_MATCH_RULES.iter().enumerate() {
        let serial = u32::try_from(index).unwrap_or(0) + 2;
        let call = build_dbus_method_call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "AddMatch",
            &[DValue::String(rule)],
            serial,
        );
        if send_all_nosignal(&stream, &call).is_err() {
            return Wait::Closed;
        }
    }
    // Every byte the bus has sent that has not yet been split into a message: a read can stop in the middle of one, and
    // what followed the reply of `Hello` is already in the reader.
    let mut pending: alloc::vec::Vec<u8> = reader.buf;
    let mut chunk = [0_u8; 4096];
    let mut announced = false;
    loop {
        let timeout = if announced { PREFERENCE_SETTLE } else { PREFERENCE_BACKSTOP };
        if stream.set_read_timeout(Some(timeout)).is_err() {
            return Wait::Closed;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Wait::Closed,
            Ok(count) => {
                pending.extend_from_slice(&chunk[..count]);
                match take_signals(&mut pending) {
                    Some(saw_signal) => announced |= saw_signal,
                    None => return Wait::Closed,
                }
            }
            Err(error)
                if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                // quiet after an announcement, or a whole backstop interval of silence: read the settings
                announced = false;
                if !on_change() {
                    return Wait::Stopped;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Wait::Closed,
        }
    }
}

/// Splits the whole messages off `pending` and says whether one was a SIGNAL (message type 4): the only messages the
/// match rules bring (the replies of `AddMatch` are method returns). `None` when the stream is not D-Bus any more.
fn take_signals(pending: &mut alloc::vec::Vec<u8>) -> Option<bool> {
    let mut saw_signal = false;
    loop {
        let length = match dbus_message_len(pending) {
            Some(length) => length,
            // a fixed header that is all here and does not describe a message: nothing resynchronises a byte stream
            None if pending.len() >= 16 => return None,
            None => return Some(saw_signal),
        };
        if pending.len() < length {
            return Some(saw_signal);
        }
        // byte 1 of the fixed header is the message type
        saw_signal |= pending.get(1) == Some(&4);
        pending.drain(..length);
    }
}

#[cfg(test)]
#[path = "system_style_test.rs"]
mod env_tests;

#[cfg(test)]
mod kde_ini_tests {
    use super::*;

    /// `kdeglobals` and `.colors` scheme files share this INI format, read without `kreadconfig`.
    #[test]
    fn it_parses_groups_keys_and_colors() {
        let ini = KdeIni::parse(
            "[General]\nColorScheme=BreezeDark\n\n[Colors:Window]\nBackgroundNormal=42,46,50\n",
        );
        assert_eq!(ini.get("General", "ColorScheme"), Some("BreezeDark"));
        assert_eq!(
            ini.color("Colors:Window", "BackgroundNormal"),
            Some(ColorU::new_rgb(42, 46, 50))
        );
        assert_eq!(ini.color("Colors:Window", "Missing"), None);
    }

    /// State-qualified groups (`[Colors:Window][Inactive]`) are stored under `base|qualifier`
    /// so unfocused CSD titlebar colors remain accessible without overwriting active colors.
    #[test]
    fn a_state_qualified_group_is_separate_but_reachable() {
        // `concat!` prevents rustfmt from line-wrapping inside `\n` escapes.
        let ini = KdeIni::parse(concat!(
            "[Colors:Window]\n",
            "BackgroundNormal=42,46,50\n",
            "\n",
            "[Colors:Window][Inactive]\n",
            "BackgroundNormal=1,2,3\n",
        ));
        assert_eq!(
            ini.color("Colors:Window", "BackgroundNormal"),
            Some(ColorU::new_rgb(42, 46, 50)),
            "the [Inactive] variant must not become the window's normal colour"
        );
        assert_eq!(
            ini.color("Colors:Window|Inactive", "BackgroundNormal"),
            Some(ColorU::new_rgb(1, 2, 3)),
            "the inactive palette must still be addressable"
        );
    }

    /// KDE font specs are `family,pointsize,...`; an empty family means unset.
    #[test]
    fn it_parses_kde_font_specs() {
        let ini = KdeIni::parse("[General]\nfont=Noto Sans,10,-1,5,50,0,0,0,0,0\nmenuFont=\n");
        assert_eq!(
            ini.font("General", "font"),
            Some(("Noto Sans".to_string(), Some(10.0)))
        );
        assert_eq!(ini.font("General", "menuFont"), None);
    }

    /// Titlebar side depends on which half holds `close` (`icon:minimize,maximize,close`
    /// places controls on the right even with a non-empty left half).
    #[test]
    fn the_titlebar_side_follows_the_close_button() {
        // The stock layout: menu icon left, controls right.
        assert_eq!(
            titlebar_side_from_layout("icon:minimize,maximize,close"),
            TitlebarButtonSide::Right
        );
        // GNOME's own default, left half empty.
        assert_eq!(
            titlebar_side_from_layout(":minimize,maximize,close"),
            TitlebarButtonSide::Right
        );
        // macOS-style: controls on the left.
        assert_eq!(
            titlebar_side_from_layout("close,minimize,maximize:"),
            TitlebarButtonSide::Left
        );
        assert_eq!(
            titlebar_side_from_layout("close:appmenu"),
            TitlebarButtonSide::Left
        );
    }

    /// Active and inactive titlebar palettes in `Colors:Header` stay distinct for CSD matching.
    #[test]
    fn a_titlebar_carries_its_own_active_and_inactive_palette() {
        let ini = KdeIni::parse(
            "[Colors:Header]\nBackgroundNormal=49,54,59\nForegroundNormal=252,252,252\n\n[Colors:\
             Header][Inactive]\nBackgroundNormal=42,46,50\n",
        );
        assert_eq!(
            ini.color("Colors:Header", "BackgroundNormal"),
            Some(ColorU::new_rgb(49, 54, 59)),
            "the focused titlebar background"
        );
        assert_eq!(
            ini.color("Colors:Header|Inactive", "BackgroundNormal"),
            Some(ColorU::new_rgb(42, 46, 50)),
            "the UNfocused titlebar background must be reachable and different"
        );
        assert_eq!(
            ini.color("Colors:Header", "ForegroundNormal"),
            Some(ColorU::new_rgb(252, 252, 252))
        );
    }

    /// Cinnamon and MATE reuse GNOME key names under renamed schema prefixes.
    #[test]
    fn the_schema_family_covers_the_gnome_forks() {
        let fam = schema_family("org.gnome.desktop.interface");
        assert!(fam.contains(&"org.gnome.desktop.interface".to_string()));
        assert!(fam.contains(&"org.cinnamon.desktop.interface".to_string()));
        assert!(fam.contains(&"org.mate.interface".to_string()));

        // MATE's window manager is Marco, under its own schema name.
        let wm = schema_family("org.gnome.desktop.wm.preferences");
        assert!(wm.contains(&"org.cinnamon.desktop.wm.preferences".to_string()));
        assert!(wm.contains(&"org.mate.Marco.general".to_string()));
    }

    // XFCE / xfconf: XFCE stores its settings in xfconf rather than gsettings,
    // so stale GNOME schemas must not override an XFCE session.

    #[test]
    fn a_theme_name_says_whether_it_is_dark() {
        // The real theme on the test machine - light, and NOT dark just
        // because a fuzzy match found some substring.
        assert!(!theme_name_is_dark("Mint-Y-Aqua"));
        assert!(!theme_name_is_dark("Breeze"));
        assert!(!theme_name_is_dark("Adwaita"));
        // The dark spellings XFCE themes actually ship.
        assert!(theme_name_is_dark("Mint-Y-Dark-Aqua"));
        assert!(theme_name_is_dark("Adwaita-dark"));
        assert!(theme_name_is_dark("Breeze-Dark"));
    }

    #[test]
    fn the_xfwm4_button_layout_is_not_the_gnome_one() {
        // xfwm4 uses single-letter tokens split by `|` (`O`=menu, `H`=hide, `M`=maximize,
        // `C`=close, `S`=shade, `T`=stick).
        let (side, buttons) = titlebar_from_xfwm_layout("O|HMC");
        assert_eq!(side, TitlebarButtonSide::Right);
        assert!(buttons.has_close && buttons.has_minimize && buttons.has_maximize);

        // Buttons moved to the left: close is left of the filler.
        let (side, _) = titlebar_from_xfwm_layout("CMH|O");
        assert_eq!(side, TitlebarButtonSide::Left);

        // A layout that drops maximize must not draw one.
        let (_, buttons) = titlebar_from_xfwm_layout("O|HC");
        assert!(buttons.has_close && buttons.has_minimize && !buttons.has_maximize);
    }

    /// KDE icon theme, cursor, widget style, and titlebar buttons come from KDE config rather
    /// than GSettings (which may contain stale Cinnamon/GTK entries).
    #[test]
    fn the_kde_button_layout_is_letters_not_words() {
        // `kdecoration2` encodes buttons as single letters across `ButtonsOnLeft` and
        // `ButtonsOnRight` (`M`=menu, `I`=minimize, `A`=maximize, `X`=close; default `MS` / `HIAX`).
        let (side, buttons) = titlebar_from_kde_layout("MS", "HIAX");
        assert_eq!(side, TitlebarButtonSide::Right);
        assert!(buttons.has_close && buttons.has_minimize && buttons.has_maximize);

        // Buttons moved to the left: close is in the left key.
        let (side, _) = titlebar_from_kde_layout("XIA", "M");
        assert_eq!(side, TitlebarButtonSide::Left);

        // A layout without maximize must not draw one.
        let (_, buttons) = titlebar_from_kde_layout("M", "IX");
        assert!(buttons.has_close && buttons.has_minimize && !buttons.has_maximize);
    }

    /// Window theme falls back to startup detection when xdg-desktop-portal is unavailable or
    /// expresses no preference, avoiding stuck `LightMode` on dark portal-less desktops.
    #[test]
    fn a_silent_portal_falls_back_to_what_detection_read_at_startup() {
        // The portal answers: it wins, even against a different startup read.
        assert_eq!(
            effective_system_theme(Some(DarkLightMode::Dark), Some(DarkLightMode::Light)),
            Some(DarkLightMode::Dark)
        );
        assert_eq!(
            effective_system_theme(Some(DarkLightMode::Light), Some(DarkLightMode::Dark)),
            Some(DarkLightMode::Light)
        );

        // No portal answer, while startup detection resolved dark from `kdeglobals`.
        assert_eq!(
            effective_system_theme(None, Some(DarkLightMode::Dark)),
            Some(DarkLightMode::Dark),
            "a dark desktop with no portal must still produce a dark window"
        );
        assert_eq!(
            effective_system_theme(None, Some(DarkLightMode::Light)),
            Some(DarkLightMode::Light)
        );

        // Neither portal nor startup detection reported a theme preference.
        assert_eq!(effective_system_theme(None, None), None);
    }

    #[test]
    fn xfce_reads_xfconf_and_not_the_gnome_schemas() {
        // XFCE must resolve to xfconf rather than stale GNOME schemas from another desktop.
        assert_eq!(
            linux_settings_source(&DesktopEnvironment::Other("XFCE".into())),
            LinuxSettingsSource::Xfconf
        );
        assert_eq!(
            linux_settings_source(&DesktopEnvironment::Other("xfce".into())),
            LinuxSettingsSource::Xfconf,
            "the desktop name is not case-normalised anywhere upstream"
        );
        // The desktops that DO answer on gsettings keep answering there.
        assert_eq!(
            linux_settings_source(&DesktopEnvironment::Gnome),
            LinuxSettingsSource::Gsettings
        );
        assert_eq!(
            linux_settings_source(&DesktopEnvironment::Other("Cinnamon".into())),
            LinuxSettingsSource::Gsettings,
            "Cinnamon is a GNOME fork - schema_family already maps its names"
        );
        assert_eq!(
            linux_settings_source(&DesktopEnvironment::Kde),
            LinuxSettingsSource::KdeConfig
        );
    }
}

#[cfg(test)]
mod titlebar_font_tests {
    //! Syncs detected titlebar font, 96 dpi CSS pixel size, and weight into `SystemMetrics::titlebar`.

    use azul_css::{
        corety::{OptionF32, OptionString},
        system::defaults,
    };

    use super::adopt_desktop_titlebar_font;

    /// The size, in the unit the titlebar is drawn in.
    #[test]
    fn the_titlebar_is_set_at_the_size_the_desktop_reported() {
        let mut style = defaults::gnome_adwaita_light();
        // What xfwm4 reports on this desktop, as the discovery parses it.
        style.fonts.title_font = OptionString::Some("Ubuntu Medium".into());
        style.fonts.title_font_size = OptionF32::Some(10.0);

        adopt_desktop_titlebar_font(&mut style);

        let px = style
            .metrics
            .titlebar
            .title_font_size
            .into_option()
            .expect("the titlebar must state a size");
        assert!(
            (px - 13.333_333).abs() < 0.01,
            "10 pt is 13.33 px at 96 dpi; the titlebar says {px} px"
        );
    }

    /// Match detected font family and inferred Pango weight (e.g. `Medium` -> 500) rather than GNOME bold default (700).
    #[test]
    fn the_titlebar_is_set_in_the_face_the_desktop_reported() {
        let mut style = defaults::gnome_adwaita_light();
        style.fonts.title_font = OptionString::Some("Ubuntu Medium".into());
        style.fonts.title_font_size = OptionF32::Some(10.0);

        adopt_desktop_titlebar_font(&mut style);

        assert_eq!(
            style.metrics.titlebar.title_font.as_option().map(|s| s.as_str()),
            Some("Ubuntu Medium"),
        );
        assert_eq!(
            style.metrics.titlebar.title_font_weight.into_option(),
            Some(500),
            "`Medium` is weight 500"
        );
    }

    /// Unset desktop title fonts keep platform defaults rather than blanking the titlebar font.
    #[test]
    fn a_desktop_that_reported_nothing_changes_nothing() {
        let mut style = defaults::gnome_adwaita_light();
        style.fonts.title_font = OptionString::None;
        style.fonts.title_font_size = OptionF32::None;
        let before = style.metrics.titlebar.clone();

        adopt_desktop_titlebar_font(&mut style);

        assert_eq!(style.metrics.titlebar, before);
    }
}
