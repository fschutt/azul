//! The questions of `azlin/1` and what the node does for each. This part knows who is asking and what he
//! may do; it knows no socket (`door.rs`).

use azlin_proto::contract4::native::Status;
use bytes::Bytes;

use super::between::{After, Asked, Behind, Body, Link, Out};

/// What the node does behind the door.
#[derive(Debug, Default)]
pub struct Verbs {}

/// What is known of one connection.
#[derive(Debug)]
pub struct Guest {}

impl Behind for Verbs {
    type Guest = Guest;

    fn enter(&self, _link: Link) -> Guest {
        Guest {}
    }

    async fn answer(
        &self,
        _guest: &Guest,
        _asked: Asked,
        _body: &mut impl Body,
        out: &mut impl Out,
    ) -> After {
        if out
            .begin(Status::UnsupportedVerb, Bytes::new())
            .await
            .is_ok()
        {
            // the client may have left meanwhile
            let _ = out.end();
        }
        After::Same
    }
}
