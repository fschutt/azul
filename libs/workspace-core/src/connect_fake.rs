//! The stand-in of [`crate::connect::ConnectBackend`] for the tests and the sample run: it registers and certifies in memory.
//!
//! It can be told to fail the next registration (once), and to fail the HTTP proof or the DNS proof. It keeps a log of the
//! calls, one line each, which never holds the token: only whether one was handed over. Nothing is written anywhere and no
//! network is used.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{
    connect::{CertKind, ConnectBackend, Points, Proof, Serve, CERTIFICATE_LATER, NO_OWNER_KEY},
    stalwart_plan::Secret,
    words::Words,
};

/// The most lines the log keeps (the oldest go first).
pub const MAX_CALLS: usize = 200;

#[derive(Debug, Default)]
struct State {
    fail_register: u32,
    fail_http: bool,
    fail_dns: bool,
    no_owner_key: bool,
    registered: Vec<String>,
    certified: Vec<(String, Proof)>,
    /// The weekly limit of the authority is reached.
    at_limit: bool,
    /// The file of a person on the machines: it stays until a certificate is ordered in its place.
    by_person: Option<CertKind>,
    /// The machines report a certificate that they do not show (what a server that holds any file did).
    only_says: bool,
    /// The machines were told to renew nothing any more.
    stopped: bool,
    calls: Vec<String>,
    /// The orders at the test service of the authority.
    trials: Vec<String>,
}

/// The stand-in. Every clone shares one state, so a test keeps a clone and reads what a job did.
#[derive(Clone, Debug, Default)]
pub struct FakeConnect {
    state: Arc<Mutex<State>>,
}

impl FakeConnect {
    #[must_use]
    pub fn new() -> FakeConnect {
        FakeConnect::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next registration fails, the one after works.
    pub fn fail_register_once(&self) {
        self.state().fail_register = 1;
    }

    /// Every HTTP proof fails (the authority does not reach port 80).
    pub fn fail_http_proof(&self) {
        self.state().fail_http = true;
    }

    /// The authority gives no certificate now: its weekly limit is reached.
    pub fn at_the_limit(&self) {
        self.state().at_limit = true;
    }

    /// Every DNS proof fails.
    pub fn fail_dns_proof(&self) {
        self.state().fail_dns = true;
    }

    /// The machines hold this certificate of a person.
    pub fn hold(&self, kind: CertKind) {
        self.state().by_person = Some(kind);
    }

    /// The machines say that the certificate is there, and go on showing what they had.
    pub fn only_say(&self) {
        self.state().only_says = true;
    }

    /// This computer has no owner key: registration and certificate stop with [`NO_OWNER_KEY`] until a key is imported.
    pub fn lose_owner_key(&self) {
        self.state().no_owner_key = true;
    }

    /// Whether there is an owner key (the stand-in starts with one).
    #[must_use]
    pub fn has_owner_key(&self) -> bool {
        !self.state().no_owner_key
    }

    /// The machines already serve `host`: the next registration of it is skipped.
    pub fn serve_already(&self, host: &str) {
        let mut state = self.state();
        if !state.registered.iter().any(|have| have == host) && state.registered.len() < MAX_CALLS {
            state.registered.push(host.to_string());
        }
    }

    /// The calls, in order (asking which sites are served is not one of them): `register HOST --network NAME`, `certificate HOST http`, `certificate HOST dns token`.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }

    /// The orders at the test service of the authority, in order: `HOST http`, `HOST dns token`.
    #[must_use]
    pub fn trials(&self) -> Vec<String> {
        self.state().trials.clone()
    }

    /// The hosts that were registered.
    #[must_use]
    pub fn registered(&self) -> Vec<String> {
        self.state().registered.clone()
    }

    /// The hosts that have a certificate, with the proof that got it.
    #[must_use]
    pub fn certified(&self) -> Vec<(String, Proof)> {
        self.state().certified.clone()
    }
}

impl State {
    fn fails(&self, proof: Proof, token: Option<&Secret>) -> bool {
        match proof {
            Proof::Http => self.fail_http,
            Proof::Dns => self.fail_dns || token.is_none(),
        }
    }
}

fn log(state: &mut State, line: String) {
    if state.calls.len() >= MAX_CALLS {
        state.calls.remove(0);
    }
    state.calls.push(line);
}

impl ConnectBackend for FakeConnect {
    fn is_sample(&self) -> bool {
        true
    }

