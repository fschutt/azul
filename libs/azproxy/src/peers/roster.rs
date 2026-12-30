//! Who is in the network of this server: the signed list that names it, as it was at the last look.

use std::{net::IpAddr, sync::Arc};

use azlin_mesh::{kept::Held, Id};

use super::joined::Joined;
use crate::{
    clock::Clock,
    serverlist::{self, LinkId, ServerList, Stays},
    store::{rooms, Store},
};

/// The signed list that names this server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
    /// `None` for a server in no network, and for one whose list could never be read since the start: nobody can say then who is in it.
    pub list: Option<ServerList>,
    /// What is wrong with the list, for the owner. The one of before holds meanwhile.
    pub trouble: Option<String>,
}

impl Roster {
    /// Whether this server can say with whom it shares its apps: it has a list, or it is in no network. One whose list cannot be read since the start may have others
    /// beside it that run the same app with the same database.
    #[must_use]
    pub fn is_known(&self) -> bool {
        self.list.is_some() || self.trouble.is_none()
    }

    /// The name inside azproxy (the fingerprint) of the server with this link id.
    #[must_use]
    pub fn server(&self, link: &Id) -> Option<String> {
        self.list.iter().flat_map(|list| &list.members).find(|member| member.link == *link).map(|member| member.id.clone())
    }

    /// Whether the server with this link id has the address `from` in the list. A key that somebody copied out of a backup opens nothing from another place.
    #[must_use]
    pub fn comes_from(&self, link: &Id, from: IpAddr) -> bool {
        let from = from.to_canonical();
        self.list.iter().flat_map(|list| &list.members).any(|member| member.link == *link && member.addresses.iter().any(|address| address.to_canonical() == from))
    }

    /// Whether another server than `own` has the address `from`.
    #[must_use]
    pub fn is_at(&self, from: IpAddr, own: &str) -> bool {
        // A listener on `::` sees an IPv4 caller as ::ffff:a.b.c.d.
        let from = from.to_canonical();
        self.list.iter().flat_map(|list| &list.members).any(|member| member.id != own && member.addresses.iter().any(|address| address.to_canonical() == from))
    }

    /// Looks in which network the server of `store` is, and which list holds there. `had` and `before` are what the last look found, `own` is the fingerprint of its key.
    ///
    /// For a list that is there and cannot be read (no more files may be open, the disk fails) the one of `before` stays, and the reason comes with it: a server that
    /// took it for no list would leave its network for that moment, close its links and run the apps by itself.
    pub(super) fn look(store: &Store, own: &str, clock: &Clock, had: Option<&Arc<Joined>>, before: &Roster) -> (Option<Arc<Joined>>, Roster) {
        let stays = |why: String| (had.cloned(), Roster { list: before.list.clone(), trouble: Some(why) });
        match rooms::counts(store) {
            Ok(true) => {}
            // A command moved the server. This program still shows the sites of the folder that it was started in, and it is in no network with it any more.
            Ok(false) => return (None, Roster::default()),
            Err(failure) => return stays(failure.message),
        }
        let name = match serverlist::joined(store) {
            Ok(serverlist::Joined::NoNetwork) => return (None, Roster::default()),
            Ok(serverlist::Joined::In(name)) => name,
            Err(failure) => return stays(failure.message),
        };
        // A list that was founded another time is here only after this server was out: a command takes no other one in place of the one that is there.
        let is_over = |joined: &Joined| match joined.net.kept().held() {
            Held::NoFile | Held::FoundedAgain => true,
            Held::List(_) | Held::NotStored(..) | Held::Before(..) | Held::NotRead(_) => false,
        };
        let anew = || Joined::of(store, &name, clock).map(Arc::new).map_err(|failure| failure.message);
        let joined = match had.filter(|had| had.net.network() == name && !is_over(had)) {
            Some(had) => Arc::clone(had),
            None => match anew() {
                Ok(joined) => joined,
                Err(why) => return (None, Roster { list: None, trouble: Some(why) }),
            },
        };
        let (list, trouble) = list_of(&joined, before);
        let Some(list) = list else { return (Some(joined), Roster { list: None, trouble }) };
        let names = |link: &LinkId| list.members.iter().any(|member| member.link == *link);
        if names(joined.net.me().id()) {
            return (Some(joined), Roster { list: Some(list), trouble });
        }
        match serverlist::leave_when_out(store, &name) {
            Ok(Stays::Out) => (None, Roster::default()),
            // The owner has put it in again with a new key, which this program did not know yet.
            Ok(Stays::WithKey(link)) if names(&link) => match anew() {
                Ok(joined) => (Some(joined), Roster { list: Some(list), trouble }),
                Err(why) => stays(why),
            },
            Ok(Stays::WithKey(_)) if list.member(own).is_some() => {
                let why = format!("the list of {name} names another key for the links of this server than it has, so no other server lets it in: azproxy network move SERVER {name}");
                (Some(joined), Roster { list: Some(list), trouble: Some(why) })
            }
            // What this program knows takes it out, and the file does not say it yet: it asks and answers nobody meanwhile.
            Ok(Stays::WithKey(_)) => (Some(joined), Roster { list: None, trouble: Some(trouble.unwrap_or_else(|| format!("the newest list of {name} does not name this server"))) }),
            Err(failure) => (Some(joined), Roster { list: None, trouble: Some(failure.message) }),
        }
    }
}

/// The list that holds, and what is wrong with its file.
fn list_of(joined: &Joined, before: &Roster) -> (Option<ServerList>, Option<String>) {
    let held = joined.net.kept().held();
    let trouble = match &held {
        Held::NoFile | Held::List(_) => None,
        Held::NotStored(..) | Held::Before(..) | Held::NotRead(_) | Held::FoundedAgain => Some(held.to_string()),
    };
    match held.known().map(|known| ServerList::of(known.list())) {
        None => (None, trouble),
        Some(Ok(list)) => (Some(list), trouble),
        Some(Err(why)) => (before.list.clone().filter(|list| list.network == joined.net.network()), Some(why)),
    }
}
