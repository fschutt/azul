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
pub const MAX_PEM_BYTES: usize = 64 * 1024;

/// The DER of every `-----BEGIN <label>-----` block in `pem`, in order. Blocks with another
/// label are skipped; a block whose base64 does not decode ends the list with `None`.
pub fn pem_blocks(pem: &str, label: &str) -> Option<Vec<Vec<u8>>> {
    if pem.len() > MAX_PEM_BYTES {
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
