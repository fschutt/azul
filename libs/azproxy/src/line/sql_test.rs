use std::cell::RefCell;

use super::*;

/// Finds the text "SELECT id FROM t WHERE a = ?"; refuses all others.
struct Found(RefCell<Vec<String>>);

impl Names for Found {
    fn named(&self, text: &str) -> Result<Call, RelayError> {
        self.0.borrow_mut().push(text.to_string());
        match text {
            "SELECT id FROM t WHERE a = 'x'" => Ok(Call { handle: "feed".into(), values: vec![Some(BindValue::Text("x".into()))] }),
            "SELECT id FROM t WHERE a = ?" => Ok(Call { handle: "feed".into(), values: vec![None] }),
            _ => Err(RelayError::Denied { code: "AZ_DENIED_TEXT", message: "raw SQL text is disabled; use statement handles".into() }),
        }
    }
}

fn names() -> Found {
    Found(RefCell::default())
}

fn command(kind: u8, rest: &[u8]) -> Vec<u8> {
    let len = (rest.len() + 1).to_le_bytes();
    [&[len[0], len[1], len[2], 0, kind], rest].concat()
}

/// The packets of an answer: their numbers have to follow each other from `first`.
fn packets(bytes: &[u8], first: u8) -> Vec<Vec<u8>> {
    let (mut at, mut seq, mut out) = (0, first, Vec::new());
    while at < bytes.len() {
        let len = usize::from(bytes[at]) | usize::from(bytes[at + 1]) << 8 | usize::from(bytes[at + 2]) << 16;
        assert_eq!(bytes[at + 3], seq, "packet {}", out.len());
        out.push(bytes[at + 4..at + 4 + len].to_vec());
        at += 4 + len;
        seq = seq.wrapping_add(1);
    }
    out
}

fn hello(database: &str, flags: u32) -> Vec<u8> {
    let mut body = flags.to_le_bytes().to_vec();
    body.extend_from_slice(&[0; 4]);
    body.push(45);
    body.extend_from_slice(&[0; 23]);
    body.extend_from_slice(b"anybody\0\x14");
    body.extend_from_slice(&[7; 20]);
    body.extend_from_slice(database.as_bytes());
    body.push(0);
    body.extend_from_slice(b"mysql_native_password\0");
    let len = body.len().to_le_bytes();
    [&[len[0], len[1], len[2], 1], body.as_slice()].concat()
}

fn ready() -> Session {
    let (mut session, greeting) = Session::new("main", 9, *b"abcdefghijklmnopqrst");
    assert_eq!(packets(&greeting, 0)[0][0], 10);
    session.feed(&hello("wordpress", OFFERED));
    let Some(Step::Send(ok)) = session.next(&names(), &mut 1_000) else { panic!() };
    assert_eq!(packets(&ok, 2), [vec![0, 0, 0, 2, 0, 0, 0]]);
    session
}

fn say(session: &mut Session, kind: u8, rest: &[u8]) -> Option<Step> {
    session.feed(&command(kind, rest));
    session.next(&names(), &mut 1_000)
}

fn number(packet: &[u8]) -> u16 {
    assert_eq!(packet[0], 0xFF, "{packet:?}");
    u16::from_le_bytes([packet[1], packet[2]])
}

fn sent(step: Option<Step>) -> Vec<Vec<u8>> {
    match step {
        Some(Step::Send(bytes)) => packets(&bytes, 1),
        other => panic!("{other:?}"),
    }
}

fn result(columns: &[(&str, &str)], rows: Vec<Vec<BindValue>>) -> QueryResult {
    QueryResult { columns: columns.iter().map(|(name, kind)| Column { name: (*name).into(), org_name: "secret_name".into(), sql_type: (*kind).into() }).collect(), rows, affected: 0, last_insert_id: None, truncated: false, found: None, held: Vec::new() }
}

