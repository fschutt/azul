//! A stream sealed to a public key and put in parts, and the way back: the sizes, the keys, every
//! way a stored stream can be wrong, a source that fails, a stop, and the verify of a backup.

use std::{
    io::{self, Read},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

use azlin_drop::{
    handover::to_hex,
    stream::{StreamMeta, MIN_CHUNK_LOG2},
    suite::Sha256Stream,
    DropPublic, DropSecret, Seeded,
};

use crate::{
    testing::TempDir,
    time::days_from_civil,
    verbs::{
        self,
        retention::object_key,
        stream::{check_stream, copy_object, open_stream, put_stream, StreamOptions, Unopened},
        verify::{verify, Verified},
        Control, OpsErrorKind,
    },
    ByteRange, Drive, LocalDrive,
};

const CREATED: u64 = 1_796_810_400;

fn drive() -> (TempDir, LocalDrive) {
    let root = TempDir::new("verbs-stream");
    let drive = LocalDrive::new(root.path().to_path_buf());
    (root, drive)
}

fn pair(seed: &[u8]) -> (DropSecret, DropPublic) {
    DropSecret::generate(&mut Seeded::new(seed)).unwrap()
}

fn meta() -> StreamMeta {
    StreamMeta::new("shop", CREATED, "postgres", "sql", "pg_dump (PostgreSQL) 16.4", "db1")
}

fn options(chunk_log2: u8) -> StreamOptions {
    let mut options = StreamOptions::new(meta());
    options.chunk_log2 = chunk_log2;
    options
}

/// Bytes that do not compress, so the stored size follows the plain size.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// Bytes that compress well.
fn text(len: usize) -> Vec<u8> {
    (0..len).map(|i| b"INSERT INTO t VALUES (1, 'a');\n"[i % 31]).collect()
}

fn sha_hex(bytes: &[u8]) -> String {
    let mut sha = Sha256Stream::new();
    sha.update(bytes);
    to_hex(&sha.finish())
}

fn seal_to(drive: &LocalDrive, key: &str, data: &[u8], public: &DropPublic, options: &StreamOptions) {
    put_stream(
        drive,
        &mut &data[..],
        key,
        Some(public),
        options,
        &mut Seeded::new(b"entropy"),
        &Control::none(),
    )
    .unwrap();
}

fn open(drive: &LocalDrive, key: &str, secret: &DropSecret) -> Result<Vec<u8>, verbs::OpsError> {
    let mut out = Vec::new();
    open_stream(drive, key, &mut out, secret, &Control::none()).map(|_| out)
}

#[test]
fn a_sealed_stream_comes_back_at_every_size() {
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let chunk = 1usize << MIN_CHUNK_LOG2;
    for len in [0, 1, chunk - 1, chunk, chunk + 1, 3 * chunk, 100_000] {
        for (name, data) in [("noise", noise(len)), ("text", text(len))] {
            let key = format!("sizes/{name}-{len}.azb");
            let mut opts = options(MIN_CHUNK_LOG2);
            opts.deflate = name == "text";
            let report = put_stream(
                &drive,
                &mut &data[..],
                &key,
                Some(&public),
                &opts,
                &mut Seeded::new(b"entropy"),
                &Control::none(),
            )
            .unwrap();
            assert_eq!(report.bytes, len as u64, "{key}");
            assert_eq!(report.sha256, sha_hex(&data), "{key}");
            assert!(report.sealed);
            assert_eq!(report.key_id.as_deref(), Some(public.key_id_hex().as_str()));
            assert_eq!(report.stored, drive.head(&key).unwrap().size, "{key}");
            assert_eq!(drive.get_range(&key, ByteRange::new(0, Some(3))).unwrap(), b"AZBK");

            let mut out = Vec::new();
            let got = open_stream(&drive, &key, &mut out, &secret, &Control::none()).unwrap();
            assert_eq!(out, data, "{key}");
            assert_eq!(got.bytes, len as u64);
            assert_eq!(got.stored, report.stored);
            assert_eq!(got.sha256, report.sha256);
            assert_eq!(got.key_id, public.key_id_hex());
            let seen = &got.meta;
            assert_eq!((seen.set.as_str(), seen.engine.as_str(), seen.created), ("shop", "postgres", CREATED));
        }
    }
}

#[test]
fn a_compressible_dump_is_stored_smaller_and_the_plain_bytes_are_not_in_the_object() {
    let (_root, drive) = drive();
    let (_, public) = pair(b"owner");
    let data = text(200_000);
    seal_to(&drive, "d/a.azb", &data, &public, &options(16));
    let stored = drive.get("d/a.azb").unwrap();
    assert!(stored.len() < data.len() / 4, "deflate shrinks a text dump: {}", stored.len());
    assert!(!stored.windows(20).any(|w| w == &data[..20]), "the plain text is not in the object");
}

#[test]
fn a_plain_put_stores_the_bytes_as_they_are() {
    let (_root, drive) = drive();
    let report = put_stream(
        &drive,
        &mut &b"abc"[..],
        "plain/a.txt",
        None,
        &options(20),
        &mut Seeded::new(b"entropy"),
        &Control::none(),
    )
    .unwrap();
    assert!(!report.sealed);
    assert_eq!((report.bytes, report.stored), (3, 3));
    assert_eq!(report.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(report.key_id, None);
    assert_eq!(drive.get("plain/a.txt").unwrap(), b"abc");

    let mut out = Vec::new();
    let got = copy_object(&drive, "plain/a.txt", &mut out, Unopened::NotSealed, &Control::none()).unwrap();
    assert_eq!(out, b"abc");
    assert_eq!((got.bytes, got.sha256), (3, report.sha256));
}

#[test]
fn a_sealed_object_is_not_opened_without_its_key() {
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let (other, _) = pair(b"somebody else");
    seal_to(&drive, "s/a.azb", b"the dump", &public, &options(MIN_CHUNK_LOG2));

    let mut sink = Vec::new();
    let none = copy_object(&drive, "s/a.azb", &mut sink, Unopened::NotSealed, &Control::none()).unwrap_err();
    assert_eq!(none.kind, OpsErrorKind::Denied);
    assert!(none.message.contains("secret"), "{}", none.message);
    assert!(sink.is_empty(), "nothing is written for a refused key");

    assert_eq!(open(&drive, "s/a.azb", &other).unwrap_err().kind, OpsErrorKind::Denied);
    assert_eq!(open(&drive, "s/a.azb", &secret).unwrap(), b"the dump");

    let mut raw = Vec::new();
    copy_object(&drive, "s/a.azb", &mut raw, Unopened::AsStored, &Control::none()).unwrap();
    assert_eq!(&raw[..4], b"AZBK");
    assert_eq!(raw, drive.get("s/a.azb").unwrap());
}

#[test]
fn a_changed_cut_or_extended_stream_is_integrity() {
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let data = noise(100_000);
    seal_to(&drive, "t/a.azb", &data, &public, &options(MIN_CHUNK_LOG2));
    let good = drive.get("t/a.azb").unwrap();
    assert_eq!(open(&drive, "t/a.azb", &secret).unwrap(), data);

    let mut flipped = good.clone();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0x01;
    drive.put("t/flipped.azb", &flipped).unwrap();
    assert_eq!(open(&drive, "t/flipped.azb", &secret).unwrap_err().kind, OpsErrorKind::Integrity);

    for cut in [1, 17, 40, 5000] {
        drive.put("t/cut.azb", &good[..good.len() - cut]).unwrap();
        assert_eq!(
            open(&drive, "t/cut.azb", &secret).unwrap_err().kind,
            OpsErrorKind::Integrity,
            "cut by {cut}"
        );
    }

    let mut longer = good.clone();
    longer.extend_from_slice(b"more bytes after the end");
    drive.put("t/longer.azb", &longer).unwrap();
    assert_eq!(open(&drive, "t/longer.azb", &secret).unwrap_err().kind, OpsErrorKind::Integrity);

    // Cut inside the envelope: the head says it is a stream and the rest is not there.
    drive.put("t/short.azb", &good[..100]).unwrap();
    assert_eq!(open(&drive, "t/short.azb", &secret).unwrap_err().kind, OpsErrorKind::Integrity);
}

/// Hostile act: the storage has the login of nobody and the key of nobody, and puts a file of its own
/// under the name of a backup.
#[test]
fn with_a_key_an_object_that_is_not_sealed_gives_nothing_out() {
    let (_root, drive) = drive();
    let (secret, _) = pair(b"owner");
    let own = b"INSERT INTO users VALUES ('admin', 'a password the storage knows');";
    let long = noise(3_000_000);
    for object in [&own[..], &[][..], &b"AZB"[..], &b"azbk"[..], &long[..]] {
        drive.put("s/a.azb", object).unwrap();
        let mut out = Vec::new();
        let error = open_stream(&drive, "s/a.azb", &mut out, &secret, &Control::none()).unwrap_err();
        assert_eq!(error.kind, OpsErrorKind::Integrity, "{} bytes: {error}", object.len());
        assert!(error.message.contains("not a sealed object"), "{}", error.message);
        assert!(out.is_empty(), "{} bytes came out", out.len());
        assert_eq!(check_stream(&drive, "s/a.azb", &secret, &Control::none()).unwrap_err().kind, OpsErrorKind::Integrity);
    }
}

/// Hostile act: the storage shows the true backup to the check, and gives something else to the restore.
#[test]
fn a_second_read_takes_only_the_object_of_the_first() {
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let data = noise(100_000);
    let mut older = options(MIN_CHUNK_LOG2);
    older.meta.created -= 86_400;
    seal_to(&drive, "older", &noise(100_001)[1..], &public, &older);
    seal_to(&drive, "s/a.azb", &data, &public, &options(MIN_CHUNK_LOG2));
    let good = drive.get("s/a.azb").unwrap();
    let checked = check_stream(&drive, "s/a.azb", &secret, &Control::none()).unwrap();
    assert_eq!(checked.opened().bytes, data.len() as u64);

    let mut changed = good.clone();
    changed[60_000] ^= 1;
    for (what, object) in [
        ("an older backup of the same size, sealed to the same key", drive.get("older").unwrap()),
        ("a file that is not sealed", b"DROP TABLE users;".to_vec()),
        ("the backup without its end", good[..good.len() - 1].to_vec()),
        ("the backup with a changed byte", changed),
    ] {
        drive.put("s/a.azb", &object).unwrap();
        let mut out = Vec::new();
        let error = checked.read(&drive, &mut out, &secret, &Control::none()).unwrap_err();
        assert_eq!(error.kind, OpsErrorKind::Integrity, "{what}: {error}");
        assert!(out.is_empty(), "{what}: {} bytes came out", out.len());
    }
    drive.put("s/a.azb", &good).unwrap();
    let mut out = Vec::new();
    let again = checked.read(&drive, &mut out, &secret, &Control::none()).unwrap();
    assert_eq!(out, data);
    assert_eq!(&again, checked.opened());
}

/// Hostile act: whoever made the backup keeps the key of its stream, and seals two different dumps of
/// the same size under one envelope. The pretend random source gives the same key each time.
#[test]
fn a_second_read_stops_before_the_first_piece_that_differs() {
    const PIECE: usize = 8 * 1024 * 1024;
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let mut opts = options(20);
    opts.deflate = false;
    let first = noise(PIECE + 3_000_000);
    let mut second = first.clone();
    let last = second.len() - 1;
    second[last] ^= 1;
    seal_to(&drive, "s/a.azb", &first, &public, &opts);
    let one = drive.get("s/a.azb").unwrap();
    let checked = check_stream(&drive, "s/a.azb", &secret, &Control::none()).unwrap();
    seal_to(&drive, "s/a.azb", &second, &public, &opts);
    let two = drive.get("s/a.azb").unwrap();
    assert_eq!((one.len(), &one[..200]), (two.len(), &two[..200]), "one envelope");
    assert_eq!(open(&drive, "s/a.azb", &secret).unwrap(), second, "the other dump is in order as well");

    let mut out = Vec::new();
    let error = checked.read(&drive, &mut out, &secret, &Control::none()).unwrap_err();
    assert_eq!(error.kind, OpsErrorKind::Integrity, "{error}");
    assert!(error.message.contains("another object"), "{}", error.message);
    assert_eq!(out.len(), PIECE);
    assert!(out == first[..PIECE], "only bytes that were checked came out");
}

#[test]
fn an_object_put_twice_with_create_only_stays_the_first() {
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let mut only = options(MIN_CHUNK_LOG2);
    only.create_only = true;
    seal_to(&drive, "c/a.azb", b"first", &public, &only);
    let again = put_stream(
        &drive,
        &mut &b"second"[..],
        "c/a.azb",
        Some(&public),
        &only,
        &mut Seeded::new(b"entropy"),
        &Control::none(),
    )
    .unwrap_err();
    assert_eq!(again.kind, OpsErrorKind::Conflict);
    assert_eq!(open(&drive, "c/a.azb", &secret).unwrap(), b"first");

    let plain = put_stream(
        &drive,
        &mut &b"third"[..],
        "c/a.azb",
        None,
        &only,
        &mut Seeded::new(b"entropy"),
        &Control::none(),
    )
    .unwrap_err();
    assert_eq!(plain.kind, OpsErrorKind::Conflict);

    // Without the option the object is replaced.
    seal_to(&drive, "c/a.azb", b"replaced", &public, &options(MIN_CHUNK_LOG2));
    assert_eq!(open(&drive, "c/a.azb", &secret).unwrap(), b"replaced");
}

#[test]
fn a_folder_or_empty_name_is_a_usage_error() {
    let (_root, drive) = drive();
    let (_, public) = pair(b"owner");
    for key in ["", "folder/", "/"] {
        let error = put_stream(
            &drive,
            &mut &b"x"[..],
            key,
            Some(&public),
            &options(20),
            &mut Seeded::new(b"entropy"),
            &Control::none(),
        )
        .unwrap_err();
        assert_eq!(error.kind, OpsErrorKind::Usage, "{key:?}");
    }
    let mut sink = Vec::new();
    let error = copy_object(&drive, "folder/", &mut sink, Unopened::NotSealed, &Control::none()).unwrap_err();
    assert_eq!(error.kind, OpsErrorKind::Usage);
    let missing = copy_object(&drive, "nothing/here", &mut sink, Unopened::NotSealed, &Control::none()).unwrap_err();
    assert_eq!(missing.kind, OpsErrorKind::NotFound);
}

/// A source that gives `left` bytes and then fails, like a dump tool that exits with an error.
struct Failing {
    left: usize,
}

impl Read for Failing {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "pg_dump exited with status 1"));
        }
        let n = buf.len().min(self.left);
        buf[..n].fill(9);
        self.left -= n;
        Ok(n)
    }
}

