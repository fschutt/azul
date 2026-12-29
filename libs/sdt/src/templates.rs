//! The templates of `azproxy template list` and `azproxy template init NAME [DIR]`, and of the New from template of AzDrive: one static table
//! that both programs read (design section 5).
//!
//! A template is a name, a kind, a line that says what it is, the files it writes (an `azproxy.json`, and the sample files of
//! the kinds that need one), and the `Next:` lines that name the commands of the person's own tools. The files are our own text. They hold
//! no framework code and no part of WordPress, of its plugins or of any starter repository, and nothing here makes a network call: the
//! `Next:` lines of the WordPress template name the two downloads and their checksums, and `azproxy template init wordpress DIR --download`
//! ([`crate::parts`]) or the person gets them.
//!
//! The text of a file may hold `@NAME@` (the title of the site), `@HOST@` (a placeholder host under example.org) and `@DIR@` (the folder
//! the template is written to); [`render`] fills them in from the name of that folder.

use crate::{error::Result, pack::AZPROXY_VERSION, setups, sitefile, sitemeta_web::DatabaseKind};

/// One file of a template.
#[derive(Debug)]
pub struct TemplateFile {
    /// The path from the folder the template is written to.
    pub path: &'static str,
    pub text: &'static str,
}

/// A template.
#[derive(Debug)]
pub struct Template {
    pub name: &'static str,
    /// `static`, `php` or `app`: the `kind` of the `azproxy.json` it writes.
    pub kind: &'static str,
    /// What it is, in one line.
    pub about: &'static str,
    pub files: &'static [TemplateFile],
    /// The lines printed after the files are written; each starts with `Next:`.
    pub next: &'static [&'static str],
    /// Whether the site is run by the app runner of a proxy (kind `php` or `wasix`).
    pub needs_runner: bool,
}

/// The sentence that `template list` adds for a template that needs the app runner.
pub static NEEDS_RUNNER_TEXT: &str = "needs a proxy that has the app runner (azproxy install --runner)";

const DEPLOY_NEXT: &str = "Next: write the host of your site in @DIR@/azproxy.json, then: azproxy package @DIR@ @DIR@.sdt";

