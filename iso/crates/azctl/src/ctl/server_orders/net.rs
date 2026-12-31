//! A change of the firewall or of the private network of one server, and the yes that keeps it.
//!
//! The server makes the change and waits for a yes over a new connection. azctl gives it at once, and to give it proves that the server can still be
//! reached.
//!
//! *Example:* a wrong number of the private network cuts the server off. azctl cannot get in again, so nobody says yes, and ten minutes after the
//! change the server has the settings from before again. Nobody needs the rescue system for it.

use std::time::{Duration, Instant};

use azinit::contract::orders::{MachineDone, MachineOrder, NetChange};
use azlin_client::NotDone;
use azlin_orders::frame::{self, Undo};
use azlin_orders::{send::Way, Ended, Number};
use azlin_proto::admin_doc::NetStatus;

use super::{done, odd, words, AtDesk};
use crate::ctl::out;

/// What became of a change. With it comes what the server says about its network now. `None`: it did not answer that question any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Changed {
    /// The server had these settings already.
    WasSo(Option<Box<NetStatus>>),
    /// The change is there and stays.
    Stays(Option<Box<NetStatus>>),
}

impl Changed {
    pub(crate) fn net(&self) -> Option<&NetStatus> {
        match self {
            Changed::WasSo(net) | Changed::Stays(net) => net.as_deref(),
        }
    }
}

/// How long azctl tries to get in again after a change.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Patience {
    pub most: Duration,
    /// Between two tries.
    pub pause: Duration,
}

impl Patience {
    /// Long enough for a private network that comes up slowly, and much shorter than the ten minutes of the server.
    pub(crate) const STANDARD: Patience = Patience {
        most: Duration::from_secs(120),
        pause: Duration::from_secs(5),
    };
}

/// Changes the network of the server with this desk, gets in again and says yes.
///
/// # Errors
/// The change is not there, or nobody knows yet. The text says which, and what the server does by itself.
pub(crate) async fn set<W>(
    desk: &mut AtDesk<W>,
    change: &NetChange,
    patience: Patience,
) -> anyhow::Result<Changed>
where
    W: Way<Error = NotDone> + Clone + Send + 'static,
{
    let checked = change.check();
    checked.map_err(|why| out::err(out::USAGE, why.to_string()))?;
    let order = MachineOrder::SetNet(change.clone());
    let ended = desk.order(order, Vec::new()).await?;
    let number = desk.last();
    match ended {
        Ended::Done(MachineDone::WasSo) => return Ok(Changed::WasSo(look(desk).await)),
        // the change itself can take the answer away: it cut the connection over which the answer would have come
        Ended::Done(MachineDone::Set(_)) | Ended::NotKnown(_) => {}
        other => {
            done(desk.name(), other)?;
            return Err(odd(desk.name()));
        }
    }
    let until = Instant::now() + patience.most;
    let mut yes = Yes::Missing;
    loop {
        let not_yet = match say_yes(desk, change, number, &mut yes).await {
            Next::Stays(net) => return Ok(Changed::Stays(net)),
            Next::Over(why) => return Err(gone(desk.name(), why)),
            Next::Again(why) => why,
        };
        if Instant::now() >= until {
            return Err(gave_up(desk.name(), &not_yet, yes));
        }
        tokio::time::sleep(patience.pause).await;
    }
}

/// What one try to say yes came to.
enum Next {
    Stays(Option<Box<NetStatus>>),
    Over(Over),
    Again(NotYet),
}

/// Why the change does not stay.
enum Over {
    CameBack,
    /// The settings from before could not be put back.
    Stuck,
    /// Somebody else has changed the network of this server since.
    Another {
        of: Number,
    },
}

/// Whether the server has the yes. It counts over all tries: one that arrived counts, also when azctl never gets in again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Yes {
    /// No yes arrived, so the change goes back by itself.
    Missing,
    /// One went out and its answer got lost, or the server says that no change waits any more.
    PerhapsThere,
}

enum NotYet {
    NoWayIn(String),
    /// The server answers, and does not have the change.
    NotThere,
}

