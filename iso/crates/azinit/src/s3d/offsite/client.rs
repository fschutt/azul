//! The client of the off-site copy: it seals what leaves, and opens what comes back.
//!
//! The key that seals the metadata of the copy is here and never leaves the store. The login of the
//! target is not here on a server: the program beside the store has it ([`super::program`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use azlin_proto::node_toml::OffsiteToml;
use azlin_proto::units::ByteSize;
use bytes::Bytes;

use super::dav::{base_of, Capabilities, Dav, DavError, Limits, Moved, Over, Placed};
use super::way::Way;
use super::{layout, seal, BodyStream};
use crate::s3d::node_rows::talk::Opens;

/// Whoever speaks with the target.
enum Whom {
    /// This process: azctl, and a server of the local test cluster.
    Here(Dav),
    /// The program that init started beside the store.
    There(Way),
}

/// The files of the copy below one directory: the root of the target, or a group's ([`DavClient::at`]).
pub struct DavClient {
    whom: Whom,
    /// The base URL of the target with this directory, ending in `/`.
    base: String,
    /// The probe passed: the target speaks WebDAV class 1 and the base exists. A conflict (409)
    /// clears it, since the base may be gone.
    ready: AtomicBool,
    /// What the last probe found.
    caps: Mutex<Option<Capabilities>>,
    /// `[offsite] key`: the copy's metadata is sealed under it (M28, [`seal`]).
    seal: Option<[u8; 32]>,
    /// `[offsite] read_plain`: whether a plain metadata file is read with a key.
    plain: seal::PlainFiles,
    /// The time limits: [`Limits::SERVICE`] but in a test.
    pub(super) limits: Limits,
}

impl DavClient {
    /// A client that speaks with the target itself, with the login in `cfg`.
    ///
    /// # Errors
    /// No URL is set, it carries a user or a password (they have fields of their own), or credentials
    /// would travel over plain http to another machine.
    pub fn new(cfg: &OffsiteToml, http: reqwest::Client) -> Result<DavClient, String> {
        DavClient::over(cfg, Whom::Here(Dav::new(cfg, http)?))
    }

    /// A client that asks the program beside the store. `opens` makes the connection of one order, and
    /// `cfg` has no login.
    ///
    /// # Errors
    /// As [`DavClient::new`].
    pub fn beside(cfg: &OffsiteToml, opens: Arc<dyn Opens>) -> Result<DavClient, String> {
        DavClient::over(cfg, Whom::There(Way::new(opens, Limits::SERVICE)))
    }

    fn over(cfg: &OffsiteToml, whom: Whom) -> Result<DavClient, String> {
        Ok(DavClient {
            whom,
            base: base_of(cfg)?,
            ready: AtomicBool::new(false),
            caps: Mutex::new(None),
            seal: seal::key_of(cfg)?,
            plain: seal::PlainFiles::of(cfg),
            limits: Limits::SERVICE,
        })
    }

    /// The same client with every time limit divided by `div` (F4: a test on a real clock).
    #[cfg(test)]
    pub(super) fn with_limits_div(mut self, div: u32) -> DavClient {
        self.limits = Limits { div };
        self.whom = match self.whom {
            Whom::Here(dav) => Whom::Here(dav.with_limits_div(div)),
            Whom::There(way) => Whom::There(way.with_limits(self.limits)),
        };
        self
    }

    /// The base URL, for the status (it carries no credentials).
    pub fn target(&self) -> &str {
        &self.base
    }

    /// The same target with `dir` (ending in `/`, or empty) as the base: one group's directory, whose
    /// layout is the root's. Makes nothing on the server: its own probe ([`DavClient::ready`]) makes
    /// the directory when the copier first writes there.
    pub fn at(&self, dir: &str) -> DavClient {
        DavClient {
            whom: match &self.whom {
                Whom::Here(dav) => Whom::Here(dav.at(dir)),
                Whom::There(way) => Whom::There(way.at(dir)),
            },
            base: format!("{}{dir}", self.base),
            ready: AtomicBool::new(false),
            caps: Mutex::new(None),
            seal: self.seal,
            plain: self.plain,
            limits: self.limits,
        }
    }

    /// The key the copy's metadata is sealed under, when node.toml names one.
    pub fn seal_key(&self) -> Option<&[u8; 32]> {
        self.seal.as_ref()
    }

    /// What a plain metadata file of the copy is to this client ([`seal::PlainFiles`]).
    pub fn plain_files(&self) -> seal::PlainFiles {
        self.plain
    }

    /// Puts a metadata file (a sidecar, the cursor) whole or not at all: to a part first, moved into
    /// place once it is there, so a reader never finds it torn. Sealed for its final `path` when there
    /// is a key.
    pub async fn put_meta(&self, path: &str, plain: &[u8]) -> Result<(), DavError> {
        let bytes = match &self.seal {
            Some(k) => seal::seal(k, path, plain),
            None => plain.to_vec(),
        };
        let part = layout::part_of(path);
        self.put_bytes(&part, Bytes::from(bytes)).await?;
        self.rename(&part, path).await.map(|_| ())
    }