/// Every template, in the order `template list` prints them.
pub static TEMPLATES: [Template; 22] = [
    Template {
        name: "static",
        kind: "static",
        about: "a folder of pages that are served as they are",
        files: &[
            TemplateFile { path: "azproxy.json", text: include_str!("../templates/static/azproxy.json") },
            TemplateFile { path: "index.html", text: include_str!("../templates/static/index.html") },
            TemplateFile { path: "404.html", text: include_str!("../templates/static/404.html") },
            TemplateFile { path: "assets/site.css", text: include_str!("../templates/static/assets/site.css") },
        ],
        next: &["Next: write the host of your site in @DIR@/azproxy.json and edit @DIR@/index.html, then: azproxy package @DIR@ @DIR@.sdt"],
        needs_runner: false,
    },
    Template {
        name: "spa",
        kind: "static",
        about: "a single-page app built by Vite, React or Vue (the build folder dist)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/spa/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npm create vite@latest . && npm install && npm run build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "astro",
        kind: "static",
        about: "an Astro site (the build folder dist)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/astro/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npm create astro@latest . && npm install && npm run build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "svelte",
        kind: "static",
        about: "a SvelteKit site with adapter-static (the build folder build)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/svelte/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npx sv create . && npm install && npm run build (with adapter-static)", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "next",
        kind: "static",
        about: "a Next.js static export, output \"export\" (the build folder out)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/next/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npx create-next-app@latest . && npm run build (next.config needs output: \"export\")", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "remix",
        kind: "static",
        about: "a Remix static or single-page export (the build folder build/client)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/remix/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npx create-remix@latest . && npm run build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "gatsby",
        kind: "static",
        about: "a Gatsby site (the build folder public)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/gatsby/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npm init gatsby && npm run build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "angular",
        kind: "static",
        about: "an Angular app (the build folder dist/APP/browser)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/angular/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npx @angular/cli new APP && ng build (write the name of your app in place of APP, also in @DIR@/azproxy.json)", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "docusaurus",
        kind: "static",
        about: "a Docusaurus site (the build folder build)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/docusaurus/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npx create-docusaurus@latest . classic && npm run build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "eleventy",
        kind: "static",
        about: "an Eleventy site (the build folder _site)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/eleventy/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npm init -y && npm install @11ty/eleventy && npx @11ty/eleventy", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "hexo",
        kind: "static",
        about: "a Hexo blog (the build folder public)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/hexo/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npx hexo init . && npx hexo generate", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "hugo",
        kind: "static",
        about: "a Hugo site (the build folder public)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/hugo/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: hugo new site . --force && hugo build --gc --minify", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "jekyll",
        kind: "static",
        about: "a Jekyll site (the build folder _site)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/jekyll/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: jekyll new . --force && bundle exec jekyll build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "mkdocs",
        kind: "static",
        about: "a MkDocs site (the build folder site)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/mkdocs/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: mkdocs new . && mkdocs build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "pelican",
        kind: "static",
        about: "a Pelican site (the build folder output)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/pelican/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: pelican-quickstart && pelican content -s publishconf.py", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "sphinx",
        kind: "static",
        about: "Sphinx documentation (the build folder build/html)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/sphinx/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: sphinx-quickstart --sep && make html", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "vitepress",
        kind: "static",
        about: "a VitePress site (the build folder docs/.vitepress/dist)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/vitepress/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: npx vitepress init && npx vitepress build docs", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "zola",
        kind: "static",
        about: "a Zola site (the build folder public)",
        files: &[TemplateFile { path: "azproxy.json", text: include_str!("../templates/zola/azproxy.json") }],
        next: &["Next: make the site in @DIR@ with its own tool, for example: zola init --force . && zola build", DEPLOY_NEXT],
        needs_runner: false,
    },
    Template {
        name: "az-app",
        kind: "app",
        about: "an Azul app that runs in the visitor's browser: a shell page and a wasm runtime",
        files: &[
            TemplateFile { path: "azproxy.json", text: include_str!("../templates/az-app/azproxy.json") },
            TemplateFile { path: "index.html", text: include_str!("../templates/az-app/index.html") },
        ],
        next: &["Next: build the app into @DIR@ (the build writes the runtime next to index.html), then: azproxy package @DIR@ @DIR@.sdt"],
        needs_runner: false,
    },
    Template {
        name: "php",
        kind: "php",
        about: "a PHP app started by the app runner",
        files: &[
            TemplateFile { path: "azproxy.json", text: include_str!("../templates/php/azproxy.json") },
            TemplateFile { path: "app/index.php", text: include_str!("../templates/php/app/index.php") },
            TemplateFile { path: "app/azrun-router.php", text: include_str!("../templates/php/app/azrun-router.php") },
        ],
        next: &[DEPLOY_NEXT],
        needs_runner: true,
    },
    Template {
        name: "wordpress",
        kind: "php",
        about: "a WordPress site: your MySQL database behind the proxy (azproxy relay bind), or a SQLite file for trying out",
        files: &[
            TemplateFile { path: "azproxy.json", text: include_str!("../templates/wordpress/azproxy.json") },
            TemplateFile { path: "app/azrun.ini", text: include_str!("../templates/wordpress/app/azrun.ini") },
            TemplateFile { path: "app/azrun-wordpress.php", text: include_str!("../templates/wordpress/app/azrun-wordpress.php") },
            TemplateFile { path: "app/azrun-router.php", text: include_str!("../templates/wordpress/app/azrun-router.php") },
            TemplateFile { path: "app/wp-config.php", text: include_str!("../templates/wordpress/app/wp-config.php") },
            TemplateFile { path: "app/wp-content/mu-plugins/azrun.php", text: include_str!("../templates/wordpress/app/wp-content/mu-plugins/azrun.php") },
            TemplateFile { path: "app/wp-content/mu-plugins/azl-pictures.php", text: include_str!("../templates/wordpress/app/wp-content/mu-plugins/azl-pictures.php") },
            TemplateFile { path: "app/wp-content/mu-plugins/azl-live.php", text: include_str!("../templates/wordpress/app/wp-content/mu-plugins/azl-live.php") },
            TemplateFile { path: "app/azrun-health.php", text: include_str!("../templates/wordpress/app/azrun-health.php") },
            TemplateFile { path: "app/azrun-503.html", text: include_str!("../templates/wordpress/app/azrun-503.html") },
            TemplateFile { path: "app/azrun-backup.php", text: include_str!("../templates/wordpress/app/azrun-backup.php") },
            TemplateFile { path: "app/azrun-setup.php", text: setups::WORDPRESS.text },
            TemplateFile { path: "setup.json", text: include_str!("../templates/wordpress/setup.json") },
        ],
        next: &[
            "Next: write the host of your site in @DIR@/azproxy.json",
            "Next: download https://downloads.wordpress.org/release/wordpress-7.2.zip and check that its sha256 is 1c2cc8b25bf47aedc0bf5efcdd3188280cadab326ef40f2f90f84940517889a7, then unpack the folder wordpress/ of the zip into @DIR@/app without replacing the files that are there (azproxy template init wordpress @DIR@ --download does this and the next step)",
            "Next: download https://downloads.wordpress.org/plugin/sqlite-database-integration.3.2.1.zip and check that its sha256 is 931fb6767b8296e69eb6e681725f4b194cc7faabb9b0976150553d14277bf798, then unpack it into @DIR@/app/wp-content/plugins and copy its db.copy to @DIR@/app/wp-content/db.php",
            "Next: write the title, the admin and the language of your site in @DIR@/setup.json, then: azproxy deploy @DIR@ --setup @DIR@/setup.json --generate-password",
        ],
        needs_runner: true,
    },
    Template {
        name: "laravel",
        kind: "php",
        about: "a Laravel app: your MySQL database behind the proxy (azproxy relay bind), or a SQLite file for trying out",
        files: &[
            TemplateFile { path: "azproxy.json", text: include_str!("../templates/laravel/azproxy.json") },
            TemplateFile { path: ".env.example", text: include_str!("../templates/laravel/.env.example") },
            TemplateFile { path: "azrun-setup.php", text: setups::LARAVEL.text },
            TemplateFile { path: "setup.json", text: include_str!("../templates/laravel/setup.json") },
        ],
        next: &[
            "Next: put your Laravel app into @DIR@ (the files of the template stay), and run composer install --no-dev --optimize-autoloader and php artisan config:clear there",
            "Next: write the first user of your app in @DIR@/setup.json, then: azproxy deploy @DIR@ --setup @DIR@/setup.json --generate-password",
        ],
        needs_runner: true,
    },
];

