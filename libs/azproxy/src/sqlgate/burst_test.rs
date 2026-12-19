use super::*;

fn gate(max_running: usize, reads: usize, writes: usize) -> Gate {
    Gate::new(Settings { max_running, max_queued_reads: reads, max_queued_writes: writes, deadline_ms: 5_000, max_retry_after_s: 30 })
}

fn ticket(admit: Admit) -> u64 {
    match admit {
        Admit::Run(ticket) | Admit::Queued(ticket) => ticket,
        Admit::Busy { .. } => panic!("busy"),
    }
}

#[test]
fn a_burst_waits_in_the_queue_and_runs_when_a_place_is_free() {
    let mut gate = gate(2, 10, 10);
    let a = ticket(gate.admit(Lane::Read, 0));
    let b = ticket(gate.admit(Lane::Read, 0));
    assert!(matches!(gate.admit(Lane::Read, 0), Admit::Queued(_)));
    assert_eq!(gate.running(), 2);
    assert_eq!(gate.poll(100), Polled::default(), "no place is free");
    gate.finish(a, 400);
    let polled = gate.poll(400);
    assert_eq!(polled.start.len(), 1);
    assert!(polled.expired.is_empty());
    assert_eq!(gate.counts.longest_wait_ms, 400);
    gate.finish(b, 500);
    assert_eq!(gate.running(), 1);
}

#[test]
fn only_past_the_deadline_is_a_query_answered_with_retry_after() {
    let mut gate = gate(1, 10, 10);
    let running = ticket(gate.admit(Lane::Read, 0));
    let waiting = ticket(gate.admit(Lane::Read, 1_000));
    assert!(gate.poll(5_999).expired.is_empty(), "4.999 s of waiting is inside the deadline");
    let polled = gate.poll(6_000);
    assert_eq!(polled.expired.len(), 1);
    assert_eq!(polled.expired[0].0, waiting);
    assert!((1..=30).contains(&polled.expired[0].1));
    assert!(polled.start.is_empty());
    gate.finish(running, 6_100);
    assert_eq!(gate.poll(6_100), Polled::default(), "the expired query does not run later");
    assert_eq!(gate.counts.expired, 1);
}

#[test]
fn a_full_queue_answers_at_once_and_the_queue_never_grows_past_its_cap() {
    let mut gate = gate(1, 3, 2);
    gate.admit(Lane::Read, 0);
    for _ in 0..3 {
        assert!(matches!(gate.admit(Lane::Read, 0), Admit::Queued(_)));
    }
    for _ in 0..100 {
        assert!(matches!(gate.admit(Lane::Read, 0), Admit::Busy { retry_after_s } if (1..=30).contains(&retry_after_s)));
    }
    assert_eq!(gate.waiting(), (3, 0));
    assert_eq!(gate.counts.busy, 100);
}

#[test]
fn writes_start_in_the_order_they_came_and_before_the_reads_that_wait() {
    let mut gate = gate(1, 10, 10);
    let first = ticket(gate.admit(Lane::Read, 0));
    let r1 = ticket(gate.admit(Lane::Read, 1));
    let w1 = ticket(gate.admit(Lane::Write, 2));
    let w2 = ticket(gate.admit(Lane::Write, 3));
    let mut order = Vec::new();
    let mut now = 10;
    let mut current = first;
    for _ in 0..3 {
        gate.finish(current, now);
        let polled = gate.poll(now);
        assert_eq!(polled.start.len(), 1);
        current = polled.start[0];
        order.push(current);
        now += 10;
    }
    assert_eq!(order, [w1, w2, r1]);
}

#[test]
fn a_new_write_never_passes_a_write_that_waits() {
    let mut gate = gate(2, 10, 10);
    let a = ticket(gate.admit(Lane::Write, 0));
    let b = ticket(gate.admit(Lane::Write, 0));
    let waiting = gate.admit(Lane::Write, 1);
    assert!(matches!(waiting, Admit::Queued(_)));
    gate.finish(a, 5);
    // A place is free, but a write waits: the new write queues behind it.
    assert!(matches!(gate.admit(Lane::Write, 5), Admit::Queued(_)));
    let polled = gate.poll(5);
    assert_eq!(polled.start, [ticket(waiting)]);
    gate.finish(b, 6);
}

#[test]
fn a_cancelled_query_leaves_the_queue_and_unknown_tickets_change_nothing() {
    let mut gate = gate(1, 10, 10);
    let running = ticket(gate.admit(Lane::Read, 0));
    let queued = ticket(gate.admit(Lane::Read, 0));
    gate.cancel(queued);
    gate.cancel(999);
    gate.finish(999, 1);
    assert_eq!(gate.running(), 1);
    gate.finish(running, 1);
    assert_eq!(gate.poll(1), Polled::default());
}

#[test]
fn the_settings_are_capped_and_retry_after_follows_the_pace() {
    let hard = Settings { max_running: 0, max_queued_reads: usize::MAX, max_queued_writes: usize::MAX, deadline_ms: u64::MAX, max_retry_after_s: 0 }.capped();
    assert_eq!((hard.max_running, hard.max_queued_reads, hard.deadline_ms, hard.max_retry_after_s), (1, Settings::HARD.max_queued_reads, 60_000, 1));
    let mut gate = gate(1, 1_000, 10);
    for at in 0..50 {
        let run = ticket(gate.admit(Lane::Read, at * 1_000));
        gate.finish(run, at * 1_000 + 900);
    }
    gate.admit(Lane::Read, 100_000);
    for _ in 0..20 {
        gate.admit(Lane::Read, 100_000);
    }
    let retry = gate.retry_after_s();
    assert!((15..=30).contains(&retry), "21 queries at about 0.9 s each on one place: {retry}");
}

#[test]
fn a_storm_of_hostile_calls_keeps_every_cap() {
    let mut gate = gate(4, 32, 8);
    let mut live: Vec<u64> = Vec::new();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for now in 0..20_000u64 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        match state % 5 {
            0 | 1 => match gate.admit(if state % 3 == 0 { Lane::Write } else { Lane::Read }, now) {
                Admit::Run(ticket) => live.push(ticket),
                Admit::Queued(_) | Admit::Busy { .. } => {}
            },
            2 => {
                if let Some(ticket) = live.pop() {
                    gate.finish(ticket, now);
                }
            }
            3 => gate.cancel(state),
            _ => live.extend(gate.poll(now).start),
        }
        let (reads, writes) = gate.waiting();
        assert!(gate.running() <= 4 && reads <= 32 && writes <= 8);
    }
}
