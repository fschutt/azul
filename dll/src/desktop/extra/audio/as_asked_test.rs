use super::*;

/// A sine of `hz` for a second at `rate`, the same in every channel.
fn tone(hz: f32, rate: u32, channels: usize) -> Vec<f32> {
    (0..rate).flat_map(|i| std::iter::repeat_n((i as f32 * hz * std::f32::consts::TAU / rate as f32).sin(), channels)).collect()
}

/// How often `mono` goes up through zero: the pitch of a second of a sine.
fn pitch(mono: &[f32]) -> usize {
    mono.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
}

/// `samples` in buffers of an odd size, as devices give them.
fn through(mut shape: AsAsked, samples: &[f32], channels: usize) -> Vec<f32> {
    let mut out = Vec::new();
    for buffer in samples.chunks(channels * 441) {
        shape.push(buffer, &mut out);
    }
    out
}

#[test]
fn a_second_stays_a_second_and_a_voice_keeps_its_pitch() {
    for (rate, channels) in [(44_100, 2), (44_100, 1), (16_000, 1), (48_000, 2), (96_000, 2), (192_000, 1), (8_000, 1), (22_050, 6)] {
        let out = through(AsAsked::new(rate, channels, 48_000, 1), &tone(440.0, rate, channels), channels);
        assert!(out.len().abs_diff(48_000) <= 6, "{rate} Hz x{channels}: {} samples", out.len());
        assert!(pitch(&out).abs_diff(440) <= 1, "{rate} Hz x{channels}: {} Hz", pitch(&out));
        assert!(out.iter().fold(0.0f32, |most, v| most.max(v.abs())) > 0.9, "{rate} Hz x{channels}: as loud as it was");
    }
}

#[test]
fn what_a_lower_rate_cannot_carry_is_left_out() {
    let out = through(AsAsked::new(96_000, 1, 16_000, 1), &tone(16_000.0, 96_000, 1), 1);
    assert!(out.iter().skip(8).all(|v| v.abs() < 0.05), "16 kHz would be heard as another tone");
}

#[test]
fn the_same_format_goes_through_as_it_is_and_channels_are_made_or_mixed() {
    let mut out = Vec::new();
    AsAsked::new(48_000, 2, 48_000, 2).push(&[0.1, 0.2, 0.3, 0.4], &mut out);
    assert_eq!(out, [0.1, 0.2, 0.3, 0.4]);
    out.clear();
    AsAsked::new(48_000, 2, 48_000, 1).push(&[0.5, 0.25, 1.0, 0.0], &mut out);
    assert_eq!(out, [0.375, 0.5]);
    out.clear();
    AsAsked::new(48_000, 1, 48_000, 2).push(&[0.5, 0.25], &mut out);
    assert_eq!(out, [0.5, 0.5, 0.25, 0.25]);
    out.clear();
    AsAsked::new(48_000, 6, 48_000, 2).push(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6], &mut out);
    assert_eq!(out, [0.1, 0.2]);
}

#[test]
fn a_device_without_a_rate_or_a_channel_breaks_nothing() {
    let shape = AsAsked::new(0, 0, 0, 0);
    assert!(shape.is_from(0, 0) && shape.is_from(1, 1) && !shape.is_from(48_000, 1));
    assert_eq!(through(shape, &[0.5, 0.5], 1), [0.5, 0.5]);
    assert!(through(AsAsked::new(44_100, 2, 48_000, 1), &[0.5], 1).is_empty(), "half a frame is none");
}
