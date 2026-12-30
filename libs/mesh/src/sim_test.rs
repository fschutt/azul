//! Servers that tell each other which list they hold, over a network that loses, repeats, delays and splits, with one member that lies. The network is
//! made of a number, so a failure says the number and happens again.

use std::collections::BTreeMap;

use azul_crypto::sig::{SigningKeys, VerifyKeys};

use crate::{
    help::{id, keys, list, server, signed, KIND},
    list::{judge, tell, Known, List, News, Removed, Signed, Stand, TakenOut, Told},
    Digest, Id,
};

struct Dice(u64);

impl Dice {
    fn below(&mut self, end: u64) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % end
    }

    fn one_in(&mut self, count: u64) -> bool {
        self.below(count) == 0
    }
}

#[derive(Clone)]
enum Message {
    Holds([u8; 56]),
    List(String),
}

const LIAR: usize = 0;
/// Is a member from list 4 on.
const LATE: usize = 5;
const SERVERS: usize = 6;
/// The list that takes the liar out.
const LIAR_OUT: u64 = 7;

fn ids(number: usize) -> Id {
    id(number as u8 + 1)
}

/// What the owner signed over time, and what the liar has made up.
struct Signings {
    owner: VerifyKeys,
    /// By serial: 1 to 9, and a second list with the number 5 that says something else.
    lists: Vec<Signed>,
    twin: Signed,
    lies: Vec<String>,
}

impl Signings {
    fn new() -> Signings {
        let ((owner, secret), (_, stranger)) = (keys(), keys());
        let of = |serial: u64, before: Vec<Digest>, by: &SigningKeys| {
            let members = (0..SERVERS).filter(|number| (*number != LATE || serial >= 4) && (*number != LIAR || serial < LIAR_OUT));
            let removed = if serial < LIAR_OUT { Vec::new() } else { vec![Removed { id: ids(LIAR), serial: LIAR_OUT }] };
            signed(List { before, removed, ..list(serial, &members.map(|number| server(&format!("s{number}"), ids(number))).collect::<Vec<_>>()) }, by)
        };
        let mut lists: Vec<Signed> = Vec::new();
        for serial in 1..=9 {
            let before = lists.iter().rev().map(|list| list.list().digest()).collect();
            lists.push(of(serial, before, &secret));
        }
        let mut twin = lists[4].list().clone();
        assert!(matches!(twin.take_out("s0"), TakenOut::Server(_)));
        twin.removed = vec![Removed { id: ids(LIAR), serial: 5 }];
        let mut foreign = lists[8].list().clone();
        (foreign.serial, foreign.network) = (900, "mail".to_string());
        let text = lists[4].text();
        let lies = vec![
            of(1000, Vec::new(), &stranger).text().to_string(),
            signed(foreign, &secret).text().to_string(),
            text.replacen("serial 5", "serial 500", 1),
            text[..text.len() / 2].to_string(),
            String::new(),
            "azlin-servers 2\nkind proxy\nnetwork main\nserial 18446744073709551615\n".to_string(),
        ];
        Signings { owner, twin: signed(twin, &secret), lists, lies }
    }
}

struct World<'a> {
    signings: &'a Signings,
    dice: Dice,
    held: Vec<Known>,
    /// By the time of arrival.
    under_way: BTreeMap<u64, Vec<(usize, usize, Message)>>,
    /// Which side of the split each server is on.
    side: Vec<u64>,
    calm: bool,
    /// How many lists the owner has signed by now.
    signed: u64,
    conflicts: usize,
    /// How often a server heard that a change was lost.
    lost: usize,
    /// How often a server took a removal from the list that got lost.
    removals: usize,
    now: u64,
}

