//! Which nodes there are, and which one is asked next.
//!
//! Any node of the storage answers any question, so the client stays with one that has answered and
//! goes on to another when it does not. Two things need more: a write and a fresh read are for the
//! node that leads, and the commit of an upload is for the node that has its bytes.

use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use azul_crypto::Rng;

use crate::{
    fault::NoLink,
    node::{NodeAt, NodeId},
    repeat::At,
    settings::Limits,
    turns::held,
};

/// How long a node that did not answer comes after the others. Then it gets a new chance: it may be
/// back, and nobody would notice otherwise.
const AWAY: Duration = Duration::from_secs(60);

/// Who may answer a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Whom {
    Anybody,
    Leader,
    Only(NodeId),
    /// Any but these, and the leading one first.
    Others(Vec<NodeId>),
    /// Anybody, and these after all others that answer.
    LastThese(Vec<NodeId>),
}

#[derive(Default)]
struct Known {
    /// The nodes of the signed map. None before the first one.
    mapped: Option<Vec<NodeAt>>,
    /// The node that answered last, and where it was asked.
    good: Option<NodeAt>,
    /// The node that leads, as far as somebody said so.
    leader: Option<NodeId>,
    /// Where nobody answered lately, or not soon enough, and when that was.
    away: Vec<(NodeAt, Instant)>,
}

impl Known {
    fn is_away(&self, node: &NodeAt) -> bool {
        self.away
            .iter()
            .any(|(at, since)| at == node && since.elapsed() < AWAY)
    }
}

pub(crate) struct Nodes {
    /// Those of the settings.
    given: Vec<NodeAt>,
    known: Mutex<Known>,
}

impl Nodes {
    pub(crate) fn new(given: Vec<NodeAt>) -> Nodes {
        Nodes {
            given,
            known: Mutex::new(Known::default()),
        }
    }

    /// Takes over the nodes of a signed map.
    pub(crate) fn set_mapped(&self, nodes: Vec<NodeAt>) {
        held(&self.known).mapped = Some(nodes);
    }

    pub(crate) fn has_map(&self) -> bool {
        held(&self.known).mapped.is_some()
    }

    pub(crate) fn has_answered(&self, node: NodeAt) {
        let mut known = held(&self.known);
        known.good = Some(node);
        known.away.retain(|(at, _)| *at != node);
    }

    /// Nobody proved there to be this node, or another one was faster. For a while the others are tried
    /// before it.
    pub(crate) fn did_not_answer(&self, node: NodeAt) {
        let mut known = held(&self.known);
        known
            .away
            .retain(|(at, since)| *at != node && since.elapsed() < AWAY);
        known.away.push((node, Instant::now()));
    }

    /// Whether somebody has noted since `moment` that it did not answer.
    pub(crate) fn did_not_answer_since(&self, node: &NodeAt, moment: Instant) -> bool {
        let known = held(&self.known);
        let mut away = known.away.iter();
        away.any(|(at, since)| at == node && *since >= moment)
    }

    pub(crate) fn leads(&self, node: Option<NodeId>) {
        held(&self.known).leader = node;
    }

    /// The nodes that may be asked, each with all of its addresses in a row. With a map these are its
    /// nodes and no others: a server that was taken out of the storage gets nothing more, also when it
    /// stands in the settings.
    ///
    /// The addresses of the settings go before those of the map, for a server that this device reaches
    /// another way. Those of the map are tried after them. Example: an `azlin://` text from last year
    /// has the old address of a server, and the server has moved since.
    fn all(&self, known: &Known) -> Vec<NodeAt> {
        let Some(mapped) = &known.mapped else {
            return self.given.clone();
        };
        let mut all: Vec<NodeAt> = Vec::with_capacity(mapped.len());
        for node in mapped {
            if all.last().map(|last| last.id) != Some(node.id) {
                all.extend(self.given.iter().filter(|given| given.id == node.id));
            }
            if !self.given.contains(node) {
                all.push(*node);
            }
        }
        all
    }

    /// Each server that may be asked, with all of its addresses.
    pub(crate) fn servers(&self) -> BTreeMap<NodeId, Vec<NodeAt>> {
        let known = held(&self.known);
        let mut servers: BTreeMap<NodeId, Vec<NodeAt>> = BTreeMap::new();
        for node in self.all(&known) {
            servers.entry(node.id).or_default().push(node);
        }
        servers
    }

