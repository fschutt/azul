use super::*;
use crate::cfb_map::cfb_map_test::compound;

/// The head of `xor-encryption-abc.xls` (Apache POI test data, password `abc`), up to the record `BookBool`.
const XOR_ABC: &str = concat!(
    "09081000000605001719cd07c9c00000060400002f00060000004a511acc42000200ccd73d01020045a83d0012008b999b75511059d3dd74",
    "65a87a2f05779ed94000020078578d0002007a2f2200020094750e000200fa74b70102002577da000200da57",
);

/// The head of `password.xls` (Apache POI test data, RC4, password `password`), up to the end of `WriteAccess`.
const RC4_PASSWORD: &str = concat!(
    "0908100000060500a91fcd07c1000100060400002f00360001000100010068a75dab8dff01c4fa376368e65efc5fdaa7a36e2421fba36ab4",
    "ec92fa2aa09af7896935e1c3adb71628edb7543c09fae1000200b004c1000200f032e20000005c0070009fa566dc939d10c2250d13695c50",
    "89fab9cd032b9903ae5a7e75a108b0d75dfcfb828acfd7fb18ad6d694cc390122724198b8fc348528c597829087e5a7a784964fd68d8a4d7",
    "1318388794280a39bc374f8956427d7d71eb047f91758ecdfc884e70d2fe5896608391f52458f5895b63",
);

/// The head of `35897-type4.xls` (Apache POI test data, RC4 CryptoAPI, password `freedom`), up to the end of `WriteAccess`.
const CRYPTOAPI_FREEDOM: &str = concat!(
    "0908100000060500ab1fcd07c9c00100060400002f00c8000100040002000c0000007e0000000c0000000000000001680000048000008000",
    "00000100000000000000000000004d006900630072006f0073006f0066007400200045006e00680061006e00630065006400200043007200",
    "7900700074006f0067007200610070006800690063002000500072006f00760069006400650072002000760031002e003000000010000000",
    "e2f5f90214a23a31c490916e2015da52937516471a45b2b72ce1fb1bef45637614000000327032ffb14de9065a7332aff746fef30dd59543",
    "e1000200b004c10002006f8ee20000005c00700031a02d1ea77768003f2c843b9cb0c7ba4e6ffb14b38a4dc56cf69b4bb769918f23341232",
    "a3e9f7181b7be8ed288c9590e5313858c7eecf44fecfb72dc06b0319b202ae4b0db84edd12402e07eaddc8b68fd1bc7e8c40607549bb66b1",
    "aaf09dceed2a911269a23e5f24a1ffb5477e8d7f",
);

/// The head of `50833.xls` (Apache POI test data, RC4, the password of Office itself), up to the end of `WriteAccess`.
const RC4_VELVET: &str = concat!(
    "09081000000605006632cd07c1800100060600002f0036000100010001002c8556096f59ef0180278bfcf2b8f918f7bb5c8cc636a2f10bfc",
    "896cfe0c7cc4ebefa6b9d5f6d1efac02985a4ced79a2e1000200b004c10002001ea6e20000005c0070006b7eaaa985b0aa113ec260f138c0",
    "ad3c2829a21a7e693a11dd180b32c3852461f4d5830e1470031facb4d1c9dbb502e4da01df1336a59016d394e7cc1d6d2eedd5eff0932370",
    "310774503ec3e63dedb520b684c88961c6d8796e08c0d7513189048a1ceb3894595a77624ea6217bbce7",
);

/// The FilePass record of `60284.xls` (Apache POI test data, Excel 5, the password of Office itself): the key and the check.
static BIFF5_FILEPASS: [u8; 4] = [0x59, 0xB3, 0x0A, 0x9A];

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn record(rt: u16, data: &[u8]) -> Vec<u8> {
    let mut out = rt.to_le_bytes().to_vec();
    out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    out.extend_from_slice(data);
    out
}

/// The records of a stream: where each one starts, its id, and its data.
fn records(stream: &[u8]) -> Vec<(usize, u16, Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 4 <= stream.len() {
        let rt = le16(stream, at).unwrap();
        let len = usize::from(le16(stream, at + 2).unwrap());
        out.push((at, rt, stream[at + 4..(at + 4 + len).min(stream.len())].to_vec()));
        at += 4 + len;
    }
    out
}

