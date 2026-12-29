//! Which nodes there are, and which one is asked next.
//!
//! Any node of the storage answers any question, so the client stays with one that has answered and
//! goes on to another when it does not. Two things need more: a write and a fresh read are for the
//! node that leads, and the commit of an upload is for the node that has its bytes.

use std::sync::Mutex;

use azul_crypto::Rng;

use crate::{
    fault::NoLink,
    node::{NodeAt, NodeId},
    repeat::At,
    settings::Limits,
    turns::held,
};

/// Who may answer a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Whom {
    Anybody,
    Leader,
    Only(NodeId),
    /// Any but these, and the leading one first.
    Others(Vec<NodeId>),
}

#[derive(Default)]
struct Known {
    /// The nodes of the signed map. None before the first one.
    mapped: Option<Vec<NodeAt>>,
    /// The node that answered last, and where it was asked.
    good: Option<NodeAt>,
    /// The node that leads, as far as somebody said so.
    leader: Option<NodeId>,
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
        held(&self.known).good = Some(node);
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

    /// The order in which the nodes are asked for one question.
    pub(crate) fn tour(&self, whom: Whom, rng: &mut dyn Rng) -> Result<Tour, NoLink> {
        let known = held(&self.known);
        let mut order = self.all(&known);
        match &whom {
            Whom::Only(id) => order.retain(|node| node.id == *id),
            Whom::Others(ids) => order.retain(|node| !ids.contains(&node.id)),
            Whom::Anybody | Whom::Leader => {}
        }
        // Everybody begins somewhere else, so that a storage whose first node is slow is not slow
        // for all.
        let mut byte = [0u8];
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
            Whom::Leader | Whom::Others(_) => known.leader.or(good),
            Whom::Anybody | Whom::Only(_) => good,
        };
        // `false` sorts before `true`, and the others keep their order. Of two addresses of a node the
        // one that has answered comes first.
        order.sort_by_key(|node| (Some(node.id) != first, Some(*node) != known.good));
        Ok(Tour { whom, order, at: 0 })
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
#[derive(Clone, Debug)]
pub(crate) struct Tour {
    whom: Whom,
    order: Vec<NodeAt>,
    at: usize,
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

    pub(crate) fn node(&self) -> Result<NodeAt, NoLink> {
        let place = self
            .at
            .checked_rem(self.order.len())
            .ok_or(NoLink::NoneKnown)?;
        self.order.get(place).copied().ok_or(NoLink::NoneKnown)
    }
}
