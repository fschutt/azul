//! The music library: the tracks of the music folder with their tags, grouped into albums and
//! artists, searched. Plain Rust, tested without a window.
//!
//! The library is ONE file in the data tree, `music/library.json` (the S3 split: durable data are
//! files); the music itself stays where the user keeps it (the music folder) and is read in place.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file extensions the library scan picks up (what azul's AudioFileDecoder decodes).
pub const AUDIO_EXTENSIONS: [&str; 13] = [
    "mp3", "m4a", "aac", "mp4", "flac", "ogg", "oga", "opus", "wav", "aif", "aiff", "mka", "caf",
];

/// The library's file, in the app's folder of the data tree.
pub const LIBRARY_FILE: &str = "library.json";

/// Whether `path` names a file the scan reads (by its extension, any case).
#[must_use]
pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// One track of the library.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    /// A stable id (a UUID), kept across rescans of the same file.
    pub id: String,
    /// Where the file is (absolute).
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: String,
    pub track_no: u32,
    pub disc_no: u32,
    pub duration_s: f64,
    /// When the track came into the library (seconds since 1970; 0 = not known): "Recently
    /// Added" orders the albums by it.
    pub added_s: u64,
}

impl Track {
    /// The title, or the file's name without its extension when the file has none.
    #[must_use]
    pub fn display_title(&self) -> String {
        let title = self.title.trim();
        if !title.is_empty() {
            return title.to_string();
        }
        Path::new(&self.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .map_or_else(|| azul_appkit::l10n::t("azmusic-untitled"), str::to_string)
    }

    /// The artist the track is filed under: the album's artist, else the track's, else
    /// "Unknown artist".
    #[must_use]
    pub fn filed_artist(&self) -> String {
        [self.album_artist.trim(), self.artist.trim()]
            .into_iter()
            .find(|s| !s.is_empty())
            .map_or_else(|| azul_appkit::l10n::t("azmusic-unknown-artist"), str::to_string)
    }
}

/// An album: tracks grouped by (filed artist, album title), in disc and track order.
#[derive(Debug, Clone, PartialEq)]
pub struct Album {
    pub title: String,
    pub artist: String,
    pub year: String,
    /// The first genre its tracks name ("" = none).
    pub genre: String,
    /// Indices into `Library::tracks`, in play order.
    pub tracks: Vec<usize>,
    pub duration_s: f64,
    /// When its newest track came into the library (`Track::added_s`).
    pub added_s: u64,
}

/// The library file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// The file format's version.
    pub version: u32,
    /// The music folder the tracks were scanned from.
    pub folder: String,
    pub tracks: Vec<Track>,
    /// The tracks the last scans no longer found (a drive that was not plugged in, another music
    /// folder): one that comes back is the same track, in its playlists.
    pub gone: Vec<Track>,
}

/// Whether the library file may be written over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryFile {
    /// It is not read yet, the disk did not give it, or it is damaged and not kept beside yet: what it holds is nowhere else.
    HoldsMore,
    /// All that it holds is in the window or beside it, or there was none.
    Ours,
}

/// What reading the library file gave.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    New,
    Whole(Library),
    /// It is there and is no library.
    Damaged { bytes: Vec<u8>, why: String },
    /// The disk did not give it.
    NotRead(String),
}

impl Found {
    #[must_use]
    pub fn of(read: Result<Option<Vec<u8>>, String>) -> Self {
        match read {
            Ok(None) => Self::New,
            Ok(Some(bytes)) => match Library::from_json(&String::from_utf8_lossy(&bytes)) {
                Ok(library) => Self::Whole(library),
                Err(why) => Self::Damaged { bytes, why },
            },
            Err(why) => Self::NotRead(why),
        }
    }
}

/// The most tracks remembered as gone.
const MAX_GONE: usize = 50_000;

impl Library {
    /// The library from its file's text, or why not.
    pub fn from_json(text: &str) -> Result<Library, String> {
        serde_json::from_str(text).map_err(|e| format!("the library file does not read: {e}"))
    }