async fn say_yes<W>(desk: &mut AtDesk<W>, change: &NetChange, number: Number, yes: &mut Yes) -> Next
where
    W: Way<Error = NotDone> + Clone + Send + 'static,
{
    let keep = frame::Order::Keep { of: number };
    let no = match desk.frame::<MachineOrder>(keep).await {
        Ok(Ended::Done(frame::Done::Kept)) => return Next::Stays(look(desk).await),
        Ok(other) => {
            if matches!(other, Ended::NotKnown(_)) {
                *yes = Yes::PerhapsThere;
            }
            why_no_yes(other)
        }
        Err(why) => why.to_string(),
    };
    // The yes may have arrived and only its answer got lost, or the change was never there. So the server says how it is.
    let undo = match desk.frame::<MachineOrder>(frame::Order::Look).await {
        Ok(Ended::Done(frame::Done::Looked(looked))) => looked.undo,
        Ok(_) | Err(_) => return Next::Again(NotYet::NoWayIn(no)),
    };
    match undo {
        Undo::Waits { of } if of == number => {
            // so no yes from before arrived either
            *yes = Yes::Missing;
            Next::Again(NotYet::NoWayIn(no))
        }
        Undo::Waits { of } => Next::Over(Over::Another { of }),
        Undo::CameBack { of } if of == number => Next::Over(Over::CameBack),
        Undo::Fails { of } if of == number => Next::Over(Over::Stuck),
        Undo::Quiet | Undo::CameBack { .. } | Undo::Fails { .. } => match look(desk).await {
            Some(net) if change.is_seen_in(&net) => Next::Stays(Some(net)),
            Some(_) => Next::Again(NotYet::NotThere),
            None => {
                *yes = Yes::PerhapsThere;
                Next::Again(NotYet::NoWayIn(no))
            }
        },
    }
}

/// How the network of the server is, by its own word.
async fn look<W>(desk: &mut AtDesk<W>) -> Option<Box<NetStatus>>
where
    W: Way<Error = NotDone> + Clone + Send + 'static,
{
    match desk.order(MachineOrder::LookAtNet, Vec::new()).await {
        Ok(Ended::Done(MachineDone::Net(net))) => net,
        Ok(_) | Err(_) => None,
    }
}

// ---- what a person reads ---------------------------------------------------------------------------------------------------------

fn why_no_yes(ended: Ended<frame::Done, frame::No>) -> String {
    match ended {
        Ended::No(no) | Ended::Stopped { why: no, .. } => no_words(&no),
        Ended::Refused(why) => words(&why),
        Ended::NotKnown(_) | Ended::Done(_) => "no answer came to the yes".to_string(),
    }
}

fn no_words(no: &frame::No) -> String {
    match no {
        frame::No::NothingWaits => "no change waits for a yes".into(),
        frame::No::OtherWaits { of } => format!("the change of order {of} waits, and not this one"),
        frame::No::OtherKey => "another key made the change, and only that one says yes".into(),
        frame::No::OldConnection => "the connection is older than the change".into(),
        frame::No::ConnectionNotKnown => {
            "the server does not know how old the connection is".into()
        }
        frame::No::GoesBack => "the settings from before are being put back".into(),
        frame::No::NotRecorded => "the server could not write the yes down".into(),
        frame::No::OwnFile
        | frame::No::ProgramFails
        | frame::No::OlderProgram
        | frame::No::NotPlaced
        | frame::No::ListChanged
        | frame::No::Keys(_)
        | frame::No::NoProof => format!("the server says no ({no:?})"),
    }
}

fn gone(server: &str, why: Over) -> anyhow::Error {
    out::err(
        out::FAILED,
        match why {
            Over::CameBack => format!(
                "{server}: no yes arrived in time, so the server has the settings from before again"
            ),
            Over::Stuck => format!(
                "{server}: no yes arrived in time, and the settings from before could not be put back. The network of the server may be half changed: look at it over the console of the provider"
            ),
            Over::Another { of } => format!(
                "{server}: somebody else has changed its network since (order {of}). Look at it with `azctl firewall status` and `azctl vswitch status`"
            ),
        },
    )
}

fn gave_up(server: &str, not_yet: &NotYet, yes: Yes) -> anyhow::Error {
    out::err(
        out::UNREACHABLE,
        match (not_yet, yes) {
            (NotYet::NoWayIn(why), Yes::Missing) => format!(
                "{server}: azctl did not get in again after the change ({why}). Nobody has to do anything: ten minutes after the change the server puts the settings from before back"
            ),
            (NotYet::NoWayIn(why), Yes::PerhapsThere) => format!(
                "{server}: azctl gets no answer any more ({why}). Its yes to the change may have arrived, and then the change stays. Look at the server in ten minutes with `azctl firewall status` and `azctl vswitch status`. When azctl still does not get in then, the settings can only be changed over the console of the provider"
            ),
            (NotYet::NotThere, _) => format!(
                "{server}: the change is not there. The order did not arrive, or the server put its settings from before back"
            ),
        },
    )
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;
