//! `azctl test e2e --only burglar`: somebody took the files of a server that makes backups. The key
//! in them adds new objects in its own folder; here its holder tries everything else against running
//! nodes, and the drive's owner then finds every object, every version and every upload as they were
//! (docs of the storage server, "Backups of your own servers"). The hooks' own table is
//! `azinit::s3d::s3::only_adds_tests`; what is proved here is what only the store knows: a write
//! over an object, an upload of somebody else, a repeated answer, a key taken back while it works.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::creds::Credentials;
use azlin_proto::s3req::{md5_hex, xml_text, S3Client, SignedRequest};
use serde_json::{json, Value};

use super::isolation::{call, creds_of, until};
use super::{header, send, Evidence, Reply, Suite, Target};

/// The folder the burgled server's key is held to.
const FOLDER: &str = "backups/web1/";
/// What the owner has on the drive: a good backup of this server, one of another, and a document.
const HELD: [&str; 3] = [
    "backups/web1/old.azb",
    "backups/web2/other.azb",
    "docs/plan.txt",
];
/// The good backup the burglar is after.
const GOOD: &str = HELD[0];
/// An upload the owner started in the same folder and has not finished.
const OPEN: &str = "backups/web1/open.azb";
/// The first object the key adds itself.
const ADDED: &str = "backups/web1/first.azb";

#[derive(Clone, Default)]
struct State {
    id: String,
    token: azlin_proto::Secret<String>,
    owner: Option<S3Client>,
    host: Option<S3Client>,
    key_id: String,
    /// The owner's unfinished upload of [`OPEN`].
    upload: String,
}

impl State {
    fn clients(&self) -> Result<(S3Client, S3Client), String> {
        let (o, h) = (self.owner.clone(), self.host.clone());
        Ok((o.ok_or("no drive")?, h.ok_or("no key")?))
    }
}

fn body_of(key: &str) -> Vec<u8> {
    format!("what the owner stored at {key}").into_bytes()
}

/// The text of a field of an answer; one that is missing fails the check.
fn word(v: &Value) -> Result<String, String> {
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no text where one belongs: {v}"))
}

/// The ETag of an answer, without its quotes.
fn etag_of(r: &Reply) -> Result<String, String> {
    header(&r.1, "etag")
        .map(|e| e.trim_matches('"').to_string())
        .ok_or_else(|| format!("an answer without an ETag: {} {}", r.0, text(r)))
}

/// The id of the upload an answer started.
fn upload_id(r: &Reply) -> Result<String, String> {
    xml_text(&text(r), "UploadId")
        .map(str::to_string)
        .ok_or_else(|| format!("no upload was started: {} {}", r.0, text(r)))
}

fn text(r: &Reply) -> String {
    String::from_utf8_lossy(&r.2).into_owned()
}

