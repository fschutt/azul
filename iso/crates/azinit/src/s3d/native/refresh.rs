//! `session_refresh`: a device that is known gets a new credential. `member_assert`: somebody with a credential gets a
//! paper that he can show to a service outside the storage.
//!
//! A credential is good for a few hours. So a laptop that was off over night has one that ran out, and asks for the next
//! one before anything else. It needs none for this question. What it shows instead stands in the body: a signature
//! of its key over this very connection.
//!
//! Every server takes the question, and the leader of the metadata group answers it (`meta::registry::issue`). This file reads the
//! body, adds the connection on which it came, and passes the answer on. It passes no question on whose connection has
//! ended: the client has asked another server meanwhile, and an old question that comes late only costs an entry of the
//! log.

use azlin_creds::RefreshRequest;
use azlin_regbase::Exporter;
use azlin_wire::bad::Bad;
use azlin_wire::limits::REFRESH_BODY_MOST;
use azlin_wire::verbs::{MemberAssert, MemberAssertAnswer, SessionRefresh, SessionRefreshAnswer};
use bytes::Bytes;

use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::{Body, Out};
use super::reply::{whole, Reply};
use super::store::Store;
use crate::s3d::meta::registry::issue::{AskedRefresh, Refreshed};

impl Asked for SessionRefresh {
    /// Whose account it is stands in the body, and only a proof that holds makes it true.
    fn about(&self) -> About {
        About::Account
    }
}

/// Gives whoever proves that he is known a new credential.
///
/// # Errors
/// The body does not read, the registry says no, or nobody can answer now. With a "no" the client hears why, for example
/// that his device was taken out. [`Refused::Left`]: he has gone, and what was not given to the group by then is not
/// given to it any more.
pub async fn session_refresh<S: Store>(
    allowed: Allowed<S, may::Anybody>,
    exporter: Exporter,
    body: &mut impl Body,
    out: &mut impl Out,
) -> Result<Reply<S>, Refused> {
    let shown = whole(body, REFRESH_BODY_MOST).await?;
    // whoever sends something else hears it here, and the leader has no work with it
    if RefreshRequest::decode(&shown).is_err() {
        return Err(Refused::Bad(Bad::NotAllowed {
            field: "the question for a credential",
        }));
    }
    let asked = AskedRefresh {
        shown,
        exporter: exporter.as_bytes().to_vec(),
    };
    // A group without a leader is waited for, and that can take longer than a device waits. So the end of the connection
    // is looked at first, each time that the work goes on.
    let said = tokio::select! {
        biased;
        () = out.left() => return Err(Refused::Left),
        said = allowed.refresh(asked) => said?,
    };
    match said {
        // the body says which of the two it is
        Refreshed::Granted(answer) | Refreshed::NotTheNewest(answer) => {
            Reply::bytes(SessionRefreshAnswer {}, answer.into())
        }
        Refreshed::Refused(answer) => Err(Refused::NoCredential(Bytes::from(answer))),
        Refreshed::NotNow => Err(Refused::NotNow),
    }
}

impl Asked for MemberAssert {
    /// Each asks about himself alone.
    fn about(&self) -> About {
        About::Account
    }
}

/// Gives a member of an account a paper that says who he is there (`meta::registry::member`).
///
/// # Errors
/// He was taken out, he asks without a device, or nobody can answer now.
pub async fn member_assert<S: Store>(allowed: Allowed<S, may::Own>) -> Result<Reply<S>, Refused> {
    let (paper, until) = allowed.assert_member().await?;
    Reply::bytes(MemberAssertAnswer { until }, paper.into())
}

#[cfg(test)]
#[path = "refresh_test.rs"]
mod tests;
