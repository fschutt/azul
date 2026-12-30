//! Links for the browser test (test/run.mjs), of both kinds.
//!
//!     cargo run -p azlin-link-page --example links -- FOLDER http://127.0.0.1:PORT
//!
//! An encrypted drive in memory, links to its files, and what lies in its bucket written to a folder that a small server
//! hands out. FOLDER/bucket/ gets the objects, FOLDER/links.json the links by name (`#...`, the part behind the page).
//!
//!     cargo run -p azlin-link-page --example links -- answer
//!
//! Stands in for a storage with one link. It reads lines of JSON and answers each one with a line:
//!
//! ```text
//! {"begin": "password", "base": "http://127.0.0.1:4000"}   {"link": "http://127.0.0.1:4000/l/ab...#...", "big": "5f0c..."}
//! {"connection": 1, "frame": "0a4c..."}                    {"answer": "0a4c..."}
//! {"does": "sleep"}                                        {}
//! ```

use std::{
    collections::BTreeMap,
    error::Error,
    io::{BufRead as _, Write as _},
    path::Path,
    sync::Arc,
};

use azcloud_kit::page_links::{make, stop, Signs, Wish};
use azlin_keys::SeededEntropy;
use azlin_linkkit::testing::{elsewhere, manifest, send_to, Connection, Storage, NOON};
use azlin_wire::{
    values::Switch,
    verbs::{Guesses, LinkOpened, LoginOutcome, Rights},
};
use azul_storage::{
    crypto::DriveKey,
    encrypted::{EncryptedDrive, MemoryIndex},
    meta::MemoryBucket,
    ops::list_all,
    sharing::Presigner,
    time::now_unix,
    Drive, DriveError,
};
use serde_json::{json, Value};

struct Bucket(String);

impl Presigner for Bucket {
    fn presigned_get(&self, key: &str, secs: u64) -> Result<String, DriveError> {
        Ok(format!("{}/{key}?X-Amz-Expires={secs}&X-Amz-Signature=f00d", self.0))
    }
}

/// Bytes that no compression makes smaller.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let next = |_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    };
    (0..len).map(next).collect()
}

/// A PDF of one page, red from edge to edge: whoever shows it can be told from an empty frame.
fn red_page() -> Vec<u8> {
    let paint = "1 0 0 rg 0 0 300 300 re f";
    let parts = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents 4 0 R/Resources<<>>>>".into(),
        format!("<</Length {}>>stream\n{paint}\nendstream", paint.len()),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut places = String::new();
    for (n, part) in parts.iter().enumerate() {
        places += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{part}\nendobj\n", n + 1);
    }
    let start = out.len();
    out += &format!("xref\n0 5\n0000000000 65535 f \n{places}trailer\n<</Size 5/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n");
    out.into_bytes()
}

/// What a drive stores in another form than it is: photos, and documents with photos and packed parts inside.
const TURNED: [(&str, &[u8]); 7] = [
    ("photo.jpg", include_bytes!("../../compress/tests/fixtures/baseline.jpg")),
    ("progressive.jpg", include_bytes!("../../compress/tests/fixtures/progressive.jpg")),
    ("large.jpg", include_bytes!("../../compress/tests/fixtures/embedded.jpg")),
    ("report.pdf", include_bytes!("../../compress/tests/golden/v1-pdf.orig")),
    ("letter.docx", include_bytes!("../../compress/tests/golden/v1-docx.orig")),
    ("picture.png", include_bytes!("../../compress/tests/golden/v1-png.orig")),
    ("data.gz", include_bytes!("../../compress/tests/golden/v1-gzip.orig")),
];

/// A picture of one red point.
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 0x90,
    0x77, 0x53, 0xde, 0, 0, 0, 12, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0, 0, 3, 1, 1, 0, 0x18, 0xdd, 0x8d,
    0xb0, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256(bytes: &[u8]) -> String {
    hex(&azul_crypto::compat::sha256(bytes))
}

