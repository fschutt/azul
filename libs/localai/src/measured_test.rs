use super::*;

#[test]
fn a_line_has_the_numbers_and_nothing_else() {
    let work = Measured {
        model_id: "qwen3-0.6b",
        load: Some(Duration::from_millis(2_100)),
        words: 212,
        work: Duration::from_millis(23_000),
        peak_mb: Some(1_580),
    };
    assert_eq!(
        work.line(),
        "AZLIN_AI_MEASURED model=qwen3-0.6b load_ms=2100 peak_mb=1580 words=212 work_ms=23000 words_per_s=9.2"
    );
    let again = Measured { load: None, peak_mb: None, work: Duration::ZERO, ..work };
    assert_eq!(again.line(), "AZLIN_AI_MEASURED model=qwen3-0.6b load_ms=- peak_mb=- words=212 work_ms=0 words_per_s=0.0");
}

#[test]
fn the_peak_is_read_from_the_systems_text() {
    assert_eq!(peak_of("Name:\tapp\nVmPeak:\t  9 kB\nVmHWM:\t 1617920 kB\nVmRSS:\t 1 kB\n"), Some(1_580));
    for odd in ["", "VmHWM:", "VmHWM: x kB", "VmRSS: 5 kB"] {
        assert_eq!(peak_of(odd), None, "{odd:?}");
    }
    if cfg!(target_os = "linux") {
        assert!(peak_mb().is_some_and(|mb| mb > 0 && mb < 1_000_000));
    }
    assert_eq!(words_in("  Dear Ann,\n see you\ton Monday. "), 6);
}