fn stream_of(file: &[u8], name: &str) -> Vec<u8> {
    cfb_map::find(file, name).unwrap().expect("the stream").read(file, usize::MAX)
}

/// The workbook stream that `unlock` makes of `stream`, which is held in a compound file as the stream `name`.
fn unlocked(name: &str, stream: &[u8], passwords: &[&str]) -> Result<Vec<u8>, Failure> {
    let file = compound(9, &[(name, stream)]);
    unlock(&file, passwords).map(|plain| stream_of(&plain.expect("a protected workbook"), name))
}

// ---- known answers, from files other people made ----

#[test]
fn rc4_gives_the_streams_everybody_knows() {
    for (key, plain, expected) in [
        (&b"Key"[..], &b"Plaintext"[..], "bbf316e8d940af0ad3"),
        (&b"Wiki"[..], &b"pedia"[..], "1021bf0420"),
        (&b"Secret"[..], &b"Attack at dawn"[..], "45a01f645fc35b383552544b9bf5"),
    ] {
        let mut data = plain.to_vec();
        Rc4::new(key).unwrap().apply(&mut data);
        assert_eq!(data, hex(expected));
    }
    assert!(Rc4::new(&[]).is_none());
}

#[test]
fn the_key_and_the_check_of_a_password_are_the_ones_two_real_files_hold() {
    // `xor-encryption-abc.xls`: a password of three characters
    assert_eq!((xor_key(b"abc"), xor_verifier(b"abc")), (0x514A, 0xCC1A));
    // `60284.xls`: a password of fifteen, which uses every one of the 105 numbers of the key
    let (key, verifier) = (u16::from_le_bytes([BIFF5_FILEPASS[0], BIFF5_FILEPASS[1]]), u16::from_le_bytes([BIFF5_FILEPASS[2], BIFF5_FILEPASS[3]]));
    assert_eq!((xor_key(b"VelvetSweatshop"), xor_verifier(b"VelvetSweatshop")), (key, verifier));
}

#[test]
fn the_numbers_of_the_xor_key_are_the_105_of_the_specification() {
    // the first and the last of every group of seven, as the specification lists them
    for (group, first, last) in [(0, 0xAEFC, 0x2A09), (1, 0x7B61, 0x2BBF), (7, 0x47D3, 0xF6D0), (13, 0x3331, 0x0DCC), (14, 0x1021, 0x48C4)] {
        assert_eq!((XOR_MATRIX[group * 7], XOR_MATRIX[group * 7 + 6]), (first, last), "group {group}");
    }
}

#[test]
fn a_password_that_the_old_code_page_has_no_letter_for_is_no_xor_password() {
    assert_eq!(xor_password("abc"), Some(b"abc".to_vec()));
    assert_eq!(xor_password("\u{e9}t\u{e9}"), Some(vec![0xE9, b't', 0xE9]));
    assert_eq!(xor_password("\u{20ac}"), Some(vec![0x80]));
    assert_eq!(xor_password("\u{65e5}\u{672c}"), None, "no letter of the code page");
    assert_eq!(xor_password(""), None);
    assert_eq!(xor_password("0123456789abcdef"), None, "more than fifteen");
    assert_eq!(xor_password("0123456789abcde").map(|p| p.len()), Some(15));
}

fn data_of(records: &[(usize, u16, Vec<u8>)], rt: u16) -> Vec<u8> {
    records.iter().find(|(_, id, _)| *id == rt).map(|(_, _, data)| data.clone()).unwrap_or_else(|| panic!("no record {rt:04x}"))
}

#[test]
fn a_real_xor_workbook_is_deciphered_into_what_its_maker_wrote() {
    let plain = unlocked("Workbook", &hex(XOR_ABC), &["abc"]).expect("the password fits");
    let list = records(&plain);
    assert_eq!(list[1].1, RT_REPLACED, "the record of the protection is gone");
    assert_eq!(data_of(&list, 0x0042), [0xB0, 0x04], "the code page: UTF-16");
    assert_eq!(data_of(&list, 0x013D), [0x01, 0x00]);
    assert_eq!(data_of(&list, 0x003D), [0xF0, 0x00, 0x78, 0x00, 0x5C, 0x3A, 0x09, 0x24, 0x38, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x58, 0x02]);
    assert_eq!(data_of(&list, 0x000E), [0x01, 0x00], "calculation precision");
    for rt in [0x0040, 0x008D, 0x0022, 0x01B7, 0x00DA] {
        assert_eq!(data_of(&list, rt), [0, 0], "record {rt:04x}");
    }
    // the first record is the BOF, which was never enciphered
    assert_eq!(&plain[..20], &hex(XOR_ABC)[..20]);
}

