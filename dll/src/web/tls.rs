//! HTTPS of the web backend (`AZ_BACKEND=web://…?tls_cert=…&tls_key=…`): the two files are read and
//! checked before the server starts, and read again every minute, so a renewed certificate is served
//! without a restart. The certificate checks and the TLS 1.3 server are those of
//! `azlin-tls-server`, which azproxy serves with.
//!
//! There is no way from here to clear HTTP: a server whose files cannot be used does not start, and
//! a server that runs keeps the certificate it has while the files on the disk cannot be used.

use std::{
    fs::File,
    io::{self, Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_tls_server::{
    der::utc_text, load, names_host, server_config, Caps, Certificates, Loaded, Policy, TlsConfig,
    TlsStream, HSTS_SECONDS,
};

use super::{
    config::WebConfig,
    http1::{host_name, Method, Request, Response},
};

/// The time between two looks at the files.
pub static REFRESH_EVERY: Duration = Duration::from_secs(60);
/// The days before the end of a certificate from which the log says so, once a day.
pub static WARN_DAYS: u64 = 7;

/// The certificate the server serves with, and the files it comes from.
pub struct WebTls {
    config: TlsConfig,
    certificates: Arc<Certificates>,
    cert: PathBuf,
    key: PathBuf,
    said: Mutex<Said>,
}

/// What the log has said already.
#[derive(Default)]
struct Said {
    problem: Option<String>,
    day: Option<u64>,
}

/// What a look at the files found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refresh {
    /// The certificate that is served.
    Same,
    /// Another certificate: it is served from the next connection on. The text is for the log.
    New(String),
    /// The files cannot be used, and the certificate from before is served still.
    Kept(String),
}

/// Seconds since 1970.
#[must_use]
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Reads a file of at most `most` bytes; a bigger one gives one byte more, which the check refuses.
fn read_capped(path: &Path, option: &str, most: usize) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("{option}={}: {error}", path.display());
    let file = File::open(path).map_err(failed)?;
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(format!("{option}={}: this is not a file", path.display()));
    }
    let mut bytes = Vec::new();
    file.take(most as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    Ok(bytes)
}

fn read_pair(cert: &Path, key: &Path, now: u64) -> Result<Loaded, String> {
    let caps = Caps::default();
    let chain = read_capped(cert, "tls_cert", caps.chain_bytes)?;
    let secret = read_capped(key, "tls_key", caps.key_bytes)?;
    load(&chain, &secret, &caps, now).map_err(|refused| {
        format!(
            "tls_cert={}, tls_key={}: {refused}",
            cert.display(),
            key.display()
        )
    })
}

fn describe(loaded: &Loaded) -> String {
    let addresses = loaded.facts.addresses.iter().map(ToString::to_string);
    let names: Vec<String> = loaded.facts.names.iter().cloned().chain(addresses).collect();
    format!(
        "{}, valid until {}",
        names.join(", "),
        utc_text(loaded.facts.not_after)
    )
}

impl WebTls {
    /// The TLS of a configuration: `None` when it names no certificate.
    ///
    /// # Errors
    ///
    /// A sentence that names the file and what is wrong with it. The server must not start then.
    pub fn of(config: &WebConfig, now: u64) -> Result<Option<Self>, String> {
        match (&config.tls_cert, &config.tls_key) {
            (None, None) => Ok(None),
            (Some(cert), Some(key)) => Self::open(cert, key, now).map(Some),
            _ => Err("tls_cert and tls_key belong together: one of them is missing".to_string()),
        }
    }

    /// Reads and checks the two files.
    ///
    /// # Errors
    ///
    /// As [`WebTls::of`].
    pub fn open(cert: &Path, key: &Path, now: u64) -> Result<Self, String> {
        let certificates = Arc::new(Certificates::new());
        certificates.set_only(read_pair(cert, key, now)?);
        let config = server_config(Arc::clone(&certificates), Policy::Hybrid)
            .map_err(|refused| refused.to_string())?;
        Ok(Self {
            config,
            certificates,
            cert: cert.to_path_buf(),
            key: key.to_path_buf(),
            said: Mutex::default(),
        })
    }

    /// The names and the end of the certificate that is served, for the log.
    #[must_use]
    pub fn describe(&self) -> String {
        self.certificates
            .only()
            .map(|loaded| describe(&loaded))
            .unwrap_or_default()
    }

    /// Reads the files again and serves what they hold, if it can be used.
    pub fn refresh(&self, now: u64) -> Refresh {
        match read_pair(&self.cert, &self.key, now) {
            Ok(loaded) => {
                let same = self
                    .certificates
                    .only()
                    .is_some_and(|served| served.key.cert == loaded.key.cert);
                if same {
                    return Refresh::Same;
                }
                let text = describe(&loaded);
                self.certificates.set_only(loaded);
                Refresh::New(text)
            }
            Err(problem) => Refresh::Kept(problem),
        }
    }

