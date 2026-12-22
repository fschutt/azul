use super::*;

const NOW: u64 = 1_797_933_600;

/// 100 micro-units for a CPU second, 10,000 for a GiB sent out; 6,000 are held.
fn meter(cores: u32) -> Meter {
    let ticket = Ticket {
        hold: "h_1".into(),
        cap_micros: 6_000,
        currency: "EUR".into(),
        class: "linux-x86-64".into(),
        cpu_s: 60,
        cpu_nanos: 100_000,
        egress_micros: 10_000,
        expires_at: NOW + 600,
    };
    Meter { ticket, stop_at: NOW + 500, cores }
}

#[test]
fn a_job_is_stopped_before_the_seconds_until_the_next_look_could_pass_the_ticket() {
    let m = meter(4);
    // the ticket pays 60 seconds; at the next look, a second away, four more may be gone
    assert_eq!(m.stop(56_000, 0, NOW, 1), None);
    assert_eq!(m.stop(56_001, 0, NOW, 1), Some(Stop::Credit));
    assert_eq!(meter(1).stop(56_001, 0, NOW, 1), None);
    // half a GiB sent out has used 5,000 of the 6,000
    assert_eq!(m.stop(6_000, 1 << 29, NOW, 1), None);
    assert_eq!(m.stop(6_001, 1 << 29, NOW, 1), Some(Stop::Credit));
    assert_eq!(m.stop(u64::MAX, u64::MAX, NOW, u64::MAX), Some(Stop::Time), "no number overflows");
}

#[test]
fn a_job_is_stopped_at_the_earlier_of_its_two_ends() {
    let m = meter(4);
    assert_eq!(m.stop(0, 0, NOW + 498, 1), None);
    assert_eq!(m.stop(0, 0, NOW + 499, 1), Some(Stop::Time));
    let late = Meter { stop_at: NOW + 9_999, ..meter(4) };
    assert_eq!(late.stop(0, 0, NOW + 599, 1), Some(Stop::Time), "the ticket ends first");
}

#[test]
fn a_receipt_counts_a_begun_second_and_never_passes_the_ticket() {
    let m = meter(4);
    assert_eq!(m.receipt(0, 0), (0, 0));
    assert_eq!(m.receipt(1, 0), (1, 0));
    assert_eq!(m.receipt(59_001, 0), (60, 0));
    assert_eq!(m.receipt(3_600_000, 0), (60, 0), "a look that came late is Azlin's loss");
    let (cpu_s, egress) = m.receipt(60_000, 1 << 29);
    assert_eq!(egress, 1 << 29);
    assert!(m.ticket.used_micros(cpu_s, egress) <= 6_000 && m.ticket.used_micros(cpu_s + 1, egress) > 6_000);
    let (cpu_s, egress) = m.receipt(u64::MAX, u64::MAX);
    assert!(m.ticket.used_micros(cpu_s, egress) <= 6_000);
}

#[test]
fn a_receipt_of_more_seconds_than_the_server_has_is_not_believed() {
    assert!(is_credible(40, 10, 4) && is_credible(48, 10, 4));
    assert!(!is_credible(49, 10, 4));
    assert!(is_credible(u64::MAX, u64::MAX, u32::MAX));
}
