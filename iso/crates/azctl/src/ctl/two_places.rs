//! Whether two addresses of a bucket lead to two places.
//!
//! `azctl bucket move` copies a bucket from one cluster to another, and later the old copy is
//! deleted. When both addresses lead to the same cluster, there is no copy: the "old" one is the only
//! one, and deleting it deletes all files of a customer. The maps in the control database say which
//! servers belong together, but whoever can write the database can delete a map or put an older one
//! back. So azctl asks the servers themselves, at the same addresses that later get the deletes.
//!
//! It starts an upload at the one address and never finishes it. A cluster keeps an unfinished upload
//! and shows it in no list of files, and each server of the cluster knows it. Then azctl asks the other address
//! for this upload. A server that knows it belongs to the same cluster.

use azinit::util::now;
use azlin_proto::s3req::{parse_error, parse_list_v2, xml_text, xml_unescape, S3Client};

use super::out;
use super::testing::send;

/// The name of the file that is never uploaded.
const NEVER_UPLOADED: &str = ".azctl-two-places";

/// Two addresses of a bucket lead to two places. [`apart`] and [`old_copy`] find that out, and nothing
/// else makes this value: what deletes a copy of a bucket takes it.
#[derive(Debug)]
pub struct Apart(());

/// Where a second address of a bucket leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// To the same cluster as the first one.
    Same,
    Another,
}

/// How the servers answer to a new upload.
enum Started {
    /// They take it; this is its number.
    Upload(String),
    /// The bucket has moved away from them, so they take no files into it.
    MovedAway,
}

/// Whether servers know an unfinished upload.
enum Upload {
    Known,
    Unknown,
}

/// Makes sure that the bucket at `here` and the bucket at `there` are two places. The servers at
/// `here` must take files into it.
///
/// # Errors
/// Both lead to the same cluster, or the servers did not say it.
pub async fn apart(
    http: &reqwest::Client,
    here: &S3Client,
    there: &S3Client,
) -> anyhow::Result<Apart> {
    match place_of(http, here, there).await? {
        Place::Another => Ok(Apart(())),
        Place::Same => Err(one_place(here, there)),
    }
}

/// Makes sure that `old` is the copy that the bucket has moved away from, and that `live`, where the
/// bucket is now, is another place and has files. The servers at `old` must say themselves that the
/// bucket has moved away: the rows of the database could name the wrong cluster.
///
/// # Errors
/// The servers at `old` still take files into the bucket, both addresses lead to the same cluster, the
/// old copy has files and the bucket at `live` has none, or the servers did not say it.
pub async fn old_copy(
    http: &reqwest::Client,
    live: &S3Client,
    old: &S3Client,
) -> anyhow::Result<Apart> {
    let apart = moved(http, live, old).await?;
    match (content(http, live).await?, content(http, old).await?) {
        (Content::Empty, Content::Files) => Err(out::err(
            out::REFUSED,
            format!(
                "{} has no file at {} and the old copy at {} has some: it may be the only one, and nothing is deleted. If the owner has emptied the bucket, the old copy can go as soon as a file is in the bucket again",
                live.bucket, live.endpoint, old.endpoint
            ),
        )),
        (Content::Files, _) | (Content::Empty, Content::Empty) => Ok(apart),
    }
}

/// Makes sure that a sweep may read `old` as the place that the bucket has moved away from. The sweep
/// deletes at `live` what is not at `old` any more: its owner deleted it there while the bucket moved.
///
/// # Errors
/// As [`old_copy`], but here it is the old copy that must have files. An old copy that was deleted in
/// the meantime looks as if the owner had deleted every file.
pub async fn sweep_from(
    http: &reqwest::Client,
    live: &S3Client,
    old: &S3Client,
) -> anyhow::Result<()> {
    moved(http, live, old).await?;
    match (content(http, live).await?, content(http, old).await?) {
        (Content::Files, Content::Empty) => Err(out::err(
            out::REFUSED,
            format!(
                "{} has files at {} and none at {} any more. The sweep of the move would delete every file that the move has copied. Nothing is deleted. If the old copy was deleted after the move, nothing is left to sweep: delete the setting {} from node_config. If the owner deleted all files during the move, they have to be deleted once more",
                live.bucket,
                live.endpoint,
                old.endpoint,
                azlin_proto::control::bucket_freeze_key(&live.bucket)
            ),
        )),
        (Content::Files, Content::Files) | (Content::Empty, _) => Ok(()),
    }
}

/// Makes sure that the servers at `old` say that the bucket has moved away from them, and that `live` is
/// another place.
async fn moved(http: &reqwest::Client, live: &S3Client, old: &S3Client) -> anyhow::Result<Apart> {
    match start(http, old).await? {
        Started::MovedAway => apart(http, live, old).await,
        Started::Upload(id) => {
            give_up(http, old, &id).await;
            Err(out::err(
                out::REFUSED,
                format!(
                    "the servers at {} still take files into {}: for them it is the bucket itself and no old copy of it. Nothing is deleted. Servers learn of a move within a minute",
                    old.endpoint, old.bucket
                ),
            ))
        }
    }
}

