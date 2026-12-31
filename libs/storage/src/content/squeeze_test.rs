use azlin_content::limits::MAX_CHUNK;

use super::*;
use crate::content::shared_test::{noise, MIB};

fn len(bytes: &[u8]) -> ChunkLen {
    ChunkLen::from_len(bytes.len()).unwrap()
}

fn text() -> Vec<u8> {
    let lines = (0..4_000).map(|line| format!("{line}: the rent for the flat on the third floor was paid\n"));
    lines.collect::<String>().into_bytes()
}

#[test]
fn a_text_gets_smaller_and_comes_back() {
    let text = text();
    let squeeze = Squeeze::new(Compression::Unhurried, Some("txt"), Some(text.len() as u64));
    let (codec, stored) = squeeze.compress(&text).unwrap().expect("a text gets smaller");
    assert_ne!(codec, Codec::Stored);
    assert!(stored.len() < text.len() / 2, "{} of {}", stored.len(), text.len());
    // Whoever reads it has another one, which knows nothing about the file.
    let back = Squeeze::none().decompress(codec, &stored, len(&text)).unwrap();
    assert_eq!(*back, text);
}

#[test]
fn bytes_that_do_not_get_smaller_stay_as_they_are() {
    let noise = noise(1, MIB);
    let squeeze = Squeeze::new(Compression::Unhurried, None, Some(noise.len() as u64));
    assert!(squeeze.compress(&noise).unwrap().is_none());
    assert!(Squeeze::none().compress(&text()).unwrap().is_none(), "without a method nothing is tried");
}

#[test]
fn a_chunk_that_says_it_is_shorter_or_longer_is_damaged() {
    let text = text();
    let squeeze = Squeeze::new(Compression::Unhurried, Some("txt"), None);
    let (codec, stored) = squeeze.compress(&text).unwrap().unwrap();
    for raw in [text.len() - 1, text.len() + 1, 1] {
        let raw = ChunkLen::from_len(raw).unwrap();
        assert!(squeeze.decompress(codec, &stored, raw).is_err(), "{raw:?}");
    }
    assert!(squeeze.decompress(codec, &stored[..stored.len() / 2], len(&text)).is_err());
    assert!(squeeze.decompress(codec, &[], MAX_CHUNK).is_err());
}
