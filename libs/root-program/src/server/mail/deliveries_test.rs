use azul_testroom::Room;

use super::*;

/// 2026-12-30T12:00:00Z
const NOW: u64 = 1_798_632_000;

#[test]
fn a_time_is_written_as_the_log_writes_it() {
    for (seconds, text) in [(0, "1970-01-01T00:00:00"), (951_782_400, "2000-02-29T00:00:00"), (4_107_542_399, "2100-02-28T23:59:59"), (NOW, "2026-12-30T12:00:00"), (NOW - DAY, "2026-12-29T12:00:00")] {
        assert_eq!(utc(seconds), text);
    }
}

#[test]
fn the_mail_of_the_last_day_is_counted_over_all_files() {
    let room = Room::new("mail-deliveries");
    let line = |time: &str, event: &str| format!("{time}Z INFO A text ({event}) queueId = 7, code = 250\n");
    let today = [
        line("2026-12-30T09:00:00", "delivery.delivered"),
        line("2026-12-30T09:00:01", "delivery.delivered"),
        line("2026-12-30T09:00:01", "delivery.start-tls-disabled"),
        line("2026-12-30T09:00:02", "queue.rescheduled"),
        line("2026-12-30T09:00:03", "delivery.dsn-perm-fail"),
        line("2026-12-30T09:00:03", "smtp.ehlo"),
        "not a line of the log (delivery.delivered)\n".to_string(),
        // the last one is cut
        "2026-12-30T10:00:00Z INFO Message (delivery.delivered) queueId".to_string(),
    ];
    fs::write(room.join("stalwart.log.2026-12-30"), today.concat()).unwrap();
    fs::write(room.join("stalwart.log.2026-12-29"), line("2026-12-29T11:59:59", "delivery.delivered") + &line("2026-12-29T12:00:00", "delivery.delivered")).unwrap();
    fs::write(room.join("other.log"), line("2026-12-30T09:00:00", "delivery.delivered")).unwrap();
    assert_eq!(count(&room, NOW).unwrap(), Deliveries { delivered: 4, plain: 1, deferred: 1, bounced: 1 });
}

/// The answer of another mail server is a part of the line.
#[test]
fn what_others_write_into_a_line_is_not_counted() {
    let line = b"2026-12-30T09:00:00Z INFO Refused (delivery.rcpt-to-rejected) details = \"550 (delivery.delivered) (delivery.delivered)\"";
    assert_eq!(event(line), Some(&b"delivery.rcpt-to-rejected"[..]));
    assert_eq!(event(b"2026-12-30T09:00:00Z INFO A text (with a word) (queue.rescheduled) x"), Some(&b"queue.rescheduled"[..]));
    assert_eq!(event(b"2026-12-30T09:00:00Z INFO (no end"), None);
}

#[test]
fn a_very_long_line_is_one_line() {
    let long = [&b"2026 (a.b) "[..], &vec![b'x'; 100_000][..], b"\nsecond\n"].concat();
    let mut seen = Vec::new();
    each_line(&mut BufReader::with_capacity(100, &long[..]), &mut |line| seen.push((line.len(), line.starts_with(b"2026")))).unwrap();
    assert_eq!(seen, [(LINE_MOST, true), (6, false), (0, false)]);
}

/// The folder belongs to the mail server. A link in it leads to no other file, and then there is no number at all.
#[test]
fn a_link_in_the_folder_is_not_followed_and_a_missing_folder_is_no_zero() {
    let room = Room::new("mail-deliveries-link");
    fs::create_dir(room.join("log")).unwrap();
    fs::write(room.join("secret"), "2026-12-30T09:00:00Z INFO x (delivery.delivered) x\n").unwrap();
    std::os::unix::fs::symlink(room.join("secret"), room.join("log/stalwart.log.2026-12-30")).unwrap();
    assert!(count(&room.join("log"), NOW).is_err());
    assert!(count(&room.join("nowhere"), NOW).is_err());
}
