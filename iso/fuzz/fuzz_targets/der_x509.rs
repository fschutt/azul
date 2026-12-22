#![no_main]
//! The DER and PEM readers of the ACME and CT code (`der`, `x509`, the CSR, the CT serial): their
//! input comes from the CA and from Turso; none may panic on any bytes (TESTREVIEW27 der.rs:6).
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    use azlin_proto::der;
    let _ = der::tlv(data);
    let _ = der::whole(data);
    let _ = der::expect(data, 0x30);
    if let Some((_, inner)) = der::tlv(data) {
        let _ = der::items(inner);
    }
    let _ = azlin_proto::acme::x509::validity(data);
    let _ = azlin_proto::acme::x509::spki(data);
    let _ = azlin_proto::acme::csr::Csr::from_der(data);
    let _ = azlin_proto::ct::cert_serial(data);
    if let Ok(text) = std::str::from_utf8(data) {
        if let Some(blocks) = der::pem_blocks(text, "CERTIFICATE") {
            for b in blocks {
                let _ = azlin_proto::acme::x509::validity(&b);
                let _ = azlin_proto::ct::cert_serial(&b);
            }
        }
    }
});
