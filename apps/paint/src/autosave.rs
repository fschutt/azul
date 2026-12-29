//! The drawing survives the app being ended.
//!
//! A phone ends a background process without another word, so the strokes are written when the app leaves the
//! foreground (the lifecycle handler's `Paused`, [`crate::on_lifecycle`]) and read back when the window comes up. The
//! file is plain text, one `stroke` line (colour, eraser, number of points) and one line per point; a file that does not
//! parse is no drawing, never a crash: the canvas starts empty, as it did before.
//!
//! The picture under the strokes is a file of its own beside it, as the person's file was, written once for each picture; the text
//! names it.
//!
//! The next autosave takes the place of the last one. So a drawing of the last time that did not come onto the canvas (AzPaint was
//! started with a picture, or somebody drew at once), or a file that does not parse, is put into a file of its own first ([`Before`]).

use std::sync::Arc;

use azul::image::RawImage;
use azul_appkit::{
    files::{FileJob, FileOutcome},
    l10n::{t, t_args, Arg},
};

use crate::{picture::Imported, ColorU, PaintState, Stroke, StrokePoint};

/// First line of the file: the format and its version.
const HEADER: &str = "azpaint-autosave 1";

/// The most strokes and the most points of one stroke a file may name, and the biggest file read: a corrupt or hostile
/// count must not make the app allocate its way to the end of the memory.
pub(crate) const MAX_STROKES: usize = 100_000;
pub(crate) const MAX_POINTS_PER_STROKE: usize = 1_000_000;
pub(crate) const MAX_BYTES: usize = 64 * 1024 * 1024;

/// The key of the autosave in the data tree: `paint/autosave.txt`.
pub(crate) fn key() -> String {
    azul_appkit::data::app_key(crate::ABOUT.app_folder, "autosave.txt")
}

/// Which picture is under the strokes: its file is `paint/autosave-<number>.picture`. A file can say nothing but a number here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureId(u64);

impl PictureId {
    /// For a picture that was imported now.
    pub(crate) fn new() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Self(now.map_or(0, |since| u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)))
    }

    /// Its key in the data tree.
    pub(crate) fn key(self) -> String {
        azul_appkit::data::app_key(crate::ABOUT.app_folder, &format!("autosave-{}.picture", self.0))
    }

    /// The picture whose file `key` is; `None` for another file.
    fn of_key(key: &str) -> Option<Self> {
        let number = key.rsplit_once("autosave-")?.1.strip_suffix(".picture")?;
        number.parse().ok().map(Self).filter(|id| id.key() == key)
    }
}

/// A drawing as the autosave holds it.
pub(crate) struct Drawing {
    pub strokes: Vec<Stroke>,
    pub picture: Option<PictureId>,
}

/// The strokes and the name of the picture under them, as the file holds them.
pub(crate) fn encode(strokes: &[Stroke], picture: Option<PictureId>) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    if let Some(PictureId(number)) = picture {
        out.push_str(&format!("picture {number}\n"));
    }
    for stroke in strokes {
        let c = stroke.color;
        out.push_str(&format!(
            "stroke {} {} {} {} {} {}\n",
            c.r,
            c.g,
            c.b,
            c.a,
            u8::from(stroke.is_eraser),
            stroke.points.len()
        ));
        for p in &stroke.points {
            out.push_str(&format!(
                "{} {} {} {} {} {}\n",
                p.x, p.y, p.pressure, p.tilt_x, p.tilt_y, p.barrel_roll_rad
            ));
        }
    }
    out
}

