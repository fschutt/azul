use azlin_proto::units::Secs;

use super::*;
use crate::s3d::offsite::tests::{beside, dav_server, node_that_copies, Shared};
use crate::s3d::offsite::{object_path, sidecar_path, DavClient, CURSOR};

fn holds(dav: &Shared, path: &str) -> bool {
    dav.lock()
        .unwrap()
        .files
        .contains_key(&format!("/copy/{path}"))
}

fn upload(piece: &'static [u8]) -> Bytes {
    Bytes::from_static(piece)
}

/// A version in the copy, as the copier puts it there.
async fn copies(client: &DavClient, version: u64) -> Result<String, DavError> {
    let path = object_path("b", "a", version);
    let part = layout::part_of(&path);
    client.put_bytes(&part, upload(b"bytes")).await?;
    client.rename(&part, &path).await?;
    Ok(path)
}

/// RED when the program gets the key that opens the copy, or the store keeps the login.
#[test]
fn the_program_has_the_login_and_not_the_key() {
    let node = node_that_copies("https://dav.test/copy/", Some([7; 32]));
    let settings = CopySettings::of(&node).unwrap();
    assert!(settings.sealed && settings.target.password.is_some());
    let text = serde_json::to_string(&settings).unwrap();
    let key = node.offsite.key.as_ref().unwrap().expose().clone();
    assert!(!text.contains(&key), "{text}");
    assert_eq!(
        serde_json::from_str::<CopySettings>(&text).unwrap(),
        settings
    );
    let mut none = node;
    none.offsite.url = None;
    assert_eq!(CopySettings::of(&none), None);
}

/// RED when a store that somebody took over reaches a file at the target that is not one of the copy.
#[tokio::test]
async fn the_program_takes_the_names_of_the_copy_only() {
    let (url, dav) = dav_server().await;
    let client = beside(&url, None, 100);
    let export = "backups/prod-2026-12-30.age";
    {
        let mut dav = dav.lock().unwrap();
        dav.files
            .insert(format!("/copy/{export}"), b"an export".to_vec());
        dav.files
            .insert("/other".to_string(), b"of somebody".to_vec());
    }
    for path in [export, "../other", "objects/../backups/prod-2026-12-30.age"] {
        let refused = |e: DavError| matches!(e, DavError::Unusable(_));
        assert!(refused(client.delete(path).await.unwrap_err()), "{path}");
        assert!(
            refused(client.get(path, None, ByteSize::mib(1)).await.unwrap_err()),
            "{path}"
        );
        assert!(
            refused(client.put_bytes(path, upload(b"x")).await.unwrap_err()),
            "{path}"
        );
        assert!(
            client.get_stream(path, ByteSize::mib(1)).await.is_err(),
            "{path}"
        );
        assert!(
            client.rename(&layout::part_of(path), path).await.is_err(),
            "{path}"
        );
    }
    assert!(client.list("backups/").await.is_err());
    assert!(client.at("backups/").list("").await.is_err());
    // and not past the part of a file, or without the cursor
    let whole = object_path("b", "a", 1);
    assert!(client.put_bytes(&whole, upload(b"x")).await.is_err());
    client.put_meta(CURSOR, b"{}").await.unwrap();
    assert!(client.delete(CURSOR).await.is_err());
    let dav = dav.lock().unwrap();
    assert_eq!(dav.files[&format!("/copy/{export}")], b"an export");
    assert_eq!(dav.files["/other"], b"of somebody");
    assert!(dav.files.contains_key("/copy/cursor.json"));
}

/// RED when somebody who took over the store can empty the copy, or put other files in the place of
/// its files, faster than [`DELETES_AN_HOUR`].
#[tokio::test]
async fn only_so_many_files_leave_the_copy_within_an_hour() {
    let (url, dav) = dav_server().await;
    let client = beside(&url, None, 3);
    let mut paths = Vec::new();
    for version in 1..=5 {
        paths.push(copies(&client, version).await.unwrap());
    }
    client.delete(&paths[0]).await.unwrap();
    client.delete(&paths[1]).await.unwrap();
    // another file in the place of one
    copies(&client, 3).await.unwrap();
    let later = |e: DavError| matches!(e, DavError::Later(_));
    assert!(later(client.delete(&paths[3]).await.unwrap_err()));
    assert!(later(copies(&client, 4).await.unwrap_err()));
    assert!(holds(&dav, &paths[3]) && holds(&dav, &paths[4]));
    // the copy goes on: a new version, the cursor, and the rest of an upload that broke off
    copies(&client, 6).await.unwrap();
    client.put_meta(CURSOR, b"1").await.unwrap();
    client.put_meta(CURSOR, b"2").await.unwrap();
    client.delete(&layout::part_of(&paths[3])).await.unwrap();
    assert!(!holds(&dav, &layout::part_of(&paths[3])));
}

/// RED when the limit does not end after an hour, or ends before it.
#[test]
fn a_file_that_left_counts_for_an_hour() {
    let began = Instant::now();
    let at = |seconds: u64| began + Duration::from_secs(seconds);
    let mut deletes = Deletes::new(3);
    for seconds in [0, 59, 1_800] {
        deletes.take(at(seconds)).unwrap();
    }
    assert!(deletes.take(at(1_801)).is_err());
    assert!(
        deletes.take(at(59 + 3_600)).is_err(),
        "the second one is an hour old, not more"
    );
    for seconds in [3_660, 3_661] {
        deletes.take(at(seconds)).unwrap();
    }
    assert!(
        deletes.take(at(3_662)).is_err(),
        "the third one still counts"
    );
}

