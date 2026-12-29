//! Where the approvals of repositories are kept, and who signs them.
//!
//! In a network they stand in the signed settings of the machines (`rights.rs`): the holder of the owner key signs them, every machine gets them, and a
//! machine that joins has them with the list. On a machine in no network its own key signs them, in a file of the same kind:
//!
//! ```text
//! approvals.json     {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}   (domain azci-approvals-v1)
//! body               {"v":1,"machine":"<id>","epoch":N,"repositories":[..]}
//! approvals.floor    N, the highest number that this machine has signed
//! ```
//!
//! A repository without an address is known on one machine only, so its approval is always in that file. For any other one the file does not count any
//! more once the machine is in a network. Whoever is not the owner and not this machine signs nothing: the key of an agent or of a runner is not asked for,
//! and its signature does not verify.

use std::path::Path;

use serde_json::{json, Value};

use crate::{
    approval::{Approval, Holds, Shut},
    fsio::{lock_file_for, read_capped, write_private},
    job::Store,
    own_sources::Private,
    refusal::Fault,
};

use super::{
    keys::{self, DOMAIN_APPROVALS, MAX_SIG_BYTES},
    members::{self, Role},
    rights::{self, Part},
    rights_net,
    util::{hex, unhex, Home},
};

const MAX_FILE_BYTES: usize = 1 << 20;
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether a repository has an address or is a folder of this machine.
fn is_folder(repository: &str) -> bool {
    Path::new(repository).is_absolute()
}

/// Whether the approvals of the network count for a repository on this machine.
fn is_of_the_network(home: &Home, repository: &str) -> Result<bool, Fault> {
    Ok(!is_folder(repository) && (home.network_file().exists() || rights::has_rest(home)?))
}

/// Where an approval of the repository holds that is given now.
pub fn holds(repository: &str) -> Result<Holds, String> {
    let home = Home::without_keyring(Home::dir_in(&|name| std::env::var(name).ok())?);
    Ok(if is_of_the_network(&home, repository)? { Holds::Network } else { Holds::Here })
}

/// What was approved for the repository, as it counts on this machine; `None`: nothing.
pub fn find(repository: &str) -> Result<Option<Approval>, Shut> {
    let dir = Home::dir_in(&|name| std::env::var(name).ok()).map_err(|why| Shut::Record { fault: Fault::System(why) })?;
    find_at(&Home::without_keyring(dir), &Home::open_quietly, repository)
}

/// The one reader of approvals: [`find`] is this one too. The service of the network has its home open already and gives it here, so it can never let a job
/// in for which the process that runs the job finds no approval. `with_key` opens the home with the key of this machine: it is asked for only when this
/// machine signed the approval itself.
pub fn find_at(home: &Home, with_key: &dyn Fn() -> Result<Home, String>, repository: &str) -> Result<Option<Approval>, Shut> {
    let shut = |fault: Fault| Shut::Record { fault };
    // in a checkout a job writes: it could put the record and the number of before back together
    if home.dir.exists() && Private::of(&home.dir).store(&home.dir).is_err() {
        return Err(shut(Fault::System(format!("{} is in a checkout, or a link in one leads there", home.dir.display()))));
    }
    // a machine that approved nothing is not asked for its key
    if is_of_the_network(home, repository).map_err(shut)? || (!home.approvals_file().exists() && !home.approvals_floor_file().exists()) {
        return read_in(home, repository);
    }
    read_in(&with_key().map_err(|why| shut(Fault::System(why)))?, repository)
}

fn read_in(home: &Home, repository: &str) -> Result<Option<Approval>, Shut> {
    let found = if is_of_the_network(home, repository).map_err(|fault| Shut::Record { fault })? {
        rights::load(home).map(|signed| signed.map_or_else(Vec::new, |signed| signed.record.repositories))
    } else {
        own(home).map(|own| own.repositories)
    };
    found.map(|list| list.into_iter().find(|one| one.repository == repository)).map_err(|fault| Shut::Record { fault })
}

/// Tests keep their homes in the folder `target` of a checkout, where [`find_at`] reads none.
#[cfg(test)]
pub fn find_in(home: &Home, repository: &str) -> Result<Option<Approval>, Shut> {
    read_in(home, repository)
}

/// The approvals of this machine alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Own {
    epoch: u64,
    repositories: Vec<Approval>,
}

fn damaged(why: impl Into<String>) -> Fault {
    Fault::Damaged(why.into())
}

fn floor(home: &Home) -> Result<u64, Fault> {
    let path = home.approvals_floor_file();
    if !path.exists() {
        return Ok(0);
    }
    let bytes = read_capped(&path, 100).map_err(Fault::System)?;
    std::str::from_utf8(&bytes).ok().and_then(|text| text.trim().parse().ok()).ok_or_else(|| damaged(format!("{} holds no number", path.display())))
}