/// The drawing a file holds, or `None` for a file that is not one (another header, a count that is too big, a point
/// that is cut off or not a number).
pub(crate) fn decode(text: &str) -> Option<Drawing> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let mut lines = text.lines().peekable();
    if lines.next()?.trim() != HEADER {
        return None;
    }
    let picture = match lines.peek().and_then(|line| line.strip_prefix("picture ")) {
        Some(number) => Some(PictureId(number.trim().parse().ok()?)),
        None => None,
    };
    if picture.is_some() {
        lines.next();
    }
    let mut strokes = Vec::new();
    while let Some(head) = lines.next() {
        if head.trim().is_empty() {
            continue;
        }
        let mut fields = head.split_whitespace();
        if fields.next()? != "stroke" {
            return None;
        }
        let r: u8 = fields.next()?.parse().ok()?;
        let g: u8 = fields.next()?.parse().ok()?;
        let b: u8 = fields.next()?.parse().ok()?;
        let a: u8 = fields.next()?.parse().ok()?;
        let eraser: u8 = fields.next()?.parse().ok()?;
        let count: usize = fields.next()?.parse().ok()?;
        if count > MAX_POINTS_PER_STROKE || strokes.len() >= MAX_STROKES {
            return None;
        }
        let mut points = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            let mut numbers = lines.next()?.split_whitespace().map(|n| n.parse::<f32>().ok());
            let mut next = || numbers.next().flatten().filter(|v| v.is_finite());
            points.push(StrokePoint {
                x: next()?,
                y: next()?,
                pressure: next()?,
                tilt_x: next()?,
                tilt_y: next()?,
                barrel_roll_rad: next()?,
            });
        }
        strokes.push(Stroke { points, color: ColorU { r, g, b, a }, is_eraser: eraser == 1 });
    }
    Some(Drawing { strokes, picture })
}

/// What the app knows of the autosave that was there when it started. Only [`Before::Ours`] is written over.
#[derive(Default)]
pub(crate) enum Before {
    /// It is not read yet, or the disk did not give it.
    #[default]
    NotRead,
    /// It is not on the canvas. These bytes go into a new file of this key before the next autosave.
    ToKeep { key: String, bytes: Vec<u8> },
    /// It is on the canvas, or there was none.
    Ours,
}

/// The autosave as the app has it.
#[derive(Default)]
pub(crate) struct Autosave {
    pub before: Before,
    /// The drawing of the last time while its picture is read.
    waits_for_picture: Option<(Vec<Stroke>, PictureId)>,
    /// The picture that has its file.
    picture_saved: Option<PictureId>,
    /// The pictures whose files nothing names once the next autosave is written.
    pictures_gone: Vec<PictureId>,
}

impl PaintState {
    /// What is to be done so that the drawing is in the autosave. The answers go to [`Self::autosave_answered`], which says what is
    /// next.
    pub(crate) fn autosave_jobs(&mut self) -> Vec<FileJob> {
        self.autosaving = true;
        match &self.autosave.before {
            Before::NotRead => return vec![FileJob::Get { key: key() }],
            Before::ToKeep { key, bytes } => return vec![FileJob::PutNew { key: key.clone(), bytes: bytes.clone() }],
            Before::Ours => {}
        }
        let picture = self.background.as_ref().map(|picture| picture.id);
        let mut jobs = Vec::new();
        if picture != self.autosave.picture_saved {
            self.autosave.pictures_gone.extend(self.autosave.picture_saved.take());
            jobs.extend(self.background.as_ref().map(|picture| FileJob::Put { key: picture.id.key(), bytes: picture.file.clone() }));
        }
        // (an undo brought it back)
        self.autosave.pictures_gone.retain(|gone| Some(*gone) != picture);
        jobs.push(FileJob::Put { key: key(), bytes: encode(&self.strokes, picture).into_bytes() });
        if self.strokes.is_empty() && picture.is_none() {
            // (the window may be closing: nobody is there for the answer)
            jobs.extend(self.delete_pictures());
        }
        self.autosaved_edits = self.edits;
        jobs
    }

    fn delete_pictures(&mut self) -> Vec<FileJob> {
        self.autosave.pictures_gone.drain(..).map(|gone| FileJob::Delete { key: gone.key() }).collect()
    }

