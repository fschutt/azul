//! The content of the Storage Server page.
//!
//! The words and the pictures are in `doc/storage_pages/storage_server.toml`: the sentences under the
//! title, the downloads, the pictures of AzCtl, and the showcase (one block for each thing AzCtl does,
//! with its picture and its commands or printed terminal session). This module reads the file, checks it and turns the showcase
//! into features of the product page. The long material is on the docs page (`docs.rs`).

use super::downloads::{self, Download, File, Settings};
use crate::docgen::product_page::{Feature, Image};
use serde_derive::Deserialize;

/// The content file, compiled into the binary.
pub static CONTENT: &str = include_str!("../../../storage_pages/storage_server.toml");

/// The content file as the generator reads it: the file of the checkout in live mode, the compiled-in
/// copy otherwise.
pub fn content_text() -> std::borrow::Cow<'static, str> {
    crate::live_templates::data("storage_pages/storage_server.toml", CONTENT)
}

/// The folder of the pictures on the site, below the root.
pub const IMAGE_DIR: &str = "storage-pages/img";

/// The most sentences the text under the title may have, and the most words.
pub const HERO_SENTENCES_MAX: usize = 3;
pub const HERO_WORDS_MAX: usize = 60;

/// The most sentences and words the text of a showcase block may have.
pub const BLOCK_SENTENCES_MAX: usize = 2;
pub const BLOCK_WORDS_MAX: usize = 40;

/// The most commands of a block, and the longest command.
pub const COMMANDS_MAX: usize = 3;
pub const COMMAND_CHARS_MAX: usize = 80;

/// The longest sample output of a block: lines, and characters in a line.
pub const OUTPUT_LINES_MAX: usize = 20;
pub const OUTPUT_CHARS_MAX: usize = 88;

/// The longest printed terminal session of a block: lines, and characters in a line.
pub const TERMINAL_LINES_MAX: usize = 24;
pub const TERMINAL_CHARS_MAX: usize = 88;

/// A picture of AzCtl. The file is in `doc/storage_pages/img/`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    /// What the page and the docs page call it.
    pub id: String,
    pub file: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
}

/// The top of the page below the title.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hero {
    /// What the Storage Server is, in a few plain sentences.
    pub text: String,
    /// The id of the picture beside the text.
    pub picture: String,
    /// The words of the button to the docs page.
    pub docs_label: String,
}

/// One block of the showcase.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub name: String,
    /// One or two short sentences.
    pub text: String,
    /// The id of the picture that stands under the words. A block may have none: it is then the
    /// words and the commands. The id is empty for such a block.
    #[serde(default)]
    pub picture: String,
    /// The commands in the right column, each one a real command of AzCtl.
    #[serde(default)]
    pub commands: Vec<String>,
    /// What the commands print, as a sample with made-up data. It stands under the commands.
    #[serde(default)]
    pub output: String,
    /// A printed terminal session in the right column: `$ azctl ...` lines with sample output rows
    /// under each command. Used instead of `commands` + `output`.
    #[serde(default)]
    pub terminal: Vec<String>,
}

/// The showcase of AzCtl: the blocks. The page has no heading above them. `name` and `text` are
/// not shown any more.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Showcase {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, rename = "block")]
    pub blocks: Vec<Block>,
}

/// The whole content file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Content {
    /// Where the downloadable files are (see `downloads.rs`).
    #[serde(default)]
    pub downloads: Option<Settings>,
    /// The download buttons, in the order they are shown.
    #[serde(default, rename = "download")]
    pub download: Vec<Download>,
    /// The files that have no button: they are on the docs page.
    #[serde(default, rename = "extra_file")]
    pub extra_files: Vec<File>,
    pub hero: Hero,
    #[serde(default, rename = "picture")]
    pub pictures: Vec<Picture>,
    #[serde(default)]
    pub showcase: Showcase,
}

