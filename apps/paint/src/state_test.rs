//! The page as the history, the picture and the autosave see it. No window.

use std::collections::BTreeMap;

use super::*;

fn stroke(s: &mut PaintState, points: usize) {
    for i in 0..points {
        let p = StrokePoint { x: i as f32, y: 10.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, barrel_roll_rad: 0.0 };
        if i == 0 {
            s.begin_stroke(p, false);
        } else {
            s.extend_stroke(p);
        }
    }
    s.end_stroke();
}

fn picture() -> RawImage {
    RawImage::create_rgba8(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255], false)
}

fn imported() -> Imported {
    let ResultU8VecEncodeImageError::Ok(png) = picture().encode_png() else {
        panic!("a PNG of two pixels");
    };
    Imported::of_file(png.as_ref().to_vec(), autosave::PictureId::new()).expect("the PNG is a picture")
}

/// The data folder of a person.
#[derive(Default)]
struct Disk {
    files: BTreeMap<String, Vec<u8>>,
    /// It gives no file and takes none.
    is_away: bool,
}

impl Disk {
    fn run(&mut self, job: FileJob) -> FileOutcome {
        let away = || Err(String::from("the disk is away"));
        match job {
            FileJob::Get { key } => {
                let result = if self.is_away { away().map(|()| None) } else { Ok(self.files.get(&key).cloned()) };
                FileOutcome::Got { key, result }
            }
            FileJob::Put { key, .. } | FileJob::PutNew { key, .. } if self.is_away => FileOutcome::Put { key, result: away() },
            FileJob::Put { key, bytes } => {
                self.files.insert(key.clone(), bytes);
                FileOutcome::Put { key, result: Ok(()) }
            }
            FileJob::PutNew { key, bytes } => {
                assert!(self.files.insert(key.clone(), bytes).is_none(), "{key} is a new file");
                FileOutcome::Put { key, result: Ok(()) }
            }
            FileJob::Delete { key } => {
                self.files.remove(&key);
                FileOutcome::Deleted { key, result: Ok(()) }
            }
            other => panic!("the autosave does not ask for {other:?}"),
        }
    }

    /// Runs `jobs`, and what their answers ask for.
    fn settle(&mut self, s: &mut PaintState, mut jobs: Vec<FileJob>) {
        while !jobs.is_empty() {
            let outcomes: Vec<FileOutcome> = jobs.into_iter().map(|job| self.run(job)).collect();
            jobs = outcomes.into_iter().flat_map(|outcome| s.autosave_answered(outcome)).collect();
        }
    }

    fn autosave(&mut self, s: &mut PaintState) {
        let jobs = s.autosave_jobs();
        self.settle(s, jobs);
    }

    /// AzPaint starts, and the drawing of the last time is read.
    fn start(&mut self, with_picture: bool) -> PaintState {
        let mut s = PaintState::new();
        s.started_with_picture = with_picture;
        self.settle(&mut s, vec![FileJob::Get { key: autosave::key() }]);
        s
    }

    fn pictures(&self) -> usize {
        self.files.keys().filter(|key| key.ends_with(".picture")).count()
    }
}

#[test]
fn a_picture_is_a_step_and_clear_takes_it_away_and_undo_brings_it_back() {
    let mut s = PaintState::new();
    s.set_background(imported());
    assert!(!s.unexported(), "a picture just opened is no work to lose");
    stroke(&mut s, 3);
    s.clear_all();
    assert!(s.background.is_none() && s.strokes.is_empty());
    assert!(s.undo());
    assert!(s.background.is_some());
    assert_eq!(s.strokes.len(), 1);
    assert!(s.undo() && s.undo());
    assert!(s.background.is_none(), "the import is undone");
    assert!(s.redo());
    assert!(s.background.is_some());
}

#[test]
fn a_picture_under_strokes_is_unexported_work() {
    let mut s = PaintState::new();
    stroke(&mut s, 2);
    s.exported_edits = s.edits;
    s.set_background(imported());
    assert!(s.unexported());
}

#[test]
fn choosing_an_effect_draws_the_canvas_again() {
    let mut s = PaintState::new();
    let rev = s.rev;
    s.set_metaballs(false);
    assert!(s.rev > rev && !s.metaball_mode);
}

#[test]
fn the_shader_is_not_asked_to_draw_more_points_than_it_holds() {
    let mut s = PaintState::new();
    stroke(&mut s, MAX_GPU_BALLS);
    assert!(metaballs_fit_the_gpu(&s.strokes));
    stroke(&mut s, 1);
    assert!(!metaballs_fit_the_gpu(&s.strokes), "the first stroke would lose its start");
}

#[test]
fn a_drawing_in_work_is_autosaved_every_few_seconds() {
    let mut s = PaintState::new();
    assert!(!s.autosave_due(1_000_000), "nothing drawn");
    stroke(&mut s, 2);
    assert!(s.autosave_due(1_000_000));
    s.autosaving = true;
    assert!(!s.autosave_due(1_000_000), "one is on its way");
    s.autosaving = false;
    s.autosaved_ms = 1_000_000;
    assert!(!s.autosave_due(1_000_000 + AUTOSAVE_EVERY_MS - 1));
    assert!(s.autosave_due(1_000_000 + AUTOSAVE_EVERY_MS));
}

