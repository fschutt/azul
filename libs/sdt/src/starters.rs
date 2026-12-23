//! The starter projects of "New website" of AzDrive: for each framework the smallest project that its own tool builds and that shows a page.
//!
//! One row says what a website is made with and in which group it is offered; its files lie in `starters/ID/` of this crate (the build script
//! lists them), and the files of the template that serves it ([`crate::templates`]) come with them. A file of the starter wins over one of the
//! template: a project that knows its output folder says it in an `azproxy.json` of its own.
//!
//! Every starter was built once with its own tool, from the lock file that lies in it, and its first page was compared. A framework without
//! a starter stands in [`NOT_OFFERED`] with the reason, and a test wants each framework in one of the two.

use crate::{
    framework::{Build, Framework},
    parts::{self, OWN_LANGUAGE},
    templates::{self, Template},
};

include!(concat!(env!("OUT_DIR"), "/starters.rs"));

/// Where a website stands in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Websites,
    Documentation,
    Blogs,
    /// The app runner of a proxy runs them.
    Servers,
}

impl Group {
    /// The groups, in the order of the list.
    pub const ALL: [Group; 4] = [Group::Websites, Group::Documentation, Group::Blogs, Group::Servers];
}

/// What a website is made with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeWith {
    Framework(Framework),
    /// An app written with azul that runs in the browser.
    AzulApp,
    Laravel,
    Php,
    WordPress,
}

impl MadeWith {
    /// The folder of its files, and its word in an address or a test.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            MadeWith::Framework(framework) => framework.id(),
            MadeWith::AzulApp => "az-app",
            MadeWith::Laravel => "laravel",
            MadeWith::Php => "php",
            MadeWith::WordPress => "wordpress",
        }
    }
}

/// A row of the list.
#[derive(Debug)]
pub struct Starter {
    pub with: MadeWith,
    /// The name as its makers write it.
    pub name: &'static str,
    pub group: Group,
}

/// The list, in the order it is shown.
pub static STARTERS: [Starter; 28] = [
    Starter { with: MadeWith::Framework(Framework::StaticHtml), name: "HTML", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Analog), name: "Analog", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Angular), name: "Angular", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Astro), name: "Astro", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Blazor), name: "Blazor", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Eleventy), name: "Eleventy", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Ember), name: "Ember", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Gatsby), name: "Gatsby", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::NextJs), name: "Next.js", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Nuxt), name: "Nuxt", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Preact), name: "Preact", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Qwik), name: "Qwik", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::React), name: "React", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Remix), name: "React Router", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::SolidStart), name: "SolidStart", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::SvelteKit), name: "SvelteKit", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Vue), name: "Vue", group: Group::Websites },
    Starter { with: MadeWith::Framework(Framework::Docusaurus), name: "Docusaurus", group: Group::Documentation },
    Starter { with: MadeWith::Framework(Framework::MkDocs), name: "MkDocs", group: Group::Documentation },
    Starter { with: MadeWith::Framework(Framework::Sphinx), name: "Sphinx", group: Group::Documentation },
    Starter { with: MadeWith::Framework(Framework::VitePress), name: "VitePress", group: Group::Documentation },
    Starter { with: MadeWith::Framework(Framework::Hexo), name: "Hexo", group: Group::Blogs },
    Starter { with: MadeWith::Framework(Framework::Hugo), name: "Hugo", group: Group::Blogs },
    Starter { with: MadeWith::Framework(Framework::Jekyll), name: "Jekyll", group: Group::Blogs },
    Starter { with: MadeWith::Framework(Framework::Pelican), name: "Pelican", group: Group::Blogs },
    Starter { with: MadeWith::Framework(Framework::Zola), name: "Zola", group: Group::Blogs },
    Starter { with: MadeWith::Php, name: "PHP", group: Group::Servers },
    Starter { with: MadeWith::WordPress, name: "WordPress", group: Group::Servers },
];

