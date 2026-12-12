//! The languages bar: the shares of a repository's languages as percentages and the colour of
//! each segment (picture 01: "Go 82%  Dockerfile 11%  Makefile 7%").

/// One segment of the bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub name: String,
    /// 0.0 to 100.0.
    pub percent: f32,
    /// `#rrggbb`.
    pub color: &'static str,
}

/// The colour a language has on the bar; a grey for one without its own.
#[must_use]
pub fn color_of(name: &str) -> &'static str {
    match name {
        "Go" => "#00a7c7",
        "Dockerfile" => "#384d54",
        "Makefile" => "#427819",
        "Rust" => "#c98a5e",
        "Python" => "#3572a5",
        "JavaScript" => "#d6c52e",
        "TypeScript" => "#3178c6",
        "C" => "#555555",
        "C++" => "#d1457b",
        "Java" => "#b07219",
        "Kotlin" => "#a97bff",
        "Swift" => "#e8573f",
        "Shell" => "#4f8a2e",
        "HTML" => "#e34c26",
        "CSS" => "#7b4fa8",
        _ => "#8a8780",
    }
}

/// The shares of `languages` (bytes per language, biggest first). A share under 0.1 % is left
/// out; the shares of the others are percentages of the whole, so the bar can end short of full
/// where small ones were dropped.
#[must_use]
pub fn shares(languages: &[(String, u64)]) -> Vec<Share> {
    let total: u64 = languages.iter().map(|(_, n)| *n).sum();
    if total == 0 {
        return Vec::new();
    }
    languages
        .iter()
        .map(|(name, n)| Share {
            name: name.clone(),
            percent: (*n as f64 * 100.0 / total as f64) as f32,
            color: color_of(name),
        })
        .filter(|s| s.percent >= 0.1)
        .collect()
}

/// `82` or `0.4`: a whole number from 1 % on, one decimal below, as the legend writes it.
#[must_use]
pub fn percent_text(percent: f32) -> String {
    if percent >= 1.0 {
        format!("{}", percent.round() as u32)
    } else {
        format!("{percent:.1}")
    }
}

#[cfg(test)]
#[path = "languages_test.rs"]
mod languages_test;
