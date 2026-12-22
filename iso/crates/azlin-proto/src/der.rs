//! The little DER and PEM reading the ACME code needs: certificates, CSRs and keys arrive from the
//! network or from Turso, so every read is bounds-checked and returns `None` instead of panicking.

/// One DER TLV at the start of `b`: `(total length with the header, contents)`. Lengths up to
/// 16 MiB (three length bytes), which covers every certificate and request.
pub fn tlv(b: &[u8]) -> Option<(usize, &[u8])> {
    let (len, hdr) = match *b.get(1)? {
        n if n < 0x80 => (n as usize, 2usize),
        0x81 => (*b.get(2)? as usize, 3),
        0x82 => (u16::from_be_bytes([*b.get(2)?, *b.get(3)?]) as usize, 4),
        0x83 => (
            u32::from_be_bytes([0, *b.get(2)?, *b.get(3)?, *b.get(4)?]) as usize,
            5,
        ),
        _ => return None,
    };
    let end = hdr.checked_add(len)?;
    Some((end, b.get(hdr..end)?))
}

/// The TLV at the start of `b` when its tag is `tag`: `(total length, contents)`.
pub fn expect(b: &[u8], tag: u8) -> Option<(usize, &[u8])> {
    if *b.first()? != tag {
        return None;
    }
    tlv(b)
}

/// The TLV at the start of `b` whole (header and contents).
pub fn whole(b: &[u8]) -> Option<&[u8]> {
    let (len, _) = tlv(b)?;
    b.get(..len)
}

/// Every TLV inside `contents`, in order; `None` when one does not parse.
pub fn items(contents: &[u8]) -> Option<Vec<&[u8]>> {
    let mut out = Vec::new();
    let mut rest = contents;
    while !rest.is_empty() {
        let (len, _) = tlv(rest)?;
        out.push(rest.get(..len)?);
        rest = rest.get(len..)?;
    }
    Some(out)
}

/// The most bytes of PEM text read: a certificate chain is a few KiB.
pub const MAX_PEM_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(64 * 1024);

/// The DER of every `-----BEGIN <label>-----` block in `pem`, in order. Blocks with another
/// label are skipped; a block whose base64 does not decode ends the list with `None`.
pub fn pem_blocks(pem: &str, label: &str) -> Option<Vec<Vec<u8>>> {
    if pem.len() > MAX_PEM_BYTES.to_usize() {
        return None;
    }
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let mut out = Vec::new();
    let mut rest = pem;
    while let Some(start) = rest.find(&begin) {
        let after = rest.get(start + begin.len()..)?;
        let stop = after.find(&end)?;
        let body: String = after
            .get(..stop)?
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        out.push(crate::b64_decode(&body)?);
        rest = after.get(stop + end.len()..)?;
    }
    Some(out)
}

/// `der` as a PEM block with `label`, 64 characters a line.
pub fn pem(label: &str, der: &[u8]) -> String {
    let b64 = crate::b64(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    let mut line = String::new();
    for c in b64.chars() {
        line.push(c);
        if line.len() == 64 {
            out.push_str(&line);
            out.push('\n');
            line.clear();
        }
    }
    if !line.is_empty() {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A self-signed P-256 certificate (the one `ct.rs`'s tests hold).
    const PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBiTCCAS+gAwIBAgIQChssPU5fYHGCk6S1xtfo+TAKBggqhkjOPQQDAjAcMRow
GAYDVQQDDBFuMS5zMy5leGFtcGxlLm9yZzAeFw0yNjEwMjExNzQyMTZaFw0zNjEw
MTgxNzQyMTZaMBwxGjAYBgNVBAMMEW4xLnMzLmV4YW1wbGUub3JnMFkwEwYHKoZI
zj0CAQYIKoZIzj0DAQcDQgAER8LaBxss8ZI623rQVRBcTONwtTtSgO/wiReMiV/2
Fs7DLSkpPRzoOOe2RPiQy/9TOiLTwiX9d8njVaIgIGLypqNTMFEwHQYDVR0OBBYE
FMSL5Z0vNJf/04GtH8M1eGFHfNW9MB8GA1UdIwQYMBaAFMSL5Z0vNJf/04GtH8M1
eGFHfNW9MA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwIDSAAwRQIgLmBgY8ya
zVC7bHM01T//cA+Jx/luOVo0EgH1Isze5twCIQD+ehn7yncQu+N91XMwVBXDnaHR
AKv4lQ8zTQwbcRMaWg==
-----END CERTIFICATE-----
";

    /// Every reader of DER and PEM on one input: none may panic.
    fn read_all(der: &[u8]) -> (Option<(i64, i64)>, Option<String>) {
        let _ = tlv(der);
        let _ = whole(der);
        let _ = expect(der, 0x30);
        if let Some((_, inner)) = tlv(der) {
            let _ = items(inner);
        }
        let _ = crate::acme::x509::spki(der);
        let _ = crate::acme::csr::Csr::from_der(der);
        (
            crate::acme::x509::validity(der),
            crate::ct::cert_serial(der),
        )
    }

    /// TESTREVIEW27 (der.rs:6): the DER readers on a certificate cut at every length and with
    /// every byte changed, and on lengths that claim more than there is: no panic, and a cut
    /// certificate gives no validity and no serial (only the whole one does). The PEM reader on
    /// every cut of the text likewise. Their input comes from the CA and from Turso.
    #[test]
    fn a_truncated_or_damaged_der_or_pem_never_panics_and_reads_as_nothing() {
        let der = pem_blocks(PEM, "CERTIFICATE").unwrap().remove(0);
        let (validity, serial) = read_all(&der);
        assert!(
            validity.is_some() && serial.is_some(),
            "the whole certificate reads"
        );
        for n in 0..der.len() {
            let (v, s) = read_all(&der[..n]);
            assert!(
                v.is_none() && s.is_none(),
                "cut at {n} of {} read",
                der.len()
            );
        }
        for i in 0..der.len() {
            for bit in [0x01u8, 0x80, 0xff] {
                let mut bent = der.clone();
                bent[i] ^= bit;
                let _ = read_all(&bent);
            }
        }
        // lengths that claim more than the input holds, in every length form
        let headers: [&[u8]; 8] = [
            &[0x30, 0x05, 1, 2],
            &[0x30, 0x81, 0xff, 1, 2],
            &[0x30, 0x82, 0xff, 0xff, 1],
            &[0x30, 0x83, 0xff, 0xff, 0xff, 1],
            &[0x30, 0x84, 0xff, 0xff, 0xff, 0xff],
            &[0x30, 0x80],
            &[0x30],
            &[],
        ];
        for header in headers {
            assert_eq!(tlv(header), None, "{header:?}");
            assert_eq!(
                items(header),
                if header.is_empty() {
                    Some(Vec::new())
                } else {
                    None
                }
            );
            let _ = read_all(header);
        }
        // the PEM text cut anywhere: a block or nothing, never a panic
        for n in 0..PEM.len() {
            let cut = PEM.get(..n).unwrap_or("");
            let blocks = pem_blocks(cut, "CERTIFICATE");
            if let Some(b) = blocks {
                assert!(b.len() <= 1);
            }
        }
        assert_eq!(
            pem_blocks(&"A".repeat(MAX_PEM_BYTES.to_usize() + 1), "CERTIFICATE"),
            None
        );
    }
}