    /// The library as its file's text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The albums, by artist then title ("Unknown album" for tracks without one).
    #[must_use]
    pub fn albums(&self) -> Vec<Album> {
        let mut groups: std::collections::BTreeMap<(String, String), Vec<usize>> =
            std::collections::BTreeMap::new();
        for (i, t) in self.tracks.iter().enumerate() {
            let album = t.album.trim();
            let unknown = azul_appkit::l10n::t("azmusic-unknown-album");
            let album = if album.is_empty() { unknown.as_str() } else { album };
            groups
                .entry((t.filed_artist(), album.to_string()))
                .or_default()
                .push(i);
        }
        let mut albums: Vec<Album> = groups
            .into_iter()
            .map(|((artist, title), mut tracks)| {
                tracks.sort_by(|a, b| {
                    let (x, y) = (&self.tracks[*a], &self.tracks[*b]);
                    (x.disc_no, x.track_no, x.display_title()).cmp(&(
                        y.disc_no,
                        y.track_no,
                        y.display_title(),
                    ))
                });
                let year = tracks
                    .iter()
                    .map(|i| self.tracks[*i].year.trim())
                    .find(|y| !y.is_empty())
                    .unwrap_or("")
                    .to_string();
                let genre = tracks
                    .iter()
                    .map(|i| self.tracks[*i].genre.trim())
                    .find(|g| !g.is_empty())
                    .unwrap_or("")
                    .to_string();
                let duration_s = tracks.iter().map(|i| self.tracks[*i].duration_s).sum();
                let added_s = tracks
                    .iter()
                    .map(|i| self.tracks[*i].added_s)
                    .max()
                    .unwrap_or(0);
                Album {
                    title,
                    artist,
                    year,
                    genre,
                    tracks,
                    duration_s,
                    added_s,
                }
            })
            .collect();
        albums.sort_by(|a, b| {
            (a.artist.to_lowercase(), a.title.to_lowercase())
                .cmp(&(b.artist.to_lowercase(), b.title.to_lowercase()))
        });
        albums
    }

    /// The artists (filed artist) with their track counts, by name.
    #[must_use]
    pub fn artists(&self) -> Vec<(String, usize)> {
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for t in &self.tracks {
            *counts.entry(t.filed_artist()).or_default() += 1;
        }
        let mut artists: Vec<(String, usize)> = counts.into_iter().collect();
        artists.sort_by_key(|(name, _)| name.to_lowercase());
        artists
    }

    /// The genres the tracks name (trimmed; tracks without one are in none) with their track
    /// counts, by name.
    #[must_use]
    pub fn genres(&self) -> Vec<(String, usize)> {
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for t in &self.tracks {
            let genre = t.genre.trim();
            if !genre.is_empty() {
                *counts.entry(genre.to_string()).or_default() += 1;
            }
        }
        let mut genres: Vec<(String, usize)> = counts.into_iter().collect();
        genres.sort_by_key(|(name, _)| name.to_lowercase());
        genres
    }

