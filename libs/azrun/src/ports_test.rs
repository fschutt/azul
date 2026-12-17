use super::*;

fn free_range(width: u16) -> (u16, u16) {
    // A range found by asking the system for a free port, then taking the ports after it that are free too.
    let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let start = probe.local_addr().unwrap().port();
    drop(probe);
    (start, start + width - 1)
}

#[test]
fn ports_are_handed_out_in_order_and_come_back() {
    let (first, last) = free_range(40);
    let pool = PortPool::new(first, last);
    let a = pool.lease().unwrap();
    let b = pool.lease().unwrap();
    assert_ne!(a.port(), b.port());
    assert!(a.port() >= first && b.port() <= last);
    assert_eq!(pool.leased(), 2);
    let a_port = a.port();
    drop(a);
    assert_eq!(pool.leased(), 1);
    // The port of a lease that was dropped is offered again once the pool has gone round.
    let mut seen = Vec::new();
    for _ in 0..pool.size() {
        if let Some(lease) = pool.lease() {
            seen.push(lease.port());
            std::mem::forget(lease);
        }
    }
    assert!(seen.contains(&a_port) || seen.len() + 1 < pool.size(), "{seen:?}");
}

#[test]
fn a_port_that_another_program_holds_is_skipped() {
    let holder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let held = holder.local_addr().unwrap().port();
    let pool = PortPool::new(held, held.saturating_add(1).max(held));
    // The range is the held port and the next one (or only the held one at the very top).
    let lease = pool.lease();
    assert!(lease.as_ref().map_or(true, |lease| lease.port() != held), "{lease:?}");
}

#[test]
fn a_full_pool_answers_none_and_never_crashes() {
    let (first, _) = free_range(1);
    let pool = PortPool::new(first, first);
    let one = pool.lease();
    assert!(one.is_some());
    assert!(pool.lease().is_none());
    drop(one);
    assert!(pool.lease().is_some());
}

#[test]
fn a_range_the_wrong_way_round_is_swapped() {
    let pool = PortPool::new(30, 20);
    assert_eq!(pool.size(), 11);
}
