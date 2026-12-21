//! How strong the link of a call is and what the numbers of the statistics mean, who is here, a badge's words: pure, so that the
//! rules are tested without a window.

/// Whether a person is here: in the call (connected) or on their way into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Here,
    Connecting,
}

/// What a badge says of `n`: the number up to 99, "99+" beyond.
#[must_use]
pub(crate) fn badge(n: usize) -> String {
    if n > 99 {
        String::from("99+")
    } else {
        n.to_string()
    }
}

/// What a pie of the status slot means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Good,
    Busy,
    Warning,
    Danger,
}

/// One connection to another device, from the last statistics: direct (else through a relay) and
/// its round trip in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PathSample {
    pub direct: bool,
    pub rtt_ms: f64,
}

/// How the meeting server stands, for a link with no call to measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerState {
    /// None is set.
    Unset,
    /// Being asked.
    Asking,
    /// Asked and silent.
    Silent,
    /// Answers.
    Answering,
}

/// How strong the link is, 0 to 100, and what that means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Strength {
    pub percent: u32,
    pub tone: Tone,
}

/// The score of one connection: a direct one with a short round trip is whole, a relayed or slow
/// one is worth less.
#[must_use]
pub(crate) fn path_score(path: PathSample) -> u32 {
    let rtt = if path.rtt_ms.is_finite() && path.rtt_ms >= 0.0 { path.rtt_ms } else { 1_000.0 };
    match (path.direct, rtt) {
        (true, r) if r <= 80.0 => 100,
        (true, r) if r <= 200.0 => 85,
        (true, _) => 60,
        (false, r) if r <= 150.0 => 60,
        (false, r) if r <= 300.0 => 45,
        (false, _) => 25,
    }
}

/// The link: in a call the mean of the connections to the other people, else the meeting server's
/// answer.
#[must_use]
pub(crate) fn link_strength(paths: &[PathSample], server: ServerState) -> Strength {
    let (percent, tone) = if paths.is_empty() {
        match server {
            ServerState::Answering => (100, Tone::Good),
            ServerState::Asking => (50, Tone::Busy),
            ServerState::Silent => (0, Tone::Danger),
            ServerState::Unset => (0, Tone::Warning),
        }
    } else {
        let total: u32 = paths.iter().map(|p| path_score(*p)).sum();
        let count = u32::try_from(paths.len()).unwrap_or(u32::MAX).max(1);
        let mean = total / count;
        let tone = if mean >= 70 {
            Tone::Good
        } else if mean >= 40 {
            Tone::Warning
        } else {
            Tone::Danger
        };
        (mean, tone)
    };
    Strength { percent, tone }
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod nav_test;
