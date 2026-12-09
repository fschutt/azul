//! A network that loses calls on purpose. It wraps another transport (the virtual network) and,
//! for the calls a test names, plays the two ways a call can fail without an answer: it never
//! arrived, or it arrived, was handled, and the answer was lost. The caller sees the same error in
//! both cases and cannot tell them apart. That is exactly what the purchase journal is for.

use std::sync::Mutex;

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};

/// Where the call is lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lose {
    /// The call never reaches the service.
    Before,
    /// The service handles the call; the answer never comes back.
    After,
}

/// One rule: calls with this method whose address ends with `ends_with` are lost, `times` times.
#[derive(Clone, Debug)]
pub struct Fault {
    pub method: Method,
    pub ends_with: String,
    pub lose: Lose,
    pub times: u32,
}

/// The wrapper.
pub struct FlakyNet<'a> {
    inner: &'a dyn Transport,
    faults: Mutex<Vec<Fault>>,
    lost: Mutex<Vec<(Method, String, Lose)>>,
}

impl<'a> FlakyNet<'a> {
    /// A wrapper that loses nothing yet.
    #[must_use]
    pub fn new(inner: &'a dyn Transport) -> FlakyNet<'a> {
        FlakyNet { inner, faults: Mutex::new(Vec::new()), lost: Mutex::new(Vec::new()) }
    }

    /// Loses the next `times` calls `method` ... `ends_with`.
    pub fn lose(&self, method: Method, ends_with: &str, lose: Lose, times: u32) {
        self.faults.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Fault { method, ends_with: ends_with.to_string(), lose, times });
    }

    /// The calls that were lost so far, with where.
    #[must_use]
    pub fn lost(&self) -> Vec<(Method, String, Lose)> {
        self.lost.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

impl Transport for FlakyNet<'_> {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let hit = {
            let mut faults = self.faults.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let at = faults.iter().position(|f| f.times > 0 && f.method == call.method && call.url.split('?').next().unwrap_or_default().ends_with(&f.ends_with));
            at.map(|at| {
                faults[at].times -= 1;
                faults[at].lose
            })
        };
        match hit {
            None => self.inner.send(call),
            Some(Lose::Before) => {
                self.lost.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((call.method, call.url.clone(), Lose::Before));
                Err("connection refused".to_string())
            }
            Some(Lose::After) => {
                let _handled = self.inner.send(call);
                self.lost.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((call.method, call.url.clone(), Lose::After));
                Err("connection reset by peer".to_string())
            }
        }
    }
}
