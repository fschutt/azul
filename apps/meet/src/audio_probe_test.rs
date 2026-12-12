use super::*;

const RATE: u32 = 48_000;
const PACKET: usize = 960;

/// `packets` packets (20 ms each) of a sine at `hz`, amplitude `amplitude` (1.0 is full scale),
/// starting at sample `from`.
fn sine(hz: f64, amplitude: f64, from: usize, packets: usize) -> Vec<Vec<i16>> {
    (0..packets)
        .map(|p| {
            (0..PACKET)
                .map(|i| {
                    let n = (from + p * PACKET + i) as f64;
                    ((n * hz / f64::from(RATE) * std::f64::consts::TAU).sin() * amplitude * 32767.0) as i16
                })
                .collect()
        })
        .collect()
}

fn feed_all(probe: &mut AudioProbe, packets: &[Vec<i16>], first_ms: u64) {
    for (i, packet) in packets.iter().enumerate() {
        probe.feed(RATE, packet, first_ms + 20 * i as u64);
    }
}

#[test]
fn a_tone_reads_as_its_own_pitch() {
    for hz in [330.0, 440.0, 523.0, 660.0, 880.0] {
        let mut probe = AudioProbe::new();
        feed_all(&mut probe, &sine(hz, 0.2, 0, 50), 1_000);
        let read = probe.tone_hz().expect("a second of tone has a pitch");
        assert!((read - hz as f32).abs() < 2.0, "{hz} Hz read as {read}");
    }
}

#[test]
fn two_pitches_are_told_apart() {
    let mut low = AudioProbe::new();
    let mut high = AudioProbe::new();
    feed_all(&mut low, &sine(440.0, 0.2, 0, 50), 0);
    feed_all(&mut high, &sine(523.0, 0.2, 0, 50), 0);
    assert!(high.tone_hz().unwrap() - low.tone_hz().unwrap() > 60.0);
}

#[test]
fn noise_far_below_the_tone_does_not_move_its_pitch() {
    let mut noisy = sine(440.0, 0.2, 0, 50);
    let mut state = 12_345_u32;
    for packet in &mut noisy {
        for sample in packet.iter_mut() {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // plus or minus 150 of 32768: about 0.5 % of full scale
            let noise = (state >> 16) as i32 % 300 - 150;
            *sample = (i32::from(*sample) + noise).clamp(-32768, 32767) as i16;
        }
    }
    let mut probe = AudioProbe::new();
    feed_all(&mut probe, &noisy, 0);
    let read = probe.tone_hz().unwrap();
    assert!((read - 440.0).abs() < 3.0, "read {read}");
}

#[test]
fn the_level_of_a_fifth_of_full_scale_is_about_minus_17_db() {
    let mut probe = AudioProbe::new();
    feed_all(&mut probe, &sine(440.0, 0.2, 0, 10), 0);
    let level = probe.level_db();
    assert!((level + 17.0).abs() < 0.5, "level {level}");
}

#[test]
fn silence_has_no_sound_no_pitch_and_no_onset() {
    let mut probe = AudioProbe::new();
    let silence = vec![vec![0_i16; PACKET]; 100];
    feed_all(&mut probe, &silence, 5_000);
    assert_eq!(probe.packets, 100);
    assert_eq!(probe.active_packets, 0);
    assert_eq!(probe.tone_hz(), None);
    assert_eq!(probe.sound_span_ms(), None);
    assert!(probe.onsets().is_empty());
    assert!(probe.level_db() <= -89.0);
}

#[test]
fn less_than_a_tenth_of_a_second_of_tone_has_no_pitch_yet() {
    let mut probe = AudioProbe::new();
    feed_all(&mut probe, &sine(440.0, 0.2, 0, 3), 0);
    assert_eq!(probe.tone_hz(), None);
}

#[test]
fn each_pulse_is_one_onset_at_the_clock_of_its_first_sound_packet() {
    let mut probe = AudioProbe::new();
    let mut place = 0;
    let mut clock = 10_000_u64;
    // three seconds: 200 ms of tone, then 800 ms of silence
    for _second in 0..3 {
        feed_all(&mut probe, &sine(523.0, 0.2, place, 10), clock);
        place += 10 * PACKET;
        clock += 200;
        feed_all(&mut probe, &vec![vec![0_i16; PACKET]; 40], clock);
        place += 40 * PACKET;
        clock += 800;
    }
    assert_eq!(probe.onsets(), vec![10_000, 11_000, 12_000]);
    assert_eq!(probe.sound_span_ms(), Some((10_000, 12_180)));
    let read = probe.tone_hz().unwrap();
    assert!((read - 523.0).abs() < 3.0, "read {read}");
}

#[test]
fn the_newest_onsets_are_kept_and_no_more() {
    let mut probe = AudioProbe::new();
    let tone = sine(440.0, 0.2, 0, 1).remove(0);
    let silence = vec![0_i16; PACKET];
    for k in 0..100_u64 {
        probe.feed(RATE, &tone, k * 1_000);
        probe.feed(RATE, &silence, k * 1_000 + 20);
    }
    let onsets = probe.onsets();
    assert_eq!(onsets.len(), 32);
    assert_eq!(onsets.last(), Some(&99_000));
}

#[test]
fn an_empty_packet_or_a_rate_of_zero_is_ignored() {
    let mut probe = AudioProbe::new();
    probe.feed(RATE, &[], 0);
    probe.feed(0, &[1, 2, 3], 0);
    assert_eq!(probe.packets, 0);
}

#[test]
fn a_pulsed_tone_sounds_for_200_ms_at_the_start_of_each_second_of_the_clock() {
    // the clock starts 300 ms into a second: the first pulse is 700 ms away
    let mut tone = crate::audio::ToneSource::pulsed(440.0, RATE, 20_300);
    let samples: Vec<f32> = (1..=100).flat_map(|i| tone.take(i * 20)).collect();
    assert_eq!(samples.len(), 96_000);
    let loud = |from_ms: usize, to_ms: usize| {
        samples[from_ms * 48..to_ms * 48].iter().any(|s| s.abs() > 0.1)
    };
    assert!(!loud(0, 690), "silent until the second turns");
    assert!(loud(700, 900), "sounds for 200 ms from the turn of the second");
    assert!(!loud(910, 1_690), "silent again");
    assert!(loud(1_700, 1_900), "the next second's pulse");
}

#[test]
fn breaks_in_the_wave_do_not_move_the_pitch() {
    // At the start of every fifth packet of a second of 440 Hz, 40 samples of the sine are gone: the wave jumps ahead there, as it
    // does where a lost packet is repaired. A mean of all periods reads the ten short periods as a higher pitch (a shift of 3.7 Hz);
    // the middle period does not.
    let mut packets = Vec::new();
    for i in 0..50 {
        let gone = 40 * ((i + 3) / 5);
        packets.push(sine(440.0, 0.2, i * PACKET + gone, 1).remove(0));
    }
    let mut probe = AudioProbe::new();
    feed_all(&mut probe, &packets, 0);
    let read = probe.tone_hz().expect("the tone has a pitch");
    assert!((read - 440.0).abs() < 2.0, "read {read}");
}

#[test]
fn a_tone_of_two_pitches_in_turn_reads_the_one_that_holds_longer() {
    let mut probe = AudioProbe::new();
    feed_all(&mut probe, &sine(660.0, 0.2, 0, 40), 0);
    feed_all(&mut probe, &sine(440.0, 0.2, 40 * PACKET, 10), 800);
    let read = probe.tone_hz().expect("a pitch");
    assert!((read - 660.0).abs() < 4.0, "read {read}");
}