/// Why something is not offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotYet {
    /// Every version of a package it needs either has a known hole or is younger than 14 days. Laravel: from 5 January 2027 on, when
    /// league/commonmark 2.11.1 is old enough; its lock file is made then, and its row goes into [`STARTERS`].
    YoungPackages,
    /// Its pages are made on a server that runs JavaScript, and no proxy runs that yet.
    ServerForm,
    /// Its folder would hold an empty page: no released tool builds the app for the browser yet. `azproxy template init` has its `azproxy.json`.
    NoBuild,
}

/// What is not offered.
pub static NOT_OFFERED: [(MadeWith, NotYet); 3] = [
    (MadeWith::Framework(Framework::Hono), NotYet::ServerForm),
    (MadeWith::Laravel, NotYet::YoungPackages),
    (MadeWith::AzulApp, NotYet::NoBuild),
];

/// The languages that a WordPress starts in: the language of the app, and the word of WordPress for it.
static WORDPRESS_LANGUAGES: [(&str, &str); 1] = [("de", "de_DE_formal")];

/// The language of WordPress for the language `app` of the app (`de`, `en-US`).
#[must_use]
pub fn wordpress_language(app: &str) -> &'static str {
    let first = app.split(['-', '_']).next().unwrap_or_default();
    WORDPRESS_LANGUAGES.iter().find(|(own, _)| *own == first).map_or(OWN_LANGUAGE, |(_, word)| word)
}

impl Starter {
    /// The folder of its files, and its word in an address or a test.
    #[must_use]
    pub fn id(&self) -> &'static str {
        self.with.id()
    }

    /// Whether its pages are finished as they lie. The others come with a `README.md` that names the commands of their tools.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        matches!(self.with, MadeWith::Framework(framework) if framework.row().build == Build::Nothing)
    }

    /// The template that serves it; `None` when the starter has an `azproxy.json` of its own.
    #[must_use]
    pub fn template(&self) -> Option<&'static Template> {
        match self.with {
            MadeWith::Framework(framework) => framework.template(),
            MadeWith::AzulApp | MadeWith::Laravel | MadeWith::Php | MadeWith::WordPress => templates::find(self.id()),
        }
    }

    /// The parts that its makers keep, for a WordPress in `language`; they are downloaded into the folder. Empty for one that is whole.
    #[must_use]
    pub fn parts(&self, language: &str) -> Vec<&'static parts::Part> {
        parts::of(self.id(), language, true).unwrap_or_default()
    }

    /// The files of a website named `name`: the path of each and its text. The texts of WordPress are in `language` once its parts are there.
    #[must_use]
    pub fn render(&self, name: &str, language: &str) -> Vec<(String, String)> {
        let own: Vec<(&str, &str)> = FILES.iter().filter(|(starter, _, _)| *starter == self.id()).map(|(_, path, text)| (*path, *text)).collect();
        let shared = self.template().map(|template| template.files).unwrap_or_default().iter().map(|file| (file.path, file.text));
        let mut all: Vec<(&str, &str)> = shared.filter(|(path, _)| !own.iter().any(|(mine, _)| mine == path)).collect();
        all.extend(own);
        all.sort_unstable_by_key(|(path, _)| *path);
        all.into_iter().map(|(path, text)| (path.to_string(), in_language(path, templates::fill(text, name, name), language))).collect()
    }
}

/// The values of the setup name the language of the site.
fn in_language(path: &str, text: String, language: &str) -> String {
    if path == "setup.json" {
        text.replace(&format!("\"language\": \"{OWN_LANGUAGE}\""), &format!("\"language\": \"{language}\""))
    } else {
        text
    }
}

/// The starters whose name or group fits `query`: every word of it stands in the name, without regard to case and to what is no letter. `group`
/// gives the words of a group in the language of the app.
#[must_use]
pub fn search(query: &str, group: &dyn Fn(Group) -> String) -> Vec<&'static Starter> {
    let plain = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let words: Vec<String> = query.split_whitespace().map(plain).filter(|word| !word.is_empty()).collect();
    let fits = |starter: &&Starter| {
        let name = plain(starter.name) + starter.id();
        words.iter().all(|word| name.contains(word)) || (!words.is_empty() && plain(&group(starter.group)).contains(&words.concat()))
    };
    STARTERS.iter().filter(fits).collect()
}

#[cfg(test)]
#[path = "starters_test.rs"]
mod tests;
