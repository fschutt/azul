//! The templates of "New folder from template": a table of folders with the files they start with. The first is
//! `Blank`, a page of one heading and one style file. More templates are more rows of [`TEMPLATES`]; nothing else
//! in the app changes (the menu lists the table).
//!
//! The table is data, not code. Its size is capped ([`MAX_TEMPLATES`], [`MAX_FILES`], [`MAX_FILE_BYTES`]) and a test
//! reads every row against the caps and against the rules of a page's paths, so a row that is too large or has a path
//! a page cannot hold does not build.

/// The most templates the menu lists.
pub(crate) const MAX_TEMPLATES: usize = 32;
/// The most files of one template.
pub(crate) const MAX_FILES: usize = 64;
/// The most bytes of one file of a template.
pub(crate) const MAX_FILE_BYTES: usize = 64 * 1024;

/// A file a template starts with.
pub(crate) struct TemplateFile {
    /// Its path below the new folder: plain names, `/` between them, no leading `/`.
    pub(crate) path: &'static str,
    pub(crate) text: &'static str,
}

/// A template: how the menu names it, what the new folder is called, the files.
pub(crate) struct Template {
    /// The key of the words the menu shows for it.
    pub(crate) name_key: &'static str,
    /// The key of the words the new folder is named with.
    pub(crate) folder_key: &'static str,
    pub(crate) files: &'static [TemplateFile],
}

/// A page of one heading: the front page and the style file it names.
static BLANK_FILES: [TemplateFile; 2] = [
    TemplateFile {
        path: "index.html",
        text: "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>My page</title>\n<link rel=\"stylesheet\" href=\"style.css\">\n</head>\n<body>\n<h1>My page</h1>\n<p>Change this text, then package the folder as a page.</p>\n</body>\n</html>\n",
    },
    TemplateFile {
        path: "style.css",
        text: "body {\n  font-family: system-ui, sans-serif;\n  max-width: 40rem;\n  margin: 3rem auto;\n  padding: 0 1rem;\n  line-height: 1.5;\n}\n",
    },
];

/// The templates, in the order the menu lists them.
pub(crate) static TEMPLATES: [Template; 1] = [Template {
    name_key: "azdrive-template-blank",
    folder_key: "azdrive-template-blank-folder",
    files: &BLANK_FILES,
}];

/// Why a template cannot be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refused {
    /// There is no template with this number.
    Unknown(usize),
    /// A row is over a cap or holds a path a page cannot hold (a defect of the table, found by its test and again here).
    Malformed(&'static str),
}

/// The template number `index`.
///
/// # Errors
///
/// [`Refused::Unknown`] for a number that is none, [`Refused::Malformed`] for a row that is over a cap.
pub(crate) fn template(index: usize) -> Result<&'static Template, Refused> {
    let template = TEMPLATES.get(index).ok_or(Refused::Unknown(index))?;
    check(template.files).map(|()| template)
}

/// Whether the files of a row are within the caps and their paths are plain.
fn check(files: &[TemplateFile]) -> Result<(), Refused> {
    if files.len() > MAX_FILES {
        return Err(Refused::Malformed("more files than a template may have"));
    }
    files.iter().try_for_each(|file| check_file(file.path, file.text.len()))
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
