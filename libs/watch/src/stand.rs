//! Whether a server still gets jobs and secrets after an alert. Nobody asks this yet: the watch tells, and a person decides.

/// What follows from an alert by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Follows {
    /// Nothing but the alert.
    #[default]
    Tell,
    /// The server gets no new jobs and no secrets until a person has looked.
    HoldBack,
}

/// How a server stands.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Stand {
    Trusted,
    /// No new jobs, no secrets: since this alert.
    HeldBack { alert: String },
}

/// How a server stands with these alerts, which nobody has looked at yet: the id, the server that it is about, and whether it is critical.
pub fn stand<'a>(follows: Follows, server: &str, open: impl IntoIterator<Item = (&'a str, &'a str, bool)>) -> Stand {
    match follows {
        Follows::Tell => Stand::Trusted,
        Follows::HoldBack => open.into_iter().find(|(_, about, critical)| *critical && *about == server).map_or(Stand::Trusted, |(alert, ..)| Stand::HeldBack { alert: alert.to_string() }),
    }
}

#[cfg(test)]
#[path = "stand_test.rs"]
mod tests;
