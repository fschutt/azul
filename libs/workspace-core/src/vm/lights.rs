//! The two lights of a provider, "inbound" and "outbound", for the role of the server. The lights
//! are the answer to one question before the user orders: will this server be able to do its job
//! on the network, and if not at first, what does it take?
//!
//! | role | inbound looks at | outbound looks at |
//! |---|---|---|
//! | mail | port 25 in, and the web ports 80 and 443 for the mail name | port 25 out (587 and 465 are told as the way to a relay) |
//! | pages | ports 80 and 443 in | HTTPS out |
//! | runner | SSH in | HTTPS out (to the code host and the registries) |
//!
//! A light is [`Light::Open`] (open now), [`Light::ClosedAtFirst`] (closed, and it can be opened:
//! a rule, a form, a month), [`Light::Closed`] (the provider does not open it) or
//! [`Light::NotKnown`]. Stock is not a light: it is a badge of the offer. A light is never told by
//! its colour alone: it has a word ([`Light::key`]) and a shape ([`Light::shape`]).
//!
//! The facts come from [`super::unblock`], so every light says whose word it is, the day it was
//! read, and whether it was read on a page at all. When the server exists and the app has MEASURED
//! a path ([`Probe`]), the measured result replaces the provider's claim for that path, and the
//! light says so.
//!
//! No call is made here. The probe itself is made by the Email section (a connect from the server).

use super::unblock::{Channel, Reach, Sourced, UnblockWay, Unblock};
use crate::words::Words;

/// What the server is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Mail,
    Pages,
    Runner,
}

/// Inbound or outbound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Inbound,
    Outbound,
}

impl Role {
    /// The words that name the role.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Role::Mail => "azworkspace-vm-role-mail",
            Role::Pages => "azworkspace-vm-role-pages",
            Role::Runner => "azworkspace-vm-role-runner",
        }
    }

    /// The paths a light looks at.
    #[must_use]
    pub const fn channels(self, direction: Direction) -> &'static [Channel] {
        match (self, direction) {
            (Role::Mail, Direction::Inbound) => &[Channel::InSmtp, Channel::InWeb],
            (Role::Mail, Direction::Outbound) => &[Channel::OutSmtp],
            (Role::Pages, Direction::Inbound) => &[Channel::InWeb],
            (Role::Runner, Direction::Inbound) => &[Channel::InSsh],
            (Role::Pages | Role::Runner, Direction::Outbound) => &[Channel::OutHttps],
        }
    }

    /// The paths that are told next to the lights and change no light: the way to a relay.
    #[must_use]
    pub const fn side_channels(self) -> &'static [Channel] {
        match self {
            Role::Mail => &[Channel::Out587, Channel::Out465],
            Role::Pages | Role::Runner => &[],
        }
    }
}

impl Direction {
    /// The words that name the light.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Direction::Inbound => "azworkspace-vm-light-inbound",
            Direction::Outbound => "azworkspace-vm-light-outbound",
        }
    }

    /// What the light of this role and direction covers, in words.
    #[must_use]
    pub const fn covers_key(self, role: Role) -> &'static str {
        match (role, self) {
            (Role::Mail, Direction::Inbound) => "azworkspace-vm-light-covers-mail-in",
            (Role::Mail, Direction::Outbound) => "azworkspace-vm-light-covers-mail-out",
            (Role::Pages, Direction::Inbound) => "azworkspace-vm-light-covers-pages-in",
            (Role::Pages, Direction::Outbound) => "azworkspace-vm-light-covers-pages-out",
            (Role::Runner, Direction::Inbound) => "azworkspace-vm-light-covers-runner-in",
            (Role::Runner, Direction::Outbound) => "azworkspace-vm-light-covers-runner-out",
        }
    }
}

/// The state of a light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    /// Open now. Green.
    Open,
    /// Closed at first, and it can be opened. Yellow.
    ClosedAtFirst,
    /// Closed, and the provider does not open it. Red.
    Closed,
    /// Not known. Grey.
    NotKnown,
}

/// The shape that goes with a light, for people who do not see the colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// A filled circle.
    Disc,
    /// A triangle.
    Triangle,
    /// A square with a bar.
    Square,
    /// An empty ring.
    Ring,
}

