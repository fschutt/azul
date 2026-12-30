//! The pages as a place of access: who can put a new version of a page live without anybody, and the end of it for a person who leaves, a
//! device that is lost or a role that lost the right.
//!
//! Two things give that access: the rule "later versions that ask for nothing new go live too" of an approval, and a site that fetches its
//! versions by itself without any approval. Both hang on the key that signs the pages. The end of it is a signed record for each site of the
//! key and each server ([`PagesBackend::ask_again`]): what is live stays live, and each later version needs an approval. The record names no
//! build, so nothing that a server says is ever signed into an approval. A server that is off is asked again until it took it. Until then it
//! may take versions of the person: what went live there in that time stays, and a person is asked about each by its name.

use std::path::Path;

use azworkspace_core::{
    access::{
        model::{Entry, Ref, RefKind, Seen},
        seam::{Off, Take, Taken},
    },
    pages_backend::{PagesBackend, PagesError},
    pages_standing::{AskAgainPlan, StandingRead},
    words::Words,
};

use crate::ws_requests_work::{end_senders, hold_signing, note_live, senders, LiveRow};

fn off(error: &PagesError) -> Off {
    match error {
        PagesError::Unreachable | PagesError::Failed(_) => Off::unreachable(error.words()),
        // azproxy says nothing beside a call for the access
        PagesError::Refused(_) | PagesError::MayStand { .. } | PagesError::NotBuilt(_) | PagesError::Beside { .. } => Off::refused(error.words()),
    }
}

/// What a network says; `None` when this build has no approvals (a sample).
fn read(pages: &dyn PagesBackend, network: &str) -> Result<Option<StandingRead>, PagesError> {
    match pages.standing(network) {
        Ok(mut read) => {
            // a site that takes versions of nobody knows whom is no answer
            for name in read.sites.iter().filter(|site| site.is_unsaid()).map(|site| site.proxy.clone()).collect::<Vec<_>>() {
                if !read.silent.contains(&name) {
                    read.silent.push(name);
                }
            }
            Ok(Some(read))
        }
        Err(PagesError::NotBuilt(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn code(key: &str) -> String {
    azlin_sdt::text::unhex::<32>(key).map(|id| azlin_page_approval::code_of(&id)).unwrap_or_default()
}

/// The keys that sign pages: the senders this computer knows, and every key whose next version goes live by itself on a server.
///
/// # Errors
///
/// The list of the senders is damaged, or a network gave no answer: then it is not known who is there.
pub(crate) fn look(dir: &Path, networks: &[String], pages: &dyn PagesBackend) -> Result<Seen, Off> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut add = |key: &str, name: &str| {
        let item = Ref::new(RefKind::PageSender, key, if name.is_empty() { code(key) } else { name.to_string() });
        if !entries.iter().any(|entry| entry.item.same(&item)) {
            entries.push(Entry { item, person: None, made_at: None });
        }
    };
    senders(dir).map_err(Off::refused)?.iter().for_each(|(key, name)| add(key, name));
    let mut missed: Vec<String> = Vec::new();
    for network in networks {
        let found = read(pages, network).map_err(|error| off(&error))?.unwrap_or_default();
        for site in &found.sites {
            if let Some(key) = site.stands() {
                add(key, "");
            }
        }
        // a silent server may still take a version of somebody who is on no other one
        missed.extend(found.silent);
    }
    missed.sort();
    missed.dedup();
    Ok(Seen { entries, missed, ..Seen::default() })
}

/// Ends it for the keys of `take`: here at once, then on every server, and looks again.
///
/// A network that refuses, or a list here that cannot be written, does not keep the other ones open: it is in [`Taken::stuck`] with the reason.
pub(crate) fn take(dir: &Path, networks: &[String], pages: &dyn PagesBackend, take: &Take, now: u64) -> Taken {
    let keys: Vec<String> = take.items.iter().filter(|item| item.kind == RefKind::PageSender).map(|item| item.id.to_ascii_lowercase()).collect();
    let mut faults: Vec<Off> = Vec::new();
    // held until the end
    let signing = hold_signing(dir);
    let new = signing.as_ref().map_err(Words::clone).and_then(|_held| end_senders(dir, &keys, now)).unwrap_or_else(|why| {
        faults.push(Off::refused(why));
        Vec::new()
    });
    // publisher and what is live
    let mut rows: Vec<(String, LiveRow)> = Vec::new();
    let mut taken = Taken::default();
    let mut left: Vec<String> = Vec::new();
    let mut miss = |names: Vec<String>| {
        for name in names {
            if !taken.missed.contains(&name) {
                taken.missed.push(name);
            }
        }
    };
    for network in networks {
        let found = match read(pages, network) {
            Ok(Some(found)) => found,
            Ok(None) => continue,
            Err(PagesError::Unreachable) => {
                miss(vec![network.clone()]);
                continue;
            }
            Err(error) => {
                faults.push(off(&error));
                continue;
            }
        };
        let mut plans: Vec<AskAgainPlan> = Vec::new();
        for site in &found.sites {
            if let Some((version, _)) = &site.live {
                rows.push((site.publisher.clone().unwrap_or_default(), (site.proxy.clone(), site.host.clone(), *version)));
            }
            let Some(publisher) = site.stands().filter(|key| keys.iter().any(|ours| ours == key)) else { continue };
            let plan = AskAgainPlan { network: network.clone(), host: site.host.clone(), publisher: publisher.to_string() };
            if !plans.contains(&plan) {
                plans.push(plan);
            }
        }
        for plan in &plans {
            match pages.ask_again(plan) {
                Ok(delivery) => miss(delivery.unconfirmed()),
                // the look after it says who has it still
                Err(PagesError::Unreachable) => {}
                // one site that is refused does not keep the others open
                Err(error) => faults.push(off(&error)),
            }
        }
        match read(pages, network) {
            Ok(after) => {
                let after = after.unwrap_or_default();
                left.extend(after.sites.iter().filter_map(|site| site.stands()).filter(|key| keys.iter().any(|ours| ours == key)).map(str::to_string));
                // whoever is silent may still take a version
                miss(after.silent);
            }
            Err(PagesError::Unreachable) => miss(vec![network.clone()]),
            Err(error) => faults.push(off(&error)),
        }
    }
    let mut after: Vec<String> = Vec::new();
    let seen: Vec<LiveRow> = rows.iter().map(|(_, row)| row.clone()).collect();
    for key in &keys {
        let theirs: Vec<LiveRow> = rows.iter().filter(|(of, _)| of == key).map(|(_, row)| row.clone()).collect();
        match note_live(dir, key, new.contains(key), &theirs, &seen) {
            Ok(found) => after.extend(found.into_iter().map(|(proxy, host, version)| format!("{host} {version} ({proxy})"))),
            Err(why) => faults.push(Off::refused(why)),
        }
    }
    if !after.is_empty() {
        taken.left_behind = Some(Words::new("azworkspace-access-pages-after").arg("names", after.join(", ")));
    }
    // where nobody could look, nobody can say that a sender is out
    let (left, others): (Vec<Ref>, Vec<Ref>) = take.items.iter().cloned().partition(|item| left.iter().any(|key| item.id.eq_ignore_ascii_case(key)));
    taken.left = left;
    let mut others = if faults.is_empty() {
        taken.gone = others;
        Vec::new()
    } else {
        others
    };
    for off in faults {
        taken.stuck_with(std::mem::take(&mut others), off);
    }
    taken
}

#[cfg(all(test, unix))]
#[path = "ws_access_pages_test.rs"]
mod ws_access_pages_test;