    /// Reads a metadata file: opened when sealed, as it is when written before the key. None
    /// when the copy does not have it.
    pub async fn get_meta(&self, path: &str, max: ByteSize) -> Result<Option<Bytes>, DavError> {
        let room = ByteSize::new(seal::sealed_len(max.get()));
        let Some(data) = self.get(path, None, room).await? else {
            return Ok(None);
        };
        seal::open(self.seal.as_ref(), path, &data, self.plain)
            .map(|b| Some(Bytes::from(b)))
            .map_err(|e| match e {
                seal::SealError::Damaged(m) | seal::SealError::Plain(m) => DavError::Damaged(m),
                seal::SealError::NoKey(m) | seal::SealError::OtherKey(m) => DavError::Sealed(m),
            })
    }

    /// `result`, and after a 409 the next [`DavClient::ready`] probes again: a directory that was
    /// there is gone.
    fn seen<T>(&self, result: Result<T, DavError>) -> Result<T, DavError> {
        if let Err(DavError::Status { status: 409, .. }) = &result {
            self.ready.store(false, Ordering::Release);
        }
        result
    }

    /// What the target is ([`Dav::probe`]), and its base collection, made when it is not there yet.
    pub async fn probe(&self) -> Result<Capabilities, DavError> {
        match &self.whom {
            Whom::Here(dav) => dav.probe().await,
            Whom::There(way) => way.probe().await,
        }
    }

    /// [`DavClient::probe`] once: the copier, a restore and `backup export --offsite` call it
    /// before they use the target, and again after a conflict.
    pub async fn ready(&self) -> Result<(), DavError> {
        if self.ready.load(Ordering::Acquire) {
            return Ok(());
        }
        let caps = self.probe().await?;
        *self.caps.lock().unwrap_or_else(|p| p.into_inner()) = Some(caps);
        self.ready.store(true, Ordering::Release);
        Ok(())
    }

    /// What the last probe found; none before one passed.
    pub fn capabilities(&self) -> Option<Capabilities> {
        self.caps.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Makes one collection; one that exists already is fine. The program beside the store makes them
    /// by itself.
    #[cfg(test)]
    pub async fn mkcol(&self, dir: &str) -> Result<(), DavError> {
        match &self.whom {
            Whom::Here(dav) => self.seen(dav.mkcol(dir).await),
            Whom::There(_) => Err(DavError::Unusable("is behind a program".to_string())),
        }
    }

    /// Stores bytes held in memory at `path`.
    pub async fn put_bytes(&self, path: &str, bytes: Bytes) -> Result<(), DavError> {
        self.seen(match &self.whom {
            Whom::Here(dav) => dav.put_bytes(path, bytes).await,
            Whom::There(way) => {
                let size = ByteSize::of_len(bytes.len());
                let body = futures::stream::once(async move { Ok(bytes) });
                way.put(path, Box::pin(body), size).await
            }
        })
    }

    /// Streams `size` bytes to `path`.
    pub async fn put_stream(
        &self,
        path: &str,
        body: BodyStream,
        size: ByteSize,
    ) -> Result<(), DavError> {
        self.seen(match &self.whom {
            Whom::Here(dav) => dav.put_stream(path, body, size).await,
            Whom::There(way) => way.put(path, body, size).await,
        })
    }

    /// Whether the target answers a listing of the base: a request it refuses then is refused
    /// for itself (a file size limit, a path rule), not because the target is away.
    pub async fn answers(&self) -> bool {
        self.list("").await.is_ok()
    }

    /// The file at `path`, or bytes `a..=b` of it; None when it is not there. More than `max`
    /// bytes is an error.
    pub async fn get(
        &self,
        path: &str,
        range: Option<(u64, u64)>,
        max: ByteSize,
    ) -> Result<Option<Bytes>, DavError> {
        match &self.whom {
            Whom::Here(dav) => dav.get(path, range, max).await,
            Whom::There(way) => way.get(path, range, max).await,
        }
    }

    /// The file at `path` (`size` bytes) as a stream, for a restore; None when it is not there.
    /// It ends with an error once no byte came for a while.
    pub async fn get_stream(
        &self,
        path: &str,
        size: ByteSize,
    ) -> Result<Option<BodyStream>, DavError> {
        match &self.whom {
            Whom::Here(dav) => dav.get_stream(path, size).await,
            Whom::There(way) => way.get_stream(path, size).await,
        }
    }

    /// Moves the file at `from` to `to`: an upload made under a temporary name takes its place only
    /// once it is whole. It replaces what `to` held. The program beside the store does so too, but leaves
    /// a version that is there already ([`Placed::ThereAlready`]), and refuses it for a snapshot.
    pub async fn rename(&self, from: &str, to: &str) -> Result<Placed, DavError> {
        self.seen(match &self.whom {
            Whom::Here(dav) => match dav.rename(from, to, Over::Replace).await {
                Ok(Moved::Done | Moved::NameTaken) => Ok(Placed::Now),
                Err(e) => Err(e),
            },
            Whom::There(way) => way.rename(from, to).await,
        })
    }

    /// Deletes the file at `path`; one that is not there is fine. [`DavError::Later`] when as many
    /// files left the copy lately as may.
    pub async fn delete(&self, path: &str) -> Result<(), DavError> {
        match &self.whom {
            Whom::Here(dav) => dav.delete(path).await,
            Whom::There(way) => way.delete(path).await,
        }
    }

    /// The names in the collection `dir` (ending in `/`), without the collection itself; a
    /// collection that is not there is empty.
    pub async fn list(&self, dir: &str) -> Result<Vec<String>, DavError> {
        match &self.whom {
            Whom::Here(dav) => dav.list(dir).await,
            Whom::There(way) => way.list(dir).await,
        }
    }
}