#[test]
fn a_call_runs_with_its_values_and_its_rows_come_back_as_text() {
    let mut session = ready();
    assert_eq!(say(&mut session, COM_QUERY, b"CALL az_feed('a@b.c', 5)"), Some(Step::Run { handle: "feed".into(), args: vec![BindValue::Text("a@b.c".into()), BindValue::Int(5)] }));
    // The next command waits for the answer.
    assert_eq!(say(&mut session, COM_PING, b""), None);
    let bytes = session.answered(Ok(result(&[("id", "INT"), ("title", "VARCHAR")], vec![vec![BindValue::Int(-7), BindValue::Text("ä".into())], vec![BindValue::Null, BindValue::Text(String::new())]])));
    let got = packets(&bytes, 1);
    assert_eq!(got.len(), 7);
    assert_eq!(got[0], [2]);
    assert!(got[1].windows(2).any(|pair| pair == b"id") && got[1][got[1].len() - 6] == TYPE_LONGLONG);
    assert_eq!(got[3], [0xFE, 0, 0, 2, 0]);
    assert_eq!((got[4].as_slice(), got[5].as_slice()), (&b"\x02-7\x02\xc3\xa4"[..], &b"\xfb\x00"[..]));
    assert!(!bytes.windows(11).any(|part| part == b"secret_name"), "the name of the column in its table stays here");
    assert!(matches!(session.next(&names(), &mut 1_000), Some(Step::Send(_))), "the ping");
}

#[test]
fn a_text_goes_nowhere_but_to_the_list() {
    let mut session = ready();
    let names = names();
    session.feed(&command(COM_QUERY, b"SELECT id FROM t WHERE a = 'x'"));
    assert_eq!(session.next(&names, &mut 1_000), Some(Step::Run { handle: "feed".into(), args: vec![BindValue::Text("x".into())] }));
    let _ = session.answered(Ok(result(&[], vec![])));
    for text in [&b"DROP TABLE t"[..], b"SELECT 1; DROP TABLE t", b"SELECT * FROM users", b"\xff\xfe", b"CALL az_feed(SLEEP(5))", b"CALL other()", b"LOAD DATA LOCAL INFILE 'x' INTO TABLE t", b""] {
        session.feed(&command(COM_QUERY, text));
        let packet = sent(session.next(&names, &mut 1_000)).remove(0);
        let text = String::from_utf8_lossy(&packet[9..]).to_string();
        assert!(matches!(number(&packet), 1142 | 1210) && text.starts_with("AZ_"), "{text}");
    }
    assert!(names.0.borrow().iter().all(|text| !text.contains("SLEEP")));
}

#[test]
fn a_prepared_call_takes_typed_values() {
    let mut session = ready();
    let got = sent(say(&mut session, COM_STMT_PREPARE, b"CALL az_feed(?, 'x', ?, ?, ?, ?)"));
    assert_eq!((got.len(), &got[0][..]), (7, &[0, 1, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0][..]));
    let mut run = 1u32.to_le_bytes().to_vec();
    run.extend_from_slice(&[0, 1, 0, 0, 0]);
    // The third is NULL. Types: 64 bits, text, NULL, double, one byte without a sign.
    run.push(0b100);
    run.push(1);
    run.extend_from_slice(&[8, 0, 0xFD, 0, 6, 0, 5, 0, 1, 0x80]);
    run.extend_from_slice(&(-3i64).to_le_bytes());
    run.extend_from_slice(b"\x02hi");
    run.extend_from_slice(&1.5f64.to_le_bytes());
    run.push(200);
    let wanted = vec![BindValue::Int(-3), BindValue::Text("x".into()), BindValue::Text("hi".into()), BindValue::Null, BindValue::Float(1.5), BindValue::Int(200)];
    assert_eq!(say(&mut session, COM_STMT_EXECUTE, &run), Some(Step::Run { handle: "feed".into(), args: wanted }));
    let rows = vec![vec![BindValue::Int(258), BindValue::Null, BindValue::Float(2.5), BindValue::Text("t".into())]];
    let got = packets(&session.answered(Ok(result(&[("a", "INT"), ("b", "INT"), ("c", "DOUBLE"), ("d", "DATETIME")], rows))), 1);
    // The map of NULL begins at its third bit.
    let row = [&[0, 0b1000][..], &258i64.to_le_bytes(), &2.5f64.to_le_bytes(), b"\x01t"].concat();
    assert_eq!(got[6], row);
    // Again without the types: the ones of before count.
    let again = [&1u32.to_le_bytes()[..], &[0, 1, 0, 0, 0, 0b11111, 0]].concat();
    assert!(matches!(say(&mut session, COM_STMT_EXECUTE, &again), Some(Step::Run { .. })));
    let _ = session.answered(Err(RelayError::Busy { retry_after_s: 2 }));
    session.feed(&command(COM_STMT_CLOSE, &1u32.to_le_bytes()));
    assert_eq!((session.next(&names(), &mut 1_000), session.kept), (None, 0));
    assert_eq!(number(&sent(say(&mut session, COM_STMT_EXECUTE, &again))[0]), 1243);
}

