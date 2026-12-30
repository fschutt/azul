//! The counts of the delivery panel against lines of a real Stalwart 1.2.4. The lines below were
//! copied from the log of the server on a CI runner (`azworkspace-vmrelay`, 2026-12-10). The mail had
//! gone through a relay that took it, and through relays that refused the login, said 451, said 554,
//! offered no STARTTLS or had a bad certificate; one address had no MX record. Only the time at the
//! start of each line is replaced, by a time inside the window of the test.

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{
    io::Write,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use azul_storage::testing::TempDir;

use super::*;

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

/// A time as the server writes it (UTC, seconds, `Z`), `seconds_ago` seconds before now.
fn stamp(seconds_ago: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let seconds = now.saturating_sub(seconds_ago);
    let (days, rest) = (i64::try_from(seconds / 86_400).unwrap_or(0), seconds % 86_400);
    // the civil date of a day count (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = if month_part < 10 { month_part + 3 } else { month_part - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

/// The log lines with the time of `seconds_ago` at their start.
fn lines_at(seconds_ago: u64) -> String {
    REAL_LINES.iter().map(|line| format!("{}\n", line.replace("{T}", &stamp(seconds_ago)))).collect()
}

/// Whether this computer can run the script: a shell, `find`, `awk`, and a `date` that takes `-d`.
fn tools() -> bool {
    let there = Command::new("sh").arg("-c").arg("command -v find >/dev/null && command -v awk >/dev/null && date -u -d '1 hour ago' +%s >/dev/null 2>&1").status().is_ok_and(|s| s.success());
    if !there {
        leave_out(Needs::ServerTools, "find, awk and a date that takes -d");
    }
    there
}

/// Runs the script for a log directory of the test (no root needed) and reads its answer.
fn counted(hours: u32, dir: &std::path::Path) -> Option<Delivery> {
    answer_of(&delivery_script_in(hours, &dir.display().to_string(), "AS=''"))
}

fn answer_of(script: &str) -> Option<Delivery> {
    let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    parse_delivery(&String::from_utf8_lossy(&out.stdout), &Limits::default())
}

#[test]
fn the_script_counts_the_real_lines_of_the_server_by_their_event() {
    if !tools() {
        return;
    }
    let dir = TempDir::new("reputation-log");
    std::fs::write(dir.path().join("stalwart.log.2026-12-10"), lines_at(600)).unwrap();
    // 3 delivered, 3 given up for good, 4 waiting for another attempt, 1 without TLS. The five lines that come
    // before or beside them (a STARTTLS error, a refused login, a rejected RCPT TO, a failed MX lookup, a message
    // that was queued) are not counted: each message is counted once, by its outcome
    assert_eq!(counted(24, dir.path()), Some(Delivery { delivered: 3, plain: 1, deferred: 4, bounced: 3 }));
}

#[test]
fn a_line_older_than_the_window_and_a_file_older_than_the_window_are_left_out() {
    if !tools() {
        return;
    }
    let dir = TempDir::new("reputation-log-window");
    // the file of the day holds lines of 30 hours ago and of ten minutes ago
    let mut text = lines_at(30 * 3_600);
    text.push_str(&lines_at(600));
    std::fs::write(dir.path().join("stalwart.log.2026-12-10"), &text).unwrap();
    assert_eq!(counted(24, dir.path()), Some(Delivery { delivered: 3, plain: 1, deferred: 4, bounced: 3 }), "24 hours: only the new lines");
    assert_eq!(counted(48, dir.path()), Some(Delivery { delivered: 6, plain: 2, deferred: 8, bounced: 6 }), "48 hours: both");
    // a file that was last written 20 days ago cannot hold a line of the window, whatever the lines say
    let old = dir.path().join("stalwart.log.2026-11-20");
    std::fs::write(&old, lines_at(600)).unwrap();
    let then = SystemTime::now() - std::time::Duration::from_secs(20 * 86_400);
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(then).unwrap();
    std::fs::write(dir.path().join("stalwart.log.2026-12-10"), "").unwrap();
    assert_eq!(counted(24, dir.path()), Some(Delivery::default()));
}

#[test]
fn a_log_that_cannot_be_read_is_not_a_count_of_zero() {
    if !tools() {
        return;
    }
    let dir = TempDir::new("reputation-log-none");
    assert_eq!(counted(24, dir.path()), Some(Delivery::default()), "the folder can be read, and there is no log in it");
    assert_eq!(counted(24, &dir.path().join("not-there")), None, "no folder: the server writes its log elsewhere, or nowhere");
    // make `cat` fail through its arguments, because a file without read permission would still be readable for root
    std::fs::write(dir.path().join("stalwart.log.2026-12-10"), lines_at(600)).unwrap();
    let whole = delivery_script_in(24, &dir.path().display().to_string(), "AS=''");
    assert_eq!(answer_of(&whole), Some(Delivery { delivered: 3, plain: 1, deferred: 4, bounced: 3 }));
    assert_eq!(answer_of(&whole.replace("-exec cat {} +", "-exec cat /not/there {} +")), None);
    assert_eq!(answer_of(&whole.replace("-exec cat {} +", "-exec sh -c 'cat \"$@\"; exit 1' sh {} +")), None, "read in part");
}

#[test]
fn the_script_reads_the_log_files_of_the_install_as_the_user_of_the_mail_service() {
    let script = delivery_script(24);
    assert!(script.contains("{ $AS find '/var/log/stalwart' -maxdepth 1 -type f -name 'stalwart.log*'"), "{script}");
    assert!(script.contains("AS='sudo -n -u stalwart'") && script.contains("AS='runuser -u stalwart --'"), "{script}");
    assert!(!script.contains("journalctl"), "the server writes no journal lines: the log is a file");
    assert!(script.contains("AZ-DELIVERY="));
    assert!(delivery_script(0).contains("\"1 hours ago\"") && delivery_script(1_000_000).contains("336 hours ago"));
    // the files that may hold a line of the window: the window and one more day
    assert!(delivery_script(24).contains("-mmin -2880 "), "{script}");
}

/// The tests that were in `reputation_test.rs` for the answer of the script, kept as they were.
#[test]
fn the_script_counts_the_log_files_and_its_answer_is_read_back() {
    assert_eq!(parse_delivery("noise\nAZ-DELIVERY=120 3 7 2\n", &Limits::default()), Some(Delivery { delivered: 120, plain: 3, deferred: 7, bounced: 2 }));
    assert_eq!(parse_delivery("AZ-DELIVERY=10 50 0 0\n", &Limits::default()).unwrap().plain, 10, "plain cannot exceed delivered");
    for bad in ["", "AZ-DELIVERY=", "AZ-DELIVERY=not-known", "AZ-DELIVERY=1 2 3", "AZ-DELIVERY=a b c d", "AZ-DELIVERY=1 2 3 4 5", "AZ-DELIVERY=-1 0 0 0"] {
        assert_eq!(parse_delivery(bad, &Limits::default()), None, "{bad:?}");
    }
}

#[cfg(unix)]
#[test]
fn the_script_is_valid_shell() {
    let dir = TempDir::new("reputation-script-shell");
    let path = dir.path().join("count.sh");
    std::fs::write(&path, delivery_script(24)).unwrap();
    let out = Command::new("sh").arg("-n").arg(&path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
