//! Domain Connect v2 discovery, synchronous template application, and pure-Rust RFC 1035 DNS
//! verification for AzWorkspace (`briefs/azworkspace_app_2026-12-08.md` §§1.3, 2.3, 7.3).
//!
//! No Cloudflare hard-coding and no fake state flips:
//! 1. Queries `_domainconnect.<domain>` TXT over real DNS wire packets (`UdpDnsResolver`),
//! 2. Fetches `GET https://<host>/v2/<domain>/settings` via `azul_storage::transport::Transport`,
//! 3. Probes `GET <urlAPI>/v2/domainTemplates/providers/azlin.io/services/<serviceId>`,
//! 4. Opens the synchronous apply URL in the user's browser with a local `127.0.0.1:0` redirect
//!    listener (or shows the Copy-records fallback table when unsupported), and
//! 5. Re-queries live DNS for every expected record (`A`, `AAAA`, `MX`, `TXT` SPF/DKIM/DMARC/
//!    TLS-RPT/`_azlin`, `CNAME`) because a redirect back never proves the zone changed.

use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    time::Duration,
};

use azul_storage::transport::{CallLimits, HttpCall, Method, Transport};
use serde::{Deserialize, Serialize};

/// Our Domain Connect provider identifier (`azlin.io.mail-stalwart.json`, `azlin.io.pages-proxy.json`).
pub const PROVIDER_ID: &str = "azlin.io";
pub const SERVICE_MAIL_STALWART: &str = "mail-stalwart";
pub const SERVICE_PAGES_PROXY: &str = "pages-proxy";

/// DNS record types needed by mail, Domain Connect discovery, reverse DNS and ShareDot Pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordType {
    A,
    Ns,
    Cname,
    Ptr,
    Mx,
    Txt,
    Aaaa,
}

impl RecordType {
    #[must_use]
    pub const fn qtype(self) -> u16 {
        match self {
            RecordType::A => 1,
            RecordType::Ns => 2,
            RecordType::Cname => 5,
            RecordType::Ptr => 12,
            RecordType::Mx => 15,
            RecordType::Txt => 16,
            RecordType::Aaaa => 28,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            RecordType::A => "A",
            RecordType::Ns => "NS",
            RecordType::Cname => "CNAME",
            RecordType::Ptr => "PTR",
            RecordType::Mx => "MX",
            RecordType::Txt => "TXT",
            RecordType::Aaaa => "AAAA",
        }
    }
}

/// Pluggable DNS lookup seam: `UdpDnsResolver` in production, a local UDP server or map in tests.
pub trait DnsResolver: Send + Sync {
    fn lookup(&self, name: &str, rtype: RecordType) -> Result<Vec<String>, String>;
}

/// Pure-Rust RFC 1035 DNS resolver over UDP (with TCP fallback when `TC` is set).
#[derive(Clone, Debug)]
pub struct UdpDnsResolver {
    pub servers: Vec<SocketAddr>,
    pub timeout: Duration,
}

impl Default for UdpDnsResolver {
    fn default() -> Self {
        Self {
            servers: system_nameservers(),
            timeout: Duration::from_secs(3),
        }
    }
}

/// Reads nameservers from `/etc/resolv.conf` when present, falling back to public recursive DNS.
#[must_use]
pub fn system_nameservers() -> Vec<SocketAddr> {
    let mut out = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/etc/resolv.conf") {
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("nameserver") {
                if let Some(addr_str) = rest.split_whitespace().next() {
                    if let Ok(ip) = addr_str.parse::<IpAddr>() {
                        out.push(SocketAddr::new(ip, 53));
                    }
                }
            }
        }
    }
    for fallback in [
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 53),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), 53),
    ] {
        if !out.contains(&fallback) {
            out.push(fallback);
        }
    }
    out
}

