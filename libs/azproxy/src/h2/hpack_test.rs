use super::*;

fn bytes(hex: &str) -> Vec<u8> {
    let digits: Vec<u8> = hex.bytes().filter(|byte| !byte.is_ascii_whitespace()).collect();
    digits.chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()).collect()
}

fn read(reader: &mut Reader, hex: &str) -> Vec<(String, String)> {
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    reader.read(&bytes(hex), 16_384).unwrap().unwrap().into_iter().map(|(name, value)| (text(name), text(value))).collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect()
}

/// RFC 7541, C.3 (as it is) and C.4 (packed): three requests on one connection.
#[test]
fn the_requests_of_the_standard_are_read() {
    let wanted = [
        pairs(&[(":method", "GET"), (":scheme", "http"), (":path", "/"), (":authority", "www.example.com")]),
        pairs(&[(":method", "GET"), (":scheme", "http"), (":path", "/"), (":authority", "www.example.com"), ("cache-control", "no-cache")]),
        pairs(&[(":method", "GET"), (":scheme", "https"), (":path", "/index.html"), (":authority", "www.example.com"), ("custom-key", "custom-value")]),
    ];
    for blocks in [
        ["8286 8441 0f77 7777 2e65 7861 6d70 6c65 2e63 6f6d", "8286 84be 5808 6e6f 2d63 6163 6865", "8287 85bf 400a 6375 7374 6f6d 2d6b 6579 0c63 7573 746f 6d2d 7661 6c75 65"],
        ["8286 8441 8cf1 e3c2 e5f2 3a6b a0ab 90f4 ff", "8286 84be 5886 a8eb 1064 9cbf", "8287 85bf 4088 25a8 49e9 5ba9 7d7f 8925 a849 e95b b8e8 b4bf"],
    ] {
        let mut reader = Reader::default();
        for (block, wanted) in blocks.iter().zip(&wanted) {
            assert_eq!(&read(&mut reader, block), wanted);
        }
        assert_eq!((reader.table.len(), reader.bytes), (3, 164));
    }
}

/// RFC 7541, C.5: answers with a table of 256 bytes, so that entries are thrown out.
#[test]
fn a_small_table_forgets_the_oldest() {
    let mut reader = Reader::default();
    let first = "3fe1 01 4803 3330 3258 0770 7269 7661 7465 611d 4d6f 6e2c 2032 3120 4f63 7420 3230 3133 2032 303a 3133 3a32 3120 474d 546e 1768 7474 7073 3a2f 2f77 7777 2e65 7861 6d70 6c65 2e63 6f6d";
    assert_eq!(read(&mut reader, first).len(), 4);
    assert_eq!((reader.table.len(), reader.bytes, reader.most), (4, 222, 256));
    assert_eq!(read(&mut reader, "4803 3330 37c1 c0bf")[0], (":status".to_string(), "307".to_string()));
    assert_eq!((reader.table.len(), reader.bytes), (4, 222));
}

#[test]
fn what_is_written_is_read_and_a_head_becomes_a_block() {
    let mut out = Vec::new();
    status(&mut out, 200);
    assert_eq!(out, [0x88]);
    status(&mut out, 503);
    field(&mut out, "X-Long", "v".repeat(5_000).as_bytes());
    let list = Reader::default().read(&out, 16_384).unwrap().unwrap();
    assert_eq!((list[1].1.as_slice(), list[2].0.as_slice(), list[2].1.len()), (&b"503"[..], &b"x-long"[..], 5_000));
    let mut old = Vec::new();
    age(&mut old, b"42");
    assert_eq!(Reader::default().read(&old, 100).unwrap().unwrap(), [(b"age".to_vec(), b"42".to_vec())]);
    let block = block_of(b"Content-Type: text/html\r\nConnection: close\r\nETag: \"a:b\"\r\n\r\n");
    let list = Reader::default().read(&block, 1_000).unwrap().unwrap();
    assert_eq!(list, [(b"content-type".to_vec(), b"text/html".to_vec()), (b"etag".to_vec(), b"\"a:b\"".to_vec())]);
}

#[test]
fn a_list_that_is_too_long_is_not_kept_and_the_table_follows() {
    let mut reader = Reader::default();
    let mut block = bytes("4001 61 01 62");
    block.extend(std::iter::repeat_n(0xbe, 1_000));
    assert_eq!(reader.read(&block, 1_000), Ok(None));
    assert_eq!(read(&mut reader, "be"), pairs(&[("a", "b")]));
}

/// Two bytes stand for a new entry with the long name of an old one: 8,000 of them are no 24 MB that are copied.
#[test]
fn entries_with_the_name_of_an_old_one_share_its_bytes() {
    let mut reader = Reader::default();
    // A name of 3,000 bytes and no value.
    let mut block = bytes("40 7f b9 16");
    block.extend(std::iter::repeat_n(b'n', 3_000));
    block.push(0);
    assert_eq!(reader.read(&block, 1_000), Ok(None));
    let first = Arc::clone(&reader.table[0].0);
    assert_eq!(first.len(), 3_000);
    // The next one has the name of the newest entry (62) and no value.
    let many: Vec<u8> = std::iter::repeat_n([0x7e, 0x00], 8_000).flatten().collect();
    assert_eq!(reader.read(&many, 1_000), Ok(None));
    assert!(Arc::ptr_eq(&first, &reader.table[0].0) && reader.table.len() == 1, "{}", reader.table.len());
}

#[test]
fn a_broken_block_ends_the_connection() {
    for block in [
        "80",                       // the number 0
        "be",                       // an entry that is not there
        "ff ff ff ff ff ff ff",     // a number without an end
        "ff 80 80 80 80 80 80 01",  // one that is written too long
        "41",                       // no value
        "41 05 61",                 // a value that is cut
        "82 20",                    // the size of the table in the middle
        "3f e2 1f",                 // a table larger than allowed
        "41 81 fe",                 // a letter that ends in the filling, which is not ones
        "41 82 ff ff",              // filling of more than a byte
        "41 84 ff ff ff ff",        // the end of a text inside it
    ] {
        assert_eq!(Reader::default().read(&bytes(block), 16_384), Err(Broken), "{block}");
    }
}

/// Every byte in its own code, and no text of random bytes that stops the reader.
#[test]
fn every_letter_comes_back() {
    let all: Vec<u8> = (0..=255).collect();
    let (mut packed, mut hold, mut open) = (Vec::new(), 0u64, 0u32);
    for letter in &all {
        let (code, bits) = CODES[usize::from(*letter)];
        hold = hold << bits | u64::from(code);
        open += u32::from(bits);
        while open >= 8 {
            open -= 8;
            packed.push((hold >> open) as u8);
        }
        hold &= (1 << open) - 1;
    }
    if open > 0 {
        packed.push((hold << (8 - open)) as u8 | (0xff >> open) as u8);
    }
    assert_eq!(unpack(&packed), Ok(all));
    let mut seed = 7u64;
    for _ in 0..20_000 {
        let noise: Vec<u8> = (0..12).map(|_| { seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1); (seed >> 33) as u8 }).collect();
        let _ = Reader::default().read(&noise, 1_000);
    }
}
