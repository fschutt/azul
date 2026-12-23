//! "Join me": the invitation to a document that lies on the inviting person's device.
//!
//! It names the places of up to three devices (endpoint id and relay, never an ip address) and, behind the `#`, the
//! secret of a permission link. It is good while one of them is there and the link was not stopped.

use azul_room_core::find::Place;

const HEAD: &str = "azlin://join?";
/// The most places of an invitation.
pub const PLACES_MAX: usize = 3;
/// The longest invitation that is read.
const TEXT_MAX: usize = 4096;

/// An invitation to a document.
#[derive(Clone)]
pub struct Invite {
    pub places: Vec<Place>,
    /// The secret of the permission link.
    pub secret: String,
}

impl Invite {
    /// The invitation as a link.
    #[must_use]
    pub fn text(&self) -> String {
        let places: Vec<String> = self.places.iter().take(PLACES_MAX).map(|p| format!("at={}", p.word())).collect();
        format!("{HEAD}{}#{}", places.join("&"), self.secret)
    }

    /// `None` for anything that is no invitation.
    #[must_use]
    pub fn read(text: &str) -> Option<Invite> {
        let text = text.trim();
        if text.len() > TEXT_MAX {
            return None;
        }
        let (places, secret) = text.strip_prefix(HEAD)?.split_once('#')?;
        let places: Option<Vec<Place>> = places.split('&').map(|p| p.strip_prefix("at=").and_then(Place::read)).collect();
        let places = places.filter(|p| !p.is_empty() && p.len() <= PLACES_MAX)?;
        let is_secret = secret.len() == 192 && secret.bytes().all(|b| b.is_ascii_hexdigit());
        is_secret.then(|| Invite { places, secret: secret.to_string() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invitation_comes_back_and_what_is_none_is_refused() {
        let place = Place { node: "ab".repeat(32), relay: Some("https://relay.example".into()) };
        let invite = Invite { places: vec![place.clone(), Place { relay: None, ..place }], secret: "0f".repeat(96) };
        let text = invite.text();
        let back = Invite::read(&format!(" {text}\n")).expect("an invitation");
        assert_eq!((back.places, back.secret), (invite.places, invite.secret));
        for bad in [text.replace('#', "?"), text.replace("at=", "ip="), text[..text.len() - 1].to_string(), "azlin://join?#".into()] {
            assert!(Invite::read(&bad).is_none(), "{bad}");
        }
    }
}
