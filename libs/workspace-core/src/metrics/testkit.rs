//! Helpers the tests of the metrics share: a server that takes orders, a fake reach, keys and filled stores.

use std::sync::Mutex;

use azlin_metrics::{Key, Kind, Limits, Store};

use crate::{
    server_orders::{
        drive::{Looked, Runs, Service, Services},
        watch::{Asks, Done, Order},
        Seen,
    },
    stalwart_ssh::Reach,
    words::{Outcome, Words},
};

/// The start of 2027-01-16, a day boundary, so that tests read in whole days.
pub const NOW: u64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 86_400;

/// How a [`Server`] answers an order.
type Watched = Box<dyn Fn(&Order) -> Outcome<Done> + Send + Sync>;

/// A server that is asked for the graphs. It keeps what it was asked.
pub struct Server {
    watched: Watched,
    drive: Outcome<Looked>,
    orders: Mutex<Vec<Order>>,
}

impl Server {
    pub fn new(watched: impl Fn(&Order) -> Outcome<Done> + Send + Sync + 'static) -> Server {
        Server { watched: Box::new(watched), drive: Err(silent()), orders: Mutex::new(Vec::new()) }
    }

    /// It answers this to every order.
    pub fn says(done: Done) -> Server {
        Server::new(move |_| Ok(done.clone()))
    }

    /// No connection comes about.
    pub fn down() -> Server {
        Server::new(|_| Err(silent()))
    }

    pub fn with_drive(self, drive: Looked) -> Server {
        Server { drive: Ok(drive), ..self }
    }

    pub fn orders(&self) -> Vec<Order> {
        self.orders.lock().unwrap().clone()
    }
}

fn silent() -> Words {
    Words::new("azworkspace-ssh-timeout")
}

impl Asks for Server {
    fn watch(&self, order: Order) -> Outcome<Done> {
        self.orders.lock().unwrap().push(order.clone());
        (self.watched)(&order)
    }

    fn look_drive(&self) -> Outcome<Looked> {
        self.drive.clone()
    }
}

/// The two services of the copy, with what each writes about itself.
pub fn services(sends: &str, reads: &str) -> Looked {
    let service = |status: &str| Service { runs: Seen::Known(Runs::Yes), status: Seen::Known(status.to_string()) };
    Looked::There(Box::new(Services { reads: service(reads), sends: service(sends), record: Seen::NotKnown, now: Seen::Known(NOW), version: Seen::NotKnown }))
}

pub struct Ports(pub Vec<u16>);

impl Reach for Ports {
    fn can_connect(&self, _host: &str, port: u16) -> bool {
        self.0.contains(&port)
    }
}

pub fn key(name: &str, labels: &[(&str, &str)]) -> Key {
    Key::new(name, labels, &Limits::default()).unwrap()
}

/// `minutes` points ending one minute before `end`, the value from `f(minute)`.
pub fn fill(store: &mut Store, key: &Key, kind: Kind, end: u64, minutes: u64, f: impl Fn(u64) -> f64) {
    for m in 0..minutes {
        store.push(key, kind, end - (minutes - m) * 60, f(m)).unwrap();
    }
}
