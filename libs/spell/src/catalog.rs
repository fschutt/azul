//! The dictionaries the apps offer: whose they are, where each file is, how large it is and what it must be.
//!
//! Every file is fetched from the people who publish it, at a fixed commit or release, when a person asks for it. Azlin hosts none, and none is
//! in the repository, in a package or in an image (`tests/no_dictionary_in_the_tree.rs`). The licence texts are fetched with them, stay beside
//! them and are shown by the app.
//!
//! Approved by the owner on 21 December 2026: German from LibreOffice ("frami"), English (US and GB) from SCOWL 2026.02.25.
//!
//! To pin another version: `sha384sum` gives `pin` (with `33:` before it), `sha256sum` gives `sha256`. For a GitHub release compare `sha256` with the
//! digest GitHub shows beside the file.

/// Something that is fetched whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Download {
    /// Pinned to a commit or a release, so the bytes behind it stay the same.
    pub url: &'static str,
    pub bytes: u64,
    /// `33:` and the 96 hex digits of its SHA-384 ([`crate::build::digest_text`]). The store believes this one.
    pub pin: &'static str,
    /// Its SHA-256, the digest publishers name: to compare with theirs by hand. Nothing at run time reads it.
    pub sha256: &'static str,
}

/// Where a file comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// It is published as it is: its size and digests are those of the download.
    File(Download),
    /// It lies in a zip archive.
    Member {
        archive: &'static Download,
        /// Its name in the archive.
        path: &'static str,
        bytes: u64,
        pin: &'static str,
    },
}

/// One file of a dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSpec {
    /// Its name in the folder of the dictionary.
    pub name: &'static str,
    pub origin: Origin,
}

impl FileSpec {
    /// Its size on the disk.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        match self.origin {
            Origin::File(d) => d.bytes,
            Origin::Member { bytes, .. } => bytes,
        }
    }

    /// The digest it must have.
    #[must_use]
    pub const fn pin(&self) -> &'static str {
        match self.origin {
            Origin::File(d) => d.pin,
            Origin::Member { pin, .. } => pin,
        }
    }

    /// What has to be fetched for it.
    #[must_use]
    pub const fn download(&self) -> &Download {
        match &self.origin {
            Origin::File(d) => d,
            Origin::Member { archive, .. } => archive,
        }
    }
}

/// One dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictSpec {
    /// `de_DE`, `en_US`: the folder and the language.
    pub id: &'static str,
    /// The l10n key of its name.
    pub name_key: &'static str,
    pub version: &'static str,
    /// Who made it, as they ask to be named.
    pub authors: &'static str,
    /// The licence, by its short name.
    pub licence: &'static str,
    /// Its text at the publisher.
    pub licence_url: &'static str,
    /// The page of the people who make it.
    pub home: &'static str,
    pub aff: FileSpec,
    pub dic: FileSpec,
    /// The licence texts and the notices that must stand beside it.
    pub papers: &'static [FileSpec],
}

impl DictSpec {
    pub(crate) fn files(&self) -> impl Iterator<Item = &FileSpec> {
        [&self.aff, &self.dic].into_iter().chain(self.papers)
    }

    /// What an install fetches, each thing once.
    #[must_use]
    pub fn downloads(&self) -> Vec<&Download> {
        let mut out: Vec<&Download> = Vec::new();
        for file in self.files() {
            let download = file.download();
            if !out.iter().any(|d| d.url == download.url) {
                out.push(download);
            }
        }
        out
    }

    /// The bytes that are fetched: the size shown before the download.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.downloads().iter().map(|d| d.bytes).sum()
    }
}

/// The commit of LibreOffice/dictionaries of 24 November 2026.
macro_rules! libreoffice {
    ($file:literal) => {
        concat!("https://raw.githubusercontent.com/LibreOffice/dictionaries/79195b017e6d70151337856c59e7d13d311d6630/de/", $file)
    };
}

