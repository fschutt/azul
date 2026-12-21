//! Stand-ins for the tests of this crate and of the crates above it: a scripted HTTP transport
//! (azlin-storage's `Transport`), a scripted [`ApiTransport`] and a scripted [`Spawner`]. Each
//! answers from a queue and records what it was asked. No network, no process.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azul_storage::{HttpCall, HttpReply, Transport};

use crate::{
    algs::{AlgId, SHA256, SHA384, SHA512},
    cli::{CliJob, CliOutput, SpawnError, Spawner},
    error::ForgeError,
    ops::PackHasher,
    store::{CommitId, FileEntry, ShardRepo, StoreError},
    transport::{ApiReply, ApiRequest, ApiTransport, TransportKind},
};

/// Grants in a keyring that lives in memory, for the tests of the crates above this one.
#[must_use]
pub fn memory_grants() -> crate::accounts::GrantStore {
    crate::accounts::GrantStore::new(Arc::new(azul_storage::keyring::MemoryKeyring::new()))
}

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

/// azlin-storage's `Transport`, answering from a queue.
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

    fn send_once(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.send(call)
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
        held(&self.outputs).pop_front().unwrap_or_else(|| {
            Err(SpawnError::Failed(String::from(
                "the script has no more answers",
            )))
        })
    }
}

/// A stand-in for the hash seam of the ops format ([`PackHasher`]): deterministic and of the right
/// length for each registered algorithm, and NOT a hash. Two different inputs give two different
/// digests for any test's purpose, and nothing here is safe to keep a secret. `azlin-crypto` brings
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
        let len = azul_crypto::hash::HashAlg::from_id(alg).ok()?.digest_len();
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

