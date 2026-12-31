use azlin_known::Read;
use azlin_orders::server::{Carried, CarriedBy, Right};
use azlin_orders::testing::{read, Bed};
use azlin_orders::{seal, Act, Ended, Number, OsRng, Refusal};
use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{key_trust, MapKey, MapTrust};
use serde::{Deserialize, Serialize};

use super::*;
use crate::contract::orders::{MachineDone, MachineNo, MachineOrder};

/// A program that only counts how often it carried an order out.
struct Counts(u32);

#[derive(Serialize, Deserialize)]
enum Never {}

impl server::Again for Counts {
    type Again = Never;

    fn again(&mut self, what: &Never, _: &Place) -> Result<(), server::NotAgain> {
        match *what {}
    }
}

impl Work for Counts {
    type Orders = MachineOrder;

    const FILE_MOST: u64 = 0;

    fn rights(_: &MachineOrder) -> &'static [Right] {
        &[]
    }

    fn carry_out(&mut self, _: MachineOrder, _: &mut server::Desk<'_, Self>) -> CarriedBy<Self> {
        self.0 += 1;
        Carried::Done(MachineDone::WasSo)
    }
}

type Said = Ended<MachineDone, MachineNo>;

/// A server with its map key, and how often it did something.
struct Server {
    bed: Bed,
    id: Id,
    work: Counts,
}

impl Server {
    fn new(name: &str, byte: u8) -> Server {
        let id = Id::parse(&format!("{byte:02x}").repeat(48)).unwrap();
        Server {
            bed: Bed::new(name, MachineOrder::NAME),
            id,
            work: Counts(0),
        }
    }

    /// The desk, opened anew as after a restart of its program.
    fn desk(&self) -> Desk {
        let top = self.bed.at("/");
        let user = self.bed.home.place().user();
        Desk::open::<MachineOrder>(&top, user, self.id, OrderDesk::Machine).unwrap()
    }

    /// The number that AzCtl works out for this server, when it says the salt of `says`.
    fn number(&self, says: &Desk) -> ServerId {
        desk_number(&self.id, OrderDesk::Machine, &says.salt().unwrap())
    }

    fn take(&mut self, trust: &MapTrust, order: &[u8]) -> Said {
        let desk = self.desk();
        let mut input = order;
        read(&desk.order(&mut self.work, &self.bed.machine, trust, 1, &mut input))
    }
}

fn trust(keys: &[MapKey]) -> MapTrust {
    let rows: Vec<_> = keys.iter().map(|key| fixture::vouched(key, 0)).collect();
    key_trust(Some(&fixture::issuer()), &[], &rows)
}

fn order(key: &MapKey, server: ServerId, number: u64) -> Vec<u8> {
    let act = Act::Own(MachineOrder::LookAtNet);
    let number = Number::new(number);
    seal(key.order_keys(), server, number, &act, &mut OsRng)
        .unwrap()
        .to_vec()
}

#[test]
fn an_order_for_another_server_does_nothing() {
    let key = fixture::map_key(1);
    let (mut anna, berta) = (Server::new("desk-anna", 1), Server::new("desk-berta", 2));
    // the server that somebody took over shows the salt of the other one, and the operator signs with it
    let for_berta = order(&key, berta.number(&berta.desk()), 1);
    let trust = trust(&[key]);
    assert_eq!(
        anna.take(&trust, &for_berta),
        Ended::Refused(Refusal::OtherServer)
    );
    assert_eq!(anna.work.0, 0);
}

#[test]
fn an_order_counts_once_also_after_a_restart() {
    let key = fixture::map_key(1);
    let mut server = Server::new("desk-once", 1);
    let once = order(&key, server.number(&server.desk()), 1);
    let trust = trust(&[key]);
    assert_eq!(server.take(&trust, &once), Ended::Done(MachineDone::WasSo));
    // each `take` opens the folder anew, as the program does after a restart
    let last = Number::new(1);
    assert_eq!(
        server.take(&trust, &once),
        Ended::Refused(Refusal::Used { last })
    );
    assert_eq!(server.work.0, 1);
}

/// The key of a computer that was stolen has ended. The operator has a new one, and an order of the old key still lies around.
#[test]
fn an_order_of_a_key_that_ended_does_nothing() {
    let (old, new) = (fixture::map_key(1), fixture::map_key(2));
    let mut server = Server::new("desk-ended", 1);
    let number = server.number(&server.desk());
    let (by_old, by_new) = (order(&old, number, 7), order(&new, number, 8));
    let ended = {
        let row = fixture::root().vouch(&new, azlin_proto::placement::sign::Uses::ALL, 2, 0);
        let rows = [fixture::vouched(&old, 0), row.unwrap()];
        key_trust(Some(&fixture::issuer()), &[], &rows)
    };
    assert_eq!(
        server.take(&ended, &by_old),
        Ended::Refused(Refusal::NotSigned)
    );
    assert_eq!(
        server.take(&ended, &by_new),
        Ended::Done(MachineDone::WasSo)
    );
}

/// Nobody is the operator of a server that has not read a map key. It must not take the first one who comes.
#[test]
fn a_server_without_a_map_takes_no_order() {
    let key = fixture::map_key(1);
    let mut server = Server::new("desk-no-map", 1);
    let bytes = order(&key, server.number(&server.desk()), 1);
    assert_eq!(
        server.take(&MapTrust::default(), &bytes),
        Ended::Refused(Refusal::NotClaimed)
    );
}

/// The disk lost both files with what was there before, and the salt is still there. The order from yesterday would then be the first one.
#[test]
fn a_desk_that_lost_its_numbers_does_not_count_from_the_start_again() {
    let key = fixture::map_key(1);
    let mut server = Server::new("desk-lost", 1);
    let yesterday = order(&key, server.number(&server.desk()), 1);
    let trust = trust(&[key]);
    assert_eq!(
        server.take(&trust, &yesterday),
        Ended::Done(MachineDone::WasSo)
    );
    for file in ["keys", "last"] {
        let file = format!("/var/lib/{}/{file}", MachineOrder::NAME);
        std::fs::remove_file(server.bed.at(&file)).unwrap();
    }
    assert_eq!(server.desk().salt(), Err(NoDesk::Folder));
    assert_eq!(
        server.take(&trust, &yesterday),
        Ended::Refused(Refusal::State(StatePart::Folder))
    );
    assert_eq!(server.work.0, 1);
}

#[test]
fn a_desk_keeps_its_salt_and_draws_no_new_one_over_a_damaged_file() {
    let server = Server::new("desk-salt", 1);
    let salt = server.desk().salt().unwrap();
    assert_eq!(server.desk().salt(), Ok(salt));
    let file = format!("/var/lib/{}/{SALT}", MachineOrder::NAME);
    server.bed.put(&file, "too short");
    assert_eq!(server.desk().salt(), Err(NoDesk::Folder));
    assert!(matches!(server.desk().read_salt(), Read::NotKnown(_)));
}
