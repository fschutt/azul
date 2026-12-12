//! What arrives in AzContacts from outside, and what becomes of it: a file given on the command
//! line, dropped on the window, picked in the import screen or typed there, and (once the engine's
//! open handler, `set_open_handler`, is on master) the files the system sends to the app -
//! "Open with", "Share to". ONE rule serves every way in: a `.vcf` or `.csv` file opens as the
//! import preview (`ui::open_import_file`).
//!
//! The questions every app asks of an arriving file - the extension, whether it is there and is a
//! file, how large it is - and the words for a refusal are azlin-appkit's (`azul_appkit::arrive`);
//! this module holds AzContacts' own part: which files are meant ([`is_contacts_file`],
//! [`CONTACT_EXTENSIONS`]) and how large one may be ([`MAX_FILE_BYTES`]). It names no azul type, so
//! its tests run anywhere.
//!
//! The document types the app will declare for the system (`[[app.documents]]` of
//! scripts/demo_apps.toml, in the commit that wires the open handler) are the ones of
//! [`CONTACT_EXTENSIONS`]: vCard (`vcf`, `vcard`) and CSV (`csv`).
//!
//! Several files can arrive at once (a drop of a selection): [`sort_out`] says which one opens, which
//! are no contacts files and how many contacts files were left out, so that the status line can name
//! each of them and no file is dropped without a word.

use std::path::{Path, PathBuf};

use azul_appkit::arrive::{file_label, has_extension};

/// The most bytes of one file the import reads. A vCard with embedded photos for a few thousand
/// people is some tens of MiB; a larger file is no address book of a person: it is refused with the
/// reason, never cut (an import that silently loses its end is worse than none).
pub(crate) const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The names (without the dot) of the files AzContacts imports: the document types it declares.
pub(crate) static CONTACT_EXTENSIONS: [&str; 3] = ["vcf", "vcard", "csv"];

/// Whether the file's name says it is one AzContacts imports (the case of the extension does not
/// matter).
#[must_use]
pub(crate) fn is_contacts_file(path: &Path) -> bool {
    has_extension(path, &CONTACT_EXTENSIONS)
}

/// What the files of one arrival come to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Arrival {
    /// The file that opens as the import preview: the first contacts file.
    pub open: Option<PathBuf>,
    /// How many of the files are no contacts files, and the name of the first of them.
    pub refused: usize,
    pub first_refused: Option<String>,
    /// How many contacts files after the first were left out: the import preview holds one file.
    pub left_out: usize,
}

/// Sorts the files that arrived together: the first contacts file opens, every other contacts file
/// is left out, every file that is none is refused.
#[must_use]
pub(crate) fn sort_out(paths: &[PathBuf]) -> Arrival {
    let mut arrival = Arrival::default();
    for path in paths {
        if !is_contacts_file(path) {
            arrival.refused += 1;
            arrival.first_refused.get_or_insert_with(|| file_label(path));
        } else if arrival.open.is_none() {
            arrival.open = Some(path.clone());
        } else {
            arrival.left_out += 1;
        }
    }
    arrival
}

// ---- the sample files of the scenarios ----

/// The folder (under the data root) the debug server's op puts its sample files in.
pub(crate) const ARRIVALS_FOLDER: &str = "arrivals";

/// A vCard file of three people: two that are not in the sample address book and one that is (Anna
/// Berg, by her address), so that its preview says "2 new" and "1 possible duplicate". The first
/// card has a note folded in the middle of a word and an escaped comma.
const FRIENDS_VCF: &str = concat!(
    "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Mara Neumeier\r\nN:Neumeier;Mara;;;\r\n",
    "EMAIL;TYPE=INTERNET,HOME:mara.neumeier@example.org\r\nTEL;TYPE=CELL,VOICE:+49 170 0000 9001\r\n",
    "NOTE:A note long enough to be folded by any careful vCard writer\\, with an es\r\n caped comma in it.\r\n",
    "END:VCARD\r\n",
    "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Anna Berg\r\nN:Berg;Anna;;;\r\n",
    "EMAIL;TYPE=INTERNET,WORK:anna@example.org\r\nEND:VCARD\r\n",
    "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Zoe Zylinski\r\nN:Zylinski;Zoe;;;\r\nBDAY:--0704\r\nEND:VCARD\r\n",
);

/// A CSV file as Outlook writes it: five columns the preview maps by their headers, two people.
const OUTLOOK_CSV: &str = concat!(
    "First Name,Last Name,E-mail Address,Mobile Phone,Notes\r\n",
    "Csv,Firstperson,csv.first@example.org,+49 170 0000 9101,\"From Outlook, quoted\"\r\n",
    "Csv,Secondperson,csv.second@example.org,,\r\n",
);

/// The first bytes of a PNG picture: a file with a contacts file's name that is no text.
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\rIDATx\x9cc\xf8\xff\xff?\0\x05\xfe\x02\xfe";

/// A text file that is no contacts file.
const NOTES: &str = "Remember the milk.\n";

/// The sample files the debug server's op delivers, by name.
pub(crate) static ARRIVALS: [(&str, &[u8]); 4] = [
    ("friends.vcf", FRIENDS_VCF.as_bytes()),
    ("outlook.csv", OUTLOOK_CSV.as_bytes()),
    ("picture.vcf", PICTURE),
    ("notes.txt", NOTES.as_bytes()),
];

/// Writes the sample file called `name` into `dir` (made if it is not there) and says where it is.
///
/// # Errors
/// A name that is none of [`ARRIVALS`], or the folder or the file could not be written.
pub(crate) fn write_sample_file(dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    let Some((file, bytes)) = ARRIVALS.iter().find(|(known, _)| *known == name) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("no sample file is called {name}"),
        ));
    };
    std::fs::create_dir_all(dir)?;
    let path = dir.join(file);
    std::fs::write(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
#[path = "arrive_test.rs"]
mod arrive_test;