impl DnsResolver for UdpDnsResolver {
    fn lookup(&self, name: &str, rtype: RecordType) -> Result<Vec<String>, String> {
        let mut id_bytes = [0u8; 2];
        let _ = getrandom::getrandom(&mut id_bytes);
        let txid = u16::from_be_bytes(id_bytes);
        let packet = encode_dns_query(txid, name, rtype)?;
        let mut last_err = String::from("no DNS nameserver configured");

        for &server in &self.servers {
            let bind_addr = if server.is_ipv6() {
                "[::]:0"
            } else {
                "0.0.0.0:0"
            };
            let Ok(sock) = UdpSocket::bind(bind_addr) else {
                continue;
            };
            let _ = sock.set_read_timeout(Some(self.timeout));
            let _ = sock.set_write_timeout(Some(self.timeout));
            if let Err(e) = sock.send_to(&packet, server) {
                last_err = format!("DNS send to {server}: {e}");
                continue;
            }
            let mut buf = [0u8; 4096];
            match sock.recv_from(&mut buf) {
                Ok((len, _)) => {
                    let truncated = len >= 4 && (buf[2] & 0x02) != 0;
                    if truncated {
                        if let Ok(tcp_ans) = tcp_dns_query(server, &packet, self.timeout) {
                            return decode_dns_answers(txid, &tcp_ans, rtype);
                        }
                    }
                    return decode_dns_answers(txid, &buf[..len], rtype);
                }
                Err(e) => {
                    last_err = format!("DNS query to {server} for {name} {}: {e}", rtype.label());
                }
            }
        }
        Err(last_err)
    }
}

fn tcp_dns_query(server: SocketAddr, packet: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    let mut stream = TcpStream::connect_timeout(&server, timeout)
        .map_err(|e| format!("DNS TCP connect {server}: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let len = u16::try_from(packet.len()).map_err(|_| "DNS query too large".to_string())?;
    stream
        .write_all(&len.to_be_bytes())
        .and_then(|()| stream.write_all(packet))
        .map_err(|e| format!("DNS TCP write: {e}"))?;
    let mut len_buf = [0u8; 2];
    stream
        .read_exact(&mut len_buf)
        .map_err(|e| format!("DNS TCP length read: {e}"))?;
    let resp_len = usize::from(u16::from_be_bytes(len_buf));
    let mut resp = vec![0u8; resp_len];
    stream
        .read_exact(&mut resp)
        .map_err(|e| format!("DNS TCP body read: {e}"))?;
    Ok(resp)
}

/// Encodes a standard recursive RFC 1035 DNS query packet (`RD = 1`).
pub fn encode_dns_query(txid: u16, name: &str, rtype: RecordType) -> Result<Vec<u8>, String> {
    let trimmed = name.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return Err("domain name is empty".to_string());
    }
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&txid.to_be_bytes());
    out.extend_from_slice(&0x0100u16.to_be_bytes()); // standard query, RD=1
    out.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT=1
    out.extend_from_slice(&0u16.to_be_bytes()); // ANCOUNT=0
    out.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT=0
    out.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT=0
    for label in trimmed.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(format!("invalid DNS label `{label}` in `{name}`"));
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&rtype.qtype().to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // QCLASS=IN
    Ok(out)
}

