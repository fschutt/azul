//! The two XML documents an S3-compatible service answers with that the drives
//! read: the ListObjectsV2 `ListBucketResult` and the `Error` body.
//! Elements are matched by local name, so the S3 namespace does not matter.

// panic = "abort" in every shipped profile, and this module reads bytes other people wrote: no
// unwrap, expect, panic, todo or unreachable in its shipped code (ARCH28 RF50).
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use roxmltree::{Document, Node};

use crate::{time::parse_iso8601, DriveError, ListPage, ObjectInfo, ServiceError};

/// The text of the first child element called `name` (empty for `<Name/>`).
fn child_text(node: Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
        .map(|c| c.text().unwrap_or("").to_string())
}

/// The text of the first element called `name` anywhere in `xml` (any namespace), trimmed;
/// `None` when `xml` is no XML or has no such element.
pub(crate) fn first_text(xml: &str, name: &str) -> Option<String> {
    let doc = Document::parse(xml.trim()).ok()?;
    doc.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == name)
        .map(|n| n.text().unwrap_or("").trim().to_string())
}

/// An ETag without its quotes - and without the weak marker a proxy may have put in front of
/// them (`W/"x"` is the tag `x`: a version is opaque and compared, and `W/"x` with one quote is
/// one that no server knows, AZ-M13).
pub(crate) fn strip_quotes(etag: &str) -> String {
    let etag = etag.trim();
    etag.strip_prefix("W/")
        .unwrap_or(etag)
        .trim_matches('"')
        .to_string()
}

/// A `ListBucketResult` to a page with names under `prefix` ([`ListPage::only_under`]).
pub(crate) fn parse_list(xml: &str, prefix: &str) -> Result<ListPage, DriveError> {
    let doc = Document::parse(xml.trim())
        .map_err(|e| DriveError::Protocol(format!("the listing is not XML ({e})")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ListBucketResult" {
        return Err(DriveError::Protocol(format!(
            "expected a ListBucketResult, got <{}>",
            root.tag_name().name()
        )));
    }
    let mut page = ListPage::default();
    for node in root.children().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "Contents" => {
                let key = child_text(node, "Key").ok_or_else(|| {
                    DriveError::Protocol(String::from("the listing has an object without a Key"))
                })?;
                page.objects.push(ObjectInfo {
                    key,
                    size: child_text(node, "Size")
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .unwrap_or(0),
                    modified: child_text(node, "LastModified").and_then(|s| parse_iso8601(&s)),
                    etag: child_text(node, "ETag")
                        .map(|e| strip_quotes(&e))
                        .filter(|e| !e.is_empty()),
                });
            }
            "CommonPrefixes" => {
                if let Some(prefix) = child_text(node, "Prefix").filter(|p| !p.is_empty()) {
                    page.folders.push(prefix);
                }
            }
            _ => {}
        }
    }
    let truncated = child_text(root, "IsTruncated")
        .map(|t| t.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    if truncated {
        match child_text(root, "NextContinuationToken").filter(|t| !t.is_empty()) {
            Some(token) => page.next = Some(token),
            None => {
                return Err(DriveError::Protocol(String::from(
                    "the listing is truncated but has no NextContinuationToken",
                )))
            }
        }
    }
    page.only_under(prefix)
}

/// A `ListPartsResult` to its parts and the marker of its next page (`None` on the last page).
pub(crate) fn parse_parts(
    xml: &str,
) -> Result<(Vec<crate::multipart::UploadedPart>, Option<String>), DriveError> {
    let doc = Document::parse(xml.trim())
        .map_err(|e| DriveError::Protocol(format!("the list of parts is not XML ({e})")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "ListPartsResult" {
        return Err(DriveError::Protocol(format!(
            "expected a ListPartsResult, got <{}>",
            root.tag_name().name()
        )));
    }
    let mut parts = Vec::new();
    for part in root
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "Part")
    {
        let number = child_text(part, "PartNumber").and_then(|n| n.trim().parse::<usize>().ok());
        let etag = child_text(part, "ETag")
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty());
        let size = child_text(part, "Size")
            .and_then(|n| n.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if let (Some(number), Some(etag)) = (number, etag) {
            parts.push(crate::multipart::UploadedPart { number, etag, size });
        }
    }
    let truncated = child_text(root, "IsTruncated").is_some_and(|t| t.trim() == "true");
    let next = if truncated {
        child_text(root, "NextPartNumberMarker")
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
    } else {
        None
    };
    Ok((parts, next))
}

/// The keys a DeleteObjects answer (`DeleteResult`) names as not deleted, with the service's
/// code and message for each. Quiet mode lists only those; a key that was deleted is not named.
pub(crate) fn parse_delete_errors(xml: &str) -> Result<Vec<(String, String, String)>, DriveError> {
    let doc = Document::parse(xml.trim()).map_err(|e| {
        DriveError::Protocol(format!("the answer to a batch delete is not XML ({e})"))
    })?;
    let root = doc.root_element();
    if root.tag_name().name() != "DeleteResult" {
        return Err(DriveError::Protocol(format!(
            "expected a DeleteResult, got <{}>",
            root.tag_name().name()
        )));
    }
    Ok(root
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "Error")
        .map(|error| {
            (
                child_text(error, "Key").unwrap_or_default(),
                child_text(error, "Code").unwrap_or_default(),
                child_text(error, "Message").unwrap_or_default(),
            )
        })
        .collect())
}

/// A name for an HTTP status, for error answers without a body (HEAD).
pub(crate) fn status_code_name(status: u16) -> &'static str {
    match status {
        301 => "PermanentRedirect",
        307 => "TemporaryRedirect",
        400 => "BadRequest",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "NotFound",
        405 => "MethodNotAllowed",
        409 => "Conflict",
        412 => "PreconditionFailed",
        416 => "InvalidRange",
        500 => "InternalError",
        501 => "NotImplemented",
        503 => "ServiceUnavailable",
        _ => "HttpError",
    }
}

/// At most `max` characters of `text`, whitespace collapsed.
fn snippet(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        collapsed
    } else {
        let cut: String = collapsed.chars().take(max).collect();
        format!("{cut}...")
    }
}

/// An error answer (`<Error><Code>..</Code><Message>..</Message>..</Error>`)
/// to a [`ServiceError`]; a body that is not one still gives the status.
pub(crate) fn parse_error(status: u16, body: &str) -> ServiceError {
    let mut error = ServiceError {
        status,
        ..ServiceError::default()
    };
    let parsed = Document::parse(body.trim()).ok();
    match parsed.as_ref().map(|doc| doc.root_element()) {
        Some(root) if root.tag_name().name() == "Error" => {
            error.code = child_text(root, "Code").unwrap_or_default();
            error.message = snippet(&child_text(root, "Message").unwrap_or_default(), 400);
            error.resource = child_text(root, "Resource").or_else(|| child_text(root, "Key"));
            error.request_id = child_text(root, "RequestId");
            error.region = child_text(root, "Region");
            error.endpoint = child_text(root, "Endpoint");
        }
        _ => {
            let text = snippet(body, 160);
            if !text.is_empty() && !text.starts_with('<') {
                error.message = text;
            }
        }
    }
    if error.code.is_empty() {
        error.code = status_code_name(status).to_string();
    }
    if error.message.is_empty() {
        error.message = format!("the service answered HTTP {status} without an S3 error body");
    }
    error
}