fn unhex(text: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let byte = |pair: &[u8]| -> Result<u8, Box<dyn Error>> { Ok(u8::from_str_radix(std::str::from_utf8(pair)?, 16)?) };
    text.as_bytes().chunks(2).map(byte).collect()
}

/// The length of the pieces of a file: the large one has a dozen.
const PIECE: usize = 256 << 10;

/// The storage before a visit begins. The name says what is special about its link.
fn scene(name: &str) -> Result<Storage, Box<dyn Error>> {
    let big = noise(3_000_000);
    let files: [(&str, &[u8]); 3] =
        [("Offer/letter.txt", "Grüße aus Köln\n".as_bytes()), ("Offer/red.png", PNG), ("Offer/deep/big.bin", &big)];
    let one = &files[1..2];
    let password = matches!(name, "password" | "tries" | "tries_of_all").then_some("apfel baum");
    let shown = if name == "look" { one } else { &files[..] };
    let mut storage = Storage::new(shown, password, None, PIECE, &mut SeededEntropy::from_u64(1));
    let too_many = |whose| LoginOutcome::TooMany { whose, until: NOON };
    match name {
        "folder" | "password" | "elsewhere" => {}
        "elsewhere only" => storage.knows_link = false,
        "devices" => storage.counts_devices = true,
        "look" => {
            storage.open.rights = Rights::PreviewOnly;
            storage.open.watermark = Switch::On;
        }
        "takes files" => storage.takes_files(&send_to(3), &mut SeededEntropy::from_u64(2)),
        "app" => storage.face.app_only = Switch::On,
        "named" => storage.face.open_log = Switch::On,
        "ended" => storage.says.push_back(LinkOpened::Ended),
        "tries" => storage.login_says.push_back(too_many(Guesses::Yours)),
        "tries_of_all" => storage.login_says.push_back(too_many(Guesses::Everybodys)),
        other => return Err(format!("there is no link {other:?}").into()),
    }
    Ok(storage)
}