    /// One look at the files, and the lines for the log: a problem is said once, not every minute,
    /// and the end of the certificate once a day.
    pub fn look(&self, now: u64) -> Vec<String> {
        let found = self.refresh(now);
        let mut lines = Vec::new();
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        match found {
            Refresh::Same => said.problem = None,
            Refresh::New(text) => {
                said.problem = None;
                said.day = None;
                lines.push(format!("New TLS certificate: {text}"));
            }
            Refresh::Kept(problem) => {
                if said.problem.as_ref() != Some(&problem) {
                    lines.push(format!(
                        "The TLS certificate on the disk cannot be used, the one from before is \
                         served: {problem}"
                    ));
                    said.problem = Some(problem);
                }
            }
        }
        let end = self
            .certificates
            .only()
            .map_or(0, |served| served.facts.not_after);
        if end <= now.saturating_add(WARN_DAYS * 86_400) && said.day != Some(now / 86_400) {
            said.day = Some(now / 86_400);
            lines.push(format!(
                "The TLS certificate {} on {}. Renew the files: they are read again every minute.",
                if end <= now { "ran out" } else { "runs out" },
                utc_text(end)
            ));
        }
        lines
    }

    /// Starts the thread that looks at the files, until the server is gone.
    ///
    /// # Errors
    ///
    /// The system has no thread for it.
    pub fn watch(this: &Arc<Self>, every: Duration) -> io::Result<()> {
        let weak: Weak<Self> = Arc::downgrade(this);
        std::thread::Builder::new()
            .name("azul-web-tls".to_string())
            .spawn(move || loop {
                std::thread::sleep(every);
                let Some(tls) = weak.upgrade() else { return };
                for line in tls.look(unix_now()) {
                    eprintln!("[azul-web] {line}");
                }
            })
            .map(drop)
    }

    /// Runs the handshake, which is done by `deadline`.
    ///
    /// # Errors
    ///
    /// The error of the socket or of the TLS layer.
    pub fn accept(&self, stream: TcpStream, deadline: Instant) -> io::Result<TlsStream> {
        TlsStream::accept(&self.config, &self.certificates, stream, deadline)
    }

    /// Whether the certificate names the host of a `Host` header.
    fn names(&self, host: Option<&str>) -> bool {
        let Some(name) = host.and_then(host_name) else {
            return false;
        };
        self.certificates
            .only()
            .is_some_and(|served| names_host(&served.facts.names, name))
    }

    /// The time for the `Strict-Transport-Security` header of an answer to `host`: a name of the
    /// certificate gets it. This computer does not: a browser would then refuse every other
    /// program on `localhost` that speaks clear HTTP.
    #[must_use]
    pub fn hsts(&self, host: Option<&str>) -> Option<u64> {
        let name = host.and_then(host_name)?;
        let local = name == "localhost" || name.ends_with(".localhost");
        (!local && self.names(host)).then_some(HSTS_SECONDS)
    }

    /// The answer to a request that came over clear HTTP: the same address on HTTPS for a name of
    /// the certificate, and else a refusal. Nothing of the app is ever in it.
    #[must_use]
    pub fn answer_to_clear_http(&self, request: Option<&Request>) -> Response<'static> {
        if let Some(request) = request {
            let reads = matches!(request.method, Method::Get | Method::Head);
            if let Some(host) = request.host.as_deref().filter(|host| self.names(Some(host))) {
                if reads {
                    return Response {
                        location: Some(format!("https://{host}{}", request.path)),
                        ..Response::text(308, "This address speaks HTTPS")
                    };
                }
            }
        }
        Response::text(400, "This address speaks HTTPS only")
    }
}

/// Whether the first byte of the client begins a TLS handshake. It stays in the socket. `None` when
/// the client went away.
pub fn speaks_tls(stream: &TcpStream, deadline: Instant) -> io::Result<Option<bool>> {
    let left = deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or(io::ErrorKind::TimedOut)?;
    stream.set_read_timeout(Some(left))?;
    let mut first = [0u8; 1];
    let count = stream.peek(&mut first)?;
    Ok((count == 1).then_some(first[0] == 0x16))
}

/// Writes all of `bytes` in pieces, each within `each` and all within `deadline`.
pub fn write_paced(
    wire: &mut azlin_tls_server::Wire,
    bytes: &[u8],
    each: Duration,
    deadline: Instant,
) -> io::Result<()> {
    for piece in bytes.chunks(64 * 1024) {
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or(io::ErrorKind::TimedOut)?;
        wire.set_write_timeout(left.min(each))?;
        wire.write_all(piece)?;
    }
    Ok(())
}
