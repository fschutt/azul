//! The one HTTP client azctl builds (REVIEW-AZCTL-2026-10 D2): rustls with the bundled roots, a
//! connect timeout, the azctl user agent, and an overall timeout (a request can set its own).
//! `ctl::main` builds the run's client first ([`init`]) and stops with an error when it cannot;
//! every use after that clones it ([`shared`]), so one connection pool serves a run. The client
//! belongs to the run (`crate::ctx`), not the process: its pooled connections live on the run's
//! runtime, and a runtime that ended takes them with it, so a later run in the same process
//! (the GUI's next job) builds its own.

use std::time::Duration;

/// How long a connection may take to open.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The overall timeout of the shared client (a provider's slow answer, an S3 object).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// A builder with azctl's defaults; callers add their own options (a pinned address).
pub fn builder(timeout: Duration) -> reqwest::ClientBuilder {
    // reqwest's rustls backend panics in `build` without a process-wide provider; installing it
    // here (a no-op once main has) covers the tests and every role that skips main's setup.
    azinit::util::install_crypto_provider();
    reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(timeout)
        .connect_timeout(CONNECT_TIMEOUT.min(timeout))
        .pool_max_idle_per_host(16)
        .user_agent(format!("azctl/{}", azlin_proto::version()))
}

/// A client with azctl's defaults and `timeout`.
pub fn client(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    builder(timeout)
        .build()
        .map_err(|e| anyhow::anyhow!("the HTTP client: {e}"))
}

/// Builds the run's client: `ctl::main` calls it before any command runs.
pub fn init() -> anyhow::Result<()> {
    let run = crate::ctx::current();
    if run.http.get().is_none() {
        let c = client(DEFAULT_TIMEOUT)?;
        // a second caller in between set one already: that one serves
        let _ = run.http.set(c);
    }
    Ok(())
}

/// The run's client (a clone shares its pool). Before [`init`] (a unit test, the `token`
/// and `lb` roles) it is built here; `init` has shown in the CLI that the build succeeds, and the
/// default client stands in if a role that skipped it cannot build one either.
pub fn shared() -> reqwest::Client {
    let run = crate::ctx::current();
    if let Some(c) = run.http.get() {
        return c.clone();
    }
    let c = builder(DEFAULT_TIMEOUT).build().unwrap_or_default();
    run.http.get_or_init(|| c).clone()
}