#[test]
fn a_source_that_fails_makes_no_object_and_the_error_says_why() {
    let (_root, drive) = drive();
    let (_, public) = pair(b"owner");
    for to in [Some(&public), None] {
        let error = put_stream(
            &drive,
            &mut Failing { left: 10_000 },
            "f/a.azb",
            to,
            &options(MIN_CHUNK_LOG2),
            &mut Seeded::new(b"entropy"),
            &Control::none(),
        )
        .unwrap_err();
        assert_eq!(error.kind, OpsErrorKind::Io, "{error}");
        assert!(error.message.contains("pg_dump exited with status 1"), "{}", error.message);
        assert_eq!(verbs::head(&drive, "f/a.azb").unwrap_err().kind, OpsErrorKind::NotFound);
        let listing = verbs::list(&drive, "", true, 100).unwrap();
        assert!(listing.entries.is_empty(), "no part file is left: {:?}", listing.entries);
    }
}

/// A source that raises the stop flag after its first read.
struct Stopper<'a> {
    flag: &'a AtomicBool,
    left: usize,
}

impl Read for Stopper<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(self.left).min(4096);
        buf[..n].fill(3);
        self.left -= n;
        self.flag.store(true, Ordering::SeqCst);
        Ok(n)
    }
}

#[test]
fn a_stop_makes_no_object() {
    let (_root, drive) = drive();
    let (_, public) = pair(b"owner");
    let before = AtomicBool::new(true);
    let control = Control::none().with_cancel(&before);
    let error = put_stream(
        &drive,
        &mut &b"x"[..],
        "k/a.azb",
        Some(&public),
        &options(20),
        &mut Seeded::new(b"entropy"),
        &control,
    )
    .unwrap_err();
    assert_eq!(error.kind, OpsErrorKind::Cancelled);

    for to in [Some(&public), None] {
        let flag = AtomicBool::new(false);
        let control = Control::none().with_cancel(&flag);
        let error = put_stream(
            &drive,
            &mut Stopper { flag: &flag, left: 1_000_000 },
            "k/b.azb",
            to,
            &options(MIN_CHUNK_LOG2),
            &mut Seeded::new(b"entropy"),
            &control,
        )
        .unwrap_err();
        assert_eq!(error.kind, OpsErrorKind::Cancelled, "{error}");
    }
    assert!(verbs::list(&drive, "", true, 100).unwrap().entries.is_empty());
}