/// Whether a terminal line is a command of one of the programs of the page: `azctl` (the window and
/// the command line of the cluster) or `azdrive` (the command line of the drive, for servers).
fn is_program_line(line: &str) -> bool {
    let command = line.strip_prefix("$ ").unwrap_or("");
    ["azctl ", "AzCtl --cli ", "azdrive "].iter().any(|p| command.starts_with(p))
}

/// Counts the sentences of a text of plain words: a full stop and a space end one.
fn sentences(text: &str) -> usize {
    text.split(". ").count()
}

fn words(text: &str) -> usize {
    text.split_whitespace().count()
}

impl Content {
    /// Reads and checks the content file.
    pub fn parse(text: &str) -> Result<Content, String> {
        let content: Content =
            toml::from_str(text).map_err(|e| format!("storage_server.toml is not readable: {e}"))?;
        let problems = content.problems();
        if problems.is_empty() {
            Ok(content)
        } else {
            Err(format!("storage_server.toml:\n  {}", problems.join("\n  ")))
        }
    }

    /// The picture with this id.
    pub fn picture(&self, id: &str) -> Option<&Picture> {
        self.pictures.iter().find(|p| p.id == id)
    }

    /// Everything that is wrong with the file.
    pub fn problems(&self) -> Vec<String> {
        let mut out = downloads::problems(&self.downloads, &self.download, &self.extra_files);

        let mut ids: Vec<&str> = Vec::new();
        for p in &self.pictures {
            let what = format!("the picture `{}`", p.id);
            if p.id.trim().is_empty() || !p.id.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                out.push(format!("{what}: the id is lower-case letters and dashes"));
            }
            if ids.contains(&p.id.as_str()) {
                out.push(format!("{what} is listed twice"));
            }
            ids.push(&p.id);
            if p.alt.trim().is_empty() || p.width == 0 || p.height == 0 {
                out.push(format!("{what} needs an alt text and a size"));
            }
            if !p.file.ends_with(".webp") || p.file.contains('/') {
                out.push(format!("{what}: `{}` is a .webp file of the img folder", p.file));
            }
        }

        let hero = &self.hero;
        if hero.text.trim().is_empty() {
            out.push("[hero] needs words".to_string());
        }
        if sentences(&hero.text) > HERO_SENTENCES_MAX || words(&hero.text) > HERO_WORDS_MAX {
            out.push(format!(
                "[hero]: at most {HERO_SENTENCES_MAX} sentences and {HERO_WORDS_MAX} words"
            ));
        }
        if self.picture(&hero.picture).is_none() {
            out.push(format!("[hero]: there is no picture `{}`", hero.picture));
        }
        if hero.docs_label.trim().is_empty() || words(&hero.docs_label) > 2 {
            out.push("[hero]: the words of the docs button are one or two".to_string());
        }

