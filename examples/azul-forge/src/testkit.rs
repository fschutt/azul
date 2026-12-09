//! Stand-ins for the tests of this crate and of the crates above it: a scripted HTTP transport
//! (azul-storage's `Transport`), a scripted [`ApiTransport`] and a scripted [`Spawner`]. Each
//! answers from a queue and records what it was asked. No network, no process.

use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard, PoisonError},
};

use azul_storage::{HttpCall, HttpReply, Transport};

use crate::{
    algs::{hash_alg, AlgId, SHA256, SHA384, SHA512},
    cli::{CliJob, CliOutput, Spawner, SpawnError},
    error::ForgeError,
    ops::PackHasher,
    transport::{ApiReply, ApiRequest, ApiTransport, TransportKind},
};

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An HTTP answer with a status, headers and a text body.
#[must_use]
pub fn http_reply(status: u16, headers: &[(&str, &str)], body: &str) -> HttpReply {
    HttpReply {
        status,
        headers: headers
            .iter()
            .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
            .collect(),
        body: body.as_bytes().to_vec(),
    }
}

/// An [`ApiReply`] with a status, headers and a text body.
#[must_use]
pub fn api_reply(status: u16, headers: &[(&str, &str)], body: &str) -> ApiReply {
    ApiReply {
        status,
        headers: headers
            .iter()
            .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
            .collect(),
        body: body.as_bytes().to_vec(),
    }
}

/// azul-storage's `Transport`, answering from a queue.
#[derive(Default)]
pub struct ScriptedHttp {
    replies: Mutex<VecDeque<Result<HttpReply, String>>>,
    calls: Mutex<Vec<HttpCall>>,
}

impl ScriptedHttp {
    /// An empty script.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues the next answer.
    pub fn push(&self, reply: Result<HttpReply, String>) {
        held(&self.replies).push_back(reply);
    }

    /// The calls made so far.
    #[must_use]
    pub fn calls(&self) -> Vec<HttpCall> {
        held(&self.calls).clone()
    }
}

impl Transport for ScriptedHttp {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        held(&self.calls).push(call.clone());
        held(&self.replies)
            .pop_front()
            .unwrap_or_else(|| Err(String::from("the script has no more answers")))
    }
}

/// An [`ApiTransport`] answering from a queue (a stand-in forge).
pub struct ScriptedApi {
    kind: TransportKind,
    replies: Mutex<VecDeque<Result<ApiReply, ForgeError>>>,
    requests: Mutex<Vec<ApiRequest>>,
}

impl ScriptedApi {
    /// An empty script for a door of `kind`.
    #[must_use]
    pub fn new(kind: TransportKind) -> Self {
        ScriptedApi {
            kind,
            replies: Mutex::new(VecDeque::new()),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Queues the next answer.
    pub fn push(&self, reply: Result<ApiReply, ForgeError>) {
        held(&self.replies).push_back(reply);
    }

    /// The requests made so far.
    #[must_use]
    pub fn requests(&self) -> Vec<ApiRequest> {
        held(&self.requests).clone()
    }
}

impl ApiTransport for ScriptedApi {
    fn kind(&self) -> TransportKind {
        self.kind
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        held(&self.requests).push(request.clone());
        held(&self.replies).pop_front().unwrap_or_else(|| {
            Err(ForgeError::Transport(String::from(
                "the script has no more answers",
            )))
        })
    }
}

/// A [`Spawner`] answering from a queue: no process is started.
#[derive(Default)]
pub struct ScriptedSpawner {
    outputs: Mutex<VecDeque<Result<CliOutput, SpawnError>>>,
    jobs: Mutex<Vec<CliJob>>,
}

impl ScriptedSpawner {
    /// An empty script.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues the next result.
    pub fn push(&self, output: Result<CliOutput, SpawnError>) {
        held(&self.outputs).push_back(output);
    }

    /// Queues a finished child that printed `stdout` and `stderr` and exited with `code`.
    pub fn push_output(&self, code: i32, stdout: &str, stderr: &str) {
        self.push(Ok(CliOutput {
            code: Some(code),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            stdout_truncated: false,
            timed_out: false,
        }));
    }

    /// The jobs run so far.
    #[must_use]
    pub fn jobs(&self) -> Vec<CliJob> {
        held(&self.jobs).clone()
    }
}

impl Spawner for ScriptedSpawner {
    fn run(&self, job: &CliJob) -> Result<CliOutput, SpawnError> {
        held(&self.jobs).push(job.clone());
        held(&self.outputs)
            .pop_front()
            .unwrap_or_else(|| Err(SpawnError::Failed(String::from("the script has no more answers"))))
    }
}

/// A stand-in for the hash seam of the ops format ([`PackHasher`]): deterministic and of the right
/// length for each registered algorithm, and NOT a hash. Two different inputs give two different
/// digests for any test's purpose, and nothing here is safe to keep a secret. `azul-crypto` brings
/// the real ones.
#[derive(Debug, Clone)]
pub struct FakeHasher {
    algs: Vec<AlgId>,
}

impl Default for FakeHasher {
    fn default() -> Self {
        FakeHasher {
            algs: vec![SHA256, SHA384, SHA512],
        }
    }
}

impl FakeHasher {
    /// A double that implements SHA-256, SHA-384 and SHA-512.
    #[must_use]
    pub fn new() -> Self {
        FakeHasher::default()
    }

    /// A double that implements only these algorithms; any other gives `None`.
    #[must_use]
    pub fn only(algs: &[AlgId]) -> Self {
        FakeHasher {
            algs: algs.to_vec(),
        }
    }
}

impl PackHasher for FakeHasher {
    fn digest(&self, alg: AlgId, bytes: &[u8]) -> Option<Vec<u8>> {
        if !self.algs.contains(&alg) {
            return None;
        }
        let len = hash_alg(alg)?.digest_len;
        let mut state: u64 = 0xcbf2_9ce4_8422_2325 ^ u64::from(alg.0);
        let mut out: Vec<u8> = Vec::with_capacity(len + 8);
        // Every output word depends on every input byte: the bytes are mixed in again for each word.
        let mut word: u64 = 0;
        while out.len() < len {
            for b in bytes {
                state ^= u64::from(*b);
                state = state.wrapping_mul(0x0000_0100_0000_01b3);
            }
            word = word.wrapping_add(1);
            state = state
                .wrapping_add(word)
                .wrapping_mul(6_364_136_223_846_793_005)
                .rotate_left(29);
            out.extend_from_slice(&state.to_be_bytes());
        }
        out.truncate(len);
        Some(out)
    }
}
