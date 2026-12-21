use super::*;

#[test]
fn a_recording_is_a_file_and_the_file_is_the_recording() {
    let packets: Vec<Vec<u8>> = (0..123_usize).map(|i| vec![(i % 251) as u8; 20 + i * 5 % 400]).collect();
    let file = write(&packets);
    assert_eq!(read(&file), Some(packets));
    assert!(file.starts_with(b"OggS"));
    assert_eq!(read(&file[..file.len() - 1]), None, "cut off");
    assert_eq!(read(b"RIFFxxxxWAVE and more bytes than a page has"), None);
    assert_eq!(read(b""), None);
    assert_eq!(read(&write(&[])), None, "a file without a sound");
}

#[test]
fn every_page_carries_its_checksum() {
    // the first page as `opusenc` writes it for this head: checked with the reference decoder's rule, the sum over the page with a zero field
    let file = write(&[vec![1, 2, 3]]);
    let mut at = 0;
    let mut pages = 0;
    while at < file.len() {
        let segments = usize::from(file[at + 26]);
        let body: usize = file[at + 27..at + 27 + segments].iter().map(|n| usize::from(*n)).sum();
        let end = at + 27 + segments + body;
        let mut one = file[at..end].to_vec();
        let said = u32::from_le_bytes([one[22], one[23], one[24], one[25]]);
        one[22..26].fill(0);
        assert_eq!(crc(&one), said);
        at = end;
        pages += 1;
    }
    assert_eq!(pages, 3);
    // the check value of this polynomial without reflection, start 0
    assert_eq!(crc(b"123456789"), 0x89a1_897f);
}

#[test]
fn the_picture_of_a_recording_is_letters_from_its_own_loudest() {
    let levels: Vec<f32> = (0..480).map(|i| if i < 240 { 0.0 } else { 0.3 }).collect();
    let wave = wave_text(&levels);
    assert_eq!(wave.len(), BARS);
    assert!(wave.starts_with('a') && wave.ends_with('z'));
    assert_eq!(wave_text(&[]), "");
    assert_eq!(wave_text(&[0.1]).len(), 1);
    let heights = bars("az!Z", 27.0);
    assert_eq!(heights, vec![3.0, 27.0]);
    assert_eq!(length_ms(50), 1_000);
}