/// Decodes an RFC 1035 DNS response packet, returning matching answer strings (`NXDOMAIN` -> empty Vec).
pub fn decode_dns_answers(
    expected_txid: u16,
    msg: &[u8],
    wanted: RecordType,
) -> Result<Vec<String>, String> {
    if msg.len() < 12 {
        return Err("DNS response shorter than 12-byte header".to_string());
    }
    let txid = u16::from_be_bytes([msg[0], msg[1]]);
    if txid != expected_txid {
        return Err("DNS transaction ID mismatch".to_string());
    }
    let rcode = msg[3] & 0x0F;
    if rcode == 3 {
        // NXDOMAIN: valid negative answer (record not present yet).
        return Ok(Vec::new());
    }
    if rcode != 0 {
        return Err(format!("DNS server returned RCODE {rcode}"));
    }
    let qdcount = u16::from_be_bytes([msg[4], msg[5]]);
    let ancount = u16::from_be_bytes([msg[6], msg[7]]);
    let mut pos = 12usize;
    for _ in 0..qdcount {
        let (_, next) = read_dns_name(msg, pos, 0)?;
        if next + 4 > msg.len() {
            return Err("truncated DNS question".to_string());
        }
        pos = next + 4;
    }
    let mut answers = Vec::new();
    for _ in 0..ancount {
        let (_, next) = read_dns_name(msg, pos, 0)?;
        if next + 10 > msg.len() {
            return Err("truncated DNS resource record header".to_string());
        }
        let rtype = u16::from_be_bytes([msg[next], msg[next + 1]]);
        let rdlen = usize::from(u16::from_be_bytes([msg[next + 8], msg[next + 9]]));
        let rdata_start = next + 10;
        let rdata_end = rdata_start + rdlen;
        if rdata_end > msg.len() {
            return Err("truncated DNS resource record data".to_string());
        }
        if rtype == wanted.qtype() {
            if let Some(val) = decode_rdata(msg, rdata_start, rdlen, wanted)? {
                answers.push(val);
            }
        }
        pos = rdata_end;
    }
    Ok(answers)
}

fn read_dns_name(msg: &[u8], mut pos: usize, depth: u8) -> Result<(String, usize), String> {
    if depth > 16 {
        return Err("DNS compression pointer loop".to_string());
    }
    let mut labels = Vec::new();
    loop {
        let Some(&len) = msg.get(pos) else {
            return Err("DNS name ran past packet".to_string());
        };
        if len == 0 {
            return Ok((labels.join("."), pos + 1));
        }
        if (len & 0xC0) == 0xC0 {
            let Some(&low) = msg.get(pos + 1) else {
                return Err("truncated DNS compression pointer".to_string());
            };
            let offset = usize::from(((u16::from(len & 0x3F)) << 8) | u16::from(low));
            let (tail, _) = read_dns_name(msg, offset, depth + 1)?;
            if !tail.is_empty() {
                labels.push(tail);
            }
            return Ok((labels.join("."), pos + 2));
        }
        let label_len = usize::from(len);
        let start = pos + 1;
        let end = start + label_len;
        let Some(slice) = msg.get(start..end) else {
            return Err("DNS label ran past packet".to_string());
        };
        labels.push(String::from_utf8_lossy(slice).into_owned());
        pos = end;
    }
}

fn decode_rdata(
    msg: &[u8],
    start: usize,
    rdlen: usize,
    rtype: RecordType,
) -> Result<Option<String>, String> {
    let slice = &msg[start..start + rdlen];
    match rtype {
        RecordType::A if rdlen == 4 => Ok(Some(
            Ipv4Addr::new(slice[0], slice[1], slice[2], slice[3]).to_string(),
        )),
        RecordType::Aaaa if rdlen == 16 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(slice);
            Ok(Some(std::net::Ipv6Addr::from(octets).to_string()))
        }
        RecordType::Ns | RecordType::Cname | RecordType::Ptr => {
            let (name, _) = read_dns_name(msg, start, 0)?;
            Ok(Some(name.trim_end_matches('.').to_ascii_lowercase()))
        }
        RecordType::Mx if rdlen >= 3 => {
            let pref = u16::from_be_bytes([slice[0], slice[1]]);
            let (exchange, _) = read_dns_name(msg, start + 2, 0)?;
            Ok(Some(format!(
                "{pref} {}",
                exchange.trim_end_matches('.').to_ascii_lowercase()
            )))
        }
        RecordType::Txt => {
            let mut pos = 0usize;
            let mut joined = String::new();
            while pos < slice.len() {
                let slen = usize::from(slice[pos]);
                pos += 1;
                if pos + slen > slice.len() {
                    return Err("invalid TXT character-string length".to_string());
                }
                joined.push_str(&String::from_utf8_lossy(&slice[pos..pos + slen]));
                pos += slen;
            }
            Ok(Some(joined))
        }
        _ => Ok(None),
    }
}

