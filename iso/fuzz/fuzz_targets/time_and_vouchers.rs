#![no_main]
//! Date parsers and voucher codes on arbitrary text.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else { return };
    if let Some(t) = azlin_proto::time::parse_iso(s) {
        assert_eq!(azlin_proto::time::parse_iso(&azlin_proto::time::rfc3339(t)), Some(t));
    }
    if let Some(t) = azlin_proto::time::parse_http_date(s) {
        assert_eq!(azlin_proto::time::parse_http_date(&azlin_proto::time::http_date(t)), Some(t));
    }
    let _ = azlin_proto::time::parse_duration_secs(s);
    if let Some(n) = azlin_proto::voucher::normalize(s) {
        assert_eq!(azlin_proto::voucher::normalize(&n), Some(n.clone()));
        let _ = azlin_proto::voucher::hash(&n);
    }
});
