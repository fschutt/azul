//! Whether the engine runs this app without a window (a scenario, a script): no device opens then, and nothing native is shown.

/// `AZ_BACKEND=headless`, or with no backend named its second name, `AZUL_HEADLESS=1`.
#[must_use]
pub fn is_headless() -> bool {
    let var = |name: &str| std::env::var(name).ok();
    headless(var("AZ_BACKEND").as_deref(), var("AZUL_HEADLESS").as_deref())
}

/// [`is_headless`] for these two variables (`alias`; off when empty, 0, off, false, no or none).
fn headless(backend: Option<&str>, alias: Option<&str>) -> bool {
    match backend {
        Some(backend) => backend.trim().eq_ignore_ascii_case("headless"),
        None => alias.is_some_and(|on| !matches!(on.trim().to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no" | "none")),
    }
}

#[cfg(test)]
#[path = "headless_test.rs"]
mod headless_test;
