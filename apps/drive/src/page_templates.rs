//! The templates of "New folder from template": the folders that `azproxy template init` makes, the same files from the same
//! table ([`azlin_sdt::templates`]). A row of [`OFFERS`] names one of them and gives the two keys of the words the menu and
//! the new folder need; the files, their text and what a folder is called are the table's.
//!
//! The templates that the app runner of a proxy would run (PHP, WordPress, Laravel) are not offered: `azproxy deploy` takes no
//! such site yet, so a folder made from one could not be put anywhere. A test compares [`OFFERS`] with the shared table, so a
//! template that is added there is a row here (and its words in the resources) before the build passes.
//!
//! The table is data, not code. Its size is capped ([`MAX_TEMPLATES`], [`MAX_FILES`], [`MAX_FILE_BYTES`]) and a test reads every
//! row against the caps and against the rules of a page's paths, so a row that is too large or has a path a page cannot hold
//! does not build.

use azlin_sdt::templates::{self, Template};

/// The most templates the menu lists.
pub(crate) const MAX_TEMPLATES: usize = 32;
/// The most files of one template.
pub(crate) const MAX_FILES: usize = 64;
/// The most bytes of one file of a template.
pub(crate) const MAX_FILE_BYTES: usize = 64 * 1024;

/// A template as the menu offers it: which one, and the keys of its words.
pub(crate) struct Offer {
    /// The name of the template in [`azlin_sdt::templates::TEMPLATES`].
    pub(crate) template: &'static str,
    /// The key of the words the menu shows for it.
    pub(crate) name_key: &'static str,
    /// The key of the words the new folder is named with.
    pub(crate) folder_key: &'static str,
}

/// The templates, in the order the menu lists them (the order of the shared table).
pub(crate) static OFFERS: [Offer; 19] = [
    Offer { template: "static", name_key: "azdrive-template-static", folder_key: "azdrive-template-static-folder" },
    Offer { template: "spa", name_key: "azdrive-template-spa", folder_key: "azdrive-template-spa-folder" },
    Offer { template: "astro", name_key: "azdrive-template-astro", folder_key: "azdrive-template-astro-folder" },
    Offer { template: "svelte", name_key: "azdrive-template-svelte", folder_key: "azdrive-template-svelte-folder" },
    Offer { template: "next", name_key: "azdrive-template-next", folder_key: "azdrive-template-next-folder" },
    Offer { template: "remix", name_key: "azdrive-template-remix", folder_key: "azdrive-template-remix-folder" },
    Offer { template: "gatsby", name_key: "azdrive-template-gatsby", folder_key: "azdrive-template-gatsby-folder" },
    Offer { template: "angular", name_key: "azdrive-template-angular", folder_key: "azdrive-template-angular-folder" },
    Offer { template: "docusaurus", name_key: "azdrive-template-docusaurus", folder_key: "azdrive-template-docusaurus-folder" },
    Offer { template: "eleventy", name_key: "azdrive-template-eleventy", folder_key: "azdrive-template-eleventy-folder" },
    Offer { template: "hexo", name_key: "azdrive-template-hexo", folder_key: "azdrive-template-hexo-folder" },
    Offer { template: "hugo", name_key: "azdrive-template-hugo", folder_key: "azdrive-template-hugo-folder" },
    Offer { template: "jekyll", name_key: "azdrive-template-jekyll", folder_key: "azdrive-template-jekyll-folder" },
    Offer { template: "mkdocs", name_key: "azdrive-template-mkdocs", folder_key: "azdrive-template-mkdocs-folder" },
    Offer { template: "pelican", name_key: "azdrive-template-pelican", folder_key: "azdrive-template-pelican-folder" },
    Offer { template: "sphinx", name_key: "azdrive-template-sphinx", folder_key: "azdrive-template-sphinx-folder" },
    Offer { template: "vitepress", name_key: "azdrive-template-vitepress", folder_key: "azdrive-template-vitepress-folder" },
    Offer { template: "zola", name_key: "azdrive-template-zola", folder_key: "azdrive-template-zola-folder" },
    Offer { template: "az-app", name_key: "azdrive-template-az-app", folder_key: "azdrive-template-az-app-folder" },
];

/// Why a template cannot be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refused {
    /// There is no template with this number.
    Unknown(usize),
    /// A row is over a cap or holds a path a page cannot hold (a defect of the table, found by its test and again here).
    Malformed(&'static str),
}

/// A template that was checked: its row and its entry of the shared table.
pub(crate) struct Chosen {
    pub(crate) offer: &'static Offer,
    pub(crate) template: &'static Template,
}

/// The template number `index`.
///
/// # Errors
///
/// [`Refused::Unknown`] for a number that is none, [`Refused::Malformed`] for a row that names no template of the table or one that
/// needs the app runner, or whose files are over a cap.
pub(crate) fn template(index: usize) -> Result<Chosen, Refused> {
    let offer = OFFERS.get(index).ok_or(Refused::Unknown(index))?;
    let template = templates::find(offer.template).ok_or(Refused::Malformed("a template that the table does not have"))?;
    if template.needs_runner {
        return Err(Refused::Malformed("a template that needs the app runner of a proxy"));
    }
    let sizes: Vec<(&str, usize)> = template.files.iter().map(|file| (file.path, file.text.len())).collect();
    check(&sizes)?;
    Ok(Chosen { offer, template })
}

/// The files of a template for a new folder called `folder_name`: the path of each and its text, with the title and the example
/// host of the folder filled in.
///
/// # Errors
///
/// [`Refused::Malformed`] for a file that is over a cap or has a path a page cannot hold, after the text is filled in.
pub(crate) fn files(chosen: &Chosen, folder_name: &str) -> Result<Vec<(String, String)>, Refused> {
    let files = templates::render(chosen.template, folder_name, None);
    let sizes: Vec<(&str, usize)> = files.iter().map(|(path, text)| (path.as_str(), text.len())).collect();
    check(&sizes)?;
    Ok(files)
}

/// Whether the files of a row, by their paths and sizes, are within the caps and have plain paths.
fn check(files: &[(&str, usize)]) -> Result<(), Refused> {
    if files.len() > MAX_FILES {
        return Err(Refused::Malformed("more files than a template may have"));
    }
    files.iter().try_for_each(|&(path, bytes)| check_file(path, bytes))
}

/// Whether one file of a row, by its path and its size, is within the caps and has a plain path.
fn check_file(path: &str, bytes: usize) -> Result<(), Refused> {
    if bytes > MAX_FILE_BYTES {
        return Err(Refused::Malformed("a file over the cap of a template's file"));
    }
    if path.is_empty() || path.starts_with('/') || path.ends_with('/') || path.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part.starts_with('.')) {
        return Err(Refused::Malformed("a path that is not a plain relative path"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "page_templates_test.rs"]
mod page_templates_test;
