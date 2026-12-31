//! The network side of a workflow run: the list of the files of a run with their digests, the files of one job, and the thread that asks
//! every member how it is.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    file_worker::Worker,
    ci_ask,
    ci_remote::{Facts, Member, Parts},
    fsio,
    job::Store,
    plan::{self, NodeReport},
    workflow::{Arch, Os},
};

use super::{
    blobs::{self, Entry, Manifest},
    client::{self, Caller, Target},
    endpoint::{self, Lan},
    keys, members,
    members::Role,
    util::Home,
};

/// The pause between two questions to a member that answers.
const ASK_EVERY: Duration = Duration::from_secs(5);
/// How long a start waits for the first answers. A member that answers later takes jobs from then on.
/// Must exceed `CONNECT_TIMEOUT` so unreachable peers report the real timeout instead of the initial placeholder.
const FIRST_ANSWERS: Duration = super::limits::CONNECT_TIMEOUT.saturating_add(Duration::from_secs(1));
/// The most bytes of the list of files.
const MOST_INDEX_BYTES: usize = 128 << 20;

/// Writes the list of the files `names` below `src`, with the digest of each.
pub fn write_index(worker: Worker, src: &Path, names: &[String], to: &Path) -> Result<(), String> {
    let (manifest, _) = blobs::build_manifest(worker, src, names)?;
    fsio::write_whole(to, manifest.to_bytes())
}

/// The files of a job: the ones of the checkout as the list has them, and the artifacts below [`ci_ask::GIVEN`].
pub fn files_of(parts: &Parts) -> Result<(Manifest, HashMap<String, PathBuf>), String> {
    let mut manifest = Manifest::parse(&fsio::read_capped(&parts.index, MOST_INDEX_BYTES)?)?;
    let mut paths: HashMap<String, PathBuf> = manifest.entries.iter().filter(|e| e.link.is_none()).map(|e| (e.id.clone(), parts.src.join(&e.path))).collect();
    for (number, dir) in parts.given.iter().enumerate() {
        for row in ci_ask::rows_of(dir, super::limits::MAX_TREE_FILES)? {
            let from = dir.join(&row.path);
            #[cfg(unix)]
            let exec = std::fs::metadata(&from).is_ok_and(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0);
            #[cfg(not(unix))]
            let exec = false;
            paths.entry(row.digest.clone()).or_insert(from);
            manifest.entries.push(Entry { path: format!("{}/{number}/{}", ci_ask::GIVEN, row.path), id: row.digest, size: row.bytes, exec, link: None });
        }
    }
    // the same checks the other machine makes, before anything is sent
    let manifest = Manifest::parse(&manifest.to_bytes())?;
    Ok((manifest, paths))
}

/// What a pong says of workflow jobs. An answer without the part is an azci that takes none.
pub fn facts_of(pong: &Value) -> Facts {
    let ci = &pong["ci"];
    Facts {
        seen: Some(Instant::now()),
        silent: String::new(),
        protocol: ci["v"].as_u64().unwrap_or(0),
        engine: ci["engine"].as_str().unwrap_or("").chars().take(200).collect(),
        slots: ci["slots"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0).min(crate::ci_box::MOST_SLOTS),
        closed: ci["closed"].as_str().unwrap_or("").chars().take(200).collect(),
        takes: crate::rights::Takes::of(&pong["rights"]),
        load: ci["load"].as_f64().filter(|load| load.is_finite() && *load >= 0.0).unwrap_or(0.0),
        busy: [&ci["busy"], &pong["jobs"]].iter().filter_map(|n| usize::try_from(n.as_u64()?).ok()).fold(0, usize::saturating_add),
        report: Some(report_of(pong)),
    }
}

/// What the machine is. The tools that it holds are not in a pong.
fn report_of(pong: &Value) -> NodeReport {
    let word = |value: &Value| value.as_str().unwrap_or("").to_string();
    let os = plan::os_of(&word(&pong["os"])).unwrap_or(Os::Unknown);
    let cores = pong["cores"].as_u64().unwrap_or(1).clamp(1, 4096) as u32;
    let mut report = NodeReport::new("", os, plan::arch_of(&word(&pong["arch"])).unwrap_or(Arch::Unknown), cores);
    report.memory_mb = pong["ci"]["memory_mb"].as_u64().unwrap_or(0);
    report.emulators = super::cli::emulators_of(pong);
    report.full = word(&pong["full"]).chars().take(200).collect();
    report.kvm = pong["kvm"].as_bool().unwrap_or(false);
    report.kvm_why = word(&pong["kvm_why"]).chars().take(200).collect();
    report.native_linux = crate::native_linux::names_of_facts(&word(&pong["ci"]["native_linux"]));
    report
}

