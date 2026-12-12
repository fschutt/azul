use std::path::{Path, PathBuf};

use super::{LoaderError, Runtime};
use crate::ask::{AiError, Classifier, Flow, GenLimits, Generator};

/// A library that exists on every machine of the platform and is not the runtime.
fn some_other_library() -> PathBuf {
    if cfg!(target_os = "linux") {
        PathBuf::from("libc.so.6")
    } else if cfg!(target_vendor = "apple") {
        PathBuf::from("/usr/lib/libSystem.B.dylib")
    } else if cfg!(windows) {
        PathBuf::from("kernel32.dll")
    } else {
        PathBuf::from("libc.so")
    }
}

#[test]
fn a_missing_file_is_an_error_with_a_sentence() {
    let err = Runtime::open(Path::new("/nonexistent/libazul_localai_candle.so")).err().expect("refused");
    assert!(matches!(err, LoaderError::Open(_)), "{err:?}");
    assert!(err.to_string().starts_with("the runtime cannot be opened"), "{err}");
    assert!(matches!(AiError::from(err), AiError::Backend(_)));
}

#[test]
fn a_file_that_is_not_a_library_is_an_error() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert!(matches!(Runtime::open(&here).err().expect("refused"), LoaderError::Open(_)));
}

#[test]
fn a_library_that_is_not_the_runtime_names_the_missing_function() {
    let err = Runtime::open(&some_other_library()).err().expect("refused");
    assert_eq!(err, LoaderError::MissingSymbol("azl_abi_version".to_string()));
}

#[test]
fn the_errors_are_speakable_and_a_cpu_that_cannot_is_no_model() {
    assert!(LoaderError::AbiMismatch { found: 9 }.to_string().contains('9'));
    assert_eq!(AiError::from(LoaderError::CpuNotSupported), AiError::NoModel);
}

/// The whole path through a real runtime: needs the library and files, which a runner has (`bench/run.sh`). Set
/// `AZUL_LOCALAI_CANDLE_LIB` and, per kind, `AZUL_LOCALAI_CANDLE_GGUF` (a Qwen3 file) or `AZUL_LOCALAI_CANDLE_KEV` (a Kev file),
/// and `AZUL_LOCALAI_CANDLE_TOKENIZER` (the tokenizer.json that goes with it).
#[test]
#[cfg_attr(not(feature = "bench-inputs"), ignore = "needs the built runtime and model files (feature bench-inputs, bench/run.sh)")]
fn loader_real_runtime_generates_and_classifies() {
    let var = |k: &str| std::env::var(k).ok().map(PathBuf::from);
    let lib = var("AZUL_LOCALAI_CANDLE_LIB").expect("AZUL_LOCALAI_CANDLE_LIB");
    let tokenizer = var("AZUL_LOCALAI_CANDLE_TOKENIZER").expect("AZUL_LOCALAI_CANDLE_TOKENIZER");
    let runtime = Runtime::open(&lib).expect("the runtime opens");
    assert!(runtime.cpu_ok());
    if let Some(gguf) = var("AZUL_LOCALAI_CANDLE_GGUF") {
        let mut g = runtime.generator(&gguf, &tokenizer, "real").expect("the generator loads");
        let limits = GenLimits { max_prompt_tokens: 4000, max_new_tokens: 24 };
        let mut seen = 0usize;
        let a = g.generate("Answer in one word.", "What colour is the sky on a clear day?", &limits, &|| false, &mut |_| {
            seen += 1;
            Flow::Continue
        });
        let a = a.expect("it generates");
        println!("GENERATED {:?} ({} prompt tokens, {} new, cut short {})", a.text, a.prompt_tokens, a.new_tokens, a.cut_short);
        assert!(!a.text.is_empty() && a.new_tokens >= 1 && seen >= 1);
        let b = g.generate("Answer in one word.", "What colour is the sky on a clear day?", &limits, &|| false, &mut |_| Flow::Continue).expect("again");
        assert_eq!(a.text, b.text, "greedy: the same text");
        // the callback can stop it, and so can the cancel function
        let stopped = g.generate("s", "Count to one hundred.", &limits, &|| false, &mut |_| Flow::Stop).expect("stopped by the caller");
        assert!(stopped.cut_short);
        assert_eq!(g.generate("s", "u", &limits, &|| true, &mut |_| Flow::Continue).err(), Some(AiError::Cancelled));
        let too_long = "word ".repeat(5000);
        assert!(matches!(g.generate("s", &too_long, &GenLimits { max_prompt_tokens: 100, max_new_tokens: 4 }, &|| false, &mut |_| Flow::Continue), Err(AiError::TooLarge(_))));
    }
    if let Some(kev) = var("AZUL_LOCALAI_CANDLE_KEV") {
        let mut k = runtime.kev(&kev, &tokenizer, "real-kev").expect("kev loads");
        let questions = ["Is this email an invoice, a bill, a receipt or a payment reminder?", "Is this email a newsletter or a marketing mailing sent to many people?"];
        let p = k.ask("Subject: Invoice 2026-114\n\nPlease pay EUR 480.00 within 14 days. Bank details below.", &questions, &|| false).expect("it answers");
        println!("KEV {p:?}");
        assert!(p[0].expect("an answer") > 0.5, "an invoice is an invoice: {p:?}");
        assert!(p[1].expect("an answer") < 0.5, "and not a newsletter: {p:?}");
        assert_eq!(k.ask("text", &questions, &|| true).err(), Some(AiError::Cancelled));
    }
}
