use super::*;

/// A source at full scale on the left and silent on the right.
struct Left;

impl Source for Left {
    fn seek(&mut self, _seconds: f64) -> bool {
        true
    }

    fn next(&mut self) -> Option<(u32, u16, Vec<f32>)> {
        Some((RATE, 2, [1.0, 0.0].repeat(1024)))
    }
}

fn span(start_s: f64, end_s: f64) -> Span {
    Span { media: 1, start_s, end_s, source_s: 0.0 }
}

fn open(_media: u64) -> Option<Box<dyn Source>> {
    Some(Box::new(Left))
}

#[test]
fn the_sound_is_as_long_as_the_exported_frames_and_starts_with_them() {
    // Frames 25..50 at 25 fps: the second second, in which the clip starts halfway.
    let file = wav(vec![span(1.5, 9.0)], &(25..50), 25, open, &|| false).expect("mixed").expect("it sounds");
    assert_eq!(file.len(), 44 + 48_000 * 4);
    assert_eq!(&file[..4], b"RIFF");
    assert_eq!(&file[40..44], &(48_000u32 * 4).to_le_bytes());
    let left = |i: usize| i16::from_le_bytes([file[44 + i * 4], file[45 + i * 4]]);
    assert_eq!(left(23_000), 0, "before the clip");
    assert_eq!(left(25_000), i16::MAX);
}

#[test]
fn a_range_without_sound_has_no_file() {
    assert_eq!(wav(vec![span(5.0, 6.0)], &(0..25), 25, open, &|| false), Ok(None));
    assert_eq!(wav(Vec::new(), &(0..25), 25, open, &|| false), Ok(None));
}

#[test]
fn a_cancelled_export_stops_mixing() {
    let result = wav(vec![span(0.0, 9.0)], &(0..25), 25, open, &|| true);
    assert_eq!(result, Err("azvideocut-export-cancelled"));
}
