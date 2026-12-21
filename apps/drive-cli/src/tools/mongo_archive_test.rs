use super::*;

fn doc(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut body = vec![0x10];
    body.extend_from_slice(b"size\0\x05\0\0\0");
    for (key, value) in pairs {
        body.push(2);
        body.extend_from_slice(key.as_bytes());
        body.push(0);
        body.extend_from_slice(&(value.len() as u32 + 1).to_le_bytes());
        body.extend_from_slice(value.as_bytes());
        body.push(0);
    }
    body.push(0);
    let mut out = (body.len() as u32 + 4).to_le_bytes().to_vec();
    out.extend(body);
    out
}

fn archive() -> Vec<u8> {
    let mut bytes = MAGIC.to_le_bytes().to_vec();
    bytes.extend(doc(&[("version", "0.1")]));
    for (db, name, kind) in [("shop", "orders", "collection"), ("shop", "v", "view"), ("shop", "system.js", "collection"), ("admin", "system.users", ""), ("b", "x", "")] {
        bytes.extend(doc(&[("db", db), ("collection", name), ("metadata", "{\"options\":{}}"), ("type", kind)]));
    }
    bytes.extend(END.to_le_bytes());
    bytes.extend(b"the data");
    bytes
}

#[test]
fn the_head_of_an_archive_names_its_collections() {
    for step in [1, 10, 4096] {
        let mut head = HeadReader::default();
        for part in archive().chunks(step) {
            if head.write_all(part).is_err() {
                break;
            }
        }
        let found = head.found.expect("a whole head");
        assert_eq!(databases(&found), ["shop", "b"]);
        assert_eq!(collections(&found, &databases(&found)), 2);
    }
}

#[test]
fn other_bytes_are_no_archive_and_a_cut_head_is_none() {
    for bytes in [b"mongo archive bytes".to_vec(), [&MAGIC.to_le_bytes()[..], &[0xff; 40]].concat(), [&MAGIC.to_le_bytes()[..], &[1, 0, 0, 0, 0, 0]].concat()] {
        let mut head = HeadReader::default();
        assert!(head.write_all(&bytes).is_err());
        assert!(head.found.is_none());
    }
    let whole = archive();
    for cut in 0..whole.len() - 13 {
        let mut head = HeadReader::default();
        let _ = head.write_all(&whole[..cut]);
        assert!(head.found.is_none(), "cut at {cut}");
    }
}
