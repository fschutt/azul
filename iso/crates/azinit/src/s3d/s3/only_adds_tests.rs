//! A key that only adds ([`Perms::Wo`]), through the real hooks: the table of what it may do is
//! written out here, not derived from [`super::super::auth::ONLY_ADDS_OPS`], and whoever has the
//! key is told no for everything else before the store is reached. What only the store can refuse (a
//! write over an object, another key's upload) is in `azctl test e2e --only burglar`, against
//! running nodes. A child of `auth_tests`, whose node and front it uses.

use super::super::auth::{self, only_adds_refusal, Caller, NOT_ADDABLE, ONLY_ADDS, OUTSIDE_PREFIX};
use super::*;
use azlin_proto::control::AccessKey;

const KEY: &str = "AZKBACKUPHOST2345";
const SECRET: &str = "a secret of a test";
/// The folder the key is held to.
const RIGHTS: &str = "wo:backups/web1/";

/// The fixture's snapshot with one long-lived key of `d-x` that has `rights`.
fn with_key(f: &Fx, rights: &str) -> ControlSnapshot {
    let mut snap = snapshot(f);
    snap.access_keys = vec![AccessKey {
        id: KEY.into(),
        bucket: "d-x".into(),
        secret_sealed: seal_to_b64(&f.block_key.public_b64(), SECRET.as_bytes()).unwrap(),
        perms: rights.into(),
        created_at: f.now - 60,
        expires_at: f.now + 86_400,
        revoked_at: None,
        sig: None,
    }];
    snap
}

/// `method` of `path` with `query` and `headers`, signed with the key.
fn ask(
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    body: &[u8],
) -> http::Request<s3s::Body> {
    stub::signed_by(
        KEY,
        SECRET,
        method,
        path,
        query,
        headers,
        body,
        &stub::now_amz(),
    )
}

/// What the hooks make of one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// The store is asked (the stub has some operations and answers 501 for the others).
    Goes,
    /// 403 AccessDenied with this sentence, and the store is not asked.
    No(&'static str),
}

const GOOD: &str = "/d-x/backups/web1/shop.azb";