/// The part of a pong that [`facts_of`] reads. `busy` is the number of workflow jobs that run for others.
pub fn pong_part(store: Option<&Store>, slots: usize, busy: usize) -> Value {
    let closed = match store.map_or(Ok(()), crate::ci_box::ready) {
        Err(why) => why,
        Ok(()) if busy >= slots => format!("it runs {busy} jobs already"),
        Ok(()) => String::new(),
    };
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    serde_json::json!({
        "v": ci_ask::PROTOCOL, "engine": crate::ci_cache::engine_mark(), "slots": slots, "busy": busy, "closed": closed,
        "load": crate::system::load_average().unwrap_or(0.0) / cores as f64, "memory_mb": plan::memory_mb(),
        "native_linux": crate::native_linux::names_here().into_iter().collect::<Vec<_>>().join(","),
    })
}

/// The members of the network, asked again and again while the run goes on.
pub struct Fleet {
    pub members: Vec<Member>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Fleet {
    /// Asks every other member, and returns when each has answered or a few seconds are over. A machine in no network has no members.
    pub fn start(store: &Store) -> Result<Fleet, String> {
        // the watcher starts runs without a person: no keyring asks then
        Fleet::ask(store, if std::io::IsTerminal::is_terminal(&std::io::stdin()) { Home::open()? } else { Home::open_quietly()? })
    }

    /// [`Fleet::start`] for a command that only shows something: the keyring never asks.
    pub fn look(store: &Store) -> Result<Fleet, String> {
        match super::rights::home_in_network().map_err(|why| why.to_string())? {
            Some(home) => Fleet::ask(store, home),
            None => Ok(Fleet { members: Vec::new(), stop: Arc::new(AtomicBool::new(false)), thread: None }),
        }
    }

    fn ask(store: &Store, home: Home) -> Result<Fleet, String> {
        let stop = Arc::new(AtomicBool::new(false));
        if members::load(&home)?.is_none() {
            return Ok(Fleet { members: Vec::new(), stop, thread: None });
        }
        let identity = keys::load_or_create(&home)?;
        let mut targets = client::targets(&home, &identity.id())?;
        targets.retain(|target| matches!(target.role, Role::Founder | Role::Member));
        let members: Vec<Member> = targets.iter().map(|t| Member::new(&t.name)).collect();
        if members.is_empty() {
            return Ok(Fleet { members, stop, thread: None });
        }
        let relay = crate::mesh::settings::load(store).relay;
        let pairs: Vec<(Target, Member)> = targets.into_iter().zip(members.iter().cloned()).collect();
        let ending = stop.clone();
        let thread = std::thread::Builder::new()
            .name("ci-fleet".to_string())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() else { return };
                runtime.block_on(async {
                    let bound = match endpoint::bind(&identity, relay.as_deref(), Lan::Look).await {
                        Ok(bound) => bound,
                        Err(why) => return pairs.iter().for_each(|(_, member)| member.silent(why.clone())),
                    };
                    let caller = match Caller::new(&bound.endpoint, &home, &identity) {
                        Ok(caller) => caller,
                        Err(why) => return pairs.iter().for_each(|(_, member)| member.silent(why.clone())),
                    };
                    let asking: Vec<_> = pairs.into_iter().map(|(target, member)| tokio::spawn(ask_always(caller.clone(), target, member))).collect();
                    while !ending.load(Ordering::Relaxed) {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    asking.iter().for_each(tokio::task::JoinHandle::abort);
                    bound.endpoint.close().await;
                });
            })
            .map_err(|e| format!("asking the other machines: {e}"))?;
        let began = Instant::now();
        while began.elapsed() < FIRST_ANSWERS && members.iter().any(|m| m.now().seen.is_none()) {
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(Fleet { members, stop, thread: Some(thread) })
    }
}

impl Drop for Fleet {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Asks one member every few seconds, over one connection for as long as it holds.
async fn ask_always(caller: Caller, target: Target, member: Member) {
    loop {
        match caller.call(&target).await {
            Err(none) => member.silent(none.to_string()),
            Ok(link) => while !link.is_due() {
                match caller.ping(&link).await {
                    Ok(pong) => {
                        // which secrets it may see stands in the settings that this machine holds: the newest ones, before a job goes there
                        // drop: only a line to print; settings that did not come leave the ones that are here
                        let _ = caller.sync(&link, &pong).await;
                        member.set(facts_of(&pong.about));
                    }
                    Err(why) => {
                        member.silent(why);
                        link.close();
                        break;
                    }
                }
                tokio::time::sleep(ASK_EVERY).await;
            },
        }
        tokio::time::sleep(ASK_EVERY).await;
    }
}

#[cfg(test)]
#[path = "ci_net_test.rs"]
mod tests;