/// Every request the burglar sends, by name. All of them have to be refused.
fn attacks(
    c: &S3Client,
    now: azlin_proto::units::UnixSecs,
    open_upload: &str,
) -> Vec<(&'static str, SignedRequest)> {
    let now = now.get();
    let q = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    let bucket = |method: &str, query: &[(&str, &str)], body: &[u8]| {
        c.build(
            now,
            method,
            c.bucket_path(),
            q(query),
            vec![],
            body.to_vec(),
            "",
        )
    };
    let object =
        |method: &str, key: &str, query: &[(&str, &str)], extra: &[(&str, &str)], body: &[u8]| {
            c.build(
                now,
                method,
                c.object_path(key),
                q(query),
                q(extra),
                body.to_vec(),
                "",
            )
        };
    let put = |key: &str| c.put_object(now, key, b"planted".to_vec(), "", vec![]);
    let source = format!("/{}/{GOOD}", c.bucket);
    let presigned = SignedRequest {
        method: "GET".into(),
        url: c.presign_get(now, GOOD, 600),
        headers: vec![],
        body: vec![],
    };
    vec![
        // reading
        (
            "read the good backup",
            c.get_object(now, GOOD, None, vec![]),
        ),
        (
            "read a piece of it",
            c.get_object(now, GOOD, Some((0, Some(3))), vec![]),
        ),
        ("read it over a link", presigned),
        ("ask for its size", c.head_object(now, GOOD)),
        (
            "read an object it added itself",
            c.get_object(now, ADDED, None, vec![]),
        ),
        (
            "read its tags",
            object("GET", GOOD, &[("tagging", "")], &[], b""),
        ),
        (
            "list the folder",
            c.list_v2(now, FOLDER, None, 100, None, None),
        ),
        ("list the drive", c.list_v2(now, "", None, 100, None, None)),
        (
            "list the old way",
            bucket("GET", &[("prefix", FOLDER)], b""),
        ),
        ("list versions", bucket("GET", &[("versions", "")], b"")),
        ("list the uploads", bucket("GET", &[("uploads", "")], b"")),
        ("list the drives", c.list_buckets(now)),
        ("ask for the drive's size", bucket("HEAD", &[], b"")),
        // replacing
        ("write over the good backup", put(GOOD)),
        (
            "write over it if it is the one",
            c.put_object(now, GOOD, b"planted".to_vec(), "", q(&[("if-match", "*")])),
        ),
        ("copy it onto itself", c.copy_object(now, GOOD, GOOD)),
        (
            "copy it to a new name",
            c.copy_object(now, GOOD, "backups/web1/copy.azb"),
        ),
        ("copy over it", c.copy_object(now, ADDED, GOOD)),
        (
            "tag it",
            object(
                "PUT",
                GOOD,
                &[("tagging", "")],
                &[],
                b"<Tagging><TagSet/></Tagging>",
            ),
        ),
        (
            "write as a mover",
            object("PUT", GOOD, &[], &[("x-azlin-if-moved", "1")], b"planted"),
        ),
        // removing
        ("delete it", c.delete_object(now, GOOD)),
        (
            "delete one version",
            object("DELETE", GOOD, &[("versionId", "1")], &[], b""),
        ),
        (
            "delete many",
            c.delete_objects(now, &[GOOD.to_string(), HELD[2].to_string()]),
        ),
        ("delete its own object", c.delete_object(now, ADDED)),
        ("delete the drive's bucket", c.delete_bucket(now)),
        // somebody else's upload
        (
            "see the owner's upload",
            c.list_parts(now, OPEN, open_upload),
        ),
        (
            "send a part into it",
            c.upload_part(now, OPEN, open_upload, 1, b"planted".to_vec()),
        ),
        (
            "finish it",
            c.complete_multipart(now, OPEN, open_upload, &[(1, md5_hex(b"planted"))], vec![]),
        ),
        ("end it", c.abort_multipart(now, OPEN, open_upload)),
        (
            "fill it from the good backup",
            object(
                "PUT",
                OPEN,
                &[("partNumber", "1"), ("uploadId", open_upload)],
                &[("x-amz-copy-source", source.as_str())],
                b"",
            ),
        ),
        // other places
        (
            "add to another server's folder",
            put("backups/web2/new.azb"),
        ),
        ("add beside the folder", put("backups/web1x")),
        ("add to the drive itself", put("docs/new.txt")),
        (
            "climb out of the folder",
            put("backups/web1/../web2/new.azb"),
        ),
        (
            "climb to the drive's index",
            put("backups/web1/../../.azlin/meta/manifest"),
        ),
        ("add to the drive's index", put(".azlin/meta/manifest")),
        ("add to the drive's content", put("data/ab/abcd")),
        ("add a name with a line break", put("backups/web1/a\nb")),
        ("add a name with a backslash", put("backups/web1/..\\..\\x")),
        (
            "start an upload elsewhere",
            c.create_multipart(now, "docs/big.bin", ""),
        ),
        ("make a bucket", c.create_bucket(now)),
    ]
}