/// RED when names or the cursor reach the provider in the clear because of a fault in the store.
#[tokio::test]
async fn metadata_that_should_be_sealed_does_not_leave_the_server_plain() {
    let (url, dav) = dav_server().await;
    crate::util::install_crypto_provider();
    let http = crate::util::http::build_client(Duration::from_secs(30));
    let node = node_that_copies(&url, None);
    let program = Program::new(Dav::new(&node.offsite, http), true, 100);
    let part = layout::part_of(&sidecar_path(&object_path("b", "secret name", 1)));
    let body: BodyStream = Box::pin(stream::iter([
        Ok(upload(b"{\"key\":")),
        Ok(upload(b"\"secret name\"}")),
    ]));
    let error = put(&program, &part, body, 21).await.unwrap_err();
    assert!(
        matches!(&error, DavError::Sealed(why) if why.contains("does not leave")),
        "{error}"
    );
    assert!(dav.lock().unwrap().files.is_empty());
    // the mark can come in more than one piece
    let sealed = seal::seal(&[7; 32], "cursor.json", b"{}");
    let size = sealed.len() as u64;
    let pieces: Vec<_> = sealed
        .chunks(5)
        .map(|piece| Ok(Bytes::copy_from_slice(piece)))
        .collect();
    let body: BodyStream = Box::pin(stream::iter(pieces));
    let part = layout::part_of(CURSOR);
    put(&program, &part, body, size).await.unwrap();
    assert!(dav.lock().unwrap().files[&format!("/copy/{part}")] == sealed);
}

/// Sends `body` as the store does, over a connection of its own, and says that it has `size` bytes.
async fn put(
    program: &Program,
    path: &str,
    mut body: BodyStream,
    size: u64,
) -> Result<(), DavError> {
    let (mut here, there) = tokio::io::duplex(1000);
    let what = What::Put {
        path: path.to_string(),
        bytes: size,
    };
    let order = Order {
        group: String::new(),
        what,
    };
    let says = async {
        talk::put(&mut here, &order).await.unwrap();
        while let Some(piece) = body.next().await {
            // refused: the program reads no more of it
            if talk::put_bytes(&mut here, &piece.unwrap()).await.is_err() {
                break;
            }
        }
        // the same
        let _ = talk::put_end(&mut here).await;
        super::super::orders::hear(&mut here).await.unwrap()
    };
    let (answer, served) = tokio::join!(says, program.serve(Box::new(there)));
    served.unwrap();
    match answer {
        Answer::Done => Ok(()),
        Answer::Failed(why) => Err(why),
        other => panic!("{other:?}"),
    }
}

/// RED when a file that broke off on its way gets the place of a whole one.
#[tokio::test]
async fn an_upload_that_breaks_off_or_has_another_length_is_no_file() {
    let (url, dav) = dav_server().await;
    let client = beside(&url, None, 100);
    let path = object_path("b", "a", 1);
    let part = layout::part_of(&path);
    let broken: BodyStream = Box::pin(stream::iter([
        Ok(upload(b"the first half")),
        Err(NodeError::Body("a disk that fails".to_string())),
    ]));
    let error = client
        .put_stream(&part, broken, ByteSize::new(100))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("a disk that fails"), "{error}");
    let short: BodyStream = Box::pin(stream::iter([Ok(upload(b"too short"))]));
    assert!(client
        .put_stream(&part, short, ByteSize::new(100))
        .await
        .is_err());
    assert!(!holds(&dav, &path));
    assert_eq!(
        client.get(&path, None, ByteSize::mib(1)).await.unwrap(),
        None
    );
    assert!(client
        .get_stream(&path, ByteSize::mib(1))
        .await
        .unwrap()
        .is_none());
}

/// RED when the store hangs because the program does.
#[tokio::test]
async fn a_program_that_hangs_or_is_gone_is_an_error() {
    struct Hangs(Mutex<Vec<tokio::io::DuplexStream>>);
    impl talk::Opens for Hangs {
        fn open(&self) -> io::Result<Box<dyn Stream>> {
            let (here, there) = tokio::io::duplex(100_000);
            self.0.lock().unwrap().push(there);
            Ok(Box::new(here))
        }
    }
    struct Gone;
    impl talk::Opens for Gone {
        fn open(&self) -> io::Result<Box<dyn Stream>> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    let node = node_that_copies("https://dav.test/copy/", None);
    let hangs = DavClient::beside(&node.offsite, Arc::new(Hangs(Mutex::new(Vec::new())))).unwrap();
    // a minute more than the program itself takes
    let hangs = hangs.with_limits_div(1_000);
    let began = Instant::now();
    let error = hangs.list("").await.unwrap_err().to_string();
    assert!(error.contains("not known what it did"), "{error}");
    assert!(hangs
        .put_bytes("cursor.json.part", upload(b"x"))
        .await
        .is_err());
    assert!(began.elapsed() < Secs::mins(2).to_duration());
    let gone = DavClient::beside(&node.offsite, Arc::new(Gone)).unwrap();
    assert!(gone.ready().await.is_err());
}
