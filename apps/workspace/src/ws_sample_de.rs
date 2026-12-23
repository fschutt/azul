//! The names of the sample workspace in German: pairs of the English and the German text, and [`say`], which gives them.

use azworkspace_core::admin_model::Workspace;

static GERMAN: &[(&str, &str)] = &[
    ("Mail server", "Mailserver"),
    // the groups
    ("Engineering", "Entwicklung"),
    ("Docs team", "Doku-Team"),
    ("Release 2.0", "Version 2.0"),
    ("Sales", "Vertrieb"),
    ("EMEA", "Europa"),
    ("Old pilot", "Alter Pilot"),
    // what a runner may see, and who may send it work
    ("Pages deploy key", "Schlüssel für Pages"),
    ("Package registry token", "Token der Paketablage"),
    ("Signing certificate", "Zertifikat zum Signieren"),
    ("Chat webhook", "Webhook für den Chat"),
    ("Docs agent", "Doku-Agent"),
    ("Release agent", "Versions-Agent"),
    ("Nightly agent", "Nacht-Agent"),
    // the pages
    ("Company site", "Firmenseite"),
    ("Documentation", "Dokumentation"),
    ("Press kit", "Pressemappe"),
    ("Product launch", "Produktstart"),
    ("Handbook", "Handbuch"),
    ("Old campaign", "Alte Kampagne"),
    // the accounts of the sign-in page
    ("Anna's work", "Annas Firma"),
    ("Garden club", "Gartenverein"),
];

/// A text of the sample in the language of the window.
pub(crate) fn said(english: &str) -> String {
    azul_appkit::sample::content(&azul_appkit::l10n::locale(), english, GERMAN)
}

/// The names of the sample in `language`. The window finds everything by its id, so a name is only what is read.
pub(crate) fn say(language: &str, workspace: &mut Workspace) {
    let say = |text: &mut String| azul_appkit::sample::say(language, text, GERMAN);
    workspace.servers.iter_mut().for_each(|s| say(&mut s.name));
    workspace.groups.groups.iter_mut().for_each(|g| say(&mut g.name));
    workspace.runners.secrets.iter_mut().for_each(|s| say(&mut s.name));
    workspace.runners.agents.iter_mut().for_each(|a| say(&mut a.name));
    workspace.pages.list.iter_mut().for_each(|p| say(&mut p.name));
}
