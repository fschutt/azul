//! The request limits of a host, respected and shown.
//!
//! - [`Limiter`]: what the last answers said about each limit of each host. The doors of one app
//!   share one, so a repository view and a copy that runs beside it see the same numbers.
//! - [`Gate`]: a door that asks the limiter first. While a window is used up (or only what the person
//!   keeps free is left of it) a call is not sent; the caller gets [`ForgeError::RateLimited`] with the
//!   time it may go on. A host that is asked again while it says "no" may lock the account out.
//! - [`GatedDoors`]: every door of the app behind the gate.
//! - [`Backoff`]: what an error means for a long run: wait until a time, or stop. GitHub's primary
//!   limit names its reset; a secondary limit names a `Retry-After` or nothing, and then the wait is a
//!   minute and doubles. A dropped connection and a 5xx are tried again a few times.
//!
//! The time a wait ends is a value (UTC milliseconds), so a page can say "continues at 14:20"
//! ([`crate::time::clock_text`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::cli::CliTool;
use crate::connect::DoorMaker;
use crate::error::ForgeError;
use crate::http::{classify, RateState};
use crate::secret::Secret;
use crate::transport::{ApiMethod, ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind, GRAPHQL_PATH};

/// The longest wait for one limit. GitHub's window is an hour; a host that asks for more than this
/// ends the run, and the next one goes on.
pub const MAX_WAIT_SECS: u64 = 2 * 3600;
/// The first wait after a secondary limit that names no time (GitHub: "at least one minute").
pub const SECONDARY_WAIT_SECS: u64 = 60;
/// How often one step is tried again after a dropped connection or a server error.
pub const MAX_BROKEN_TRIES: u32 = 5;
/// How many limits in a row, with nothing done between them, end the run.
pub const MAX_LIMITS_IN_A_ROW: u32 = 12;
/// The hosts one limiter remembers.
const MAX_KNOWN: usize = 256;

/// The clock: UTC milliseconds.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

#[derive(Debug, Clone, Default)]
struct Window {
    rate: RateState,
    /// No call before this time (UTC milliseconds).
    closed_until: Option<i64>,
    secondary: bool,
}

/// What the hosts said about their limits, by host and resource (GitHub counts `core`, `search` and
/// `graphql` apart).
pub struct Limiter {
    clock: Clock,
    /// Requests of a window that a run leaves for the person's other programs.
    keep_free: u64,
    windows: Mutex<BTreeMap<(String, &'static str), Window>>,
}

impl std::fmt::Debug for Limiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Limiter").field("keep_free", &self.keep_free).finish_non_exhaustive()
    }
}

fn resource_of(path: &str) -> &'static str {
    if path == GRAPHQL_PATH {
        "graphql"
    } else if path.starts_with("search/") {
        "search"
    } else {
        "core"
    }
}

fn ms_after(now_ms: i64, secs: u64) -> i64 {
    now_ms.saturating_add(i64::try_from(secs).unwrap_or(i64::MAX).saturating_mul(1000))
}