#[test]
fn an_execution_that_is_cut_or_wrong_is_an_error_and_never_a_statement() {
    let mut session = ready();
    sent(say(&mut session, COM_STMT_PREPARE, b"CALL az_feed(?, ?)"));
    let head = [&1u32.to_le_bytes()[..], &[0, 1, 0, 0, 0]].concat();
    let whole = [&head[..], &[0, 1, 8, 0, 0xFD, 0], &5i64.to_le_bytes(), b"\x01a"].concat();
    for end in 0..whole.len() {
        let packet = sent(say(&mut session, COM_STMT_EXECUTE, &whole[..end])).remove(0);
        assert!(matches!(number(&packet), 1210 | 1243), "{end}");
    }
    let more = [&whole[..], b"x"].concat();
    assert_eq!(number(&sent(say(&mut session, COM_STMT_EXECUTE, &more))[0]), 1210);
    // A date in its own form, a text of 2^64 bytes, a number that is none.
    for bad in [&[0, 1, 10, 0, 0xFD, 0, 4, 1, 1, 1, 1, 1, b'a'][..], &[0, 1, 1, 0, 0xFD, 0, 5, 0xFE, 255, 255, 255, 255, 255, 255, 255, 255], &[0, 1, 5, 0, 0xFD, 0, 0, 0, 0, 0, 0, 0, 0xF8, 0x7F, 1, b'a']] {
        assert_eq!(number(&sent(say(&mut session, COM_STMT_EXECUTE, &[&head[..], bad].concat()))[0]), 1210, "{bad:?}");
    }
    assert!(matches!(say(&mut session, COM_STMT_EXECUTE, &whole), Some(Step::Run { .. })));
}

#[test]
fn values_in_pieces_are_put_together_and_capped() {
    let mut session = ready();
    sent(say(&mut session, COM_STMT_PREPARE, b"CALL az_feed(?, ?)"));
    let piece = |at: u16, bytes: &[u8]| [&1u32.to_le_bytes()[..], &at.to_le_bytes(), bytes].concat();
    assert_eq!(say(&mut session, COM_STMT_SEND_LONG_DATA, &piece(1, b"ab")), None);
    assert_eq!(say(&mut session, COM_STMT_SEND_LONG_DATA, &piece(1, b"cd")), None);
    let run = [&1u32.to_le_bytes()[..], &[0, 1, 0, 0, 0, 0, 1, 1, 0, 0xFB, 0, 7]].concat();
    assert_eq!(say(&mut session, COM_STMT_EXECUTE, &run), Some(Step::Run { handle: "feed".into(), args: vec![BindValue::Int(7), BindValue::Text("abcd".into())] }));
    let _ = session.answered(Ok(result(&[], vec![])));
    let kept = session.kept;
    for _ in 0..10 {
        assert_eq!(say(&mut session, COM_STMT_SEND_LONG_DATA, &piece(1, &vec![1; 200_000])), None);
    }
    assert!(session.kept <= MOST_KEPT);
    assert_eq!(number(&sent(say(&mut session, COM_STMT_EXECUTE, &run))[0]), 1105);
    assert_eq!(session.kept, kept);
    // A place that is not there.
    assert_eq!(say(&mut session, COM_STMT_SEND_LONG_DATA, &piece(9, b"x")), None);
    assert_eq!(number(&sent(say(&mut session, COM_STMT_EXECUTE, &run))[0]), 1105);
}

#[test]
fn many_prepared_statements_end_at_a_cap() {
    let mut session = ready();
    for _ in 0..MOST_PREPARED {
        assert_eq!(sent(say(&mut session, COM_STMT_PREPARE, b"CALL az_feed()"))[0][0], 0);
    }
    assert_eq!(number(&sent(say(&mut session, COM_STMT_PREPARE, b"CALL az_feed()"))[0]), 1461);
    assert_eq!(sent(say(&mut session, COM_RESET_CONNECTION, b""))[0][0], 0);
    assert_eq!(sent(say(&mut session, COM_STMT_PREPARE, b"CALL az_feed()"))[0][0], 0);
    let long = [b"CALL az_feed('".as_slice(), &vec![b'a'; 200_000], b"')"].concat();
    let made = (0..20).filter(|_| sent(say(&mut session, COM_STMT_PREPARE, &long))[0][0] == 0).count();
    assert_eq!(made, 5);
    // Short in the text and long in the memory.
    let mut session = ready();
    let many = format!("CALL az_feed({}0)", "0,".repeat(1_023));
    let made = (0..200).filter(|_| sent(say(&mut session, COM_STMT_PREPARE, many.as_bytes()))[0][0] == 0).count();
    assert!((20..=32).contains(&made), "{made}");
    assert!(session.size() >= made * 32 * 1_024);
}

