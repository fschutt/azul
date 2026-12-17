//! Which server of a network orders the certificate of a site. A site that is served by many servers needs one certificate, and the
//! authority gives five of them for one set of names in seven days: so one server of the network orders it, and the others take
//! what it got. The choice is a pure function of the members of the network and the site, with no clock, no file and no state, so that
//! every part of the program that has the list of members (the command on the computer of the owner today, a server that has the signed
//! list of its network later) names the same server.
//!
//! The method is rendezvous hashing (highest random weight): every member gets a number from its name and the site, and the highest
//! number orders. The order in which the members are listed does not matter, a member that leaves moves the work only when it was the
//! one that ordered, and a member that joins takes the work of only the sites it scores highest for. The members after the first are the
//! ones that take the work in turn when the first cannot.

use azul_crypto::compat::sha256;

/// The words that start every number, so that a number of this function is never taken for a hash of the same names made for another
/// purpose.
const DOMAIN: &[u8] = b"azproxy-orderer 1\0";

/// The number of a member for a site: the first eight bytes of the hash of the domain, the name of the member, a zero byte and the
/// name of the site, as a big-endian number.
#[must_use]
pub fn score(member: &str, site: &str) -> u64 {
    let mut text = Vec::with_capacity(DOMAIN.len() + member.len() + 1 + site.len());
    text.extend_from_slice(DOMAIN);
    text.extend_from_slice(member.as_bytes());
    text.push(0);
    text.extend_from_slice(site.as_bytes());
    let hash = sha256(&text);
    u64::from_be_bytes([hash[0], hash[1], hash[2], hash[3], hash[4], hash[5], hash[6], hash[7]])
}

/// The members in the order in which they take the work of `site`: the highest number first, a member listed twice once, members with
/// the same number (it does not happen in practice) by name.
#[must_use]
pub fn ranked<'a, S: AsRef<str>>(members: &'a [S], site: &str) -> Vec<&'a str> {
    let mut found: Vec<(u64, &str)> = members.iter().map(AsRef::as_ref).map(|member| (score(member, site), member)).collect();
    found.sort_unstable_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(right.1)));
    found.dedup_by(|later, earlier| later.1 == earlier.1);
    found.into_iter().map(|(_, member)| member).collect()
}

/// The member that orders the certificate of `site`; `None` for a network that has no member.
#[must_use]
pub fn orderer<'a, S: AsRef<str>>(members: &'a [S], site: &str) -> Option<&'a str> {
    ranked(members, site).first().copied()
}

#[cfg(test)]
#[path = "orderer_test.rs"]
mod tests;