/// Converts an IPv4 address into its `in-addr.arpa` reverse-DNS query name.
#[must_use]
pub fn ipv4_ptr_name(ip: Ipv4Addr) -> String {
    let [a, b, c, d] = ip.octets();
    format!("{d}.{c}.{b}.{a}.in-addr.arpa")
}

// ---------------------------------------------------------------------------
// Domain Connect v2 Discovery & Synchronous Flow
// ---------------------------------------------------------------------------

/// Answer of `GET https://<_domainconnect>/v2/<domain>/settings`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainConnectSettings {
    #[serde(rename = "providerId", default)]
    pub provider_id: String,
    #[serde(rename = "providerName", default)]
    pub provider_name: String,
    #[serde(rename = "urlAPI", default)]
    pub url_api: String,
    #[serde(rename = "urlSyncUX", default)]
    pub url_sync_ux: Option<String>,
    #[serde(rename = "urlAsyncUX", default)]
    pub url_async_ux: Option<String>,
}

/// Outcome of probing a domain's DNS provider and Domain Connect capabilities.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainDiscovery {
    pub domain: String,
    pub nameservers: Vec<String>,
    pub domain_connect_host: Option<String>,
    pub settings: Option<DomainConnectSettings>,
    /// True when the provider exposes `urlSyncUX` AND answered 2xx for our template (`service_id`).
    pub template_supported: bool,
}

impl DomainDiscovery {
    /// Human-readable provider name (`providerName` from Domain Connect, or the first NS host).
    #[must_use]
    pub fn provider_display(&self) -> String {
        if let Some(s) = &self.settings {
            if !s.provider_name.trim().is_empty() {
                return s.provider_name.clone();
            }
            if !s.provider_id.trim().is_empty() {
                return s.provider_id.clone();
            }
        }
        self.nameservers
            .first()
            .cloned()
            .unwrap_or_else(|| "DNS provider".to_string())
    }
}

fn http_get_json(http: &dyn Transport, url: &str) -> Result<(u16, Vec<u8>), String> {
    let call = HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers: vec![("Accept".to_string(), "application/json".to_string())],
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    let reply = http.send(&call)?;
    Ok((reply.status, reply.body))
}

/// Normalizes a domain name entered by the user (`" Example.ORG. "` -> `"example.org"`).
pub fn normalize_domain(raw: &str) -> Result<String, String> {
    let cleaned = raw
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if cleaned.is_empty()
        || !cleaned.contains('.')
        || cleaned.contains(' ')
        || cleaned.contains('/')
        || cleaned.split('.').any(|l| l.is_empty() || l.len() > 63)
    {
        return Err("Enter a domain name such as example.org.".to_string());
    }
    Ok(cleaned)
}

/// Discovers the domain's nameservers, `_domainconnect` TXT endpoint, provider settings, and
/// whether our template (`service_id`, e.g. `mail-stalwart`) is onboarded at that provider.
pub fn discover_domain(
    dns: &dyn DnsResolver,
    http: &dyn Transport,
    raw_domain: &str,
    service_id: &str,
) -> Result<DomainDiscovery, String> {
    let domain = normalize_domain(raw_domain)?;
    let nameservers = dns.lookup(&domain, RecordType::Ns).unwrap_or_default();
    let dc_txts = dns
        .lookup(&format!("_domainconnect.{domain}"), RecordType::Txt)
        .unwrap_or_default();
    let dc_host = dc_txts
        .into_iter()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .find(|s| !s.is_empty() && !s.contains(' '));

    let Some(host) = dc_host else {
        return Ok(DomainDiscovery {
            domain,
            nameservers,
            domain_connect_host: None,
            settings: None,
            template_supported: false,
        });
    };

    let base = if host.starts_with("https://") || host.starts_with("http://") {
        host.clone()
    } else {
        format!("https://{host}")
    };
    let settings_url = format!("{base}/v2/{domain}/settings");
    let settings = match http_get_json(http, &settings_url) {
        Ok((200..=299, body)) => serde_json::from_slice::<DomainConnectSettings>(&body).ok(),
        _ => None,
    };

    let mut template_supported = false;
    if let Some(ref s) = settings {
        if s.url_sync_ux.as_deref().is_some_and(|u| !u.trim().is_empty())
            && !s.url_api.trim().is_empty()
        {
            let probe_url = format!(
                "{}/v2/domainTemplates/providers/{PROVIDER_ID}/services/{service_id}",
                s.url_api.trim_end_matches('/')
            );
            if let Ok((200..=299, _)) = http_get_json(http, &probe_url) {
                template_supported = true;
            }
        }
    }

    Ok(DomainDiscovery {
        domain,
        nameservers,
        domain_connect_host: Some(host),
        settings,
        template_supported,
    })
}