/// Every request the key's holder can think of, with its answer.
#[tokio::test]
async fn the_holder_of_a_key_that_only_adds_is_told_no_for_everything_else() {
    use Fate::{Goes, No};
    let f = fx();
    let n = node(&f, with_key(&f, RIGHTS));
    let (front, seen) = hooked(&n);
    let up = [("partNumber", "1"), ("uploadId", "w_x")];
    let up_id = [("uploadId", "w_x")];
    let copy = [("x-amz-copy-source", "/d-x/backups/web1/shop.azb")];
    let delete = b"<Delete><Object><Key>backups/web1/shop.azb</Key></Object></Delete>";
    let delete_md5 = azlin_proto::b64(&azlin_proto::s3req::md5_digest(delete));
    let delete_md5 = [("content-md5", delete_md5.as_str())];
    let done = b"<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>x</ETag></Part></CompleteMultipartUpload>";
    let tags = b"<Tagging><TagSet><Tag><Key>a</Key><Value>b</Value></Tag></TagSet></Tagging>";
    #[rustfmt::skip]
    let table: Vec<(&str, http::Request<s3s::Body>, Fate)> = vec![
        // what it is for
        ("PutObject", ask("PUT", GOOD, &[], &[], b"x"), Goes),
        ("CreateMultipartUpload", ask("POST", GOOD, &[("uploads", "")], &[], b""), Goes),
        ("UploadPart", ask("PUT", GOOD, &up, &[], b"part"), Goes),
        ("CompleteMultipartUpload", ask("POST", GOOD, &up_id, &[], done), Goes),
        ("AbortMultipartUpload", ask("DELETE", GOOD, &up_id, &[], b""), Goes),
        ("ListParts", ask("GET", GOOD, &up_id, &[], b""), Goes),
        // reads
        ("GetObject", ask("GET", GOOD, &[], &[], b""), No(ONLY_ADDS)),
        ("GetObject of a range", ask("GET", GOOD, &[], &[("range", "bytes=0-1")], b""), No(ONLY_ADDS)),
        ("GetObject of a version", ask("GET", GOOD, &[("versionId", "1")], &[], b""), No(ONLY_ADDS)),
        ("HeadObject", ask("HEAD", GOOD, &[], &[], b""), No(ONLY_ADDS)),
        ("GetObjectAttributes", ask("GET", GOOD, &[("attributes", "")], &[("x-amz-object-attributes", "ETag")], b""), No(ONLY_ADDS)),
        ("GetObjectTagging", ask("GET", GOOD, &[("tagging", "")], &[], b""), No(ONLY_ADDS)),
        ("GetObjectAcl", ask("GET", GOOD, &[("acl", "")], &[], b""), No(ONLY_ADDS)),
        // lists
        ("ListObjects", ask("GET", "/d-x", &[("prefix", "backups/web1/")], &[], b""), No(ONLY_ADDS)),
        ("ListObjectsV2", ask("GET", "/d-x", &[("list-type", "2"), ("prefix", "backups/web1/")], &[], b""), No(ONLY_ADDS)),
        ("ListObjectVersions", ask("GET", "/d-x", &[("versions", "")], &[], b""), No(ONLY_ADDS)),
        ("ListMultipartUploads", ask("GET", "/d-x", &[("uploads", "")], &[], b""), No(ONLY_ADDS)),
        ("ListBuckets", ask("GET", "/", &[], &[], b""), No(ONLY_ADDS)),
        ("HeadBucket", ask("HEAD", "/d-x", &[], &[], b""), No(ONLY_ADDS)),
        ("GetBucketLocation", ask("GET", "/d-x", &[("location", "")], &[], b""), No(ONLY_ADDS)),
        // copies read
        ("CopyObject onto itself", ask("PUT", GOOD, &[], &copy, b""), No(ONLY_ADDS)),
        ("CopyObject to a new name", ask("PUT", "/d-x/backups/web1/new", &[], &copy, b""), No(ONLY_ADDS)),
        ("UploadPartCopy", ask("PUT", GOOD, &up, &copy, b""), No(ONLY_ADDS)),
        // removals and changes
        ("DeleteObject", ask("DELETE", GOOD, &[], &[], b""), No(ONLY_ADDS)),
        ("DeleteObject of a version", ask("DELETE", GOOD, &[("versionId", "1")], &[], b""), No(ONLY_ADDS)),
        ("DeleteObjects", ask("POST", "/d-x", &[("delete", "")], &delete_md5, delete), No(ONLY_ADDS)),
        ("PutObjectTagging", ask("PUT", GOOD, &[("tagging", "")], &[], tags), No(ONLY_ADDS)),
        ("DeleteObjectTagging", ask("DELETE", GOOD, &[("tagging", "")], &[], b""), No(ONLY_ADDS)),
        ("CreateBucket", ask("PUT", "/d-new", &[], &[], b""), No(ONLY_ADDS)),
        ("DeleteBucket", ask("DELETE", "/d-x", &[], &[], b""), No(ONLY_ADDS)),
        // places
        ("another folder", ask("PUT", "/d-x/backups/web2/x", &[], &[], b"x"), No(OUTSIDE_PREFIX)),
        ("beside the folder", ask("PUT", "/d-x/backups/web1x", &[], &[], b"x"), No(OUTSIDE_PREFIX)),
        ("the drive itself", ask("PUT", "/d-x/x", &[], &[], b"x"), No(OUTSIDE_PREFIX)),
        ("the index", ask("PUT", "/d-x/.azlin/meta/manifest", &[], &[], b"x"), No(OUTSIDE_PREFIX)),
        ("the content", ask("PUT", "/d-x/data/ab/abcd", &[], &[], b"x"), No(OUTSIDE_PREFIX)),
        ("an upload elsewhere", ask("POST", "/d-x/docs/x", &[("uploads", "")], &[], b""), No(OUTSIDE_PREFIX)),
        ("up and over", ask("PUT", "/d-x/backups/web1/../web2/x", &[], &[], b"x"), No(NOT_ADDABLE)),
        ("up and over, encoded", ask("PUT", "/d-x/backups/web1/%2e%2e/web2/x", &[], &[], b"x"), No(NOT_ADDABLE)),
        ("a backslash", ask("PUT", "/d-x/backups/web1/..%5Cx", &[], &[], b"x"), No(NOT_ADDABLE)),
        ("a line break", ask("PUT", "/d-x/backups/web1/a%0Ab", &[], &[], b"x"), No(NOT_ADDABLE)),
        ("an empty part", ask("PUT", "/d-x/backups/web1//x", &[], &[], b"x"), No(NOT_ADDABLE)),
        ("the folder's own name", ask("PUT", "/d-x/backups/web1/", &[], &[], b"x"), No(NOT_ADDABLE)),
        ("another drive", ask("PUT", "/d-y/backups/web1/x", &[], &[], b"x"), No("this key does not grant access to that bucket")),
    ];
    assert!(table.len() >= 40, "{}", table.len());
    for (what, request, want) in table {
        let before = seen.all().len();
        let head = request.method() == http::Method::HEAD;
        let a = send(&front, request).await;
        let reached = seen.all()[before..].iter().any(|s| s.starts_with("store "));
        match want {
            Goes => assert!(
                a.status == 200 || a.status == 501,
                "{what}: it is what the key is for: {a:?}"
            ),
            // an answer to HEAD carries no body
            No(_) if head => assert_eq!(a.status, 403, "{what}: {a:?}"),
            No(why) => {
                assert_eq!(
                    (a.status, a.code.as_str()),
                    (403, "AccessDenied"),
                    "{what}: {a:?}"
                );
                assert!(a.body.contains(why), "{what}: {a:?}");
            }
        }
        assert!(want == Goes || !reached, "{what}: the store was asked");
    }
}

