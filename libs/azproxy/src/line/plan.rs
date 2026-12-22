//! What a site lets its pages do through the line: the table `line` of `azproxy.json`, as the version of the visitor says it. What is not in
//! it is not there: a page gives a name, and the host and the port are the ones of the file.

use crate::{relay::VisitorClaims, sqlgate::normalize::Value};

use super::counts::Rate;

/// Who may use something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// `anon`: everybody.
    Anyone,
    /// `user`: a visitor who is signed in.
    User,
    /// `group:NAME`: a visitor whose claim `user.group` names it.
    Group(String),
}

/// A host and a port that a page may reach by a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub who: Vec<Who>,
}

/// Where a page may send mail to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailTo {
    /// `self`: the visitor's own address, from the token.
    Visitor,
    /// An address, in small letters.
    Address(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    pub to: Vec<MailTo>,
    pub per_visitor: Rate,
    pub per_site: Rate,
}

/// The table `line`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub tcp: Vec<Target>,
    pub udp: Vec<Target>,
    pub mail: Option<Mail>,
}

/// Whether one of `who` is this visitor. A visitor without a sign-in is never one of a group, whatever claims are there.
#[must_use]
pub fn is_one_of(who: &[Who], visitor: &VisitorClaims) -> bool {
    who.iter().any(|who| match who {
        Who::Anyone => true,
        Who::User => visitor.signed_in,
        Who::Group(name) => visitor.signed_in && matches!(visitor.claims.get("user.group"), Some(Value::Bytes(groups)) if groups.split(|byte| *byte == b',').any(|group| group.trim_ascii() == name.as_bytes())),
    })
}

/// What a page asked for: a name, or the address as its program wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named<'a> {
    Name(&'a str),
    /// `host:port`, compared with the entries of the file and used for nothing else.
    To(&'a str),
}

/// The entry of `targets` that a page names and this visitor may use.
#[must_use]
pub fn find<'a>(targets: &'a [Target], named: Named<'_>, visitor: &VisitorClaims) -> Option<&'a Target> {
    targets.iter().filter(|target| is_one_of(&target.who, visitor)).find(|target| match named {
        Named::Name(name) => target.name == name,
        Named::To(to) => to.rsplit_once(':').is_some_and(|(host, port)| host.eq_ignore_ascii_case(&target.host) && port == target.port.to_string()),
    })
}

/// The plan of a version of the site.
///
/// The keys `line` of `azproxy.json` come with lane J (`SiteMeta::web`); until they are here no site has an entry, so nothing is open.
#[must_use]
pub fn of(_site: &crate::site::Site) -> Plan {
    Plan::default()
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod tests;
