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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Whom {
    Anybody,
    Leader,
    Only(NodeId),
}

#[derive(Default)]
struct Known {
    /// The nodes of the signed map. None before the first one.
    mapped: Option<Vec<NodeAt>>,
    /// The node that answered last.
    good: Option<NodeId>,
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

    pub(crate) fn has_answered(&self, node: NodeId) {
        held(&self.known).good = Some(node);
    }

    pub(crate) fn leads(&self, node: Option<NodeId>) {
        held(&self.known).leader = node;
    }

    /// The nodes that may be asked. With a map these are its nodes and no others: a server that was
    /// taken out of the storage gets nothing more, also when it stands in the settings. An address
    /// of the settings goes before that of the map, for a server that is reached another way.
    fn all(&self, known: &Known) -> Vec<NodeAt> {
        match &known.mapped {
            None => self.given.clone(),
            Some(mapped) => mapped
                .iter()
                .map(|node| {
                    self.given
                        .iter()
                        .find(|given| given.id == node.id)
                        .unwrap_or(node)
                })
                .copied()
                .collect(),
        }
    }

    /// The order in which the nodes are asked for one question.
    pub(crate) fn tour(&self, whom: Whom, rng: &mut dyn Rng) -> Result<Tour, NoLink> {
        let known = held(&self.known);
        let mut order = self.all(&known);
        if let Whom::Only(id) = whom {
            order.retain(|node| node.id == id);
        }
        // Everybody begins somewhere else, so that a storage whose first node is slow is not slow
        // for all.
        let mut byte = [0u8];
        let _ = rng.fill(&mut byte);
        let turn = usize::from(byte[0])
            .checked_rem(order.len())
            .ok_or(NoLink::NoneKnown)?;
        order.rotate_left(turn);
        let first = match whom {
            Whom::Leader => known.leader.or(known.good),
            Whom::Anybody | Whom::Only(_) => known.good,
        };
        // `false` sorts before `true`, and the others keep their order.
        order.sort_by_key(|node| Some(node.id) != first);
        Ok(Tour { whom, order, at: 0 })
    }

    /// Where the question goes after an attempt that brought nothing.
    pub(crate) fn go_on(&self, tour: &mut Tour, at: At, rng: &mut dyn Rng) -> Result<(), NoLink> {
        match at {
            At::Same => {}
            At::Other => tour.at += 1,
            At::Leader => {
                let leader = held(&self.known).leader;
                match tour.order.iter().position(|node| Some(node.id) == leader) {
                    Some(place) if place != tour.at % tour.order.len() => tour.at = place,
                    // Nobody knows who leads, or the node itself said that it does not.
                    Some(_) | None => tour.at += 1,
                }
            }
            At::AfterNewMap => *tour = self.tour(tour.whom, rng)?,
        }
        Ok(())
    }
}

/// The nodes for one question, in their order. It has at least one.
#[derive(Clone, Debug)]
pub(crate) struct Tour {
    whom: Whom,
    order: Vec<NodeAt>,
    at: usize,
}

impl Tour {
    /// Each node once, in the order of the tour, and no more of them than a question has attempts.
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