fn own(home: &Home) -> Result<Own, Fault> {
    let (path, seen) = (home.approvals_file(), floor(home)?);
    if !path.exists() {
        return if seen == 0 { Ok(Own::default()) } else { Err(Fault::Gone { seen }) };
    }
    let bytes = read_capped(&path, MAX_FILE_BYTES * 3).map_err(Fault::System)?;
    let envelope: Value = serde_json::from_slice(&bytes).map_err(|e| damaged(format!("{}: {e}", path.display())))?;
    if envelope["v"].as_u64() != Some(1) {
        return Err(Fault::Later("another form".to_string()));
    }
    let part = |key: &str, most: usize| envelope[key].as_str().ok_or_else(|| damaged(format!("they have no {key}"))).and_then(|text| unhex(text, most).map_err(damaged));
    let (body, signature) = (part("body", MAX_FILE_BYTES)?, part("sig", MAX_SIG_BYTES)?);
    let me = keys::load_or_create(home).map_err(Fault::System)?;
    keys::verify(&me.verify, DOMAIN_APPROVALS, &body, &signature).map_err(Fault::Signature)?;
    let value: Value = serde_json::from_slice(&body).map_err(|e| damaged(e.to_string()))?;
    if value["v"].as_u64() != Some(1) || value["machine"].as_str() != Some(&me.id_text()) {
        return Err(damaged("they are not of this machine"));
    }
    let epoch = value["epoch"].as_u64().ok_or_else(|| damaged("they have no number"))?;
    if epoch < seen {
        return Err(Fault::Older { version: epoch, seen });
    }
    Ok(Own { epoch, repositories: rights::approvals_in(&value["repositories"])? })
}

/// Signs them with the next number. The number is written first: when azci ends between the two, nothing is approved.
fn sign_own(home: &Home, mut own: Own, seen: u64) -> Result<(), String> {
    let me = keys::load_or_create(home)?;
    own.epoch = own.epoch.max(seen) + 1;
    let body = serde_json::to_vec(&json!({"v": 1, "machine": me.id_text(), "epoch": own.epoch, "repositories": own.repositories})).map_err(|e| format!("the approvals: {e}"))?;
    if body.len() > MAX_FILE_BYTES {
        return Err(format!("nothing is saved: the approvals of {} repositories are over {} KB", own.repositories.len(), MAX_FILE_BYTES >> 10));
    }
    let signature = keys::sign(&me, DOMAIN_APPROVALS, &body)?;
    write_private(&home.approvals_floor_file(), own.epoch.to_string())?;
    write_private(&home.approvals_file(), format!("{:#}\n", json!({"v": 1, "body": hex(&body), "sig": hex(&signature)})))
}

/// Where a change was kept.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Kept {
    Here,
    /// In the network, with the names of the machines that did not answer: they take it from the next machine that they talk to.
    Network { silent: Vec<String> },
}

fn put(list: &mut Vec<Approval>, repository: &str, was: Option<&Approval>, new: Option<&Approval>) -> Result<(), String> {
    if list.iter().find(|one| one.repository == repository) != was {
        return Err(format!("somebody else changed the approval of {repository} meanwhile"));
    }
    list.retain(|one| one.repository != repository);
    list.extend(new.cloned());
    Ok(())
}

/// Signs `new` for the repository, or takes its approval away, when `was` is what counts now. The network has it when its machines answer.
pub fn keep(store: &Store, home: &Home, repository: &str, was: Option<&Approval>, new: Option<&Approval>) -> Result<Kept, String> {
    if !is_of_the_network(home, repository)? {
        home.ensure()?;
        let _alone = lock_file_for(&home.dir.join("approvals.lock"), LOCK_WAIT)?.ok_or("another azci writes the approvals now")?;
        let mut held = own(home)?;
        put(&mut held.repositories, repository, was, new)?;
        let seen = floor(home)?;
        sign_own(home, held, seen)?;
        return Ok(Kept::Here);
    }
    let me = keys::load_or_create(home)?.id_text();
    let (_, view) = members::load(home)?.ok_or("this machine is in no network")?;
    let others = view.members.into_iter().filter(|member| member.id_text() != me).map(|member| member.name).collect();
    sign_for_all(home, repository, was, new)?;
    // it is signed and counts: whatever is wrong from here on, only the others may not have it yet
    let silent = match rights_net::look(store, home) {
        Ok(Some(overview)) => overview.rows.into_iter().filter(|row| matches!(row.follows, rights_net::Follows::Silent(_))).map(|row| row.name).collect(),
        Ok(None) | Err(_) => others,
    };
    Ok(Kept::Network { silent })
}

/// The part of [`keep`] that needs the key of the owner.
fn sign_for_all(home: &Home, repository: &str, was: Option<&Approval>, new: Option<&Approval>) -> Result<(), String> {
    let (_, view) = members::load(home)?.ok_or("this machine is in no network")?;
    let keeper = view.members.iter().find(|member| member.role == Role::Founder).map_or("another machine", |member| member.name.as_str());
    let owner = keys::load_owner(home)?.ok_or_else(|| format!("{keeper} holds the owner key of the network: the approval is given there"))?;
    rights::commit(home, &owner, Part::Repositories, |record| put(&mut record.repositories, repository, was, new)).map(|_| ())
}

/// Takes the approvals of this machine alone away when they cannot be read any more. Nothing is approved in them then.
pub fn start_anew(home: &Home, repository: &str) -> Result<(), String> {
    if is_of_the_network(home, repository)? {
        return Err("the settings of the network cannot be read here: azci network defaults, on the machine with the owner key, signs new ones and keeps what can be read of the machines".to_string());
    }
    let _alone = lock_file_for(&home.dir.join("approvals.lock"), LOCK_WAIT)?.ok_or("another azci writes the approvals now")?;
    match own(home) {
        Ok(_) => Ok(()),
        // a floor that cannot be read: the time is a number that no record had
        Err(_) => sign_own(home, Own::default(), floor(home).unwrap_or_else(|_| crate::clock::now_s())),
    }
}

#[cfg(all(test, unix))]
#[path = "approved_test.rs"]
mod tests;
