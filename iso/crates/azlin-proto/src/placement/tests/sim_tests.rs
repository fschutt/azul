//! Simulated joins and leaves over all 16,384 groups: how many shard positions move against the
//! fewest any placement could move (the sum of what each disk gains).
//!
//! A disk or server that leaves keeps its seat, so only its own shards move: exactly the
//! optimum. A disk that joins takes the pairs it wins, and the positions it frees ripple a little:
//! 1.14x on one server, 1.02x at three servers, 1.0x at three datacenters of two servers. At
//! three datacenters of three servers it is 1.21x: a datacenter's two positions sit on two of
//! its three servers, so a disk that joins one of them can push that datacenter's other
//! position off its server, and some shards trade places without changing any disk's count.

use super::vectors::{even, grid};
use crate::placement::diff::plan;
use crate::placement::map::{ClusterMap, Disk, DiskState, Rule, Server};

fn with_disk(m: &ClusterMap, server: u32) -> ClusterMap {
    let mut n = m.successor(0);
    let id = n.next_disk_id();
    n.disks.push(Disk {
        id,
        server,
        tag: format!("t{id}"),
        capacity_gb: 16_000,
        state: DiskState::In,
        weight_milli: 1000,
    });
    n
}

fn with_server(m: &ClusterMap, dc: u32) -> ClusterMap {
    let mut n = m.successor(0);
    let sid = n.servers.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    n.servers.push(Server {
        id: sid,
        dc,
        name: format!("s{sid}"),
        sign_pubkey: String::new(),
        state: Default::default(),
        cluster_addr: String::new(),
        public_url: String::new(),
    });
    for _ in 0..12 {
        let id = n.next_disk_id();
        n.disks.push(Disk {
            id,
            server: sid,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    n
}

fn signed_out(m: &ClusterMap, pred: impl Fn(&Disk) -> bool) -> ClusterMap {
    let mut n = m.successor(0);
    for k in n.disks.iter_mut() {
        if pred(k) {
            k.state = DiskState::Out;
        }
    }
    n
}

/// (moved, optimum) from `a` to `b`.
fn moved(a: &ClusterMap, b: &ClusterMap) -> (u32, u32) {
    let p = plan(Some(a), b).expect("both maps place");
    (p.moved, p.optimum)
}

fn assert_join(name: &str, a: &ClusterMap, b: &ClusterMap, bound: f64) {
    let (m, opt) = moved(a, b);
    assert!(opt > 0, "{name}: something must move");
    let ratio = f64::from(m) / f64::from(opt);
    assert!(
        ratio <= bound,
        "{name}: moved {m}, optimum {opt}, ratio {ratio:.3}"
    );
}

fn assert_leave(name: &str, a: &ClusterMap, b: &ClusterMap) {
    let (m, opt) = moved(a, b);
    assert!(opt > 0, "{name}: something must move");
    assert_eq!(m, opt, "{name}: only the leaver's shards move");
}

/// The growth path's stages and the bound a joining disk keeps there.
fn stages() -> Vec<(&'static str, ClusterMap, f64)> {
    vec![
        ("one server", grid(1, 1, 12, Rule::ONE_SERVER, even), 1.2),
        (
            "three servers",
            grid(1, 3, 12, Rule::THREE_SERVERS, even),
            1.2,
        ),
        (
            "three dcs, two servers each",
            grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even),
            1.2,
        ),
        (
            "three dcs, three servers each",
            grid(3, 3, 12, Rule::THREE_DCS, even),
            1.25,
        ),
    ]
}

#[test]
fn a_disk_joining_moves_at_most_1_2_times_the_optimum_up_to_three_dcs_of_two_servers() {
    for (name, m, bound) in stages() {
        let last = m.servers.last().expect("a server").id;
        assert_join(name, &m, &with_disk(&m, last), bound);
    }
}

#[test]
fn a_disk_leaving_moves_only_its_own_shards_at_every_stage() {
    for (name, m, _) in stages() {
        assert_leave(name, &m, &signed_out(&m, |k| k.id == 1));
        let mut draining = m.successor(0);
        draining.disk_mut(1).expect("disk 1").state = DiskState::Draining;
        assert_leave(name, &m, &draining);
        // and when the drained disk is finally signed out, nothing moves twice
        let out = signed_out(&draining, |k| k.id == 1);
        assert_eq!(moved(&draining, &out).0, 0, "{name}");
    }
}

#[test]
fn a_server_leaving_moves_only_its_own_shards() {
    for (name, m, _) in stages().into_iter().skip(1) {
        assert_leave(name, &m, &signed_out(&m, |k| k.server == 1));
    }
}

#[test]
fn a_server_joining_a_datacenter_of_three_moves_at_most_1_2_times_the_optimum() {
    let m = grid(3, 3, 12, Rule::THREE_DCS, even);
    assert_join("a fourth server in dc 3", &m, &with_server(&m, 3), 1.2);
}

#[test]
fn a_whole_datacenter_leaving_moves_only_its_own_shards() {
    let m = grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even);
    let gone = signed_out(&m, |k| k.server >= 5);
    assert_leave("dc 3 out", &m, &gone);
    let p = plan(Some(&m), &gone).expect("places");
    assert!(p.survival.relaxed_groups > 0, "reported as loosened");
    assert!(!p.warnings.is_empty());
}