impl Limiter {
    /// A limiter that leaves `keep_free` requests of each window to others.
    #[must_use]
    pub fn new(clock: Clock, keep_free: u64) -> Self {
        Limiter {
            clock,
            keep_free,
            windows: Mutex::new(BTreeMap::new()),
        }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, BTreeMap<(String, &'static str), Window>> {
        self.windows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The error a call to `host` for `path` would get now; `None` when it may be sent.
    #[must_use]
    pub fn refusal(&self, host: &str, path: &str) -> Option<ForgeError> {
        let now = (self.clock)();
        let resource = resource_of(path);
        let known = self.known();
        let window = known.get(&(host.to_string(), resource))?;
        if let Some(until) = window.closed_until.filter(|t| *t > now) {
            let secs = u64::try_from((until - now).div_euclid(1000) + 1).unwrap_or(0);
            return Some(ForgeError::RateLimited {
                reset_at: Some(until.div_euclid(1000) + 1),
                retry_after_secs: window.secondary.then_some(secs),
                secondary: window.secondary,
            });
        }
        // Keeping more free than the window has would never send anything.
        let keep = self.keep_free.min(window.rate.limit.unwrap_or(0) / 2);
        let reset = window.rate.reset_at?;
        let used_up = window.rate.remaining.is_some_and(|left| left <= keep);
        (used_up && reset.saturating_mul(1000) > now).then_some(ForgeError::RateLimited {
            reset_at: Some(reset),
            retry_after_secs: None,
            secondary: false,
        })
    }

    /// Takes in what an answer says.
    pub fn learn(&self, host: &str, path: &str, reply: &ApiReply) {
        let now = (self.clock)();
        let rate = RateState::from_reply(reply);
        let limited = match classify(reply) {
            Some(ForgeError::RateLimited { reset_at, retry_after_secs, secondary }) => {
                Some((reset_at, retry_after_secs, secondary))
            }
            _ => None,
        };
        if limited.is_none() && rate == RateState::default() {
            return;
        }
        let mut known = self.known();
        if known.len() >= MAX_KNOWN {
            known.clear();
        }
        let window = known.entry((host.to_string(), resource_of(path))).or_default();
        window.rate.absorb(rate);
        window.closed_until = limited.and_then(|(_, retry_after, secondary)| {
            window.secondary = secondary;
            retry_after.map(|secs| ms_after(now, secs.min(MAX_WAIT_SECS)))
        });
    }
}

/// A door behind the limiter.
pub struct Gate {
    inner: Box<dyn ApiTransport>,
    limiter: Arc<Limiter>,
    host: String,
}

impl Gate {
    #[must_use]
    pub fn new(inner: Box<dyn ApiTransport>, limiter: Arc<Limiter>, host: &str) -> Self {
        Gate {
            inner,
            limiter,
            host: host.to_string(),
        }
    }
}

impl ApiTransport for Gate {
    fn kind(&self) -> TransportKind {
        self.inner.kind()
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        // What a person does by hand is always tried: the host answers for itself.
        if request.method == ApiMethod::Get {
            if let Some(refusal) = self.limiter.refusal(&self.host, &request.path) {
                return Err(refusal);
            }
        }
        let reply = self.inner.send(request)?;
        self.limiter.learn(&self.host, &request.path, &reply);
        Ok(reply)
    }
}

/// The doors of the app, each behind the gate.
pub struct GatedDoors {
    inner: Arc<dyn DoorMaker>,
    limiter: Arc<Limiter>,
}

impl GatedDoors {
    #[must_use]
    pub fn new(inner: Arc<dyn DoorMaker>, limiter: Arc<Limiter>) -> Self {
        GatedDoors { inner, limiter }
    }
}

impl DoorMaker for GatedDoors {
    fn http(&self, root: &ApiRoot, token: Option<Secret>) -> Box<dyn ApiTransport> {
        // Each account has a limit of its own, and so has an anonymous caller. The token is known by a
        // part of its hash, which stays in memory.
        let who = token.as_ref().map_or_else(
            || String::from("anonymous "),
            |t| {
                let hash = t.with(|t| azul_crypto::hash::sha256_parts(&[b"azlin-forge limit", t.as_bytes()]));
                format!("{} ", crate::ops::hex(hash.get(..8).unwrap_or_default()))
            },
        );
        let host = format!("{who}{}", root.rest);
        Box::new(Gate::new(self.inner.http(root, token), Arc::clone(&self.limiter), &host))
    }

    fn cli(&self, tool: CliTool, host: &str, login: &str) -> Result<Box<dyn ApiTransport>, ForgeError> {
        let door = self.inner.cli(tool, host, login)?;
        Ok(Box::new(Gate::new(door, Arc::clone(&self.limiter), &format!("cli {login} {host}"))))
    }
}

/// What to do after an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Go on at this time (UTC milliseconds).
    Wait {
        until_ms: i64,
        /// A limit of the host; `false`: a lost connection or a server error.
        limit: bool,
        /// GitHub's secondary limit (too many calls at once).
        secondary: bool,
    },
    /// Waiting does not help, or not soon.
    Stop,
}

/// Counts the errors of a run since something last worked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Backoff {
    limits: u32,
    broken: u32,
    /// A dropped connection is not tried again.
    once: bool,
}

impl Backoff {
    /// Something worked: the next error starts from the beginning.
    pub fn worked(&mut self) {
        self.limits = 0;
        self.broken = 0;
    }

    /// Whether a dropped connection ends a step at once: for the rest of the files of a host that did
    /// not answer several times.
    pub fn once_only(&mut self, once: bool) {
        self.once = once;
    }

    /// What `error` means at `now_ms`.
    pub fn after(&mut self, error: &ForgeError, now_ms: i64) -> Next {
        match error {
            ForgeError::RateLimited {
                reset_at,
                retry_after_secs,
                secondary,
            } => {
                self.limits += 1;
                if self.limits > MAX_LIMITS_IN_A_ROW {
                    return Next::Stop;
                }
                let doubled = SECONDARY_WAIT_SECS.saturating_mul(1 << (self.limits - 1).min(5));
                let until_ms = match (retry_after_secs, reset_at) {
                    (Some(secs), _) => ms_after(now_ms, (*secs).max(1)),
                    // The clocks of two computers differ: a reset that is over by ours still gets
                    // the short wait. One second more, because the reset is cut to a second.
                    (None, Some(reset)) if !*secondary => reset
                        .saturating_add(1)
                        .saturating_mul(1000)
                        .max(ms_after(now_ms, u64::from(self.limits) * 5)),
                    _ => ms_after(now_ms, doubled),
                };
                if until_ms > ms_after(now_ms, MAX_WAIT_SECS) {
                    return Next::Stop;
                }
                Next::Wait {
                    until_ms,
                    limit: true,
                    secondary: *secondary,
                }
            }
            ForgeError::Transport(_) | ForgeError::Status { status: 500..=599, .. } => {
                self.broken += 1;
                if self.once || self.broken > MAX_BROKEN_TRIES {
                    return Next::Stop;
                }
                Next::Wait {
                    until_ms: ms_after(now_ms, 2 << self.broken),
                    limit: false,
                    secondary: false,
                }
            }
            _ => Next::Stop,
        }
    }
}

#[cfg(test)]
#[path = "ratelimit_test.rs"]
mod ratelimit_test;