/// igerman98 by Bjoern Jacke with the additions of Franz Michael Baumann, as LibreOffice publishes it.
pub static DE_DE: DictSpec = DictSpec {
    id: "de_DE",
    name_key: "spell-language-de-de",
    version: "20161207+frami20170109, LibreOffice 79195b017e6d",
    authors: "Björn Jacke, Franz Michael Baumann",
    licence: "GPL-2.0, GPL-3.0",
    licence_url: libreoffice!("COPYING_GPLv3"),
    home: "https://www.j3e.de/ispell/igerman98/",
    aff: FileSpec {
        name: "de_DE_frami.aff",
        origin: Origin::File(Download {
            url: libreoffice!("de_DE_frami.aff"),
            bytes: 19_067,
            pin: "33:18c55ec9f43561a7c1877838b5d6bb25e6630c37f1e0131d7dc65b3e2f0cf3837d3e6f420dfe7f7cf5298c1f262f14b5",
            sha256: "646bf3333ac69c23e9d794533ee5241d6f755c359e8fe10a648f87613743d594",
        }),
    },
    dic: FileSpec {
        name: "de_DE_frami.dic",
        origin: Origin::File(Download {
            url: libreoffice!("de_DE_frami.dic"),
            bytes: 4_356_903,
            pin: "33:40bf4cad816b1250a895b881a5eea07af85dd4f966c395173de8257f7c66b4c7215454bfd93c33a15319463a2e791502",
            sha256: "4ca3c958b0e5545910999bc246f668840bf8ede3df8e5e6790d05edd5a586c38",
        }),
    },
    papers: &[
        FileSpec {
            name: "README_de_DE_frami.txt",
            origin: Origin::File(Download {
                url: libreoffice!("README_de_DE_frami.txt"),
                bytes: 752,
                pin: "33:7847e71e4f0bc299c73daca3aaa6383a14d0ee87f5f8a64e6160f3f53c3cb3b0c2678994f28f3ebc01e589a6231a70c4",
                sha256: "c141f4f79c428b7348b5012836f4ad3db4d124f288f15effc22696dc876512ae",
            }),
        },
        FileSpec {
            name: "COPYING_GPLv2",
            origin: Origin::File(Download {
                url: libreoffice!("COPYING_GPLv2"),
                bytes: 17_992,
                pin: "33:e21a37c131fd8b12b1b17641b60029e81dbf3ae4b11e359dea91dd60485b8878e74b3b8a1414b4c108571b1d26dea062",
                sha256: "e7431ac20e815b6797369e802f9e4bb1b0082485060d8b096235f035d741bd89",
            }),
        },
        FileSpec {
            name: "COPYING_GPLv3",
            origin: Origin::File(Download {
                url: libreoffice!("COPYING_GPLv3"),
                bytes: 35_147,
                pin: "33:4f601fed19eafc4d21f8f514b614ce87d150bc22c5eef55a2d82819b7e444635420281e80712b9595a0d0a7fa5e9095d",
                sha256: "8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903",
            }),
        },
    ],
};

const SCOWL_VERSION: &str = "2026.02.25";
const SCOWL_AUTHORS: &str = "Kevin Atkinson, Geoff Kuenning, Benjamin Titze";
/// The word list has a permission notice of its own (use, copy, modify, sell; keep the notice), the affix file a BSD licence. Both are in the README.
const SCOWL_LICENCE: &str = "SCOWL, BSD";
const SCOWL_LICENCE_URL: &str = "https://raw.githubusercontent.com/en-wl/wordlist/rel-2026.02.25/Copyright";
const SCOWL_HOME: &str = "https://wordlist.aspell.net/";

static EN_US_ZIP: Download = Download {
    url: "https://github.com/en-wl/wordlist/releases/download/rel-2026.02.25/hunspell-en_US-2026.02.25.zip",
    bytes: 187_271,
    pin: "33:789a8c72d5508c3e9033a281ac13525c84ebf2a2acc588fff39bdb90b3b8681d28eab1e93e3c4ec7ac5fd25c8e4d4de8",
    sha256: "ac8e73310e951d88c52c2cf2ba54ceaca34f8486a81630ac8a75dc5f931179f9",
};

