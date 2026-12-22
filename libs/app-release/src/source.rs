//! Where the list and the files of a release are. A source only carries: nothing it sends is believed for being there, so a second one,
//! or a mirror that a person names, needs no more trust than the first.

use crate::list::AppRelease;

/// The addresses of a source, with places to fill in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The list of a channel: `{channel}`, and `{app}` for a mirror that keeps a list for each app.
    list: String,
    /// A file: `{folder}`, `{tag}`, `{name}`. `None`: beside the list.
    file: Option<String>,
}

impl Source {
    /// A source with an address for the list and one for the files.
    #[must_use]
    pub fn new(list: &str, file: &str) -> Source {
        Source {
            list: list.trim().to_string(),
            file: Some(file.trim().to_string()),
        }
    }

    /// The source that a person names by the address of its list. The files lie beside it.
    #[must_use]
    pub fn beside(list: &str) -> Source {
        Source {
            list: list.trim().to_string(),
            file: None,
        }
    }

    /// The address of the list.
    #[must_use]
    pub fn list_url(&self, app: &str, channel: &str) -> String {
        self.list
            .replace("{app}", app)
            .replace("{channel}", channel)
    }

    /// The address of the file `name` of `release`. The folder, the tag and the name were read from a signed text and are plain words, so
    /// they change nothing about the address but its end.
    #[must_use]
    pub fn file_url(&self, channel: &str, release: &AppRelease, name: &str) -> String {
        match &self.file {
            Some(template) => template
                .replace("{folder}", &release.folder)
                .replace("{tag}", &release.tag)
                .replace("{name}", name),
            None => {
                let list = self.list_url(&release.app, channel);
                let address = list.split(['?', '#']).next().unwrap_or(&list);
                // after "https://host": an address without a path has none to take the last part of
                let host_end = address.find("://").map_or(0, |at| at + 3);
                match address[host_end..].rfind('/') {
                    Some(slash) => format!("{}/{name}", &address[..host_end + slash]),
                    None => format!("{address}/{name}"),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "source_test.rs"]
mod tests;