/// A name for bytes: 128 bits of two FNV-1a runs, in hex. For the in-memory repository below; not
/// a hash anyone should rely on.
fn fake_id(parts: &[&[u8]]) -> String {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x8422_2325_cbf2_9ce4;
    for part in parts {
        for byte in *part {
            a = (a ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
            b = (b ^ u64::from(*byte))
                .wrapping_mul(0x0000_0100_0000_01b3)
                .rotate_left(7);
        }
        // A separator, so ("ab", "c") and ("a", "bc") differ.
        a = (a ^ 0xff).wrapping_mul(0x0000_0100_0000_01b3);
        b = (b ^ 0xff)
            .wrapping_mul(0x0000_0100_0000_01b3)
            .rotate_left(7);
    }
    format!("{a:016x}{b:016x}")
}

#[derive(Debug, Clone, Default)]
struct MemCommit {
    parents: Vec<String>,
    files: BTreeMap<String, String>,
}

/// The objects and refs of one in-memory repository.
#[derive(Debug, Clone, Default)]
struct MemState {
    commits: BTreeMap<String, MemCommit>,
    blobs: BTreeMap<String, Vec<u8>>,
    refs: BTreeMap<String, String>,
}

impl MemState {
    fn ancestor(&self, ancestor: &str, of: &str) -> Result<bool, StoreError> {
        let mut stack = vec![of.to_string()];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(id) = stack.pop() {
            if id == ancestor {
                return Ok(true);
            }
            if !seen.insert(id.clone()) {
                continue;
            }
            let commit = self
                .commits
                .get(&id)
                .ok_or_else(|| StoreError::Missing(format!("commit {id}")))?;
            stack.extend(commit.parents.iter().cloned());
        }
        Ok(false)
    }

    fn commit_add(
        &mut self,
        name: &str,
        expect: Option<&String>,
        extra_parents: &[String],
        add: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<String, StoreError> {
        if self.refs.get(name) != expect {
            return Err(StoreError::Moved);
        }
        let mut files = match expect {
            Some(tip) => self
                .commits
                .get(tip)
                .ok_or_else(|| StoreError::Missing(format!("commit {tip}")))?
                .files
                .clone(),
            None => BTreeMap::new(),
        };
        for (path, bytes) in add {
            let blob = fake_id(&[bytes]);
            if files.get(path).is_some_and(|have| *have != blob) {
                return Err(StoreError::Conflict(path.clone()));
            }
            files.insert(path.clone(), blob.clone());
            self.blobs.insert(blob, bytes.clone());
        }
        let mut parents: Vec<String> = expect.cloned().into_iter().collect();
        parents.extend(extra_parents.iter().cloned());
        let mut parts: Vec<Vec<u8>> = vec![message.as_bytes().to_vec()];
        parts.extend(parents.iter().map(|p| p.as_bytes().to_vec()));
        for (path, blob) in &files {
            parts.push(path.as_bytes().to_vec());
            parts.push(blob.as_bytes().to_vec());
        }
        let part_refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
        let id = fake_id(&part_refs);
        self.commits
            .insert(id.clone(), MemCommit { parents, files });
        self.refs.insert(name.to_string(), id.clone());
        Ok(id)
    }

    fn take_objects(&mut self, from: &MemState) {
        for (id, commit) in &from.commits {
            self.commits
                .entry(id.clone())
                .or_insert_with(|| commit.clone());
        }
        for (id, bytes) in &from.blobs {
            self.blobs
                .entry(id.clone())
                .or_insert_with(|| bytes.clone());
        }
    }
}

/// A remote that two in-memory repositories can share: a server with the same refs and objects.
#[derive(Debug, Clone, Default)]
pub struct MemServer {
    state: Arc<Mutex<MemState>>,
}

impl MemServer {
    #[must_use]
    pub fn new() -> Self {
        MemServer::default()
    }

    /// Another client got there first: adds files to a shard ref on the server.
    ///
    /// # Errors
    ///
    /// What the in-memory repository says.
    pub fn advance(&self, name: &str, add: &[(String, Vec<u8>)]) -> Result<CommitId, StoreError> {
        let mut state = held(&self.state);
        let tip = state.refs.get(name).cloned();
        state.commit_add(name, tip.as_ref(), &[], add, "another client")
    }

    /// The tip of a ref on the server.
    #[must_use]
    pub fn tip(&self, name: &str) -> Option<CommitId> {
        held(&self.state).refs.get(name).cloned()
    }

    /// The paths of the tree at a ref on the server.
    #[must_use]
    pub fn paths(&self, name: &str) -> Vec<String> {
        let state = held(&self.state);
        state
            .refs
            .get(name)
            .and_then(|tip| state.commits.get(tip))
            .map(|c| c.files.keys().cloned().collect())
            .unwrap_or_default()
    }
}

/// Files to add to a ref: path and bytes.
type Files = Vec<(String, Vec<u8>)>;

/// An in-memory [`ShardRepo`] for the tests of the store: objects and refs in maps, ids made by a
/// stand-in hash, one optional remote (a [`MemServer`]). It can be made to lose a race on purpose.
#[derive(Debug, Default)]
pub struct MemRepo {
    state: MemState,
    server: Option<MemServer>,
    /// Files another writer adds to a ref just before this repository's next commit to it.
    interfere: Vec<(String, Files)>,
    /// Files another client pushes to the server just before this repository's next push.
    push_race: Vec<(String, Files)>,
    /// How many commits were written.
    pub commits_made: usize,
}

impl MemRepo {
    #[must_use]
    pub fn new() -> Self {
        MemRepo::default()
    }

    /// A repository whose remote (any name) is `server`.
    #[must_use]
    pub fn with_remote(server: &MemServer) -> Self {
        MemRepo {
            server: Some(server.clone()),
            ..MemRepo::default()
        }
    }

    /// Before the next commit to `name`, another writer adds `files` to it: that commit loses the
    /// race ([`StoreError::Moved`]) and must be tried again.
    pub fn interfere_once(&mut self, name: &str, files: Vec<(String, Vec<u8>)>) {
        self.interfere.push((name.to_string(), files));
    }

    /// Before the next push, another client pushes `files` to `name` on the server: the push is
    /// refused and must be tried again after a fetch.
    pub fn race_on_push(&mut self, name: &str, files: Vec<(String, Vec<u8>)>) {
        self.push_race.push((name.to_string(), files));
    }

    /// The paths of the tree at a local ref.
    #[must_use]
    pub fn paths(&self, name: &str) -> Vec<String> {
        self.state
            .refs
            .get(name)
            .and_then(|tip| self.state.commits.get(tip))
            .map(|c| c.files.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// How many parents the commit at a ref has.
    #[must_use]
    pub fn parents_of_tip(&self, name: &str) -> usize {
        self.state
            .refs
            .get(name)
            .and_then(|tip| self.state.commits.get(tip))
            .map_or(0, |c| c.parents.len())
    }

    fn remote(&self) -> Result<&MemServer, StoreError> {
        self.server
            .as_ref()
            .ok_or_else(|| StoreError::Backend(String::from("no such remote")))
    }
}

impl ShardRepo for MemRepo {
    fn ref_tip(&self, name: &str) -> Result<Option<CommitId>, StoreError> {
        Ok(self.state.refs.get(name).cloned())
    }

    fn list_refs(&self, prefix: &str) -> Result<Vec<(String, CommitId)>, StoreError> {
        Ok(self
            .state
            .refs
            .iter()
            .filter(|(name, _)| name.starts_with(prefix))
            .map(|(name, tip)| (name.clone(), tip.clone()))
            .collect())
    }

    fn list(&self, commit: &CommitId) -> Result<Vec<FileEntry>, StoreError> {
        let c = self
            .state
            .commits
            .get(commit)
            .ok_or_else(|| StoreError::Missing(format!("commit {commit}")))?;
        Ok(c.files
            .iter()
            .map(|(path, blob)| FileEntry {
                path: path.clone(),
                blob: blob.clone(),
            })
            .collect())
    }

    fn read_blobs(&self, blobs: &[String]) -> Result<Vec<Vec<u8>>, StoreError> {
        blobs
            .iter()
            .map(|id| {
                self.state
                    .blobs
                    .get(id)
                    .cloned()
                    .ok_or_else(|| StoreError::Missing(format!("blob {id}")))
            })
            .collect()
    }

    fn is_ancestor(&self, ancestor: &CommitId, of: &CommitId) -> Result<bool, StoreError> {
        self.state.ancestor(ancestor, of)
    }

    fn commit_add(
        &mut self,
        name: &str,
        expect: Option<&CommitId>,
        extra_parents: &[CommitId],
        add: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<CommitId, StoreError> {
        if let Some(at) = self.interfere.iter().position(|(n, _)| n == name) {
            let (_, files) = self.interfere.remove(at);
            let tip = self.state.refs.get(name).cloned();
            self.state
                .commit_add(name, tip.as_ref(), &[], &files, "another writer")?;
        }
        let id = self
            .state
            .commit_add(name, expect, extra_parents, add, message)?;
        self.commits_made += 1;
        Ok(id)
    }

    fn set_ref(
        &mut self,
        name: &str,
        expect: Option<&CommitId>,
        to: &CommitId,
    ) -> Result<(), StoreError> {
        if !self.state.commits.contains_key(to) {
            return Err(StoreError::Missing(format!("commit {to}")));
        }
        if self.state.refs.get(name) != expect {
            return Err(StoreError::Moved);
        }
        self.state.refs.insert(name.to_string(), to.clone());
        Ok(())
    }

    fn fetch(&mut self, _remote: &str) -> Result<Vec<(String, CommitId)>, StoreError> {
        let server = self.remote()?.clone();
        let theirs = held(&server.state).clone();
        self.state.take_objects(&theirs);
        Ok(theirs
            .refs
            .iter()
            .filter(|(name, _)| name.starts_with("refs/azlin/"))
            .map(|(name, tip)| (name.clone(), tip.clone()))
            .collect())
    }

    fn push(&mut self, _remote: &str, refs: &[String]) -> Result<Vec<String>, StoreError> {
        let server = self.remote()?.clone();
        if !self.push_race.is_empty() {
            let (name, files) = self.push_race.remove(0);
            server.advance(&name, &files)?;
        }
        let mut theirs = held(&server.state);
        theirs.take_objects(&self.state);
        let mut refused = Vec::new();
        for name in refs {
            let Some(mine) = self.state.refs.get(name) else {
                continue;
            };
            let fast_forward = match theirs.refs.get(name) {
                None => true,
                Some(tip) => theirs.ancestor(tip, mine)?,
            };
            if fast_forward {
                theirs.refs.insert(name.clone(), mine.clone());
            } else {
                refused.push(name.clone());
            }
        }
        Ok(refused)
    }
}