    fn serves(&self, serve: &Serve, host: &str) -> Result<bool, Words> {
        let _ = serve;
        Ok(self.state().registered.iter().any(|have| have == host))
    }

    fn register(&self, serve: &Serve, host: &str, points: &Points) -> Result<(), Words> {
        let mut state = self.state();
        let [flag, name] = serve.flag();
        let _ = points;
        if state.no_owner_key {
            return Err(Words::new(NO_OWNER_KEY));
        }
        log(&mut state, format!("register {host} {flag} {name}"));
        if state.fail_register > 0 {
            state.fail_register -= 1;
            return Err(Words::new("azworkspace-connect-register-failed").arg("host", host).arg("why", "a server did not answer"));
        }
        if !state.registered.iter().any(|have| have == host) && state.registered.len() < MAX_CALLS {
            state.registered.push(host.to_string());
        }
        Ok(())
    }

    fn certificate(&self, serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>, replace: bool) -> Result<(), Words> {
        let mut state = self.state();
        let _ = serve;
        if state.no_owner_key {
            return Err(Words::new(NO_OWNER_KEY));
        }
        let line = match (proof, token.is_some()) {
            (Proof::Http, _) => format!("certificate {host} http"),
            (Proof::Dns, true) => format!("certificate {host} dns token"),
            (Proof::Dns, false) => format!("certificate {host} dns"),
        };
        log(&mut state, if replace { format!("{line} replace") } else { line });
        if state.at_limit {
            return Err(Words::new(CERTIFICATE_LATER).arg("host", host).arg("why", "the weekly limit of the authority is reached"));
        }
        if state.fails(proof, token) {
            return Err(Words::new("azworkspace-connect-cert-failed").arg("host", host).arg("why", "a server did not answer"));
        }
        // a server that holds a file orders nothing on its own, and says that all is well
        if state.only_says || (state.by_person.is_some() && !replace) {
            return Ok(());
        }
        state.by_person = None;
        state.stopped = false;
        state.certified.retain(|(have, _)| have != host);
        if state.certified.len() < MAX_CALLS {
            state.certified.push((host.to_string(), proof));
        }
        Ok(())
    }

    fn trial(&self, _serve: &Serve, host: &str, proof: Proof, token: Option<&Secret>, _replace: bool) -> Result<(), Words> {
        let mut state = self.state();
        if state.no_owner_key {
            return Err(Words::new(NO_OWNER_KEY));
        }
        let way = match (proof, token.is_some()) {
            (Proof::Http, _) => "http",
            (Proof::Dns, true) => "dns token",
            (Proof::Dns, false) => "dns",
        };
        if state.trials.len() < MAX_CALLS {
            state.trials.push(format!("{host} {way}"));
        }
        if state.fails(proof, token) {
            return Err(Words::new("azworkspace-connect-cert-failed").arg("host", host).arg("why", "a server did not answer"));
        }
        Ok(())
    }

    fn certificates(&self, serve: &Serve, host: &str) -> Result<Vec<(String, CertKind)>, Words> {
        let state = self.state();
        let [_, name] = serve.flag();
        let kind = match &state.by_person {
            Some(kind) => kind.clone(),
            None if state.certified.iter().any(|(have, _)| have == host) && state.stopped => CertKind::ByHand { by: "Let's Encrypt".to_string() },
            None if state.certified.iter().any(|(have, _)| have == host) => CertKind::Kept { by: "Let's Encrypt".to_string() },
            None => CertKind::StandIn,
        };
        Ok(vec![(name, kind)])
    }

    fn stop_renewal(&self, serve: &Serve, host: &str) -> Result<(), Words> {
        let [_, name] = serve.flag();
        let mut state = self.state();
        log(&mut state, format!("stop renewal {host} {name}"));
        state.stopped = true;
        Ok(())
    }

    fn import_owner_key(&self, text: &Secret) -> Result<(), Words> {
        if !text.expose().trim_start().starts_with("azproxy-owner-key ") {
            return Err(Words::new("azworkspace-connect-owner-key-invalid"));
        }
        self.state().no_owner_key = false;
        Ok(())
    }
}
