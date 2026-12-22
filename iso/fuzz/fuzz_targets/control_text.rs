#![no_main]
//! The control plane's text parsers (RCONTROL17 RC21): JWT expiries, the schema's columns (the
//! migrations derive from them), share links and manifests - total on any input.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = azlin_proto::share::open_manifest(&[5u8; 32], data);
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let _ = azlin_proto::hrana::jwt_exp(s);
    let _ = azlin_proto::hrana::schema_columns(s);
    let _ = azlin_proto::hrana::split_sql(s);
    let _ = azlin_proto::share::parse_link(s);
    let _ = azlin_proto::control::drive_bucket(s);
});