#[test]
fn real_rc4_workbooks_are_deciphered_into_what_their_makers_wrote() {
    for (what, head, password) in [("RC4", RC4_PASSWORD, "password"), ("RC4 CryptoAPI", CRYPTOAPI_FREEDOM, "freedom"), ("RC4 of Office itself", RC4_VELVET, "VelvetSweatshop")] {
        let plain = unlocked("Workbook", &hex(head), &[password]).unwrap_or_else(|why| panic!("{what}: {why:?}"));
        let list = records(&plain);
        assert_eq!(list[1].1, RT_REPLACED, "{what}: the record of the protection is gone");
        assert_eq!(data_of(&list, 0x00E1), [0xB0, 0x04], "{what}: the interface header was never enciphered");
        assert_eq!(data_of(&list, 0x00C1), [0, 0], "{what}: Mms");
        // WriteAccess: the name of the user, then spaces to the end
        let access = data_of(&list, 0x005C);
        assert_eq!(access.len(), 112, "{what}");
        assert!(access[access.len() - 60..].iter().all(|&b| b == 0x20), "{what}: the end of WriteAccess is spaces");
    }
}

#[test]
fn a_real_workbook_is_not_deciphered_with_another_password() {
    for (head, wrong) in [(XOR_ABC, "abd"), (RC4_PASSWORD, "Password"), (CRYPTOAPI_FREEDOM, "freedoms"), (RC4_VELVET, "")] {
        assert_eq!(unlocked("Workbook", &hex(head), &[wrong]), Err(Failure::NeedsPassword), "{wrong:?}");
        assert_eq!(unlocked("Workbook", &hex(head), &[]), Err(Failure::NeedsPassword));
    }
}

#[test]
fn the_password_of_office_itself_opens_a_workbook_that_asks_for_none() {
    let file = compound(9, &[("Workbook", &hex(RC4_VELVET))]);
    assert!(matches!(unlock_with(&file, None), Ok(Some(_))));
    assert!(matches!(unlock_with(&file, Some("VelvetSweatshop")), Ok(Some(_))));
    assert_eq!(unlock_with(&file, Some("password")), Err(Failure::NeedsPassword), "a password that is given is the only one tried");
    let other = compound(9, &[("Workbook", &hex(RC4_PASSWORD))]);
    assert_eq!(unlock_with(&other, None), Err(Failure::NeedsPassword));
}

#[test]
fn an_excel_5_workbook_is_the_stream_book_with_a_record_of_four_bytes() {
    let mut stream = record(RT_BOF, &[0, 5, 5, 0, 0x5F, 0x1D, 0xCD, 0x07]);
    stream.extend(record(RT_FILEPASS, &BIFF5_FILEPASS));
    stream.extend(record(0x00E1, &[]));
    let file = compound(9, &[("Book", &stream)]);
    let plain = unlock(&file, &["VelvetSweatshop"]).unwrap().expect("protected");
    assert_eq!(le16(&stream_of(&plain, "Book"), 12), Some(RT_REPLACED));
    assert_eq!(unlock(&file, &["abc"]), Err(Failure::NeedsPassword));
}

// ---- workbooks made here, protected here, deciphered by the code under test ----

/// A workbook of Excel 97: one sheet with the number 42.5 in A1, and `padding` bytes of a record that no reader knows (so that the stream
/// is as long as the test needs: past one block of the cipher, past the size of the mini stream).
fn plain_workbook(padding: usize) -> Vec<u8> {
    let bof = |kind: u16| {
        let mut data = vec![0x00, 0x06];
        data.extend_from_slice(&kind.to_le_bytes());
        data.extend_from_slice(&[0xBB, 0x0D, 0xCC, 0x07, 0, 0, 0, 0, 6, 0, 0, 0]);
        record(RT_BOF, &data)
    };
    let mut globals = bof(0x0005);
    globals.extend(record(0x0042, &[0xB0, 0x04]));
    let mut left = padding;
    while left > 0 {
        let part = left.min(8000);
        globals.extend(record(0x0DFE, &vec![0x5A; part]));
        left -= part;
    }
    let sheet_at = globals.len() + record(0x0085, &[0; 14]).len() + record(0x000A, &[]).len();
    let mut bound = (sheet_at as u32).to_le_bytes().to_vec();
    bound.extend_from_slice(&[0, 0, 6, 0]);
    bound.extend_from_slice(b"Sheet1");
    globals.extend(record(RT_BOUNDSHEET, &bound));
    globals.extend(record(0x000A, &[]));
    let mut sheet = bof(0x0010);
    sheet.extend(record(0x0200, &[0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0]));
    let mut number = vec![0u8; 6];
    number.extend_from_slice(&42.5f64.to_le_bytes());
    sheet.extend(record(0x0203, &number));
    sheet.extend(record(0x000A, &[]));
    globals.extend(sheet);
    globals
}