#[test]
fn strokes_over_the_edge_of_the_canvas_are_in_the_export() {
    let mut s = PaintState::new();
    stroke(&mut s, 200);
    assert_eq!(export_size((100, 50), &s.strokes, false), (211, 50));
    assert_eq!(export_size((640, 480), &s.strokes, false), (640, 480));
    assert_eq!(export_size((100, 50), &s.strokes, true), (100, 50), "a picture lies on the canvas");
}

#[test]
fn an_svg_of_a_drawing_over_a_picture_holds_the_picture() {
    let mut s = PaintState::new();
    stroke(&mut s, 2);
    let svg = drawing_to_svg(&s.strokes, false, Some(&picture()), (400, 300)).expect("a PNG of two pixels");
    assert!(svg.contains("<image x=\"0\" y=\"50\" width=\"400\" height=\"200\""), "{svg}");
    assert!(svg.contains("href=\"data:image/png;base64,iVBOR"), "{svg}");
    assert!(svg.contains("<line") && svg.ends_with("</svg>"), "{svg}");
    let plain = drawing_to_svg(&s.strokes, false, None, (400, 300)).expect("strokes only");
    assert_eq!(plain, strokes_to_svg(&s.strokes, false));
}

/// The phone ends AzPaint, or it crashes: the strokes alone, without the photo they were drawn on, are not the drawing.
#[test]
fn the_picture_under_a_drawing_comes_back_with_it() {
    let mut disk = Disk::default();
    let mut s = disk.start(false);
    s.set_background(imported());
    stroke(&mut s, 3);
    disk.autosave(&mut s);

    let mut next = disk.start(false);
    assert_eq!(next.strokes.len(), 1);
    let under = next.background.as_deref().expect("the picture is back");
    assert_eq!((under.image.width, under.image.height), (2, 1));

    next.clear_all();
    disk.autosave(&mut next);
    assert_eq!(disk.pictures(), 0, "nothing names it any more");
    assert!(next.undo());
    disk.autosave(&mut next);
    let last = disk.start(false);
    assert!(last.background.is_some() && last.strokes.len() == 1, "an undo brings it back into the autosave too");

    // "Don't Save"
    next.discard();
    disk.autosave(&mut next);
    assert_eq!(disk.pictures(), 0);
    let empty = disk.start(false);
    assert!(empty.background.is_none() && empty.strokes.is_empty());
}

/// Yesterday's drawing is in no file but the autosave. Whoever opens a photo with AzPaint today and draws on it has both afterwards.
#[test]
fn the_drawing_of_the_last_time_is_kept_when_azpaint_starts_with_a_picture() {
    let mut disk = Disk::default();
    let mut yesterday = disk.start(false);
    stroke(&mut yesterday, 3);
    disk.autosave(&mut yesterday);
    let before = disk.files.clone();

    let mut today = disk.start(true);
    assert!(today.strokes.is_empty(), "it does not lie over the photo");
    assert_eq!(disk.files, before, "looking at a photo writes nothing");
    today.set_background(imported());
    stroke(&mut today, 2);
    disk.autosave(&mut today);

    let kept: Vec<&String> = disk.files.keys().filter(|key| key.starts_with("paint/exports/")).collect();
    assert_eq!(kept.len(), 1, "{:?}", disk.files.keys());
    assert_eq!(disk.files[kept[0]], strokes_to_svg(&yesterday.strokes, true).into_bytes());
    assert!(today.notice.is_some(), "the person hears where it is");
    let next = disk.start(false);
    assert!(next.background.is_some() && next.strokes[0].points.len() == 2, "and today's drawing is in the autosave");
}

#[test]
fn an_autosave_that_cannot_be_read_is_not_written_over() {
    let mut disk = Disk::default();
    let damaged = b"azpaint-autosave 1\nstroke 1 2 3 4 0 2\n1 2 3".to_vec();
    disk.files.insert(autosave::key(), damaged.clone());
    let mut s = disk.start(false);
    stroke(&mut s, 2);
    disk.autosave(&mut s);
    assert!(disk.files.values().any(|file| *file == damaged), "{:?}", disk.files.keys());
    assert_eq!(disk.start(false).strokes.len(), 1);
}

#[test]
fn an_autosave_the_disk_did_not_give_is_not_written_over() {
    let mut disk = Disk::default();
    let mut yesterday = disk.start(false);
    stroke(&mut yesterday, 3);
    disk.autosave(&mut yesterday);
    let before = disk.files.clone();

    disk.is_away = true;
    let mut today = disk.start(false);
    stroke(&mut today, 2);
    disk.autosave(&mut today);
    disk.is_away = false;
    assert_eq!(disk.files, before);
    assert!(today.autosave_due(1_000_000), "the next stroke asks again");
    disk.autosave(&mut today);
    assert_eq!(disk.files.keys().filter(|key| key.starts_with("paint/exports/")).count(), 1, "yesterday's drawing");
    assert_eq!(disk.start(false).strokes[0].points.len(), 2, "today's drawing");
}