    /// The order in which the nodes are asked for one question.
    pub(crate) fn tour(&self, whom: Whom, rng: &mut dyn Rng) -> Result<Tour, NoLink> {
        let known = held(&self.known);
        let mut order = self.all(&known);
        match &whom {
            Whom::Only(id) => order.retain(|node| node.id == *id),
            Whom::Others(ids) => order.retain(|node| !ids.contains(&node.id)),
            Whom::Anybody | Whom::Leader | Whom::LastThese(_) => {}
        }
        // Everybody begins somewhere else, so that a storage whose first node is slow is not slow
        // for all.
        let mut byte = [0u8];
        // drop: without randomness it begins at the first one
        let _ = rng.fill(&mut byte);
        let turn = usize::from(byte[0])
            .checked_rem(order.len())
            .ok_or(NoLink::NoneKnown)?;
        // At the first address of a node: the others of the same node come after it.
        let id = order.get(turn).map(|node| node.id);
        let turn = order.iter().position(|node| Some(node.id) == id);
        order.rotate_left(turn.unwrap_or(0));
        let good = known.good.map(|node| node.id);
        let first = match whom {
            Whom::Leader | Whom::Others(_) | Whom::LastThese(_) => known.leader.or(good),
            Whom::Anybody | Whom::Only(_) => good,
        };
        let is_last = |node: &NodeAt| match &whom {
            Whom::LastThese(ids) => ids.contains(&node.id),
            Whom::Anybody | Whom::Leader | Whom::Only(_) | Whom::Others(_) => false,
        };
        // `false` sorts before `true`, and the others keep their order. Of two addresses of a node the
        // one that has answered comes first. Where nobody answered lately comes last, also when it is
        // the node that leads: a node that is off can be named as the leader for some seconds.
        order.sort_by_key(|node| {
            (
                known.is_away(node),
                is_last(node),
                Some(node.id) != first,
                Some(*node) != known.good,
            )
        });
        Ok(Tour {
            whom,
            order,
            at: 0,
            had: Vec::new(),
        })
    }

    /// Where the question goes after an attempt that brought nothing.
    pub(crate) fn go_on(&self, tour: &mut Tour, at: At, rng: &mut dyn Rng) -> Result<(), NoLink> {
        match at {
            At::Same => {}
            At::NextAddress => tour.at += 1,
            At::Other => tour.go_to_another(),
            At::Leader => {
                let leader = held(&self.known).leader;
                let here = tour.node()?.id;
                match tour.order.iter().position(|node| Some(node.id) == leader) {
                    Some(place) if leader != Some(here) => tour.at = place,
                    // Nobody knows who leads, or the node itself said that it does not.
                    Some(_) | None => tour.go_to_another(),
                }
            }
            At::AfterNewMap => *tour = self.tour(tour.whom.clone(), rng)?,
        }
        Ok(())
    }
}

/// The nodes for one question, in their order, each with all of its addresses. It has at least one.
/// The addresses of a node stand in a row, except for one where nobody answered lately.
#[derive(Clone, Debug)]
pub(crate) struct Tour {
    whom: Whom,
    order: Vec<NodeAt>,
    at: usize,
    /// The nodes that the question was sent to, and those that refused the `hello` before it.
    had: Vec<NodeId>,
}

impl Tour {
    /// To the next node, past the other addresses of this one. With a single node: to its next address.
    fn go_to_another(&mut self) {
        let here = self.node().ok().map(|node| node.id);
        let mut after = self
            .order
            .iter()
            .cycle()
            .skip(self.at)
            .take(self.order.len());
        let away = after.position(|node| Some(node.id) != here);
        self.at += away.unwrap_or(1);
    }

    /// Each address once, in the order of the tour, and no more of them than a question has attempts.
    pub(crate) fn once(self, limits: &Limits) -> impl Iterator<Item = NodeAt> {
        self.order.into_iter().take(limits.attempts as usize)
    }

    /// Where a connection is tried for the next attempt: the place of the tour, and after it those that
    /// stand in for it when it does not answer soon.
    ///
    /// A node that had this question before does not stand in. Example: it said that another one leads,
    /// and that one is far away. The connection to the first is there already, so it would always be
    /// faster, and the question would come back to it each time.
    pub(crate) fn from_here(&self, limits: &Limits) -> Result<Vec<NodeAt>, NoLink> {
        let here = self.node()?;
        let after = self.order.iter().cycle().skip(self.at % self.order.len());
        let others = after.take(self.order.len()).skip(1);
        let others = others.filter(|node| node.id == here.id || !self.had.contains(&node.id));
        let all = std::iter::once(&here).chain(others);
        Ok(all.take(limits.attempts as usize).copied().collect())
    }

    /// How long the place of the tour is waited for before another one stands in. Twice as long after
    /// each node that had the question. Example: the leader needs 600 ms and five others are near. Each
    /// of them would win against it and name the leader again, until no attempt is left.
    pub(crate) fn wait(&self, limits: &Limits) -> Duration {
        let had = u32::try_from(self.had.len()).unwrap_or(u32::MAX).min(8);
        limits.next.saturating_mul(1 << had).min(limits.connect)
    }

    /// The tour goes on from this node.
    pub(crate) fn is_at(&mut self, node: &NodeAt) {
        if let Some(place) = self.order.iter().position(|at| at == node) {
            self.at = place;
        }
    }

    /// The question goes to this node, or this node has refused the `hello` for it.
    pub(crate) fn goes_to(&mut self, node: &NodeAt) {
        self.is_at(node);
        self.had.push(node.id);
    }

    pub(crate) fn node(&self) -> Result<NodeAt, NoLink> {
        let place = self
            .at
            .checked_rem(self.order.len())
            .ok_or(NoLink::NoneKnown)?;
        self.order.get(place).copied().ok_or(NoLink::NoneKnown)
    }
}

#[cfg(test)]
#[path = "nodes_test.rs"]
mod tests;