/// Whether a bucket has files.
enum Content {
    Empty,
    Files,
}

async fn content(http: &reqwest::Client, at: &S3Client) -> anyhow::Result<Content> {
    let (status, _, body) = send(http, at.list_v2(now(), "", None, 1, None, None)).await?;
    if status != 200 {
        return Err(unknown(
            at,
            &format!("its servers answered {status} when asked for the list of files"),
        ));
    }
    let page = parse_list_v2(&String::from_utf8_lossy(&body));
    Ok(if page.contents.is_empty() {
        Content::Empty
    } else {
        Content::Files
    })
}

/// Where the bucket at `there` is, seen from the bucket at `here`, whose servers must take files into
/// it.
///
/// # Errors
/// The servers did not say it.
pub async fn place_of(
    http: &reqwest::Client,
    here: &S3Client,
    there: &S3Client,
) -> anyhow::Result<Place> {
    let id = match start(http, here).await? {
        Started::Upload(id) => id,
        Started::MovedAway => {
            return Err(unknown(
                here,
                "its servers say that the bucket has moved away from them",
            ))
        }
    };
    let found = compare(http, here, there, &id).await;
    give_up(http, here, &id).await;
    found
}

/// Whether `there` knows the upload `id` that was started at `here`.
async fn compare(
    http: &reqwest::Client,
    here: &S3Client,
    there: &S3Client,
    id: &str,
) -> anyhow::Result<Place> {
    // servers that forget an upload at once would make every address look like another place
    match upload_at(http, here, id).await? {
        Upload::Known => {}
        Upload::Unknown => {
            return Err(unknown(
                here,
                "its servers do not know the upload that they have just taken",
            ))
        }
    }
    Ok(match upload_at(http, there, id).await? {
        Upload::Known => Place::Same,
        Upload::Unknown => Place::Another,
    })
}

/// Starts the upload at `at`.
async fn start(http: &reqwest::Client, at: &S3Client) -> anyhow::Result<Started> {
    let (status, _, body) = send(http, at.create_multipart(now(), NEVER_UPLOADED, "")).await?;
    let text = String::from_utf8_lossy(&body);
    match status {
        200 => xml_text(&text, "UploadId")
            .filter(|id| !id.is_empty())
            .map(|id| Started::Upload(xml_unescape(id)))
            .ok_or_else(|| unknown(at, "its servers took an upload and gave it no number")),
        301 => Ok(Started::MovedAway),
        _ => Err(unknown(
            at,
            &format!(
                "its servers answered {status} {} to a new upload",
                parse_error(&text).code
            ),
        )),
    }
}

/// Whether the servers at `at` know the unfinished upload `id`.
async fn upload_at(http: &reqwest::Client, at: &S3Client, id: &str) -> anyhow::Result<Upload> {
    let (status, _, body) = send(http, at.list_parts(now(), NEVER_UPLOADED, id)).await?;
    let code = parse_error(&String::from_utf8_lossy(&body)).code;
    match (status, code.as_str()) {
        (200, _) => Ok(Upload::Known),
        (404, "NoSuchUpload") => Ok(Upload::Unknown),
        _ => Err(unknown(
            at,
            &format!("its servers answered {status} {code} when asked for an upload"),
        )),
    }
}

/// Ends the upload. One that stays costs no space, and the servers drop it after some days.
async fn give_up(http: &reqwest::Client, at: &S3Client, id: &str) {
    let ended = send(http, at.abort_multipart(now(), NEVER_UPLOADED, id)).await;
    match ended {
        Ok((200 | 204 | 404, _, _)) => {}
        Ok((status, _, _)) => {
            say!("  {}: an unfinished upload stays ({status})", at.endpoint);
        }
        Err(e) => say!("  {}: an unfinished upload stays ({e:#})", at.endpoint),
    }
}

/// The refusal for two addresses that lead to the same cluster.
#[must_use]
pub fn one_place(here: &S3Client, there: &S3Client) -> anyhow::Error {
    out::err(
        out::REFUSED,
        format!(
            "{} and {} lead to the same cluster: its servers know at the one address what was started at the other. The bucket {} is there once, and deleting the \"old\" copy would delete all its files. Nothing is copied or deleted",
            here.endpoint, there.endpoint, here.bucket
        ),
    )
}

/// The refusal when the servers did not say whether there are two places.
fn unknown(at: &S3Client, why: &str) -> anyhow::Error {
    out::err(
        out::REFUSED,
        format!(
            "whether {} is a second place for the bucket {} is not known: {why}. Nothing is deleted on a guess",
            at.endpoint, at.bucket
        ),
    )
}

#[cfg(test)]
#[path = "two_places_tests.rs"]
mod tests;