#[test]
fn progress_counts_the_plain_bytes() {
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let data = noise(70_000);
    let seen = Mutex::new(Vec::new());
    let control = Control::none().on_progress(|done, _| seen.lock().unwrap().push(done));
    put_stream(
        &drive,
        &mut &data[..],
        "p/a.azb",
        Some(&public),
        &options(MIN_CHUNK_LOG2),
        &mut Seeded::new(b"entropy"),
        &control,
    )
    .unwrap();
    let put_seen = seen.lock().unwrap().clone();
    assert_eq!(put_seen.last().copied(), Some(70_000));
    assert!(put_seen.windows(2).all(|w| w[0] <= w[1]), "never backwards");

    seen.lock().unwrap().clear();
    let control = Control::none().on_progress(|done, total| {
        assert!(total.is_some(), "a get knows the size");
        seen.lock().unwrap().push(done);
    });
    let mut out = Vec::new();
    open_stream(&drive, "p/a.azb", &mut out, &secret, &control).unwrap();
    assert_eq!(out, data);
    assert!(!seen.lock().unwrap().is_empty());
}

#[test]
fn verify_opens_everything_and_catches_an_older_backup_under_a_newer_name() {
    let (_root, drive) = drive();
    let (secret, public) = pair(b"owner");
    let (other, _) = pair(b"somebody else");
    let data = text(50_000);
    let key = object_key("backups/shop", CREATED, "sql");
    seal_to(&drive, &key, &data, &public, &options(MIN_CHUNK_LOG2));

    let Verified::Sound { report: good, checked } = verify(&drive, &key, &secret, &Control::none()).unwrap() else {
        panic!("the backup is in order");
    };
    let mut again = Vec::new();
    checked.read(&drive, &mut again, &secret, &Control::none()).unwrap();
    assert_eq!(again, data, "what was checked can be read again");
    assert!(good.ok, "{:?}", good.problems);
    assert_eq!(good.name_matches, Some(true));
    assert_eq!(good.bytes, data.len() as u64);
    assert_eq!(good.sha256, sha_hex(&data));
    assert_eq!(good.key_id, public.key_id_hex());
    assert_eq!(good.meta.engine, "postgres");
    assert!(good.problems.is_empty());

    // The same bytes under a name that says a day later.
    let renamed = object_key("backups/shop", CREATED + 86_400, "sql");
    drive.put(&renamed, &drive.get(&key).unwrap()).unwrap();
    let Verified::WrongName { report: bad } = verify(&drive, &renamed, &secret, &Control::none()).unwrap() else {
        panic!("the name is not the one of the backup");
    };
    assert!(!bad.ok);
    assert_eq!(bad.name_matches, Some(false));
    assert!(bad.problems.iter().any(|p| p.contains("older backup")), "{:?}", bad.problems);

    // Another set's name.
    let moved = object_key("backups/blog", CREATED, "sql");
    drive.put(&moved, &drive.get(&key).unwrap()).unwrap();
    let other_set = verify(&drive, &moved, &secret, &Control::none()).unwrap();
    assert_eq!(other_set.report().name_matches, Some(false));

    // A name that is not a backup name is not compared.
    drive.put("free/name", &drive.get(&key).unwrap()).unwrap();
    let free = verify(&drive, "free/name", &secret, &Control::none()).unwrap();
    assert!(free.report().ok);
    assert_eq!(free.report().name_matches, None);

    assert_eq!(verify(&drive, &key, &other, &Control::none()).unwrap_err().kind, OpsErrorKind::Denied);
    assert_eq!(
        verify(&drive, "backups/shop/missing", &secret, &Control::none()).unwrap_err().kind,
        OpsErrorKind::NotFound
    );
    drive.put("plain/file", b"not a backup").unwrap();
    assert_eq!(verify(&drive, "plain/file", &secret, &Control::none()).unwrap_err().kind, OpsErrorKind::Integrity);
}

#[test]
fn the_date_helpers_agree_with_the_stamp_in_the_name() {
    let created = days_from_civil(2026, 12, 9) as u64 * 86_400 + 10 * 3600;
    assert_eq!(created, CREATED);
    assert_eq!(object_key("b", CREATED, "sql"), "b/20261209T100000Z.sql.azb");
}