/// Commands without an answer: a page has its share of the thread and then waits, and each of them costs its own bytes.
#[test]
fn a_flood_of_small_commands_is_worked_off_in_turns() {
    let mut session = ready();
    session.feed(&command(COM_STMT_CLOSE, b"").repeat(13_107));
    let (mut turns, mut used) = (0, 0);
    loop {
        let mut left = 256;
        assert_eq!(session.next(&names(), &mut left), None);
        used += session.take_used();
        turns += 1;
        if left > 0 {
            break;
        }
    }
    assert_eq!((turns, used, session.progress()), (52, 65_535 + ready().take_used(), (13_108, false)));
    // A long text takes more of the turn than a short one.
    session.feed(&command(COM_QUERY, &[b'x'; 16_000]));
    let mut left = 256;
    let _ = session.next(&names(), &mut left);
    assert_eq!(left, 193);
}

#[test]
fn a_long_command_gets_the_credit_it_needs_and_one_over_the_cap_ends_it() {
    let mut session = ready();
    let _ = session.take_used();
    let text = [b"CALL az_feed('".as_slice(), &vec![b'a'; 200_000], b"')"].concat();
    let bytes = command(COM_QUERY, &text);
    let (mut credit, mut at, mut step) = (65_536usize, 0, None);
    while at < bytes.len() {
        let count = credit.min(bytes.len() - at).min(16_000);
        assert!(count > 0, "the stream stands still at {at}");
        session.feed(&bytes[at..at + count]);
        at += count;
        credit -= count;
        step = session.next(&names(), &mut 1_000);
        credit += session.take_used();
    }
    assert!(matches!(step, Some(Step::Run { .. })));
    assert_eq!(credit, 65_536, "all of it came back");
    // While the gate works nothing is given back.
    session.feed(&[0; 1_000]);
    assert_eq!((session.next(&names(), &mut 1_000), session.take_used()), (None, 0));
    let mut session = ready();
    let size = (MOST_COMMAND + 1).to_le_bytes();
    session.feed(&[size[0], size[1], size[2], 0]);
    assert_eq!(number(&sent(session.next(&names(), &mut 1_000))[0]), 1153);
    assert_eq!(say(&mut session, COM_PING, b""), None);
}

#[test]
fn commands_that_are_not_of_a_visitor_are_refused() {
    let mut session = ready();
    // SHUTDOWN, KILL, PROCESS_INFO, DEBUG, CHANGE_USER, BINLOG_DUMP, REFRESH, FIELD_LIST, SET_OPTION, FETCH, and numbers of nobody.
    for kind in [0x08u8, 0x0C, 0x0A, 0x0D, 0x11, 0x12, 0x07, 0x04, 0x1B, 0x1C, 0x00, 0x20, 0xFF] {
        assert_eq!(number(&sent(say(&mut session, kind, b"x"))[0]), 1047, "{kind}");
    }
    assert_eq!(number(&sent(say(&mut session, COM_INIT_DB, b"mysql"))[0]), 1044);
    assert_eq!(sent(say(&mut session, COM_INIT_DB, b"wordpress"))[0][0], 0);
    assert_eq!(say(&mut session, COM_QUIT, b""), Some(Step::Over));
    assert_eq!(say(&mut session, COM_PING, b""), None);
}

/// WordPress signs in without a name and names the database after that.
#[test]
fn the_first_name_of_the_database_is_the_one_of_the_app() {
    let (mut session, _) = Session::new("main", 1, [b'x'; 20]);
    session.feed(&hello("", OFFERED));
    let Some(Step::Send(ok)) = session.next(&names(), &mut 1_000) else { panic!() };
    assert_eq!(packets(&ok, 2)[0][0], 0);
    assert_eq!(sent(say(&mut session, COM_INIT_DB, b"site"))[0][0], 0);
    assert_eq!(sent(say(&mut session, COM_INIT_DB, b"site"))[0][0], 0);
    assert_eq!(number(&sent(say(&mut session, COM_INIT_DB, b"mysql"))[0]), 1044);
    let (mut session, _) = Session::new("main", 1, [b'x'; 20]);
    session.feed(&hello("", OFFERED));
    session.next(&names(), &mut 1_000);
    assert_eq!(number(&sent(say(&mut session, COM_INIT_DB, &[b'x'; MOST_NAME + 1]))[0]), 1102, "longer than MySQL has them");
}

