use super::*;

/// `ms` of a tone at [`RATE`].
fn tone(ms: usize) -> Vec<i16> {
    let count = ms * RATE as usize / 1000;
    (0..count).map(|i| ((i as f32 / RATE as f32 * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16).collect()
}

/// How loud the difference between two sounds is against the first, in decibels (more is better).
fn clearness(sound: &[i16], heard: &[i16]) -> f64 {
    let power = |it: &mut dyn Iterator<Item = f64>| it.map(|v| v * v).sum::<f64>();
    let signal = power(&mut sound.iter().map(|s| f64::from(*s)));
    let noise = power(&mut sound.iter().zip(heard).map(|(a, b)| f64::from(*a) - f64::from(*b)));
    10.0 * (signal / noise.max(1.0)).log10()
}

#[test]
fn a_recording_is_heard_as_it_was_said() {
    let said = tone(1_234);
    let (heard, rate) = read(&write(&said)).expect("a voice message");
    assert_eq!((heard.len(), rate), (said.len(), RATE));
    let clear = clearness(&said, &heard);
    assert!(clear > 25.0, "{clear} dB");
}

#[test]
fn a_minute_fits_inside_a_message() {
    let half = write(&tone(FINE_MS as usize));
    let minute = write(&tone(MAX_MS as usize));
    for file in [&half, &minute] {
        assert!(file.len() < azul_room_core::entry::MAX_INLINE_BYTES, "{}", file.len());
    }
    let (heard, rate) = read(&minute).expect("a voice message");
    assert_eq!(rate, COARSE_RATE);
    assert_eq!(heard.len() as u64 * 1000 / u64::from(rate), MAX_MS);
}

#[test]
fn a_damaged_or_foreign_file_is_no_voice_message_and_never_a_panic() {
    let file = write(&tone(200));
    for cut in 0..file.len() {
        let _ = read(&file[..cut]);
    }
    for (at, value) in [(0, b'X'), (20, 1), (22, 2), (34, 8)] {
        let mut odd = file.clone();
        odd[at] = value;
        assert!(read(&odd).is_none(), "byte {at}");
    }
    let mut huge = file.clone();
    huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read(&huge).is_none(), "a size past the end");
    for step in 0..=255 {
        let mut odd = file.clone();
        odd[62] = step;
        assert!(read(&odd).is_some(), "a step past the table is held to it");
    }
}

#[test]
fn any_microphone_is_brought_to_one_rate_and_one_channel() {
    for (rate, channels) in [(48_000_u32, 1_u16), (44_100, 2), (16_000, 1), (96_000, 2)] {
        let mut intake = Intake::default();
        let mut out = Vec::new();
        let frames = rate as usize; // a second
        let samples: Vec<f32> = (0..frames).flat_map(|i| vec![(i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.4; usize::from(channels)]).collect();
        for chunk in samples.chunks(1_000 * usize::from(channels)) {
            intake.take(chunk, channels, rate, &mut out);
        }
        assert!(out.len().abs_diff(RATE as usize) <= 1, "{rate}: {}", out.len());
        let loud = out.iter().map(|s| i32::from(s.unsigned_abs())).max().unwrap_or(0);
        assert!((11_000..14_000).contains(&loud), "{rate}: {loud}");
    }
    let mut out = Vec::new();
    Intake::default().take(&[f32::NAN, 7.0, -7.0], 1, 16_000, &mut out);
    assert_eq!(out, vec![0, 32_767, -32_767]);
}

#[test]
fn the_picture_of_a_recording_is_letters_from_its_own_loudest() {
    let levels: Vec<f32> = (0..480).map(|i| if i < 240 { 0.0 } else { 0.3 }).collect();
    let wave = wave_text(&levels);
    assert_eq!(wave.len(), BARS);
    assert!(wave.starts_with('a') && wave.ends_with('z'));
    assert_eq!(wave_text(&[]), "");
    assert_eq!(wave_text(&[0.1]).len(), 1);
    assert_eq!(bars("az!Z", 27.0, 48), vec![3.0, 27.0]);
    assert_eq!(bars("aazzaa", 27.0, 3), vec![3.0, 27.0, 3.0]);
    assert!(bars("", 27.0, 3).is_empty());
    assert_eq!(length_ms(RATE as usize), 1_000);
}