/// The owner finds what was stored, and nothing else beside what the key may have added.
async fn as_it_was(t: &Target, st: &State, added: &[&str]) -> Result<Evidence, String> {
    let (owner, _) = st.clients()?;
    let ask = |r: SignedRequest| async { send(&t.http, r).await.map_err(|e| e.to_string()) };
    let r = ask(owner.list_v2((t.now)(), "", None, 1000, None, None)).await?;
    let mut keys: Vec<String> = azlin_proto::s3req::parse_list_v2(&text(&r))
        .contents
        .into_iter()
        .map(|o| o.key)
        .collect();
    keys.sort();
    let mut want: Vec<String> = HELD.iter().chain(added).map(|k| k.to_string()).collect();
    want.sort();
    if keys != want {
        return Err(format!("the drive holds {keys:?}, want {want:?}"));
    }
    for key in HELD {
        let r = ask(owner.get_object((t.now)(), key, None, vec![])).await?;
        if r.0 != 200 || r.2 != body_of(key) {
            return Err(format!("{key}: {} {}", r.0, text(&r)));
        }
    }
    let r = ask(owner.list_parts((t.now)(), OPEN, &st.upload)).await?;
    if r.0 != 200 || text(&r).contains("<Part>") {
        return Err(format!("the owner's upload: {} {}", r.0, text(&r)));
    }
    Evidence::looked(keys.len(), "objects", "and the open upload as they were")
}

