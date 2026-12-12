use super::*;

fn healthy() -> Health {
    Health {
        boot: "first".to_string(),
        oom_kills: Some(3),
        free_kb: Some(10_000_000),
    }
}

fn after(now: Health, job: Option<Status>) -> Reason {
    reason(Some(&healthy()), Some(&now), job)
}

#[test]
fn a_node_that_does_not_answer_is_unreachable() {
    assert_eq!(reason(Some(&healthy()), None, None), Reason::Unreachable);
}

#[test]
fn a_new_boot_id_means_it_rebooted() {
    let now = Health { boot: "second".to_string(), oom_kills: Some(0), ..healthy() };
    assert_eq!(after(now, Some(Status::Lost)), Reason::Rebooted);
}

#[test]
fn one_more_process_killed_for_memory_means_out_of_memory() {
    let now = Health { oom_kills: Some(4), ..healthy() };
    assert_eq!(after(now, Some(Status::Lost)), Reason::OutOfMemory);
}

#[test]
fn a_full_disk_is_named() {
    let now = Health { free_kb: Some(12), ..healthy() };
    assert_eq!(after(now, None), Reason::DiskFull);
}

#[test]
fn the_job_tells_a_dead_process_from_a_dropped_connection() {
    assert_eq!(after(healthy(), Some(Status::Lost)), Reason::ProcessDied);
    assert_eq!(after(healthy(), Some(Status::Running)), Reason::ConnectionDropped);
    assert_eq!(after(healthy(), Some(Status::Passed)), Reason::ConnectionDropped);
}

#[test]
fn with_nothing_to_go_by_the_reason_is_unknown() {
    assert_eq!(after(healthy(), None), Reason::Unknown);
    assert_eq!(reason(None, Some(&Health::default()), None), Reason::Unknown);
}

#[test]
fn health_is_read_from_the_lines_of_the_script() {
    let read = Health::parse("boot=first\noom=3\nfree=10000000\n");
    assert_eq!(read, healthy());
    // a system without these files
    assert_eq!(Health::parse("boot=\noom=\nfree=\n"), Health::default());
}
