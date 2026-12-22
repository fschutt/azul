use super::*;

fn text(value: &str) -> Option<BindValue> {
    Some(BindValue::Text(value.to_string()))
}

#[test]
fn a_call_is_read_as_a_driver_writes_it() {
    let call = read(b"CALL az_0a1b2c('a@b.c', 5, -7, NULL, 1.50, '', ?)").unwrap();
    assert_eq!(call.handle, "0a1b2c");
    assert_eq!(call.values, [text("a@b.c"), Some(BindValue::Int(5)), Some(BindValue::Int(-7)), Some(BindValue::Null), Some(BindValue::Decimal("1.50".into())), text(""), None]);
    assert_eq!(call.open(), 1);
    assert_eq!(call.filled(vec![BindValue::Int(1)]).unwrap().len(), 7);
    assert_eq!((call.filled(vec![]), call.filled(vec![BindValue::Null, BindValue::Null])), (None, None));
    assert_eq!(read(b" call AZ_ab ( ) ; ").unwrap(), Call { handle: "ab".into(), values: vec![] });
    assert_eq!(read(b"CALL az_ab(true, FALSE, 1e3, .5, 99999999999999999999, 0x4142, x'4344', _binary'E', N'F')").unwrap().values, [
        Some(BindValue::Int(1)), Some(BindValue::Int(0)), Some(BindValue::Decimal("1e3".into())), Some(BindValue::Decimal(".5".into())), Some(BindValue::Decimal("99999999999999999999".into())), text("AB"), text("CD"), text("E"), text("F"),
    ]);
}

/// The escapes of `mysqli_real_escape_string` and PDO::quote come back as they were, and a quote never ends a text early.
#[test]
fn what_a_driver_escapes_comes_back() {
    let hostile: [&[u8]; 9] = [b"O'Reilly", b"\\", b"\\'", b"a\0b\r\n\x1a\"", b"'); DROP TABLE users; --", b"\xff\xfe'", "ä€😀'".as_bytes(), b"''", b"\\\\'"];
    for bytes in hostile {
        let mut escaped = b"CALL az_ab('".to_vec();
        for byte in bytes {
            match byte {
                0 => escaped.extend_from_slice(b"\\0"),
                b'\n' => escaped.extend_from_slice(b"\\n"),
                b'\r' => escaped.extend_from_slice(b"\\r"),
                0x1a => escaped.extend_from_slice(b"\\Z"),
                b'\\' | b'\'' | b'"' => escaped.extend_from_slice(&[b'\\', *byte]),
                _ => escaped.push(*byte),
            }
        }
        escaped.extend_from_slice(b"', 2)");
        assert_eq!(read(&escaped).unwrap().values, [Some(as_value(bytes.to_vec())), Some(BindValue::Int(2))], "{bytes:?}");
    }
    assert_eq!(read(b"CALL az_ab('it''s')").unwrap().values, [text("it's")]);
    assert_eq!(read(b"CALL az_ab('50\\%')").unwrap().values, [text("50\\%")]);
}

#[test]
fn a_text_that_is_not_exactly_one_call_is_none() {
    let bad: [&[u8]; 32] = [
        b"", b"CALL", b"CALL az_", b"CALL az_()", b"CALL az_ab", b"CALL az_ab(", b"CALL az_ab(1", b"CALL az_ab(1,)", b"CALL az_ab(,1)", b"CALL az_ab(1 2)", b"CALL az_ab(1); DROP TABLE t", b"CALL az_ab(1);;", b"CALL az_ab(1) x", b"CALL other(1)",
        b"CALL db.az_ab(1)", b"CALL `az_ab`(1)", b"CALL az_a_b(1)", b"CALL az_ab(SLEEP(5))", b"CALL az_ab((SELECT 1))", b"CALL az_ab(@a)", b"CALL az_ab('a)", b"CALL az_ab('a\\')", b"CALL az_ab(1/**/)", b"CALL az_ab(1 -- \n)", b"CALL az_ab(a)",
        b"CALL az_ab(-)", b"CALL az_ab(1e)", b"CALL az_ab(.)", b"CALL az_ab(0x1)", b"CALL az_ab(0x)", b"CALL az_ab(_latin1'a')", b"SELECT 1",
    ];
    for bad in bad {
        assert_eq!(read(bad), None, "{:?}", String::from_utf8_lossy(bad));
    }
    assert!(read(format!("CALL az_ab({}1)", "1,".repeat(MOST_VALUES)).as_bytes()).is_none());
    assert!(is_call(b"  call AZ_x") && !is_call(b"CALL x") && !is_call(b"SELECT 1") && !is_call(b""));
}