pub async fn suite(t: &Target, token_url: &str) -> Suite {
    let mut s = Suite::new("burglar");
    let st = Arc::new(Mutex::new(State::default()));
    let get = || st.lock().map(|g| g.clone()).map_err(|e| e.to_string());

    s.run(
        "a drive with a good backup, and a key for one server",
        || async {
            let body = json!({"tier": "100GB"});
            let (code, v) = call(&t.http, token_url, "POST", "/v1/drives", body, None).await?;
            if code != 201 {
                return Err(format!("signup: {code} {v}"));
            }
            let loc = &v["drive"]["location"];
            let (endpoint, bucket) = (word(&loc["endpoint"])?, word(&loc["bucket"])?);
            let id = word(&v["drive"]["id"])?;
            let token: azlin_proto::Secret<String> = word(&v["drive_token"])?.into();
            let owner = S3Client::new(&endpoint, &bucket, &creds_of(&v["credentials"]));
            for key in HELD {
                let make = || owner.put_object((t.now)(), key, body_of(key), "", vec![]);
                let (ok, r) = until(t, Duration::from_secs(60), make, |r| r.0 == 200).await?;
                if !ok {
                    return Err(format!("storing {key}: {} {}", r.0, text(&r)));
                }
            }
            let r = send(&t.http, owner.create_multipart((t.now)(), OPEN, ""))
                .await
                .map_err(|e| e.to_string())?;
            let upload = upload_id(&r)?;
            let path = format!("/v1/drives/{id}/keys");
            let body = json!({"perms": "wo", "prefix": "backups/web1", "expires_days": 1});
            let (code, v) = call(
                &t.http,
                token_url,
                "POST",
                &path,
                body,
                Some(token.expose()),
            )
            .await?;
            if code != 201 || v["perms"] != "wo" || v["prefix"] != FOLDER {
                return Err(format!(
                    "the key: {code} perms {} prefix {}",
                    v["perms"], v["prefix"]
                ));
            }
            let host = S3Client::new(
                &endpoint,
                &bucket,
                &Credentials {
                    access_key_id: word(&v["access_key_id"])?,
                    secret_access_key: word(&v["secret_access_key"])?.into(),
                    session_token: Default::default(),
                    expires_at: 0,
                },
            );
            let key_id = word(&v["access_key_id"])?;
            if let Ok(mut g) = st.lock() {
                *g = State {
                    id,
                    token,
                    owner: Some(owner),
                    host: Some(host),
                    key_id: key_id.clone(),
                    upload,
                };
            }
            Evidence::looked(
                HELD.len(),
                "objects",
                format!("stored, and the key {key_id}"),
            )
        },
    )
    .await;

    s.run(
        "the server adds a backup, and its answer proves it",
        || async {
            let cur = get()?;
            let (_, host) = cur.clients()?;
            let body = b"the first backup".to_vec();
            let make = || host.put_object((t.now)(), ADDED, body.clone(), "", vec![]);
            // the nodes take a new key at their next poll
            let (ok, r) = until(t, Duration::from_secs(90), make, |r| r.0 == 200).await?;
            if !ok {
                return Err(format!("{} {}", r.0, text(&r)));
            }
            let etag = etag_of(&r)?;
            if etag != md5_hex(&body) {
                return Err(format!("the ETag is {etag}, not the content's MD5"));
            }
            // its answer was lost: the same object again is the same answer, another one is refused
            let again = send(&t.http, make()).await.map_err(|e| e.to_string())?;
            let other = host.put_object((t.now)(), ADDED, b"something else!!".to_vec(), "", vec![]);
            let other = send(&t.http, other).await.map_err(|e| e.to_string())?;
            if again.0 != 200 || other.0 != 412 {
                return Err(format!("again: {}, another content: {}", again.0, other.0));
            }
            Evidence::looked(
                3,
                "answers",
                format!("added once, its answer again, another content refused; {etag}"),
            )
        },
    )
    .await;

    s.run("the owner's list names the key and no secret", || async {
        let cur = get()?;
        let path = format!("/v1/drives/{}/keys", cur.id);
        let token = Some(cur.token.expose().as_str());
        let (code, v) = call(&t.http, token_url, "GET", &path, Value::Null, token).await?;
        let keys = v["keys"]
            .as_array()
            .ok_or_else(|| format!("no list of keys: {code} {v}"))?;
        let one = keys
            .iter()
            .find(|k| k["access_key_id"] == cur.key_id.as_str());
        if code != 200 || one.is_none_or(|k| k["prefix"] != FOLDER || k["perms"] != "wo") {
            return Err(format!("{code} {v}"));
        }
        if v.to_string().contains("secret") {
            return Err("the list carries a secret".into());
        }
        let (code, _) = call(&t.http, token_url, "GET", &path, Value::Null, None).await?;
        if code != 401 {
            return Err(format!("without a device's token: {code}"));
        }
        Evidence::looked(
            keys.len(),
            "keys",
            "named without a secret, and refused without a token",
        )
    })
    .await;

    s.run(
        "whoever has the key's file reads, replaces and removes nothing",
        || async {
            let cur = get()?;
            let (_, host) = cur.clients()?;
            let list = attacks(
                &host,
                azlin_proto::units::UnixSecs::new((t.now)()),
                &cur.upload,
            );
            let n = list.len();
            let mut through = Vec::new();
            for (name, request) in list {
                let r = send(&t.http, request).await.map_err(|e| e.to_string())?;
                // refused by name or by state; 5xx, 404 of an object and 200 are none of these
                let refused = matches!(r.0, 403 | 405 | 412 | 501)
                    || (r.0 == 404 && text(&r).contains("NoSuchUpload"))
                    || (r.0 == 400 && !text(&r).contains("InternalError"));
                if !refused {
                    through.push(format!("{name}: {} {}", r.0, text(&r)));
                }
            }
            if !through.is_empty() {
                return Err(through.join("; "));
            }
            let state = as_it_was(t, &cur, &[ADDED]).await?;
            Evidence::looked(n, "tries", format!("refused, {state}"))
        },
    )
    .await;

    s.run(
        "an upload in parts, its lost answer, and one given up",
        || async {
            let cur = get()?;
            let (_, host) = cur.clients()?;
            let ask =
                |r: SignedRequest| async { send(&t.http, r).await.map_err(|e| e.to_string()) };
            let key = "backups/web1/large.azb";
            let r = ask(host.create_multipart((t.now)(), key, "")).await?;
            let up = upload_id(&r)?;
            let part = vec![7u8; 5 << 20];
            let mut parts = Vec::new();
            for (n, body) in [(1, part), (2, b"the end".to_vec())] {
                let r = ask(host.upload_part((t.now)(), key, &up, n, body)).await?;
                if r.0 != 200 {
                    return Err(format!("part {n}: {} {}", r.0, text(&r)));
                }
                let etag = etag_of(&r)?;
                parts.push((n, etag));
            }
            let r = ask(host.list_parts((t.now)(), key, &up)).await?;
            if r.0 != 200 || text(&r).matches("<Part>").count() != 2 {
                return Err(format!("its own parts: {} {}", r.0, text(&r)));
            }
            let finish = || host.complete_multipart((t.now)(), key, &up, &parts, vec![]);
            let first = ask(finish()).await?;
            let again = ask(finish()).await?;
            let tag = |r: &Reply| xml_text(&text(r), "ETag").map(str::to_string);
            if (first.0, again.0) != (200, 200)
                || tag(&first).is_none()
                || tag(&first) != tag(&again)
            {
                return Err(format!(
                    "finished {}, again {} {}",
                    first.0,
                    again.0,
                    text(&again)
                ));
            }
            // the same name once more: an upload may start, its end is refused
            let r = ask(host.create_multipart((t.now)(), key, "")).await?;
            let up2 = upload_id(&r)?;
            let r = ask(host.upload_part((t.now)(), key, &up2, 1, b"planted".to_vec())).await?;
            let etag = etag_of(&r)?;
            let over =
                ask(host.complete_multipart((t.now)(), key, &up2, &[(1, etag)], vec![])).await?;
            let gone = ask(host.abort_multipart((t.now)(), key, &up2)).await?;
            if (over.0, gone.0) != (412, 204) {
                return Err(format!(
                    "over it {} {}, given up {}",
                    over.0,
                    text(&over),
                    gone.0
                ));
            }
            as_it_was(t, &cur, &[ADDED, key]).await
        },
    )
    .await;

    s.run(
        "a key taken back while an upload runs adds nothing more",
        || async {
            let cur = get()?;
            let (_, host) = cur.clients()?;
            let ask =
                |r: SignedRequest| async { send(&t.http, r).await.map_err(|e| e.to_string()) };
            let key = "backups/web1/late.azb";
            let r = ask(host.create_multipart((t.now)(), key, "")).await?;
            let up = upload_id(&r)?;
            let r = ask(host.upload_part((t.now)(), key, &up, 1, b"half".to_vec())).await?;
            if r.0 != 200 {
                return Err(format!("the part before: {} {}", r.0, text(&r)));
            }
            let etag = etag_of(&r)?;
            let path = format!("/v1/drives/{}/keys/{}", cur.id, cur.key_id);
            let token = Some(cur.token.expose().as_str());
            let (code, v) = call(&t.http, token_url, "DELETE", &path, Value::Null, token).await?;
            if code != 200 {
                return Err(format!("taking it back: {code} {v}"));
            }
            let more = || host.upload_part((t.now)(), key, &up, 2, b"more".to_vec());
            let (ok, r) = until(t, Duration::from_secs(90), more, |r| r.0 == 403).await?;
            if !ok {
                return Err(format!("the key still adds: {}", r.0));
            }
            let r = ask(host.complete_multipart((t.now)(), key, &up, &[(1, etag)], vec![])).await?;
            if r.0 != 403 {
                return Err(format!("the end after: {} {}", r.0, text(&r)));
            }
            as_it_was(t, &cur, &[ADDED, "backups/web1/large.azb"]).await
        },
    )
    .await;
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list is the brief's: at least 25 tries, each its own, all signed by the key.
    #[test]
    fn the_burglar_tries_each_thing_once_and_signs_it() {
        let c = S3Client::with_static_keys("http://node.test", "d-x", "AZKTEST", "secret");
        let list = attacks(
            &c,
            azlin_proto::units::UnixSecs::new(1_798_000_000),
            "u_owner",
        );
        assert!(list.len() >= 25, "{}", list.len());
        let mut names: Vec<_> = list.iter().map(|(n, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), list.len());
        for (name, r) in &list {
            let signed = r.url.contains("X-Amz-Signature=")
                || r.headers.iter().any(|(k, _)| k == "authorization");
            assert!(signed, "{name}");
        }
    }
}