impl Light {
    /// The word of the light: "Open", "Closed at first", "Closed", "Not known".
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Light::Open => "azworkspace-vm-light-open",
            Light::ClosedAtFirst => "azworkspace-vm-light-closed-at-first",
            Light::Closed => "azworkspace-vm-light-closed",
            Light::NotKnown => "azworkspace-vm-light-not-known",
        }
    }

    /// The sentence that says why the light has its colour, with the provider as `provider`.
    #[must_use]
    pub const fn why_key(self) -> &'static str {
        match self {
            Light::Open => "azworkspace-vm-light-why-open",
            Light::ClosedAtFirst => "azworkspace-vm-light-why-closed-at-first",
            Light::Closed => "azworkspace-vm-light-why-closed",
            Light::NotKnown => "azworkspace-vm-light-why-not-known",
        }
    }

    /// The shape of the light.
    #[must_use]
    pub const fn shape(self) -> Shape {
        match self {
            Light::Open => Shape::Disc,
            Light::ClosedAtFirst => Shape::Triangle,
            Light::Closed => Shape::Square,
            Light::NotKnown => Shape::Ring,
        }
    }

    /// How bad the state is, from 0 (open) up: the worst of the paths of a light is the light, and
    /// the list of providers is ordered by it.
    #[must_use]
    pub const fn severity(self) -> u8 {
        match self {
            Light::Open => 0,
            Light::NotKnown => 1,
            Light::ClosedAtFirst => 2,
            Light::Closed => 3,
        }
    }
}

/// The light of one reach.
#[must_use]
pub const fn light_of(reach: Reach) -> Light {
    match reach {
        Reach::Open | Reach::RelayOnly => Light::Open,
        Reach::ClosedAtFirst => Light::ClosedAtFirst,
        Reach::Blocked | Reach::Capped => Light::Closed,
        Reach::Disputed | Reach::Unknown => Light::NotKnown,
    }
}

/// A path that was tried from the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    /// The connection was made.
    pub open: bool,
    /// Seconds since 1970 when it was tried.
    pub at: i64,
}

/// What the app measured on a server that exists. The measured result of a path replaces the
/// provider's claim for that path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    results: Vec<(Channel, Measured)>,
}

impl Probe {
    /// A probe with no result.
    #[must_use]
    pub fn new() -> Probe {
        Probe::default()
    }

    /// With the result for `channel` (a later result for the same path replaces an earlier one).
    #[must_use]
    pub fn with(mut self, channel: Channel, open: bool, at: i64) -> Probe {
        self.results.retain(|(c, _)| *c != channel);
        self.results.push((channel, Measured { open, at }));
        self
    }

    /// The result for `channel`, if there is one.
    #[must_use]
    pub fn get(&self, channel: Channel) -> Option<Measured> {
        self.results.iter().find(|(c, _)| *c == channel).map(|(_, m)| *m)
    }
}

/// Whose word a light is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The provider's own pages.
    ProviderSays,
    /// Measured on the server for every path of the light.
    Measured,
    /// Measured for some paths, the provider's word for the others.
    Both,
}

impl Source {
    /// The words of the source, for the small print of a light.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Source::ProviderSays => "azworkspace-vm-light-source-provider",
            Source::Measured => "azworkspace-vm-light-source-measured",
            Source::Both => "azworkspace-vm-light-source-both",
        }
    }
}

/// The day of a time in seconds since 1970, as `2026-12-09` (UTC). A time before 1970 or one past
/// the year 9999 is shown as the nearest day that fits.
#[must_use]
pub fn day_of(at: i64) -> String {
    let days = at.div_euclid(86_400).clamp(0, 2_932_896);
    // the days since 1970 as a calendar day (the civil-from-days method)
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// One path of a light and what is known about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub channel: Channel,
    /// What the provider says, with its source.
    pub claim: Sourced<Reach>,
    pub measured: Option<Measured>,
    /// What counts: the measured result where there is one.
    pub reach: Reach,
}

impl Part {
    /// The words of the path and of its state: "Mail out, port 25" and "Closed at first".
    #[must_use]
    pub fn words(&self) -> (Words, Words) {
        (Words::new(self.channel.key()), Words::new(self.reach.key()))
    }

    /// Whether the fact is read on a page or measured.
    #[must_use]
    pub const fn sure(&self) -> bool {
        self.measured.is_some() || self.claim.cite.verified()
    }
}

/// One light with what it rests on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LightView {
    pub direction: Direction,
    pub light: Light,
    pub source: Source,
    pub parts: Vec<Part>,
    /// Every part is read on a page or measured.
    pub verified: bool,
    /// The oldest day a claim was read, when the light rests on a claim at all.
    pub read: Option<&'static str>,
    /// The latest measurement (seconds since 1970), when there is one.
    pub measured_at: Option<i64>,
}

impl LightView {
    /// The word of the light.
    #[must_use]
    pub fn word(&self) -> Words {
        Words::new(self.light.key())
    }

