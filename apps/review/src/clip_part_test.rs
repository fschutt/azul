//! The file of a voice clip that is being spoken: what is written, what is taken back, and what is no clip. No window.

use super::*;

fn clip(samples: Vec<f32>) -> VoiceClip {
    VoiceClip { samples, sample_rate: 48_000, stroke_ids: Vec::new() }
}

fn file_of(root: &str, file: &str, rate: u32, samples: &[i16]) -> Vec<u8> {
    let head = Head { format: MAGIC.to_string(), root: root.to_string(), file: file.to_string(), rate };
    let mut bytes = serde_json::to_vec(&head).expect("json");
    bytes.push(b'\n');
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    bytes
}

#[test]
fn a_file_is_the_clip_of_its_own_file_and_folder_only() {
    let root = Path::new("/work/azul");
    let bytes = file_of("/work/azul", "a.rs", 48_000, &[0, 16_384, -32_767]);
    let clip = read(&bytes, root, "a.rs").expect("a clip");
    assert_eq!((clip.samples.len(), clip.sample_rate), (3, 48_000));
    assert!((clip.samples[1] - 0.5).abs() < 0.001 && (clip.samples[2] + 1.0).abs() < 0.001);
    assert_eq!(read(&bytes, root, "b.rs"), None);
    assert_eq!(read(&bytes, Path::new("/other"), "a.rs"), None);
}

#[test]
fn what_is_no_clip_is_none_and_a_half_sample_at_the_end_is_left_out() {
    let root = Path::new("/r");
    for bytes in [&b""[..], b"\n", b"{}\n1234", b"no line at all", b"{\"format\":\"azreview-clip/2\",\"root\":\"/r\",\"file\":\"a\",\"rate\":1}\n"] {
        assert_eq!(read(bytes, root, "a"), None, "{bytes:?}");
    }
    assert_eq!(read(&file_of("/r", "a", 0, &[1]), root, "a"), None, "no rate");
    assert_eq!(read(&vec![b'x'; MAX_HEAD * 2], root, "a"), None);
    let mut cut = file_of("/r", "a", 8_000, &[100, 200]);
    cut.pop();
    assert_eq!(read(&cut, root, "a").map(|c| c.samples.len()), Some(1), "the program ended in the middle of a sample");
}

#[test]
fn a_clip_holds_a_part_that_is_its_beginning() {
    let whole = clip(vec![0.1, 0.2, 0.3]);
    assert!(holds(&whole, &clip(vec![0.1, 0.2])));
    assert!(holds(&whole, &clip(vec![0.100_01, 0.2, 0.3])), "a step of rounding is the same sound");
    assert!(!holds(&whole, &clip(vec![0.1, 0.2, 0.3, 0.4])), "longer: the archive does not have the end of it");
    assert!(!holds(&whole, &clip(vec![0.1, 0.3])));
    assert!(!holds(&whole, &VoiceClip { sample_rate: 16_000, ..clip(vec![0.1]) }));
}

#[test]
fn what_an_earlier_run_left_comes_back_once_and_what_is_not_ours_stays() {
    let root = Path::new("/r");
    let known = clip(vec![0.5; 4]);
    let files = vec![
        ("k/1.part".to_string(), file_of("/r", "a", 48_000, &[16_384; 4])),
        ("k/2.part".to_string(), file_of("/r", "a", 48_000, &[16_384; 5])),
        ("k/3.part".to_string(), file_of("/r", "a", 48_000, &[])),
        ("k/4.part".to_string(), b"something else".to_vec()),
        ("k/5.part".to_string(), file_of("/r", "a", 48_000, &[1; 9])),
    ];
    let (back, done) = left_over(files, root, "a", &[known], &["k/5.part".to_string()]);
    assert_eq!(back.iter().map(|(k, c)| (k.as_str(), c.samples.len())).collect::<Vec<_>>(), vec![("k/2.part", 5)]);
    assert_eq!(done, vec!["k/1.part".to_string(), "k/3.part".to_string()], "the archive has the first, the third says nothing");
}

#[test]
fn a_sample_that_is_no_number_is_silence_and_one_that_is_too_loud_is_full() {
    assert_eq!((to_i16(f32::NAN), to_i16(9.0), to_i16(-9.0)), (0, 32_767, -32_767));
}

#[test]
fn without_a_data_folder_nothing_is_written() {
    assert!(ClipPart::begin(Path::new(""), Path::new("/r"), "a", 48_000, 1).is_none());
}
