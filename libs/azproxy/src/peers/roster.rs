//! Who is in the networks of this server: the signed lists that name it, read from its folder.

use std::net::IpAddr;

use azlin_mesh::{Id, Member};

use crate::{
    proxylist::{self, Kept, ProxyList},
    store::Store,
};

/// The signed lists that name this server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
    pub lists: Vec<ProxyList>,
    /// The networks whose list is there and cannot be read, and never could be since the start: nobody can say who is in them.
    pub unread: Vec<String>,
    /// The networks in `lists` whose file can no longer be read: the list that was read before holds, and no server brings a newer one.
    pub stale: Vec<String>,
}

impl Roster {
    /// Whether the server with this link id is in `network`: the one place that says who may open a link.
    pub fn member(&self, network: &str, link: &Id) -> Member {
        if self.lists.iter().any(|list| list.network == network && list.members.iter().any(|member| member.link == *link)) {
            Member::Yes
        } else if self.unread.iter().any(|unread| unread == network) {
            Member::NotKnown
        } else {
            Member::No
        }
    }

    /// The name inside azproxy (the fingerprint) of the server with this link id.
    #[must_use]
    pub fn server(&self, network: &str, link: &Id) -> Option<String> {
        self.lists.iter().filter(|list| list.network == network).flat_map(|list| &list.members).find(|member| member.link == *link).map(|member| member.id.clone())
    }

    /// The other servers of `network` (or of any, for `None`) that have the address `from`.
    #[must_use]
    pub fn at(&self, network: Option<&str>, from: IpAddr, own: &str) -> Vec<String> {
        // A listener on `::` sees an IPv4 caller as ::ffff:a.b.c.d.
        let from = from.to_canonical();
        let lists = self.lists.iter().filter(|list| network.is_none_or(|network| list.network == network));
        lists.flat_map(|list| &list.members).filter(|member| member.id != own && member.addresses.iter().any(|address| address.to_canonical() == from)).map(|member| member.id.clone()).collect()
    }

    /// Whether the servers run the apps of each other: only a server that is in one network does. A server does not know which network a
    /// site belongs to, so one in two networks would hand the secrets and the visitors of one to the servers of the other. A list that says
    /// nothing may be of a second network.
    #[must_use]
    pub fn shares_apps(&self) -> bool {
        self.networks() <= 1
    }

    pub(super) fn networks(&self) -> usize {
        self.lists.len() + self.unread.len()
    }

    /// The lists in the folder of the server. For one that is there and cannot be read (no more files may be open, the disk fails) the one of
    /// `before` stays, and the reason comes with them: a server that took it for no list would leave its network for that moment, close its
    /// links and run the apps by itself.
    pub(super) fn read(store: &Store, own: &str, before: &Roster) -> (Roster, Option<String>) {
        let networks = match proxylist::read_networks(store.root()) {
            Ok(networks) => networks,
            Err(failure) => return (before.clone(), Some(failure.message)),
        };
        let (mut lists, mut unread, mut stale, mut trouble) = (Vec::new(), Vec::new(), Vec::new(), None);
        for network in networks {
            let why = match proxylist::kept(store.root(), &network) {
                Ok(Kept::Nothing) => continue,
                Ok(Kept::List(list)) => {
                    lists.push(list);
                    continue;
                }
                Ok(Kept::Damaged(why)) => why,
                Err(failure) => failure.message,
            };
            trouble = Some(why);
            match before.lists.iter().find(|list| list.network == network) {
                Some(list) => {
                    lists.push(list.clone());
                    stale.push(network);
                }
                None => unread.push(network),
            }
        }
        lists.retain(|list: &ProxyList| list.member(own).is_some());
        (Roster { lists, unread, stale }, trouble)
    }

    /// What the owner reads about the lists that cannot be read.
    pub(super) fn problems(&self) -> impl Iterator<Item = String> + '_ {
        let unread = self.unread.iter().map(|network| format!("the list of the servers of {network} (proxylist/{network}.txt) cannot be read, so this server talks to none of them: send it again (AzWorkspace: Send server list)"));
        let stale = self.stale.iter().map(|network| format!("the list of the servers of {network} (proxylist/{network}.txt) can no longer be read, so this server goes by the one from before and learns of no change: send it again (AzWorkspace: Send server list)"));
        unread.chain(stale)
    }
}

/// Whether the server of `root` is in a network with others: they run the apps it has no runner for.
#[must_use]
pub fn has_others(store: &Store) -> bool {
    let proxy = Store::new(store.proxy_root());
    let Ok(own) = crate::control::proxy_fingerprint(&proxy) else { return false };
    let (roster, _) = Roster::read(&proxy, &own, &Roster::default());
    roster.shares_apps() && roster.lists.iter().any(|list| list.members.len() > 1)
}
