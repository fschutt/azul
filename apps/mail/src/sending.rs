//! The "Sending" section of the account settings: the form over SEND's `send::SendSettings`.
//!
//! The settings themselves are SEND's (`send.rs`): `SendSettings::load` / `save` keep them in
//! `<AzMail folder>/<account id>/sending.json` next to the account's `account.json`, with no
//! secret in it. This module is only what the settings page shows and edits: the route (direct
//! delivery to each receiver's mail server - the default -, one SMTP server `host:port`, or -
//! optional - the account's own outgoing server, signed in, or a relay service such as Resend or
//! Amazon SES (beta): [`ROUTE_CHOICES`]) and STARTTLS
//! (`TlsPolicy`: on - required: a server without it gets nothing - or off, for a server that
//! speaks no TLS), and client-side DKIM ([`SendingForm::apply_dkim`]:
//! on or off, the signing domain, the selector, the public half of the key `crate::dkim`
//! made). Everything else in the settings (the EHLO name, a test CA, the direct port, the
//! policy override, a key file named by hand) is kept as it is when the form is applied.

use crate::{
    dkim, relay,
    send::{DkimSettings, SendRoute, SendSettings, TlsPolicy},
};

/// The port the form proposes for an SMTP server (submission with STARTTLS).
pub const SUBMISSION_PORT: u16 = 587;

/// The address a relay preset is checked with when the form is applied: only the region and the login are saved,
/// and the preset names no region or login of the address.
const PLACEHOLDER_ADDRESS: &str = "address@example.org";

/// The sending settings a new account starts with. An IMAP account sends through its own outgoing
/// server, signed in with the credentials it reads mail with: that is what every mail client does,
/// and what works from a home connection (direct delivery needs an open port 25 and a DKIM key in
/// the sender's DNS; Account Settings, Sending, switches to it). An Azlin account's mail does not
/// go through an outgoing server.
#[must_use]
pub fn start_settings() -> SendSettings {
    SendSettings {
        route: SendRoute::Submission,
        ..SendSettings::default()
    }
}

/// `settings` for the account saved: an Azlin account has no outgoing server to sign in to, so a
/// new one keeps the direct route whatever the starting settings said.
#[must_use]
pub fn settings_for(azlin: bool, settings: SendSettings) -> SendSettings {
    if azlin && settings.route == SendRoute::Submission {
        return SendSettings {
            route: SendRoute::Direct,
            ..settings
        };
    }
    settings
}

/// [`settings_for`] for `account`: an Azlin account that sends through its mail server's submission (mode B: the drive names the
/// server, `server_settings`) keeps that route.
#[must_use]
pub fn settings_for_account(account: &crate::account::Account, settings: SendSettings) -> SendSettings {
    if account.is_azlin() && settings.azlin_submission {
        return settings;
    }
    settings_for(account.is_azlin(), settings)
}

/// The page's route choices, in the order it shows them ([`SendingForm::route_index`]).
/// Keys of the resources: the page says them in the window's language.
pub const ROUTE_CHOICES: [&str; 4] = [
    "azmail-route-direct",
    "azmail-route-smtp",
    "azmail-route-provider-sign-in",
    "azmail-route-relay",
];

/// What is wrong with signing in to the account's outgoing server `host:port` with
/// `settings`: a password never goes unencrypted to another computer. Only submission signs
/// in; the other routes have nothing to check.
pub fn check_submission(settings: &SendSettings, host: &str, port: u16) -> Result<(), String> {
    match settings.route {
        SendRoute::Submission => {
            crate::submit::submission_security(host, port, settings.tls).map(|_| ())
        }
        SendRoute::Direct | SendRoute::Smtp { .. } | SendRoute::Relay { .. } => Ok(()),
    }
}

