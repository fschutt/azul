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
    s.run(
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
            Ok(format!("{} rows of 1 MiB read back whole", bytes.len() / BLOB_CHUNK))
        },
    )
    .await;
    s
}