/// The same key's links: a link is a request like any other.
#[tokio::test]
async fn a_link_made_with_a_key_that_only_adds_opens_nothing() {
    let f = fx();
    let n = node(&f, with_key(&f, RIGHTS));
    let (front, seen) = hooked(&n);
    let amz = stub::now_amz();
    let params = azlin_proto::sigv4::SigningParams {
        access_key_id: KEY,
        secret_access_key: SECRET,
        region: stub::REGION,
        service: "s3",
        amz_date: &amz,
    };
    let base = format!("http://{}", stub::HOST);
    for method in ["GET", "HEAD", "DELETE"] {
        let url = azlin_proto::sigv4::presign(&params, method, &base, GOOD, Vec::new(), 600, None);
        let path = url.strip_prefix(&base).unwrap();
        let a = send(&front, stub::plain(method, path)).await;
        assert_eq!(a.status, 403, "{method}: {a:?}");
    }
    assert!(!seen.stored(), "{:?}", seen.all());
}

/// The operations by name, all that s3s knows and some it will know: the six, and nothing else. A
/// new operation is refused until somebody adds it to both lists.
#[test]
fn the_operations_of_a_key_that_only_adds_are_six() {
    let caller = |folder: Option<&str>, perms: Perms| Caller {
        principal: None,
        bucket: "d-x".into(),
        perms,
        key: KEY.into(),
        folder: folder.map(String::from),
    };
    let host = caller(Some("backups/web1/"), Perms::Wo);
    let key = Some("backups/web1/x");
    for op in [
        "PutObject",
        "CreateMultipartUpload",
        "UploadPart",
        "CompleteMultipartUpload",
        "AbortMultipartUpload",
        "ListParts",
    ] {
        assert_eq!(only_adds_refusal(op, key, &host), None, "{op}");
        assert_eq!(
            only_adds_refusal(op, None, &host),
            Some(ONLY_ADDS),
            "{op} of no key"
        );
        // a key without a folder is none a master signs: it does nothing
        assert_eq!(
            only_adds_refusal(op, key, &caller(None, Perms::Wo)),
            Some(ONLY_ADDS),
            "{op} without a folder"
        );
    }
    for op in [
        "GetObject",
        "HeadObject",
        "GetObjectAttributes",
        "GetObjectAcl",
        "GetObjectTagging",
        "GetObjectLegalHold",
        "GetObjectRetention",
        "GetObjectTorrent",
        "SelectObjectContent",
        "ListObjects",
        "ListObjectsV2",
        "ListObjectVersions",
        "ListMultipartUploads",
        "ListBuckets",
        "HeadBucket",
        "GetBucketLocation",
        "GetBucketVersioning",
        "GetBucketPolicy",
        "CopyObject",
        "UploadPartCopy",
        "RenameObject",
        "RestoreObject",
        "PostObject",
        "DeleteObject",
        "DeleteObjects",
        "DeleteObjectTagging",
        "PutObjectTagging",
        "PutObjectAcl",
        "PutObjectLegalHold",
        "PutObjectRetention",
        "PutBucketPolicy",
        "PutBucketLifecycleConfiguration",
        "PutBucketVersioning",
        "CreateBucket",
        "DeleteBucket",
        "WriteGetObjectResponse",
        "",
        "putobject",
        "PutObject ",
    ] {
        assert_eq!(only_adds_refusal(op, key, &host), Some(ONLY_ADDS), "{op:?}");
    }
    // no other key is judged by this list
    for perms in [Perms::Rw, Perms::Ro] {
        assert_eq!(
            only_adds_refusal("GetObject", key, &caller(None, perms)),
            None
        );
        assert_eq!(
            only_adds_refusal("DeleteObject", key, &caller(Some("a/"), perms)),
            None
        );
    }
}

