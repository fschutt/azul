//! The direct submission to ELSTER through ERiC, the tax administration's client library.
//!
//! Built only with the cargo feature `eric`, which needs the crate `eric-sdk` (0.7.2, Apache-2.0,
//! from the eric-rs repository; it binds ERiC's shared library) in azctl's dependencies:
//! `eric-sdk = { version = "0.7.2", optional = true }` and `eric = ["host", "dep:eric-sdk"]`. It is
//! not in the lockfile yet: the lead adds it after the supply-chain review. Without the feature,
//! `finance submit` writes what it would send and says what is missing.
//!
//! What only the operator can do first (notes/USER-TODO.md):
//! 1. register as an ELSTER developer and download ERiC (the shared library and its plugins);
//! 2. apply for the company's own manufacturer id (Hersteller-ID): ERiC refuses the shared test id
//!    for real filings; put it into `finance.toml` `[company] manufacturer_id`;
//! 3. hold the company's ELSTER certificate (a `.pfx` file from Mein ELSTER).
//!
//! The certificate's path and PIN are given at submit time only: the PIN from the terminal, or
//! from `AZCTL_ELSTER_PIN` in the environment of that one run (how AzCtl passes it). Neither is
//! ever written to a file, the keychain or Turso.

use std::path::Path;

use serde::Serialize;

/// What a submission carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A UStVA (`Anmeldungssteuern`).
    Ustva,
    /// An E-Bilanz (the XBRL in ELSTER's E-Bilanz element).
    Bilanz,
}

impl Kind {
    /// ERiC's data type and version ("Datenartversion" `UStVA_2026`, `Bilanz_6.9`). To be checked
    /// against ERiC's list of the release in use.
    #[must_use]
    #[cfg_attr(not(feature = "eric"), allow(dead_code))]
    pub fn taxonomy(self) -> (&'static str, &'static str) {
        match self {
            Kind::Ustva => ("UStVA", "2026"),
            Kind::Bilanz => ("Bilanz", "6.9"),
        }
    }
}

/// What ERiC answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Whether ERiC accepted it (validation passed, or the transfer went through).
    pub ok: bool,
    /// ERiC's validation answer (its XML).
    pub validation: String,
    /// The tax office's answer to a transfer (its XML, with the transfer ticket).
    pub server: String,
}

/// Sends the filings: ERiC with the feature, nothing without.
pub trait Submitter {
    /// ERiC's checks of the payload, nothing sent.
    fn validate(&self, kind: Kind, xml: &str) -> anyhow::Result<Report>;
    /// The transfer, signed with the certificate at `certificate` and its `pin`.
    fn send(&self, kind: Kind, xml: &str, certificate: &Path, pin: &str) -> anyhow::Result<Report>;
}

/// The submitter of a build without ERiC: it explains what is missing.
pub struct WithoutEric;

/// Why a build without ERiC cannot send.
pub const MISSING: &str = "this azctl is built without ERiC (cargo feature `eric`, crate eric-sdk \
                           0.7.2): upload the XML in Mein ELSTER instead, or build with the \
                           feature once ERiC, the manufacturer id and the certificate are there";

impl Submitter for WithoutEric {
    fn validate(&self, _kind: Kind, _xml: &str) -> anyhow::Result<Report> {
        Ok(Report {
            ok: false,
            validation: MISSING.to_string(),
            server: String::new(),
        })
    }

    fn send(
        &self,
        _kind: Kind,
        _xml: &str,
        _certificate: &Path,
        _pin: &str,
    ) -> anyhow::Result<Report> {
        Err(super::out::err(super::out::REFUSED, MISSING))
    }
}

/// The ERiC submitter: ERiC's shared library on the library path, its plugins and a log
/// directory.
#[cfg(feature = "eric")]
pub mod with_eric {
    use std::path::Path;

    use super::{Kind, Report, Submitter};

    pub struct EricSubmitter {
        eric: eric_sdk::Eric,
    }

    impl EricSubmitter {
        /// ERiC started with its log in `log` and its plugins in `plugins`.
        pub fn new(log: &Path, plugins: &Path) -> anyhow::Result<EricSubmitter> {
            let eric = eric_sdk::Eric::new(Some(log), Some(plugins))
                .map_err(|e| anyhow::anyhow!("ERiC does not start: {e:?}"))?;
            Ok(EricSubmitter { eric })
        }
    }

    impl Submitter for EricSubmitter {
        fn validate(&self, kind: Kind, xml: &str) -> anyhow::Result<Report> {
            let (t, v) = kind.taxonomy();
            let r = self
                .eric
                .validate(xml.to_string(), t, v, None)
                .map_err(|e| anyhow::anyhow!("ERiC refused it: {e:?}"))?;
            Ok(Report {
                ok: true,
                validation: r.validation_response().to_string(),
                server: r.server_response().to_string(),
            })
        }

        fn send(
            &self,
            kind: Kind,
            xml: &str,
            certificate: &Path,
            pin: &str,
        ) -> anyhow::Result<Report> {
            let (t, v) = kind.taxonomy();
            let r = self
                .eric
                .send(xml.to_string(), t, v, certificate, pin, None)
                .map_err(|e| anyhow::anyhow!("the transfer failed: {e:?}"))?;
            Ok(Report {
                ok: true,
                validation: r.validation_response().to_string(),
                server: r.server_response().to_string(),
            })
        }
    }
}

/// The submitter this build has: ERiC when built with it and `ERIC_LOG_PATH` / `PLUGIN_PATH` name
/// its directories, else [`WithoutEric`].
pub fn submitter() -> anyhow::Result<Box<dyn Submitter>> {
    #[cfg(feature = "eric")]
    {
        let log = crate::ctx::var_os("ERIC_LOG_PATH").map(std::path::PathBuf::from);
        let plugins = crate::ctx::var_os("PLUGIN_PATH").map(std::path::PathBuf::from);
        if let (Some(log), Some(plugins)) = (log, plugins) {
            return Ok(Box::new(with_eric::EricSubmitter::new(&log, &plugins)?));
        }
    }
    Ok(Box::new(WithoutEric))
}

/// The certificate's PIN for this run: `AZCTL_ELSTER_PIN`, else asked on the terminal. Never
/// stored.
pub fn pin() -> anyhow::Result<String> {
    if let Ok(p) = crate::ctx::var("AZCTL_ELSTER_PIN") {
        return Ok(p);
    }
    super::config::prompt_secret("the ELSTER certificate's PIN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_without_eric_validates_nothing_and_refuses_to_send() {
        let s = WithoutEric;
        let r = s.validate(Kind::Ustva, "<x/>").expect("a report");
        assert!(!r.ok && r.validation.contains("eric-sdk"));
        assert!(s
            .send(Kind::Bilanz, "<x/>", Path::new("c.pfx"), "0000")
            .is_err());
    }

    #[test]
    fn the_data_types_are_erics_ustva_2026_and_bilanz_6_9() {
        assert_eq!(Kind::Ustva.taxonomy(), ("UStVA", "2026"));
        assert_eq!(Kind::Bilanz.taxonomy(), ("Bilanz", "6.9"));
    }
}
