//! The copy of a repository's issues and pull requests, read from the refs of its folder through
//! the user's own git. [`GitCopy`] is the [`crate::place::CopyOpener`] of an app that starts
//! programs; a device that cannot has none, and its places do not offer the copy.

use std::sync::Arc;

use azul_forge::{
    cli::Spawner,
    connect::forge_of_known_host,
    drain::DrainContext,
    error::ForgeError,
    gitrepo::GitRepo,
    hasher::CryptoHasher,
    model::ForgeKind,
    offline::OfflineProvider,
    provider::RepoPath,
    remote_url::RemoteRef,
    store::ShardStore,
};

use crate::place::{CopyOpener, OpenedCopy};

/// Reads the copy through `git` in the folder of the repository.
pub struct GitCopy {
    spawner: Arc<dyn Spawner>,
}

impl GitCopy {
    /// A reader that starts git with `spawner`.
    #[must_use]
    pub fn new(spawner: Arc<dyn Spawner>) -> GitCopy {
        GitCopy { spawner }
    }
}

impl std::fmt::Debug for GitCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitCopy").finish_non_exhaustive()
    }
}

impl CopyOpener for GitCopy {
    fn open(&self, remote: &RemoteRef, folder: &str, forge: Option<ForgeKind>) -> Result<OpenedCopy, ForgeError> {
        let Some(forge) = forge.or_else(|| forge_of_known_host(&remote.host)) else {
            return Err(ForgeError::Limit(String::from("this host is of no kind the copy knows")));
        };
        let context = DrainContext::new(forge, &remote.host, RepoPath::new(&remote.owner(), remote.name()));
        let copy = GitRepo::open(folder, Arc::clone(&self.spawner))
            .map_err(|error| ForgeError::Store(format!("the copy cannot be read: {error}")))?;
        let store = ShardStore::new(copy);
        let provider = OfflineProvider::load(&store, &CryptoHasher, &context)
            .map_err(|error| ForgeError::Store(format!("the copy cannot be read: {error}")))?;
        let drained_ms = provider.drained_ms();
        Ok(OpenedCopy {
            provider: Box::new(provider),
            drained_ms,
        })
    }
}

#[cfg(test)]
#[path = "copy_test.rs"]
mod copy_test;