/// One line for the status bar and the settings page: "Direct delivery" or "SMTP
/// localhost:2525" (", STARTTLS" / ", STARTTLS required"), and ", DKIM-signed (<domain>)" for
/// an account that signs.
pub fn describe(settings: &SendSettings) -> String {
    use azul_appkit::l10n::{t, t_args, Arg};
    let route = match &settings.route {
        SendRoute::Direct => t("azmail-route-direct-delivery"),
        SendRoute::Submission => t("azmail-route-provider-signed-in"),
        SendRoute::Relay { preset, .. } => {
            let service = crate::relay::preset(preset).map_or(preset.as_str(), |p| p.name);
            t_args("azmail-route-relay-described", &[("service", Arg::from(service))])
        }
        SendRoute::Smtp { host, port } => {
            let tls = match settings.tls {
                TlsPolicy::Required => t("azmail-route-tls-required"),
                TlsPolicy::Implicit => String::from(", TLS"),
                TlsPolicy::Off => String::new(),
            };
            format!("SMTP {host}:{port}{tls}")
        }
    };
    match &settings.dkim {
        Some(dkim) => t_args(
            "azmail-route-dkim-signed",
            &[("route", Arg::from(route)), ("domain", Arg::from(dkim.domain.as_str()))],
        ),
        None => route,
    }
}

/// The "Sending" section's fields as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SendingForm {
    /// "Through an SMTP server" is chosen (else direct delivery, or submission).
    pub smtp: bool,
    /// "Through my provider's server (sign in)" is chosen: the account's outgoing server,
    /// signed in with its password or token.
    pub submission: bool,
    pub host: String,
    pub port: String,
    pub starttls: bool,
    /// "Sign my mail with DKIM" is ticked.
    pub dkim: bool,
    /// The signing domain as typed; empty: the address's domain.
    pub dkim_domain: String,
    /// The selector as typed; empty: the saved one, else `dkim::default_selector`.
    pub dkim_selector: String,
    /// The account's signature as typed.
    pub signature: String,
    /// "Through a relay service" is chosen (beta).
    pub relay: bool,
    /// The relay service chosen, as an index into [`relay::PRESETS`].
    pub relay_preset: usize,
    /// The region of the service as typed (for a service that has one for each region).
    pub relay_region: String,
    /// The SMTP login of the service as typed (for a service that wants the person's own).
    pub relay_login: String,
    /// The key of the service as typed: empty keeps the saved one. Never saved with the settings.
    pub relay_key: String,
}

impl SendingForm {
    /// The form showing `settings`.
    pub fn from_settings(settings: &SendSettings) -> SendingForm {
        let starttls = settings.tls != TlsPolicy::Off;
        let mut form = match &settings.route {
            SendRoute::Direct | SendRoute::Submission => SendingForm {
                smtp: false,
                submission: settings.route == SendRoute::Submission,
                host: String::new(),
                port: SUBMISSION_PORT.to_string(),
                starttls,
                ..SendingForm::default()
            },
            SendRoute::Smtp { host, port } => SendingForm {
                smtp: true,
                host: host.clone(),
                port: port.to_string(),
                starttls,
                ..SendingForm::default()
            },
            SendRoute::Relay {
                preset,
                region,
                login,
            } => SendingForm {
                relay: true,
                relay_preset: relay::PRESETS.iter().position(|p| p.id == preset).unwrap_or(0),
                relay_region: region.clone(),
                relay_login: login.clone(),
                port: SUBMISSION_PORT.to_string(),
                starttls,
                ..SendingForm::default()
            },
        };
        form.signature = settings.signature.clone();
        if let Some(dkim) = &settings.dkim {
            form.dkim = true;
            form.dkim_domain = dkim.domain.clone();
            form.dkim_selector = dkim.selector.clone();
        }
        form
    }

    /// `settings` with the form's DKIM choice: unticked, unsigned; ticked, signed as the typed
    /// domain (else `email`'s) with the typed selector (else the saved one, else the one for a
    /// key made at `now`) and `public_key` (a key just created; empty: the saved one), or what
    /// is wrong - a provider's domain, a selector that is no DNS label, no key at all.
    pub fn apply_dkim(
        &self,
        settings: SendSettings,
        email: &str,
        public_key: &str,
        now: i64,
    ) -> Result<SendSettings, String> {
        if !self.dkim {
            return Ok(SendSettings {
                dkim: None,
                ..settings
            });
        }
        let saved = settings.dkim.clone().unwrap_or_default();
        let domain = match self.dkim_domain.trim() {
            "" => crate::account::email_domain(email).unwrap_or_default(),
            typed => typed.trim_end_matches('.').to_ascii_lowercase(),
        };
        dkim::can_sign_for(&domain)?;
        let selector = match self.dkim_selector.trim() {
            "" if !saved.selector.is_empty() => saved.selector.clone(),
            "" => dkim::default_selector(now),
            typed => typed.to_string(),
        };
        if !dkim::is_selector(&selector) {
            return Err(azul_appkit::l10n::t_args(
                "azmail-dkim-bad-selector",
                &[("selector", azul_appkit::l10n::Arg::from(selector.as_str()))],
            ));
        }
        let public_key = match public_key.trim() {
            "" => saved.public_key.clone(),
            new => new.to_string(),
        };
        if public_key.is_empty() && saved.key_file.is_none() {
            return Err(azul_appkit::l10n::t("azmail-dkim-create-key-first"));
        }
        Ok(SendSettings {
            dkim: Some(DkimSettings {
                domain,
                selector,
                key_file: saved.key_file,
                public_key,
            }),
            ..settings
        })
    }

