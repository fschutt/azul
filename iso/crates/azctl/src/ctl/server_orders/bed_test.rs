//! A server for the tests. It checks an order as a real one does, and it has a network. The way to it can break at each order.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use azinit::contract::orders::{
    signers, Filter, MachineDone, MachineNo, MachineOrder, NetSettings, PrivateNet,
};
use azlin_client::{Lost, NoLink, NotDone};
use azlin_orders::frame::{self, BuiltFor, Facts, LastOrder, Looked, Undo};
use azlin_orders::{
    answer_line,
    send::{Command, Door, Input, Known, Reached, Way},
    Act, Digest, Ended, Keys, Number, OrderSet, Refusal, Release, Sealed, ServerId,
};
use azlin_proto::admin_doc::{FirewallState, NetStatus, VlanState};
use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{key_trust, MapKey};

use super::AtDesk;

/// What happens to one order on its way.
#[derive(Debug, Clone, Copy)]
pub(super) enum Fate {
    Arrives,
    /// Nobody answers, so the order does not leave this computer.
    NoWayIn,
    /// The order is on its way when the connection breaks, and the server never sees it.
    NeverArrives,
    /// The server carries it out, and its answer does not come back.
    AnswerLost,
    /// Before it arrives the ten minutes are over, and the server puts its settings from before back.
    TooLate,
}

#[derive(Clone)]
pub(super) struct Server(Arc<Mutex<Inside>>);

pub(super) struct Inside {
    keys: Keys,
    pub last: Number,
    pub net: NetSettings,
    before: Option<NetSettings>,
    pub undo: Undo,
    /// The words of the orders that it carried out.
    pub had: Vec<&'static str>,
    /// For the next orders, one each. Then every order arrives.
    pub fates: VecDeque<Fate>,
}

pub(super) const NUMBER: ServerId = ServerId([7; 32]);

/// What a server believes that takes the orders of the map key 1.
pub(super) fn keys() -> Keys {
    let rows = [fixture::vouched(&fixture::map_key(1), 0)];
    let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
    signers(&trust, 1).unwrap()
}

impl Server {
    /// One that takes the orders of the map key 1.
    pub(super) fn new(fates: impl IntoIterator<Item = Fate>) -> Server {
        Server(Arc::new(Mutex::new(Inside {
            keys: keys(),
            last: Number::NONE,
            net: NetSettings {
                filter: Filter::Off,
                private: PrivateNet::None,
            },
            before: None,
            undo: Undo::Quiet,
            had: Vec::new(),
            fates: fates.into_iter().collect(),
        })))
    }

    pub(super) fn inside(&self) -> MutexGuard<'_, Inside> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Its desk, for somebody with the map key `key`.
    pub(super) fn desk(&self, key: &MapKey) -> AtDesk<Server> {
        AtDesk {
            way: self.clone(),
            key: key.clone(),
            known: Known {
                server: NUMBER,
                last: Number::NONE,
                changed: Number::NONE,
            },
            name: "fra1-s2".to_string(),
        }
    }
}

impl Way for Server {
    type Error = NotDone;

    fn start(&self, command: Command, input: Input<'_>) -> Reached<NotDone> {
        assert_eq!(command.door(), Door::Order);
        let mut inside = self.inside();
        let fate = inside.fates.pop_front();
        let broke = || Reached::Broke(NotDone::Unknown(Lost::Ended));
        match fate {
            Some(Fate::NoWayIn) => {
                return Reached::NotStarted(NotDone::NoNode(NoLink::Silent));
            }
            Some(Fate::NeverArrives) => return broke(),
            Some(Fate::TooLate) => inside.put_back(),
            Some(Fate::Arrives | Fate::AnswerLost) | None => {}
        }
        let printed = inside.take(&input.first).into_bytes();
        match fate {
            Some(Fate::AnswerLost) => broke(),
            Some(_) | None => Reached::Ran { code: 0, printed },
        }
    }
}

impl Inside {
    fn put_back(&mut self) {
        if let (Undo::Waits { of }, Some(before)) = (self.undo, self.before.take()) {
            self.net = before;
            self.undo = Undo::CameBack { of };
        }
    }

    fn take(&mut self, order: &[u8]) -> String {
        let refused = |why| line(&Ended::Refused(why));
        let sealed = Sealed::read(&mut &*order).ok().unwrap();
        let Ok((checked, _)) = sealed.check_with(&self.keys) else {
            return refused(Refusal::NotSigned);
        };
        let head = checked.head().unwrap();
        if head.server != NUMBER {
            return refused(Refusal::OtherServer);
        }
        if head.number <= self.last {
            return refused(Refusal::Used { last: self.last });
        }
        self.last = head.number;
        match checked.act::<MachineOrder>(&head).unwrap() {
            Act::Own(order) => {
                self.had.push(order.word());
                line(&self.own(head.number, &order))
            }
            Act::Frame(order) => {
                self.had.push(order.word());
                answer_line(&self.frame(&order)).unwrap()
            }
        }
    }

    fn own(&mut self, number: Number, order: &MachineOrder) -> Ended<MachineDone, MachineNo> {
        let change = match order {
            MachineOrder::LookAtNet => {
                return Ended::Done(MachineDone::Net(Some(Box::new(status(&self.net)))));
            }
            MachineOrder::SetNet(change) => change,
        };
        if let Undo::Waits { of } = self.undo {
            return Ended::Refused(Refusal::Waiting { of });
        }
        let wanted = self.net.clone().with(change);
        if wanted == self.net {
            return Ended::Done(MachineDone::WasSo);
        }
        self.before = Some(std::mem::replace(&mut self.net, wanted));
        self.undo = Undo::Waits { of: number };
        Ended::Done(MachineDone::Set(Box::new(status(&self.net))))
    }

    fn frame(&mut self, order: &frame::Order) -> Ended<frame::Done, frame::No> {
        match (order, self.undo) {
            (frame::Order::Look, undo) => Ended::Done(frame::Done::Looked(Looked {
                program: Facts {
                    name: MachineOrder::NAME.to_string(),
                    orders: MachineOrder::VERSION,
                    version: Release::read("1.2.3").unwrap(),
                    sha384: Digest::of(b"the program"),
                    built_for: BuiltFor::THIS,
                },
                keys: self.keys.clone(),
                last: LastOrder::None,
                undo,
            })),
            (frame::Order::Keep { of }, Undo::Waits { of: waits }) if *of == waits => {
                self.undo = Undo::Quiet;
                Ended::Done(frame::Done::Kept)
            }
            (frame::Order::Keep { .. }, Undo::Waits { of }) => {
                Ended::No(frame::No::OtherWaits { of })
            }
            (frame::Order::Keep { .. }, _) => Ended::No(frame::No::NothingWaits),
            (frame::Order::NewProgram { .. } | frame::Order::SetKeys { .. }, _) => {
                Ended::No(frame::No::NotPlaced)
            }
        }
    }
}

fn line(ended: &Ended<MachineDone, MachineNo>) -> String {
    answer_line(ended).unwrap()
}

/// What init writes when the network is as the settings say.
fn status(net: &NetSettings) -> NetStatus {
    let mut status = NetStatus::default();
    status.firewall.state = match net.filter {
        Filter::On => FirewallState::On,
        Filter::Off => FirewallState::Off,
    };
    if let PrivateNet::Is(private) = &net.private {
        status.vswitch.state = VlanState::Up;
        status.vswitch.made_from = Some(private.clone());
        status.vswitch.vlan_id = Some(private.vlan_id);
        status.vswitch.address = Some(private.address.clone());
        status.vswitch.mtu = Some(private.mtu);
    }
    status
}
