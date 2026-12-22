#![no_main]
//! Hrana pipeline results: any JSON becomes a `Rows` without panicking, and every accessor is total.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else { return };
    let rows = azlin_proto::hrana::rows_from_json(&v);
    for row in rows.iter() {
        for col in &rows.cols {
            let _ = row.opt_i64(col);
            let _ = row.opt_str(col);
            let _ = row.bool(col);
            let _ = row.blob(col);
        }
    }
    let _ = azlin_proto::hrana::Value::from_json(&v).to_json();
    if let Some(s) = v.as_str() {
        let _ = azlin_proto::hrana::split_sql(s);
        let _ = azlin_proto::hrana::normalize_url(s);
    }
});