#[test]
fn a_sign_in_that_is_none_ends_it() {
    let bad: [Vec<u8>; 5] = [vec![1, 0, 0, 1, 0], [&[32, 0, 0, 1][..], &(OFFERED | CLIENT_SSL).to_le_bytes(), &[0; 28]].concat(), hello("x", 0), vec![0, 0, 0, 1], vec![0xFF, 0xFF, 0xFF, 1]];
    for bytes in bad {
        let (mut session, _) = Session::new("main", 1, [b'x'; 20]);
        session.feed(&bytes);
        let Some(Step::Send(out)) = session.next(&names(), &mut 1_000) else { panic!("{bytes:?}") };
        assert!(matches!(number(&packets(&out, 2)[0]), 1043 | 1153));
        assert_eq!(session.next(&names(), &mut 1_000), None);
    }
}

#[test]
fn errors_are_the_ones_a_program_looks_for() {
    let cases = [
        (RelayError::Backend("MySQL error 1062: Duplicate entry 'secret' for key 'x'".into()), 1062, "23000", "AZ_BACKEND_ERROR: MySQL error 1062"),
        (RelayError::Backend("MySQL error 1213: x".into()), 1213, "40001", "AZ_BACKEND_ERROR: MySQL error 1213"),
        (RelayError::Backend("strange".into()), 1105, "HY000", "AZ_BACKEND_ERROR: the database refused the statement"),
        (RelayError::Io("10.0.0.5 refused".into()), 1105, "HY000", "AZ_BACKEND_IO: the database does not answer"),
        (RelayError::RateLimited { retry_after_s: 10 }, 1226, "42000", "AZ_RATE_LIMITED: rate limited: retry after 10s"),
        (RelayError::Denied { code: "AZ_DENIED_WRITE", message: "sign in to write".into() }, 1142, "42000", "AZ_DENIED_WRITE: sign in to write"),
    ];
    for (why, code, state, text) in cases {
        let packet = error_of(&why);
        assert_eq!((number(&packet), &packet[4..9], String::from_utf8_lossy(&packet[9..]).as_ref()), (code, state.as_bytes(), text));
    }
}

#[test]
fn a_column_is_sent_as_what_all_its_cells_are() {
    let of = |kind: &str, cells: &[BindValue], binary| shape(&Column { name: "a".into(), org_name: String::new(), sql_type: kind.into() }, &cells.iter().collect::<Vec<_>>(), binary);
    let text = |text: &str| BindValue::Text(text.into());
    assert_eq!((of("BIGINT", &[BindValue::Int(1), BindValue::Null], true).kind, of("BIGINT", &[], true).kind), (TYPE_LONGLONG, TYPE_LONGLONG));
    // Above 2^63 the number comes as a text; with one below 0 beside it there is no number type for both.
    let large = text("18446744073709551615");
    assert_eq!((of("BIGINT", &[large.clone(), BindValue::Int(1)], true).kind, of("BIGINT", &[large.clone(), BindValue::Int(1)], true).flags & UNSIGNED), (TYPE_LONGLONG, UNSIGNED));
    assert_eq!(of("BIGINT", &[large, BindValue::Int(-1)], true).kind, TYPE_VAR_STRING);
    assert_eq!(of("INT", &[text("abc")], true).kind, TYPE_VAR_STRING);
    assert_eq!((of("DOUBLE", &[BindValue::Float(1.5)], true).kind, of("DOUBLE", &[text("x")], true).kind), (TYPE_DOUBLE, TYPE_VAR_STRING));
    // A database without types.
    assert_eq!((of("", &[BindValue::Int(1)], true).kind, of("TEXT", &[text("1")], true).kind, of("", &[BindValue::Int(1), text("a")], true).kind), (TYPE_LONGLONG, TYPE_VAR_STRING, TYPE_VAR_STRING));
    assert_eq!((of("BLOB", &[BindValue::Blob(vec![0xFF])], true).set, of("BLOB", &[text("a")], true).set), (BYTE_SET, TEXT_SET));
    assert_eq!((of("DATETIME", &[text("2026-01-01 00:00:00")], true).kind, of("DATETIME", &[], false).kind), (TYPE_VAR_STRING, 0x0C));
}

