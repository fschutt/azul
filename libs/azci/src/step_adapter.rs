//! The step cache of the runner: the library `cache_step` over the cache folder of this machine, signed with the node key of this
//! machine, and believed for the key of this machine and the keys of the members of its network.
//!
//! `step_plan` asks through the trait `Cache`; this is the one that has a store behind it. The restores of a job keep their
//! records here, and a save reads the record of its name.

use std::{collections::BTreeMap, path::Path};

use azul_crypto::sig::VerifyKeys;

use crate::{
    cache_step::{self, ChainStepStore, ListTrust, NodeSigner, Record, StepSigner},
    cache_trust,
    file_worker::Worker,
    step_plan::{Cache, Outcome, Run, StepSpec},
};

/// The verify keys of the members of the network of this machine; the list of a machine outside every network is empty.
#[cfg(feature = "mesh")]
fn member_keys() -> Vec<VerifyKeys> {
    crate::mesh::net::util::Home::open().ok().and_then(|home| crate::mesh::net::members::member_verify_keys(&home).ok()).unwrap_or_default()
}

#[cfg(not(feature = "mesh"))]
fn member_keys() -> Vec<VerifyKeys> {
    Vec::new()
}

/// The step cache of a machine: its store, the keys it believes, the key it signs with, and the records of the restores of this job.
pub struct Adapter {
    /// Who lays the restored files and reads the ones to keep.
    worker: Result<Worker, String>,
    store: ChainStepStore,
    trust: ListTrust,
    signer: Option<NodeSigner>,
    records: BTreeMap<String, Record>,
}

impl Adapter {
    /// The step cache in `cache_dir`, signed with the key at `key_path`, believed for that key and the keys of `members`.
    pub fn open(worker: Result<Worker, String>, cache_dir: &Path, key_path: Option<&Path>, members: Vec<VerifyKeys>) -> Result<Adapter, String> {
        let signing = match key_path {
            Some(path) => cache_trust::load_signing(path)?,
            None => None,
        };
        Adapter::open_with(worker, cache_dir, signing.map(NodeSigner::new), members)
    }

    /// The step cache in `cache_dir`, signed by `signer` (a key file or the signer process), believed for its keys and the keys of `members`.
    pub fn open_with(worker: Result<Worker, String>, cache_dir: &Path, signer: Option<NodeSigner>, members: Vec<VerifyKeys>) -> Result<Adapter, String> {
        let own = match &signer {
            Some(signer) => Some(signer.verify_keys()?),
            None => None,
        };
        Ok(Adapter {
            worker,
            store: ChainStepStore::open(cache_dir, Vec::new()),
            trust: ListTrust::from_keys(own, members),
            signer,
            records: BTreeMap::new(),
        })
    }

    /// The step cache of this machine: the cache folder of the compile cache, the node key, the members of the network.
    pub fn open_default(worker: Result<Worker, String>) -> Result<Adapter, String> {
        let get = |name: &str| std::env::var(name).ok();
        let cache_dir = crate::rustc_cache::cache_dir_in(&get)?;
        // the signer process when AZCI_CACHE_SIGNER_SOCKET is set, else the key file of this machine
        Adapter::open_with(worker, &cache_dir, NodeSigner::from_env(&get)?, member_keys())
    }
}

impl Cache for Adapter {
    fn restore(&mut self, step: &StepSpec, run: &Run, into: &Path) -> Outcome {
        let got = cache_step::restore(&self.worker, step, run, &self.store, &self.trust, into);
        self.records.insert(step.name.clone(), got.record);
        Outcome { hit: got.hit, key: got.key, scope: got.scope, reason: got.reason, line: got.line }
    }

    fn would_restore(&mut self, step: &StepSpec, run: &Run) -> (bool, String) {
        cache_step::would_restore(&self.worker, step, run, &self.store, &self.trust)
    }

    fn save(&mut self, name: &str, run: &Run) -> Result<(bool, String), String> {
        let record = self.records.get(name).ok_or_else(|| format!("the restore of {name} belongs to another job"))?;
        let report = cache_step::save(&self.worker, record, run, &self.store, self.signer.as_ref().map(|s| s as &dyn StepSigner))?;
        Ok((report.saved, report.line))
    }
}

#[cfg(test)]
#[path = "step_adapter_test.rs"]
mod tests;