    /// An answer to [`Self::autosave_jobs`], or to the first reading; what is to be done next.
    pub(crate) fn autosave_answered(&mut self, outcome: FileOutcome) -> Vec<FileJob> {
        match outcome {
            FileOutcome::Got { key: file, result } if file == key() => {
                self.autosaving = false;
                if !matches!(self.autosave.before, Before::NotRead) {
                    return Vec::new();
                }
                match result {
                    Ok(None) => self.autosave.before = Before::Ours,
                    Ok(Some(bytes)) => match std::str::from_utf8(&bytes).ok().and_then(decode) {
                        Some(Drawing { strokes, picture: None }) => self.bring_back(strokes, None),
                        Some(Drawing { strokes, picture: Some(id) }) => {
                            self.autosaving = true;
                            self.autosave.waits_for_picture = Some((strokes, id));
                            return vec![FileJob::Get { key: id.key() }];
                        }
                        None => {
                            eprintln!("[azpaint] {file}: not a drawing: the canvas starts empty");
                            let key = azul_appkit::data::app_key(crate::ABOUT.app_folder, "autosave-damaged.txt");
                            self.autosave.before = Before::ToKeep { key, bytes };
                        }
                    },
                    Err(e) => {
                        // It is read again before anything is written.
                        eprintln!("[azpaint] {file}: {e}");
                        return Vec::new();
                    }
                }
                self.write_what_waits()
            }
            FileOutcome::Got { key: file, result } => {
                let Some((strokes, id)) = self.autosave.waits_for_picture.take() else {
                    return Vec::new();
                };
                self.autosaving = false;
                match result {
                    Ok(bytes) => {
                        let picture = bytes.and_then(|bytes| Imported::of_file(bytes, id));
                        if picture.is_none() {
                            self.notice = Some(t("azpaint-autosave-picture"));
                        }
                        self.bring_back(strokes, picture);
                        self.write_what_waits()
                    }
                    Err(e) => {
                        eprintln!("[azpaint] {file}: {e}");
                        Vec::new()
                    }
                }
            }
            FileOutcome::Put { key: file, result } => {
                if let Some(id) = PictureId::of_key(&file) {
                    match result {
                        Ok(()) => {
                            let last = self.autosave.picture_saved.replace(id);
                            self.autosave.pictures_gone.extend(last.filter(|last| *last != id));
                        }
                        // The next autosave writes it again.
                        Err(e) => eprintln!("[azpaint] {file}: {e}"),
                    }
                    return Vec::new();
                }
                self.autosaving = false;
                match result {
                    Ok(()) if file == key() => {
                        crate::say(&format!("AZPAINT_AUTOSAVED {} strokes", self.strokes.len()));
                        self.delete_pictures()
                    }
                    Ok(()) => {
                        self.autosave.before = Before::Ours;
                        self.notice = Some(t_args("azpaint-earlier-kept", &[("file", Arg::from(self.path_of(&file)))]));
                        self.write_what_waits()
                    }
                    Err(e) => {
                        // The write did not land: the next stroke or the app leaving the foreground writes again.
                        self.autosaved_edits = self.edits.wrapping_sub(1);
                        eprintln!("[azpaint] {file}: {e}");
                        Vec::new()
                    }
                }
            }
            // a picture that stays takes room and is not used any more
            FileOutcome::Deleted { key: file, result } => {
                if let Err(e) = result {
                    eprintln!("[azpaint] {file}: {e}");
                }
                Vec::new()
            }
            // the autosave sends no job with these answers
            FileOutcome::Changed { .. } | FileOutcome::GotAll { .. } => Vec::new(),
        }
    }

    /// The autosave that waited for the one of the last time.
    fn write_what_waits(&mut self) -> Vec<FileJob> {
        if self.edits == self.autosaved_edits {
            Vec::new()
        } else {
            self.autosave_jobs()
        }
    }

    /// The drawing of the last time, back on a canvas that nobody has used yet. On another one it does not lie over what is there: it
    /// is kept as an SVG.
    fn bring_back(&mut self, strokes: Vec<Stroke>, picture: Option<Imported>) {
        self.autosave.before = Before::Ours;
        if strokes.is_empty() && picture.is_none() {
            return;
        }
        let used = !self.strokes.is_empty() || self.current.is_some() || self.background.is_some() || self.started_with_picture;
        if !used {
            crate::say(&format!("AZPAINT_RESTORED {} strokes", strokes.len()));
            self.autosave.picture_saved = picture.as_ref().map(|picture| picture.id);
            self.strokes = strokes;
            self.background = picture.map(Arc::new);
            self.autosaved_edits = self.edits;
            self.rev += 1;
            crate::say_strokes(self);
            return;
        }
        self.autosave.pictures_gone.extend(picture.as_ref().map(|picture| picture.id));
        if strokes.is_empty() {
            return;
        }
        let canvas = self.canvas.unwrap_or(crate::NEW_CANVAS);
        let image: Option<&RawImage> = picture.as_ref().map(|picture| &picture.image);
        let svg = crate::drawing_to_svg(&strokes, self.metaball_mode, image, canvas)
            .unwrap_or_else(|| crate::strokes_to_svg(&strokes, self.metaball_mode));
        self.autosave.before = Before::ToKeep { key: crate::export_key("strokes", "svg", 0), bytes: svg.into_bytes() };
    }
}
