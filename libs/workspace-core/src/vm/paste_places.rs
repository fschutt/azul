//! Where a person puts the public key at a hosting company: the steps of the company's own pages.
//!
//! The steps are data: one row per company, with the page to open, the steps as words (the names of
//! the company's buttons stay in English, as its pages show them), a note where the company has a
//! rule worth knowing, the page of the company's documentation the steps were read from, and the day
//! they were checked against it. The screen shows that day under the steps, so a person can tell
//! when steps may be out of date. A company's pages change: a row is checked again (and its day
//! moved) when someone reads its documentation again. A company without a row gets the general
//! sentence `azworkspace-paste-other`.

/// The steps of one company.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PastePlace {
    /// Our short name (`hetzner`); the id of its button.
    pub id: &'static str,
    /// The name the company uses.
    pub name: &'static str,
    /// The page to open.
    pub url: &'static str,
    /// The steps, as keys of the words, in order.
    pub steps: &'static [&'static str],
    /// A rule of the company worth knowing (a key of the words), if any.
    pub note: Option<&'static str>,
    /// The page of the company's documentation the steps were read from.
    pub source: &'static str,
    /// The day the steps were checked against `source` (YYYY-MM-DD).
    pub checked: &'static str,
}

/// The companies with steps, in the order the screen shows them.
pub static PASTE_PLACES: [PastePlace; 6] = [
    PastePlace {
        id: "hetzner",
        name: "Hetzner Cloud",
        url: "https://console.hetzner.com/",
        steps: &["azworkspace-paste-hetzner-1", "azworkspace-paste-hetzner-2"],
        note: Some("azworkspace-paste-hetzner-note"),
        source: "https://docs.hetzner.com/cloud/servers/getting-started/creating-a-server/",
        checked: "2026-12-19",
    },
    PastePlace {
        id: "digitalocean",
        name: "DigitalOcean",
        url: "https://cloud.digitalocean.com/account/security",
        steps: &["azworkspace-paste-digitalocean-1", "azworkspace-paste-digitalocean-2", "azworkspace-paste-digitalocean-3"],
        note: None,
        source: "https://docs.digitalocean.com/products/droplets/how-to/add-ssh-keys/to-team/",
        checked: "2026-12-19",
    },
    PastePlace {
        id: "vultr",
        name: "Vultr",
        url: "https://my.vultr.com/",
        steps: &["azworkspace-paste-vultr-1", "azworkspace-paste-vultr-2"],
        note: Some("azworkspace-paste-vultr-note"),
        source: "https://docs.vultr.com/products/orchestration/ssh-keys/add-ssh-keys",
        checked: "2026-12-19",
    },
    PastePlace {
        id: "linode",
        name: "Akamai (Linode)",
        url: "https://cloud.linode.com/profile/keys",
        steps: &["azworkspace-paste-linode-1", "azworkspace-paste-linode-2"],
        note: None,
        source: "https://techdocs.akamai.com/cloud-computing/docs/manage-ssh-keys",
        checked: "2026-12-19",
    },
    PastePlace {
        id: "ovh",
        name: "OVHcloud",
        url: "https://www.ovh.com/manager/",
        steps: &["azworkspace-paste-ovh-1", "azworkspace-paste-ovh-2"],
        note: Some("azworkspace-paste-ovh-note"),
        source: "https://help.ovhcloud.com/csm/en-public-cloud-compute-getting-started?id=kb_article_view&sysparm_article=KB0051009",
        checked: "2026-12-19",
    },
    PastePlace {
        id: "worldstream",
        name: "Worldstream",
        url: "https://portal.worldstream.com/",
        steps: &["azworkspace-paste-worldstream-1", "azworkspace-paste-worldstream-2"],
        note: None,
        source: "https://www.worldstream.com/en/knowledge-base/articles/connecting-to-your-server",
        checked: "2026-12-19",
    },
];

/// The row of the company `id`.
#[must_use]
pub fn place(id: &str) -> Option<&'static PastePlace> {
    PASTE_PLACES.iter().find(|p| p.id == id)
}

#[cfg(test)]
#[path = "paste_places_test.rs"]
mod paste_places_test;