fn url_encode(val: &str) -> String {
    let mut out = String::with_capacity(val.len());
    for b in val.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Builds the synchronous Domain Connect browser URL:
/// `<urlSyncUX>/v2/domainTemplates/providers/azlin.io/services/<service_id>/apply?...`
pub fn build_sync_apply_url(
    settings: &DomainConnectSettings,
    service_id: &str,
    domain: &str,
    host_sub: Option<&str>,
    params: &[(&str, &str)],
    redirect_uri: Option<&str>,
    state: Option<&str>,
) -> Result<String, String> {
    let ux = settings
        .url_sync_ux
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| "DNS provider has no synchronous Domain Connect URL".to_string())?;
    let mut query = vec![format!("domain={}", url_encode(domain))];
    if let Some(h) = host_sub.filter(|h| !h.is_empty() && *h != "@") {
        query.push(format!("host={}", url_encode(h)));
    }
    for (k, v) in params {
        query.push(format!("{}={}", url_encode(k), url_encode(v)));
    }
    if let Some(redir) = redirect_uri {
        query.push(format!("redirect_uri={}", url_encode(redir)));
    }
    if let Some(st) = state {
        query.push(format!("state={}", url_encode(st)));
    }
    Ok(format!(
        "{}/v2/domainTemplates/providers/{PROVIDER_ID}/services/{service_id}/apply?{}",
        ux.trim_end_matches('/'),
        query.join("&")
    ))
}

/// Opens `url` in the system browser and waits briefly on a local `127.0.0.1:0` redirect socket if
/// `wait_callback` is true. Per the Domain Connect specification, the caller MUST still verify DNS
/// afterwards rather than trusting the redirect.
pub fn launch_sync_apply_in_browser(
    settings: &DomainConnectSettings,
    service_id: &str,
    domain: &str,
    host_sub: Option<&str>,
    params: &[(&str, &str)],
    wait_timeout: Duration,
) -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("local callback listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("local callback addr: {e}"))?
        .port();
    let mut rnd = [0u8; 8];
    let _ = getrandom::getrandom(&mut rnd);
    let state_hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
    let redirect = format!("http://127.0.0.1:{port}/domainconnect");
    let url = build_sync_apply_url(
        settings,
        service_id,
        domain,
        host_sub,
        params,
        Some(&redirect),
        Some(&state_hex),
    )?;
    open_system_browser(&url)?;

    let _ = listener.set_nonblocking(true);
    let deadline = std::time::Instant::now() + wait_timeout;
    while std::time::Instant::now() < deadline {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0u8; 1024];
            let _ = stream.read(&mut req);
            let body = "<html><body style=\"font-family:sans-serif;padding:32px\">\
                        <h2>Return to Azlin Workspace</h2>\
                        <p>Azlin Workspace is now checking your DNS records.</p>\
                        </body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(url)
}

pub fn open_system_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = std::process::Command::new("xdg-open").arg(url).status();

    status
        .map_err(|e| format!("could not open browser for {url}: {e}"))
        .and_then(|s| {
            if s.success() {
                Ok(())
            } else {
                Err(format!("browser opener exited with {s}"))
            }
        })
}

