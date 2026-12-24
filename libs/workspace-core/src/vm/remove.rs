//! The one call the app makes at a provider of servers: it deletes a server that an earlier version
//! of the app ordered there, and the key that version registered for it ([`super::ordered`]). The
//! four providers differ in the address, in the path and in how they write a failure, so those
//! three are data here.
//!
//! The paths come from the public API descriptions read on 2026-12-09
//! (`docs/server-delete.md` of the testbeds). The token is in the `Authorization` header and
//! nowhere else.

use azul_storage::transport::{HttpReply, Transport};
use serde_json::Value;

use super::{
    api::{path_id, retry_after, text_at, Api, ApiError, Endpoint, ErrorKind, Lost},
    model::{Deleted, ProviderId},
};
use crate::{limits::Limits, stalwart_plan::Secret, words::Words};

/// Why there is no deletion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDeleted {
    /// Nothing was sent, or the provider said that it did nothing. The same call may do it later.
    Refused(Words),
    /// The same, and no try with what is kept here will ever do it: the provider does not take the token, or the number of the
    /// server is no number. The person ends the server on the page of the provider.
    ByHand(Words),
    /// The answer was lost, or the provider failed on its side: it may have done it.
    NoAnswer(Words),
}

/// What deletes a server at one provider.
pub trait Remover: Send + Sync {
    /// Which provider this is.
    fn id(&self) -> ProviderId;

    /// Deletes the server and, when an earlier version registered a key for it, that key.
    /// Idempotent: a server that is gone is [`Deleted::AlreadyGone`].
    ///
    /// # Errors
    ///
    /// The provider refused, or its answer is not known.
    fn delete(&self, id: &str, key_id: Option<&str>) -> Result<Deleted, NotDeleted>;
}

/// Where the servers and the keys of an account are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub base: &'static str,
    /// The path of a server without its id.
    pub servers: &'static str,
    /// The path of a key without its id. Linode took the key inside the order, so nothing of it is in the account.
    pub keys: Option<&'static str>,
}

/// The places of `provider`. BuyVM has no programming interface: a server there is ended on its page.
#[must_use]
pub const fn place_of(provider: ProviderId) -> Option<Place> {
    match provider {
        ProviderId::Hetzner => Some(Place { base: "https://api.hetzner.cloud/v1", servers: "/servers", keys: Some("/ssh_keys") }),
        ProviderId::Vultr => Some(Place { base: "https://api.vultr.com/v2", servers: "/instances", keys: Some("/ssh-keys") }),
        ProviderId::DigitalOcean => Some(Place { base: "https://api.digitalocean.com/v2", servers: "/droplets", keys: Some("/account/keys") }),
        ProviderId::Linode => Some(Place { base: "https://api.linode.com/v4", servers: "/linode/instances", keys: None }),
        ProviderId::BuyVm => None,
    }
}

/// The failure of an answer, in the form its provider writes it.
fn failure(provider: ProviderId, reply: &HttpReply) -> ApiError {
    let value: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
    let (code, message) = match provider {
        // {"error":{"code":"locked","message":"..."}}
        ProviderId::Hetzner => (text_at(&value, &[&["error", "code"]]), text_at(&value, &[&["error", "message"]])),
        // {"error":"Invalid API token.","status":401}
        ProviderId::Vultr => (None, text_at(&value, &[&["error"], &["error", "message"]])),
        // {"id":"unauthorized","message":"..."}
        ProviderId::DigitalOcean => (text_at(&value, &[&["id"]]), text_at(&value, &[&["message"]])),
        // {"errors":[{"field":"label","reason":"..."}]}
        ProviderId::Linode => {
            let first = value.get("errors").and_then(Value::as_array).and_then(|errors| errors.first());
            let of = |name: &str| first.and_then(|error| error.get(name)).and_then(Value::as_str);
            (of("field"), of("reason"))
        }
        ProviderId::BuyVm => (None, None),
    };
    ApiError::classify(reply.status, code.unwrap_or_default(), message.unwrap_or_default(), retry_after(reply))
}

/// The client of one provider.
pub struct ServerApi<'a> {
    api: Api<'a>,
    provider: ProviderId,
    place: Place,
}

impl<'a> ServerApi<'a> {
    /// A client of the real service. `None` for a provider without a programming interface.
    #[must_use]
    pub fn production(provider: ProviderId, transport: &'a dyn Transport, token: Secret, limits: Limits) -> Option<ServerApi<'a>> {
        let place = place_of(provider)?;
        Some(ServerApi { api: Api::new(provider, transport, token, Endpoint::production(place.base), limits), provider, place })
    }

    /// Takes the key of a deleted server out of the account. Nothing uses it any more, so a key that
    /// stays is no reason to say that the server is still there.
    fn drop_key(&self, id: &str) {
        if let (Some(keys), Ok(id)) = (self.place.keys, path_id(id)) {
            // drop: the key opens nothing once the server is gone
            let _ = self.api.delete(&format!("{keys}/{id}"));
        }
    }
}

impl Remover for ServerApi<'_> {
    fn id(&self) -> ProviderId {
        self.provider
    }

    fn delete(&self, id: &str, key_id: Option<&str>) -> Result<Deleted, NotDeleted> {
        let id = path_id(id).map_err(NotDeleted::ByHand)?;
        let reply = self.api.delete(&format!("{}/{id}", self.place.servers)).map_err(|lost| match lost {
            Lost::NotSent(words) => NotDeleted::Refused(words),
            Lost::NoAnswer(words) => NotDeleted::NoAnswer(words),
        })?;
        let deleted = if reply.status == 404 {
            Deleted::AlreadyGone
        } else if reply.is_success() {
            Deleted::Done
        } else {
            let error = failure(self.provider, &reply);
            let kind = error.kind;
            let words = self.api.failure_words(error);
            return Err(match kind {
                ErrorKind::ServerSide | ErrorKind::Other => NotDeleted::NoAnswer(words),
                ErrorKind::InvalidToken | ErrorKind::NoPermission => NotDeleted::ByHand(words),
                ErrorKind::NeedsAccountStep
                | ErrorKind::QuotaExceeded
                | ErrorKind::Unavailable
                | ErrorKind::RateLimited
                | ErrorKind::Duplicate
                | ErrorKind::Invalid
                | ErrorKind::NotFound => NotDeleted::Refused(words),
            });
        };
        if let Some(key) = key_id {
            self.drop_key(key);
        }
        Ok(deleted)
    }
}

#[cfg(test)]
#[path = "remove_test.rs"]
mod remove_test;
