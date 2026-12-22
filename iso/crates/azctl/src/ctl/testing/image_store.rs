//! `azctl test e2e --only images`: the release images' store in the running environment's own sqld.
//! The unit tests answer with a fake database; these checks send the same statements to a real
//! sqld, whose answer size limit and JSON framing are what the node meets in production.

use super::Suite;
use crate::ctl::control::Ctl;

/// A file of `len` bytes whose content shows where a chunk went: byte `i` is `i % 251`, so two
/// chunks swapped or one dropped never reads back the same.
fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

/// The checks against the control database `ctl` talks to.
pub async fn suite(ctl: &Ctl) -> Suite {
    let mut s = Suite::new("image store (sqld)");
    s.run_text(
        "a 12 MiB file stored in sqld comes back through read_blob, two rows per query",
        || async {
            use azlin_proto::release::{blob_stmts, read_blob, BLOB_CHUNK};
            let version = format!("v-e2e-{}", azlin_proto::hex(&azlin_proto::random_vec(4)));
            let target = "e2e/kernel";
            let bytes = pattern(12 * BLOB_CHUNK);
            for stmt in blob_stmts(&version, target, &bytes) {
                ctl.client
                    .execute_many(std::slice::from_ref(&stmt))
                    .await
                    .map_err(|e| format!("storing a chunk: {e}"))?;
            }
            let back = read_blob(&ctl.client, &version, target, 64 << 20).await;
            let _ = ctl
                .client
                .execute(
                    "delete from release_blobs where version = ?",
                    azlin_proto::args![version.clone()],
                )
                .await;
            let back = back?;
            if azlin_proto::sha256(&back) != azlin_proto::sha256(&bytes) {
                return Err(format!(
                    "{} bytes came back, not the {} stored",
                    back.len(),
                    bytes.len()
                ));
            }
            Ok(format!(
                "{} rows of 1 MiB read back whole",
                bytes.len() / BLOB_CHUNK
            ))
        },
    )
    .await;
    s.run_text(
        "sqld keeps the images' guard rails: no unsigned, unverified or unapproved image goes live",
        || async {
            let version = format!("v-e2e-{}", azlin_proto::hex(&azlin_proto::random_vec(4)));
            let manifest = format!("{{\"channel\":\"release\",\"version\":\"{version}\"}}");
            let c = &ctl.client;
            let err = |e: azlin_proto::hrana::HranaError| e.to_string();
            c.execute(
                "insert into images(image_slug, version, arch, cpu_baseline, kernel_size, kernel_sha256, \
                 manifest, manifest_sha256, uploaded_at, uploaded_by) values('generic-x86-v1', ?, 'x86', 'v1', \
                 1, 'k', ?, 'm', 1, 'e2e')",
                azlin_proto::args![version.clone(), manifest],
            )
            .await
            .map_err(err)?;
            let id = c
                .query(
                    "select id from images where image_slug = 'generic-x86-v1' and version = ?",
                    azlin_proto::args![version.clone()],
                )
                .await
                .map_err(err)?
                .iter()
                .next()
                .map(|r| r.i64("id"))
                .ok_or("the image row is not there")?;
            // each refusal is its own trigger's (any error passed: a dropped connection, a
            // syntax error), and the row keeps its state (TESTREVIEW27
            // each_image_guard_refuses_with_its_trigger_message)
            let state = || async {
                c.query(
                    "select state from images where id = ?",
                    azlin_proto::args![id],
                )
                .await
                .map_err(err)?
                .iter()
                .next()
                .map(|r| r.str("state"))
                .ok_or_else(|| "the image row is gone".to_string())
            };
            let refused_by = |what: &str, trigger: &str, r: Result<u64, azlin_proto::hrana::HranaError>| match r {
                Ok(_) => Err(format!("sqld let an image go {what}")),
                Err(e) if e.to_string().contains(trigger) => Ok(()),
                Err(e) => Err(format!("{what}: refused, but not by its trigger ({trigger:?}): {e}")),
            };
            let mut refused = Vec::new();
            for (what, sql, trigger, kept) in [
                (
                    "active while uploaded",
                    "update images set state = 'active', activated_at = 1 where id = ?",
                    "image states move forward only",
                    "uploaded",
                ),
                (
                    "verified without a signature",
                    "update images set state = 'verified', verified_at = 1 where id = ?",
                    "an image is verified only with a signature",
                    "uploaded",
                ),
            ] {
                refused_by(what, trigger, c.execute(sql, azlin_proto::args![id]).await)?;
                let now = state().await?;
                if now != kept {
                    return Err(format!("{what}: refused, yet the image is {now}"));
                }
                refused.push(what);
            }
            c.execute(
                "insert into image_sigs(image_id, key_id, sig, signed_at) values(?, 'e2e', 'azlin-image-v1 e2e x', 1)",
                azlin_proto::args![id],
            )
            .await
            .map_err(err)?;
            c.execute(
                "update images set state = 'verified', verified_at = 1 where id = ?",
                azlin_proto::args![id],
            )
            .await
            .map_err(err)?;
            let live = c
                .execute(
                    "update images set state = 'active', activated_at = 1 where id = ?",
                    azlin_proto::args![id],
                )
                .await;
            refused_by(
                "active without an approval",
                "a release image becomes active only with a phone approval",
                live,
            )?;
            let now = state().await?;
            if now != "verified" {
                return Err(format!("active without an approval: refused, yet the image is {now}"));
            }
            refused.push("active without an approval");
            c.execute(
                "update images set state = 'retired', retired_at = 1 where id = ?",
                azlin_proto::args![id],
            )
            .await
            .map_err(err)?;
            Ok(format!("refused: {}", refused.join(", ")))
        },
    )
    .await;
    s
}