/// The links of a storage, one after the other: each `begin` ends the one before.
fn answer() -> Result<(), Box<dyn Error>> {
    let mut storage = scene("folder")?;
    let mut connections: BTreeMap<u64, Connection> = BTreeMap::new();
    for line in std::io::stdin().lock().lines() {
        let said: Value = serde_json::from_str(&line?)?;
        let word = |key: &str| said[key].as_str().unwrap_or_default();
        let answer = if let Some(name) = said["begin"].as_str() {
            storage = scene(name)?;
            connections.clear();
            let link = Storage::link(word("base"));
            // This link says which storage has it.
            let link = if name.starts_with("elsewhere") { link.at_storage(elsewhere()) } else { link };
            json!({ "link": link.to_text().as_str(), "big": sha256(&noise(3_000_000)) })
        } else if let Some(number) = said["connection"].as_u64() {
            let connection = connections.entry(number).or_default();
            json!({ "answer": hex(&storage.answer_on(connection, &unhex(word("frame"))?)) })
        } else {
            match word("does") {
                // The time of every credential is over.
                "sleep" => storage.credentials += 1,
                // A file came into the folder, and the others went.
                "newer" => {
                    let mut entropy = SeededEntropy::from_u64(9);
                    let newer = Storage::new(&[("new.txt", b"new"), ("newer.txt", b"newer")], None, None, PIECE, &mut entropy);
                    storage.packs.extend(newer.packs);
                    storage.list = newer.list;
                    storage.open.manifest = manifest(2);
                    storage.credentials += 1;
                }
                "end" => {
                    storage.says.push_back(LinkOpened::Ended);
                    storage.credentials += 1;
                }
                other => return Err(format!("the storage cannot do {other:?}").into()),
            }
            json!({})
        };
        let mut out = std::io::stdout().lock();
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match &args[..] {
        [word] if word == "answer" => answer(),
        [folder, address] => of_a_bucket(folder, address),
        _ => Err("usage: links FOLDER ADDRESS | links answer".into()),
    }
}

fn of_a_bucket(folder: &str, address: &str) -> Result<(), Box<dyn Error>> {
    let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
    let drive = EncryptedDrive::new(Arc::clone(&bucket), DriveKey::generate()?, Arc::new(MemoryIndex::new()));
    // When one of these runs it asks the bucket, which writes it down.
    let script = format!("<!DOCTYPE html><script>document.title='it ran';fetch('{address}/ran')</script><h1>evil</h1>").into_bytes();
    let svg = format!("<svg xmlns='http://www.w3.org/2000/svg'><script>fetch('{address}/ran')</script></svg>").into_bytes();
    let lines = "a line that is there many times\n".repeat(20_000);
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("one/letter.txt".into(), "Grüße aus Köln\n".into()),
        ("folder/red.png".into(), PNG.to_vec()),
        ("folder/paper.pdf".into(), red_page()),
        ("folder/page.html".into(), script.clone()),
        ("folder/picture.svg".into(), svg),
        ("folder/odd.png".into(), script.clone()),
        ("folder/deep/lines.txt".into(), lines.into_bytes()),
        ("folder/deep/big.bin".into(), noise(11_000_000)),
        ("folder/deep/empty".into(), Vec::new()),
        ("folder/deep/10 äöü.txt".into(), b"ten".to_vec()),
        ("folder/deep/9.txt".into(), b"nine".to_vec()),
    ];
    files.extend((0..3000).map(|n| (format!("many/{:02}/{n}.txt", n / 100), format!("file {n}").into_bytes())));
    files.extend(TURNED.map(|(name, bytes)| (format!("photos/{name}"), bytes.to_vec())));
    for (path, bytes) in &files {
        drive.put(path, bytes)?;
    }
    for (name, bytes) in TURNED {
        let stored = drive.entry(&format!("photos/{name}"))?.object().map_or(0, |object| object.stored_size);
        // With its head an object of this size is longer than the file, when nothing was done to it.
        if stored >= bytes.len() as u64 + 4096 {
            return Err(format!("{name} is stored as it is: the test would show nothing").into());
        }
    }
    let signs = Bucket(address.to_string());
    let mut links = BTreeMap::new();
    for (name, path, password) in [
        ("file", "one/letter.txt", None),
        ("password", "one/letter.txt", Some("apfel baum")),
        ("folder", "folder/", None),
        ("photos", "photos/", None),
        ("many", "many/", None),
        ("picture", "folder/red.png", None),
        ("page", "folder/page.html", None),
        ("stopped", "one/letter.txt", None),
        ("damaged", "folder/deep/big.bin", None),
    ] {
        let wish = Wish { paths: &[path], ends: now_unix() + 86_400, password, signer: None };
        let made = make(&drive, Signs::Storage(&signs), "x:", &wish)?;
        if name == "stopped" {
            stop(bucket.as_ref(), &made.id)?;
        }
        links.insert(name, made.url.trim_start_matches("x:").to_string());
    }
    for object in list_all(bucket.as_ref(), "")? {
        let at = Path::new(folder).join("bucket").join(&object.key);
        std::fs::create_dir_all(at.parent().ok_or("no folder")?)?;
        std::fs::write(at, bucket.get(&object.key)?)?;
    }
    let digests: BTreeMap<&str, String> = files
        .iter()
        .filter(|(path, _)| !path.starts_with("many/"))
        .map(|(path, bytes)| (path.as_str(), sha256(bytes)))
        .collect();
    std::fs::write(Path::new(folder).join("links.json"), serde_json::to_vec_pretty(&links)?)?;
    std::fs::write(Path::new(folder).join("files.json"), serde_json::to_vec_pretty(&digests)?)?;
    Ok(())
}