        let show = &self.showcase;
        if show.blocks.is_empty() {
            out.push("[showcase] has no block".to_string());
        }
        let mut names: Vec<&str> = Vec::new();
        let mut used: Vec<&str> = Vec::new();
        for b in &show.blocks {
            let what = format!("the block `{}`", b.name);
            if b.name.trim().is_empty() || b.text.trim().is_empty() {
                out.push(format!("{what}: a block needs a name and a sentence"));
            }
            if names.contains(&b.name.as_str()) {
                out.push(format!("{what} is listed twice"));
            }
            names.push(&b.name);
            if sentences(&b.text) > BLOCK_SENTENCES_MAX || words(&b.text) > BLOCK_WORDS_MAX {
                out.push(format!(
                    "{what}: at most {BLOCK_SENTENCES_MAX} sentences and {BLOCK_WORDS_MAX} words"
                ));
            }
            if !b.picture.is_empty() {
                if self.picture(&b.picture).is_none() {
                    out.push(format!("{what}: there is no picture `{}`", b.picture));
                }
                if used.contains(&b.picture.as_str()) {
                    out.push(format!("{what}: the picture `{}` stands in another block", b.picture));
                }
                used.push(&b.picture);
            }
            if !b.terminal.is_empty() && (!b.commands.is_empty() || !b.output.is_empty()) {
                out.push(format!(
                    "{what}: a block has either `terminal` or `commands`, not both"
                ));
            } else if !b.terminal.is_empty() {
                if b.terminal.len() > TERMINAL_LINES_MAX
                    || b.terminal.iter().any(|l| {
                        l.contains('\n') || l.chars().count() > TERMINAL_CHARS_MAX || !l.is_ascii()
                    })
                {
                    out.push(format!(
                        "{what}: `terminal` is 1 to {TERMINAL_LINES_MAX} lines of at most {TERMINAL_CHARS_MAX} ASCII characters"
                    ));
                }
                if !is_program_line(&b.terminal[0]) {
                    out.push(format!(
                        "{what}: `terminal` starts with `$ azctl `, `$ AzCtl --cli ` or `$ azdrive `"
                    ));
                }
                let mut pending_cmd: Option<&str> = None;
                let mut has_output = false;
                for line in &b.terminal {
                    if line == "$" || line.starts_with("$ ") {
                        if let Some(prev) = pending_cmd {
                            if !has_output {
                                out.push(format!(
                                    "{what}: `{prev}` needs at least one output line"
                                ));
                            }
                        }
                        if !is_program_line(line) {
                            out.push(format!(
                                "{what}: `{line}` must start with `$ azctl `, `$ AzCtl --cli ` or `$ azdrive `"
                            ));
                        }
                        pending_cmd = Some(line.as_str());
                        has_output = false;
                    } else if !line.trim().is_empty() {
                        has_output = true;
                    }
                }
                if let Some(prev) = pending_cmd {
                    if !has_output {
                        out.push(format!("{what}: `{prev}` needs at least one output line"));
                    }
                }
            } else {
                if b.commands.is_empty() || b.commands.len() > COMMANDS_MAX {
                    out.push(format!("{what}: one to {COMMANDS_MAX} commands"));
                }
                if b.output.lines().count() > OUTPUT_LINES_MAX
                    || b.output.lines().any(|l| l.chars().count() > OUTPUT_CHARS_MAX)
                    || !b.output.is_ascii()
                {
                    out.push(format!(
                        "{what}: the sample output is at most {OUTPUT_LINES_MAX} lines of at most {OUTPUT_CHARS_MAX} ASCII characters"
                    ));
                }
                for c in &b.commands {
                    if !(c.starts_with("AzCtl --cli ") || c.starts_with("azctl "))
                        || c.contains('\n')
                        || c.chars().count() > COMMAND_CHARS_MAX
                    {
                        out.push(format!(
                            "{what}: `{c}` is one line of at most {COMMAND_CHARS_MAX} characters that starts with `AzCtl --cli ` or `azctl `"
                        ));
                    }
                }
            }
        }
        for text in std::iter::once(&hero.text).chain(show.blocks.iter().map(|b| &b.text)) {
            if !text.is_ascii() {
                out.push(format!("`{text}` is not ASCII"));
            }
        }
        out
    }

    /// The blocks of the showcase as features of the product page. `commands_html` makes the right
    /// column of a block from its commands.
    pub fn showcase_features(&self, commands_html: &dyn Fn(&[String]) -> String) -> Vec<Feature> {
        self.showcase_features_with_output(&|commands, _| commands_html(commands))
    }

    /// [`Self::showcase_features`] where the right column also gets the sample output of the block.
    pub fn showcase_features_with_output(
        &self,
        commands_html: &dyn Fn(&[String], &str) -> String,
    ) -> Vec<Feature> {
        self.showcase
            .blocks
            .iter()
            .map(|b| Feature {
                name: b.name.clone(),
                text: b.text.clone(),
                image: self.picture(&b.picture).map(|i| Image {
                    src: format!("/{IMAGE_DIR}/{}", i.file),
                    alt: i.alt.clone(),
                    width: i.width,
                    height: i.height,
                }),
                code: Some(if !b.terminal.is_empty() {
                    crate::docgen::example_block::terminal_column_html(&b.terminal)
                } else {
                    commands_html(&b.commands, &b.output)
                }),
                ..Feature::default()
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod server_test;