#[derive(Clone, Copy, Debug)]
enum Cipher {
    Xor,
    /// Excel 5: the record of the protection is the key and the check alone.
    XorExcel5,
    Rc4,
    CryptoApi(u32),
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The first 5 bytes of the hash of the password and the salt that the keys of RC4 come from, as the specification words it.
fn rc4_key_of_block(password: &str, salt: &[u8], block: u32) -> Vec<u8> {
    let h0 = md5(&utf16(password));
    let mut again = Vec::new();
    for _ in 0..16 {
        again.extend_from_slice(&h0[..5]);
        again.extend_from_slice(salt);
    }
    let h1 = md5(&again);
    let mut last = h1[..5].to_vec();
    last.extend_from_slice(&block.to_le_bytes());
    md5(&last).to_vec()
}

fn cryptoapi_key_of_block(password: &str, salt: &[u8], bits: u32, block: u32) -> Vec<u8> {
    let mut first = salt.to_vec();
    first.extend(utf16(password));
    let mut last = sha1(&first).to_vec();
    last.extend_from_slice(&block.to_le_bytes());
    let hash = sha1(&last);
    let mut key = hash[..(bits / 8) as usize].to_vec();
    if bits == 40 {
        key.resize(16, 0);
    }
    key
}

/// The key of the RC4 of a block.
type KeyOfBlock = Box<dyn Fn(u32) -> Vec<u8>>;

/// `plain` protected with `password`: the record of the protection after the BOF, every record after it enciphered.
fn protect(plain: &[u8], password: &str, cipher: Cipher) -> Vec<u8> {
    let salt: Vec<u8> = (0..16u8).map(|i| i.wrapping_mul(17).wrapping_add(3)).collect();
    let verifier: Vec<u8> = (0..16u8).map(|i| i.wrapping_mul(29).wrapping_add(11)).collect();
    let (data, keystream): (Vec<u8>, KeyOfBlock) = match cipher {
        Cipher::Xor | Cipher::XorExcel5 => {
            let bytes: Vec<u8> = password.chars().map(|c| c as u32 as u8).collect();
            let (key, check) = (xor_key(&bytes), xor_verifier(&bytes));
            let mut data = if matches!(cipher, Cipher::Xor) { vec![0, 0] } else { Vec::new() };
            data.extend_from_slice(&key.to_le_bytes());
            data.extend_from_slice(&check.to_le_bytes());
            (data, Box::new(|_| Vec::new()))
        }
        Cipher::Rc4 => {
            let mut data = vec![1, 0, 1, 0, 1, 0];
            data.extend_from_slice(&salt);
            let mut both = verifier.clone();
            both.extend_from_slice(&md5(&verifier));
            Rc4::new(&rc4_key_of_block(password, &salt, 0)).unwrap().apply(&mut both);
            data.extend_from_slice(&both);
            let (pw, salt) = (password.to_string(), salt.clone());
            (data, Box::new(move |block| rc4_key_of_block(&pw, &salt, block)))
        }
        Cipher::CryptoApi(bits) => {
            let provider = utf16("Microsoft Enhanced Cryptographic Provider v1.0\0");
            let mut header = Vec::new();
            for field in [0x24u32, 0, 0x6801, 0x8004, bits, 0x18, 0, 0] {
                header.extend_from_slice(&field.to_le_bytes());
            }
            header.extend(&provider);
            let mut data = vec![1, 0, 4, 0, 2, 0];
            data.extend_from_slice(&0xA4u32.to_le_bytes());
            data.extend_from_slice(&(header.len() as u32).to_le_bytes());
            data.extend(&header);
            data.extend_from_slice(&16u32.to_le_bytes());
            data.extend_from_slice(&salt);
            let mut both = verifier.clone();
            both.extend_from_slice(&sha1(&verifier));
            Rc4::new(&cryptoapi_key_of_block(password, &salt, bits, 0)).unwrap().apply(&mut both);
            data.extend_from_slice(&both[..16]);
            data.extend_from_slice(&20u32.to_le_bytes());
            data.extend_from_slice(&both[16..]);
            let (pw, salt) = (password.to_string(), salt.clone());
            (data, Box::new(move |block| cryptoapi_key_of_block(&pw, &salt, bits, block)))
        }
    };
    // the BOF, the record of the protection, and the others behind it
    let list = records(plain);
    let mut out = record(RT_BOF, &list[0].2);
    let filepass = record(RT_FILEPASS, &data);
    let added = filepass.len() as u32;
    out.extend(filepass);
    let from = out.len();
    for (_, rt, body) in &list[1..] {
        let mut body = body.clone();
        if *rt == RT_BOUNDSHEET {
            // the places of the sheets move behind the record that was put in
            let place = u32::from_le_bytes([body[0], body[1], body[2], body[3]]) + added;
            body[..4].copy_from_slice(&place.to_le_bytes());
        }
        out.extend(record(*rt, &body));
    }
    // the enciphering: the places of the bytes are the places in the stream that is written
    let bytes: Vec<u8> = password.chars().map(|c| c as u32 as u8).collect();
    let array = if matches!(cipher, Cipher::Xor | Cipher::XorExcel5) { xor_array(&bytes, xor_key(&bytes)) } else { [0; 16] };
    let mut at = from;
    let mut cached: Option<(u32, Vec<u8>)> = None;
    while at + 4 <= out.len() {
        let rt = le16(&out, at).unwrap();
        let len = usize::from(le16(&out, at + 2).unwrap());
        let start = at + 4;
        let skip = if NEVER_ENCIPHERED.contains(&rt) { len } else if rt == RT_BOUNDSHEET { 4 } else { 0 };
        for pos in start + skip..start + len {
            match cipher {
                Cipher::Xor | Cipher::XorExcel5 => out[pos] = (out[pos] ^ array[(start + len + pos - start) & 15]).rotate_right(3),
                _ => {
                    let block = (pos / 1024) as u32;
                    if cached.as_ref().map(|(b, _)| *b) != Some(block) {
                        let mut stream = vec![0u8; 1024];
                        Rc4::new(&keystream(block)).unwrap().apply(&mut stream);
                        cached = Some((block, stream));
                    }
                    out[pos] ^= cached.as_ref().unwrap().1[pos % 1024];
                }
            }
        }
        at = start + len;
    }
    out
}

/// What a deciphered stream has to be: the plain stream with the record of the protection put in behind the BOF and renamed.
fn without_the_protection(stream: &[u8]) -> Vec<(u16, Vec<u8>)> {
    records(stream).into_iter().filter(|(_, rt, _)| *rt != RT_REPLACED).map(|(_, rt, data)| (rt, data)).collect()
}

fn expected_after(plain: &[u8], unlocked: &[u8]) {
    let mut want: Vec<(u16, Vec<u8>)> = records(plain).into_iter().map(|(_, rt, data)| (rt, data)).collect();
    let got = without_the_protection(unlocked);
    assert_eq!(got.len(), want.len());
    // the places of the sheets moved with the record that was put in
    for ((_, a), (_, b)) in got.iter().zip(want.iter_mut()).filter(|((rt, _), _)| *rt == RT_BOUNDSHEET) {
        assert_eq!(a[4..], b[4..]);
    }
    for ((rt_a, a), (rt_b, b)) in got.iter().zip(&want) {
        assert_eq!(rt_a, rt_b);
        if *rt_a != RT_BOUNDSHEET {
            assert_eq!(a, b, "record {rt_a:04x}");
        }
    }
}

#[test]
fn every_kind_of_protection_is_deciphered_and_the_stream_is_the_one_that_was_protected() {
    let ciphers = [Cipher::Xor, Cipher::XorExcel5, Cipher::Rc4, Cipher::CryptoApi(40), Cipher::CryptoApi(56), Cipher::CryptoApi(128)];
    // short (the mini stream), over 4096 bytes, and over several blocks of the cipher
    for padding in [0, 5_000, 20_000] {
        let plain = plain_workbook(padding);
        for cipher in ciphers {
            for password in ["abc", "x", "0123456789abcde", "caf\u{e9}"] {
                let name = if matches!(cipher, Cipher::XorExcel5) { "Book" } else { "Workbook" };
                let protected = protect(&plain, password, cipher);
                let got = unlocked(name, &protected, &[password]).unwrap_or_else(|why| panic!("{cipher:?} {password:?} {padding}: {why:?}"));
                assert_eq!(got.len(), protected.len());
                expected_after(&plain, &got);
                assert_eq!(unlocked(name, &protected, &["abd"]), Err(Failure::NeedsPassword), "{cipher:?}");
            }
        }
    }
}

#[test]
fn a_password_with_letters_beyond_the_old_code_page_works_for_rc4_and_not_for_xor() {
    let plain = plain_workbook(100);
    let password = "\u{65e5}\u{672c}\u{8a9e}";
    let protected = protect(&plain, password, Cipher::Rc4);
    assert!(unlocked("Workbook", &protected, &[password]).is_ok());
    let protected = protect(&plain, "abc", Cipher::Xor);
    assert_eq!(unlocked("Workbook", &protected, &[password]), Err(Failure::NeedsPassword));
}

#[test]
fn the_file_is_the_same_length_and_only_the_workbook_changed() {
    let plain = plain_workbook(6_000);
    let protected = protect(&plain, "pw", Cipher::Rc4);
    let other: Vec<u8> = (0..3_000u32).map(|i| (i % 251) as u8).collect();
    let file = compound(9, &[("Workbook", &protected), ("Other", &other)]);
    let unlocked_file = unlock(&file, &["pw"]).unwrap().expect("protected");
    assert_eq!(unlocked_file.len(), file.len());
    assert_eq!(stream_of(&unlocked_file, "Other"), other, "the other stream stays");
    let changed = file.iter().zip(&unlocked_file).filter(|(a, b)| a != b).count();
    assert!(changed <= protected.len(), "only the bytes of the workbook changed: {changed}");
    // unlocked once is unprotected: there is nothing left to unlock
    assert_eq!(unlock(&unlocked_file, &["pw"]), Ok(None));
}

#[test]
fn a_workbook_without_a_password_or_a_file_without_a_workbook_is_none() {
    let plain = plain_workbook(10);
    assert_eq!(unlock(&compound(9, &[("Workbook", &plain)]), &["x"]), Ok(None));
    assert_eq!(unlock(&compound(9, &[("WordDocument", &plain)]), &["x"]), Ok(None));
    assert_eq!(unlock(&compound(9, &[]), &["x"]), Ok(None));
}

#[test]
fn a_record_of_the_protection_that_is_cut_or_not_known_is_a_failure_and_not_a_panic() {
    let plain = plain_workbook(10);
    let with = |data: &[u8]| {
        let mut stream = record(RT_BOF, &records(&plain)[0].2);
        stream.extend(record(RT_FILEPASS, data));
        stream.extend(record(0x0042, &[0xB0, 0x04]));
        compound(9, &[("Workbook", &stream)])
    };
    assert!(matches!(unlock(&with(&[]), &["x"]), Err(Failure::Damaged(_))));
    assert!(matches!(unlock(&with(&[0]), &["x"]), Err(Failure::Damaged(_))));
    assert!(matches!(unlock(&with(&[0, 0, 1, 2]), &["x"]), Err(Failure::Damaged(_) | Failure::NeedsPassword)));
    assert!(matches!(unlock(&with(&[7, 0, 1, 0, 1, 0]), &["x"]), Err(Failure::Unsupported(_))));
    assert!(matches!(unlock(&with(&[1, 0, 9, 0, 9, 0, 0, 0]), &["x"]), Err(Failure::Unsupported(_))));
    assert!(matches!(unlock(&with(&[1, 0, 1, 0, 1, 0, 1, 2, 3]), &["x"]), Err(Failure::Damaged(_))));
    // CryptoAPI: a header that says it is longer than the record, a provider that is not RC4, a key length that is no length
    let mut cryptoapi = vec![1, 0, 4, 0, 2, 0, 0, 0, 0, 0];
    cryptoapi.extend_from_slice(&0xFFFF_FF00u32.to_le_bytes());
    assert!(matches!(unlock(&with(&cryptoapi), &["x"]), Err(Failure::Damaged(_))));
    for (algorithm, hash, bits) in [(0x660Eu32, 0x8004u32, 128u32), (0x6801, 0x8004, 77), (0x6801, 0x800C, 128)] {
        let mut data = vec![1, 0, 4, 0, 2, 0, 0, 0, 0, 0];
        let mut header = Vec::new();
        for field in [0u32, 0, algorithm, hash, bits, 0, 0, 0] {
            header.extend_from_slice(&field.to_le_bytes());
        }
        data.extend_from_slice(&(header.len() as u32).to_le_bytes());
        data.extend(header);
        data.extend_from_slice(&[0; 60]);
        assert!(matches!(unlock(&with(&data), &["x"]), Err(Failure::Unsupported(_) | Failure::Damaged(_))), "{algorithm:#x} {hash:#x} {bits}");
    }
}

#[test]
fn a_protected_workbook_cut_or_bent_anywhere_is_a_result_and_never_a_panic() {
    let protected = protect(&plain_workbook(3_000), "pw", Cipher::CryptoApi(128));
    let file = compound(9, &[("Workbook", &protected)]);
    for len in (0..file.len()).step_by(41) {
        let _ = unlock(&file[..len], &["pw"]);
    }
    for at in (0..file.len()).step_by(7) {
        for value in [0u8, 0xFF, 0x80] {
            let mut bent = file.clone();
            bent[at] = value;
            let _ = unlock(&bent, &["pw", ""]);
        }
    }
}

// ---- the same, through the opener ----

#[cfg(all(feature = "crypto", feature = "calamine"))]
mod opened {
    use super::*;
    use crate::{
        open::{open, Family, Origin},
        package::{read_part, Refusal, STANDARD},
    };

