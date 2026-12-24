//! The frameworks a site is made with: one enum, and one table that says of each how it is called, which command builds it, where the finished
//! pages lie, and which of our templates serves them.
//!
//! Nothing here looks at a project: `azlin-azproxy` reads the files of a folder and says which of these it is (`package/recognise.rs`). The
//! facts of the rows are the ones of the research of 23 Dec 2026, one file for each framework.

use crate::templates::{self, Template};

/// A framework. `StaticHtml` is the one without a tool: pages that are finished as they lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Framework {
    Analog,
    Angular,
    Astro,
    Blazor,
    Docusaurus,
    Eleventy,
    Ember,
    Gatsby,
    Hexo,
    Hono,
    Hugo,
    Jekyll,
    MkDocs,
    NextJs,
    Nuxt,
    Pelican,
    Preact,
    Qwik,
    React,
    Remix,
    SolidStart,
    Sphinx,
    StaticHtml,
    SvelteKit,
    VitePress,
    Vue,
    Zola,
}

/// What makes the finished pages. It is said to a person; nothing runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Build {
    /// The pages lie there finished.
    Nothing,
    /// The script `build` of `package.json`; the words are the command of a project that has no such script.
    Script(&'static [&'static str]),
    /// A program with its arguments.
    Program(&'static [&'static str]),
}

/// What serves the finished folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Served {
    /// The template of this name in [`templates::TEMPLATES`].
    Template(&'static str),
    /// No template yet: its usual form needs a server of its own, or nobody wrote one.
    NoTemplate,
}

/// The row of a framework.
#[derive(Debug)]
pub struct Row {
    pub framework: Framework,
    /// The word of `--framework`. A framework with a template of its own has the name of that template.
    pub id: &'static str,
    /// The name as its makers write it.
    pub name: &'static str,
    pub served: Served,
    /// Where the finished pages lie, from the folder of the project; the usual place first. Empty when only the project says it.
    pub outputs: &'static [&'static str],
    pub build: Build,
}

/// Every framework, in the order of the enum.
pub static ROWS: [Row; 27] = [
    Row { framework: Framework::Analog, id: "analog", name: "Analog", served: Served::NoTemplate, outputs: &["dist/analog/public", ".output/public"], build: Build::Script(&["npx", "vite", "build"]) },
    Row { framework: Framework::Angular, id: "angular", name: "Angular", served: Served::Template("angular"), outputs: &[], build: Build::Script(&["npx", "ng", "build"]) },
    Row { framework: Framework::Astro, id: "astro", name: "Astro", served: Served::Template("astro"), outputs: &["dist", "dist/client"], build: Build::Script(&["npx", "astro", "build"]) },
    Row { framework: Framework::Blazor, id: "blazor", name: "Blazor", served: Served::NoTemplate, outputs: &[], build: Build::Program(&["dotnet", "publish", "-c", "Release"]) },
    Row { framework: Framework::Docusaurus, id: "docusaurus", name: "Docusaurus", served: Served::Template("docusaurus"), outputs: &["build"], build: Build::Script(&["npx", "docusaurus", "build"]) },
    Row { framework: Framework::Eleventy, id: "eleventy", name: "Eleventy", served: Served::Template("eleventy"), outputs: &["_site"], build: Build::Script(&["npx", "@11ty/eleventy"]) },
    Row { framework: Framework::Ember, id: "ember", name: "Ember", served: Served::Template("spa"), outputs: &["dist"], build: Build::Script(&["npx", "ember", "build", "--environment=production"]) },
    Row { framework: Framework::Gatsby, id: "gatsby", name: "Gatsby", served: Served::Template("gatsby"), outputs: &["public"], build: Build::Script(&["npx", "gatsby", "build"]) },
    Row { framework: Framework::Hexo, id: "hexo", name: "Hexo", served: Served::Template("hexo"), outputs: &["public"], build: Build::Script(&["npx", "hexo", "generate"]) },
    Row { framework: Framework::Hono, id: "hono", name: "Hono", served: Served::NoTemplate, outputs: &[], build: Build::Script(&[]) },
    Row { framework: Framework::Hugo, id: "hugo", name: "Hugo", served: Served::Template("hugo"), outputs: &["public"], build: Build::Program(&["hugo", "build", "--gc", "--minify"]) },
    Row { framework: Framework::Jekyll, id: "jekyll", name: "Jekyll", served: Served::Template("jekyll"), outputs: &["_site"], build: Build::Program(&["bundle", "exec", "jekyll", "build"]) },
    Row { framework: Framework::MkDocs, id: "mkdocs", name: "MkDocs", served: Served::Template("mkdocs"), outputs: &["site"], build: Build::Program(&["mkdocs", "build"]) },
    Row { framework: Framework::NextJs, id: "next", name: "Next.js", served: Served::Template("next"), outputs: &["out"], build: Build::Script(&["npx", "next", "build"]) },
    Row { framework: Framework::Nuxt, id: "nuxt", name: "Nuxt", served: Served::NoTemplate, outputs: &[".output/public"], build: Build::Program(&["npx", "nuxt", "generate"]) },
    Row { framework: Framework::Pelican, id: "pelican", name: "Pelican", served: Served::Template("pelican"), outputs: &["output"], build: Build::Program(&["pelican", "content", "-s", "publishconf.py"]) },
    Row { framework: Framework::Preact, id: "preact", name: "Preact", served: Served::Template("spa"), outputs: &["dist", "build"], build: Build::Script(&["npx", "vite", "build"]) },
    Row { framework: Framework::Qwik, id: "qwik", name: "Qwik", served: Served::NoTemplate, outputs: &["dist"], build: Build::Script(&["npx", "qwik", "build"]) },
    Row { framework: Framework::React, id: "react", name: "React", served: Served::Template("spa"), outputs: &["dist", "build"], build: Build::Script(&["npx", "vite", "build"]) },
    Row { framework: Framework::Remix, id: "remix", name: "Remix", served: Served::Template("remix"), outputs: &["build/client"], build: Build::Script(&["npx", "react-router", "build"]) },
    Row { framework: Framework::SolidStart, id: "solidstart", name: "SolidStart", served: Served::NoTemplate, outputs: &[".output/public"], build: Build::Script(&["npx", "vite", "build"]) },
    Row { framework: Framework::Sphinx, id: "sphinx", name: "Sphinx", served: Served::Template("sphinx"), outputs: &["_build/html", "build/html", "../build/html", "../_build/html"], build: Build::Program(&["sphinx-build", "-b", "html", ".", "_build/html"]) },
    Row { framework: Framework::StaticHtml, id: "static", name: "Static HTML", served: Served::Template("static"), outputs: &["."], build: Build::Nothing },
    Row { framework: Framework::SvelteKit, id: "svelte", name: "SvelteKit", served: Served::Template("svelte"), outputs: &["build"], build: Build::Script(&["npx", "vite", "build"]) },
    Row { framework: Framework::VitePress, id: "vitepress", name: "VitePress", served: Served::Template("vitepress"), outputs: &[".vitepress/dist", "docs/.vitepress/dist"], build: Build::Script(&["npx", "vitepress", "build"]) },
    Row { framework: Framework::Vue, id: "vue", name: "Vue", served: Served::Template("spa"), outputs: &["dist"], build: Build::Script(&["npx", "vite", "build"]) },
    Row { framework: Framework::Zola, id: "zola", name: "Zola", served: Served::Template("zola"), outputs: &["public"], build: Build::Program(&["zola", "build"]) },
];