    /// The tracks whose title, artist, album or genre contain every word of `query` (any case),
    /// in library order; all of them for an empty query.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                let hay = format!(
                    "{} {} {} {} {}",
                    t.display_title(),
                    t.artist,
                    t.album,
                    t.album_artist,
                    t.genre
                )
                .to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The track with `id`.
    #[must_use]
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    /// Takes in the tracks of a scan: a file already in the library keeps its id (and so its
    /// place in playlists) and when it was added; files no longer found are dropped. Returns
    /// (added, removed).
    pub fn merge_scan(
        &mut self,
        scanned: Vec<Track>,
        mut new_id: impl FnMut() -> String,
    ) -> (usize, usize) {
        // (id, added, still in the library) by path; the library's own win over the gone ones.
        let known: std::collections::HashMap<&str, (&str, u64, bool)> = self
            .gone
            .iter()
            .map(|t| (t, false))
            .chain(self.tracks.iter().map(|t| (t, true)))
            .map(|(t, here)| (t.path.as_str(), (t.id.as_str(), t.added_s, here)))
            .collect();
        let before = self.tracks.len();
        let mut kept = 0;
        let mut tracks = Vec::with_capacity(scanned.len());
        for mut t in scanned {
            match known.get(t.path.as_str()) {
                Some((id, added_s, here)) => {
                    t.id = (*id).to_string();
                    t.added_s = *added_s;
                    kept += usize::from(*here);
                }
                None => t.id = new_id(),
            }
            tracks.push(t);
        }
        drop(known);
        let added = tracks.len() - kept;
        let found: std::collections::HashSet<&str> = tracks.iter().map(|t| t.path.as_str()).collect();
        let missing = |t: &Track| !found.contains(t.path.as_str());
        let mut gone: Vec<Track> = std::mem::take(&mut self.tracks)
            .into_iter()
            .chain(std::mem::take(&mut self.gone))
            .filter(missing)
            .collect();
        gone.truncate(MAX_GONE);
        drop(found);
        self.gone = gone;
        self.tracks = tracks;
        (added, before.saturating_sub(kept))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, album: &str, no: u32, seconds: f64) -> Track {
        Track {
            id: format!("id-{title}"),
            path: format!("/music/{artist}/{album}/{no:02} {title}.flac"),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            track_no: no,
            disc_no: 1,
            duration_s: seconds,
            ..Track::default()
        }
    }

    fn sample() -> Library {
        Library {
            version: 1,
            folder: "/music".into(),
            tracks: vec![
                track("Harbour Walk", "Northlight Quartet", "Blue Hour", 2, 337.0),
                track("First Light", "Northlight Quartet", "Blue Hour", 1, 562.0),
                track("Low Tide", "Ada Park", "Field Notes", 1, 241.0),
                track("Untitled", "Ada Park", "", 0, 60.0),
            ],
            ..Library::default()
        }
    }

    #[test]
    fn the_scan_reads_audio_files_by_extension_in_any_case() {
        let _words = crate::l10n::in_english();
        assert!(is_audio_file(Path::new("/m/a.mp3")));
        assert!(is_audio_file(Path::new("/m/b.FLAC")));
        assert!(is_audio_file(Path::new("/m/c.m4a")));
        assert!(!is_audio_file(Path::new("/m/cover.jpg")));
        assert!(!is_audio_file(Path::new("/m/no-extension")));
    }

    #[test]
    fn a_track_without_a_title_is_called_by_its_file_name() {
        let _words = crate::l10n::in_english();
        let mut t = track("", "X", "Y", 1, 1.0);
        t.path = "/music/X/Y/07 Some Song.mp3".into();
        assert_eq!(t.display_title(), "07 Some Song");
        assert_eq!(track("Real", "X", "Y", 1, 1.0).display_title(), "Real");
    }

    #[test]
    fn a_track_is_filed_under_its_album_artist_else_its_artist() {
        let _words = crate::l10n::in_english();
        let mut t = track("A", "Guest", "Comp", 1, 1.0);
        assert_eq!(t.filed_artist(), "Guest");
        t.album_artist = "Various Artists".into();
        assert_eq!(t.filed_artist(), "Various Artists");
        t.album_artist.clear();
        t.artist.clear();
        assert_eq!(t.filed_artist(), "Unknown artist");
    }

    #[test]
    fn albums_group_by_artist_and_title_in_track_order() {
        let _words = crate::l10n::in_english();
        let lib = sample();
        let albums = lib.albums();
        let names: Vec<(&str, &str)> = albums
            .iter()
            .map(|a| (a.artist.as_str(), a.title.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Ada Park", "Field Notes"),
                ("Ada Park", "Unknown album"),
                ("Northlight Quartet", "Blue Hour"),
            ]
        );
        let blue = &albums[2];
        let titles: Vec<&str> = blue
            .tracks
            .iter()
            .map(|i| lib.tracks[*i].title.as_str())
            .collect();
        assert_eq!(
            titles,
            vec!["First Light", "Harbour Walk"],
            "track 1 before track 2"
        );
        assert!((blue.duration_s - 899.0).abs() < 1e-9);
    }

    #[test]
    fn artists_are_counted_by_name() {
        let _words = crate::l10n::in_english();
        assert_eq!(
            sample().artists(),
            vec![
                ("Ada Park".to_string(), 2),
                ("Northlight Quartet".to_string(), 2)
            ]
        );
    }

    #[test]
    fn search_matches_every_word_anywhere_in_any_case() {
        let _words = crate::l10n::in_english();
        let lib = sample();
        assert_eq!(lib.search("").len(), 4);
        assert_eq!(lib.search("first"), vec![1]);
        assert_eq!(
            lib.search("light"),
            vec![0, 1],
            "the artist's name matches too"
        );
        assert_eq!(lib.search("ada TIDE"), vec![2]);
        assert_eq!(lib.search("blue northlight"), vec![0, 1]);
        assert!(lib.search("nothing like this").is_empty());
    }

    #[test]
    fn the_library_file_round_trips_and_says_why_it_does_not_read() {
        let _words = crate::l10n::in_english();
        let lib = sample();
        let back = Library::from_json(&lib.to_json()).expect("reads back");
        assert_eq!(back, lib);
        assert!(Library::from_json("{ not json").is_err());
        // Fields a newer build adds, or an older one lacks, do not break the file.
        let old = Library::from_json(r#"{"tracks":[{"id":"a","path":"/x.mp3"}]}"#).expect("reads");
        assert_eq!(old.tracks[0].title, "");
    }

    #[test]
    fn genres_are_counted_by_name_and_songs_without_one_are_in_none() {
        let _words = crate::l10n::in_english();
        let mut lib = sample();
        lib.tracks[0].genre = "Jazz".into();
        lib.tracks[1].genre = " Jazz ".into();
        lib.tracks[2].genre = "Ambient".into();
        assert_eq!(
            lib.genres(),
            vec![("Ambient".to_string(), 1), ("Jazz".to_string(), 2)]
        );
        let albums = lib.albums();
        assert_eq!(albums[2].genre, "Jazz", "an album takes its songs' genre");
        assert_eq!(albums[1].genre, "", "the songs name none");
    }

    #[test]
    fn an_album_was_added_when_its_newest_song_was() {
        let _words = crate::l10n::in_english();
        let mut lib = sample();
        lib.tracks[0].added_s = 10;
        lib.tracks[1].added_s = 30;
        assert_eq!(lib.albums()[2].added_s, 30);
    }

    #[test]
    fn a_rescan_keeps_the_ids_of_known_files_and_drops_the_missing() {
        let _words = crate::l10n::in_english();
        let mut lib = sample();
        lib.tracks[0].added_s = 42;
        let kept = lib.tracks[0].clone();
        let mut again = kept.clone();
        again.id = String::new();
        again.title = "Harbour Walk (remaster)".into();
        again.added_s = 0; // a scan does not know it
        let fresh = Track {
            path: "/music/new.mp3".into(),
            ..Track::default()
        };
        let mut n = 0;
        let (added, removed) = lib.merge_scan(vec![again, fresh], || {
            n += 1;
            format!("new-{n}")
        });
        assert_eq!((added, removed), (1, 3));
        assert_eq!(lib.tracks.len(), 2);
        let k = lib.index_of(&kept.id).expect("the known file keeps its id");
        assert_eq!(
            lib.tracks[k].title, "Harbour Walk (remaster)",
            "its tags are the new scan's"
        );
        assert_eq!(lib.tracks[k].added_s, 42, "and it was added when it first was");
        let fresh = lib.index_of("new-1").expect("the new file");
        assert_eq!(lib.tracks[fresh].added_s, 0, "the app dates the new ones");
    }

    #[test]
    fn a_track_that_comes_back_is_the_same_track() {
        let _words = crate::l10n::in_english();
        let mut lib = sample();
        let all = lib.tracks.clone();
        let low = all[2].id.clone();
        // A drive is not plugged in: one track is missing, then it is there again.
        let (added, removed) = lib.merge_scan(all[..2].to_vec(), || "new".into());
        assert_eq!((added, removed), (0, 2));
        assert!(lib.index_of(&low).is_none());
        let scanned = all.iter().cloned().map(|t| Track { id: String::new(), ..t }).collect();
        let (added, removed) = lib.merge_scan(scanned, || "new".into());
        assert_eq!((added, removed), (2, 0));
        assert_eq!(lib.index_of(&low), Some(2), "its playlists still name it");
        assert!(lib.gone.is_empty());
    }
}
