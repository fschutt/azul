use super::*;

/// The switch of LAI-17: without an address the page does not name Kev, with one it does, and the ONNX file is offered in neither case.
#[test]
fn kev_is_offered_with_an_address_and_not_before() {
    let ids = |url| offered(url).iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(ids(""), ["qwen3-0.6b", "qwen3-1.7b", "qwen3-4b"]);
    assert_eq!(
        ids("https://models.example/kev-0.6b-q4k.gguf"),
        ["kev-0.6b-gguf", "qwen3-0.6b", "qwen3-1.7b", "qwen3-4b"]
    );
    assert_eq!(CATALOG.len(), offered(KEV_GGUF_URL).len());
    assert!(find("kev-0.6b").is_none(), "no runtime reads the ONNX file");
}

/// What is offered can be fetched: every file has an `https://` address.
#[test]
fn every_offered_file_has_an_address() {
    for spec in CATALOG {
        for file in spec.files {
            assert!(file.url.starts_with("https://") && !file.url.contains(".invalid"), "{} {}", spec.id, file.name);
        }
    }
    // The constant is empty or the address of the file itself: a page about the file is no download.
    assert!(KEV_GGUF_URL.is_empty() || (KEV_GGUF_URL.starts_with("https://") && KEV_GGUF_URL.ends_with("kev-0.6b-q4k.gguf")));
}
