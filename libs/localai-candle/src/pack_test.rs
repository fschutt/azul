use std::path::PathBuf;

use candle_core::quantized::{gguf_file::Content, GgmlDType};

use crate::{
    kev_model::{layout_of, Delimiters, KevModel},
    pack::{pack, target, Scheme},
    testmodel::{tiny_gguf_shaped, Shape},
};

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("azul-localai-candle-{}-{name}", std::process::id()))
}

#[test]
fn matrices_are_quantized_and_the_rest_keeps_its_type() {
    let q4 = Scheme::Q4K;
    assert_eq!(target("token_embd.weight", &[151_936, 1024], q4), Some(GgmlDType::Q4K));
    assert_eq!(target("blk.3.attn_q.weight", &[2048, 1024], q4), Some(GgmlDType::Q4K));
    assert_eq!(target("blk.3.attn_v.weight", &[1024, 1024], q4), Some(GgmlDType::Q6K));
    assert_eq!(target("blk.3.ffn_down.weight", &[1024, 3072], q4), Some(GgmlDType::Q6K));
    assert_eq!(target("blk.3.ffn_gate.weight", &[3072, 1024], q4), Some(GgmlDType::Q4K));
    assert_eq!(target("blk.3.ffn_gate.weight", &[3072, 1024], Scheme::Q8_0), Some(GgmlDType::Q8_0));
    // norms are vectors, the head is not a layer matrix
    assert_eq!(target("blk.3.attn_norm.weight", &[1024], q4), None);
    assert_eq!(target("blk.3.attn_q_norm.weight", &[128], q4), None);
    assert_eq!(target("output_norm.weight", &[1024], q4), None);
    assert_eq!(target("kev.head_q.weight", &[256, 1024], q4), None);
    assert_eq!(target("kev.head_k.bias", &[256], q4), None);
    // columns that do not fill a k-quant block fall back to 8 bits, and columns that do not fill a block of 32 stay as they are
    assert_eq!(target("blk.0.attn_k.weight", &[64, 96], q4), Some(GgmlDType::Q8_0));
    assert_eq!(target("blk.0.attn_k.weight", &[64, 100], q4), None);
}

#[test]
fn a_repacked_kev_file_is_smaller_and_scores_alike() {
    let source = scratch("f16.gguf");
    let packed = scratch("q8.gguf");
    std::fs::write(&source, tiny_gguf_shaped(Shape { seed: 4, vocab: 151_700, dtype: GgmlDType::F16, kev: Some(1.0) })).unwrap();
    let report = pack(&source, &packed, Scheme::Q8_0).unwrap();
    // the embedding and the seven matrices of each of the two layers; the norms and the head keep their type
    assert_eq!((report.tensors, report.quantized), (28, 15), "{report:?}");
    assert!(std::fs::metadata(&packed).unwrap().len() < std::fs::metadata(&source).unwrap().len());
    // the types in the new file
    let mut file = std::fs::File::open(&packed).unwrap();
    let content = Content::read(&mut file).unwrap();
    assert_eq!(content.tensor_infos["token_embd.weight"].ggml_dtype, GgmlDType::Q8_0);
    assert_eq!(content.tensor_infos["blk.0.attn_q.weight"].ggml_dtype, GgmlDType::Q8_0);
    assert_eq!(content.tensor_infos["blk.0.attn_norm.weight"].ggml_dtype, GgmlDType::F32);
    assert_eq!(content.tensor_infos["kev.head_q.weight"].ggml_dtype, GgmlDType::F32);
    assert!(content.metadata.contains_key("kev.temperature"));
    // the scores of the two files differ by the rounding of 8-bit weights only: a small number against scores of order one, the same order
    let a = KevModel::load(&source).unwrap();
    let b = KevModel::load(&packed).unwrap();
    let d = Delimiters::published();
    let ids = vec![d.state, 10, 11, d.question, 20, d.option_start, 70, d.option_end, d.option_start, 80, d.option_end, d.decide];
    let wanted = [7, 10];
    let (x, y) = (a.logits_at(&ids, &wanted, &|| false).unwrap().unwrap(), b.logits_at(&ids, &wanted, &|| false).unwrap().unwrap());
    for (p, q) in x.iter().zip(&y) {
        assert!((p - q).abs() < 0.2, "{x:?} {y:?}");
    }
    assert_eq!(x[0] > x[1], y[0] > y[1], "{x:?} {y:?}");
    assert_eq!(layout_of(&ids, &d).decide.len(), 2);
    drop(file);
    for path in [source, packed] {
        std::fs::remove_file(path).unwrap();
    }
}