    /// The small print of the light, for the popover: whose word it is and the day, and a warning
    /// when a part of it was not read on a page. `provider` is the name of the provider.
    #[must_use]
    pub fn notes(&self, provider: &str) -> Vec<Words> {
        let day = match (self.measured_at, self.read) {
            (Some(at), _) => day_of(at),
            (None, Some(read)) => read.to_string(),
            (None, None) => String::new(),
        };
        let mut notes = vec![Words::new(self.source.key()).arg("provider", provider).arg("day", day)];
        if !self.verified {
            notes.push(Words::new("azworkspace-vm-light-unverified").arg("provider", provider));
        }
        notes
    }
}

/// What the (?) of a light shows: what it covers, why it has its state, the paths it is made of
/// and whose word it is. Words only: the screen puts them into its own language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Popover {
    /// "Inbound" or "Outbound".
    pub title: Words,
    /// What the light covers for the role.
    pub covers: Words,
    /// The word of the light and the sentence that says why, with the provider.
    pub light: Words,
    pub why: Words,
    pub shape: Shape,
    /// Each path with its state and whether that fact was read on a page or measured.
    pub parts: Vec<PopoverPart>,
    /// Whose word it is, the day, and the warning when a part is a guess.
    pub notes: Vec<Words>,
}

/// One path in the popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PopoverPart {
    pub channel: Words,
    pub state: Words,
    pub sure: bool,
}

/// The two lights of a provider for a role, and the paths told next to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lights {
    pub provider: &'static str,
    pub role: Role,
    pub inbound: LightView,
    pub outbound: LightView,
    /// The way to a relay (587 and 465 for mail), which change no light.
    pub side: Vec<Part>,
}

impl Lights {
    /// The light of one direction.
    #[must_use]
    pub const fn view(&self, direction: Direction) -> &LightView {
        match direction {
            Direction::Inbound => &self.inbound,
            Direction::Outbound => &self.outbound,
        }
    }

    /// What the (?) of the light shows. `provider` is the name of the provider as the user knows it.
    #[must_use]
    pub fn popover(&self, direction: Direction, provider: &str) -> Popover {
        let view = self.view(direction);
        Popover {
            title: Words::new(direction.key()),
            covers: Words::new(direction.covers_key(self.role)),
            light: view.word(),
            why: Words::new(view.light.why_key()).arg("provider", provider),
            shape: view.light.shape(),
            parts: view.parts.iter().map(|p| PopoverPart { channel: Words::new(p.channel.key()), state: Words::new(p.reach.key()), sure: p.sure() }).collect(),
            notes: view.notes(provider),
        }
    }
}

/// What a measured closed path counts as: the provider's own closed state when it said closed, and
/// otherwise "closed at first" where the provider has a way to open it, and "closed" where it has
/// none.
fn measured_reach(entry: &Unblock, claim: Reach, measured: Measured) -> Reach {
    if measured.open {
        return Reach::Open;
    }
    match claim {
        Reach::ClosedAtFirst | Reach::Blocked | Reach::Capped => claim,
        _ => match entry.way.value {
            UnblockWay::NotAtAll => Reach::Blocked,
            _ => Reach::ClosedAtFirst,
        },
    }
}

fn part(entry: &Unblock, channel: Channel, probe: &Probe) -> Part {
    let claim = entry.reach(channel);
    let measured = probe.get(channel);
    let reach = match measured {
        Some(m) => measured_reach(entry, claim.value, m),
        None => claim.value,
    };
    Part { channel, claim, measured, reach }
}

fn view(entry: &Unblock, role: Role, direction: Direction, probe: &Probe) -> LightView {
    let parts: Vec<Part> = role.channels(direction).iter().map(|c| part(entry, *c, probe)).collect();
    let light = parts.iter().map(|p| light_of(p.reach)).max_by_key(|l| l.severity()).unwrap_or(Light::NotKnown);
    let measured_parts = parts.iter().filter(|p| p.measured.is_some()).count();
    let source = if measured_parts == 0 {
        Source::ProviderSays
    } else if measured_parts == parts.len() {
        Source::Measured
    } else {
        Source::Both
    };
    let read = parts.iter().filter(|p| p.measured.is_none()).map(|p| p.claim.cite.read).min();
    let measured_at = parts.iter().filter_map(|p| p.measured.map(|m| m.at)).max();
    let verified = parts.iter().all(Part::sure);
    LightView { direction, light, source, parts, verified, read, measured_at }
}

/// The lights of `entry` for `role`, with what was measured on the server, if anything.
#[must_use]
pub fn lights(entry: &Unblock, role: Role, probe: &Probe) -> Lights {
    Lights {
        provider: entry.id,
        role,
        inbound: view(entry, role, Direction::Inbound, probe),
        outbound: view(entry, role, Direction::Outbound, probe),
        side: role.side_channels().iter().map(|c| part(entry, *c, probe)).collect(),
    }
}

#[cfg(test)]
#[path = "lights_test.rs"]
mod lights_test;