pub static EN_US: DictSpec = DictSpec {
    id: "en_US",
    name_key: "spell-language-en-us",
    version: SCOWL_VERSION,
    authors: SCOWL_AUTHORS,
    licence: SCOWL_LICENCE,
    licence_url: SCOWL_LICENCE_URL,
    home: SCOWL_HOME,
    aff: FileSpec {
        name: "en_US.aff",
        origin: Origin::Member {
            archive: &EN_US_ZIP,
            path: "en_US.aff",
            bytes: 3_240,
            pin: "33:bf5debf5343f77fc8637f05006462f07de672c2395507ff66c4123ed112bbcadaed899eca206ce0c1c652a758c9d5b08",
        },
    },
    dic: FileSpec {
        name: "en_US.dic",
        origin: Origin::Member {
            archive: &EN_US_ZIP,
            path: "en_US.dic",
            bytes: 508_614,
            pin: "33:c2a66171aef7c71cf1077221ca7a42c91459b7343999cf1625d2109bef6d7d72b99f365c52394e2602674fff07a3427b",
        },
    },
    papers: &[FileSpec {
        name: "README_en_US.txt",
        origin: Origin::Member {
            archive: &EN_US_ZIP,
            path: "README_en_US.txt",
            bytes: 6_976,
            pin: "33:6561ea381aafc99811f4a78296461f20cd8afab07aa15d07d19d050ed89b8d666139df35f1a91952720f0642eac467f0",
        },
    }],
};

static EN_GB_ZIP: Download = Download {
    url: "https://github.com/en-wl/wordlist/releases/download/rel-2026.02.25/hunspell-en_GB-ise-2026.02.25.zip",
    bytes: 187_291,
    pin: "33:1ca0195f0707d4eb0fe52ade2b6e655d0882478c4572675fa98cd6c34a23458f7e37eaf3262a4d3c450aa511c5a85414",
    sha256: "d6fbb91ae7824c52fb02f74d7bc2cd9092f130faec60f42326a59437fa7247a3",
};

/// British English with `-ise`.
pub static EN_GB: DictSpec = DictSpec {
    id: "en_GB",
    name_key: "spell-language-en-gb",
    version: SCOWL_VERSION,
    authors: SCOWL_AUTHORS,
    licence: SCOWL_LICENCE,
    licence_url: SCOWL_LICENCE_URL,
    home: SCOWL_HOME,
    aff: FileSpec {
        name: "en_GB-ise.aff",
        origin: Origin::Member {
            archive: &EN_GB_ZIP,
            path: "en_GB-ise.aff",
            bytes: 3_244,
            pin: "33:8af47291a21e85a5658f7817379b29f530015d98122f8ad677c44569e7cb5fd1511867c78edfaf5973eca81c0970164f",
        },
    },
    dic: FileSpec {
        name: "en_GB-ise.dic",
        origin: Origin::Member {
            archive: &EN_GB_ZIP,
            path: "en_GB-ise.dic",
            bytes: 508_689,
            pin: "33:4628ff1c82f34ed9be99136fa8ab5233139d77c5eb6f7e3ed688cc85aae0c28dad912a1cfefb9c86b7c04de745c8f9f4",
        },
    },
    papers: &[FileSpec {
        name: "README_en_GB-ise.txt",
        origin: Origin::Member {
            archive: &EN_GB_ZIP,
            path: "README_en_GB-ise.txt",
            bytes: 6_984,
            pin: "33:6cd5c9d15cf0cfd95069e660a640211a744574a6aeac30aa2f1040604266ddcce010bbaf94913e8d6a6a882860462f17",
        },
    }],
};

/// The dictionaries the apps offer, in the order of the list.
pub static CATALOG: [&DictSpec; 3] = [&DE_DE, &EN_US, &EN_GB];

/// The entry with this id.
#[must_use]
pub fn find(id: &str) -> Option<&'static DictSpec> {
    CATALOG.into_iter().find(|d| d.id == id)
}

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;