    /// The chosen route as an index into [`ROUTE_CHOICES`].
    pub fn route_index(&self) -> usize {
        if self.relay {
            3
        } else if self.submission {
            2
        } else {
            usize::from(self.smtp)
        }
    }

    /// Chooses the route at `index` of [`ROUTE_CHOICES`].
    pub fn choose_route(&mut self, index: usize) {
        self.smtp = index == 1;
        self.submission = index == 2;
        self.relay = index == 3;
    }

    /// The relay service chosen: `None` when the index names no preset (it cannot, from the page).
    pub fn relay_service(&self) -> Option<&'static relay::Preset> {
        relay::PRESETS.get(self.relay_preset)
    }

    /// The route of a relay service as the form has it, or what is wrong with it: a service that has a host for each
    /// region and none named, a region that is no region name, a login that is needed and not typed. Nothing is
    /// saved of the key.
    fn apply_relay(&self) -> Result<SendRoute, String> {
        use azul_appkit::l10n::{t, t_args, Arg};
        let Some(service) = self.relay_service() else {
            return Err(t("azmail-relay-choose-service"));
        };
        // The service's own check, made for any address: the user name of the account's own address is no part of
        // the route (the sending code reads it again from the sender of each mail).
        match service.relay(PLACEHOLDER_ADDRESS, &self.relay_region, &self.relay_login) {
            Ok(_) => {}
            Err(relay::RelayError::NoRegion) => return Err(t("azmail-relay-enter-region")),
            Err(relay::RelayError::BadRegion(region)) => {
                return Err(t_args("azmail-relay-bad-region", &[("region", Arg::from(region.as_str()))]));
            }
            Err(relay::RelayError::NoLogin) => return Err(t("azmail-relay-enter-login")),
        }
        Ok(SendRoute::Relay {
            preset: service.id.to_string(),
            region: if service.regional {
                self.relay_region.trim().to_ascii_lowercase()
            } else {
                String::new()
            },
            login: if service.login == relay::Login::Typed {
                self.relay_login.trim().to_string()
            } else {
                String::new()
            },
        })
    }

    /// `settings` with the form's route and STARTTLS choice (every other setting kept), or
    /// what is wrong with the form.
    pub fn apply(&self, settings: &SendSettings) -> Result<SendSettings, String> {
        let mut applied = settings.clone();
        applied.signature = crate::compose::clean_signature(&self.signature);
        applied.tls = match (self.starttls, settings.tls) {
            (false, _) => TlsPolicy::Off,
            // Ticked: STARTTLS, required.
            (true, TlsPolicy::Off) => TlsPolicy::Required,
            // TLS from the first byte is submission's: the other routes speak STARTTLS.
            (true, TlsPolicy::Implicit) if !self.submission => TlsPolicy::Required,
            (true, kept) => kept,
        };
        if self.submission {
            applied.route = SendRoute::Submission;
            return Ok(applied);
        }
        if self.relay {
            applied.route = self.apply_relay()?;
            return Ok(applied);
        }
        if !self.smtp {
            applied.route = SendRoute::Direct;
            return Ok(applied);
        }
        let host = self.host.trim();
        if host.is_empty() || host.contains(char::is_whitespace) {
            return Err(azul_appkit::l10n::t("azmail-smtp-enter-server"));
        }
        let port = match self.port.trim() {
            "" => SUBMISSION_PORT,
            text => match text.parse::<u16>() {
                Ok(port) if port > 0 => port,
                _ => return Err(azul_appkit::l10n::t("azmail-smtp-bad-port")),
            },
        };
        applied.route = SendRoute::Smtp {
            host: host.to_string(),
            port,
        };
        Ok(applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MailFolder, TempDir};

    fn smtp(host: &str, port: u16, tls: TlsPolicy) -> SendSettings {
        SendSettings {
            route: SendRoute::Smtp {
                host: host.to_string(),
                port,
            },
            tls,
            ..SendSettings::default()
        }
    }

    #[test]
    fn an_account_sends_directly_until_it_is_told_otherwise() {
        let _words = crate::l10n::in_english();
        let form = SendingForm::from_settings(&SendSettings::default());
        assert!(!form.smtp);
        assert_eq!(form.port, SUBMISSION_PORT.to_string(), "the form proposes 587");
        assert!(form.starttls);
        assert_eq!(form.apply(&SendSettings::default()), Ok(SendSettings::default()));
        assert_eq!(describe(&SendSettings::default()), "Direct delivery");
    }

    /// RED before: a new account sent by direct delivery to the recipients' servers: from a home
    /// connection that goes nowhere (port 25 is closed, and the sender's DNS has no DKIM key).
    #[test]
    fn a_new_imap_account_sends_through_its_own_server_and_an_azlin_one_does_not() {
        assert_eq!(start_settings().route, SendRoute::Submission);
        assert_eq!(settings_for(false, start_settings()).route, SendRoute::Submission);
        assert_eq!(settings_for(true, start_settings()).route, SendRoute::Direct);
        let relay = SendSettings {
            route: SendRoute::Smtp {
                host: String::from("localhost"),
                port: 2525,
            },
            ..SendSettings::default()
        };
        assert_eq!(settings_for(true, relay.clone()), relay, "a route chosen stays");
        assert!(SendingForm::from_settings(&start_settings()).submission, "the form shows it");
    }

    #[test]
    fn the_form_shows_and_edits_the_route_and_starttls() {
        let _words = crate::l10n::in_english();
        let local = smtp("localhost", 2525, TlsPolicy::Off);
        let form = SendingForm::from_settings(&local);
        assert_eq!(
            form,
            SendingForm {
                smtp: true,
                host: String::from("localhost"),
                port: String::from("2525"),
                starttls: false,
                ..SendingForm::default()
            }
        );
        assert_eq!(form.apply(&SendSettings::default()), Ok(local.clone()));
        assert_eq!(describe(&local), "SMTP localhost:2525");
        let ticked = SendingForm {
            starttls: true,
            ..form.clone()
        };
        assert_eq!(
            ticked.apply(&SendSettings::default()),
            Ok(smtp("localhost", 2525, TlsPolicy::Required))
        );
        let required = smtp("smtp.example.org", 587, TlsPolicy::Required);
        assert_eq!(describe(&required), "SMTP smtp.example.org:587, STARTTLS required");
        assert_eq!(
            SendingForm::from_settings(&required).apply(&required),
            Ok(required.clone()),
            "a ticked box keeps STARTTLS required"
        );
    }

    #[test]
    fn applying_the_form_keeps_every_other_setting() {
        let _words = crate::l10n::in_english();
        let settings = SendSettings {
            helo_name: String::from("mail.example.org"),
            direct_port: 2526,
            ..SendSettings::default()
        };
        let form = SendingForm {
            smtp: true,
            host: String::from("localhost"),
            port: String::from("2525"),
            starttls: false,
            ..SendingForm::default()
        };
        let applied = form.apply(&settings).unwrap();
        assert_eq!(applied.helo_name, "mail.example.org");
        assert_eq!(applied.direct_port, 2526);
    }

    #[test]
    fn the_form_checks_the_server_and_the_port() {
        let _words = crate::l10n::in_english();
        let form = SendingForm::from_settings(&smtp("localhost", 2525, TlsPolicy::Off));
        let no_host = SendingForm {
            host: String::from("  "),
            ..form.clone()
        };
        assert!(no_host.apply(&SendSettings::default()).is_err());
        let bad_port = SendingForm {
            port: String::from("70000"),
            ..form.clone()
        };
        assert!(bad_port.apply(&SendSettings::default()).is_err());
        let empty_port = SendingForm {
            port: String::new(),
            ..form
        };
        assert_eq!(
            empty_port.apply(&SendSettings::default()),
            Ok(smtp("localhost", SUBMISSION_PORT, TlsPolicy::Off)),
            "an empty port is the default"
        );
    }

    #[test]
    fn the_settings_go_into_sends_file_next_to_the_account() {
        let _words = crate::l10n::in_english();
        let dir = TempDir::new("sending");
        let local = smtp("localhost", 2525, TlsPolicy::Off);
        let path = local.save(&dir.folder(), "ada@example.org").unwrap();
        assert_eq!(path, dir.0.join("ada@example.org").join("sending.json"));
        assert_eq!(SendSettings::load(&dir.folder(), "ada@example.org"), local);
    }

    // ---- client-side DKIM ----

    /// 2026-10-01T08:30:00Z
    const NOW: i64 = 1_790_843_400;

    fn signing_settings() -> SendSettings {
        SendSettings {
            dkim: Some(DkimSettings {
                domain: String::from("example.org"),
                selector: String::from("azmail202609"),
                key_file: None,
                public_key: String::from("MIIBsaved"),
            }),
            ..SendSettings::default()
        }
    }

    #[test]
    fn dkim_is_off_until_ticked_and_then_signs_as_the_address_domain_with_the_created_key() {
        let _words = crate::l10n::in_english();
        let form = SendingForm::from_settings(&SendSettings::default());
        assert!(!form.dkim);
        let off = form
            .apply_dkim(signing_settings(), "ada@example.org", "", NOW)
            .unwrap();
        assert_eq!(off.dkim, None, "unticked: unsigned");
        let ticked = SendingForm {
            dkim: true,
            ..form
        };
        let on = ticked
            .apply_dkim(SendSettings::default(), "Ada@Example.org", "MIIBnew", NOW)
            .unwrap();
        assert_eq!(
            on.dkim,
            Some(DkimSettings {
                domain: String::from("example.org"),
                selector: String::from("azmail202610"),
                key_file: None,
                public_key: String::from("MIIBnew"),
            })
        );
        assert_eq!(describe(&on), "Direct delivery, DKIM-signed (example.org)");
        // A typed domain and selector win.
        let typed = SendingForm {
            dkim_domain: String::from(" mail.example.org "),
            dkim_selector: String::from("s1"),
            ..ticked.clone()
        };
        let on = typed
            .apply_dkim(SendSettings::default(), "ada@example.org", "MIIBnew", NOW)
            .unwrap();
        assert_eq!(
            on.dkim
                .as_ref()
                .map(|d| (d.domain.as_str(), d.selector.as_str())),
            Some(("mail.example.org", "s1"))
        );
    }

    #[test]
    fn the_saved_dkim_settings_show_in_the_form_and_survive_a_save_without_a_new_key() {
        let _words = crate::l10n::in_english();
        let saved = signing_settings();
        let form = SendingForm::from_settings(&saved);
        assert!(form.dkim);
        assert_eq!(form.dkim_domain, "example.org");
        assert_eq!(form.dkim_selector, "azmail202609");
        assert_eq!(
            form.apply_dkim(saved.clone(), "ada@example.org", "", NOW),
            Ok(saved)
        );
    }

    #[test]
    fn dkim_refuses_a_providers_domain_a_bad_selector_and_a_missing_key() {
        let _words = crate::l10n::in_english();
        let ticked = SendingForm {
            dkim: true,
            ..SendingForm::default()
        };
        let gmail = ticked
            .apply_dkim(SendSettings::default(), "ada@gmail.com", "MIIBnew", NOW)
            .unwrap_err();
        assert!(gmail.contains("gmail.com"), "{gmail}");
        let bad = SendingForm {
            dkim_selector: String::from("a b"),
            ..ticked.clone()
        };
        assert!(bad
            .apply_dkim(SendSettings::default(), "ada@example.org", "MIIBnew", NOW)
            .is_err());
        let no_key = ticked
            .apply_dkim(SendSettings::default(), "ada@example.org", "", NOW)
            .unwrap_err();
        assert!(no_key.contains("Create a key first"), "{no_key}");
        // A key file named by hand (azmail-send --dkim-key) is a key too.
        let with_file = SendSettings {
            dkim: Some(DkimSettings {
                domain: String::from("example.org"),
                selector: String::from("s1"),
                key_file: Some(std::path::PathBuf::from("/keys/dkim.pem")),
                public_key: String::new(),
            }),
            ..SendSettings::default()
        };
        assert_eq!(
            SendingForm::from_settings(&with_file).apply_dkim(
                with_file.clone(),
                "ada@example.org",
                "",
                NOW
            ),
            Ok(with_file)
        );
    }

    // ---- submission: signed in to the account's own outgoing server (optional) ----

    #[test]
    fn the_page_offers_four_routes_and_direct_stays_the_default() {
        let _words = crate::l10n::in_english();
        assert_eq!(ROUTE_CHOICES.len(), 4);
        assert!(ROUTE_CHOICES[2].contains("sign-in"), "{}", ROUTE_CHOICES[2]);
        assert!(ROUTE_CHOICES[3].contains("relay"), "{}", ROUTE_CHOICES[3]);
        let mut form = SendingForm::from_settings(&SendSettings::default());
        assert_eq!(form.route_index(), 0);
        form.choose_route(2);
        assert_eq!(form.route_index(), 2);
        let applied = form.apply(&SendSettings::default()).unwrap();
        assert_eq!(applied.route, SendRoute::Submission);
        assert_eq!(describe(&applied), "Through my provider's server, signed in");
        // Shown again as the third choice.
        let shown = SendingForm::from_settings(&applied);
        assert_eq!(shown.route_index(), 2);
        assert!(shown.submission && !shown.smtp);
        // And back: the relay wants its server, direct wants nothing.
        let mut relay = shown.clone();
        relay.choose_route(1);
        assert!(relay.smtp && !relay.submission);
        relay.host = String::from("relay.example.org");
        assert_eq!(
            relay.apply(&applied).unwrap().route,
            SendRoute::Smtp {
                host: String::from("relay.example.org"),
                port: SUBMISSION_PORT,
            }
        );
        let mut direct = shown;
        direct.choose_route(0);
        assert_eq!(direct.apply(&applied).unwrap().route, SendRoute::Direct);
    }

    #[test]
    fn implicit_tls_stays_with_submission_and_the_other_routes_speak_starttls() {
        let _words = crate::l10n::in_english();
        let implicit = SendSettings {
            route: SendRoute::Submission,
            tls: TlsPolicy::Implicit,
            ..SendSettings::default()
        };
        let form = SendingForm::from_settings(&implicit);
        assert!(form.starttls, "an encrypted connection shows as ticked");
        assert_eq!(form.apply(&implicit).unwrap().tls, TlsPolicy::Implicit);
        let mut direct = form.clone();
        direct.choose_route(0);
        assert_eq!(direct.apply(&implicit).unwrap().tls, TlsPolicy::Required);
        let mut relay = form;
        relay.choose_route(1);
        relay.host = String::from("relay.example.org");
        assert_eq!(relay.apply(&implicit).unwrap().tls, TlsPolicy::Required);
        assert_eq!(
            describe(&SendSettings {
                dkim: signing_settings().dkim,
                ..implicit
            }),
            "Through my provider's server, signed in, DKIM-signed (example.org)"
        );
    }

    #[test]
    fn the_page_refuses_submission_without_encryption_to_another_computer() {
        let _words = crate::l10n::in_english();
        let plain = SendSettings {
            route: SendRoute::Submission,
            tls: TlsPolicy::Off,
            ..SendSettings::default()
        };
        let refused = check_submission(&plain, "smtp.example.org", 587).unwrap_err();
        assert!(refused.contains("encrypt"), "{refused}");
        assert_eq!(check_submission(&plain, "127.0.0.1", 2525), Ok(()));
        let encrypted = SendSettings {
            tls: TlsPolicy::Required,
            ..plain.clone()
        };
        assert_eq!(check_submission(&encrypted, "smtp.example.org", 587), Ok(()));
        // The other routes sign in nowhere: nothing to check.
        let direct = SendSettings {
            route: SendRoute::Direct,
            ..plain
        };
        assert_eq!(check_submission(&direct, "smtp.example.org", 587), Ok(()));
    }
}

#[cfg(test)]
#[path = "sending_relay_test.rs"]
mod sending_relay_test;