#[test]
fn a_double_is_written_as_the_database_writes_it() {
    // MariaDB 11.4: SELECT CAST(... AS DOUBLE).
    for (number, text) in [(1.1, "1.1"), (-0.5, "-0.5"), (0.0, "0"), (123_456_789_012_345.0, "123456789012345"), (1e14, "100000000000000"), (1e15, "1e15"), (1e300, "1e300"), (-1.5e20, "-1.5e20"), (0.0001, "0.0001"), (1e-15, "0.000000000000001"), (1.5e-16, "1.5e-16")] {
        assert_eq!(real_text(number), text);
    }
}

#[test]
fn a_write_leaves_its_id_and_a_cut_answer_its_warning() {
    let mut session = ready();
    assert!(matches!(say(&mut session, COM_QUERY, b"CALL az_feed()"), Some(Step::Run { .. })));
    let ok = packets(&session.answered(Ok(QueryResult { affected: 2, last_insert_id: Some(300), ..result(&[], vec![]) })), 1);
    assert_eq!(ok, [vec![0, 2, 0xFC, 44, 1, 2, 0, 0, 0]]);
    let got = sent(say(&mut session, COM_QUERY, b"SELECT LAST_INSERT_ID(), ROW_COUNT()"));
    assert_eq!(got[4], b"\x03300\x012");
    assert!(matches!(say(&mut session, COM_QUERY, b"CALL az_feed()"), Some(Step::Run { .. })));
    let cut = packets(&session.answered(Ok(QueryResult { truncated: true, ..result(&[("a", "INT")], vec![vec![BindValue::Int(1)]]) })), 1);
    assert_eq!(cut.last().unwrap(), &[0xFE, 1, 0, 2, 0]);
    let got = sent(say(&mut session, COM_QUERY, b"SHOW WARNINGS"));
    assert!(String::from_utf8_lossy(&got[5]).contains("AZ_LIMIT_ROWS"));
    // How many there are is not known then, and a wrong number is not said.
    assert_eq!(number(&sent(say(&mut session, COM_QUERY, b"SELECT FOUND_ROWS()"))[0]), 1105);
    for (found, text) in [(None, b"\x011"), (Some(9), b"\x019")] {
        assert!(matches!(say(&mut session, COM_QUERY, b"CALL az_feed()"), Some(Step::Run { .. })));
        let _ = session.answered(Ok(QueryResult { found, ..result(&[("a", "INT")], vec![vec![BindValue::Int(1)]]) }));
        assert_eq!(sent(say(&mut session, COM_QUERY, b"SELECT FOUND_ROWS()"))[3], text);
    }
}

#[test]
fn an_answer_over_the_cap_is_one_error() {
    let mut session = ready();
    assert!(matches!(say(&mut session, COM_QUERY, b"CALL az_feed()"), Some(Step::Run { .. })));
    let rows = (0..50).map(|_| vec![BindValue::Text("a".repeat(100_000))]).collect();
    let got = packets(&session.answered(Ok(result(&[("a", "BLOB")], rows))), 1);
    assert_eq!((got.len(), number(&got[0])), (1, 1105));
}

#[test]
fn a_transaction_is_asked_for_and_shown_in_the_status() {
    let mut session = ready();
    assert_eq!(sent(say(&mut session, COM_QUERY, b"COMMIT"))[0][0], 0);
    assert_eq!(say(&mut session, COM_QUERY, b"START TRANSACTION"), Some(Step::Turn(Turn::Begin)));
    let no = packets(&session.settled(Turn::Begin, Err(RelayError::Denied { code: "AZ_DENIED_TRANSACTION", message: "no".into() })), 1);
    assert_eq!((number(&no[0]), session.is_in_transaction()), (1142, false));
    assert_eq!(say(&mut session, COM_QUERY, b"BEGIN"), Some(Step::Turn(Turn::Begin)));
    assert_eq!(packets(&session.settled(Turn::Begin, Ok(())), 1), [vec![0, 0, 0, 1, 0, 0, 0]]);
    assert_eq!(say(&mut session, COM_RESET_CONNECTION, b""), Some(Step::Turn(Turn::Rollback)));
    let _ = session.settled(Turn::Rollback, Ok(()));
    assert!(!session.is_in_transaction());
    assert_eq!(say(&mut session, COM_QUERY, b"BEGIN"), Some(Step::Turn(Turn::Begin)));
    let _ = session.settled(Turn::Begin, Ok(()));
    let gone = session.broke(&RelayError::Timeout("x".into()));
    assert_eq!(gone[4], 0xFF);
    assert_eq!(say(&mut session, COM_PING, b""), None);
}