/// The template of a name.
#[must_use]
pub fn find(name: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|template| template.name == name)
}

/// The kinds of database that a site made of the template can use: what its `azproxy.json` says.
///
/// # Errors
///
/// What [`sitefile::parse`] says about the file of the template. The tests read each one.
pub fn databases(template: &Template) -> Result<Vec<DatabaseKind>> {
    let Some(file) = template.files.iter().find(|file| file.path == sitefile::FILE) else { return Ok(Vec::new()) };
    Ok(sitefile::parse(&fill(file.text, "site", ""), AZPROXY_VERSION)?.meta.databases())
}

/// The names of the templates, in order.
#[must_use]
pub fn names() -> Vec<&'static str> {
    TEMPLATES.iter().map(|template| template.name).collect()
}

/// The line `template list` prints for a template: name, kind and what it is.
#[must_use]
pub fn list_line(template: &Template) -> String {
    let more = if template.needs_runner { format!("; {NEEDS_RUNNER_TEXT}") } else { String::new() };
    format!("{:<10} {:<11} {}{more}", template.name, template.kind, template.about)
}

/// The title of a site made from the name of its folder: the name without a quote, a backslash, an angle bracket or a control character. It is
/// written into settings files and into pages.
#[must_use]
pub fn title_of(dir_name: &str) -> String {
    let title: String = dir_name.chars().filter(|c| !c.is_control() && !matches!(c, '"' | '\\' | '<' | '>')).take(64).collect();
    let title = title.trim().to_string();
    if title.is_empty() {
        "My site".to_string()
    } else {
        title
    }
}

/// A placeholder host made from the name of the folder: `docs` is `docs.example.org`.
#[must_use]
pub fn host_of(dir_name: &str) -> String {
    let label: String = dir_name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let label = label.trim_matches('-');
    let label: String = label.chars().take(40).collect();
    let label = label.trim_end_matches('-');
    format!("{}.example.org", if label.is_empty() { "site" } else { label })
}

/// Whether `host` is no address of anybody: the example that [`host_of`] gives a folder, or another one of these names.
#[must_use]
pub fn is_example(host: &str) -> bool {
    ["example.org", "example.com"].iter().any(|name| host.strip_suffix(name).is_some_and(|before| before.is_empty() || before.ends_with('.')))
}

/// The text of a file with the placeholders of a folder named `dir_name` filled in; `dir` is how the folder is written in the
/// `Next:` lines (the argument the person gave).
#[must_use]
pub fn fill(text: &str, dir_name: &str, dir: &str) -> String {
    text.replace("@NAME@", &title_of(dir_name)).replace("@HOST@", &host_of(dir_name)).replace("@DIR@", dir)
}

/// The name of the folder that `dir` (as the person wrote it) names.
fn dir_name(dir: &str) -> String {
    std::path::Path::new(dir).file_name().map_or_else(|| dir.to_string(), |name| name.to_string_lossy().to_string())
}

/// The files of a template for the folder `dir` (as the person wrote it): the path of each and its text. `host` is the host of the site; without
/// one a placeholder stands there.
#[must_use]
pub fn render(template: &Template, dir: &str, host: Option<&str>) -> Vec<(String, String)> {
    let name = dir_name(dir);
    let text = |text: &str| match host {
        Some(host) => fill(&text.replace("@HOST@", host), &name, dir),
        None => fill(text, &name, dir),
    };
    template.files.iter().map(|file| (file.path.to_string(), text(file.text))).collect()
}

/// The `Next:` lines of a template for the folder `dir`, without what is done: the host (`has_host`) and the downloads (`has_parts`).
#[must_use]
pub fn next_lines(template: &Template, dir: &str, has_host: bool, has_parts: bool) -> Vec<String> {
    let name = dir_name(dir);
    let open = |line: &&&str| !(has_host && line.starts_with("Next: write the host ") || has_parts && line.starts_with("Next: download "));
    template.next.iter().filter(open).map(|line| fill(line, &name, dir)).collect()
}

#[cfg(test)]
#[path = "templates_test.rs"]
mod tests;