// ---------------------------------------------------------------------------
// Expected DNS Records & Live Verification
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DnsCheckState {
    Unchecked,
    Found,
    Missing,
    Mismatch(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpectedDnsRecord {
    /// Display name relative to zone (`mail`, `@`, `sel1._domainkey`, `_dmarc`, `_smtp._tls`).
    pub name: String,
    /// Full FQDN queried in DNS (`mail.example.org`, `example.org`, ...).
    pub fqdn: String,
    pub rtype: RecordType,
    pub value: String,
    /// Required records (A, MX, SPF) gate completion; optional/advisory records (DKIM, DMARC) warn.
    pub required: bool,
    pub state: DnsCheckState,
}

/// Builds the complete mail DNS record list for a Stalwart server (`azworkspace_app_2026-12-08.md §2.3`).
#[must_use]
pub fn build_mail_dns_records(
    domain: &str,
    server_ipv4: &str,
    dkim_selector: &str,
    dkim_public_key: &str,
    dmarc_policy: &str,
    storage_server: Option<&str>,
) -> Vec<ExpectedDnsRecord> {
    let mail_host = format!("mail.{domain}");
    let selector = if dkim_selector.trim().is_empty() {
        "sel1"
    } else {
        dkim_selector.trim()
    };
    let dkim_value = if dkim_public_key.trim().starts_with("v=DKIM1") {
        dkim_public_key.trim().to_string()
    } else if dkim_public_key.trim().is_empty() {
        "v=DKIM1; k=ed25519; p=(generated during Stalwart install)".to_string()
    } else {
        format!("v=DKIM1; k=rsa; p={}", dkim_public_key.trim())
    };
    let policy = match dmarc_policy {
        "none" | "reject" => dmarc_policy,
        _ => "quarantine",
    };
    let mut out = Vec::new();
    if !server_ipv4.trim().is_empty() {
        out.push(ExpectedDnsRecord {
            name: "mail".to_string(),
            fqdn: mail_host.clone(),
            rtype: RecordType::A,
            value: server_ipv4.trim().to_string(),
            required: true,
            state: DnsCheckState::Unchecked,
        });
    }
    out.push(ExpectedDnsRecord {
        name: "@".to_string(),
        fqdn: domain.to_string(),
        rtype: RecordType::Mx,
        value: format!("10 {mail_host}"),
        required: true,
        state: DnsCheckState::Unchecked,
    });
    out.push(ExpectedDnsRecord {
        name: "@".to_string(),
        fqdn: domain.to_string(),
        rtype: RecordType::Txt,
        value: "v=spf1 mx -all".to_string(),
        required: true,
        state: DnsCheckState::Unchecked,
    });
    out.push(ExpectedDnsRecord {
        name: format!("{selector}._domainkey"),
        fqdn: format!("{selector}._domainkey.{domain}"),
        rtype: RecordType::Txt,
        value: dkim_value,
        required: false,
        state: DnsCheckState::Unchecked,
    });
    out.push(ExpectedDnsRecord {
        name: "_dmarc".to_string(),
        fqdn: format!("_dmarc.{domain}"),
        rtype: RecordType::Txt,
        value: format!("v=DMARC1; p={policy}; rua=mailto:postmaster@{domain}"),
        required: false,
        state: DnsCheckState::Unchecked,
    });
    out.push(ExpectedDnsRecord {
        name: "_smtp._tls".to_string(),
        fqdn: format!("_smtp._tls.{domain}"),
        rtype: RecordType::Txt,
        value: format!("v=TLSRPTv1; rua=mailto:postmaster@{domain}"),
        required: false,
        state: DnsCheckState::Unchecked,
    });
    if let Some(storage) = storage_server.filter(|s| !s.trim().is_empty()) {
        out.push(ExpectedDnsRecord {
            name: "_azlin".to_string(),
            fqdn: format!("_azlin.{domain}"),
            rtype: RecordType::Txt,
            value: format!("v=azlin1; s={}", storage.trim()),
            required: false,
            state: DnsCheckState::Unchecked,
        });
    }
    out
}

/// Builds the DNS A/CNAME records for a ShareDot Page in `Proxy` mode across one or more Pages VMs.
#[must_use]
pub fn build_page_dns_records(public_address: &str, vm_targets: &[String]) -> Vec<ExpectedDnsRecord> {
    let host = public_address.trim().trim_end_matches('.').to_ascii_lowercase();
    let mut out = Vec::new();
    for target in vm_targets {
        let t = target.trim();
        if t.is_empty() {
            continue;
        }
        let rtype = if t.parse::<Ipv4Addr>().is_ok() {
            RecordType::A
        } else if t.parse::< std::net::Ipv6Addr >().is_ok() {
            RecordType::Aaaa
        } else {
            RecordType::Cname
        };
        out.push(ExpectedDnsRecord {
            name: host.clone(),
            fqdn: host.clone(),
            rtype,
            value: t.trim_end_matches('.').to_string(),
            required: true,
            state: DnsCheckState::Unchecked,
        });
    }
    out
}

/// Queries live DNS for every record in `records` and updates its `state`.
pub fn verify_records(dns: &dyn DnsResolver, records: &mut [ExpectedDnsRecord]) {
    for rec in records.iter_mut() {
        match dns.lookup(&rec.fqdn, rec.rtype) {
            Ok(found) if found.is_empty() => {
                rec.state = DnsCheckState::Missing;
            }
            Ok(found) => {
                let wanted_norm = normalize_record_value(&rec.value);
                if found.iter().any(|f| record_matches(rec.rtype, f, &wanted_norm)) {
                    rec.state = DnsCheckState::Found;
                } else {
                    // Distinguish missing TXT prefix (e.g. other TXT records on `@`) from mismatch.
                    if rec.rtype == RecordType::Txt {
                        let prefix = txt_tag_prefix(&wanted_norm);
                        if let Some(other) = found
                            .iter()
                            .find(|f| normalize_record_value(f).starts_with(prefix))
                        {
                            rec.state = DnsCheckState::Mismatch(other.clone());
                        } else {
                            rec.state = DnsCheckState::Missing;
                        }
                    } else {
                        rec.state = DnsCheckState::Mismatch(found[0].clone());
                    }
                }
            }
            Err(_) => {
                rec.state = DnsCheckState::Missing;
            }
        }
    }
}

fn normalize_record_value(v: &str) -> String {
    v.trim()
        .trim_matches('"')
        .trim_end_matches('.')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn txt_tag_prefix(v: &str) -> &str {
    if v.starts_with("v=spf1") {
        "v=spf1"
    } else if v.starts_with("v=DKIM1") {
        "v=DKIM1"
    } else if v.starts_with("v=DMARC1") {
        "v=DMARC1"
    } else if v.starts_with("v=TLSRPTv1") {
        "v=TLSRPTv1"
    } else if v.starts_with("v=azlin1") {
        "v=azlin1"
    } else {
        v
    }
}

fn record_matches(rtype: RecordType, actual: &str, wanted_norm: &str) -> bool {
    let act = normalize_record_value(actual);
    match rtype {
        RecordType::Mx | RecordType::Cname | RecordType::Ns | RecordType::Ptr => {
            act.eq_ignore_ascii_case(wanted_norm)
                || act
                    .split_whitespace()
                    .last()
                    .zip(wanted_norm.split_whitespace().last())
                    .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        }
        RecordType::Txt => {
            act == wanted_norm
                || (wanted_norm.starts_with("v=DMARC1") && act.starts_with("v=DMARC1"))
                || (wanted_norm.starts_with("v=spf1") && act == wanted_norm)
        }
        _ => act.eq_ignore_ascii_case(wanted_norm),
    }
}
