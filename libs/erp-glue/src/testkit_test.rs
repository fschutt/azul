use super::*;

fn day() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2026, 10, 3).expect("a real day")
}

#[test]
fn the_fixed_clock_never_moves() {
    let clock = FixedClock::new(day(), 1_790_000_000_000);
    let boxed: Box<dyn Clock> = Box::new(clock);
    assert_eq!(boxed.today(), day());
    assert_eq!(boxed.now_ms(), 1_790_000_000_000);
    assert_eq!(boxed.today(), day());
}

#[test]
fn the_counter_gives_ids_in_order_and_never_twice() {
    let mut ids = CounterIds::new("inv");
    assert_eq!(ids.next(), "inv-1");
    assert_eq!(ids.next(), "inv-2");
    let other: &mut dyn IdSource = &mut CounterIds::new("je");
    assert_eq!(other.next(), "je-1");
}

#[test]
fn the_vec_outbox_keeps_what_was_sent() {
    let mut outbox = VecOutbox::default();
    let mail = OutgoingMailDto {
        to: vec!["erika@example.test".to_string()],
        subject: "Invoice".to_string(),
        body: "Attached.".to_string(),
        attachments: Vec::new(),
    };
    let sink: &mut dyn Outbox = &mut outbox;
    assert_eq!(sink.send(&mail), Ok(()));
    assert_eq!(outbox.sent, vec![mail]);
}