impl World<'_> {
    fn send(&mut self, from: usize, to: usize, message: Message) {
        if !self.calm && self.dice.one_in(3) {
            return;
        }
        for _ in 0..if self.dice.one_in(5) { 2 } else { 1 } {
            let at = self.now + 1 + self.dice.below(if self.calm { 5 } else { 60 });
            self.under_way.entry(at).or_default().push((from, to, message.clone()));
        }
    }

    /// The liar says what he likes: old true lists, lists that are none, and numbers that he has not got. He never gives a newer list.
    fn lie(&mut self, to: usize) {
        let count = self.signings.lies.len() as u64;
        let message = match self.dice.below(3) {
            0 => {
                let mut stand = Known::alone(self.signings.twin.clone()).stand().bytes();
                stand[..8].copy_from_slice(&(u64::MAX - self.dice.below(3)).to_be_bytes());
                Message::Holds(stand)
            }
            1 => Message::List(self.signings.lists[self.dice.below(self.signed.min(3)) as usize].text().to_string()),
            _ => Message::List(self.signings.lies[self.dice.below(count) as usize].clone()),
        };
        self.send(LIAR, to, message);
    }

    fn arrive(&mut self, from: usize, to: usize, message: Message) {
        // The link takes nobody whom the list that is held here does not name, and a split lets nothing through.
        if to == LIAR || self.side[from] != self.side[to] || self.held[to].list().server(&ids(from)).is_none() {
            return;
        }
        match message {
            Message::Holds(stand) => {
                if let Told::List(text) = tell(Some(&self.held[to]), Stand::read(&stand)) {
                    self.send(to, from, Message::List(text));
                }
            }
            Message::List(text) => {
                let before = self.held[to].clone();
                match judge(Some(&before), &text, KIND, "main", &self.signings.owner) {
                    Ok(taken) if taken.news == News::Same => assert_eq!(taken.held, before),
                    Ok(taken) if matches!(taken.news, News::Conflict { .. }) => {
                        assert_eq!(taken.held, before);
                        self.conflicts += 1;
                    }
                    Ok(taken) => {
                        let newest = taken.held.newest();
                        assert_eq!(taken.news == News::Removal, newest == before.newest());
                        assert!(newest.list().serial >= before.newest().list().serial);
                        assert!(self.signings.lists.contains(newest) || *newest == self.signings.twin, "a list that the owner did not make");
                        assert!(before.list().removed.iter().all(|removed| taken.held.list().is_removed(&removed.id)), "whoever was taken out is never back");
                        // Every server that held the change that got lost hears it when it leaves it, and no other one hears it.
                        assert_eq!(taken.news == News::LostChange, *before.newest() == self.signings.twin);
                        self.removals += usize::from(taken.news == News::Removal);
                        self.lost += usize::from(taken.news == News::LostChange);
                        self.held[to] = taken.held;
                    }
                    Err(_) => {}
                }
            }
        }
    }

    fn beat(&mut self) {
        self.now += 1;
        for (from, to, message) in self.under_way.remove(&self.now).unwrap_or_default() {
            self.arrive(from, to, message);
        }
        if self.now % 10 == 0 {
            for from in 0..SERVERS {
                for to in (0..SERVERS).filter(|to| *to != from) {
                    if from == LIAR {
                        self.lie(to);
                    } else if self.held[from].list().server(&ids(to)).is_some() {
                        let stand = Stand::of(Some(&self.held[from]));
                        self.send(from, to, Message::Holds(stand.bytes()));
                    }
                }
            }
        }
    }
}

#[test]
fn all_honest_servers_hold_the_last_list_in_the_end_whatever_the_network_and_the_liar_do() {
    let signings = Signings::new();
    let (mut conflicts, mut lost, mut removals, mut twins) = (0, 0, 0, 0);
    for seed in 0..60 {
        let mut world = World { signings: &signings, dice: Dice(seed), held: vec![Known::alone(signings.lists[0].clone()); SERVERS], under_way: BTreeMap::new(), side: vec![0; SERVERS], calm: false, signed: 1, conflicts: 0, lost: 0, removals: 0, now: 0 };
        for next in &signings.lists[1..] {
            for _ in 0..world.dice.below(120) {
                world.beat();
            }
            world.signed = next.list().serial;
            // The owner gives the new list to one server, or to two; the other side of a split hears nothing.
            let first = 1 + world.dice.below(4) as usize;
            let give = |held: &mut Known| *held = judge(Some(held), next.text(), KIND, "main", &signings.owner).unwrap().held;
            give(&mut world.held[first]);
            if next.list().serial == 4 {
                // A server joins with the list that names it.
                give(&mut world.held[LATE]);
            }
            // Two programs signed number 5 at once.
            let second = 1 + world.dice.below(4) as usize;
            if next.list().serial == 5 && second != first && world.held[second].list().serial < 5 {
                world.held[second] = Known::alone(signings.twin.clone());
                twins += 1;
            }
            world.side = (0..SERVERS).map(|_| world.dice.below(2)).collect();
        }
        for _ in 0..200 {
            world.beat();
        }
        (world.calm, world.side) = (true, vec![0; SERVERS]);
        for _ in 0..100 {
            world.beat();
        }
        for number in 1..SERVERS {
            assert_eq!(world.held[number], Known::alone(signings.lists[8].clone()), "seed {seed}: server {number} holds number {}", world.held[number].list().serial);
        }
        conflicts += world.conflicts;
        lost += world.lost;
        removals += world.removals;
    }
    // The owner himself puts number 6 and later on servers that may hold the lost one: those do not hear it here.
    assert!(twins > 10 && conflicts > 10 && lost > 10 && removals > 10, "{twins} lost changes, seen side by side {conflicts} times, heard {lost} times, with {removals} removals that still counted: the test tries less than it says");
}