    fn sheet_xml(package: &[u8]) -> String {
        String::from_utf8_lossy(&read_part(package, "xl/worksheets/sheet1.xml", 1 << 20).expect("the sheet")).into_owned()
    }

    #[test]
    fn a_protected_workbook_opens_with_its_password_and_asks_for_it_otherwise() {
        for cipher in [Cipher::Xor, Cipher::Rc4, Cipher::CryptoApi(128)] {
            for padding in [0, 6_000] {
                let file = compound(9, &[("Workbook", &protect(&plain_workbook(padding), "secret", cipher))]);
                assert_eq!(open(&file, &STANDARD, None).unwrap_err(), Refusal::Encrypted, "{cipher:?}");
                assert_eq!(open(&file, &STANDARD, Some("wrong")).unwrap_err(), Refusal::WrongPassword, "{cipher:?}");
                let opened = open(&file, &STANDARD, Some("secret")).unwrap_or_else(|why| panic!("{cipher:?} {padding}: {why:?}"));
                assert_eq!((opened.family, opened.origin), (Family::Excel, Origin::Legacy));
                assert!(sheet_xml(&opened.package).contains("<v>42.5</v>"), "{}", sheet_xml(&opened.package));
            }
        }
    }

    #[test]
    fn a_workbook_that_is_protected_with_the_password_of_office_opens_without_asking() {
        let file = compound(9, &[("Workbook", &protect(&plain_workbook(10), "VelvetSweatshop", Cipher::Rc4))]);
        let opened = open(&file, &STANDARD, None).expect("opens without a password");
        assert!(sheet_xml(&opened.package).contains("<v>42.5</v>"));
        let file = compound(9, &[("Workbook", &protect(&plain_workbook(10), "", Cipher::CryptoApi(128)))]);
        assert!(open(&file, &STANDARD, None).is_ok(), "the empty password too");
    }

    #[test]
    fn a_workbook_without_a_password_opens_as_before() {
        let file = compound(9, &[("Workbook", &plain_workbook(10))]);
        let opened = open(&file, &STANDARD, None).expect("opens");
        assert!(sheet_xml(&opened.package).contains("<v>42.5</v>"));
    }

    #[test]
    fn a_protected_workbook_that_is_too_big_is_refused_like_any_other() {
        let limits = crate::package::Limits { max_legacy_sheet_bytes: 4_096, ..STANDARD };
        let file = compound(9, &[("Workbook", &protect(&plain_workbook(6_000), "secret", Cipher::Rc4))]);
        assert!(matches!(open(&file, &limits, Some("secret")), Err(Refusal::FileTooLarge { .. })));
    }
}
