//! Links for the browser test (test/run.mjs): an encrypted drive in memory, links to its files, and what lies in its
//! bucket written to a folder that a small server hands out.
//!
//!     cargo run -p azlin-link-page --example links -- FOLDER http://127.0.0.1:PORT
//!
//! FOLDER/bucket/ gets the objects, FOLDER/links.json the links by name (`#...`, the part behind the page).

use std::{collections::BTreeMap, path::Path, sync::Arc};

use azcloud_kit::page_links::{make, stop, LinkTicket, Signs, Wish};
use azul_storage::{
    crypto::DriveKey,
    encrypted::{EncryptedDrive, MemoryIndex},
    meta::MemoryBucket,
    ops::list_all,
    sharing::Presigner,
    time::now_unix,
    Drive, DriveError,
};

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, address] = &args[..] else { return Err("usage: links FOLDER ADDRESS".into()) };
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
        let stored = drive.entry(&format!("photos/{name}"))?.object.map_or(0, |object| object.stored_size);
        // With its head an object of this size is longer than the file, when nothing was done to it.
        if stored >= bytes.len() as u64 + 4096 {
            return Err(format!("{name} is stored as it is: the test would show nothing").into());
        }
    }
    let signs = Bucket(address.clone());
    // The page test stands in for the token server too: a ticket is the id of the list there.
    let ticket = |list: &str| Ok(LinkTicket::new(format!("{address}/l/{list}"), [7; 32]));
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
        ("served", "folder/", Some("apfel baum")),
        ("served many", "many/", None),
    ] {
        let (by, days) = if name.starts_with("served") { (Signs::Server(&ticket), 300) } else { (Signs::Storage(&signs), 1) };
        let made = make(&drive, by, "x:", &Wish { paths: &[path], ends: now_unix() + days * 86_400, password, signer: None })?;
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
        .map(|(path, bytes)| (path.as_str(), azul_crypto::compat::sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()))
        .collect();
    std::fs::write(Path::new(folder).join("links.json"), serde_json::to_vec_pretty(&links)?)?;
    std::fs::write(Path::new(folder).join("files.json"), serde_json::to_vec_pretty(&digests)?)?;
    Ok(())
}
