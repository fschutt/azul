use std::time::Duration;

use azul_testroom::Room;

use super::*;

/// 2026-12-30T12:00:00Z
const NOW: u64 = 1_798_632_000;

/// A file that was written at [`NOW`].
fn put(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    OpenOptions::new().write(true).open(path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(NOW)).unwrap();
}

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
    put(&room.join("stalwart.log.2026-12-30"), &today.concat());
    put(&room.join("stalwart.log.2026-12-29"), &(line("2026-12-29T11:59:59", "delivery.delivered") + &line("2026-12-29T12:00:00", "delivery.delivered")));
    put(&room.join("other.log"), &line("2026-12-30T09:00:00", "delivery.delivered"));
    assert_eq!(count(&room, NOW).unwrap(), Deliveries { delivered: 4, plain: 1, deferred: 1, bounced: 1 });
}

/// The lines were copied from the log of a real mail server (version 1.2.4, 2026-12-10).
#[test]
fn the_lines_of_a_real_log_are_counted() {
    let room = Room::new("mail-deliveries-real");
    let text: Vec<String> = REAL_LINES.iter().map(|line| line.replace("{T}", "2026-12-30T09:00:00Z")).collect();
    put(&room.join("stalwart.log.2026-12-30"), &(text.join("\n") + "\n"));
    assert_eq!(count(&room, NOW).unwrap(), Deliveries { delivered: 3, plain: 1, deferred: 4, bounced: 3 });
    assert_eq!(count(&room, NOW + DAY).unwrap(), Deliveries::default());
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
    put(&room.join("secret"), "2026-12-30T09:00:00Z INFO x (delivery.delivered) x\n");
    std::os::unix::fs::symlink(room.join("secret"), room.join("log/stalwart.log.2026-12-30")).unwrap();
    assert!(count(&room.join("log"), NOW).is_err());
    assert!(count(&room.join("nowhere"), NOW).is_err());
}

/// The log of a server, one line per entry. `{T}` is where the time of the line goes.
static REAL_LINES: [&str; 16] = [
    // delivered: the next server took the message
    "{T} INFO Message delivered (delivery.delivered) queueId = 345162112036765696, queueName = \"remote\", from = \"relay@example.test\", size = 114, total = 1, hostname = \"127.0.0.1\", to = \"friend@outside.invalid\", code = 250, details = \"queued\", elapsed = 0ms",
    "{T} INFO Message delivered (delivery.delivered) queueId = 345162202239470080, queueName = \"remote\", from = \"relay@example.test\", size = 114, total = 1, hostname = \"127.0.0.1\", to = \"friend@outside.invalid\", code = 250, details = \"queued\", elapsed = 0ms",
    "{T} INFO Message delivered (delivery.delivered) queueId = 345162221099158528, queueName = \"remote\", from = \"relay@example.test\", size = 114, total = 1, hostname = \"127.0.0.1\", to = \"friend@outside.invalid\", code = 250, details = \"queued\", elapsed = 0ms",
    // given up for good: no STARTTLS when it is required, a 554, an address without MX
    "{T} INFO DSN permanent failure notification (delivery.dsn-perm-fail) queueId = 345161973790409216, queueName = \"remote\", from = \"relay@example.test\", size = 114, to = \"friend@outside.invalid\", hostname = \"127.0.0.1\", details = \"TLS error: STARTTLS not advertised by host.\", total = 0",
    "{T} INFO DSN permanent failure notification (delivery.dsn-perm-fail) queueId = 345162169700058624, queueName = \"remote\", from = \"relay@example.test\", size = 114, to = \"friend@outside.invalid\", hostname = \"127.0.0.1\", details = \"Unexpected response for RCPT TO:<friend@outside.invalid>: Code: 554, Enhanced code: 5.7.1, Message: sender address not verified\", total = 0",
    "{T} INFO DSN permanent failure notification (delivery.dsn-perm-fail) queueId = 345162231631056384, queueName = \"remote\", from = \"relay@example.test\", size = 114, to = \"friend@outside.invalid\", hostname = \"outside.invalid\", details = \"DNS lookup failed: no MX record found.\", total = 0",
    // waits for another attempt: a refused STARTTLS, a certificate, a login, a 451
    "{T} INFO Message rescheduled for delivery (queue.rescheduled) queueId = 345162005113472512, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, nextRetry = 2026-12-10T01:29:49Z, nextDsn = 2026-12-11T01:27:49Z, expires = 2026-12-13T01:27:49Z",
    "{T} INFO Message rescheduled for delivery (queue.rescheduled) queueId = 345162020342990848, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, nextRetry = 2026-12-10T01:29:56Z, nextDsn = 2026-12-11T01:27:56Z, expires = 2026-12-13T01:27:56Z",
    "{T} INFO Message rescheduled for delivery (queue.rescheduled) queueId = 345162130808373760, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, nextRetry = 2026-12-10T01:30:49Z, nextDsn = 2026-12-11T01:28:49Z, expires = 2026-12-13T01:28:49Z",
    "{T} INFO Message rescheduled for delivery (queue.rescheduled) queueId = 345162150773261312, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, nextRetry = 2026-12-10T01:30:59Z, nextDsn = 2026-12-11T01:28:59Z, expires = 2026-12-13T01:28:59Z",
    // without TLS: written at debug level only
    "{T} DEBUG STARTTLS unavailable (delivery.start-tls-unavailable) queueId = 345163572608765440, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, domain = \"outside.invalid\", hostname = \"127.0.0.1\", code = (null), details = \"STARTTLS was not advertised by host\", elapsed = 0ms",
    // the lines that come before or beside those, and that are not counted
    "{T} INFO STARTTLS error (delivery.start-tls-error) queueId = 345162020342990848, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, domain = \"outside.invalid\", hostname = \"127.0.0.1\", reason = SMTP error occurred (smtp.error) { details = \"TLS Error\", reason = \"invalid peer certificate: UnknownIssuer\" }, elapsed = 4ms",
    "{T} INFO SMTP authentication failed (delivery.auth-failed) queueId = 345162130808373760, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, hostname = \"127.0.0.1\", causedBy = SMTP error occurred (smtp.error) { details = \"SMTP Authentication Failed\", code = 535, reason = \"Authentication credentials invalid\" }, elapsed = 0ms",
    "{T} INFO SMTP RCPT TO rejected (delivery.rcpt-to-rejected) queueId = 345162150773261312, queueName = \"remote\", from = \"relay@example.test\", size = 114, total = 1, hostname = \"127.0.0.1\", to = \"friend@outside.invalid\", code = 451, details = \"greylisted, try again later\", elapsed = 0ms",
    "{T} INFO MX record lookup failed (delivery.mx-lookup-failed) queueId = 345162231631056384, queueName = \"remote\", from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, total = 1, domain = \"outside.invalid\", details = \"No MX records were found, attempting implicit MX.\", elapsed = 0ms",
    "{T} INFO Queued message submission for delivery (queue.authenticated-message-queued) listenerId = \"submission\", localPort = 587, remoteIp = 127.0.0.1, remotePort = 34490, queueId = 345161253961859584, from = \"relay@example.test\", to = [\"friend@outside.invalid\"], size = 114, nextRetry = 2026-12-10T01:21:51Z, nextDsn = 2026-12-11T01:21:51Z, expires = 2026-12-13T01:21:51Z",
];