impl Framework {
    /// The row of the table.
    #[must_use]
    pub fn row(self) -> &'static Row {
        &ROWS[self as usize]
    }

    /// The word of `--framework`.
    #[must_use]
    pub fn id(self) -> &'static str {
        self.row().id
    }

    /// The name for a person.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.row().name
    }

    /// The framework of a word of `--framework`.
    #[must_use]
    pub fn of_id(id: &str) -> Option<Framework> {
        ROWS.iter().find(|row| row.id == id).map(|row| row.framework)
    }

    /// The template that serves its finished folder; `None` when there is none yet.
    #[must_use]
    pub fn template(self) -> Option<&'static Template> {
        match self.row().served {
            Served::Template(name) => templates::find(name),
            Served::NoTemplate => None,
        }
    }

    /// The names of the start page in its finished folder; one of them is there. They are the `routes.index` of its template.
    #[must_use]
    pub fn start_pages(self) -> &'static [&'static str] {
        // Angular writes the second one when no page is written before.
        if self == Framework::Angular {
            &["index.html", "index.csr.html"]
        } else {
            &["index.html"]
        }
    }

    /// The command that makes the pages, as a person types it. `None` when nothing has to be built, or when only the project says it.
    #[must_use]
    pub fn build_line(self, script: BuildScript) -> Option<String> {
        match (self.row().build, script) {
            (Build::Nothing, _) => None,
            (Build::Script(_), BuildScript::There) => Some("npm run build".to_string()),
            (Build::Script(words) | Build::Program(words), _) => (!words.is_empty()).then(|| words.join(" ")),
        }
    }

    /// The same command for a project whose finished pages have to lie in `place`; `sources` is the folder of its settings file. Both from the folder
    /// where the command is typed, `.` for that folder itself. Most programs read `place` from the settings of the project.
    #[must_use]
    pub fn build_line_to(self, script: BuildScript, sources: &str, place: &str) -> Option<String> {
        match self {
            Framework::Sphinx => Some(format!("sphinx-build -b html {sources} {place}")),
            // it writes the pages into a folder `wwwroot` of the named one
            Framework::Blazor => Some(format!("dotnet publish -c Release -o {}", place.strip_suffix("/wwwroot").unwrap_or(place))),
            _ => self.build_line(script),
        }
    }
}

/// Whether the `package.json` of a project has a script `build`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildScript {
    There,
    Missing,
}

/// The words that `--framework` takes, in order.
#[must_use]
pub fn ids() -> Vec<&'static str> {
    ROWS.iter().map(|row| row.id).collect()
}

#[cfg(test)]
#[path = "framework_test.rs"]
mod tests;
