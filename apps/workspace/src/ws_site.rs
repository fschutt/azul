//! The state and the messages of the screens that watch one site (Monitor, Versions, Health: `ws_site_ui`), and the way to the
//! advanced part of the databases (`ws_advdb`). Every look at the servers is a job; the screens show the last answer and its age.

use std::{collections::BTreeMap, sync::Arc};

use azworkspace_core::{admin_model::Workspace, pages::PageMode, site_day::SiteDay, words::Words};

use crate::{
    screen::{self, Facts},
    ws_advdb::{AdvAct, AdvAnswer, AdvCall, AdvUi},
    ws_site_backend::SiteBackend,
};

/// The seconds after which an open screen asks again.
pub(crate) const LOOK_EVERY: u64 = 60;

/// A site that servers of a network serve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) page: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) network: String,
}

/// The sites that can be watched: the pages with an address and a network.
pub(crate) fn sites(model: &Workspace) -> Vec<Site> {
    model
        .pages
        .list
        .iter()
        .filter(|page| page.mode == PageMode::Proxy && !page.address.is_empty())
        .filter_map(|page| {
            let network = page.networks.iter().find_map(|id| model.network(id))?;
            Some(Site { page: page.id.clone(), name: page.name.clone(), host: page.address.clone(), network: network.name.clone() })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SiteAct {
    /// Shows another site.
    Pick(String),
    /// Asks the servers now.
    Look,
    Adv(AdvAct),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SiteUi {
    /// The address of the site that is shown; the first one when none was picked.
    pub(crate) host: Option<String>,
    pub(crate) days: BTreeMap<String, SiteDay>,
    /// When each site was asked last, answered or not: a server that is down is not asked in a loop.
    pub(crate) asked: BTreeMap<String, u64>,
    pub(crate) problem: BTreeMap<String, Words>,
    pub(crate) adv: AdvUi,
}

impl SiteUi {
    /// The site that is shown.
    pub(crate) fn shown(&self, model: &Workspace) -> Option<Site> {
        let mut all = sites(model);
        let at = all.iter().position(|site| Some(&site.host) == self.host.as_ref()).unwrap_or(0);
        (at < all.len()).then(|| all.swap_remove(at))
    }
}

/// One blocking call.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) backend: Arc<dyn SiteBackend>,
    pub(crate) site: Site,
    pub(crate) call: Call,
}

#[derive(Clone)]
pub(crate) enum Call {
    Day,
    Adv(AdvCall),
}

#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Day { host: String, result: Result<SiteDay, Words> },
    Adv { host: String, answer: Box<AdvAnswer> },
}

/// Runs a call. Blocking: on a worker.
pub(crate) fn run(job: Job) -> Answer {
    let (network, host) = (job.site.network.as_str(), job.site.host.clone());
    match job.call {
        Call::Day => Answer::Day { result: job.backend.day(network, &host), host },
        Call::Adv(call) => Answer::Adv { answer: Box::new(crate::ws_advdb::run(&*job.backend, network, &host, call)), host },
    }
}

/// What the screens ask of the window.
#[derive(Clone)]
pub(crate) enum Out {
    Job { busy: &'static str, job: Job },
}

pub(crate) type Cmd = screen::Cmd<(), Out>;

fn ask(st: &mut SiteUi, model: &Workspace, f: &Facts<'_>, cmds: &mut Vec<Cmd>) {
    if let Some(site) = st.shown(model) {
        st.asked.insert(site.host.clone(), f.now);
        cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-site", job: Job { backend: f.backends.site.clone(), site, call: Call::Day } }));
    }
}

/// Whether the numbers of the site that is shown are old, and nothing else is going on.
pub(crate) fn due(st: &SiteUi, model: &Workspace, f: &Facts<'_>) -> bool {
    f.calm && st.shown(model).is_some_and(|site| st.asked.get(&site.host).is_none_or(|at| f.now.saturating_sub(*at) >= LOOK_EVERY))
}

pub(crate) fn update(st: &mut SiteUi, model: &Workspace, f: &Facts<'_>, act: SiteAct) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    match act {
        SiteAct::Pick(host) => {
            st.host = Some(host);
            st.adv = AdvUi { open: st.adv.open, ..AdvUi::default() };
            if st.adv.open {
                return update(st, model, f, SiteAct::Adv(AdvAct::Look));
            }
            if due(st, model, f) {
                ask(st, model, f, &mut cmds);
            }
        }
        SiteAct::Look => ask(st, model, f, &mut cmds),
        SiteAct::Adv(act) => {
            let Some(site) = st.shown(model) else { return cmds };
            let may = f.may_manage_servers(model);
            match crate::ws_advdb::update(&mut st.adv, act, may) {
                Ok(None) => cmds.push(Cmd::Notice(None)),
                Ok(Some(call)) => {
                    cmds.push(Cmd::Notice(None));
                    cmds.push(Cmd::Out(Out::Job { busy: "azworkspace-busy-databases", job: Job { backend: f.backends.site.clone(), site, call: Call::Adv(call) } }));
                }
                Err(words) => cmds.push(Cmd::Notice(Some(words))),
            }
        }
    }
    cmds
}

pub(crate) fn apply(st: &mut SiteUi, model: &Workspace, answer: Answer) -> Vec<Cmd> {
    match answer {
        Answer::Day { host, result } => {
            match result {
                Ok(day) => {
                    st.problem.remove(&host);
                    st.days.insert(host, day);
                }
                // The last numbers stay, with their age; the reason is over them.
                Err(words) => {
                    st.problem.insert(host, words);
                }
            }
            Vec::new()
        }
        Answer::Adv { host, answer } => {
            if st.shown(model).is_none_or(|site| site.host != host) {
                return Vec::new();
            }
            vec![Cmd::Notice(crate::ws_advdb::apply(&mut st.adv, *answer))]
        }
    }
}

#[cfg(test)]
#[path = "ws_site_test.rs"]
mod ws_site_test;
