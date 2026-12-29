use super::*;

#[test]
fn the_timer_starts_the_door_undo_once_a_minute_and_after_a_restart() {
    let [(service, service_text), (timer, timer_text)] = units("azlin-root");
    assert_eq!((service.as_str(), timer.as_str()), ("azlin-root-undo.service", "azlin-root-undo.timer"));
    assert!(service_text.contains("\nExecStart=/usr/local/bin/azlin-root undo\n"));
    for line in ["OnUnitActiveSec=1min", "OnActiveSec=1min", "WantedBy=timers.target"] {
        assert!(timer_text.lines().any(|found| found == line), "{line}");
    }
    assert!(!timer_text.contains("OnBootSec"), "this one is over on a machine that runs, and the undo would start at once");
}

#[test]
fn a_program_that_the_system_does_not_have_is_told_apart() {
    let none: [&str; 0] = [];
    assert!(matches!(system_program("no-such-program-of-azlin", none, Duration::from_secs(1)), Read::NotThere));
    assert!(matches!(system_program("sh", none, Duration::from_secs(1)), Read::Known(_)));
}