/// An upload belongs to the key that started it: its id begins with the key's mark, which another
/// key does not have; a key that writes as an owner uses every upload of its bucket, as before.
#[test]
fn an_upload_of_a_key_that_only_adds_is_its_own() {
    let caller = |key: &str, perms: Perms| Caller {
        principal: None,
        bucket: "d-x".into(),
        perms,
        key: key.into(),
        folder: Some("backups/".into()),
    };
    let (one, two) = (caller("AZKONE", Perms::Wo), caller("AZKTWO", Perms::Wo));
    let id = azlin_proto::random_id(&one.upload_mark().unwrap());
    assert!(one.owns_upload(&id));
    assert!(!two.owns_upload(&id), "another key's");
    assert!(!one.owns_upload("u_theowners"), "the owner's");
    assert!(!one.owns_upload("") && !one.owns_upload("w_"));
    let owner = caller("AZKOWNER", Perms::Rw);
    assert_eq!(owner.upload_mark(), None);
    assert!(owner.owns_upload(&id) && owner.owns_upload("u_any"));
}

/// A right this build does not know grants nothing, where it was read as `ro` before; and a folder
/// is a folder for a key that reads, too.
#[tokio::test]
async fn an_unknown_right_grants_nothing_and_a_folder_holds_every_key() {
    let f = fx();
    for rights in ["wo", "xo:backups/", "rw:", "admin", ""] {
        let n = node(&f, with_key(&f, rights));
        let (front, seen) = hooked(&n);
        for (method, path) in [("GET", GOOD), ("PUT", GOOD), ("GET", "/d-x")] {
            let a = send(&front, ask(method, path, &[], &[], b"")).await;
            assert_eq!(
                (a.status, a.code.as_str()),
                (403, "AccessDenied"),
                "{rights:?}: {a:?}"
            );
        }
        assert!(!seen.stored(), "{rights:?}: {:?}", seen.all());
    }
    let n = node(&f, with_key(&f, "ro:backups/web1/"));
    let (front, _) = hooked(&n);
    let a = send(&front, ask("GET", GOOD, &[], &[], b"")).await;
    assert_eq!(a.status, 200, "{a:?}");
    for path in ["/d-x/docs/plan.txt", "/d-x/backups/web2/x"] {
        let a = send(&front, ask("GET", path, &[], &[], b"")).await;
        assert_eq!(a.status, 403, "{path}: {a:?}");
        assert!(a.body.contains(OUTSIDE_PREFIX), "{path}: {a:?}");
    }
    let a = send(&front, ask("PUT", GOOD, &[], &[], b"x")).await;
    assert_eq!(a.status, 403, "it reads: {a:?}");
}

/// The key ends with its time and with its revocation, and a drive that takes no writes takes none
/// of it either.
#[tokio::test]
async fn a_key_that_only_adds_ends_and_waits_like_every_other() {
    let f = fx();
    let put = || ask("PUT", GOOD, &[], &[], b"x");
    let told = |change: &dyn Fn(&mut ControlSnapshot)| {
        let mut snap = with_key(&f, RIGHTS);
        change(&mut snap);
        let n = node(&f, snap);
        let (front, seen) = hooked(&n);
        async move {
            let a = send(&front, put()).await;
            (a.status, a.azlin.clone(), seen.stored())
        }
    };
    assert_eq!(told(&|_| {}).await, (200, None, true), "the control");
    let ended = told(&|s| s.access_keys[0].expires_at = f.now - 1).await;
    assert_eq!((ended.0, ended.2), (403, false), "its time is over");
    let revoked = told(&|s| s.access_keys[0].revoked_at = Some(f.now - 1)).await;
    assert_eq!((revoked.0, revoked.2), (403, false), "taken back");
    let unpaid = told(&|s| s.buckets[0].set_read_only(Some(ReadOnlyWhy::Unpaid))).await;
    let code = ReadOnlyWhy::Unpaid.code().as_str().to_string();
    assert_eq!(
        unpaid,
        (403, Some(code), false),
        "a drive that takes no new data"
    );
    let credential = auth::credential_kind(&Caller {
        principal: None,
        bucket: "d-x".into(),
        perms: Perms::Wo,
        key: KEY.into(),
        folder: Some("backups/web1/".into()),
    });
    assert!(!credential.is_owner(), "no index commit on a frozen drive");
}
